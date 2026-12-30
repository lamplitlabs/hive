//! The doctor (TASK-264): when the queue stands still, Hive looks into it
//! itself before the owner has to ask why.
//!
//! On 2026-12-11 forty jobs waited up to a day while the daemon only wrote
//! "disk floor"; a session the owner opened found the cause in minutes (44 GB
//! of swap behind one system program) and, beside it, stragglers of old jobs,
//! a project whose pull requests had been refused for days and failures
//! retried on a timer. The doctor is that session's first steps, kept:
//!
//! 1. **The standstill.** Jobs are queued, no run started and none finished
//!    for `doctor.after_minutes` (0 turns the doctor off). A deliberate stop
//!    (`stop`, the STOP file), the daily cap, a restart or console drain, a
//!    run in flight or a queue whose jobs only wait for their window
//!    (`restart_kinds`) never counts. It counts whatever the idle line says:
//!    on 12-11 the slots were free, the load 5 to 9 and the line read "no
//!    queued job for amistio-template".
//! 2. **Rung one, no model.** Fixed checks ([`readings`]), one finding on the
//!    brain project (area `fleet`, thread `doctor`) with what each read and
//!    what it means, then what is already Hive's to do: the reclaim ladder,
//!    the sweep, and ending stragglers in its own trash. One `doctor.checked`
//!    event holds the readings.
//! 3. **Rung two, a session.** Still standing `doctor.session_after_minutes`
//!    later, one `chat.start` on the bus: the hub's wake loop opens a session
//!    on the brain project with the finding, the readings, the daemon log's
//!    tail and the `queue-doctor` runbook. At most one doctor session is open,
//!    none while the last one waits on the owner, and `doctor.per_day` caps
//!    them. The session's agent asks before anything outside Hive
//!    (hive_harness::outside).
use crate::util::Row;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;

/// The event rung one records, with the readings.
pub const CHECKED_EVENT: &str = "doctor.checked";
/// The event rung two records beside the `chat.start` it publishes.
pub const SESSION_EVENT: &str = "doctor.session";
/// The board area and thread of the doctor's findings.
pub const AREA: &str = "fleet";
pub const THREAD: &str = "doctor";
/// The meta key the last check's summary lives under, for `hive status`.
pub const META_KEY: &str = "doctor";
/// Who a doctor session is created by: hive_harness's `DOCTOR_ACTOR`.
pub const DOCTOR_ACTOR: &str = "doctor";
/// The runbook skill the session's brief carries.
pub const SKILL_ID: &str = "SKILL-hive-queue-doctor";
/// Lines of daemon.log the session's brief carries.
pub const LOG_LINES: usize = 200;

/// What the tick knows that the store does not, for [`Doctor::tend`].
#[derive(Debug, Clone, Default)]
pub(crate) struct Tick {
    pub now: String,
    /// Active queued jobs.
    pub queued: i32,
    /// Runs in flight, any machine.
    pub inflight: usize,
    /// Runs this tick started.
    pub started: usize,
    /// Runs that finished since the last tick.
    pub finished: usize,
    /// Why nothing may start on purpose this tick, empty when nothing does
    /// (the daily cap, a restart or console drain, a queue that only waits
    /// for its window).
    pub deliberate: String,
    /// The holds this tick's dispatch saw (idle_hold.rs), as "label: reason".
    pub holds: Vec<String>,
    /// The daemon's idle reason this tick.
    pub idle: String,
}

/// One reading of the doctor's checks: what was read, and what it means.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reading {
    pub check: String,
    pub read: String,
    pub means: String,
}

/// What the last check found, kept under [`META_KEY`] for `hive status`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checked {
    /// When the queue began to stand still.
    pub since: String,
    /// When rung one ran.
    pub at: String,
    /// The cause in one sentence.
    pub cause: String,
    /// The finding's post id.
    #[serde(default)]
    pub post: String,
    /// The doctor session, once one started.
    #[serde(default)]
    pub session: String,
    /// The standstill is over.
    #[serde(default)]
    pub cleared: bool,
}

/// The daemon's doctor state across ticks.
#[derive(Debug, Default)]
pub(crate) struct Doctor {
    /// When the queue began to stand still; empty while it moves.
    since: String,
    /// Rung one ran for this standstill.
    checked: bool,
    /// Rung two started (or was refused) for this standstill.
    session_tried: bool,
}

impl Doctor {
    /// One tick: keeps the standstill's clock and runs the rungs when due.
    /// Returns lines for the daemon's log.
    pub(crate) fn tend(&mut self, s: &hive_store::Store, t: &Tick, actor: &str) -> Vec<String> {
        let after = s.setting_int("doctor.after_minutes");
        if after <= 0 {
            self.clear(s, &t.now);
            return Vec::new();
        }
        if !standing(t) {
            if !self.since.is_empty() {
                self.clear(s, &t.now);
            }
            return Vec::new();
        }
        if self.since.is_empty() {
            self.since = t.now.clone();
        }
        let waited = minutes_between(&self.since, &t.now);
        let mut lines = Vec::new();
        if !self.checked && waited >= after {
            self.checked = true;
            lines.extend(check(s, t, &self.since, actor));
        }
        let session_after = s.setting_int("doctor.session_after_minutes").max(0);
        if self.checked && !self.session_tried && waited >= after + session_after {
            self.session_tried = true;
            lines.extend(start_session(s, &t.now, &self.since, actor));
        }
        lines
    }

    fn clear(&mut self, s: &hive_store::Store, now: &str) {
        if self.since.is_empty() {
            return;
        }
        self.since.clear();
        self.checked = false;
        self.session_tried = false;
        if let Some(mut last) = last_checked(s)
            && !last.cleared
        {
            last.cleared = true;
            last.at = now.to_string();
            let _ = s.set_meta(META_KEY, &serde_json::to_string(&last).unwrap_or_default());
        }
    }
}

/// Whether this tick is part of a standstill: work queued, nothing started,
/// finished or in flight, and nothing stopped on purpose.
pub(crate) fn standing(t: &Tick) -> bool {
    t.queued > 0 && t.inflight == 0 && t.started == 0 && t.finished == 0 && t.deliberate.is_empty()
}

fn minutes_between(from: &str, to: &str) -> i64 {
    (crate::util::must_iso(to) - crate::util::must_iso(from)).num_minutes()
}

/// HH:MM of an ISO time.
fn clock(at: &str) -> String {
    at.get(11..16).unwrap_or(at).to_string()
}

/// The last check's summary.
pub fn last_checked(s: &hive_store::Store) -> Option<Checked> {
    let (v, ok) = s.meta(META_KEY).ok()?;
    if !ok || v.is_empty() {
        return None;
    }
    serde_json::from_str(&v).ok()
}

/// Rung one: the readings, the finding, Hive's own fixes, `doctor.checked`.
fn check(s: &hive_store::Store, t: &Tick, since: &str, actor: &str) -> Vec<String> {
    let mut found = readings(s, t);
    found.extend(fix(s, &t.now, actor));
    let cause = cause_of(&found);
    let queued = t.queued;
    let summary = crate::util::trunc(
        &format!(
            "queue stands still since {} UTC: {queued} job(s) queued, nothing started or finished; {cause}",
            clock(since)
        ),
        230,
    );
    let body = finding_body(&found, since, &t.now, queued);
    let brain = s
        .conn()
        .map(|c| crate::board::brain_project(&c))
        .unwrap_or_default();
    let post = if brain.0.is_empty() {
        String::new()
    } else {
        crate::board::create_post(
            s,
            t.now.clone(),
            crate::board::PostOpts {
                kind: "finding".into(),
                project: brain.str("slug"),
                area: AREA.into(),
                thread: THREAD.into(),
                summary: summary.clone(),
                body: body.clone(),
                agent: crate::board::actor_agent(s, actor.to_string()),
                date: t.now.clone(),
                ..Default::default()
            },
        )
        .map(|p| p.str("id"))
        .unwrap_or_default()
    };
    if let Ok(c) = s.conn() {
        crate::util::event_at(
            &c,
            &t.now,
            actor,
            CHECKED_EVENT,
            &brain.str("slug"),
            json!({"since": since, "queued": queued, "cause": cause, "post": post, "readings": found}),
        );
    }
    let checked = Checked {
        since: since.to_string(),
        at: t.now.clone(),
        cause: cause.clone(),
        post: post.clone(),
        session: String::new(),
        cleared: false,
    };
    let _ = s.set_meta(
        META_KEY,
        &serde_json::to_string(&checked).unwrap_or_default(),
    );
    vec![format!(
        "doctor: {summary}{}",
        if post.is_empty() {
            String::new()
        } else {
            format!(" ({post})")
        }
    )]
}

/// The cause in one sentence: the first reading that names something in
/// the way, else what the idle line said.
fn cause_of(found: &[Reading]) -> String {
    let first = found
        .iter()
        .find(|r| r.check != "idle line" && !r.means.starts_with("fine"))
        .or_else(|| found.iter().find(|r| r.check == "idle line"));
    match first {
        Some(r) if r.check == "idle line" => {
            format!("no check names a cause; the idle line reads \"{}\"", r.read)
        }
        Some(r) => format!("{}: {}", r.check, r.means),
        None => "no check names a cause; the session looks further".to_string(),
    }
}

fn finding_body(found: &[Reading], since: &str, now: &str, queued: i32) -> String {
    let mut body = format!(
        "{queued} job(s) queued and no run started or finished from {since} to {now}, with no stop, daily cap or drain in force. The doctor's fixed checks read:\n\n"
    );
    for r in found {
        body.push_str(&format!("- **{}**: {}. {}\n", r.check, r.read, r.means));
    }
    body.push_str(
        "\nIf the queue still stands after `doctor.session_after_minutes`, a doctor session opens on this project with these readings; it asks the owner before anything outside Hive.\n",
    );
    body
}

/// The fixed checks of rung one, each with what it read and what it means.
pub(crate) fn readings(s: &hive_store::Store, t: &Tick) -> Vec<Reading> {
    let mut out = Vec::new();
    out.push(disk_reading(s));
    out.push(load_reading(s));
    out.push(trash_reading(s));
    out.extend(executor_readings(s));
    out.push(Reading {
        check: "holds".into(),
        read: if t.holds.is_empty() {
            "none this tick".into()
        } else {
            t.holds.join("; ")
        },
        means: if t.holds.is_empty() {
            "fine: no daemon-wide hold names the standstill, so something no hold names is in the way".into()
        } else {
            "the daemon holds new runs for these reasons".into()
        },
    });
    out.push(Reading {
        check: "idle line".into(),
        read: if t.idle.is_empty() {
            "(none)".into()
        } else {
            t.idle.split("; ").collect::<Vec<_>>().join(" | ")
        },
        means: "what the daemon told itself this tick, part by part".into(),
    });
    let held = crate::repeat_hold::status_lines(s);
    out.push(Reading {
        check: "repeated failures".into(),
        read: if held.is_empty() {
            "none held".into()
        } else {
            held.join("; ")
        },
        means: if held.is_empty() {
            "fine: no failure repeats the same way".into()
        } else {
            "these failed the same way too often and wait for their input to change".into()
        },
    });
    let diverged = crate::forge::diverged_status_lines(s);
    out.push(Reading {
        check: "default branches".into(),
        read: if diverged.is_empty() {
            "none diverged".into()
        } else {
            diverged.join("; ")
        },
        means: if diverged.is_empty() {
            "fine: every default branch follows its upstream".into()
        } else {
            "finished work cannot be delivered until these follow their upstream".into()
        },
    });
    out.push(Reading {
        check: "self-update".into(),
        read: if crate::selfupdate::update_pending() {
            "a newer build is waiting".into()
        } else {
            "none waiting".into()
        },
        means: if crate::selfupdate::update_pending() {
            "the daemon keeps one slot free for the update".into()
        } else {
            "fine: no update holds a slot".into()
        },
    });
    out.push(verify_lock_reading(s, &t.now));
    out
}

/// Available space and usable memory in MiB, or `None` when unreadable.
#[derive(Serialize)]
pub struct Resources {
    pub storage_free_mb: Option<i32>,
    pub memory_free_mb: Option<i64>,
    pub storage_low: bool,
    pub memory_low: bool,
}

/// Just the two machine probes the hub polls, without running a diagnosis.
pub fn resources(s: &hive_store::Store) -> Resources {
    let work = crate::executor::local_work_root(s);
    // Before the first run, measure the parent rather than creating work/ on GET.
    let path = if matches!(work.try_exists(), Ok(false)) {
        Path::new(&s.home)
    } else {
        &work
    };
    resource_reading(
        crate::executor::try_free_mb(path),
        crate::util::setting_int(s, "daemon.min_free_mb"),
        crate::daemon_load::pressure(),
    )
}

fn resource_reading(
    storage_free_mb: Option<i32>,
    floor: i32,
    pressure: crate::daemon_load::Pressure,
) -> Resources {
    Resources {
        storage_free_mb,
        memory_free_mb: pressure.free_mem_mb,
        storage_low: floor > 0 && storage_free_mb.is_some_and(|free| free < floor),
        memory_low: pressure.mem_warning
            || pressure.mem_critical
            || pressure
                .free_mem_mb
                .is_some_and(|free| free < crate::daemon_load::MIN_FREE_MEM_MB),
    }
}

fn disk_reading(s: &hive_store::Store) -> Reading {
    let work = crate::executor::local_work_root(s);
    let free = crate::executor::free_mb(&work);
    let floor = s.setting_int("daemon.min_free_mb").max(0);
    let swap = crate::swapuse::read(&work)
        .map(|w| w.sentence())
        .unwrap_or_default();
    let ladder = crate::reclaim::last_reclaim_since(s, "")
        .map(|r| r.note())
        .unwrap_or_default();
    let under = floor > 0 && i64::from(free) < floor;
    let mut read = format!(
        "{free} MB free on {} against daemon.min_free_mb {floor}",
        work.display()
    );
    if !swap.is_empty() {
        read.push_str(&format!("; {swap}"));
    }
    Reading {
        check: "disk".into(),
        read,
        means: if under {
            if ladder.is_empty() {
                "the disk is under the floor, so nothing new starts until space returns".into()
            } else {
                format!("the disk is under the floor, so nothing new starts. {ladder}")
            }
        } else if let Some(waits) = crate::diskroom::queue_waits(s) {
            format!("the disk is over the floor, but {waits}")
        } else {
            "fine: the disk is over the floor".into()
        },
    }
}

fn load_reading(s: &hive_store::Store) -> Reading {
    let machine = crate::daemon_load::Machine::detect();
    let limits = crate::daemon_load::limits(s, &machine, 0);
    let pressure = crate::daemon_load::pressure();
    let hold = crate::daemon_load::hold_reason(&limits, &pressure);
    let load = pressure
        .load1
        .map_or("no load reading".to_string(), |l| format!("load {l:.1}"));
    let mem = pressure
        .free_mem_mb
        .map_or("no memory reading".to_string(), |m| {
            format!("{m} MB usable memory")
        });
    let busiest = busiest_programs(5);
    let mut read = format!(
        "{load} against the line {:.0} on {} CPUs, {mem}",
        limits.max_load, limits.cpus
    );
    if !busiest.is_empty() {
        read.push_str(&format!("; most processes: {busiest}"));
    }
    Reading {
        check: "memory and load".into(),
        read,
        means: match hold {
            Some(h) => format!("the load governor holds new runs: {h}"),
            None => "fine: the governor would start a run".into(),
        },
    }
}

/// The programs with the most processes, by name and count ("Simulator
/// x284, cargo x3"): on 12-11 a load of 118 came from 284 iOS simulator
/// processes, not from Hive's three jobs.
pub(crate) fn busiest_programs(top: usize) -> String {
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for p in hive_hand_core::procs::list_processes() {
        *counts.entry(p.name).or_default() += 1;
    }
    busiest_of(counts, top)
}

pub(crate) fn busiest_of(counts: std::collections::BTreeMap<String, usize>, top: usize) -> String {
    let mut list: Vec<(String, usize)> =
        counts.into_iter().filter(|(n, _)| !n.is_empty()).collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list.into_iter()
        .take(top)
        .map(|(n, c)| format!("{n} x{c}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn trash_reading(s: &hive_store::Store) -> Reading {
    let trash = hive_hand_core::trash::trash_dir(Path::new(&s.home));
    let found = hive_hand_core::procs::processes_under(&trash);
    Reading {
        check: "stragglers in Hive's trash".into(),
        read: if found.is_empty() {
            format!("no process works under {}", trash.display())
        } else {
            format!(
                "{} process(es) work under {}: {}",
                found.len(),
                trash.display(),
                found
                    .iter()
                    .take(5)
                    .map(|p| format!("pid {} ({})", p.pid, p.name))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        },
        means: if found.is_empty() {
            "fine: nothing of an old job is left running".into()
        } else {
            "left by old jobs; they are Hive's, so the doctor ends them".into()
        },
    }
}

/// Every executor: what it serves, and why each queued job cannot go there.
fn executor_readings(s: &hive_store::Store) -> Vec<Reading> {
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    let queued = crate::util::query_rows(
        &conn,
        "SELECT j.id, j.project, j.kind, j.needs FROM jobs j JOIN projects p ON p.slug = j.project WHERE j.status = 'queued' AND p.status = 'active' ORDER BY j.priority DESC, j.created_at LIMIT 200",
        &[],
    )
    .unwrap_or_default();
    let mut out = Vec::new();
    for e in crate::executor::executor_rows(s, true) {
        let name = e.str("name");
        let caps = crate::executor::caps(&e);
        let serves = if crate::executor::executor_projects(&e).is_empty() {
            "every project".to_string()
        } else {
            e.str("projects")
        };
        let (fit, why) = fits_of(&e, &caps, &queued);
        let status = e.str("status");
        let note = e.str("probe_note");
        let mut read = format!(
            "{name} ({}, {status}) serves {serves}, offers {}",
            e.str("kind"),
            caps.iter().cloned().collect::<Vec<_>>().join(",")
        );
        if !note.is_empty() {
            read.push_str(&format!("; probe: {}", crate::util::trunc(&note, 160)));
        }
        let means = if status != "active" {
            format!("it takes no job while {status}")
        } else if queued.is_empty() || fit == queued.len() {
            format!("fine: {fit} queued job(s) could go there")
        } else {
            format!(
                "{fit} of {} queued job(s) could go there; the rest cannot: {}",
                queued.len(),
                why.join("; ")
            )
        };
        out.push(Reading {
            check: format!("executor {name}"),
            read,
            means,
        });
    }
    out
}

/// How many of `queued` executor `e` could take, and why the others cannot
/// (grouped: "3 need macos").
fn fits_of(
    e: &Row,
    caps: &std::collections::BTreeSet<String>,
    queued: &[Row],
) -> (usize, Vec<String>) {
    let mut fit = 0;
    let mut why: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for j in queued {
        if !crate::executor::executor_allows(e, &j.str("project")) {
            *why.entry(format!("{} is not served", j.str("project")))
                .or_default() += 1;
            continue;
        }
        let missing = hive_hand_core::needs::missing(&j.str("needs"), caps);
        if !missing.is_empty() {
            *why.entry(format!("need {}", missing.join(",")))
                .or_default() += 1;
            continue;
        }
        fit += 1;
    }
    (
        fit,
        why.into_iter().map(|(w, n)| format!("{n} {w}")).collect(),
    )
}

fn verify_lock_reading(s: &hive_store::Store, now: &str) -> Reading {
    let locks = Path::new(&s.home).join("locks");
    let mut held = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&locks) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.ends_with(".lock") {
                continue;
            }
            let path = e.path();
            let Ok(target) = std::fs::read_link(&path) else {
                continue;
            };
            let pid = target.display().to_string();
            let age = std::fs::symlink_metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|m| crate::run::wall_clock().duration_since(m).ok())
                .map(|d| d.as_secs() / 60)
                .unwrap_or(0);
            let alive = pid.parse::<i32>().is_ok_and(crate::sweep::process_alive);
            held.push((name, pid, age, alive));
        }
    }
    let _ = now;
    if held.is_empty() {
        return Reading {
            check: "verify lock".into(),
            read: "no verify lock is held".into(),
            means: "fine: no check waits on another".into(),
        };
    }
    let dead = held.iter().any(|h| !h.3);
    Reading {
        check: "verify lock".into(),
        read: held
            .iter()
            .map(|(n, p, a, alive)| {
                format!(
                    "{n} held by pid {p} for {a} min{}",
                    if *alive { "" } else { " (the pid is gone)" }
                )
            })
            .collect::<Vec<_>>()
            .join("; "),
        means: if dead {
            "a lock whose holder is gone is cleared by the next check that waits on it".into()
        } else {
            "checks take turns behind the holder".into()
        },
    }
}

/// What is already Hive's to do and no more: the reclaim ladder (which runs
/// only under the floor), the sweep, and ending stragglers in its own trash.
fn fix(s: &hive_store::Store, now: &str, actor: &str) -> Vec<Reading> {
    let mut out = Vec::new();
    if s.setting("daemon.sweep", "on") == "off" {
        out.push(Reading {
            check: "fixes".into(),
            read: "daemon.sweep is off".into(),
            means: "fine: the doctor freed nothing, as the owner set".into(),
        });
        return out;
    }
    let projects = s
        .conn()
        .map(|c| crate::board::project_rows(&c, false))
        .unwrap_or_default();
    let inflight = std::collections::BTreeMap::new();
    let mut did = Vec::new();
    if crate::executor::disk_floor_hold(s).is_some() {
        let r = crate::reclaim::reclaim(
            s,
            projects.clone(),
            now.to_string(),
            actor.to_string(),
            inflight.clone(),
            false,
            false,
            crate::util::home_dir(),
        );
        crate::reclaim::record_reclaim(s, &r, actor);
        did.push(format!(
            "the reclaim ladder freed {}",
            crate::sweep::size_text(r.freed as i64)
        ));
    }
    let trash = hive_hand_core::trash::trash_dir(Path::new(&s.home));
    let killed = hive_hand_core::procs::kill_tree_under(&trash);
    if !killed.is_empty() {
        did.push(format!(
            "ended {} straggler(s) in Hive's trash: {}",
            killed.len(),
            killed
                .iter()
                .take(5)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let rep = crate::sweep::sweep(
        s,
        projects,
        now.to_string(),
        crate::sweep::SweepOpts {
            actor: actor.to_string(),
            inflight,
            user_home: crate::util::home_dir(),
            ..Default::default()
        },
    );
    let swept = crate::sweep::sweep_lines(rep.clone());
    crate::sweep::record_sweep(s, rep, now.to_string(), actor.to_string());
    if !swept.is_empty() {
        did.push(format!("the sweep: {}", swept.join("; ")));
    }
    out.push(Reading {
        check: "fixes".into(),
        read: if did.is_empty() {
            "the sweep found nothing to free".into()
        } else {
            did.join("; ")
        },
        means: "fine: only Hive's own things, as the doctor may unasked".into(),
    });
    out
}

/// Rung two: one `chat.start` for a doctor session on the brain project,
/// unless one is open, the last waits on the owner, or `doctor.per_day` is
/// spent.
fn start_session(s: &hive_store::Store, now: &str, since: &str, actor: &str) -> Vec<String> {
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    let brain = crate::board::brain_project(&conn);
    if brain.0.is_empty() {
        return vec!["doctor: no brain project to open a session on".into()];
    }
    if let Some(open) = open_session(s) {
        return vec![format!(
            "doctor: session {} is still open ({}); no second one",
            open.0, open.1
        )];
    }
    let cap = s.setting_int("doctor.per_day");
    let today = sessions_today(s, now);
    if today >= cap {
        return vec![format!(
            "doctor: {today} of doctor.per_day {cap} sessions today; none more until midnight UTC"
        )];
    }
    let slug = brain.str("slug");
    let title = format!("Doctor: the queue stands still since {}", clock(since));
    let text = session_brief(s, since);
    s.event(
        actor,
        hive_harness::conversation::START_ACTION,
        &slug,
        json!({"title": title, "project": slug, "text": text, "doctor": true}),
    )
    .ok();
    crate::util::event_at(
        &conn,
        now,
        actor,
        SESSION_EVENT,
        &slug,
        json!({"since": since, "title": title}),
    );
    if let Some(mut last) = last_checked(s) {
        last.session = "starting".into();
        let _ = s.set_meta(META_KEY, &serde_json::to_string(&last).unwrap_or_default());
    }
    vec![format!(
        "doctor: asked the hub for a session on {slug}: {title}"
    )]
}

/// The open doctor session and its status: one the doctor created that is
/// neither ended, closed nor archived.
pub fn open_session(s: &hive_store::Store) -> Option<(String, String)> {
    let conn = s.conn().ok()?;
    conn.query_row(
        "SELECT id, status FROM conversations WHERE created_by = ? AND status IN ('idle','running','waiting','decision') ORDER BY created_at DESC LIMIT 1",
        [DOCTOR_ACTOR],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    )
    .ok()
}

fn sessions_today(s: &hive_store::Store, now: &str) -> i64 {
    let day = format!("{}%", now.get(..10).unwrap_or(now));
    s.conn()
        .ok()
        .and_then(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM events WHERE action = ? AND at LIKE ?",
                rusqlite::params![SESSION_EVENT, day],
                |r| r.get::<_, i64>(0),
            )
            .ok()
        })
        .unwrap_or(0)
}

/// The session's first message: the finding, the readings, the daemon log's
/// tail and the runbook.
fn session_brief(s: &hive_store::Store, since: &str) -> String {
    let last = last_checked(s).unwrap_or_default();
    let readings = s
        .conn()
        .ok()
        .and_then(|c| {
            c.query_row(
                "SELECT detail FROM events WHERE action = ? ORDER BY seq DESC LIMIT 1",
                [CHECKED_EVENT],
                |r| r.get::<_, String>(0),
            )
            .ok()
        })
        .and_then(|d| serde_json::from_str::<serde_json::Value>(&d).ok())
        .and_then(|v| serde_json::from_value::<Vec<Reading>>(v["readings"].clone()).ok())
        .unwrap_or_default();
    let mut text = format!(
        "The queue stands still since {since}: jobs are queued and no run started or finished, with no stop, daily cap or drain in force. The daemon's fixed checks ran and freed what is Hive's own; the queue still stands. Find the cause and clear what is Hive's to clear. Ask the owner (the question tool, yes or no, the exact act and what is kept) before anything outside Hive: a project checkout, another program's process, a rented machine, a system service, anything under the home outside HIVE_HOME. End with a finding on the board (area {AREA}, thread {THREAD}) that names the cause, what you did and what waits on the owner, and suggest a task (hive task suggest) for any defect in Hive you met.\n\n"
    );
    text.push_str(&format!("## The finding\n\n{}", last.cause));
    if !last.post.is_empty() {
        text.push_str(&format!(" (post {})", last.post));
    }
    text.push_str("\n\n## The readings\n\n");
    for r in &readings {
        text.push_str(&format!("- **{}**: {}. {}\n", r.check, r.read, r.means));
    }
    let runbook = hive_records::bundle::framework_bundle()
        .ok()
        .and_then(|b| b.records.into_iter().find(|r| r.id == SKILL_ID))
        .map(|r| r.body)
        .unwrap_or_default();
    if !runbook.is_empty() {
        text.push_str("\n## The runbook (skill queue-doctor)\n\n");
        text.push_str(runbook.trim_end());
        text.push('\n');
    }
    let log = std::fs::read_to_string(Path::new(&s.home).join("logs").join("daemon.log"))
        .unwrap_or_default();
    let tail = crate::executor::last_lines(&log, LOG_LINES);
    if !tail.is_empty() {
        text.push_str(&format!(
            "\n## The last {} lines of daemon.log\n\n```\n{}\n```\n",
            tail.len(),
            tail.join("\n")
        ));
    }
    text
}

/// The `hive status` line while a standstill or an open doctor session
/// exists: "checked HH:MM: <cause>; session <id> waits on you".
pub fn status_line(s: &hive_store::Store) -> Option<String> {
    let open = open_session(s);
    let last = last_checked(s);
    let standing = last.as_ref().is_some_and(|l| !l.cleared);
    if !standing && open.is_none() {
        return None;
    }
    let mut line = match &last {
        Some(l) => format!("checked {}: {}", clock(&l.at), l.cause),
        None => "a doctor session is open".to_string(),
    };
    match open {
        Some((id, status)) if status == "waiting" || status == "decision" => {
            line.push_str(&format!("; session {id} waits on you"));
        }
        Some((id, status)) => line.push_str(&format!("; session {id} is {status}")),
        None => {
            if let Some(l) = &last
                && l.session == "starting"
            {
                line.push_str("; a session starts with the hub");
            }
        }
    }
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::*;
    use crate::test_helpers_daemon::{exec1, queued_job, store_with_projects};

    #[test]
    fn resources_distinguish_missing_readings_from_zero_and_respect_floors() {
        use crate::daemon_load::{MIN_FREE_MEM_MB, Pressure};
        let unknown = resource_reading(None, 100, Pressure::default());
        assert_eq!(unknown.storage_free_mb, None);
        assert_eq!(unknown.memory_free_mb, None);
        assert!(!unknown.storage_low && !unknown.memory_low);

        let at_floor = Pressure {
            free_mem_mb: Some(MIN_FREE_MEM_MB),
            ..Pressure::default()
        };
        let ok = resource_reading(Some(100), 100, at_floor);
        assert!(!ok.storage_low && !ok.memory_low);
        let low = resource_reading(
            Some(0),
            100,
            Pressure {
                free_mem_mb: Some(MIN_FREE_MEM_MB - 1),
                ..at_floor
            },
        );
        assert!(low.storage_low && low.memory_low);
        assert!(!resource_reading(Some(0), 0, at_floor).storage_low);
    }

    #[test]
    fn resources_warn_on_os_pressure_even_without_a_memory_count() {
        use crate::daemon_load::Pressure;
        for pressure in [
            Pressure {
                mem_warning: true,
                ..crate::daemon_load::CALM
            },
            Pressure {
                mem_critical: true,
                ..Pressure::default()
            },
        ] {
            assert!(resource_reading(None, 0, pressure).memory_low);
        }
    }

    fn standstill(now: &str) -> Tick {
        Tick {
            now: now.into(),
            queued: 3,
            idle: "no queued job for proj".into(),
            ..Default::default()
        }
    }

    fn count(s: &hive_store::Store, sql: &str) -> i64 {
        s.conn().unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn brain_store() -> TestStore {
        let s = store_with_projects(&["proj"]);
        exec1(&s, "UPDATE projects SET brain = 1 WHERE slug = 'proj'", &[]);
        for id in ["job-a", "job-b", "job-c"] {
            queued_job(&s, id, "proj", "task", "task:TASK-1");
        }
        s.set_setting("human", "daemon.sweep", "off").unwrap();
        s
    }

    /// Jobs queued, nothing started or finished for doctor.after_minutes:
    /// one `doctor.checked` event and one finding; a second tick writes
    /// neither again.
    /// 2026-12-30: 158 MB above the floor, 51 of 52 jobs in projects that need
    /// more, one small project that fits, and the doctor called the disk fine.
    #[test]
    fn the_disk_is_named_when_most_of_the_queue_does_not_fit_above_the_floor() {
        let _serial = serial();
        let s = store_with_projects(&["proj", "small"]);
        for (k, v) in [("daemon.min_free_mb", "10240"), ("daemon.setup_mb", "1024")] {
            s.set_setting(hive_store::HUMAN_AGENT, k, v).unwrap();
        }
        exec1(
            &s,
            "INSERT INTO runs (id, job_id, agent, project, started_at, finished_at, status, executor, work_mb) VALUES ('r-small', 'j-old', 'w', 'small', ?, ?, 'done', 'local', 4)",
            &[&TEST_NOW, &TEST_NOW],
        );
        exec1(
            &s,
            "INSERT INTO briefs (run_id, job_id, agent, text, at) VALUES ('r-small', 'j-old', 'w', 'b', ?)",
            &[&TEST_NOW],
        );
        queued_job(&s, "job-a", "proj", "task", "t");
        queued_job(&s, "job-b", "proj", "task", "t");
        queued_job(&s, "job-s", "small", "task", "t");
        {
            let _free = crate::executor::pin_free_mb(10_398);
            let r = disk_reading(&s);
            assert_eq!(
                r.means,
                "the disk is over the floor, but 2 of 3 queued job(s) need more disk than the 158 MB above daemon.min_free_mb 10240: proj (1024 MB); free disk on this machine, or lower the floor"
            );
            assert!(cause_of(&[r]).starts_with("disk: "));
            // With most of the queue able to start, the disk is not the cause.
            queued_job(&s, "job-t", "small", "task", "t");
            assert!(disk_reading(&s).means.starts_with("fine"));
            exec1(&s, "DELETE FROM jobs WHERE id = 'job-t'", &[]);
            // The admission off holds nothing.
            s.set_setting(hive_store::HUMAN_AGENT, "daemon.setup_mb", "0")
                .unwrap();
            assert!(disk_reading(&s).means.starts_with("fine"));
            s.set_setting(hive_store::HUMAN_AGENT, "daemon.setup_mb", "1024")
                .unwrap();
        }
        let _free = crate::executor::pin_free_mb(500_000);
        assert!(disk_reading(&s).means.starts_with("fine"));
    }

    #[test]
    fn a_standstill_past_after_minutes_writes_one_check_and_one_finding() {
        let _serial = serial();
        let s = brain_store();
        let _free = crate::executor::pin_free_mb(500_000);
        let mut d = Doctor::default();
        assert!(
            d.tend(&s, &standstill("2026-09-06T10:00:00Z"), "daemon")
                .is_empty()
        );
        assert!(
            d.tend(&s, &standstill("2026-09-06T10:29:00Z"), "daemon")
                .is_empty()
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) FROM events WHERE action = 'doctor.checked'"
            ),
            0
        );
        let lines = d.tend(&s, &standstill("2026-09-06T10:30:00Z"), "daemon");
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("doctor: queue stands still since 10:00 UTC")),
            "{lines:?}"
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) FROM events WHERE action = 'doctor.checked'"
            ),
            1
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) FROM posts WHERE kind = 'finding' AND area = 'fleet' AND thread = 'doctor' AND project = 'proj'"
            ),
            1
        );
        let body: String = s
            .conn()
            .unwrap()
            .query_row("SELECT body FROM posts WHERE thread = 'doctor'", [], |r| {
                r.get(0)
            })
            .unwrap();
        for check in [
            "**disk**",
            "**memory and load**",
            "**stragglers in Hive's trash**",
            "**executor local**",
            "**holds**",
            "**idle line**",
            "**repeated failures**",
            "**default branches**",
            "**self-update**",
            "**verify lock**",
            "**fixes**",
        ] {
            assert!(body.contains(check), "{check} missing:\n{body}");
        }
        d.tend(&s, &standstill("2026-09-06T10:31:00Z"), "daemon");
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) FROM events WHERE action = 'doctor.checked'"
            ),
            1
        );
        assert_eq!(
            count(&s, "SELECT COUNT(*) FROM posts WHERE thread = 'doctor'"),
            1
        );
        let status = status_line(&s).unwrap();
        assert!(status.starts_with("checked 10:30: "), "{status}");
    }

    /// A deliberate stop (stop=1, the daily cap, a restart drain) or a run in
    /// flight never counts as a standstill.
    #[test]
    fn a_deliberate_stop_or_a_run_in_flight_is_no_standstill() {
        let _serial = serial();
        let s = brain_store();
        let _free = crate::executor::pin_free_mb(500_000);
        type Case = (&'static str, Box<dyn Fn(&mut Tick)>);
        let cases: Vec<Case> = vec![
            (
                "stop=1",
                Box::new(|t: &mut Tick| {
                    t.deliberate = "stopped: the runner is stopped in the store".into()
                }),
            ),
            (
                "daily cap",
                Box::new(|t: &mut Tick| t.deliberate = crate::run::daily_cap_reason(2, 2)),
            ),
            (
                "restart drain",
                Box::new(|t: &mut Tick| {
                    t.deliberate = "restart drain: waiting for 2 run(s)".into()
                }),
            ),
            ("run in flight", Box::new(|t: &mut Tick| t.inflight = 1)),
            ("a run started", Box::new(|t: &mut Tick| t.started = 1)),
            ("a run finished", Box::new(|t: &mut Tick| t.finished = 1)),
            ("nothing queued", Box::new(|t: &mut Tick| t.queued = 0)),
        ];
        for (name, set) in cases {
            let mut d = Doctor::default();
            for minute in [0, 30, 45, 60, 120] {
                let mut t = standstill(&crate::util::plus_minutes(
                    "2026-09-06T10:00:00Z",
                    f64::from(minute),
                ));
                set(&mut t);
                assert!(!standing(&t), "{name}");
                assert!(d.tend(&s, &t, "daemon").is_empty(), "{name}");
            }
        }
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) FROM events WHERE action LIKE 'doctor.%'"
            ),
            0
        );
        assert!(status_line(&s).is_none());
        // A run that starts in the middle resets the clock.
        let mut d = Doctor::default();
        d.tend(&s, &standstill("2026-09-06T10:00:00Z"), "daemon");
        let mut moving = standstill("2026-09-06T10:20:00Z");
        moving.started = 1;
        d.tend(&s, &moving, "daemon");
        assert!(
            d.tend(&s, &standstill("2026-09-06T10:40:00Z"), "daemon")
                .is_empty()
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) FROM events WHERE action = 'doctor.checked'"
            ),
            0
        );
    }

    /// Still standing doctor.session_after_minutes later: one `chat.start`;
    /// a second standstill while that session is open starts none;
    /// doctor.per_day caps a day.
    #[test]
    fn a_standing_queue_starts_one_doctor_session_and_no_second() {
        let _serial = serial();
        let s = brain_store();
        let _free = crate::executor::pin_free_mb(500_000);
        let starts = || {
            count(
                &s,
                "SELECT COUNT(*) FROM events WHERE action = 'chat.start'",
            )
        };
        let mut d = Doctor::default();
        d.tend(&s, &standstill("2026-09-06T10:00:00Z"), "daemon");
        d.tend(&s, &standstill("2026-09-06T10:30:00Z"), "daemon");
        assert_eq!(starts(), 0, "rung two waits session_after_minutes");
        let lines = d.tend(&s, &standstill("2026-09-06T10:45:00Z"), "daemon");
        assert!(
            lines
                .iter()
                .any(|l| l.contains("asked the hub for a session on proj")),
            "{lines:?}"
        );
        assert_eq!(starts(), 1);
        let detail: String = s
            .conn()
            .unwrap()
            .query_row(
                "SELECT detail FROM events WHERE action = 'chat.start'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&detail).unwrap();
        assert_eq!(v["project"], "proj");
        assert_eq!(v["doctor"], true);
        assert_eq!(v["title"], "Doctor: the queue stands still since 10:00");
        let text = v["text"].as_str().unwrap();
        assert!(
            text.contains("## The finding") && text.contains("**disk**"),
            "{text}"
        );
        assert!(
            text.contains("## The runbook (skill queue-doctor)"),
            "{text}"
        );
        d.tend(&s, &standstill("2026-09-06T11:30:00Z"), "daemon");
        assert_eq!(starts(), 1, "one per standstill");
        // The hub opened it (as the doctor): a new standstill while it is
        // open starts none.
        exec1(
            &s,
            "INSERT INTO conversations (id, title, project, status, created_by, created_at, updated_at) VALUES ('chat-doc-1', 'Doctor', 'proj', 'waiting', 'doctor', ?, ?)",
            &[&"2026-09-06T10:46:00Z", &"2026-09-06T10:46:00Z"],
        );
        let line = status_line(&s).unwrap();
        assert!(
            line.ends_with("; session chat-doc-1 waits on you"),
            "{line}"
        );
        let mut moving = standstill("2026-09-06T12:00:00Z");
        moving.started = 1;
        d.tend(&s, &moving, "daemon");
        for m in [0, 30, 45] {
            d.tend(
                &s,
                &standstill(&crate::util::plus_minutes(
                    "2026-09-06T12:10:00Z",
                    f64::from(m),
                )),
                "daemon",
            );
        }
        assert_eq!(starts(), 1, "none while one is open");
        // Closed, the next standstill may start one, up to doctor.per_day.
        exec1(&s, "UPDATE conversations SET status = 'closed'", &[]);
        s.set_setting("human", "doctor.per_day", "2").unwrap();
        let mut run = |at: &str| {
            let mut moving = standstill(at);
            moving.started = 1;
            d.tend(&s, &moving, "daemon");
            for m in [10, 40, 55] {
                d.tend(
                    &s,
                    &standstill(&crate::util::plus_minutes(at, f64::from(m))),
                    "daemon",
                );
            }
        };
        run("2026-09-06T14:00:00Z");
        assert_eq!(starts(), 2);
        exec1(&s, "UPDATE conversations SET status = 'closed'", &[]);
        run("2026-09-06T16:00:00Z");
        assert_eq!(starts(), 2, "doctor.per_day caps the day");
        run("2026-09-07T01:00:00Z");
        assert_eq!(starts(), 3, "a new day");
    }

    #[test]
    fn the_doctor_is_off_at_zero_minutes() {
        let _serial = serial();
        let s = brain_store();
        s.set_setting("human", "doctor.after_minutes", "0").unwrap();
        let mut d = Doctor::default();
        for m in [0, 60, 600] {
            d.tend(
                &s,
                &standstill(&crate::util::plus_minutes(
                    "2026-09-06T10:00:00Z",
                    f64::from(m),
                )),
                "daemon",
            );
        }
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) FROM events WHERE action LIKE 'doctor.%'"
            ),
            0
        );
    }

    #[test]
    fn the_busiest_programs_are_named_with_their_count() {
        let mut c = std::collections::BTreeMap::new();
        c.insert("launchd_sim".to_string(), 284);
        c.insert("cargo".to_string(), 3);
        c.insert("zsh".to_string(), 3);
        c.insert(String::new(), 900);
        assert_eq!(busiest_of(c, 2), "launchd_sim x284, cargo x3");
    }
}
