#![allow(dead_code, clippy::too_many_arguments)]

use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
#[cfg(unix)]
use std::os::unix::fs as unix_fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use crate::util::Row;
pub(crate) use hive_hand_core::worktree::{
    WorktreeEntry, disk_usage, parse_worktrees, same_path, size_text,
};

pub(crate) const SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(10 * 60);
pub(crate) const FINISHED_WORK_GRACE: std::time::Duration = std::time::Duration::from_secs(60 * 60);
pub(crate) static SWEEP_JOB_ENTRY_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^(job-[0-9]{8}T[0-9]{6}Z-[0-9a-f]{6,})(\.[A-Za-z0-9_.-]+)?$")
        .expect("sweep job regex")
});
/// The worktree a landing ran in and, with the `.tmp` suffix, the `TMPDIR`
/// its setup and verify commands were given (land.rs).
pub(crate) static SWEEP_LAND_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^land-(.+)-([0-9]+)(\.tmp)?$").expect("sweep land regex"));
/// The worktree a check or watch script ran in (`schedule_script`), named
/// after the schedule and the daemon's pid.
pub(crate) static SWEEP_SCHED_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^sched-(SCHED-[0-9]+)-([0-9]+)$").expect("sweep schedule regex")
});
pub(crate) static SWEEP_RUN_LOG_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^(run-[0-9]{8}T[0-9]{6}Z-[0-9a-f]{6,})\.log$").expect("sweep run log regex")
});
pub(crate) static SWEEP_BRANCH_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^hive/([^/]+)/(job-[0-9]{8}T[0-9]{6}Z-[0-9a-f]{6,})$")
        .expect("sweep branch regex")
});
pub(crate) static SWEEP_KINDS: &[&str] = &[
    "job",
    "clone",
    "measure",
    "worktree",
    "stray-worktree",
    "temp",
    "branch",
    "ref",
    "scratch",
    "log",
    "transcript",
    "artifact",
    "trajectory",
    "session",
    "brief",
    "patch",
    "binary",
    "cache",
    "store",
];

#[derive(Debug, Clone, Default)]
pub(crate) struct SweepOpts {
    pub dry_run: bool,
    pub actor: String,
    pub inflight: BTreeMap<String, bool>,
    /// The disk is under `daemon.min_free_mb` (reclaim.rs): the windows that
    /// only keep disposable things around for convenience shrink - a finished
    /// job's clone goes at once, a work entry of a job this store never heard
    /// of after the grace, run logs and transcripts over a day old, build
    /// caches idle an hour. What the owner may still want (patches, briefs,
    /// branches) keeps its usual window.
    pub pressure: bool,
    /// The owner's home, where the other agent programs keep their sessions
    /// (runners.rs). Empty skips that pass, so a sweep in a test never looks
    /// at the machine's own `~/.copilot`; the daemon and `hive sweep` pass
    /// `crate::util::home_dir()`.
    pub user_home: String,
}

/// The keep windows the pressure mode shortens to.
pub(crate) const PRESSURE_KEEP: Duration = Duration::from_secs(24 * 3600);
pub(crate) const PRESSURE_CACHE_KEEP: Duration = Duration::from_secs(3600);
pub(crate) const PRESSURE_VACUUM_FREE: i64 = 64 << 20;
/// How long a closed hub session keeps its temp folder (`work/chat/<id>/tmp`,
/// its commands' `TMPDIR`), and how long under the disk floor.
pub(crate) const CHAT_TMP_KEEP: Duration = Duration::from_secs(24 * 3600);
pub(crate) const PRESSURE_CHAT_TMP_KEEP: Duration = Duration::from_secs(3600);
/// Under the disk floor, how long a closed session keeps a clean worktree
/// whose branch is on the default branch: `attach_workspace` checks it out
/// again from the kept branch when a message reopens the session.
pub(crate) const PRESSURE_CHAT_KEEP: Duration = Duration::from_secs(4 * 3600);
/// What a held checkout of a closed session gives back under the disk floor:
/// folders an install or a build makes again.
const CHAT_INSTALL_DIRS: &[&str] = &["node_modules", ".next"];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Swept {
    #[serde(rename = "kind")]
    pub kind: String,
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "project", default, skip_serializing_if = "String::is_empty")]
    pub project: String,
    #[serde(rename = "why")]
    pub why: String,
    #[serde(rename = "bytes", default)]
    pub bytes: i64,
    #[serde(rename = "patch", default, skip_serializing_if = "String::is_empty")]
    pub patch: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct SweepReport {
    #[serde(rename = "at")]
    pub at: String,
    #[serde(rename = "dry_run")]
    pub dry_run: bool,
    #[serde(rename = "removed")]
    pub removed: Vec<Swept>,
    #[serde(rename = "held")]
    pub held: Vec<Swept>,
    #[serde(rename = "errors")]
    pub errors: Vec<String>,
    #[serde(rename = "cargo_target", default)]
    pub cargo_target: Vec<CargoTargetSweep>,
    /// The runners note this pass built (runners.rs): what the sweep saw in
    /// the owner's home, so a `hive sweep --dry-run --json` shows this pass's
    /// view instead of the last saved one. None when the pass was skipped
    /// (an empty `user_home`), and the caller falls back to the saved note.
    #[serde(rename = "runners", default, skip_serializing_if = "Option::is_none")]
    pub runners: Option<crate::runners::RunnersNote>,
    /// The processes this pass ended (or, on a dry run, would end) because
    /// they still worked in a folder already discarded into `work/.trash`:
    /// one line each, `pid N (name)` as the run log writes them.
    #[serde(rename = "stragglers", default, skip_serializing_if = "Vec::is_empty")]
    pub stragglers: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct CargoTargetSweep {
    pub project: String,
    pub target: String,
    pub units: i64,
    pub incremental: i64,
    #[serde(default)]
    pub objects: i64,
    pub bytes: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub skipped: String,
}

impl CargoTargetSweep {
    fn pruned(&self) -> bool {
        self.units > 0 || self.incremental > 0 || self.objects > 0
    }

    fn describe(&self) -> String {
        format!(
            "{} dead unit(s), {} stale incremental dir(s), {} stale debug object(s)",
            self.units, self.incremental, self.objects
        )
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Sweeper {
    pub(crate) s: hive_store::Store,
    pub(crate) now: String,
    pub(crate) clock: chrono::DateTime<chrono::Utc>,
    pub(crate) home: String,
    pub(crate) o: SweepOpts,
    pub(crate) grace: std::time::Duration,
    pub(crate) branches: std::time::Duration,
    pub(crate) keep: std::time::Duration,
    /// `daemon.transcript_keep_days`; zero keeps every transcript.
    pub(crate) transcripts: std::time::Duration,
    /// `daemon.artifact_keep_days`; zero keeps every folder.
    pub(crate) artifacts_keep: std::time::Duration,
    /// `daemon.log_keep_days`.
    pub(crate) logs_keep: std::time::Duration,
    /// `daemon.log_max_mb` in bytes; zero never caps.
    pub(crate) log_max: u64,
    /// `daemon.vacuum_free_mb` in bytes; zero never vacuums.
    pub(crate) vacuum_free: i64,
    /// `daemon.build_cache_keep_days`.
    pub(crate) cache_keep: std::time::Duration,
    /// `daemon.chat_worktree_keep_days`: how long a hub conversation stays
    /// closed or archived before the sweep takes its clean worktree (its
    /// branch, artifacts and attachments stay); zero keeps every one.
    pub(crate) chat_keep: std::time::Duration,
    pub(crate) rep: SweepReport,
    pub(crate) projects: Vec<Row>,
    /// Every project checkout the store knows, active or not: never a sweep target.
    pub(crate) checkouts: Vec<String>,
    pub(crate) prune: BTreeMap<String, bool>,
    pub(crate) running: BTreeMap<String, bool>,
    /// What a Cargo prune of this pass knows, measured at its first use.
    cargo_prune: Option<CargoPrune>,
    /// How long this pass may still wait for a project's verify lock: zero
    /// tries once; under the disk floor `PRESSURE_VERIFY_LOCK_WAIT`.
    verify_wait_left: Duration,
}

/// The hub's only sweep entry point: the normal `hive sweep`, never a
/// pressure reclaim. Return this pass's own note, not a later read of meta.
pub fn sweep_now(s: &hive_store::Store) -> anyhow::Result<serde_json::Value> {
    let pass = prepare_manual_sweep(s, false)?;
    let (_, note) = manual_sweep(s, pass, s.now(), hive_store::HUMAN_AGENT.into())?;
    Ok(note)
}

pub(crate) struct ManualSweep {
    pub projects: Vec<Row>,
    pub unreadable: BTreeMap<String, String>,
    // Keep the file open through the whole pass, including recording the note.
    lock: Option<File>,
}

/// The CLI and the hub may be separate processes using the same Hive home.
/// A second click or command must not queue another destructive pass.
pub(crate) fn prepare_manual_sweep(
    s: &hive_store::Store,
    dry_run: bool,
) -> anyhow::Result<ManualSweep> {
    let lock = if dry_run {
        None
    } else {
        let dir = Path::new(&s.home).join("locks");
        std::fs::create_dir_all(&dir)?;
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("manual-sweep.lock"))?;
        file.try_lock_exclusive().map_err(|err| {
            if err.kind() == std::io::ErrorKind::WouldBlock {
                anyhow::anyhow!("A manual sweep is already running")
            } else {
                err.into()
            }
        })?;
        Some(file)
    };
    let (projects, unreadable, _) = crate::checkout::CheckoutProbes::default().ready(
        crate::board::project_rows(&s.conn()?, false),
        crate::checkout::CHECKOUT_PROBE_TIMEOUT,
    );
    Ok(ManualSweep {
        projects,
        unreadable,
        lock,
    })
}

pub(crate) fn manual_sweep(
    s: &hive_store::Store,
    pass: ManualSweep,
    now: String,
    actor: String,
) -> anyhow::Result<(SweepReport, serde_json::Value)> {
    let dry_run = pass.lock.is_none();
    let mut rep = sweep(
        s,
        pass.projects,
        now.clone(),
        SweepOpts {
            dry_run,
            actor: actor.clone(),
            user_home: crate::util::home_dir(),
            ..Default::default()
        },
    )
    .ok_or_else(|| anyhow::anyhow!("The sweep did not produce a report"))?;
    let note = if dry_run {
        serde_json::Value::Null
    } else {
        record_sweep_note(s, &mut rep, now, actor)
    };
    drop(pass.lock);
    Ok((rep, note))
}

pub(crate) fn sweep(
    s: &hive_store::Store,
    projects: Vec<Row>,
    now: String,
    o: SweepOpts,
) -> Option<SweepReport> {
    let mut w = Sweeper::new(s, now, o, projects);
    w.sweep_all();
    Some(w.rep)
}

impl Sweeper {
    /// A sweeper over `s` with the windows the settings name, shortened when
    /// `o.pressure` is set; `projects` are the active projects whose
    /// checkouts, branches and Cargo targets the sweep may visit.
    pub(crate) fn new(
        s: &hive_store::Store,
        now: String,
        mut o: SweepOpts,
        projects: Vec<Row>,
    ) -> Sweeper {
        let checkouts = s
            .conn()
            .map(|conn| {
                crate::util::must_rows(&conn, "SELECT path FROM projects", &[])
                    .into_iter()
                    .map(|r| r.str("path"))
                    .collect()
            })
            .unwrap_or_default();
        if o.actor.is_empty() {
            o.actor = "daemon".into();
        }
        // Saturating: the day settings have no maximum, and a wrapped product
        // could turn "keep for ever" into a short window.
        let days = |name: &str, floor: i64| {
            Duration::from_secs((s.setting_int(name).max(floor) as u64).saturating_mul(24 * 3600))
        };
        let mut w = Sweeper {
            s: s.clone(),
            now: now.clone(),
            clock: chrono::DateTime::<chrono::Utc>::from(crate::run::wall_clock()),
            home: s.home.clone(),
            grace: Duration::from_secs(
                (s.setting_int("daemon.sweep_grace_minutes") as u64).saturating_mul(60),
            ),
            branches: days("daemon.sweep_branch_days", 0),
            keep: days("daemon.sweep_keep_days", 0),
            transcripts: days("daemon.transcript_keep_days", 0),
            artifacts_keep: days("daemon.artifact_keep_days", 0),
            logs_keep: days("daemon.log_keep_days", 1),
            log_max: (s.setting_int("daemon.log_max_mb").max(0) as u64) << 20,
            vacuum_free: s.setting_int("daemon.vacuum_free_mb").max(0) << 20,
            cache_keep: days("daemon.build_cache_keep_days", 1),
            chat_keep: days("daemon.chat_worktree_keep_days", 0),
            rep: SweepReport {
                at: now,
                dry_run: o.dry_run,
                ..Default::default()
            },
            o,
            projects,
            checkouts,
            prune: BTreeMap::new(),
            running: BTreeMap::new(),
            cargo_prune: None,
            verify_wait_left: Duration::ZERO,
        };
        if w.o.pressure {
            // Zero transcript days is the owner saying "keep every
            // transcript"; pressure shortens windows, it does not open one.
            if !w.transcripts.is_zero() {
                w.transcripts = w.transcripts.min(PRESSURE_KEEP);
            }
            // A job's artifacts folder keeps its window under pressure: it
            // holds the owner's evidence (screenshots, reports), not a
            // disposable leftover - the same reasoning as runner sessions.
            w.logs_keep = w.logs_keep.min(PRESSURE_KEEP);
            w.cache_keep = w.cache_keep.min(PRESSURE_CACHE_KEEP);
            w.verify_wait_left = PRESSURE_VERIFY_LOCK_WAIT;
            if w.vacuum_free > 0 {
                w.vacuum_free = w.vacuum_free.min(PRESSURE_VACUUM_FREE);
            }
        }
        w
    }

    /// How long a work entry of a job this store does not know stays.
    fn unknown_work_keep(&self) -> Duration {
        if self.o.pressure {
            self.keep.min(self.grace)
        } else {
            self.keep
        }
    }

    /// How old a dead Cargo unit or stale incremental dir must be to go.
    fn cargo_min_age(&self) -> Duration {
        let hours = Duration::from_secs(
            self.s
                .setting("hygiene.cargo_target_hours", "24")
                .parse::<u64>()
                .unwrap_or(24)
                * 3600,
        );
        if self.o.pressure {
            hours.min(PRESSURE_CACHE_KEEP)
        } else {
            hours
        }
    }

    /// Every stage of the periodic sweep, in the order `hive sweep` lists.
    pub(crate) fn sweep_all(&mut self) {
        self.sweep_trash_processes();
        self.sweep_orphan_jobs();
        self.sweep_work();
        self.sweep_job_artifacts();
        self.sweep_push_keys();
        self.sweep_cargo_targets();
        self.sweep_measure_roots();
        self.sweep_stray_worktrees();
        for proj in self.projects.clone() {
            self.sweep_checkout(proj);
        }
        self.sweep_chat_worktrees();
        self.sweep_chat_temp();
        self.sweep_harness_steps();
        self.sweep_trajectories();
        self.sweep_runner_sessions();
        self.sweep_briefs();
        self.sweep_files(
            Path::new(&self.home).join("logs").display().to_string(),
            "log".into(),
            serde_json::Value::Null,
        );
        self.cap_logs();
        if let Ok(folders) = std::fs::read_dir(Path::new(&self.home).join("patches")) {
            for f in folders.flatten() {
                if f.file_type().is_ok_and(|t| t.is_dir()) {
                    self.sweep_files(
                        f.path().display().to_string(),
                        "patch".into(),
                        serde_json::Value::Null,
                    );
                }
            }
        }
        self.sweep_binaries();
        self.sweep_build_cache();
        self.sweep_side_caches();
        self.sweep_store_space();
        if !self.o.dry_run {
            crate::retention::empty_trash_later(Path::new(&self.home));
        }
        self.rep.removed.sort_by_key(|x| kind_rank_value(&x.kind));
        self.rep.held.sort_by_key(|x| kind_rank_value(&x.kind));
    }
}

/// Sweeps only the runner's own leftover clones and scratch files under
/// `~/.hive/work`, holding `current_job` and every job with a run in flight.
/// The pre-commit verify calls this when the lock wrapper refuses to run for
/// lack of disk room, so a clone left by a finished or lost job does not block
/// a healthy job on `daemon.min_free_mb`. Also prunes each project's shared
/// `CARGO_TARGET_DIR` the way the periodic sweep does. Returns the bytes
/// freed and the paths removed or pruned.
pub(crate) fn sweep_stale_clones(
    s: &hive_store::Store,
    current_job: &str,
    now: String,
) -> (i64, Vec<String>) {
    let mut o = SweepOpts {
        actor: "runner".into(),
        ..SweepOpts::default()
    };
    if !current_job.is_empty() {
        o.inflight.insert(current_job.to_string(), true);
    }
    let mut w = Sweeper::new(s, now, o, Vec::new());
    w.sweep_work();
    // The shared CARGO_TARGET_DIR (several GB on a Rust project) is as often
    // the reason the host is under min_free_mb as a leftover clone, so prune
    // dead units and stale incremental dirs here too instead of waiting for
    // the periodic sweep. The verify lock wrapper has already exited at this
    // point, so the project verify lock is free to take.
    w.projects = s
        .conn()
        .map(|conn| crate::board::project_rows(&conn, false))
        .unwrap_or_default();
    w.sweep_cargo_targets();
    let mut freed: i64 = w.rep.removed.iter().map(|x| x.bytes).sum();
    let mut paths: Vec<String> = w.rep.removed.iter().map(|x| x.path.clone()).collect();
    for ct in &w.rep.cargo_target {
        if ct.skipped.is_empty() && ct.pruned() {
            freed += ct.bytes;
            paths.push(format!("{} ({})", ct.target, ct.describe()));
        }
    }
    (freed, paths)
}

pub(crate) fn live_worktree(path: String) -> (String, bool) {
    fn check(p: &Path) -> Option<(String, bool)> {
        let git = p.join(".git");
        let st = std::fs::metadata(&git).ok()?;
        if st.is_dir() {
            return Some((p.display().to_string(), true));
        }
        let data = std::fs::read_to_string(&git).ok()?;
        let mut gitdir = data.trim().strip_prefix("gitdir: ")?.to_string();
        if !Path::new(&gitdir).is_absolute() {
            gitdir = p.join(gitdir).display().to_string();
        }
        if crate::util::file_exists(&gitdir) {
            Some((p.display().to_string(), false))
        } else {
            None
        }
    }
    let p = PathBuf::from(&path);
    if let Some(x) = check(&p) {
        return x;
    }
    if let Ok(kids) = std::fs::read_dir(&p) {
        for k in kids.flatten() {
            if k.file_type().is_ok_and(|t| t.is_dir())
                && let Some(x) = check(&k.path())
            {
                return x;
            }
        }
    }
    (String::new(), false)
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string()
}

#[cfg(unix)]
pub(crate) fn process_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    let rc = unsafe { libc::kill(pid, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Off unix a process cannot be asked whether it lives yet
/// (docs/windows-port.md), so a pid on record reads as alive. That is the
/// careful side for every caller here: no lock is taken from its holder and
/// nothing is swept from under a process that may still run. The price is
/// that what a crash left behind waits for its age rule, or for a hand.
#[cfg(not(unix))]
pub(crate) fn process_alive(pid: i32) -> bool {
    pid > 0
}

/// The prefix of the folder 1Password's CLI helper (`op daemon`) keeps
/// under the `TMPDIR` it was started with (`com.agilebits.op.<uid>`).
const OP_HELPER_TEMP_PREFIX: &str = "com.agilebits.op.";

/// True when `tmp` holds nothing but 1Password's CLI helper folder. The
/// helper outlives the session that started it (every sweep spares it,
/// hive-hand-core procs.rs `spared_helper`) and makes that folder again
/// under its `TMPDIR` after it goes, so removing it frees nothing and only
/// comes back: on 2026-12-25 the daemon.log said "swept temp" for the same
/// four closed sessions on every pass, one of them 42 times, and each held
/// nothing but an empty `com.agilebits.op.502`.
fn holds_only_helper_temp(tmp: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(tmp) else {
        return false;
    };
    let mut any = false;
    for e in entries {
        let Ok(e) = e else {
            return false;
        };
        let helper = e
            .file_name()
            .to_string_lossy()
            .starts_with(OP_HELPER_TEMP_PREFIX)
            && e.file_type().is_ok_and(|t| t.is_dir())
            && std::fs::read_dir(e.path()).is_ok_and(|mut d| d.next().is_none());
        if !helper {
            return false;
        }
        any = true;
    }
    any
}

pub(crate) fn round_duration(d: std::time::Duration) -> String {
    if d < Duration::from_secs(60) {
        format!("{}s", d.as_secs())
    } else if d < Duration::from_secs(3600) {
        format!("{}m", d.as_secs() / 60)
    } else if d < Duration::from_secs(48 * 3600) {
        format!("{}h", d.as_secs() / 3600)
    } else {
        format!("{}d", d.as_secs() / 86_400)
    }
}

pub(crate) fn sweep_lines(rep: Option<SweepReport>) -> Vec<String> {
    let Some(rep) = rep else { return Vec::new() };
    let verb = if rep.dry_run { "would sweep" } else { "swept" };
    let mut lines = Vec::new();
    let mut bulk: BTreeMap<String, (i32, i64)> = BTreeMap::new();
    for x in &rep.removed {
        if matches!(
            x.kind.as_str(),
            "scratch" | "log" | "patch" | "trajectory" | "session"
        ) {
            let e = bulk.entry(x.kind.clone()).or_default();
            e.0 += 1;
            e.1 += x.bytes;
            continue;
        }
        let size = if x.bytes > 0 {
            format!(", {}", size_text(x.bytes))
        } else {
            String::new()
        };
        let where_ = if !x.project.is_empty() && matches!(x.kind.as_str(), "branch" | "ref") {
            format!("{} {}", x.project, x.path)
        } else {
            x.path.clone()
        };
        lines.push(format!("{verb} {} {} ({}{})", x.kind, where_, x.why, size));
    }
    for kind in SWEEP_KINDS {
        if let Some((n, bytes)) = bulk.get(*kind) {
            let noun = match *kind {
                "scratch" => "scratch file",
                "log" => "run log",
                "patch" => "patch",
                "trajectory" => "trajectory file",
                "artifact" => "job artifacts folder",
                "session" => "agent session",
                _ => kind,
            };
            lines.push(format!(
                "{verb} {n} {} ({})",
                crate::util::plural(*n, noun),
                size_text(*bytes)
            ));
        }
    }
    let work = rep
        .removed
        .iter()
        .filter(|x| matches!(x.kind.as_str(), "clone" | "scratch"))
        .fold((0, 0), |(n, bytes), x| (n + 1, bytes + x.bytes));
    if work.0 > 0 && work.1 > 0 {
        lines.push(format!(
            "{verb} {} finished work entr{} ({} freed)",
            work.0,
            if work.0 == 1 { "y" } else { "ies" },
            size_text(work.1)
        ));
    }
    for ct in &rep.cargo_target {
        if !ct.skipped.is_empty() {
            lines.push(format!(
                "left cargo target {} alone ({})",
                ct.target, ct.skipped
            ));
        } else if ct.pruned() {
            lines.push(format!(
                "{} cargo target {} ({}, {})",
                if rep.dry_run { "would prune" } else { "pruned" },
                ct.target,
                ct.describe(),
                size_text(ct.bytes)
            ));
        }
    }
    if !rep.stragglers.is_empty() {
        lines.push(format!(
            "{} {} straggler process(es) still working in {}: {}",
            if rep.dry_run { "would kill" } else { "killed" },
            rep.stragglers.len(),
            hive_hand_core::trash::TRASH_DIR,
            rep.stragglers.join("; ")
        ));
    }
    lines.extend(rep.errors.iter().map(|e| format!("sweep: {e}")));
    lines
}

/// How many swept and held items the hygiene note keeps for the hub.
pub(crate) const HYGIENE_ITEMS_CAP: usize = 100;

pub(crate) fn record_sweep(
    s: &hive_store::Store,
    rep: Option<SweepReport>,
    now: String,
    actor: String,
) {
    if let Some(mut rep) = rep {
        record_sweep_note(s, &mut rep, now, actor);
    }
}

fn record_sweep_note(
    s: &hive_store::Store,
    rep: &mut SweepReport,
    now: String,
    actor: String,
) -> serde_json::Value {
    // Counts for `hive status`; the items themselves (capped) for the hub's
    // Hygiene panel, which shows what went and what is held and why.
    let note = serde_json::json!({
        "at": now,
        "removed": rep.counts(rep.removed.clone()),
        "held": rep.counts(rep.held.clone()),
        "bytes": rep.bytes(),
        "errors": rep.errors.len(),
        "items": {
            "removed": rep.removed.iter().take(HYGIENE_ITEMS_CAP).collect::<Vec<_>>(),
            "held": rep.held.iter().take(HYGIENE_ITEMS_CAP).collect::<Vec<_>>(),
            "errors": rep.errors.iter().take(HYGIENE_ITEMS_CAP).collect::<Vec<_>>(),
        },
        "cargo_target": rep.cargo_target,
    });
    if let Ok(conn) = s.conn()
        && let Ok(text) = hive_store::gojson::to_string(&note)
    {
        let _ = conn.execute(
            "INSERT INTO meta (key, value) VALUES ('hygiene', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [&text],
        );
    }
    if rep.removed.is_empty()
        && rep.errors.is_empty()
        && rep.cargo_target.is_empty()
        && rep.stragglers.is_empty()
    {
        return note;
    }
    let examples: Vec<String> = rep
        .removed
        .iter()
        .take(5)
        .map(|x| format!("{} {}", x.kind, x.path))
        .collect();
    if let Ok(conn) = s.conn() {
        for cargo in &rep.cargo_target {
            crate::util::event_at(
                &conn,
                &now,
                &actor,
                "hygiene.cargo-target",
                crate::executor::LOCAL_EXECUTOR,
                serde_json::json!({
                    "project": cargo.project,
                    "target": cargo.target,
                    "units": cargo.units,
                    "incremental": cargo.incremental,
                    "objects": cargo.objects,
                    "freed_mb": ((cargo.bytes as f64) / ((1 << 20) as f64) * 10.0).round() / 10.0,
                    "skipped": cargo.skipped,
                }),
            );
        }
        crate::util::event_at(
            &conn,
            &now,
            &actor,
            "daemon.sweep",
            crate::executor::LOCAL_EXECUTOR,
            serde_json::json!({"removed": rep.counts(rep.removed.clone()), "bytes": rep.bytes(), "held": rep.held.len(), "errors": rep.errors, "examples": examples, "killed": rep.stragglers.len(), "stragglers": rep.stragglers}),
        );
    }
    note
}

pub(crate) fn tend_sweep(
    s: &hive_store::Store,
    projects: Vec<Row>,
    now: String,
    actor: String,
    inflight: BTreeMap<String, bool>,
    last: &mut Option<std::time::SystemTime>,
) -> Vec<String> {
    if s.setting("daemon.sweep", "on") == "off" {
        return Vec::new();
    }
    if let Some(last) = *last
        && crate::run::wall_clock()
            .duration_since(last)
            .unwrap_or_default()
            < SWEEP_EVERY
    {
        return Vec::new();
    }
    *last = Some(crate::run::wall_clock());
    let rep = sweep(
        s,
        projects,
        now.clone(),
        SweepOpts {
            actor: actor.clone(),
            inflight,
            user_home: crate::util::home_dir(),
            ..Default::default()
        },
    );
    record_sweep(s, rep.clone(), now.clone(), actor);
    let mut lines = sweep_lines(rep);
    if let Ok(checkpoint) = s.checkpoint()
        && (checkpoint.checkpointed > 0 || checkpoint.truncated)
    {
        let mut line = format!(
            "checkpointed WAL: {}/{} frame(s)",
            checkpoint.checkpointed, checkpoint.log
        );
        if checkpoint.truncated {
            line.push_str(", truncated");
        }
        if checkpoint.busy != 0 {
            line.push_str(", busy readers remain");
        }
        lines.push(line);
    }
    // Planner statistics (`Store::optimize`): a table without any, or one
    // that grew or shrank ten-fold since they were taken, is analyzed; every
    // other pass is a few milliseconds of no-op. Nothing is removed, so this
    // is a log line like the checkpoint, not part of the sweep report.
    match s.optimize() {
        Ok(tables) if !tables.is_empty() => {
            lines.push(format!("analyzed store statistics: {}", tables.join(", ")));
        }
        Ok(_) => {}
        Err(err) => lines.push(format!(
            "store statistics not refreshed: {}",
            crate::run::err_message(&err)
        )),
    }
    let older_than =
        crate::util::plus_minutes(&now, -((s.setting_int("minutes_per_job") * 2 + 10) as f64));
    if let Ok(n) = s.mark_lost_harness_sessions(&older_than)
        && n > 0
    {
        lines.push(format!(
            "closed {n} harness session(s) left running before {older_than}"
        ));
    }
    lines
}

impl SweepReport {
    pub(crate) fn bytes(&mut self) -> i64 {
        self.removed.iter().map(|x| x.bytes).sum()
    }
    pub(crate) fn counts(&mut self, items: Vec<Swept>) -> BTreeMap<String, i32> {
        let mut out = BTreeMap::new();
        for x in items {
            *out.entry(x.kind).or_insert(0) += 1;
        }
        out
    }
}

impl Sweeper {
    pub(crate) fn kind_rank(&mut self, kind: String) -> i32 {
        kind_rank_value(&kind) as i32
    }
    pub(crate) fn held(&mut self, kind: String, path: String, project: String, why: String) {
        self.rep.held.push(Swept {
            kind,
            path,
            project,
            why,
            ..Default::default()
        });
    }
    pub(crate) fn failed(&mut self, format: String, args: Vec<serde_json::Value>) {
        let mut msg = format;
        for arg in args {
            msg = msg.replacen("{}", arg.as_str().unwrap_or(&arg.to_string()), 1);
        }
        self.rep.errors.push(msg);
    }
    pub(crate) fn remove(
        &mut self,
        kind: String,
        path: String,
        project: String,
        why: String,
    ) -> bool {
        let bytes = disk_usage(path.clone());
        self.remove_measured(kind, path, project, why, bytes)
    }
    /// `remove` for a folder the caller measured already (`bytes`), so that
    /// the walk of a folder of gigabytes does not stand between the caller's
    /// last look at who uses it and the folder going.
    fn remove_measured(
        &mut self,
        kind: String,
        path: String,
        project: String,
        why: String,
        bytes: i64,
    ) -> bool {
        let mut item = Swept {
            kind,
            path: path.clone(),
            project,
            why,
            bytes,
            patch: String::new(),
        };
        // Whatever a run left running under the folder (a dev server, a
        // watcher) dies first, or it would keep spinning in a deleted cwd.
        if !self.o.dry_run && Path::new(&path).is_dir() {
            let killed = crate::proc::kill_tree_under(Path::new(&path));
            if !killed.is_empty() {
                item.why = format!(
                    "{}; killed {} straggler process(es): {}",
                    item.why,
                    killed.len(),
                    crate::proc::describe_killed(&killed)
                );
            }
        }
        // A folder goes to the trash with one rename and is unlinked by the
        // low-priority remover; a file goes at once.
        if !self.o.dry_run
            && let Err(err) = crate::retention::discard_dir(Path::new(&self.home), Path::new(&path))
        {
            if err.kind() == std::io::ErrorKind::NotFound {
                self.rep.removed.push(item);
                return true;
            }
            self.failed(format!("cannot remove {path}: {err}"), vec![]);
            return false;
        }
        self.rep.removed.push(item);
        true
    }
    pub(crate) fn job_hold(&mut self, job_id: String) -> String {
        if self.o.inflight.get(&job_id).copied().unwrap_or(false) {
            return "run in flight".into();
        }
        let Ok(conn) = self.s.conn() else {
            return String::new();
        };
        let run = crate::util::must_one(
            &conn,
            "SELECT id FROM runs WHERE job_id = ? AND status = 'running' LIMIT 1",
            &[&job_id],
        );
        if !run.0.is_empty() {
            return format!("run {} in progress", run.str("id"));
        }
        let job = crate::util::must_one(&conn, "SELECT status FROM jobs WHERE id = ?", &[&job_id]);
        match job.str("status").as_str() {
            "leased" => return "job leased".into(),
            "queued" => return "job queued".into(),
            "waiting" => return "job waiting".into(),
            _ => {}
        }
        String::new()
    }
    /// The patch of the kept work whose commits are still only in the
    /// job's clone at `path` (the `clone` of its latest `run.unchecked`,
    /// unchecked.rs): `None` when the clone holds none, `Ok` with the patch
    /// file once saved under `patches/<project>/` (empty on a dry run),
    /// `Err` with why the clone must stay.
    pub(crate) fn kept_clone_patch(
        &mut self,
        job_id: &str,
        path: &str,
    ) -> Option<Result<String, String>> {
        let conn = self.s.conn().ok()?;
        let ev = crate::util::query_one(
            &conn,
            "SELECT e.detail, j.project FROM events e JOIN jobs j ON j.id = e.subject WHERE e.action = ? AND e.subject = ? ORDER BY e.seq DESC LIMIT 1",
            &[&crate::unchecked::UNCHECKED_EVENT, &job_id],
        )
        .ok()??;
        let d = crate::util::json_map(&ev.str("detail"));
        let text = |k: &str| {
            d.get(k)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        let (clone, base, branch) = (text("clone"), text("base"), text("branch"));
        if clone.is_empty() || !same_path(&clone, path) {
            return None;
        }
        if self.o.dry_run {
            return Some(Ok(String::new()));
        }
        let out = crate::util::git_timeout(
            path,
            Duration::from_secs(120),
            &["format-patch", "--stdout", &format!("{base}..HEAD")],
        );
        if !out.ok() || out.stdout.trim().is_empty() {
            return Some(Err(format!(
                "holds the kept commits of {branch}, which could not be saved as a patch ({}); remove it by hand",
                first_line(if out.ok() {
                    "no commits past the base"
                } else {
                    &out.stderr
                })
            )));
        }
        let folder = Path::new(&self.home)
            .join("patches")
            .join(ev.str("project"));
        let file = folder.join(format!("{}.patch", branch.replace('/', "__")));
        if let Err(err) =
            std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&file, &out.stdout))
        {
            return Some(Err(format!(
                "holds the kept commits of {branch}, which could not be saved as a patch ({err}); remove it by hand"
            )));
        }
        Some(Ok(file.display().to_string()))
    }
    pub(crate) fn job_row(&mut self, job_id: &str) -> Row {
        let Ok(conn) = self.s.conn() else {
            return Row::default();
        };
        crate::util::must_one(
            &conn,
            "SELECT status, finished_at FROM jobs WHERE id = ?",
            &[&job_id],
        )
    }
    pub(crate) fn job_known(&mut self, job_id: String) -> (bool, bool) {
        let job = self.job_row(&job_id);
        if job.0.is_empty() {
            return (false, false);
        }
        let Ok(conn) = self.s.conn() else {
            return (true, false);
        };
        let last = crate::util::must_one(
            &conn,
            "SELECT status FROM runs WHERE job_id = ? ORDER BY started_at DESC, id DESC LIMIT 1",
            &[&job_id],
        );
        (true, last.str("status") == "lost")
    }
    pub(crate) fn finished_work_due(&mut self, job: &Row) -> bool {
        if !matches!(job.str("status").as_str(), "done" | "failed" | "cancelled") {
            return false;
        }
        let finished = job.str("finished_at");
        if finished.is_empty() {
            return false;
        }
        // Under disk pressure a finished job's clone is disposable at once:
        // its branch is pushed, its run row written, nothing reads the tree.
        if self.o.pressure {
            return true;
        }
        chrono::NaiveDateTime::parse_from_str(&finished, crate::util::ISO_LAYOUT)
            .map(|finished| {
                crate::util::must_iso(&self.now).signed_duration_since(finished.and_utc())
                    >= chrono::Duration::from_std(FINISHED_WORK_GRACE).unwrap()
            })
            .unwrap_or(false)
    }
    pub(crate) fn age(&mut self, path: String) -> (std::time::Duration, bool) {
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return (Duration::ZERO, false);
        };
        let Ok(modified) = meta.modified() else {
            return (Duration::ZERO, false);
        };
        (
            (self.clock - chrono::DateTime::<chrono::Utc>::from(modified))
                .to_std()
                .unwrap_or_default(),
            true,
        )
    }

    fn cargo_target_skip(&mut self, project: &str, target: &str, skipped: impl Into<String>) {
        self.rep.cargo_target.push(CargoTargetSweep {
            project: project.to_string(),
            target: target.to_string(),
            skipped: skipped.into(),
            ..Default::default()
        });
    }

    /// The pass's knowledge for pruning one Cargo profile, measured once:
    /// the live trees and the executables in use.
    fn cargo_prune(&mut self) -> CargoPrune {
        if self.cargo_prune.is_none() {
            let mut trees: Vec<PathBuf> = self.checkouts.iter().map(PathBuf::from).collect();
            trees.extend(runner_trees(Path::new(&self.home)));
            let mut p = CargoPrune::new(self.cargo_min_age(), self.clock.into(), self.o.dry_run);
            p.trees = trees;
            p.in_use = ExecutablesInUse::scan();
            self.cargo_prune = Some(p);
        }
        self.cargo_prune.clone().unwrap_or_else(|| {
            CargoPrune::new(self.cargo_min_age(), self.clock.into(), self.o.dry_run)
        })
    }

    /// The project's verify lock; under the disk floor the pass waits its
    /// turn like a verification does, out of one budget for the whole pass
    /// (`PRESSURE_VERIFY_LOCK_WAIT`), so a busy day cannot keep it out and
    /// many busy projects cannot hold the pass for long.
    fn take_verify_lock(&mut self, slug: &str) -> Result<VerifyLockGuard, String> {
        let started = std::time::Instant::now();
        let got = acquire_project_verify_lock_waiting(&self.s, slug, self.verify_wait_left);
        self.verify_wait_left = self.verify_wait_left.saturating_sub(started.elapsed());
        got
    }

    /// Prunes every profile of `target` (its own and its sub-targets') that
    /// no build holds, each under its own `.cargo-lock`. A profile whose lock
    /// is held is skipped: listed as held with `held_why` when given, else
    /// as a skipped target.
    fn prune_cargo_cache(
        &mut self,
        slug: &str,
        target: &Path,
        held_why: Option<&str>,
    ) -> CargoTargetSweep {
        let prune = self.cargo_prune();
        let mut total = CargoTargetSweep {
            project: slug.to_string(),
            target: target.display().to_string(),
            ..Default::default()
        };
        for profile in cargo_profile_dirs(target) {
            let Some(_cargo_lock) = (match acquire_cargo_profile_lock(&profile) {
                Ok(lock) => Some(lock),
                Err(reason) => {
                    let path = profile.display().to_string();
                    match held_why {
                        Some(why) => {
                            self.held("cache".into(), path, slug.to_string(), why.to_string())
                        }
                        None => self.cargo_target_skip(slug, &path, reason),
                    }
                    None
                }
            }) else {
                continue;
            };
            match prune_cargo_profile_with(&profile, &prune) {
                Ok(stats) => {
                    total.units += stats.units;
                    total.incremental += stats.incremental;
                    total.objects += stats.objects;
                    total.bytes += stats.bytes;
                }
                Err(err) => self.failed(
                    format!("cannot prune cargo target {}: {err}", profile.display()),
                    vec![],
                ),
            }
        }
        total
    }

    fn sweep_cargo_targets(&mut self) {
        if self.s.setting("hygiene.cargo_target", "on") == "off" {
            return;
        }
        let mut targets: Vec<(String, String, PathBuf)> = Vec::new();
        for proj in self.projects.clone() {
            let slug = proj.str("slug");
            let verify = proj.str("verify_cmd");
            let Some(target) = project_cargo_target_dir(&verify) else {
                continue;
            };
            let project_path = PathBuf::from(proj.str("path"));
            let target_path = PathBuf::from(&target);
            if !cargo_target_allowed(&target_path, &project_path, Path::new(&self.home)) {
                self.cargo_target_skip(&slug, &target, "target outside project and HIVE_HOME");
                continue;
            }
            targets.push((slug, target, target_path));
        }
        // Under the floor the largest cache goes first: the pass may run
        // out of its verify-lock budget before it reaches the last one.
        if self.o.pressure {
            targets.sort_by_cached_key(|(_, _, path)| {
                std::cmp::Reverse(disk_usage(path.display().to_string()))
            });
        }
        for (slug, target, target_path) in targets {
            let Some(_verify_lock) = (match self.take_verify_lock(&slug) {
                Ok(lock) => Some(lock),
                Err(reason) => {
                    self.cargo_target_skip(&slug, &target, reason);
                    None
                }
            }) else {
                continue;
            };
            let mut total = self.prune_cargo_cache(&slug, &target_path, None);
            total.target = target;
            self.rep.cargo_target.push(total);
        }
    }

    pub(crate) fn sweep_work(&mut self) {
        let work = Path::new(&self.home).join("work");
        let Ok(entries) = std::fs::read_dir(work) else {
            return;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let path = e.path().display().to_string();
            if let Some(c) = SWEEP_LAND_RE.captures(&name)
                && e.file_type().is_ok_and(|t| t.is_dir())
            {
                self.sweep_pid_worktree(path, c[1].into(), c[2].into(), "landing");
                continue;
            }
            if let Some(c) = SWEEP_SCHED_RE.captures(&name)
                && e.file_type().is_ok_and(|t| t.is_dir())
            {
                let slug = self.schedule_project(&c[1]);
                self.sweep_pid_worktree(path, slug, c[2].into(), &format!("{} script run", &c[1]));
                continue;
            }
            let Some(c) = SWEEP_JOB_ENTRY_RE.captures(&name) else {
                continue;
            };
            let job_id = c[1].to_string();
            let kind = if e.file_type().is_ok_and(|t| t.is_dir()) && c.get(2).is_none() {
                "clone"
            } else {
                "scratch"
            };
            if let why @ Some(_) = nonempty(self.job_hold(job_id.clone())) {
                self.held(kind.into(), path, String::new(), why.unwrap());
                continue;
            }
            let (known, lost) = self.job_known(job_id.clone());
            let (age, ok) = self.age(path.clone());
            if !ok {
                continue;
            }
            // A clone that holds kept work its job never fetched (TASK-152
            // item 1: the fetches failed, the attempts ran out) is the only
            // copy of those commits: they are saved as a patch before it
            // goes, and it stays when they cannot be.
            let going = lost || {
                let job = self.job_row(&job_id);
                self.finished_work_due(&job) && (self.o.pressure || age >= self.grace)
            };
            let kept = if kind == "clone" && known && going {
                self.kept_clone_patch(&job_id, &path)
            } else {
                None
            };
            if let Some(Err(why)) = &kept {
                self.held(kind.into(), path, String::new(), why.clone());
                continue;
            }
            let removed_before = self.rep.removed.len();
            if lost {
                self.remove(
                    kind.into(),
                    path,
                    String::new(),
                    format!("left by a runner that stopped mid-run ({job_id})"),
                );
            } else if known {
                let job = self.job_row(&job_id);
                let due = self.finished_work_due(&job);
                if due && (self.o.pressure || age >= self.grace) {
                    self.remove(
                        kind.into(),
                        path,
                        String::new(),
                        if self.o.pressure {
                            format!("{job_id} finished; disk under daemon.min_free_mb")
                        } else {
                            format!(
                                "{job_id} finished over {}, untouched for {}",
                                round_duration(FINISHED_WORK_GRACE),
                                round_duration(age)
                            )
                        },
                    );
                } else {
                    let status = job.str("status");
                    self.held(
                        kind.into(),
                        path,
                        String::new(),
                        if matches!(status.as_str(), "done" | "failed" | "cancelled") {
                            format!(
                                "{job_id} finished less than {} ago or was touched recently",
                                round_duration(FINISHED_WORK_GRACE)
                            )
                        } else {
                            format!("{job_id} is {status}")
                        },
                    );
                }
            } else if age >= self.unknown_work_keep() {
                self.remove(
                    kind.into(),
                    path,
                    String::new(),
                    format!(
                        "no job {job_id} in this store, untouched for {}",
                        round_duration(age)
                    ),
                );
            } else {
                let keep = self.unknown_work_keep();
                self.held(
                    kind.into(),
                    path,
                    String::new(),
                    format!(
                        "no job {job_id} in this store; removed after {} untouched",
                        round_duration(keep)
                    ),
                );
            }
            if let Some(Ok(patch)) = kept
                && self.rep.removed.len() > removed_before
                && let Some(item) = self.rep.removed.last_mut()
            {
                if patch.is_empty() {
                    item.why
                        .push_str("; its kept commits would be saved as a patch first");
                } else {
                    item.why
                        .push_str(&format!("; its kept commits saved at {patch}"));
                    item.patch = patch;
                }
            }
        }
    }
    /// Ends every process whose working folder or executable lies under
    /// `HIVE_HOME/work/.trash` (TASK-253). A folder lands there by a rename
    /// (`discard_dir`), so whatever still worked in it then - a `next dev` a
    /// worker started in its `TMPDIR`, a mock server, their `sh -c` and `npm
    /// exec` parents - reads the trash path as its working folder from then
    /// on, even after the remover has deleted the folder, and no sweep by the
    /// old path finds it. Nothing in the trash is anyone's work any more, so
    /// all of it goes, on the first pass after it slipped through. Only that
    /// folder is looked at, by working folder and executable path, never by
    /// a pattern on the command line; 1Password's shared `op` helper is
    /// spared like every sweep spares it (`hive_hand_core::procs`). A dry run
    /// names what it would end and ends nothing.
    pub(crate) fn sweep_trash_processes(&mut self) {
        let trash = crate::retention::trash_dir(Path::new(&self.home));
        let found = if self.o.dry_run {
            crate::proc::processes_under(&trash)
                .iter()
                .map(|p| format!("pid {} ({})", p.pid, p.name))
                .collect()
        } else {
            crate::proc::kill_tree_under(&trash)
                .iter()
                .map(ToString::to_string)
                .collect()
        };
        self.rep.stragglers = found;
    }

    /// The durable job folders under `HIVE_HOME/work/jobs/<job-id>`
    /// (hive_harness::artifacts): each holds the `artifacts` subfolder a
    /// worker fills for the owner - screenshots, reports - which the hub shows
    /// beside the job long after the run's clone is swept. A folder goes
    /// `daemon.artifact_keep_days` after its job finished (zero keeps every
    /// one), an empty one of a finished job at once, and one of a job this
    /// store does not know after `daemon.sweep_keep_days` untouched; a job
    /// still queued, leased or with a run in flight holds its folder. Disk
    /// pressure never shortens the window: these are the owner's evidence.
    pub(crate) fn sweep_job_artifacts(&mut self) {
        let jobs = Path::new(&self.home).join("work").join("jobs");
        let Ok(entries) = std::fs::read_dir(jobs) else {
            return;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let path = e.path().display().to_string();
            let Some(c) = SWEEP_JOB_ENTRY_RE.captures(&name) else {
                continue;
            };
            if c.get(2).is_some() || !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let job_id = c[1].to_string();
            if let Some(why) = nonempty(self.job_hold(job_id.clone())) {
                self.held("artifact".into(), path, String::new(), why);
                continue;
            }
            let (known, _lost) = self.job_known(job_id.clone());
            if !known {
                let (age, ok) = self.age(path.clone());
                if !ok {
                    continue;
                }
                if age >= self.keep {
                    self.remove(
                        "artifact".into(),
                        path,
                        String::new(),
                        format!(
                            "job unknown to this store, untouched for {}",
                            round_duration(age)
                        ),
                    );
                } else {
                    self.held(
                        "artifact".into(),
                        path,
                        String::new(),
                        format!(
                            "job unknown to this store, younger than {}",
                            round_duration(self.keep)
                        ),
                    );
                }
                continue;
            }
            let job = self.job_row(&job_id);
            let status = job.str("status");
            if !matches!(status.as_str(), "done" | "failed" | "cancelled") {
                self.held(
                    "artifact".into(),
                    path,
                    String::new(),
                    format!("job {status}"),
                );
                continue;
            }
            if count_files_under(&e.path().join("artifacts")) == 0 {
                self.remove(
                    "artifact".into(),
                    path,
                    String::new(),
                    format!("{job_id} finished, no artifacts left"),
                );
                continue;
            }
            if self.artifacts_keep.is_zero() {
                self.held(
                    "artifact".into(),
                    path,
                    String::new(),
                    "kept for good (daemon.artifact_keep_days 0)".into(),
                );
                continue;
            }
            // Measured against the store's clock (`self.now`), as
            // finished_work_due does: finished_at is a store timestamp.
            let since_finished = chrono::NaiveDateTime::parse_from_str(
                &job.str("finished_at"),
                crate::util::ISO_LAYOUT,
            )
            .ok()
            .map(|finished| {
                crate::util::must_iso(&self.now).signed_duration_since(finished.and_utc())
            })
            .and_then(|d| d.to_std().ok());
            let keep = round_duration(self.artifacts_keep);
            match since_finished {
                Some(ago) if ago >= self.artifacts_keep => {
                    self.remove(
                        "artifact".into(),
                        path,
                        String::new(),
                        format!("{job_id} finished over {keep} ago"),
                    );
                }
                Some(ago) => {
                    self.held(
                        "artifact".into(),
                        path,
                        String::new(),
                        format!("{job_id} finished {} ago, kept {keep}", round_duration(ago)),
                    );
                }
                None => {
                    // A finished job with no readable finished_at: the age of
                    // the folder itself stands in, so it still goes one day.
                    let (age, ok) = self.age(path.clone());
                    if ok && age >= self.artifacts_keep {
                        self.remove(
                            "artifact".into(),
                            path,
                            String::new(),
                            format!(
                                "{job_id} finished, folder untouched for {}",
                                round_duration(age)
                            ),
                        );
                    } else {
                        self.held(
                            "artifact".into(),
                            path,
                            String::new(),
                            format!("{job_id} finished at an unknown time, kept {keep} untouched"),
                        );
                    }
                }
            }
        }
    }
    pub(crate) fn sweep_push_keys(&mut self) {
        let tmp = Path::new(&self.home).join("tmp");
        let Ok(entries) = std::fs::read_dir(tmp) else {
            return;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !e.file_type().is_ok_and(|t| t.is_dir()) || !name.starts_with("push-") {
                continue;
            }
            let path = e.path().display().to_string();
            let (age, ok) = self.age(path.clone());
            if !ok {
                continue;
            }
            if age >= self.grace {
                self.remove(
                    "scratch".into(),
                    path,
                    String::new(),
                    format!(
                        "push key left by a push that did not finish, untouched for {}",
                        round_duration(age)
                    ),
                );
            } else {
                self.held(
                    "scratch".into(),
                    path,
                    String::new(),
                    format!(
                        "push key {} old; removed after {}",
                        round_duration(age),
                        round_duration(self.grace)
                    ),
                );
            }
        }
    }
    fn schedule_project(&self, id: &str) -> String {
        let Ok(conn) = self.s.conn() else {
            return String::new();
        };
        crate::util::query_one(&conn, "SELECT project FROM schedules WHERE id = ?", &[&id])
            .ok()
            .flatten()
            .map(|r| r.str("project"))
            .unwrap_or_default()
    }
    /// A worktree under `work/` that a process of this machine made for
    /// itself - a landing, a check or watch script run - named with its pid:
    /// kept while the pid lives, removed once it is gone and the grace is up.
    /// The `.tmp` sibling a landing gave its commands as `TMPDIR` follows the
    /// same rule as plain scratch (no worktree to unregister).
    pub(crate) fn sweep_pid_worktree(
        &mut self,
        path: String,
        slug: String,
        pid_text: String,
        what: &str,
    ) {
        let scratch = path.ends_with(".tmp");
        let kind = if scratch { "scratch" } else { "worktree" };
        let pid = pid_text.parse::<i32>().unwrap_or(0);
        if pid > 0 && process_alive(pid) {
            self.held(
                kind.into(),
                path,
                slug,
                format!("{what} by pid {pid} still running"),
            );
            return;
        }
        let (age, ok) = self.age(path.clone());
        if !ok {
            return;
        }
        if age < self.grace && !self.o.pressure {
            self.held(
                kind.into(),
                path,
                slug,
                format!(
                    "pid {pid} gone; removed after {} untouched",
                    round_duration(self.grace)
                ),
            );
            return;
        }
        let root = self
            .projects
            .iter()
            .find(|p| p.str("slug") == slug)
            .map(|p| p.str("path"))
            .unwrap_or_default();
        let why = format!("{what} by pid {pid} is gone");
        if self.o.dry_run {
            self.rep.removed.push(Swept {
                kind: kind.into(),
                path,
                project: slug,
                why,
                bytes: 0,
                patch: String::new(),
            });
            return;
        }
        if !root.is_empty() && !scratch {
            let _ = crate::util::git_timeout(
                &root,
                Duration::from_secs(60),
                &["worktree", "remove", "--force", &path],
            );
            self.prune.insert(root, true);
        }
        self.remove(kind.into(), path, slug, why);
    }
    /// Open jobs of a project that was removed: `hive project remove` cancels the queued
    /// ones and lets leased ones finish, but a leased job whose run is lost comes back as
    /// queued for a project no daemon lists any more and would wait forever.
    pub(crate) fn sweep_orphan_jobs(&mut self) {
        let Ok(conn) = self.s.conn() else { return };
        let rows = crate::util::must_rows(
            &conn,
            "SELECT j.id, j.project, j.status FROM jobs j JOIN projects p ON p.slug = j.project \
             WHERE j.status IN ('queued', 'blocked') AND p.status != 'active' ORDER BY j.created_at",
            &[],
        );
        for job in rows {
            let id = job.str("id");
            let slug = job.str("project");
            let why = format!("project {slug} was removed");
            let item = Swept {
                kind: "job".into(),
                path: id.clone(),
                project: slug.clone(),
                why: why.clone(),
                bytes: 0,
                patch: String::new(),
            };
            if self.o.dry_run {
                self.rep.removed.push(item);
                continue;
            }
            let result = format!("cancelled: {why}");
            crate::util::exec1(
                &conn,
                "UPDATE jobs SET status = 'cancelled', result = ?, finished_at = ?, lease_agent = '', lease_until = '' WHERE id = ? AND status IN ('queued', 'blocked')",
                &[&result, &self.now, &id],
            );
            crate::util::event_at(
                &conn,
                &self.now,
                &self.o.actor,
                "job.cancelled",
                &id,
                serde_json::Value::String(result),
            );
            self.rep.removed.push(item);
        }
    }
    /// Step transcripts of harness sessions that ended more than `daemon.sweep_keep_days`
    /// ago: the session rows keep their counts, tokens, cost and submission; the step-by-step
    /// content is a run log and goes with the run logs.
    pub(crate) fn sweep_harness_steps(&mut self) {
        if self.transcripts.is_zero() {
            return;
        }
        let keep_days = self.transcripts.as_secs() / 86_400;
        let before = crate::util::plus_minutes(&self.now, -((keep_days * 24 * 60) as f64));
        let found = match self.s.prune_harness_steps(&before, !self.o.dry_run) {
            Ok(found) => found,
            Err(err) => {
                self.failed(
                    "harness transcripts: {}".into(),
                    vec![serde_json::Value::String(crate::run::err_message(&err))],
                );
                return;
            }
        };
        if found.steps == 0 {
            return;
        }
        let mut path = format!(
            "{} {} of {} {}",
            found.steps,
            crate::util::plural(found.steps as i32, "harness step"),
            found.sessions,
            crate::util::plural(found.sessions as i32, "session")
        );
        if found.events > 0 {
            path.push_str(&format!(
                " and {} {}",
                found.events,
                crate::util::plural(found.events as i32, "step event")
            ));
        }
        self.rep.removed.push(Swept {
            kind: "transcript".into(),
            path,
            project: String::new(),
            why: format!("ended more than {keep_days}d ago"),
            bytes: found.bytes,
            patch: String::new(),
        });
    }

    /// The trajectory files under `HIVE_HOME/harness` of sessions that ended
    /// more than `daemon.transcript_keep_days` ago (by the file's last write;
    /// a running session's file is never taken). The hub's download of a
    /// pruned one answers not found; the session's rows stay.
    pub(crate) fn sweep_trajectories(&mut self) {
        if self.transcripts.is_zero() {
            return;
        }
        let running = self.s.running_harness_trajectories().unwrap_or_default();
        let found = crate::retention::stale_trajectories(
            &Path::new(&self.home).join("harness"),
            self.transcripts,
            self.clock.into(),
            &running,
        );
        let why = format!("older than {}", round_duration(self.transcripts));
        for t in found {
            self.remove(
                "trajectory".into(),
                t.path.display().to_string(),
                String::new(),
                why.clone(),
            );
        }
    }

    /// Sessions of the other agent programs the owner listed in
    /// `daemon.sweep_runners` (runners.rs) untouched for
    /// `daemon.runner_keep_days`: Copilot CLI session folders, Claude Code
    /// transcripts with the folders kept beside them, Codex rollouts, Gemini
    /// chats. A session its program still holds is held with the reason.
    /// Every pass also refreshes the note the hub shows (what is installed,
    /// how many sessions, how old); sizes and versions hourly, since a walk
    /// of a 16 GB `~/.copilot` is not for every ten minutes. Pressure does
    /// not shorten this window: these are the owner's conversations, not
    /// Hive's leftovers.
    pub(crate) fn sweep_runner_sessions(&mut self) {
        if self.o.user_home.is_empty() {
            // The pass is skipped; the report holds no note and the caller
            // falls back to the last saved one.
            return;
        }
        let home = Path::new(&self.o.user_home).to_path_buf();
        let setting = self.s.setting(crate::runners::SETTING, "");
        let keep_days = self
            .s
            .setting(crate::runners::KEEP_SETTING, "30")
            .parse::<i64>()
            .unwrap_or(30)
            .max(1);
        let keep = Duration::from_secs((keep_days as u64).saturating_mul(86_400));
        let found = crate::runners::detect(&home);
        let managed = crate::runners::managed(&setting, &found);
        let previous = crate::runners::RunnersNote::load(&self.s);
        let cutoff: std::time::SystemTime = self.clock.into();
        let cutoff = cutoff.checked_sub(keep).unwrap_or(std::time::UNIX_EPOCH);
        let why = format!("untouched for {keep_days}d");
        let mut note = crate::runners::RunnersNote {
            at: self.now.clone(),
            measured_at: previous
                .as_ref()
                .map(|p| p.measured_at.clone())
                .unwrap_or_default(),
            keep_days,
            setting: setting.clone(),
            decided: crate::runners::decided(&setting),
            runners: Vec::new(),
        };
        let mut touched = false;
        for d in &found {
            let before = previous
                .as_ref()
                .and_then(|p| p.runner(d.runner.id).cloned());
            let mut r = crate::runners::RunnerNote {
                id: d.runner.id.to_string(),
                label: d.runner.label.to_string(),
                binary: d.binary.display().to_string(),
                version: before
                    .as_ref()
                    .map(|b| b.version.clone())
                    .unwrap_or_default(),
                dir: d.dir.display().to_string(),
                dir_exists: d.dir_exists,
                sessions_dir: d.sessions_dir().display().to_string(),
                bytes: before.as_ref().map(|b| b.bytes).unwrap_or_default(),
                capped: before.as_ref().is_some_and(|b| b.capped),
                sweeps: d.runner.sweeps,
                managed: managed.contains(&d.runner.id),
                note: d.runner.note.to_string(),
                removed: before.as_ref().map(|b| b.removed).unwrap_or_default(),
                freed: before.as_ref().map(|b| b.freed).unwrap_or_default(),
                removed_at: before
                    .as_ref()
                    .map(|b| b.removed_at.clone())
                    .unwrap_or_default(),
                ..Default::default()
            };
            let sessions = crate::runners::sessions(d);
            r.sessions = sessions.len() as i64;
            r.oldest = sessions
                .first()
                .map(|x| crate::runners::iso(x.newest))
                .unwrap_or_default();
            r.newest = sessions
                .last()
                .map(|x| crate::runners::iso(x.newest))
                .unwrap_or_default();
            let mut removed = 0;
            let mut freed = 0;
            for session in &sessions {
                if session.newest >= cutoff {
                    continue;
                }
                r.stale += 1;
                if !session.live.is_empty() {
                    r.live += 1;
                    if r.managed {
                        self.held(
                            "session".into(),
                            session.path().display().to_string(),
                            String::new(),
                            format!("{} session {}", d.runner.label, session.live),
                        );
                    }
                    continue;
                }
                if !r.managed {
                    continue;
                }
                if let Some(bytes) = self.remove_paths(
                    "session".into(),
                    &session.paths,
                    format!("{} session {why}", d.runner.label),
                ) {
                    removed += 1;
                    freed += bytes;
                }
            }
            if removed > 0 {
                touched = true;
                r.stale -= removed;
                r.sessions -= removed;
                if !self.o.dry_run {
                    r.removed = removed;
                    r.freed = freed;
                    r.removed_at = self.now.clone();
                }
                if d.runner.id == "codex" && !self.o.dry_run {
                    crate::runners::prune_empty_dirs(&d.sessions_dir(), 3);
                }
            }
            note.runners.push(r);
        }
        // Sizes and versions: hourly, after a removal, or when a program
        // appeared or went since the last look.
        let same_set = previous.as_ref().is_some_and(|p| {
            p.runners.len() == note.runners.len()
                && p.runners
                    .iter()
                    .zip(note.runners.iter())
                    .all(|(a, b)| a.id == b.id && a.dir == b.dir && a.binary == b.binary)
        });
        let measured_age = crate::util::parse_iso(&note.measured_at)
            .ok()
            .map(|t| self.clock.signed_duration_since(t))
            .and_then(|d| d.to_std().ok());
        let stale_measure = measured_age.is_none_or(|d| d >= crate::runners::MEASURE_EVERY);
        if touched || !same_set || stale_measure {
            for r in &mut note.runners {
                let m = crate::runners::measure(Path::new(&r.dir));
                r.bytes = m.bytes;
                r.capped = m.capped;
                r.version = crate::runners::version_of(Path::new(&r.binary));
            }
            note.measured_at = self.now.clone();
        }
        if !self.o.dry_run
            && let Err(err) = note.save(&self.s)
        {
            self.failed(
                "runners note: {}".into(),
                vec![serde_json::Value::String(crate::run::err_message(&err))],
            );
        }
        self.rep.runners = Some(note);
    }

    /// Removes the files of one session - the main path the report names
    /// and whatever its program keeps beside it - as one item carrying their
    /// total size. Nothing is killed first: the processes under the owner's
    /// home are not Hive's. `None` when the first path could not go.
    pub(crate) fn remove_paths(
        &mut self,
        kind: String,
        paths: &[PathBuf],
        why: String,
    ) -> Option<i64> {
        let main = paths.first()?;
        let bytes: i64 = paths
            .iter()
            .map(|p| disk_usage(p.display().to_string()))
            .sum();
        if !self.o.dry_run {
            for (i, path) in paths.iter().enumerate() {
                match crate::retention::discard_dir(Path::new(&self.home), path) {
                    Ok(_) => {}
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => {
                        self.failed(format!("cannot remove {}: {err}", path.display()), vec![]);
                        if i == 0 {
                            return None;
                        }
                    }
                }
            }
        }
        self.rep.removed.push(Swept {
            kind,
            path: main.display().to_string(),
            project: String::new(),
            why,
            bytes,
            patch: String::new(),
        });
        Some(bytes)
    }

    /// The worker briefs (`briefs` rows) of runs over for more than
    /// `daemon.sweep_keep_days` whose job is in an end state: a brief is the
    /// task text a run was given, read while the run sets up and by nothing
    /// afterwards but the disk-room footprint of a project's last ten runs,
    /// so it keeps as long as a saved patch; the run and job rows stay.
    pub(crate) fn sweep_briefs(&mut self) {
        if self.keep.is_zero() {
            return;
        }
        let keep_days = self.keep.as_secs() / 86_400;
        let before = crate::util::plus_minutes(&self.now, -((keep_days * 24 * 60) as f64));
        let found = match self.s.prune_briefs(&before, !self.o.dry_run) {
            Ok(found) => found,
            Err(err) => {
                self.failed(
                    "worker briefs: {}".into(),
                    vec![serde_json::Value::String(crate::run::err_message(&err))],
                );
                return;
            }
        };
        if found.briefs == 0 {
            return;
        }
        self.rep.removed.push(Swept {
            kind: "brief".into(),
            path: format!(
                "{} {}",
                found.briefs,
                crate::util::plural(found.briefs as i32, "worker brief")
            ),
            project: String::new(),
            why: format!("run finished more than {keep_days}d ago"),
            bytes: found.bytes,
            patch: String::new(),
        });
    }

    /// Copies daemon.log and hub.log aside and truncates them in place once
    /// they pass `daemon.log_max_mb`; the launcher writes them in append
    /// mode, so the live processes continue from the new end.
    pub(crate) fn cap_logs(&mut self) {
        if self.log_max == 0 {
            return;
        }
        for name in crate::retention::CAPPED_LOGS {
            let path = Path::new(&self.home).join("logs").join(name);
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if meta.len() <= self.log_max {
                continue;
            }
            let item = Swept {
                kind: "log".into(),
                path: path.display().to_string(),
                project: String::new(),
                why: format!("over {} (kept as {name}.1)", size_text(self.log_max as i64)),
                bytes: meta.len() as i64,
                patch: String::new(),
            };
            if self.o.dry_run {
                self.rep.removed.push(item);
                continue;
            }
            match crate::retention::cap_log(&path, self.log_max) {
                Ok(Some(_)) => self.rep.removed.push(item),
                Ok(None) => {}
                Err(err) => self.failed(format!("cannot cap {}: {err}", path.display()), vec![]),
            }
        }
    }

    /// Stale `bin/hive.*` files: what the launcher's crash guard and the
    /// self-update set aside and nothing reads after a week.
    pub(crate) fn sweep_binaries(&mut self) {
        let bin = Path::new(&self.home).join("bin");
        for b in crate::retention::stale_binaries(&bin, self.clock.into()) {
            self.remove(
                "binary".into(),
                b.path.display().to_string(),
                String::new(),
                format!("stale for {}", round_duration(b.age)),
            );
        }
    }

    /// The shared build-cache lanes (`HIVE_HOME/cache/cargo-target/<slug>/<n>`):
    /// a lane of a project the store no longer lists or one unused for
    /// `daemon.build_cache_keep_days` goes whole; a lane in use is held; any
    /// other has its dead units and stale incremental caches pruned like a
    /// project's own shared Cargo target. The hub sessions' folders beside
    /// them follow `sweep_session_cache`.
    pub(crate) fn sweep_build_cache(&mut self) {
        let home = PathBuf::from(&self.home);
        // The lane folder of each project, back to the slug its verify lock
        // is named after.
        let known: BTreeMap<String, String> = self
            .projects
            .iter()
            .map(|p| (crate::buildcache::lane_slug(&p.str("slug")), p.str("slug")))
            .collect();
        let now: std::time::SystemTime = self.clock.into();
        let mut lanes = crate::buildcache::lanes(&home);
        if self.o.pressure {
            lanes.sort_by_cached_key(|(_, lane)| {
                std::cmp::Reverse(disk_usage(lane.display().to_string()))
            });
        }
        for (slug, lane) in lanes {
            let path = lane.display().to_string();
            if is_session_cache(&lane) {
                self.sweep_session_cache(&slug, &lane, known.contains_key(&slug));
                continue;
            }
            let busy = crate::buildcache::lane_busy(&lane);
            let Some(project) = known.get(&slug).cloned() else {
                if busy {
                    self.held("cache".into(), path, slug, "run in flight".into());
                } else {
                    self.remove("cache".into(), path, slug, "no such project".into());
                }
                continue;
            };
            if busy {
                // A run holds the lane, but most of the time it is not
                // building: each profile whose `.cargo-lock` is free is
                // pruned while no verification of the project runs (the
                // pass holds its verify lock), and the executables a check
                // or test still needs stay (`ExecutablesInUse`).
                let Some(_verify_lock) = (match self.take_verify_lock(&project) {
                    Ok(lock) => Some(lock),
                    Err(reason) => {
                        self.held(
                            "cache".into(),
                            path,
                            slug.clone(),
                            format!("run in flight; {reason}"),
                        );
                        None
                    }
                }) else {
                    continue;
                };
                let total =
                    self.prune_cargo_cache(&slug, &lane, Some("run in flight: cargo lock held"));
                if total.pruned() {
                    self.rep.cargo_target.push(total);
                }
                continue;
            }
            let idle = crate::buildcache::lane_last_used(&lane)
                .and_then(|t| now.duration_since(t).ok())
                .unwrap_or(Duration::ZERO);
            if idle >= self.cache_keep {
                self.remove(
                    "cache".into(),
                    path,
                    slug,
                    format!("unused for {}", round_duration(idle)),
                );
                continue;
            }
            let total = self.prune_cargo_cache(&slug, &lane, None);
            if total.pruned() {
                self.rep.cargo_target.push(total);
            }
        }
    }

    /// One build folder of the hub's sessions (`chat-<id>`, `<id>` being the
    /// session that owns the worktree; `chat`, which all of a project shared
    /// until 2026-12-27). A session holds no lane lock, so the folder's age
    /// is that of the last build into it, and it is removed only while
    /// nothing uses it (`remove_side_cache`). One whose worktree is gone goes
    /// at once, whichever way the worktree went; any other when unused for
    /// `daemon.build_cache_keep_days` (an hour under the disk floor, or when
    /// the project is no longer listed). A session that builds again after
    /// that gets a new one.
    fn sweep_session_cache(&mut self, slug: &str, lane: &Path, known: bool) {
        let name = lane
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let now: std::time::SystemTime = self.clock.into();
        let since = |t: std::time::SystemTime| now.duration_since(t).unwrap_or(Duration::ZERO);
        // A seed being made is seconds old; one an hour old was left behind.
        if let Some(begun) = hive_harness::buildenv::seed_begun(&name) {
            let age = since(std::time::UNIX_EPOCH + Duration::from_secs(begun.max(0) as u64));
            if age >= PRESSURE_CACHE_KEEP {
                self.remove_side_cache(lane, slug.into(), "a copy that was never finished".into());
            }
            return;
        }
        if let Some(id) = name.strip_prefix(hive_harness::buildenv::CHAT_LANE_PREFIX)
            && !self.session_builds_in(slug, id)
        {
            self.remove_side_cache(lane, slug.into(), "its worktree is gone".into());
            return;
        }
        let used = cargo_target_last_built(lane).max(crate::buildcache::lane_last_used(lane));
        let idle = used.map_or(Duration::ZERO, since);
        let keep = if known {
            self.cache_keep
        } else {
            PRESSURE_CACHE_KEEP
        };
        if idle >= keep {
            let path = lane.display().to_string();
            // A dry run already listed it with its worktree.
            if !self.rep.removed.iter().any(|r| r.path == path) {
                let why = format!("unused for {}", round_duration(idle));
                self.remove_side_cache(lane, slug.into(), why);
            }
            return;
        }
        let total = self.prune_cargo_cache(slug, lane, None);
        if total.pruned() {
            self.rep.cargo_target.push(total);
        }
    }

    /// Whether a session works in a folder of the session `id` that is on
    /// disk and whose builds go to the project folder `slug`; true when the
    /// store cannot say.
    fn session_builds_in(&self, slug: &str, id: &str) -> bool {
        let Ok(conn) = self.s.conn() else {
            return true;
        };
        let Ok(rows) = crate::util::query_rows(
            &conn,
            "SELECT project, cwd FROM conversations WHERE cwd != ''",
            &[],
        ) else {
            return true;
        };
        let owner = Path::new(&self.home).join("work").join("chat").join(id);
        rows.iter().any(|r| {
            let cwd = r.str("cwd");
            hive_harness::buildenv::project_dir(&r.str("project")) == slug
                && crate::util::is_inside(&cwd, &owner.display().to_string())
                && Path::new(&cwd).is_dir()
        })
    }

    /// Removes the build folder of the session worktree `cwd`, which goes in
    /// this pass. One still in use is held, and goes in a later pass
    /// (`sweep_session_cache`).
    fn remove_worktree_cache(&mut self, slug: &str, cwd: &str) {
        let chat_root = Path::new(&self.home).join("work").join("chat");
        let Some(owner) = Path::new(cwd)
            .strip_prefix(&chat_root)
            .ok()
            .and_then(|p| p.components().next())
        else {
            return;
        };
        let lane = hive_harness::buildenv::target_dir(
            &self.home,
            slug,
            &owner.as_os_str().to_string_lossy(),
        );
        if lane.is_dir() {
            self.remove_side_cache(&lane, slug.into(), "its worktree is gone".into());
        }
    }

    /// Hive's other Cargo caches, `HIVE_HOME/cache/cargo-target-<kind>/<project>`:
    /// the target a project's measurements share (`cargo-target-measure`),
    /// the one a scheduled check builds into
    /// (`cargo-target-check/<project>/<schedule>`) and the landing lane a
    /// hook falls back to (`cargo-target-land`). Nothing looked at them until
    /// 2026-12-07, when the first two held 61 GB between them and the disk
    /// floor had held the owner's jobs for five hours. The rules follow the
    /// lanes' (`sweep_build_cache`): a cache nothing was built into for
    /// `daemon.build_cache_keep_days` (an hour under the disk floor) goes
    /// whole, and so does one of a project the store no longer lists as
    /// active, an hour after its last build (a lane is locked for a whole
    /// run, these are not, so a build of minutes ago may be a check between
    /// two of its steps); any other is pruned like a shared Cargo target,
    /// under the project's verify lock. A cache in use (`side_cache_in_use`)
    /// is never removed whole. The target a project's verify command names
    /// is the project's own and stays with `sweep_cargo_targets`.
    pub(crate) fn sweep_side_caches(&mut self) {
        if self.s.setting("hygiene.cargo_target", "on") == "off" {
            return;
        }
        let home = PathBuf::from(&self.home);
        // Read from the store, not `self.projects`: a project whose checkout
        // probe timed out this pass is still a project. A store that cannot
        // be read names no project, which must not read as "none is left".
        let active = self.s.conn().map_err(|e| e.to_string()).and_then(|conn| {
            crate::util::query_rows(
                &conn,
                "SELECT slug, verify_cmd FROM projects WHERE status = 'active'",
                &[],
            )
            .map_err(|e| e.to_string())
        });
        let active = match active {
            Ok(rows) => rows,
            Err(err) => {
                self.failed(
                    format!("cargo caches left alone: cannot read projects: {err}"),
                    vec![],
                );
                return;
            }
        };
        let mut known: BTreeMap<String, String> = BTreeMap::new();
        let mut named: Vec<PathBuf> = Vec::new();
        for p in &active {
            let slug = p.str("slug");
            known.insert(crate::buildcache::lane_slug(&slug), slug.clone());
            known.insert(slug.clone(), slug);
            if let Some(target) = project_cargo_target_dir(&p.str("verify_cmd")) {
                named.push(canonical_or_self(Path::new(&target)));
            }
        }
        let mut targets = side_cache_targets(&home);
        targets.retain(|(_, target)| {
            let canon = canonical_or_self(target);
            !named
                .iter()
                .any(|n| canon.starts_with(n) || n.starts_with(&canon))
        });
        if targets.is_empty() {
            return;
        }
        if self.o.pressure {
            targets.sort_by_cached_key(|(_, target)| {
                std::cmp::Reverse(disk_usage(target.display().to_string()))
            });
        }
        let now: std::time::SystemTime = self.clock.into();
        // Read again wherever it decides: a wait for the verify lock may
        // have taken minutes, and a build since then makes the age zero.
        let idle = |target: &Path| {
            cargo_target_last_built(target)
                .and_then(|t| now.duration_since(t).ok())
                .unwrap_or(Duration::ZERO)
        };
        for (folder, target) in targets {
            let path = target.display().to_string();
            let Some(project) = known.get(&folder).cloned() else {
                let gone = "no active project of that name";
                if idle(&target) < PRESSURE_CACHE_KEEP {
                    self.held(
                        "cache".into(),
                        path,
                        folder,
                        format!(
                            "{gone}; removed {} after its last build",
                            round_duration(PRESSURE_CACHE_KEEP)
                        ),
                    );
                } else {
                    self.remove_side_cache(&target, folder, gone.into());
                }
                continue;
            };
            // Nothing was ever built there (every project gets a measurement
            // folder, also one that builds nothing with Cargo): nothing to
            // prune or free, and no reason to take the project's lock.
            if cargo_profile_dirs(&target).is_empty() {
                continue;
            }
            // Where verifications take turns (`verify.lock`) a check, a
            // landing and a commit hook build under this lock, so holding it
            // means none of the project is between two of its builds - the
            // rule the lanes and the verify targets are pruned under. A
            // build that does not take it is kept out by each profile's
            // `.cargo-lock` and the executables in use, and by
            // `side_cache_in_use` before a cache goes whole.
            let Some(_verify_lock) = (match self.take_verify_lock(&project) {
                Ok(lock) => Some(lock),
                Err(reason) => {
                    self.held("cache".into(), path.clone(), project.clone(), reason);
                    None
                }
            }) else {
                continue;
            };
            let idle = idle(&target);
            if idle >= self.cache_keep
                && self.remove_side_cache(
                    &target,
                    project.clone(),
                    format!("nothing built into it for {}", round_duration(idle)),
                )
            {
                continue;
            }
            let total = self.prune_cargo_cache(&project, &target, Some("a build holds it"));
            if total.pruned() {
                self.rep.cargo_target.push(total);
            }
        }
    }

    /// Removes the unused cache at `target` whole, for the reason `why`,
    /// unless something uses it this minute (`side_cache_in_use`), which is
    /// then why it is held. It is measured first: the walk of a cache of
    /// gigabytes takes seconds, and the look at who uses it has to be the
    /// last thing before the folder goes. Says whether it went.
    fn remove_side_cache(&mut self, target: &Path, project: String, why: String) -> bool {
        let path = target.display().to_string();
        let bytes = disk_usage(path.clone());
        match side_cache_in_use(&self.s, target) {
            Some(used) => {
                self.held("cache".into(), path, project, format!("{why}, but {used}"));
                false
            }
            None => self.remove_measured("cache".into(), path, project, why, bytes),
        }
    }

    /// Gives the store's free pages back once they pass `daemon.vacuum_free_mb`.
    /// A store in incremental auto-vacuum mode frees a slice every pass; one
    /// that is not takes the one full VACUUM the switch needs only while no
    /// run and no harness session is in flight and the disk has room for a
    /// copy of the file, since that VACUUM holds every writer off while it
    /// copies.
    pub(crate) fn sweep_store_space(&mut self) {
        if self.vacuum_free <= 0 {
            return;
        }
        let space = match self.s.db_space() {
            Ok(space) => space,
            Err(err) => {
                self.failed(
                    "store space: {}".into(),
                    vec![serde_json::Value::String(crate::run::err_message(&err))],
                );
                return;
            }
        };
        if space.free_bytes() < self.vacuum_free {
            return;
        }
        let path = self.s.path.clone();
        let incremental = space.auto_vacuum == hive_store::AUTO_VACUUM_INCREMENTAL;
        if !incremental {
            if let Some(why) = self.store_busy_reason() {
                self.held("store".into(), path, String::new(), why);
                return;
            }
            let free_disk = (crate::executor::free_mb(Path::new(&self.home)).max(0) as i64) << 20;
            let need = space.bytes() * 2;
            if free_disk < need {
                self.held(
                    "store".into(),
                    path,
                    String::new(),
                    format!(
                        "a full VACUUM needs {} free on disk, {} free",
                        size_text(need),
                        size_text(free_disk)
                    ),
                );
                return;
            }
        }
        let mut item = Swept {
            kind: "store".into(),
            path,
            project: String::new(),
            why: format!(
                "{} of free pages{}",
                size_text(space.free_bytes()),
                if incremental {
                    ""
                } else {
                    ", switched to incremental auto-vacuum"
                }
            ),
            bytes: space.free_bytes(),
            patch: String::new(),
        };
        if self.o.dry_run {
            self.rep.removed.push(item);
            return;
        }
        // One slice per pass: the threshold's worth of pages.
        let max_pages = (self.vacuum_free / space.page_size.max(1)).max(1);
        match self.s.vacuum(max_pages) {
            Ok(got) => {
                item.bytes = got.freed_bytes;
                item.why = format!("{} ({} in {} ms)", item.why, got.mode, got.millis);
                self.rep.removed.push(item);
            }
            Err(err) => self.failed(
                "store vacuum: {}".into(),
                vec![serde_json::Value::String(crate::run::err_message(&err))],
            ),
        }
    }

    fn store_busy_reason(&self) -> Option<String> {
        if self.o.inflight.values().any(|v| *v) {
            return Some("runs in flight".into());
        }
        let conn = self.s.conn().ok()?;
        let runs: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM runs WHERE status = 'running'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if runs > 0 {
            return Some(format!(
                "{runs} {} in progress",
                crate::util::plural(runs as i32, "run")
            ));
        }
        let sessions: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM harness_sessions WHERE status = 'running'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if sessions > 0 {
            return Some(format!(
                "{sessions} {} running",
                crate::util::plural(sessions as i32, "harness session")
            ));
        }
        None
    }

    /// Measurement clone roots (HIVE_HOME/fleet/measure-*) whose measuring
    /// process is gone: a measurement removes its own root when it ends, so a
    /// root that outlives its process was left by a kill or a crash.
    pub(crate) fn sweep_measure_roots(&mut self) {
        let roots = match hive_evolve::clones::measurement_roots(&self.s) {
            Ok(roots) => roots,
            Err(err) => {
                self.failed(
                    "measurement clone roots: {}".into(),
                    vec![serde_json::Value::String(crate::run::err_message(&err))],
                );
                return;
            }
        };
        for root in roots {
            if let Some(pid) = root.pid
                && process_alive(pid)
            {
                self.held(
                    "measure".into(),
                    root.path,
                    String::new(),
                    format!("measurement by pid {pid} still running"),
                );
                continue;
            }
            let owner = match root.pid {
                Some(pid) => format!("measurement by pid {pid} is gone"),
                None => "no measurement owns it".to_string(),
            };
            let (age, ok) = self.age(root.path.clone());
            if !ok {
                continue;
            }
            if age < self.grace {
                self.held(
                    "measure".into(),
                    root.path,
                    String::new(),
                    format!(
                        "{owner}; removed after {} untouched",
                        round_duration(self.grace)
                    ),
                );
                continue;
            }
            let item = Swept {
                kind: "measure".into(),
                path: root.path.clone(),
                project: String::new(),
                why: owner,
                bytes: disk_usage(root.path.clone()),
                patch: String::new(),
            };
            if self.o.dry_run {
                self.rep.removed.push(item);
                continue;
            }
            match hive_evolve::clones::remove_measurement_root(&self.s, &root.id) {
                Ok(()) => self.rep.removed.push(item),
                Err(err) => self.failed(
                    "remove {}: {}".into(),
                    vec![
                        serde_json::Value::String(root.path),
                        serde_json::Value::String(crate::run::err_message(&err)),
                    ],
                ),
            }
        }
    }
    pub(crate) fn sweep_stray_worktrees(&mut self) {
        let dir = Path::new(&self.home).join("worktrees");
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let path = e.path().display().to_string();
            let (live, is_repo) = live_worktree(path.clone());
            if !live.is_empty() {
                if is_repo {
                    self.held(
                        "stray-worktree".into(),
                        path,
                        String::new(),
                        format!("a repository of its own ({live}); remove it by hand"),
                    );
                } else {
                    self.held(
                        "stray-worktree".into(),
                        path,
                        String::new(),
                        format!(
                            "a worktree git still lists ({live}); `git worktree remove` it by hand"
                        ),
                    );
                }
                continue;
            }
            let (age, ok) = self.age(path.clone());
            if !ok {
                continue;
            }
            if age < self.grace {
                self.held(
                    "stray-worktree".into(),
                    path,
                    String::new(),
                    format!(
                        "no repository lists it; removed after {} untouched",
                        round_duration(self.grace)
                    ),
                );
            } else {
                self.remove(
                    "stray-worktree".into(),
                    path,
                    String::new(),
                    format!(
                        "no repository lists it, untouched for {}",
                        round_duration(age)
                    ),
                );
            }
        }
    }
    pub(crate) fn sweep_checkout(&mut self, proj: Row) {
        let root = proj.str("path");
        let slug = proj.str("slug");
        if !crate::util::file_exists(&Path::new(&root).join(".git").display().to_string()) {
            return;
        }
        let refs = crate::util::git_timeout(
            &root,
            Duration::from_secs(30),
            &["for-each-ref", "--format=%(refname)", "refs/hive/landing/"],
        );
        if refs.ok() {
            for rf in refs.stdout.split_whitespace() {
                let job_id = rf.trim_start_matches("refs/hive/landing/").to_string();
                if let Some(why) = nonempty(self.job_hold(job_id.clone())) {
                    self.held("ref".into(), rf.into(), slug.clone(), why);
                    continue;
                }
                if !self.o.dry_run
                    && !crate::util::git_timeout(
                        &root,
                        Duration::from_secs(30),
                        &["update-ref", "-d", rf],
                    )
                    .ok()
                {
                    self.failed(format!("cannot delete {rf} in {root}"), vec![]);
                    continue;
                }
                self.rep.removed.push(Swept {
                    kind: "ref".into(),
                    path: rf.into(),
                    project: slug.clone(),
                    why: format!("holding ref of a landing step that is over ({job_id})"),
                    ..Default::default()
                });
            }
        }
        let def = match proj.str("default_branch").as_str() {
            "" | "HEAD" => "main".to_string(),
            x => x.to_string(),
        };
        let head = crate::util::git_branch(&root);
        let tips = crate::util::git_timeout(
            &root,
            Duration::from_secs(30),
            &[
                "for-each-ref",
                "--format=%(refname:short)%09%(committerdate:unix)%09%(objectname)",
                "refs/heads/hive/",
                "refs/heads/evolve/",
            ],
        );
        if tips.ok() {
            for line in tips.stdout.lines() {
                let f: Vec<&str> = line.trim().split('\t').collect();
                if f.len() >= 3 && !f[0].is_empty() {
                    self.sweep_branch(
                        root.clone(),
                        slug.clone(),
                        def.clone(),
                        head.clone(),
                        f[0].into(),
                        f[1].into(),
                        f[2].into(),
                    );
                }
            }
        }
        let list = crate::util::git_timeout(
            &root,
            Duration::from_secs(30),
            &["worktree", "list", "--porcelain"],
        );
        if list.ok() {
            for wt in parse_worktrees(&list.stdout).into_iter().skip(1) {
                self.sweep_project_worktree(&root, &slug, &def, &head, wt);
            }
        }
        if (self.prune.get(&root).copied().unwrap_or(false)
            || (list.ok() && list.stdout.contains("\nprunable")))
            && !self.o.dry_run
        {
            let _ =
                crate::util::git_timeout(&root, Duration::from_secs(30), &["worktree", "prune"]);
        }
    }
    /// Under the disk floor, a closed session's checkout that stays for its
    /// uncommitted changes or unlanded commits gives back the folders an
    /// install or a build makes again (`CHAT_INSTALL_DIRS`). Only folders git
    /// ignores are taken, so nothing the session wrote and git would show
    /// goes, and none while a process works in the checkout.
    fn sweep_chat_installs(&mut self, cwd: &str, slug: &str, id: &str, ago: Duration) {
        if !self.o.pressure || ago < PRESSURE_CHAT_KEEP {
            return;
        }
        let ignored = crate::util::git_timeout(
            cwd,
            Duration::from_secs(120),
            &[
                "ls-files",
                "-z",
                "--others",
                "--ignored",
                "--exclude-standard",
                "--directory",
            ],
        );
        if !ignored.ok() {
            return;
        }
        // A folder comes back with a trailing slash; a link to one does not.
        let dirs: Vec<PathBuf> = ignored
            .stdout
            .split('\0')
            .filter_map(|l| l.strip_suffix('/'))
            .map(|l| Path::new(cwd).join(l))
            .filter(|d| {
                d.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| CHAT_INSTALL_DIRS.contains(&n))
            })
            .collect();
        if dirs.is_empty() {
            return;
        }
        let why = format!(
            "conversation {id} closed {} ago and the disk is under the floor; an install or a build makes it again",
            round_duration(ago)
        );
        if let Some(p) = crate::proc::processes_under(Path::new(cwd)).first() {
            let used = format!(
                "{why}, but {} (pid {}) works in the checkout",
                p.name, p.pid
            );
            for d in dirs {
                self.held(
                    "cache".into(),
                    d.display().to_string(),
                    slug.into(),
                    used.clone(),
                );
            }
            return;
        }
        for d in dirs {
            let path = d.display().to_string();
            let bytes = disk_usage(path.clone());
            self.remove_measured("cache".into(), path, slug.into(), why.clone(), bytes);
        }
    }

    /// The worktrees of hub conversations (`work/chat/<id>/<slug>`) closed or
    /// archived for over `daemon.chat_worktree_keep_days` (zero keeps them
    /// all; under the disk floor a clean one whose branch is on the default
    /// branch goes after [`PRESSURE_CHAT_KEEP`]): each one is a full checkout
    /// with its installs, and closed ones piled up (32 GB for 70 folders).
    /// One goes with `git worktree remove` on the project checkout, then
    /// `worktree prune`, when `git status --porcelain` in it is empty (and,
    /// for a closed one, its work is on the default branch). Its
    /// branch (`branch_hold` keeps a conversation's branch while the
    /// conversation exists), `artifacts/` and `attachments/` stay; the
    /// row's cwd and branch are cleared, so the next message the owner writes
    /// re-adds the worktree from the branch (`attach_workspace`) instead of a
    /// scratch folder. A worktree shared by several conversations (a parent
    /// and its sub-conversations) is judged by the one closed last, and held
    /// while any of them is open; a dirty one is held with one line naming it.
    pub(crate) fn sweep_chat_worktrees(&mut self) {
        if self.chat_keep.is_zero() {
            return;
        }
        let Ok(conn) = self.s.conn() else {
            return;
        };
        let rows = crate::util::query_rows(
            &conn,
            "SELECT id, project, cwd, branch, status, updated_at, last_at FROM conversations WHERE cwd != '' ORDER BY id",
            &[],
        )
        .unwrap_or_default();
        drop(conn);
        let chat_root = Path::new(&self.home).join("work").join("chat");
        let now = crate::util::must_iso(&self.now);
        let mut done: Vec<String> = Vec::new();
        for row in &rows {
            let (slug, cwd, branch) = (row.str("project"), row.str("cwd"), row.str("branch"));
            if !matches!(row.str("status").as_str(), "closed" | "archived")
                || slug.is_empty()
                || branch.is_empty()
                || done.iter().any(|d| d == &cwd)
                || !crate::util::is_inside(&cwd, &chat_root.display().to_string())
                || !Path::new(&cwd).join(".git").is_file()
            {
                continue;
            }
            // The folder is judged once, for all who share it.
            done.push(cwd.clone());
            // Every conversation in this folder: a parent session and its
            // sub-sessions share one worktree, which goes by the one of them
            // closed last, never by the oldest.
            let sharers: Vec<&crate::util::Row> = rows
                .iter()
                .filter(|o| same_path(&o.str("cwd"), &cwd))
                .collect();
            let closed_at = |o: &crate::util::Row| {
                [o.str("updated_at"), o.str("last_at")]
                    .iter()
                    .filter_map(|t| crate::util::parse_iso(t).ok())
                    .max()
            };
            let last = sharers
                .iter()
                .filter(|o| matches!(o.str("status").as_str(), "closed" | "archived"))
                .filter_map(|o| closed_at(o).map(|t| (t, *o)))
                .max_by_key(|(t, _)| *t);
            let Some((since, last)) = last else {
                continue;
            };
            let ago = (now - since).to_std().unwrap_or_default();
            // Under the disk floor a clean worktree whose work is all on the
            // default branch goes after a few hours: the kept branch makes it
            // again when a message reopens the session. Zero keeps every one.
            let early = ago < self.chat_keep && self.o.pressure && ago >= PRESSURE_CHAT_KEEP;
            if ago < self.chat_keep && !early {
                continue;
            }
            let (id, last_status) = (last.str("id"), last.str("status"));
            let shared = sharers
                .iter()
                .any(|o| !matches!(o.str("status").as_str(), "closed" | "archived"));
            if shared {
                self.held(
                    "worktree".into(),
                    cwd,
                    slug,
                    format!("conversation {id} is closed, but an open conversation works in it"),
                );
                continue;
            }
            // A closed sharer keeps the worktree until its work lands, and so
            // does the floor's early removal.
            let must_land = early || sharers.iter().any(|o| o.str("status") == "closed");
            let Some(proj) = self.projects.iter().find(|p| p.str("slug") == slug) else {
                continue;
            };
            let root = proj.str("path");
            let def = match proj.str("default_branch").as_str() {
                "" | "HEAD" => "main".to_string(),
                x => x.to_string(),
            };
            let status = crate::util::git_timeout(
                &cwd,
                Duration::from_secs(120),
                &["status", "--porcelain"],
            );
            let changes = status
                .stdout
                .lines()
                .filter(|l| !l.trim().is_empty())
                .count() as i32;
            if !status.ok() || changes > 0 {
                let why = if status.ok() {
                    format!(
                        "conversation {id} closed, but {changes} uncommitted {} in it; commit or discard them by hand",
                        crate::util::plural(changes, "change")
                    )
                } else {
                    format!(
                        "conversation {id} closed, but git cannot read it ({})",
                        first_line(&status.stderr)
                    )
                };
                if status.ok() {
                    self.sweep_chat_installs(&cwd, &slug, &id, ago);
                }
                self.held("worktree".into(), cwd, slug, why);
                continue;
            }
            let tip = crate::util::git_timeout(
                &root,
                Duration::from_secs(30),
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{branch}"),
                ],
            )
            .stdout
            .trim()
            .to_string();
            // A closed conversation with work not on the default branch stays
            // on the Chat page's "Waiting to land" list, which reads the row's
            // branch: it keeps its worktree until the work lands. An archived
            // one is off every list and takes no messages; its branch stays.
            if must_land && !self.chat_landed(&root, &branch, &def) {
                self.sweep_chat_installs(&cwd, &slug, &id, ago);
                self.held(
                    "worktree".into(),
                    cwd,
                    slug,
                    format!(
                        "conversation {id} {last_status}, but {branch} has commits not on {def}"
                    ),
                );
                continue;
            }
            let item = Swept {
                kind: "worktree".into(),
                path: cwd.clone(),
                project: slug.clone(),
                why: format!(
                    "conversation {id} {last_status} {} ago{}; {branch}, artifacts and attachments stay",
                    round_duration(ago),
                    if early {
                        ", landed, and the disk is under the floor"
                    } else {
                        ""
                    }
                ),
                bytes: disk_usage(cwd.clone()),
                patch: String::new(),
            };
            if self.o.dry_run {
                self.rep.removed.push(item);
                self.remove_worktree_cache(&slug, &cwd);
                continue;
            }
            crate::proc::kill_tree_under(Path::new(&cwd));
            // Without --force git checks again that nothing uncommitted is in it.
            let rm = crate::util::git_timeout(
                &root,
                Duration::from_secs(300),
                &["worktree", "remove", &cwd],
            );
            if !rm.ok() {
                self.held(
                    "worktree".into(),
                    cwd,
                    slug,
                    format!(
                        "conversation {id} closed, but git would not remove it ({})",
                        first_line(&rm.stderr)
                    ),
                );
                continue;
            }
            let _ =
                crate::util::git_timeout(&root, Duration::from_secs(30), &["worktree", "prune"]);
            for o in rows.iter().filter(|o| same_path(&o.str("cwd"), &cwd)) {
                if let Err(err) = self
                    .s
                    .chat_set_workspace(&o.str("id"), &o.str("project"), "", "")
                {
                    self.failed(
                        format!(
                            "conversation {}: worktree removed, row not cleared: {err}",
                            o.str("id")
                        ),
                        vec![],
                    );
                }
            }
            if let Ok(conn) = self.s.conn() {
                crate::util::event_at(
                    &conn,
                    &self.now,
                    &self.o.actor,
                    "worktree.swept",
                    &cwd,
                    serde_json::json!({"project": slug, "branch": branch, "tip": tip, "conversation": id, "why": item.why}),
                );
            }
            self.remove_worktree_cache(&slug, &cwd);
            self.rep.removed.push(item);
        }
    }
    /// The temp folders of hub sessions (`work/chat/<id>/tmp`, the commands'
    /// `TMPDIR`) closed or archived for over [`CHAT_TMP_KEEP`] (a day;
    /// [`PRESSURE_CHAT_TMP_KEEP`] under the disk floor). `Manager::archive`
    /// removes it at once, but a closed session kept it for good (6.2 GB in
    /// 95 closed sessions, one iOS build scratch of 3.2 GB). What still works
    /// under it ends first; the artifacts, the attachments, the row, the
    /// branch and a project-less session's `scratch` workspace stay, and a
    /// session the owner reopens makes a fresh temp folder when it starts.
    /// The temp folder of a running or idle session is held, named under
    /// `hive sweep --held`, and so is one inside its window.
    pub(crate) fn sweep_chat_temp(&mut self) {
        let chat_root = Path::new(&self.home).join("work").join("chat");
        let Ok(entries) = std::fs::read_dir(&chat_root) else {
            return;
        };
        let Ok(conn) = self.s.conn() else {
            return;
        };
        let rows = crate::util::query_rows(
            &conn,
            "SELECT id, status, updated_at, last_at FROM conversations",
            &[],
        )
        .unwrap_or_default();
        drop(conn);
        let keep = if self.o.pressure {
            PRESSURE_CHAT_TMP_KEEP
        } else {
            CHAT_TMP_KEEP
        };
        let now = crate::util::must_iso(&self.now);
        let mut dirs: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
            .map(|e| {
                (
                    e.file_name().to_string_lossy().to_string(),
                    e.path().join("tmp"),
                )
            })
            .filter(|(_, tmp)| {
                std::fs::symlink_metadata(tmp)
                    .map(|m| m.is_dir())
                    .unwrap_or(false)
            })
            .collect();
        dirs.sort();
        for (id, tmp) in dirs {
            let path = tmp.display().to_string();
            // A folder no conversation row names is not Hive's to judge: a
            // session made by a store this home no longer has, or anything else.
            let Some(row) = rows.iter().find(|r| r.str("id") == id) else {
                continue;
            };
            let status = row.str("status");
            if !matches!(status.as_str(), "closed" | "archived") {
                self.held(
                    "temp".into(),
                    path,
                    String::new(),
                    format!("session {id} is {status}: its commands work in it"),
                );
                continue;
            }
            let since = [row.str("updated_at"), row.str("last_at")]
                .iter()
                .filter_map(|t| crate::util::parse_iso(t).ok())
                .max();
            let Some(since) = since else {
                continue;
            };
            let ago = (now - since).to_std().unwrap_or_default();
            if ago < keep {
                self.held(
                    "temp".into(),
                    path,
                    String::new(),
                    format!(
                        "session {id} {status} {} ago; its temp folder goes after {}",
                        round_duration(ago),
                        round_duration(keep)
                    ),
                );
                continue;
            }
            if holds_only_helper_temp(&tmp) {
                self.held(
                    "temp".into(),
                    path,
                    String::new(),
                    format!(
                        "session {id} {status} {} ago; only 1Password's CLI helper folder is left in it, which its op daemon makes again",
                        round_duration(ago)
                    ),
                );
                continue;
            }
            self.remove(
                "temp".into(),
                path,
                String::new(),
                format!(
                    "session {id} {status} {} ago; artifacts, attachments and branch stay",
                    round_duration(ago)
                ),
            );
        }
    }
    /// True when every commit of `branch` is on `def`, by ancestry or by
    /// patch (`git cherry`: a rebased or squash-merged branch).
    fn chat_landed(&mut self, root: &str, branch: &str, def: &str) -> bool {
        let tip = crate::util::git_timeout(
            root,
            Duration::from_secs(30),
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch}"),
            ],
        )
        .stdout
        .trim()
        .to_string();
        if tip.is_empty() {
            return false;
        }
        if self.on_default(root, &tip, def) {
            return true;
        }
        let cherry =
            crate::util::git_timeout(root, Duration::from_secs(30), &["cherry", def, branch]);
        cherry.ok() && !cherry.stdout.lines().any(|l| l.starts_with('+'))
    }
    /// True under the folders whose worktrees and clones have passes of their own
    /// (landing worktrees under work/, worktrees/, fleet and measurement clones).
    pub(crate) fn runner_owned(&self, path: &str) -> bool {
        ["work", "worktrees", "fleet"].iter().any(|sub| {
            crate::util::is_inside(path, &Path::new(&self.home).join(sub).display().to_string())
        })
    }
    /// When a worktree was last touched: its folder, its `.git` file and the HEAD, index
    /// and reflog of its admin directory - a checkout, commit, add or status moves one of
    /// them; edits deep in the tree show up as uncommitted changes instead.
    pub(crate) fn worktree_age(&mut self, path: &str) -> (std::time::Duration, bool) {
        let mut newest: Option<std::time::SystemTime> = None;
        let mut consider = |p: PathBuf| {
            if let Ok(meta) = std::fs::symlink_metadata(&p)
                && let Ok(modified) = meta.modified()
            {
                newest = Some(newest.map_or(modified, |n: std::time::SystemTime| n.max(modified)));
            }
        };
        let dir = PathBuf::from(path);
        consider(dir.clone());
        let dotgit = dir.join(".git");
        consider(dotgit.clone());
        if let Ok(data) = std::fs::read_to_string(&dotgit)
            && let Some(gitdir) = data.trim().strip_prefix("gitdir: ")
        {
            let gitdir = if Path::new(gitdir).is_absolute() {
                PathBuf::from(gitdir)
            } else {
                dir.join(gitdir)
            };
            for f in ["HEAD", "ORIG_HEAD", "index", "logs/HEAD"] {
                consider(gitdir.join(f));
            }
        }
        match newest {
            Some(t) => (
                (self.clock - chrono::DateTime::<chrono::Utc>::from(t))
                    .to_std()
                    .unwrap_or_default(),
                true,
            ),
            None => (Duration::ZERO, false),
        }
    }
    /// True when every commit at `tip` is on the default branch or on its upstream.
    pub(crate) fn on_default(&mut self, root: &str, tip: &str, def: &str) -> bool {
        if tip.is_empty() {
            return false;
        }
        let ancestor = |of: &str| {
            crate::util::git_timeout(
                root,
                Duration::from_secs(30),
                &["merge-base", "--is-ancestor", tip, of],
            )
            .ok()
        };
        if ancestor(def) {
            return true;
        }
        let upstream = crate::util::git_timeout(
            root,
            Duration::from_secs(10),
            &[
                "rev-parse",
                "--symbolic-full-name",
                &format!("{def}@{{upstream}}"),
            ],
        );
        upstream.ok() && {
            let up = upstream.stdout.trim().to_string();
            !up.is_empty() && ancestor(&up)
        }
    }
    /// A worktree the project checkout lists outside the runner's own folders: an agent
    /// or the owner made it for one piece of work and left it. Once every commit in it
    /// is on the default branch it goes after `daemon.sweep_grace_minutes` untouched, and
    /// a merged branch of its own goes with it; work not on the default branch keeps it
    /// for `daemon.sweep_branch_days` untouched, then only the worktree goes - its branch
    /// stays, and a detached HEAD is saved as a patch first. Never touched: a locked
    /// worktree, one with uncommitted changes, one on a branch a job still holds, a
    /// project checkout of its own, and whatever git will not remove.
    pub(crate) fn sweep_project_worktree(
        &mut self,
        root: &str,
        slug: &str,
        def: &str,
        head: &str,
        wt: WorktreeEntry,
    ) {
        let path = wt.path.clone();
        if path.is_empty()
            || wt.bare
            || wt.prunable
            || same_path(&path, root)
            || self.runner_owned(&path)
            || !Path::new(&path).is_dir()
        {
            return;
        }
        if self.checkouts.iter().any(|p| same_path(p, &path)) {
            return;
        }
        let project = slug.to_string();
        if let Some(reason) = wt.locked {
            let reason = if reason.is_empty() {
                String::new()
            } else {
                format!(" ({reason})")
            };
            self.held(
                "worktree".into(),
                path,
                project,
                format!("locked{reason}; `git worktree unlock` it to let the sweep take it"),
            );
            return;
        }
        if !wt.branch.is_empty()
            && let Some(why) = nonempty(self.branch_hold(wt.branch.clone(), head.to_string()))
        {
            self.held(
                "worktree".into(),
                path,
                project,
                format!("branch {} {why}", wt.branch),
            );
            return;
        }
        let (age, ok) = self.worktree_age(&path);
        if !ok {
            return;
        }
        let merged = self.on_default(root, &wt.head, def);
        let ahead = if merged {
            0
        } else {
            crate::util::git_timeout(
                root,
                Duration::from_secs(30),
                &["rev-list", "--count", &format!("{def}..{}", wt.head)],
            )
            .stdout
            .trim()
            .parse::<i32>()
            .unwrap_or(0)
        };
        let commits = format!("{ahead} {}", crate::util::plural(ahead, "commit"));
        let what = if wt.branch.is_empty() {
            format!("detached HEAD has {commits}")
        } else {
            format!("branch {} has {commits}", wt.branch)
        };
        let wait = if merged { self.grace } else { self.branches };
        if age < wait {
            let why = if merged {
                format!(
                    "every commit is on {def}; removed after {} untouched",
                    round_duration(wait)
                )
            } else {
                format!(
                    "{what} not on {def}; removed after {} untouched",
                    round_duration(wait)
                )
            };
            self.held("worktree".into(), path, project, why);
            return;
        }
        let status =
            crate::util::git_timeout(&path, Duration::from_secs(120), &["status", "--porcelain"]);
        if !status.ok() {
            self.held(
                "worktree".into(),
                path,
                project,
                format!(
                    "git cannot read it ({}); remove it by hand",
                    first_line(&status.stderr)
                ),
            );
            return;
        }
        let changes = status
            .stdout
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count() as i32;
        if changes > 0 {
            self.held(
                "worktree".into(),
                path,
                project,
                format!(
                    "{changes} uncommitted {}; commit or discard them by hand",
                    crate::util::plural(changes, "change")
                ),
            );
            return;
        }
        let mut item = Swept {
            kind: "worktree".into(),
            path: path.clone(),
            project: project.clone(),
            why: String::new(),
            bytes: disk_usage(path.clone()),
            patch: String::new(),
        };
        if merged {
            item.why = format!(
                "every commit is on {def}, untouched for {}",
                round_duration(age)
            );
        } else {
            item.why = format!("untouched for {}; ", round_duration(age));
            if !wt.branch.is_empty() {
                item.why.push_str(&format!(
                    "branch {} keeps its {commits} not on {def}",
                    wt.branch
                ));
            } else if self.o.dry_run {
                item.why.push_str(&format!(
                    "its {commits} not on {def} would be saved as a patch first"
                ));
            } else {
                let base = crate::util::git_timeout(
                    root,
                    Duration::from_secs(30),
                    &["merge-base", def, &wt.head],
                )
                .stdout
                .trim()
                .to_string();
                if base.is_empty() {
                    // No merge base: the default branch's history was
                    // rewritten (squashed to a new root) after the branch
                    // forked. Nothing says which commits are its own, so
                    // no patch can be cut; it is kept, and said as held
                    // with the reason, not as an error every pass.
                    self.held(
                        "worktree".into(),
                        path,
                        project,
                        format!("{} shares no history with {def} (its history was rewritten after the branch forked), so its own commits cannot be told apart for a patch; kept", if wt.branch.is_empty() { "its detached HEAD".to_string() } else { format!("branch {}", wt.branch) }),
                    );
                    return;
                }
                item.patch = crate::land::save_branch_patch(
                    root.to_string(),
                    base,
                    wt.head.clone(),
                    self.home.clone(),
                    slug.to_string(),
                );
                if std::fs::metadata(&item.patch).map_or(0, |m| m.len()) == 0 {
                    let _ = std::fs::remove_file(&item.patch);
                    self.held(
                        "worktree".into(),
                        path,
                        project,
                        format!(
                            "{what} not on {def} that do not fit a patch; remove it by hand once they are safe"
                        ),
                    );
                    return;
                }
                item.why.push_str(&format!(
                    "its {commits} not on {def} saved at {}",
                    item.patch
                ));
            }
        }
        let drop_branch = merged && !wt.branch.is_empty() && wt.branch != def && wt.branch != head;
        if drop_branch {
            item.why
                .push_str(&format!("; branch {} goes with it", wt.branch));
        }
        if self.o.dry_run {
            self.rep.removed.push(item);
            return;
        }
        // Without --force git checks again that nothing uncommitted is in it.
        let rm = crate::util::git_timeout(
            root,
            Duration::from_secs(120),
            &["worktree", "remove", &path],
        );
        if !rm.ok() {
            self.held(
                "worktree".into(),
                path,
                project,
                format!(
                    "git would not remove it ({}); remove it by hand",
                    first_line(&rm.stderr)
                ),
            );
            return;
        }
        self.prune.insert(root.to_string(), true);
        let conn = self.s.conn().ok();
        if let Some(conn) = conn.as_ref() {
            crate::util::event_at(
                conn,
                &self.now,
                &self.o.actor,
                "worktree.swept",
                &path,
                serde_json::json!({"project": slug, "branch": wt.branch, "tip": wt.head, "merged": merged, "patch": item.patch, "why": item.why}),
            );
        }
        if drop_branch {
            let del = crate::util::git_timeout(
                root,
                Duration::from_secs(30),
                &["branch", "-D", &wt.branch],
            );
            if !del.ok() {
                self.failed(
                    format!(
                        "cannot delete {} in {root}: {}",
                        wt.branch,
                        del.stderr.trim()
                    ),
                    vec![],
                );
            } else if let Some(conn) = conn.as_ref() {
                crate::util::event_at(
                    conn,
                    &self.now,
                    &self.o.actor,
                    "land.swept",
                    &wt.branch,
                    serde_json::json!({"project": slug, "tip": wt.head, "patch": "", "merged": true, "why": format!("its worktree {path} went; every commit is on {def}")}),
                );
            }
        }
        self.rep.removed.push(item);
    }
    pub(crate) fn branch_hold(&mut self, branch: String, head: String) -> String {
        if branch == head {
            return "checked out".into();
        }
        // A conversation's branch is where its worktree comes back from when
        // the owner writes again (`attach_workspace`), whether or not the
        // sweep took the worktree: it stays while the conversation does.
        if let Some(id) = branch.strip_prefix(hive_harness::conversation::BRANCH_PREFIX)
            && self.s.chat_get(id).ok().flatten().is_some()
        {
            return format!("conversation {id} keeps it");
        }
        let Ok(conn) = self.s.conn() else {
            return String::new();
        };
        let job = crate::util::must_one(
            &conn,
            "SELECT id, status FROM jobs WHERE branch = ? AND status IN ('done', 'queued', 'leased', 'waiting') ORDER BY created_at DESC LIMIT 1",
            &[&branch],
        );
        if !job.0.is_empty() {
            return if job.str("status") == "done" {
                format!("waiting to land (job {})", job.str("id"))
            } else {
                format!("job {} {}", job.str("id"), job.str("status"))
            };
        }
        if let Some(c) = SWEEP_BRANCH_RE.captures(&branch) {
            return self.job_hold(c[2].to_string());
        }
        // Finished work a stopped check kept (unchecked.rs) waits for the
        // job's next run to check it.
        if let Some(c) = branch
            .strip_suffix(crate::unchecked::UNCHECKED_SUFFIX)
            .and_then(|b| SWEEP_BRANCH_RE.captures(b))
        {
            return self.job_hold(c[2].to_string());
        }
        String::new()
    }
    pub(crate) fn sweep_branch(
        &mut self,
        root: String,
        slug: String,
        def: String,
        head: String,
        branch: String,
        tip_unix: String,
        tip: String,
    ) {
        if let Some(why) = nonempty(self.branch_hold(branch.clone(), head)) {
            self.held("branch".into(), branch, slug, why);
            return;
        }
        let secs = tip_unix.parse::<i64>().unwrap_or(0);
        let tip_time =
            chrono::DateTime::from_timestamp(secs, 0).unwrap_or(chrono::DateTime::UNIX_EPOCH);
        let age = (self.clock - tip_time).to_std().unwrap_or_default();
        if age < self.branches {
            self.held(
                "branch".into(),
                branch,
                slug,
                format!(
                    "no job will land it; last commit {} ago, removed after {}",
                    round_duration(age),
                    round_duration(self.branches)
                ),
            );
            return;
        }
        let why = format!(
            "no job will land it; last commit {} ago",
            round_duration(age)
        );
        let mut item = Swept {
            kind: "branch".into(),
            path: branch.clone(),
            project: slug.clone(),
            why: why.clone(),
            ..Default::default()
        };
        let merged = crate::util::git_timeout(
            &root,
            Duration::from_secs(30),
            &["merge-base", "--is-ancestor", &branch, &def],
        )
        .ok();
        if merged {
            item.why.push_str(&format!("; every commit is on {def}"));
        } else if !self.o.dry_run {
            let base = crate::util::git_timeout(
                &root,
                Duration::from_secs(30),
                &["merge-base", &def, &branch],
            )
            .stdout
            .trim()
            .to_string();
            if base.is_empty() {
                // As for a worktree: a branch from before a rewrite of the
                // default branch's history is held with the reason.
                self.held(
                    "branch".into(),
                    branch,
                    slug,
                    format!("{why}, but it shares no history with {def} (its history was rewritten after the branch forked), so its own commits cannot be told apart for a patch; kept"),
                );
                return;
            }
            item.patch = crate::land::save_branch_patch(
                root.clone(),
                base,
                branch.clone(),
                self.home.clone(),
                slug.clone(),
            );
            if std::fs::metadata(&item.patch).map_or(0, |m| m.len()) == 0 {
                let _ = std::fs::remove_file(&item.patch);
                self.held("branch".into(), branch, slug, "no job will land it, but its commits do not fit a patch; `git branch -D` it by hand once they are safe".into());
                return;
            }
            item.why
                .push_str(&format!("; commits saved at {}", item.patch));
        } else {
            item.why
                .push_str("; its commits would be saved as a patch first");
        }
        if !self.o.dry_run {
            let del = crate::util::git_timeout(
                &root,
                Duration::from_secs(30),
                &["branch", "-D", &branch],
            );
            if !del.ok() {
                self.failed(
                    format!("cannot delete {branch} in {root}: {}", del.stderr.trim()),
                    vec![],
                );
                return;
            }
            if let Ok(conn) = self.s.conn() {
                crate::util::event_at(
                    &conn,
                    &self.now,
                    &self.o.actor,
                    "land.swept",
                    &branch,
                    serde_json::json!({"project": slug, "tip": tip, "patch": item.patch, "merged": merged, "why": why}),
                );
            }
        }
        self.rep.removed.push(item);
    }
    pub(crate) fn sweep_files(&mut self, dir: String, kind: String, _match: serde_json::Value) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        if self.running.is_empty()
            && let Ok(conn) = self.s.conn()
        {
            for r in
                crate::util::must_rows(&conn, "SELECT id FROM runs WHERE status = 'running'", &[])
            {
                self.running.insert(r.str("id"), true);
            }
        }
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let matches = match kind.as_str() {
                "log" => {
                    SWEEP_RUN_LOG_RE.is_match(&name)
                        || ((name.starts_with("daemon-stall-")
                            || name.starts_with("daemon-signal-"))
                            && name.ends_with(".log"))
                }
                // A range with merges is saved as a bundle beside its patch
                // (delivery/stale.rs); the two go together.
                "patch" => name.ends_with(".patch") || name.ends_with(".bundle"),
                _ => true,
            };
            if !matches {
                continue;
            }
            let path = e.path().display().to_string();
            if let Some(c) = SWEEP_RUN_LOG_RE.captures(&name)
                && self.running.get(&c[1]).copied().unwrap_or(false)
            {
                self.held(kind.clone(), path, String::new(), "run in progress".into());
                continue;
            }
            let keep = if kind == "log" {
                self.logs_keep
            } else {
                self.keep
            };
            let (age, ok) = self.age(path.clone());
            if ok && age >= keep {
                self.remove(
                    kind.clone(),
                    path,
                    String::new(),
                    format!("older than {}", round_duration(keep)),
                );
            }
        }
    }
}

fn kind_rank_value(kind: &str) -> usize {
    SWEEP_KINDS
        .iter()
        .position(|k| *k == kind)
        .unwrap_or(SWEEP_KINDS.len())
}

fn nonempty(s: String) -> Option<String> {
    if s.is_empty() { None } else { Some(s) }
}

/// Regular files under `dir`, recursively, dotfiles included (a worker's
/// `.playwright-report/` is still evidence); a missing or unreadable folder
/// counts none. Symlinks are not followed.
fn count_files_under(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => count_files_under(&e.path()),
            Ok(t) if t.is_file() => 1,
            _ => 0,
        })
        .sum()
}

pub(crate) fn cargo_target_dir_from_verify(cmd: &str) -> Option<String> {
    cargo_target_dir_with(cmd, &|name| std::env::var(name).ok())
}

/// The Cargo target a project's verify command builds into as the daemon's
/// own check and landing run it: a `${CARGO_TARGET_DIR:-default}` reads as
/// its default whatever the calling process carries. The sweep and the
/// reclaim ladder decide by it which cache is the project's own (pruned
/// under its verify lock, never dropped whole) and which is a side cache;
/// read from the caller's environment, `hive sweep --reclaim` typed in a
/// session shell - whose CARGO_TARGET_DIR names its own chat lane - took the
/// landing cache for a side cache and removed it whole, 2.5 GB, minutes
/// after the daemon's ladder had kept it (2026-12-11). The command and the
/// daemon now see the same caches from any shell.
pub(crate) fn project_cargo_target_dir(cmd: &str) -> Option<String> {
    cargo_target_dir_with(cmd, &|name| {
        (name != "CARGO_TARGET_DIR")
            .then(|| std::env::var(name).ok())
            .flatten()
    })
}

fn cargo_target_dir_with(cmd: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let needle = "CARGO_TARGET_DIR=";
    let mut rest = cmd;
    loop {
        let pos = rest.find(needle)?;
        // The assignment may open the command, follow `env`, or sit first
        // inside the quoted script of `sh -c '...'`; a longer name such as
        // `MY_CARGO_TARGET_DIR=` is somebody else's variable.
        let before = rest[..pos].chars().last();
        if before.is_none_or(|c| c.is_whitespace() || c == '\'' || c == '"') {
            let mut value = &rest[pos + needle.len()..];
            if let Some(stripped) = value.strip_prefix('"') {
                let end = stripped.find('"')?;
                return Some(expand_home(&stripped[..end]));
            }
            if let Some(stripped) = value.strip_prefix('\'') {
                let end = stripped.find('\'')?;
                return Some(stripped[..end].to_string());
            }
            // An unquoted value ends at whitespace or at the shell's own
            // `;`, `&&`, `||` and `|` - `CARGO_TARGET_DIR=/t; cargo test`
            // names `/t`, not `/t;`.
            let end = value
                .find(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|'))
                .unwrap_or(value.len());
            value = &value[..end];
            if let Some(expanded) = expand_default_parameter(value, lookup) {
                return nonempty(expand_home(&expanded));
            }
            if !value.is_empty() {
                return Some(expand_home(value));
            }
        }
        rest = &rest[pos + needle.len()..];
    }
}

fn canonical_or_self(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn path_is_under(path: &Path, base: &Path) -> bool {
    let base = canonical_or_self(base);
    let real = canonical_or_self(path);
    if real == base || real.starts_with(&base) {
        return true;
    }
    // A symlink placed under `base` - a target directory moved to another
    // disk and linked back into the checkout - is still the project's own:
    // judge it by where the link sits, not only by where it points.
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => {
            let placed = canonical_or_self(parent).join(name);
            placed == base || placed.starts_with(&base)
        }
        _ => false,
    }
}

/// A verify command often writes the target as `${CARGO_TARGET_DIR:-/default}`
/// so a caller may override it: the sweep reads the same value the shell
/// would, the variable when it is set and non-empty (`:-`) or set at all
/// (`-`), the default otherwise. Any other `${...}` shape stays unresolved
/// and is reported as-is, which the absolute-path gate then refuses.
fn expand_default_parameter(
    value: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let inner = value.strip_prefix("${")?.strip_suffix('}')?;
    let (name, default, empty_counts_as_unset) = match inner.split_once(":-") {
        Some((n, d)) => (n, d, true),
        None => {
            let (n, d) = inner.split_once('-')?;
            (n, d, false)
        }
    };
    if name.is_empty() || !name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric()) {
        return None;
    }
    match lookup(name) {
        Some(v) if !(empty_counts_as_unset && v.is_empty()) => Some(v),
        _ => Some(default.to_string()),
    }
}

/// `$HOME` or `${HOME}` opening a target dir, read as the check's shell
/// reads it. One registered check serves the hub and the Linux hands, and a
/// hand's home is not the hub's: the brain's check once named its shared
/// target as an absolute Mac path, which the first rented hand (hands-cr-064,
/// 2026-11-05) could not create, so its check could never have run there.
/// Written from `$HOME`, the same line builds under each machine's own home,
/// and the sweep and the freshen gate, which run here, read the hub's.
/// Nothing else is expanded; a name that merely starts with HOME is not it.
fn expand_home(value: &str) -> String {
    let home = match std::env::var("HOME") {
        Ok(h) if !h.is_empty() => h,
        _ => return value.to_string(),
    };
    for prefix in ["${HOME}", "$HOME"] {
        if let Some(rest) = value.strip_prefix(prefix)
            && (rest.is_empty() || rest.starts_with('/'))
        {
            return format!("{home}{rest}");
        }
    }
    value.to_string()
}

pub(crate) fn cargo_target_allowed(target: &Path, project: &Path, home: &Path) -> bool {
    target.is_absolute() && (path_is_under(target, project) || path_is_under(target, home))
}

struct VerifyLockGuard {
    path: PathBuf,
}

impl Drop for VerifyLockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn acquire_project_verify_lock(
    s: &hive_store::Store,
    slug: &str,
) -> Result<VerifyLockGuard, String> {
    let name = crate::verify_lock::lock_name(s, slug)
        .unwrap_or_else(|| format!("verify-{}.lock", verify_lock_safe_slug(slug)));
    let dir = Path::new(&s.home).join("locks");
    std::fs::create_dir_all(&dir).map_err(|e| format!("busy: cannot create lock dir: {e}"))?;
    let path = dir.join(name);
    let pid = std::process::id().to_string();
    loop {
        match symlink_lock(&pid, &path) {
            Ok(()) => return Ok(VerifyLockGuard { path }),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                let holder = std::fs::read_link(&path)
                    .ok()
                    .and_then(|p| p.to_string_lossy().parse::<i32>().ok())
                    .unwrap_or(0);
                if holder > 0 && !process_alive(holder) {
                    let _ = std::fs::remove_file(&path);
                    continue;
                }
                return Err("busy: verify lock held".into());
            }
            Err(err) => return Err(format!("busy: cannot take verify lock: {err}")),
        }
    }
}

/// The project's verify lock, waiting up to `wait` for a live holder the
/// way a verification waits its turn (a zero wait tries once). Under the
/// disk floor the sweep waits, so a day of back-to-back verifications
/// cannot keep it out of the caches they fill.
fn acquire_project_verify_lock_waiting(
    s: &hive_store::Store,
    slug: &str,
    wait: Duration,
) -> Result<VerifyLockGuard, String> {
    let start = std::time::Instant::now();
    loop {
        match acquire_project_verify_lock(s, slug) {
            Ok(lock) => return Ok(lock),
            Err(reason) if reason == "busy: verify lock held" && start.elapsed() < wait => {
                std::thread::sleep(VERIFY_LOCK_POLL.min(wait.saturating_sub(start.elapsed())));
            }
            Err(reason) if reason == "busy: verify lock held" && !wait.is_zero() => {
                return Err(format!(
                    "busy: verify lock held after waiting {}",
                    round_duration(wait)
                ));
            }
            Err(reason) => return Err(reason),
        }
    }
}

/// How often a waiting sweep looks at the verify lock again.
const VERIFY_LOCK_POLL: Duration = Duration::from_secs(2);

/// How long a sweep under the disk floor waits for a project's verify lock
/// before it leaves that cache for the next ladder.
pub(crate) const PRESSURE_VERIFY_LOCK_WAIT: Duration = Duration::from_secs(10 * 60);

/// Where `scripts/verify-check.sh` keeps a check's work while it runs
/// (`/tmp/hive-vc.XXXXXX`): its `binaries` list names the test executables
/// it built and is about to run, and `pid` the script itself.
fn check_work_roots() -> Vec<PathBuf> {
    #[cfg(test)]
    if let Some(roots) = CHECK_WORK_ROOTS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return roots;
    }
    let mut roots = vec![PathBuf::from("/tmp")];
    let tmp = std::env::temp_dir();
    if !roots.contains(&tmp) {
        roots.push(tmp);
    }
    roots
}

#[cfg(test)]
static CHECK_WORK_ROOTS: std::sync::RwLock<Option<Vec<PathBuf>>> = std::sync::RwLock::new(None);

/// Points `check_work_roots` at `roots` until the guard drops; tests that
/// take it hold `serial()` first, since the swap is process-wide.
#[cfg(test)]
#[must_use = "the swap holds only while its guard lives"]
pub(crate) fn swap_check_work_roots(roots: Vec<PathBuf>) -> CheckWorkRootsSwap {
    let was = CHECK_WORK_ROOTS
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .replace(roots);
    CheckWorkRootsSwap { was }
}

#[cfg(test)]
pub(crate) struct CheckWorkRootsSwap {
    was: Option<Vec<PathBuf>>,
}

#[cfg(test)]
impl Drop for CheckWorkRootsSwap {
    fn drop(&mut self) {
        *CHECK_WORK_ROOTS.write().unwrap_or_else(|e| e.into_inner()) = self.was.take();
    }
}

/// A check's work dir still belongs to a running check: its script's pid is
/// alive, or - a script from before the pid file - something wrote to it
/// within the hour.
fn check_work_live(dir: &Path) -> bool {
    match std::fs::read_to_string(dir.join("pid")) {
        Ok(text) => text
            .trim()
            .parse::<i32>()
            .is_ok_and(|pid| pid > 0 && process_alive(pid)),
        Err(_) => {
            dir_tree_recently_modified(dir, std::time::SystemTime::now(), Duration::from_secs(3600))
        }
    }
}

/// The executables a Cargo profile must keep this minute, whatever their
/// age: the test binaries a running check built and has yet to run (an
/// up-to-date test binary can be older than any idle time, and deleting it
/// between a check's build and its tests makes the check report "the test
/// binary changed during the run"), and every program running out of a
/// `deps/` folder. Canonical paths, so a target reached through a link
/// (`~/.pulse` -> `~/.hive`) matches.
#[derive(Debug, Default, Clone)]
pub(crate) struct ExecutablesInUse {
    paths: Vec<PathBuf>,
}

impl ExecutablesInUse {
    pub(crate) fn scan() -> ExecutablesInUse {
        let mut paths = Vec::new();
        for root in check_work_roots() {
            let Ok(entries) = std::fs::read_dir(&root) else {
                continue;
            };
            for e in entries.flatten() {
                if !e.file_name().to_string_lossy().starts_with("hive-vc.") {
                    continue;
                }
                let dir = e.path();
                if !check_work_live(&dir) {
                    continue;
                }
                let listed = std::fs::read_to_string(dir.join("binaries")).unwrap_or_default();
                // A check still building has no list yet; its `.cargo-lock`
                // keeps the sweep out of the profile it builds.
                for line in listed.lines() {
                    if let Some((_, bin)) = line.split_once('\t') {
                        paths.push(PathBuf::from(bin));
                    }
                }
            }
        }
        paths.extend(running_deps_executables());
        let paths = paths
            .into_iter()
            .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
            .collect();
        ExecutablesInUse { paths }
    }

    /// The first executable of `profile` in use, if any.
    fn in_profile(&self, profile: &Path) -> Option<&Path> {
        let canon = std::fs::canonicalize(profile).unwrap_or_else(|_| profile.to_path_buf());
        self.paths
            .iter()
            .find(|p| p.starts_with(&canon) || p.starts_with(profile))
            .map(PathBuf::as_path)
    }

    /// Whether `path` is one of the executables in use.
    fn is(&self, path: &Path) -> bool {
        if self.paths.is_empty() {
            return false;
        }
        let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        self.paths.iter().any(|p| *p == canon || p == path)
    }
}

/// The programs running out of a Cargo `deps/` folder (test binaries a
/// `cargo test` or a reviewer's own check runs), from `ps`.
fn running_deps_executables() -> Vec<PathBuf> {
    #[cfg(test)]
    if CHECK_WORK_ROOTS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .is_some()
    {
        return Vec::new();
    }
    let Ok(out) = std::process::Command::new("ps")
        .args(["-axww", "-o", "args="])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|w| w.starts_with('/') && w.contains("/deps/"))
        .map(PathBuf::from)
        .collect()
}

#[cfg(unix)]
fn symlink_lock(pid: &str, path: &Path) -> std::io::Result<()> {
    unix_fs::symlink(pid, path)
}

/// Off unix the lock is a file, made only when none is there, so a lock
/// that is held is never written over. Its holder is not read back the way
/// a link's target is, so a lock that a crash left behind stays until it is
/// removed by hand.
#[cfg(not(unix))]
fn symlink_lock(pid: &str, path: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(pid.as_bytes())
}

fn verify_lock_safe_slug(slug: &str) -> String {
    let safe: String = slug
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if safe.is_empty() {
        "project".to_string()
    } else {
        safe
    }
}

/// Every Cargo profile directory (one that holds `deps/`) of a target: its
/// own (`<target>/debug`, `<target>/release`) and those of the sub-targets
/// up to two levels down, where scripts build with `CARGO_TARGET_DIR` set to
/// `<target>/<name>` (`verify-check`, `not-unix`, `crate-panic-sites`, and
/// whatever a later script adds) - `scripts/verify-check.sh` builds there,
/// so that is where nearly all of a shared target's bytes are, and its
/// off-unix step builds one level further, into `verify-check/not-unix`
/// (330 MB a target on 2026-12-07, which no pass reached).
fn cargo_profile_dirs(target: &Path) -> Vec<PathBuf> {
    fn profiles_of(dir: &Path, levels: usize, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            // A link may point anywhere; only real folders are walked.
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let path = entry.path();
            if path.join("deps").is_dir() {
                out.push(path);
            } else if levels > 0 {
                profiles_of(&path, levels - 1, out);
            }
        }
    }
    let mut out = Vec::new();
    profiles_of(target, 2, &mut out);
    out.sort();
    out
}

/// The Cargo targets under `HIVE_HOME/cache/cargo-target-<kind>/<project>`,
/// each with its project folder's name: the project folder itself when it is
/// empty or holds a profile (`debug/deps`), else every folder in it - a
/// scheduled check builds into `<project>/<schedule>`, and one schedule that
/// ended must not stay because another still runs. The lanes
/// (`cache/cargo-target`, no suffix) are `sweep_build_cache`'s.
fn side_cache_targets(home: &Path) -> Vec<(String, PathBuf)> {
    // A link may point anywhere; only real folders are listed.
    fn folders(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .collect()
    }
    let name = |p: &Path| {
        p.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    };
    let mut out = Vec::new();
    for cache in folders(&home.join("cache")) {
        if !name(&cache).starts_with("cargo-target-") {
            continue;
        }
        for project in folders(&cache) {
            let slug = name(&project);
            let inner = folders(&project);
            if inner.is_empty() || inner.iter().any(|d| d.join("deps").is_dir()) {
                out.push((slug, project));
            } else {
                out.extend(inner.into_iter().map(|d| (slug.clone(), d)));
            }
        }
    }
    out.sort();
    out
}

/// Whether a folder beside the build-cache lanes belongs to hub sessions.
fn is_session_cache(lane: &Path) -> bool {
    lane.file_name().is_some_and(|n| {
        let n = n.to_string_lossy();
        n == hive_harness::buildenv::OLD_CHAT_LANE
            || n.starts_with(hive_harness::buildenv::CHAT_LANE_PREFIX)
    })
}

/// When the Cargo target at `target` was last built into: the newest of each
/// profile's `deps/` folder and the files in it, where every compiled unit
/// lands. A prune of this sweep's removes files there and so counts as well,
/// which only keeps a cache longer: the files alone would not do, since a
/// cache in daily use whose workspace units are pruned between two uses
/// holds nothing newer than the dependencies of its first build. A target
/// with no profile is as old as its folder. A build that found everything
/// fresh wrote nothing and does not count; the builds these caches serve
/// run in a clone of their own and so compile the workspace every time.
fn cargo_target_last_built(target: &Path) -> Option<std::time::SystemTime> {
    let modified = |p: &Path| std::fs::symlink_metadata(p).and_then(|m| m.modified()).ok();
    let mut newest: Option<std::time::SystemTime> = None;
    let mut see = |t: Option<std::time::SystemTime>| {
        if let Some(t) = t
            && newest.is_none_or(|seen| t > seen)
        {
            newest = Some(t);
        }
    };
    for profile in cargo_profile_dirs(target) {
        let deps = profile.join("deps");
        see(modified(&deps));
        for e in std::fs::read_dir(&deps).into_iter().flatten().flatten() {
            see(modified(&e.path()));
        }
    }
    newest.or_else(|| modified(target))
}

/// What uses the cache at `target` this minute, if anything, so that the
/// pass does not remove it whole. Read at the moment of the decision, not
/// once a pass: a running check listed a test binary of it or one runs out
/// of it, a process works in it (removing the folder kills what works under
/// it), a build holds one of its profiles, or a measurement root on disk
/// builds into it. The roots are read last, to be the freshest thing known
/// when the folder goes: a measurement makes its root, clones the project
/// into it, and only then links its homes to the cache, so a root with no
/// home yet holds every cache, and so does a listing that fails. A root
/// whose measurement died holds until `sweep_measure_roots` takes it.
fn side_cache_in_use(s: &hive_store::Store, target: &Path) -> Option<String> {
    let canon = canonical_or_self(target);
    if ExecutablesInUse::scan().in_profile(target).is_some() {
        return Some("a check or a test runs a binary of it".into());
    }
    if let Some(p) = crate::proc::processes_under(target).first() {
        return Some(format!("{} (pid {}) works in it", p.name, p.pid));
    }
    // Only a lock file that is there is tried: taking one makes it.
    let held = |profile: &PathBuf| {
        profile.join(".cargo-lock").is_file() && acquire_cargo_profile_lock(profile).is_err()
    };
    if cargo_profile_dirs(target).iter().any(held) {
        return Some("a build holds it".into());
    }
    let Ok(roots) = hive_evolve::clones::measurement_cargo_targets(s) else {
        return Some("the measurement roots could not be read".into());
    };
    for (id, targets) in roots {
        let Some(targets) = targets else {
            return Some(format!("measurement {id} has not named its target yet"));
        };
        if targets
            .iter()
            .map(|m| canonical_or_self(m))
            .any(|m| canon.starts_with(&m) || m.starts_with(&canon))
        {
            return Some("a measurement builds into it".into());
        }
    }
    None
}

struct CargoLockGuard(File);

fn acquire_cargo_profile_lock(profile: &Path) -> Result<CargoLockGuard, String> {
    let lock = profile.join(".cargo-lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock)
        .map_err(|e| format!("busy: cannot open cargo lock: {e}"))?;
    file.try_lock_exclusive()
        .map_err(|_| "busy: cargo lock held".to_string())?;
    Ok(CargoLockGuard(file))
}

impl Drop for CargoLockGuard {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct CargoPruneStats {
    units: i64,
    incremental: i64,
    objects: i64,
    bytes: i64,
}

#[cfg(test)]
fn prune_cargo_profile(
    profile: &Path,
    incremental_age: Duration,
    now: std::time::SystemTime,
    dry_run: bool,
) -> std::io::Result<CargoPruneStats> {
    prune_cargo_profile_with(profile, &CargoPrune::new(incremental_age, now, dry_run))
}

fn prune_cargo_profile_with(profile: &Path, p: &CargoPrune) -> std::io::Result<CargoPruneStats> {
    let (incremental_age, now, dry_run) = (p.idle, p.now, p.dry_run);
    let mut stats = CargoPruneStats::default();
    for unit in dead_cargo_units_with(profile, p)? {
        let bytes: i64 = unit
            .paths
            .iter()
            .map(|p| disk_usage(p.display().to_string()))
            .sum();
        if !dry_run {
            for path in &unit.paths {
                remove_path(path)?;
            }
        }
        stats.units += 1;
        stats.bytes += bytes;
    }
    let incremental = profile.join("incremental");
    if let Ok(entries) = std::fs::read_dir(incremental) {
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let path = entry.path();
            if dir_tree_recently_modified(&path, now, incremental_age) {
                continue;
            }
            let bytes = disk_usage(path.display().to_string());
            if !dry_run {
                remove_path(&path)?;
            }
            stats.incremental += 1;
            stats.bytes += bytes;
        }
    }
    for path in stale_debug_objects(profile)? {
        // A loose object whose owner image is gone may just be in flight:
        // a lib-test compile writes its cgu objects before the test binary
        // that names them is linked. Skip anything touched too recently so
        // the sweep never unlinks an object an active rustc still needs
        // (a mid-link unlink surfaces as SIGBUS + "No such file or directory").
        if path_recently_modified(&path, now, incremental_age) {
            continue;
        }
        let bytes = disk_usage(path.display().to_string());
        if !dry_run {
            remove_path(&path)?;
        }
        stats.objects += 1;
        stats.bytes += bytes;
    }
    Ok(stats)
}

/// The per-codegen-unit objects rustc leaves in `deps/` next to what it
/// linked (`<crate>-<hash>.<cgu>.<hash>.rcgu.o`) when it keeps debuginfo
/// unpacked, as it does by default on macOS. Every incremental session
/// writes its units afresh and nothing removes the superseded ones, so a
/// checkout that is built often carries gigabytes of them. Only an
/// executable or dylib ever reads them, through the object list in its own
/// debug map; an rlib archives its units, so its loose copies are never
/// read. Returns the objects whose owner is gone, is an archive, or lists
/// other units; an owner we cannot read keeps all of its objects.
fn stale_debug_objects(profile: &Path) -> std::io::Result<Vec<PathBuf>> {
    let deps = profile.join("deps");
    let entries = match std::fs::read_dir(&deps) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut by_owner: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(stem) = name.strip_suffix(".rcgu.o") else {
            continue;
        };
        let Some((owner, _)) = stem.split_once('.') else {
            continue;
        };
        if owner.is_empty() || !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        by_owner
            .entry(owner.to_string())
            .or_default()
            .push(entry.path());
    }
    let mut out = Vec::new();
    for (owner, objects) in by_owner {
        let images = [
            deps.join(&owner),
            deps.join(format!("lib{owner}.dylib")),
            deps.join(format!("lib{owner}.so")),
        ];
        let mut referenced = BTreeSet::new();
        let mut unreadable = false;
        for image in images.iter().filter(|p| p.is_file()) {
            match macho_debug_map(image)? {
                Some(names) => referenced.extend(names),
                None => unreadable = true,
            }
        }
        if unreadable {
            continue;
        }
        out.extend(objects.into_iter().filter(|p| {
            !p.file_name()
                .is_some_and(|n| referenced.contains(n.to_string_lossy().as_ref()))
        }));
    }
    out.sort();
    Ok(out)
}

/// The basenames of the object files a Mach-O image's debug map (its
/// `N_OSO` stabs) points at. `None` for anything that is not a thin 64-bit
/// Mach-O image, so a caller keeps what it cannot read.
fn macho_debug_map(path: &Path) -> std::io::Result<Option<BTreeSet<String>>> {
    use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
    const MH_MAGIC_64: u32 = 0xfeed_facf;
    const LC_SYMTAB: u32 = 0x2;
    const N_OSO: u8 = 0x66;
    const NLIST_64: usize = 16;
    fn le(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
    }
    let mut f = BufReader::new(std::fs::File::open(path)?);
    let mut header = [0u8; 32];
    if f.read_exact(&mut header).is_err() || le(&header, 0) != MH_MAGIC_64 {
        return Ok(None);
    }
    let ncmds = le(&header, 16) as usize;
    let mut cmds = vec![0u8; le(&header, 20) as usize];
    if f.read_exact(&mut cmds).is_err() {
        return Ok(None);
    }
    let mut symtab = None;
    let mut at = 0usize;
    for _ in 0..ncmds {
        if at + 8 > cmds.len() {
            return Ok(None);
        }
        let size = le(&cmds, at + 4) as usize;
        if size < 8 || at + size > cmds.len() {
            return Ok(None);
        }
        if le(&cmds, at) == LC_SYMTAB && size >= 24 {
            symtab = Some((
                le(&cmds, at + 8),
                le(&cmds, at + 12),
                le(&cmds, at + 16),
                le(&cmds, at + 20),
            ));
        }
        at += size;
    }
    let mut out = BTreeSet::new();
    let Some((symoff, nsyms, stroff, strsize)) = symtab else {
        return Ok(Some(out));
    };
    f.seek(SeekFrom::Start(u64::from(symoff)))?;
    let mut offsets = Vec::new();
    let mut sym = [0u8; NLIST_64];
    for _ in 0..nsyms {
        if f.read_exact(&mut sym).is_err() {
            return Ok(None);
        }
        if sym[4] == N_OSO && le(&sym, 0) < strsize {
            offsets.push(le(&sym, 0));
        }
    }
    offsets.sort_unstable();
    offsets.dedup();
    let mut name = Vec::new();
    for strx in offsets {
        f.seek(SeekFrom::Start(u64::from(stroff) + u64::from(strx)))?;
        name.clear();
        let cap = (strsize - strx) as u64;
        if f.by_ref().take(cap).read_until(0, &mut name).is_err() {
            return Ok(None);
        }
        if name.last() == Some(&0) {
            name.pop();
        }
        let text = String::from_utf8_lossy(&name);
        if let Some(base) = text.rsplit('/').next()
            && !base.is_empty()
        {
            out.insert(base.to_string());
        }
    }
    Ok(Some(out))
}

struct DeadCargoUnit {
    paths: Vec<PathBuf>,
}

/// What one pass knows when it prunes a Cargo profile.
#[derive(Debug, Clone)]
struct CargoPrune {
    /// A workspace unit nothing wrote to for this long is dead; a stale
    /// incremental dir or debug object goes after it too.
    idle: Duration,
    now: std::time::SystemTime,
    dry_run: bool,
    /// The trees a workspace crate may live in: every project checkout and
    /// every clone or worktree of the runner's. A workspace unit whose
    /// sources are in none of them belongs to a crate that left the
    /// workspace (a rename, a removed crate) and is dead at once. Empty
    /// turns that rule off.
    trees: Vec<PathBuf>,
    /// Executables a running check or test still needs.
    in_use: ExecutablesInUse,
}

impl CargoPrune {
    fn new(idle: Duration, now: std::time::SystemTime, dry_run: bool) -> CargoPrune {
        CargoPrune {
            idle,
            now,
            dry_run,
            trees: Vec::new(),
            in_use: ExecutablesInUse::default(),
        }
    }
}

/// The folders under `home` a workspace may be checked out in: `work/`
/// (job clones, landing and base worktrees, chat worktrees one level
/// deeper), `worktrees/` and `fleet/`, walked down to the first folder that
/// holds a `Cargo.toml`, at most four levels.
fn runner_trees(home: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        if dir.join("Cargo.toml").is_file() {
            out.push(dir.to_path_buf());
            return;
        }
        if depth == 0 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let name = e.file_name();
            if matches!(
                name.to_string_lossy().as_ref(),
                ".git" | "target" | "node_modules" | "artifacts" | "attachments"
            ) || !e.file_type().is_ok_and(|t| t.is_dir())
            {
                continue;
            }
            walk(&e.path(), depth - 1, out);
        }
    }
    let mut out = Vec::new();
    for sub in ["work", "worktrees", "fleet"] {
        walk(&home.join(sub), 4, &mut out);
    }
    out
}

/// A unit is dead when its dep-info points into a clone that is gone, or
/// when it belongs to a workspace crate and nothing has written to it for
/// `idle`. The second rule is what catches a job's build: Cargo names a
/// workspace crate's sources relative to the workspace root and hashes its
/// metadata from that relative path too, so a unit a job compiled in its
/// clone has the same name as one the developer compiled in the checkout
/// and looks exactly like it; the only thing that tells a job's units apart
/// is that they stop changing once the job ends, and without this rule a
/// shared target would keep every workspace unit for good. Registry and
/// git dependencies are never touched by the idle rule: their sources are
/// absolute and their units are the part of the cache worth keeping.
#[cfg(test)]
fn dead_cargo_units(
    profile: &Path,
    now: std::time::SystemTime,
    idle: Duration,
) -> std::io::Result<Vec<DeadCargoUnit>> {
    dead_cargo_units_with(profile, &CargoPrune::new(idle, now, false))
}

/// `dead_cargo_units` with the pass's knowledge: a workspace unit whose
/// sources are in none of `p.trees` is dead whatever its age, and while an
/// executable of the profile is in use (a check between its build and its
/// tests, a `cargo test` running its binaries one after the other) the idle
/// rule is off for the profile and the units in use stay.
fn dead_cargo_units_with(profile: &Path, p: &CargoPrune) -> std::io::Result<Vec<DeadCargoUnit>> {
    let (now, idle) = (p.now, p.idle);
    let profile_in_use = p.in_use.in_profile(profile).is_some();
    let mut tree_has: BTreeMap<String, bool> = BTreeMap::new();
    let deps = profile.join("deps");
    let mut out = Vec::new();
    let names: BTreeSet<String> = match std::fs::read_dir(&deps) {
        Ok(entries) => entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(err) => return Err(err),
    };
    for name in &names {
        let Some(stem) = name.strip_suffix(".d") else {
            continue;
        };
        let Some((_, hash)) = stem.rsplit_once('-') else {
            continue;
        };
        if hash.is_empty() {
            continue;
        }
        let text = std::fs::read_to_string(deps.join(name)).unwrap_or_default();
        let mut paths = deps_unit_paths(&deps, &names, stem);
        paths.extend(hash_dir_paths(&profile.join(".fingerprint"), hash)?);
        paths.extend(hash_dir_paths(&profile.join("build"), hash)?);
        if paths.is_empty() {
            continue;
        }
        let dead = dep_info_points_at_dead_clone(&text)
            || (dep_info_is_workspace_unit(&text)
                && ((!profile_in_use
                    && !paths
                        .iter()
                        .any(|p| dir_tree_recently_modified(p, now, idle)))
                    || workspace_unit_left_every_tree(&text, &p.trees, &mut tree_has)));
        if dead && paths.iter().any(|path| p.in_use.is(path)) {
            continue;
        }
        if dead {
            out.push(DeadCargoUnit { paths });
        }
    }
    Ok(out)
}

/// Whether a workspace unit's crate is in none of `trees`: no tree holds
/// the folder of its first source (`crates/<name>/src/lib.rs`). `tree_has`
/// caches the answer per folder across one profile. An empty `trees` (a
/// caller that does not know them) never says so.
fn workspace_unit_left_every_tree(
    text: &str,
    trees: &[PathBuf],
    tree_has: &mut BTreeMap<String, bool>,
) -> bool {
    if trees.is_empty() {
        return false;
    }
    let line = text.lines().next().unwrap_or_default();
    let Some((_, deps)) = line.split_once(':') else {
        return false;
    };
    let Some(first) = split_dep_info_paths(deps).into_iter().next() else {
        return false;
    };
    let Some(folder) = Path::new(&first).parent().map(|p| p.display().to_string()) else {
        return false;
    };
    if folder.is_empty() {
        // A source at the workspace root says nothing about which crate.
        return false;
    }
    let present = *tree_has
        .entry(folder.clone())
        .or_insert_with(|| trees.iter().any(|t| t.join(&folder).is_dir()));
    !present
}

/// Everything in `deps/` that belongs to the unit `stem`: the unit itself
/// (an executable has no extension), `stem.<anything>` (dep-info, debug
/// objects) and `libstem.<anything>` (the rlib, rmeta or dylib Cargo names
/// with a `lib` prefix).
fn deps_unit_paths(deps: &Path, names: &BTreeSet<String>, stem: &str) -> Vec<PathBuf> {
    let dotted = format!("{stem}.");
    let lib = format!("lib{stem}.");
    let own = names
        .range(stem.to_string()..)
        .take_while(|name| name.starts_with(stem))
        .filter(|name| *name == stem || name.starts_with(&dotted));
    let libs = names
        .range(lib.clone()..)
        .take_while(|name| name.starts_with(&lib));
    own.chain(libs).map(|name| deps.join(name)).collect()
}

/// Whether a dep-info file describes a workspace crate: Cargo hands rustc
/// the sources of a workspace member relative to the workspace root and
/// those of every other dependency as absolute paths.
fn dep_info_is_workspace_unit(text: &str) -> bool {
    let line = text.lines().next().unwrap_or_default();
    let Some((_, deps)) = line.split_once(':') else {
        return false;
    };
    let paths = split_dep_info_paths(deps);
    !paths.is_empty() && paths.iter().all(|p| !Path::new(p).is_absolute())
}

fn hash_dir_paths(parent: &Path, hash: &str) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(err) => return Err(err),
    };
    let suffix = format!("-{hash}");
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir())
            && entry.file_name().to_string_lossy().ends_with(&suffix)
        {
            out.push(entry.path());
        }
    }
    Ok(out)
}

/// Whether a dep-info file names a source, or the manifest directory rustc
/// recorded for an `env!("CARGO_MANIFEST_DIR")`, inside a directory that no
/// longer exists: the clone the unit was built in has been swept.
fn dep_info_points_at_dead_clone(text: &str) -> bool {
    let line = text.lines().next().unwrap_or_default();
    let Some((_, deps)) = line.split_once(':') else {
        return false;
    };
    let paths = split_dep_info_paths(deps);
    let manifest_dirs = text
        .lines()
        .filter_map(|l| l.strip_prefix("# env-dep:CARGO_MANIFEST_DIR="))
        .map(|dir| PathBuf::from(dir).join("Cargo.toml"));
    paths
        .iter()
        .filter(|p| Path::new(p).is_absolute())
        .map(PathBuf::from)
        .chain(manifest_dirs)
        .any(|p| absolute_source_parent_missing(&p))
}

fn split_dep_info_paths(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = input.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                cur.push(next);
            }
        } else if c.is_whitespace() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn absolute_source_parent_missing(path: &Path) -> bool {
    path.is_absolute() && path.parent().is_some_and(|parent| !parent.exists())
}

fn dir_tree_recently_modified(path: &Path, now: std::time::SystemTime, age: Duration) -> bool {
    fn walk(path: &Path, newest: &mut Option<std::time::SystemTime>) {
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return;
        };
        if let Ok(modified) = meta.modified()
            && newest.is_none_or(|seen| modified > seen)
        {
            *newest = Some(modified);
        }
        if meta.is_dir()
            && let Ok(entries) = std::fs::read_dir(path)
        {
            for entry in entries.flatten() {
                walk(&entry.path(), newest);
            }
        }
    }
    let mut newest = None;
    walk(path, &mut newest);
    newest
        .and_then(|modified| now.duration_since(modified).ok())
        .is_none_or(|elapsed| elapsed < age)
}

fn path_recently_modified(path: &Path, now: std::time::SystemTime, age: Duration) -> bool {
    std::fs::symlink_metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| now.duration_since(modified).ok())
        .is_none_or(|elapsed| elapsed < age)
}

fn remove_path(path: &Path) -> std::io::Result<()> {
    std::fs::remove_dir_all(path).or_else(|dir_err| {
        std::fs::remove_file(path).or_else(|file_err| {
            if file_err.kind() == std::io::ErrorKind::NotFound {
                Ok(())
            } else {
                Err(dir_err)
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{TEST_NOW, count, new_bare_repo, run};
    use crate::test_helpers_sweep::*;
    use filetime::FileTime;
    use rusqlite::params;
    use std::path::Path;
    use std::time::Duration;

    #[test]
    fn sweep_names_hold_job_ids_with_a_longer_suffix() {
        // Today's ids carry 6 hex characters (util::new_id); a longer suffix
        // must still be recognised, or the sweep would treat live clones,
        // branches and logs as strangers.
        let first = |re: &regex::Regex, name: &str| re.captures(name).map(|c| c[1].to_string());
        for suffix in ["a1b2c3", "a1b2c3d4", "a1b2c3d4e5f60718"] {
            let job = format!("job-20261218T030448Z-{suffix}");
            assert_eq!(first(&SWEEP_JOB_ENTRY_RE, &job), Some(job.clone()));
            let temp = format!("{job}.tmp");
            assert_eq!(first(&SWEEP_JOB_ENTRY_RE, &temp), Some(job.clone()));
            let branch = format!("hive/ember/{job}");
            let c = SWEEP_BRANCH_RE.captures(&branch).expect("job branch");
            assert_eq!((&c[1], &c[2]), ("ember", job.as_str()));
            let run = format!("run-20261218T030448Z-{suffix}");
            let log = format!("{run}.log");
            assert_eq!(first(&SWEEP_RUN_LOG_RE, &log), Some(run));
        }
        for short in ["job-20261218T030448Z-a1b2c", "job-20261218T030448Z-A1B2C3"] {
            assert!(!SWEEP_JOB_ENTRY_RE.is_match(short), "{short}");
            assert!(
                !SWEEP_BRANCH_RE.is_match(&format!("hive/ember/{short}")),
                "{short}"
            );
        }
        assert!(!SWEEP_RUN_LOG_RE.is_match("run-20261218T030448Z-a1b2c.log"));
    }

    #[test]
    fn manual_sweep_rejects_a_second_writer_in_the_same_home() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = sweep_store();
        let pass = prepare_manual_sweep(&s, false).unwrap();
        let Err(err) = prepare_manual_sweep(&s, false) else {
            panic!("a second manual sweep took the same lock");
        };
        assert!(err.to_string().contains("already running"), "{err}");
        drop(pass);
        prepare_manual_sweep(&s, false).unwrap();
    }

    #[test]
    fn sweep_stale_clones_frees_leftovers_and_holds_inflight() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        new_bare_repo(&s);
        let work = Path::new(&s.home).join("work");
        let finished = sweep_job(&s, "done", "");
        sweep_run(&s, &finished, "done");
        let lost = sweep_job(&s, "failed", "");
        sweep_run(&s, &lost, "lost");
        // The verifying job's own clone: its run is in flight and it is
        // passed as the current job, so it must stay.
        let current = sweep_job(&s, "leased", "");
        sweep_run(&s, &current, "running");
        let waiting = sweep_job(&s, "waiting", "");
        sweep_run(&s, &waiting, "waiting");
        for job in [&finished, &lost, &current, &waiting] {
            mkdir_file(work.join(job).join("src/main.rs"), "fn main() {}\n");
            mkdir_file(work.join(format!("{job}.key")), "key");
        }
        mkdir_file(work.join("mine.txt"), "not the runner's");

        let (freed, paths) = sweep_stale_clones(&s, &current, TEST_NOW.into());
        assert!(freed > 0, "freed = {freed}");
        assert_eq!(paths.len(), 4, "paths = {paths:?}");
        for job in [&finished, &lost] {
            for p in [job.to_string(), format!("{job}.key")] {
                assert!(
                    !crate::util::file_exists(&work.join(p).display().to_string()),
                    "{job} leftovers should be swept"
                );
            }
        }
        for job in [&current, &waiting] {
            for p in [job.to_string(), format!("{job}.key")] {
                assert!(
                    crate::util::file_exists(&work.join(p).display().to_string()),
                    "{job}'s clone must be held"
                );
            }
        }
        assert!(crate::util::file_exists(
            &work.join("mine.txt").display().to_string()
        ));
        // A second sweep finds nothing more to free.
        let (freed, paths) = sweep_stale_clones(&s, &current, TEST_NOW.into());
        assert_eq!((freed, paths.len()), (0, 0));
    }

    /// TASK-152 review: a clone whose kept commits the job never fetched
    /// (three failed fetches, the job failed) is the only copy of them; the
    /// sweep saves them as a patch before it removes the clone, and keeps a
    /// clone whose commits it cannot save.
    #[test]
    fn a_kept_clone_is_saved_as_a_patch_before_it_goes() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = sweep_store();
        new_bare_repo(&s);
        let work = Path::new(&s.home).join("work");
        let kept_job = |commit: bool| {
            let job = sweep_job(&s, "failed", "");
            let run = sweep_run(&s, &job, "lost");
            let clone = work.join(&job);
            mkdir_file(clone.join("a.txt"), "one\n");
            let dir = clone.display().to_string();
            crate::test_helpers::run(&dir, &["git", "init", "-q"]);
            for argv in [
                vec!["git", "add", "a.txt"],
                vec![
                    "git",
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "commit",
                    "-qm",
                    "base",
                ],
            ] {
                crate::test_helpers::run(&dir, &argv);
            }
            let base = crate::test_helpers::run(&dir, &["git", "rev-parse", "HEAD"]);
            if commit {
                mkdir_file(clone.join("a.txt"), "two\n");
                crate::test_helpers::run(
                    &dir,
                    &[
                        "git",
                        "-c",
                        "user.name=t",
                        "-c",
                        "user.email=t@t",
                        "commit",
                        "-qam",
                        "kept work",
                    ],
                );
            }
            let branch = crate::unchecked::unchecked_branch("w", &job);
            crate::unchecked::record(
                &s.conn().unwrap(),
                TEST_NOW,
                &job,
                &crate::unchecked::Unchecked {
                    run,
                    agent: "w".into(),
                    branch: branch.clone(),
                    base: base.trim().into(),
                    commits: 1,
                    clone: dir.clone(),
                    ..Default::default()
                },
            );
            (job, dir, branch)
        };
        let (saved, saved_dir, branch) = kept_job(true);
        let (stuck, stuck_dir, _) = kept_job(false);
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        let item = rep
            .removed
            .iter()
            .find(|x| x.path == saved_dir)
            .unwrap_or_else(|| panic!("{saved} kept {:?}", rep.held));
        let patch = Path::new(&s.home)
            .join("patches/proj")
            .join(format!("{}.patch", branch.replace('/', "__")));
        assert_eq!(item.patch, patch.display().to_string(), "{item:?}");
        assert!(item.why.contains("kept commits saved at"), "{}", item.why);
        assert!(
            std::fs::read_to_string(&patch)
                .unwrap()
                .contains("kept work"),
            "the patch holds the kept commit"
        );
        assert!(!Path::new(&saved_dir).exists());
        // Nothing past the base to save: the clone stays for a hand.
        assert!(Path::new(&stuck_dir).exists(), "{stuck}");
        assert!(
            held_why_text(&rep.held, &stuck_dir).contains("could not be saved as a patch"),
            "{:?}",
            rep.held
        );
    }

    #[test]
    fn sweep_work_leftovers() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        new_bare_repo(&s);
        let work = Path::new(&s.home).join("work");
        let finished = sweep_job(&s, "done", "");
        sweep_run(&s, &finished, "done");
        let running = sweep_job(&s, "leased", "");
        sweep_run(&s, &running, "running");
        let lost = sweep_job(&s, "failed", "");
        sweep_run(&s, &lost, "lost");
        let unknown = crate::util::new_id("job", TEST_NOW);
        for job in [&finished, &running, &lost, &unknown] {
            mkdir_file(work.join(job).join("src/main.go"), "package main\n");
            mkdir_file(work.join(format!("{job}.key")), "key");
            mkdir_file(work.join(format!("{job}.brief.md")), "# brief");
        }

        mkdir_file(work.join("mine.txt"), "not the runner's");
        let mut rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        for job in [&finished, &lost] {
            for p in [
                job.to_string(),
                format!("{job}.key"),
                format!("{job}.brief.md"),
            ] {
                assert!(!crate::util::file_exists(
                    &work.join(p).display().to_string()
                ));
            }
        }
        for job in [&running, &unknown] {
            for p in [
                job.to_string(),
                format!("{job}.key"),
                format!("{job}.brief.md"),
            ] {
                assert!(crate::util::file_exists(
                    &work.join(p).display().to_string()
                ));
            }
        }
        assert!(crate::util::file_exists(
            &work.join("mine.txt").display().to_string()
        ));
        assert_eq!(swept_paths(&rep.removed, "clone").len(), 2);
        assert_eq!(swept_paths(&rep.removed, "scratch").len(), 4);
        assert!(held_why(&rep.held, work.join(&running)).contains("in progress"));
        let why = held_why(&rep.held, work.join(&unknown));
        assert!(
            why.contains("no job") && why.contains("30d"),
            "unknown why = {why:?}"
        );
        assert!(rep.bytes() > 0);
        mkdir_file(work.join(&finished).join("again"), "x");
        rep = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                inflight: std::collections::BTreeMap::from([(finished.clone(), true)]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(held_why(&rep.held, work.join(&finished)), "run in flight");
    }

    #[test]
    fn sweep_job_artifacts_windows() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        new_bare_repo(&s);
        let jobs = Path::new(&s.home).join("work").join("jobs");
        let folder = |job: &str| jobs.join(job);
        // (a) finished 40 days ago, with evidence: past the 30-day default.
        let old = sweep_job(&s, "done", "");
        sweep_run(&s, &old, "done");
        s.conn()
            .unwrap()
            .execute(
                "UPDATE jobs SET finished_at = ? WHERE id = ?",
                params![crate::util::plus_hours(TEST_NOW, -40.0 * 24.0), old],
            )
            .unwrap();
        mkdir_file(folder(&old).join("artifacts/shot.png"), "png");
        // (b) finished two hours ago (sweep_job's default), with evidence.
        let fresh = sweep_job(&s, "done", "");
        sweep_run(&s, &fresh, "done");
        mkdir_file(folder(&fresh).join("artifacts/report.html"), "<h1>ok</h1>");
        // (c) finished two hours ago, nothing left in the folder.
        let empty = sweep_job(&s, "failed", "");
        sweep_run(&s, &empty, "failed");
        std::fs::create_dir_all(folder(&empty).join("artifacts/nested")).unwrap();
        // (d) still running, with evidence.
        let running = sweep_job(&s, "leased", "");
        sweep_run(&s, &running, "running");
        mkdir_file(folder(&running).join("artifacts/.hidden.png"), "png");
        // Not a job folder: never touched.
        mkdir_file(jobs.join("mine.txt"), "not the runner's");

        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        let removed = swept_paths(&rep.removed, "artifact");
        assert_eq!(removed.len(), 2, "{removed:?}");
        assert!(removed.contains(&folder(&old).display().to_string()));
        assert!(removed.contains(&folder(&empty).display().to_string()));
        let why_of = |job: &str| {
            rep.removed
                .iter()
                .find(|x| x.path == folder(job).display().to_string())
                .map(|x| x.why.clone())
                .unwrap_or_default()
        };
        assert_eq!(why_of(&old), format!("{old} finished over 30d ago"));
        assert_eq!(
            why_of(&empty),
            format!("{empty} finished, no artifacts left")
        );
        assert!(!crate::util::file_exists(
            &folder(&old).display().to_string()
        ));
        assert!(!crate::util::file_exists(
            &folder(&empty).display().to_string()
        ));
        for job in [&fresh, &running] {
            assert!(
                crate::util::file_exists(&folder(job).display().to_string()),
                "{job} folder stays"
            );
        }
        let fresh_why = held_why(&rep.held, folder(&fresh));
        assert_eq!(fresh_why, format!("{fresh} finished 2h ago, kept 30d"));
        assert!(
            held_why(&rep.held, folder(&running)).contains("in progress"),
            "{:?}",
            rep.held
        );
        assert!(
            rep.held
                .iter()
                .all(|x| x.path != jobs.join("mine.txt").display().to_string())
        );
        assert!(crate::util::file_exists(
            &jobs.join("mine.txt").display().to_string()
        ));
        let lines = sweep_lines(Some(rep));
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("swept artifact ") && l.contains("finished over 30d ago")),
            "{lines:?}"
        );

        // (e) zero keeps every folder, however old.
        set_setting(&s, "daemon.artifact_keep_days", "0");
        let older = sweep_job(&s, "done", "");
        sweep_run(&s, &older, "done");
        s.conn()
            .unwrap()
            .execute(
                "UPDATE jobs SET finished_at = ? WHERE id = ?",
                params![crate::util::plus_hours(TEST_NOW, -400.0 * 24.0), older],
            )
            .unwrap();
        mkdir_file(folder(&older).join("artifacts/shot.png"), "png");
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert!(swept_paths(&rep.removed, "artifact").is_empty());
        assert_eq!(
            held_why(&rep.held, folder(&older)),
            "kept for good (daemon.artifact_keep_days 0)"
        );
        assert!(crate::util::file_exists(
            &folder(&older).display().to_string()
        ));

        // A folder of a job this store never heard of waits daemon.sweep_keep_days.
        set_setting(&s, "daemon.artifact_keep_days", "30");
        let unknown = crate::util::new_id("job", TEST_NOW);
        mkdir_file(folder(&unknown).join("artifacts/shot.png"), "png");
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        let why = held_why(&rep.held, folder(&unknown));
        assert!(
            why.contains("unknown to this store") && why.contains("30d"),
            "unknown why = {why:?}"
        );
        let stale = FileTime::from_unix_time(
            crate::util::must_iso(TEST_NOW).timestamp() - 31 * 24 * 3600,
            0,
        );
        filetime::set_file_mtime(folder(&unknown), stale).unwrap();
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert!(
            swept_paths(&rep.removed, "artifact").contains(&folder(&unknown).display().to_string()),
            "{:?}",
            rep.removed
        );
        assert!(!crate::util::file_exists(
            &folder(&unknown).display().to_string()
        ));
    }

    #[test]
    fn cargo_target_prune_removes_dead_units_and_stale_incremental_only() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let target = project.join("target/debug");
        let deps = target.join("deps");
        let fingerprint = target.join(".fingerprint");
        let build = target.join("build");
        let live_src = project.join("src/lib.rs");
        mkdir_file(&live_src, "pub fn live() {}\n");

        let live_hash = "1111111111111111";
        let dead_hash = "2222222222222222";
        mkdir_file(
            deps.join(format!("livecrate-{live_hash}.d")),
            &format!("out: {}\n", live_src.display()),
        );
        mkdir_file(deps.join(format!("liblivecrate-{live_hash}.rlib")), "live");
        mkdir_file(
            fingerprint.join(format!("livepkg-{live_hash}/stamp")),
            "live",
        );
        mkdir_file(build.join(format!("livepkg-{live_hash}/out")), "live");

        let dead_src = root.path().join("dead clone/src/lib.rs");
        mkdir_file(&dead_src, "pub fn dead() {}\n");
        std::fs::remove_dir_all(root.path().join("dead clone")).unwrap();
        mkdir_file(
            deps.join(format!("deadcrate-{dead_hash}.d")),
            &format!(
                "out: {}\n",
                dead_src.display().to_string().replace(' ', "\\ ")
            ),
        );
        mkdir_file(deps.join(format!("libdeadcrate-{dead_hash}.rlib")), "dead");
        mkdir_file(
            fingerprint.join(format!("deadpkg-{dead_hash}/stamp")),
            "dead",
        );
        mkdir_file(build.join(format!("deadpkg-{dead_hash}/out")), "dead");

        let old_inc = target.join("incremental/old-cache");
        let fresh_inc = target.join("incremental/fresh-cache");
        mkdir_file(old_inc.join("state.bin"), "old");
        mkdir_file(fresh_inc.join("state.bin"), "fresh");
        let old = FileTime::from_unix_time(1_600_000_000, 0);
        filetime::set_file_mtime(old_inc.join("state.bin"), old).unwrap();
        filetime::set_file_mtime(&old_inc, old).unwrap();

        let expected_bytes = disk_usage(
            deps.join(format!("deadcrate-{dead_hash}.d"))
                .display()
                .to_string(),
        ) + disk_usage(
            deps.join(format!("libdeadcrate-{dead_hash}.rlib"))
                .display()
                .to_string(),
        ) + disk_usage(
            fingerprint
                .join(format!("deadpkg-{dead_hash}"))
                .display()
                .to_string(),
        ) + disk_usage(
            build
                .join(format!("deadpkg-{dead_hash}"))
                .display()
                .to_string(),
        ) + disk_usage(old_inc.display().to_string());
        let stats = prune_cargo_profile(
            &target,
            Duration::from_secs(24 * 3600),
            std::time::SystemTime::now(),
            false,
        )
        .unwrap();
        assert_eq!(
            stats,
            CargoPruneStats {
                units: 1,
                incremental: 1,
                objects: 0,
                bytes: expected_bytes,
            }
        );
        assert!(deps.join(format!("livecrate-{live_hash}.d")).exists());
        assert!(deps.join(format!("liblivecrate-{live_hash}.rlib")).exists());
        assert!(fingerprint.join(format!("livepkg-{live_hash}")).exists());
        assert!(build.join(format!("livepkg-{live_hash}")).exists());
        assert!(!deps.join(format!("deadcrate-{dead_hash}.d")).exists());
        assert!(!deps.join(format!("libdeadcrate-{dead_hash}.rlib")).exists());
        assert!(!fingerprint.join(format!("deadpkg-{dead_hash}")).exists());
        assert!(!build.join(format!("deadpkg-{dead_hash}")).exists());
        assert!(!old_inc.exists());
        assert!(fresh_inc.exists());
    }

    #[test]
    fn cargo_target_prune_drops_idle_workspace_units_only() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target/debug");
        let deps = target.join("deps");
        let fingerprint = target.join(".fingerprint");
        let old = FileTime::from_unix_time(1_600_000_000, 0);
        let age = |path: &Path| {
            for entry in walkdir(path) {
                filetime::set_file_mtime(&entry, old).unwrap();
            }
        };
        fn walkdir(path: &Path) -> Vec<PathBuf> {
            let mut out = Vec::new();
            if path.is_dir() {
                for entry in std::fs::read_dir(path).unwrap().flatten() {
                    out.extend(walkdir(&entry.path()));
                }
            }
            out.push(path.to_path_buf());
            out
        }
        let unit = |name: &str, hash: &str, dep_info: &str| {
            mkdir_file(deps.join(format!("{name}-{hash}.d")), dep_info);
            mkdir_file(deps.join(format!("lib{name}-{hash}.rlib")), "rlib");
            mkdir_file(deps.join(format!("{name}-{hash}")), "test executable");
            mkdir_file(
                fingerprint.join(format!("{name}-{hash}/invoked.timestamp")),
                "",
            );
        };
        let relative = "out: crates/x/src/lib.rs crates/x/src/a.rs\n\ncrates/x/src/lib.rs:\n";
        unit("idle", "1111111111111111", relative);
        unit("fresh", "2222222222222222", relative);
        unit("touched", "3333333333333333", relative);
        let registry = format!(
            "out: {}\n",
            root.path().join("registry/src/lib.rs").display()
        );
        mkdir_file(root.path().join("registry/src/lib.rs"), "");
        unit("serde", "4444444444444444", &registry);
        let swept_clone = root.path().join("work/job-1/crates/x");
        unit(
            "clone",
            "5555555555555555",
            &format!(
                "{relative}# env-dep:CARGO_MANIFEST_DIR={}\n",
                swept_clone.display()
            ),
        );
        let live_clone = root.path().join("work/job-2/crates/x");
        mkdir_file(live_clone.join("Cargo.toml"), "");
        unit(
            "running",
            "6666666666666666",
            &format!(
                "{relative}# env-dep:CARGO_MANIFEST_DIR={}\n",
                live_clone.display()
            ),
        );
        age(&target);
        for name in ["fresh-2222222222222222.d", "running-6666666666666666.d"] {
            filetime::set_file_mtime(deps.join(name), FileTime::now()).unwrap();
        }
        filetime::set_file_mtime(
            fingerprint.join("touched-3333333333333333/invoked.timestamp"),
            FileTime::now(),
        )
        .unwrap();

        let day = Duration::from_secs(24 * 3600);
        let now = std::time::SystemTime::now();
        let dead: BTreeSet<String> = dead_cargo_units(&target, now, day)
            .unwrap()
            .into_iter()
            .flat_map(|u| u.paths)
            .map(|p| p.strip_prefix(&target).unwrap().display().to_string())
            .collect();
        let expected: BTreeSet<String> = [
            ".fingerprint/clone-5555555555555555",
            "deps/clone-5555555555555555",
            "deps/clone-5555555555555555.d",
            "deps/libclone-5555555555555555.rlib",
            ".fingerprint/idle-1111111111111111",
            "deps/idle-1111111111111111",
            "deps/idle-1111111111111111.d",
            "deps/libidle-1111111111111111.rlib",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(dead, expected);

        let stats = prune_cargo_profile(&target, day, now, false).unwrap();
        assert_eq!(stats.units, 2);
        assert_eq!(stats.incremental, 0);
        for gone in ["idle-1111111111111111", "clone-5555555555555555"] {
            assert!(!deps.join(gone).exists());
            assert!(!deps.join(format!("{gone}.d")).exists());
            assert!(!fingerprint.join(gone).exists());
        }
        for kept in [
            "fresh-2222222222222222",
            "touched-3333333333333333",
            "serde-4444444444444444",
            "running-6666666666666666",
        ] {
            assert!(deps.join(kept).exists(), "{kept} should survive");
            assert!(deps.join(format!("{kept}.d")).exists());
            assert!(fingerprint.join(kept).exists());
        }
        // The rlib of a pruned unit went with it; the others stay.
        assert!(!deps.join("libidle-1111111111111111.rlib").exists());
        assert!(deps.join("libserde-4444444444444444.rlib").exists());
    }

    /// A thin 64-bit Mach-O image whose symbol table holds one ordinary
    /// symbol and one `N_OSO` stab per name in `debug_map`.
    fn fake_macho(debug_map: &[&str]) -> Vec<u8> {
        let mut strtab = vec![0u8];
        let mut syms = Vec::new();
        let mut push = |strx: usize, n_type: u8| {
            syms.extend((strx as u32).to_le_bytes());
            syms.push(n_type);
            syms.push(0);
            syms.extend(0u16.to_le_bytes());
            syms.extend(0u64.to_le_bytes());
        };
        push(strtab.len(), 0x0f);
        strtab.extend(b"_main\0");
        for name in debug_map {
            push(strtab.len(), 0x66);
            strtab.extend(name.as_bytes());
            strtab.push(0);
        }
        let symoff = 32 + 24;
        let stroff = symoff + syms.len();
        let mut out = Vec::new();
        for word in [0xfeed_facf_u32, 0x0100_000c, 0, 2, 1, 24, 0, 0] {
            out.extend(word.to_le_bytes());
        }
        for word in [
            2u32,
            24,
            symoff as u32,
            (syms.len() / 16) as u32,
            stroff as u32,
            strtab.len() as u32,
        ] {
            out.extend(word.to_le_bytes());
        }
        out.extend(syms);
        out.extend(strtab);
        out
    }

    #[test]
    fn prune_cargo_profile_drops_debug_objects_no_debug_map_names() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("debug");
        let deps = target.join("deps");
        std::fs::create_dir_all(&deps).unwrap();
        let obj = |name: &str| deps.join(format!("{name}.rcgu.o"));
        let app = fake_macho(&[
            &obj("app-aaaa.app.11-cgu.0").display().to_string(),
            "/elsewhere/deps/libdep-bbbb.rlib(dep-bbbb.dep.22-cgu.0.rcgu.o)",
        ]);
        std::fs::write(deps.join("app-aaaa"), app).unwrap();
        mkdir_file(obj("app-aaaa.app.11-cgu.0"), "live");
        mkdir_file(obj("app-aaaa.app.11-cgu.1"), "superseded");
        mkdir_file(deps.join("libdep-bbbb.rlib"), "archive holds its own copy");
        mkdir_file(obj("dep-bbbb.dep.22-cgu.0"), "loose copy");
        mkdir_file(obj("gone-cccc.gone.33-cgu.0"), "owner was removed");
        mkdir_file(deps.join("odd-dddd"), "not a Mach-O image");
        mkdir_file(obj("odd-dddd.odd.44-cgu.0"), "owner unreadable");
        std::fs::write(
            deps.join("libmacro-eeee.dylib"),
            fake_macho(&[&obj("macro-eeee.macro.55-cgu.0").display().to_string()]),
        )
        .unwrap();
        mkdir_file(obj("macro-eeee.macro.55-cgu.0"), "live in a dylib");
        mkdir_file(obj("macro-eeee.macro.55-cgu.1"), "superseded in a dylib");

        let stale: Vec<PathBuf> = [
            obj("app-aaaa.app.11-cgu.1"),
            obj("dep-bbbb.dep.22-cgu.0"),
            obj("gone-cccc.gone.33-cgu.0"),
            obj("macro-eeee.macro.55-cgu.1"),
        ]
        .into_iter()
        .collect();
        // Age the stale objects past the prune's min-age so the sweep treats
        // them as settled rather than in flight.
        let old = FileTime::from_unix_time(1_600_000_000, 0);
        for path in &stale {
            filetime::set_file_mtime(path, old).unwrap();
        }
        assert_eq!(stale_debug_objects(&target).unwrap(), stale);
        let expected_bytes: i64 = stale
            .iter()
            .map(|p| disk_usage(p.display().to_string()))
            .sum();

        let dry = prune_cargo_profile(
            &target,
            Duration::from_secs(24 * 3600),
            std::time::SystemTime::now(),
            true,
        )
        .unwrap();
        assert_eq!(
            dry,
            CargoPruneStats {
                units: 0,
                incremental: 0,
                objects: 4,
                bytes: expected_bytes,
            }
        );
        assert!(stale.iter().all(|p| p.exists()));

        let stats = prune_cargo_profile(
            &target,
            Duration::from_secs(24 * 3600),
            std::time::SystemTime::now(),
            false,
        )
        .unwrap();
        assert_eq!(stats, dry);
        assert!(stale.iter().all(|p| !p.exists()));
        for kept in [
            obj("app-aaaa.app.11-cgu.0"),
            obj("odd-dddd.odd.44-cgu.0"),
            obj("macro-eeee.macro.55-cgu.0"),
            deps.join("app-aaaa"),
            deps.join("libdep-bbbb.rlib"),
            deps.join("odd-dddd"),
            deps.join("libmacro-eeee.dylib"),
        ] {
            assert!(kept.exists(), "{} should survive", kept.display());
        }
        assert!(stale_debug_objects(&target).unwrap().is_empty());
        assert!(
            stale_debug_objects(&root.path().join("missing"))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn prune_cargo_profile_keeps_debug_objects_too_fresh_to_be_stale() {
        // A lib-test compile writes its cgu objects before the test binary
        // that would name them exists, so a just-written object with no owner
        // image yet must survive the sweep (deleting it mid-link is the
        // SIGBUS + "No such file or directory" the verify failure showed).
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("debug");
        let deps = target.join("deps");
        std::fs::create_dir_all(&deps).unwrap();
        let inflight = deps.join("lib-test-bbbb.lib_test.11-cgu.0.rcgu.o");
        mkdir_file(&inflight, "just written by rustc, owner not yet linked");

        let stats = prune_cargo_profile(
            &target,
            Duration::from_secs(24 * 3600),
            std::time::SystemTime::now(),
            false,
        )
        .unwrap();
        assert_eq!(stats.objects, 0, "no fresh object should be pruned");
        assert!(inflight.exists(), "in-flight object must survive the sweep");

        // Once it settles (mtime older than the min-age) it is pruned.
        filetime::set_file_mtime(&inflight, FileTime::from_unix_time(1_600_000_000, 0)).unwrap();
        let stats = prune_cargo_profile(
            &target,
            Duration::from_secs(24 * 3600),
            std::time::SystemTime::now(),
            false,
        )
        .unwrap();
        assert_eq!(stats.objects, 1, "settled object should be pruned");
        assert!(!inflight.exists());
    }

    #[test]
    fn macho_debug_map_reads_only_thin_images() {
        let root = tempfile::tempdir().unwrap();
        let image = root.path().join("image");
        std::fs::write(
            &image,
            fake_macho(&["/a/b/x.rcgu.o", "/c/libd.rlib(d.rcgu.o)"]),
        )
        .unwrap();
        let names = macho_debug_map(&image).unwrap().unwrap();
        assert_eq!(
            names.into_iter().collect::<Vec<_>>(),
            vec!["libd.rlib(d.rcgu.o)".to_string(), "x.rcgu.o".to_string()]
        );
        std::fs::write(&image, fake_macho(&[])).unwrap();
        assert!(macho_debug_map(&image).unwrap().unwrap().is_empty());
        let mut fat = 0xcafe_babe_u32.to_be_bytes().to_vec();
        fat.extend([0u8; 60]);
        std::fs::write(&image, fat).unwrap();
        assert!(macho_debug_map(&image).unwrap().is_none());
        std::fs::write(&image, b"#!/bin/sh\n").unwrap();
        assert!(macho_debug_map(&image).unwrap().is_none());
        let mut truncated = fake_macho(&["/a/b/x.rcgu.o"]);
        truncated.truncate(40);
        std::fs::write(&image, truncated).unwrap();
        assert!(macho_debug_map(&image).unwrap().is_none());
    }

    #[test]
    fn cargo_target_sweep_refuses_targets_outside_project_and_home() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        new_bare_repo(&s);
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let outside = root.path().join("outside-target");
        std::fs::create_dir_all(&outside).unwrap();
        s.conn()
            .unwrap()
            .execute(
                "UPDATE projects SET path = ?, verify_cmd = ? WHERE slug = 'proj'",
                params![
                    project.display().to_string(),
                    format!("env CARGO_TARGET_DIR={} cargo test", outside.display())
                ],
            )
            .unwrap();
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert_eq!(rep.cargo_target.len(), 1);
        assert!(rep.cargo_target[0].skipped.contains("outside project"));
    }

    #[cfg(unix)]
    #[test]
    fn cargo_target_sweep_takes_a_target_symlinked_into_the_project_from_another_disk() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        new_bare_repo(&s);
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        // The owner moved the target directory elsewhere and linked it back
        // into the checkout: the link is the project's own target.
        let elsewhere = root.path().join("elsewhere").join("cargo-target");
        std::fs::create_dir_all(elsewhere.join("debug")).unwrap();
        let link = project.join("target");
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
        s.conn()
            .unwrap()
            .execute(
                "UPDATE projects SET path = ?, verify_cmd = ? WHERE slug = 'proj'",
                params![
                    project.display().to_string(),
                    format!("env CARGO_TARGET_DIR={} cargo test", link.display())
                ],
            )
            .unwrap();
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert_eq!(rep.cargo_target.len(), 1, "{:?}", rep.cargo_target);
        assert!(
            rep.cargo_target[0].skipped.is_empty(),
            "a target linked into the checkout was refused: {:?}",
            rep.cargo_target[0]
        );
        // A link that merely points into the project from outside it is not.
        let stray = root.path().join("stray-target");
        std::os::unix::fs::symlink(&elsewhere, &stray).unwrap();
        assert!(!cargo_target_allowed(&stray, &project, Path::new(&s.home)));
    }

    #[test]
    fn cargo_target_dir_is_read_from_the_shapes_a_verify_command_takes() {
        // The registered check wraps the assignment in `sh -c '...'`.
        assert_eq!(
            cargo_target_dir_from_verify(
                "env CARGO_INCREMENTAL=0 sh -c 'CARGO_TARGET_DIR=/t/target cargo test'"
            )
            .as_deref(),
            Some("/t/target")
        );
        // A shell separator ends the value like whitespace does.
        assert_eq!(
            cargo_target_dir_from_verify("CARGO_TARGET_DIR=/t/target; cargo test").as_deref(),
            Some("/t/target")
        );
        assert_eq!(
            cargo_target_dir_from_verify("CARGO_TARGET_DIR=/t/target&&cargo test").as_deref(),
            Some("/t/target")
        );
        // Quoted values keep their spaces; a longer variable name is not ours.
        assert_eq!(
            cargo_target_dir_from_verify("env CARGO_TARGET_DIR=\"/t/my target\" cargo test")
                .as_deref(),
            Some("/t/my target")
        );
        assert_eq!(
            cargo_target_dir_from_verify("env MY_CARGO_TARGET_DIR=/x cargo test"),
            None
        );
        assert_eq!(cargo_target_dir_from_verify("cargo test"), None);
        // The registered check of a project that lets a caller override the
        // target names the default when the variable is unset, so the sweep
        // reaches the land target instead of refusing a literal `${...}`.
        let name = "HIVE_TEST_SWEEP_TARGET_UNSET";
        assert_eq!(
            cargo_target_dir_from_verify(&format!(
                "env CARGO_TARGET_DIR=${{{name}:-/t/land}} CARGO_INCREMENTAL=0 sh -c 'cargo test'"
            ))
            .as_deref(),
            Some("/t/land")
        );
        assert_eq!(
            cargo_target_dir_from_verify(&format!(
                "CARGO_TARGET_DIR=${{{name}-/t/land}} cargo test"
            ))
            .as_deref(),
            Some("/t/land")
        );
        // `$HOME` opens the value as the check's shell would read it: one
        // registered check names the shared target under each machine's
        // own home (the brain's, since hands-cr-064 could not create its
        // Mac path). A name that only starts with HOME, or a single-quoted
        // value, is left alone, as is any other parameter shape.
        let home = std::env::var("HOME").unwrap();
        assert_eq!(
            cargo_target_dir_from_verify("CARGO_TARGET_DIR=${HOME}/t cargo test").as_deref(),
            Some(format!("{home}/t").as_str())
        );
        assert_eq!(
            cargo_target_dir_from_verify(&format!(
                "env CARGO_TARGET_DIR=${{{name}:-$HOME/.hive/cache/cargo-target-land/p}} sh scripts/verify-check.sh"
            ))
            .as_deref(),
            Some(format!("{home}/.hive/cache/cargo-target-land/p").as_str())
        );
        assert_eq!(
            cargo_target_dir_from_verify("env CARGO_TARGET_DIR=\"$HOME/t\" cargo test").as_deref(),
            Some(format!("{home}/t").as_str())
        );
        assert_eq!(
            cargo_target_dir_from_verify("env CARGO_TARGET_DIR='$HOME/t' cargo test").as_deref(),
            Some("$HOME/t")
        );
        assert_eq!(
            cargo_target_dir_from_verify("CARGO_TARGET_DIR=$HOMEWORK/t cargo test").as_deref(),
            Some("$HOMEWORK/t")
        );
        assert_eq!(
            cargo_target_dir_from_verify("CARGO_TARGET_DIR=${HOME:+x}/t cargo test").as_deref(),
            Some("${HOME:+x}/t")
        );
    }

    #[test]
    fn cargo_target_sweep_skips_when_cargo_lock_is_busy() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        new_bare_repo(&s);
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let profile = project.join("target/debug");
        std::fs::create_dir_all(profile.join("deps")).unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(profile.join(".cargo-lock"))
            .unwrap();
        lock.lock_exclusive().unwrap();
        s.conn()
            .unwrap()
            .execute(
                "UPDATE projects SET path = ?, verify_cmd = ? WHERE slug = 'proj'",
                params![
                    project.display().to_string(),
                    format!(
                        "env CARGO_TARGET_DIR={} cargo test",
                        project.join("target").display()
                    )
                ],
            )
            .unwrap();
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        let skipped = rep
            .cargo_target
            .iter()
            .map(|x| x.skipped.clone())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(skipped.contains("busy: cargo lock held"), "{skipped}");
        lock.unlock().unwrap();
    }

    /// A unit in `profile` whose dep-info names a source in a clone that is
    /// gone: dead to the prune rule on any pass. Returns its rlib.
    fn dead_clone_unit(profile: &Path, root: &Path, name: &str, hash: &str) -> PathBuf {
        let gone = root.join(format!("gone-clone-{name}/src/lib.rs"));
        mkdir_file(
            profile.join(format!("deps/{name}-{hash}.d")),
            &format!("out: {}\n", gone.display()),
        );
        let rlib = profile.join(format!("deps/lib{name}-{hash}.rlib"));
        mkdir_file(&rlib, "dead");
        mkdir_file(
            profile.join(format!(".fingerprint/{name}-{hash}/stamp")),
            "dead",
        );
        rlib
    }

    fn point_project_at_target(s: &hive_store::Store, project: &Path, target: &Path) {
        std::fs::create_dir_all(project).unwrap();
        s.conn()
            .unwrap()
            .execute(
                "UPDATE projects SET path = ?, verify_cmd = ? WHERE slug = 'proj'",
                params![
                    project.display().to_string(),
                    format!(
                        "env CARGO_TARGET_DIR={} sh scripts/verify-check.sh",
                        target.display()
                    )
                ],
            )
            .unwrap();
    }

    /// `scripts/verify-check.sh` builds into `$CARGO_TARGET_DIR/verify-check`
    /// and its off-unix step into `verify-check/not-unix`: the sweep walks
    /// two levels down and prunes the sub-targets' profiles too, each under
    /// its own `.cargo-lock`.
    #[test]
    fn cargo_target_sweep_prunes_the_sub_targets_scripts_build_into() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        new_bare_repo(&s);
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let target = project.join("target");
        point_project_at_target(&s, &project, &target);
        let own = dead_clone_unit(
            &target.join("debug"),
            root.path(),
            "own",
            "1111111111111111",
        );
        let check = dead_clone_unit(
            &target.join("verify-check/debug"),
            root.path(),
            "check",
            "2222222222222222",
        );
        let not_unix = dead_clone_unit(
            &target.join("not-unix/debug"),
            root.path(),
            "nu",
            "3333333333333333",
        );
        let nested = dead_clone_unit(
            &target.join("verify-check/not-unix/debug"),
            root.path(),
            "nested",
            "4444444444444444",
        );
        // Three levels down is not a sub-target the scripts make.
        let deep = dead_clone_unit(
            &target.join("a/b/c/debug"),
            root.path(),
            "deep",
            "5555555555555555",
        );
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert!(!own.exists());
        assert!(!check.exists(), "verify-check/debug was not pruned");
        assert!(!not_unix.exists(), "not-unix/debug was not pruned");
        assert!(
            !nested.exists(),
            "verify-check/not-unix/debug was not pruned"
        );
        assert!(deep.exists());
        let ct = &rep.cargo_target[0];
        assert!(ct.skipped.is_empty(), "{ct:?}");
        assert_eq!(ct.units, 4, "{ct:?}");
    }

    /// Sets the mtime of `path` and everything under it `ago` in the past.
    fn age_tree(path: &Path, ago: Duration) {
        let when = FileTime::from_system_time(std::time::SystemTime::now() - ago);
        if path.is_dir() {
            for e in std::fs::read_dir(path).unwrap().flatten() {
                age_tree(&e.path(), ago);
            }
        }
        filetime::set_file_mtime(path, when).unwrap();
    }

    /// A unit of the workspace crate at `crate_dir` (relative sources, as
    /// Cargo writes them for a member) in `profile`: its dep-info, its
    /// rlib, its test executable and its fingerprint, `ago` old. Returns
    /// the executable.
    fn workspace_unit(
        profile: &Path,
        name: &str,
        hash: &str,
        crate_dir: &str,
        ago: Duration,
    ) -> PathBuf {
        let deps = profile.join("deps");
        mkdir_file(
            deps.join(format!("{name}-{hash}.d")),
            &format!(
                "{}: {crate_dir}/src/lib.rs\n\n{crate_dir}/src/lib.rs:\n",
                deps.join(format!("{name}-{hash}")).display()
            ),
        );
        mkdir_file(deps.join(format!("lib{name}-{hash}.rlib")), "rlib");
        let exe = deps.join(format!("{name}-{hash}"));
        mkdir_file(&exe, "exe");
        let fingerprint = profile.join(format!(".fingerprint/{name}-{hash}"));
        mkdir_file(fingerprint.join("stamp"), "stamp");
        for p in [
            deps.join(format!("{name}-{hash}.d")),
            deps.join(format!("lib{name}-{hash}.rlib")),
            exe.clone(),
            fingerprint,
        ] {
            age_tree(&p, ago);
        }
        exe
    }

    /// A registry dependency's unit (absolute sources that exist), `ago` old.
    fn registry_unit(
        profile: &Path,
        root: &Path,
        name: &str,
        hash: &str,
        ago: Duration,
    ) -> PathBuf {
        let src = root.join(format!("registry/{name}-1.0.0/src/lib.rs"));
        mkdir_file(&src, "pub fn f() {}\n");
        let deps = profile.join("deps");
        mkdir_file(
            deps.join(format!("{name}-{hash}.d")),
            &format!("out: {}\n", src.display()),
        );
        let rlib = deps.join(format!("lib{name}-{hash}.rlib"));
        mkdir_file(&rlib, "rlib");
        age_tree(&deps.join(format!("{name}-{hash}.d")), ago);
        age_tree(&rlib, ago);
        rlib
    }

    const HOUR: Duration = Duration::from_secs(3600);

    /// A unit of a crate no tree holds any more (the crates of before a
    /// rename) is dead on the first pass, however fresh; a fresh unit of a
    /// crate that is still there stays.
    #[test]
    fn cargo_target_sweep_drops_units_of_crates_that_left_the_workspace_at_once() {
        let _serial = crate::test_helpers::serial();
        let empty = tempfile::tempdir().unwrap();
        let _roots = swap_check_work_roots(vec![empty.path().to_path_buf()]);
        let s = sweep_store();
        new_bare_repo(&s);
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let target = project.join("target");
        point_project_at_target(&s, &project, &target);
        mkdir_file(project.join("crates/hive-x/src/lib.rs"), "");
        // A crate that lives only in a job's clone is still a member.
        mkdir_file(
            Path::new(&s.home).join("work/job-1/Cargo.toml"),
            "[workspace]\n",
        );
        mkdir_file(
            Path::new(&s.home).join("work/job-1/crates/hive-new/src/lib.rs"),
            "",
        );
        let profile = target.join("verify-check/debug");
        let gone = workspace_unit(
            &profile,
            "pulse_x",
            "1111111111111111",
            "crates/pulse-x",
            Duration::ZERO,
        );
        let live = workspace_unit(
            &profile,
            "hive_x",
            "2222222222222222",
            "crates/hive-x",
            Duration::ZERO,
        );
        let job = workspace_unit(
            &profile,
            "hive_new",
            "3333333333333333",
            "crates/hive-new",
            Duration::ZERO,
        );
        let dep = registry_unit(
            &profile,
            root.path(),
            "serde",
            "4444444444444444",
            Duration::ZERO,
        );
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert!(
            !gone.exists(),
            "a unit of a crate that left the workspace stayed"
        );
        assert!(
            !profile
                .join("deps/libpulse_x-1111111111111111.rlib")
                .exists()
        );
        assert!(
            !profile
                .join(".fingerprint/pulse_x-1111111111111111")
                .exists()
        );
        assert!(live.exists());
        assert!(job.exists());
        assert!(dep.exists());
        assert_eq!(rep.cargo_target[0].units, 1, "{:?}", rep.cargo_target);
    }

    /// Under the floor the idle time of a workspace unit drops to hours: one
    /// idle for three hours goes, a registry dependency as old stays; out
    /// of pressure both stay.
    #[test]
    fn cargo_target_sweep_under_the_floor_drops_workspace_units_idle_for_hours() {
        let _serial = crate::test_helpers::serial();
        let empty = tempfile::tempdir().unwrap();
        let _roots = swap_check_work_roots(vec![empty.path().to_path_buf()]);
        let s = sweep_store();
        new_bare_repo(&s);
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let target = project.join("target");
        point_project_at_target(&s, &project, &target);
        mkdir_file(project.join("crates/hive-x/src/lib.rs"), "");
        let profile = target.join("verify-check/debug");
        let idle = workspace_unit(
            &profile,
            "hive_x",
            "1111111111111111",
            "crates/hive-x",
            3 * HOUR,
        );
        let dep = registry_unit(&profile, root.path(), "serde", "2222222222222222", 3 * HOUR);
        sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(idle.exists(), "out of pressure a unit idle 3h stays");
        let rep = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                pressure: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert!(!idle.exists(), "under the floor a unit idle 3h stays");
        assert!(dep.exists(), "a registry dependency went");
    }

    /// A check between its build and its tests keeps the test binaries it
    /// listed, however old; once its script is gone they go.
    #[test]
    fn cargo_target_sweep_keeps_the_test_binaries_a_running_check_listed() {
        let _serial = crate::test_helpers::serial();
        let checks = tempfile::tempdir().unwrap();
        let _roots = swap_check_work_roots(vec![checks.path().to_path_buf()]);
        let s = sweep_store();
        new_bare_repo(&s);
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let target = project.join("target");
        point_project_at_target(&s, &project, &target);
        mkdir_file(project.join("crates/hive-x/src/lib.rs"), "");
        let profile = target.join("verify-check/debug");
        let exe = workspace_unit(
            &profile,
            "hive_x",
            "1111111111111111",
            "crates/hive-x",
            48 * HOUR,
        );
        let other = workspace_unit(
            &profile,
            "hive_y",
            "2222222222222222",
            "crates/hive-x",
            48 * HOUR,
        );
        let work = checks.path().join("hive-vc.AbC123");
        mkdir_file(
            work.join("binaries"),
            &format!("{}/Cargo.toml\t{}\n", project.display(), exe.display()),
        );
        mkdir_file(work.join("pid"), &format!("{}\n", std::process::id()));
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert!(exe.exists(), "a listed test binary went mid-check");
        assert!(
            other.exists(),
            "the idle rule pruned a profile a check is using"
        );
        // The check is over (its pid is gone): the next pass prunes.
        mkdir_file(work.join("pid"), "999999999\n");
        sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(!exe.exists());
        assert!(!other.exists());
    }

    /// A lane a run holds is not skipped whole: a profile whose
    /// `.cargo-lock` is free is pruned, one whose lock is held is left and
    /// listed as held.
    #[test]
    fn build_cache_lane_in_flight_prunes_the_profiles_no_build_holds() {
        let _serial = crate::test_helpers::serial();
        let empty = tempfile::tempdir().unwrap();
        let _roots = swap_check_work_roots(vec![empty.path().to_path_buf()]);
        let s = sweep_store();
        new_bare_repo(&s);
        let home = PathBuf::from(&s.home);
        let lane = crate::buildcache::acquire(&home, "proj").unwrap().unwrap();
        assert!(crate::buildcache::lane_busy(&lane.dir));
        let root = tempfile::tempdir().unwrap();
        let free = dead_clone_unit(
            &lane.dir.join("verify-check/debug"),
            root.path(),
            "free",
            "1111111111111111",
        );
        let building = lane.dir.join("debug");
        let held = dead_clone_unit(&building, root.path(), "held", "2222222222222222");
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(building.join(".cargo-lock"))
            .unwrap();
        lock.lock_exclusive().unwrap();
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert!(
            !free.exists(),
            "a free profile of a lane in flight was not pruned"
        );
        assert!(held.exists(), "a profile a build holds was pruned");
        assert_eq!(
            held_why(&rep.held, &building),
            "run in flight: cargo lock held",
            "{:?}",
            rep.held
        );
        assert!(lane.dir.exists());
        lock.unlock().unwrap();
        drop(lane);
    }

    /// A pass that finds the verify lock held leaves the target out of
    /// pressure; under the floor it waits its turn and prunes once the
    /// lock is free.
    #[test]
    fn cargo_target_sweep_under_the_floor_waits_for_the_verify_lock() {
        let _serial = crate::test_helpers::serial();
        let empty = tempfile::tempdir().unwrap();
        let _roots = swap_check_work_roots(vec![empty.path().to_path_buf()]);
        let s = sweep_store();
        new_bare_repo(&s);
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let target = project.join("target");
        point_project_at_target(&s, &project, &target);
        let unit = dead_clone_unit(
            &target.join("verify-check/debug"),
            root.path(),
            "dead",
            "1111111111111111",
        );
        let locks = Path::new(&s.home).join("locks");
        std::fs::create_dir_all(&locks).unwrap();
        let lock = locks.join("verify-proj.lock");
        symlink_lock(&std::process::id().to_string(), &lock).unwrap();
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(unit.exists());
        assert!(
            rep.cargo_target
                .iter()
                .any(|c| c.skipped == "busy: verify lock held"),
            "{:?}",
            rep.cargo_target
        );
        let release = {
            let lock = lock.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                std::fs::remove_file(lock).unwrap();
            })
        };
        let rep = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                pressure: true,
                ..Default::default()
            },
        )
        .unwrap();
        release.join().unwrap();
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert!(
            !unit.exists(),
            "the pass did not prune once the lock was free"
        );
        assert!(!lock.exists(), "the pass left its verify lock behind");
    }

    /// `HIVE_HOME/cache/cargo-target-<kind>/<rest>`.
    fn side_cache(s: &hive_store::Store, kind: &str, rest: &str) -> PathBuf {
        Path::new(&s.home)
            .join("cache")
            .join(format!("cargo-target-{kind}"))
            .join(rest)
    }

    /// A Cargo target at `cache` that was last built into `ago`: one
    /// registry dependency's unit in `sub` (a profile such as `debug`), the
    /// whole tree that old. Returns the unit's rlib.
    fn built_cache(cache: &Path, sub: &str, root: &Path, ago: Duration) -> PathBuf {
        let unit = registry_unit(&cache.join(sub), root, "serde", "aaaaaaaaaaaaaaaa", ago);
        age_tree(cache, ago);
        unit
    }

    const WEEK_AND_A_DAY: Duration = Duration::from_secs(8 * 24 * 3600);

    /// The caches no verify command names - a project's measurement target,
    /// a scheduled check's - go whole once nothing was built into them for
    /// `daemon.build_cache_keep_days`, one schedule's without the other's;
    /// one in use is pruned like a shared target and stays. A dry run and
    /// `hygiene.cargo_target off` remove nothing.
    #[test]
    fn side_caches_unused_for_the_keep_days_go_whole_and_live_ones_are_pruned() {
        let _serial = crate::test_helpers::serial();
        let empty = tempfile::tempdir().unwrap();
        let _roots = swap_check_work_roots(vec![empty.path().to_path_buf()]);
        let s = sweep_store();
        new_bare_repo(&s);
        let root = tempfile::tempdir().unwrap();
        let measure = side_cache(&s, "measure", "proj");
        built_cache(&measure, "debug", root.path(), WEEK_AND_A_DAY);
        let ended = side_cache(&s, "check", "proj/SCHED-001");
        built_cache(&ended, "debug", root.path(), WEEK_AND_A_DAY);
        let live = side_cache(&s, "check", "proj/SCHED-002");
        let kept = built_cache(&live, "debug", root.path(), HOUR);
        let dead = dead_clone_unit(
            &live.join("verify-check/not-unix/debug"),
            root.path(),
            "dead",
            "1111111111111111",
        );
        // A project that builds nothing with Cargo has a folder too.
        crate::test_helpers::new_bare_repo_named(&s, "web");
        let never = side_cache(&s, "measure", "web");
        std::fs::create_dir_all(&never).unwrap();
        age_tree(&never, WEEK_AND_A_DAY);

        set_setting(&s, "hygiene.cargo_target", "off");
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(swept_paths(&rep.removed, "cache").is_empty(), "{rep:?}");
        assert!(measure.exists() && ended.exists() && dead.exists());
        set_setting(&s, "hygiene.cargo_target", "on");

        let would = vec![ended.display().to_string(), measure.display().to_string()];
        let rep = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                dry_run: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(swept_paths(&rep.removed, "cache"), would);
        assert!(measure.exists() && ended.exists() && dead.exists());

        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert_eq!(swept_paths(&rep.removed, "cache"), would);
        assert!(!measure.exists(), "the unused measurement target stayed");
        assert!(!ended.exists(), "the ended schedule's target stayed");
        let why: Vec<&str> = rep
            .removed
            .iter()
            .filter(|x| x.kind == "cache")
            .map(|x| x.why.as_str())
            .collect();
        assert_eq!(why, vec!["nothing built into it for 8d"; 2]);
        assert!(kept.exists(), "a dependency of a cache in use was pruned");
        assert!(!dead.exists(), "a cache in use was not pruned");
        let pruned: Vec<&CargoTargetSweep> = rep
            .cargo_target
            .iter()
            .filter(|c| c.target == live.display().to_string())
            .collect();
        assert_eq!(pruned.len(), 1, "{:?}", rep.cargo_target);
        assert_eq!((pruned[0].units, pruned[0].project.as_str()), (1, "proj"));
        // The folder nothing was built into is neither removed nor listed.
        assert!(never.exists());
        assert_eq!(held_why(&rep.held, &never), "");
    }

    /// A cache of a project the store no longer lists goes an hour after
    /// its last build, not at once: these caches are not locked for a run
    /// the way a lane is.
    #[test]
    fn side_cache_of_a_project_that_left_goes_an_hour_after_its_last_build() {
        let _serial = crate::test_helpers::serial();
        let empty = tempfile::tempdir().unwrap();
        let _roots = swap_check_work_roots(vec![empty.path().to_path_buf()]);
        let s = sweep_store();
        new_bare_repo(&s);
        let root = tempfile::tempdir().unwrap();
        let left = side_cache(&s, "measure", "left");
        built_cache(&left, "debug", root.path(), 2 * HOUR);
        let young = side_cache(&s, "check", "left/SCHED-009");
        built_cache(&young, "debug", root.path(), Duration::from_secs(60));
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert!(!left.exists());
        assert_eq!(
            swept_paths(&rep.removed, "cache"),
            vec![left.display().to_string()]
        );
        assert!(young.exists());
        assert_eq!(
            held_why(&rep.held, &young),
            "no active project of that name; removed 1h after its last build"
        );
    }

    /// `hive sweep --reclaim` typed in a session shell, whose CARGO_TARGET_DIR
    /// names its own chat lane, must see the project's landing cache as the
    /// daemon does: the cache `${CARGO_TARGET_DIR:-...}` defaults to is the
    /// project's own, pruned under its lock, never removed whole as a side
    /// cache (2026-12-11, 2.5 GB). The same dry run lists the same cache
    /// removals with the variable set as without it (TASK-252).
    #[test]
    fn reclaim_lists_the_same_cache_removals_whatever_cargo_target_dir_the_shell_has() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let empty = tempfile::tempdir().unwrap();
        let _roots = swap_check_work_roots(vec![empty.path().to_path_buf()]);
        let _temp = crate::reclaim::swap_temp_roots(vec![empty.path().to_path_buf()]);
        let s = sweep_store();
        set_setting(&s, "daemon.min_free_mb", "0");
        new_bare_repo(&s);
        let land = side_cache(&s, "land", "proj");
        let root = tempfile::tempdir().unwrap();
        built_cache(&land, "debug", root.path(), 10 * HOUR);
        // A cache no verify command names, idle as long: a side cache.
        let measure = side_cache(&s, "measure", "proj");
        built_cache(&measure, "debug", root.path(), 10 * HOUR);
        s.conn()
            .unwrap()
            .execute(
                "UPDATE projects SET verify_cmd = ? WHERE slug = 'proj'",
                params![format!(
                    "env CARGO_TARGET_DIR=${{CARGO_TARGET_DIR:-{}}} CARGO_INCREMENTAL=0 sh scripts/verify-check.sh",
                    land.display()
                )],
            )
            .unwrap();
        let caches = |out: &str| -> Vec<String> {
            out.lines()
                .filter(|l| l.contains("would sweep cache"))
                .map(|l| l.split(" (").next().unwrap_or(l).to_string())
                .collect()
        };
        let bare = {
            let _unset = hive_testutil::unsetenv("CARGO_TARGET_DIR");
            crate::test_helpers_provider::invoke_ok(&s, "sweep", "", &["--reclaim", "--dry-run"])
        };
        let lane = empty.path().join("chat-lane");
        let in_session = {
            let _set = hive_testutil::setenv("CARGO_TARGET_DIR", &lane);
            crate::test_helpers_provider::invoke_ok(&s, "sweep", "", &["--reclaim", "--dry-run"])
        };
        assert_eq!(
            caches(&bare),
            caches(&in_session),
            "{bare}\n---\n{in_session}"
        );
        assert_eq!(
            caches(&bare),
            vec![format!("reclaim: would sweep cache {}", measure.display())],
            "{bare}"
        );
        assert!(
            land.exists() && measure.exists(),
            "a dry run removes nothing"
        );
    }

    /// A measurement root on disk whose home links to the cache holds it,
    /// however old its last build; once the root is gone the cache goes.
    #[cfg(unix)]
    #[test]
    fn side_cache_a_measurement_builds_into_stays_until_its_root_is_gone() {
        let _serial = crate::test_helpers::serial();
        let empty = tempfile::tempdir().unwrap();
        let _roots = swap_check_work_roots(vec![empty.path().to_path_buf()]);
        let s = sweep_store();
        new_bare_repo(&s);
        let root = tempfile::tempdir().unwrap();
        let cache = side_cache(&s, "measure", "proj");
        built_cache(&cache, "debug", root.path(), WEEK_AND_A_DAY);
        let measuring = Path::new(&s.home)
            .join("fleet")
            .join("measure-20260918T000000Z-a11e00");
        mkdir_file(
            measuring.join(".hive-pid"),
            &format!("{}\n", std::process::id()),
        );
        let build = measuring.join("homes/1/build");
        std::fs::create_dir_all(&build).unwrap();
        unix_fs::symlink(&cache, build.join("cargo-target")).unwrap();
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert!(cache.exists(), "a measurement's target went under it");
        assert_eq!(
            held_why(&rep.held, &cache),
            "nothing built into it for 8d, but a measurement builds into it"
        );
        // A measurement that still clones has made no home, so it names no
        // target: it may link to this one within the second.
        std::fs::remove_dir_all(measuring.join("homes")).unwrap();
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(cache.exists(), "a cache went under a starting measurement");
        assert_eq!(
            held_why(&rep.held, &cache),
            "nothing built into it for 8d, but measurement measure-20260918T000000Z-a11e00 \
             has not named its target yet"
        );
        std::fs::remove_dir_all(&measuring).unwrap();
        sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(!cache.exists());
    }

    /// A scheduled check builds under the project's verify lock: while a
    /// verification holds it the cache is left, and goes on a later pass.
    #[test]
    fn side_cache_is_left_while_a_verification_of_the_project_runs() {
        let _serial = crate::test_helpers::serial();
        let empty = tempfile::tempdir().unwrap();
        let _roots = swap_check_work_roots(vec![empty.path().to_path_buf()]);
        let s = sweep_store();
        new_bare_repo(&s);
        let root = tempfile::tempdir().unwrap();
        let cache = side_cache(&s, "check", "proj/SCHED-001");
        built_cache(&cache, "debug", root.path(), WEEK_AND_A_DAY);
        let locks = Path::new(&s.home).join("locks");
        std::fs::create_dir_all(&locks).unwrap();
        let lock = locks.join("verify-proj.lock");
        symlink_lock(&std::process::id().to_string(), &lock).unwrap();
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(cache.exists());
        assert_eq!(held_why(&rep.held, &cache), "busy: verify lock held");
        // The lock is a link to its holder's pid, which is no file: ask
        // for the link itself.
        let there = |p: &Path| std::fs::symlink_metadata(p).is_ok();
        assert!(there(&lock), "the pass took a lock that is held");
        std::fs::remove_file(&lock).unwrap();
        sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(!cache.exists());
        assert!(!there(&lock), "the pass left its verify lock behind");
    }

    /// Removing a folder kills what works under it, so a cache a process
    /// has its working directory in is held instead.
    #[cfg(unix)]
    #[test]
    fn side_cache_a_process_works_in_is_held() {
        let _serial = crate::test_helpers::serial();
        let empty = tempfile::tempdir().unwrap();
        let _roots = swap_check_work_roots(vec![empty.path().to_path_buf()]);
        let s = sweep_store();
        new_bare_repo(&s);
        let root = tempfile::tempdir().unwrap();
        let cache = side_cache(&s, "check", "proj/SCHED-001");
        built_cache(&cache, "debug", root.path(), WEEK_AND_A_DAY);
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("60")
            .current_dir(&cache)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        let _ = child.kill();
        let _ = child.wait();
        assert!(cache.exists(), "a cache went under a process working in it");
        let why = held_why(&rep.held, &cache);
        assert!(
            why.starts_with("nothing built into it for 8d, but ") && why.ends_with(" works in it"),
            "{why}"
        );
    }

    /// TASK-253: a `next dev` whose folder was renamed into `work/.trash`
    /// works there unseen by every sweep of its old path. The periodic pass
    /// ends it and says so in its report line; a dry run only names it, and
    /// a process working anywhere else is never touched.
    #[cfg(unix)]
    #[test]
    fn the_sweep_ends_what_still_works_in_the_trash() {
        let _serial = crate::test_helpers::serial();
        let empty = tempfile::tempdir().unwrap();
        let _roots = swap_check_work_roots(vec![empty.path().to_path_buf()]);
        let s = sweep_store();
        new_bare_repo(&s);
        let trashed = Path::new(&s.home)
            .join(crate::retention::TRASH_DIR)
            .join("job-20261127T191347Z-4e01cb.tmp-1a2b-3c4d/before/web/hub");
        std::fs::create_dir_all(&trashed).unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let spawn = |dir: &Path| {
            let mut cmd = std::process::Command::new("/bin/sh");
            cmd.arg("-c")
                .arg("exec sleep 300")
                .current_dir(dir)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            crate::proc::own_process_group(&mut cmd);
            cmd.spawn().unwrap()
        };
        let mut straggler = spawn(&trashed);
        let mut bystander = spawn(elsewhere.path());
        let pid = straggler.id() as i32;
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !crate::proc::processes_under(&trashed)
            .iter()
            .any(|p| p.pid == pid)
        {
            assert!(
                std::time::Instant::now() < deadline,
                "the process never showed under the trash"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let dry = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                dry_run: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(dry.stragglers.len(), 1, "{:?}", dry.stragglers);
        assert!(straggler.try_wait().unwrap().is_none(), "a dry run killed");
        let lines = sweep_lines(Some(dry));
        assert!(
            lines.iter().any(|l| l
                .starts_with("would kill 1 straggler process(es) still working in work/.trash")),
            "{lines:?}"
        );

        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert_eq!(rep.stragglers.len(), 1, "{:?}", rep.stragglers);
        assert!(
            rep.stragglers[0].starts_with(&format!("pid {pid} ")),
            "{:?}",
            rep.stragglers
        );
        let status = straggler.wait().unwrap();
        assert!(!status.success(), "it ended on its own: {status:?}");
        assert!(
            bystander.try_wait().unwrap().is_none(),
            "a process outside the trash died"
        );
        let lines = sweep_lines(Some(rep.clone()));
        assert!(
            lines.iter().any(|l| l
                .starts_with("killed 1 straggler process(es) still working in work/.trash: ")
                && l.contains(&format!("pid {pid} "))),
            "{lines:?}"
        );
        record_sweep(&s, Some(rep), TEST_NOW.into(), "hive".into());
        let detail: String = s
            .conn()
            .unwrap()
            .query_row(
                "SELECT detail FROM events WHERE action = 'daemon.sweep' ORDER BY seq DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let detail: serde_json::Value = serde_json::from_str(&detail).unwrap();
        assert_eq!(detail["killed"], 1, "{detail}");

        let again = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(again.stragglers.is_empty(), "{:?}", again.stragglers);
        let _ = bystander.kill();
        let _ = bystander.wait();
    }

    /// The target a project's verify command names is the project's own:
    /// pruned by the Cargo-target stage, never removed whole by this one,
    /// however long nothing was built into it.
    #[test]
    fn the_target_a_verify_command_names_is_not_removed_whole() {
        let _serial = crate::test_helpers::serial();
        let empty = tempfile::tempdir().unwrap();
        let _roots = swap_check_work_roots(vec![empty.path().to_path_buf()]);
        let s = sweep_store();
        new_bare_repo(&s);
        let root = tempfile::tempdir().unwrap();
        let land = side_cache(&s, "land", "proj");
        point_project_at_target(&s, &root.path().join("project"), &land);
        let unit = built_cache(&land, "verify-check/debug", root.path(), WEEK_AND_A_DAY);
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert!(swept_paths(&rep.removed, "cache").is_empty(), "{rep:?}");
        assert!(unit.exists());
    }

    #[test]
    fn sweep_landing_worktree() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let (_, root) = new_bare_repo(&s);
        let work = Path::new(&s.home).join("work");
        std::fs::create_dir_all(&work).unwrap();
        let dead = work.join("land-proj-99999999");
        let alive = work.join(format!("land-proj-{}", std::process::id()));
        run(
            &root,
            &[
                "git",
                "worktree",
                "add",
                "-q",
                "--detach",
                dead.to_str().unwrap(),
                "HEAD",
            ],
        );
        run(
            &root,
            &[
                "git",
                "worktree",
                "add",
                "-q",
                "--detach",
                alive.to_str().unwrap(),
                "HEAD",
            ],
        );
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert!(!crate::util::file_exists(&dead.display().to_string()));
        assert!(crate::util::file_exists(&alive.display().to_string()));
        assert_eq!(
            swept_paths(&rep.removed, "worktree"),
            vec![dead.display().to_string()]
        );
        assert!(held_why(&rep.held, &alive).contains("still running"));
        let list = run(&root, &["git", "worktree", "list", "--porcelain"]);
        assert!(
            !list.contains(dead.to_str().unwrap()) && !list.contains("prunable"),
            "{list}"
        );
        assert!(list.contains(alive.to_str().unwrap()), "{list}");
    }

    #[test]
    fn sweep_script_worktree() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let (_, root) = new_bare_repo(&s);
        crate::test_helpers::join(&s, "aurora");
        let automations = Path::new(&root).join(".hive/automations");
        std::fs::create_dir_all(&automations).unwrap();
        std::fs::write(automations.join("check.sh"), "exit 0\n").unwrap();
        run(&root, &["git", "add", "-A"]);
        run(&root, &["git", "commit", "-q", "-m", "check"]);
        let sc = hive_tasks::schedules::add(
            &s,
            hive_tasks::schedules::ScheduleInput {
                project: "proj".into(),
                title: "Check".into(),
                kind: "check".into(),
                script: ".hive/automations/check.sh".into(),
                tier: 1,
                every: "1h".into(),
                author: "aurora".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let work = Path::new(&s.home).join("work");
        std::fs::create_dir_all(&work).unwrap();
        let dead = work.join(format!("sched-{}-99999999", sc.id));
        let alive = work.join(format!("sched-{}-{}", sc.id, std::process::id()));
        for wt in [&dead, &alive] {
            run(
                &root,
                &[
                    "git",
                    "worktree",
                    "add",
                    "-q",
                    "--detach",
                    wt.to_str().unwrap(),
                    "HEAD",
                ],
            );
        }
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert!(!crate::util::file_exists(&dead.display().to_string()));
        assert!(crate::util::file_exists(&alive.display().to_string()));
        assert_eq!(
            swept_paths(&rep.removed, "worktree"),
            vec![dead.display().to_string()]
        );
        let swept = rep.removed.iter().find(|x| x.kind == "worktree").unwrap();
        assert!(
            swept
                .why
                .contains("SCHED-001 script run by pid 99999999 is gone"),
            "{:?}",
            rep.removed
        );
        assert_eq!(swept.project, "proj");
        assert!(held_why(&rep.held, &alive).contains("still running"));
        let list = run(&root, &["git", "worktree", "list", "--porcelain"]);
        assert!(
            !list.contains(dead.to_str().unwrap()) && !list.contains("prunable"),
            "{list}"
        );
    }

    #[test]
    fn sweep_measurement_roots() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let fleet = Path::new(&s.home).join("fleet");
        std::fs::create_dir_all(&fleet).unwrap();
        let dead = fleet.join("measure-20260918T000000Z-dead00");
        let alive = fleet.join("measure-20260918T000000Z-a11e00");
        let orphan = fleet.join("measure-20260918T000000Z-000000");
        let other = fleet.join("fleet-20260918T000000Z-000000");
        mkdir_file(dead.join(".hive-pid"), "99999999\n");
        mkdir_file(dead.join("1").join("README.md"), "clone");
        mkdir_file(
            alive.join(".hive-pid"),
            &format!("{}\n", std::process::id()),
        );
        mkdir_file(
            orphan.join("1").join("README.md"),
            "clone without a pid file",
        );
        mkdir_file(
            other.join("1").join("README.md"),
            "a prepared fleet, not a measurement",
        );
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert!(!crate::util::file_exists(&dead.display().to_string()));
        assert!(!crate::util::file_exists(&orphan.display().to_string()));
        assert!(crate::util::file_exists(&alive.display().to_string()));
        assert!(crate::util::file_exists(&other.display().to_string()));
        assert_eq!(
            swept_paths(&rep.removed, "measure"),
            vec![orphan.display().to_string(), dead.display().to_string()]
        );
        let why: Vec<&str> = rep
            .removed
            .iter()
            .filter(|x| x.kind == "measure")
            .map(|x| x.why.as_str())
            .collect();
        assert_eq!(
            why,
            vec![
                "no measurement owns it",
                "measurement by pid 99999999 is gone"
            ]
        );
        assert!(held_why(&rep.held, &alive).contains("still running"));
        let lines = sweep_lines(Some(rep));
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("swept measure ") && l.contains("pid 99999999 is gone")),
            "{lines:?}"
        );
    }

    #[test]
    fn sweep_cancels_open_jobs_of_removed_projects() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let (_, _root) = new_bare_repo(&s);
        {
            let conn = s.conn().unwrap();
            conn.execute(
                "INSERT INTO projects (slug, name, path, status, added_at, added_by, last_seen, default_branch) VALUES ('gone', 'Gone', '/nonexistent/gone', 'inactive', ?, 'human', ?, 'main')",
                params![TEST_NOW, TEST_NOW],
            )
            .unwrap();
            for (id, project, status) in [
                ("job-gone-queued", "gone", "queued"),
                ("job-gone-blocked", "gone", "blocked"),
                ("job-gone-done", "gone", "done"),
                ("job-live-queued", "proj", "queued"),
            ] {
                conn.execute(
                    "INSERT INTO jobs (id, project, kind, title, brief, source, status, created_at, created_by) VALUES (?, ?, 'task', ?, '', 'manual', ?, ?, 'human')",
                    params![id, project, id, status, TEST_NOW],
                )
                .unwrap();
            }
        }
        let status = |id: &str| -> String {
            crate::util::must_one(
                &s.conn().unwrap(),
                "SELECT status FROM jobs WHERE id = ?",
                &[&id],
            )
            .str("status")
        };
        let dry = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                dry_run: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            swept_paths(&dry.removed, "job"),
            vec![
                "job-gone-blocked".to_string(),
                "job-gone-queued".to_string()
            ]
        );
        assert_eq!(
            status("job-gone-queued"),
            "queued",
            "dry run cancels nothing"
        );
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert_eq!(status("job-gone-queued"), "cancelled");
        assert_eq!(status("job-gone-blocked"), "cancelled");
        assert_eq!(status("job-gone-done"), "done");
        assert_eq!(status("job-live-queued"), "queued");
        assert_eq!(
            crate::util::must_one(
                &s.conn().unwrap(),
                "SELECT result FROM jobs WHERE id = 'job-gone-queued'",
                &[],
            )
            .str("result"),
            "cancelled: project gone was removed"
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'job.cancelled' AND subject LIKE 'job-gone-%'",
                &[]
            ),
            2
        );
        let lines = sweep_lines(Some(rep));
        assert!(
            lines
                .iter()
                .any(|l| l == "swept job job-gone-queued (project gone was removed)"),
            "{lines:?}"
        );
    }

    #[test]
    fn a_huge_day_setting_keeps_everything_instead_of_overflowing() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        for key in ["daemon.transcript_keep_days", "daemon.sweep_keep_days"] {
            set_setting(&s, key, "9223372036854775807");
        }
        let w = Sweeper::new(&s, TEST_NOW.into(), SweepOpts::default(), Vec::new());
        assert_eq!(w.transcripts, Duration::from_secs(u64::MAX));
        assert_eq!(w.keep, Duration::from_secs(u64::MAX));
    }

    #[test]
    fn sweep_harness_transcripts() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        set_setting(&s, "daemon.transcript_keep_days", "30");
        let old_end = crate::util::plus_minutes(TEST_NOW, -(31.0 * 24.0 * 60.0));
        let fresh_end = crate::util::plus_minutes(TEST_NOW, -(29.0 * 24.0 * 60.0));
        {
            let conn = s.conn().unwrap();
            for (id, status, ended) in [
                ("hs-old", "submitted", old_end.as_str()),
                ("hs-fresh", "submitted", fresh_end.as_str()),
                ("hs-live", "running", ""),
            ] {
                conn.execute(
                    "INSERT INTO harness_sessions (id, status, started_at, updated_at, ended_at, steps) VALUES (?, ?, ?, ?, ?, 2)",
                    params![id, status, old_end, TEST_NOW, ended],
                )
                .unwrap();
                for n in 1..=2 {
                    conn.execute(
                        "INSERT INTO harness_steps (session_id, n, at, kind, content, command) VALUES (?, ?, ?, 'tool', 'twelve bytes', 'ls')",
                        params![id, n, TEST_NOW],
                    )
                    .unwrap();
                }
            }
        }
        let steps = |id: &str| {
            count(
                &s,
                "SELECT COUNT(*) AS n FROM harness_steps WHERE session_id = ?",
                &[&id],
            )
        };
        let dry = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                dry_run: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(steps("hs-old"), 2, "dry run removes nothing");
        assert_eq!(
            swept_paths(&dry.removed, "transcript"),
            vec!["2 harness steps of 1 session".to_string()]
        );
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert_eq!(steps("hs-old"), 0);
        assert_eq!(steps("hs-fresh"), 2);
        assert_eq!(steps("hs-live"), 2);
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM harness_sessions WHERE id = 'hs-old' AND steps = 2",
                &[]
            ),
            1,
            "the session row keeps its counts"
        );
        let item = rep.removed.iter().find(|x| x.kind == "transcript").unwrap();
        assert_eq!(item.why, "ended more than 30d ago");
        assert_eq!(item.bytes, 2 * ("twelve bytes".len() + "ls".len()) as i64);
        let lines = sweep_lines(Some(rep));
        assert!(
            lines.iter().any(|l| l
                == "swept transcript 2 harness steps of 1 session (ended more than 30d ago, 28 B)"),
            "{lines:?}"
        );
        let again = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(swept_paths(&again.removed, "transcript").is_empty());
    }

    #[test]
    fn sweep_worker_briefs() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        new_bare_repo(&s);
        set_setting(&s, "daemon.sweep_keep_days", "30");
        let old = crate::util::plus_minutes(TEST_NOW, -(31.0 * 24.0 * 60.0));
        let fresh = crate::util::plus_minutes(TEST_NOW, -(29.0 * 24.0 * 60.0));
        let done_old = sweep_job(&s, "done", "");
        let done_fresh = sweep_job(&s, "done", "");
        let leased = sweep_job(&s, "leased", "");
        let requeued = sweep_job(&s, "queued", "");
        let runs = [
            (
                sweep_run(&s, &done_old, "done"),
                &done_old,
                old.as_str(),
                old.as_str(),
            ),
            (
                sweep_run(&s, &done_fresh, "done"),
                &done_fresh,
                fresh.as_str(),
                fresh.as_str(),
            ),
            (sweep_run(&s, &leased, "running"), &leased, "", old.as_str()),
            (
                sweep_run(&s, &requeued, "failed"),
                &requeued,
                old.as_str(),
                old.as_str(),
            ),
        ];
        {
            let conn = s.conn().unwrap();
            for (run, job, finished, at) in &runs {
                conn.execute(
                    "UPDATE runs SET finished_at = ? WHERE id = ?",
                    params![finished, run],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO briefs (run_id, job_id, agent, text, at) VALUES (?, ?, 'w', 'ten chars!', ?)",
                    params![run, job, at],
                )
                .unwrap();
            }
        }
        let briefs = || {
            let conn = s.conn().unwrap();
            crate::util::must_rows(&conn, "SELECT run_id FROM briefs ORDER BY run_id", &[])
                .into_iter()
                .map(|r| r.str("run_id"))
                .collect::<Vec<_>>()
        };
        let mut all: Vec<String> = runs.iter().map(|(run, ..)| run.clone()).collect();
        all.sort();
        let dry = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                dry_run: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(briefs(), all, "dry run removes nothing");
        assert_eq!(
            swept_paths(&dry.removed, "brief"),
            vec!["1 worker brief".to_string()]
        );
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        let mut kept: Vec<String> = runs[1..].iter().map(|(run, ..)| run.clone()).collect();
        kept.sort();
        assert_eq!(
            briefs(),
            kept,
            "a recent brief, a running run's and an unfinished job's stay"
        );
        assert_eq!(
            count(&s, "SELECT COUNT(*) AS n FROM runs", &[]),
            4,
            "the run rows stay"
        );
        let item = rep.removed.iter().find(|x| x.kind == "brief").unwrap();
        assert_eq!(item.why, "run finished more than 30d ago");
        assert_eq!(item.bytes, "ten chars!".len() as i64);
        let lines = sweep_lines(Some(rep.clone()));
        assert!(
            lines
                .iter()
                .any(|l| l == "swept brief 1 worker brief (run finished more than 30d ago, 10 B)"),
            "{lines:?}"
        );
        record_sweep(&s, Some(rep), TEST_NOW.into(), "daemon".into());
        assert_eq!(
            count(
                &s,
                "SELECT json_extract(value, '$.removed.brief') AS n FROM meta WHERE key = 'hygiene'",
                &[]
            ),
            1,
            "the hygiene note counts the brief"
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM meta, json_each(meta.value, '$.items.removed') \
                 WHERE meta.key = 'hygiene' AND json_extract(json_each.value, '$.kind') = 'brief' \
                 AND json_extract(json_each.value, '$.path') = '1 worker brief'",
                &[]
            ),
            1,
            "the hygiene note lists the brief item"
        );
        let again = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(swept_paths(&again.removed, "brief").is_empty());
    }

    #[test]
    fn sweep_stray_worktrees() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let (_, root) = new_bare_repo(&s);
        let dir = Path::new(&s.home).join("worktrees");
        let plain = dir.join("proj");
        mkdir_file(plain.join("leftover.txt"), "x");
        let forgotten = dir.join("proj-forgotten");
        mkdir_file(
            forgotten.join(".git"),
            &format!(
                "gitdir: {}\n",
                Path::new(&root).join(".git/worktrees/gone").display()
            ),
        );
        let live = dir.join("proj-live");
        run(
            &root,
            &[
                "git",
                "worktree",
                "add",
                "-q",
                "--detach",
                live.to_str().unwrap(),
                "HEAD",
            ],
        );
        let nested = dir.join("nested");
        run(
            &root,
            &[
                "git",
                "worktree",
                "add",
                "-q",
                "--detach",
                nested.join("one").to_str().unwrap(),
                "HEAD",
            ],
        );
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        run(&repo, &["git", "init", "-q"]);
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        for p in [&plain, &forgotten] {
            assert!(
                !crate::util::file_exists(&p.display().to_string()),
                "{p:?} still there"
            );
        }
        for p in [&live, &nested, &repo] {
            assert!(
                crate::util::file_exists(&p.display().to_string()),
                "{p:?} removed"
            );
        }
        assert!(held_why(&rep.held, &live).contains("git still lists"));
        assert!(held_why(&rep.held, &nested).contains("git still lists"));
        assert!(held_why(&rep.held, &repo).contains("repository of its own"));
    }

    #[test]
    fn parse_worktree_porcelain() {
        let text = "worktree /repo\nHEAD 1111\nbranch refs/heads/main\n\nworktree /wt/a\nHEAD 2222\nbranch refs/heads/fleet/a\nlocked busy\n\nworktree /wt/b\nHEAD 3333\ndetached\nprunable gitdir file points to non-existent location\n\nworktree /wt/c\nHEAD 4444\nbranch refs/heads/c\nlocked\n";
        let got = parse_worktrees(text);
        assert_eq!(got.len(), 4);
        assert_eq!(
            (got[0].path.as_str(), got[0].branch.as_str()),
            ("/repo", "main")
        );
        assert_eq!(got[1].locked.as_deref(), Some("busy"));
        assert_eq!(got[1].branch, "fleet/a");
        assert!(got[2].detached && got[2].prunable && got[2].branch.is_empty());
        assert_eq!(got[2].head, "3333");
        assert_eq!(got[3].locked.as_deref(), Some(""));
        assert!(parse_worktrees("").is_empty());
    }

    #[test]
    fn sweep_project_worktrees() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let (_, root) = new_bare_repo(&s);
        let wt = Path::new(&root).parent().unwrap().join("wt");
        let add = |name: &str, branch: Option<&str>| -> String {
            let path = wt.join(name).display().to_string();
            let mut argv = vec!["git", "worktree", "add", "-q"];
            match branch {
                Some(b) => argv.extend(["-b", b]),
                None => argv.push("--detach"),
            }
            argv.extend([path.as_str(), "main"]);
            run(&root, &argv);
            path
        };
        let commit = |path: &str, name: &str| {
            mkdir_file(Path::new(path).join(format!("{name}.txt")), name);
            run(path, &["git", "add", "-A"]);
            run(
                path,
                &["git", "commit", "-q", "-m", &format!("work on {name}")],
            );
        };
        let merged = add("merged", Some("agent/merged"));
        let ahead = add("ahead", Some("agent/ahead"));
        commit(&ahead, "ahead");
        let dirty = add("dirty", Some("agent/dirty"));
        mkdir_file(Path::new(&dirty).join("notes.md"), "not committed");
        let locked = add("locked", Some("agent/locked"));
        run(
            &root,
            &["git", "worktree", "lock", "--reason", "busy", &locked],
        );
        let detached = add("detached", None);
        commit(&detached, "detached");
        let detached_tip = run(&detached, &["git", "rev-parse", "HEAD"])
            .trim()
            .to_string();
        let pending = sweep_job(&s, "done", "");
        s.conn()
            .unwrap()
            .execute(
                "UPDATE jobs SET branch = ? WHERE id = ?",
                params![format!("hive/w/{pending}"), pending],
            )
            .unwrap();
        let waiting = add("waiting", Some(&format!("hive/w/{pending}")));
        let other = add("other", Some("other"));
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug, name, path, status, added_at, added_by, last_seen, default_branch) VALUES ('other', 'Other', ?, 'inactive', ?, 'human', ?, 'main')",
                params![other, TEST_NOW, TEST_NOW],
            )
            .unwrap();
        let land = Path::new(&s.home)
            .join("work")
            .join(format!("land-proj-{}", std::process::id()));
        std::fs::create_dir_all(land.parent().unwrap()).unwrap();
        run(
            &root,
            &[
                "git",
                "worktree",
                "add",
                "-q",
                "--detach",
                land.to_str().unwrap(),
                "main",
            ],
        );

        let rep = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                actor: "daemon".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        for gone in [&merged, &ahead, &detached] {
            assert!(!crate::util::file_exists(gone), "{gone} still there");
        }
        for kept in [&dirty, &locked, &waiting, &other] {
            assert!(crate::util::file_exists(kept), "{kept} removed");
        }
        assert!(crate::util::file_exists(&land.display().to_string()));
        let mut removed = swept_paths(&rep.removed, "worktree");
        removed.sort();
        let mut want = vec![merged.clone(), ahead.clone(), detached.clone()];
        want.sort();
        assert_eq!(removed, want);
        let why = |path: &str| {
            rep.removed
                .iter()
                .find(|x| x.path == path)
                .map(|x| x.why.clone())
                .unwrap_or_default()
        };
        assert!(
            why(&merged).contains("every commit is on main")
                && why(&merged).contains("branch agent/merged goes with it"),
            "{}",
            why(&merged)
        );
        assert!(
            why(&ahead).contains("branch agent/ahead keeps its 1 commit not on main"),
            "{}",
            why(&ahead)
        );
        let patch = Path::new(&s.home)
            .join("patches/proj")
            .join(format!("{detached_tip}.patch"));
        assert!(
            why(&detached).contains(&format!("saved at {}", patch.display())),
            "{}",
            why(&detached)
        );
        assert!(
            std::fs::read_to_string(&patch)
                .unwrap()
                .contains("work on detached")
        );
        assert!(
            rep.removed
                .iter()
                .all(|x| x.kind != "worktree" || x.bytes > 0)
        );
        assert!(held_why(&rep.held, &dirty).contains("1 uncommitted change"));
        assert!(held_why(&rep.held, &locked).contains("locked (busy)"));
        assert!(held_why(&rep.held, &waiting).contains("waiting to land"));
        assert!(held_why(&rep.held, &land).contains("still running"));
        assert!(
            !rep.held.iter().any(|x| x.path == other),
            "a project checkout was considered: {:?}",
            rep.held
        );
        let branches = run(
            &root,
            &[
                "git",
                "for-each-ref",
                "--format=%(refname:short)",
                "refs/heads/",
            ],
        );
        assert!(
            !branches.contains("agent/merged\n"),
            "merged branch kept: {branches}"
        );
        for kept in [
            "agent/ahead",
            "agent/dirty",
            "agent/locked",
            "other",
            "main",
        ] {
            assert!(
                branches.contains(&format!("{kept}\n")),
                "{kept} lost: {branches}"
            );
        }
        assert_eq!(
            run(&root, &["git", "rev-list", "--count", "main..agent/ahead"]).trim(),
            "1"
        );
        let list = run(&root, &["git", "worktree", "list", "--porcelain"]);
        assert!(
            !list.contains(&merged) && !list.contains(&ahead) && !list.contains("prunable"),
            "{list}"
        );
        assert_eq!(
            count(
                &s,
                "SELECT count(*) AS n FROM events WHERE action = 'worktree.swept'",
                &[]
            ),
            3
        );
        assert_eq!(
            count(
                &s,
                "SELECT count(*) AS n FROM events WHERE action = 'land.swept' AND subject = 'agent/merged'",
                &[]
            ),
            1
        );
        let lines = sweep_lines(Some(rep));
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("swept worktree ") && l.contains("every commit is on main")),
            "{lines:?}"
        );
    }

    #[test]
    fn sweep_chat_worktrees_of_long_closed_conversations() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let (_, root) = new_bare_repo(&s);
        let chat = Path::new(&s.home).join("work").join("chat");
        // A conversation as the hub makes it: a worktree of the project on
        // hive/chat-<id> under work/chat/<id>/proj, artifacts and
        // attachments beside it; `updated` is when its status last moved.
        let seed = |id: &str, status: &str, updated: &str| -> String {
            let dir = chat.join(id);
            mkdir_file(dir.join("artifacts").join("shot.png"), "png");
            mkdir_file(dir.join("attachments").join("spec.txt"), "spec");
            let wt = dir.join("proj").display().to_string();
            let branch = format!("hive/chat-{id}");
            run(
                &root,
                &["git", "worktree", "add", "-q", "-b", &branch, &wt, "main"],
            );
            s.chat_create(&hive_store::Conversation {
                id: id.into(),
                title: id.into(),
                project: "proj".into(),
                cwd: wt.clone(),
                branch,
                status: status.into(),
                ..Default::default()
            })
            .unwrap();
            s.conn()
                .unwrap()
                .execute(
                    "UPDATE conversations SET updated_at = ?1, last_at = ?1 WHERE id = ?2",
                    params![updated, id],
                )
                .unwrap();
            wt
        };
        let old = "2026-09-01T10:00:00Z";
        let gone = seed("chat-old-closed", "closed", old);
        let archived = seed("chat-old-archived", "archived", old);
        let dirty = seed("chat-old-dirty", "closed", old);
        mkdir_file(Path::new(&dirty).join("notes.md"), "not committed");
        let unlanded = seed("chat-old-unlanded", "closed", old);
        mkdir_file(Path::new(&unlanded).join("work.txt"), "work");
        run(&unlanded, &["git", "add", "-A"]);
        run(&unlanded, &["git", "commit", "-q", "-m", "unlanded work"]);
        let archived_unlanded = seed("chat-old-archived-unlanded", "archived", old);
        mkdir_file(Path::new(&archived_unlanded).join("work.txt"), "work");
        run(&archived_unlanded, &["git", "add", "-A"]);
        run(
            &archived_unlanded,
            &["git", "commit", "-q", "-m", "archived work"],
        );
        let recent = seed("chat-recent", "closed", "2026-09-05T10:00:00Z");
        let open = seed("chat-old-idle", "idle", old);
        let tip = run(&root, &["git", "rev-parse", "hive/chat-chat-old-closed"]);

        // The owner's window decides: five days closed is inside a week, and
        // zero keeps every conversation checkout, also under the disk floor.
        for keep in ["7", "0"] {
            set_setting(&s, "daemon.chat_worktree_keep_days", keep);
            let rep = sweep(
                &s,
                project_rows(&s),
                TEST_NOW.into(),
                SweepOpts {
                    actor: "daemon".into(),
                    pressure: keep == "0",
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(
                swept_paths(&rep.removed, "worktree").is_empty(),
                "keep {keep}: {:?}",
                rep.removed
            );
            assert!(crate::util::file_exists(&gone), "keep {keep} removed it");
        }
        set_setting(&s, "daemon.chat_worktree_keep_days", "3");

        let dry = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                dry_run: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(crate::util::file_exists(&gone), "a dry run removes nothing");

        let rep = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                actor: "daemon".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        let mut removed = swept_paths(&rep.removed, "worktree");
        removed.sort();
        let mut want = vec![gone.clone(), archived.clone(), archived_unlanded.clone()];
        want.sort();
        assert_eq!(removed, want);
        let mut planned = swept_paths(&dry.removed, "worktree");
        planned.sort();
        assert_eq!(planned, want, "the dry run names what the sweep takes");
        for kept in [&dirty, &unlanded, &recent, &open] {
            assert!(crate::util::file_exists(kept), "{kept} removed");
        }
        assert!(held_why(&rep.held, &dirty).contains("1 uncommitted change"));
        // Commits not on main stay on the kept branch: nothing is lost.
        assert!(
            run(
                &root,
                &["git", "log", "--format=%s", "hive/chat-chat-old-unlanded"]
            )
            .contains("unlanded work")
        );
        assert!(swept_paths(&rep.removed, "branch").is_empty());
        // Only the checkout goes: the branch, the artifacts and the
        // attachments stay, and git forgets the worktree.
        assert!(!Path::new(&gone).exists());
        assert_eq!(
            run(&root, &["git", "rev-parse", "hive/chat-chat-old-closed"]),
            tip
        );
        let dir = chat.join("chat-old-closed");
        assert!(dir.join("artifacts").join("shot.png").is_file());
        assert!(dir.join("attachments").join("spec.txt").is_file());
        assert!(!run(&root, &["git", "worktree", "list"]).contains(&gone));
        let row = s.chat_get("chat-old-closed").unwrap().unwrap();
        assert_eq!((row.cwd.as_str(), row.branch.as_str()), ("", ""));
        assert_eq!(row.project, "proj");

        // The owner writes again: the worktree comes back from the branch.
        let back =
            hive_harness::conversation::attach_workspace(&s, &s.home, "chat-old-closed", "proj")
                .unwrap();
        assert!(back.created);
        assert_eq!(back.cwd, gone);
        assert_eq!(back.branch, "hive/chat-chat-old-closed");
        assert_eq!(run(&gone, &["git", "rev-parse", "HEAD"]), tip);
    }

    /// A hub session as the hub makes it, `status` since `at`: a worktree of
    /// the project on hive/chat-<id> under work/chat/<id>/proj (or `cwd`,
    /// when it shares another's), and its folders beside it.
    fn chat_session(
        s: &hive_store::Store,
        root: &str,
        id: &str,
        status: &str,
        at: &str,
        cwd: Option<&str>,
    ) -> String {
        let dir = Path::new(&s.home).join("work").join("chat").join(id);
        mkdir_file(dir.join("artifacts").join("shot.png"), "png");
        mkdir_file(dir.join("attachments").join("spec.txt"), "spec");
        let (wt, branch) = match cwd {
            Some(cwd) => (
                cwd.to_string(),
                run(cwd, &["git", "rev-parse", "--abbrev-ref", "HEAD"]),
            ),
            None => {
                let wt = dir.join("proj").display().to_string();
                let branch = format!("hive/chat-{id}");
                run(
                    root,
                    &["git", "worktree", "add", "-q", "-b", &branch, &wt, "main"],
                );
                (wt, branch)
            }
        };
        s.chat_create(&hive_store::Conversation {
            id: id.into(),
            title: id.into(),
            project: "proj".into(),
            cwd: wt.clone(),
            branch,
            status: status.into(),
            ..Default::default()
        })
        .unwrap();
        s.conn()
            .unwrap()
            .execute(
                "UPDATE conversations SET updated_at = ?1, last_at = ?1 WHERE id = ?2",
                params![at, id],
            )
            .unwrap();
        wt
    }

    #[test]
    fn sweep_chat_temp_folders_of_closed_sessions() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let chat = Path::new(&s.home).join("work").join("chat");
        // Sessions without a project: a temp folder each (their TMPDIR) and
        // the folders that stay.
        let seed = |id: &str, status: &str, at: &str| -> PathBuf {
            let dir = chat.join(id);
            mkdir_file(dir.join("tmp").join("build").join("obj.o"), "object");
            mkdir_file(dir.join("artifacts").join("shot.png"), "png");
            mkdir_file(dir.join("attachments").join("spec.txt"), "spec");
            mkdir_file(dir.join("scratch").join("notes.md"), "the session's work");
            s.chat_create(&hive_store::Conversation {
                id: id.into(),
                title: id.into(),
                cwd: dir.join("scratch").display().to_string(),
                status: status.into(),
                ..Default::default()
            })
            .unwrap();
            s.conn()
                .unwrap()
                .execute(
                    "UPDATE conversations SET updated_at = ?1, last_at = ?1 WHERE id = ?2",
                    params![at, id],
                )
                .unwrap();
            dir
        };
        let old = seed("chat-closed-old", "closed", "2026-09-04T10:00:00Z");
        let archived = seed("chat-archived-old", "archived", "2026-09-04T10:00:00Z");
        let recent = seed("chat-closed-recent", "closed", "2026-09-06T07:00:00Z");
        let idle = seed("chat-idle", "idle", "2026-09-01T10:00:00Z");
        let running = seed("chat-running", "running", "2026-09-01T10:00:00Z");
        // A folder no session row names is not the sweep's.
        mkdir_file(chat.join("chat-unknown").join("tmp").join("x"), "x");

        // `hive sweep --dry-run --held` names what would go and what stays, and why.
        let out =
            crate::test_helpers_provider::invoke_ok(&s, "sweep", "", &["--dry-run", "--held"]);
        let tmp = |d: &PathBuf| d.join("tmp").display().to_string();
        for d in [&old, &archived] {
            assert!(
                out.lines().any(|l| l.starts_with("would sweep temp ")
                    && l.contains(&tmp(d))
                    && l.contains("artifacts, attachments and branch stay")),
                "{out}"
            );
        }
        assert!(
            out.lines().any(|l| l
                == format!(
                    "held temp {} (session chat-closed-recent closed 3h ago; its temp folder goes after 24h)",
                    tmp(&recent)
                )),
            "{out}"
        );
        for (d, status) in [(&idle, "idle"), (&running, "running")] {
            assert!(
                out.lines().any(|l| l
                    == format!(
                        "held temp {} (session {} is {status}: its commands work in it)",
                        tmp(d),
                        d.file_name().unwrap().to_string_lossy()
                    )),
                "{out}"
            );
        }
        assert!(!out.contains("chat-unknown"), "{out}");
        assert!(old.join("tmp").is_dir(), "a dry run removes nothing");

        let rep = sweep(&s, Vec::new(), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        let mut gone = swept_paths(&rep.removed, "temp");
        gone.sort();
        assert_eq!(gone, vec![tmp(&archived), tmp(&old)]);
        for d in [&old, &archived] {
            assert!(!d.join("tmp").exists());
            assert!(d.join("artifacts").join("shot.png").is_file());
            assert!(d.join("attachments").join("spec.txt").is_file());
            assert!(d.join("scratch").join("notes.md").is_file());
        }
        assert_eq!(
            s.chat_get("chat-closed-old").unwrap().unwrap().status,
            "closed"
        );
        for d in [&recent, &idle, &running] {
            assert!(d.join("tmp").join("build").join("obj.o").is_file());
        }
        assert!(chat.join("chat-unknown").join("tmp").is_dir());

        // Under the disk floor an hour closed is enough; a session at work
        // keeps its temp folder all the same.
        let rep = sweep(
            &s,
            Vec::new(),
            TEST_NOW.into(),
            SweepOpts {
                pressure: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert_eq!(swept_paths(&rep.removed, "temp"), vec![tmp(&recent)]);
        assert!(idle.join("tmp").is_dir());
        assert!(running.join("tmp").is_dir());
    }

    #[test]
    fn sweep_leaves_a_closed_sessions_temp_that_holds_only_the_op_helper_folder() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let chat = Path::new(&s.home).join("work").join("chat");
        let seed = |id: &str| -> PathBuf {
            let dir = chat.join(id);
            std::fs::create_dir_all(dir.join("tmp")).unwrap();
            s.chat_create(&hive_store::Conversation {
                id: id.into(),
                title: id.into(),
                status: "closed".into(),
                ..Default::default()
            })
            .unwrap();
            s.conn()
                .unwrap()
                .execute(
                    "UPDATE conversations SET updated_at = ?1, last_at = ?1 WHERE id = ?2",
                    params!["2026-09-04T10:00:00Z", id],
                )
                .unwrap();
            dir.join("tmp")
        };
        // Only the helper's empty folder: the op daemon makes it again, so
        // the sweep leaves it and says why under --held.
        let helper = seed("chat-op-only");
        std::fs::create_dir_all(helper.join("com.agilebits.op.502")).unwrap();
        // The helper's folder beside a build: the build goes, folder and all.
        let build = seed("chat-op-and-build");
        std::fs::create_dir_all(build.join("com.agilebits.op.502")).unwrap();
        mkdir_file(build.join("build").join("obj.o"), "object");
        // A helper folder with something in it is not the empty one op remakes.
        let full = seed("chat-op-full");
        mkdir_file(full.join("com.agilebits.op.502").join("cache"), "x");
        // An empty temp folder is still swept.
        let empty = seed("chat-empty");

        let out =
            crate::test_helpers_provider::invoke_ok(&s, "sweep", "", &["--dry-run", "--held"]);
        assert!(
            out.lines().any(|l| l.starts_with("held temp ")
                && l.contains(&helper.display().to_string())
                && l.contains("only 1Password's CLI helper folder is left in it")),
            "{out}"
        );

        let rep = sweep(&s, Vec::new(), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        let mut gone = swept_paths(&rep.removed, "temp");
        gone.sort();
        let mut want: Vec<String> = [&build, &empty, &full]
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        want.sort();
        assert_eq!(gone, want);
        assert!(helper.join("com.agilebits.op.502").is_dir());
    }

    #[test]
    fn sweep_landed_chat_worktrees_sooner_under_pressure() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let (_, root) = new_bare_repo(&s);
        set_setting(&s, "daemon.chat_worktree_keep_days", "3");
        // Closed five hours ago: past the floor's window, inside the owner's.
        let at = "2026-09-06T05:00:00Z";
        let landed = chat_session(&s, &root, "chat-landed", "closed", at, None);
        let archived = chat_session(&s, &root, "chat-archived", "archived", at, None);
        let dirty = chat_session(&s, &root, "chat-dirty", "closed", at, None);
        mkdir_file(Path::new(&dirty).join("notes.md"), "not committed");
        let ahead = chat_session(&s, &root, "chat-ahead", "closed", at, None);
        let archived_ahead = chat_session(&s, &root, "chat-archived-ahead", "archived", at, None);
        for wt in [&ahead, &archived_ahead] {
            mkdir_file(Path::new(wt).join("work.txt"), "work");
            run(wt, &["git", "add", "-A"]);
            run(wt, &["git", "commit", "-q", "-m", "work not on main"]);
        }
        let fresh = chat_session(
            &s,
            &root,
            "chat-fresh",
            "closed",
            "2026-09-06T08:00:00Z",
            None,
        );
        let all = [&landed, &archived, &dirty, &ahead, &archived_ahead, &fresh];

        // Above the floor the owner's three days hold.
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert!(swept_paths(&rep.removed, "worktree").is_empty());
        for wt in all {
            assert!(Path::new(wt).is_dir(), "{wt} removed");
        }

        let rep = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                actor: "daemon".into(),
                pressure: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        let mut gone = swept_paths(&rep.removed, "worktree");
        gone.sort();
        let mut want = vec![archived.clone(), landed.clone()];
        want.sort();
        assert_eq!(gone, want);
        assert!(
            rep.removed.iter().any(|x| x.path == landed
                && x.why
                    == "conversation chat-landed closed 5h ago, landed, and the disk is under the floor; hive/chat-chat-landed, artifacts and attachments stay"),
            "{:?}",
            rep.removed
        );
        for wt in [&landed, &archived] {
            assert!(!Path::new(wt).exists());
        }
        for wt in [&dirty, &ahead, &archived_ahead, &fresh] {
            assert!(Path::new(wt).is_dir(), "{wt} removed");
        }
        assert!(held_why(&rep.held, &dirty).contains("1 uncommitted change"));
        assert_eq!(
            held_why(&rep.held, &ahead),
            "conversation chat-ahead closed, but hive/chat-chat-ahead has commits not on main"
        );
        assert_eq!(
            held_why(&rep.held, &archived_ahead),
            "conversation chat-archived-ahead archived, but hive/chat-chat-archived-ahead has commits not on main"
        );
        // The branch stays, and a message brings the worktree back from it.
        let back = hive_harness::conversation::attach_workspace(&s, &s.home, "chat-landed", "proj")
            .unwrap();
        assert!(back.created);
        assert_eq!(back.cwd, landed);
    }

    /// Under the disk floor a held checkout of a closed session keeps its work
    /// and gives back only the ignored install and build folders.
    #[test]
    fn sweep_under_pressure_takes_the_installs_of_held_chat_worktrees() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let (proj, _) = new_bare_repo(&s);
        let root = proj.str("path");
        let five = crate::util::plus_hours(TEST_NOW, -5.0);
        let one = crate::util::plus_hours(TEST_NOW, -1.0);
        let make = |id: &str, status: &str, at: &str| -> String {
            let wt = chat_session(&s, &root, id, status, at, None);
            // Ignored by the worktree's own rules, `vendor/node_modules` not.
            mkdir_file(
                Path::new(&wt).join(".gitignore"),
                "/web/node_modules/\n/web/.next/\n/web/notes/\n",
            );
            for f in [
                "web/node_modules/a/index.js",
                "web/.next/build.txt",
                "web/notes/mine.txt",
                "vendor/node_modules/b/index.js",
            ] {
                mkdir_file(Path::new(&wt).join(f), "x");
            }
            wt
        };
        let dirty = make("chat-dirty", "closed", &five);
        let ahead = make("chat-ahead", "closed", &five);
        run(&ahead, &["git", "add", "-A"]);
        run(&ahead, &["git", "commit", "-q", "-m", "work not landed"]);
        let fresh = make("chat-fresh", "closed", &one);
        let open = make("chat-open", "idle", &five);
        let all = [&dirty, &ahead, &fresh, &open];
        let sweep_with = |pressure: bool, dry_run: bool| {
            sweep(
                &s,
                project_rows(&s),
                TEST_NOW.into(),
                SweepOpts {
                    pressure,
                    dry_run,
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let installs = |wt: &str| Path::new(wt).join("web/node_modules").exists();

        sweep_with(false, false);
        assert!(all.iter().all(|wt| installs(wt)), "taken over the floor");
        let dry = sweep_with(true, true);
        assert_eq!(
            swept_paths(&dry.removed, "cache").len(),
            4,
            "{:?}",
            dry.removed
        );
        assert!(all.iter().all(|wt| installs(wt)), "taken on a dry run");

        let before = run(&dirty, &["git", "status", "--porcelain"]);
        let rep = sweep_with(true, false);
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        for wt in [&dirty, &ahead] {
            assert!(!installs(wt), "{wt} kept its installs");
            assert!(!Path::new(wt).join("web/.next").exists());
            assert!(Path::new(wt).join("web/notes/mine.txt").is_file());
            assert!(
                Path::new(wt)
                    .join("vendor/node_modules/b/index.js")
                    .is_file()
            );
            assert!(!held_why(&rep.held, wt).is_empty(), "{wt} is not held");
        }
        assert_eq!(run(&dirty, &["git", "status", "--porcelain"]), before);
        for wt in [&fresh, &open] {
            assert!(installs(wt), "{wt} lost its installs");
        }
    }

    #[test]
    fn sweep_shared_chat_worktree_goes_by_the_session_closed_last() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let (_, root) = new_bare_repo(&s);
        set_setting(&s, "daemon.chat_worktree_keep_days", "3");
        // Two sub-sessions closed long ago share their parent's worktree;
        // the parent closed a day ago.
        let wt = chat_session(
            &s,
            &root,
            "chat-parent",
            "closed",
            "2026-09-05T10:00:00Z",
            None,
        );
        chat_session(
            &s,
            &root,
            "chat-sub-a",
            "closed",
            "2026-08-30T10:00:00Z",
            Some(&wt),
        );
        chat_session(
            &s,
            &root,
            "chat-sub-b",
            "closed",
            "2026-09-01T10:00:00Z",
            Some(&wt),
        );
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert!(
            swept_paths(&rep.removed, "worktree").is_empty(),
            "{:?}",
            rep.removed
        );
        assert!(Path::new(&wt).is_dir());

        // Three days after the parent closed, the worktree goes, named by it,
        // and every row that worked in it lets go of it.
        let later = "2026-09-08T11:00:00Z";
        let rep = sweep(&s, project_rows(&s), later.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert_eq!(swept_paths(&rep.removed, "worktree"), vec![wt.clone()]);
        let item = rep.removed.iter().find(|x| x.path == wt).unwrap();
        assert!(
            item.why
                .starts_with("conversation chat-parent closed 3d ago;"),
            "{}",
            item.why
        );
        assert!(!Path::new(&wt).exists());
        for id in ["chat-parent", "chat-sub-a", "chat-sub-b"] {
            assert_eq!(s.chat_get(id).unwrap().unwrap().cwd, "", "{id}");
        }
    }

    /// A session's build folder goes with its worktree and not before: a
    /// sub-session still open keeps both, a dry run lists both, and a build
    /// that holds the folder keeps it for a later pass.
    #[test]
    fn a_sessions_build_folder_goes_with_its_worktree() {
        let _serial = crate::test_helpers::serial();
        let empty = tempfile::tempdir().unwrap();
        let _roots = swap_check_work_roots(vec![empty.path().to_path_buf()]);
        let s = sweep_store();
        let (_, root) = new_bare_repo(&s);
        set_setting(&s, "daemon.chat_worktree_keep_days", "3");
        let old = "2026-08-30T10:00:00Z";
        let units = tempfile::tempdir().unwrap();
        let folder = |id: &str| {
            let dir = hive_harness::buildenv::target_dir(&s.home, "proj", id);
            built_cache(&dir, "verify-check/debug", units.path(), HOUR);
            dir
        };
        let wt = chat_session(&s, &root, "chat-parent", "closed", old, None);
        chat_session(&s, &root, "chat-sub", "idle", old, Some(&wt));
        let shared = folder("chat-parent");
        let busy_wt = chat_session(&s, &root, "chat-busy", "closed", old, None);
        let busy = folder("chat-busy");
        let lock = std::fs::File::create(busy.join("verify-check/debug/.cargo-lock")).unwrap();
        lock.lock_exclusive().unwrap();

        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert!(Path::new(&wt).is_dir() && shared.is_dir(), "{rep:?}");
        assert!(!Path::new(&busy_wt).exists());
        assert!(busy.is_dir(), "a folder a build holds was removed");
        assert!(
            held_why(&rep.held, &busy).contains("a build holds it"),
            "{:?}",
            rep.held
        );

        lock.unlock().unwrap();
        s.conn()
            .unwrap()
            .execute(
                "UPDATE conversations SET status = 'closed' WHERE id = 'chat-sub'",
                [],
            )
            .unwrap();
        let would = vec![busy.display().to_string(), shared.display().to_string()];
        for dry_run in [true, false] {
            let opts = SweepOpts {
                dry_run,
                ..Default::default()
            };
            let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), opts).unwrap();
            assert!(rep.errors.is_empty(), "{:?}", rep.errors);
            let mut went = swept_paths(&rep.removed, "cache");
            went.sort();
            assert_eq!(went, would, "dry run: {dry_run}");
            assert_eq!(shared.exists(), dry_run);
            assert_eq!(Path::new(&wt).exists(), dry_run);
        }
        assert!(!busy.exists());
    }

    /// Under the disk floor an open session's folder unused for an hour goes
    /// and one built into minutes ago stays, though no session holds a lane
    /// lock; so does the folder all sessions once shared. A seed left half
    /// made goes after an hour.
    #[test]
    fn session_build_folders_are_reclaimed_by_their_last_build() {
        let _serial = crate::test_helpers::serial();
        let empty = tempfile::tempdir().unwrap();
        let _roots = swap_check_work_roots(vec![empty.path().to_path_buf()]);
        let s = sweep_store();
        let (_, root) = new_bare_repo(&s);
        let units = tempfile::tempdir().unwrap();
        let lanes = crate::buildcache::cache_root(Path::new(&s.home)).join("proj");
        let minutes = Duration::from_secs(600);
        for (id, age) in [("chat-used", minutes), ("chat-unused", 2 * HOUR)] {
            chat_session(&s, &root, id, "idle", "2026-09-06T09:00:00Z", None);
            let dir = hive_harness::buildenv::target_dir(&s.home, "proj", id);
            built_cache(&dir, "debug", units.path(), age);
        }
        built_cache(&lanes.join("chat"), "debug", units.path(), 2 * HOUR);
        // Files age by the machine's clock, not by the pass's `now`.
        let now = chrono::Utc::now().timestamp();
        for begun in [now - 7200, now - 60] {
            built_cache(
                &lanes.join(format!("chat-chat-used.seed-{begun}-ab")),
                "debug",
                units.path(),
                2 * HOUR,
            );
        }
        let left = || {
            let mut names: Vec<String> = std::fs::read_dir(&lanes)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
                .collect();
            names.sort();
            names
        };
        let fresh = format!("chat-chat-used.seed-{}-ab", now - 60);
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert_eq!(
            left(),
            ["chat", "chat-chat-unused", "chat-chat-used", fresh.as_str()]
        );
        let opts = SweepOpts {
            pressure: true,
            ..Default::default()
        };
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), opts).unwrap();
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert_eq!(left(), ["chat-chat-used", fresh.as_str()]);
    }

    #[test]
    fn sweep_project_worktrees_wait_and_dry_run() {
        let _serial = crate::test_helpers::serial();
        let s = crate::test_helpers::new_store();
        let (_, root) = new_bare_repo(&s);
        let wt = Path::new(&root).parent().unwrap().join("wt");
        let merged = wt.join("merged").display().to_string();
        run(
            &root,
            &[
                "git",
                "worktree",
                "add",
                "-q",
                "-b",
                "agent/merged",
                &merged,
                "main",
            ],
        );
        let ahead = wt.join("ahead").display().to_string();
        run(
            &root,
            &[
                "git",
                "worktree",
                "add",
                "-q",
                "-b",
                "agent/ahead",
                &ahead,
                "main",
            ],
        );
        mkdir_file(Path::new(&ahead).join("ahead.txt"), "ahead");
        run(&ahead, &["git", "add", "-A"]);
        run(&ahead, &["git", "commit", "-q", "-m", "work on ahead"]);
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert!(swept_paths(&rep.removed, "worktree").is_empty());
        assert_eq!(
            held_why(&rep.held, &merged),
            "every commit is on main; removed after 30m untouched"
        );
        assert_eq!(
            held_why(&rep.held, &ahead),
            "branch agent/ahead has 1 commit not on main; removed after 7d untouched"
        );
        set_setting(&s, "daemon.sweep_grace_minutes", "0");
        set_setting(&s, "daemon.sweep_branch_days", "0");
        let rep = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                dry_run: true,
                ..Default::default()
            },
        )
        .unwrap();
        let mut would = swept_paths(&rep.removed, "worktree");
        would.sort();
        assert_eq!(would, vec![ahead.clone(), merged.clone()]);
        assert!(crate::util::file_exists(&merged) && crate::util::file_exists(&ahead));
        let branches = run(&root, &["git", "branch", "--list", "agent/*"]);
        assert!(
            branches.contains("agent/merged") && branches.contains("agent/ahead"),
            "{branches}"
        );
        assert_eq!(
            count(
                &s,
                "SELECT count(*) AS n FROM events WHERE action IN ('worktree.swept', 'land.swept')",
                &[]
            ),
            0
        );
    }

    #[test]
    fn sweep_branches_and_refs() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let (_, root) = new_bare_repo(&s);
        let mk = |branch: &str, commit: bool| {
            run(&root, &["git", "branch", branch, "main"]);
            if commit {
                run(&root, &["git", "checkout", "-q", branch]);
                mkdir_file(
                    Path::new(&root).join(format!("{}.txt", branch.rsplit('/').next().unwrap())),
                    &format!("work on {branch}"),
                );
                run(&root, &["git", "add", "-A"]);
                run(
                    &root,
                    &["git", "commit", "-q", "-m", &format!("work on {branch}")],
                );
                run(&root, &["git", "checkout", "-q", "main"]);
            }
        };
        let pending = sweep_job(&s, "done", "");
        s.conn()
            .unwrap()
            .execute(
                "UPDATE jobs SET branch = ? WHERE id = ?",
                params![format!("hive/w/{pending}"), pending],
            )
            .unwrap();
        mk(&format!("hive/w/{pending}"), true);
        let orphan = sweep_job(&s, "failed", "");
        mk(&format!("hive/w/{orphan}"), true);
        let merged = sweep_job(&s, "done", "");
        mk(&format!("hive/w/{merged}"), false);
        mk("evolve/S-1", true);
        let running = sweep_job(&s, "leased", "");
        sweep_run(&s, &running, "running");
        run(
            &root,
            &[
                "git",
                "update-ref",
                &format!("refs/hive/landing/{running}"),
                "main",
            ],
        );
        let over = sweep_job(&s, "done", "");
        run(
            &root,
            &[
                "git",
                "update-ref",
                &format!("refs/hive/landing/{over}"),
                "main",
            ],
        );
        let rep = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                actor: "daemon".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        let branches = run(
            &root,
            &[
                "git",
                "for-each-ref",
                "--format=%(refname:short)",
                "refs/heads/",
            ],
        );
        assert!(
            branches.contains("main\n") && branches.contains(&format!("hive/w/{pending}\n")),
            "{branches}"
        );
        for gone in [
            format!("hive/w/{orphan}"),
            format!("hive/w/{merged}"),
            "evolve/S-1".into(),
        ] {
            assert!(
                !branches.contains(&format!("{gone}\n")),
                "{gone} still there in {branches}"
            );
        }
        assert!(held_why_text(&rep.held, &format!("hive/w/{pending}")).contains("waiting to land"));
        let patch = Path::new(&s.home)
            .join("patches/proj")
            .join(format!("hive__w__{orphan}.patch"));
        assert!(
            std::fs::metadata(&patch).is_ok_and(|m| m.len() > 0),
            "orphan patch {patch:?}"
        );
        assert!(
            std::fs::read_to_string(&patch)
                .unwrap()
                .contains(&format!("work on hive/w/{orphan}"))
        );
        assert!(crate::util::file_exists(
            &Path::new(&s.home)
                .join("patches/proj/evolve__S-1.patch")
                .display()
                .to_string()
        ));
        assert!(!crate::util::file_exists(
            &Path::new(&s.home)
                .join("patches/proj")
                .join(format!("hive__w__{merged}.patch"))
                .display()
                .to_string()
        ));
        assert!(rep.removed.iter().any(|x| x.kind == "branch"
            && x.path == format!("hive/w/{merged}")
            && x.why.contains("every commit is on main")));
        assert_eq!(
            crate::test_helpers::count(
                &s,
                "SELECT count(*) AS n FROM events WHERE action = 'land.swept'",
                &[]
            ),
            3
        );
        let refs = run(
            &root,
            &[
                "git",
                "for-each-ref",
                "--format=%(refname)",
                "refs/hive/landing/",
            ],
        );
        assert!(!refs.contains(&over) && refs.contains(&running), "{refs}");
        assert_eq!(
            swept_paths(&rep.removed, "ref"),
            vec![format!("refs/hive/landing/{over}")]
        );
    }
    #[test]
    fn sweep_branch_age_hold() {
        let _serial = crate::test_helpers::serial();
        let s = crate::test_helpers::new_store();
        let (_, root) = new_bare_repo(&s);
        let orphan = sweep_job(&s, "failed", "");
        run(
            &root,
            &["git", "branch", &format!("hive/w/{orphan}"), "main"],
        );
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        let got = swept_paths(&rep.removed, "branch");
        assert!(got.is_empty(), "removed = {got:?}");
        let why = held_why_text(&rep.held, &format!("hive/w/{orphan}"));
        assert!(why.contains("removed after 7d"), "why = {why:?}");
    }
    /// TASK-255: a branch left from before the default branch was squashed
    /// to a new root has no merge base with it. The sweep keeps it and
    /// lists it as held with that reason - not an error on every pass, as
    /// it was ("cannot find where <branch> left main"; 7 a pass on one
    /// project) - and saves no patch it could not cut.
    #[test]
    fn sweep_holds_a_branch_without_a_merge_base_and_reports_no_error() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let (_, root) = new_bare_repo(&s);
        let orphan = sweep_job(&s, "failed", "");
        let branch = format!("hive/w/{orphan}");
        run(&root, &["git", "checkout", "-q", "-b", &branch, "main"]);
        mkdir_file(Path::new(&root).join("old.txt"), "work before the squash");
        run(&root, &["git", "add", "-A"]);
        run(
            &root,
            &["git", "commit", "-q", "-m", "work before the squash"],
        );
        run(&root, &["git", "checkout", "-q", "main"]);
        // main squashed to a new root commit.
        let tree = run(&root, &["git", "write-tree"]).trim().to_string();
        let squashed = run(&root, &["git", "commit-tree", &tree, "-m", "Squash"])
            .trim()
            .to_string();
        run(&root, &["git", "reset", "-q", "--hard", &squashed]);

        for _ in 0..2 {
            let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
            assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
            assert!(swept_paths(&rep.removed, "branch").is_empty());
            let why = held_why_text(&rep.held, &branch);
            assert!(
                why.starts_with("no job will land it")
                    && why.contains("shares no history with main (its history was rewritten after the branch forked)")
                    && why.ends_with("kept"),
                "why = {why:?}"
            );
        }
        assert!(
            run(
                &root,
                &[
                    "git",
                    "for-each-ref",
                    "--format=%(refname:short)",
                    "refs/heads/"
                ]
            )
            .contains(&format!("{branch}\n")),
            "the branch is kept"
        );
        assert!(
            !Path::new(&s.home)
                .join("patches/proj")
                .join(format!("hive__w__{orphan}.patch"))
                .exists()
        );
    }
    #[cfg(unix)]
    #[test]
    fn sweep_old_logs_and_patches() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        new_bare_repo(&s);
        let old = std::time::SystemTime::now() - Duration::from_secs(40 * 24 * 3600);
        let age = |path: &Path| {
            let secs = old.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as libc::time_t;
            let tv = [
                libc::timeval {
                    tv_sec: secs,
                    tv_usec: 0,
                },
                libc::timeval {
                    tv_sec: secs,
                    tv_usec: 0,
                },
            ];
            let c = std::ffi::CString::new(path.to_string_lossy().as_bytes()).unwrap();
            assert_eq!(unsafe { libc::utimes(c.as_ptr(), tv.as_ptr()) }, 0);
        };
        let logs = Path::new(&s.home).join("logs");
        let old_log = logs.join(format!("{}.log", crate::util::new_id("run", TEST_NOW)));
        mkdir_file(&old_log, "old");
        age(&old_log);
        let new_log = logs.join(format!("{}.log", crate::util::new_id("run", TEST_NOW)));
        mkdir_file(&new_log, "new");
        let running = sweep_job(&s, "leased", "");
        let running_log = logs.join(format!("{}.log", sweep_run(&s, &running, "running")));
        mkdir_file(&running_log, "live");
        age(&running_log);
        let daemon_log = logs.join("daemon.log");
        mkdir_file(&daemon_log, "daemon");
        age(&daemon_log);
        let old_patch = Path::new(&s.home).join("patches/proj/hive__w__old.patch");
        mkdir_file(&old_patch, "diff");
        age(&old_patch);
        let new_patch = Path::new(&s.home).join("patches/proj/hive__w__new.patch");
        mkdir_file(&new_patch, "diff");
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        for p in [&old_log, &old_patch] {
            assert!(
                !crate::util::file_exists(&p.display().to_string()),
                "{p:?} still there"
            );
        }
        for p in [&new_log, &running_log, &daemon_log, &new_patch] {
            assert!(
                crate::util::file_exists(&p.display().to_string()),
                "{p:?} removed"
            );
        }
        assert_eq!(held_why(&rep.held, &running_log), "run in progress");
        let lines = sweep_lines(Some(rep));
        assert_eq!(lines.len(), 2, "lines = {lines:?}");
        assert!(
            lines[0].contains("swept 1 run log") && lines[1].contains("swept 1 patch"),
            "lines = {lines:?}"
        );
    }
    #[test]
    fn sweep_bounds_trajectories_binaries_logs_and_store() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        new_bare_repo(&s);
        set_setting(&s, "daemon.log_max_mb", "1");
        set_setting(&s, "daemon.vacuum_free_mb", "1");
        let home = Path::new(&s.home);
        let old = FileTime::from_system_time(
            std::time::SystemTime::now() - Duration::from_secs(20 * 24 * 3600),
        );
        let harness = home.join("harness");
        let stale = harness.join("run-20260901T000000Z-aaaaaa.json");
        let fresh = harness.join("run-20261009T000000Z-bbbbbb.json");
        let live = harness.join("run-20260901T000000Z-cccccc.json");
        for p in [&stale, &fresh, &live] {
            mkdir_file(p, "{}");
        }
        for p in [&stale, &live] {
            filetime::set_file_mtime(p, old).unwrap();
        }
        let bin = home.join("bin");
        let stale_bins = ["hive.failed", "hive.rollback-20260913T073142Z"];
        let kept_bins = ["hive", "hive.prev", "hive-daemon.sh", "hive.restored"];
        for name in stale_bins.iter().chain(kept_bins.iter()) {
            let p = bin.join(name);
            mkdir_file(&p, "bin");
            filetime::set_file_mtime(&p, old).unwrap();
        }
        let daemon_log = home.join("logs/daemon.log");
        mkdir_file(&daemon_log, &"d".repeat((1 << 20) + 16));
        let hub_log = home.join("logs/hub.log");
        mkdir_file(&hub_log, "small");
        {
            let conn = s.conn().unwrap();
            conn.execute(
                "INSERT INTO harness_sessions (id, status, started_at, updated_at, trajectory) VALUES ('run-20260901T000000Z-cccccc', 'running', ?, ?, ?)",
                params![TEST_NOW, TEST_NOW, live.display().to_string()],
            )
            .unwrap();
            let payload = "y".repeat(4096);
            for n in 0..600 {
                conn.execute(
                    "INSERT INTO harness_steps (session_id, n, at, kind, content) VALUES ('hs-vac', ?, ?, 'assistant', ?)",
                    params![n, TEST_NOW, payload],
                )
                .unwrap();
            }
            conn.execute("DELETE FROM harness_steps WHERE session_id = 'hs-vac'", [])
                .unwrap();
        }
        assert!(s.db_space().unwrap().free_bytes() >= 1 << 20);

        let dry = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                dry_run: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(dry.errors.is_empty(), "errors: {:?}", dry.errors);
        assert!(
            stale.exists() && bin.join("hive.failed").exists(),
            "dry run removes nothing"
        );
        assert_eq!(
            std::fs::metadata(&daemon_log).unwrap().len(),
            (1 << 20) + 16
        );
        assert_eq!(
            swept_paths(&dry.removed, "trajectory"),
            vec![stale.display().to_string()],
            "a running session's file is never taken"
        );
        let mut bins = swept_paths(&dry.removed, "binary");
        bins.sort();
        assert_eq!(
            bins,
            stale_bins
                .iter()
                .map(|n| bin.join(n).display().to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            swept_paths(&dry.removed, "log"),
            vec![daemon_log.display().to_string()]
        );
        assert_eq!(
            held_why_text(&dry.held, &s.path),
            "1 harness session running",
            "a full VACUUM waits for an idle store"
        );
        assert_eq!(s.db_space().unwrap().auto_vacuum, 0);

        s.conn()
            .unwrap()
            .execute(
                "UPDATE harness_sessions SET status = 'submitted', ended_at = ? WHERE id = 'run-20260901T000000Z-cccccc'",
                params![TEST_NOW],
            )
            .unwrap();
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert!(!stale.exists() && !live.exists() && fresh.exists());
        for name in stale_bins {
            assert!(!bin.join(name).exists(), "{name} still there");
        }
        for name in kept_bins {
            assert!(bin.join(name).exists(), "{name} removed");
        }
        assert_eq!(std::fs::metadata(&daemon_log).unwrap().len(), 0);
        assert_eq!(
            std::fs::metadata(home.join("logs/daemon.log.1"))
                .unwrap()
                .len(),
            (1 << 20) + 16
        );
        assert_eq!(std::fs::read_to_string(&hub_log).unwrap(), "small");
        let store_item = rep
            .removed
            .iter()
            .find(|x| x.kind == "store")
            .expect("store swept");
        assert!(
            store_item
                .why
                .contains("switched to incremental auto-vacuum")
                && store_item.why.contains("(full in"),
            "{}",
            store_item.why
        );
        assert!(store_item.bytes > 0, "{store_item:?}");
        let space = s.db_space().unwrap();
        assert_eq!(space.auto_vacuum, hive_store::AUTO_VACUUM_INCREMENTAL);
        assert_eq!(space.freelist_count, 0);
        let lines = sweep_lines(Some(rep));
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.starts_with("swept binary "))
                .count(),
            2,
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("swept 2 trajectory files")),
            "{lines:?}"
        );

        let again = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(again.errors.is_empty(), "errors: {:?}", again.errors);
        assert!(
            again
                .removed
                .iter()
                .all(|x| !matches!(x.kind.as_str(), "trajectory" | "binary" | "log" | "store")),
            "second pass finds nothing: {:?}",
            again.removed
        );
    }
    #[test]
    fn sweep_dry_run() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let (_, root) = new_bare_repo(&s);
        let finished = sweep_job(&s, "done", "");
        let clone = Path::new(&s.home).join("work").join(&finished);
        mkdir_file(clone.join("f"), "x");
        let orphan = sweep_job(&s, "failed", "");
        run(
            &root,
            &["git", "branch", &format!("hive/w/{orphan}"), "main"],
        );
        run(
            &root,
            &[
                "git",
                "update-ref",
                &format!("refs/hive/landing/{finished}"),
                "main",
            ],
        );

        let rep = sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            SweepOpts {
                dry_run: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            rep.removed.len() == 3 && rep.errors.is_empty(),
            "removed = {:?} errors = {:?}",
            rep.removed,
            rep.errors
        );
        assert!(
            crate::util::file_exists(&clone.display().to_string()),
            "dry run removed the clone"
        );
        let refs = run(
            &root,
            &[
                "git",
                "for-each-ref",
                "--format=%(refname:short)",
                "refs/heads/",
                "refs/hive/",
            ],
        );
        assert!(
            refs.contains(&format!("hive/w/{orphan}"))
                && refs.contains(&format!("landing/{finished}")),
            "dry run touched refs:\n{refs}"
        );
        assert!(
            !crate::util::file_exists(&Path::new(&s.home).join("patches").display().to_string()),
            "dry run wrote a patch"
        );
        let lines = sweep_lines(Some(rep));
        assert!(
            lines.len() == 4
                && lines[0].starts_with("would sweep clone ")
                && lines
                    .iter()
                    .any(|line| line.starts_with("would sweep 1 finished work entry")),
            "lines = {lines:?}"
        );
        assert!(
            crate::test_helpers::count(
                &s,
                "SELECT count(*) AS n FROM events WHERE action IN ('land.swept', 'daemon.sweep')",
                &[]
            ) == 0,
            "dry run wrote events"
        );
    }
    #[test]
    fn daemon_sweeps() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        new_bare_repo(&s);
        let finished = sweep_job(&s, "done", "");
        sweep_run(&s, &finished, "done");
        let clone = Path::new(&s.home).join("work").join(&finished);
        mkdir_file(clone.join("f"), "x");

        s.set_setting(crate::util::HUMAN_AGENT, "daemon.sweep", "off")
            .unwrap();
        let out = crate::test_helpers::once_daemon(
            &s,
            crate::daemon::DaemonOpts {
                worker_cmd: "sh -c 'echo SUMMARY: ok'".into(),
                ..Default::default()
            },
        );
        assert!(
            crate::util::file_exists(&clone.display().to_string()) && !out.contains("swept"),
            "daemon.sweep=off swept:\n{out}"
        );
        let (_, exists) = s.meta("hygiene").unwrap_or_default();
        assert!(!exists, "hygiene note written while off");

        s.set_setting(crate::util::HUMAN_AGENT, "daemon.sweep", "on")
            .unwrap();
        let out = crate::test_helpers::once_daemon(
            &s,
            crate::daemon::DaemonOpts {
                worker_cmd: "sh -c 'echo SUMMARY: ok'".into(),
                ..Default::default()
            },
        );
        assert!(
            !crate::util::file_exists(&clone.display().to_string())
                && out.contains(&format!("swept clone {}", clone.display())),
            "daemon did not sweep:\n{out}"
        );
        let (raw, exists) = match s.meta("hygiene") {
            Ok((raw, true)) => (raw, true),
            other => panic!("hygiene note: {other:?}"),
        };
        assert!(exists);
        #[derive(serde::Deserialize, Default)]
        struct Note {
            at: String,
            removed: BTreeMap<String, i64>,
            bytes: i64,
            items: serde_json::Value,
        }
        let note: Result<Note, _> = serde_json::from_str(&raw);
        assert!(
            note.as_ref()
                .is_ok_and(|note| note.removed.get("clone") == Some(&1)
                    && note.bytes != 0
                    && !note.at.is_empty()),
            "hygiene = {raw} ({:?})",
            note.as_ref().err()
        );
        // The items themselves are kept for the hub's Hygiene panel.
        let items = note.unwrap_or_default().items;
        let removed_items = items["removed"].as_array().cloned().unwrap_or_default();
        assert!(
            removed_items.iter().any(|x| x["kind"] == "clone"
                && x["path"] == clone.display().to_string()
                && !x["why"].as_str().unwrap_or("").is_empty()),
            "hygiene items = {items}"
        );
        assert!(
            items["held"].is_array() && items["errors"].is_array(),
            "{items}"
        );
        let n = crate::test_helpers::count(
            &s,
            "SELECT count(*) AS n FROM events WHERE action = 'daemon.sweep' AND subject = 'local'",
            &[],
        );
        assert_eq!(n, 1, "daemon.sweep events = {n}");
        // A dry-run daemon sweeps nothing.
        let again = Path::new(&s.home).join("work").join(&finished);
        mkdir_file(again.join("f"), "x");
        let out = crate::test_helpers::once_daemon(
            &s,
            crate::daemon::DaemonOpts {
                dry_run: true,
                worker_cmd: "sh -c 'echo SUMMARY: ok'".into(),
                ..Default::default()
            },
        );
        assert!(
            crate::util::file_exists(&again.display().to_string()) && !out.contains("swept"),
            "dry-run daemon swept:\n{out}"
        );
    }
    #[test]
    fn tend_sweep_cadence() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        new_bare_repo(&s);
        let mut last: Option<std::time::SystemTime> = None;
        let lines = tend_sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            "daemon".into(),
            Default::default(),
            &mut last,
        );
        if last.is_none() {
            panic!("first pass: {lines:?} {last:?}");
        } else {
            for line in &lines {
                assert!(
                    line.starts_with("checkpointed WAL:")
                        || line.starts_with("analyzed store statistics:"),
                    "first pass: {lines:?} {last:?}"
                );
            }
        }
        let finished = sweep_job(&s, "done", "");
        mkdir_file(
            Path::new(&s.home).join("work").join(&finished).join("f"),
            "x",
        );
        let lines = tend_sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            "daemon".into(),
            Default::default(),
            &mut last,
        );
        assert!(
            lines.is_empty(),
            "second pass within the interval ran: {lines:?}"
        );
        last = last.map(|t| t - SWEEP_EVERY);
        let lines = tend_sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            "daemon".into(),
            Default::default(),
            &mut last,
        );
        assert!(
            lines.join("\n").contains("swept clone "),
            "pass after the interval: {lines:?}"
        );
    }
    #[test]
    fn tend_sweep_refreshes_planner_statistics_once() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        {
            let conn = s.conn().unwrap();
            for n in 0..20 {
                conn.execute(
                    "INSERT INTO posts (id, project, area, thread, kind, agent, date, on_post, created_at) VALUES (?1, 'p', 'a', 't', 'vote', 'ant', ?2, 's1', ?2)",
                    params![format!("v{n}"), TEST_NOW],
                )
                .unwrap();
            }
        }
        let mut last: Option<std::time::SystemTime> = None;
        let lines = tend_sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            "daemon".into(),
            Default::default(),
            &mut last,
        );
        let stats = lines
            .iter()
            .find(|l| l.starts_with("analyzed store statistics:"))
            .unwrap_or_else(|| panic!("statistics taken: {lines:?}"));
        assert!(stats.contains("posts"), "{stats}");
        let note: String = s
            .conn()
            .unwrap()
            .query_row("SELECT value FROM meta WHERE key = 'hygiene'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(
            !note.contains("stats") && !note.contains("analyzed"),
            "statistics are not sweep work: {note}"
        );
        last = last.map(|t| t - SWEEP_EVERY);
        let lines = tend_sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            "daemon".into(),
            Default::default(),
            &mut last,
        );
        assert!(
            !lines
                .iter()
                .any(|l| l.starts_with("analyzed store statistics:")),
            "nothing grew, nothing analyzed: {lines:?}"
        );
    }
    #[test]
    fn tend_sweep_checkpoints_wal() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        write_sweep_wal(&s);
        let mut last: Option<std::time::SystemTime> = None;
        let lines = tend_sweep(
            &s,
            project_rows(&s),
            TEST_NOW.into(),
            "daemon".into(),
            Default::default(),
            &mut last,
        );
        assert!(
            lines.join("\n").contains("checkpointed WAL:"),
            "sweep did not log WAL checkpoint work: {lines:?}"
        );
    }
    #[cfg(unix)]
    #[test]
    fn sweep_stale_push_keys() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        set_setting(&s, "daemon.sweep_grace_minutes", "30");
        new_bare_repo(&s);
        let tmp = Path::new(&s.home).join("tmp");
        mkdir_file(
            tmp.join("push-deadbeef00000001").join("key"),
            "-----BEGIN OPENSSH PRIVATE KEY-----\nx\n",
        );
        mkdir_file(
            tmp.join("push-deadbeef00000002").join("key"),
            "-----BEGIN OPENSSH PRIVATE KEY-----\ny\n",
        );
        mkdir_file(tmp.join("mine").join("note.txt"), "not the runner's");
        let old = crate::run::wall_clock() - Duration::from_secs(2 * 3600);
        let secs = old.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as libc::time_t;
        let tv = [
            libc::timeval {
                tv_sec: secs,
                tv_usec: 0,
            },
            libc::timeval {
                tv_sec: secs,
                tv_usec: 0,
            },
        ];
        let old_dir = tmp.join("push-deadbeef00000001");
        let c = std::ffi::CString::new(old_dir.to_string_lossy().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::utimes(c.as_ptr(), tv.as_ptr()) }, 0);
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert!(
            !crate::util::file_exists(&tmp.join("push-deadbeef00000001").display().to_string()),
            "stale push key directory still there"
        );
        assert!(
            crate::util::file_exists(
                &tmp.join("push-deadbeef00000002")
                    .join("key")
                    .display()
                    .to_string()
            ),
            "fresh push key directory removed"
        );
        assert!(
            crate::util::file_exists(&tmp.join("mine").join("note.txt").display().to_string()),
            "a tmp entry that is not the runner's was removed"
        );
        let paths = swept_paths(&rep.removed, "scratch");
        assert!(
            paths.len() == 1 && paths[0].contains("push-deadbeef00000001"),
            "removed scratch = {paths:?}"
        );
        let why = held_why(&rep.held, tmp.join("push-deadbeef00000002"));
        assert!(
            why.contains("push key") && why.contains("30m"),
            "fresh push key held why = {why:?}"
        );
    }

    /// The setting has no maximum, so an owner's "keep for ever" can be more
    /// days than seconds can count. 2^57 days of 86 400 s wrap to exactly zero.
    #[test]
    fn a_runner_keep_window_past_the_clock_removes_no_session() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let user_home = tempfile::tempdir().unwrap();
        let rollout = user_home
            .path()
            .join(".codex/sessions/2026/05/26/rollout-2026-05-26T18-23-59-abc.jsonl");
        mkdir_file(&rollout, "r");
        let old = std::time::SystemTime::now() - Duration::from_secs(400 * 86_400);
        filetime::set_file_mtime(&rollout, FileTime::from_system_time(old)).unwrap();
        s.set_setting("human", crate::runners::SETTING, "codex")
            .unwrap();
        s.set_setting(
            "human",
            crate::runners::KEEP_SETTING,
            &(1i64 << 57).to_string(),
        )
        .unwrap();

        let opts = SweepOpts {
            user_home: user_home.path().display().to_string(),
            ..Default::default()
        };
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), opts).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert!(swept_paths(&rep.removed, "session").is_empty());
        assert!(rollout.exists());
    }

    /// The other agent programs' sessions (runners.rs): nothing without the
    /// owner's word, the note either way; then only the listed programs'
    /// old sessions go, a held one stays with its reason, `all` takes every
    /// prunable one, `none` ends it.
    #[test]
    fn sweep_runner_sessions_follows_the_owner_list() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let user_home = tempfile::tempdir().unwrap();
        let home = user_home.path();
        // The sweep ages files by the wall clock, as the trajectory test does.
        let at = |days: u64| {
            FileTime::from_system_time(
                std::time::SystemTime::now() - Duration::from_secs(days * 86_400),
            )
        };
        let age = |path: &Path, days: u64| {
            filetime::set_file_mtime(path, at(days)).unwrap();
        };
        // Copilot CLI: an old session, a young one, an old one some process holds.
        let sessions = home.join(".copilot/session-state");
        let old = sessions.join("11111111-1111-1111-1111-111111111111");
        let young = sessions.join("22222222-2222-2222-2222-222222222222");
        let held = sessions.join("33333333-3333-3333-3333-333333333333");
        for (dir, days) in [(&old, 45), (&young, 2), (&held, 60)] {
            mkdir_file(dir.join("events.jsonl"), &"e".repeat(2048));
            mkdir_file(dir.join("workspace.yaml"), "cwd: /tmp");
            age(&dir.join("events.jsonl"), days);
            age(&dir.join("workspace.yaml"), days);
            age(dir, days);
        }
        mkdir_file(held.join(format!("inuse.{}.lock", std::process::id())), "1");
        age(&held.join(format!("inuse.{}.lock", std::process::id())), 60);
        age(&held, 60);
        mkdir_file(home.join(".copilot/session-store.db"), "index");
        // Claude Code: one old transcript with its folders.
        let project = home.join(".claude/projects/-tmp-app");
        let id = "41fbd579-1d85-437e-a016-b980b39295a3";
        let transcript = project.join(format!("{id}.jsonl"));
        mkdir_file(&transcript, &"c".repeat(1024));
        mkdir_file(project.join(id).join("tool-results/1.txt"), "t");
        mkdir_file(
            home.join(".claude/file-history").join(id).join("a.bak"),
            "b",
        );
        for p in [
            transcript.clone(),
            project.join(id).join("tool-results/1.txt"),
            project.join(id).join("tool-results"),
            project.join(id),
        ] {
            age(&p, 50);
        }
        // Codex: one old rollout in its date folders.
        let rollout = home.join(".codex/sessions/2026/05/26/rollout-2026-05-26T18-23-59-abc.jsonl");
        mkdir_file(&rollout, "r");
        age(&rollout, 100);
        mkdir_file(home.join(".codex/config.toml"), "model = \"x\"");

        // No user home: the pass is skipped and nothing is noted.
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(swept_paths(&rep.removed, "session").is_empty());
        assert!(crate::runners::RunnersNote::load(&s).is_none());

        let opts = |dry_run: bool| SweepOpts {
            dry_run,
            user_home: home.display().to_string(),
            ..Default::default()
        };
        // Nothing said yet: everything stays, the note says what is here.
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), opts(false)).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert!(swept_paths(&rep.removed, "session").is_empty());
        assert!(old.exists() && transcript.exists() && rollout.exists());
        let note = crate::runners::RunnersNote::load(&s).expect("note");
        assert!(!note.decided);
        assert_eq!(note.keep_days, 30);
        assert_eq!(note.at, TEST_NOW);
        assert_eq!(note.measured_at, TEST_NOW, "the first pass measures");
        let copilot = note.runner("copilot").expect("copilot found by its folder");
        assert_eq!(
            (copilot.sessions, copilot.stale, copilot.live),
            (3, 2, 1),
            "{copilot:#?}"
        );
        assert!(!copilot.managed && copilot.sweeps && copilot.dir_exists);
        assert!(copilot.bytes > 4096, "{copilot:#?}");
        assert_eq!(copilot.sessions_dir, sessions.display().to_string());
        assert!(copilot.oldest < copilot.newest, "{copilot:#?}");
        assert!(
            crate::util::parse_iso(&copilot.oldest).is_ok(),
            "{copilot:#?}"
        );
        assert_eq!(note.runner("claude").unwrap().stale, 1);
        assert_eq!(note.runner("codex").unwrap().stale, 1);
        assert!(note.unmanaged().len() >= 3, "{:?}", note.unmanaged());

        // Copilot CLI listed: a dry run names the old session and holds the
        // live one; the real pass removes it alone.
        set_setting(&s, "daemon.sweep_runners", "copilot");
        let dry = sweep(&s, project_rows(&s), TEST_NOW.into(), opts(true)).unwrap();
        assert_eq!(
            swept_paths(&dry.removed, "session"),
            vec![old.display().to_string()]
        );
        assert!(old.exists(), "dry run removes nothing");
        assert_eq!(
            held_why(&dry.held, &held),
            format!(
                "Copilot CLI session in use by process {}",
                std::process::id()
            )
        );
        let item = dry.removed.iter().find(|x| x.kind == "session").unwrap();
        assert_eq!(item.why, "Copilot CLI session untouched for 30d");
        assert!(item.bytes >= 2048, "{item:?}");
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), opts(false)).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        assert_eq!(
            swept_paths(&rep.removed, "session"),
            vec![old.display().to_string()]
        );
        assert!(!old.exists() && young.exists() && held.exists());
        assert!(
            transcript.exists() && rollout.exists(),
            "unlisted programs keep theirs"
        );
        assert!(home.join(".copilot/session-store.db").exists());
        let note = crate::runners::RunnersNote::load(&s).unwrap();
        let copilot = note.runner("copilot").unwrap();
        assert!(note.decided && copilot.managed);
        assert_eq!(
            (copilot.sessions, copilot.stale, copilot.live),
            (2, 1, 1),
            "{copilot:#?}"
        );
        assert_eq!(
            (copilot.removed, copilot.removed_at.as_str()),
            (1, TEST_NOW)
        );
        assert!(copilot.freed >= 2048, "{copilot:#?}");
        assert!(
            sweep_lines(Some(rep.clone()))
                .iter()
                .any(|l| l.starts_with("swept 1 agent session (")),
            "{:?}",
            sweep_lines(Some(rep))
        );

        // `all`: Claude's transcript goes with the folders beside it, Codex's
        // rollout with its empty date folders.
        set_setting(&s, "daemon.sweep_runners", "all");
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), opts(false)).unwrap();
        assert!(rep.errors.is_empty(), "errors: {:?}", rep.errors);
        let mut gone = swept_paths(&rep.removed, "session");
        gone.sort();
        let mut want = vec![
            transcript.display().to_string(),
            rollout.display().to_string(),
        ];
        want.sort();
        assert_eq!(gone, want);
        assert!(!transcript.exists() && !project.join(id).exists());
        assert!(!home.join(".claude/file-history").join(id).exists());
        assert!(!rollout.exists() && !home.join(".codex/sessions/2026").exists());
        assert!(home.join(".codex/sessions").is_dir() && home.join(".codex/config.toml").exists());
        assert!(held.exists(), "the held session stays under `all` too");
        let note = crate::runners::RunnersNote::load(&s).unwrap();
        assert_eq!(note.runner("claude").unwrap().removed, 1);
        assert_eq!(note.runner("codex").unwrap().removed, 1);
        assert!(note.unmanaged().is_empty(), "{:?}", note.unmanaged());

        // Declined: the held session would never go anyway, the note says so.
        set_setting(&s, "daemon.sweep_runners", "none");
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), opts(false)).unwrap();
        assert!(swept_paths(&rep.removed, "session").is_empty());
        assert!(
            rep.held.iter().all(|x| x.kind != "session"),
            "{:?}",
            rep.held
        );
        let note = crate::runners::RunnersNote::load(&s).unwrap();
        assert!(note.decided && !note.runner("copilot").unwrap().managed);
    }

    /// `hive sweep --json` names the note this pass built: a dry run after
    /// `hive settings set daemon.sweep_runners copilot` prints the new
    /// setting (decided, copilot managed) in the same command, instead of the
    /// previous pass's view; the saved note only fills in when the pass was
    /// skipped (an empty user home).
    #[test]
    fn sweep_report_carries_the_pass_own_runners_note() {
        let _serial = crate::test_helpers::serial();
        let s = sweep_store();
        let user_home = tempfile::tempdir().unwrap();
        let home = user_home.path();
        mkdir_file(home.join(".copilot/session-store.db"), "index");
        let opts = |dry_run: bool| SweepOpts {
            dry_run,
            user_home: home.display().to_string(),
            ..Default::default()
        };

        // The pass sees the owner list as it stands: no setting yet.
        let before = sweep(&s, project_rows(&s), TEST_NOW.into(), opts(true)).unwrap();
        let note = before.runners.clone().expect("the pass's note");
        assert!(!note.decided && !note.runner("copilot").unwrap().managed);
        assert!(
            crate::runners::RunnersNote::load(&s).is_none(),
            "a dry run saves no note"
        );

        // One real pass saves its undecided view ...
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), opts(false)).unwrap();
        assert!(!rep.runners.clone().unwrap().decided);
        let saved = crate::runners::RunnersNote::load(&s).expect("saved note");
        assert!(!saved.decided);

        // ... then the owner lists copilot, and a dry run reports what it saw
        // this pass, not that saved view.
        set_setting(&s, "daemon.sweep_runners", "copilot");
        let dry = sweep(&s, project_rows(&s), TEST_NOW.into(), opts(true)).unwrap();
        let note = dry.runners.clone().expect("the dry pass's note");
        assert!(note.decided && note.runner("copilot").unwrap().managed);
        assert_eq!(note.keep_days, 30);
        assert!(
            !crate::runners::RunnersNote::load(&s).unwrap().decided,
            "the saved note still holds the previous pass's view"
        );

        // An empty user home skips the pass: the report holds no note and the
        // caller falls back to the saved one.
        let rep = sweep(&s, project_rows(&s), TEST_NOW.into(), SweepOpts::default()).unwrap();
        assert!(rep.runners.is_none());
        assert!(crate::runners::RunnersNote::load(&s).is_some());
    }
}
