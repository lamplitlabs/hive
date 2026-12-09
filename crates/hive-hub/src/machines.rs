//! Adding a machine from the console: `POST /api/v1/compute/executors`.
//!
//! Three ways in, one route, told apart by `mode`:
//!
//! - `pair` (the default): the hub reaches `admin@host` over ssh and does
//!   what `hive pair` does - creates the `hive` user, installs the hands,
//!   registers and probes the executor. It takes minutes, so the request
//!   answers 202 at once and the pairing runs on a thread; `GET
//!   /api/v1/compute` lists it under `pairings` with its report as it
//!   grows, until the owner dismisses it
//!   (`POST /api/v1/compute/pairings/{name}/dismiss`).
//! - `register`: a machine someone prepared by hand is added as a drained
//!   executor (`hive executor add`), probed right away when `probe` is
//!   true (`hive executor probe`).
//! - `request`: the owner asks the cloud provider for a machine the way an
//!   agent does (`hive compute request`), approved on the spot unless
//!   `approve` is false.
//!
//! Validation happens on the request thread, so a bad name, address or
//! label answers 400 and never starts a pairing. The pairing itself goes
//! through `pairer`, a function the tests replace.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use hive_runner::machines::{PairMachine, PairOutcome, RegisterMachine};
use serde::Serialize;
use serde_json::{Value, json};

use crate::additions::{
    ADDITION_WRITES, JsonMap, addition_failure, addition_method, addition_string,
};
use crate::httpx::{Request, ResponseWriter};
use crate::server::{Handler, read_payload, write_error, write_json};
use rusqlite::types::Value as SqlValue;

/// One pairing the hub started, running or finished, until dismissed.
#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct Pairing {
    pub name: String,
    pub admin: String,
    pub by: String,
    pub started: String,
    /// Empty while it runs.
    pub finished: String,
    /// `running`, `ok` or `failed`.
    pub status: String,
    pub ok: bool,
    pub dry_run: bool,
    pub lines: Vec<String>,
    pub changed: Vec<String>,
}

pub(crate) type Pairings = Arc<Mutex<BTreeMap<String, Pairing>>>;

/// Runs one pairing to its end; the real one is `hive_runner::machines::pair_machine`.
pub(crate) type Pairer = Arc<
    dyn Fn(&hive_store::Store, &PairMachine, &str) -> anyhow::Result<PairOutcome> + Send + Sync,
>;

/// Why a machine for any project cannot be asked now: the daemon's last heartbeat names a build
/// other than this hub's. The hub files the request and the daemon rents and pairs the machine,
/// and the two are separate processes that run different builds while one of them waits to
/// restart (a self-update, `binary_changed`). A daemon older than PR 291 reads the request's
/// project, the shared board, as a slug and pairs the machine for it, which no job is - a
/// machine bought for nothing and released idle half an hour later. `None` when the builds
/// match or no daemon has beaten yet (the next one to start is this binary or a newer one).
/// Builds are compared by revision when both carry one, else by version.
pub(crate) fn daemon_build_differs(store: &hive_store::Store) -> Option<String> {
    let (raw, ok) = store.meta("daemon").ok()?;
    if !ok {
        return None;
    }
    let beat = serde_json::from_str::<Value>(&raw).ok()?;
    let field = |k: &str| {
        beat.get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let (daemon_version, daemon_revision) = (field("version"), field("revision"));
    let (hub_version, hub_revision) = (hive_cli::version(), hive_cli::revision());
    let same = if !daemon_revision.is_empty() && !hub_revision.is_empty() {
        daemon_revision == hub_revision
    } else {
        daemon_version == hub_version
    };
    (!same).then(|| {
        let shown = |v: &str| if v.is_empty() { "an unstamped build".to_string() } else { v.to_string() };
        format!(
            "The daemon runs {} and this hub {}: a daemon of another build may pair the machine for the shared board, which runs no job, instead of for every project.",
            shown(&daemon_version),
            shown(&hub_version),
        )
    })
}

/// Why the owner's rental cannot be filed now (TASK-184 item h): it needs the daemon to read
/// the limits as this build does - the owner's approval lifts them, `none` is no limit - and
/// the daemon's heartbeat names another build, which fails a request over a limit with
/// "cap: ..." and reads `none` as 0 when it is older. `None` when the request passes no limit
/// on the owner's approval and no limit is `none`, or the builds match. `caps` is read before
/// filing; `hit` is the limit the owner's approval lets it pass.
pub(crate) fn old_daemon_refuses(
    store: &hive_store::Store,
    caps: &hive_tasks::Caps,
    hit: Option<&hive_tasks::LimitHit>,
) -> Option<(String, String, String)> {
    let lifted =
        caps.max_vms == hive_tasks::NO_LIMIT || caps.max_hours_per_day == hive_tasks::NO_LIMIT;
    if hit.is_none() && !lifted {
        return None;
    }
    let why = daemon_build_differs(store)?;
    let what = if hit.is_some() {
        "a daemon of another build may fail a rental past a limit with \"cap: ...\""
    } else {
        "a daemon of another build may read a limit of none as 0 and rent nothing"
    };
    Some((
        "The daemon must run this build first".to_string(),
        format!(
            "{}. Nothing was filed: {what}.",
            why.split(':').next().unwrap_or(&why)
        ),
        "Restart Hive (Settings, Restart now) so the daemon runs this build, then ask again."
            .to_string(),
    ))
}

/// [`old_daemon_refuses`] for a rental on the owner's word of `hours`: Rent it anyway, Approve,
/// Rent them now. Each is the owner's call, which the daemon of this build rents past a limit.
pub(crate) fn old_daemon_refuses_owners(
    store: &hive_store::Store,
    hours: i32,
) -> Option<(String, String, String)> {
    let caps = hive_tasks::get_caps(store).ok()?;
    let hit = caps.limit_hit(hours);
    old_daemon_refuses(store, &caps, hit.as_ref())
}

pub(crate) fn real_pairer() -> Pairer {
    Arc::new(|s, m, actor| hive_runner::machines::pair_machine(s, &s.now(), m, actor))
}

const RUNNING: &str = "running";

fn payload_int(payload: &JsonMap, key: &str, fallback: i64) -> Option<i64> {
    match payload.get(key) {
        None | Some(Value::Null) => Some(fallback),
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().filter(|f| f.trunc() == *f).map(|f| f as i64)),
        Some(Value::String(t)) if t.trim().is_empty() => Some(fallback),
        Some(Value::String(t)) => t.trim().parse::<i64>().ok(),
        Some(_) => None,
    }
}

pub(crate) fn payload_bool(payload: &JsonMap, key: &str, fallback: bool) -> Option<bool> {
    match payload.get(key) {
        None | Some(Value::Null) => Some(fallback),
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::Number(n)) => n.as_i64().map(|n| n != 0),
        Some(Value::String(t)) => match t.trim() {
            "" => Some(fallback),
            "true" | "yes" | "1" => Some(true),
            "false" | "no" | "0" => Some(false),
            _ => None,
        },
        Some(_) => None,
    }
}

fn invalid(w: &mut ResponseWriter, key: &str, must: &str) {
    write_error(
        w,
        400,
        format!("Invalid {key}"),
        format!("{key} must be {must}."),
        format!("Send a JSON object with a valid {key}."),
    );
}

/// A refusal from the runner's own checks (a `hive_cli::Error`, exit 2) is
/// the request's fault: 400 with its words. Anything else keeps the
/// additions' mapping.
fn machine_failure(w: &mut ResponseWriter, err: anyhow::Error, fix: &str) {
    if let Some(e) = err.downcast_ref::<hive_cli::Error>()
        && e.code == 2
    {
        let why = if e.why.is_empty() {
            "The machine was not added.".to_string()
        } else {
            e.why.clone()
        };
        let fix = if e.fix.is_empty() {
            fix.to_string()
        } else {
            e.fix.clone()
        };
        write_error(w, 400, e.what.clone(), why, fix);
        return;
    }
    addition_failure(w, err.to_string());
}

impl Handler {
    /// `GET /api/v1/compute` carries these: newest first.
    pub(crate) fn pairings_json(&self) -> Vec<Value> {
        let mut all: Vec<Pairing> = self
            .pairings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        all.sort_by(|a, b| b.started.cmp(&a.started).then_with(|| a.name.cmp(&b.name)));
        all.into_iter()
            .map(|p| serde_json::to_value(p).unwrap_or(Value::Null))
            .collect()
    }

    pub(crate) fn addition_machine_add(&self, w: &mut ResponseWriter, r: &Request) {
        if !addition_method(w, r, vec!["POST".into()])
            || !self.addition_available(w, r, vec!["executors".into()])
        {
            return;
        }
        let (payload, ok) = read_payload(w, r);
        if !ok {
            return;
        }
        let (mode, ok) = addition_string(w, &payload, "mode", false);
        if !ok {
            return;
        }
        match mode.trim() {
            "" | "pair" => self.machine_pair(w, r, &payload),
            "register" => self.machine_register(w, r, &payload),
            "request" => self.machine_request(w, r, &payload),
            _ => invalid(w, "mode", "pair, register or request"),
        }
    }

    fn machine_fields(
        &self,
        w: &mut ResponseWriter,
        payload: &JsonMap,
    ) -> Option<(String, String, i32, String, String)> {
        let (name, ok) = addition_string(w, payload, "name", true);
        if !ok {
            return None;
        }
        let (workdir, ok) = addition_string(w, payload, "workdir", false);
        if !ok {
            return None;
        }
        let Some(workers) = payload_int(payload, "workers", 1) else {
            invalid(w, "workers", "a whole number of workers, at least 1");
            return None;
        };
        if !(1..=64).contains(&workers) {
            invalid(w, "workers", "a whole number of workers, 1 to 64");
            return None;
        }
        let (projects, ok) = addition_string(w, payload, "projects", false);
        if !ok {
            return None;
        }
        let (labels, ok) = addition_string(w, payload, "labels", false);
        if !ok {
            return None;
        }
        Some((name, workdir, workers as i32, projects, labels))
    }

    fn executor_json(&self, r: &Request, name: &str) -> Value {
        match self.addition_rows(
            r,
            "SELECT * FROM executors WHERE name=?",
            vec![SqlValue::Text(name.to_string())],
        ) {
            Ok(mut rows) if !rows.is_empty() => {
                serde_json::to_value(rows.remove(0)).unwrap_or(Value::Null)
            }
            _ => Value::Null,
        }
    }

    fn machine_register(&self, w: &mut ResponseWriter, r: &Request, payload: &JsonMap) {
        let Some((name, workdir, workers, projects, labels)) = self.machine_fields(w, payload)
        else {
            return;
        };
        let (mut address, ok) = addition_string(w, payload, "ssh", false);
        if !ok {
            return;
        }
        if address.trim().is_empty() {
            let (alt, ok) = addition_string(w, payload, "address", false);
            if !ok {
                return;
            }
            address = alt;
        }
        let Some(probe) = payload_bool(payload, "probe", false) else {
            invalid(w, "probe", "true or false");
            return;
        };
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let m = RegisterMachine {
            name,
            address,
            workdir,
            workers,
            projects,
            labels,
        };
        let added = {
            let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
            match hive_runner::machines::register_machine(
                store,
                &store.now(),
                &m,
                hive_store::HUMAN_AGENT,
            ) {
                Ok(a) => a,
                Err(e) => {
                    machine_failure(w, e, "Correct the machine's details and add it again.");
                    return;
                }
            }
        };
        // The probe reaches the machine over ssh and may take a minute; it
        // runs without the writes lock so other owners' writes go on.
        let probe_json = if probe {
            match hive_runner::machines::probe_machine(
                store,
                &store.now(),
                &added.name,
                hive_store::HUMAN_AGENT,
            ) {
                Ok(p) => serde_json::to_value(p).unwrap_or(Value::Null),
                Err(e) => {
                    json!({"ok": false, "status": added.status, "note": e.to_string(), "line": format!("{} probe did not run: {e}", added.name)})
                }
            }
        } else {
            Value::Null
        };
        let executor = self.executor_json(r, &added.name);
        write_json(
            w,
            201,
            json!({"executor": executor, "added": added, "probe": probe_json}),
        );
    }

    fn machine_pair(&self, w: &mut ResponseWriter, r: &Request, payload: &JsonMap) {
        let Some((name, workdir, workers, projects, labels)) = self.machine_fields(w, payload)
        else {
            return;
        };
        let (admin, ok) = addition_string(w, payload, "admin", false);
        if !ok {
            return;
        }
        let Some(dry_run) = payload_bool(payload, "dry_run", false) else {
            invalid(w, "dry_run", "true or false");
            return;
        };
        let m = PairMachine {
            name,
            admin,
            workdir,
            workers,
            projects,
            labels,
            dry_run,
        };
        let name = match hive_runner::machines::pair_check(&m) {
            Ok(n) => n,
            Err(e) => {
                machine_failure(w, e, "Correct the machine's details and pair it again.");
                return;
            }
        };
        let Some(store) = self.store.clone() else {
            return;
        };
        let now = store.now();
        if !dry_run {
            let taken = self
                .addition_rows(
                    r,
                    "SELECT name FROM executors WHERE name=? AND status != 'removed'",
                    vec![SqlValue::Text(name.clone())],
                )
                .map(|rows| !rows.is_empty())
                .unwrap_or(false);
            if taken {
                write_error(
                    w,
                    409,
                    format!("Executor {name} already exists"),
                    "A machine with this name is already paired.".to_string(),
                    format!(
                        "Pick another name, or remove {name} first (its Remove in the machines list)."
                    ),
                );
                return;
            }
        }
        let pairing = {
            let mut all = self.pairings.lock().unwrap_or_else(|e| e.into_inner());
            if all.get(&name).is_some_and(|p| p.status == RUNNING) {
                write_error(
                    w,
                    409,
                    format!("Already pairing {name}"),
                    "A pairing with this name is still running.".to_string(),
                    "Wait for it to finish; its report lands in the machines list.".to_string(),
                );
                return;
            }
            let p = Pairing {
                name: name.clone(),
                admin: m.admin.trim().to_string(),
                by: hive_store::HUMAN_AGENT.to_string(),
                started: now.clone(),
                status: RUNNING.to_string(),
                dry_run,
                lines: vec![format!("pairing executor {name}")],
                ..Default::default()
            };
            all.insert(name.clone(), p.clone());
            p
        };
        let pairings = self.pairings.clone();
        let pairer = self.pairer.clone();
        let thread_name = format!("hive-pair-{name}");
        let spawned = std::thread::Builder::new()
            .name(thread_name)
            .spawn(move || {
                let result = pairer(&store, &m, hive_store::HUMAN_AGENT);
                let finished = store.now();
                let mut all = pairings.lock().unwrap_or_else(|e| e.into_inner());
                let Some(p) = all.get_mut(&name) else {
                    return;
                };
                p.finished = finished;
                match result {
                    Ok(out) => {
                        p.ok = out.ok;
                        p.status = if out.ok { "ok" } else { "failed" }.to_string();
                        p.lines = out.lines;
                        p.changed = out.changed;
                    }
                    Err(e) => {
                        p.ok = false;
                        p.status = "failed".to_string();
                        p.lines.push(e.to_string());
                    }
                }
            });
        if let Err(e) = spawned {
            let mut all = self.pairings.lock().unwrap_or_else(|e| e.into_inner());
            all.remove(&pairing.name);
            addition_failure(w, format!("could not start the pairing: {e}"));
            return;
        }
        write_json(
            w,
            202,
            json!({"pairing": serde_json::to_value(&pairing).unwrap_or(Value::Null)}),
        );
    }

    fn machine_request(&self, w: &mut ResponseWriter, r: &Request, payload: &JsonMap) {
        if !self.addition_available(w, r, vec!["compute_requests".into()]) {
            return;
        }
        let (mut project, ok) = addition_string(w, payload, "project", self.project.is_empty());
        if !ok {
            return;
        }
        if project.is_empty() {
            project = self.project.clone();
        }
        if !self.project.is_empty() && project != self.project {
            write_error(
                w,
                400,
                "Invalid project".to_string(),
                "This hub serves one project.".to_string(),
                format!("Request the machine for {}.", self.project),
            );
            return;
        }
        if project == hive_tasks::ANY_PROJECT
            && let Some(store) = self.store.as_deref()
            && let Some(why) = daemon_build_differs(store)
        {
            write_error(
                w,
                409,
                "Any project needs the daemon of this build".to_string(),
                why,
                "Restart Hive (Settings, Restart now) so the daemon runs this build, or ask for the machine for one project.".to_string(),
            );
            return;
        }
        let (size, ok) = addition_string(w, payload, "size", false);
        if !ok {
            return;
        }
        let Some(hours) = payload_int(payload, "hours", 4) else {
            invalid(w, "hours", "a whole number of hours, at least 1");
            return;
        };
        if !(1..=i32::MAX as i64).contains(&hours) {
            invalid(w, "hours", "a whole number of hours, at least 1");
            return;
        }
        let (reason, ok) = addition_string(w, payload, "reason", true);
        if !ok {
            return;
        }
        let Some(approve) = payload_bool(payload, "approve", true) else {
            invalid(w, "approve", "true or false");
            return;
        };
        let Some(store) = self.store.as_deref() else {
            return;
        };
        // "Rent it and raise the limit to N" (TASK-165 item 1): with `raise` the limit the
        // owner's request passes is set to let it through. The front lets only the owner's
        // passkey send it (`remote::owner_route`), and the limit is written only once the request
        // was filed (PR 314 review): a refused request - too many hours, no such project - leaves
        // it as it was. The limit is read before filing: `limit_hit` adds this request itself.
        let Some(raise) = payload_bool(payload, "raise", false) else {
            invalid(w, "raise", "true or false");
            return;
        };
        let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let (caps, hit) = match hive_tasks::get_caps(store) {
            Ok(caps) => {
                let hit = caps.limit_hit(hours as i32);
                (caps, hit)
            }
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        // Only a request approved on the spot rents now; one left pending waits for an answer
        // that is asked again.
        let owners = self.owners_write(r);
        let past = hit.as_ref().filter(|_| approve && owners);
        if approve && let Some((what, why, fix)) = old_daemon_refuses(store, &caps, past) {
            write_error(w, 409, what, why, fix);
            return;
        }
        let req = match hive_tasks::request_compute(
            store,
            &project,
            hive_store::HUMAN_AGENT,
            &size,
            hours as i32,
            &reason,
        ) {
            Ok(req) => req,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        if raise
            && let Some(hit) = &hit
            && let Err(e) = hive_tasks::raise_limit(store, hit, hive_store::HUMAN_AGENT)
        {
            addition_failure(w, e.to_string());
            return;
        }
        // The on-the-spot approval is the owner's, and the owner's approval lifts the limits; a
        // member who is not the owner, through the front, gets it only under them - over one the
        // request waits for the owner (PR 314 review). The owner's word is written on a request
        // auto-approve took under the limits too (TASK-184): a second request that fills the
        // limit before the worker's next pass would otherwise leave this one not rented.
        let approved = if !approve {
            Ok(req)
        } else if owners {
            hive_tasks::owners_approval(
                store,
                &req.id,
                "asked from the console",
                hive_store::HUMAN_AGENT,
            )
        } else if hit.is_none() && req.status == "pending" {
            hive_tasks::approve(
                store,
                &req.id,
                "asked from the console",
                hive_store::HUMAN_AGENT,
            )
        } else {
            Ok(req)
        };
        let req = match approved {
            Ok(req) => req,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        let query = "SELECT id,project,requested_by,size,hours,reason,status,decided_by,executor,note,at,updated_at FROM compute_requests WHERE id=?";
        match self.addition_rows(r, query, vec![SqlValue::Text(req.id.clone())]) {
            Ok(mut rows) if !rows.is_empty() => {
                write_json(w, 201, json!({"request": rows.remove(0)}));
            }
            Ok(_) => addition_failure(w, "not found"),
            Err(e) => addition_failure(w, e.to_string()),
        }
    }

    pub(crate) fn addition_pairing_dismiss(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        name: String,
    ) {
        if !addition_method(w, r, vec!["POST".into()])
            || !self.addition_available(w, r, vec!["executors".into()])
        {
            return;
        }
        let (_payload, ok) = read_payload(w, r);
        if !ok {
            return;
        }
        let mut all = self.pairings.lock().unwrap_or_else(|e| e.into_inner());
        match all.get(&name) {
            None => write_error(
                w,
                404,
                format!("No pairing {name}"),
                "No pairing with this name is listed.".to_string(),
                "Refresh the machines list.".to_string(),
            ),
            Some(p) if p.status == RUNNING => write_error(
                w,
                409,
                format!("Still pairing {name}"),
                "A running pairing cannot be dismissed.".to_string(),
                "Wait for it to finish.".to_string(),
            ),
            Some(_) => {
                all.remove(&name);
                write_json(w, 200, json!({"dismissed": name}));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers_http as http;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    fn settle(h: &Handler, name: &str) -> Pairing {
        let start = Instant::now();
        loop {
            let p = h
                .pairings
                .lock()
                .unwrap()
                .get(name)
                .cloned()
                .expect("pairing listed");
            if p.status != RUNNING {
                return p;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "pairing never finished: {p:?}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn machine_register_from_the_console() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let h = http::handler(&s);
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"register","name":"Box One","ssh":"hive@10.0.0.9","labels":"gpu, docker","workers":2,"projects":"one"}"#,
        );
        assert_eq!(status, 201, "register: {result:?}");
        assert_eq!(result["executor"]["name"], "box-one");
        assert_eq!(result["executor"]["status"], "drained");
        assert_eq!(result["executor"]["workers"], 2);
        assert_eq!(result["executor"]["projects"], "one");
        assert_eq!(result["executor"]["workdir"], "/srv/hive");
        assert_eq!(result["added"]["name"], "box-one");
        assert!(
            result["added"]["line"]
                .as_str()
                .unwrap()
                .contains("drained until `hive executor probe box-one` passes"),
            "{result:?}"
        );
        assert!(
            result["added"]["offers"].as_str().unwrap().contains("gpu"),
            "{result:?}"
        );
        assert_eq!(result["probe"], Value::Null);
        let (status, listed) = http::additions_request(h.clone(), "GET", "/api/v1/compute", "");
        assert_eq!(status, 200);
        let names: Vec<&str> = listed["executors"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["name"].as_str())
            .collect();
        assert_eq!(names, vec!["box-one"]);
        assert_eq!(listed["pairings"], json!([]));
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"register","name":"box-one","ssh":"hive@10.0.0.9"}"#,
        );
        assert_eq!(status, 400, "twice: {result:?}");
        assert!(
            result["error"].as_str().unwrap().contains("already exists"),
            "{result:?}"
        );
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"register","name":"box-two"}"#,
        );
        assert_eq!(status, 400, "no address: {result:?}");
        assert!(
            result["error"]
                .as_str()
                .unwrap()
                .contains("ssh address is needed"),
            "{result:?}"
        );
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"register","name":"box-two","ssh":"hive@10.0.0.10","labels":"GPU!"}"#,
        );
        assert_eq!(status, 400, "bad labels: {result:?}");
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"register","name":"box-two","ssh":"hive@10.0.0.10","workers":0}"#,
        );
        assert_eq!(status, 400, "zero workers: {result:?}");
        assert_eq!(result["error"], "Invalid workers");
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"sideways","name":"box-two"}"#,
        );
        assert_eq!(status, 400);
        assert_eq!(result["error"], "Invalid mode");
        let (status, _) = http::additions_request(h, "GET", "/api/v1/compute/executors", "");
        assert_eq!(status, 405);
    }

    #[test]
    fn machine_pairing_runs_in_the_background_and_is_listed() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let mut h = http::handler(&s);
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        // The pairing stays running until the test releases this gate, so the
        // answers asserted "while running" hold however slow the machine is.
        // Dropping the sender (a failed assertion) releases it too.
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        h.pairer = Arc::new(move |s, m, actor| {
            seen.fetch_add(1, Ordering::SeqCst);
            assert_eq!(actor, hive_store::HUMAN_AGENT);
            assert_eq!(m.admin, "admin@10.0.0.5");
            assert_eq!(m.labels, "xcode");
            let _ = gate.lock().unwrap().recv();
            s.conn().unwrap().execute("INSERT INTO executors (name, address, workdir, workers, projects, status, created_at) VALUES ('mac-mini', 'hive@mac-mini', '/srv/hive', 1, '*', 'active', ?)", [s.now()]).unwrap();
            Ok(PairOutcome {
                ok: true,
                lines: vec![
                    "pairing executor mac-mini".into(),
                    "probe mac-mini ok".into(),
                ],
                changed: vec!["~/.ssh/config".into()],
            })
        });
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"name":"local","admin":"admin@10.0.0.5"}"#,
        );
        assert_eq!(status, 400, "bad name: {result:?}");
        assert!(
            result["error"]
                .as_str()
                .unwrap()
                .contains("Executor name must be"),
            "{result:?}"
        );
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"name":"mac-mini"}"#,
        );
        assert_eq!(status, 400, "no admin: {result:?}");
        assert!(
            result["error"]
                .as_str()
                .unwrap()
                .contains("admin ssh address is needed"),
            "{result:?}"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0, "refused before the pairer");
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"pair","name":"Mac Mini","admin":"admin@10.0.0.5","labels":"xcode"}"#,
        );
        assert_eq!(status, 202, "pair: {result:?}");
        assert_eq!(result["pairing"]["name"], "mac-mini");
        assert_eq!(result["pairing"]["status"], "running");
        assert_eq!(result["pairing"]["admin"], "admin@10.0.0.5");
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"pair","name":"mac-mini","admin":"admin@10.0.0.5"}"#,
        );
        assert_eq!(status, 409, "twice while running: {result:?}");
        assert!(
            result["error"]
                .as_str()
                .unwrap()
                .contains("Already pairing"),
            "{result:?}"
        );
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/pairings/mac-mini/dismiss",
            "{}",
        );
        assert_eq!(status, 409, "dismiss while running: {result:?}");
        assert_eq!(
            h.pairings.lock().unwrap()["mac-mini"].status,
            RUNNING,
            "still running until released"
        );
        release.send(()).unwrap();
        let p = settle(&h, "mac-mini");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(p.status, "ok");
        assert!(p.ok);
        assert!(!p.finished.is_empty());
        assert_eq!(
            p.lines,
            vec!["pairing executor mac-mini", "probe mac-mini ok"]
        );
        let (status, listed) = http::additions_request(h.clone(), "GET", "/api/v1/compute", "");
        assert_eq!(status, 200);
        assert_eq!(listed["pairings"][0]["name"], "mac-mini");
        assert_eq!(listed["pairings"][0]["status"], "ok");
        assert_eq!(listed["pairings"][0]["changed"][0], "~/.ssh/config");
        assert_eq!(listed["executors"][0]["name"], "mac-mini");
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"pair","name":"mac-mini","admin":"admin@10.0.0.5"}"#,
        );
        assert_eq!(status, 409, "paired already: {result:?}");
        assert!(
            result["error"].as_str().unwrap().contains("already exists"),
            "{result:?}"
        );
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/pairings/mac-mini/dismiss",
            "{}",
        );
        assert_eq!(status, 200, "dismiss: {result:?}");
        assert_eq!(result["dismissed"], "mac-mini");
        let (status, listed) = http::additions_request(h.clone(), "GET", "/api/v1/compute", "");
        assert_eq!(status, 200);
        assert_eq!(listed["pairings"], json!([]));
        let (status, _) =
            http::additions_request(h, "POST", "/api/v1/compute/pairings/mac-mini/dismiss", "{}");
        assert_eq!(status, 404);
    }

    #[test]
    fn machine_pairing_failure_keeps_its_report() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let mut h = http::handler(&s);
        h.pairer = Arc::new(|_, _, _| anyhow::bail!("inspection failed: ssh: connect refused"));
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"name":"box","admin":"admin@10.0.0.6","dry_run":true}"#,
        );
        assert_eq!(status, 202, "pair: {result:?}");
        assert_eq!(result["pairing"]["dry_run"], true);
        let p = settle(&h, "box");
        assert_eq!(p.status, "failed");
        assert!(!p.ok);
        assert_eq!(
            p.lines,
            vec![
                "pairing executor box",
                "inspection failed: ssh: connect refused"
            ]
        );
        let (status, listed) = http::additions_request(h, "GET", "/api/v1/compute", "");
        assert_eq!(status, 200);
        assert_eq!(listed["pairings"][0]["status"], "failed");
        assert_eq!(listed["executors"], json!([]));
    }

    #[test]
    fn machine_request_from_the_console_is_approved_on_the_spot() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let h = http::handler(&s);
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"request","project":"one","size":"small","hours":3,"reason":"a long build"}"#,
        );
        assert_eq!(status, 201, "request: {result:?}");
        assert_eq!(result["request"]["project"], "one");
        assert_eq!(result["request"]["requested_by"], "human");
        assert_eq!(result["request"]["size"], "small");
        assert_eq!(result["request"]["hours"], 3);
        assert_eq!(result["request"]["status"], "approved");
        assert_eq!(result["request"]["decided_by"], "human");
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"request","project":"one","size":"small","hours":2,"reason":"later","approve":false}"#,
        );
        assert_eq!(status, 201, "pending: {result:?}");
        assert_eq!(result["request"]["status"], "pending");
        // "Any project" in the console: the request names the shared board, and its
        // machine is paired for every project (hive_tasks::machine_projects).
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"request","project":"commons","size":"small","hours":2,"reason":"a full queue","approve":false}"#,
        );
        assert_eq!(status, 201, "any project: {result:?}");
        assert_eq!(result["request"]["project"], hive_tasks::ANY_PROJECT);
        assert_eq!(result["request"]["status"], "pending");
        let (_, listed) = http::additions_request(h.clone(), "GET", "/api/v1/compute", "");
        assert!(
            listed["requests"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|r| r["project"] == "commons")),
            "listed: {listed:?}"
        );
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"request","project":"one","size":"small","hours":2}"#,
        );
        assert_eq!(status, 400, "no reason: {result:?}");
        assert_eq!(result["error"], "Invalid reason");
        let (status, result) = http::additions_request(
            h,
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"request","project":"nobody","size":"small","hours":2,"reason":"x"}"#,
        );
        assert!(
            status == 400 || status == 404,
            "no project: {status} {result:?}"
        );
    }

    /// PR 291 review, item 3: the hub files the request and the daemon pairs the machine, and
    /// they can run different builds (one waits to restart after a self-update). A daemon older
    /// than "Any project" pairs the machine for the shared board, which runs no job, so the
    /// choice is refused while the daemon's heartbeat names another build; a project's own
    /// request still goes through.
    #[test]
    fn any_project_is_refused_while_the_daemon_runs_another_build() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let h = http::handler(&s);
        let beat = |version: &str, revision: &str| {
            s.conn()
                .unwrap()
                .execute(
                    "INSERT INTO meta (key, value) VALUES ('daemon', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    [json!({"pid": 4242, "at": "2026-11-27T07:00:00Z", "version": version, "revision": revision}).to_string()],
                )
                .unwrap();
        };
        let ask = |h: &Handler, project: &str| {
            http::additions_request(
                h.clone(),
                "POST",
                "/api/v1/compute/executors",
                &json!({"mode": "request", "project": project, "size": "small", "hours": 2, "reason": "a full queue", "approve": false}).to_string(),
            )
        };
        beat("v0.0.1-older", "0123456789abcdef0123456789abcdef01234567");
        let (status, result) = ask(&h, hive_tasks::ANY_PROJECT);
        assert_eq!(status, 409, "refused: {result:?}");
        assert_eq!(
            result["error"],
            "Any project needs the daemon of this build"
        );
        let why = result["why"].as_str().unwrap_or("");
        assert!(why.contains("The daemon runs v0.0.1-older"), "{why}");
        assert!(
            hive_tasks::list_compute(&s, "", "").unwrap().is_empty(),
            "nothing was filed"
        );
        let (status, result) = ask(&h, "one");
        assert_eq!(status, 201, "a project's own request: {result:?}");
        // The daemon restarted on the hub's build: the choice is open again.
        beat(&hive_cli::version(), &hive_cli::revision());
        assert_eq!(super::daemon_build_differs(&s), None);
        let (status, result) = ask(&h, hive_tasks::ANY_PROJECT);
        assert_eq!(status, 201, "same build: {result:?}");
    }

    /// TASK-165 items 1 and 3: the console's rental dialog reads a preview first - the waiting
    /// jobs the machine could run and the limit an agent's request would pass - and "Rent it
    /// and raise the limit to N" files the owner's request and raises the limit it passes.
    #[test]
    fn the_rent_dialog_previews_and_raises_the_limit_when_asked() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        s.store
            .set_setting("human", "compute.max_hours_per_day", "4")
            .unwrap();
        s.store
            .set_setting("human", "compute.max_vms", "none")
            .unwrap();
        let h = http::handler(&s);
        let (status, preview) = http::additions_request(
            h.clone(),
            "GET",
            "/api/v1/compute/preview?project=one&hours=6",
            "",
        );
        assert_eq!(status, 200, "{preview:?}");
        assert_eq!(preview["fit_words"], "No job is waiting now");
        assert_eq!(
            preview["limit_words"],
            "Not rented: today's limit of 4 hours is used (0 used, this asks 6)"
        );
        assert_eq!(preview["limit"]["raise_to"], 6);
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"request","project":"one","size":"small","hours":6,"reason":"mine","raise":true}"#,
        );
        assert_eq!(status, 201, "{result:?}");
        assert_eq!(result["request"]["status"], "approved");
        assert_eq!(s.store.setting("compute.max_hours_per_day", ""), "6");
    }

    /// PR 314 review item 1d: the owner's request from the console over a limit, answered
    /// "Rent it anyway" (no raise), is approved by the owner on the spot - the owner's call, which
    /// the worker rents past the limits - and the limit stays as it was. Item 2: a request the
    /// route refuses with `raise` (more hours than one request may ask) leaves the limit as it
    /// was; before, the limit was raised to the request's hours first.
    #[test]
    fn the_owners_console_rental_over_a_limit_is_the_owners_call_and_a_refusal_raises_nothing() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        for (k, v) in [
            ("compute.auto_approve", "1"),
            ("compute.max_vms", "0"),
            ("compute.max_hours_per_day", "4"),
        ] {
            s.store.set_setting("human", k, v).unwrap();
        }
        let h = http::handler(&s);
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"request","project":"one","size":"small","hours":6,"reason":"mine"}"#,
        );
        assert_eq!(status, 201, "{result:?}");
        assert_eq!(result["request"]["status"], "approved");
        assert_eq!(result["request"]["decided_by"], "human");
        let id = result["request"]["id"].as_str().unwrap();
        assert!(hive_tasks::owners_call(
            &hive_tasks::get_compute(&s.store, id).unwrap()
        ));
        assert_eq!(s.store.setting("compute.max_hours_per_day", ""), "4");
        assert_eq!(s.store.setting("compute.max_vms", ""), "0");
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"request","project":"one","size":"small","hours":30,"reason":"too long","raise":true}"#,
        );
        assert_ne!(status, 201, "{result:?}");
        assert_eq!(s.store.setting("compute.max_hours_per_day", ""), "4");
        assert_eq!(s.store.setting("compute.max_vms", ""), "0");
    }

    /// TASK-165 items 1, 2 and 4: a request a limit refused is listed with the limit it hit and
    /// among today's refusals; Rent it anyway files the owner's own request, Do not rent ends
    /// the question.
    #[test]
    fn a_request_a_limit_refused_is_answered_from_the_machines_page() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let h = http::handler(&s);
        let hit = hive_tasks::LimitHit {
            setting: "compute.max_hours_per_day".into(),
            limit: 24,
            used: 12,
            asks: 13,
            raise_to: 25,
        };
        let mut ids = Vec::new();
        for reason in ["first", "second"] {
            let r = hive_tasks::request_compute(&s.store, "one", "one-lead", "small", 13, reason)
                .unwrap();
            hive_tasks::not_rented(&s.store, &r.id, &hit, "hive").unwrap();
            ids.push(r.id);
        }
        let (_, listed) = http::additions_request(h.clone(), "GET", "/api/v1/compute", "");
        assert_eq!(listed["refused_today"], json!(ids));
        assert_eq!(
            listed["requests"][0]["note"],
            "Not rented: today's limit of 24 hours is used (12 used, this asks 13)"
        );
        assert_eq!(listed["requests"][0]["limit_hit"]["raise_to"], 25);
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            &format!("/api/v1/compute/{}/keep-off", ids[0]),
            "{}",
        );
        assert_eq!(status, 200, "{result:?}");
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            &format!("/api/v1/compute/{}/rent", ids[1]),
            r#"{"raise":false}"#,
        );
        assert_eq!(status, 201, "{result:?}");
        assert_eq!(result["request"]["status"], "approved");
        assert_eq!(result["request"]["requested_by"], "human");
        let (status, _) = http::additions_request(
            h.clone(),
            "POST",
            &format!("/api/v1/compute/{}/rent", ids[1]),
            "{}",
        );
        assert_eq!(status, 409, "answered once");
        let (_, listed) = http::additions_request(h, "GET", "/api/v1/compute", "");
        assert_eq!(listed["refused_today"], json!([]));
        assert!(listed["requests"][0].get("limit_hit").is_none());
    }

    /// TASK-184 item e: Rent them now files the requests the offer listed - `ids` - and no
    /// other, says which request each new one stands for, and names a failure beside the ones
    /// filed rather than stop after some were filed; ids that are not a list are refused.
    #[test]
    fn rent_them_now_files_the_listed_requests_and_says_what_it_filed() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let h = http::handler(&s);
        let hit = hive_tasks::LimitHit {
            setting: "compute.max_hours_per_day".into(),
            limit: 24,
            used: 20,
            asks: 6,
            raise_to: 26,
        };
        let mut ids = Vec::new();
        for reason in ["first", "second", "third"] {
            let r = hive_tasks::request_compute(&s.store, "one", "one-lead", "small", 6, reason)
                .unwrap();
            hive_tasks::not_rented(&s.store, &r.id, &hit, "hive").unwrap();
            ids.push(r.id);
        }
        let refile = |body: &str| {
            http::additions_request(h.clone(), "POST", "/api/v1/compute/refile-today", body)
        };
        let (status, result) = refile(r#"{"ids":"CR-001"}"#);
        assert_eq!(status, 400, "{result:?}");
        let (status, result) = refile(&json!({"ids": [ids[0], ids[2]]}).to_string());
        assert_eq!(status, 200, "{result:?}");
        assert_eq!(
            result["filed"].as_array().map(Vec::len),
            Some(2),
            "{result:?}"
        );
        assert_eq!(result["failed"], json!([]));
        // Newest first, each new request beside the refused one it stands for.
        assert_eq!(result["requests"][0]["from"], ids[2]);
        assert_eq!(result["requests"][1]["from"], ids[0]);
        assert_eq!(result["requests"][1]["request"]["hours"], 6);
        assert_eq!(result["requests"][1]["request"]["requested_by"], "human");
        assert_eq!(result["requests"][1]["request"]["status"], "approved");
        assert_eq!(result["filed"][1], result["requests"][1]["request"]["id"]);
        // The one the offer did not list still waits for its own answer.
        assert!(
            hive_tasks::open_limit_hit(&s.store, &ids[1])
                .unwrap()
                .is_some()
        );
        let (_, listed) = http::additions_request(h.clone(), "GET", "/api/v1/compute", "");
        assert_eq!(listed["refused_today"], json!([ids[1]]));
        // No ids: every request refused today.
        let (status, result) = refile("{}");
        assert_eq!(status, 200, "{result:?}");
        assert_eq!(result["requests"][0]["from"], ids[1]);
    }

    /// TASK-184 item h: while the daemon runs another build, the owner's rental that passes a
    /// limit - or any rental while a limit is `none` - is refused before it is filed: an older
    /// daemon fails it with "cap: ..." or reads `none` as 0. One within numeric limits is filed.
    #[test]
    fn a_rental_past_a_limit_waits_for_the_daemon_of_this_build() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        for (k, v) in [
            ("compute.auto_approve", "1"),
            ("compute.max_vms", "5"),
            ("compute.max_hours_per_day", "4"),
        ] {
            s.store.set_setting("human", k, v).unwrap();
        }
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO meta (key, value) VALUES ('daemon', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [json!({"pid": 4242, "at": "2026-11-27T07:00:00Z", "version": "v0.0.1-older", "revision": "0123456789abcdef0123456789abcdef01234567"}).to_string()],
            )
            .unwrap();
        let h = http::handler(&s);
        let ask = |hours: u32| {
            http::additions_request(
                h.clone(),
                "POST",
                "/api/v1/compute/executors",
                &json!({"mode": "request", "project": "one", "size": "small", "hours": hours, "reason": "mine"}).to_string(),
            )
        };
        let (status, result) = ask(6);
        assert_eq!(status, 409, "{result:?}");
        assert_eq!(result["error"], "The daemon must run this build first");
        let why = result["why"].as_str().unwrap_or("");
        assert!(why.contains("The daemon runs v0.0.1-older"), "{why}");
        assert!(why.contains("Nothing was filed"), "{why}");
        assert!(
            hive_tasks::list_compute(&s.store, "", "")
                .unwrap()
                .is_empty()
        );
        let (status, result) = ask(2);
        assert_eq!(status, 201, "within the limits: {result:?}");
        s.store
            .set_setting("human", "compute.max_vms", "none")
            .unwrap();
        let (status, result) = ask(1);
        assert_eq!(status, 409, "a limit of none: {result:?}");
        assert!(
            result["why"].as_str().unwrap_or("").contains("none as 0"),
            "{result:?}"
        );
        // The owner's other rentals past a limit wait for the same build: Rent it anyway,
        // Approve, Rent them now - and nothing of theirs is written.
        s.store
            .set_setting("human", "compute.max_vms", "5")
            .unwrap();
        let refused =
            hive_tasks::request_compute(&s.store, "one", "one-lead", "small", 3, "big").unwrap();
        let hit = hive_tasks::get_caps(&s.store)
            .unwrap()
            .limit_hit(3)
            .unwrap();
        hive_tasks::not_rented(&s.store, &refused.id, &hit, "hive").unwrap();
        s.store
            .set_setting("human", "compute.auto_approve", "0")
            .unwrap();
        let pending =
            hive_tasks::request_compute(&s.store, "one", "one-lead", "small", 3, "more").unwrap();
        assert_eq!(pending.status, "pending");
        for (path, body) in [
            (format!("/api/v1/compute/{}/rent", refused.id), "{}"),
            (
                format!("/api/v1/compute/{}/approve", pending.id),
                r#"{"words":"go"}"#,
            ),
            ("/api/v1/compute/refile-today".to_string(), "{}"),
        ] {
            let (status, result) = http::additions_request(h.clone(), "POST", &path, body);
            assert_eq!(status, 409, "{path}: {result:?}");
            assert_eq!(
                result["error"], "The daemon must run this build first",
                "{path}"
            );
        }
        assert!(
            hive_tasks::open_limit_hit(&s.store, &refused.id)
                .unwrap()
                .is_some()
        );
        assert_eq!(
            hive_tasks::get_compute(&s.store, &pending.id)
                .unwrap()
                .status,
            "pending"
        );
        // The daemon on this build: Rent it anyway goes through.
        s.conn()
            .unwrap()
            .execute(
                "UPDATE meta SET value = ? WHERE key = 'daemon'",
                [json!({"pid": 4242, "at": "2026-11-27T07:00:00Z", "version": hive_cli::version(), "revision": hive_cli::revision()}).to_string()],
            )
            .unwrap();
        let (status, result) = http::additions_request(
            h.clone(),
            "POST",
            &format!("/api/v1/compute/{}/rent", refused.id),
            "{}",
        );
        assert_eq!(status, 201, "{result:?}");
    }

    /// TASK-184 (PR 314 review item 2a): the owner's request from the console that auto-approve
    /// took under the limits is the owner's call too, so a limit filled before the worker's pass
    /// does not leave it not rented.
    #[test]
    fn the_owners_console_rental_under_the_limits_is_the_owners_call() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        for (k, v) in [
            ("compute.auto_approve", "1"),
            ("compute.max_vms", "none"),
            ("compute.max_hours_per_day", "24"),
        ] {
            s.store.set_setting("human", k, v).unwrap();
        }
        let h = http::handler(&s);
        let (status, result) = http::additions_request(
            h,
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"request","project":"one","size":"small","hours":2,"reason":"mine"}"#,
        );
        assert_eq!(status, 201, "{result:?}");
        let id = result["request"]["id"].as_str().unwrap();
        let got = hive_tasks::get_compute(&s.store, id).unwrap();
        assert_eq!(got.status, "approved");
        assert!(hive_tasks::owners_call(&got), "{got:?}");
    }

    #[test]
    fn an_old_failed_request_reads_its_reason_from_the_daemon_finding() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let h = http::handler(&s);
        let (status, made) = http::additions_request(
            h.clone(),
            "POST",
            "/api/v1/compute/executors",
            r#"{"mode":"request","project":"one","size":"small","hours":1,"reason":"x"}"#,
        );
        assert_eq!(status, 201, "{made:?}");
        let id = made["request"]["id"].as_str().unwrap().to_string();
        hive_tasks::set_compute_status(&s, &id, "failed", "", "daemon").unwrap();
        // A failed request is a past one: the Machines page reads it from a page of those.
        let reason = |h: &Handler| {
            let (_, listed) =
                http::additions_request(h.clone(), "GET", "/api/v1/compute?past=1", "");
            listed["requests"][0]["note"]
                .as_str()
                .unwrap_or("?")
                .to_string()
        };
        assert_eq!(reason(&h), "", "no note and no finding");
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO posts (id, project, area, thread, kind, agent, date, summary, body, created_at) \
                 VALUES ('p1', 'one', 'runner', 'compute', 'finding', 'daemon', '2026-11-01T00:00:00Z', ?, '', '2026-11-01T00:00:00Z')",
                [format!("compute {id} failed: pairing did not complete")],
            )
            .unwrap();
        assert_eq!(reason(&h), "pairing did not complete");
        hive_tasks::note_compute(&s, &id, "its own note").unwrap();
        assert_eq!(reason(&h), "its own note", "a kept note wins");
    }
}
