use crate::util::{
    Row, event_at, exec1, fail, git_check, json_map, must_one, must_rows, plus_minutes,
    setting_int, slugify, trunc,
};
use anyhow::{Result, anyhow};
use regex::Regex;
use rusqlite::ToSql;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::sync::{LazyLock, RwLock};
use std::time::{Duration, Instant};

pub(crate) const LOCAL_EXECUTOR: &str = "local";
pub(crate) const UNREACHABLE_AFTER: i32 = 3;
/// The longest an unreachable hand waits between the daemon's probes: the
/// minute `note_executor_run` sets, doubled per failed probe, up to this.
/// hands-cr-062 went unreachable after three refused connections inside one
/// CGNAT burst (2026-11-05) and stayed so with `next_probe_at` long past,
/// because nothing probed an unreachable hand and the daemon places work on
/// active ones only; a blip of seconds retired a machine until a human ran
/// `hive executor probe`.
pub(crate) const UNREACHABLE_BACKOFF_MAX_MINS: i32 = 30;
#[cfg(not(test))]
const SSH_CONNECT_PAUSE: Duration = hive_hand_core::transport::SSH_CONNECT_PAUSE;
#[cfg(test)]
const SSH_CONNECT_PAUSE: Duration = Duration::from_millis(1);
pub(crate) use hive_hand_core::hands::REMOTE_EXIT_TIMEOUT;
pub(crate) const NATIVE_LOGIN_PROMPT: &str =
    "Reply with exactly one line and run no command: SUMMARY: ok";
pub(crate) const LOGIN_CHECK_MINUTES: i32 = 2;
pub(crate) const LOGIN_EXPIRY_WARN: i32 = 7;
pub(crate) const GITHUB_API: &str = "https://api.github.com";

static EXECUTOR_STATUSES: &[&str] = &["active", "drained", "unreachable"];
pub(crate) static LOGIN_BACKOFF_MINS: [i32; 2] = [15, 360];
/// A drained hand that was never active since it was registered: no `executor.drained` event
/// (owner drain, error drain or login drain) names it since its `created_at`. Its first passing
/// probe activates it whoever probes, so a hand from `hive executor add`, the console's Register
/// tab or a pair whose first probe met a still-booting host needs no human probe; a hand drained
/// after errors or by the owner still does.
pub(crate) const NEVER_ACTIVE_SQL: &str = "(status = 'drained' AND NOT EXISTS (SELECT 1 FROM events e WHERE e.action = 'executor.drained' AND e.subject = executors.name AND e.at >= executors.created_at))";
static LOGIN_FAULT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(^|\n)not logged in:|not_logged_in|re-?authenticat|not logged in|authenticat|unauthori[sz]ed|\b401\b|Copilot Requests|log ?in").unwrap()
});
static TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(github_pat_|gho_|ghu_|ghp_|ghs_|ghr_)[A-Za-z0-9_]+").unwrap());
static JOB_DIR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9._-]+$").unwrap());
static EXPIRY_DATE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d{4}-\d{2}-\d{2})").unwrap());
/// The closing line of a harness run that spent a budget of its own, with the
/// number of model calls the provider answered before it stopped.
static STOPPED_AFTER_CALLS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"SUMMARY: harness stopped: (?:step_limit|time_limit|cost_limit|format_error) after (\d+) model calls",
    )
    .unwrap()
});

#[derive(Debug, Clone)]
pub struct ExecutorFault {
    pub msg: String,
}
impl std::fmt::Display for ExecutorFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.msg)
    }
}
impl std::error::Error for ExecutorFault {}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExecutorUnfit {
    pub msg: String,
    pub tool: String,
    pub project: String,
    pub detail: String,
}
impl std::fmt::Display for ExecutorUnfit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.msg)
    }
}
impl std::error::Error for ExecutorUnfit {}

fn is_nil(r: &Row) -> bool {
    r.0.is_empty()
}

fn py_repr(s: &str) -> String {
    format!("{:?}", s)
}

fn words_joined(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn login_fault(text: &str) -> bool {
    LOGIN_FAULT_RE.is_match(text)
}

pub(crate) fn redact_tokens(text: &str) -> String {
    TOKEN_RE.replace_all(text, "[redacted]").to_string()
}

pub(crate) fn fault_line(text: &str, limit: usize) -> String {
    let lines = text
        .split('\n')
        .map(words_joined)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>();
    for l in &lines {
        if login_fault(l) {
            return cut(&redact_tokens(l), limit);
        }
    }
    lines
        .first()
        .map(|l| cut(&redact_tokens(l), limit))
        .unwrap_or_default()
}

pub(crate) fn cut(s: &str, n: usize) -> String {
    let mut chars = s.chars();
    let out = chars.by_ref().take(n).collect::<String>();
    if chars.next().is_some() {
        out
    } else {
        s.to_string()
    }
}

pub(crate) fn normalize_projects(text: &str) -> String {
    let raw = text.trim();
    if raw.is_empty() || raw == "*" || raw == "all" {
        return "*".to_string();
    }
    let mut set = BTreeSet::new();
    for p in raw.split(',') {
        if !p.trim().is_empty() {
            let s = slugify(p, 40);
            if !s.is_empty() {
                set.insert(s);
            }
        }
    }
    set.into_iter().collect::<Vec<_>>().join(",")
}

#[allow(dead_code)]
pub(crate) fn executor_allows(r: &Row, slug: &str) -> bool {
    let projects = if is_nil(r) || r.str("projects").is_empty() {
        "*".to_string()
    } else {
        r.str("projects")
    };
    projects == "*" || projects.split(',').any(|x| x == slug)
}

#[allow(dead_code)]
pub(crate) fn executor_projects(r: &Row) -> Vec<String> {
    if is_nil(r) || r.str("projects").is_empty() || r.str("projects") == "*" {
        return Vec::new();
    }
    r.str("projects")
        .split(',')
        .map(ToOwned::to_owned)
        .collect()
}

pub(crate) fn local_executor_row(s: &hive_store::Store) -> Row {
    // The machine's slots plus one the load governor only ever lends to the
    // owner's work (the express lane, daemon.rs): the governor trims the
    // rest to the machine's capacity every tick. 0 keeps the machine idle.
    let slots = crate::capacity::local_slots(s).max(0);
    let workers = if slots > 0 { slots + 1 } else { 0 };
    let reserved = s.setting("machine.reserve", "") == "on";
    let mut r = Row::new();
    for (k, v) in [
        ("name", json!(LOCAL_EXECUTOR)),
        ("kind", json!("local")),
        ("address", json!("")),
        ("workdir", json!("")),
        ("workers", json!(workers as i64)),
        ("projects", json!("*")),
        ("status", json!("active")),
        ("last_probe_at", json!("")),
        ("probe_note", json!("this machine")),
        ("errors", json!(0_i64)),
        ("backoff_minutes", json!(0_i64)),
        ("next_probe_at", json!("")),
        ("runs_done", json!(0_i64)),
        ("runs_failed", json!(0_i64)),
        ("created_at", json!("")),
        ("created_by", json!("")),
        ("os", json!(hive_store::needs::this_os())),
        ("arch", json!(hive_store::needs::this_arch())),
        ("labels", json!(local_labels(s))),
        ("reserved", json!(i64::from(reserved))),
    ] {
        r.insert(k, v);
    }
    r
}

pub(crate) use hive_hand_core::machine::{FOUND_LABELS, found_labels};

/// The labels of this machine: what it finds on itself plus the setting
/// `machine.labels`, canonical and without repeats.
pub(crate) fn local_labels(s: &hive_store::Store) -> String {
    let typed = s.setting("machine.labels", "");
    hive_store::needs::join(&hive_store::needs::stored(&format!(
        "{},{typed}",
        found_labels().join(",")
    )))
}

/// The labels of a hand after a probe: the words it found on itself replace
/// the FOUND_LABELS of the stored list, the owner's words stay.
pub(crate) fn merge_found_labels(stored: &str, found: &str) -> String {
    let mut words: Vec<String> = hive_store::needs::stored(stored)
        .into_iter()
        .filter(|w| !FOUND_LABELS.contains(&w.as_str()))
        .collect();
    for w in hive_store::needs::stored(found) {
        if FOUND_LABELS.contains(&w.as_str()) && !words.contains(&w) {
            words.push(w);
        }
    }
    hive_store::needs::join(&words)
}

/// What a machine offers (needs.rs): its OS and architecture words and its
/// labels. Hands paired before their probe reported an OS are Linux, the
/// only platform `hive pair` takes.
pub(crate) fn caps(r: &Row) -> BTreeSet<String> {
    machine_caps(
        &r.str("kind"),
        &r.str("os"),
        &r.str("arch"),
        &r.str("labels"),
    )
}

/// The words a machine offers from its stored columns, for the hub as well
/// as the lease: a hand paired before its probe recorded an OS counts as
/// Linux, the only system `hive pair` accepts.
pub fn machine_caps(kind: &str, os: &str, arch: &str, labels: &str) -> BTreeSet<String> {
    let os = if os.is_empty() && kind == "ssh" {
        "linux"
    } else {
        os
    };
    hive_store::needs::caps_of(os, arch, labels)
}

/// Whether the machine takes only the jobs that need something it offers.
pub(crate) fn reserved(r: &Row) -> bool {
    r.int("reserved") != 0
}

/// `caps` as one line for a listing: `macos arm64 xcode docker`, with
/// `(reserved)` when the machine is kept for the work that needs it.
pub(crate) fn caps_text(r: &Row) -> String {
    machine_offers(
        &r.str("kind"),
        &r.str("os"),
        &r.str("arch"),
        &r.str("labels"),
        reserved(r),
    )
}

/// What a machine offers as one line, from its stored columns: OS and
/// architecture first, then its labels, then `(reserved)`; `-` when nothing
/// is known. The hub's Machines page and `hive executor list` share it.
pub fn machine_offers(kind: &str, os: &str, arch: &str, labels: &str, reserved: bool) -> String {
    let mut words: Vec<String> = machine_caps(kind, os, arch, labels).into_iter().collect();
    // OS and architecture first, the labels after them.
    words.sort_by_key(|w| {
        (
            !hive_store::needs::OS_WORDS.contains(&w.as_str()),
            !hive_store::needs::ARCH_WORDS.contains(&w.as_str()),
            w.clone(),
        )
    });
    if reserved {
        words.push("(reserved)".to_string());
    }
    if words.is_empty() {
        "-".to_string()
    } else {
        words.join(" ")
    }
}

/// What this machine offers, for the hub: its OS and architecture words,
/// its labels (found and typed), and whether it is reserved.
pub struct LocalMachine {
    pub os: String,
    pub arch: String,
    pub labels: String,
    pub reserved: bool,
}

pub fn local_machine(s: &hive_store::Store) -> LocalMachine {
    let r = local_executor_row(s);
    LocalMachine {
        os: r.str("os"),
        arch: r.str("arch"),
        labels: r.str("labels"),
        reserved: reserved(&r),
    }
}

/// Sets the owner's labels of a hand (`hive executor label NAME a,b` or
/// `+a -b`): a list replaces them, signed words add and remove. The words
/// the hand finds on itself (FOUND_LABELS) are kept as found.
pub(crate) fn set_labels(
    s: &hive_store::Store,
    now: &str,
    name: &str,
    change: &str,
    actor: &str,
) -> Result<String> {
    if name == LOCAL_EXECUTOR {
        return Err(fail(
            2,
            "this machine's labels are the setting machine.labels (hive settings set machine.labels a,b); xcode and docker it finds on its own",
        )
        .into());
    }
    let r = executor_row(s, name);
    if is_nil(&r) {
        return Err(fail(2, format!("No executor {name}")).into());
    }
    let signed = change
        .split([',', ' '])
        .filter(|w| !w.is_empty())
        .all(|w| w.starts_with('+') || w.starts_with('-'));
    let mut words: Vec<String> = hive_store::needs::stored(&r.str("labels"));
    if signed && !change.trim().is_empty() {
        for raw in change.split([',', ' ']).filter(|w| !w.is_empty()) {
            let (add, rest) = (raw.starts_with('+'), &raw[1..]);
            let Some(w) = hive_store::needs::word(rest).map_err(|e| fail(2, e))? else {
                continue;
            };
            if add {
                if !words.contains(&w) {
                    words.push(w);
                }
            } else {
                words.retain(|x| *x != w);
            }
        }
    } else {
        let found: Vec<String> = words
            .iter()
            .filter(|w| FOUND_LABELS.contains(&w.as_str()))
            .cloned()
            .collect();
        words = hive_store::needs::parse(change).map_err(|e| fail(2, e))?;
        for w in found {
            if !words.contains(&w) {
                words.push(w);
            }
        }
    }
    let labels = hive_store::needs::join(&words);
    let conn = s.conn().unwrap();
    exec1(
        &conn,
        "UPDATE executors SET labels = ? WHERE name = ?",
        &[&labels, &name],
    );
    event_at(
        &conn,
        now,
        actor,
        "executor.labels",
        name,
        json!({"labels": labels}),
    );
    Ok(labels)
}

/// Keeps a hand for the jobs that need something it offers (`hive executor
/// reserve NAME`), or lets it take any job again (`--off`).
pub(crate) fn set_reserved(
    s: &hive_store::Store,
    now: &str,
    name: &str,
    on: bool,
    actor: &str,
) -> Result<()> {
    if name == LOCAL_EXECUTOR {
        return Err(fail(
            2,
            "this machine is reserved by the setting machine.reserve (hive settings set machine.reserve on)",
        )
        .into());
    }
    let r = executor_row(s, name);
    if is_nil(&r) {
        return Err(fail(2, format!("No executor {name}")).into());
    }
    let conn = s.conn().unwrap();
    exec1(
        &conn,
        "UPDATE executors SET reserved = ? WHERE name = ?",
        &[&i64::from(on), &name],
    );
    event_at(
        &conn,
        now,
        actor,
        "executor.reserve",
        name,
        json!({"reserved": on}),
    );
    Ok(())
}

pub(crate) fn executor_rows(s: &hive_store::Store, include_local: bool) -> Vec<Row> {
    let conn = s.conn().unwrap();
    let rows = must_rows(
        &conn,
        "SELECT * FROM executors WHERE status != 'removed' ORDER BY name",
        &[],
    );
    let rows = rows
        .into_iter()
        .map(|mut r| {
            crate::dial::mark_row(s, &mut r);
            r
        })
        .collect::<Vec<_>>();
    if include_local {
        let mut out = vec![local_executor_row(s)];
        out.extend(rows);
        out
    } else {
        rows
    }
}

pub(crate) fn executor_row(s: &hive_store::Store, name: &str) -> Row {
    if name.is_empty() || name == LOCAL_EXECUTOR {
        return local_executor_row(s);
    }
    let conn = s.conn().unwrap();
    let mut r = must_one(
        &conn,
        "SELECT * FROM executors WHERE name = ? AND status != 'removed'",
        &[&name],
    );
    crate::dial::mark_row(s, &mut r);
    r
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn add_executor(
    s: &hive_store::Store,
    now: &str,
    name: &str,
    address: &str,
    workdir: &str,
    workers: i32,
    projects: &str,
    created_by: &str,
) -> Result<Row> {
    let name = slugify(name, 40);
    if name.is_empty() || name == LOCAL_EXECUTOR || name == "x" {
        return Err(fail(
            2,
            format!(
                "Executor name must be lowercase words with dashes and not {}",
                py_repr(LOCAL_EXECUTOR)
            ),
        )
        .into());
    }
    parse_ssh_address(address)?;
    let workdir_trimmed = workdir.trim();
    if !workdir_trimmed.starts_with('/') || workdir_trimmed.split('/').any(|p| p == "..") {
        return Err(fail(
            2,
            "--workdir must be an absolute path on the executor (e.g. /srv/hive)",
        )
        .into());
    }
    if !is_nil(&executor_row(s, &name)) {
        return Err(fail(2, format!("Executor {name} already exists")).into());
    }
    if workers < 1 {
        return Err(fail(2, "--workers must be at least 1").into());
    }
    let mut wd = workdir_trimmed.trim_end_matches('/').to_string();
    if wd.is_empty() {
        wd = "/".to_string();
    }
    let normalized = normalize_projects(projects);
    let conn = s.conn().unwrap();
    let removed = must_one(
        &conn,
        "SELECT 1 FROM executors WHERE name = ? AND status = 'removed'",
        &[&name],
    );
    if !is_nil(&removed) {
        let args: [&dyn ToSql; 7] = [
            &address.trim(),
            &wd,
            &workers,
            &normalized,
            &now,
            &created_by,
            &name,
        ];
        exec1(
            &conn,
            "UPDATE executors SET kind = 'ssh', address = ?, workdir = ?, workers = ?, projects = ?, status = 'drained', created_at = ?, created_by = ?, last_probe_at = '', probe_note = '', next_probe_at = '' WHERE name = ?",
            &args,
        );
    } else {
        let args: [&dyn ToSql; 7] = [
            &name,
            &address.trim(),
            &wd,
            &workers,
            &normalized,
            &now,
            &created_by,
        ];
        exec1(
            &conn,
            "INSERT INTO executors (name, kind, address, workdir, workers, projects, status, created_at, created_by) VALUES (?, 'ssh', ?, ?, ?, ?, 'drained', ?, ?)",
            &args,
        );
    }
    event_at(
        &conn,
        now,
        created_by,
        "executor.add",
        &name,
        json!({"address": address, "workdir": workdir, "workers": workers, "projects": normalized}),
    );
    Ok(executor_row(s, &name))
}

/// The event a run writes against its machine (subject: the executor name;
/// detail: `job`, `run`, `clone`) when the run's commits could not be fetched
/// from it, neither by `git fetch ssh://` nor as a bundle, and the clone was
/// kept there (TASK-133).
pub(crate) const FETCH_FAILED_EVENT: &str = "executor.fetch-failed";
/// The event that says a fetch from the machine worked again after a
/// [`FETCH_FAILED_EVENT`].
pub(crate) const FETCH_OK_EVENT: &str = "executor.fetch-ok";

/// Whether the brain has seen a fetch from `name` fail and nothing since
/// says it is fixed: a later fetch from it that worked
/// ([`FETCH_OK_EVENT`]), the daemon lifting the mark once nothing is kept
/// there ([`FETCH_RETRY_EVENT`]), the owner activating it, or a re-pairing that
/// refreshed its hand. Such a machine takes no run that changes code - its
/// commits could not come back (TASK-133; 34 runs on rented machines failed
/// that way between 2026-11-01 and 2026-11-26).
pub(crate) fn fetch_broken(s: &hive_store::Store, name: &str) -> bool {
    if name.is_empty() || name == LOCAL_EXECUTOR {
        return false;
    }
    let Ok(conn) = s.conn() else {
        return false;
    };
    let last = must_one(
        &conn,
        "SELECT action FROM events WHERE subject = ? AND action IN (?, ?, ?, 'executor.active', 'executor.update') ORDER BY seq DESC LIMIT 1",
        &[
            &name,
            &FETCH_FAILED_EVENT,
            &FETCH_OK_EVENT,
            &FETCH_RETRY_EVENT,
        ],
    );
    last.str("action") == FETCH_FAILED_EVENT
}

/// Whether the fetch mark on `name` came after the daemon already lifted one
/// ([`FETCH_RETRY_EVENT`]) with no fetch working, no activation and no
/// re-pairing in between: the run the lift let in failed to fetch the same
/// way, so the fault is the machine's and lifting again would only strand
/// one more run there (TASK-138, review of PR 283 item 1). Such a mark stays
/// until a fetch from the machine works or the owner activates it.
pub(crate) fn mark_follows_retry(s: &hive_store::Store, name: &str) -> bool {
    if !fetch_broken(s, name) {
        return false;
    }
    let Ok(conn) = s.conn() else {
        return false;
    };
    // fetch_broken: the last of these events is a fetch-failed; the last
    // event that ended an earlier mark says how that one ended.
    let last = must_one(
        &conn,
        "SELECT action FROM events WHERE subject = ? AND action IN (?, ?, 'executor.active', 'executor.update') ORDER BY seq DESC LIMIT 1",
        &[&name, &FETCH_OK_EVENT, &FETCH_RETRY_EVENT],
    );
    last.str("action") == FETCH_RETRY_EVENT
}

/// Writes down that a fetch from `name` worked, when it was marked broken or
/// the daemon lifted its mark ([`FETCH_RETRY_EVENT`]) and nothing has said
/// since that a fetch from it works. Before, the good fetch of the run the
/// lift let in wrote nothing (the machine was no longer marked), so the lift
/// stayed the last word: any later mark found it, counted as following a
/// retry ([`mark_follows_retry`]) and was never lifted again - a paired
/// machine took no code run until a hand activated it (review of PR 286
/// item 1).
pub(crate) fn note_fetch_ok(s: &hive_store::Store, name: &str, now: &str, job: &str) {
    if name.is_empty() || name == LOCAL_EXECUTOR {
        return;
    }
    let Ok(conn) = s.conn() else {
        return;
    };
    let last = must_one(
        &conn,
        "SELECT action FROM events WHERE subject = ? AND action IN (?, ?, ?, 'executor.active', 'executor.update') ORDER BY seq DESC LIMIT 1",
        &[
            &name,
            &FETCH_FAILED_EVENT,
            &FETCH_OK_EVENT,
            &FETCH_RETRY_EVENT,
        ],
    )
    .str("action");
    if last != FETCH_FAILED_EVENT && last != FETCH_RETRY_EVENT {
        return;
    }
    event_at(
        &conn,
        now,
        "runner",
        FETCH_OK_EVENT,
        name,
        json!({"job": job}),
    );
}

/// The event that says a kept clone is gone from the machine (subject: the
/// executor; detail: `job`, `why` - `fetched` when its commits came back to
/// the brain, `closed` when its job was done or cancelled): the clone no
/// longer holds work only the machine has (TASK-138).
pub(crate) const KEPT_GONE_EVENT: &str = "executor.kept-gone";
/// The event the daemon writes each time it tries to fetch the kept clones
/// of a machine marked by [`FETCH_FAILED_EVENT`] (subject: the executor;
/// detail: `ok`, `note`): the fetch probe that gives a flagged machine its
/// way back without a hand (TASK-138 item 2).
pub(crate) const FETCH_PROBE_EVENT: &str = "executor.fetch-probe";
/// The event that lifts a fetch mark when the machine holds no kept clone
/// any more (each was fetched, or removed with its closed job): there is
/// nothing left to fetch as a probe, so the next run that changes code there
/// is the test - if its fetch fails, its clone is kept and the machine marked
/// again (TASK-138 item 2).
pub(crate) const FETCH_RETRY_EVENT: &str = "executor.fetch-retry";
/// How often the daemon tries the kept clones of one machine again.
pub(crate) const KEPT_FETCH_MINUTES: i64 = 15;

/// A clone kept on a machine because its run's commits could not be fetched.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct KeptClone {
    pub(crate) job: String,
    pub(crate) run: String,
    /// When the fetch failed.
    pub(crate) at: String,
    /// The job's status now (empty when the job is gone from the store).
    pub(crate) job_status: String,
}

/// Every clone on `name` whose commits could not be fetched and that is not
/// gone from the machine yet ([`KEPT_GONE_EVENT`]), oldest first, one per
/// job, whatever its job's status.
pub(crate) fn kept_left(s: &hive_store::Store, name: &str) -> Vec<KeptClone> {
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    must_rows(
        &conn,
        "SELECT k.job, k.at, \
                (SELECT json_extract(f.detail, '$.run') FROM events f WHERE f.seq = k.seq) AS run, \
                COALESCE((SELECT j.status FROM jobs j WHERE j.id = k.job), '') AS job_status \
         FROM (SELECT json_extract(e.detail, '$.job') AS job, MAX(e.seq) AS seq, MAX(e.at) AS at \
               FROM events e WHERE e.action = ? AND e.subject = ? AND json_valid(e.detail) \
               GROUP BY json_extract(e.detail, '$.job')) k \
         WHERE k.job IS NOT NULL AND k.job != '' \
           AND NOT EXISTS (SELECT 1 FROM events g WHERE g.action = ? AND g.subject = ? AND json_valid(g.detail) \
                             AND json_extract(g.detail, '$.job') = k.job AND g.seq > k.seq) \
         ORDER BY k.at, k.job",
        &[&FETCH_FAILED_EVENT, &name, &KEPT_GONE_EVENT, &name],
    )
    .iter()
    .map(|r| KeptClone {
        job: r.str("job"),
        run: r.str("run"),
        at: r.str("at"),
        job_status: r.str("job_status"),
    })
    .collect()
}

/// The clones kept on `name` that hold work only the machine has: those of
/// [`kept_left`] whose job has not landed since.
pub(crate) fn kept_work(s: &hive_store::Store, name: &str) -> Vec<KeptClone> {
    kept_left(s, name)
        .into_iter()
        .filter(|k| k.job_status != "done")
        .collect()
}

/// The jobs whose clones are kept on `name` ([`kept_work`]): the probe's
/// sweep and its stale-key check leave them be.
pub(crate) fn kept_clones(s: &hive_store::Store, name: &str) -> BTreeSet<String> {
    kept_work(s, name).into_iter().map(|k| k.job).collect()
}

/// Whether a fetch probe of `name` already brought the commits of the kept
/// clone `k` back (its `executor.fetch-probe` is ok and names the job), after
/// the clone was kept: the clone stayed only because removing it failed, so
/// losing it later loses nothing.
pub(crate) fn kept_fetched_before(s: &hive_store::Store, name: &str, k: &KeptClone) -> bool {
    let Ok(conn) = s.conn() else {
        return false;
    };
    must_one(
        &conn,
        "SELECT COUNT(*) AS n FROM events WHERE action = ? AND subject = ? AND at >= ? AND json_valid(detail) AND json_extract(detail, '$.ok') AND substr(json_extract(detail, '$.note'), 1, ?) = ?",
        &[
            &FETCH_PROBE_EVENT,
            &name,
            &k.at,
            &((k.job.len() + 2) as i64),
            &format!("{}: ", k.job),
        ],
    )
    .int("n")
        > 0
}

/// When the daemon tried the kept clones of `name` last, and what it found
/// (empty when it never did).
pub(crate) fn last_fetch_probe(s: &hive_store::Store, name: &str) -> (String, String) {
    let Ok(conn) = s.conn() else {
        return (String::new(), String::new());
    };
    let r = must_one(
        &conn,
        "SELECT at, json_extract(detail, '$.note') AS note FROM events WHERE action = ? AND subject = ? AND json_valid(detail) ORDER BY seq DESC LIMIT 1",
        &[&FETCH_PROBE_EVENT, &name],
    );
    (r.str("at"), r.str("note"))
}

/// The line `hive executor list` shows for a machine whose fetch failed:
/// why it takes no code-changing run, what it still holds and when the
/// daemon tries again (TASK-138 item 2: the list showed nothing and the idle
/// reason read "no queued job"). Empty when the machine is not marked.
pub(crate) fn fetch_broken_line(s: &hive_store::Store, name: &str) -> String {
    if !fetch_broken(s, name) {
        return String::new();
    }
    let Ok(conn) = s.conn() else {
        return String::new();
    };
    let last = must_one(
        &conn,
        "SELECT at, json_extract(detail, '$.job') AS job FROM events WHERE action = ? AND subject = ? AND json_valid(detail) ORDER BY seq DESC LIMIT 1",
        &[&FETCH_FAILED_EVENT, &name],
    );
    let kept = kept_work(s, name);
    if kept_left(s, name).is_empty() {
        // Nothing kept there: no fetch probe can clear the mark, and no
        // code run goes there to fetch (review of PR 286 item 2).
        if mark_follows_retry(s, name) {
            let lift = must_one(
                &conn,
                "SELECT at FROM events WHERE action = ? AND subject = ? ORDER BY seq DESC LIMIT 1",
                &[&FETCH_RETRY_EVENT, &name],
            );
            return format!(
                "fetch FAILED at {} (job {}): it takes no run that changes code and stays marked: the daemon lifted an earlier mark at {} and the run it let in failed to fetch the same way, so the daemon does not lift it again; nothing is kept there to fetch, so only `hive executor activate {name}` (or pairing it again) lifts it",
                last.str("at"),
                last.str("job"),
                lift.str("at")
            );
        }
        return format!(
            "fetch FAILED at {} (job {}): it takes no run that changes code; nothing is kept there, so the daemon lifts the mark on its next pass and the next code run there tests the fetch (or `hive executor activate {name}`)",
            last.str("at"),
            last.str("job")
        );
    }
    let mut line = format!(
        "fetch FAILED at {} (job {}): it takes no run that changes code until a fetch from it works or `hive executor activate {name}`",
        last.str("at"),
        last.str("job")
    );
    if !kept.is_empty() {
        line.push_str(&format!(
            "; {} kept clone(s) hold commits only it has ({})",
            kept.len(),
            kept.iter()
                .map(|k| k.job.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
        let (at, note) = last_fetch_probe(s, name);
        if at.is_empty() {
            line.push_str("; the daemon tries to fetch them on its next pass");
        } else {
            line.push_str(&format!(
                "; last fetch try {at}: {note}; next after {}",
                plus_minutes(&at, KEPT_FETCH_MINUTES as f64)
            ));
        }
    }
    line
}

#[allow(dead_code)]
pub(crate) fn executor_running(s: &hive_store::Store, name: &str, now: &str) -> i32 {
    let horizon = plus_minutes(now, -f64::from(2 * setting_int(s, "minutes_per_job") + 15));
    let conn = s.conn().unwrap();
    let rows = crate::util::query_rows(
        &*conn,
        "SELECT id FROM runs WHERE status = 'running' AND executor = ? AND started_at > ?",
        &[&name, &horizon],
    )
    .unwrap_or_default();
    // A finished run whose end check waits only for this machine's verify
    // lock holds no slot (TASK-143 item 4): its worker is gone, and the
    // lock, not the slot, is what it waits for.
    let waiting = if name == LOCAL_EXECUTOR {
        crate::verify_lock::runs_waiting(&s.home)
    } else {
        Default::default()
    };
    rows.iter()
        .filter(|r| !waiting.contains(&r.str("id")))
        .count() as i32
}

#[allow(dead_code)]
pub(crate) fn executor_free_slots(s: &hive_store::Store, r: &Row, now: &str, inflight: i32) -> i32 {
    if r.str("status") != "active" {
        return 0;
    }
    let mut running = executor_running(s, &r.str("name"), now);
    if inflight > running {
        running = inflight;
    }
    (r.int("workers") - running).max(0)
}

#[allow(dead_code)]
pub(crate) fn pick_executor(s: &hive_store::Store, slug: &str, now: &str) -> Row {
    let mut best = Row::new();
    let mut best_running = 0;
    for r in executor_rows(s, false) {
        if r.str("status") != "active" || !executor_allows(&r, slug) {
            continue;
        }
        if executor_free_slots(s, &r, now, 0) <= 0 {
            continue;
        }
        let running = executor_running(s, &r.str("name"), now);
        if is_nil(&best)
            || running < best_running
            || (running == best_running && r.str("name") < best.str("name"))
        {
            best = r;
            best_running = running;
        }
    }
    if !is_nil(&best) {
        return best;
    }
    let local = local_executor_row(s);
    if executor_free_slots(s, &local, now, 0) > 0 {
        local
    } else {
        Row::new()
    }
}

pub(crate) fn set_executor_status(
    s: &hive_store::Store,
    now: &str,
    name: &str,
    status: &str,
    actor: &str,
    note: Option<&str>,
) -> Result<Row> {
    if name == LOCAL_EXECUTOR {
        return Err(fail(
            2,
            "The local executor is this machine; use `hive settings set workers N` to size it",
        )
        .into());
    }
    if !EXECUTOR_STATUSES.contains(&status) {
        return Err(fail(
            2,
            format!("Status must be one of: {}", EXECUTOR_STATUSES.join(", ")),
        )
        .into());
    }
    if is_nil(&executor_row(s, name)) {
        return Err(fail(2, format!("No executor {name}")).into());
    }
    let note_arg = note;
    let conn = s.conn().unwrap();
    let args: [&dyn ToSql; 7] = [
        &status, &note_arg, &status, &status, &status, &status, &name,
    ];
    exec1(
        &conn,
        "UPDATE executors SET status = ?, probe_note = COALESCE(?, probe_note), errors = CASE WHEN ? = 'active' THEN 0 ELSE errors END, backoff_minutes = CASE WHEN ? = 'active' THEN 0 ELSE backoff_minutes END, next_probe_at = CASE WHEN ? = 'active' THEN '' ELSE next_probe_at END, healed_at = CASE WHEN ? = 'active' THEN '' ELSE healed_at END WHERE name = ?",
        &args,
    );
    event_at(
        &conn,
        now,
        actor,
        &format!("executor.{status}"),
        name,
        note.map(|s| Value::String(s.to_string()))
            .unwrap_or_else(|| Value::String(String::new())),
    );
    Ok(executor_row(s, name))
}

pub(crate) fn note_executor_run(
    s: &hive_store::Store,
    now: &str,
    name: &str,
    status: &str,
    note: &str,
    transport_error: bool,
    fault: bool,
) {
    if name == LOCAL_EXECUTOR {
        return;
    }
    let r = executor_row(s, name);
    if is_nil(&r) {
        return;
    }
    let conn = s.conn().unwrap();
    if fault {
        let probe_note = trunc(&format!("fault: {note}"), 300);
        exec1(
            &conn,
            "UPDATE executors SET errors = errors + 1, probe_note = ?, status = CASE WHEN status = 'active' THEN 'drained' ELSE status END WHERE name = ?",
            &[&probe_note, &name],
        );
        event_at(
            &conn,
            now,
            "runner",
            "executor.drained",
            name,
            json!({"fault": trunc(note, 200)}),
        );
        if login_fault(note) {
            let next = plus_minutes(now, f64::from(LOGIN_BACKOFF_MINS[0]));
            exec1(
                &conn,
                "UPDATE executors SET backoff_minutes = ?, next_probe_at = ? WHERE name = ?",
                &[&LOGIN_BACKOFF_MINS[0], &next, &name],
            );
        }
        return;
    }
    if transport_error {
        let errs = r.int("errors") + 1;
        let failed = if status == "error" { 0 } else { 1 };
        if errs >= UNREACHABLE_AFTER && r.str("status") == "active" {
            let next = plus_minutes(now, 1.0);
            let probe_note = trunc(note, 200);
            let args: [&dyn ToSql; 5] = [&errs, &failed, &next, &probe_note, &name];
            exec1(
                &conn,
                "UPDATE executors SET errors = ?, runs_failed = runs_failed + ?, status = 'unreachable', backoff_minutes = 1, next_probe_at = ?, probe_note = ? WHERE name = ?",
                &args,
            );
            event_at(
                &conn,
                now,
                "runner",
                "executor.unreachable",
                name,
                json!({"errors": errs, "note": trunc(note, 200)}),
            );
        } else {
            exec1(
                &conn,
                "UPDATE executors SET errors = ?, runs_failed = runs_failed + ? WHERE name = ?",
                &[&errs, &failed, &name],
            );
        }
        return;
    }
    if status == "error" {
        return;
    }
    let done = i32::from(status == "done" || status == "dry-run");
    let failed = i32::from(done != 1 && status != "stale");
    exec1(
        &conn,
        "UPDATE executors SET errors = 0, runs_done = runs_done + ?, runs_failed = runs_failed + ? WHERE name = ?",
        &[&done, &failed, &name],
    );
}

/// The ssh command line for one hands verb on executor row `r`
/// ([`hive_hand_core::transport::ssh_command`] at its address).
pub(crate) fn ssh_command(r: &Row, args: &[String]) -> Result<Vec<String>> {
    hive_hand_core::transport::ssh_command(&r.str("address"), args)
}

// The lease path lives in the hand's core (ADR-070 step 1c); the brain
// drives a hand through these.
pub use hive_hand_core::transport::ExecutorUnreachable;
#[allow(unused_imports)]
pub(crate) use hive_hand_core::transport::{
    HAND_KIND, HandOverride, LOCAL_HAND, RUN_SSH, SSH_CONNECT_RETRIES, SSH_EXIT_UNREACH,
    SSH_OPTIONS, SSH_SHARED_PERSIST_SECONDS, SSH_SOCKET_DIR_MAX, SshRunner, TRANSPORT_LOCAL_HAND,
    TRANSPORT_SETTING, local_hand_binary, local_hand_runner, parse_probe, parse_ssh_address,
    restore_run_ssh, run_process, run_ssh_hook, set_local_hand, set_run_ssh, ssh_connect_failed,
    ssh_options, ssh_socket_dir, ssh_sockets_reset, tail,
};

/// One hands verb on a [`HAND_KIND`] row: [`hive_hand_core::transport::hand_run`]
/// with the row's workdir.
fn hand_run(
    cancel: &hive_bus::CancellationToken,
    r: &Row,
    args: &[String],
    stdin: &[u8],
    timeout: Duration,
) -> Result<(i32, String, String)> {
    hive_hand_core::transport::hand_run(cancel, &r.str("workdir"), args, stdin, timeout)
}

/// [`hive_hand_core::transport::run_ssh_connecting`] with this build's
/// first pause (a millisecond under test).
pub(crate) fn run_ssh_connecting(
    cancel: &hive_bus::CancellationToken,
    argv: &[String],
    stdin: &[u8],
    timeout: Duration,
) -> Result<(i32, String, String)> {
    hive_hand_core::transport::run_ssh_connecting_paused(
        cancel,
        argv,
        stdin,
        timeout,
        SSH_CONNECT_PAUSE,
    )
}

/// The executor row a run on `r` uses: the local executor's row turned
/// into a [`HAND_KIND`] row when `executor.transport` is `local-hand` and
/// the job is not one that works the store (`jobs::STORE_KINDS`: a hand has
/// a clone, not the store). Its workdir is `HIVE_HOME/hands`. Every other
/// row is returned unchanged.
pub(crate) fn transport_row(s: &hive_store::Store, r: Row, job_kind: &str) -> Row {
    if r.str("name") != LOCAL_EXECUTOR
        || s.setting(TRANSPORT_SETTING, "") != TRANSPORT_LOCAL_HAND
        || crate::jobs::STORE_KINDS.contains(&job_kind)
    {
        return r;
    }
    let mut r = r;
    r.insert("kind", json!(HAND_KIND));
    r.insert(
        "workdir",
        json!(
            std::path::Path::new(&s.home)
                .join("hands")
                .display()
                .to_string()
        ),
    );
    r
}

pub(crate) fn ssh_run(
    r: &Row,
    args: &[String],
    stdin: &[u8],
    timeout: Duration,
) -> Result<(i32, String, String)> {
    ssh_run_context(&hive_bus::CancellationToken::new(), r, args, stdin, timeout)
}

pub(crate) fn ssh_run_context(
    cancel: &hive_bus::CancellationToken,
    r: &Row,
    args: &[String],
    stdin: &[u8],
    timeout: Duration,
) -> Result<(i32, String, String)> {
    if r.str("kind") == HAND_KIND {
        return hand_run(cancel, r, args, stdin, timeout);
    }
    if r.str("kind") == crate::dial::DIAL_KIND {
        return crate::dial::dial_run(cancel, r, args, stdin, timeout);
    }
    let argv = ssh_command(r, args)?;
    let res = run_ssh_connecting(cancel, &argv, stdin, timeout);
    match res {
        Err(err) => {
            if cancel.is_cancelled() {
                return Err(err);
            }
            if err
                .downcast_ref::<std::io::Error>()
                .is_some_and(|ioe| ioe.kind() == std::io::ErrorKind::NotFound)
            {
                return Err(ExecutorUnreachable {
                    msg: "ssh is not installed on this machine".to_string(),
                }
                .into());
            }
            if err.to_string().contains("deadline exceeded") {
                let verb = args.first().map(String::as_str).unwrap_or("");
                return Err(ExecutorUnreachable {
                    msg: format!("ssh {verb} timed out after {}s", timeout.as_secs()),
                }
                .into());
            }
            Err(err)
        }
        Ok((rc, out, err_text)) => {
            if rc == SSH_EXIT_UNREACH {
                let mut msg = tail(err_text.trim(), 300);
                if msg.is_empty() {
                    msg = "ssh exit 255".to_string();
                }
                return Err(ExecutorUnreachable { msg }.into());
            }
            Ok((rc, out, err_text))
        }
    }
}

pub(crate) fn admin_ssh_command(
    address: &str,
    remote_command: &str,
    control_path: &str,
) -> Result<Vec<String>> {
    let (user, host, port) = parse_ssh_address(address)?;
    let mut cmd = vec!["ssh".to_string()];
    cmd.extend(ssh_options());
    if !control_path.is_empty() {
        cmd.extend(["-o".to_string(), format!("ControlPath={control_path}")]);
    }
    cmd.extend([
        "-p".to_string(),
        port.to_string(),
        format!("{user}@{host}"),
        remote_command.to_string(),
    ]);
    Ok(cmd)
}

pub(crate) fn admin_ssh_run(
    address: &str,
    remote_command: &str,
    stdin: &[u8],
    timeout: Duration,
    control_path: &str,
) -> Result<(i32, String, String)> {
    let argv = admin_ssh_command(address, remote_command, control_path)?;
    let cancel = hive_bus::CancellationToken::new();
    match run_ssh_connecting(&cancel, &argv, stdin, timeout) {
        Err(err) => {
            if err
                .downcast_ref::<std::io::Error>()
                .is_some_and(|ioe| ioe.kind() == std::io::ErrorKind::NotFound)
            {
                return Err(ExecutorUnreachable {
                    msg: "ssh is not installed on this machine".to_string(),
                }
                .into());
            }
            if err.to_string().contains("deadline exceeded") {
                let user = address.split('@').next().unwrap_or("");
                return Err(ExecutorUnreachable {
                    msg: format!("ssh to {user}@... timed out after {}s", timeout.as_secs()),
                }
                .into());
            }
            Err(err)
        }
        Ok((rc, out, err_text)) => {
            if rc == SSH_EXIT_UNREACH {
                let mut msg = tail(err_text.trim(), 300);
                if msg.is_empty() {
                    msg = "ssh exit 255".to_string();
                }
                return Err(ExecutorUnreachable { msg }.into());
            }
            Ok((rc, out, err_text))
        }
    }
}

/// How a hand's token lands: `hive harness login --with-token` as the
/// `hive` user, the token on stdin.
pub(crate) const LOGIN_COMMAND: &str =
    "sudo -n -u hive -H timeout 90 hive harness login --with-token";
/// `hive executor login NAME --remove`: forget the hand's stored login.
pub(crate) const REMOVE_LOGIN_COMMAND: &str =
    r#"sudo -n -u hive -H sh -c 'rm -f -- "$HOME/.hive/private/providers/copilot.json"'"#;

pub(crate) fn classify_token(token: &str) -> Result<String> {
    if token.is_empty() {
        return Err(fail(2, "no token on standard input; pipe it, e.g. `op read op://vault/item/field | hive executor login ...`").into());
    }
    if token.chars().any(char::is_whitespace) {
        return Err(fail(2, "the token must be one line with no whitespace inside").into());
    }
    if token.starts_with("github_pat_") {
        Ok("pat".to_string())
    } else if token.starts_with("gho_") {
        Ok("oauth".to_string())
    } else if token.starts_with("ghu_") {
        Ok("user".to_string())
    } else if token.starts_with("ghp_") {
        Err(fail(2, "a classic personal access token (ghp_) is rejected by the Copilot CLI; create a fine-grained token with the Copilot Requests permission (github_pat_)").into())
    } else {
        Err(fail(2, "unsupported token prefix; use a fine-grained token (github_pat_), device-flow token (gho_), or user-to-server token (ghu_)").into())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TokenFacts {
    pub ok: Option<bool>,
    pub user: String,
    pub expires: String,
    pub note: String,
}

pub(crate) fn github_api_base(api: &str) -> String {
    let mut v = api.to_string();
    if v.is_empty() {
        v = std::env::var("HIVE_GITHUB_API").unwrap_or_default();
    }
    if v.is_empty() {
        v = GITHUB_API.to_string();
    }
    v.trim_end_matches('/').to_string()
}

/// Carries every call to the GitHub API; tests point it at a fake transport.
/// (token, url) -> (status, lower-cased headers, body).
pub(crate) type GithubHttpFn =
    dyn Fn(&str, &str) -> Result<(u16, BTreeMap<String, String>, Vec<u8>)> + Send + Sync;
pub(crate) static GITHUB_HTTP: LazyLock<RwLock<Box<GithubHttpFn>>> =
    LazyLock::new(|| RwLock::new(Box::new(github_http_real)));

/// Swaps the GitHub transport, returning the previous one so a test can restore it.
#[cfg(test)]
pub(crate) fn set_github_http(f: Box<GithubHttpFn>) -> Box<GithubHttpFn> {
    std::mem::replace(&mut *GITHUB_HTTP.write().expect("github http poisoned"), f)
}

pub(crate) fn github_http_real(
    token: &str,
    url: &str,
) -> Result<(u16, BTreeMap<String, String>, Vec<u8>)> {
    static CLIENT: LazyLock<reqwest::blocking::Client> = LazyLock::new(|| {
        reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .expect("github http client")
    });
    let resp = CLIENT
        .get(url)
        .header("Authorization", format!("Bearer {token}"))
        .header("User-Agent", "hive")
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|e| anyhow!("Get \"{url}\": {}", redact_tokens(&e.to_string())))?;
    let status = resp.status().as_u16();
    let headers = resp
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_ascii_lowercase(),
                v.to_str().unwrap_or_default().to_string(),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let body = resp.bytes().map(|b| b.to_vec()).unwrap_or_default();
    Ok((status, headers, body))
}

fn github_get_full(token: &str, url: &str) -> Result<(u16, BTreeMap<String, String>, Vec<u8>)> {
    (GITHUB_HTTP.read().expect("github http poisoned"))(token, url)
}

#[allow(dead_code)]
pub(crate) fn github_get(token: &str, url: &str) -> Result<(u16, Vec<u8>)> {
    let (status, _, body) = github_get_full(token, url)?;
    Ok((status, body))
}

pub(crate) fn github_token_facts(token: &str, api: &str) -> TokenFacts {
    match github_get_full(token, &(github_api_base(api) + "/user")) {
        Err(err) => TokenFacts {
            note: format!(
                "GitHub not reached ({}); the token's validity is unknown",
                cut(&redact_tokens(&err.to_string()), 80)
            ),
            ..TokenFacts::default()
        },
        Ok((status, headers, body)) if (200..300).contains(&status) => {
            let parsed: BTreeMap<String, Value> = serde_json::from_slice(&body).unwrap_or_default();
            let user = parsed
                .get("login")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let expires = headers
                .get("github-authentication-token-expiration")
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            let mut note = "GitHub accepts the token".to_string();
            if !user.is_empty() {
                note.push_str(" for ");
                note.push_str(&user);
            }
            if !expires.is_empty() {
                note.push_str(", expires ");
                note.push_str(&expires);
            }
            TokenFacts {
                ok: Some(true),
                user,
                expires,
                note,
            }
        }
        Ok((status, _, _)) if status == 401 || status == 403 => TokenFacts {
            ok: Some(false),
            note: format!(
                "GitHub refuses the token ({status}): invalid, expired, or revoked - the token was not sent"
            ),
            ..TokenFacts::default()
        },
        Ok((status, _, _)) => TokenFacts {
            note: format!("GitHub answered {status}; the token's validity is unknown"),
            ..TokenFacts::default()
        },
    }
}

#[allow(dead_code)]
pub(crate) const NO_REPOSITORY_REFUSAL: &str = "the executor token must reach no repository: mint a fine-grained token with only the Copilot Requests permission";

#[allow(dead_code)]
pub(crate) fn github_no_repos(token: &str, api: &str) -> (bool, String) {
    match github_get(
        token,
        &(github_api_base(api)
            + "/user/repos?per_page=1&affiliation=owner,collaborator,organization_member"),
    ) {
        Err(err) => (
            false,
            format!(
                "GitHub not reached ({}); the token's reach is unknown",
                cut(&redact_tokens(&err.to_string()), 80)
            ),
        ),
        Ok((status, _)) if !(200..300).contains(&status) => (
            false,
            format!(
                "GitHub answered {status} to the repository check; the token's reach is unknown"
            ),
        ),
        Ok((_, body)) => {
            let repos: serde_json::Result<Vec<Value>> = serde_json::from_slice(&body);
            match repos {
                Err(_) => (
                    false,
                    "GitHub's repository answer was not a list; the token's reach is unknown"
                        .to_string(),
                ),
                Ok(v) if !v.is_empty() => (false, NO_REPOSITORY_REFUSAL.to_string()),
                Ok(_) => (true, "the token reaches no repository".to_string()),
            }
        }
    }
}

pub(crate) fn expiry_warning(expires: &str, now: &str, days: i32) -> String {
    if expires.is_empty() {
        return String::new();
    }
    let Some(caps) = EXPIRY_DATE_RE.captures(expires) else {
        return String::new();
    };
    if now.len() < 10 {
        return String::new();
    }
    let Ok(when) = chrono::NaiveDate::parse_from_str(&caps[1], "%Y-%m-%d") else {
        return String::new();
    };
    let Ok(reference) = chrono::NaiveDate::parse_from_str(&now[..10], "%Y-%m-%d") else {
        return String::new();
    };
    let left = (when - reference).num_days();
    if left < 0 {
        format!("the token expired on {}", &caps[1])
    } else if left <= i64::from(days) {
        format!("the token expires in {left} day(s), on {}", &caps[1])
    } else {
        String::new()
    }
}

/// What the login check's run proved: `ok` when the provider answered, `refused`
/// when the harness names the login as the fault, `failed` otherwise. A run that
/// ended on its own budget still answered: the closing line counts the model
/// calls, and one or more means the stored login was accepted and the model
/// spoke; what it spent the steps on is the model's affair, not the login's.
/// CR-061 (2026-11-05) placed its login, the light model answered twice and used
/// the two-step budget on a command instead of the one-line reply, and the
/// machine was released over a login that worked.
pub(crate) fn login_check_verdict(rc: i32, out: &str, err_text: &str) -> &'static str {
    if rc == 0 && out.contains("SUMMARY:") {
        return "ok";
    }
    if STOPPED_AFTER_CALLS_RE
        .captures(out)
        .and_then(|c| c[1].parse::<u32>().ok())
        .is_some_and(|calls| calls >= 1)
    {
        return "ok";
    }
    let said = fault_line(&(err_text.to_string() + "\n" + out), 200);
    if rc == 4 || err_text.trim().to_lowercase().starts_with("not logged in:") || login_fault(&said)
    {
        "refused"
    } else {
        "failed"
    }
}

pub(crate) fn login_check_command(s: &hive_store::Store) -> Vec<String> {
    let mut cmd = vec![
        "hive".to_string(),
        "harness".to_string(),
        "run".to_string(),
        "-p".to_string(),
        NATIVE_LOGIN_PROMPT.to_string(),
        "--max-steps".to_string(),
        "2".to_string(),
        "--no-store".to_string(),
        "--quiet".to_string(),
    ];
    let model = s.light_model();
    if !model.is_empty() {
        cmd.extend(["--model".to_string(), model]);
    }
    cmd
}

pub(crate) fn tiny_bundle() -> Result<Vec<u8>> {
    let base = std::env::current_dir()?.join("target");
    std::fs::create_dir_all(&base)?;
    let tmp = base.join(format!("hive-login-check-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp)?;
    let result = (|| -> Result<Vec<u8>> {
        let repo = tmp.join("repo");
        let bundle = tmp.join("check.bundle");
        let tmp_s = tmp.to_string_lossy().to_string();
        let repo_s = repo.to_string_lossy().to_string();
        let bundle_s = bundle.to_string_lossy().to_string();
        git_check(
            &tmp_s,
            &["init", "-q", "--initial-branch=main", repo_s.as_str()],
        )?;
        git_check(
            &repo_s,
            &[
                "-c",
                "user.name=hive",
                "-c",
                "user.email=hive@hive.local",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "login check",
            ],
        )?;
        git_check(
            &repo_s,
            &["bundle", "create", "-q", bundle_s.as_str(), "main"],
        )?;
        Ok(std::fs::read(bundle)?)
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

pub(crate) fn login_check(
    s: &hive_store::Store,
    name: &str,
    actor: &str,
    now: &str,
    apply: bool,
) -> Result<(bool, String)> {
    let mut r = executor_row(s, name);
    if is_nil(&r) || name == LOCAL_EXECUTOR {
        return Err(fail(2, format!("No executor {name}")).into());
    }
    let job = format!(
        "login-check-{}",
        Regex::new(r"[^0-9A-Za-z]").unwrap().replace_all(now, "")
    );
    let started = Instant::now();
    let mut ok = false;
    let kind: String;
    let said: String;
    let mut rc = 0;
    let bundle = tiny_bundle()?;
    match ssh_run(
        &r,
        &["prepare".into(), job.clone(), "main".into(), "hive".into()],
        &bundle,
        Duration::from_secs(120),
    ) {
        Err(err) if err.downcast_ref::<ExecutorUnreachable>().is_some() => {
            let u = err.downcast_ref::<ExecutorUnreachable>().unwrap();
            kind = "unreachable".to_string();
            said = u.msg.clone();
        }
        Err(err) => return Err(err),
        Ok((code, out, err_text)) if code != 0 => {
            rc = code;
            let src = if err_text.is_empty() { out } else { err_text };
            kind = "hands".to_string();
            said = format!(
                "prepare failed (exit {code}): {}",
                tail(&words_joined(&src), 200)
            );
        }
        Ok(_) => {
            let mut args = vec![
                "run".to_string(),
                job.clone(),
                LOGIN_CHECK_MINUTES.to_string(),
                "--".to_string(),
            ];
            args.extend(login_check_command(s));
            match ssh_run(
                &r,
                &args,
                &[],
                Duration::from_secs((LOGIN_CHECK_MINUTES * 60 + 60) as u64),
            ) {
                Err(err) if err.downcast_ref::<ExecutorUnreachable>().is_some() => {
                    let u = err.downcast_ref::<ExecutorUnreachable>().unwrap();
                    kind = "unreachable".to_string();
                    said = u.msg.clone();
                }
                Err(err) => return Err(err),
                Ok((code, out, err_text)) => {
                    rc = code;
                    said = fault_line(&(err_text.clone() + "\n" + &out), 200);
                    kind = login_check_verdict(code, &out, &err_text).to_string();
                    ok = kind == "ok";
                }
            }
            let _ = ssh_run(&r, &["clean".into(), job], &[], Duration::from_secs(60));
        }
    }
    let seconds = started.elapsed().as_secs() as i32;
    let worker = "harness";
    let note = if ok && rc != 0 {
        format!(
            "login ok: {worker} answered in {seconds}s, then stopped at its budget: {}",
            cut(&said, 120)
        )
    } else if ok {
        format!("login ok: {worker} answered in {seconds}s")
    } else if kind == "refused" {
        format!(
            "{worker} refuses the login on {name}: {said} - GitHub accepts the token but Copilot does not: a fine-grained token needs the Copilot Requests permission, and the account needs Copilot; fix the token on GitHub or place a new one with `hive executor login {name} --admin <admin@host> --with-token`"
        )
    } else if kind == "failed" {
        format!("{worker} failed on {name} (exit {rc}): {said}")
    } else {
        format!("{kind}: {}", cut(&redact_tokens(&said), 200))
    };
    let conn = s.conn().unwrap();
    event_at(
        &conn,
        now,
        actor,
        "executor.login-check",
        name,
        json!({"ok": ok, "kind": kind, "note": trunc(&note, 300), "seconds": seconds}),
    );
    if apply {
        r = executor_row(s, name);
        if ok && r.str("status") == "drained" {
            let n = trunc(&format!("ok: {note}"), 300);
            set_executor_status(s, now, name, "active", actor, Some(&n))?;
            exec1(
                &conn,
                "UPDATE executors SET backoff_minutes = 0, next_probe_at = '', errors = 0 WHERE name = ?",
                &[&name],
            );
            event_at(
                &conn,
                now,
                actor,
                "executor.recovered",
                name,
                json!({"note": trunc(&note, 200)}),
            );
        } else if ok {
            exec1(
                &conn,
                "UPDATE executors SET backoff_minutes = 0, next_probe_at = '' WHERE name = ?",
                &[&name],
            );
        } else {
            let wait = (r.int("backoff_minutes") * 2)
                .max(LOGIN_BACKOFF_MINS[0])
                .min(LOGIN_BACKOFF_MINS[1]);
            let next = plus_minutes(now, f64::from(wait));
            if kind == "refused" {
                let probe_note = trunc(&format!("fault: {note}"), 300);
                let args: [&dyn ToSql; 4] = [&probe_note, &wait, &next, &name];
                exec1(
                    &conn,
                    "UPDATE executors SET probe_note = ?, backoff_minutes = ?, next_probe_at = ?, status = CASE WHEN status = 'active' THEN 'drained' ELSE status END WHERE name = ?",
                    &args,
                );
                if r.str("status") == "active" {
                    event_at(
                        &conn,
                        now,
                        actor,
                        "executor.drained",
                        name,
                        json!({"fault": trunc(&note, 200)}),
                    );
                }
            } else if r.str("status") == "drained" {
                exec1(
                    &conn,
                    "UPDATE executors SET backoff_minutes = ?, next_probe_at = ? WHERE name = ?",
                    &[&wait, &next, &name],
                );
            }
        }
    }
    Ok((ok, note))
}

pub(crate) fn set_executor_admin(s: &hive_store::Store, name: &str, admin: &str) {
    let admin = admin.trim();
    if !admin.is_empty() {
        let conn = s.conn().unwrap();
        exec1(
            &conn,
            "UPDATE executors SET admin = ? WHERE name = ?",
            &[&admin, &name],
        );
    }
}

pub(crate) fn login_drained(r: &Row) -> bool {
    r.str("status") == "drained"
        && login_fault(&r.str("probe_note"))
        && !r.str("next_probe_at").is_empty()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct LoginResult {
    pub(crate) ok: bool,
    pub(crate) kind: String,
    pub(crate) rc: i32,
    pub(crate) lines: Vec<String>,
}

pub(crate) fn last_lines(text: &str, n: usize) -> Vec<String> {
    let trimmed = redact_tokens(text).trim_end_matches('\n').to_string();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let lines = trimmed
        .split('\n')
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    lines[lines.len().saturating_sub(n)..].to_vec()
}

pub(crate) type PlaceLoginFn = fn(
    &hive_store::Store,
    &str,
    &str,
    &str,
    &mut dyn Read,
    bool,
    bool,
    &str,
) -> Result<LoginResult>;
pub(crate) static PLACE_LOGIN: LazyLock<RwLock<PlaceLoginFn>> =
    LazyLock::new(|| RwLock::new(executor_login));

#[allow(clippy::too_many_arguments)]
pub(crate) fn executor_login(
    s: &hive_store::Store,
    now: &str,
    name: &str,
    admin_address: &str,
    token: &mut dyn Read,
    is_tty: bool,
    remove: bool,
    actor: &str,
) -> Result<LoginResult> {
    let r = executor_row(s, name);
    if is_nil(&r) || name == LOCAL_EXECUTOR {
        return Err(fail(2, format!("No executor {name}")).into());
    }
    parse_ssh_address(admin_address)?;
    set_executor_admin(s, name, admin_address);
    let mut res = LoginResult {
        lines: Vec::new(),
        ..LoginResult::default()
    };
    let conn = s.conn().unwrap();

    if remove {
        res.kind = "removed".to_string();
        match admin_ssh_run(
            admin_address,
            REMOVE_LOGIN_COMMAND,
            &[],
            Duration::from_secs(120),
            "",
        ) {
            Err(err) if err.downcast_ref::<ExecutorUnreachable>().is_some() => {
                let u = err.downcast_ref::<ExecutorUnreachable>().unwrap();
                res.rc = SSH_EXIT_UNREACH;
                res.lines.push(format!("{name} unreachable: {}", u.msg));
                log_login_event(&conn, now, actor, name, &res, json!({}));
                return Ok(res);
            }
            Err(err) => return Err(err),
            Ok((rc, out, err_text)) => {
                res.rc = rc;
                res.ok = rc == 0;
                if res.ok {
                    res.lines
                        .push(format!("login removed for user hive on {name}"));
                    let before = r.str("status");
                    let (probe_ok, note) = probe_executor(s, name, actor, now)?;
                    let mut status = executor_row(s, name).str("status");
                    if !probe_ok && before == "active" {
                        let st = set_executor_status(s, now, name, "drained", actor, Some(&note))?;
                        status = st.str("status");
                    }
                    if probe_ok {
                        res.lines.push(format!("{name}: ok, {status}: {note}"));
                    } else {
                        res.lines
                            .push(format!("{name}: probe FAILED ({status}): {note}"));
                    }
                } else {
                    res.lines.push(format!("login removal failed (exit {rc})"));
                    res.lines.extend(last_lines(&(out + &err_text), 5));
                }
            }
        }
        log_login_event(&conn, now, actor, name, &res, json!({}));
        return Ok(res);
    }

    if is_tty {
        return Err(fail(2, "the token must be piped, not typed").into());
    }
    let reader: &mut dyn Read = token;
    let mut raw = String::new();
    reader.read_to_string(&mut raw)?;
    let mut source = String::new();
    let tok = if raw.trim().is_empty() {
        let (tok, origin) = crate::token::login_source(s)?;
        if tok.is_empty() {
            return Err(fail(
                2,
                format!(
                    "No login source for executor {name} ({}) at {admin_address} workdir {} (no_stored_login). Sign in in Settings -> Harness or run `hive harness login`, or pass `hive executor token --with-token` / `hive executor login {name} --admin {admin_address} --with-token`.",
                    r.str("address"),
                    r.str("workdir")
                ),
            )
            .into());
        }
        source = origin;
        String::from_utf8(tok)?
    } else {
        raw.trim().to_string()
    };
    let kind = classify_token(&tok)?;
    res.kind = kind.clone();
    if !source.is_empty() {
        res.lines.push(format!("login source: {source}"));
    }
    let facts = github_token_facts(&tok, "");
    res.lines.push(facts.note.clone());
    if facts.ok == Some(false) {
        res.rc = 1;
        log_login_event(&conn, now, actor, name, &res, json!({"step": "github"}));
        return Ok(res);
    }
    if !expiry_warning(&facts.expires, now, LOGIN_EXPIRY_WARN).is_empty() {
        res.lines.push(format!(
            "warning: {}",
            expiry_warning(&facts.expires, now, LOGIN_EXPIRY_WARN)
        ));
    }
    let mut input = tok.into_bytes();
    input.push(b'\n');
    match admin_ssh_run(
        admin_address,
        LOGIN_COMMAND,
        &input,
        Duration::from_secs(120),
        "",
    ) {
        Err(err) if err.downcast_ref::<ExecutorUnreachable>().is_some() => {
            let u = err.downcast_ref::<ExecutorUnreachable>().unwrap();
            res.rc = SSH_EXIT_UNREACH;
            res.lines.push(format!("{name} unreachable: {}", u.msg));
            log_login_event(&conn, now, actor, name, &res, json!({}));
            return Ok(res);
        }
        Err(err) => return Err(err),
        Ok((rc, out, err_text)) => {
            res.rc = rc;
            res.ok = rc == 0;
            if res.ok {
                res.lines.push(format!(
                    "login stored for user hive on {name} (kind {kind})"
                ));
                let (probe_ok, note) = probe_executor(s, name, actor, now)?;
                if probe_ok {
                    let (check_ok, check_note) = login_check(s, name, actor, now, true)?;
                    let status = executor_row(s, name).str("status");
                    if check_ok {
                        res.lines
                            .push(format!("{name}: ok, {status}: {check_note}; {note}"));
                    } else {
                        res.ok = false;
                        res.lines.push(format!(
                            "{name}: login check FAILED ({status}): {check_note}"
                        ));
                    }
                } else {
                    let status = executor_row(s, name).str("status");
                    res.lines
                        .push(format!("{name}: probe FAILED ({status}): {note}"));
                }
            } else {
                res.lines.push(format!("login failed (exit {rc})"));
                res.lines.extend(last_lines(&(out + &err_text), 5));
            }
        }
    }
    let mut extra = serde_json::Map::new();
    if !source.is_empty() {
        extra.insert("source".to_string(), json!(source));
    }
    if !facts.expires.is_empty() {
        extra.insert("expires".to_string(), json!(facts.expires));
    }
    if !facts.user.is_empty() {
        extra.insert("user".to_string(), json!(facts.user));
    }
    log_login_event(&conn, now, actor, name, &res, Value::Object(extra));
    Ok(res)
}

fn log_login_event(
    conn: &impl crate::util::Querier,
    now: &str,
    actor: &str,
    name: &str,
    res: &LoginResult,
    extra: Value,
) {
    let mut d = serde_json::Map::new();
    d.insert("kind".to_string(), json!(res.kind));
    d.insert("rc".to_string(), json!(res.rc));
    d.insert("ok".to_string(), json!(res.ok));
    if let Value::Object(m) = extra {
        for (k, v) in m {
            d.insert(k, v);
        }
    }
    event_at(conn, now, actor, "executor.login", name, Value::Object(d));
}

/// Stores what a hand's probe said about the machine: its OS and
/// architecture words and the labels it found on itself (`found=`); hands
/// that predate those fields leave the stored words as they are.
fn record_caps(s: &hive_store::Store, r: &Row, fields: &BTreeMap<String, String>) {
    let Ok(conn) = s.conn() else {
        return;
    };
    let os = fields
        .get("os")
        .and_then(|v| hive_store::needs::word(v).ok().flatten());
    let arch = fields
        .get("arch")
        .and_then(|v| hive_store::needs::word(v).ok().flatten());
    if let (Some(os), Some(arch)) = (os, arch)
        && (os != r.str("os") || arch != r.str("arch"))
    {
        exec1(
            &conn,
            "UPDATE executors SET os = ?, arch = ? WHERE name = ?",
            &[&os, &arch, &r.str("name")],
        );
    }
    // The hands report their hardware; the machine's slots follow from it
    // (capacity.rs), whatever `--workers` said at pairing.
    if let (Some(cores), Some(mem_mb)) = (
        fields.get("cores").and_then(|v| v.parse::<i32>().ok()),
        fields.get("mem_mb").and_then(|v| v.parse::<i64>().ok()),
    ) {
        let slots = i64::from(crate::capacity::machine_slots(cores, mem_mb));
        if slots != i64::from(r.int("workers")) {
            exec1(
                &conn,
                "UPDATE executors SET workers = ? WHERE name = ?",
                &[&slots, &r.str("name")],
            );
        }
    }
    if let Some(found) = fields.get("found") {
        let found = if found == "-" { "" } else { found.as_str() };
        let labels = merge_found_labels(&r.str("labels"), found);
        if labels != r.str("labels") {
            exec1(
                &conn,
                "UPDATE executors SET labels = ? WHERE name = ?",
                &[&labels, &r.str("name")],
            );
        }
    }
}

/// The local executor is this machine: no ssh, no hands. Its probe answers what a hand's
/// probe answers - git present, room under `HIVE_HOME/work` - and, as for a hand, a
/// human's passing probe clears the projects marked unfit here, so the owner who fixed
/// the machine does not wait a day for the marks to expire.
pub(crate) fn local_work_root(s: &hive_store::Store) -> std::path::PathBuf {
    std::path::Path::new(&s.home).join("work")
}

// What `free_mb` reports on a thread that pinned it: a disk test passes the same
// way on a host 5% or 95% full, or where `df` fails. Per thread, not
// process-wide: tests without the `serial()` lock (bulk detach, diskroom) read
// the real `df` on their own threads while a pinned test runs beside them.
#[cfg(test)]
thread_local! {
    static FREE_MB_PIN: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

/// Pins what `free_mb` reports on this thread until the returned guard drops,
/// which restores the pin before it (none, or an outer test's).
#[cfg(test)]
pub(crate) fn pin_free_mb(mb: i32) -> FreeMbPin {
    FreeMbPin(FREE_MB_PIN.with(|pin| pin.replace(Some(mb))))
}

#[cfg(test)]
#[must_use = "the pin holds only while its guard lives"]
pub(crate) struct FreeMbPin(Option<i32>);

#[cfg(test)]
impl Drop for FreeMbPin {
    fn drop(&mut self) {
        FREE_MB_PIN.with(|pin| pin.set(self.0));
    }
}

pub(crate) fn free_mb(path: &std::path::Path) -> i32 {
    try_free_mb(path).unwrap_or(0)
}

/// The executor treats a failed reading as no room. For display, keep it
/// distinct from a successful reading of zero MiB.
pub(crate) fn try_free_mb(path: &std::path::Path) -> Option<i32> {
    #[cfg(test)]
    {
        if let Some(mb) = FREE_MB_PIN.with(std::cell::Cell::get) {
            return Some(mb);
        }
    }
    std::process::Command::new("df")
        .arg("-Pm")
        .arg(path)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|t| {
            t.lines().nth(1).and_then(|l| {
                l.split_whitespace()
                    .nth(3)
                    .and_then(|n| n.parse::<i32>().ok())
            })
        })
}

pub(crate) fn disk_floor_hold(s: &hive_store::Store) -> Option<(i32, i32, String)> {
    let min_free = setting_int(s, "daemon.min_free_mb");
    if min_free <= 0 {
        return None;
    }
    let work = local_work_root(s);
    let _ = std::fs::create_dir_all(&work);
    let free = free_mb(&work);
    (free < min_free).then(|| (free, min_free, work.display().to_string()))
}

pub(crate) fn disk_floor_note(s: &hive_store::Store) -> Option<String> {
    disk_floor_hold(s).map(|(free, floor, path)| {
        let could = crate::reclaim::last_could_free(s);
        format!(
            "disk under floor: {free} MB free on {path} (daemon.min_free_mb {floor}){}",
            if could.is_empty() {
                String::new()
            } else {
                format!("; {could}")
            }
        )
    })
}

/// Whether the tool an unfit mark names is usable on `executor` now. Some(false)
/// keeps the mark; None leaves the clearing to the probe as before: the mark is
/// not about one tool, the pin left the recipe (nobody will install it), the
/// hands predate the verb, or the machine did not answer.
pub(crate) fn unfit_tool_present(
    s: &hive_store::Store,
    executor: &str,
    project: &str,
    tool: &str,
) -> Option<bool> {
    let check = crate::recipe::unfit_tool_check(tool)?;
    if let Some(pin) = tool.strip_prefix("tool:")
        && let Ok(conn) = s.conn()
    {
        let row = must_one(&conn, "SELECT * FROM projects WHERE slug = ?", &[&project]);
        if !is_nil(&row)
            && let (Some(r), _, _) = crate::recipe::recipe_at_head(s, row)
            && !r.tools.iter().any(|t| t == pin)
        {
            return None;
        }
    }
    if executor == LOCAL_EXECUTOR {
        let work = local_work_root(s);
        let _ = std::fs::create_dir_all(&work);
        return crate::proc::run_group(
            &hive_bus::CancellationToken::new(),
            &["/bin/sh".into(), "-c".into(), check],
            &work.display().to_string(),
            &crate::proc::environ(),
            &[],
            Duration::from_secs(60),
        )
        .ok()
        .map(|out| !out.timeout && out.exit_code == 0);
    }
    let r = executor_row(s, executor);
    if is_nil(&r) {
        return None;
    }
    match ssh_run(&r, &["tool".into(), check], &[], Duration::from_secs(90)) {
        Ok((0, _, _)) => Some(true),
        Ok((_, _, err_text)) if err_text.contains("verb not allowed") => None,
        Ok(_) => Some(false),
        Err(_) => None,
    }
}

/// A human's passing probe clears the executor's unfit marks, except a mark about
/// a tool that is still missing: the next setup would raise it again. Returns the
/// projects cleared and a line per mark kept, for the probe note.
fn clear_unfit_after_probe(
    s: &hive_store::Store,
    conn: &impl crate::util::Querier,
    executor: &str,
    actor: &str,
    now: &str,
) -> (Vec<String>, Vec<String>) {
    let mut cleared = Vec::new();
    let mut kept = Vec::new();
    for (project, tool) in crate::recipe::unfit_projects(conn, executor, now) {
        if unfit_tool_present(s, executor, &project, &tool) == Some(false) {
            kept.push(format!(
                "mark kept for {project}: still {}",
                crate::recipe::unfit_phrase(&tool)
            ));
        } else {
            crate::recipe::clear_unfit_project(
                conn,
                now,
                executor,
                &project,
                actor,
                "probe passed",
            );
            cleared.push(project);
        }
    }
    (cleared, kept)
}

fn probe_local(s: &hive_store::Store, actor: &str, now: &str) -> (bool, String) {
    let mut problems = Vec::new();
    let gitv = std::process::Command::new("git")
        .arg("--version")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|v| v.split_whitespace().nth(2).map(ToOwned::to_owned))
        .unwrap_or_else(|| "missing".into());
    if gitv == "missing" {
        problems.push("git missing".to_string());
    }
    if let crate::bulk::State::Missing { target, .. } =
        crate::bulk::state(std::path::Path::new(&s.home))
    {
        problems.push(format!(
            "bulk storage away: {} is not mounted",
            target.display()
        ));
        return (false, problems.join("; "));
    }
    let work = local_work_root(s);
    let _ = std::fs::create_dir_all(&work);
    let free_mb = free_mb(&work);
    let min_free = setting_int(s, "daemon.min_free_mb");
    if min_free > 0 && free_mb < min_free {
        let want = if min_free % 1024 == 0 {
            format!("{} GiB", min_free / 1024)
        } else {
            format!("{min_free} MB")
        };
        problems.push(format!("under {want} free on {}", work.display()));
    }
    if !problems.is_empty() {
        return (false, problems.join("; "));
    }
    let mut note = format!("ok: git={gitv} disk_free_mb={free_mb}");
    if actor == crate::util::HUMAN_AGENT
        && let Ok(conn) = s.conn()
    {
        let (cleared, kept) = clear_unfit_after_probe(s, &conn, LOCAL_EXECUTOR, actor, now);
        if !cleared.is_empty() {
            note.push_str(&format!(" unfit_cleared={}", cleared.join(",")));
        }
        for line in kept {
            note.push_str(&format!("; {line}"));
        }
    }
    (true, note)
}

/// The meta key that remembers which executors' older hands the board was
/// told about, so it is said once per machine, and again only after the
/// machine was refreshed and went back to an older hive.
const OLDER_HANDS_SAID: &str = "hands_older_said";

/// The hook version hands answered (`trailers=N`); 0 when they predate it.
fn hands_hook_version(fields: &BTreeMap<String, String>) -> u32 {
    fields
        .get("trailers")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0)
}

/// The thread the finding about hands on an older hive goes to.
pub(crate) const OLDER_HANDS_THREAD: &str = "older-hands";

/// What to say about hands that run a hive older than pull request 299
/// (TASK-170): their trailer hook may let a commit go out without its
/// trailers, which the landing then refuses, and their harness does not
/// refuse `pkill`/`killall`. Nothing when they are current.
pub(crate) fn older_hands_warning(name: &str, fields: &BTreeMap<String, String>) -> Option<String> {
    if fields.get("hands").map(String::as_str) != Some("ok")
        || hands_hook_version(fields) >= hive_hand_core::provenance::HOOK_VERSION
    {
        return None;
    }
    Some(format!(
        "warning: hands run an older hive (before pull request 299): their trailer hook can let a commit out without its trailers and their harness does not refuse pkill; refresh them with `hive pair <admin@host> --name {name}`"
    ))
}

/// Posts one finding the first time a probe finds `name`'s hands on an
/// older hive; a later probe of current hands forgets it, so a machine that
/// goes back to an older hive is said again.
fn say_older_hands_once(
    s: &hive_store::Store,
    name: &str,
    fields: &BTreeMap<String, String>,
    actor: &str,
    now: &str,
) {
    if fields.get("hands").map(String::as_str) != Some("ok") {
        return;
    }
    let said_raw = s.meta(OLDER_HANDS_SAID).map(|(v, _)| v).unwrap_or_default();
    let mut said = crate::util::json_map(&said_raw);
    let Some(warning) = older_hands_warning(name, fields) else {
        if said.remove(name).is_some() {
            let _ = s.set_meta(OLDER_HANDS_SAID, &crate::util::py_json(&said));
        }
        return;
    };
    if said.contains_key(name) {
        return;
    }
    let proj = crate::token::finding_project(s);
    if !proj.is_empty() {
        crate::board::create_finding_or_warn(
            s,
            now.to_string(),
            &format!("older hands on {name}"),
            crate::board::PostOpts {
                kind: "finding".into(),
                project: proj,
                area: "runner".into(),
                thread: OLDER_HANDS_THREAD.into(),
                summary: format!("hands on {name} run an older hive (before pull request 299)"),
                body: format!(
                    "The probe of `{name}` found hands that do not answer `trailers={}`: they run a hive from before pull request 299 (TASK-151). Until they are refreshed, a commit there whose message ends in a `Word: text` paragraph or holds a `---` line can go out without its Hive trailers - the landing refuses it and keeps the work on the job's `-failed` branch - and the harness there still runs `pkill` and `killall`. Jobs keep running on it. Refresh the hands with `hive pair <admin@host> --name {name}`; this is said once per machine.\n\n{warning}\n",
                    hive_hand_core::provenance::HOOK_VERSION
                ),
                agent: crate::board::actor_agent(s, actor.to_string()),
                date: now.to_string(),
                ..Default::default()
            },
        );
    }
    said.insert(name.to_string(), Value::String(now.to_string()));
    let _ = s.set_meta(OLDER_HANDS_SAID, &crate::util::py_json(&said));
}

pub(crate) fn probe_executor(
    s: &hive_store::Store,
    name: &str,
    actor: &str,
    now: &str,
) -> Result<(bool, String)> {
    if name == LOCAL_EXECUTOR {
        return Ok(probe_local(s, actor, now));
    }
    let r = executor_row(s, name);
    if is_nil(&r) {
        return Err(fail(2, format!("No executor {name}")).into());
    }
    let drained_for_login = login_drained(&r);
    let mut ok = false;
    let mut note;
    match ssh_run(&r, &["probe".into()], &[], Duration::from_secs(60)) {
        Err(err) if err.downcast_ref::<ExecutorUnreachable>().is_some() => {
            let u = err.downcast_ref::<ExecutorUnreachable>().unwrap();
            note = format!("unreachable: {}", u.msg);
        }
        Err(err) => return Err(err),
        Ok((rc, out, err_text)) => {
            let mut fields = parse_probe(&out);
            let mut problems = Vec::new();
            if fields.get("hands").map(String::as_str) == Some("ok")
                && let Ok(conn) = s.conn()
            {
                crate::recipe::note_hands_recipe(
                    &conn,
                    name,
                    fields.get("recipe").map(String::as_str) == Some("1"),
                );
            }
            if rc != 0 || fields.get("hands").map(String::as_str) != Some("ok") {
                let src = if err_text.is_empty() {
                    out.clone()
                } else {
                    err_text.clone()
                };
                let mut said = tail(&words_joined(&src), 160);
                if said.is_empty() {
                    said = "no output".to_string();
                }
                problems.push(format!("hive-hands did not answer (exit {rc}: {said})"));
            } else {
                let get = |m: &BTreeMap<String, String>, k: &str, def: &str| {
                    m.get(k).cloned().unwrap_or_else(|| def.to_string())
                };
                if get(&fields, "git", "missing") == "missing" {
                    problems.push("git missing".to_string());
                }
                if get(&fields, "harness", "no") != "yes" {
                    problems.push(format!("harness login missing (run `hive executor login {name} --admin <admin@host> --with-token`)"));
                }
                if fields.get("keys_ok").map(String::as_str) != Some("yes") {
                    problems.push("authorized key lacks command=/restrict".to_string());
                }
                if get(&fields, "remotes", "0") != "0" {
                    problems.push(format!(
                        "{} clone(s) with remotes",
                        fields.get("remotes").cloned().unwrap_or_default()
                    ));
                }
                if fields.get("workdir").is_some_and(|w| {
                    !w.is_empty()
                        && w.trim_end_matches('/') != r.str("workdir").trim_end_matches('/')
                }) {
                    problems.push(format!(
                        "workdir is {} not {}",
                        fields.get("workdir").cloned().unwrap_or_default(),
                        r.str("workdir")
                    ));
                }
                if !fields.contains_key("keys") {
                    problems.push(format!("hands predate ADR-022 (no keys= field); refresh them with `hive pair <admin@host> --name {name}`"));
                }
                let min_free = setting_int(s, "daemon.min_free_mb");
                if min_free > 0
                    && let Ok(n) = get(&fields, "disk_free_mb", "0").parse::<i32>()
                    && n < min_free
                {
                    let want = if min_free % 1024 == 0 {
                        format!("{} GiB", min_free / 1024)
                    } else {
                        format!("{min_free} MB")
                    };
                    let where_ = fields
                        .get("workdir")
                        .filter(|w| !w.is_empty())
                        .cloned()
                        .unwrap_or_else(|| r.str("workdir"));
                    problems.push(format!("under {want} free on {where_}"));
                }
            }
            ok = problems.is_empty();
            if ok {
                record_caps(s, &r, &fields);
                let swept = sweep_executor_jobs(
                    s,
                    now,
                    &r,
                    fields.get("jobs").map(String::as_str).unwrap_or(""),
                );
                if !swept.is_empty() {
                    fields.insert("jobs".to_string(), format!("swept:{}", swept.len()));
                } else if !fields.contains_key("jobs") {
                    fields.insert("jobs".to_string(), "-".to_string());
                }
                let mut stale = Vec::new();
                let keys = fields
                    .get("keys")
                    .filter(|k| !k.is_empty())
                    .cloned()
                    .unwrap_or_else(|| "-".to_string());
                let conn = s.conn().unwrap();
                let kept = kept_clones(s, name);
                for job_id in keys.split(',') {
                    if job_id.is_empty() || job_id == "-" || !JOB_DIR_RE.is_match(job_id) {
                        continue;
                    }
                    // A kept clone (its commits not fetched yet) keeps its
                    // job directory, the run key with it.
                    if kept.contains(job_id) {
                        continue;
                    }
                    let live = must_one(
                        &conn,
                        "SELECT 1 FROM runs WHERE job_id = ? AND executor = ? AND status = 'running'",
                        &[&job_id, &name],
                    );
                    if is_nil(&live) && !swept.iter().any(|j| j == job_id) {
                        stale.push(job_id.to_string());
                    }
                }
                if !stale.is_empty() {
                    problems.push(format!(
                        "{} signing key(s) left without a live run: {}",
                        stale.len(),
                        stale.join(", ")
                    ));
                    ok = false;
                }
            }
            if ok {
                let mut keys = fields
                    .keys()
                    .filter(|k| k.as_str() != "hands")
                    .cloned()
                    .collect::<Vec<_>>();
                keys.sort();
                let parts = keys
                    .iter()
                    .map(|k| format!("{k}={}", fields.get(k).cloned().unwrap_or_default()))
                    .collect::<Vec<_>>();
                note = format!("ok: {}", parts.join(" "));
                if fields.get("hive").map(String::as_str) == Some("present") {
                    note.push_str(&format!("; warning: hands predate hive path reporting (hive=present); refresh them with `hive pair <admin@host> --name {name}`"));
                }
                say_older_hands_once(s, name, &fields, actor, now);
            } else {
                note = problems.join("; ");
            }
        }
    }
    note = trunc(&note, 300);
    let conn = s.conn().unwrap();
    if ok && drained_for_login {
        exec1(
            &conn,
            "UPDATE executors SET last_probe_at = ?, probe_note = ?, errors = 0 WHERE name = ?",
            &[
                &now,
                &trunc(
                    &format!("fault: login refused, awaiting the login check; {note}"),
                    300,
                ),
                &name,
            ],
        );
    } else if ok {
        if actor == crate::util::HUMAN_AGENT {
            let (_, kept) = clear_unfit_after_probe(s, &conn, name, actor, now);
            for line in kept {
                note.push_str(&format!("; {line}"));
            }
            note = trunc(&note, 300);
        }
        let args: [&dyn ToSql; 4] = [&now, &note, &actor, &name];
        exec1(
            &conn,
            &format!(
                "UPDATE executors SET last_probe_at = ?, probe_note = ?, errors = 0, backoff_minutes = 0, next_probe_at = '', status = CASE WHEN status = 'drained' AND (? = 'human' OR {NEVER_ACTIVE_SQL}) THEN 'active' WHEN status = 'unreachable' THEN 'active' ELSE status END WHERE name = ?"
            ),
            &args,
        );
    } else {
        exec1(
            &conn,
            "UPDATE executors SET last_probe_at = ?, probe_note = ? WHERE name = ?",
            &[&now, &note, &name],
        );
    }
    event_at(
        &conn,
        now,
        actor,
        "executor.probe",
        name,
        json!({"ok": ok, "note": note}),
    );
    Ok((ok, note))
}

pub(crate) fn sweep_executor_jobs(
    s: &hive_store::Store,
    now: &str,
    r: &Row,
    jobs: &str,
) -> Vec<String> {
    let mut swept = Vec::new();
    let conn = s.conn().unwrap();
    // A clone whose commits were never fetched is the run's only copy of
    // its work: it stays until it is fetched or the machine is released.
    let kept = kept_clones(s, &r.str("name"));
    for job_id in jobs.split(',') {
        if job_id.is_empty() || job_id == "-" || !JOB_DIR_RE.is_match(job_id) {
            continue;
        }
        if kept.contains(job_id) {
            continue;
        }
        let live = must_one(
            &conn,
            "SELECT 1 FROM runs WHERE job_id = ? AND executor = ? AND status = 'running'",
            &[&job_id, &r.str("name")],
        );
        if !is_nil(&live) {
            continue;
        }
        match ssh_run(
            r,
            &["clean".to_string(), job_id.to_string()],
            &[],
            Duration::from_secs(60),
        ) {
            Err(_) => break,
            Ok((0, _, _)) => {
                swept.push(job_id.to_string());
                event_at(
                    &conn,
                    now,
                    "runner",
                    "executor.sweep",
                    &r.str("name"),
                    json!({"job": job_id}),
                );
            }
            _ => {}
        }
    }
    swept
}

#[allow(dead_code)]
pub(crate) fn last_login_check(s: &hive_store::Store, name: &str) -> BTreeMap<String, Value> {
    let conn = s.conn().unwrap();
    let r = must_one(
        &conn,
        "SELECT at, detail FROM events WHERE action = 'executor.login-check' AND subject = ? ORDER BY seq DESC LIMIT 1",
        &[&name],
    );
    if is_nil(&r) {
        return BTreeMap::new();
    }
    let d = json_map(&r.str("detail"));
    let mut out = BTreeMap::new();
    out.insert("at".to_string(), json!(r.str("at")));
    out.insert(
        "ok".to_string(),
        json!(d.get("ok").and_then(Value::as_bool).unwrap_or(false)),
    );
    out.insert(
        "note".to_string(),
        json!(d.get("note").and_then(Value::as_str).unwrap_or("")),
    );
    out
}

#[allow(dead_code)]
pub(crate) fn login_expiry(s: &hive_store::Store, name: &str) -> String {
    let conn = s.conn().unwrap();
    let r = must_one(
        &conn,
        "SELECT detail FROM events WHERE action = 'executor.login' AND subject = ? ORDER BY seq DESC LIMIT 1",
        &[&name],
    );
    if is_nil(&r) {
        return String::new();
    }
    json_map(&r.str("detail"))
        .get("expires")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod login_check_verdict_tests {
    use super::login_check_verdict;

    const CR_061: &str = "SUMMARY: harness stopped: step_limit after 2 model calls and 1 commands; format_errors=0; error: stopped at the step budget: 2 model calls\n";

    #[test]
    fn a_run_that_spent_its_budget_after_the_model_answered_proves_the_login() {
        assert_eq!(login_check_verdict(1, CR_061, ""), "ok");
        assert_eq!(
            login_check_verdict(
                1,
                "SUMMARY: harness stopped: time_limit after 1 model calls and 3 commands; format_errors=0\n",
                ""
            ),
            "ok"
        );
        assert_eq!(login_check_verdict(0, "SUMMARY: ok\n", ""), "ok");
    }

    #[test]
    fn a_run_the_provider_never_answered_is_not_a_login() {
        assert_eq!(
            login_check_verdict(
                1,
                "SUMMARY: harness stopped: step_limit after 0 model calls and 0 commands; format_errors=0\n",
                ""
            ),
            "failed"
        );
        assert_eq!(
            login_check_verdict(
                4,
                "SUMMARY: harness stopped: not_logged_in after 0 model calls and 0 commands; format_errors=0\n",
                "not logged in: run hive harness login"
            ),
            "refused"
        );
        assert_eq!(
            login_check_verdict(
                3,
                "SUMMARY: harness stopped: provider_error after 0 model calls and 0 commands; format_errors=0; error: 401 Unauthorized\n",
                ""
            ),
            "refused"
        );
    }
}

#[cfg(test)]
mod free_mb_pin_tests {
    use super::{FREE_MB_PIN, free_mb, pin_free_mb};

    #[test]
    fn a_free_mb_pin_holds_on_its_own_thread_until_its_guard_drops() {
        let dir = std::env::temp_dir();
        let outer = pin_free_mb(4096);
        assert_eq!(free_mb(&dir), 4096, "the pin answers, not df");
        {
            let _inner = pin_free_mb(0);
            assert_eq!(
                free_mb(&dir),
                0,
                "a nested pin wins: what a failed df reads"
            );
        }
        assert_eq!(
            free_mb(&dir),
            4096,
            "the inner guard restored the outer pin"
        );
        // A test beside this one reads its own disk: the pin never leaks.
        let beside = std::thread::spawn(|| FREE_MB_PIN.with(std::cell::Cell::get))
            .join()
            .expect("reader thread");
        assert_eq!(beside, None);
        drop(outer);
        assert_eq!(FREE_MB_PIN.with(std::cell::Cell::get), None);
    }
}

#[cfg(test)]
mod ssh_connect_retry_tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A fake ssh that answers from a script of replies, one per call, and
    /// records how often it was called.
    fn scripted(replies: Vec<(i32, &'static str)>) -> (SshRunner, Arc<Mutex<usize>>) {
        let calls = Arc::new(Mutex::new(0));
        let seen = calls.clone();
        let replies = Mutex::new(replies.into_iter());
        let old = set_run_ssh(move |_, _, _, _| {
            *seen.lock().unwrap() += 1;
            let (rc, err) = replies
                .lock()
                .unwrap()
                .next()
                .expect("more ssh calls than replies");
            Ok((rc, String::new(), err.to_string()))
        });
        (old, calls)
    }

    const REFUSED: &str = "ssh: connect to host 51.116.236.33 port 22: Connection refused";

    #[test]
    fn a_session_that_never_began_is_tried_again_and_other_failures_are_not() {
        let _serial = crate::test_helpers::serial();
        let cancel = hive_bus::CancellationToken::new();
        let argv = vec!["ssh".to_string(), "x".into()];
        // Refused twice inside a NAT burst, then through: the caller sees
        // the pass and nothing else.
        let (old, calls) = scripted(vec![(255, REFUSED), (255, REFUSED), (0, "")]);
        let res = run_ssh_connecting(&cancel, &argv, &[], Duration::from_secs(1));
        assert_eq!(res.unwrap().0, 0);
        assert_eq!(*calls.lock().unwrap(), 3);
        // Refused every time: the tries run out and the refusal is reported.
        let script = vec![(255, REFUSED); SSH_CONNECT_RETRIES as usize + 1];
        let (_, calls) = scripted(script);
        let res = run_ssh_connecting(&cancel, &argv, &[], Duration::from_secs(1));
        assert_eq!(res.unwrap().0, SSH_EXIT_UNREACH);
        assert_eq!(*calls.lock().unwrap(), SSH_CONNECT_RETRIES as usize + 1);
        // A key the host refused, a changed host key, a command's own exit:
        // the session began (or sshd answered), so nothing is repeated.
        for (rc, err) in [
            (255, "hive@host: Permission denied (publickey)."),
            (255, "Host key verification failed."),
            (1, "harness failed"),
        ] {
            let (_, calls) = scripted(vec![(rc, err)]);
            let res = run_ssh_connecting(&cancel, &argv, &[], Duration::from_secs(1));
            assert_eq!(res.unwrap().0, rc, "{err}");
            assert_eq!(*calls.lock().unwrap(), 1, "{err}");
        }
        // A cancelled caller is not kept waiting for another try.
        let cancelled = hive_bus::CancellationToken::new();
        cancelled.cancel();
        let (_, calls) = scripted(vec![(255, REFUSED)]);
        let res = run_ssh_connecting(&cancelled, &argv, &[], Duration::from_secs(1));
        assert_eq!(res.unwrap().0, SSH_EXIT_UNREACH);
        assert_eq!(*calls.lock().unwrap(), 1);
        restore_run_ssh(old);
    }

    #[test]
    fn connect_failures_are_told_from_the_rest_of_ssh_stderr() {
        for began_not in [
            REFUSED,
            "ssh: connect to host 20.52.42.230 port 22: Operation timed out",
            "ssh: connect to host box port 22: No route to host",
            "kex_exchange_identification: Connection closed by remote host\r\nConnection closed by 1.2.3.4 port 22",
            "kex_exchange_identification: read: Connection reset by peer",
            "Connection timed out during banner exchange",
            "mux_client_request_session: session request failed: Session open refused by peer",
            "mux_client_read_exactly: read error: Connection reset by peer",
        ] {
            assert!(ssh_connect_failed(began_not), "{began_not}");
        }
        for began in [
            "hive@host: Permission denied (publickey).",
            "Host key verification failed.",
            "ssh: Could not resolve hostname nowhere.invalid: nodename nor servname provided",
            "ControlSocket /tmp/x already exists, disabling multiplexing",
            "",
        ] {
            assert!(!ssh_connect_failed(began), "{began}");
        }
    }

    #[test]
    fn every_session_to_a_machine_shares_one_connection() {
        // HIVE_HOME is process-wide: `new_store` (under `serial()` alone)
        // sets and reverts it, and a daemon test resets the sockets of the
        // home it sees, so the socket written below must not meet either.
        let _serial = crate::test_helpers::serial();
        let _guard = hive_testutil::env_lock();
        let home = tempfile::Builder::new()
            .prefix("ph")
            .tempdir_in("/tmp")
            .expect("home");
        let _home = hive_testutil::setenv("HIVE_HOME", home.path());
        let opts = ssh_options();
        // The home is read back resolved (`/tmp` is a link on macOS).
        let dir = format!(
            "{}/ssh",
            std::fs::canonicalize(home.path()).expect("home").display()
        );
        let pairs: Vec<(&str, &str)> = opts
            .chunks(2)
            .map(|c| (c[0].as_str(), c[1].as_str()))
            .collect();
        assert!(
            pairs.contains(&("-o", "ControlMaster=auto"))
                && pairs.contains(&("-o", "ControlPersist=600"))
                && pairs.contains(&("-o", &*format!("ControlPath={dir}/%C")))
                && pairs.contains(&("-o", "BatchMode=yes")),
            "{opts:?}"
        );
        assert!(
            std::fs::metadata(&dir).is_ok_and(|m| m.is_dir()),
            "{dir} was not made"
        );
        let mut hand = Row::new();
        hand.insert("address", json!("hive@hands-two"));
        let argv = ssh_command(&hand, &["probe".to_string()]).expect("argv");
        assert!(argv.iter().any(|a| a == "ControlMaster=auto"), "{argv:?}");

        // A socket left behind is removed when a daemon starts.
        std::fs::write(format!("{dir}/deadbeef"), "").expect("socket");
        assert_eq!(ssh_sockets_reset(), 1);
        assert!(std::fs::read_dir(&dir).expect("dir").next().is_none());

        // A home too deep for a socket path gives plain sessions.
        let deep = home.path().join("x".repeat(SSH_SOCKET_DIR_MAX));
        let _home = hive_testutil::setenv("HIVE_HOME", &deep);
        let opts = ssh_options();
        assert!(
            !opts.iter().any(|o| o.starts_with("Control")) && opts.len() == SSH_OPTIONS.len(),
            "{opts:?}"
        );
    }
}
