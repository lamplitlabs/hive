#![allow(dead_code, clippy::too_many_arguments, clippy::type_complexity)]

//! The daemon's maintenance pass, plus the experiment lane: an earlier daemon
//! measured experiments on the same serial maintenance pass as the plain
//! landings, so one ninety-minute measurement froze every landing behind it;
//! here experiments are measured one at a time on their own lane.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::util::Row;

/// How long a restart (the binary changed on disk) gives the plain landings
/// before it cancels them too; the experiment lane is cancelled at once and
/// the next daemon measures again.
pub(crate) const RESTART_DRAIN: Duration = Duration::from_secs(10 * 60);
/// How long one maintenance pass (the plain landings, the sweep, the binary
/// check) may run before the daemon cancels it so the next pass can start;
/// every command inside has its own budget, this bounds their sum. A pass
/// still running `RESTART_DRAIN` after its cancellation is stuck in a call
/// no budget reaches, and the daemon restarts (exit 3) to free the landings
/// - once, every job that finished stayed unlanded for ten hours behind one.
pub(crate) const PASS_DEADLINE: Duration = Duration::from_secs(60 * 60);

/// Where the maintenance pass is, for the watchdog's log line.
pub(crate) type Stage = std::sync::Arc<std::sync::Mutex<String>>;

/// What a pass reports: its log lines and, on the serial landing path, the
/// landing holds it left behind.
pub(crate) type PassResult = (Vec<String>, Option<BTreeMap<String, String>>);

/// Notes the pass's current stage.
pub(crate) fn set_stage(stage: Option<&Stage>, what: impl Into<String>) {
    if let Some(stage) = stage {
        *stage.lock().unwrap_or_else(|e| e.into_inner()) = what.into();
    }
}

/// Landing states after which the job is no longer pending; every other
/// state leaves the experiment in the queue for a later attempt. `pr` is a
/// kept experiment pushed as a pull request: the delivery pass follows it
/// from there (`delivery::poll_open`).
const TERMINAL_STATES: &[&str] = &["landed", "merged", "dropped", "missing", "pr"];
/// Retries of `lane.retry_minutes` a deferred experiment gets before the
/// lane gives it up: a day of them at the default, since what a day of tries
/// did not clear (a setup that fails, a base the branch lost) needs an owner,
/// not more tries - one experiment was deferred for eight days.
pub(crate) const EXPERIMENT_DEFERRAL_RETRIES: u64 = 72;

#[derive(Debug, Clone, Default)]
pub(crate) struct LaneResult {
    pub(crate) project: String,
    pub(crate) job: String,
    pub(crate) branch: String,
    pub(crate) state: String,
    pub(crate) note: String,
}

#[derive(Debug, Default)]
pub(crate) struct DaemonMaintenance {
    pub(crate) done:
        Option<crossbeam_channel::Receiver<(Vec<String>, Option<BTreeMap<String, String>>)>>,
    pub(crate) lines: Vec<String>,
    pub(crate) held: BTreeMap<String, String>,
    /// Overrides `CANCEL_GRACE` (a short forced drain; tests use milliseconds).
    pub(crate) cancel_grace: Option<Duration>,
    pub(crate) last_sweep: std::sync::Arc<std::sync::Mutex<Option<std::time::SystemTime>>>,
    /// When the reclaim ladder (reclaim.rs) last ran; `None` while the disk
    /// is above the floor so the next crossing is answered at once.
    pub(crate) last_reclaim: std::sync::Arc<std::sync::Mutex<Option<std::time::SystemTime>>>,
    /// Where each budgeted stage of the pass resumes (stage_budget.rs).
    pub(crate) stage_resume: crate::stage_budget::Resume,
    pub(crate) pending: BTreeMap<String, bool>,
    /// The experiment lane: one measurement at a time, cancelled through
    /// `lane_ctx` without touching the plain landings.
    pub(crate) lane: Option<crossbeam_channel::Receiver<LaneResult>>,
    pub(crate) lane_ctx: Option<hive_bus::CancellationToken>,
    pub(crate) lane_job: String,
    /// When each experiment's last lane attempt ended, for the retry waits.
    pub(crate) lane_tried: BTreeMap<String, (Instant, Duration)>,
    /// When the running pass started, its own token (a child of the daemon's
    /// with `PASS_DEADLINE`), its stage, and whether the deadline was noted.
    pub(crate) pass_started: Option<Instant>,
    pub(crate) pass_ctx: Option<hive_bus::CancellationToken>,
    pub(crate) pass_stage: Stage,
    /// The pass's and the lane's threads, so a shutdown that gives up on
    /// them can end the commands they wait in (`finish`).
    pub(crate) pass_thread: Option<std::thread::Thread>,
    pub(crate) lane_thread: Option<std::thread::Thread>,
    pub(crate) lane_started: Option<Instant>,
    pub(crate) pass_noted: bool,
    pub(crate) pass_restart_noted: bool,
    pub(crate) lane_disk_floor: bool,
    /// Whether the lane's wait for the load governor was said; it is said
    /// once per hold, not every tick.
    pub(crate) lane_load_hold: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LandingRevision {
    pub(crate) job: String,
    pub(crate) branch: String,
    pub(crate) generation: i32,
}

pub(crate) fn landing_queue_state(
    s: &hive_store::Store,
    projects: Vec<Row>,
) -> BTreeMap<String, bool> {
    let mut state = BTreeMap::new();
    let Ok(conn) = s.conn() else {
        return state;
    };
    for project in projects {
        for job in crate::land::pending_landings(&conn, project.str("slug")) {
            state.insert(
                format!(
                    "{}\0{}\0{}",
                    job.str("id"),
                    job.str("branch"),
                    job.int("generation")
                ),
                true,
            );
        }
    }
    state
}

/// The lane state of an experiment held for failing the same way
/// `repeat_hold::REPEAT_LIMIT` times: not tried again until its branch or
/// the default branch moves, or `hive land` asks by hand.
pub(crate) const LANE_HELD: &str = "held";

/// The store's record of the project the lane last started an experiment for.
/// The next pick starts from the project after it. It outlives the daemon: a
/// walk that began at the first slug after every restart never reached the
/// late ones while the early ones had work.
pub(crate) const LANE_SERVED_META: &str = "experiment.lane.served";

/// The repeat-hold key of an experiment's landing: its branch.
fn lane_repeat_key(slug: &str, branch: &str) -> crate::repeat_hold::Key {
    crate::repeat_hold::Key::new("landing", slug, branch)
}

/// What an experiment's landing depends on: its branch's tip and the
/// default branch's. Either moving is a new try.
fn lane_repeat_input(project: &Row, branch: &str) -> String {
    let root = project.str("path");
    let def = crate::baseline::default_branch(project.clone());
    let tip = |r: &str| {
        crate::util::git_timeout(
            &root,
            Duration::from_secs(10),
            &["rev-parse", "--verify", r],
        )
        .stdout
        .trim()
        .to_string()
    };
    format!(
        "{} {}",
        tip(&format!("refs/heads/{branch}")),
        tip(&format!("refs/heads/{def}"))
    )
}

/// Whether the experiment `job` stands held for a repeated failure. The
/// store is read first; git only for an experiment that has a hold.
fn lane_repeat_held(s: &hive_store::Store, project: &Row, job: &Row) -> bool {
    let key = lane_repeat_key(&project.str("slug"), &job.str("branch"));
    if !crate::repeat_hold::tally(s, &key).is_some_and(|t| t.held()) {
        return false;
    }
    crate::repeat_hold::held(s, &key, &lane_repeat_input(project, &job.str("branch"))).is_some()
}

/// Whether a lane outcome counts toward a repeat hold: a failure of the
/// experiment's own that waits the long retry. A lock, a stop, a transient
/// fault and a governor hold are the machine's, and a terminal state ends
/// the run.
fn lane_outcome_repeats(state: &str, note: &str) -> bool {
    !TERMINAL_STATES.contains(&state)
        && !matches!(state, "locked" | "stopped")
        && !crate::failure::is_transient_reason(note)
        && !crate::daemon_load::is_hold_note(note)
}

/// The wait before the lane tries an experiment again after `state`. A
/// measurement the governor held waits the short retry: the hold lifts with
/// the load, not with anything the lane could change.
pub(crate) fn experiment_retry(s: &hive_store::Store, state: &str, note: &str) -> Duration {
    if TERMINAL_STATES.contains(&state) {
        Duration::ZERO
    } else if matches!(state, "locked" | "stopped")
        || crate::failure::is_transient_reason(note)
        || crate::daemon_load::is_hold_note(note)
    {
        Duration::from_secs(60 * setting_minutes(s, "lane.short_retry_minutes", 2) as u64)
    } else {
        Duration::from_secs(60 * setting_minutes(s, "lane.retry_minutes", 20) as u64)
    }
}

fn unfit_reprobe_due(mark: &BTreeMap<String, String>, now: &str, base_minutes: i64) -> bool {
    if base_minutes <= 0 {
        return false;
    }
    let at = mark.get("at").cloned().unwrap_or_default();
    let Ok(at) = chrono::NaiveDateTime::parse_from_str(&at, crate::util::ISO_LAYOUT) else {
        return false;
    };
    let n = mark
        .get("n")
        .and_then(|n| n.parse::<u32>().ok())
        .unwrap_or(0)
        .min(8);
    let minutes = base_minutes.saturating_mul(1_i64 << n).min(24 * 60);
    crate::util::must_iso(now).signed_duration_since(at.and_utc())
        >= chrono::Duration::minutes(minutes)
}

pub(crate) fn tend_unfit_reprobes(
    s: &hive_store::Store,
    now: String,
    actor: String,
) -> Vec<String> {
    let base = s.setting_int("daemon.unfit_reprobe_minutes");
    if base <= 0 {
        return Vec::new();
    }
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    let marks = crate::recipe::unfit_marks(&conn);
    let mut lines = Vec::new();
    for (executor, projects) in marks {
        // A machine removed since (a rented hand returned, a device revoked)
        // is never probed again: each failed probe would move the mark's
        // time on, so the mark never expired and the daemon said
        // "No executor" about it every few hours, forever. Its marks go.
        if crate::util::is_nil(&crate::executor::executor_row(s, &executor)) {
            if crate::recipe::drop_unfit_executor(&conn, &executor) {
                lines.push(format!(
                    "unfit marks on {executor} dropped: the machine was removed ({})",
                    projects.keys().cloned().collect::<Vec<_>>().join(", ")
                ));
            }
            continue;
        }
        for (project, mark) in projects {
            if !unfit_reprobe_due(&mark, &now, base) {
                continue;
            }
            let row = crate::util::must_one(
                &conn,
                "SELECT p.status, COUNT(j.id) AS queued FROM projects p LEFT JOIN jobs j ON j.project = p.slug AND j.status = 'queued' WHERE p.slug = ? GROUP BY p.slug",
                &[&project],
            );
            let queued = row.int("queued");
            if row.str("status") != "active" || queued <= 0 {
                continue;
            }
            let (ok, note) = match crate::executor::probe_executor(s, &executor, &actor, &now) {
                Ok(v) => v,
                Err(err) => (false, crate::run::err_message(&err)),
            };
            if ok {
                let tool = mark.get("tool").cloned().unwrap_or_default();
                if crate::executor::unfit_tool_present(s, &executor, &project, &tool) == Some(false)
                {
                    crate::recipe::keep_unfit_mark(&conn, &executor, &project);
                    lines.push(format!(
                        "unfit re-probe for {project} on {executor}: the machine passed but it still {}; the mark stays until a probe finds the tool or it expires {}h after the setup failed",
                        crate::recipe::unfit_phrase(&tool),
                        crate::recipe::UNFIT_HOURS
                    ));
                    continue;
                }
                crate::recipe::clear_unfit_project(&conn, &now, &executor, &project, &actor, &note);
                let age = mark
                    .get("at")
                    .and_then(|at| {
                        chrono::NaiveDateTime::parse_from_str(at, crate::util::ISO_LAYOUT).ok()
                    })
                    .and_then(|at| {
                        crate::util::must_iso(&now)
                            .signed_duration_since(at.and_utc())
                            .to_std()
                            .ok()
                    })
                    .map(hive_cli::format_duration)
                    .unwrap_or_else(|| "unknown age".into());
                lines.push(format!(
                    "unfit mark for {project} on {executor} cleared by a passing probe after {age}; {queued} queued job(s) resume"
                ));
            } else {
                crate::recipe::bump_unfit_probe(&conn, &now, &executor, &project);
                lines.push(format!(
                    "unfit re-probe for {project} on {executor} failed: {note}"
                ));
            }
        }
    }
    lines
}

fn setting_minutes(s: &hive_store::Store, name: &str, default: i32) -> i32 {
    s.setting(name, &default.to_string())
        .parse::<i32>()
        .unwrap_or(default)
        .max(1)
}

fn panic_text(panic: &Box<dyn std::any::Any + Send>) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".into())
}

impl DaemonMaintenance {
    pub(crate) fn has_new_pending(&mut self, s: &hive_store::Store, projects: Vec<Row>) -> bool {
        landing_queue_state(s, projects)
            .keys()
            .any(|revision| !self.pending.contains_key(revision))
    }
    pub(crate) fn start(
        &mut self,
        cancel: &hive_bus::CancellationToken,
        s: &hive_store::Store,
        projects: Vec<Row>,
        actor: String,
        now: String,
        dry: bool,
        inflight: BTreeMap<String, bool>,
        mut binary: crate::selfupdate::SelfUpdateEnv,
    ) {
        if self.done.is_some() {
            return;
        }
        self.pending = landing_queue_state(s, projects.clone());
        if let Some(line) = self.start_lane(cancel, s, &projects, &actor, &now, dry) {
            self.lines.push(line);
        }
        binary.measuring = self.lane.is_some();
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.done = Some(rx);
        let cancel = cancel.with_timeout(PASS_DEADLINE);
        self.pass_started = Some(Instant::now());
        self.pass_ctx = Some(cancel.clone());
        self.pass_noted = false;
        self.pass_restart_noted = false;
        set_stage(Some(&self.pass_stage), "starting");
        let stage = self.pass_stage.clone();
        let s = s.clone();
        let last_sweep = self.last_sweep.clone();
        let last_reclaim = self.last_reclaim.clone();
        let stage_resume = self.stage_resume.clone();
        let handle = std::thread::Builder::new()
            .name("landing-maintenance".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    // The landings, the sweep and the reclaim ladder all
                    // work under HIVE_HOME/work; while the bulk volume is
                    // away (bulk.rs) they would only fail on a dangling
                    // link, so the pass keeps to the board.
                    let bulk_away = crate::bulk::state(std::path::Path::new(&s.home)).is_missing();
                    // Every finished branch goes to the forge as a pull
                    // request and the open ones are read for merged or
                    // closed (delivery.rs); each default branch then follows
                    // its upstream. Nothing merges into the local default
                    // branch here. One line sums the pass up; the daemon log
                    // had 40 landing lines a pass at the busiest.
                    let held: Option<BTreeMap<String, String>> = None;
                    // Every stage below has the daemon.stage_budget_seconds
                    // budget (stage_budget.rs): the per-project ones stop
                    // between two projects once it is spent and the next
                    // pass starts with the first project they left; the
                    // others are recorded as slow once they end. Nothing is
                    // cut mid-write.
                    let b = crate::stage_budget::Budgeted {
                        s: &s,
                        actor: &actor,
                        budget: crate::stage_budget::budget(&s),
                        resume: &stage_resume,
                        cancel: &cancel,
                        stage: Some(&stage),
                    };
                    let slug_of = |p: &Row| p.str("slug");
                    let mut lines = if bulk_away || dry {
                        Vec::new()
                    } else {
                        set_stage(Some(&stage), "delivery");
                        let started = std::time::Instant::now();
                        let mut delivered = crate::delivery::retire_holds(&s);
                        delivered.extend(b.each("delivery", &projects, slug_of, |p| {
                            crate::delivery::tend_project(&s, p, &now)
                        }));
                        if !delivered.is_empty() {
                            delivered.insert(
                                0,
                                format!(
                                    "delivery: {} {} over {} {} in {:.1}s",
                                    delivered.len(),
                                    if delivered.len() == 1 {
                                        "line"
                                    } else {
                                        "lines"
                                    },
                                    projects.len(),
                                    if projects.len() == 1 {
                                        "project"
                                    } else {
                                        "projects"
                                    },
                                    started.elapsed().as_secs_f64()
                                ),
                            );
                        }
                        delivered
                    };
                    if !(bulk_away || dry) {
                        lines.extend(b.each("pull request reviews", &projects, slug_of, |p| {
                            crate::review::tend_reviews(&s, std::slice::from_ref(p), &now)
                        }));
                        lines.extend(b.each("declined records", &projects, slug_of, |p| {
                            crate::record_gate::tend_declined(&s, p, &now)
                        }));
                    }
                    if !dry && !cancel.is_cancelled() && crate::run::runner_stopped(&s).is_empty() {
                        if !bulk_away {
                            lines.extend(b.each("landed requests", &projects, slug_of, |p| {
                                crate::outcomes::tend_project(&s, p)
                            }));
                            lines.extend(b.once("sweep", || {
                                crate::sweep::tend_sweep(
                                    &s,
                                    projects.clone(),
                                    s.now(),
                                    actor.clone(),
                                    inflight.clone(),
                                    &mut last_sweep.lock().unwrap_or_else(|e| e.into_inner()),
                                )
                            }));
                        }
                        if !bulk_away
                            && !cancel.is_cancelled()
                            && crate::run::runner_stopped(&s).is_empty()
                        {
                            // Under daemon.min_free_mb the sweep's windows
                            // are too patient; the ladder shortens them and
                            // clears the temp dirs, then stops once the
                            // floor is clear.
                            lines.extend(b.once("reclaim", || {
                                crate::reclaim::tend_reclaim(
                                    &s,
                                    projects.clone(),
                                    s.now(),
                                    actor.clone(),
                                    inflight,
                                    crate::util::home_dir(),
                                    &mut last_reclaim.lock().unwrap_or_else(|e| e.into_inner()),
                                )
                            }));
                        }
                        if !cancel.is_cancelled() && crate::run::runner_stopped(&s).is_empty() {
                            lines.extend(b.once("board hygiene", || {
                                let mut lines = crate::hygiene::tend_board_hygiene(
                                    &s,
                                    &projects,
                                    s.now(),
                                    actor.clone(),
                                );
                                lines.extend(crate::inbox::tend_owner_inbox_retire(
                                    &s,
                                    &s.now(),
                                    &actor,
                                ));
                                lines
                            }));
                        }
                        if !cancel.is_cancelled() {
                            // TASK-151 item 3: one finding per burst of
                            // workers ended from outside, naming them all.
                            lines.extend(b.once("outside signal", || {
                                crate::signal_stop::tend_outside_signal_findings(
                                    &s,
                                    &s.now(),
                                    &actor,
                                )
                            }));
                        }
                        if !cancel.is_cancelled() && crate::run::runner_stopped(&s).is_empty() {
                            lines.extend(b.once("landing outcomes", || {
                                crate::landing_outcome::tend_landing_outcomes(
                                    &s,
                                    &projects,
                                    s.now(),
                                    actor.clone(),
                                )
                            }));
                        }
                        if !cancel.is_cancelled() && crate::run::runner_stopped(&s).is_empty() {
                            // ADR-049: a landed sha the default branch no
                            // longer keeps is a land.reverted, once; inert
                            // unless evolve.mode=variants.
                            lines.extend(b.each("revert scan", &projects, slug_of, |p| {
                                crate::revert_scan::tend_revert_scan(
                                    &s,
                                    std::slice::from_ref(p),
                                    &s.now(),
                                    &actor,
                                )
                            }));
                        }
                        if !cancel.is_cancelled() && crate::run::runner_stopped(&s).is_empty() {
                            lines.extend(b.once("unfit re-probe", || {
                                tend_unfit_reprobes(&s, s.now(), actor.clone())
                            }));
                        }
                        if !bulk_away
                            && !dry
                            && !cancel.is_cancelled()
                            && crate::run::runner_stopped(&s).is_empty()
                        {
                            // Clones kept on machines whose fetch failed:
                            // fetched again (a flagged machine's way back)
                            // or removed once their job is closed (TASK-138).
                            lines.extend(b.once("kept work", || {
                                crate::kept_work::tend_kept_work(&s, &cancel, &s.now(), &actor)
                            }));
                        }
                        if !cancel.is_cancelled() && crate::run::runner_stopped(&s).is_empty() {
                            lines.extend(b.once("binary check", || {
                                crate::selfupdate::tend_binary(&s, s.now(), binary)
                            }));
                        }
                        if !dry && !cancel.is_cancelled() {
                            // TASK-265: the swap on the work disk, recorded
                            // each pass it holds a gigabyte (capacity.swap)
                            // and said once over daemon.swap_warn_mb, before
                            // the disk floor stops the queue (swapwatch.rs).
                            lines.extend(b.once("swap", || {
                                crate::swapwatch::tend_swap(&s, &s.now(), &actor)
                            }));
                        }
                        if !cancel.is_cancelled() && crate::run::runner_stopped(&s).is_empty() {
                            // Whether a newer Hive release exists: at
                            // this daemon's first pass and once an hour
                            // after it (update.latest_url, Hive's own
                            // releases unless off; update_check.rs).
                            lines.extend(b.once("update check", || {
                                crate::update_check::tend_update_check(
                                    &s,
                                    &s.now(),
                                    &hive_cli::version(),
                                    &crate::daemon::started_at(),
                                )
                            }));
                        }
                        if !cancel.is_cancelled() && crate::run::runner_stopped(&s).is_empty() {
                            // A copy of the store off this machine, on the
                            // cadence backup.every_hours sets (backup.rs).
                            lines.extend(b.once("backup", || {
                                crate::backup::tend_backup(&s, &s.now(), &actor)
                            }));
                        }
                        if !cancel.is_cancelled() && crate::run::runner_stopped(&s).is_empty() {
                            // Once a month, ledger rows nothing reads any more
                            // move to hive-archive.sqlite (hive-store archive.rs).
                            set_stage(Some(&stage), "store archive");
                            lines.extend(s.tend_archive(&s.now(), &actor));
                        }
                    }

                    set_stage(Some(&stage), "finished");
                    (lines, held)
                }))
                .unwrap_or_else(|panic| {
                    (
                        vec![format!("daemon maintenance error: {}", panic_text(&panic))],
                        None,
                    )
                });
                let _ = tx.send(result);
            })
            .expect("spawn landing maintenance thread");
        self.pass_thread = Some(handle.thread().clone());
    }
    /// The next experiment the lane may measure, skipping projects under a
    /// landing retry hold and experiments whose last attempt ended less than
    /// their retry wait ago. Projects take turns: the walk starts at the
    /// project after the one last served (`LANE_SERVED_META`, kept in the
    /// store so a restarted daemon goes on from there) and wraps, so a
    /// project that always has a fresh experiment cannot starve the rest;
    /// within a project the oldest pending experiment goes first.
    pub(crate) fn next_experiment(
        &self,
        s: &hive_store::Store,
        projects: &[Row],
        now: &str,
    ) -> Option<(Row, Row)> {
        let served = s.meta(LANE_SERVED_META).map(|(v, _)| v).unwrap_or_default();
        // A project that left the list since (paused, removed) keeps its
        // place in the slug order, so the turn goes on from there.
        let start = projects
            .iter()
            .position(|p| p.str("slug") == served)
            .map(|i| i + 1)
            .or_else(|| projects.iter().position(|p| p.str("slug") > served))
            .unwrap_or(0);
        let conn = s.conn().ok()?;
        for project in projects[start..].iter().chain(&projects[..start]) {
            let slug = project.str("slug");
            if crate::land::landing_retry_hold(s, &slug, now).is_some() {
                continue;
            }
            for job in crate::land::pending_landings(&conn, &slug) {
                if job.str("kind") != "experiment" {
                    continue;
                }
                if self
                    .lane_tried
                    .get(&job.str("id"))
                    .is_some_and(|(at, wait)| at.elapsed() < *wait)
                {
                    continue;
                }
                // Failed the same way too often on this branch and this
                // default branch: held until either moves (TASK-256).
                if lane_repeat_held(s, project, &job) {
                    continue;
                }
                // Kept and pushed as a pull request: the branch stays on
                // the job until the forge merges it, and measuring it again
                // would open nothing new. A store that cannot say counts
                // as open, for the same reason.
                if crate::delivery::open_pr_for_job(&conn, &slug, &job.str("id"))
                    .map_or(true, |open| open.is_some())
                {
                    continue;
                }
                return Some((project.clone(), job));
            }
        }
        None
    }
    /// Starts the experiment lane when it is idle and an experiment is due;
    /// returns the log line naming what it measures.
    pub(crate) fn start_lane(
        &mut self,
        cancel: &hive_bus::CancellationToken,
        s: &hive_store::Store,
        projects: &[Row],
        actor: &str,
        now: &str,
        dry: bool,
    ) -> Option<String> {
        if dry
            || self.lane.is_some()
            || s.setting("landing", "") != "agents"
            || crate::selfupdate::update_pending()
        {
            return None;
        }
        let hold = crate::bulk::state(std::path::Path::new(&s.home))
            .is_missing()
            .then(|| "bulk storage away: the experiment lane waits for the disk".to_string())
            .or_else(|| crate::executor::disk_floor_note(s));
        if let Some(note) = hold {
            if self.lane_disk_floor {
                return None;
            }
            self.lane_disk_floor = true;
            return Some(note);
        }
        self.lane_disk_floor = false;
        let (project, job) = self.next_experiment(s, projects, now)?;
        // A measurement is two builds: while the governor holds, the lane
        // waits like a leased run would, instead of deferring every two
        // minutes on a thread of its own (the landing checks again itself).
        if let Some(why) = crate::experiment::measure_hold(s) {
            if self.lane_load_hold {
                return None;
            }
            self.lane_load_hold = true;
            return Some(format!(
                "landing experiment {} ({}) waits: {why}",
                job.str("branch"),
                project.str("slug")
            ));
        }
        self.lane_load_hold = false;
        let (tx, rx) = crossbeam_channel::bounded(1);
        let ctx = cancel.child();
        self.lane = Some(rx);
        self.lane_ctx = Some(ctx.clone());
        self.lane_job = job.str("id");
        if let Err(e) = s.set_meta(LANE_SERVED_META, &project.str("slug")) {
            eprintln!("warning: the experiment lane could not keep its turn: {e:#}");
        }
        let line = format!(
            "landing experiment {} ({}): measuring on the experiment lane",
            job.str("branch"),
            project.str("slug")
        );
        let s = s.clone();
        let actor = actor.to_string();
        let now = now.to_string();
        let handle = std::thread::Builder::new()
            .name("landing-experiments".into())
            .spawn(move || {
                let lr = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    crate::land::land_job_context(&ctx, &s, &project, &job, &actor, &now, true)
                }))
                .unwrap_or_else(|panic| crate::land::LandResult {
                    state: "error".into(),
                    note: format!("experiment lane error: {}", panic_text(&panic)),
                });
                let mut result = LaneResult {
                    project: project.str("slug"),
                    job: job.str("id"),
                    branch: job.str("branch"),
                    state: lr.state,
                    note: lr.note,
                };
                record_lane_outcome(&s, &actor, &project, &job, &mut result);
                let _ = tx.send(result);
            })
            .expect("spawn experiment lane thread");
        self.lane_thread = Some(handle.thread().clone());
        self.lane_started = Some(Instant::now());
        Some(line)
    }
    /// Cancels the experiment under measurement; the lane reports it as
    /// stopped and the experiment stays pending for the next daemon.
    pub(crate) fn cancel_lane(&self) {
        if let Some(ctx) = &self.lane_ctx {
            ctx.cancel();
        }
    }
    /// Collects the lane's result once it is in.
    fn drain_lane(&mut self, s: &hive_store::Store) -> Vec<String> {
        let Some(rx) = &self.lane else {
            return Vec::new();
        };
        match rx.try_recv() {
            Ok(result) => {
                self.lane = None;
                self.lane_ctx = None;
                self.lane_thread = None;
                self.lane_started = None;
                self.lane_job.clear();
                let retry = experiment_retry(s, &result.state, &result.note);
                self.lane_tried
                    .insert(result.job.clone(), (Instant::now(), retry));
                vec![Self::lane_result_line(&result, retry)]
            }
            Err(_) => Vec::new(),
        }
    }
    /// Takes the pass's result in and clears the pass so the next one can
    /// start. Both readers of the pass channel end here: `drain` on its
    /// tick, and the daemon's idle wait, which selects on the same channel
    /// to wake when the pass ends - the message it receives is this result,
    /// and swallowing it left `done` set for good: no pass ran again, the
    /// pass's lines were lost, and finished jobs landed only at the next
    /// daemon start. A closed channel (the thread ended without a result)
    /// clears the pass too, so no pass can wedge the daemon by dying.
    pub(crate) fn pass_done(&mut self, msg: Result<PassResult, crossbeam_channel::RecvError>) {
        self.done = None;
        self.pass_started = None;
        self.pass_ctx = None;
        self.pass_thread = None;
        match msg {
            Ok((pass, held)) => {
                if let Some(held) = held {
                    self.held = held;
                }
                self.lines.extend(pass);
            }
            Err(_) => self.lines.push(
                "landing maintenance pass ended without a result; the next pass starts".into(),
            ),
        }
    }
    pub(crate) fn drain(&mut self, s: &hive_store::Store) -> Vec<String> {
        let mut lines = std::mem::take(&mut self.lines);
        lines.extend(self.drain_lane(s));
        let Some(rx) = &self.done else {
            return lines;
        };
        match rx.try_recv() {
            Ok(msg) => self.pass_done(Ok(msg)),
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                self.pass_done(Err(crossbeam_channel::RecvError))
            }
            Err(crossbeam_channel::TryRecvError::Empty) => {}
        }
        lines.extend(std::mem::take(&mut self.lines));
        lines
    }
    /// The watchdog over the running pass. Past `PASS_DEADLINE` the pass's
    /// token has expired by itself; this notes it once (`Ok(Some(line))`,
    /// naming the stage) so the daemon logs it. A pass still running
    /// `RESTART_DRAIN` later is stuck where no budget reaches, and the
    /// daemon should restart: `Err(line)` says why.
    pub(crate) fn stuck(&mut self) -> Result<Option<String>, String> {
        let (Some(_), Some(started)) = (&self.done, self.pass_started) else {
            return Ok(None);
        };
        let ran = started.elapsed();
        if ran < PASS_DEADLINE {
            return Ok(None);
        }
        let stage = self
            .pass_stage
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if ran >= PASS_DEADLINE + RESTART_DRAIN {
            if self.pass_restart_noted {
                return Ok(None);
            }
            self.pass_restart_noted = true;
            return Err(format!(
                "landing maintenance has run for {} and did not stop {} after its cancellation (at: {stage}); exiting with code 3 so the service restarts it and the landings resume",
                hive_cli::format_duration(ran),
                hive_cli::format_duration(RESTART_DRAIN)
            ));
        }
        if self.pass_noted {
            return Ok(None);
        }
        self.pass_noted = true;
        if let Some(ctx) = &self.pass_ctx {
            ctx.cancel();
        }
        Ok(Some(format!(
            "landing maintenance has run for {} (at: {stage}); cancelled so the next pass can start - every job landed so far stays landed, the rest wait for it",
            hive_cli::format_duration(ran)
        )))
    }
    /// Waits for the pass, the landing workers and the lane to finish, and
    /// never for good. Past `deadline` whatever still runs is cancelled
    /// through `ctx` (the flag says so). Once `ctx` is cancelled - here or
    /// by the caller - they share one grace (the workers' `cancel_grace`) to
    /// stop; then the commands each still waits in are ended, and what has
    /// not returned soon after is left behind with a line naming where it
    /// was. A restart once sat 3h17m in this wait on a git nothing killed.
    #[cfg(test)]
    pub(crate) fn finish(
        &mut self,
        s: &hive_store::Store,
        ctx: &hive_bus::CancellationToken,
        deadline: Option<Instant>,
    ) -> (Vec<String>, bool) {
        self.finish_beating(s, ctx, deadline, &|| {})
    }

    /// [`finish`](Self::finish), calling `beat` about once a second while
    /// it waits on work still uncancelled (the daemon's watchdog beat): a
    /// wait the daemon allows is not taken for a wedge; past the
    /// cancellation the wait is bounded and does not beat.
    pub(crate) fn finish_beating(
        &mut self,
        s: &hive_store::Store,
        ctx: &hive_bus::CancellationToken,
        deadline: Option<Instant>,
        beat: &dyn Fn(),
    ) -> (Vec<String>, bool) {
        let mut lines = std::mem::take(&mut self.lines);
        let mut cut = false;
        let mut settle = Settle::new(self.cancel_grace.unwrap_or(CANCEL_GRACE));
        if let Some(rx) = self.done.take() {
            let started = self.pass_started.take();
            self.pass_ctx = None;
            let thread = self.pass_thread.take();
            match recv_by(
                &rx,
                ctx,
                deadline,
                &mut cut,
                &mut settle,
                thread.as_ref(),
                beat,
            ) {
                Received::Got((pass, held)) => {
                    if let Some(held) = held {
                        self.held = held;
                    }
                    lines.extend(pass);
                }
                Received::Closed => {}
                Received::LeftBehind(killed) => {
                    let stage = self
                        .pass_stage
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    lines.push(left_behind_line(
                        "landing maintenance",
                        &stage,
                        started.map(|at| at.elapsed()).unwrap_or_default(),
                        &killed,
                    ));
                }
            }
        }
        if let Some(rx) = self.lane.take() {
            let thread = self.lane_thread.take();
            let got = recv_by(
                &rx,
                ctx,
                deadline,
                &mut cut,
                &mut settle,
                thread.as_ref(),
                beat,
            );
            self.lane_ctx = None;
            let job = std::mem::take(&mut self.lane_job);
            let started = self.lane_started.take();
            match got {
                Received::Got(result) => lines.push(Self::lane_result_line(
                    &result,
                    experiment_retry(s, &result.state, &result.note),
                )),
                Received::Closed => {}
                Received::LeftBehind(killed) => {
                    lines.push(left_behind_line(
                        &format!("landing experiment {job}"),
                        "measuring on the experiment lane",
                        started.map(|at| at.elapsed()).unwrap_or_default(),
                        &killed,
                    ));
                }
            }
        }
        (lines, cut)
    }

    fn lane_result_line(result: &LaneResult, retry: Duration) -> String {
        if retry.is_zero() || result.state == LANE_HELD {
            format!("landing {}: {}", result.state, result.note)
        } else {
            format!(
                "landing {}: {}; retry in {}",
                result.state,
                result.note,
                hive_cli::format_duration(retry)
            )
        }
    }
}

/// How long what a shutdown cancelled gets to stop on its own before the
/// commands it waits in are ended.
pub(crate) const CANCEL_GRACE: Duration = Duration::from_secs(30);
/// How long a thread gets to return once its commands were ended, at most.
pub(crate) const DETACH_SETTLE: Duration = Duration::from_secs(5);

/// The grace a shutdown gives what it cancelled, shared by every part of
/// it: counted once from when the cancellation was first seen, so a pass, a
/// worker and the lane stuck together cost one grace, not three.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Settle {
    grace: Duration,
    since: Option<Instant>,
}

impl Settle {
    pub(crate) fn new(grace: Duration) -> Self {
        Settle { grace, since: None }
    }

    /// When the grace ends; the first call notes the cancellation.
    pub(crate) fn until(&mut self) -> Instant {
        *self.since.get_or_insert_with(Instant::now) + self.grace
    }

    /// How long a thread gets to return once its commands were ended.
    pub(crate) fn after_kill(&self) -> Instant {
        Instant::now() + self.grace.clamp(Duration::from_millis(500), DETACH_SETTLE)
    }

    /// Ends the commands `thread` waits in (see [`crate::proc::end_groups_of`]).
    pub(crate) fn end_groups_of(&self, thread: &std::thread::Thread) -> Vec<String> {
        crate::proc::end_groups_of(
            thread.id(),
            crate::proc::TIMEOUT_KILL_GRACE.min(self.grace.max(Duration::from_millis(100))),
        )
    }
}

/// The line for a thread a shutdown leaves behind: what, where it was, how
/// long it ran and which of its commands were ended.
pub(crate) fn left_behind_line(
    what: &str,
    stage: &str,
    ran: Duration,
    killed: &[String],
) -> String {
    let killed = if killed.is_empty() {
        String::new()
    } else {
        format!(" (ended: {})", killed.join(", "))
    };
    format!(
        "{what}: still at {stage} after {} and its cancellation{killed}; left behind so the daemon can go",
        hive_cli::format_duration(Duration::from_secs(ran.as_secs()))
    )
}

/// What a bounded receive got.
#[derive(Debug)]
pub(crate) enum Received<T> {
    Got(T),
    /// The thread ended without sending.
    Closed,
    /// The thread did not answer by the end of the shutdown's grace and was
    /// left behind; the commands it waited in that were ended.
    LeftBehind(Vec<String>),
}

/// Receives one message, never waiting for good. While `ctx` is live and
/// there is no `deadline` it waits for the message; when `deadline` passes
/// first it cancels `ctx` and notes the cut. Once `ctx` is cancelled the
/// sender has until the shutdown's grace (`settle`) to answer; then the
/// commands `thread` waits in are ended and it gets a moment more before it
/// is left behind.
pub(crate) fn recv_by<T>(
    rx: &crossbeam_channel::Receiver<T>,
    ctx: &hive_bus::CancellationToken,
    deadline: Option<Instant>,
    cut: &mut bool,
    settle: &mut Settle,
    thread: Option<&std::thread::Thread>,
    beat: &dyn Fn(),
) -> Received<T> {
    let done = ctx.done();
    let timer = match deadline {
        Some(at) => crossbeam_channel::at(at),
        None => crossbeam_channel::never(),
    };
    let ticks = crossbeam_channel::tick(Duration::from_secs(1));
    while !ctx.is_cancelled() {
        crossbeam_channel::select! {
            recv(rx) -> msg => return msg.map_or(Received::Closed, Received::Got),
            recv(timer) -> _ => {
                ctx.cancel();
                *cut = true;
            },
            recv(done) -> _ => {},
            recv(ticks) -> _ => beat(),
        }
    }
    match rx.recv_deadline(settle.until()) {
        Ok(v) => return Received::Got(v),
        Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return Received::Closed,
        Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
    }
    let killed = thread.map(|t| settle.end_groups_of(t)).unwrap_or_default();
    if !killed.is_empty() {
        match rx.recv_deadline(settle.after_kill()) {
            Ok(v) => return Received::Got(v),
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return Received::Closed,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
        }
    }
    *cut = true;
    Received::LeftBehind(killed)
}

/// How long the lane keeps retrying a deferred experiment.
pub(crate) fn experiment_deferral_bound(s: &hive_store::Store) -> Duration {
    Duration::from_secs(
        60 * setting_minutes(s, "lane.retry_minutes", 20) as u64 * EXPERIMENT_DEFERRAL_RETRIES,
    )
}

/// When the experiment was first deferred for a reason of its own, if ever.
/// A governor hold is the machine's reason, not the experiment's, and does
/// not start the clock.
fn first_own_deferral(q: &(impl crate::util::Querier + ?Sized), job: &str) -> Option<String> {
    crate::util::query_rows(
        q,
        "SELECT at, json_extract(detail, '$.note') AS note FROM events
         WHERE action = 'land.deferred' AND json_valid(detail) AND json_extract(detail, '$.job') = ?
           AND json_extract(detail, '$.state') = 'deferred'
         ORDER BY at ASC, seq ASC",
        &[&job],
    )
    .unwrap_or_default()
    .into_iter()
    .find(|r| !crate::daemon_load::is_hold_note(&r.str("note")))
    .map(|r| r.str("at"))
}

/// Records a lane outcome that leaves the experiment pending as a
/// `land.deferred` event; the terminal states write their own events. An
/// experiment deferred for longer than `experiment_deferral_bound` is given
/// up instead: its job fails with a `land.missing` event naming the wait and
/// the last reason, and `result` says so; the branch stays for review.
fn record_lane_outcome(
    s: &hive_store::Store,
    actor: &str,
    project: &Row,
    job: &Row,
    result: &mut LaneResult,
) {
    let repeat_key = lane_repeat_key(&result.project, &result.branch);
    if TERMINAL_STATES.contains(&result.state.as_str()) {
        crate::repeat_hold::clear(s, &repeat_key);
        return;
    }
    let Ok(conn) = s.conn() else {
        return;
    };
    let now = s.now();
    if result.state == "deferred"
        && !crate::daemon_load::is_hold_note(&result.note)
        && let Some(first) = first_own_deferral(&conn, &result.job)
    {
        let waited = crate::util::must_iso(&now) - crate::util::must_iso(&first);
        let bound = experiment_deferral_bound(s);
        if waited.to_std().unwrap_or_default() >= bound {
            let why = format!(
                "experiment {} was deferred for {} since {first} and still does not land ({}); the lane gives it up after {EXPERIMENT_DEFERRAL_RETRIES} retries of lane.retry_minutes - the branch stays for review",
                result.branch,
                crate::util::format_minutes(waited.num_minutes()),
                result.note
            );
            let run = crate::experiment::last_run_id(s, result.job.clone());
            match crate::landing_evidence::fail_missing_experiment(
                s,
                project.clone(),
                job.clone(),
                actor.to_string(),
                run,
                String::new(),
                why.clone(),
            ) {
                Ok(()) => {
                    result.state = "missing".into();
                    result.note = why;
                    return;
                }
                Err(e) => {
                    result.note = format!(
                        "{}; could not give it up: {}",
                        result.note,
                        crate::run::err_message(&e)
                    );
                }
            }
        }
    }
    let wait = experiment_retry(s, &result.state, &result.note);
    crate::util::event_at(
        &conn,
        &now,
        actor,
        "land.deferred",
        &result.branch,
        serde_json::json!({
            "project": result.project,
            "job": result.job,
            "state": result.state,
            "note": result.note,
            "retry_after_min": wait.as_secs() / 60,
        }),
    );
    drop(conn);
    if lane_outcome_repeats(&result.state, &result.note) {
        let r = crate::repeat_hold::record(
            s,
            &repeat_key,
            &result.note,
            &lane_repeat_input(project, &result.branch),
            "",
            crate::repeat_hold::REPEAT_LIMIT,
            actor,
            &now,
        );
        if r.held_now {
            let def = crate::baseline::default_branch(project.clone());
            result.state = LANE_HELD.into();
            result.note = format!(
                "{} {}; not tried again until it or {def} moves (`hive land --project {}` retries now)",
                result.branch,
                r.tally.text(),
                result.project
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::*;
    use crate::test_helpers_daemon::*;

    fn set_retry_setting(s: &hive_store::Store, key: &str, value: &str) {
        exec1(
            s,
            "INSERT INTO settings (name, value, updated_at, updated_by) VALUES (?, ?, ?, 'test')
             ON CONFLICT(name) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at, updated_by = excluded.updated_by",
            &[&key, &value, &TEST_NOW],
        );
    }

    #[test]
    fn a_deferred_experiment_is_given_up_once_it_has_waited_the_bound() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        let (proj, dir) = new_bare_repo(&s);
        set_retry_setting(&s, "lane.retry_minutes", "20");
        let bound_minutes = 20.0 * EXPERIMENT_DEFERRAL_RETRIES as f64;
        let long_ago = crate::util::plus_minutes(TEST_NOW, -(bound_minutes + 5.0));
        pending_experiment(&s, &dir, "first", &long_ago);
        let job = crate::jobs::job_row(&*s.conn().unwrap(), "first".into());
        let deferred = LaneResult {
            project: "proj".into(),
            job: "first".into(),
            branch: "evolve/first".into(),
            state: "deferred".into(),
            note: "setup failed on local: pnpm install exited 1".into(),
        };
        let deferral_at = |at: &str, note: &str| {
            crate::util::event_at(
                &*s.conn().unwrap(),
                at,
                "daemon",
                "land.deferred",
                "evolve/first",
                serde_json::json!({"project": "proj", "job": "first", "state": "deferred", "note": note}),
            );
        };
        // A governor hold long ago is the machine's reason, not the
        // experiment's: the clock has not started, so this deferral is
        // recorded and the experiment stays pending.
        deferral_at(
            &long_ago,
            &format!(
                "{}load 30.0 on 12 CPUs is over the line 24",
                crate::daemon_load::HOLD_PREFIX
            ),
        );
        let mut result = deferred.clone();
        record_lane_outcome(&s, "daemon", &proj, &job, &mut result);
        assert_eq!(result.state, "deferred", "{result:?}");
        assert_eq!(
            crate::jobs::job_row(&*s.conn().unwrap(), "first".into()).str("status"),
            "done"
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'land.deferred' AND json_extract(detail, '$.job') = 'first'",
                &[],
            ),
            2
        );
        // A stop past the bound is not the experiment's doing either.
        deferral_at(&long_ago, "base check failed: cargo test exited 101");
        let mut stopped = deferred.clone();
        stopped.state = "stopped".into();
        stopped.note = "daemon stopping".into();
        record_lane_outcome(&s, "daemon", &proj, &job, &mut stopped);
        assert_eq!(stopped.state, "stopped", "{stopped:?}");
        // Deferred again a day after its own first deferral: the lane gives
        // the experiment up with the wait and the last reason on record.
        let mut result = deferred.clone();
        record_lane_outcome(&s, "daemon", &proj, &job, &mut result);
        assert_eq!(result.state, "missing", "{result:?}");
        assert!(
            result.note.contains("deferred for 24h05m")
                && result.note.contains("pnpm install exited 1")
                && result.note.contains("gives it up"),
            "{}",
            result.note
        );
        let failed = crate::jobs::job_row(&*s.conn().unwrap(), "first".into());
        assert_eq!(failed.str("status"), "failed");
        assert!(failed.str("result").contains("gives it up"), "{failed:?}");
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'land.missing' AND json_extract(detail, '$.job') = 'first'",
                &[],
            ),
            1
        );
        let line = DaemonMaintenance::lane_result_line(
            &result,
            experiment_retry(&s, &result.state, &result.note),
        );
        assert!(
            line.starts_with("landing missing: experiment evolve/first was deferred for"),
            "{line}"
        );
    }

    #[test]
    fn experiment_retry_by_state() {
        let s = new_store();
        assert_eq!(experiment_retry(&s, "landed", ""), Duration::ZERO);
        assert_eq!(experiment_retry(&s, "dropped", ""), Duration::ZERO);
        assert_eq!(
            experiment_retry(&s, "locked", ""),
            Duration::from_secs(2 * 60)
        );
        assert_eq!(
            experiment_retry(&s, "stopped", ""),
            Duration::from_secs(2 * 60)
        );
        assert_eq!(
            experiment_retry(&s, "deferred", "verify failed"),
            Duration::from_secs(20 * 60)
        );
        assert_eq!(
            experiment_retry(&s, "error", "database is locked"),
            Duration::from_secs(2 * 60)
        );
        assert_eq!(
            experiment_retry(
                &s,
                "deferred",
                "evolve/B-1 not landed: measuring waits - machine saturated: load 40.0 on 12 CPUs is over the line 24"
            ),
            Duration::from_secs(2 * 60),
            "a measurement the governor held retries with the load, not the long retry"
        );
        // A measurement that yielded to a due build (TASK-198) carries on
        // soon after the restart, not twenty minutes later.
        assert_eq!(
            experiment_retry(
                &s,
                "deferred",
                &format!(
                    "measuring main failed: {}",
                    hive_evolve::measure::YIELD_ERROR
                )
            ),
            Duration::from_secs(2 * 60)
        );
        set_retry_setting(&s, "lane.retry_minutes", "7");
        set_retry_setting(&s, "lane.short_retry_minutes", "3");
        assert_eq!(
            experiment_retry(&s, "error", "verify failed"),
            Duration::from_secs(7 * 60)
        );
        assert_eq!(
            experiment_retry(&s, "error", "rate limit"),
            Duration::from_secs(3 * 60)
        );
    }

    fn set_unfit_reprobe_minutes(s: &hive_store::Store, minutes: &str) {
        exec1(
            s,
            "INSERT INTO settings (name, value, updated_at, updated_by) VALUES ('daemon.unfit_reprobe_minutes', ?, ?, ?) ON CONFLICT(name) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at, updated_by = excluded.updated_by",
            &[&minutes, &TEST_NOW, &hive_store::HUMAN_AGENT],
        );
    }

    #[test]
    fn daemon_reprobe_clears_unfit_mark_and_waiting_job_can_lease() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        set_unfit_reprobe_minutes(&s, "60");
        let (proj, _) = new_bare_repo(&s);
        let slug = proj.str("slug");
        crate::jobs::add_job(
            &s,
            slug.clone(),
            "task".into(),
            "Held job".into(),
            "wait for daemon reprobe".into(),
            0,
            0,
            "test".into(),
            hive_store::HUMAN_AGENT.into(),
            false,
        )
        .unwrap();
        crate::recipe::mark_unfit(
            &s.conn().unwrap(),
            TEST_NOW,
            crate::executor::LOCAL_EXECUTOR,
            &slug,
            "setup:Gemfile.lock",
        );
        s.set_setting(hive_store::HUMAN_AGENT, "daemon.min_free_mb", "0")
            .unwrap();
        let now = crate::util::plus_minutes(TEST_NOW, 61.0);
        let lines = tend_unfit_reprobes(&s, now.clone(), "daemon".into());
        assert!(
            lines
                .iter()
                .any(|line| line.contains("cleared by a passing probe")),
            "lines = {lines:?}"
        );
        assert!(
            crate::recipe::unfit_projects(
                &s.conn().unwrap(),
                crate::executor::LOCAL_EXECUTOR,
                &now
            )
            .is_empty()
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'executor.fit' AND subject = 'local' AND detail LIKE '%daemon%'",
                &[]
            ),
            1
        );
        let (job, _, why) = crate::run::take_job(
            &s,
            "aurora",
            "",
            "",
            false,
            &now,
            crate::executor::LOCAL_EXECUTOR,
            &[],
            &Default::default(),
            &[],
        )
        .unwrap();
        assert!(!job.0.is_empty(), "why = {why}");
    }

    #[test]
    fn daemon_reprobe_skips_marks_without_queued_jobs() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        set_unfit_reprobe_minutes(&s, "60");
        let (proj, _) = new_bare_repo(&s);
        let slug = proj.str("slug");
        crate::recipe::mark_unfit(
            &s.conn().unwrap(),
            TEST_NOW,
            crate::executor::LOCAL_EXECUTOR,
            &slug,
            "setup:Gemfile.lock",
        );
        s.set_setting(
            hive_store::HUMAN_AGENT,
            "daemon.min_free_mb",
            &i32::MAX.to_string(),
        )
        .unwrap();
        let now = crate::util::plus_minutes(TEST_NOW, 61.0);
        let lines = tend_unfit_reprobes(&s, now.clone(), "daemon".into());
        assert!(lines.is_empty(), "lines = {lines:?}");
        let marks = crate::recipe::unfit_marks(&s.conn().unwrap());
        assert_eq!(
            marks[crate::executor::LOCAL_EXECUTOR][&slug]
                .get("n")
                .map(String::as_str),
            Some("0")
        );
    }

    #[test]
    fn daemon_reprobe_drops_marks_of_a_removed_machine_once() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        set_unfit_reprobe_minutes(&s, "60");
        let (proj, _) = new_bare_repo(&s);
        let slug = proj.str("slug");
        crate::jobs::add_job(
            &s,
            slug.clone(),
            "task".into(),
            "Held job".into(),
            "wait for daemon reprobe".into(),
            0,
            0,
            "test".into(),
            hive_store::HUMAN_AGENT.into(),
            false,
        )
        .unwrap();
        let conn = s.conn().unwrap();
        crate::recipe::mark_unfit(&conn, TEST_NOW, "hands-gone", &slug, "cargo");
        crate::recipe::mark_unfit(
            &conn,
            TEST_NOW,
            crate::executor::LOCAL_EXECUTOR,
            &slug,
            "setup:Gemfile.lock",
        );
        // Not due yet: the local mark is left alone, the removed machine's
        // marks go all the same.
        let lines = tend_unfit_reprobes(&s, TEST_NOW.to_string(), "daemon".into());
        assert_eq!(
            lines,
            vec![format!(
                "unfit marks on hands-gone dropped: the machine was removed ({slug})"
            )]
        );
        let marks = crate::recipe::unfit_marks(&conn);
        assert!(!marks.contains_key("hands-gone"), "{marks:?}");
        assert!(
            marks.contains_key(crate::executor::LOCAL_EXECUTOR),
            "{marks:?}"
        );
        // Said once: the next pass, due or not, says nothing of it.
        let later = crate::util::plus_minutes(TEST_NOW, 600.0);
        s.set_setting(
            hive_store::HUMAN_AGENT,
            "daemon.min_free_mb",
            &i32::MAX.to_string(),
        )
        .unwrap();
        let again = tend_unfit_reprobes(&s, later, "daemon".into());
        assert!(again.iter().all(|l| !l.contains("hands-gone")), "{again:?}");
    }

    #[test]
    fn daemon_reprobe_failure_keeps_mark_and_bumps_backoff() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        set_unfit_reprobe_minutes(&s, "60");
        let (proj, _) = new_bare_repo(&s);
        let slug = proj.str("slug");
        crate::jobs::add_job(
            &s,
            slug.clone(),
            "task".into(),
            "Held job".into(),
            "wait for daemon reprobe".into(),
            0,
            0,
            "test".into(),
            hive_store::HUMAN_AGENT.into(),
            false,
        )
        .unwrap();
        crate::recipe::mark_unfit(
            &s.conn().unwrap(),
            TEST_NOW,
            crate::executor::LOCAL_EXECUTOR,
            &slug,
            "setup:Gemfile.lock",
        );
        s.set_setting(
            hive_store::HUMAN_AGENT,
            "daemon.min_free_mb",
            &i32::MAX.to_string(),
        )
        .unwrap();
        let now = crate::util::plus_minutes(TEST_NOW, 61.0);
        let lines = tend_unfit_reprobes(&s, now.clone(), "daemon".into());
        assert!(
            lines.iter().any(|line| line.contains("failed:")),
            "lines = {lines:?}"
        );
        let marks = crate::recipe::unfit_marks(&s.conn().unwrap());
        let mark = &marks[crate::executor::LOCAL_EXECUTOR][&slug];
        assert_eq!(mark.get("n").map(String::as_str), Some("1"));
        assert_eq!(mark.get("at").map(String::as_str), Some(now.as_str()));
    }

    /// A directory with a fake `uv` that answers and a fake `composer` that
    /// does not, first on PATH: the tool the owner installed, and a shim that
    /// is there but broken.
    fn fake_tools_on_path() -> (tempfile::TempDir, hive_testutil::SetenvGuard) {
        let bin = tempfile::tempdir().unwrap();
        for (name, body) in [
            ("uv", "#!/bin/sh\necho uv 0.1\n"),
            ("composer", "#!/bin/sh\nexit 1\n"),
        ] {
            let path = bin.path().join(name);
            std::fs::write(&path, body).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        let path = format!(
            "{}:{}",
            bin.path().display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let guard = hive_testutil::setenv("PATH", path);
        (bin, guard)
    }

    #[test]
    fn daemon_reprobe_keeps_a_mark_whose_tool_is_still_missing() {
        let _serial = crate::test_helpers::serial();
        let (_bin, _path) = fake_tools_on_path();
        let s = new_store();
        set_unfit_reprobe_minutes(&s, "60");
        let (proj, _) = new_bare_repo(&s);
        let slug = proj.str("slug");
        crate::jobs::add_job(
            &s,
            slug.clone(),
            "task".into(),
            "Held job".into(),
            "wait for daemon reprobe".into(),
            0,
            0,
            "test".into(),
            hive_store::HUMAN_AGENT.into(),
            false,
        )
        .unwrap();
        s.set_setting(hive_store::HUMAN_AGENT, "daemon.min_free_mb", "0")
            .unwrap();
        let local = crate::executor::LOCAL_EXECUTOR;
        let now = crate::util::plus_minutes(TEST_NOW, 61.0);
        let conn = s.conn().unwrap();
        // (mark, what the re-probe says, whether the mark stays)
        for (tool, said, kept) in [
            (
                "tool:nosuchtool-hive@1",
                "still lacks nosuchtool-hive@1",
                true,
            ),
            ("composer", "still lacks composer", true),
            ("uv", "cleared by a passing probe", false),
            ("setup:Gemfile.lock", "cleared by a passing probe", false),
        ] {
            crate::recipe::mark_unfit(&conn, TEST_NOW, local, &slug, tool);
            let lines = tend_unfit_reprobes(&s, now.clone(), "daemon".into());
            assert!(
                lines.iter().any(|line| line.contains(said)),
                "{tool}: lines = {lines:?}"
            );
            let marks = crate::recipe::unfit_marks(&conn);
            let mark = marks.get(local).and_then(|m| m.get(&slug));
            if kept {
                let mark = mark.unwrap_or_else(|| panic!("{tool}: mark cleared"));
                assert_eq!(mark.get("n").map(String::as_str), Some("1"), "{tool}");
                assert_eq!(mark.get("at").map(String::as_str), Some(TEST_NOW), "{tool}");
                assert!(
                    lines.iter().any(|line| line.contains("the mark stays")),
                    "{tool}: lines = {lines:?}"
                );
                // The next re-probe waits twice as long, like after a failed probe.
                let again = tend_unfit_reprobes(&s, now.clone(), "daemon".into());
                assert!(again.is_empty(), "{tool}: again = {again:?}");
                crate::recipe::clear_unfit_project(&conn, &now, local, &slug, "test", "");
            } else {
                assert!(mark.is_none(), "{tool}: mark stayed: {mark:?}");
            }
        }
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'executor.fit' AND subject = 'local' AND detail LIKE '%daemon%'",
                &[]
            ),
            2
        );
        // A pin the recipe no longer lists is stale: the probe clears it.
        crate::env::env_set(
            &s,
            proj.clone(),
            recipe_with(Some(&["other-tool@1"]), None, None, None, ""),
            hive_store::HUMAN_AGENT.into(),
            "store".into(),
            String::new(),
        )
        .unwrap();
        crate::recipe::mark_unfit(&conn, TEST_NOW, local, &slug, "tool:nosuchtool-hive@1");
        let lines = tend_unfit_reprobes(&s, now.clone(), "daemon".into());
        assert!(
            lines
                .iter()
                .any(|line| line.contains("cleared by a passing probe")),
            "lines = {lines:?}"
        );
        assert!(crate::recipe::unfit_marks(&conn).is_empty());
        // The owner's own probe keeps a still-missing tool's mark too, and says so.
        crate::recipe::mark_unfit(&conn, TEST_NOW, local, &slug, "composer");
        let (ok, note) =
            crate::executor::probe_executor(&s, local, hive_store::HUMAN_AGENT, &now).unwrap();
        assert!(
            ok && note.contains("mark kept for proj: still lacks composer"),
            "{ok} {note}"
        );
        assert!(!note.contains("unfit_cleared"), "{note}");
        let marks = crate::recipe::unfit_marks(&conn);
        assert_eq!(marks[local][&slug].get("n").map(String::as_str), Some("0"));
    }

    #[test]
    fn daemon_reprobe_asks_remote_hands_about_the_tool() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        set_unfit_reprobe_minutes(&s, "60");
        let (proj, _) = new_bare_repo(&s);
        let slug = proj.str("slug");
        crate::jobs::add_job(
            &s,
            slug.clone(),
            "task".into(),
            "Held job".into(),
            "wait for daemon reprobe".into(),
            0,
            0,
            "test".into(),
            hive_store::HUMAN_AGENT.into(),
            false,
        )
        .unwrap();
        s.set_setting(hive_store::HUMAN_AGENT, "daemon.min_free_mb", "0")
            .unwrap();
        let workdir = tempfile::tempdir().unwrap();
        crate::executor::add_executor(
            &s,
            TEST_NOW,
            "hands",
            "hive@hands",
            &workdir.path().display().to_string(),
            1,
            "*",
            hive_store::HUMAN_AGENT,
        )
        .unwrap();
        let now = crate::util::plus_minutes(TEST_NOW, 61.0);
        let conn = s.conn().unwrap();
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        // (what the hands answer to `tool`, whether the mark stays)
        for (answer, kept) in [
            (
                (1, "", "mise ERROR nosuchtool-hive@1 is not installed"),
                true,
            ),
            ((2, "", "verb not allowed: tool"), false),
            ((0, "/home/hive/.local/share/mise/installs/x", ""), false),
        ] {
            let asked2 = asked.clone();
            let _ssh = crate::test_helpers_hands::install_run_ssh(
                move |_cancel, argv: &[String], _stdin: &[u8], _timeout| {
                    let text = argv
                        .last()
                        .and_then(|v| v.strip_prefix("b64 "))
                        .and_then(|v| {
                            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, v)
                                .ok()
                        })
                        .map(|v| String::from_utf8_lossy(&v).replace('\0', " "))
                        .unwrap_or_else(|| argv.join(" "));
                    if text.starts_with("probe") {
                        return Ok((0, "hands=ok hive=ok git=ok harness=yes keys_ok=yes keys=- remotes=0 disk_free_mb=20480".into(), String::new()));
                    }
                    asked2.lock().unwrap().push(text.trim().to_string());
                    Ok((answer.0, answer.1.to_string(), answer.2.to_string()))
                },
            );
            crate::recipe::mark_unfit(&conn, TEST_NOW, "hands", &slug, "tool:nosuchtool-hive@1");
            let lines = tend_unfit_reprobes(&s, now.clone(), "daemon".into());
            let marks = crate::recipe::unfit_marks(&conn);
            let mark = marks.get("hands").and_then(|m| m.get(&slug));
            if kept {
                assert!(mark.is_some(), "{answer:?}: lines = {lines:?}");
                assert!(
                    lines
                        .iter()
                        .any(|line| line.contains("still lacks nosuchtool-hive@1")),
                    "{answer:?}: lines = {lines:?}"
                );
                crate::recipe::clear_unfit_project(&conn, &now, "hands", &slug, "test", "");
            } else {
                assert!(mark.is_none(), "{answer:?}: lines = {lines:?}");
            }
        }
        let asked = asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 3, "{asked:?}");
        assert!(
            asked
                .iter()
                .all(|a| a == "tool export MISE_YES=1; mise where nosuchtool-hive@1"),
            "{asked:?}"
        );
    }

    #[test]
    fn unfit_reprobe_interval_doubles_and_caps() {
        let mark = BTreeMap::from([
            ("at".to_string(), TEST_NOW.to_string()),
            ("n".to_string(), "1".to_string()),
            ("tool".to_string(), "setup:Gemfile.lock".to_string()),
        ]);
        assert!(!unfit_reprobe_due(
            &mark,
            &crate::util::plus_minutes(TEST_NOW, 119.0),
            60
        ));
        assert!(unfit_reprobe_due(
            &mark,
            &crate::util::plus_minutes(TEST_NOW, 121.0),
            60
        ));
        let capped = BTreeMap::from([
            ("at".to_string(), TEST_NOW.to_string()),
            ("n".to_string(), "8".to_string()),
            ("tool".to_string(), "setup:Gemfile.lock".to_string()),
        ]);
        assert!(unfit_reprobe_due(
            &capped,
            &crate::util::plus_minutes(TEST_NOW, 24.0 * 60.0 + 1.0),
            60
        ));
    }

    fn pending_experiment(s: &hive_store::Store, dir: &str, id: &str, at: &str) {
        pending_experiment_in(s, "proj", dir, id, at);
    }

    fn pending_experiment_in(s: &hive_store::Store, slug: &str, dir: &str, id: &str, at: &str) {
        run(dir, &["git", "branch", &format!("evolve/{id}"), "main"]);
        exec1(
            s,
            "INSERT INTO jobs (id, project, kind, title, status, branch, created_at, finished_at)
             VALUES (?, ?, 'experiment', 'Experiment', 'done', ?, ?, ?)",
            &[&id, &slug, &format!("evolve/{id}"), &at, &at],
        );
    }

    #[test]
    fn an_experiment_deferred_the_same_way_is_held_once_until_its_branch_or_main_moves() {
        let _serial = crate::test_helpers::serial();
        hive_bus::reset_default();
        let s = new_store();
        let (proj, dir) = new_bare_repo(&s);
        set_setting(&s, "landing", "agents");
        pending_experiment(&s, &dir, "first", TEST_NOW);
        let job = crate::jobs::job_row(&*s.conn().unwrap(), "first".into());
        let projects = vec![proj.clone()];
        let deferred = |sha: &str| LaneResult {
            project: "proj".into(),
            job: "first".into(),
            branch: "evolve/first".into(),
            state: "deferred".into(),
            note: format!(
                "experiment kept earlier (archive B-033) but evolve/first was delivered at {sha} already"
            ),
        };
        let held_events = || {
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'repeat.held' AND subject = 'evolve/first'",
                &[],
            )
        };
        let m = DaemonMaintenance::default();
        // The first tries are deferred as before, the sha changing each time.
        for (n, sha) in ["e515d18bc900", "386b5f0aa1", "d9620ab72519"]
            .iter()
            .enumerate()
        {
            let mut result = deferred(sha);
            record_lane_outcome(&s, "daemon", &proj, &job, &mut result);
            assert_eq!(result.state, "deferred", "try {}: {result:?}", n + 1);
            assert!(m.next_experiment(&s, &projects, TEST_NOW).is_some());
        }
        assert_eq!(held_events(), 0);
        // The fourth identical failure holds it, said once with the count
        // and the reason.
        let mut result = deferred("0a1b2c3d4e5f");
        record_lane_outcome(&s, "daemon", &proj, &job, &mut result);
        assert_eq!(result.state, LANE_HELD, "{result:?}");
        assert!(
            result
                .note
                .contains("failed 4 times the same way: experiment kept earlier (archive B-033)")
                && result
                    .note
                    .contains("not tried again until it or main moves"),
            "{}",
            result.note
        );
        let line = DaemonMaintenance::lane_result_line(
            &result,
            experiment_retry(&s, &result.state, &result.note),
        );
        assert!(
            line.starts_with("landing held: evolve/first failed 4 times"),
            "{line}"
        );
        assert!(!line.contains("retry in"), "{line}");
        assert_eq!(held_events(), 1);
        // The next passes neither measure it nor say it again.
        assert!(m.next_experiment(&s, &projects, TEST_NOW).is_none());
        assert!(m.next_experiment(&s, &projects, TEST_NOW).is_none());
        assert_eq!(held_events(), 1);
        assert_eq!(
            crate::repeat_hold::status_lines(&s).len(),
            1,
            "the hold is listed for hive status"
        );
        // A new commit on the branch is a new input: tried again.
        run(&dir, &["git", "checkout", "-q", "evolve/first"]);
        run(
            &dir,
            &["git", "commit", "-q", "--allow-empty", "-m", "another try"],
        );
        run(&dir, &["git", "checkout", "-q", "main"]);
        let (_, offered) = m
            .next_experiment(&s, &projects, TEST_NOW)
            .expect("a moved branch is tried again");
        assert_eq!(offered.str("id"), "first");
        // It fails the same way again: held again at once, not said twice.
        let mut result = deferred("ffff0000aaaa");
        record_lane_outcome(&s, "daemon", &proj, &job, &mut result);
        assert_eq!(result.state, "deferred", "{result:?}");
        assert!(m.next_experiment(&s, &projects, TEST_NOW).is_none());
        assert_eq!(held_events(), 1);
        // The default branch moving releases it too.
        run(
            &dir,
            &["git", "commit", "-q", "--allow-empty", "-m", "main moves"],
        );
        assert!(m.next_experiment(&s, &projects, TEST_NOW).is_some());
        // Landed at last: the run is forgotten.
        let mut landed = deferred("ffff0000aaaa");
        landed.state = "landed".into();
        record_lane_outcome(&s, "daemon", &proj, &job, &mut landed);
        assert!(crate::repeat_hold::tally(&s, &lane_repeat_key("proj", "evolve/first")).is_none());
    }

    #[test]
    fn next_experiment_skips_recent_attempts_and_held_projects() {
        let _serial = crate::test_helpers::serial();
        hive_bus::reset_default();
        let s = new_store();
        let (proj, dir) = new_bare_repo(&s);
        set_setting(&s, "landing", "agents");
        pending_experiment(&s, &dir, "first", TEST_NOW);
        pending_experiment(
            &s,
            &dir,
            "second",
            &crate::util::plus_minutes(TEST_NOW, 1.0),
        );
        exec1(
            &s,
            "INSERT INTO jobs (id, project, kind, title, status, branch, created_at, finished_at)
             VALUES ('plain', 'proj', 'task', 'Plain', 'done', 'hive/plain', ?, ?)",
            &[&TEST_NOW, &TEST_NOW],
        );
        let mut m = DaemonMaintenance::default();
        let projects = vec![proj];
        let (_, job) = m
            .next_experiment(&s, &projects, TEST_NOW)
            .expect("no experiment offered");
        assert_eq!(job.str("id"), "first", "plain job or wrong order");

        m.lane_tried.insert(
            "first".into(),
            (Instant::now(), Duration::from_secs(20 * 60)),
        );
        let (_, job) = m
            .next_experiment(&s, &projects, TEST_NOW)
            .expect("second experiment not offered");
        assert_eq!(job.str("id"), "second", "recent attempt was offered again");

        m.lane_tried.insert(
            "second".into(),
            (Instant::now(), Duration::from_secs(2 * 60)),
        );
        assert!(
            m.next_experiment(&s, &projects, TEST_NOW).is_none(),
            "experiments within their retry wait were offered"
        );

        m.lane_tried.insert(
            "first".into(),
            (
                Instant::now() - Duration::from_secs(20 * 60),
                Duration::from_secs(20 * 60),
            ),
        );
        let (_, job) = m
            .next_experiment(&s, &projects, TEST_NOW)
            .expect("expired retry wait still skipped");
        assert_eq!(job.str("id"), "first");

        crate::land::set_landing_retry(
            &s,
            "proj",
            &crate::util::plus_minutes(TEST_NOW, 30.0),
            "verify failed",
        );
        assert!(
            m.next_experiment(&s, &projects, TEST_NOW).is_none(),
            "project under a landing retry hold was offered"
        );
    }

    #[test]
    fn next_experiment_takes_turns_across_projects() {
        let _serial = crate::test_helpers::serial();
        hive_bus::reset_default();
        let s = new_store();
        let (a, a_dir) = new_bare_repo_named(&s, "a");
        let (z, z_dir) = new_bare_repo_named(&s, "z");
        set_setting(&s, "landing", "agents");
        // z's one experiment waits longer than any of a's.
        pending_experiment_in(&s, "z", &z_dir, "z-only", TEST_NOW);
        let m = DaemonMaintenance::default();
        let projects = vec![a, z];
        let mut served = Vec::new();
        for pick in 0..2 {
            // Slug a has a fresh pending experiment before every pick.
            let at = crate::util::plus_minutes(TEST_NOW, f64::from(pick + 1));
            pending_experiment_in(&s, "a", &a_dir, &format!("a-{pick}"), &at);
            let (project, job) = m
                .next_experiment(&s, &projects, TEST_NOW)
                .expect("no experiment offered");
            // What start_lane records when it starts the measurement.
            s.set_meta(LANE_SERVED_META, &project.str("slug")).unwrap();
            served.push(job.str("id"));
        }
        assert!(
            served.iter().any(|id| id == "z-only"),
            "slug z was starved by slug a: {served:?}"
        );
    }

    /// Every project has an experiment waiting and the daemon restarts after
    /// each measurement it starts: the walk goes on from the store instead of
    /// beginning at the first slug again, so the late project is reached.
    #[test]
    fn a_restarted_daemon_goes_on_with_the_lane_after_the_last_served_project() {
        let _serial = crate::test_helpers::serial();
        hive_bus::reset_default();
        let s = new_store();
        set_setting(&s, "landing", "agents");
        set_setting(&s, "daemon.min_free_mb", "0");
        let _calm = crate::daemon_load::pin_pressure(crate::daemon_load::CALM);
        let mut projects = Vec::new();
        for slug in ["a", "b", "z"] {
            let (project, dir) = new_bare_repo_named(&s, slug);
            pending_experiment_in(&s, slug, &dir, &format!("{slug}-first"), TEST_NOW);
            projects.push(project);
        }
        let old = hive_evolve::set_measure(Box::new(|_, _, _, _, _, _| {
            anyhow::bail!("the measurement does not matter here")
        }));
        let mut served = Vec::new();
        for _ in 0..4 {
            let cancel = hive_bus::CancellationToken::new();
            let mut m = DaemonMaintenance::default();
            m.start_lane(&cancel, &s, &projects, "daemon", TEST_NOW, false)
                .expect("the lane started nothing");
            served.push(m.lane_job.clone());
            m.finish(&s, &cancel, None);
        }
        let _ = hive_evolve::set_measure(old);
        assert_eq!(served, ["a-first", "b-first", "z-first", "a-first"]);

        // The last served project left the list: its place in the order holds.
        s.set_meta(LANE_SERVED_META, "c").unwrap();
        let (next, _) = DaemonMaintenance::default()
            .next_experiment(&s, &projects, TEST_NOW)
            .expect("no experiment offered");
        assert_eq!(next.str("slug"), "z");
    }

    #[test]
    fn start_lane_waits_for_the_load_governor_and_says_so_once() {
        let _serial = crate::test_helpers::serial();
        hive_bus::reset_default();
        let s = new_store();
        let (proj, dir) = new_bare_repo(&s);
        set_setting(&s, "landing", "agents");
        set_setting(&s, "daemon.min_free_mb", "0");
        pending_experiment(&s, &dir, "first", TEST_NOW);
        let cancel = hive_bus::CancellationToken::new();
        let projects = vec![proj];
        let mut m = DaemonMaintenance::default();
        let saturated = crate::daemon_load::pin_pressure(crate::daemon_load::Pressure {
            load1: Some(40.0),
            ..crate::daemon_load::CALM
        });
        let line = m
            .start_lane(&cancel, &s, &projects, "daemon", TEST_NOW, false)
            .expect("the hold was not said");
        assert!(
            line.contains(
                "landing experiment evolve/first (proj) waits: machine saturated: load 40.0 on"
            ),
            "line = {line}"
        );
        assert!(m.lane.is_none(), "lane started under a hold");
        assert!(
            m.start_lane(&cancel, &s, &projects, "daemon", TEST_NOW, false)
                .is_none(),
            "the hold was said twice"
        );
        drop(saturated);
        let _calm = crate::daemon_load::pin_pressure(crate::daemon_load::CALM);
        let (started_tx, started_rx) = crossbeam_channel::bounded::<()>(1);
        let old = hive_evolve::set_measure(Box::new(move |ctx, _s, _p, _r, _ref, _o| {
            let _ = started_tx.send(());
            while !ctx.is_cancelled() {
                std::thread::sleep(Duration::from_millis(5));
            }
            anyhow::bail!("context canceled")
        }));
        let line = m
            .start_lane(&cancel, &s, &projects, "daemon", TEST_NOW, false)
            .expect("lane did not start once the hold lifted");
        assert!(line.contains("measuring on the experiment lane"), "{line}");
        assert!(!m.lane_load_hold);
        started_rx
            .recv_timeout(test_wait(Duration::from_secs(10)))
            .expect("lane never measured");
        m.cancel_lane();
        let _ = m.finish(&s, &cancel, None);
        let _ = hive_evolve::set_measure(old);
    }

    #[test]
    fn start_lane_needs_agents_landing_and_an_idle_lane() {
        let _serial = crate::test_helpers::serial();
        hive_bus::reset_default();
        let s = new_store();
        let (proj, dir) = new_bare_repo(&s);
        pending_experiment(&s, &dir, "first", TEST_NOW);
        let cancel = hive_bus::CancellationToken::new();
        let projects = vec![proj];
        let mut m = DaemonMaintenance::default();
        set_setting(&s, "landing", "human");
        assert!(
            m.start_lane(&cancel, &s, &projects, "daemon", TEST_NOW, false)
                .is_none(),
            "lane started while landing is not agents"
        );
        set_setting(&s, "landing", "agents");
        assert!(
            m.start_lane(&cancel, &s, &projects, "daemon", TEST_NOW, true)
                .is_none(),
            "lane started on a dry run"
        );
        let (tx, rx) = crossbeam_channel::bounded(1);
        m.lane = Some(rx);
        assert!(
            m.start_lane(&cancel, &s, &projects, "daemon", TEST_NOW, false)
                .is_none(),
            "lane started while busy"
        );
        drop(tx);
        m.lane = None;
        let _reset = crate::test_helpers_selfupdate::ResetSelfUpdateGuard;
        crate::selfupdate::SELF_UPDATE_STATE
            .write()
            .unwrap()
            .lane_wait = true;
        assert!(
            m.start_lane(&cancel, &s, &projects, "daemon", TEST_NOW, false)
                .is_none(),
            "lane started while a self-update waits for it"
        );
        crate::selfupdate::SELF_UPDATE_STATE
            .write()
            .unwrap()
            .lane_wait = false;

        let (started_tx, started_rx) = crossbeam_channel::bounded::<()>(1);
        let old = hive_evolve::set_measure(Box::new(move |ctx, _s, _p, _r, _ref, _o| {
            let _ = started_tx.send(());
            while !ctx.is_cancelled() {
                std::thread::sleep(Duration::from_millis(5));
            }
            anyhow::bail!("context canceled")
        }));
        let line = m
            .start_lane(&cancel, &s, &projects, "daemon", TEST_NOW, false)
            .expect("idle lane did not start");
        assert!(
            line.contains("evolve/first") && line.contains("experiment lane"),
            "line = {line}"
        );
        assert_eq!(m.lane_job, "first");
        started_rx
            .recv_timeout(test_wait(Duration::from_secs(10)))
            .expect("lane never measured");
        assert!(m.drain(&s).is_empty(), "lane reported before it finished");
        m.cancel_lane();
        let (lines, cut) = m.finish(&s, &cancel, None);
        assert!(!cut, "finish without a deadline reported a cut");
        assert_eq!(lines.len(), 1, "lines = {lines:?}");
        assert!(
            lines[0].starts_with("landing deferred: ") && lines[0].contains("context canceled"),
            "lines = {lines:?}"
        );
        assert!(m.lane.is_none() && m.lane_ctx.is_none() && m.lane_job.is_empty());
        let deferred = count(
            &s,
            "SELECT COUNT(*) AS n FROM events WHERE action = 'land.deferred' AND json_extract(detail, '$.job') = 'first'",
            &[],
        );
        assert_eq!(deferred, 1, "cancelled lane did not record land.deferred");
        let _ = hive_evolve::set_measure(old);
    }

    #[test]
    fn finish_cuts_the_lane_past_its_deadline() {
        let _serial = crate::test_helpers::serial();
        hive_bus::reset_default();
        let s = new_store();
        let (proj, dir) = new_bare_repo(&s);
        set_setting(&s, "landing", "agents");
        pending_experiment(&s, &dir, "first", TEST_NOW);
        let (started_tx, started_rx) = crossbeam_channel::bounded::<()>(1);
        let old = hive_evolve::set_measure(Box::new(move |ctx, _s, _p, _r, _ref, _o| {
            let _ = started_tx.send(());
            while !ctx.is_cancelled() {
                std::thread::sleep(Duration::from_millis(5));
            }
            anyhow::bail!("context canceled")
        }));
        let cancel = hive_bus::CancellationToken::new();
        let ctx = cancel.child();
        let mut m = DaemonMaintenance::default();
        m.start_lane(&ctx, &s, &[proj], "daemon", TEST_NOW, false)
            .expect("lane did not start");
        started_rx
            .recv_timeout(test_wait(Duration::from_secs(10)))
            .expect("lane never measured");
        let (lines, cut) = m.finish(&s, &ctx, Some(Instant::now() + Duration::from_millis(50)));
        assert!(cut, "deadline passed without a cut: {lines:?}");
        assert!(ctx.is_cancelled(), "the cut did not cancel the context");
        assert!(!cancel.is_cancelled(), "the cut cancelled the parent");
        assert_eq!(lines.len(), 1, "lines = {lines:?}");
        assert!(m.lane.is_none());
        let job = crate::jobs::job_row(&*s.conn().unwrap(), "first".into());
        assert_eq!(
            job.str("branch"),
            "evolve/first",
            "cut lane touched the branch"
        );
        let _ = hive_evolve::set_measure(old);
    }

    #[test]
    fn stuck_pass_is_cancelled_once_then_restarts_the_daemon() {
        let (_tx, rx) =
            crossbeam_channel::bounded::<(Vec<String>, Option<BTreeMap<String, String>>)>(1);
        let parent = hive_bus::CancellationToken::new();
        let pass = parent.child();
        let mut m = DaemonMaintenance {
            done: Some(rx),
            pass_started: Some(Instant::now()),
            pass_ctx: Some(pass.clone()),
            ..DaemonMaintenance::default()
        };
        set_stage(Some(&m.pass_stage), "landing slow-project");
        assert_eq!(m.stuck(), Ok(None), "a young pass is not stuck");
        assert!(!pass.is_cancelled());

        m.pass_started = Some(Instant::now() - PASS_DEADLINE);
        let note = m.stuck().expect("past the deadline is not a restart yet");
        let note = note.expect("the deadline was not noted");
        assert!(
            note.contains("landing maintenance has run for")
                && note.contains("at: landing slow-project")
                && note.contains("cancelled"),
            "note = {note}"
        );
        assert!(pass.is_cancelled(), "the overrun did not cancel the pass");
        assert!(
            !parent.is_cancelled(),
            "the overrun cancelled the daemon's token"
        );
        assert_eq!(m.stuck(), Ok(None), "the deadline was noted twice");

        m.pass_started = Some(Instant::now() - PASS_DEADLINE - RESTART_DRAIN);
        let why = m
            .stuck()
            .expect_err("a pass still running after the drain is not a restart");
        assert!(
            why.contains("did not stop") && why.contains("exiting with code 3"),
            "why = {why}"
        );
        assert_eq!(m.stuck(), Ok(None), "the restart was asked twice");
    }

    #[test]
    fn a_pass_result_taken_by_the_idle_wait_ends_the_pass_and_keeps_its_lines() {
        let (tx, rx) = crossbeam_channel::bounded::<PassResult>(1);
        let s = new_store();
        let mut m = DaemonMaintenance {
            done: Some(rx.clone()),
            pass_started: Some(Instant::now()),
            pass_ctx: Some(hive_bus::CancellationToken::new()),
            ..DaemonMaintenance::default()
        };
        let mut held = BTreeMap::new();
        held.insert("proj".to_string(), "red default branch".to_string());
        tx.send((vec!["pruned lantern: silent".into()], Some(held)))
            .unwrap();
        // The daemon's idle wait receives on a clone of the same channel.
        m.pass_done(rx.recv());
        assert!(
            m.done.is_none() && m.pass_started.is_none() && m.pass_ctx.is_none(),
            "the pass is still marked running"
        );
        assert_eq!(
            m.held.get("proj").map(String::as_str),
            Some("red default branch")
        );
        assert_eq!(m.drain(&s), vec!["pruned lantern: silent".to_string()]);
        assert_eq!(m.stuck(), Ok(None));
    }

    #[test]
    fn a_pass_whose_thread_ended_without_a_result_is_cleared_not_stuck() {
        let (tx, rx) = crossbeam_channel::bounded::<PassResult>(1);
        let s = new_store();
        let mut m = DaemonMaintenance {
            done: Some(rx),
            pass_started: Some(Instant::now() - PASS_DEADLINE),
            ..DaemonMaintenance::default()
        };
        drop(tx);
        let lines = m.drain(&s);
        assert!(
            lines.len() == 1 && lines[0].contains("ended without a result"),
            "{lines:?}"
        );
        assert!(m.done.is_none() && m.pass_started.is_none());
        assert_eq!(m.stuck(), Ok(None));
    }

    #[test]
    fn a_finished_pass_is_never_stuck() {
        let (tx, rx) =
            crossbeam_channel::bounded::<(Vec<String>, Option<BTreeMap<String, String>>)>(1);
        let s = new_store();
        let mut m = DaemonMaintenance {
            done: Some(rx),
            pass_started: Some(Instant::now() - PASS_DEADLINE - RESTART_DRAIN),
            ..DaemonMaintenance::default()
        };
        tx.send((vec!["landing landed: x".into()], Some(BTreeMap::new())))
            .unwrap();
        let lines = m.drain(&s);
        assert_eq!(lines, vec!["landing landed: x".to_string()]);
        assert!(m.done.is_none() && m.pass_started.is_none());
        assert_eq!(m.stuck(), Ok(None));
    }

    #[test]
    fn the_pass_runs_under_its_own_deadline_token() {
        let _serial = crate::test_helpers::serial();
        hive_bus::reset_default();
        let s = new_store();
        let cancel = hive_bus::CancellationToken::new();
        let mut m = DaemonMaintenance::default();
        m.start(
            &cancel,
            &s,
            Vec::new(),
            "daemon".into(),
            TEST_NOW.into(),
            true,
            BTreeMap::new(),
            crate::selfupdate::SelfUpdateEnv::default(),
        );
        let ctx = m.pass_ctx.clone().expect("the pass has no token");
        assert!(ctx.deadline().is_some(), "the pass token has no deadline");
        assert!(!ctx.is_cancelled() && !cancel.is_cancelled());
        let deadline = Instant::now() + test_wait(Duration::from_secs(10));
        while m.done.is_some() && Instant::now() < deadline {
            m.drain(&s);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(m.done.is_none(), "the empty pass never finished");
        assert!(m.pass_started.is_none() && m.pass_ctx.is_none());
        assert_eq!(
            m.pass_stage.lock().unwrap().as_str(),
            "finished",
            "the pass did not report its last stage"
        );
    }
}
