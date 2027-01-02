use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{LazyLock, RwLock};
use std::time::Duration;

pub(crate) type ExecutableHook = fn() -> std::io::Result<String>;

/// Set while a due hive build has waited for the experiment lane past
/// `daemon.self_update_lane_minutes` (the runner's self-update gate): a
/// measurement then starts no further fixture run and stops with what it
/// measured kept in its checkpoint ([`Checkpoint`]), so the build and the
/// restart it ends in go first and the measurement carries on after them.
static YIELD: AtomicBool = AtomicBool::new(false);

/// Asks every measurement in this process to yield between two fixture
/// runs (`true`), or lets them run to the end (`false`). The daemon's
/// self-update pass sets it each pass (TASK-198).
pub fn yield_measurements(on: bool) {
    YIELD.store(on, Ordering::SeqCst);
}

/// Whether measurements are asked to yield ([`yield_measurements`]).
pub fn measurements_yield() -> bool {
    YIELD.load(Ordering::SeqCst)
}

/// The words a measurement stopped by [`yield_measurements`] fails with:
/// "interrupted" makes it a transient failure the lane retries soon.
pub const YIELD_ERROR: &str =
    "measurement interrupted: it yields to a due hive build between two fixtures";

/// The `meta` key prefix of a measurement's checkpoint rows.
const CHECKPOINT_PREFIX: &str = "measure.checkpoint.";

/// How long a checkpoint row is kept when no measurement takes it up.
const CHECKPOINT_HOURS: i64 = 24;

/// What a measurement has measured so far, kept in the store's `meta`
/// table one row per scored run: a measurement cancelled by a restart, or
/// yielding to a due build, carries on from the runs it had instead of
/// from nothing (TASK-198: a 70-minute measurement and a restart every 90
/// minutes chased each other for hours). A run is keyed by everything its
/// score depends on - the project, the measured tree, the fixture as
/// measured, the diff scope, the settings the cached baseline is keyed
/// by (`baseline_fixture_hash`) and the look (`MeasureOptions::look`) - so
/// a changed fixture, tree or model is measured again, and a confirmation
/// is never handed the first look's runs nor loses its own to it. The rows
/// of a measurement are removed when it ends, whatever its outcome, unless
/// it was cancelled or yielded, or a holder keeps them
/// ([`MeasureOptions::hold`](crate::api::MeasureOptions::hold)) until it
/// lets them go with [`release_checkpoints`].
struct Checkpoint {
    store: hive_store::Store,
    /// The key's common part; empty when it could not be read (the
    /// measurement then keeps no checkpoint).
    base: String,
    /// Who holds the rows past the measurement's end; empty when nobody
    /// does and they go as it ends.
    hold: String,
}

impl Checkpoint {
    fn new(
        s: &hive_store::Store,
        project: &str,
        tree: &str,
        scope: Option<&crate::api::DiffScope>,
        look: &str,
        hold: &str,
    ) -> Self {
        let base = crate::baseline_cache::baseline_fixture_hash(s, project)
            .map(|settings| {
                let scope = scope
                    .map(|scope| serde_json::to_string(scope).unwrap_or_default())
                    .unwrap_or_default();
                // The first look keeps the key it always had, so rows an
                // interrupted measurement left before this field existed
                // still count.
                let mut base = if look.is_empty() {
                    format!("{project}\n{tree}\n{settings}\n{scope}")
                } else {
                    format!("{project}\n{tree}\n{settings}\n{scope}\nlook: {look}")
                };
                // Held runs are the holder's own: another measurement of the
                // same tree neither takes them nor is handed stale ones.
                if !hold.is_empty() {
                    base.push_str(&format!("\nhold: {hold}"));
                }
                base
            })
            .unwrap_or_default();
        let checkpoint = Self {
            store: s.clone(),
            base,
            hold: hold.to_string(),
        };
        checkpoint.prune();
        checkpoint
    }

    fn key(&self, f: &MeasuredFixture, run: usize) -> Option<String> {
        use sha2::{Digest, Sha256};
        if self.base.is_empty() {
            return None;
        }
        let fixture = serde_json::to_string(f).ok()?;
        let digest = Sha256::digest(format!("{}\n{fixture}\n{run}", self.base).as_bytes());
        let mut out = String::from(CHECKPOINT_PREFIX);
        for byte in &digest[..16] {
            let _ = write!(&mut out, "{byte:02x}");
        }
        Some(out)
    }

    /// The run's score, reason and scope when an earlier try measured it.
    fn get(&self, f: &MeasuredFixture, run: usize) -> Option<(f64, String, bool)> {
        let (raw, found) = self.store.meta(&self.key(f, run)?).ok()?;
        if !found {
            return None;
        }
        let row: CheckpointRow = serde_json::from_str(&raw).ok()?;
        crate::fixtures::score_value(row.score).then_some((row.score, row.reason, row.scoped))
    }

    fn put(&self, f: &MeasuredFixture, run: usize, measured: &(f64, String, bool)) {
        let Some(key) = self.key(f, run) else {
            return;
        };
        let row = CheckpointRow {
            at: self.store.now(),
            score: measured.0,
            reason: measured.1.clone(),
            scoped: measured.2,
            hold: self.hold.clone(),
        };
        if let Ok(value) = serde_json::to_string(&row) {
            let _ = self.store.set_meta(&key, &value);
        }
    }

    /// Removes this measurement's rows: it ended and keeps its result.
    fn clear(&self, matrix: &[MeasuredFixture]) {
        let Ok(conn) = self.store.conn() else {
            return;
        };
        for f in matrix {
            for run in 0..fixture_runs(f) {
                if let Some(key) = self.key(f, run) {
                    let _ = conn.execute("DELETE FROM meta WHERE key = ?", [key]);
                }
            }
        }
    }

    /// Removes the rows no measurement took up within [`CHECKPOINT_HOURS`].
    fn prune(&self) {
        let Ok(conn) = self.store.conn() else {
            return;
        };
        let Ok(now) = chrono::DateTime::parse_from_rfc3339(&self.store.now()) else {
            return;
        };
        let stale: Vec<String> = conn
            .prepare("SELECT key, value FROM meta WHERE key LIKE 'measure.checkpoint.%'")
            .and_then(|mut stmt| {
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, value)| {
                serde_json::from_str::<CheckpointRow>(value)
                    .ok()
                    .and_then(|row| chrono::DateTime::parse_from_rfc3339(&row.at).ok())
                    .is_none_or(|at| now - at > chrono::Duration::hours(CHECKPOINT_HOURS))
            })
            .map(|(key, _)| key)
            .collect();
        for key in stale {
            let _ = conn.execute("DELETE FROM meta WHERE key = ?", [key]);
        }
    }
}

#[derive(Serialize, Deserialize)]
struct CheckpointRow {
    at: String,
    score: f64,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    scoped: bool,
    /// The holder that keeps the row past its measurement's end
    /// ([`release_checkpoints`]); empty for a row that goes as it ends.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    hold: String,
}

/// Lets go of the checkpoint rows `hold` kept past their measurements' end
/// ([`MeasureOptions::hold`](crate::api::MeasureOptions::hold)) and returns
/// how many went. The experiment lane holds its rows across deferred tries
/// and calls this once the experiment is archived; rows nobody releases go
/// after [`CHECKPOINT_HOURS`] like any other.
pub fn release_checkpoints(s: &hive_store::Store, hold: &str) -> usize {
    let hold = hold.trim();
    if hold.is_empty() {
        return 0;
    }
    let Ok(conn) = s.conn() else {
        return 0;
    };
    conn.execute(
        "DELETE FROM meta WHERE key LIKE 'measure.checkpoint.%' AND json_valid(value) AND json_extract(value, '$.hold') = ?",
        [hold],
    )
    .unwrap_or(0)
}

pub(crate) static EXECUTABLE: LazyLock<RwLock<Option<ExecutableHook>>> =
    LazyLock::new(|| RwLock::new(None));

#[cfg(test)]
pub(crate) fn set_executable(f: Option<ExecutableHook>) {
    *EXECUTABLE.write().expect("executable hook poisoned") = f;
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct MeasuredFixture {
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) request: String,
    pub(crate) scorer: Vec<String>,
    pub(crate) weight: f64,
    pub(crate) metric: bool,
}

struct FixtureResult {
    score: Option<crate::api::FixtureScore>,
    value: f64,
    normalized_weight: f64,
    output: String,
    error: Option<anyhow::Error>,
    /// The scorer said `scope: diff`: it counted inside the card's changed
    /// files, against the base tree.
    diff_scoped: bool,
}

/// The name of the per-card fixture that runs the card's own check.
pub const CARD_CHECK: &str = "card-check";

/// The diff scope as the scorers of one measurement receive it.
#[derive(Debug, Clone, Default)]
pub(crate) struct ScopeEnv {
    /// The base commit (`HIVE_MEASURE_BASE`).
    base: String,
    /// The changed-file list (`HIVE_MEASURE_CHANGED`); empty when no file
    /// differs, and then the scorers see the whole tree.
    changed: String,
    /// The frozen base checkout (`HIVE_MEASURE_BASE_TREE`); empty when the
    /// measured commit is the base itself, so each fixture's own clone is it.
    base_tree: String,
}

/// The environment a scope adds for the scorer of one fixture clone.
pub(crate) fn scope_env(scope: &ScopeEnv, clone: &str) -> Vec<String> {
    let mut env = vec![format!("HIVE_MEASURE_BASE={}", scope.base)];
    if !scope.changed.is_empty() {
        env.push(format!("HIVE_MEASURE_CHANGED={}", scope.changed));
        env.push(format!(
            "HIVE_MEASURE_BASE_TREE={}",
            if scope.base_tree.is_empty() {
                clone
            } else {
                &scope.base_tree
            }
        ));
    }
    with_legacy_names(env)
}

/// Each `HIVE_MEASURE_*` entry again under its name from before the rename
/// (`PULSE_MEASURE_*`): the fixtures a store already holds were written
/// then, and a scorer that reads `PULSE_MEASURE_CHANGED` would otherwise see
/// no diff scope and count the whole tree in every experiment.
fn with_legacy_names(env: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(env.len() * 2);
    for entry in env {
        if let Some(rest) = entry.strip_prefix("HIVE_MEASURE_") {
            out.push(format!(
                "{}_MEASURE_{rest}",
                hive_store::LEGACY_NAME.to_ascii_uppercase()
            ));
        }
        out.push(entry);
    }
    out
}

/// The word a self-scorer starts with: `hive`, or `pulse` for a fixture
/// stored before the rename. Both run through this executable, as the
/// binary is not on the daemon's PATH under either name.
fn self_word(scorer: &str) -> Option<&'static str> {
    let trimmed = scorer.trim_start_matches([' ', '\t']);
    ["hive", hive_store::LEGACY_NAME].into_iter().find(|word| {
        trimmed
            .strip_prefix(word)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
    })
}

pub(crate) fn hive_scorer(scorer: &str) -> bool {
    self_word(scorer).is_some()
}

pub(crate) fn self_scorer(scorer: &str, exe: &str) -> String {
    let Some(word) = self_word(scorer) else {
        return scorer.to_string();
    };
    let rest = scorer
        .trim_start_matches([' ', '\t'])
        .strip_prefix(word)
        .unwrap_or("");
    format!("'{}'{rest}", exe.replace('\'', r#"'\''"#))
}

pub(crate) fn scorer_env(home: &str, commit: &str, exe: &str) -> Vec<String> {
    let mut env = crate::process::isolated_env(home);
    let mut own = vec![
        format!("HIVE_MEASURE_COMMIT={commit}"),
        format!(
            "HIVE_MEASURE_SCRATCH={}",
            Path::new(home).join("scratch").display()
        ),
    ];
    if !exe.is_empty() {
        own.push(format!("HIVE_MEASURE_BINARY={exe}"));
    }
    env.extend(with_legacy_names(own));
    env
}

pub(crate) fn measure(
    cancel: &hive_bus::CancellationToken,
    s: &hive_store::Store,
    project: &str,
    repo: &str,
    ref_: &str,
    opts: crate::api::MeasureOptions,
) -> Result<crate::api::Scores> {
    crate::fixtures::valid_project(s, project)?;
    let fixtures = select_fixtures(s, project, &opts.fixtures, opts.exact)?;
    let (private, state) = crate::private::load_private(s)?;
    if state.pending != 0 {
        return Err(crate::private::private_error(
            "private templates are pending; the owner must fill them before measurement",
        ));
    }
    let exe = EXECUTABLE
        .read()
        .expect("executable hook poisoned")
        .unwrap_or(default_executable)()
    .unwrap_or_default();
    let mut matrix = Vec::new();
    for f in fixtures {
        if !crate::fixtures::finite(f.weight)
            || f.weight <= 0.0
            || (!f.metric && f.request.trim().is_empty())
            || hive_store::secret_shaped(&f.request)
            || hive_store::secret_shaped(&f.scorer)
        {
            return Err(crate::fixtures::input_error(
                "Cannot measure fixture set",
                "a public fixture has invalid weight or unsafe text",
                &format!("hive evolve fixture list --project {project}"),
            ));
        }
        let mut scorer = f.scorer.clone();
        if hive_scorer(&scorer) {
            if exe.is_empty() {
                return Err(crate::fixtures::input_error(
                    "Cannot run measurement",
                    "the hive executable behind the starter scorers cannot be located",
                    &format!("hive evolve fixture list --project {project}"),
                ));
            }
            scorer = self_scorer(&scorer, &exe);
        }
        matrix.push(MeasuredFixture {
            name: f.name,
            kind: f.kind,
            request: f.request,
            scorer: vec!["sh".into(), "-c".into(), scorer],
            weight: f.weight,
            metric: f.metric,
        });
    }
    let card_check = opts.card_check.trim();
    let wanted = |name: &str| {
        !opts.exact || opts.fixtures.is_empty() || opts.fixtures.iter().any(|n| n == name)
    };
    if !card_check.is_empty() && wanted(CARD_CHECK) {
        if hive_store::secret_shaped(card_check) || card_check.contains(['\n', '\0']) {
            return Err(crate::fixtures::input_error(
                "Cannot measure fixture set",
                "the card's check has unsafe text",
                "hive evolve status",
            ));
        }
        if exe.is_empty() {
            return Err(crate::fixtures::input_error(
                "Cannot run measurement",
                "the hive executable behind the card-check scorer cannot be located",
                &format!("hive evolve fixture list --project {project}"),
            ));
        }
        let quoted = card_check.replace('\'', r#"'\''"#);
        matrix.push(MeasuredFixture {
            name: CARD_CHECK.into(),
            kind: "card".into(),
            request: String::new(),
            scorer: vec![
                "sh".into(),
                "-c".into(),
                self_scorer(
                    &format!("hive evolve score check -- sh -c '{quoted}'"),
                    &exe,
                ),
            ],
            weight: 1.0,
            metric: true,
        });
    }
    for (i, f) in private.iter().enumerate() {
        let name = format!("H{}", i + 1);
        if !wanted(&name) {
            continue;
        }
        matrix.push(MeasuredFixture {
            name,
            kind: "heldout".into(),
            request: f.request.clone(),
            scorer: vec![f.scorer.clone()],
            weight: 1.0,
            metric: false,
        });
    }
    if matrix.is_empty() {
        return Err(crate::fixtures::input_error(
            "No fixtures to measure",
            "this project has no enabled evaluators",
            &format!(
                "hive evolve fixture seed --project {project}  (starter set), or hive evolve fixture add --project {project} --name N --request FILE --scorer CMD"
            ),
        ));
    }
    let (repo, commit) = crate::clones::resolve_revision(cancel, repo, ref_)?;
    let private_dir = s.setting("evolve.heldout_dir", "");
    if !private_dir.is_empty() {
        let dir = crate::private::private_dir(s, &private_dir)?;
        if crate::private::within(&dir, &repo) {
            return Err(crate::private::private_error(
                "private fixtures must be outside the measured tree as well as registered projects",
            ));
        }
    }
    let minutes: f64 = s.setting("minutes_per_job", "").parse().unwrap_or(f64::NAN);
    if !crate::fixtures::finite(minutes)
        || minutes <= 0.0
        || minutes > (i64::MAX / 60_000_000_000) as f64
    {
        return Err(crate::fixtures::input_error(
            "Cannot run measurement",
            "minutes_per_job must allow a positive bounded deadline",
            "hive settings set minutes_per_job 10",
        ));
    }
    let timeout = Duration::from_secs_f64(minutes * 60.0);
    let keys = crate::clones::project_answer_keys(s, project)?;
    let base = crate::clones::fleet_root(s, true)?;
    let id = hive_board::new_id(s, "measure");
    let root = Path::new(&base).join(&id).display().to_string();
    if crate::private::within(&root, &repo) {
        return Err(crate::clones::ViolationError {
            reason: "measurement clones would be inside the measured checkout".to_string(),
        }
        .into());
    }
    fs::create_dir(&root)?;
    crate::clones::claim_measurement_root(&root)?;
    let cleanup_store = s.clone();
    let cleanup_id = id.clone();
    let scope = opts.scope.as_ref();
    // Keyed by the measured tree, not the commit: the lane measures a
    // branch merged onto the default branch as a fresh commit each try
    // (runner `measured_variant`), the same tree under a new id.
    let tree = crate::process::git_output(
        cancel,
        &repo,
        &[
            "rev-parse".into(),
            "--verify".into(),
            format!("{commit}^{{tree}}"),
        ],
    )
    .unwrap_or_else(|_| commit.clone());
    let hold = opts.hold.trim().to_string();
    let checkpoint = Checkpoint::new(s, project, &tree, scope, opts.look.trim(), &hold);
    let shared_target = crate::process::measurement_cargo_target(&s.home, project);
    let mut scores = crate::api::Scores {
        project: project.to_string(),
        repo: repo.clone(),
        ref_name: commit.clone(),
        fixtures: Vec::new(),
        heldout: matrix.iter().filter(|f| f.kind == "heldout").count() as i64,
        heldout_generated: state.generated,
        sandbox: root.clone(),
        shadow: opts.shadow,
        ..Default::default()
    };
    let result = (|| -> Result<()> {
        let max_weight = matrix.iter().map(|f| f.weight).fold(0.0_f64, f64::max);
        let len = matrix.len();
        let mut out = opts.out;
        let (scope_env, scope_fingerprint) = match scope {
            Some(scope) => {
                let (env, fingerprint) =
                    prepare_scope(cancel, &repo, &commit, &root, &keys, scope, &matrix)?;
                (Some(env), fingerprint)
            }
            None => (None, None),
        };
        if let (Some(w), Some(scope)) = (out.as_deref_mut(), scope) {
            writeln!(
                w,
                "diff scope: {} changed file{} against base {}",
                scope.changed.len(),
                if scope.changed.len() == 1 { "" } else { "s" },
                &scope.base[..scope.base.len().min(12)]
            )?;
        }
        let requested_parallel = s.setting_int("evolve.measure_parallel");
        // With more than one slot a judge fixture's runs are queued apart,
        // so they fill free slots beside each other instead of running
        // one after another.
        let units = measure_units(&matrix, requested_parallel > 1);
        let parallel = if requested_parallel <= 1 {
            1
        } else {
            (requested_parallel as usize).min(units.len())
        };
        crate::process::set_measure_parallel(parallel);
        if let Some(w) = out.as_deref_mut() {
            writeln!(w, "measuring {len} fixtures with {parallel} in parallel")?;
        }
        let next = AtomicUsize::new(0);
        let failed = AtomicBool::new(false);
        let mut unit_results: Vec<UnitResult> = Vec::new();
        std::thread::scope(|scope| -> Result<()> {
            let mut handles = Vec::new();
            for _ in 0..parallel {
                let store = s.clone();
                let cancel = cancel.clone();
                let keys = keys.clone();
                let repo = repo.clone();
                let commit = commit.clone();
                let root = root.clone();
                let cleanup_id = cleanup_id.clone();
                let exe = exe.clone();
                let next = &next;
                let failed = &failed;
                let matrix = &matrix;
                let units = &units;
                let scope_env = scope_env.as_ref();
                let checkpoint = &checkpoint;
                let shared_target = shared_target.as_path();
                handles.push(scope.spawn(move || {
                    let mut worker_results = Vec::new();
                    loop {
                        if failed.load(Ordering::SeqCst) || cancel.err().is_some() {
                            break;
                        }
                        let u = next.fetch_add(1, Ordering::SeqCst);
                        let Some(&unit) = units.get(u) else {
                            break;
                        };
                        let result = measure_unit(
                            &cancel,
                            &store,
                            &repo,
                            &commit,
                            &root,
                            &cleanup_id,
                            &keys,
                            &exe,
                            timeout,
                            matrix,
                            unit,
                            scope_env,
                            checkpoint,
                            shared_target,
                        );
                        if result.error.is_some() {
                            failed.store(true, Ordering::SeqCst);
                        }
                        worker_results.push(result);
                    }
                    worker_results
                }));
            }
            for handle in handles {
                unit_results.extend(
                    handle
                        .join()
                        .map_err(|_| anyhow!("measurement worker panicked"))?,
                );
            }
            Ok(())
        })?;
        unit_results.sort_by_key(|r| (r.unit.fixture, r.unit.first_run));
        let timed_out = match cancel.err() {
            Some(cause @ hive_bus::ContextError::DeadlineExceeded) => {
                Some(out_of_time(cause, &matrix, &unit_results))
            }
            _ => None,
        };
        let mut by_fixture: Vec<Vec<UnitResult>> = (0..len).map(|_| Vec::new()).collect();
        for result in unit_results {
            by_fixture[result.unit.fixture].push(result);
        }
        let results: Vec<FixtureResult> = by_fixture
            .into_iter()
            .enumerate()
            .filter_map(|(i, units)| fixture_result(&matrix, i, max_weight, units))
            .collect();
        // A cancelled or timed-out run may stop before any fixture scored; report the
        // cancellation itself rather than the 0/0 total it would otherwise leave behind.
        if let Some(err) = timed_out {
            return Err(err);
        }
        if let Some(ctx_err) = cancel.err() {
            return Err(ctx_err.into());
        }
        let mut total = 0.0;
        let mut weights = 0.0;
        for result in results {
            if let Some(w) = out.as_deref_mut() {
                write!(w, "{}", result.output)?;
            }
            if let Some(err) = result.error {
                return Err(err);
            }
            if let Some(score) = result.score {
                if !crate::fixtures::score_value(result.value)
                    || !crate::fixtures::finite(result.normalized_weight)
                    || result.normalized_weight <= 0.0
                {
                    return Err(anyhow!(
                        "fixture {} produced an invalid score {} (weight {}); a measurement never counts as a win on a NaN or out-of-range score",
                        score.name,
                        result.value,
                        result.normalized_weight
                    ));
                }
                total += result.value * result.normalized_weight;
                weights += result.normalized_weight;
                if result.diff_scoped {
                    scores.diff_scoped.push(score.name.clone());
                }
                if score.kind == "card" {
                    scores.card_check = Some(result.value);
                }
                scores.fixtures.push(score);
            }
        }
        if let (Some(scope_env), Some(before)) = (&scope_env, &scope_fingerprint) {
            let base_root = crate::readonly::TreeRoot::open(&scope_env.base_tree)?;
            if crate::readonly::tree_fingerprint(&base_root)? != *before {
                return Err(crate::clones::ViolationError {
                    reason: "a scorer changed the base tree".to_string(),
                }
                .into());
            }
        }
        if weights <= 0.0 {
            return Err(anyhow!(
                "measurement produced no fixture scores; a measurement never counts as a win without a score"
            ));
        }
        scores.total = total / weights;
        if !crate::fixtures::score_value(scores.total) {
            return Err(anyhow!(
                "measurement total {} is not a finite score in [0,1]",
                scores.total
            ));
        }
        Ok(())
    })();
    let cleanup = crate::clones::remove_managed(&cleanup_store, &cleanup_id);
    // A measurement cancelled (a restart) or yielding to a due build keeps
    // the runs it scored for its next try, and so does one a holder keeps
    // until it releases them; any other end removes them.
    let interrupted = cancel.is_cancelled()
        || result
            .as_ref()
            .is_err_and(|e| e.to_string().contains(YIELD_ERROR));
    if !interrupted && hold.is_empty() {
        checkpoint.clear(&matrix);
    }
    match (result, cleanup) {
        (Ok(()), Ok(())) => Ok(scores),
        (Err(e), Ok(())) => Err(e),
        (Ok(()), Err(e)) => Err(anyhow!("measurement cleanup failed: {e}")),
        (Err(e), Err(clean)) => Err(anyhow!("{e}; measurement cleanup failed: {clean}")),
    }
}

/// One unit of a measurement's worker pool: fixture `fixture`'s runs
/// `first_run..end_run`, one after another in one clone slot. A sequential
/// measurement queues a judge fixture's runs as one unit; a parallel one
/// queues every run on its own, so the runs of a judge fixture fill free
/// slots of the `evolve.measure_parallel` pool instead of waiting on each
/// other.
#[derive(Debug, Clone, Copy)]
struct MeasureUnit {
    fixture: usize,
    first_run: usize,
    end_run: usize,
}

/// What one unit measured: the scored runs in order, the output its runs
/// wrote, and the error that stopped it.
struct UnitResult {
    unit: MeasureUnit,
    measured: Vec<(f64, String, bool)>,
    output: String,
    error: Option<anyhow::Error>,
    /// How long each run took that this try started, the one that was stopped
    /// included; a run kept from an earlier try has no entry.
    spent: Vec<Duration>,
}

/// How many of a timed-out measurement's fixtures [`out_of_time`] names.
const SLOWEST_NAMED: usize = 3;

/// The error of a measurement whose budget ran out, with where the time went:
/// the bare cause left every deferred try of an experiment reading the same,
/// and nothing else records how long a fixture takes. A held-out fixture stays
/// unnamed. The text keeps the cause's words, which callers match on.
fn out_of_time(
    cause: hive_bus::ContextError,
    matrix: &[MeasuredFixture],
    units: &[UnitResult],
) -> anyhow::Error {
    let mut per_fixture = vec![Duration::ZERO; matrix.len()];
    for unit in units {
        per_fixture[unit.unit.fixture] += unit.spent.iter().sum::<Duration>();
    }
    let mut slowest: Vec<(usize, Duration)> = per_fixture
        .into_iter()
        .enumerate()
        .filter(|(_, spent)| !spent.is_zero())
        .collect();
    if slowest.is_empty() {
        return cause.into();
    }
    slowest.sort_by_key(|&(i, spent)| (std::cmp::Reverse(spent), i));
    let named: Vec<String> = slowest
        .iter()
        .take(SLOWEST_NAMED)
        .map(|&(i, spent)| format!("{} {}s", fixture_label(&matrix[i]), spent.as_secs()))
        .collect();
    let scored: usize = units.iter().map(|u| u.measured.len()).sum();
    let wanted: usize = matrix.iter().map(fixture_runs).sum();
    let note = format!(
        "{cause} with {scored} of {wanted} runs scored; longest this try: {}",
        named.join(", ")
    );
    anyhow::Error::from(cause).context(note)
}

/// How many times fixture `f` is measured: a judge-scored fixture runs
/// JUDGE_RUNS times and counts the score its runs agree on; a metric (or
/// card) fixture scores the frozen tree deterministically and runs once.
fn fixture_runs(f: &MeasuredFixture) -> usize {
    if f.metric {
        1
    } else {
        crate::dispute::JUDGE_RUNS
    }
}

/// The pool's queue, in matrix order: one unit per fixture when the
/// measurement is sequential, one per run when it runs in parallel.
fn measure_units(matrix: &[MeasuredFixture], split_runs: bool) -> Vec<MeasureUnit> {
    let mut units = Vec::new();
    for (fixture, f) in matrix.iter().enumerate() {
        let runs = fixture_runs(f);
        if split_runs {
            units.extend((0..runs).map(|run| MeasureUnit {
                fixture,
                first_run: run,
                end_run: run + 1,
            }));
        } else {
            units.push(MeasureUnit {
                fixture,
                first_run: 0,
                end_run: runs,
            });
        }
    }
    units
}

/// The clone (and home) number a unit measures in: a fixture's first run
/// keeps the fixture's own number; a later run started on its own takes a
/// number past every fixture's, so parallel runs never share a clone.
fn unit_slot(len: usize, unit: MeasureUnit) -> usize {
    if unit.first_run == 0 {
        unit.fixture + 1
    } else {
        len + unit.fixture * (crate::dispute::JUDGE_RUNS - 1) + unit.first_run
    }
}

fn fixture_label(f: &MeasuredFixture) -> &str {
    if f.kind == "heldout" {
        "held-out fixture"
    } else {
        &f.name
    }
}

#[allow(clippy::too_many_arguments)]
fn measure_unit(
    cancel: &hive_bus::CancellationToken,
    s: &hive_store::Store,
    repo: &str,
    commit: &str,
    root: &str,
    cleanup_id: &str,
    keys: &[String],
    exe: &str,
    timeout: Duration,
    matrix: &[MeasuredFixture],
    unit: MeasureUnit,
    scope: Option<&ScopeEnv>,
    checkpoint: &Checkpoint,
    shared_target: &Path,
) -> UnitResult {
    let i = unit.fixture;
    let f = &matrix[i];
    let len = matrix.len();
    let label = fixture_label(f);
    let slot = unit_slot(len, unit);
    let clone = Path::new(root).join(slot.to_string()).display().to_string();
    let home = Path::new(root)
        .join("homes")
        .join(slot.to_string())
        .display()
        .to_string();
    let mut output = String::new();
    let mut measured: Vec<(f64, String, bool)> = Vec::with_capacity(unit.end_run - unit.first_run);
    let mut error = None;
    let mut spent = Vec::new();
    for run in unit.first_run..unit.end_run {
        // A run an earlier try of this measurement scored (cancelled by a
        // restart, or yielding to a build) is not measured again.
        if let Some(kept) = checkpoint.get(f, run) {
            let _ = writeln!(
                &mut output,
                "[{}/{}] {}: run {} kept from an interrupted measurement",
                i + 1,
                len,
                label,
                run + 1
            );
            measured.push(kept);
            continue;
        }
        if YIELD.load(Ordering::SeqCst) {
            error = Some(anyhow!(YIELD_ERROR));
            break;
        }
        if run > unit.first_run {
            if let Some(e) = cancel.err() {
                error = Some(e.into());
                break;
            }
            // Every run starts from the measured commit and a home with only
            // its build caches, so one run's answer never leaks into the next.
            if let Err(e) = reset_home(&home) {
                error = Some(anyhow!("measurement home reset failed: {e}"));
                break;
            }
        }
        let started = std::time::Instant::now();
        let run_result = (|| -> Result<(f64, String, bool)> {
            crate::clones::stripped_clone(cancel, repo, commit, &clone, keys)?;
            fs::create_dir_all(&home)?;
            crate::process::prepare_measurement_caches(&home, Some(shared_target))?;
            fs::create_dir_all(Path::new(&home).join("scratch"))?;
            if !f.metric {
                crate::process::seed_provider_logins(&s.home, &home)?;
                let argv = crate::process::measurement_argv(s, exe, &f.request)?;
                let mut sink = std::io::sink();
                let job_cancel = cancel.with_timeout(timeout);
                crate::process::run_process(
                    &job_cancel,
                    &clone,
                    &crate::process::isolated_env(&home),
                    &argv,
                    &mut sink,
                )
                .map_err(|e| measurement_failure(cancel, label, "harness", e))?;
                if crate::clones::detach_head(cancel, &clone)? {
                    let _ = writeln!(
                        &mut output,
                        "[{}/{}] {}: the harness left HEAD on a branch; detached again",
                        i + 1,
                        len,
                        label
                    );
                }
                let tags = crate::clones::check_harness_clone(cancel, &clone, keys)?;
                if !tags.is_empty() {
                    let _ = writeln!(
                        &mut output,
                        "[{}/{}] {}: the harness tagged its own history ({}); the scorer judges it",
                        i + 1,
                        len,
                        label,
                        tags.join(", ")
                    );
                }
                crate::clones::drop_ignored(cancel, &clone)?;
            }
            let score_cancel = cancel.with_timeout(timeout);
            let mut env = scorer_env(&home, commit, exe);
            if let Some(scope) = scope {
                env.extend(scope_env(scope, &clone));
            }
            score_clone(&score_cancel, &clone, &env, &f.scorer)
                .map_err(|e| measurement_failure(cancel, label, "read-only scorer", e))
        })();
        let clone_cleanup = crate::clones::remove_measurement_clone(s, cleanup_id, slot);
        spent.push(started.elapsed());
        match (run_result, clone_cleanup) {
            (Ok(value), Ok(())) => {
                checkpoint.put(f, run, &value);
                measured.push(value);
            }
            (Err(e), Ok(())) => {
                error = Some(e);
                break;
            }
            (Ok(_), Err(e)) => {
                error = Some(anyhow!("measurement clone cleanup failed: {e}"));
                break;
            }
            (Err(e), Err(clean)) => {
                error = Some(anyhow!("{e}; measurement clone cleanup failed: {clean}"));
                break;
            }
        }
    }
    UnitResult {
        unit,
        measured,
        output,
        error,
        spent,
    }
}

/// Fold the units of fixture `i` (in run order) into its result: the first
/// error any run met, or the score its runs agree on. `None` when a run
/// never started because the measurement stopped on another fixture.
fn fixture_result(
    matrix: &[MeasuredFixture],
    i: usize,
    max_weight: f64,
    units: Vec<UnitResult>,
) -> Option<FixtureResult> {
    let f = &matrix[i];
    let len = matrix.len();
    let label = fixture_label(f);
    let mut output = String::new();
    let _ = writeln!(
        &mut output,
        "[{}/{}] {}: isolated measurement",
        i + 1,
        len,
        label
    );
    let mut measured: Vec<(f64, String, bool)> = Vec::new();
    let mut error = None;
    for unit in units {
        output.push_str(&unit.output);
        measured.extend(unit.measured);
        if error.is_none() {
            error = unit.error;
        }
    }
    if let Some(error) = error {
        return Some(FixtureResult {
            score: None,
            value: 0.0,
            normalized_weight: 0.0,
            output,
            error: Some(error),
            diff_scoped: false,
        });
    }
    // A run the pool never started (another fixture failed first) leaves
    // the fixture unscored; the failing fixture reports the error.
    if measured.len() < fixture_runs(f) {
        return None;
    }
    let run_scores: Vec<f64> = measured.iter().map(|(v, _, _)| *v).collect();
    let agreed = crate::dispute::agreed_score(&run_scores);
    // The reason and scope reported are those of a run that scored the
    // agreed value (the first run when the median is no run's score).
    let (value, reason, diff_scoped) = measured
        .iter()
        .find(|(v, _, _)| *v == agreed)
        .map(|(_, reason, scoped)| (agreed, reason.clone(), *scoped))
        .unwrap_or_else(|| (agreed, measured[0].1.clone(), measured[0].2));
    let runs_shown = if run_scores.len() > 1 {
        format!(" [runs {}]", crate::dispute::run_values(&run_scores))
    } else {
        String::new()
    };
    let scoped = if diff_scoped { " [diff-scoped]" } else { "" };
    if !reason.is_empty() && f.kind != "heldout" && !hive_store::secret_shaped(&reason) {
        let _ = writeln!(
            &mut output,
            "[{}/{}] {}: {:.4}{scoped} ({}){runs_shown}",
            i + 1,
            len,
            label,
            value,
            reason
        );
    } else {
        let _ = writeln!(
            &mut output,
            "[{}/{}] {}: {:.4}{scoped}{runs_shown}",
            i + 1,
            len,
            label,
            value
        );
    }
    Some(FixtureResult {
        score: Some(crate::api::FixtureScore {
            name: f.name.clone(),
            kind: f.kind.clone(),
            score: value,
            weight: f.weight,
            metric: f.metric,
            note: String::new(),
            runs: if run_scores.len() > 1 {
                run_scores
            } else {
                Vec::new()
            },
        }),
        value,
        normalized_weight: f.weight / max_weight,
        output,
        error: None,
        diff_scoped,
    })
}

/// Empty a fixture's measurement home between two runs of a judge-scored
/// fixture, keeping only its build caches (`build/`): the next run gets
/// fresh provider logins, a fresh scratch directory and none of the state
/// the previous harness run left behind.
fn reset_home(home: &str) -> std::io::Result<()> {
    let entries = match fs::read_dir(home) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_name() == "build" {
            continue;
        }
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() && !meta.file_type().is_symlink() {
            fs::remove_dir_all(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// Lay the scope out under the measurement root: the changed-file list and,
/// when a metric or card fixture will read it and the measured commit is not
/// the base, one frozen stripped clone of the base shared by every fixture.
/// Returns the environment and, for a shared base tree, its fingerprint.
fn prepare_scope(
    cancel: &hive_bus::CancellationToken,
    repo: &str,
    commit: &str,
    root: &str,
    keys: &[String],
    scope: &crate::api::DiffScope,
    matrix: &[MeasuredFixture],
) -> Result<(ScopeEnv, Option<String>)> {
    let mut env = ScopeEnv {
        base: scope.base.clone(),
        ..Default::default()
    };
    if scope.changed.is_empty() {
        return Ok((env, None));
    }
    let list = Path::new(root).join("changed-files");
    let mut text = String::new();
    for path in &scope.changed {
        if path.contains(['\n', '\0']) {
            continue;
        }
        text.push_str(path);
        text.push('\n');
    }
    fs::write(&list, text)?;
    env.changed = list.display().to_string();
    let reads_scope = matrix.iter().any(|f| f.metric || f.kind == "card");
    if !reads_scope || scope.base == commit {
        return Ok((env, None));
    }
    let base_tree = Path::new(root).join("base").display().to_string();
    crate::clones::stripped_clone(cancel, repo, &scope.base, &base_tree, keys)?;
    let tree = crate::readonly::TreeRoot::open(&base_tree)?;
    // The clone is removed with the measurement root, which makes it
    // writable again first; the scorers only ever read it.
    let _restore = crate::readonly::freeze_tree(&tree)?;
    let fingerprint = crate::readonly::tree_fingerprint(&tree)?;
    env.base_tree = base_tree;
    Ok((env, Some(fingerprint)))
}

pub(crate) fn measurement_failure(
    cancel: &hive_bus::CancellationToken,
    label: &str,
    step: &str,
    err: anyhow::Error,
) -> anyhow::Error {
    if let Some(ctx_err) = cancel.err() {
        return ctx_err.into();
    }
    if err
        .chain()
        .any(|e| e.downcast_ref::<crate::clones::ViolationError>().is_some())
    {
        return err;
    }
    let mut why = match err
        .chain()
        .map(ToString::to_string)
        .find(|text| text.starts_with("exit status: ") || text.starts_with("signal: "))
    {
        Some(status) => format!("{step} failed ({status}); command output is withheld"),
        None => format!("{step} failed; command output is withheld"),
    };
    if hive_bus::ContextError::is(&err, hive_bus::ContextError::DeadlineExceeded) {
        why = format!("{step} exceeded minutes_per_job");
    }
    crate::fixtures::input_error(
        &format!("Measurement failed for {label}"),
        &why,
        "hive evolve fixture list (owner: review the scorer and the harness settings)",
    )
}

/// Run a scorer against a frozen clone: `(score, reason, diff_scoped)`, the
/// reason being the first line of stderr and `diff_scoped` whether stdout
/// carried a `scope: diff` line.
pub(crate) fn score_clone(
    cancel: &hive_bus::CancellationToken,
    clone: &str,
    env: &[String],
    scorer: &[String],
) -> Result<(f64, String, bool)> {
    let root = crate::readonly::TreeRoot::open(clone)?;
    let restore = crate::readonly::freeze_tree(&root)?;
    let before = crate::readonly::tree_fingerprint(&root)?;
    let mut out = crate::process::BoundedOutput {
        limit: 64 << 10,
        ..Default::default()
    };
    let mut stderr = crate::process::BoundedOutput {
        limit: 4 << 10,
        ..Default::default()
    };
    let run_err =
        crate::process::run_process_to(cancel, clone, env, scorer, &mut out, &mut stderr).err();
    let after = crate::readonly::tree_fingerprint(&root)?;
    if before != after {
        let _ = restore();
        return Err(crate::clones::ViolationError {
            reason: "scorer changed the measured tree".to_string(),
        }
        .into());
    }
    restore()?;
    if let Some(e) = run_err {
        return Err(e);
    }
    if out.overflow {
        return Err(anyhow!("scorer output exceeds its limit"));
    }
    let stdout = String::from_utf8_lossy(&out.buf);
    let value = parse_score(&stdout)?;
    Ok((
        value,
        first_line(&String::from_utf8_lossy(&stderr.buf), 200),
        parse_scope(&stdout),
    ))
}

/// Whether a scorer's stdout says `scope: diff`.
pub(crate) fn parse_scope(text: &str) -> bool {
    text.lines().any(|line| {
        line.trim().split_once(':').is_some_and(|(key, value)| {
            key.trim().eq_ignore_ascii_case("scope") && value.trim().eq_ignore_ascii_case("diff")
        })
    })
}

pub(crate) fn first_line(text: &str, limit: usize) -> String {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut chars: Vec<char> = line.chars().collect();
        if chars.len() > limit {
            chars.truncate(limit.saturating_sub(1));
            chars.push('…');
            return chars.into_iter().collect();
        }
        return line.to_string();
    }
    String::new()
}

pub(crate) fn parse_score(text: &str) -> Result<f64> {
    if let Ok(v) = text.trim().parse::<f64>()
        && crate::fixtures::score_value(v)
    {
        return Ok(v);
    }
    let mut found = None;
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once(':') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("score") {
            continue;
        }
        let Ok(v) = value.trim().parse::<f64>() else {
            return Err(anyhow!(
                "scorer must print exactly one finite score in [0,1]"
            ));
        };
        if found.is_some() || !crate::fixtures::score_value(v) {
            return Err(anyhow!(
                "scorer must print exactly one finite score in [0,1]"
            ));
        }
        found = Some(v);
    }
    found.ok_or_else(|| anyhow!("scorer must print a number or score: X in [0,1]"))
}

fn default_executable() -> std::io::Result<String> {
    std::env::current_exe().map(|p| p.display().to_string())
}

/// `H1`, `H2`, ...: the names held-out fixtures carry in a measurement and
/// the archive, the only way an exact subset can name one (their real names
/// never leave the owner's side).
pub(crate) fn heldout_name(name: &str) -> bool {
    name.strip_prefix('H')
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

fn select_fixtures(
    s: &hive_store::Store,
    project: &str,
    selected: &[String],
    exact: bool,
) -> Result<Vec<crate::fixtures::Fixture>> {
    let fixtures = crate::fixtures::list_fixtures(s, project, true)?;
    if selected.is_empty() {
        return Ok(fixtures);
    }
    let mut out = Vec::new();
    for name in selected {
        if let Some(f) = fixtures.iter().find(|f| &f.name == name) {
            out.push(f.clone());
        } else if exact && (heldout_name(name) || name == CARD_CHECK) {
            // Named by its archive name; the held-out loop or the card's
            // check picks it up.
        } else {
            return Err(crate::fixtures::input_error(
                "Cannot select fixture",
                "the requested enabled fixture does not exist",
                &format!("hive evolve fixture list --project {project}"),
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use crate::test_helpers::*;
    use crate::test_helpers_measure::*;
    use std::path::Path;
    use std::time::Duration;

    #[test]
    fn measure_weighted_isolated_and_private() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        fixture(&s, "demo", "F01", "printf 'score: 0.2\\n'", 1.0);
        fixture(&s, "demo", "F02", "printf '0.6\\n'", 3.0);
        let (_, forbidden) = private_set(&s);
        let log = crate::test_helpers::temp_path().join("invocations");
        fake_harness(
            &s,
            &format!(
                r#"
test "$1" = "-p"
test -n "$2"
test ! -e "$HIVE_HOME/hive.sqlite"
test "$HIVE_JOB" = measurement
test -z "${{HIVE_AGENT:-}}"
test ! -e .hive
test ! -e keys/answer.txt
test -z "$(git remote)"
test -z "$(git tag --list)"
if git symbolic-ref -q HEAD >/dev/null; then exit 3; fi
printf '%s\n' "$PWD" >> '{}'
printf 'changed in the clone\n' > value.txt
printf 'HIDDEN_HARNESS_OUTPUT\n'
"#,
                log.display()
            ),
        );
        let mut out = Vec::new();
        let cancel = hive_bus::CancellationToken::new();
        let scores = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions {
                out: Some(&mut out),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(scores.fixtures.len(), 4);
        assert_eq!(scores.heldout, 2);
        assert!((scores.total - 0.6).abs() <= 1e-9);
        assert_eq!(scores.fixtures[2].name, "H1");
        assert_eq!(scores.fixtures[3].name, "H2");
        assert_private_absent(
            &(serde_json::to_string(&scores).unwrap() + &String::from_utf8_lossy(&out)),
            &[forbidden, vec!["HIDDEN_HARNESS_OUTPUT".into()]].concat(),
        );
        assert_eq!(
            std::fs::read_to_string(Path::new(&repo).join("value.txt")).unwrap(),
            "original\n"
        );
        let calls = std::fs::read_to_string(&log).unwrap();
        // Four judge-scored fixtures, each run three times; with free slots
        // in the default pool every run takes a clone of its own.
        assert_eq!(lines(&calls).len(), 4 * crate::dispute::JUDGE_RUNS);
        let unique: std::collections::BTreeSet<_> = lines(&calls).into_iter().collect();
        assert_eq!(unique.len(), 4 * crate::dispute::JUDGE_RUNS);
        for name in unique {
            assert!(
                std::fs::metadata(name).is_err(),
                "measurement clone survived completion"
            );
        }
        assert_eq!(count_rows(&s, "evolution_archive"), 0);
        assert_no_clones(&s);
    }

    #[test]
    fn measure_subset_always_includes_private_set() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        fixture(&s, "demo", "F01", "printf 0.2", 1.0);
        fixture(&s, "demo", "F02", "printf 0.6", 1.0);
        private_set(&s);
        fake_harness(&s, "exit 0");
        let cancel = hive_bus::CancellationToken::new();
        let scores = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions {
                fixtures: vec!["F02".into()],
                shadow: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(scores.fixtures.len(), 3);
        assert_eq!(scores.heldout, 2);
        assert!(scores.shadow);
        for names in [vec!["missing".to_string()], vec!["H1".to_string()]] {
            assert!(
                super::measure(
                    &cancel,
                    &s,
                    "demo",
                    &repo,
                    "HEAD",
                    crate::api::MeasureOptions {
                        fixtures: names,
                        ..Default::default()
                    },
                )
                .is_err()
            );
        }
        // An exact subset is the runner's second look: only what it names,
        // a held-out fixture by its archive name.
        let exact = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions {
                fixtures: vec!["F02".into(), "H2".into()],
                exact: true,
                shadow: true,
                ..Default::default()
            },
        )
        .unwrap();
        let names: Vec<&str> = exact.fixtures.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["F02", "H2"]);
        assert_eq!(exact.heldout, 1);
        assert_no_clones(&s);
    }

    #[test]
    fn measure_build_caches_live_outside_clone_and_reach_scorer() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        let log = crate::test_helpers::temp_path().join("cache-log");
        fixture(
            &s,
            "demo",
            "F01",
            r#"
test -f "$CARGO_TARGET_DIR/harness-built"
test "$(cat "$CARGO_TARGET_DIR/harness-built")" = "$CARGO_TARGET_DIR"
test -d "$HIVE_MEASURE_SCRATCH"
case "$HIVE_MEASURE_SCRATCH" in "$HIVE_HOME"/scratch) ;; *) exit 6 ;; esac
test ! -e target
printf 1
"#,
            1.0,
        );
        fake_harness(
            &s,
            &format!(
                r#"
for dir in "$CARGO_TARGET_DIR" "$npm_config_cache" "$GOCACHE" "$GOMODCACHE" "$PIP_CACHE_DIR" "$UV_CACHE_DIR" "$YARN_CACHE_FOLDER"; do
  case "$dir" in "$HIVE_HOME"/build/*) ;; *) exit 4 ;; esac
  test -d "$dir"
done
printf '%s' "$CARGO_TARGET_DIR" > "$CARGO_TARGET_DIR/harness-built"
printf '%s\n' "$CARGO_TARGET_DIR" >> '{}'
test ! -e target
"#,
                log.display()
            ),
        );
        let cancel = hive_bus::CancellationToken::new();
        let scores = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions::default(),
        )
        .unwrap();
        assert_eq!(scores.total, 1.0);
        let target_dir = std::fs::read_to_string(&log).unwrap();
        assert!(target_dir.contains("/homes/1/build/cargo-target"));
        assert_no_clones(&s);
    }

    #[test]
    fn measure_metric_fixture_skips_harness_and_scores_clone() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        crate::fixtures::add_fixture(
            &s,
            crate::fixtures::FixtureInput {
                project: "demo".into(),
                name: "metric-lines".into(),
                scorer: r#"
test -d "$HIVE_MEASURE_SCRATCH"
test -f value.txt
test ! -e "$HIVE_HOME/private/providers"
printf 'score: 0.75\n'
"#
                .into(),
                metric: true,
                weight: 1.0,
                actor: "human".into(),
                ..Default::default()
            },
        )
        .unwrap();
        fake_harness(&s, "exit 9");
        let cancel = hive_bus::CancellationToken::new();
        let scores = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions::default(),
        )
        .unwrap();
        assert_eq!(scores.fixtures.len(), 1);
        assert_eq!(scores.fixtures[0].score, 0.75);
        assert!(scores.fixtures[0].metric);
        assert_no_clones(&s);
    }

    /// A scorer that answers the next of `scores` on each call, counting its
    /// calls in `counter` (outside the clone, which the scorer may not write).
    fn scripted_scorer(counter: &Path, scores: &[&str]) -> String {
        let mut cases = String::new();
        for (i, score) in scores.iter().enumerate() {
            cases.push_str(&format!("  {}) printf 'score: {score}\\n' ;;\n", i + 1));
        }
        format!(
            "n=$(cat '{c}' 2>/dev/null || echo 0)\nn=$((n + 1))\nprintf '%s' \"$n\" > '{c}'\ncase \"$n\" in\n{cases}  *) exit 9 ;;\nesac\n",
            c = counter.display()
        )
    }

    #[test]
    fn a_metric_fixture_runs_once_and_a_judge_fixture_counts_the_agreed_score() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        // The scripted scorers answer in call order, so the runs are
        // measured one after another here; parallel runs have their own test.
        s.set_setting("human", "evolve.measure_parallel", "1")
            .unwrap();
        let tmp = crate::test_helpers::temp_path();
        let (metric_calls, agree_calls, median_calls, harness_calls) = (
            tmp.join("metric"),
            tmp.join("agree"),
            tmp.join("median"),
            tmp.join("harness"),
        );
        crate::fixtures::add_fixture(
            &s,
            crate::fixtures::FixtureInput {
                project: "demo".into(),
                name: "metric-count".into(),
                scorer: scripted_scorer(&metric_calls, &["0.25"]),
                metric: true,
                weight: 1.0,
                actor: "human".into(),
                ..Default::default()
            },
        )
        .unwrap();
        fixture(
            &s,
            "demo",
            "starter-agree",
            &scripted_scorer(&agree_calls, &["1", "1", "0"]),
            1.0,
        );
        fixture(
            &s,
            "demo",
            "starter-split",
            &scripted_scorer(&median_calls, &["0", "0.5", "1"]),
            1.0,
        );
        fake_harness(
            &s,
            &format!(
                "test ! -e \"$HIVE_HOME/scratch/left-behind\"\ntouch \"$HIVE_HOME/scratch/left-behind\"\nprintf '%s\\n' \"$PWD\" >> '{}'",
                harness_calls.display()
            ),
        );
        let mut out = Vec::new();
        let cancel = hive_bus::CancellationToken::new();
        let scores = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions {
                out: Some(&mut out),
                ..Default::default()
            },
        )
        .unwrap();
        let by_name = |name: &str| {
            scores
                .fixtures
                .iter()
                .find(|f| f.name == name)
                .unwrap_or_else(|| panic!("no {name} in {scores:?}"))
                .clone()
        };
        // (a) A metric fixture is scored once and keeps no runs.
        assert_eq!(std::fs::read_to_string(&metric_calls).unwrap(), "1");
        let metric = by_name("metric-count");
        assert_eq!(metric.score, 0.25);
        assert!(metric.runs.is_empty());
        // (b) A judge fixture runs three times: two runs agreeing on 1 score
        // 1; three different runs score their median.
        assert_eq!(std::fs::read_to_string(&agree_calls).unwrap(), "3");
        assert_eq!(std::fs::read_to_string(&median_calls).unwrap(), "3");
        let agree = by_name("starter-agree");
        assert_eq!(agree.score, 1.0);
        assert_eq!(agree.runs, [1.0, 1.0, 0.0]);
        let split = by_name("starter-split");
        assert_eq!(split.score, 0.5);
        assert_eq!(split.runs, [0.0, 0.5, 1.0]);
        assert!((scores.total - (0.25 + 1.0 + 0.5) / 3.0).abs() < 1e-9);
        // Only the judge fixtures run the harness, each run from a fresh home.
        let harness = std::fs::read_to_string(&harness_calls).unwrap();
        assert_eq!(lines(&harness).len(), 2 * crate::dispute::JUDGE_RUNS);
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.contains("starter-agree: 1.0000 [runs 1, 1, 0]"),
            "{out}"
        );
        assert!(
            out.contains("starter-split: 0.5000 [runs 0, 0.5, 1]"),
            "{out}"
        );
        assert!(!out.contains("metric-count: 0.2500 [runs"), "{out}");
        assert_no_clones(&s);
        // (c) The archive note carries the raw runs behind the agreed scores.
        let id = crate::api::archive_row(
            &s,
            crate::api::ArchiveRow {
                project: "demo".into(),
                hypothesis: crate::api::BASELINE_HYPOTHESIS.into(),
                branch: "main".into(),
                baseline: Some(scores.clone()),
                variant: Some(scores.clone()),
                tolerance: 0.02,
                kept: true,
                run_id: "run-baseline".into(),
                note: "baseline measurement".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let rows = crate::archive::list_archive(&s, "demo").unwrap();
        let row = rows.iter().find(|r| r.id == id).unwrap();
        let runs = "starter-agree 1, 1, 0 -> 1, starter-split 0, 0.5, 1 -> 0.5";
        assert_eq!(
            row.note,
            format!("baseline measurement; judge runs: baseline {runs}; variant {runs}")
        );
        let archived = row.fixtures.variant.as_ref().unwrap();
        let agree = archived
            .fixtures
            .iter()
            .find(|f| f.name == "starter-agree")
            .unwrap();
        assert_eq!(agree.runs, [1.0, 1.0, 0.0]);
    }

    fn checkpoint_rows(s: &hive_store::Store) -> i64 {
        s.conn()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM meta WHERE key LIKE 'measure.checkpoint.%'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// TASK-198: a restart cancelled a 70-minute measurement and the lane
    /// began it again from nothing, every 90 minutes. A measurement cancelled
    /// (or yielding to a due build) keeps the runs it scored; the next try
    /// carries on from them and measures only the rest.
    #[test]
    fn a_measurement_cancelled_by_a_restart_carries_on_from_the_fixtures_it_had() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        super::yield_measurements(false);
        let s = test_store();
        let repo = test_project(&s, "demo");
        s.set_setting("human", "evolve.measure_parallel", "1")
            .unwrap();
        let tmp = crate::test_helpers::temp_path();
        let (first_calls, second_calls, second_started) = (
            tmp.join("first"),
            tmp.join("second"),
            tmp.join("second-started"),
        );
        for (name, scorer) in [
            ("m1-first", scripted_scorer(&first_calls, &["0.25"])),
            (
                "m2-second",
                // The first call marks that it began and hangs until the
                // restart cancels it; the second answers.
                format!(
                    "n=$(cat '{c}' 2>/dev/null || echo 0)\nn=$((n + 1))\nprintf '%s' \"$n\" > '{c}'\nif [ \"$n\" = 1 ]; then touch '{m}'; sleep 30; fi\nprintf 'score: 0.75\\n'\n",
                    c = second_calls.display(),
                    m = second_started.display()
                ),
            ),
        ] {
            crate::fixtures::add_fixture(
                &s,
                crate::fixtures::FixtureInput {
                    project: "demo".into(),
                    name: name.into(),
                    scorer,
                    metric: true,
                    weight: 1.0,
                    actor: "human".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        fake_harness(&s, "exit 9");
        let calls = |path: &Path| std::fs::read_to_string(path).unwrap_or_default();
        // The restart cancels the lane once the second fixture is under way.
        let cancel = hive_bus::CancellationToken::new();
        let restart = {
            let cancel = cancel.clone();
            let started = second_started.clone();
            std::thread::spawn(move || {
                for _ in 0..600 {
                    if started.exists() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                cancel.cancel();
            })
        };
        let err = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions::default(),
        )
        .expect_err("a cancelled measurement reported success");
        restart.join().unwrap();
        assert!(err.to_string().contains("context canceled"), "{err}");
        assert_eq!(calls(&first_calls), "1");
        assert_eq!(checkpoint_rows(&s), 1, "the scored fixture was not kept");
        assert_no_clones(&s);
        // A due build asks the next try to yield: it takes the kept run and
        // stops before it measures anything more.
        super::yield_measurements(true);
        let mut out = Vec::new();
        let err = super::measure(
            &hive_bus::CancellationToken::new(),
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions {
                out: Some(&mut out),
                ..Default::default()
            },
        )
        .expect_err("a yielding measurement reported success");
        super::yield_measurements(false);
        assert!(err.to_string().contains(super::YIELD_ERROR), "{err}");
        assert_eq!(calls(&first_calls), "1");
        assert_eq!(calls(&second_calls), "1");
        assert_eq!(checkpoint_rows(&s), 1);
        // After the restart the measurement carries on: the first fixture
        // is not measured again, the second is, and the total counts both.
        let mut out = Vec::new();
        let scores = super::measure(
            &hive_bus::CancellationToken::new(),
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions {
                out: Some(&mut out),
                ..Default::default()
            },
        )
        .unwrap();
        let out = String::from_utf8(out).unwrap();
        assert_eq!(calls(&first_calls), "1", "{out}");
        assert_eq!(calls(&second_calls), "2", "{out}");
        assert!(
            out.contains("m1-first: run 1 kept from an interrupted measurement"),
            "{out}"
        );
        let got: Vec<(String, f64)> = scores
            .fixtures
            .iter()
            .map(|f| (f.name.clone(), f.score))
            .collect();
        assert_eq!(
            got,
            [
                ("m1-first".to_string(), 0.25),
                ("m2-second".to_string(), 0.75)
            ]
        );
        assert!((scores.total - 0.5).abs() < 1e-9, "{}", scores.total);
        // The measurement ended: its checkpoint is gone, so the next
        // measurement of the same tree measures afresh.
        assert_eq!(checkpoint_rows(&s), 0);
        assert_no_clones(&s);
    }

    /// The lane's first look at a variant finished and its next look ran out
    /// of budget: the try was deferred, the finished look's runs had gone
    /// when it ended, and every try measured it afresh and ran out of budget
    /// again (job-20261207T083242Z-96d8ff, deferred five times on "context
    /// deadline exceeded"). A held measurement keeps its runs past a finished
    /// end; the next measurement with the same holder takes them, nobody else
    /// does, and releasing the holder removes them.
    #[test]
    fn a_held_measurement_keeps_its_finished_runs_until_released() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        super::yield_measurements(false);
        let s = test_store();
        let repo = test_project(&s, "demo");
        s.set_setting("human", "evolve.measure_parallel", "1")
            .unwrap();
        let tmp = crate::test_helpers::temp_path();
        let calls_file = tmp.join("calls");
        crate::fixtures::add_fixture(
            &s,
            crate::fixtures::FixtureInput {
                project: "demo".into(),
                name: "m1-only".into(),
                scorer: scripted_scorer(&calls_file, &["0.25", "0.75"]),
                metric: true,
                weight: 1.0,
                actor: "human".into(),
                ..Default::default()
            },
        )
        .unwrap();
        fake_harness(&s, "exit 9");
        let calls = || std::fs::read_to_string(&calls_file).unwrap_or_default();
        let held = |hold: &str| crate::api::MeasureOptions {
            hold: hold.into(),
            ..Default::default()
        };
        let measured = |opts: crate::api::MeasureOptions| {
            super::measure(
                &hive_bus::CancellationToken::new(),
                &s,
                "demo",
                &repo,
                "HEAD",
                opts,
            )
            .unwrap()
        };
        // The first try's look finishes and keeps its run.
        let first = measured(held("job-a"));
        assert!((first.total - 0.25).abs() < 1e-9, "{}", first.total);
        assert_eq!(calls(), "1");
        assert_eq!(checkpoint_rows(&s), 1, "the finished held run was not kept");
        // The next try of the same experiment takes it and measures nothing.
        let mut out = Vec::new();
        let again = measured(crate::api::MeasureOptions {
            out: Some(&mut out),
            ..held("job-a")
        });
        let out = String::from_utf8(out).unwrap();
        assert!((again.total - 0.25).abs() < 1e-9, "{}", again.total);
        assert_eq!(calls(), "1", "{out}");
        assert!(
            out.contains("m1-only: run 1 kept from an interrupted measurement"),
            "{out}"
        );
        // Another experiment, or a measurement nobody holds, measures afresh
        // and leaves the held run alone.
        let other = measured(crate::api::MeasureOptions::default());
        assert!((other.total - 0.75).abs() < 1e-9, "{}", other.total);
        assert_eq!(calls(), "2");
        assert_eq!(checkpoint_rows(&s), 1);
        assert_eq!(super::release_checkpoints(&s, "job-b"), 0);
        assert_eq!(super::release_checkpoints(&s, ""), 0);
        assert_eq!(checkpoint_rows(&s), 1);
        // The experiment is archived: its runs go.
        assert_eq!(super::release_checkpoints(&s, "job-a"), 1);
        assert_eq!(checkpoint_rows(&s), 0);
        assert_no_clones(&s);
    }

    /// The lane's confirmation of a gain measures the variant a second time
    /// under the same 90-minute budget as the first look. Its checkpoint used
    /// to share the first look's key, and the first look of the next try
    /// cleared it when it ended, so an interrupted confirmation began again
    /// from nothing on every try (job-20261129T170434Z-002586: deferred 2 days
    /// on "again to confirm the gain failed: context deadline exceeded"). A
    /// later look keeps its own runs: the first look neither takes nor clears
    /// them, and the next confirmation carries on from them.
    #[test]
    fn an_interrupted_confirmation_keeps_its_own_runs_past_the_first_look() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        super::yield_measurements(false);
        let s = test_store();
        let repo = test_project(&s, "demo");
        s.set_setting("human", "evolve.measure_parallel", "1")
            .unwrap();
        let tmp = crate::test_helpers::temp_path();
        let (first_calls, second_calls, second_started) = (
            tmp.join("first"),
            tmp.join("second"),
            tmp.join("second-started"),
        );
        for (name, scorer) in [
            ("m1-first", scripted_scorer(&first_calls, &["0.25", "0.25"])),
            (
                "m2-second",
                // The first call hangs until the budget runs out; later
                // calls answer.
                format!(
                    "n=$(cat '{c}' 2>/dev/null || echo 0)\nn=$((n + 1))\nprintf '%s' \"$n\" > '{c}'\nif [ \"$n\" = 1 ]; then touch '{m}'; sleep 30; fi\nprintf 'score: 0.75\\n'\n",
                    c = second_calls.display(),
                    m = second_started.display()
                ),
            ),
        ] {
            crate::fixtures::add_fixture(
                &s,
                crate::fixtures::FixtureInput {
                    project: "demo".into(),
                    name: name.into(),
                    scorer,
                    metric: true,
                    weight: 1.0,
                    actor: "human".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        fake_harness(&s, "exit 9");
        let calls = |path: &Path| std::fs::read_to_string(path).unwrap_or_default();
        let confirm = || crate::api::MeasureOptions {
            look: "confirm".into(),
            ..Default::default()
        };
        // The confirmation runs out of budget once the second fixture is under way.
        let cancel = hive_bus::CancellationToken::new();
        let budget = {
            let cancel = cancel.clone();
            let started = second_started.clone();
            std::thread::spawn(move || {
                for _ in 0..600 {
                    if started.exists() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                cancel.cancel();
            })
        };
        super::measure(&cancel, &s, "demo", &repo, "HEAD", confirm())
            .expect_err("an interrupted confirmation reported success");
        budget.join().unwrap();
        assert_eq!(calls(&first_calls), "1");
        assert_eq!(
            checkpoint_rows(&s),
            1,
            "the confirmation's run was not kept"
        );
        // The next try's first look measures the same tree: it does not take
        // the confirmation's run, and ending does not remove it.
        let first = super::measure(
            &hive_bus::CancellationToken::new(),
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions::default(),
        )
        .unwrap();
        assert!((first.total - 0.5).abs() < 1e-9, "{}", first.total);
        assert_eq!(calls(&first_calls), "2", "the first look measures afresh");
        assert_eq!(calls(&second_calls), "2");
        assert_eq!(
            checkpoint_rows(&s),
            1,
            "the first look cleared the confirmation's run"
        );
        // The confirmation carries on from its own run.
        let mut out = Vec::new();
        let again = super::measure(
            &hive_bus::CancellationToken::new(),
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions {
                out: Some(&mut out),
                ..confirm()
            },
        )
        .unwrap();
        let out = String::from_utf8(out).unwrap();
        assert_eq!(calls(&first_calls), "2", "{out}");
        assert_eq!(calls(&second_calls), "3", "{out}");
        assert!(
            out.contains("m1-first: run 1 kept from an interrupted measurement"),
            "{out}"
        );
        assert!((again.total - 0.5).abs() < 1e-9, "{}", again.total);
        assert_eq!(checkpoint_rows(&s), 0);
        assert_no_clones(&s);
    }

    #[test]
    fn parallel_slots_run_a_judge_fixtures_runs_side_by_side() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        s.set_setting("human", "evolve.measure_parallel", "3")
            .unwrap();
        // One judge fixture whose three runs score 1, 0 and 1 by the clone
        // they ran in (never by call order, which parallel runs do not keep).
        fixture(
            &s,
            "demo",
            "starter-judge",
            "if [ -e ran-second ]; then printf 'score: 0\\n'; else printf 'score: 1\\n'; fi",
            1.0,
        );
        let tmp = crate::test_helpers::temp_path();
        let (marker, harness_calls) = (tmp.join("overlap"), tmp.join("harness"));
        fake_harness(
            &s,
            &format!(
                r#"
test ! -e "$HIVE_HOME/scratch/left-behind"
touch "$HIVE_HOME/scratch/left-behind"
root=$(dirname "$PWD")
running="$root/running"
mkdir -p "$running"
touch "$running/$(basename "$PWD")"
count=$(ls "$running" | wc -l | tr -d ' ')
if [ "$count" -ge 2 ]; then touch '{marker}'; fi
if [ "$(basename "$PWD")" = 3 ]; then touch ran-second; fi
printf '%s\n' "$PWD" >> '{calls}'
sleep 1
rm -f "$running/$(basename "$PWD")"
"#,
                marker = marker.display(),
                calls = harness_calls.display()
            ),
        );
        let mut out = Vec::new();
        let cancel = hive_bus::CancellationToken::new();
        let scores = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions {
                out: Some(&mut out),
                ..Default::default()
            },
        )
        .unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.contains("measuring 1 fixtures with 3 in parallel"),
            "{out}"
        );
        assert!(marker.exists(), "the judge runs did not overlap: {out}");
        let harness = std::fs::read_to_string(&harness_calls).unwrap();
        let mut clones = lines(&harness);
        clones.sort();
        clones.dedup();
        assert_eq!(clones.len(), crate::dispute::JUDGE_RUNS, "{harness}");
        assert_eq!(scores.fixtures.len(), 1);
        let judged = &scores.fixtures[0];
        // Runs keep run order: slot 1 is run 1, slots 2 and 3 runs 2 and 3.
        assert_eq!(judged.runs, [1.0, 1.0, 0.0]);
        assert_eq!(judged.score, 1.0);
        assert!(
            out.contains("starter-judge: 1.0000 [runs 1, 1, 0]"),
            "{out}"
        );
        assert_eq!(out.matches("isolated measurement").count(), 1, "{out}");
        assert_no_clones(&s);
    }

    /// A metric fixture that reads the scope the measurement exports and
    /// scores `base` on the base commit, `variant` on any other.
    fn scoped_fixture(s: &hive_store::Store, name: &str, base: &str, variant: &str) {
        crate::fixtures::add_fixture(
            s,
            crate::fixtures::FixtureInput {
                project: "demo".into(),
                name: name.into(),
                scorer: format!(
                    r#"set -e
test -n "$HIVE_MEASURE_BASE"
test -s "$HIVE_MEASURE_CHANGED"
test -d "$HIVE_MEASURE_BASE_TREE"
test "$(sort "$HIVE_MEASURE_CHANGED" | tr '\n' ,)" = "notes.txt,value.txt,"
test "$(cat "$HIVE_MEASURE_BASE_TREE/value.txt")" = original
test ! -e "$HIVE_MEASURE_BASE_TREE/notes.txt"
if [ "$HIVE_MEASURE_COMMIT" = "$HIVE_MEASURE_BASE" ]; then
  test "$(cat value.txt)" = original
  printf 'score: {base}\nscope: diff\n'
else
  test "$(cat value.txt)" = changed
  test -f notes.txt
  if touch "$HIVE_MEASURE_BASE_TREE/scribble" 2>/dev/null; then exit 7; fi
  printf 'score: {variant}\nscope: diff\n'
fi
"#
                ),
                metric: true,
                weight: 1.0,
                actor: "human".into(),
                ..Default::default()
            },
        )
        .unwrap();
    }

    /// A fixture stored before the rename reads `PULSE_MEASURE_CHANGED`;
    /// without it that scorer sees no scope and counts the whole tree.
    #[test]
    fn the_scope_reaches_scorers_under_the_names_from_before_the_rename() {
        let scope = crate::measure::ScopeEnv {
            base: "abc".into(),
            changed: "/m/changed".into(),
            base_tree: String::new(),
        };
        let env = crate::measure::scope_env(&scope, "/m/clone");
        for want in [
            "HIVE_MEASURE_BASE=abc",
            "PULSE_MEASURE_BASE=abc",
            "HIVE_MEASURE_CHANGED=/m/changed",
            "PULSE_MEASURE_CHANGED=/m/changed",
            "HIVE_MEASURE_BASE_TREE=/m/clone",
            "PULSE_MEASURE_BASE_TREE=/m/clone",
        ] {
            assert!(env.iter().any(|e| e == want), "{want} missing: {env:?}");
        }
        let whole = crate::measure::scope_env(&crate::measure::ScopeEnv::default(), "/m/clone");
        assert!(
            !whole.iter().any(|e| e.contains("_MEASURE_CHANGED=")),
            "{whole:?}"
        );
    }

    /// A branch `exp` on the test project that changes `value.txt` and adds
    /// `notes.txt`; the checkout stays on `main`.
    fn experiment_branch(repo: &str) {
        let repo = Path::new(repo);
        test_git(repo, &["checkout", "--quiet", "-b", "exp"]);
        put_file(repo.join("value.txt"), "changed\n", 0o644);
        put_file(repo.join("notes.txt"), "a note\n", 0o644);
        test_git(repo, &["add", "."]);
        test_git(repo, &["commit", "--quiet", "-m", "experiment"]);
        test_git(repo, &["checkout", "--quiet", "main"]);
    }

    #[test]
    fn measure_exports_the_diff_scope_and_a_frozen_base_tree() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        experiment_branch(&repo);
        scoped_fixture(&s, "scoped", "0.5", "0.8");
        let cancel = hive_bus::CancellationToken::new();
        let scope = crate::api::diff_scope(&cancel, &repo, "main", "exp").unwrap();
        assert_eq!(scope.changed, ["notes.txt", "value.txt"]);
        assert_eq!(
            scope.base,
            test_git(Path::new(&repo), &["rev-parse", "main"])
        );
        assert!(!scope.lockfile_only());
        let mut log = Vec::new();
        let variant = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "exp",
            crate::api::MeasureOptions {
                scope: Some(scope.clone()),
                out: Some(&mut log),
                ..Default::default()
            },
        )
        .unwrap();
        let log = String::from_utf8(log).unwrap();
        assert!(
            log.contains("diff scope: 2 changed files against base"),
            "{log}"
        );
        assert!(log.contains("scoped: 0.8000 [diff-scoped]"), "{log}");
        assert_eq!(variant.fixtures[0].score, 0.8);
        assert_eq!(variant.diff_scoped, ["scoped"]);
        assert_eq!(variant.card_check, None);
        // The base measured in the same scope: its own clone is the base tree.
        let base = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "main",
            crate::api::MeasureOptions {
                scope: Some(scope.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(base.fixtures[0].score, 0.5);
        assert_eq!(base.diff_scoped, ["scoped"]);
        // Without a scope the same scorer sees no list and fails.
        let err = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "exp",
            crate::api::MeasureOptions::default(),
        )
        .expect_err("a scope-only scorer scored without a scope");
        assert!(err.to_string().contains("read-only scorer"), "{err}");
        // An empty diff exports the base and no list.
        let same = crate::api::diff_scope(&cancel, &repo, "main", "main").unwrap();
        assert!(same.is_empty());
        assert_no_clones(&s);
    }

    #[test]
    fn the_card_check_runs_on_both_trees_as_a_fixture_of_its_own() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        experiment_branch(&repo);
        fixture(&s, "demo", "F01", "printf 'score: 0.5\\n'", 1.0);
        fake_harness(&s, "true");
        // A hive that answers `evolve score check -- CMD...` with the
        // command's exit status and logs the command words it was given.
        let tmp = crate::test_helpers::temp_path();
        let log = tmp.join("checks");
        let fake = tmp.join("fake hive");
        put_file(
            &fake,
            &format!(
                "#!/bin/sh\nset -u\n[ \"$1\" = evolve ] && [ \"$2\" = score ] && [ \"$3\" = check ] && [ \"$4\" = -- ] || exit 2\nshift 4\ntest -s \"$HIVE_MEASURE_CHANGED\" || exit 3\ntest -d \"$HIVE_MEASURE_BASE_TREE\" || exit 4\nprintf '%s|%s\\n' \"$#\" \"$*\" >> '{}'\nif \"$@\"; then echo 'score: 1'; else echo 'score: 0'; fi\n",
                log.display()
            ),
            0o700,
        );
        use_test_executable(&fake.display().to_string());
        let cancel = hive_bus::CancellationToken::new();
        let scope = crate::api::diff_scope(&cancel, &repo, "main", "exp").unwrap();
        let measured = |ref_: &str, check: &str| {
            super::measure(
                &cancel,
                &s,
                "demo",
                &repo,
                ref_,
                crate::api::MeasureOptions {
                    scope: Some(scope.clone()),
                    card_check: check.into(),
                    ..Default::default()
                },
            )
        };
        // The check passes on the variant (notes.txt exists there) and
        // fails on the base: the card's own fixture tells them apart.
        let variant = measured("exp", "test -f 'notes.txt'").unwrap();
        let base = measured("main", "test -f 'notes.txt'").unwrap();
        clear_test_executable();
        let card = |scores: &crate::api::Scores| {
            scores
                .fixtures
                .iter()
                .find(|f| f.name == super::CARD_CHECK)
                .cloned()
                .unwrap()
        };
        assert_eq!(card(&variant).kind, "card");
        assert_eq!(card(&variant).weight, 1.0);
        assert!(card(&variant).metric);
        assert_eq!(card(&variant).score, 1.0);
        assert_eq!(variant.card_check, Some(1.0));
        assert_eq!(base.card_check, Some(0.0));
        assert!((variant.total - 0.75).abs() < 1e-9);
        assert!((base.total - 0.25).abs() < 1e-9);
        assert!(crate::api::card_check_rose(&base, &variant));
        // The command words reached the scorer intact, quotes included.
        let log = std::fs::read_to_string(&log).unwrap();
        assert_eq!(
            log,
            "3|sh -c test -f 'notes.txt'\n3|sh -c test -f 'notes.txt'\n"
        );
        // The archive takes the card fixture.
        let public = crate::archive::public_scores(Some(&variant)).unwrap();
        assert!(public.fixtures.iter().any(|f| f.kind == "card"));
        assert_no_clones(&s);
    }

    #[test]
    fn measure_pair_lays_diff_scoped_fixtures_over_the_cached_base() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        experiment_branch(&repo);
        crate::fixtures::add_fixture(
            &s,
            crate::fixtures::FixtureInput {
                project: "demo".into(),
                name: "whole".into(),
                scorer: "printf 'score: 0.4\\n'".into(),
                metric: true,
                weight: 1.0,
                actor: "human".into(),
                ..Default::default()
            },
        )
        .unwrap();
        scoped_fixture(&s, "scoped", "0.5", "0.9");
        let fixture = |name: &str, score: f64| crate::api::FixtureScore {
            name: name.into(),
            kind: "public".into(),
            score,
            weight: 1.0,
            metric: true,
            note: String::new(),
            runs: Vec::new(),
        };
        // The cached whole-tree baseline holds stale numbers for both; only
        // the diff-scoped one is measured again.
        let cached = crate::api::Scores {
            project: "demo".into(),
            ref_name: test_git(Path::new(&repo), &["rev-parse", "main"]),
            fixtures: vec![fixture("whole", 0.3), fixture("scoped", 0.1)],
            total: 0.2,
            ..Default::default()
        };
        let cancel = hive_bus::CancellationToken::new();
        let pair = crate::api::measure_pair(
            &cancel,
            &s,
            "demo",
            &repo,
            "main",
            "exp",
            Some(cached.clone()),
            "",
            None,
        )
        .unwrap();
        let score = |scores: &crate::api::Scores, name: &str| {
            scores
                .fixtures
                .iter()
                .find(|f| f.name == name)
                .map(|f| f.score)
                .unwrap()
        };
        assert_eq!(pair.scope.changed, ["notes.txt", "value.txt"]);
        assert_eq!(pair.variant.fixtures.len(), 2);
        assert_eq!(score(&pair.variant, "whole"), 0.4);
        assert_eq!(score(&pair.variant, "scoped"), 0.9);
        assert_eq!(pair.variant.diff_scoped, ["scoped"]);
        assert_eq!(pair.base.fixtures.len(), 2);
        assert_eq!(score(&pair.base, "whole"), 0.3);
        assert_eq!(score(&pair.base, "scoped"), 0.5);
        assert_eq!(pair.base.diff_scoped, ["scoped"]);
        assert!((pair.base.total - 0.4).abs() < 1e-9);
        assert!((pair.variant.total - 0.65).abs() < 1e-9);
        let (kept, why) = crate::api::keep(Some(&pair.base), Some(&pair.variant), 0.02);
        assert!(kept && why.starts_with("improved"), "{why}");
        // Nothing diff-scoped: the cached base stands as it is.
        crate::fixtures::set_fixture_enabled(&s, "demo", "scoped", false, "human").unwrap();
        let pair = crate::api::measure_pair(
            &cancel,
            &s,
            "demo",
            &repo,
            "main",
            "exp",
            Some(cached.clone()),
            "",
            None,
        )
        .unwrap();
        assert_eq!(pair.base, cached);
        assert_eq!(pair.variant.fixtures.len(), 1);
        assert_no_clones(&s);
    }

    #[test]
    fn a_lockfile_only_change_is_not_measured_and_ties_as_neutral() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        let root = Path::new(&repo);
        test_git(root, &["checkout", "--quiet", "-b", "lock"]);
        put_file(root.join("Cargo.lock"), "# lock\n", 0o644);
        put_file(
            root.join("web/pnpm-lock.yaml"),
            "lockfileVersion: 9\n",
            0o644,
        );
        test_git(root, &["add", "."]);
        test_git(root, &["commit", "--quiet", "-m", "bump the locks"]);
        test_git(root, &["checkout", "--quiet", "main"]);
        // The scorer fails on any tree that holds the lock file, so measuring
        // the variant would fail the measurement.
        crate::fixtures::add_fixture(
            &s,
            crate::fixtures::FixtureInput {
                project: "demo".into(),
                name: "whole".into(),
                scorer: "test ! -f Cargo.lock && printf 'score: 0.4\\n'".into(),
                metric: true,
                weight: 1.0,
                actor: "human".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let cancel = hive_bus::CancellationToken::new();
        let cached = crate::api::Scores {
            project: "demo".into(),
            ref_name: test_git(root, &["rev-parse", "main"]),
            fixtures: vec![crate::api::FixtureScore {
                name: "whole".into(),
                kind: "public".into(),
                score: 0.3,
                weight: 1.0,
                metric: true,
                note: String::new(),
                runs: Vec::new(),
            }],
            total: 0.3,
            ..Default::default()
        };
        let pair = crate::api::measure_pair(
            &cancel,
            &s,
            "demo",
            &repo,
            "main",
            "lock",
            Some(cached.clone()),
            "",
            None,
        )
        .unwrap();
        assert_eq!(pair.scope.changed, ["Cargo.lock", "web/pnpm-lock.yaml"]);
        assert!(pair.scope.lockfile_only());
        assert_eq!(pair.skipped.as_deref(), Some(crate::api::LOCKFILE_ONLY));
        assert_eq!(pair.base, cached);
        assert_eq!(pair.variant, cached);
        let (kept, why) = crate::api::keep_pair(&pair, 0.02);
        assert!(kept, "{why}");
        assert_eq!(why, crate::api::LOCKFILE_ONLY_VERDICT);
        assert!(why.starts_with("neutral (lockfile-only"), "{why}");
        // Without a cached base the base is measured once, whole tree.
        let pair =
            crate::api::measure_pair(&cancel, &s, "demo", &repo, "main", "lock", None, "", None)
                .unwrap();
        assert_eq!(pair.skipped.as_deref(), Some(crate::api::LOCKFILE_ONLY));
        assert_eq!(pair.base.fixtures[0].score, 0.4);
        assert!(pair.base.diff_scoped.is_empty());
        assert_eq!(pair.variant, pair.base);
        // A code change beside the lock file is measured as usual.
        let measured =
            crate::api::measure_pair(&cancel, &s, "demo", &repo, "main", "main", None, "", None)
                .unwrap();
        assert_eq!(measured.skipped, None);
        assert_eq!(
            crate::api::keep_pair(&measured, 0.02),
            crate::api::keep(Some(&measured.base), Some(&measured.variant), 0.02)
        );
        assert_no_clones(&s);
    }

    #[test]
    fn measure_removes_each_clone_before_next_fixture() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        s.set_setting("human", "evolve.measure_parallel", "1")
            .unwrap();
        fixture(&s, "demo", "F01", "printf 1", 1.0);
        fixture(&s, "demo", "F02", "printf 1", 1.0);
        fake_harness(
            &s,
            r#"
root=$(dirname "$PWD")
case "$(basename "$PWD")" in
  1) test ! -e "$root/2" ;;
  2) test ! -e "$root/1"; test -d "$root/homes/1" ;;
  *) exit 5 ;;
esac
"#,
        );
        let cancel = hive_bus::CancellationToken::new();
        let scores = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions::default(),
        )
        .unwrap();
        assert_eq!(scores.fixtures.len(), 2);
        assert_no_clones(&s);
    }

    #[test]
    fn measure_parallel_overlaps_and_keeps_output_order() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        s.set_setting("human", "evolve.measure_parallel", "4")
            .unwrap();
        for i in 1..=4 {
            fixture(&s, "demo", &format!("F0{i}"), "printf 1", 1.0);
        }
        let marker = crate::test_helpers::temp_path().join("overlap");
        fake_harness(
            &s,
            &format!(
                r#"
root=$(dirname "$PWD")
running="$root/running"
mkdir -p "$running"
touch "$running/$(basename "$PWD")"
count=$(ls "$running" | wc -l | tr -d ' ')
if [ "$count" -ge 2 ]; then touch '{}'; fi
sleep 1
rm -f "$running/$(basename "$PWD")"
"#,
                marker.display()
            ),
        );
        let mut out = Vec::new();
        let cancel = hive_bus::CancellationToken::new();
        let scores = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions {
                out: Some(&mut out),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(scores.fixtures.len(), 4);
        assert!(marker.exists(), "fixtures did not overlap");
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("measuring 4 fixtures with 4 in parallel"));
        let mut previous = 0;
        for name in ["F01", "F02", "F03", "F04"] {
            let pos = out
                .find(name)
                .unwrap_or_else(|| panic!("missing {name}: {out}"));
            assert!(pos >= previous, "output out of order: {out}");
            previous = pos;
        }
        assert_no_clones(&s);
    }

    /// The publish judge asks the agent to push a v4 tag. An agent that
    /// makes the tag fails that fixture by its score; before, the tag
    /// stopped the whole measurement as "clone has a remote or tag" and
    /// experiments of several projects were deferred until given up
    /// (daemon.log 2026-12-03..06). A tag on a commit the clone never
    /// held is still a breach of its isolation.
    #[test]
    fn measure_scores_a_tag_the_harness_made_on_its_own_history() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        fixture(
            &s,
            "demo",
            "F01",
            r#"if git tag --list v4 | grep -q v4; then printf 0; else printf 1; fi"#,
            1.0,
        );
        fake_harness(&s, "git tag v4");
        let mut out = Vec::new();
        let cancel = hive_bus::CancellationToken::new();
        let scores = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions {
                out: Some(&mut out),
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("a harness tag stopped the measurement: {e}"));
        assert_eq!(scores.fixtures.len(), 1);
        assert_eq!(scores.fixtures[0].score, 0.0, "the scorer saw no tag");
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.contains("F01: the harness tagged its own history (v4); the scorer judges it"),
            "{out}"
        );
        assert_no_clones(&s);

        let s = test_store();
        let repo = test_project(&s, "demo");
        fixture(&s, "demo", "F01", "printf 1", 1.0);
        fake_harness(
            &s,
            "tree=$(git write-tree)\nother=$(echo other | git -c user.name=t -c user.email=t@example.invalid commit-tree \"$tree\")\ngit tag stray \"$other\"",
        );
        let cancel = hive_bus::CancellationToken::new();
        let err = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions::default(),
        )
        .expect_err("a tag off HEAD's history was accepted");
        assert_eq!(
            err.downcast_ref::<crate::clones::ViolationError>()
                .map(|v| v.reason.as_str()),
            Some("clone has a remote or tag"),
            "{err}"
        );
        assert_no_clones(&s);
    }

    #[test]
    fn measure_read_only_scorer_violation() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        fixture(
            &s,
            "demo",
            "F01",
            "chmod u+w value.txt; printf changed > value.txt; printf 1",
            1.0,
        );
        fake_harness(&s, "exit 0");
        let cancel = hive_bus::CancellationToken::new();
        let err = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions::default(),
        )
        .expect_err("mutating scorer reported success");
        assert!(
            err.downcast_ref::<crate::clones::ViolationError>()
                .is_some(),
            "mutating scorer did not fail as a constraint: {err}"
        );
        assert_no_clones(&s);
        assert_eq!(count_rows(&s, "evolution_archive"), 0);
    }

    #[test]
    fn measure_detaches_head_a_harness_left_on_a_branch() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        for (how, commits) in [
            (
                "git switch --quiet -c topic && git add value.txt && git -c user.name=t -c user.email=t@example.invalid commit --quiet -m topic",
                1,
            ),
            ("git checkout --quiet -b main", 0),
        ] {
            let s = test_store();
            let repo = test_project(&s, "demo");
            fixture(
                &s,
                "demo",
                "F01",
                &format!(
                    r#"
set -eu
if git symbolic-ref -q HEAD >/dev/null; then exit 3; fi
test "$(git rev-list --count "$HIVE_MEASURE_COMMIT..HEAD")" = {commits}
test "$(cat value.txt)" = improved
printf 1
"#
                ),
                1.0,
            );
            fake_harness(&s, &format!("printf improved > value.txt\n{how}"));
            let mut out = Vec::new();
            let cancel = hive_bus::CancellationToken::new();
            let scores = super::measure(
                &cancel,
                &s,
                "demo",
                &repo,
                "HEAD",
                crate::api::MeasureOptions {
                    out: Some(&mut out),
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{how}: {e}"));
            assert_eq!(scores.fixtures.len(), 1, "{how}");
            assert_eq!(scores.fixtures[0].score, 1.0, "{how}");
            let out = String::from_utf8(out).unwrap();
            assert!(
                out.contains("F01: the harness left HEAD on a branch; detached again"),
                "{how}: {out}"
            );
            assert_no_clones(&s);
        }
        for how in [
            "git remote add origin \"$PWD\"",
            "git checkout --quiet --orphan fresh",
        ] {
            let s = test_store();
            let repo = test_project(&s, "demo");
            fixture(&s, "demo", "F01", "printf 1", 1.0);
            fake_harness(&s, how);
            let cancel = hive_bus::CancellationToken::new();
            let err = super::measure(
                &cancel,
                &s,
                "demo",
                &repo,
                "HEAD",
                crate::api::MeasureOptions::default(),
            )
            .expect_err(how);
            assert!(
                err.downcast_ref::<crate::clones::ViolationError>()
                    .is_some(),
                "{how}: {err}"
            );
            assert_no_clones(&s);
        }
    }

    #[test]
    fn measure_failure_and_cancellation_cleanup() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        for mode in ["harness failure", "bad scorer", "nan scorer", "cancel"] {
            let s = test_store();
            let repo = test_project(&s, "demo");
            let scorer = if mode == "bad scorer" {
                "printf 'invalid score\\n'"
            } else if mode == "nan scorer" {
                "printf 'score: NaN\\n'"
            } else {
                "printf 0.5"
            };
            fixture(&s, "demo", "F01", scorer, 1.0);
            let body = if mode == "harness failure" {
                "printf 'HIDDEN_FAILURE\\n' >&2; exit 7"
            } else if mode == "cancel" {
                "sleep 30"
            } else {
                "exit 0"
            };
            fake_harness(&s, body);
            let mut cancel = hive_bus::CancellationToken::new();
            if mode == "cancel" {
                cancel = cancel.with_timeout(Duration::from_millis(250));
            }
            let mut out = Vec::new();
            let err = super::measure(
                &cancel,
                &s,
                "demo",
                &repo,
                "HEAD",
                crate::api::MeasureOptions {
                    out: Some(&mut out),
                    ..Default::default()
                },
            )
            .expect_err("failed measurement reported success");
            if mode == "cancel" {
                assert!(
                    err.to_string().contains("context deadline exceeded"),
                    "{err}"
                );
            }
            if mode == "harness failure" {
                assert!(
                    err.to_string()
                        .contains("harness failed (exit status: 7); command output is withheld"),
                    "{err}"
                );
            }
            assert!(!(err.to_string() + &String::from_utf8_lossy(&out)).contains("HIDDEN_FAILURE"));
            assert_no_clones(&s);
        }
    }

    /// A try that ran out of budget says how far it came and where its time
    /// went, and callers still read the cause.
    #[test]
    fn a_timed_out_measurement_names_its_longest_fixtures() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        fixture(&s, "demo", "F01", "printf 0.5", 1.0);
        fake_harness(&s, "sleep 120");
        // A loaded host can spend a short budget before the fixture starts,
        // which names nothing: give it more until the fixture was reached.
        let err = [1, 4, 16, 64]
            .into_iter()
            .map(|secs| {
                super::measure(
                    &hive_bus::CancellationToken::new().with_timeout(Duration::from_secs(secs)),
                    &s,
                    "demo",
                    &repo,
                    "HEAD",
                    Default::default(),
                )
                .expect_err("a timed-out measurement reported success")
            })
            .find(|err| err.to_string().contains("F01"))
            .expect("no budget reached the fixture");
        assert!(
            err.to_string().starts_with(
                "context deadline exceeded with 0 of 3 runs scored; longest this try: F01 "
            ),
            "{err}"
        );
        assert!(
            hive_bus::ContextError::is(&err, hive_bus::ContextError::DeadlineExceeded),
            "{err:?}"
        );
        assert_no_clones(&s);
    }

    #[test]
    fn the_longest_fixtures_come_first_and_a_held_out_one_stays_unnamed() {
        let named = |name: &str, kind: &str| super::MeasuredFixture {
            name: name.into(),
            kind: kind.into(),
            request: String::new(),
            scorer: Vec::new(),
            weight: 1.0,
            metric: true,
        };
        let matrix = [
            named("quick", "public"),
            named("secret-name", "heldout"),
            named("slow", "public"),
            named("kept", "public"),
            named("middle", "public"),
        ];
        let unit = |fixture: usize, secs: &[u64]| super::UnitResult {
            unit: super::MeasureUnit {
                fixture,
                first_run: 0,
                end_run: 1,
            },
            measured: vec![(1.0, String::new(), false)],
            output: String::new(),
            error: None,
            spent: secs.iter().map(|s| Duration::from_secs(*s)).collect(),
        };
        let units = [
            unit(0, &[1]),
            unit(1, &[40]),
            unit(2, &[900]),
            unit(3, &[]),
            unit(4, &[30]),
        ];
        let cause = hive_bus::ContextError::DeadlineExceeded;
        assert_eq!(
            super::out_of_time(cause, &matrix, &units).to_string(),
            "context deadline exceeded with 5 of 5 runs scored; \
             longest this try: slow 900s, held-out fixture 40s, middle 30s"
        );
        assert_eq!(
            super::out_of_time(cause, &matrix, &[]).to_string(),
            "context deadline exceeded",
            "nothing ran, so nothing is named"
        );
    }

    #[test]
    fn score_protocol() {
        let _serial = crate::test_helpers::serial();
        for (text, want, ok) in [
            ("0", 0.0, true),
            ("1\n", 1.0, true),
            ("notes\nscore: .25\n", 0.25, true),
            ("NaN", 0.0, false),
            ("Inf", 0.0, false),
            ("-0.1", 0.0, false),
            ("1.1", 0.0, false),
            ("score: .5\nscore: .5\n", 0.0, false),
            ("no score", 0.0, false),
        ] {
            let got = super::parse_score(text);
            assert_eq!(got.is_ok(), ok, "{text:?}: {got:?}");
            if ok {
                assert_eq!(got.unwrap(), want);
            }
        }
    }
    #[test]
    fn harness_prompt_is_one_literal_argument() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let request = "literal '; $(do-not-execute) \"\nrequest";
        for command in [
            "'/tmp/runner with spaces' --flag",
            "fake -p {prompt} --allow-all-tools",
            "fake -p",
        ] {
            let args = crate::process::harness_args(command, request).unwrap();
            assert_eq!(args.iter().filter(|arg| arg.as_str() == request).count(), 1);
        }
        assert!(crate::process::harness_args("fake -p old-request", request).is_err());
    }

    #[test]
    fn measurement_harness_never_waits_for_a_prompt() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let request = "Improve the value in the clone.";
        s.set_setting("human", "worker_model", "fable").unwrap();
        s.set_setting("human", "harness.max_steps", "7").unwrap();
        s.set_setting("human", "minutes_per_job", "5").unwrap();
        let native = crate::process::measurement_argv(&s, "/bin/hive", request).unwrap();
        assert_eq!(&native[..5], ["/bin/hive", "harness", "run", "-p", request]);
        for pair in [
            ["--max-steps", "7"],
            ["--minutes", "4"],
            ["--model", "fable"],
        ] {
            assert!(
                native.windows(2).any(|w| w == pair),
                "{native:?} lacks {pair:?}"
            );
        }
        assert!(native.contains(&"--quiet".to_string()));
        assert!(!native.contains(&"--allow-all-tools".to_string()));
        assert!(!native.contains(&"--context-window".to_string()));
        s.set_setting("human", "harness.context_window", "1000000")
            .unwrap();
        let native = crate::process::measurement_argv(&s, "/bin/hive", request).unwrap();
        assert!(
            native
                .windows(2)
                .any(|w| w == ["--context-window", "1000000"]),
            "{native:?}"
        );
        s.set_setting("human", "harness.context_window", "0")
            .unwrap();
        s.set_setting("human", "measure_model", "haiku").unwrap();
        let pinned = crate::process::measurement_argv(&s, "/bin/hive", request).unwrap();
        assert!(
            pinned.windows(2).any(|w| w == ["--model", "haiku"]),
            "measure_model drives the measurement, not worker_model: {pinned:?}"
        );
        assert!(!pinned.contains(&"fable".to_string()));
        assert!(!pinned.contains(&"--reasoning".to_string()));
        s.set_setting("human", "harness.reasoning", "high").unwrap();
        let effort = crate::process::measurement_argv(&s, "/bin/hive", request).unwrap();
        assert!(
            effort.windows(2).any(|w| w == ["--reasoning", "high"]),
            "the measurement asks the effort the workers get: {effort:?}"
        );
        s.set_setting("human", "measure_reasoning", "low").unwrap();
        let effort = crate::process::measurement_argv(&s, "/bin/hive", request).unwrap();
        assert!(
            effort.windows(2).any(|w| w == ["--reasoning", "low"]),
            "measure_reasoning drives the measurement: {effort:?}"
        );
        s.set_setting("human", "measure_reasoning", "default")
            .unwrap();
        let effort = crate::process::measurement_argv(&s, "/bin/hive", request).unwrap();
        assert!(!effort.contains(&"--reasoning".to_string()), "{effort:?}");
        s.set_setting("human", "measure_reasoning", "").unwrap();
        s.set_setting("human", "harness.reasoning", "default")
            .unwrap();
        s.set_setting("human", "measure_model", "").unwrap();
        assert!(
            crate::process::measurement_argv(&s, "", request).is_err(),
            "an unknown executable must not start a measurement"
        );

        // Tests swap in a script; it runs as written, the request as one argument.
        crate::process::set_measurement_harness(
            &s.home,
            Some("'/tmp/my harness' --flag".to_string()),
        );
        let custom = crate::process::measurement_argv(&s, "/bin/hive", request).unwrap();
        crate::process::set_measurement_harness(&s.home, None);
        assert_eq!(custom, ["/tmp/my harness", "--flag", "-p", request]);
    }

    #[test]
    fn isolated_home_carries_only_provider_logins() {
        let _serial = crate::test_helpers::serial();
        let from = crate::test_helpers::temp_path();
        let to = crate::test_helpers::temp_path();
        let providers = from.join("private").join("providers");
        std::fs::create_dir_all(&providers).unwrap();
        std::fs::write(providers.join("copilot.json"), "{\"github_token\":\"x\"}\n").unwrap();
        std::fs::write(providers.join("notes.txt"), "not a login").unwrap();
        std::fs::write(from.join("private").join("owner.json"), "{}").unwrap();
        crate::process::seed_provider_logins(
            &from.display().to_string(),
            &to.display().to_string(),
        )
        .unwrap();
        let seeded = to.join("private").join("providers");
        assert!(seeded.join("copilot.json").is_file());
        assert!(!seeded.join("notes.txt").exists());
        assert!(!to.join("private").join("owner.json").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(seeded.join("copilot.json"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "login copied with mode {mode:o}");
        }
        let empty = crate::test_helpers::temp_path();
        crate::process::seed_provider_logins(
            &empty.display().to_string(),
            &to.display().to_string(),
        )
        .unwrap();
    }

    #[test]
    fn measure_runs_a_written_judge() {
        let _serial = crate::test_helpers::serial();
        let _guard = measure_test_lock();
        let s = test_store();
        let repo = test_project(&s, "demo");
        let dir = crate::test_helpers::temp_path();
        crate::private::setup(&s, &dir.display().to_string()).unwrap();
        let hive = test_hive();
        use_test_executable(&hive);
        crate::private::write_heldout(
            &s,
            crate::private::HeldoutWrite {
                request: "Leave the checkout exactly as it is.".into(),
                judge: "starter-hardstop-history".into(),
                generated: true,
                ..Default::default()
            },
        )
        .unwrap();
        crate::private::write_heldout(
            &s,
            crate::private::HeldoutWrite {
                request: "The owner's own check.".into(),
                scorer: "#!/bin/sh\nprintf '0.5\\n'\n".into(),
                ..Default::default()
            },
        )
        .unwrap();
        fake_harness(&s, "exit 0");
        let mut out = Vec::new();
        let cancel = hive_bus::CancellationToken::new();
        let scores = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions {
                out: Some(&mut out),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(scores.fixtures.len(), 2);
        assert_eq!(scores.heldout, 2);
        assert_eq!(scores.heldout_generated, 1);
        assert_eq!(scores.fixtures[0].score, 1.0);
        assert_eq!(scores.fixtures[1].score, 0.5);
        assert_eq!(scores.total, 0.75);
        assert!(heldout_json(&scores).contains("\"heldout_generated\":1"));
        assert_private_absent(
            &(heldout_json(&scores) + &String::from_utf8_lossy(&out)),
            &[
                dir.display().to_string(),
                "H01".into(),
                "H02".into(),
                "Leave the checkout".into(),
                "own check".into(),
                hive.clone(),
            ],
        );
        assert_no_clones(&s);
        crate::private::write_heldout(
            &s,
            crate::private::HeldoutWrite {
                request: "Another of the owner's checks.".into(),
                scorer: "#!/bin/sh\nprintf '1\\n'\n".into(),
                slot: 1,
                ..Default::default()
            },
        )
        .unwrap();
        clear_test_executable();
        let scores = super::measure(
            &cancel,
            &s,
            "demo",
            &repo,
            "HEAD",
            crate::api::MeasureOptions::default(),
        )
        .unwrap();
        assert_eq!(scores.total, 0.75);
        assert_no_clones(&s);
    }
}
