#![allow(dead_code, reason = "not every item has a caller in the crate")]
#![allow(
    clippy::too_many_arguments,
    clippy::unused_unit,
    reason = "signatures intentionally mirror the original runner"
)]

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

pub(crate) const LAND_LOCK_MINUTES: i32 = 30;
pub(crate) const LAND_REQUEUE_LIMIT: i32 = 2;
const LAND_RETRY_META_PREFIX: &str = "landing-retry:";
/// Meta key prefix of a branch the daemon holds: one `hold_recipe_branch` or
/// `hold_lockfile_branch` left for a human, or a dependency bump that waits
/// for its versions to age (`wait_for_release_age`).
const LAND_HELD_META_PREFIX: &str = "landing-held:";
/// How long the daemon leaves a held branch alone before it looks again.
pub(crate) const HELD_RECHECK_MINUTES: i64 = 30;
/// Minutes a branch whose setup fails waits before the daemon tries it again:
/// a branch that bumps a dependency can never pass setup against main's
/// restored lockfile, so retrying every loop just burns a worktree each pass.
const SETUP_RETRY_MINUTES: i64 = 20;

/// The manifest files that pair with a lockfile: a branch that changes one of
/// these relative to `before` also changes its lockfile, and main's lockfile
/// is restored over the merge, so setup can never pass for it.
// `pnpm-workspace.yaml` is where pnpm 10 keeps `overrides`, `catalog:` and
// the install settings its lockfile records: a branch that changes it with
// the lockfile is a dependency bump like any `package.json` change, and
// main's lockfile over the branch's workspace file fails the frozen install
// (`ERR_PNPM_LOCKFILE_CONFIG_MISMATCH`) just as main's lockfile over a
// changed `package.json` would.
static MANIFEST_FILES: &[&str] = &[
    "package.json",
    "pnpm-workspace.yaml",
    "Cargo.toml",
    "pyproject.toml",
    "setup.py",
    "requirements.txt",
    "Gemfile",
    "go.mod",
    "pom.xml",
    "build.gradle",
    "composer.json",
];

/// True when `path` is a dependency manifest (its file name, anywhere in the
/// tree, matches a known manifest).
pub(crate) fn manifest_path(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    MANIFEST_FILES.contains(&name)
}
pub(crate) const RESULT_FILE: &str = "HIVE_RESULT.md";
/// The branches `hive land` takes: an agent's (`hive/`, or `pulse/` for one
/// made before the rename) and a kept experiment's.
pub(crate) static LANDED_BRANCH_PREFIXES: &[&str] = &["hive/", "pulse/", "evolve/"];
pub(crate) static LAND_REFUSED_PATHS: &[&str] = &[
    "docs/evolution/constitution.md",
    "docs/evolution/evaluators.md",
    "docs/evolution/STOP",
    ".github/workflows/",
];
pub(crate) static HUMAN_LANDED_PATHS: &[&str] = &[crate::recipe::RECIPE_PATH];
pub(crate) static CHECK_CONFIG_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^[^/]+\.config\.(js|cjs|mjs|ts|json)$").unwrap());

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct LandOpts {
    pub job: crate::util::Row,
    pub verify: bool,
    pub by_hand: bool,
    #[serde(skip)]
    pub ctx: Option<hive_bus::CancellationToken>,
    pub archive_id: String,
    pub run_id: String,
    /// The merge commit's title when no job names one.
    #[serde(default)]
    pub title: String,
    /// A sync landing merges the project's own upstream into the default branch
    /// (landing_hold::sync_upstream): what the remote already holds is the owner's
    /// published truth, so the refusals that police agent branches (owner paths,
    /// recipe changes, an empty diff) do not apply; the check still does.
    #[serde(default)]
    pub sync: bool,
    /// The upstream tip a sync landing merges. A merged result that fails the
    /// project's check the way this tip itself fails it carries the forge's
    /// own red in instead of holding: the forge is red already, and only a
    /// checkout that holds its head lets the pipeline fix start (pipeline.rs).
    #[serde(default)]
    pub upstream: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct LandResult {
    pub state: String,
    pub note: String,
}

pub(crate) fn setup_lockfiles() -> Vec<String> {
    [
        "uv.lock",
        "poetry.lock",
        "Pipfile.lock",
        "pnpm-lock.yaml",
        "yarn.lock",
        "bun.lock",
        "bun.lockb",
        "package-lock.json",
        "go.sum",
        "Cargo.lock",
        "Gemfile.lock",
        crate::recipe::RECIPE_PATH,
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

pub(crate) fn branch_files(root: String, base: String, branch: String) -> Vec<String> {
    let spec = format!("{base}..{branch}");
    let out = crate::util::git_timeout(
        &root,
        Duration::from_secs(60),
        &["diff", "--name-only", &spec],
    );
    if !out.ok() {
        return Vec::new();
    }
    let mut files = out
        .stdout
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    files.sort();
    files
}

pub(crate) fn refused_paths(files: Vec<String>, branch: String) -> Vec<String> {
    let mut guarded = LAND_REFUSED_PATHS
        .iter()
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
    if hive_store::agent_branch(&branch) {
        guarded.extend(hive_store::OWNER_PATHS.iter().map(|s| s.to_string()));
    }
    let mut out = Vec::new();
    for f in files {
        if guarded.iter().any(|p| f == *p || f.starts_with(p)) {
            out.push(f);
        }
    }
    out.sort();
    out
}

pub(crate) fn check_definition_files(
    verify_cmd: String,
    files: Vec<String>,
    root: String,
) -> Vec<String> {
    let mut names = check_files();
    for tok in crate::util::split_shell(&verify_cmd) {
        let clean = tok
            .trim_matches(['\'', '"'])
            .trim_start_matches("./")
            .trim_end_matches('/')
            .to_string();
        if !clean.is_empty()
            && !clean.starts_with('-')
            && (clean.contains('/')
                || crate::util::file_exists(&Path::new(&root).join(&clean).display().to_string()))
        {
            names.push(clean);
        }
    }
    names.sort();
    names.dedup();
    let mut out = Vec::new();
    for f in files {
        if names
            .iter()
            .any(|n| f == *n || f.starts_with(&format!("{n}/")))
            || CHECK_CONFIG_RE.is_match(&f)
        {
            out.push(f);
        }
    }
    out
}

pub(crate) fn run_base_check_files(worktree: String, before: String, files: Vec<String>) -> () {
    for f in files {
        let spec = format!("{before}:{f}");
        if crate::util::git_timeout(
            &worktree,
            Duration::from_secs(10),
            &["cat-file", "-e", &spec],
        )
        .ok()
        {
            crate::util::git_timeout(
                &worktree,
                Duration::from_secs(60),
                &["checkout", &before, "--", &f],
            );
        } else {
            let _ = std::fs::remove_file(Path::new(&worktree).join(&f));
        }
    }
}

pub(crate) fn checkout_state(root: String, default_branch: String) -> Option<bool> {
    let head = crate::util::git_timeout(
        &root,
        Duration::from_secs(10),
        &["rev-parse", "--abbrev-ref", "HEAD"],
    );
    let status = crate::util::git_timeout(
        &root,
        Duration::from_secs(60),
        &["status", "--porcelain", "--untracked-files=no"],
    );
    Some(
        head.ok()
            && head.stdout.trim() == default_branch
            && status.ok()
            && status.stdout.trim().is_empty(),
    )
}

/// The lock holds "pid time branch": the hub reads the branch to word the
/// conversation or task whose landing is under way "Reviewing". A lock whose
/// holder is gone goes at once (see `landing_lock_abandoned`); a live holder
/// keeps it for `LAND_LOCK_MINUTES`.
pub(crate) fn landing_lock(root: String, now: String, branch: &str) -> String {
    let path = Path::new(&root).join(".git").join("hive-land.lock");
    for _ in 0..2 {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                let _ = writeln!(f, "{} {} {}", std::process::id(), now, branch);
                return path.display().to_string();
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if !landing_lock_abandoned(&path) {
                    return String::new();
                }
                let _ = std::fs::remove_file(&path);
            }
            Err(_) => return String::new(),
        }
    }
    String::new()
}

/// Whether the landing lock at `path` belongs to nobody any more: the pid it
/// names is not running, or it is older than `LAND_LOCK_MINUTES`. Checking
/// the pid matters because the daemon restarts for every self-update: a
/// landing cut off by one left its lock behind, and until the age rule
/// cleared it 30 minutes later every pass said "another landing holds" and
/// the project's queue stood still. A lock without a readable pid (an empty
/// one, a hand-written one) keeps the age rule alone.
pub(crate) fn landing_lock_abandoned(path: &Path) -> bool {
    let holder = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| text.split_whitespace().next()?.parse::<i32>().ok())
        .unwrap_or(0);
    if holder > 0 && !crate::sweep::process_alive(holder) {
        return true;
    }
    let Ok(st) = std::fs::metadata(path) else {
        return true;
    };
    st.modified()
        .ok()
        .and_then(|m| m.elapsed().ok())
        .is_some_and(|age| age >= Duration::from_secs((LAND_LOCK_MINUTES as u64) * 60))
}

pub(crate) fn save_branch_patch(
    root: String,
    base: String,
    branch: String,
    home: String,
    slug: String,
) -> String {
    let folder = Path::new(&home).join("patches").join(&slug);
    let _ = std::fs::create_dir_all(&folder);
    let spec = format!("{base}..{branch}");
    let out = crate::util::git_timeout(
        &root,
        Duration::from_secs(120),
        &["format-patch", "--stdout", &spec],
    );
    let path = folder.join(format!("{}.patch", branch.replace('/', "__")));
    let _ = std::fs::write(&path, if out.ok() { out.stdout } else { String::new() });
    path.display().to_string()
}

/// The branch a failed run's commits are kept on in the owner's checkout. It
/// is not the job's own `hive/<agent>/<job>`: an in-place retry of the same
/// job by the same agent lands on that name and would be refused as "already
/// exists". The sweep removes it after `daemon.sweep_branch_days`, saving a
/// patch first.
pub(crate) fn failed_work_branch(agent: &str, job_id: &str) -> String {
    format!("hive/{agent}/{job_id}-failed")
}

/// Keeps the commits of a run whose check failed, so a retry brief that says
/// "start from branch X" finds X instead of rebuilding the work from the run
/// record: the clone's HEAD is fetched into the owner's checkout as
/// [`failed_work_branch`] and saved as a patch under
/// `<HIVE_HOME>/patches/<slug>/`. The clone is removed right after the run,
/// so this is the last moment the commits exist. Never fails the run; returns
/// the clause for its summary ("" when nothing could be kept). `fetch`
/// brings the clone's `HEAD` to the ref it is given and says whether it did
/// ([`crate::run::fetch_run_work`]). A branch of that name left by an
/// earlier kept run of the same job is moved to this run's commits: the
/// next brief starts from the newest work, never from the older run's
/// (review of PR 299). When the fetch fails the branch is left as it was
/// and nothing is said kept, so the caller keeps the clone instead.
#[allow(clippy::too_many_arguments)]
pub(crate) fn keep_failed_work(
    root: &str,
    fetch: impl FnOnce(&str) -> bool,
    base: &str,
    branch: &str,
    home: &str,
    slug: &str,
) -> String {
    if root.is_empty() || base.is_empty() || branch.is_empty() {
        return String::new();
    }
    if !fetch(&format!("refs/heads/{branch}")) {
        return String::new();
    }
    let patch = save_branch_patch(
        root.to_string(),
        base.to_string(),
        branch.to_string(),
        home.to_string(),
        slug.to_string(),
    );
    if std::fs::metadata(&patch).map_or(0, |m| m.len()) == 0 {
        let _ = std::fs::remove_file(&patch);
        return format!("its commits are kept on branch {branch}");
    }
    format!("its commits are kept on branch {branch} and in {patch}")
}

/// The most commits `replay_from_fork` copies; an experiment branch carries a handful.
const REPLAY_FORK_MAX_COMMITS: usize = 200;

/// Copies the commits of `branch` after `fork` (its run's base) onto the commit checked
/// out in `worktree`, one three-way `merge-tree` per commit along the branch's
/// first-parent line, each copy keeping its author, date and message plus a
/// `(cherry picked from commit ...)` line. Used when the default branch was squashed to
/// a new root after the branch forked: the two share no commit, so a merge would
/// conflict on every file, while the branch's own changes still apply. Only objects are
/// written; the caller merges the returned tip. Returns the tip and how many commits
/// were copied, or why the copy failed (a conflict, too many commits, a git error).
pub(crate) fn replay_from_fork(
    worktree: &str,
    fork: &str,
    branch: &str,
) -> std::result::Result<(String, usize), String> {
    let git = |timeout: u64, args: &[&str]| {
        crate::util::git_timeout(worktree, Duration::from_secs(timeout), args)
    };
    let head = git(10, &["rev-parse", "--verify", "HEAD"]);
    if !head.ok() {
        return Err(format!(
            "no commit to replay onto: {}",
            crate::util::trunc(head.stderr.trim(), 160)
        ));
    }
    let listed = git(
        60,
        &[
            "rev-list",
            "--first-parent",
            "--reverse",
            &format!("{fork}..{branch}"),
        ],
    );
    if !listed.ok() {
        return Err(crate::util::trunc(listed.stderr.trim(), 200));
    }
    let shas = listed
        .stdout
        .split_whitespace()
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    if shas.len() > REPLAY_FORK_MAX_COMMITS {
        return Err(format!(
            "{} commits to replay, more than {REPLAY_FORK_MAX_COMMITS}",
            shas.len()
        ));
    }
    let mut tip = head.stdout.trim().to_string();
    for sha in &shas {
        let short = crate::recipe::short(sha, 12);
        // The commit's own change is its diff against its first parent (the run base
        // for the first one): that is the merge base of the three-way merge.
        let tree = git(
            120,
            &[
                "merge-tree",
                "--write-tree",
                &format!("--merge-base={sha}^1"),
                &tip,
                sha,
            ],
        );
        let tree_id = tree.stdout.lines().next().unwrap_or("").trim().to_string();
        if !tree.ok() || tree_id.len() < 40 {
            let conflicted = tree
                .stdout
                .lines()
                .skip(1)
                .take_while(|l| !l.trim().is_empty())
                .filter_map(|l| l.split('\t').nth(1))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .take(4)
                .collect::<Vec<_>>()
                .join(", ");
            let why = if conflicted.is_empty() {
                crate::util::trunc(tree.stderr.trim(), 160)
            } else {
                format!("conflicts in {conflicted}")
            };
            return Err(format!("replaying {short} from the run base: {why}"));
        }
        let shown = git(10, &["log", "-1", "--format=%an%n%ae%n%aI", sha]);
        let mut fields = shown.stdout.lines();
        let (Some(name), Some(email), Some(date)) = (fields.next(), fields.next(), fields.next())
        else {
            return Err(format!(
                "could not read {short}: {}",
                crate::util::trunc(shown.stderr.trim(), 160)
            ));
        };
        let message = git(10, &["log", "-1", "--format=%B", sha]).stdout;
        let message = message.trim_end();
        let message = format!(
            "{}\n\n(cherry picked from commit {sha})",
            if message.is_empty() {
                "(no message)"
            } else {
                message
            }
        );
        let made = crate::util::git_timeout_env(
            worktree,
            Duration::from_secs(30),
            &[
                format!("GIT_AUTHOR_NAME={name}"),
                format!("GIT_AUTHOR_EMAIL={email}"),
                format!("GIT_AUTHOR_DATE={date}"),
            ],
            &[
                "-c",
                "user.name=hive",
                "-c",
                "user.email=hive@hive.local",
                "-c",
                "commit.gpgsign=false",
                "commit-tree",
                &tree_id,
                "-p",
                &tip,
                "-m",
                &message,
            ],
        );
        let copy = made.stdout.trim().to_string();
        if !made.ok() || copy.len() < 40 {
            return Err(format!(
                "copying {short} failed: {}",
                crate::util::trunc(made.stderr.trim(), 200)
            ));
        }
        tip = copy;
    }
    Ok((tip, shas.len()))
}

pub(crate) fn requeue_job(
    s: &hive_store::Store,
    now: String,
    job: crate::util::Row,
    actor: String,
    why: String,
    patch: String,
) -> String {
    let conn = match s.conn() {
        Ok(c) => c,
        Err(_) => return "failed".to_string(),
    };
    let earlier = crate::util::must_one(
        &conn,
        "SELECT count(*) AS n FROM events WHERE action = 'job.requeue' AND subject = ?",
        &[&job.str("id")],
    )
    .int("n");
    let kept = if patch.is_empty() {
        String::new()
    } else {
        format!("; earlier attempt kept at {patch}")
    };
    if earlier >= LAND_REQUEUE_LIMIT {
        let _ = crate::jobs::finish_job(
            s,
            job.str("id"),
            actor.clone(),
            "failed".to_string(),
            format!("not landed after {earlier} requeues: {why}{kept}"),
            String::new(),
            -1,
        );
        crate::util::exec1(
            &conn,
            "UPDATE jobs SET branch = '' WHERE id = ?",
            &[&job.str("id")],
        );
        crate::util::event_at(
            &conn,
            &now,
            &actor,
            "job.abandoned",
            &job.str("id"),
            serde_json::json!({"why": why, "patch": patch, "requeues": earlier}),
        );
        return "failed".to_string();
    }
    let _ = crate::jobs::finish_job(
        s,
        job.str("id"),
        actor.clone(),
        "queued".to_string(),
        format!("requeued: {why}{kept}"),
        String::new(),
        -1,
    );
    crate::util::exec1(
        &conn,
        "UPDATE jobs SET attempts = 0, branch = '' WHERE id = ?",
        &[&job.str("id")],
    );
    crate::util::event_at(
        &conn,
        &now,
        &actor,
        "job.requeue",
        &job.str("id"),
        serde_json::json!({"why": why, "patch": patch}),
    );
    "queued".to_string()
}

pub(crate) fn job_id_of(job: crate::util::Row) -> String {
    job.str("id")
}

/// The `land.held` reason of a branch a brain without code cannot land.
pub(crate) const BRAIN_CODE_NONE_REASON: &str = "brain-code-none";

/// A brain without code (`brain.code none`, ADR-070 rule 6) holds no
/// checkout of the project, so it cannot merge a branch in a worktree of
/// one: the landing waits instead of cloning, and nothing is made under
/// `HIVE_HOME/work`. The first look records `land.held` (reason
/// `brain-code-none`); later looks only renew the hold, which the daemon's
/// passes skip until `HELD_RECHECK_MINUTES` (`held_branch_waits`). None on
/// a brain that keeps the code.
pub(crate) fn hold_without_code(
    s: &hive_store::Store,
    slug: &str,
    branch: &str,
    job: &crate::util::Row,
    actor: &str,
    now: &str,
) -> Option<(String, String)> {
    if !crate::jobs::brain_code_none(s) {
        return None;
    }
    if let Ok(conn) = s.conn() {
        let earlier = crate::util::must_one(
            &conn,
            "SELECT COUNT(*) AS n FROM events WHERE action = 'land.held' AND subject = ? AND json_extract(detail, '$.reason') = ?",
            &[&branch, &BRAIN_CODE_NONE_REASON],
        )
        .int("n");
        if earlier == 0 {
            crate::util::event_at(
                &conn,
                now,
                actor,
                "land.held",
                branch,
                serde_json::json!({
                    "slug": slug,
                    "job": job_id_of(job.clone()),
                    "reason": BRAIN_CODE_NONE_REASON,
                }),
            );
        }
    }
    set_held_branch(s, slug, branch, now);
    Some((
        "held".to_string(),
        format!(
            "{branch} waits: brain.code is none, so this brain holds no checkout of {slug} to merge it in; land it through the forge (its pull request) or from a machine that keeps the code, or set brain.code clone"
        ),
    ))
}

pub(crate) fn hold_recipe_branch(
    s: &hive_store::Store,
    project: crate::util::Row,
    root: String,
    base: String,
    branch: String,
    actor: String,
    job: crate::util::Row,
    now: String,
) -> (String, String) {
    let slug = project.str("slug");
    let (recipe, problems, _) = crate::recipe::read_recipe(s, &slug, &root, &branch);
    let diff = crate::util::git_timeout(
        &root,
        Duration::from_secs(60),
        &[
            "diff",
            &format!("{base}..{branch}"),
            "--",
            crate::recipe::RECIPE_PATH,
        ],
    )
    .stdout;
    let command = format!("hive land --project {slug} --branch {branch}");
    if let Ok(conn) = s.conn() {
        let like = format!("%{branch}%");
        let existing = crate::util::must_one(
            &conn,
            "SELECT id FROM posts WHERE project = ? AND kind = 'question' AND area = 'runner' AND thread = 'environment' AND summary LIKE ?",
            &[&slug, &like],
        );
        if existing.0.is_empty() {
            let mut state = recipe
                .as_ref()
                .map(crate::recipe::recipe_summary)
                .unwrap_or_default();
            if !problems.is_empty() {
                state = format!(
                    "invalid: {}",
                    problems
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("; ")
                );
            }
            let summary = crate::util::trunc(
                &format!("Recipe branch {branch} waits for a human landing ({state})"),
                230,
            );
            let for_job = if job.0.is_empty() {
                String::new()
            } else {
                format!(" for job {}", job.str("id"))
            };
            let invalid = if problems.is_empty() {
                String::new()
            } else {
                format!(
                    "\n\nThe branch's recipe does not parse:\n{}",
                    problems
                        .iter()
                        .map(|p| format!("- {p}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                )
            };
            let mut diff_text = crate::util::trunc(diff.trim(), 3000);
            if diff_text.is_empty() {
                diff_text = "(no diff text)".to_string();
            }
            let body = format!(
                "`{}` changed alone on `{}`{} (ADR-026). The runner never lands a recipe change by itself: read the diff, then land it with\n\n    {}\n\nor delete the branch (`git branch -D {}`) to drop it.{}\n\n```diff\n{}\n```\n\nYes: Land it - recorded as your go-ahead; the command above lands it\nNo: Drop it - the recipe stays as it is; delete the branch to clear it\nRecommended: No - a recipe change lands only after a person reads it; pick Yes once you have\n",
                crate::recipe::RECIPE_PATH,
                branch,
                for_job,
                command,
                branch,
                invalid,
                diff_text
            );
            let post_id = crate::board::create_post(
                s,
                now.clone(),
                crate::board::PostOpts {
                    kind: "question".into(),
                    project: slug.clone(),
                    area: "runner".into(),
                    thread: "environment".into(),
                    summary,
                    body,
                    agent: crate::board::actor_agent(s, actor.clone()),
                    date: now.clone(),
                    for_owner: true,
                    ..Default::default()
                },
            )
            .map(|p| p.str("id"))
            .unwrap_or_default();
            crate::util::event_at(
                &conn,
                &now,
                &actor,
                "env.held",
                &branch,
                serde_json::json!({"project": slug, "job": job_id_of(job.clone()), "post": post_id, "valid": problems.is_empty()}),
            );
        }
    }
    set_held_branch(s, &slug, &branch, &now);
    (
        "held".to_string(),
        format!(
            "{branch} changes {} alone; it waits for a human: {command}",
            crate::recipe::RECIPE_PATH
        ),
    )
}

/// The branch a refused landing keeps the agent's commits on, beside the
/// patch: `<branch>-refused` (TASK-182). The sweep removes it after
/// `daemon.sweep_branch_days`, saving a patch first, as it does a failed
/// run's [`failed_work_branch`]; until then the owner or a retry can look at
/// the commits, or take them, without applying the patch.
pub(crate) fn refused_work_branch(branch: &str) -> String {
    format!("{branch}{REFUSED_SUFFIX}")
}
/// The suffix of [`refused_work_branch`].
pub(crate) const REFUSED_SUFFIX: &str = "-refused";

pub(crate) fn refuse_branch(
    s: &hive_store::Store,
    now: String,
    root: String,
    base: String,
    branch: String,
    actor: String,
    job: crate::util::Row,
    home: String,
    slug: String,
    why: String,
) -> (String, String) {
    let patch = save_branch_patch(root.clone(), base, branch.clone(), home, slug.clone());
    // The commits stay on a branch of their own, not only in the patch:
    // the branch itself goes, so no later landing takes it as it is.
    let refused_branch = refused_work_branch(&branch);
    let kept_on = if crate::util::git_timeout(
        &root,
        Duration::from_secs(30),
        &["branch", "-f", &refused_branch, &branch],
    )
    .ok()
    {
        format!("commits kept on branch {refused_branch}; ")
    } else {
        String::new()
    };
    if !job.0.is_empty() {
        let _ = crate::jobs::finish_job(
            s,
            job.str("id"),
            actor.clone(),
            "failed".into(),
            format!("not landed: {why}; {kept_on}patch at {patch}"),
            String::new(),
            -1,
        );
        if let Ok(conn) = s.conn() {
            crate::util::exec1(
                &conn,
                "UPDATE jobs SET branch = '' WHERE id = ?",
                &[&job.str("id")],
            );
        }
    }
    crate::util::git_timeout(&root, Duration::from_secs(30), &["branch", "-D", &branch]);
    if let Ok(conn) = s.conn() {
        crate::util::event_at(
            &conn,
            &now,
            &actor,
            "land.refused",
            &branch,
            serde_json::json!({"project": slug, "patch": patch, "why": why, "job": job_id_of(job.clone()), "kept": if kept_on.is_empty() { String::new() } else { refused_branch.clone() }}),
        );
    }
    let what = if job.0.is_empty() {
        "branch removed".to_string()
    } else {
        format!("job {} failed", job.str("id"))
    };
    (
        "refused".into(),
        format!("{branch} not landed: {why}; {what}; {kept_on}patch at {patch}"),
    )
}

pub(crate) fn sh_with_timeout(
    dir: String,
    cmd: String,
    budget: std::time::Duration,
) -> (Option<Box<i32>>, String, String) {
    let ctx = hive_bus::CancellationToken::new();
    crate::landing_context::sh_with_context(&ctx, dir, cmd, budget)
}

pub(crate) fn git_tree(root: &str, rev: &str) -> String {
    crate::util::git_timeout(
        root,
        Duration::from_secs(10),
        &["rev-parse", &format!("{rev}^{{tree}}")],
    )
    .stdout
    .trim()
    .to_string()
}

/// The project's check `vc` as a landing runs it in `worktree`: when the
/// check builds into a Cargo target dir outside the worktree - the one the
/// command names (`env CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-/shared/land} ...`)
/// or the one the landing's own environment exports - the merged tree's
/// tracked sources are touched first, the same freshening a job's check gets
/// (`exec::freshen_sources_for_check`). The touch is part of the command, so
/// the verify lock's wrapper runs it after the lock is taken, right before
/// the build: a tree that built into the shared dir while this landing set up
/// or waited for the lock still left artifacts newer than the worktree's
/// checkout, and Cargo, whose freshness is mtime-based and blind to the
/// source's path, served them as fresh for the merged tree - a newer main's
/// crates failed tests the branch never touched. A failed touch never blocks
/// the check: one stderr line says so and the check runs as it is. Pure apart
/// from the `${VAR:-default}` expansion the verify command's dir resolves with.
pub(crate) fn landing_check_cmd(vc: &str, worktree: &str, env_target_dir: Option<&str>) -> String {
    if !crate::exec::check_shares_cargo_target_dir(env_target_dir, vc, worktree) {
        return vc.to_string();
    }
    format!(
        "{} 2>/dev/null || echo \"hive: could not touch the merged tree's tracked sources; the check runs as it is\" >&2\n{vc}",
        landing_freshen_cmd(worktree)
    )
}

/// The touch `landing_check_cmd` puts before the check: the tracked sources
/// `exec::freshen_sources_cmd` touches in a job's clone, in a subshell so its
/// `cd` never moves the check, and with `touch -c` so a tracked file the
/// landing removed for its check (`run_base_check_files`) is not recreated
/// empty.
fn landing_freshen_cmd(worktree: &str) -> String {
    format!(
        "(cd {} && git ls-files -z -- '*.rs' 'Cargo.toml' '**/Cargo.toml' 'build.rs' '**/build.rs' | xargs -0 -r touch -c)",
        crate::util::shell_quote(worktree)
    )
}

fn verify_memo_now(now: &str) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(now)
        .map(|t| t.with_timezone(&chrono::Utc))
        .unwrap_or_else(|_| chrono::Utc::now())
}

pub(crate) fn find_verify_memo(
    s: &hive_store::Store,
    slug: &str,
    tree: &str,
    verify_cmd: &str,
    now: &str,
) -> Option<crate::verify_memo::VerifyMemo> {
    if tree.is_empty() || s.setting("landing.verify_memo", "on") == "off" {
        return None;
    }
    let hours = s
        .setting("landing.verify_memo_hours", "24")
        .parse::<i64>()
        .unwrap_or(24)
        .max(0);
    crate::verify_memo::lookup(&s.home, slug, tree, verify_cmd, hours, verify_memo_now(now))
}

fn record_verify_memo_event(
    s: &hive_store::Store,
    now: &str,
    actor: &str,
    branch: &str,
    slug: &str,
    tree: &str,
    memo: &crate::verify_memo::VerifyMemo,
    scope: &str,
    def: &str,
) {
    if let Ok(conn) = s.conn() {
        crate::util::event_at(
            &conn,
            now,
            actor,
            "land.verify-memo",
            branch,
            serde_json::json!({
                "project": slug,
                "tree": tree,
                "at": memo.at,
                "by": memo.by,
                "agent": memo.agent,
                "clone": memo.clone,
                "branch": branch,
                "default_branch": def,
                "scope": scope,
            }),
        );
    }
}

/// The lockfiles a dependency bump changes: the branch's changed `files` that
/// are lockfiles, when a manifest changed with them. Empty for every other
/// branch, including one that regenerates a lockfile alone.
pub(crate) fn branch_lockfiles(files: &[String]) -> Vec<String> {
    if !files.iter().any(|f| manifest_path(f)) {
        return Vec::new();
    }
    let known = setup_lockfiles();
    files
        .iter()
        .filter(|f| known.contains(f))
        .cloned()
        .collect()
}

/// What the owner's release-age rule (`dependencies.min_release_age_days`,
/// `release_age::verdict`) says about a dependency bump: one verdict over
/// every lockfile the branch changes, and the versions those lockfiles pin
/// that the default branch's did not, for the `land.release-age` record.
#[derive(Debug, Clone)]
pub(crate) struct ReleaseAgeCheck {
    pub(crate) verdict: crate::release_age::AgeVerdict,
    pub(crate) min_days: i32,
    /// The verdict's reason in the owner's words; a lockfile nobody can read
    /// gets its own sentence, since no version is to blame.
    pub(crate) note: String,
    pub(crate) pins: Vec<(crate::release_age::Ecosystem, crate::release_age::NewPin)>,
}

impl ReleaseAgeCheck {
    fn unknown(path: &str, why: String, min_days: i32) -> Self {
        Self {
            verdict: crate::release_age::AgeVerdict::Unknown {
                name: path.to_string(),
                version: String::new(),
                why: why.clone(),
            },
            min_days,
            note: format!("the versions {path} pins cannot be checked: {why}"),
            pins: Vec::new(),
        }
    }

    pub(crate) fn ready(&self) -> bool {
        matches!(self.verdict, crate::release_age::AgeVerdict::Ready)
    }

    /// The verdict as the event detail spells it.
    pub(crate) fn kind(&self) -> &'static str {
        use crate::release_age::AgeVerdict;
        match self.verdict {
            AgeVerdict::Ready => "ready",
            AgeVerdict::Wait { .. } => "wait",
            AgeVerdict::MajorJump { .. } => "major",
            AgeVerdict::Unknown { .. } => "unknown",
        }
    }

    /// The new pins with the publish dates the check learned, read from the
    /// store's cache only: the record never waits for a registry.
    fn pins_json(&self, s: &hive_store::Store) -> Vec<Value> {
        self.pins
            .iter()
            .map(|(eco, p)| {
                let mut v = serde_json::json!({
                    "name": p.name,
                    "version": p.version,
                    "previous": p.previous,
                    "registry": eco.label(),
                });
                if let Some(at) =
                    crate::release_age::cached_published_at(s, *eco, &p.name, &p.version)
                {
                    v["published_at"] = Value::String(at);
                }
                v
            })
            .collect()
    }
}

/// The text of `path` at `rev` in `root`; `None` when `rev` has no such file.
fn file_at(root: &str, rev: &str, path: &str) -> Option<String> {
    let spec = format!("{rev}:{path}");
    let shown = crate::util::git_timeout(root, Duration::from_secs(60), &["show", &spec]);
    shown.ok().then_some(shown.stdout)
}

/// Checks the versions `branch` pins that `def` does not against the
/// release-age rule, lockfile by lockfile: a lockfile no registry reads, a
/// lockfile that does not parse or a version the registry cannot date is
/// `Unknown`; a jump past a compatible range outranks a version still too
/// young; `Wait` names the version eligible last. With the rule off (0 days)
/// no registry is asked and only a jump is reported.
pub(crate) fn release_age_check(
    s: &hive_store::Store,
    reg: &dyn crate::release_age::Registry,
    root: &str,
    def: &str,
    branch: &str,
    lockfiles: &[String],
    now: &str,
) -> ReleaseAgeCheck {
    use crate::release_age::{AgeVerdict, Ecosystem, compat_key, lockfile_pins, new_pins};
    let min_days = crate::release_age::min_release_age_days(s);
    let mut pins = Vec::new();
    let mut verdicts = Vec::new();
    for path in lockfiles {
        let Some(eco) = Ecosystem::from_lockfile(path) else {
            return ReleaseAgeCheck::unknown(path, format!("no registry reads {path}"), min_days);
        };
        let Some(after_text) = file_at(root, branch, path) else {
            return ReleaseAgeCheck::unknown(path, format!("{branch} removes {path}"), min_days);
        };
        let Some(after) = lockfile_pins(path, &after_text) else {
            return ReleaseAgeCheck::unknown(
                path,
                format!("{path} on {branch} is not a lockfile this landing reads"),
                min_days,
            );
        };
        let before = match file_at(root, def, path) {
            None => Vec::new(),
            Some(text) if text.trim().is_empty() => Vec::new(),
            Some(text) => match lockfile_pins(path, &text) {
                Some(p) => p,
                None => {
                    return ReleaseAgeCheck::unknown(
                        path,
                        format!("{path} on {def} does not parse"),
                        min_days,
                    );
                }
            },
        };
        let fresh = new_pins(&before, &after);
        let v = if min_days == 0 {
            fresh
                .iter()
                .find(|p| {
                    p.previous
                        .as_deref()
                        .is_some_and(|prev| compat_key(prev) != compat_key(&p.version))
                })
                .map(|p| AgeVerdict::MajorJump {
                    name: p.name.clone(),
                    from: p.previous.clone().unwrap_or_default(),
                    to: p.version.clone(),
                })
                .unwrap_or(AgeVerdict::Ready)
        } else {
            crate::release_age::verdict(s, reg, eco, &fresh, now, min_days)
        };
        pins.extend(fresh.into_iter().map(|p| (eco, p)));
        verdicts.push(v);
    }
    // A human's call first, then the latest date, then ready.
    let verdict = verdicts
        .iter()
        .find(|v| matches!(v, AgeVerdict::MajorJump { .. }))
        .or_else(|| {
            verdicts
                .iter()
                .find(|v| matches!(v, AgeVerdict::Unknown { .. }))
        })
        .or_else(|| {
            verdicts
                .iter()
                .filter(|v| matches!(v, AgeVerdict::Wait { .. }))
                .max_by(|a, b| wait_until(a).cmp(&wait_until(b)))
        })
        .cloned()
        .unwrap_or(AgeVerdict::Ready);
    let note = verdict.note(min_days);
    ReleaseAgeCheck {
        verdict,
        min_days,
        note,
        pins,
    }
}

fn wait_until(v: &crate::release_age::AgeVerdict) -> String {
    match v {
        crate::release_age::AgeVerdict::Wait { eligible_at, .. } => eligible_at.clone(),
        _ => String::new(),
    }
}

/// Whether a jump past a compatible range is one the owner allowed in
/// advance: the branch is the security watcher's (its job's source starts
/// with `security:`) and `dependencies.major_updates` is `auto`, the same
/// setting that let the watcher queue the upgrade instead of asking.
pub(crate) fn major_jump_authorized(
    s: &hive_store::Store,
    job: &crate::util::Row,
    check: &ReleaseAgeCheck,
) -> bool {
    matches!(
        check.verdict,
        crate::release_age::AgeVerdict::MajorJump { .. }
    ) && job
        .str("source")
        .starts_with(crate::security::SOURCE_PREFIX)
        && s.setting(crate::release_age::MAJOR_UPDATES, "ask") == "auto"
}

/// `land.release-age`: what the rule said about a dependency bump that goes
/// on to land - the daemon's, found old enough or a major upgrade the owner's
/// setting allowed (`authorized`), or a human's, whatever the verdict - with
/// the versions adopted, so the owner can see what moved.
#[allow(clippy::too_many_arguments)]
fn record_release_age(
    s: &hive_store::Store,
    slug: &str,
    branch: &str,
    job: &crate::util::Row,
    actor: &str,
    now: &str,
    lockfiles: &[String],
    check: &ReleaseAgeCheck,
    authorized: bool,
) {
    if let Ok(conn) = s.conn() {
        let mut detail = serde_json::json!({
            "slug": slug,
            "job": job_id_of(job.clone()),
            "lockfiles": lockfiles,
            "verdict": check.kind(),
            "min_days": check.min_days,
            "note": check.note,
            "pins": check.pins_json(s),
        });
        if authorized {
            detail["authorized"] = Value::String(crate::release_age::MAJOR_UPDATES.to_string());
        }
        crate::util::event_at(&conn, now, actor, "land.release-age", branch, detail);
    }
}

/// A dependency bump whose newest version is still too young is the
/// calendar's wait, not a human's: the branch is held (`land.held`, reason
/// `release-age`) until the day the version is `min_release_age_days` old,
/// when the daemon's pass takes it up again and the rule says ready. The
/// human's `hive land --branch` lands it before that.
fn wait_for_release_age(
    s: &hive_store::Store,
    slug: &str,
    branch: &str,
    job: &crate::util::Row,
    actor: &str,
    now: &str,
    lockfiles: &[String],
    check: &ReleaseAgeCheck,
) -> (String, String) {
    let command = format!("hive land --project {slug} --branch {branch}");
    let until = wait_until(&check.verdict);
    if let Ok(conn) = s.conn() {
        crate::util::event_at(
            &conn,
            now,
            actor,
            "land.held",
            branch,
            serde_json::json!({
                "slug": slug,
                "job": job_id_of(job.clone()),
                "reason": "release-age",
                "lockfiles": lockfiles,
                "note": check.note,
                "until": until,
                "pins": check.pins_json(s),
            }),
        );
    }
    set_held_branch_until(s, slug, branch, now, &until);
    (
        "held".to_string(),
        format!(
            "{branch} waits for a dependency to age: {}; the daemon lands it then, {command} lands it now",
            check.note
        ),
    )
}

/// Whether the newest run of `job_id` ran on a remote hand: such a hand has
/// no artifacts folder the hub serves, so its job cannot leave a report.
/// The pull-request path (ui_evidence::pr_report_reason) excuses it the same way.
pub(crate) fn ran_on_hands(s: &hive_store::Store, job_id: &str) -> bool {
    let Ok(conn) = s.conn() else {
        return false;
    };
    let run = crate::util::must_one(
        &conn,
        "SELECT executor FROM runs WHERE job_id = ? ORDER BY started_at DESC LIMIT 1",
        &[&job_id],
    );
    !run.0.is_empty() && run.str("executor") != crate::executor::LOCAL_EXECUTOR
}

/// A job branch whose change has a face and whose worker left no
/// before/after report, under `landing.ui_report = require`: held like a
/// lockfile branch (`land.held`, reason `ui-report`), looked at again every
/// HELD_RECHECK_MINUTES and landed once the report shows a change. The
/// first hold records the event and asks the owner once - land it as it is
/// by hand, or let the project's UI changes land without a report; a
/// recheck that finds it still missing only renews the hold.
pub(crate) fn hold_unreported_branch(
    s: &hive_store::Store,
    slug: &str,
    branch: &str,
    job: &crate::util::Row,
    actor: &str,
    now: &str,
    ui: &crate::ui_evidence::UiEvidence,
) -> (String, String) {
    let command = format!("hive land --project {slug} --branch {branch}");
    let files = format!(
        "{} {}",
        ui.ui_paths.len(),
        crate::util::plural(ui.ui_paths.len() as i32, "UI file")
    );
    let trouble = ui.report_trouble();
    if let Ok(conn) = s.conn() {
        let earlier = crate::util::must_one(
            &conn,
            "SELECT COUNT(*) AS n FROM events WHERE action = 'land.held' AND subject = ? AND json_extract(detail, '$.reason') = 'ui-report'",
            &[&branch],
        )
        .int("n");
        if earlier == 0 {
            crate::util::event_at(
                &conn,
                now,
                actor,
                "land.held",
                branch,
                serde_json::json!({
                    "slug": slug,
                    "job": job_id_of(job.clone()),
                    "reason": "ui-report",
                    "ui_paths": ui.ui_paths,
                    "note": trouble,
                    "dir": ui.dir.display().to_string(),
                }),
            );
            let shown = ui
                .ui_paths
                .iter()
                .take(6)
                .map(|p| format!("`{p}`"))
                .collect::<Vec<_>>()
                .join(", ");
            let body = format!(
                "`{branch}` changes {files} ({shown}) and job `{}` left no before/after report in its artifacts folder: {trouble}. Under `landing.ui_report = require` the branch waits and lands by itself once `report.json` there shows a change (`hive report` builds the page).\n\nTo land it as it is, look at the change and run\n\n    {command}\n\nor let this project's UI changes land without a report:\n\n    hive settings set {} warn\n\nYes: Land it without a report - you run the command above\nNo: Wait for the report - the branch lands by itself once report.json shows the change\nRecommended: No - the report is how you see a change with a face before it lands\n",
                job.str("id"),
                hive_store::ui_report_setting(slug)
            );
            if let Err(e) = crate::board::create_post(
                s,
                now.to_string(),
                crate::board::PostOpts {
                    kind: "question".into(),
                    project: slug.to_string(),
                    area: "jobs".into(),
                    thread: job.str("id"),
                    summary: crate::util::trunc(
                        &format!("{branch} waits for its before/after report ({files} changed)"),
                        230,
                    ),
                    body,
                    agent: crate::board::actor_agent(s, actor.to_string()),
                    date: now.to_string(),
                    for_owner: true,
                    ..Default::default()
                },
            ) {
                eprintln!(
                    "landing: {branch} is held for its report but the owner could not be asked: {e:#}"
                );
            }
        }
    }
    set_held_branch(s, slug, branch, now);
    (
        "held".to_string(),
        format!(
            "{branch} changes {files} and its worker left no before/after report ({trouble}); it lands once the report shows a change, or by hand: {command}"
        ),
    )
}

/// A branch that bumps a dependency changes a manifest with its lockfile. The
/// owner's release-age rule decides it (`release_age_check`): every new
/// version old enough and within its compatible range lands like any other
/// branch, with the branch's lockfile kept for the check; a version still too
/// young waits for its date (`wait_for_release_age`). What is left is a
/// human's call - a jump past a compatible range, a lockfile no registry
/// reads, a version no registry can date - and is held here (`land.held`,
/// reason `lockfile`, `why` from the verdict) instead of being deferred every
/// daemon loop; the human's `hive land --branch` keeps the branch's lockfile
/// for the check.
pub(crate) fn hold_lockfile_branch(
    s: &hive_store::Store,
    slug: &str,
    branch: &str,
    job: &crate::util::Row,
    actor: &str,
    now: &str,
    lockfiles: &[String],
    check: &ReleaseAgeCheck,
) -> (String, String) {
    let command = format!("hive land --project {slug} --branch {branch}");
    if let Ok(conn) = s.conn() {
        crate::util::event_at(
            &conn,
            now,
            actor,
            "land.held",
            branch,
            serde_json::json!({
                "slug": slug,
                "job": job_id_of(job.clone()),
                "reason": "lockfile",
                "why": check.kind(),
                "note": check.note,
                "lockfiles": lockfiles,
                "pins": check.pins_json(s),
            }),
        );
    }
    set_held_branch(s, slug, branch, now);
    // The security watcher's major upgrade: the owner can let the next one
    // land on its own instead of answering each.
    let hint = if matches!(
        check.verdict,
        crate::release_age::AgeVerdict::MajorJump { .. }
    ) && job
        .str("source")
        .starts_with(crate::security::SOURCE_PREFIX)
    {
        format!(
            " (`hive settings set {} auto` lets the security watcher's major upgrades land on their own)",
            crate::release_age::MAJOR_UPDATES
        )
    } else {
        String::new()
    };
    (
        "held".to_string(),
        format!(
            "{branch} changes the lockfile ({}) and {}; Tier 2 per the recipe; it waits for a human: {command}{hint}",
            lockfiles.join(", "),
            check.note,
        ),
    )
}

pub(crate) fn land_branch(
    s: &hive_store::Store,
    project: crate::util::Row,
    branch: String,
    actor: String,
    now: String,
    o: LandOpts,
) -> anyhow::Result<(String, String)> {
    land_branch_with_registry(
        s,
        project,
        branch,
        actor,
        now,
        o,
        &crate::release_age::HttpRegistry::default(),
    )
}

/// `land_branch` with the registry that dates a dependency bump's new
/// versions (`release_age_check`) chosen by the caller: the public registries
/// for the daemon and `hive land`, a map for tests.
pub(crate) fn land_branch_with_registry(
    s: &hive_store::Store,
    project: crate::util::Row,
    branch: String,
    actor: String,
    now: String,
    o: LandOpts,
    reg: &dyn crate::release_age::Registry,
) -> anyhow::Result<(String, String)> {
    let root = project.str("path");
    let def = {
        let d = project.str("default_branch");
        if d.is_empty() { "main".to_string() } else { d }
    };
    let home = s.home.clone();
    let mut o = o;
    let sync_landing = o.sync;
    let job = o.job.clone();
    let cancel = o.ctx.clone().unwrap_or_default();
    if let why = crate::landing_context::landing_stop(&cancel, s, root.clone())
        && !why.is_empty()
    {
        return Ok(("stopped".into(), why));
    }
    if !LANDED_BRANCH_PREFIXES.iter().any(|p| branch.starts_with(p)) {
        return Err(crate::util::fail(
            2,
            format!("hive lands only hive/* and evolve/* branches, not {branch}"),
        )
        .into());
    }
    // A brain without code reads nothing of the checkout and adds no worktree.
    if let Some(held) = hold_without_code(s, &project.str("slug"), &branch, &job, &actor, &now) {
        return Ok(held);
    }
    let (exists, unreadable) = branch_exists(root.clone(), branch.clone());
    if !unreadable.is_empty() {
        return Ok(("unreadable".into(), format!("{branch} kept: {unreadable}")));
    }
    if !exists {
        return Ok((
            "missing".into(),
            format!("branch {branch} does not exist in {root}"),
        ));
    }
    if !job.0.is_empty() && job.str("kind") == "experiment" && o.archive_id.is_empty() {
        o.run_id = crate::experiment::last_run_id(s, job.str("id"));
        let archived = crate::landing_evidence::experiment_archive(
            s,
            project.str("slug"),
            branch.clone(),
            o.run_id.clone(),
        )?;
        if !archived.0.is_empty() && archived.int("kept") == 1 {
            o.archive_id = archived.str("id");
        }
    }
    if crate::util::git_timeout(
        &root,
        Duration::from_secs(30),
        &["merge-base", "--is-ancestor", &branch, &def],
    )
    .ok()
    {
        crate::landing_evidence::record_landing(
            s,
            project.clone(),
            branch.clone(),
            actor.clone(),
            "land.merged".into(),
            String::new(),
            o,
            BTreeMap::new(),
        )?;
        crate::util::git_timeout(&root, Duration::from_secs(30), &["branch", "-D", &branch]);
        return Ok((
            "merged".into(),
            format!("{branch} was already contained in {def}; branch removed"),
        ));
    }
    let mut base = crate::util::git_timeout(
        &root,
        Duration::from_secs(30),
        &["merge-base", &def, &branch],
    )
    .stdout
    .trim()
    .to_string();
    // A branch that forked before {def} was squashed to a new root commit shares no
    // commit with it: `merge-base` is empty, every file reads as changed and a merge
    // conflicts on all of them. The commit the job's run was cloned from (`runs.base`)
    // is where the branch really forked; while it still exists and is on the branch it
    // stands in as the base, and the branch's own commits are copied onto {def} below.
    // A caller that names no run (the daemon's landing pass) still has the job: its
    // last run is the one that made the branch. `o.run_id` stays as given, so the
    // work snapshot keeps reading the finished run itself.
    let mut replay_from = String::new();
    if base.is_empty() {
        let run_id = if !o.run_id.is_empty() {
            o.run_id.clone()
        } else if !job.0.is_empty() {
            crate::experiment::last_run_id(s, job.str("id"))
        } else {
            String::new()
        };
        if !run_id.is_empty() {
            replay_from = crate::experiment::run_base_fork(
                &root,
                &branch,
                &crate::experiment::run_base(s, &run_id),
            );
            base = replay_from.clone();
        }
    }
    let files = branch_files(root.clone(), base.clone(), branch.clone());
    let slug = project.str("slug");
    let refused = if o.sync {
        Vec::new()
    } else {
        refused_paths(files.clone(), branch.clone())
    };
    if !refused.is_empty() {
        let shown = refused.into_iter().take(4).collect::<Vec<_>>().join(", ");
        return Ok(refuse_branch(
            s,
            now,
            root,
            base,
            branch,
            actor,
            job,
            home,
            slug,
            format!("it changes {shown}, which no landing accepts"),
        ));
    }
    if !o.sync && (files.is_empty() || (files.len() == 1 && files[0] == RESULT_FILE)) {
        return Ok(refuse_branch(
            s,
            now,
            root,
            base,
            branch,
            actor,
            job,
            home,
            slug,
            format!("it changes nothing but {RESULT_FILE}"),
        ));
    }
    let mut human_landed = Vec::new();
    let mut others = Vec::new();
    for f in &files {
        if HUMAN_LANDED_PATHS.contains(&f.as_str()) {
            human_landed.push(f.clone());
        } else if f != RESULT_FILE {
            others.push(f.clone());
        }
    }
    if !human_landed.is_empty() && !o.sync {
        if !others.is_empty() {
            let shown = others.into_iter().take(3).collect::<Vec<_>>().join(", ");
            return Ok(refuse_branch(
                s,
                now,
                root,
                base,
                branch,
                actor,
                job,
                home,
                slug,
                format!(
                    "recipe changes travel alone: {} changed with {shown}",
                    human_landed.join(", ")
                ),
            ));
        }
        if !o.by_hand {
            return Ok(hold_recipe_branch(
                s, project, root, base, branch, actor, job, now,
            ));
        }
    }
    // A job's change that has a face lands with its before/after report
    // (`landing.ui_report = require`, ui_evidence.rs): without one the branch
    // waits, is looked at again every HELD_RECHECK_MINUTES and lands once the
    // report shows a change. A human landing it by hand has looked at it, a
    // sync landing is the owner's published truth, and a job that ran on a
    // remote hand has no folder the hub serves, so its summary is all it can
    // show.
    if !o.sync && !o.by_hand && !job.0.is_empty() {
        let ui = crate::ui_evidence::UiEvidence::collect(
            &home,
            &job.str("id"),
            &files,
            crate::ui_evidence::Mode::of(s, &slug),
        );
        if ui.wants_report() && !ran_on_hands(s, &job.str("id")) {
            return Ok(hold_unreported_branch(
                s, &slug, &branch, &job, &actor, &now, &ui,
            ));
        }
    }
    // A branch that bumps a dependency changes a manifest with its lockfile. The
    // owner's release-age rule (`dependencies.min_release_age_days`) decides it
    // before any worktree is spent: new versions old enough land like any other
    // branch, the branch's lockfile kept for the check (main's over the branch's
    // manifest could never set up); a version still too young waits for its
    // date; a jump past a compatible range or a lockfile nobody can read waits
    // for a human - unless the jump is a security update the owner allowed in
    // advance (`dependencies.major_updates = auto`), which lands like a version
    // old enough. A human landing the branch by hand has accepted its
    // dependencies: the rule is only recorded for it. A sync landing is the
    // owner's published truth and is not asked.
    let lockfiles = branch_lockfiles(&files);
    let mut dependencies_accepted = o.by_hand;
    if !o.sync && !lockfiles.is_empty() {
        let check = release_age_check(s, reg, &root, &def, &branch, &lockfiles, &now);
        let authorized_major = major_jump_authorized(s, &job, &check);
        if o.by_hand || check.ready() || authorized_major {
            record_release_age(
                s,
                &slug,
                &branch,
                &job,
                &actor,
                &now,
                &lockfiles,
                &check,
                authorized_major,
            );
            dependencies_accepted = true;
        } else if matches!(check.verdict, crate::release_age::AgeVerdict::Wait { .. }) {
            return Ok(wait_for_release_age(
                s, &slug, &branch, &job, &actor, &now, &lockfiles, &check,
            ));
        } else {
            return Ok(hold_lockfile_branch(
                s, &slug, &branch, &job, &actor, &now, &lockfiles, &check,
            ));
        }
    }
    // The branch's lockfiles and manifests stay for the check when the human
    // landing it by hand accepted them, the rule found them old enough, or the
    // owner's setting allowed the security watcher's major upgrade.
    let keep_lockfiles = !lockfiles.is_empty() && dependencies_accepted;
    let (on_default, clean) = checkout_state_pair(&root, &def);
    // A checkout parked on another branch is the human's; the landing then moves
    // `refs/heads/{def}` itself once the merge is verified and never touches the working
    // tree. Only a worktree that has {def} checked out still defers the landing.
    let by_ref = !on_default;
    if by_ref {
        let parked = default_branch_worktree(&root, &def);
        if !parked.is_empty() {
            return Ok((
                "deferred".into(),
                format!(
                    "{def} is checked out at {parked} while the checkout of {root} is not on {def}"
                ),
            ));
        }
    }
    // The owner's uncommitted work is auto-stashed only around the final fast-forward
    // of the checkout, not for the whole merge+verify (which runs in its own worktree
    // and never needs the checkout clean). A checkout with edits and auto-stash off
    // still defers here, before any work is spent.
    let mut stash_note: Option<String> = None;
    let mut stash_held: Option<f64> = None;
    let auto_stash_on = s.setting("landing.auto_stash", "on") != "off";
    if !by_ref && !clean && !auto_stash_on {
        return Ok((
            "deferred".into(),
            format!("the checkout of {root} has uncommitted changes"),
        ));
    }
    let lock = landing_lock(root.clone(), now.clone(), &branch);
    if lock.is_empty() {
        return Ok((
            "locked".into(),
            format!(
                "another landing holds {}",
                Path::new(&root)
                    .join(".git")
                    .join("hive-land.lock")
                    .display()
            ),
        ));
    }
    let worktree = Path::new(&home)
        .join("work")
        .join(format!("land-{}-{}", slug, std::process::id()))
        .display()
        .to_string();
    let title = if !job.0.is_empty() && !job.str("title").is_empty() {
        job.str("title")
    } else if !o.title.is_empty() {
        o.title.clone()
    } else {
        branch.clone()
    };
    let cleanup = LandingCleanup {
        root: root.clone(),
        worktree: worktree.clone(),
        lock: lock.clone(),
    };
    let (stuck, moved_lock) = crate::land_lock::free_index_lock(root.clone(), chrono::Utc::now());
    if !stuck.is_empty() {
        return Ok(("deferred".into(), stuck));
    }
    if let Some(m) = &moved_lock
        && let Ok(conn) = s.conn()
    {
        crate::util::event_at(
            &conn,
            &now,
            &actor,
            "land.stale-lock",
            &branch,
            serde_json::json!({"project": slug, "lock": m.detail()}),
        );
    }
    let before = crate::util::git_timeout(
        &root,
        Duration::from_secs(10),
        &["rev-parse", "--verify", &format!("refs/heads/{def}")],
    )
    .stdout
    .trim()
    .to_string();
    crate::util::git_timeout(
        &root,
        Duration::from_secs(60),
        &["worktree", "remove", "--force", &worktree],
    );
    // A leftover directory from a landing that died mid-add (bulk disk went
    // away, daemon was killed) is not registered in git's worktree list, so
    // `worktree remove --force` misses it and `worktree add` fails with
    // "already exists" forever. Prune stale registrations and remove any
    // unregistered directory before adding.
    crate::util::git_timeout(&root, Duration::from_secs(30), &["worktree", "prune"]);
    if Path::new(&worktree).is_dir() {
        let _ = std::fs::remove_dir_all(&worktree);
    }
    let added = crate::util::git_timeout(
        &root,
        Duration::from_secs(120),
        &["worktree", "add", "--detach", &worktree, &def],
    );
    if !added.ok() {
        return Err(crate::util::fail(
            1,
            format!("git worktree add failed: {}", added.stderr.trim()),
        )
        .into());
    }
    // The branch's commits after its run base, copied onto {def} in the worktree: the
    // merge below then lands the copies, and the history {def} squashed away stays out.
    let mut merge_target = branch.clone();
    let mut replay_note = String::new();
    let mut replay_failed = String::new();
    if !replay_from.is_empty() {
        match replay_from_fork(&worktree, &replay_from, &branch) {
            Ok((tip, copied)) => {
                replay_note = format!(
                    "{copied} {} replayed from its run base {} ({def} shares no history with it)",
                    crate::util::plural(copied as i32, "commit"),
                    crate::recipe::short(&replay_from, 12)
                );
                merge_target = tip;
            }
            Err(why) => replay_failed = why,
        }
    }
    let mut merged = crate::util::git_timeout(
        &worktree,
        Duration::from_secs(120),
        &["merge", "--ff-only", &merge_target],
    );
    if !merged.ok() && replay_failed.is_empty() {
        let job_line = if job.0.is_empty() {
            String::new()
        } else {
            format!("Hive-Job: {}\n", job.str("id"))
        };
        let msg = format!(
            "Land {branch}: {}\n\nHive-Landed-By: {actor}\n{job_line}",
            crate::util::trunc(&title, 200)
        );
        merged = crate::util::git_timeout(
            &worktree,
            Duration::from_secs(300),
            &[
                "-c",
                "user.name=hive",
                "-c",
                "user.email=hive@hive.local",
                "-c",
                "commit.gpgsign=false",
                "merge",
                "--no-ff",
                "--no-edit",
                "-m",
                &msg,
                &merge_target,
            ],
        );
    }
    if !merged.ok() {
        crate::util::git_timeout(&worktree, Duration::from_secs(60), &["merge", "--abort"]);
        let patch = save_branch_patch(root.clone(), base, branch.clone(), home, slug.clone());
        let conflict = if replay_failed.is_empty() {
            format!("{branch} conflicts with {def}")
        } else {
            format!("{branch} conflicts with {def} ({replay_failed})")
        };
        if !job.0.is_empty() {
            requeue_job(
                s,
                now.clone(),
                job.clone(),
                actor.clone(),
                conflict.clone(),
                patch.clone(),
            );
        }
        crate::util::git_timeout(&root, Duration::from_secs(30), &["branch", "-D", &branch]);
        if let Ok(conn) = s.conn() {
            crate::util::event_at(
                &conn,
                &now,
                &actor,
                "land.conflict",
                &branch,
                serde_json::json!({"project": slug, "patch": patch, "job": job_id_of(job.clone()), "replay": replay_failed}),
            );
        }
        let what = if job.0.is_empty() {
            "branch removed".to_string()
        } else {
            format!("job {} requeued on the current {def}", job.str("id"))
        };
        return Ok((
            "conflict".into(),
            format!("{conflict}; {what}; patch at {patch}"),
        ));
    }
    if crate::util::git_timeout(
        &worktree,
        Duration::from_secs(10),
        &["ls-files", "--error-unmatch", RESULT_FILE],
    )
    .ok()
    {
        crate::util::git_timeout(
            &worktree,
            Duration::from_secs(30),
            &["rm", "-q", RESULT_FILE],
        );
        let msg = format!("Land {branch}: drop {RESULT_FILE}");
        crate::util::git_timeout(
            &worktree,
            Duration::from_secs(60),
            &[
                "-c",
                "user.name=hive",
                "-c",
                "user.email=hive@hive.local",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                &msg,
            ],
        );
    }
    let sha = crate::util::git_timeout(&worktree, Duration::from_secs(10), &["rev-parse", "HEAD"])
        .stdout
        .trim()
        .to_string();
    let mut verify_note = "no verify command".to_string();
    // The check's own run time in seconds, lock wait excluded: the dispatcher sizes a
    // project's work lanes from it (jobs::project_lanes).
    let mut verify_seconds: Option<u64> = None;
    let vc = project.str("verify_cmd");
    if o.verify && !vc.is_empty() {
        // `vc_run` names the check in the verify memo; `vc_check` is what runs, the
        // shared-target-dir freshening inside the lock included.
        let vc_run = crate::verify_lock::wrap(s, &slug, &vc);
        let vc_check = crate::verify_lock::wrap(
            s,
            &slug,
            &landing_check_cmd(
                &vc,
                &worktree,
                std::env::var("CARGO_TARGET_DIR").ok().as_deref(),
            ),
        );
        let merged_tree = git_tree(&worktree, "HEAD");
        if let Some(memo) = find_verify_memo(s, &slug, &merged_tree, &vc_run, &now) {
            verify_note = crate::verify_memo::note(&memo, &merged_tree);
            record_verify_memo_event(
                s,
                &now,
                &actor,
                &branch,
                &slug,
                &merged_tree,
                &memo,
                "landing",
                &def,
            );
        } else {
            let minutes = crate::util::setting_int(s, "minutes_per_job").max(1);
            // A sync merges the forge's own default branch: the owner's published
            // truth, which no guard here reads over (the release-age rule above
            // skipped it for the same reason). Its lockfiles, manifests, recipe and
            // the paths the check names stay as upstream has them, and the setup is
            // the merged tree's. Restoring them from the local head deleted the
            // solution an owner's rename had moved and put main's lockfile over
            // upstream's manifest, and no sync of those projects could set up again.
            let setup_rev = if o.sync { sha.clone() } else { before.clone() };
            let mut guarded = if o.sync {
                Vec::new()
            } else {
                check_definition_files(vc.clone(), files.clone(), root.clone())
            };
            // A lockfile branch's lockfiles and manifests stay for the check once the
            // human landing it by hand or the release-age rule accepted its
            // dependencies: main's lockfile over the branch's manifest can never set up.
            if keep_lockfiles {
                guarded.retain(|f| !lockfiles.contains(f) && !manifest_path(f));
            }
            if !guarded.is_empty() {
                run_base_check_files(worktree.clone(), before.clone(), guarded.clone());
            }
            // The throwaway worktree starts bare: no node_modules, no .venv. The same setup a
            // worker clone gets (the recipe's `setup:` lines, else the lockfile rules) runs here
            // first, from {def}'s recipe so a branch cannot change what installs for its own check.
            let setup_minutes = crate::recipe::SETUP_MINUTES;
            let (base_recipe, base_problems, _) =
                crate::recipe::read_recipe(s, &slug, &root, &setup_rev);
            let base_recipe = if base_problems.is_empty() {
                base_recipe.unwrap_or_default()
            } else {
                crate::recipe::Recipe::default()
            };
            let (setup_cmd, setup_files, _) =
                crate::recipe::project_setup(&root, &setup_rev, &base_recipe, &worktree);
            if !setup_cmd.is_empty() {
                let setup_budget =
                    Duration::from_secs((setup_minutes as u64) * 60).max(Duration::from_secs(60));
                let (rc, so, se) = crate::landing_context::sh_with_context(
                    &cancel,
                    worktree.clone(),
                    setup_cmd.clone(),
                    setup_budget,
                );
                if let why = crate::landing_context::landing_stop(&cancel, s, root.clone())
                    && !why.is_empty()
                {
                    return Ok(("stopped".into(), why));
                }
                let prep_tail = match rc.as_deref() {
                    None => format!("timed out after {setup_minutes} min"),
                    Some(_) => crate::run::squeeze(&format!("{so}{se}"), 300),
                };
                if rc.as_deref() != Some(&0) {
                    let from = setup_files.join(", ");
                    // The fault is the project's own (a recipe naming moved
                    // paths, a lockfile behind its manifest): one repair job
                    // fixes it where it is, the retry below only waits.
                    let planned = crate::setup_repair::plan_repair(
                        s,
                        &project,
                        &crate::setup_repair::SetupFailure {
                            base: if o.sync && !o.upstream.is_empty() {
                                o.upstream.clone()
                            } else {
                                before.clone()
                            },
                            files: from.clone(),
                            cmd: setup_cmd.clone(),
                            rc: rc.as_deref().copied(),
                            tail: crate::run::squeeze(&format!("{so}{se}"), 2500),
                            executor: crate::executor::LOCAL_EXECUTOR.to_string(),
                            seen: "landing",
                            sync: o.sync,
                        },
                        &actor,
                        &now,
                    );
                    if let Ok(conn) = s.conn() {
                        crate::util::event_at(
                            &conn,
                            &now,
                            &actor,
                            "land.deferred",
                            &branch,
                            serde_json::json!({
                                "project": slug,
                                "setup": from,
                                "rc": rc.as_deref().copied(),
                                "tail": prep_tail,
                                "repair": planned.job,
                            }),
                        );
                    }
                    // A setup failure is almost never transient (a manifest
                    // that outran its lockfile, a missing tool): wait before
                    // the daemon tries this branch again instead of burning a
                    // worktree on every loop.
                    let minutes: i64 = s
                        .setting("landing.setup_retry_minutes", "")
                        .parse()
                        .unwrap_or(SETUP_RETRY_MINUTES)
                        .max(1);
                    let hold_until = crate::util::plus_minutes(&now, minutes as f64);
                    set_landing_retry(s, &slug, &hold_until, "setup failed; retry later");
                    let repair_note = if planned.note.is_empty() {
                        String::new()
                    } else {
                        format!("; {}", planned.note)
                    };
                    return Ok((
                        "deferred".into(),
                        format!(
                            "setup from {from} failed on this machine ({prep_tail}); nothing landed, retry after {hold_until}{repair_note}"
                        ),
                    ));
                }
                // The recipe's setup just passed here: a `setup:` unfit mark
                // a repeated failure left on this machine is stale.
                crate::setup_repair::setup_passed(
                    s,
                    &slug,
                    crate::executor::LOCAL_EXECUTOR,
                    &actor,
                    &now,
                );
            }
            let budget = Duration::from_secs((minutes as u64) * 60).max(Duration::from_secs(60));
            let verify_started = std::time::Instant::now();
            let (rc, so, se) = crate::landing_context::sh_with_context(
                &cancel,
                worktree.clone(),
                vc_check.clone(),
                budget,
            );
            let verify_took = verify_started.elapsed();
            if let why = crate::landing_context::landing_stop(&cancel, s, root.clone())
                && !why.is_empty()
            {
                return Ok(("stopped".into(), why));
            }
            let mut ok = false;
            let mut upstream_red = false;
            let mut tail_text = String::new();
            let answered = rc.is_some();
            let merged_did_not_run = rc
                .as_deref()
                .is_some_and(|code| crate::verify_lock::did_not_run(*code));
            if let Some(rc) = rc {
                ok = *rc == 0;
                verify_note = crate::verify_lock::exit_note(*rc);
                verify_seconds =
                    Some(crate::verify_lock::ran_seconds(&se).unwrap_or(verify_took.as_secs()));
                tail_text = verify_tail(&so, &se);
            } else {
                verify_note = format!("verify timed out after {minutes} min");
            }
            if !guarded.is_empty() {
                let extra = if guarded.len() > 3 {
                    format!(" +{}", guarded.len() - 3)
                } else {
                    String::new()
                };
                verify_note.push_str(&format!(
                    ", check run with {}'s {}",
                    def,
                    guarded
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                        + &extra
                ));
            }
            if !ok && answered && !before.is_empty() {
                // The merged result failed. Before charging the branch - a requeue throws the
                // work away and spends a worker run - ask whether {def} itself passes the same
                // command in the same worktree. A red base (a tool gone from the machine, a
                // broken dependency, a flaky suite) is not the branch's fault: keep the branch,
                // hold the project's landings and try again later. A check that did not run
                // at all (the disk under daemon.min_free_mb, the verify lock given up) says
                // nothing about either tree and would stop the same way on {def}: skip
                // straight to the wait.
                let base_budget = (verify_took * 2).clamp(Duration::from_secs(60), budget);
                let (base_red, base_tail) = if merged_did_not_run {
                    (None, tail_text.clone())
                } else {
                    base_verify_red(
                        s,
                        &cancel,
                        &worktree,
                        &before,
                        &vc_run,
                        &vc_check,
                        base_budget,
                        &slug,
                        &branch,
                        &actor,
                        &now,
                        &def,
                    )
                };
                if let why = crate::landing_context::landing_stop(&cancel, s, root.clone())
                    && !why.is_empty()
                {
                    return Ok(("stopped".into(), why));
                }
                if base_red != Some(false) {
                    let hint = verify_hint(if base_red.is_some() {
                        &base_tail
                    } else {
                        &tail_text
                    });
                    let retry_minutes = s
                        .setting("landing.base_red_retry_minutes", "10")
                        .parse::<i32>()
                        .unwrap_or(10)
                        .max(1);
                    let retry_at = crate::util::plus_minutes(&now, retry_minutes as f64);
                    let base_note = if base_red.is_some() {
                        format!("{def} itself fails `{vc}` ({hint})")
                    } else if merged_did_not_run {
                        format!("`{vc}` did not run ({hint})")
                    } else {
                        format!("`{vc}` on {def} itself did not run to a verdict ({hint})")
                    };
                    let note = format!(
                        "{base_note}; {verify_note} on the merged result is not the branch's fault, so it is kept and the landing waits until {retry_at} (retry in {retry_minutes}m; `hive land --project {slug}` retries now)"
                    );
                    if let Ok(conn) = s.conn() {
                        crate::util::event_at(
                            &conn,
                            &now,
                            &actor,
                            "land.base-red",
                            &branch,
                            base_red_detail(
                                &slug,
                                &verify_note,
                                base_red.is_some(),
                                &retry_at,
                                if base_red.is_some() {
                                    &base_tail
                                } else {
                                    &tail_text
                                },
                            ),
                        );
                    }
                    set_landing_retry(s, &slug, &retry_at, &note);
                    return Ok(("deferred".into(), note));
                }
                // A sync whose merged result fails only the way the upstream tip
                // itself fails carries the forge's red in: the forge is red
                // already, so holding protects nothing, and the checkout has to
                // hold the forge's head before a pipeline fix can start from it.
                if o.sync && !o.upstream.is_empty() && o.upstream != before {
                    let (up_red, up_tail) = base_verify_red(
                        s,
                        &cancel,
                        &worktree,
                        &o.upstream,
                        &vc_run,
                        &vc_check,
                        base_budget,
                        &slug,
                        &branch,
                        &actor,
                        &now,
                        &def,
                    );
                    if let why = crate::landing_context::landing_stop(&cancel, s, root.clone())
                        && !why.is_empty()
                    {
                        return Ok(("stopped".into(), why));
                    }
                    if up_red == Some(true) {
                        let up_failures = verify_failures(&up_tail);
                        let added: Vec<String> = verify_failures(&tail_text)
                            .into_iter()
                            .filter(|f| !up_failures.contains(f))
                            .collect();
                        let up_short = crate::recipe::short(&o.upstream, 12);
                        if added.is_empty() {
                            ok = true;
                            upstream_red = true;
                            verify_note = format!(
                                "{verify_note} on the merged result and on the upstream {up_short} alike, so the sync carries the forge's red in for the pipeline fix"
                            );
                            if let Ok(conn) = s.conn() {
                                crate::util::event_at(
                                    &conn,
                                    &now,
                                    &actor,
                                    "land.upstream-red",
                                    &branch,
                                    serde_json::json!({"project": slug, "upstream": o.upstream, "failures": up_failures, "tail": crate::executor::tail(&up_tail, 1500)}),
                                );
                            }
                        } else {
                            verify_note.push_str(&format!(
                                "; the merge fails more than the upstream {up_short} does ({})",
                                added.join(", ")
                            ));
                        }
                    }
                }
            }
            if !ok {
                let failures = verify_failures(&tail_text);
                let patch =
                    save_branch_patch(root.clone(), base, branch.clone(), home, slug.clone());
                let log = save_verify_log(&patch, &vc, &so, &se);
                let failure_note = if failures.is_empty() {
                    String::new()
                } else {
                    format!(" (failed: {})", failures.join(", "))
                };
                if !job.0.is_empty() {
                    requeue_job(
                        s,
                        now.clone(),
                        job.clone(),
                        actor.clone(),
                        format!("{verify_note} on the merged {def}: {branch}{failure_note}"),
                        patch.clone(),
                    );
                }
                crate::util::git_timeout(
                    &root,
                    Duration::from_secs(30),
                    &["branch", "-D", &branch],
                );
                if let Ok(conn) = s.conn() {
                    crate::util::event_at(
                        &conn,
                        &now,
                        &actor,
                        "land.failed-verify",
                        &branch,
                        serde_json::json!({"project": slug, "patch": patch, "log": log, "note": verify_note, "failures": failures, "tail": crate::executor::tail(&tail_text, 1500)}),
                    );
                }
                let what = if job.0.is_empty() {
                    "branch removed".to_string()
                } else {
                    format!("job {} requeued", job.str("id"))
                };
                return Ok((
                    "failed-verify".into(),
                    format!(
                        "{verify_note} on the merged {def}; {what}; patch at {patch}{}{}",
                        if log.is_empty() {
                            String::new()
                        } else {
                            format!("; the check's whole output at {log}")
                        },
                        failures_phrase(&failures)
                    ),
                ));
            }
            let tree = if merged_tree.is_empty() {
                git_tree(&worktree, "HEAD")
            } else {
                merged_tree.clone()
            };
            // A red result carried in for the upstream's sake is no green memo.
            if !tree.is_empty() && !upstream_red {
                let _ = crate::verify_memo::write(
                    &home, &slug, &tree, &vc_run, "landing", &actor, &worktree,
                );
            }
        }
    }
    if let why = crate::landing_context::landing_stop(&cancel, s, root.clone())
        && !why.is_empty()
    {
        return Ok(("stopped".into(), why));
    }
    let (on_default, clean) = checkout_state_pair(&root, &def);
    let reflog_action = crate::util::new_id("hive-code-delivery", &s.now());
    let mut landed_how = "a fast-forward of the checkout".to_string();
    if by_ref {
        if on_default {
            return Ok((
                "deferred".into(),
                format!(
                    "the checkout moved to {def} while the merge was verified; nothing landed, try again"
                ),
            ));
        }
        if before.is_empty() {
            return Ok((
                "deferred".into(),
                format!("{def} has no commit in {root}; nothing landed"),
            ));
        }
        let moved = crate::util::git_timeout(
            &root,
            Duration::from_secs(30),
            &[
                "update-ref",
                "-m",
                &format!("{reflog_action}: fast-forward of {def} by ref"),
                &format!("refs/heads/{def}"),
                &sha,
                &before,
            ],
        );
        if !moved.ok() {
            let why = crate::util::trunc(moved.stderr.trim(), 200);
            return Ok((
                "deferred".into(),
                format!(
                    "{def} moved while the merge was verified; nothing landed, try again ({why})"
                ),
            ));
        }
        landed_how = format!(
            "a fast-forward of `{def}` by ref (the checkout was on another branch and was not touched)"
        );
    } else {
        if !on_default {
            return Ok((
                "deferred".into(),
                "the checkout changed while the merge was verified; nothing landed, try again"
                    .into(),
            ));
        }
        // Holds the owner's uncommitted work for the fast-forward only - seconds, not
        // the minutes a verify takes. Any exit before the fast-forward lands pops the
        // stash back; a landed branch pops it too so the owner's edits sit on the new
        // commits. A pop that conflicts restores the clean landed tree, keeps the
        // stash entry and the landing note says so: the checkout never carries
        // conflict markers it did not ask for.
        let mut auto_stash: Option<AutoStash> = None;
        if !clean {
            if !auto_stash_on {
                return Ok((
                    "deferred".into(),
                    format!("the checkout of {root} has uncommitted changes"),
                ));
            }
            let stash_msg = format!("hive auto-stash before landing {}", job_id_of(job.clone()));
            // The stash commit just pushed: the guard pops that entry and no other,
            // so an older stash in the list is never popped onto the checkout.
            match AutoStash::push(&root, &stash_msg) {
                Ok(guard) => auto_stash = Some(guard),
                Err(why) => {
                    return Ok((
                        "blocked".into(),
                        format!(
                            "the checkout of {root} has uncommitted changes and could not be auto-stashed: {why}"
                        ),
                    ));
                }
            }
        }
        let ff = crate::util::git_timeout_env(
            &root,
            Duration::from_secs(120),
            &[format!("GIT_REFLOG_ACTION={reflog_action}")],
            &["merge", "--ff-only", &sha],
        );
        if !ff.ok() {
            let why = crate::util::trunc(ff.stderr.trim(), 200);
            if crate::land_lock::locked_checkout(ff.stderr) {
                return Ok((
                    "deferred".into(),
                    format!("the checkout of {root} is locked ({why}); nothing landed, try again"),
                ));
            }
            return Ok((
                "deferred".into(),
                format!(
                    "{def} moved while the merge was verified; nothing landed, try again ({why})"
                ),
            ));
        }
        if let Some(stash) = auto_stash.as_mut() {
            stash_note = stash.pop();
            stash_held = Some(stash.since.elapsed().as_secs_f64());
        }
    }
    let (effective_before, effective_after) = crate::landing_evidence::landing_ref_transition(
        &cancel,
        root.clone(),
        format!("refs/heads/{def}"),
        sha.clone(),
        reflog_action,
    );
    let commits = if !effective_before.is_empty() {
        let c = crate::util::git_timeout(
            &root,
            Duration::from_secs(30),
            &[
                "rev-list",
                "--count",
                &format!("{effective_before}..{effective_after}"),
            ],
        );
        if c.ok() {
            c.stdout.trim().to_string()
        } else {
            "?".to_string()
        }
    } else {
        "?".to_string()
    };
    let evidence = crate::landing_evidence::landing_code_delivery_evidence(
        &cancel,
        root.clone(),
        effective_before.clone(),
        effective_after.clone(),
    );
    // What the owner can look at: the job's artifacts folder against the UI
    // files the branch changed (`files` was read before the merge). A sync
    // landing or a branch without a job has no folder; it says nothing.
    let ui = if job.0.is_empty() {
        None
    } else {
        Some(crate::ui_evidence::UiEvidence::collect(
            &home,
            &job.str("id"),
            &files,
            crate::ui_evidence::Mode::of(s, &slug),
        ))
    };
    let mut detail = BTreeMap::from([
        ("sha".into(), serde_json::json!(sha)),
        ("before".into(), serde_json::json!(effective_before)),
        ("commits".into(), serde_json::json!(commits)),
        ("verify".into(), serde_json::json!(verify_note)),
        (
            "code_delivery".into(),
            serde_json::to_value(evidence).unwrap_or(Value::Null),
        ),
    ]);
    if let Some(note) = stash_note.as_ref() {
        detail.insert("auto_stash".into(), serde_json::json!(note));
    }
    if let Some(ui) = ui.as_ref().filter(|u| u.touches_ui() || u.shown()) {
        detail.insert("ui_evidence".into(), ui.json());
    }
    if !replay_note.is_empty() {
        detail.insert("replayed".into(), serde_json::json!(replay_note));
    }
    if let Some(secs) = verify_seconds {
        detail.insert("verify_seconds".into(), serde_json::json!(secs));
    }
    if let Some(held) = stash_held {
        detail.insert(
            "stash_held_seconds".into(),
            serde_json::json!((held * 1000.0).round() / 1000.0),
        );
    }
    if let Some(m) = moved_lock {
        detail.insert(
            "stale_lock".into(),
            serde_json::to_value(m.detail()).unwrap_or(Value::Null),
        );
    }
    let work =
        crate::landing_evidence::landing_work_snapshot(s, project.clone(), job.clone(), o.clone());
    if work.job.is_some() || work.worker.is_some() {
        detail.insert(
            "work".into(),
            serde_json::to_value(work).unwrap_or(Value::Null),
        );
    }
    crate::landing_evidence::record_landing(
        s,
        project.clone(),
        branch.clone(),
        actor.clone(),
        "land.landed".into(),
        format!(
            " | landed {} from {branch}{}",
            crate::recipe::short(&sha, 12),
            stash_note
                .as_ref()
                .map(|n| format!(" | {n}"))
                .unwrap_or_default()
        ),
        o,
        detail,
    )?;
    crate::util::git_timeout(&root, Duration::from_secs(30), &["branch", "-D", &branch]);
    let mut area = "evolution".to_string();
    let mut thread = crate::util::slugify(branch.rsplit('/').next().unwrap_or(&branch), 40);
    if !job.0.is_empty() {
        area = "jobs".into();
        thread = job.str("id");
    } else if sync_landing {
        area = "landing".into();
        thread = "sync".into();
    }
    let vc_shown = if project.str("verify_cmd").is_empty() {
        "no verify command".to_string()
    } else {
        project.str("verify_cmd")
    };
    let def_copy = def.clone();
    let replayed = if replay_note.is_empty() {
        String::new()
    } else {
        format!(", {replay_note}")
    };
    let shown = ui
        .as_ref()
        .map(|u| u.landing_sentence())
        .filter(|s| !s.is_empty())
        .map(|s| format!(" {s}"))
        .unwrap_or_default();
    // The landing already happened; a result post that fails must not undo it, but
    // it must not vanish either: owners read the board for "what landed", so the
    // miss goes to stderr, which the daemon log captures.
    if let Err(e) = crate::board::create_post(
        s,
        now,
        crate::board::PostOpts {
            kind: "result".into(),
            project: slug,
            area,
            thread,
            summary: crate::util::trunc(
                &format!(
                    "landed on {def} as {} ({commits} commit(s), {verify_note}): {title}",
                    crate::recipe::short(&sha, 12)
                ),
                230,
            ),
            body: format!(
                "Branch `{branch}` landed on `{def}` by {actor} under ADR-024 (agent-driven landing): merged in a throwaway worktree{replayed}, `{vc_shown}` on the merged result ({verify_note}), then {landed_how}. The branch is removed; the commits are on {def}.{shown}\n"
            ),
            agent: crate::board::actor_agent(s, actor),
            branch: Some(Box::new(def_copy)),
            resolution: "proceeded".into(),
            ..Default::default()
        },
    ) {
        eprintln!("{}", result_post_failed_warning(&branch, &def, &sha, &e));
    }
    drop(cleanup);
    Ok((
        "landed".into(),
        format!(
            "{branch} landed on {def} as {} ({verify_note}, {commits} commit(s){replayed})",
            crate::recipe::short(&sha, 12)
        ),
    ))
}

/// The stderr line written when the post-land result post could not be created:
/// the landing itself succeeded, so the owner needs the sha and the branch to find
/// it without the board entry.
pub(crate) fn result_post_failed_warning(
    branch: &str,
    def: &str,
    sha: &str,
    err: &anyhow::Error,
) -> String {
    format!(
        "landing: `{branch}` landed on `{def}` as {} but the result post could not be written to the board: {err:#}; the commits are on {def} and the landing is recorded in the landing evidence",
        crate::recipe::short(sha, 12)
    )
}

/// Go: func pendingLandings(q querier, slug string) []row
pub(crate) fn pending_landings<Q, S>(q: &Q, slug: S) -> Vec<crate::util::Row>
where
    Q: PendingQuerier + ?Sized,
    S: AsRef<str>,
{
    q.pending_landings(slug.as_ref())
}

pub(crate) trait PendingQuerier {
    fn pending_landings(&self, slug: &str) -> Vec<crate::util::Row>;
}

impl PendingQuerier for rusqlite::Connection {
    fn pending_landings(&self, slug: &str) -> Vec<crate::util::Row> {
        query_rows_dyn(
            self,
            "SELECT j.* FROM jobs j WHERE j.project = ? AND j.status = 'done' AND j.branch != ''
		AND NOT EXISTS (SELECT 1 FROM runs r WHERE r.job_id = j.id AND r.status = 'running')
		ORDER BY j.finished_at, j.created_at",
            &[&slug],
        )
        .unwrap_or_default()
    }
}

impl PendingQuerier for hive_store::PooledConn {
    fn pending_landings(&self, slug: &str) -> Vec<crate::util::Row> {
        pending_landings_row(self, slug)
    }
}

impl PendingQuerier for hive_store::Tx {
    fn pending_landings(&self, slug: &str) -> Vec<crate::util::Row> {
        pending_landings_row(self, slug)
    }
}

impl PendingQuerier for hive_store::Store {
    fn pending_landings(&self, slug: &str) -> Vec<crate::util::Row> {
        let Ok(conn) = self.conn() else {
            return Vec::new();
        };
        query_rows_dyn(
            &conn,
            "SELECT j.* FROM jobs j WHERE j.project = ? AND j.status = 'done' AND j.branch != ''
		AND NOT EXISTS (SELECT 1 FROM runs r WHERE r.job_id = j.id AND r.status = 'running')
		ORDER BY j.finished_at, j.created_at",
            &[&slug],
        )
        .unwrap_or_default()
    }
}

pub(crate) trait IntoLandProject {
    fn into_land_project(self, s: &hive_store::Store) -> crate::util::Row;
}

impl IntoLandProject for crate::util::Row {
    fn into_land_project(self, _s: &hive_store::Store) -> crate::util::Row {
        self
    }
}

impl IntoLandProject for &String {
    fn into_land_project(self, s: &hive_store::Store) -> crate::util::Row {
        let Ok(conn) = s.conn() else {
            return crate::util::Row::new();
        };
        crate::board::project_by_slug(&conn, self.clone())
    }
}

impl IntoLandProject for String {
    fn into_land_project(self, s: &hive_store::Store) -> crate::util::Row {
        (&self).into_land_project(s)
    }
}

impl IntoLandProject for &str {
    fn into_land_project(self, s: &hive_store::Store) -> crate::util::Row {
        self.to_string().into_land_project(s)
    }
}

fn pending_landings_row(q: &dyn crate::util::Querier, slug: &str) -> Vec<crate::util::Row> {
    query_rows_dyn(
        q,
        "SELECT j.* FROM jobs j WHERE j.project = ? AND j.status = 'done' AND j.branch != ''
		AND NOT EXISTS (SELECT 1 FROM runs r WHERE r.job_id = j.id AND r.status = 'running')
		ORDER BY j.finished_at, j.created_at",
        &[&slug],
    )
    .unwrap_or_default()
}

pub(crate) fn land_pending(
    s: &hive_store::Store,
    project: impl IntoLandProject,
    actor: impl Into<String>,
    now: impl Into<String>,
    verify: bool,
    limit: i32,
    force: bool,
) -> Vec<LandResult> {
    land_pending_with_registry(
        s,
        project,
        actor,
        now,
        verify,
        limit,
        force,
        &crate::release_age::HttpRegistry::default(),
    )
}

/// `land_pending` with the registry a dependency bump is checked against
/// (`land_branch_with_registry`) chosen by the caller.
pub(crate) fn land_pending_with_registry(
    s: &hive_store::Store,
    project: impl IntoLandProject,
    actor: impl Into<String>,
    now: impl Into<String>,
    verify: bool,
    limit: i32,
    force: bool,
    reg: &dyn crate::release_age::Registry,
) -> Vec<LandResult> {
    let ctx = hive_bus::CancellationToken::new();
    let project = project.into_land_project(s);
    land_pending_pass_with_registry(
        &ctx,
        s,
        project,
        actor.into(),
        now.into(),
        verify,
        limit,
        force,
        true,
        reg,
    )
}

pub(crate) fn land_pending_context(
    ctx: &hive_bus::CancellationToken,
    s: &hive_store::Store,
    project: crate::util::Row,
    actor: String,
    now: String,
    verify: bool,
    limit: i32,
    force: bool,
) -> Vec<LandResult> {
    land_pending_pass(ctx, s, project, actor, now, verify, limit, force, true)
}

/// One landing pass over a project's queue: plain branches first, experiments
/// after them, so a measurement never holds the landings queued behind it.
/// With `experiments` false the experiments are left for the daemon's
/// experiment lane (`daemon_maintenance::DaemonMaintenance::start_lane`).
pub(crate) fn land_pending_pass(
    ctx: &hive_bus::CancellationToken,
    s: &hive_store::Store,
    project: crate::util::Row,
    actor: String,
    now: String,
    verify: bool,
    limit: i32,
    force: bool,
    experiments: bool,
) -> Vec<LandResult> {
    land_pending_pass_with_registry(
        ctx,
        s,
        project,
        actor,
        now,
        verify,
        limit,
        force,
        experiments,
        &crate::release_age::HttpRegistry::default(),
    )
}

pub(crate) fn land_pending_pass_with_registry(
    ctx: &hive_bus::CancellationToken,
    s: &hive_store::Store,
    project: crate::util::Row,
    actor: String,
    now: String,
    verify: bool,
    limit: i32,
    force: bool,
    experiments: bool,
    reg: &dyn crate::release_age::Registry,
) -> Vec<LandResult> {
    if !force && s.setting("landing", "") != "agents" {
        return Vec::new();
    }

    let conn = match s.conn() {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    let pending = pending_landings(&conn, project.str("slug"));
    if !force
        && !pending.is_empty()
        && let Some(note) = landing_retry_hold(s, &project.str("slug"), &now)
    {
        out.push(LandResult {
            state: "deferred".into(),
            note,
        });
        return out;
    }
    let (plain, measured): (Vec<_>, Vec<_>) = pending
        .into_iter()
        .partition(|job| job.str("kind") != "experiment");
    let mut spent = 0usize;
    let queue = plain
        .into_iter()
        .chain(experiments.then_some(measured).into_iter().flatten());
    for job in queue {
        if limit > 0 && spent >= limit as usize {
            break;
        }
        if !force && held_branch_waits(s, &project.str("slug"), &job.str("branch"), &now) {
            continue;
        }
        // The experiment lane counts an experiment's repeats itself.
        let counted = job.str("kind") != "experiment";
        if !force && counted && landing_repeat_held(s, &project, &job.str("branch")) {
            continue;
        }
        let mut lr =
            land_job_context_with_registry(ctx, s, &project, &job, &actor, &now, verify, reg);
        spent += 1;
        let held = matches!(
            lr.state.as_str(),
            "deferred" | "locked" | "stopped" | "unreadable" | "blocked"
        );
        if counted {
            record_landing_repeat(s, &project, &job.str("branch"), &actor, &now, &mut lr);
        }
        out.push(lr);
        if held {
            break;
        }
    }
    out
}

/// The repeat-hold key of a plain branch's landing: the same key the
/// experiment lane uses for an experiment's branch.
fn landing_repeat_key(slug: &str, branch: &str) -> crate::repeat_hold::Key {
    crate::repeat_hold::Key::new("landing", slug, branch)
}

/// What a branch's landing depends on: its tip and the default branch's.
/// Either moving is a new try.
fn landing_repeat_input(project: &crate::util::Row, branch: &str) -> String {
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

/// Whether `branch` stands held for failing its landing the same way
/// `repeat_hold::REPEAT_LIMIT` times. The store is read first; git only for
/// a branch that has a hold.
fn landing_repeat_held(s: &hive_store::Store, project: &crate::util::Row, branch: &str) -> bool {
    let key = landing_repeat_key(&project.str("slug"), branch);
    if !crate::repeat_hold::tally(s, &key).is_some_and(|t| t.held()) {
        return false;
    }
    crate::repeat_hold::held(s, &key, &landing_repeat_input(project, branch)).is_some()
}

/// Counts a landing that waited a landing-retry (a failed setup, a red
/// default branch) toward the branch's repeat hold. Each such wait re-ran
/// the same setup or the same check on both trees and failed the same way;
/// at `repeat_hold::REPEAT_LIMIT` identical failures the branch is held -
/// said once, listed in `hive status` - until it or the default branch
/// moves or `hive land` asks by hand. A landing that ended the branch's run
/// forgets the count.
fn record_landing_repeat(
    s: &hive_store::Store,
    project: &crate::util::Row,
    branch: &str,
    actor: &str,
    now: &str,
    lr: &mut LandResult,
) {
    let slug = project.str("slug");
    let key = landing_repeat_key(&slug, branch);
    if matches!(
        lr.state.as_str(),
        "landed" | "merged" | "missing" | "conflict" | "failed-verify" | "refused" | "failed"
    ) {
        crate::repeat_hold::clear(s, &key);
        return;
    }
    // The pass starts only once the project's retry wait has passed, so a
    // wait standing now was set by this landing.
    let waits = lr.state == "deferred"
        && landing_retry_hold(s, &slug, now).is_some()
        && !crate::failure::is_transient_reason(&lr.note)
        && !crate::daemon_load::is_hold_note(&lr.note);
    if !waits {
        return;
    }
    let r = crate::repeat_hold::record(
        s,
        &key,
        &lr.note,
        &landing_repeat_input(project, branch),
        "",
        crate::repeat_hold::REPEAT_LIMIT,
        actor,
        now,
    );
    if r.held_now {
        let def = crate::baseline::default_branch(project.clone());
        lr.state = "held".into();
        lr.note = format!(
            "{branch} {}; not tried again until it or {def} moves (`hive land --project {slug}` retries now)",
            r.tally.text()
        );
    }
}

/// Lands one pending job - an experiment is measured first - and records what
/// its state implies: a landed branch clears the project's retry hold, a
/// missing branch is forgotten with a `land.missing` event.
pub(crate) fn land_job_context(
    ctx: &hive_bus::CancellationToken,
    s: &hive_store::Store,
    project: &crate::util::Row,
    job: &crate::util::Row,
    actor: &str,
    now: &str,
    verify: bool,
) -> LandResult {
    land_job_context_with_registry(
        ctx,
        s,
        project,
        job,
        actor,
        now,
        verify,
        &crate::release_age::HttpRegistry::default(),
    )
}

/// `land_job_context` with the registry chosen by the caller
/// (`land_pending_pass_with_registry`).
pub(crate) fn land_job_context_with_registry(
    ctx: &hive_bus::CancellationToken,
    s: &hive_store::Store,
    project: &crate::util::Row,
    job: &crate::util::Row,
    actor: &str,
    now: &str,
    verify: bool,
    reg: &dyn crate::release_age::Registry,
) -> LandResult {
    // An experiment is measured in worktrees too: on a brain without code
    // it is held like any branch, before the measurement starts.
    let (state, note) = if let Some(held) =
        hold_without_code(s, &project.str("slug"), &job.str("branch"), job, actor, now)
    {
        held
    } else if job.str("kind") == "experiment" {
        crate::experiment::land_experiment_context(
            ctx,
            s,
            project.clone(),
            job.clone(),
            actor.to_string(),
            now.to_string(),
            verify,
        )
    } else {
        match land_branch_with_registry(
            s,
            project.clone(),
            job.str("branch"),
            actor.to_string(),
            now.to_string(),
            LandOpts {
                job: job.clone(),
                verify,
                ctx: Some(ctx.clone()),
                ..Default::default()
            },
            reg,
        ) {
            Ok(v) => v,
            Err(e) => ("error".into(), crate::run::err_message(&e)),
        }
    };
    if state == "landed" {
        clear_landing_retry(s, &project.str("slug"));
    }
    if state != "held" {
        clear_held_branch(s, &project.str("slug"), &job.str("branch"));
    }
    let mut note = note;
    if state == "missing" {
        let outcome = forget_missing_branch(s, job, actor, now);
        if !outcome.is_empty() {
            note = format!("{note}; {outcome}");
        }
    }
    LandResult { state, note }
}

/// Why a branch a lost run never copied back is re-queued.
pub(crate) const UNDELIVERED_BRANCH_WHY: &str =
    "branch never delivered: the runner stopped before copying the clone's commits";

/// A done job whose branch is gone from the checkout. When the job's latest
/// run was lost, the worker finished but its runner died before copying the
/// clone's commits: the job goes back to the queue (up to `MAX_ATTEMPTS`
/// leases) instead of reading "done" with nothing delivered. Any other
/// missing branch gets a finding on the job's thread so the loss is seen.
/// Either way the branch is forgotten with a `land.missing` event. Returns
/// what happened, for the landing note.
pub(crate) fn forget_missing_branch(
    s: &hive_store::Store,
    job: &crate::util::Row,
    actor: &str,
    now: &str,
) -> String {
    let Ok(conn) = s.conn() else {
        return String::new();
    };
    let id = job.str("id");
    let branch = job.str("branch");
    let latest = crate::util::must_one(
        &conn,
        "SELECT id, status FROM runs WHERE job_id = ? ORDER BY started_at DESC, rowid DESC LIMIT 1",
        &[&id],
    );
    let lost = !latest.0.is_empty() && latest.str("status") == "lost";
    let current = crate::util::must_one(&conn, "SELECT * FROM jobs WHERE id = ?", &[&id]);
    let attempts = if current.0.is_empty() {
        job.int("attempts")
    } else {
        current.int("attempts")
    };
    let (outcome, said) = if !lost {
        ("posted", post_missing_branch_finding(s, job, actor, now))
    } else if attempts < crate::run::MAX_ATTEMPTS {
        let _ = crate::jobs::finish_job(
            s,
            id.clone(),
            actor.to_string(),
            "queued".into(),
            format!("requeued: {UNDELIVERED_BRANCH_WHY}"),
            String::new(),
            -1,
        );
        crate::util::event_at(
            &conn,
            now,
            actor,
            "job.requeue",
            &id,
            serde_json::Value::String(UNDELIVERED_BRANCH_WHY.into()),
        );
        (
            "requeued",
            format!("job {id} requeued: {UNDELIVERED_BRANCH_WHY}"),
        )
    } else {
        let result = format!("failed: {UNDELIVERED_BRANCH_WHY}, after {attempts} attempts");
        let _ = crate::jobs::finish_job(
            s,
            id.clone(),
            actor.to_string(),
            "failed".into(),
            result.clone(),
            String::new(),
            -1,
        );
        crate::util::event_at(
            &conn,
            now,
            actor,
            "job.failed",
            &id,
            serde_json::Value::String(result),
        );
        post_missing_branch_finding(s, job, actor, now);
        (
            "failed",
            format!("job {id} failed: {UNDELIVERED_BRANCH_WHY}"),
        )
    };
    crate::util::exec1(&conn, "UPDATE jobs SET branch = '' WHERE id = ?", &[&id]);
    crate::util::event_at(
        &conn,
        now,
        actor,
        "land.missing",
        &branch,
        serde_json::json!({"job": id, "run": latest.str("id"), "outcome": outcome}),
    );
    said
}

/// Says on the job's thread that its branch is gone, so the lead and the
/// owner see the loss instead of a job that reads "done" with nothing landed.
fn post_missing_branch_finding(
    s: &hive_store::Store,
    job: &crate::util::Row,
    actor: &str,
    now: &str,
) -> String {
    let id = job.str("id");
    let branch = job.str("branch");
    let body = format!(
        "Job `{id}` ({}) finished with branch `{branch}`, but the branch is not in the project's checkout, so nothing of it can land. The job is no longer pending a landing.\n\nIf the work is still wanted, re-queue it: `hive job retry {id} --as-new`.\n",
        job.str("title")
    );
    match crate::board::create_post(
        s,
        now.to_string(),
        crate::board::PostOpts {
            kind: "finding".into(),
            project: job.str("project"),
            area: "jobs".into(),
            thread: id.clone(),
            summary: crate::util::trunc(
                &format!("branch never landed: {branch} is missing from the checkout"),
                230,
            ),
            body,
            agent: crate::board::actor_agent(s, actor.to_string()),
            ..Default::default()
        },
    ) {
        Ok(_) => format!("finding posted on jobs/{id}"),
        Err(e) => {
            eprintln!(
                "land: job {id}: branch {branch} missing; finding not posted: {}",
                crate::run::err_message(&e)
            );
            String::new()
        }
    }
}

pub(crate) fn branch_exists(root: String, branch: String) -> (bool, String) {
    match std::fs::metadata(&root) {
        Ok(fi) if fi.is_dir() => {}
        Ok(_) => return (false, format!("cannot read {root}: not a directory")),
        Err(e) => {
            return (
                false,
                format!(
                    "cannot read {root}: {}",
                    err_text(e.into(), "not a directory".into())
                ),
            );
        }
    }
    let probe =
        crate::util::git_timeout(&root, Duration::from_secs(10), &["rev-parse", "--git-dir"]);
    if !probe.ok() {
        return (
            false,
            format!(
                "cannot read the repository at {root}: {}",
                git_failure_result(&probe)
            ),
        );
    }
    let res = crate::util::git_timeout(
        &root,
        Duration::from_secs(10),
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    );
    if res.ok() {
        return (true, String::new());
    }
    if res.err.is_some() || res.code != 1 || !res.stderr.trim().is_empty() {
        return (
            false,
            format!(
                "git could not answer for {branch} in {root}: {}",
                git_failure_result(&res)
            ),
        );
    }
    (false, String::new())
}

pub(crate) fn git_failure(g: serde_json::Value) -> String {
    if let Some(e) = g.get("err").and_then(|v| v.as_str())
        && !e.is_empty()
    {
        return e.to_string();
    }
    if let Some(s) = g.get("stderr").and_then(|v| v.as_str())
        && !s.trim().is_empty()
    {
        return s.trim().to_string();
    }
    if g.get("code").and_then(|v| v.as_i64()) == Some(-1) {
        "git did not answer in time and was stopped".to_string()
    } else {
        format!(
            "exit {}",
            g.get("code").and_then(|v| v.as_i64()).unwrap_or(0)
        )
    }
}

pub(crate) fn err_text(err: anyhow::Error, fallback: String) -> String {
    let s = err.to_string();
    if s.is_empty() { fallback } else { s }
}

pub(crate) fn held_landings(
    q: &dyn crate::util::Querier,
    slug: String,
    root: String,
) -> Vec<String> {
    let rows = query_rows_dyn(
        q,
        "SELECT subject FROM events WHERE action = 'env.held' AND json_valid(detail) AND json_extract(detail, '$.project') = ? ORDER BY seq DESC",
        &[&slug],
    )
    .unwrap_or_default();
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for r in rows {
        let b = r.str("subject");
        if !seen.insert(b.clone()) {
            continue;
        }
        if !root.is_empty()
            && !crate::util::git_timeout(
                &root,
                Duration::from_secs(10),
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{b}"),
                ],
            )
            .ok()
        {
            continue;
        }
        out.push(b);
    }
    out
}

fn check_files() -> Vec<String> {
    let mut files = [
        "Makefile",
        "GNUmakefile",
        "makefile",
        "package.json",
        "pyproject.toml",
        "setup.cfg",
        "setup.py",
        "tox.ini",
        "pytest.ini",
        "noxfile.py",
        "conftest.py",
        "Justfile",
        "justfile",
        "Taskfile.yml",
        "Taskfile.yaml",
        "Rakefile",
    ]
    .into_iter()
    .map(str::to_string)
    .collect::<Vec<_>>();
    files.extend(setup_lockfiles());
    files
}

/// Runs `verify_cmd` on `before` in the landing worktree after the merged result failed
/// it. `Some(true)` when the default branch fails the command as well, `Some(false)` when
/// it passes, `None` when there is no answer (the worktree could not be reset, or the
/// command did not finish within `budget`). The second value is the tail of that run.
/// `verify_cmd` keys the verify memo; `run_cmd` is the same check as the landing runs it
/// (`landing_check_cmd`), so {def}'s tree is freshened too: the merged verify's lock was
/// released before this one, and another tree may have built in between.
fn base_verify_red(
    s: &hive_store::Store,
    cancel: &hive_bus::CancellationToken,
    worktree: &str,
    before: &str,
    verify_cmd: &str,
    run_cmd: &str,
    budget: Duration,
    slug: &str,
    branch: &str,
    actor: &str,
    now: &str,
    def: &str,
) -> (Option<bool>, String) {
    let reset = crate::util::git_timeout(
        worktree,
        Duration::from_secs(120),
        &["reset", "-q", "--hard", before],
    );
    if !reset.ok() {
        return (None, reset.stderr.trim().to_string());
    }
    let tree = git_tree(worktree, "HEAD");
    if let Some(memo) = find_verify_memo(s, slug, &tree, verify_cmd, now) {
        record_verify_memo_event(s, now, actor, branch, slug, &tree, &memo, "base", def);
        return (Some(false), crate::verify_memo::note(&memo, &tree));
    }
    let (rc, so, se) = crate::landing_context::sh_with_context(
        cancel,
        worktree.to_string(),
        run_cmd.to_string(),
        budget,
    );
    let tail = verify_tail(&so, &se);
    if rc.as_deref() == Some(&0) && !tree.is_empty() {
        let _ =
            crate::verify_memo::write(&s.home, slug, &tree, verify_cmd, "base", actor, worktree);
    }
    match rc.as_deref() {
        // The prelude's own exits: the check did not run, so {def}'s state is
        // as unknown as after a timeout.
        Some(&code) if crate::verify_lock::did_not_run(code) => (None, tail),
        _ => (rc.map(|code| *code != 0), tail),
    }
}

/// The last 4000 characters of a check's stdout and of its stderr, the part a
/// failed-verify event keeps and `verify_failures` reads. Before the cut, every
/// command a tool echoed in backticks is squeezed to its first word: cargo
/// repeats the whole `rustc` invocation of a crate whose build or test binary
/// failed (`process didn't exit successfully: \`/…/rustc --crate-name … \`
/// (exit status: 1)`), several thousand characters that pushed the `error:
/// test failed` line and the test's own output out of the tail, so the event
/// said `failures: []` and the agent fixing the branch retried blind
/// (amistio-template, 2026-11-04).
pub(crate) fn verify_tail(stdout: &str, stderr: &str) -> String {
    format!(
        "{}{}",
        crate::executor::tail(&squeeze_command_echoes(stdout), 4000),
        crate::executor::tail(&squeeze_command_echoes(stderr), 4000)
    )
}

/// A backtick-quoted span longer than this is a command echo, not a message.
const COMMAND_ECHO_CHARS: usize = 200;

/// Shortens every backtick-quoted span over [`COMMAND_ECHO_CHARS`] to its first
/// word and an ellipsis, line by line; everything else is kept as it is.
fn squeeze_command_echoes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let mut rest = line;
        while let Some(open) = rest.find('`') {
            let after = &rest[open + 1..];
            let Some(close) = after.find('`') else {
                break;
            };
            let quoted = &after[..close];
            out.push_str(&rest[..open]);
            if quoted.chars().count() > COMMAND_ECHO_CHARS {
                let first = quoted.split_whitespace().next().unwrap_or_default();
                out.push_str(&format!("`{first} …`"));
            } else {
                out.push_str(&format!("`{quoted}`"));
            }
            rest = &after[close + 1..];
        }
        out.push_str(rest);
    }
    out
}

/// Writes the merged check's whole stdout and stderr next to the branch's patch
/// (`<patch without .patch>.verify.log`), headed by the command, so the agent
/// fixing the branch reads the failure itself instead of the event's 1500
/// characters. Returns the path, or nothing when the patch or the write failed.
fn save_verify_log(patch: &str, verify_cmd: &str, stdout: &str, stderr: &str) -> String {
    if patch.is_empty() {
        return String::new();
    }
    let path = format!("{}.verify.log", patch.trim_end_matches(".patch"));
    let text = format!("$ {verify_cmd}\n\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}");
    match std::fs::write(&path, text) {
        Ok(()) => path,
        Err(_) => String::new(),
    }
}

/// ` (failed: a, b, c +N more)` for the landing's one line, or nothing.
fn failures_phrase(failures: &[String]) -> String {
    if failures.is_empty() {
        return String::new();
    }
    let shown: Vec<String> = failures
        .iter()
        .take(3)
        .map(|f| crate::util::trunc(f, 120))
        .collect();
    let more = if failures.len() > 3 {
        format!(" +{} more", failures.len() - 3)
    } else {
        String::new()
    };
    format!(" (failed: {}{more})", shown.join(", "))
}

static VERIFY_HINT_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)command not found|: not found|No such file or directory|ENOENT|No module named|Cannot find module|not recognized as",
    )
    .unwrap()
});

/// The one line of a verify tail worth repeating in a hold note: the first that names a
/// missing tool or file, else the last non-empty line.
pub(crate) fn verify_hint(tail: &str) -> String {
    let lines: Vec<&str> = tail
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let pick = lines
        .iter()
        .find(|l| VERIFY_HINT_RE.is_match(l))
        .or(lines.last())
        .copied()
        .unwrap_or("no output");
    crate::util::trunc(pick, 160)
}

static VERIFY_FAILURE_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"^(?:test \S.* \.\.\. FAILED$|thread '.*' panicked at .+:$|error(?:\[E\d+\])?: |FAILED |FAIL |✗ |× |Error: |\S.*:\d+:\d+: [A-Z]+\d{2,4} |\d+:\d+\s+error\s)",
    )
    .unwrap()
});

/// Caps the number of failure names kept from a verify tail.
const VERIFY_FAILURES_CAP: usize = 20;

/// The lines of a verify output that name what broke, so a failed-verify event and the
/// retry brief say which test, lint rule or compile error failed instead of only the output's
/// last 1,500 characters (cargo prints the `failures:` list well before its final summary).
/// Picks cargo's `failures:` block entries, `test ... FAILED`, `error[E...]`/`error:` lines
/// and the usual pytest/vitest/eslint/ruff failure lines, deduplicated and capped at
/// [`VERIFY_FAILURES_CAP`].
/// The `land.base-red` event's detail: the hub's red-base card reads `failures`,
/// the test and lint names `verify_failures` picks out of the base tree's own verify
/// output, so an owner sees *which* checks main fails instead of scanning the tail.
/// `tail` stays for the full context; when the merged tree's check never ran
/// (`base` is "unknown") the tail and names come from that attempt instead.
fn base_red_detail(
    slug: &str,
    note: &str,
    base_red: bool,
    retry_at: &str,
    tail: &str,
) -> serde_json::Value {
    serde_json::json!({
        "project": slug,
        "note": note,
        "base": if base_red { "red" } else { "unknown" },
        "retry_at": retry_at,
        "failures": verify_failures(tail),
        "tail": crate::executor::tail(tail, 1500),
    })
}

pub(crate) fn verify_failures(tail: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut in_failures_block = false;
    for raw in tail.lines() {
        let line = raw.trim_end();
        let trimmed = line.trim();
        if trimmed == "failures:" {
            // cargo prints two `failures:` headers: the first opens per-test output
            // (`---- name stdout ----`), the second the bare list of names.
            in_failures_block = true;
            continue;
        }
        let mut pick: Option<String> = None;
        if in_failures_block {
            if trimmed.is_empty() {
                continue;
            }
            if line.starts_with("    ") && !trimmed.contains(' ') {
                pick = Some(trimmed.to_string());
            } else if !trimmed.starts_with("----") {
                in_failures_block = false;
            }
        }
        if pick.is_none() && trimmed.starts_with("---- ") && trimmed.ends_with(" ----") {
            let name = trimmed
                .trim_start_matches("---- ")
                .trim_end_matches(" ----")
                .trim_end_matches(" stdout")
                .trim_end_matches(" stderr");
            if !name.is_empty() {
                pick = Some(name.to_string());
            }
        }
        if pick.is_none() && VERIFY_FAILURE_RE.is_match(trimmed) {
            pick = Some(crate::util::trunc(trimmed, 200));
        }
        if let Some(p) = pick.filter(|p| !out.contains(p)) {
            out.push(p);
            if out.len() >= VERIFY_FAILURES_CAP {
                break;
            }
        }
    }
    out
}

/// The note and retry time recorded for a project whose default branch failed its own verify
/// command, when that time has not passed yet.
pub(crate) fn landing_retry_hold(s: &hive_store::Store, slug: &str, now: &str) -> Option<String> {
    let (raw, found) = s
        .meta(&format!("{LAND_RETRY_META_PREFIX}{slug}"))
        .unwrap_or_default();
    if !found || raw.is_empty() {
        return None;
    }
    let v: Value = serde_json::from_str(&raw).ok()?;
    let until = v.get("until")?.as_str()?;
    if until <= now {
        return None;
    }
    v.get("note").and_then(Value::as_str).map(str::to_string)
}

pub(crate) fn set_landing_retry(s: &hive_store::Store, slug: &str, until: &str, note: &str) {
    if let Ok(conn) = s.conn() {
        let _ = conn.execute(
            "INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            rusqlite::params![
                format!("{LAND_RETRY_META_PREFIX}{slug}"),
                serde_json::json!({"until": until, "note": note}).to_string()
            ],
        );
    }
}

pub(crate) fn clear_landing_retry(s: &hive_store::Store, slug: &str) {
    if let Ok(conn) = s.conn() {
        let _ = conn.execute(
            "DELETE FROM meta WHERE key = ?",
            [format!("{LAND_RETRY_META_PREFIX}{slug}")],
        );
    }
}

fn held_branch_key(slug: &str, branch: &str) -> String {
    format!("{LAND_HELD_META_PREFIX}{slug}:{branch}")
}

/// Whether the daemon holds `branch` until a time still ahead: for a human's
/// call (`hold_recipe_branch`, `hold_lockfile_branch`) the last look plus
/// `HELD_RECHECK_MINUTES`, for a dependency still too young
/// (`wait_for_release_age`) the day it is old enough. The daemon's passes
/// skip such a branch until then: each look was the same half-dozen git
/// commands and the same log line, fifteen seconds apart, for as long as the
/// human took. `hive land` by hand never asks.
pub(crate) fn held_branch_waits(
    s: &hive_store::Store,
    slug: &str,
    branch: &str,
    now: &str,
) -> bool {
    let (raw, found) = s.meta(&held_branch_key(slug, branch)).unwrap_or_default();
    if !found || raw.is_empty() {
        return false;
    }
    serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|v| v.get("until").and_then(Value::as_str).map(|u| u > now))
        .unwrap_or(false)
}

pub(crate) fn set_held_branch(s: &hive_store::Store, slug: &str, branch: &str, now: &str) {
    set_held_branch_until(
        s,
        slug,
        branch,
        now,
        &crate::util::plus_minutes(now, HELD_RECHECK_MINUTES as f64),
    );
}

/// Holds `branch` for the daemon's passes until `until` (`held_branch_waits`).
pub(crate) fn set_held_branch_until(
    s: &hive_store::Store,
    slug: &str,
    branch: &str,
    now: &str,
    until: &str,
) {
    if let Ok(conn) = s.conn() {
        let _ = conn.execute(
            "INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            rusqlite::params![
                held_branch_key(slug, branch),
                serde_json::json!({
                    "until": until,
                    "held_at": now,
                })
                .to_string()
            ],
        );
    }
}

pub(crate) fn clear_held_branch(s: &hive_store::Store, slug: &str, branch: &str) {
    if let Ok(conn) = s.conn() {
        let _ = conn.execute(
            "DELETE FROM meta WHERE key = ?",
            [held_branch_key(slug, branch)],
        );
    }
}

/// The path of a worktree of `root` that has `default_branch` checked out, or empty.
/// Moving a branch under a working tree would leave that tree reporting the landed
/// change as local edits, so such a landing waits instead.
fn default_branch_worktree(root: &str, default_branch: &str) -> String {
    let list = crate::util::git_timeout(
        root,
        Duration::from_secs(30),
        &["worktree", "list", "--porcelain"],
    );
    if !list.ok() {
        return String::new();
    }
    let want = format!("branch refs/heads/{default_branch}");
    let mut path = String::new();
    for line in list.stdout.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            path = p.trim().to_string();
        } else if line.trim() == want {
            return path;
        }
    }
    String::new()
}

fn checkout_state_pair(root: &str, default_branch: &str) -> (bool, bool) {
    let head = crate::util::git_timeout(
        root,
        Duration::from_secs(10),
        &["rev-parse", "--abbrev-ref", "HEAD"],
    );
    let status = crate::util::git_timeout(
        root,
        Duration::from_secs(60),
        &["status", "--porcelain", "--untracked-files=no"],
    );
    (
        head.ok() && head.stdout.trim() == default_branch,
        status.ok() && status.stdout.trim().is_empty(),
    )
}

pub(crate) fn git_failure_result(g: &crate::util::GitResult) -> String {
    if let Some(e) = &g.err {
        return e.clone();
    }
    if !g.stderr.trim().is_empty() {
        return g.stderr.trim().to_string();
    }
    if g.code == -1 {
        "git did not answer in time and was stopped".to_string()
    } else {
        format!("exit {}", g.code)
    }
}

fn query_rows_dyn(
    q: &dyn crate::util::Querier,
    query: &str,
    args: &[&dyn rusqlite::ToSql],
) -> anyhow::Result<Vec<crate::util::Row>> {
    let mut stmt = q.conn().prepare(query)?;
    let names = stmt
        .column_names()
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    let mut rows = stmt.query(args)?;
    let mut out = Vec::new();
    while let Some(rr) = rows.next()? {
        let mut r = crate::util::Row::new();
        for (i, c) in names.iter().enumerate() {
            use rusqlite::types::ValueRef::*;
            let v = match rr.get_ref(i)? {
                Null => Value::Null,
                Integer(i) => serde_json::json!(i),
                Real(f) => serde_json::json!(f),
                Text(t) => Value::String(String::from_utf8_lossy(t).to_string()),
                Blob(b) => Value::String(String::from_utf8_lossy(b).to_string()),
            };
            r.insert(c.clone(), v);
        }
        out.push(r);
    }
    Ok(out)
}

struct LandingCleanup {
    root: String,
    worktree: String,
    lock: String,
}

/// The owner's uncommitted work, auto-stashed for the length of the final
/// fast-forward. Dropped while still armed - the fast-forward failed, deferred or
/// panicked - it pops the stash so the work is back in the checkout; `pop` returns it
/// once the branch landed. It pops the entry it pushed (`id`, the stash commit) and
/// no other: a checkout can carry older stashes, and a blind `git stash pop` would
/// land one of those on the owner's tree with conflict markers.
pub(crate) struct AutoStash {
    root: String,
    armed: bool,
    since: std::time::Instant,
    id: String,
}

impl AutoStash {
    /// Stashes the checkout's uncommitted changes under `message` and arms the
    /// guard; the error is git's own words when the stash could not be pushed
    /// or the checkout is still dirty after it.
    pub(crate) fn push(root: &str, message: &str) -> Result<AutoStash, String> {
        let stash = crate::util::git_timeout(
            root,
            Duration::from_secs(60),
            &["stash", "push", "-m", message],
        );
        if !stash.ok() {
            return Err(if stash.stderr.trim().is_empty() {
                "git stash failed".to_string()
            } else {
                stash.stderr.trim().to_string()
            });
        }
        let id = crate::util::git_timeout(
            root,
            Duration::from_secs(60),
            &["rev-parse", "--verify", "refs/stash"],
        );
        let guard = AutoStash {
            root: root.to_string(),
            armed: true,
            since: std::time::Instant::now(),
            id: id.stdout.trim().to_string(),
        };
        let status = crate::util::git_timeout(
            root,
            Duration::from_secs(60),
            &["status", "--porcelain", "--untracked-files=no"],
        );
        if !(status.ok() && status.stdout.trim().is_empty()) {
            return Err("the checkout still has uncommitted changes after the stash".to_string());
        }
        Ok(guard)
    }

    /// The `stash@{n}` entry holding this landing's stash, while it is in the list.
    fn entry(&self) -> Option<String> {
        if self.id.is_empty() {
            return None;
        }
        let list = crate::util::git_timeout(
            &self.root,
            Duration::from_secs(60),
            &["stash", "list", "--format=%H"],
        );
        list.stdout
            .lines()
            .position(|hash| hash.trim() == self.id)
            .map(|n| format!("stash@{{{n}}}"))
    }

    /// Pops the stash back onto the checkout once the branch landed and disarms the
    /// guard. A pop that conflicts keeps the stash entry and puts the checkout back on
    /// the clean landed tree instead of leaving conflict markers; the returned note
    /// tells the owner where the work is instead of letting it sit unmentioned in
    /// `git stash list`.
    pub(crate) fn pop(&mut self) -> Option<String> {
        self.armed = false;
        let Some(entry) = self.entry() else {
            return Some(format!(
                "the owner's uncommitted work was stashed as {} before the fast-forward and that entry is no longer in `git stash list` of {}; nothing was popped",
                crate::util::trunc(&self.id, 12),
                self.root
            ));
        };
        let pop = crate::util::git_timeout(
            &self.root,
            Duration::from_secs(60),
            &["stash", "pop", &entry],
        );
        if pop.ok() {
            return None;
        }
        let why = crate::util::trunc(pop.stderr.trim(), 200);
        // A failed pop leaves the stash entry in place; `reset --hard` only drops the
        // half-applied, conflict-marked copy of it from the tree and index.
        let _ = crate::util::git_timeout(
            &self.root,
            Duration::from_secs(60),
            &["reset", "-q", "--hard", "HEAD"],
        );
        Some(format!(
            "the owner's uncommitted work stayed in `git stash list` because `git stash pop {entry}` conflicted with the landed commits ({why}); the checkout was reset to the landed tree, run `git stash pop {entry}` in {} to recover it",
            self.root
        ))
    }
}

/// The wait before the one retry of a `git stash pop` that failed while the
/// fast-forward did not land - long enough for a concurrent git to release
/// `index.lock`, short enough not to hold the landing pass.
const AUTO_STASH_POP_RETRY_WAIT: Duration = Duration::from_millis(500);

impl AutoStash {
    /// Pops this landing's entry back onto the checkout when the fast-forward did not
    /// land. The tree is still the one the work was stashed from, so a failed pop is
    /// almost always a transient `index.lock` race with the owner's editor or another
    /// git: it retries once after a short wait, re-locating the entry by id in case
    /// the list moved. Returns `true` once the entry is popped or was already gone
    /// (no other stash is popped in its place), `false` when both pops failed.
    fn restore(&mut self) -> bool {
        self.armed = false;
        for attempt in 0..2 {
            if attempt > 0 {
                std::thread::sleep(AUTO_STASH_POP_RETRY_WAIT);
            }
            let Some(entry) = self.entry() else {
                return true;
            };
            let pop = crate::util::git_timeout(
                &self.root,
                Duration::from_secs(60),
                &["stash", "pop", &entry],
            );
            if pop.ok() {
                return true;
            }
        }
        false
    }
}

impl Drop for AutoStash {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        // A pop that fails leaves the stash entry in place, so the work is never lost
        // either way; the landing has no note to carry the result, so the id goes to
        // stderr, which the daemon log captures.
        if !self.restore() {
            eprintln!(
                "landing auto-stash: the owner's uncommitted work stayed in `git stash list` of {} as stash commit {} because `git stash pop` failed twice; run `git stash pop` on that entry to recover it",
                self.root,
                crate::util::trunc(&self.id, 12)
            );
        }
    }
}

impl Drop for LandingCleanup {
    fn drop(&mut self) {
        // What the landing's check left running in its worktree or its
        // TMPDIR ends before either folder goes (TASK-253).
        let tmp = crate::landing_context::landing_tmp_dir(&self.worktree);
        crate::proc::kill_trees_under(&[Path::new(&self.worktree), Path::new(&tmp)]);
        crate::util::git_timeout(
            &self.root,
            Duration::from_secs(60),
            &["worktree", "remove", "--force", &self.worktree],
        );
        crate::util::git_timeout(&self.root, Duration::from_secs(30), &["worktree", "prune"]);
        let _ = std::fs::remove_dir_all(crate::landing_context::landing_tmp_dir(&self.worktree));
        let _ = std::fs::remove_file(&self.lock);
    }
}

#[cfg(test)]
mod tests {
    /// The owner's paths are closed to an agent's branch whichever prefix
    /// it carries: `hive/`, or `pulse/` for one made before the rename.
    /// The owner's own branch may change them, and the project folder's
    /// older name is among them.
    #[test]
    fn owner_paths_are_refused_on_an_agents_branch_under_either_prefix() {
        let files = || {
            vec![
                ".github/dependabot.yml".to_string(),
                ".hive/agents/reviewer.md".to_string(),
                ".pulse/agents/reviewer.md".to_string(),
                ".pulse/automations/check.sh".to_string(),
                "src/lib.rs".to_string(),
            ]
        };
        let closed = vec![
            ".github/dependabot.yml".to_string(),
            ".hive/agents/reviewer.md".to_string(),
            ".pulse/agents/reviewer.md".to_string(),
        ];
        for branch in [
            "hive/aurora/job-1",
            "pulse/aurora/job-1",
            "pulse/task-TASK-116",
        ] {
            assert_eq!(
                super::refused_paths(files(), branch.into()),
                closed,
                "{branch}"
            );
        }
        for branch in ["main", "feature/x", "pulsed/x"] {
            assert!(
                super::refused_paths(files(), branch.into()).is_empty(),
                "{branch}"
            );
        }
    }

    #[test]
    fn base_red_detail_names_the_failing_tests_beside_the_tail() {
        let tail = "running 2 tests\ntest a::ok ... ok\ntest land::tests::x ... FAILED\n\nfailures:\n    land::tests::x\n\ntest result: FAILED. 1 passed; 1 failed\n";
        let d = super::base_red_detail(
            "proj",
            "main itself fails",
            true,
            "2026-01-01T00:10:00Z",
            tail,
        );
        assert_eq!(d["base"], "red");
        assert_eq!(d["project"], "proj");
        assert_eq!(d["retry_at"], "2026-01-01T00:10:00Z");
        assert_eq!(
            d["failures"],
            serde_json::json!(["test land::tests::x ... FAILED", "land::tests::x"])
        );
        assert_eq!(d["tail"], tail);
        // An unknown base (the merged check never ran) still carries an array, maybe empty.
        let u = super::base_red_detail("proj", "n", false, "t", "sh: cargo: not found\n");
        assert_eq!(u["base"], "unknown");
        assert!(u["failures"].is_array());
    }

    #[test]
    fn verify_failures_names_cargo_tests_lints_and_pytest_lines() {
        let cargo = "running 3 tests\ntest a::ok ... ok\ntest land::tests::requeue_keeps_patch ... FAILED\n\nfailures:\n\n---- land::tests::requeue_keeps_patch stdout ----\nassertion failed\n\nfailures:\n    land::tests::requeue_keeps_patch\n    brief::tests::other\n\ntest result: FAILED. 1 passed; 2 failed\nerror: test failed, to rerun pass `-p hive-runner --lib`\n";
        let got = super::verify_failures(cargo);
        assert_eq!(
            got,
            vec![
                "test land::tests::requeue_keeps_patch ... FAILED".to_string(),
                "land::tests::requeue_keeps_patch".to_string(),
                "brief::tests::other".to_string(),
                "error: test failed, to rerun pass `-p hive-runner --lib`".to_string(),
            ]
        );
        let clippy = "warning: x\nerror[E0308]: mismatched types\n --> src/a.rs:1:1\nerror: could not compile `x`\n";
        let got = super::verify_failures(clippy);
        assert_eq!(got[0], "error[E0308]: mismatched types");
        // A red main whose tests panic names the panicking test and its panic line,
        // so the fix brief leads with the failure instead of the last compile lines.
        let panic = "running 2 tests\ntest a::ok ... ok\ntest brief::tests::render ... FAILED\n\nfailures:\n\n---- brief::tests::render stdout ----\n\nthread 'brief::tests::render' panicked at crates/hive-runner/src/brief.rs:81:9:\nassertion `left == right` failed\n  left: \"red\"\n right: \"green\"\nnote: run with `RUST_BACKTRACE=1` environment variable\n\n\nfailures:\n    brief::tests::render\n\ntest result: FAILED. 1 passed; 1 failed\n";
        let got = super::verify_failures(panic);
        assert!(
            got.contains(&"brief::tests::render".to_string()),
            "names the test: {got:?}"
        );
        assert!(
            got.contains(
                &"thread 'brief::tests::render' panicked at crates/hive-runner/src/brief.rs:81:9:"
                    .to_string()
            ),
            "keeps the panic line: {got:?}"
        );
        let misc = "FAILED tests/test_a.py::test_b - AssertionError\nsrc/a.py:3:1: E501 line too long\n  12:4  error  'x' is defined but never used  no-unused-vars\nall good\n";
        let got = super::verify_failures(misc);
        assert_eq!(got.len(), 3);
        assert!(got[1].starts_with("src/a.py:3:1: E501"));
        assert!(super::verify_failures("ok\nall passed\n").is_empty());
        let many: String = (0..40).map(|i| format!("test t{i} ... FAILED\n")).collect();
        assert_eq!(
            super::verify_failures(&many).len(),
            super::VERIFY_FAILURES_CAP
        );
    }

    #[test]
    fn verify_tail_keeps_the_failure_lines_cargo_buries_under_its_command_echo() {
        // A test binary that died: cargo names the failure, then echoes the whole
        // rustc invocation (thousands of characters), then says the test exited
        // abnormally. Only the last 4000 characters are kept, so without the
        // squeeze the failure line is gone and `failures` is empty.
        let args: String = (0..400)
            .map(|i| format!(" --extern dep{i}=/home/x/target/debug/deps/libdep{i}.rlib"))
            .collect();
        assert!(args.len() > 8000);
        let stderr = format!(
            "   Compiling hive-runner v0.1.0\nerror: test failed, to rerun pass `-p hive-runner --lib`\n\nCaused by:\n  process didn't exit successfully: `/home/x/.rustup/bin/rustc --crate-name hive_runner{args}` (exit status: 1)\nnote: test exited abnormally; to see the full output pass --no-capture to the harness.\nhive: verification ran 1457s after waiting 0s for the lock\n"
        );
        let stdout =
            "running 3 tests\ntest a::ok ... ok\ntest land::tests::requeue_keeps_patch ... ok\n";
        let tail = super::verify_tail(stdout, &stderr);
        assert!(tail.len() < 1000, "squeezed: {}", tail.len());
        assert!(
            tail.contains(
                "process didn't exit successfully: `/home/x/.rustup/bin/rustc …` (exit status: 1)"
            ),
            "{tail}"
        );
        assert!(tail.contains("test exited abnormally"), "{tail}");
        assert!(tail.starts_with("running 3 tests\n"), "{tail}");
        // Short quoted spans are messages, not echoes, and stay whole.
        assert!(
            tail.contains("to rerun pass `-p hive-runner --lib`"),
            "{tail}"
        );
        assert_eq!(
            super::verify_failures(&tail),
            vec!["error: test failed, to rerun pass `-p hive-runner --lib`".to_string()]
        );
        // Without a closing backtick nothing is squeezed and nothing is lost.
        assert_eq!(
            super::squeeze_command_echoes("a `b\nc` d `e`"),
            "a `b\nc` d `e`"
        );
    }

    #[test]
    fn a_failed_verify_keeps_the_whole_output_next_to_the_patch_and_names_the_failures() {
        let dir = tempfile::tempdir().unwrap();
        let patch = dir.path().join("hive__chat-x.patch").display().to_string();
        let log = super::save_verify_log(&patch, "cargo test", "out\n", "error: boom\n");
        assert_eq!(
            log,
            dir.path()
                .join("hive__chat-x.verify.log")
                .display()
                .to_string()
        );
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "$ cargo test\n\n--- stdout ---\nout\n\n--- stderr ---\nerror: boom\n"
        );
        assert_eq!(super::save_verify_log("", "cargo test", "", ""), "");
        assert_eq!(super::failures_phrase(&[]), "");
        let five: Vec<String> = (1..=5).map(|i| format!("test t{i} ... FAILED")).collect();
        assert_eq!(
            super::failures_phrase(&five),
            " (failed: test t1 ... FAILED, test t2 ... FAILED, test t3 ... FAILED +2 more)"
        );
    }

    use crate::test_helpers;
    use crate::test_helpers::*;
    use crate::test_helpers_completion::{
        completion_worker_command, new_completion_job, run_completion,
    };
    use crate::test_helpers_daemon::{exec1, job_row, must_rows, ref_of, set_setting};

    /// TASK-182: a refused landing keeps the agent's commits on
    /// `<branch>-refused` beside the patch, and the job's result names it.
    /// Before, the branch went and the commits lived only in the patch. The
    /// kept branch is kept work: no later landing builds on it unanswered.
    #[test]
    fn a_refused_landing_keeps_the_commits_on_a_refused_branch() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (project, root) = crate::test_helpers::new_repo(&s);
        let (job, _) = crate::jobs::add_job(
            &s,
            "proj".into(),
            "task".into(),
            "owner path".into(),
            "edit the constitution".into(),
            1,
            0,
            "test".into(),
            crate::util::HUMAN_AGENT.into(),
            false,
        )
        .unwrap();
        let branch = format!("hive/aurora/{}", job.str("id"));
        exec1(
            &s,
            "UPDATE jobs SET status = 'done', branch = ? WHERE id = ?",
            &[&branch, &job.str("id")],
        );
        let dir = std::path::Path::new(&root);
        run(&root, &["git", "switch", "-q", "-c", &branch]);
        std::fs::create_dir_all(dir.join("docs/evolution")).unwrap();
        std::fs::write(dir.join("docs/evolution/constitution.md"), "changed\n").unwrap();
        run(&root, &["git", "add", "docs/evolution/constitution.md"]);
        run(&root, &["git", "commit", "-q", "-m", "owner path"]);
        let tip = ref_of(&root, &format!("refs/heads/{branch}"));
        run(&root, &["git", "switch", "-q", "main"]);

        let (state, note) = super::land_branch(
            &s,
            project,
            branch.clone(),
            "daemon".into(),
            TEST_NOW.into(),
            super::LandOpts {
                job: job_row(&s, &job.str("id")),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(state, "refused", "{note}");
        let kept = super::refused_work_branch(&branch);
        assert_eq!(kept, format!("{branch}-refused"));
        assert_eq!(ref_of(&root, &format!("refs/heads/{kept}")), tip, "{note}");
        assert!(
            !crate::unchecked::branch_exists(&root, &branch),
            "the refused branch itself goes: {note}"
        );
        assert!(
            note.contains(&format!("commits kept on branch {kept}")),
            "{note}"
        );
        let j = job_row(&s, &job.str("id"));
        assert_eq!(j.str("status"), "failed", "{j:?}");
        assert!(
            j.str("result")
                .contains(&format!("commits kept on branch {kept}")),
            "{j:?}"
        );
        assert!(crate::keys::is_kept_work_ref(&format!("refs/heads/{kept}")));
    }

    /// Review of PR 299 item 3: a second kept run of the same job moves the
    /// job's `-failed` branch to its own commits, and its patch with it.
    /// Before, an existing branch skipped the fetch, so the next brief
    /// started from the older run's work. A fetch that fails leaves the
    /// branch as it was and says nothing is kept.
    #[test]
    fn a_second_kept_run_updates_the_jobs_failed_branch() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("proj");
        std::fs::create_dir_all(&root).unwrap();
        run(&root, &["git", "init", "-q", "-b", "main"]);
        run(
            &root,
            &["git", "commit", "-q", "--allow-empty", "-m", "base"],
        );
        let base = run(&root, &["git", "rev-parse", "HEAD"]).trim().to_string();
        let root_s = root.display().to_string();
        let home_s = home.path().display().to_string();
        let commit = |msg: &str| {
            run(&root, &["git", "commit", "-q", "--allow-empty", "-m", msg]);
            let sha = run(&root, &["git", "rev-parse", "HEAD"]).trim().to_string();
            run(&root, &["git", "reset", "-q", "--hard", &base]);
            sha
        };
        let first = commit("first run");
        let second = commit("second run");
        let branch = super::failed_work_branch("aurora", "job-1");
        let keep = |sha: &str, ok: bool| {
            super::keep_failed_work(
                &root_s,
                |dst| ok && crate::util::git(&root_s, &["update-ref", dst, sha]).ok(),
                &base,
                &branch,
                &home_s,
                "proj",
            )
        };
        let tip = || {
            run(&root, &["git", "rev-parse", &branch])
                .trim()
                .to_string()
        };
        assert!(keep(&first, true).contains(&branch));
        assert_eq!(tip(), first);
        let said = keep(&second, true);
        assert!(said.contains(&branch), "{said}");
        assert_eq!(tip(), second, "the second kept run left the older work");
        let (_, patch) = said.split_once(" and in ").expect("a patch");
        let text = std::fs::read_to_string(patch.trim()).unwrap();
        assert!(
            text.contains("second run") && !text.contains("first run"),
            "{text}"
        );
        assert_eq!(keep(&first, false), "", "a failed fetch keeps nothing");
        assert_eq!(tip(), second, "a failed fetch moved the branch");
    }

    #[test]
    fn landing_cleanup_removes_the_worktrees_tmpdir() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("proj");
        std::fs::create_dir_all(&root).unwrap();
        run(&root, &["git", "init", "-q"]);
        let worktree = home.path().join("work").join("land-proj-7");
        let tmp = std::path::PathBuf::from(crate::landing_context::landing_tmp_dir(
            &worktree.display().to_string(),
        ));
        std::fs::create_dir_all(tmp.join(".tmpAb12Cd")).unwrap();
        std::fs::write(tmp.join(".tmpAb12Cd").join("blob"), b"x").unwrap();
        let lock = home.path().join("hive-land.lock");
        std::fs::write(&lock, b"").unwrap();
        drop(super::LandingCleanup {
            root: root.display().to_string(),
            worktree: worktree.display().to_string(),
            lock: lock.display().to_string(),
        });
        assert!(!tmp.exists(), "the landing's TMPDIR goes with the worktree");
        assert!(!lock.exists());
    }

    #[test]
    fn landing_lock_of_a_holder_that_is_gone_goes_at_once() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("proj");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        let lock = root.join(".git").join("hive-land.lock");
        // Fresh by age, so only the pid can free it; 99999999 runs nowhere.
        std::fs::write(&lock, b"99999999 2026-11-04T06:42:01Z hive/x\n").unwrap();
        let taken = super::landing_lock(
            root.display().to_string(),
            "2026-11-04T06:49:00Z".into(),
            "hive/y",
        );
        assert_eq!(taken, lock.display().to_string());
        let text = std::fs::read_to_string(&lock).unwrap();
        assert_eq!(
            text.trim(),
            format!("{} 2026-11-04T06:49:00Z hive/y", std::process::id())
        );
    }

    #[test]
    fn landing_lock_of_a_live_holder_stays_while_fresh() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("proj");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        let lock = root.join(".git").join("hive-land.lock");
        // Our own pid is a holder that is still running.
        let held = format!("{} 2026-11-04T06:42:01Z hive/x\n", std::process::id());
        std::fs::write(&lock, &held).unwrap();
        let taken = super::landing_lock(
            root.display().to_string(),
            "2026-11-04T06:49:00Z".into(),
            "hive/y",
        );
        assert_eq!(taken, "");
        assert_eq!(std::fs::read_to_string(&lock).unwrap(), held);
        // A lock with no pid in it leaves the age rule alone to decide.
        std::fs::write(&lock, b"").unwrap();
        assert!(!super::landing_lock_abandoned(&lock));
    }

    #[test]
    fn result_post_failure_warning_names_landing_and_cause() {
        let err = anyhow::anyhow!("board unavailable").context("create_post");
        let line = super::result_post_failed_warning(
            "hive/worker/1",
            "main",
            "0123456789abcdef0123",
            &err,
        );
        assert!(line.contains("hive/worker/1"), "{line}");
        assert!(line.contains("`main`"), "{line}");
        assert!(line.contains("0123456789ab"), "{line}");
        assert!(line.contains("create_post: board unavailable"), "{line}");
        assert!(line.contains("result post could not be written"), "{line}");
    }

    #[test]
    fn completion_pending_waits_for_controller() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        for kind in ["task", "experiment"] {
            let (s, job, project, agent) = new_completion_job(kind);
            let mut branch = format!("hive/{agent}/{}", job.str("id"));
            if kind == "experiment" {
                branch = "evolve/completion-fixture".into();
            }
            exec1(
                &s,
                "INSERT INTO runs (id, job_id, agent, project, started_at, status) VALUES ('run-completion', ?, ?, 'proj', ?, 'running')",
                &[&job.str("id"), &agent, &TEST_NOW],
            );
            crate::jobs::finish_job(
                &s,
                job.str("id"),
                agent.clone(),
                "done".into(),
                "worker finished before collection".into(),
                branch.clone(),
                -1,
            )
            .unwrap();
            assert!(
                super::pending_landings(&s.conn().unwrap(), "proj").is_empty(),
                "{kind} worker-reported done became eligible"
            );
            if kind == "task" {
                let got = super::land_pending(&s, project, "daemon", TEST_NOW, true, 0, true);
                assert!(got.is_empty(), "active controller reached landing: {got:?}");
                assert_eq!(
                    count(
                        &s,
                        "SELECT COUNT(*) AS n FROM events WHERE action = 'land.missing'",
                        &[]
                    ),
                    0
                );
                assert_eq!(job_row(&s, &job.str("id")).str("branch"), branch);
            }
        }
    }

    #[test]
    fn held_recipe_branch_waits_quietly_until_the_recheck() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (project, root) = crate::test_helpers::new_repo(&s);
        join(&s, "aurora");
        set_setting(&s, "landing", "agents");
        let branch = "hive/aurora/recipe-alone";
        run(&root, &["git", "switch", "-q", "-c", branch]);
        let recipe = std::path::Path::new(&root).join(crate::recipe::RECIPE_PATH);
        std::fs::create_dir_all(recipe.parent().unwrap()).unwrap();
        std::fs::write(
            &recipe,
            crate::test_helpers::recipe_with(Some(&["git"]), None, None, None, ""),
        )
        .unwrap();
        run(&root, &["git", "add", crate::recipe::RECIPE_PATH]);
        run(&root, &["git", "commit", "-q", "-m", "recipe alone"]);
        run(&root, &["git", "switch", "-q", "main"]);
        let (job, _) = crate::jobs::add_job(
            &s,
            "proj".into(),
            "task".into(),
            "recipe".into(),
            "b".into(),
            1,
            30,
            String::new(),
            "aurora".into(),
            true,
        )
        .unwrap();
        exec1(
            &s,
            "UPDATE jobs SET status = 'done', finished_at = ?, branch = ? WHERE id = ?",
            &[&TEST_NOW, &branch, &job.str("id")],
        );
        let slug = project.str("slug");

        // The first pass holds the branch and says so once.
        let first = super::land_pending(&s, project.clone(), "daemon", TEST_NOW, false, 0, false);
        assert_eq!(first.len(), 1, "{first:?}");
        assert_eq!(first[0].state, "held", "{}", first[0].note);
        assert!(super::held_branch_waits(&s, &slug, branch, TEST_NOW));
        // The branch is still pending for everyone who asks, and `hive land`
        // by hand still looks at it.
        assert_eq!(super::pending_landings(&s.conn().unwrap(), &slug).len(), 1);
        let by_hand = super::land_pending(&s, project.clone(), "daemon", TEST_NOW, false, 0, true);
        assert_eq!(by_hand.len(), 1, "{by_hand:?}");
        assert_eq!(by_hand[0].state, "held");

        // The daemon's next passes skip it until the recheck comes round.
        let soon = crate::util::plus_minutes(TEST_NOW, 15);
        let quiet = super::land_pending(&s, project.clone(), "daemon", &soon, false, 0, false);
        assert!(quiet.is_empty(), "{quiet:?}");
        let later = crate::util::plus_minutes(TEST_NOW, super::HELD_RECHECK_MINUTES as f64 + 1.0);
        assert!(!super::held_branch_waits(&s, &slug, branch, &later));
        let again = super::land_pending(&s, project.clone(), "daemon", &later, false, 0, false);
        assert_eq!(again.len(), 1, "{again:?}");
        assert_eq!(again[0].state, "held");
        assert!(super::held_branch_waits(&s, &slug, branch, &later));
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM posts WHERE kind = 'question' AND area = 'runner' AND thread = 'environment'",
                &[],
            ),
            1,
            "one owner question for the branch, however often it is held"
        );

        // Once the branch is gone the pass forgets the hold with the job's branch.
        run(&root, &["git", "branch", "-D", branch]);
        let gone = crate::util::plus_minutes(&later, super::HELD_RECHECK_MINUTES as f64 + 1.0);
        let missing = super::land_pending(&s, project, "daemon", &gone, false, 0, false);
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert_eq!(missing[0].state, "missing");
        assert!(!super::held_branch_waits(&s, &slug, branch, TEST_NOW));
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM meta WHERE key LIKE 'landing-held:%'",
                &[]
            ),
            0
        );
    }

    /// A branch whose landing waits the same landing-retry four times (here
    /// the default branch fails the check itself) is held: said once with
    /// the count, listed in `hive status`, and not retried on the next waits
    /// until the branch moves.
    #[test]
    fn landing_repeat_hold_stops_retrying_a_branch_that_fails_the_same_way() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (mut project, root) = crate::test_helpers::new_repo(&s);
        join(&s, "aurora");
        set_setting(&s, "landing", "agents");
        let verify_cmd = "sh -c 'exit 9'";
        project.insert("verify_cmd", serde_json::json!(verify_cmd));
        exec1(
            &s,
            "UPDATE projects SET verify_cmd = ? WHERE slug = 'proj'",
            &[&verify_cmd],
        );
        let branch = "hive/aurora/red-base";
        run(&root, &["git", "switch", "-q", "-c", branch]);
        std::fs::write(std::path::Path::new(&root).join("red.txt"), "red\n").unwrap();
        run(&root, &["git", "add", "red.txt"]);
        run(&root, &["git", "commit", "-q", "-m", "red"]);
        run(&root, &["git", "switch", "-q", "main"]);
        let (job, _) = crate::jobs::add_job(
            &s,
            "proj".into(),
            "task".into(),
            "red".into(),
            "b".into(),
            1,
            30,
            String::new(),
            "aurora".into(),
            true,
        )
        .unwrap();
        exec1(
            &s,
            "UPDATE jobs SET status = 'done', finished_at = ?, branch = ? WHERE id = ?",
            &[&TEST_NOW, &branch, &job.str("id")],
        );
        let held_events = || {
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'repeat.held' AND subject = ?",
                &[&branch],
            )
        };
        // Each pass comes after the last retry wait has passed.
        let at = |n: i32| crate::util::plus_minutes(TEST_NOW, (n * 11) as f64);
        for n in 0..3 {
            let got = super::land_pending(&s, project.clone(), "daemon", at(n), true, 0, false);
            assert_eq!(got.len(), 1, "try {}: {got:?}", n + 1);
            assert_eq!(got[0].state, "deferred", "try {}: {}", n + 1, got[0].note);
        }
        assert_eq!(held_events(), 0);
        // The fourth identical failure holds the branch, said once.
        let fourth = super::land_pending(&s, project.clone(), "daemon", at(3), true, 0, false);
        assert_eq!(fourth.len(), 1, "{fourth:?}");
        assert_eq!(fourth[0].state, "held", "{}", fourth[0].note);
        assert!(
            fourth[0].note.contains("failed 4 times the same way")
                && fourth[0]
                    .note
                    .contains("not tried again until it or main moves"),
            "{}",
            fourth[0].note
        );
        assert_eq!(held_events(), 1);
        let status = crate::repeat_hold::status_lines(&s);
        assert_eq!(status.len(), 1, "{status:?}");
        assert!(
            status[0].starts_with(&format!("proj landing {branch} held since")),
            "{status:?}"
        );
        // The next passes, after the wait, do not try it again.
        for n in 4..6 {
            let quiet = super::land_pending(&s, project.clone(), "daemon", at(n), true, 0, false);
            assert!(quiet.is_empty(), "{quiet:?}");
        }
        assert_eq!(held_events(), 1);
        assert_eq!(job_row(&s, &job.str("id")).str("branch"), branch);
        // A new commit on the branch is a new input: tried again.
        run(&root, &["git", "switch", "-q", branch]);
        run(
            &root,
            &["git", "commit", "-q", "--allow-empty", "-m", "again"],
        );
        run(&root, &["git", "switch", "-q", "main"]);
        let again = super::land_pending(&s, project.clone(), "daemon", at(6), true, 0, false);
        assert_eq!(again.len(), 1, "{again:?}");
        assert_eq!(again[0].state, "deferred", "{}", again[0].note);
        assert_eq!(held_events(), 1);
    }

    /// A dependency bump the release-age rule cannot judge - here a
    /// `bun.lock`, whose pins this landing does not read - waits for a
    /// human as every lockfile branch once did.
    #[test]
    fn lockfile_branch_waits_for_a_human() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (project, root) = crate::test_helpers::new_repo(&s);
        join(&s, "aurora");
        set_setting(&s, "landing", "agents");
        let branch = "hive/aurora/bump-next";
        run(&root, &["git", "switch", "-q", "-c", branch]);
        // A branch that bumps a dependency changes both the manifest and the
        // lockfile; main's lockfile is restored over the merge and setup can
        // never pass for it.
        let pkg = std::path::Path::new(&root).join("package.json");
        std::fs::write(&pkg, "{\"dependencies\":{\"next\":\"16.4.3\"}}\n").unwrap();
        let lock = std::path::Path::new(&root).join("bun.lock");
        std::fs::write(&lock, "{\"lockfileVersion\": 1}\n").unwrap();
        run(&root, &["git", "add", "package.json", "bun.lock"]);
        run(&root, &["git", "commit", "-q", "-m", "bump next"]);
        run(&root, &["git", "switch", "-q", "main"]);
        let (job, _) = crate::jobs::add_job(
            &s,
            "proj".into(),
            "task".into(),
            "bump".into(),
            "b".into(),
            1,
            30,
            String::new(),
            "aurora".into(),
            true,
        )
        .unwrap();
        exec1(
            &s,
            "UPDATE jobs SET status = 'done', finished_at = ?, branch = ? WHERE id = ?",
            &[&TEST_NOW, &branch, &job.str("id")],
        );
        let slug = project.str("slug");

        // The first pass holds the branch for a human landing.
        let first = super::land_pending(&s, project.clone(), "daemon", TEST_NOW, false, 0, false);
        assert_eq!(first.len(), 1, "{first:?}");
        assert_eq!(first[0].state, "held", "{}", first[0].note);
        assert!(
            first[0].note.contains("changes the lockfile"),
            "{}",
            first[0].note
        );
        assert!(
            first[0]
                .note
                .contains("bun.lock on hive/aurora/bump-next is not a lockfile this landing reads"),
            "{}",
            first[0].note
        );
        assert!(super::held_branch_waits(&s, &slug, branch, TEST_NOW));
        let held = must_rows(
            &s,
            "SELECT detail FROM events WHERE action = 'land.held'",
            &[],
        );
        assert_eq!(held.len(), 1, "{held:?}");
        let detail: serde_json::Value = serde_json::from_str(&held[0].str("detail")).unwrap();
        assert_eq!(detail["reason"], "lockfile");
        assert_eq!(detail["why"], "unknown");
        assert_eq!(detail["lockfiles"], serde_json::json!(["bun.lock"]));
        // The daemon's next passes skip it until the recheck comes round.
        let soon = crate::util::plus_minutes(TEST_NOW, 15);
        let quiet = super::land_pending(&s, project.clone(), "daemon", &soon, false, 0, false);
        assert!(quiet.is_empty(), "{quiet:?}");
        // A lockfile branch never posts to the environment thread.
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM posts WHERE kind = 'question' AND area = 'runner' AND thread = 'environment'",
                &[],
            ),
            0,
            "no owner question for a lockfile hold"
        );
    }

    /// The daemon's landing pass names no run in `LandOpts`; a job branch
    /// forked before main was squashed to a new root still replays from its
    /// job's last run base instead of conflicting on every file.
    #[test]
    fn daemon_landing_replays_a_job_branch_forked_before_main_was_squashed() {
        let _serial = crate::test_helpers::serial();
        let s = test_helpers::new_store();
        let (project, root) = crate::test_helpers::new_repo(&s);
        let fork = run(&root, &["git", "rev-parse", "main"]).trim().to_string();
        let branch = "hive/aurora/job-squashed-daemon";
        run(&root, &["git", "switch", "-q", "-c", branch]);
        std::fs::write(std::path::Path::new(&root).join("job.txt"), "job\n").unwrap();
        run(&root, &["git", "add", "job.txt"]);
        run(&root, &["git", "commit", "-q", "-m", "job change"]);
        run(&root, &["git", "switch", "-q", "main"]);
        // The owner squashes main to a new root commit after the job's run forked.
        std::fs::write(std::path::Path::new(&root).join("squash.txt"), "squash\n").unwrap();
        run(&root, &["git", "add", "squash.txt"]);
        let tree = run(&root, &["git", "write-tree"]).trim().to_string();
        let squashed = run(&root, &["git", "commit-tree", &tree, "-m", "Squash"])
            .trim()
            .to_string();
        run(&root, &["git", "reset", "-q", "--hard", &squashed]);
        let (job, _) = crate::jobs::add_job(
            &s,
            "proj".into(),
            "task".into(),
            "add job.txt".into(),
            "add job.txt".into(),
            1,
            0,
            "test".into(),
            crate::util::HUMAN_AGENT.into(),
            false,
        )
        .expect("add job");
        exec1(
            &s,
            "UPDATE jobs SET status = 'done', branch = ?, finished_at = ? WHERE id = ?",
            &[&branch, &TEST_NOW, &job.str("id")],
        );
        exec1(
            &s,
            "INSERT INTO runs (id, job_id, agent, project, started_at, finished_at, status, base) VALUES ('run-squashed-daemon', ?, 'aurora', 'proj', ?, ?, 'done', ?)",
            &[&job.str("id"), &TEST_NOW, &TEST_NOW, &fork],
        );

        let lr = super::land_job_context(
            &hive_bus::CancellationToken::new(),
            &s,
            &project,
            &job_row(&s, &job.str("id")),
            "daemon",
            TEST_NOW,
            false,
        );
        assert_eq!(lr.state, "landed", "{}", lr.note);
        assert!(
            lr.note.contains("replayed from its run base"),
            "{}",
            lr.note
        );
        assert_eq!(run(&root, &["git", "show", "main:job.txt"]), "job\n");
        assert_eq!(run(&root, &["git", "show", "main:squash.txt"]), "squash\n");
        let reachable = std::process::Command::new("git")
            .args(["-C", &root, "merge-base", "--is-ancestor", &fork, "main"])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .status()
            .unwrap()
            .success();
        assert!(!reachable, "the squashed-away history came back into main");
    }

    /// The hold's own command, `hive land --branch`, runs the check with the
    /// branch's lockfile and manifest in place; restoring main's (none here)
    /// would delete both and the landing would defer like the daemon's did.
    #[test]
    fn lockfile_branch_landed_by_hand_keeps_its_lockfile_for_the_check() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (mut project, root) = crate::test_helpers::new_repo(&s);
        let verify_cmd = "sh -c 'test -f package-lock.json && grep -q 16.4.3 package.json'";
        project.insert("verify_cmd", serde_json::json!(verify_cmd));
        exec1(
            &s,
            "UPDATE projects SET verify_cmd = ? WHERE slug = 'proj'",
            &[&verify_cmd],
        );
        let branch = "hive/aurora/bump-next-by-hand";
        run(&root, &["git", "switch", "-q", "-c", branch]);
        let pkg = std::path::Path::new(&root).join("package.json");
        std::fs::write(&pkg, "{\"dependencies\":{\"next\":\"16.4.3\"}}\n").unwrap();
        // No `packages` map: a lockfile the rule cannot read, so the daemon holds it.
        let lock = std::path::Path::new(&root).join("package-lock.json");
        std::fs::write(&lock, "{\"lockfileVersion\":3}\n").unwrap();
        run(&root, &["git", "add", "package.json", "package-lock.json"]);
        run(&root, &["git", "commit", "-q", "-m", "bump next"]);
        run(&root, &["git", "switch", "-q", "main"]);

        let daemon = super::land_branch(
            &s,
            project.clone(),
            branch.into(),
            "daemon".into(),
            TEST_NOW.into(),
            super::LandOpts {
                verify: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(daemon.0, "held", "{}", daemon.1);
        assert!(daemon.1.contains("changes the lockfile"), "{}", daemon.1);

        let (state, note) = super::land_branch(
            &s,
            project,
            branch.into(),
            crate::util::HUMAN_AGENT.into(),
            TEST_NOW.into(),
            super::LandOpts {
                verify: true,
                by_hand: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(state, "landed", "{note}");
        let landed = run(&root, &["git", "show", "main:package-lock.json"]);
        assert!(landed.contains("lockfileVersion"), "{landed}");
        // The human's landing still records what the rule said.
        let recorded = must_rows(
            &s,
            "SELECT detail FROM events WHERE action = 'land.release-age'",
            &[],
        );
        assert_eq!(recorded.len(), 1, "{recorded:?}");
        let detail: serde_json::Value = serde_json::from_str(&recorded[0].str("detail")).unwrap();
        assert_eq!(detail["verdict"], "unknown");
        assert_eq!(
            detail["lockfiles"],
            serde_json::json!(["package-lock.json"])
        );
    }

    /// A `package-lock.json` (v3) that pins `next` at `version`.
    fn npm_lock(version: &str) -> String {
        format!(
            "{{\"name\":\"x\",\"lockfileVersion\":3,\"packages\":{{\"\":{{\"name\":\"x\",\"version\":\"1.0.0\"}},\"node_modules/next\":{{\"version\":\"{version}\"}}}}}}\n"
        )
    }

    /// npm as the release-age tests see it from TEST_NOW (2026-09-06): 16.4.1
    /// is seventeen days old, 16.4.2 one day, 17.0.0 another major.
    fn next_registry() -> crate::release_age::MapRegistry {
        crate::release_age::MapRegistry::default().with(
            crate::release_age::Ecosystem::Npm,
            "next",
            &[
                ("16.3.8", "2026-08-01T10:00:00Z"),
                ("16.4.1", "2026-08-20T10:00:00Z"),
                ("16.4.2", "2026-09-05T10:00:00Z"),
                ("17.0.0", "2026-08-15T10:00:00Z"),
            ],
        )
    }

    /// main pins next 16.3.8 in `package.json` and `package-lock.json`, with a
    /// recipe whose setup is empty so the landing's worktree needs no `npm ci`;
    /// `branch` moves the manifest to `version` and writes `lock_text` to
    /// `lockfile`, and a done job of aurora's waits to land it. The project's
    /// check asserts the branch's files are the ones checked.
    fn bump_next_fixture(
        s: &hive_store::Store,
        project: &mut crate::util::Row,
        root: &str,
        branch: &str,
        version: &str,
        lockfile: &str,
        lock_text: &str,
    ) -> crate::util::Row {
        let verify_cmd =
            format!("sh -c 'grep -q {version} package.json && grep -q {version} {lockfile}'");
        project.insert("verify_cmd", serde_json::json!(verify_cmd));
        exec1(
            s,
            "UPDATE projects SET verify_cmd = ? WHERE slug = 'proj'",
            &[&verify_cmd],
        );
        let dir = std::path::Path::new(root);
        let recipe = dir.join(crate::recipe::RECIPE_PATH);
        std::fs::create_dir_all(recipe.parent().unwrap()).unwrap();
        std::fs::write(&recipe, "---\nrecipe: 1\nsetup: []\n---\n").unwrap();
        std::fs::write(
            dir.join("package.json"),
            "{\"dependencies\":{\"next\":\"16.3.8\"}}\n",
        )
        .unwrap();
        std::fs::write(dir.join("package-lock.json"), npm_lock("16.3.8")).unwrap();
        run(root, &["git", "add", "-A"]);
        run(root, &["git", "commit", "-q", "-m", "pin next 16.3.8"]);
        run(root, &["git", "switch", "-q", "-c", branch]);
        std::fs::write(
            dir.join("package.json"),
            format!("{{\"dependencies\":{{\"next\":\"{version}\"}}}}\n"),
        )
        .unwrap();
        std::fs::write(dir.join(lockfile), lock_text).unwrap();
        run(root, &["git", "add", "-A"]);
        run(root, &["git", "commit", "-q", "-m", "bump next"]);
        run(root, &["git", "switch", "-q", "main"]);
        join(s, "aurora");
        set_setting(s, "landing", "agents");
        let (job, _) = crate::jobs::add_job(
            s,
            "proj".into(),
            "task".into(),
            "bump next".into(),
            "b".into(),
            1,
            30,
            String::new(),
            "aurora".into(),
            true,
        )
        .unwrap();
        exec1(
            s,
            "UPDATE jobs SET status = 'done', finished_at = ?, branch = ? WHERE id = ?",
            &[&TEST_NOW, &branch, &job.str("id")],
        );
        job
    }

    fn event_details(s: &hive_store::Store, action: &str) -> Vec<serde_json::Value> {
        must_rows(
            s,
            "SELECT detail FROM events WHERE action = ? ORDER BY seq",
            &[&action],
        )
        .iter()
        .map(|r| serde_json::from_str(&r.str("detail")).unwrap())
        .collect()
    }

    /// The daemon lands a dependency bump whose every new version is at least
    /// `dependencies.min_release_age_days` old, the branch's lockfile and
    /// manifest in place for the check, and records what it adopted.
    #[test]
    fn lockfile_branch_lands_when_every_new_version_is_old_enough() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (mut project, root) = crate::test_helpers::new_repo(&s);
        let branch = "hive/aurora/bump-next-aged";
        let job = bump_next_fixture(
            &s,
            &mut project,
            &root,
            branch,
            "16.4.1",
            "package-lock.json",
            &npm_lock("16.4.1"),
        );
        let slug = project.str("slug");
        let reg = next_registry();

        let got = super::land_pending_with_registry(
            &s,
            project.clone(),
            "daemon",
            TEST_NOW,
            true,
            0,
            false,
            &reg,
        );
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].state, "landed", "{}", got[0].note);
        assert!(!super::held_branch_waits(&s, &slug, branch, TEST_NOW));
        assert_eq!(job_row(&s, &job.str("id")).str("status"), "done");
        let landed = run(&root, &["git", "show", "main:package-lock.json"]);
        assert!(landed.contains("16.4.1"), "{landed}");
        assert!(
            run(&root, &["git", "show", "main:package.json"]).contains("16.4.1"),
            "main's manifest is the branch's"
        );
        assert!(event_details(&s, "land.held").is_empty());
        let recorded = event_details(&s, "land.release-age");
        assert_eq!(recorded.len(), 1, "{recorded:?}");
        let d = &recorded[0];
        assert_eq!(d["slug"], "proj");
        assert_eq!(d["job"], job.str("id"));
        assert_eq!(d["verdict"], "ready");
        assert_eq!(d["lockfiles"], serde_json::json!(["package-lock.json"]));
        assert_eq!(d["pins"].as_array().map(Vec::len), Some(1), "{d}");
        assert_eq!(d["pins"][0]["name"], "next");
        assert_eq!(d["pins"][0]["version"], "16.4.1");
        assert_eq!(d["pins"][0]["previous"], "16.3.8");
        assert_eq!(d["pins"][0]["published_at"], "2026-08-20T10:00:00Z");
    }

    /// pnpm 10 keeps `overrides` in `pnpm-workspace.yaml`: a branch that bumps
    /// a pin there changes that file and `pnpm-lock.yaml`, never a
    /// `package.json`. It is a dependency bump all the same - judged by the
    /// release-age rule and checked with its own lockfile - where before the
    /// landing restored main's lockfile over the branch's workspace file and
    /// the frozen install failed for every landing of the project (amistio,
    /// `ERR_PNPM_LOCKFILE_CONFIG_MISMATCH`, 2026-10-31).
    #[test]
    fn pnpm_workspace_pins_make_a_lockfile_branch() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (mut project, root) = crate::test_helpers::new_repo(&s);
        let branch = "hive/aurora/override-next";
        let verify_cmd =
            "sh -c 'grep -q 16.4.1 pnpm-workspace.yaml && grep -q 16.4.1 pnpm-lock.yaml'";
        project.insert("verify_cmd", serde_json::json!(verify_cmd));
        exec1(
            &s,
            "UPDATE projects SET verify_cmd = ? WHERE slug = 'proj'",
            &[&verify_cmd],
        );
        let dir = std::path::Path::new(&root);
        let recipe = dir.join(crate::recipe::RECIPE_PATH);
        std::fs::create_dir_all(recipe.parent().unwrap()).unwrap();
        std::fs::write(&recipe, "---\nrecipe: 1\nsetup: []\n---\n").unwrap();
        std::fs::write(
            dir.join("package.json"),
            "{\"dependencies\":{\"next\":\"^16.0.0\"}}\n",
        )
        .unwrap();
        let workspace = |v: &str| format!("packages:\n  - .\noverrides:\n  next: {v}\n");
        let lock = |v: &str| {
            format!(
                "lockfileVersion: '9.0'\n\noverrides:\n  next: {v}\n\nimporters:\n\n  .:\n    dependencies:\n      next:\n        specifier: ^16.0.0\n        version: {v}\n\npackages:\n\n  next@{v}:\n    resolution: {{integrity: sha512-x}}\n\nsnapshots:\n\n  next@{v}: {{}}\n"
            )
        };
        std::fs::write(dir.join("pnpm-workspace.yaml"), workspace("16.3.8")).unwrap();
        std::fs::write(dir.join("pnpm-lock.yaml"), lock("16.3.8")).unwrap();
        run(&root, &["git", "add", "-A"]);
        run(
            &root,
            &["git", "commit", "-q", "-m", "override next 16.3.8"],
        );
        run(&root, &["git", "switch", "-q", "-c", branch]);
        std::fs::write(dir.join("pnpm-workspace.yaml"), workspace("16.4.1")).unwrap();
        std::fs::write(dir.join("pnpm-lock.yaml"), lock("16.4.1")).unwrap();
        run(&root, &["git", "add", "-A"]);
        run(
            &root,
            &["git", "commit", "-q", "-m", "override next 16.4.1"],
        );
        run(&root, &["git", "switch", "-q", "main"]);
        join(&s, "aurora");
        set_setting(&s, "landing", "agents");
        let (job, _) = crate::jobs::add_job(
            &s,
            "proj".into(),
            "task".into(),
            "override next".into(),
            "b".into(),
            1,
            30,
            String::new(),
            "aurora".into(),
            true,
        )
        .unwrap();
        exec1(
            &s,
            "UPDATE jobs SET status = 'done', finished_at = ?, branch = ? WHERE id = ?",
            &[&TEST_NOW, &branch, &job.str("id")],
        );
        assert_eq!(
            super::branch_lockfiles(&["pnpm-workspace.yaml".into(), "pnpm-lock.yaml".into()]),
            vec!["pnpm-lock.yaml".to_string()]
        );

        let got = super::land_pending_with_registry(
            &s,
            project.clone(),
            "daemon",
            TEST_NOW,
            true,
            0,
            false,
            &next_registry(),
        );
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].state, "landed", "{}", got[0].note);
        assert_eq!(job_row(&s, &job.str("id")).str("status"), "done");
        assert!(run(&root, &["git", "show", "main:pnpm-lock.yaml"]).contains("16.4.1"));
        assert!(event_details(&s, "land.held").is_empty());
        let recorded = event_details(&s, "land.release-age");
        assert_eq!(recorded.len(), 1, "{recorded:?}");
        assert_eq!(recorded[0]["verdict"], "ready");
        assert_eq!(
            recorded[0]["lockfiles"],
            serde_json::json!(["pnpm-lock.yaml"])
        );
        assert_eq!(recorded[0]["pins"][0]["name"], "next");
        assert_eq!(recorded[0]["pins"][0]["version"], "16.4.1");
    }

    /// A version younger than the rule allows waits for its date, not for a
    /// human: the daemon's passes skip the branch until then and land it after.
    #[test]
    fn lockfile_branch_waits_until_the_version_is_old_enough() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (mut project, root) = crate::test_helpers::new_repo(&s);
        let branch = "hive/aurora/bump-next-young";
        // 16.4.2 came out a day before TEST_NOW; with three days it is eligible on the 8th.
        bump_next_fixture(
            &s,
            &mut project,
            &root,
            branch,
            "16.4.2",
            "package-lock.json",
            &npm_lock("16.4.2"),
        );
        let slug = project.str("slug");
        let reg = next_registry();
        let eligible_at = "2026-09-08T10:00:00Z";

        let first = super::land_pending_with_registry(
            &s,
            project.clone(),
            "daemon",
            TEST_NOW,
            true,
            0,
            false,
            &reg,
        );
        assert_eq!(first.len(), 1, "{first:?}");
        assert_eq!(first[0].state, "held", "{}", first[0].note);
        assert!(
            first[0]
                .note
                .contains(&format!("can land from {eligible_at}")),
            "{}",
            first[0].note
        );
        assert!(
            first[0].note.contains("next 16.4.2 was published"),
            "{}",
            first[0].note
        );
        let held = event_details(&s, "land.held");
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!(held[0]["reason"], "release-age");
        assert_eq!(held[0]["until"], eligible_at);
        assert_eq!(held[0]["pins"][0]["version"], "16.4.2");
        assert!(event_details(&s, "land.release-age").is_empty());
        // Nothing merged; the branch is the daemon's to retry, no human asked.
        assert!(!run(&root, &["git", "show", "main:package.json"]).contains("16.4.2"));
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM posts WHERE kind = 'question' AND area = 'runner' AND thread = 'environment'",
                &[],
            ),
            0,
            "no owner question for a dependency that only has to age"
        );

        // Until the date the passes skip it, well past the usual recheck.
        assert!(super::held_branch_waits(&s, &slug, branch, TEST_NOW));
        let hour_before = crate::util::plus_hours(eligible_at, -1.0);
        assert!(super::held_branch_waits(&s, &slug, branch, &hour_before));
        let quiet = super::land_pending_with_registry(
            &s,
            project.clone(),
            "daemon",
            &hour_before,
            true,
            0,
            false,
            &reg,
        );
        assert!(quiet.is_empty(), "{quiet:?}");

        // From the date on the rule says ready and the branch lands.
        let after = crate::util::plus_minutes(eligible_at, 1);
        assert!(!super::held_branch_waits(&s, &slug, branch, &after));
        let landed = super::land_pending_with_registry(
            &s,
            project.clone(),
            "daemon",
            &after,
            true,
            0,
            false,
            &reg,
        );
        assert_eq!(landed.len(), 1, "{landed:?}");
        assert_eq!(landed[0].state, "landed", "{}", landed[0].note);
        assert!(run(&root, &["git", "show", "main:package-lock.json"]).contains("16.4.2"));
        assert!(!super::held_branch_waits(&s, &slug, branch, &after));
        let recorded = event_details(&s, "land.release-age");
        assert_eq!(recorded.len(), 1, "{recorded:?}");
        assert_eq!(recorded[0]["verdict"], "ready");
    }

    /// A dependency that moves past its compatible range is a human's call,
    /// however old the version; the human's `hive land --branch` lands it.
    #[test]
    fn lockfile_branch_with_a_major_jump_waits_for_a_human() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (mut project, root) = crate::test_helpers::new_repo(&s);
        let branch = "hive/aurora/bump-next-major";
        bump_next_fixture(
            &s,
            &mut project,
            &root,
            branch,
            "17.0.0",
            "package-lock.json",
            &npm_lock("17.0.0"),
        );
        let slug = project.str("slug");
        let reg = next_registry();

        let first = super::land_pending_with_registry(
            &s,
            project.clone(),
            "daemon",
            TEST_NOW,
            true,
            0,
            false,
            &reg,
        );
        assert_eq!(first.len(), 1, "{first:?}");
        assert_eq!(first[0].state, "held", "{}", first[0].note);
        assert!(
            first[0]
                .note
                .contains("changes the lockfile (package-lock.json)"),
            "{}",
            first[0].note
        );
        assert!(
            first[0]
                .note
                .contains("next moves from 16.3.8 to 17.0.0, past its compatible range"),
            "{}",
            first[0].note
        );
        assert!(
            first[0]
                .note
                .contains(&format!("hive land --project {slug} --branch {branch}")),
            "{}",
            first[0].note
        );
        assert!(super::held_branch_waits(&s, &slug, branch, TEST_NOW));
        let held = event_details(&s, "land.held");
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!(held[0]["reason"], "lockfile");
        assert_eq!(held[0]["why"], "major");
        assert_eq!(held[0]["pins"][0]["previous"], "16.3.8");
        assert!(event_details(&s, "land.release-age").is_empty());

        let (state, note) = super::land_branch_with_registry(
            &s,
            project.clone(),
            branch.into(),
            crate::util::HUMAN_AGENT.into(),
            TEST_NOW.into(),
            super::LandOpts {
                verify: true,
                by_hand: true,
                ..Default::default()
            },
            &reg,
        )
        .unwrap();
        assert_eq!(state, "landed", "{note}");
        assert!(run(&root, &["git", "show", "main:package-lock.json"]).contains("17.0.0"));
        let recorded = event_details(&s, "land.release-age");
        assert_eq!(recorded.len(), 1, "{recorded:?}");
        assert_eq!(recorded[0]["verdict"], "major");
    }

    /// The security watcher's major upgrade lands on its own when the owner
    /// allowed such upgrades in advance (`dependencies.major_updates = auto`);
    /// the same jump from any other job, or under `ask`, still waits for a
    /// human - and the hold names the setting.
    #[test]
    fn a_security_major_jump_lands_when_the_owner_allowed_majors_in_advance() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (mut project, root) = crate::test_helpers::new_repo(&s);
        let branch = "hive/daemon/security-next-major";
        let job = bump_next_fixture(
            &s,
            &mut project,
            &root,
            branch,
            "17.0.0",
            "package-lock.json",
            &npm_lock("17.0.0"),
        );
        exec1(
            &s,
            "UPDATE jobs SET source = 'security:proj:package-lock.json:20' WHERE id = ?",
            &[&job.str("id")],
        );
        let slug = project.str("slug");
        let reg = next_registry();

        // Under `ask` the watcher's branch is held like any other, with the
        // setting that would let it land named in the note.
        let held = super::land_pending_with_registry(
            &s,
            project.clone(),
            "daemon",
            TEST_NOW,
            true,
            0,
            false,
            &reg,
        );
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!(held[0].state, "held", "{}", held[0].note);
        assert!(
            held[0]
                .note
                .contains("hive settings set dependencies.major_updates auto"),
            "{}",
            held[0].note
        );
        assert!(super::held_branch_waits(&s, &slug, branch, TEST_NOW));
        assert!(event_details(&s, "land.release-age").is_empty());

        // The owner allows majors: the daemon's next look lands the branch,
        // its lockfile kept for the check, and the record says who allowed it.
        set_setting(&s, crate::release_age::MAJOR_UPDATES, "auto");
        let later = crate::util::plus_minutes(TEST_NOW, (super::HELD_RECHECK_MINUTES + 1) as f64);
        assert!(!super::held_branch_waits(&s, &slug, branch, &later));
        let landed = super::land_pending_with_registry(
            &s,
            project.clone(),
            "daemon",
            &later,
            true,
            0,
            false,
            &reg,
        );
        assert_eq!(landed.len(), 1, "{landed:?}");
        assert_eq!(landed[0].state, "landed", "{}", landed[0].note);
        assert!(run(&root, &["git", "show", "main:package-lock.json"]).contains("17.0.0"));
        let recorded = event_details(&s, "land.release-age");
        assert_eq!(recorded.len(), 1, "{recorded:?}");
        assert_eq!(recorded[0]["verdict"], "major");
        assert_eq!(recorded[0]["authorized"], "dependencies.major_updates");
        assert_eq!(recorded[0]["pins"][0]["previous"], "16.3.8");
    }

    /// `dependencies.major_updates = auto` speaks for the security watcher
    /// only: an agent's own major jump still waits for a human.
    #[test]
    fn an_agents_major_jump_still_waits_with_major_updates_auto() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (mut project, root) = crate::test_helpers::new_repo(&s);
        let branch = "hive/aurora/bump-next-major";
        bump_next_fixture(
            &s,
            &mut project,
            &root,
            branch,
            "17.0.0",
            "package-lock.json",
            &npm_lock("17.0.0"),
        );
        set_setting(&s, crate::release_age::MAJOR_UPDATES, "auto");
        let reg = next_registry();
        let held = super::land_pending_with_registry(
            &s,
            project.clone(),
            "daemon",
            TEST_NOW,
            true,
            0,
            false,
            &reg,
        );
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!(held[0].state, "held", "{}", held[0].note);
        assert!(
            !held[0].note.contains("hive settings set"),
            "{}",
            held[0].note
        );
        assert!(event_details(&s, "land.release-age").is_empty());
        assert_eq!(event_details(&s, "land.held").len(), 1);
    }

    /// A lockfile the rule cannot read, and a registry that cannot date a
    /// version, both leave the branch to a human: the safe default.
    #[test]
    fn lockfile_branch_with_an_unknown_lockfile_waits_for_a_human() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (mut project, root) = crate::test_helpers::new_repo(&s);
        let branch = "hive/aurora/bump-next-bun";
        // The branch moves the project to bun: its lockfile is one this landing does not read.
        bump_next_fixture(
            &s,
            &mut project,
            &root,
            branch,
            "16.4.1",
            "bun.lock",
            "{\"lockfileVersion\": 1, \"packages\": {\"next\": [\"next@16.4.1\"]}}\n",
        );
        let slug = project.str("slug");
        let reg = next_registry();

        let first = super::land_pending_with_registry(
            &s,
            project.clone(),
            "daemon",
            TEST_NOW,
            true,
            0,
            false,
            &reg,
        );
        assert_eq!(first.len(), 1, "{first:?}");
        assert_eq!(first[0].state, "held", "{}", first[0].note);
        assert!(
            first[0].note.contains("changes the lockfile (bun.lock)"),
            "{}",
            first[0].note
        );
        assert!(
            first[0].note.contains(
                "bun.lock on hive/aurora/bump-next-bun is not a lockfile this landing reads"
            ),
            "{}",
            first[0].note
        );
        assert!(super::held_branch_waits(&s, &slug, branch, TEST_NOW));
        let held = event_details(&s, "land.held");
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!(held[0]["reason"], "lockfile");
        assert_eq!(held[0]["why"], "unknown");

        // A registry that does not know the package holds a readable lockfile the same way.
        let other = "hive/aurora/bump-next-unlisted";
        run(&root, &["git", "switch", "-q", "-c", other]);
        std::fs::write(
            std::path::Path::new(&root).join("package.json"),
            "{\"dependencies\":{\"next\":\"16.4.1\"}}\n",
        )
        .unwrap();
        std::fs::write(
            std::path::Path::new(&root).join("package-lock.json"),
            npm_lock("16.4.1"),
        )
        .unwrap();
        run(&root, &["git", "add", "-A"]);
        run(&root, &["git", "commit", "-q", "-m", "bump next again"]);
        run(&root, &["git", "switch", "-q", "main"]);
        let empty = crate::release_age::MapRegistry::default();
        let (state, note) = super::land_branch_with_registry(
            &s,
            project.clone(),
            other.into(),
            "daemon".into(),
            TEST_NOW.into(),
            super::LandOpts {
                verify: true,
                ..Default::default()
            },
            &empty,
        )
        .unwrap();
        assert_eq!(state, "held", "{note}");
        assert!(
            note.contains("the publish date of next 16.4.1 is unknown: next is not on npm"),
            "{note}"
        );
        let held = event_details(&s, "land.held");
        assert_eq!(held.len(), 2, "{held:?}");
        assert_eq!(held[1]["why"], "unknown");
        assert_eq!(held[1]["pins"][0]["version"], "16.4.1");
        assert!(held[1]["pins"][0].get("published_at").is_none());
        assert!(!run(&root, &["git", "show", "main:package.json"]).contains("16.4.1"));
    }

    /// `dependencies.min_release_age_days` 0 turns the rule off: a version
    /// published yesterday lands, and no registry is asked.
    #[test]
    fn release_age_rule_off_lands_a_young_version() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (mut project, root) = crate::test_helpers::new_repo(&s);
        let branch = "hive/aurora/bump-next-rule-off";
        bump_next_fixture(
            &s,
            &mut project,
            &root,
            branch,
            "16.4.2",
            "package-lock.json",
            &npm_lock("16.4.2"),
        );
        set_setting(&s, crate::release_age::MIN_RELEASE_AGE_DAYS, "0");
        let empty = crate::release_age::MapRegistry::default();

        let got = super::land_pending_with_registry(
            &s,
            project.clone(),
            "daemon",
            TEST_NOW,
            true,
            0,
            false,
            &empty,
        );
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].state, "landed", "{}", got[0].note);
        assert!(run(&root, &["git", "show", "main:package-lock.json"]).contains("16.4.2"));
        let recorded = event_details(&s, "land.release-age");
        assert_eq!(recorded.len(), 1, "{recorded:?}");
        assert_eq!(recorded[0]["verdict"], "ready");
        assert_eq!(recorded[0]["min_days"], 0);
        assert_eq!(recorded[0]["pins"][0]["version"], "16.4.2");
    }

    #[test]
    fn landing_check_cmd_freshens_only_for_a_target_dir_outside_the_worktree() {
        let worktree = "/h/.hive/work/land-proj-7";
        let land = "env CARGO_TARGET_DIR=${HIVE_TEST_LAND_FRESHEN_UNSET:-/h/.hive/cache/cargo-target-land/p} sh -c 'cargo test --workspace'";
        // The registered check names the shared land dir: touch, then check.
        let cmd = super::landing_check_cmd(land, worktree, None);
        assert_eq!(
            cmd,
            format!(
                "(cd /h/.hive/work/land-proj-7 && git ls-files -z -- '*.rs' 'Cargo.toml' '**/Cargo.toml' 'build.rs' '**/build.rs' | xargs -0 -r touch -c) 2>/dev/null || echo \"hive: could not touch the merged tree's tracked sources; the check runs as it is\" >&2\n{land}"
            )
        );
        // The landing's own environment can share one too.
        assert!(
            super::landing_check_cmd("cargo test", worktree, Some("/h/target"))
                .ends_with("touch -c) 2>/dev/null || echo \"hive: could not touch the merged tree's tracked sources; the check runs as it is\" >&2\ncargo test")
        );
        // A worktree path with a space is quoted for the `cd`.
        assert!(
            super::landing_check_cmd(land, "/h/with space/land-proj-7", None)
                .starts_with("(cd '/h/with space/land-proj-7' && git ls-files -z")
        );
        // Inside the worktree, relative, or not named at all: the check as it is.
        assert_eq!(
            super::landing_check_cmd("cargo test", worktree, None),
            "cargo test"
        );
        assert_eq!(
            super::landing_check_cmd("cargo test", worktree, Some("target")),
            "cargo test"
        );
        let inside = "env CARGO_TARGET_DIR=/h/.hive/work/land-proj-7/target cargo test";
        assert_eq!(super::landing_check_cmd(inside, worktree, None), inside);
    }

    /// A landing's check that builds into a target dir shared with other trees
    /// rebuilds the merged tree's crates instead of serving what another tree
    /// built there after the worktree was checked out. `check.sh` stands in for
    /// Cargo: it reuses `$CARGO_TARGET_DIR/artifact` unless a tracked source is
    /// newer, and passes only when what it ran was built from this tree. main's
    /// recipe setup stands in for the other tree (a newer main landing beside
    /// this one): it builds into the shared dir after the checkout. Without the
    /// freshening the merged result and main itself both fail, main is held red
    /// and the docs-only branch waits; with it the branch lands.
    #[test]
    fn landing_check_rebuilds_what_another_tree_built_into_a_shared_target_dir() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (mut project, root) = crate::test_helpers::new_repo(&s);
        let dir = std::path::Path::new(&root);
        let shared = std::path::Path::new(&s.home).join("cargo-target-land");
        std::fs::create_dir_all(&shared).unwrap();
        let artifact = shared.join("artifact");
        std::fs::write(dir.join("lib.rs"), "// this tree\n").unwrap();
        std::fs::write(
            dir.join("check.sh"),
            "t=\"$CARGO_TARGET_DIR/artifact\"\nif [ ! -f \"$t\" ] || [ -n \"$(find lib.rs -newer \"$t\")\" ]; then cp lib.rs \"$t\"; fi\ncmp -s lib.rs \"$t\"\n",
        )
        .unwrap();
        let recipe = dir.join(crate::recipe::RECIPE_PATH);
        std::fs::create_dir_all(recipe.parent().unwrap()).unwrap();
        std::fs::write(
            &recipe,
            format!(
                "---\nrecipe: 1\nsetup:\n  - printf newer-main > {} && sleep 1\n---\n",
                crate::util::shell_quote(&artifact.display().to_string())
            ),
        )
        .unwrap();
        run(&root, &["git", "add", "-A"]);
        run(
            &root,
            &["git", "commit", "-q", "-m", "a crate and its check"],
        );
        let verify_cmd = format!(
            "env CARGO_TARGET_DIR=${{HIVE_TEST_SHARED_TARGET_UNSET:-{}}} sh check.sh",
            shared.display()
        );
        project.insert("verify_cmd", serde_json::json!(verify_cmd));
        exec1(
            &s,
            "UPDATE projects SET verify_cmd = ? WHERE slug = 'proj'",
            &[&verify_cmd],
        );
        let branch = "hive/aurora/shared-target";
        run(&root, &["git", "switch", "-q", "-c", branch]);
        std::fs::write(dir.join("notes.txt"), "docs only\n").unwrap();
        run(&root, &["git", "add", "notes.txt"]);
        run(&root, &["git", "commit", "-q", "-m", "docs only"]);
        run(&root, &["git", "switch", "-q", "main"]);

        let (state, note) = super::land_branch(
            &s,
            project,
            branch.into(),
            "daemon".into(),
            TEST_NOW.into(),
            super::LandOpts {
                verify: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(state, "landed", "{note}");
        run(&root, &["git", "cat-file", "-e", "main:notes.txt"]);
        assert_eq!(
            std::fs::read_to_string(&artifact).unwrap(),
            "// this tree\n",
            "the check served the other tree's build"
        );
    }

    #[test]
    fn landing_verify_memo_skips_matching_tree_verify() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (mut project, root) = crate::test_helpers::new_repo(&s);
        let verify_cmd = "sh -c 'exit 9'";
        project.insert("verify_cmd", serde_json::json!(verify_cmd));
        exec1(
            &s,
            "UPDATE projects SET verify_cmd = ? WHERE slug = 'proj'",
            &[&verify_cmd],
        );
        let branch = "hive/aurora/verify-memo";
        run(&root, &["git", "switch", "-q", "-c", branch]);
        std::fs::write(std::path::Path::new(&root).join("memo.txt"), "memo\n").unwrap();
        run(&root, &["git", "add", "memo.txt"]);
        run(&root, &["git", "commit", "-q", "-m", "memo"]);
        let tree = super::git_tree(&root, "HEAD");
        run(&root, &["git", "switch", "-q", "main"]);
        let wrapped = crate::verify_lock::wrap(&s, "proj", verify_cmd);
        crate::verify_memo::write(&s.home, "proj", &tree, &wrapped, "hook", "aurora", &root)
            .unwrap();

        let (state, note) = super::land_branch(
            &s,
            project,
            branch.into(),
            "daemon".into(),
            TEST_NOW.into(),
            super::LandOpts {
                verify: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(state, "landed", "{note}");
        let events = must_rows(
            &s,
            "SELECT detail FROM events WHERE action = 'land.verify-memo'",
            &[],
        );
        assert_eq!(events.len(), 1, "memo events: {events:?}");
        let landed = must_rows(
            &s,
            "SELECT detail FROM events WHERE action = 'land.landed'",
            &[],
        )[0]
        .str("detail");
        assert!(landed.contains("verified earlier by hook"), "{landed}");
    }

    #[test]
    fn landing_verify_memo_hash_mismatch_runs_verify() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (mut project, root) = crate::test_helpers::new_repo(&s);
        let marker = std::path::Path::new(&s.home)
            .join("verify-ran")
            .display()
            .to_string();
        let verify_cmd = format!("touch {}", crate::util::shell_quote(&marker));
        project.insert("verify_cmd", serde_json::json!(verify_cmd));
        exec1(
            &s,
            "UPDATE projects SET verify_cmd = ? WHERE slug = 'proj'",
            &[&project.str("verify_cmd")],
        );
        let branch = "hive/aurora/verify-memo-mismatch";
        run(&root, &["git", "switch", "-q", "-c", branch]);
        std::fs::write(
            std::path::Path::new(&root).join("memo-mismatch.txt"),
            "memo\n",
        )
        .unwrap();
        run(&root, &["git", "add", "memo-mismatch.txt"]);
        run(&root, &["git", "commit", "-q", "-m", "memo mismatch"]);
        let tree = super::git_tree(&root, "HEAD");
        run(&root, &["git", "switch", "-q", "main"]);
        crate::verify_memo::write(
            &s.home,
            "proj",
            &tree,
            "different verify",
            "hook",
            "aurora",
            &root,
        )
        .unwrap();

        let (state, note) = super::land_branch(
            &s,
            project,
            branch.into(),
            "daemon".into(),
            TEST_NOW.into(),
            super::LandOpts {
                verify: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(state, "landed", "{note}");
        assert!(
            std::path::Path::new(&marker).exists(),
            "mismatched memo skipped verify"
        );
        let events = must_rows(
            &s,
            "SELECT detail FROM events WHERE action = 'land.verify-memo'",
            &[],
        );
        assert!(events.is_empty(), "unexpected memo event: {events:?}");
        // A check that ran records how long it took (wall time when no lock measures it).
        let landed = must_rows(
            &s,
            "SELECT detail FROM events WHERE action = 'land.landed'",
            &[],
        )[0]
        .str("detail");
        let parsed: serde_json::Value = serde_json::from_str(&landed).unwrap();
        assert!(
            parsed["verify_seconds"].as_u64().is_some_and(|n| n < 60),
            "{landed}"
        );
    }

    #[test]
    fn landing_records_the_checks_own_time_under_the_verify_lock() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        s.set_setting(
            hive_store::HUMAN_AGENT,
            crate::verify_lock::SETTING,
            crate::verify_lock::PROJECT,
        )
        .unwrap();
        let (mut project, root) = crate::test_helpers::new_repo(&s);
        // The check sleeps two seconds; the lock prelude reports its own run time.
        project.insert("verify_cmd", serde_json::json!("sleep 2"));
        exec1(
            &s,
            "UPDATE projects SET verify_cmd = ? WHERE slug = 'proj'",
            &[&project.str("verify_cmd")],
        );
        let branch = "hive/aurora/verify-seconds";
        run(&root, &["git", "switch", "-q", "-c", branch]);
        std::fs::write(std::path::Path::new(&root).join("timed.txt"), "timed\n").unwrap();
        run(&root, &["git", "add", "timed.txt"]);
        run(&root, &["git", "commit", "-q", "-m", "timed"]);
        run(&root, &["git", "switch", "-q", "main"]);
        let (state, note) = super::land_branch(
            &s,
            project,
            branch.into(),
            "daemon".into(),
            TEST_NOW.into(),
            super::LandOpts {
                verify: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(state, "landed", "{note}");
        let landed = must_rows(
            &s,
            "SELECT detail FROM events WHERE action = 'land.landed'",
            &[],
        )[0]
        .str("detail");
        let parsed: serde_json::Value = serde_json::from_str(&landed).unwrap();
        assert!(
            matches!(parsed["verify_seconds"].as_u64(), Some(2..=5)),
            "{landed}"
        );
    }

    #[test]
    fn completion_pending_legacy_finished_jobs() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        for prior_run in ["", "done", "failed", "lost"] {
            let (s, job, _, agent) = new_completion_job("task");
            let branch = format!("hive/{agent}/{}", job.str("id"));
            if !prior_run.is_empty() {
                exec1(
                    &s,
                    "INSERT INTO runs (id, job_id, agent, project, started_at, status) VALUES ('run-legacy', ?, ?, 'proj', ?, ?)",
                    &[&job.str("id"), &agent, &TEST_NOW, &prior_run],
                );
            }
            crate::jobs::finish_job(
                &s,
                job.str("id"),
                hive_store::HUMAN_AGENT.into(),
                "done".into(),
                "finished by hand".into(),
                branch.clone(),
                -1,
            )
            .unwrap();
            crate::jobs::finish_job(
                &s,
                job.str("id"),
                hive_store::HUMAN_AGENT.into(),
                "done".into(),
                "updated the result".into(),
                String::new(),
                -1,
            )
            .unwrap();
            let pending = super::pending_landings(&s.conn().unwrap(), "proj");
            assert!(
                pending.len() == 1 && pending[0].str("branch") == branch,
                "manual finish lost eligibility for prior {prior_run:?}: {pending:?}"
            );
        }
    }

    #[test]
    fn completion_finalization_does_not_expose_provisional_branch() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (s, job, _, agent) = new_completion_job(crate::lead::LEAD_KIND);
        exec1(
            &s,
            "CREATE TABLE completion_snapshot (status TEXT, branch TEXT)",
            &[],
        );
        exec1(
            &s,
            "CREATE TRIGGER completion_snapshot AFTER UPDATE OF status ON runs
                WHEN NEW.status != 'running' BEGIN
                INSERT INTO completion_snapshot SELECT status, branch FROM jobs WHERE id = NEW.job_id;
                END",
            &[],
        );
        let (command, _env) =
            completion_worker_command("done", "SUMMARY: reviewed the queue", "", 0, "");
        run_completion(&s, job, &agent, &command);
        let snapshots = must_rows(&s, "SELECT * FROM completion_snapshot", &[]);
        assert!(
            snapshots.len() == 1
                && snapshots[0].str("status") == "done"
                && snapshots[0].str("branch").is_empty(),
            "run finalization exposed provisional job state: {snapshots:?}"
        );
    }

    #[test]
    fn completion_verified_commit_pending_after_finalization() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (s, job, project, agent) = new_completion_job("task");
        let leased = crate::jobs::lease_job(
            &s,
            agent.clone(),
            TEST_NOW.into(),
            crate::jobs::LeaseOpts {
                job_id: job.str("id"),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!leased.0.is_empty(), "lease failed");
        let generation = leased.int("generation");
        exec1(
            &s,
            "INSERT INTO runs (id, job_id, agent, project, started_at, status) VALUES ('run-commit', ?, ?, 'proj', ?, 'running')",
            &[&job.str("id"), &agent, &TEST_NOW],
        );
        crate::jobs::finish_job(
            &s,
            job.str("id"),
            agent.clone(),
            "done".into(),
            "worker report".into(),
            "hive/aurora/provisional".into(),
            generation,
        )
        .unwrap();
        let root = project.str("path");
        let base = ref_of(&root, "HEAD");
        let branch = format!("hive/{agent}/{}", job.str("id"));
        run(&root, &["git", "switch", "-q", "-c", &branch]);
        let key_dir = tempfile::tempdir().expect("key dir");
        let key = key_dir.path().join("completion.key");
        let pubkey =
            crate::keys::make_run_key(key.to_str().unwrap(), &agent, "run-commit").unwrap();
        crate::keys::configure_clone_identity(
            &root,
            &agent,
            key.to_str().unwrap(),
            &crate::keys::provenance_hook(&agent, &job.str("id"), crate::executor::LOCAL_EXECUTOR),
        )
        .unwrap();
        run(&root, &["git", "config", "user.name", &agent]);
        run(
            &root,
            &[
                "git",
                "config",
                "user.email",
                &crate::keys::agent_email(&agent),
            ],
        );
        std::fs::write(
            std::path::Path::new(&root).join("completion.txt"),
            "verified fixture\n",
        )
        .unwrap();
        run(&root, &["git", "add", "completion.txt"]);
        let commit = std::process::Command::new("git")
            .args(["commit", "-q", "-m", "Complete the fixture"])
            .current_dir(&root)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_AUTHOR_NAME", &agent)
            .env("GIT_AUTHOR_EMAIL", crate::keys::agent_email(&agent))
            .env("GIT_COMMITTER_NAME", &agent)
            .env("GIT_COMMITTER_EMAIL", crate::keys::agent_email(&agent))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .expect("git commit");
        assert!(
            commit.status.success(),
            "git commit: {}\n{}",
            commit.status,
            String::from_utf8_lossy(&commit.stderr)
        );
        run(
            &root,
            &["git", "diff", "--check", &format!("{base}..{branch}")],
        );
        let signers = tempfile::tempdir().expect("signers");
        let problems = crate::keys::landing_problems(
            &root,
            &base,
            &branch,
            &agent,
            &job.str("id"),
            &pubkey,
            signers.path().join("signers").to_str().unwrap(),
            &[],
        );
        assert!(
            problems.is_empty(),
            "fixture commit did not verify: {problems:?}"
        );
        let got = hive_board::finish_run_job(
            &s,
            hive_board::RunJobResult {
                run_id: "run-commit".into(),
                job_id: job.str("id"),
                agent: agent.clone(),
                status: "done".into(),
                result: "verified fixture".into(),
                branch: branch.clone(),
                generation: i64::from(generation),
            },
        )
        .unwrap();
        assert_eq!(got.branch, branch);
        assert!(
            super::pending_landings(&s.conn().unwrap(), "proj").is_empty(),
            "job became eligible before run finalized"
        );
        exec1(
            &s,
            "UPDATE runs SET status = 'done', finished_at = ?, branch = ?, commits = 1, verify = 'verify exit 0' WHERE id = 'run-commit'",
            &[&TEST_NOW, &branch],
        );
        let pending = super::pending_landings(&s.conn().unwrap(), "proj");
        assert!(
            pending.len() == 1
                && pending[0].str("id") == job.str("id")
                && pending[0].str("branch") == branch,
            "verified branch not eligible after finalization: {pending:?}"
        );
        let (exists, why) = super::branch_exists(root, branch);
        assert!(
            exists && why.is_empty(),
            "eligible artifact missing: {exists} {why}"
        );
    }

    /// A done job with a missing branch, its checkout readable, and its latest
    /// run in the given status: returns the store, the project and the job id.
    fn done_job_with_missing_branch(
        run_status: &str,
    ) -> (test_helpers::TestStore, crate::util::Row, String) {
        let s = test_helpers::new_store();
        let (proj, _dir) = new_bare_repo(&s);
        join(&s, "aurora");
        set_setting(&s, "landing", "agents");
        let (job, _) = crate::jobs::add_job(
            &s,
            "proj".into(),
            "task".into(),
            "undelivered work".into(),
            "do it".into(),
            1,
            30,
            "src-undelivered".into(),
            "aurora".into(),
            true,
        )
        .unwrap();
        let id = job.str("id");
        exec1(
            &s,
            "UPDATE jobs SET status = 'done', finished_at = ?, attempts = 1, branch = ? WHERE id = ?",
            &[&TEST_NOW, &format!("hive/aurora/{id}"), &id],
        );
        exec1(
            &s,
            "INSERT INTO runs (id, job_id, agent, project, started_at, finished_at, status) VALUES ('run-undelivered', ?, 'aurora', 'proj', ?, ?, ?)",
            &[&id, &TEST_NOW, &TEST_NOW, &run_status],
        );
        (s, proj, id)
    }

    #[test]
    fn missing_branch_of_a_lost_run_requeues_the_job() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (s, proj, id) = done_job_with_missing_branch("lost");
        let res = super::land_pending(&s, proj.clone(), "daemon", TEST_NOW, true, 0, false);
        assert_eq!(res.len(), 1, "{res:?}");
        assert_eq!(res[0].state, "missing");
        assert!(res[0].note.contains("requeued"), "note {}", res[0].note);
        let job = job_row(&s, &id);
        assert_eq!(job.str("status"), "queued");
        assert_eq!(job.str("branch"), "");
        assert!(
            job.str("result").contains(super::UNDELIVERED_BRANCH_WHY),
            "result {}",
            job.str("result")
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'job.requeue' AND subject = ? AND detail LIKE ?",
                &[
                    &id,
                    &"%branch never delivered: the runner stopped before copying the clone's commits%"
                ],
            ),
            1
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'land.missing'",
                &[]
            ),
            1
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM posts WHERE kind = 'finding'",
                &[]
            ),
            0,
            "a requeued job needs no finding"
        );
        assert!(super::pending_landings(&s.conn().unwrap(), "proj").is_empty());

        // Out of attempts, the same loss fails the job and says so on its thread.
        exec1(
            &s,
            "UPDATE jobs SET status = 'done', attempts = ?, branch = ? WHERE id = ?",
            &[&crate::run::MAX_ATTEMPTS, &format!("hive/aurora/{id}"), &id],
        );
        let res = super::land_pending(&s, proj, "daemon", TEST_NOW, true, 0, false);
        assert_eq!(res.len(), 1, "{res:?}");
        assert_eq!(job_row(&s, &id).str("status"), "failed");
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM posts WHERE kind = 'finding' AND area = 'jobs' AND thread = ?",
                &[&hive_board::normalize_thread(&id)],
            ),
            1
        );
    }

    #[test]
    fn missing_branch_of_a_finished_run_posts_a_finding() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (s, proj, id) = done_job_with_missing_branch("done");
        let res = super::land_pending(&s, proj, "daemon", TEST_NOW, true, 0, false);
        assert_eq!(res.len(), 1, "{res:?}");
        assert_eq!(res[0].state, "missing");
        assert!(
            res[0].note.contains("finding posted"),
            "note {}",
            res[0].note
        );
        let job = job_row(&s, &id);
        assert_eq!(job.str("status"), "done", "only a lost run is re-queued");
        assert_eq!(job.str("branch"), "");
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'job.requeue'",
                &[]
            ),
            0
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM posts WHERE kind = 'finding' AND area = 'jobs' AND thread = ? AND summary LIKE 'branch never landed:%'",
                &[&hive_board::normalize_thread(&id)],
            ),
            1
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'land.missing'",
                &[]
            ),
            1
        );
    }

    #[test]
    fn landing_keeps_branch_when_checkout_unreadable() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (proj, dir) = new_bare_repo(&s);
        join(&s, "aurora");
        set_setting(&s, "landing", "agents");
        let (exists, why) = super::branch_exists(dir.clone(), "nope".into());
        assert!(!exists && why.is_empty(), "absent branch: {exists} {why}");
        run(&dir, &["git", "branch", "hive/delta/x"]);
        let (exists, why) = super::branch_exists(dir.clone(), "hive/delta/x".into());
        assert!(exists && why.is_empty(), "present branch: {exists} {why}");
        let not_repo_dir = tempfile::tempdir().expect("not repo");
        let not_repo = not_repo_dir.path();
        let (exists, why) =
            super::branch_exists(not_repo.display().to_string(), "hive/delta/x".into());
        assert!(
            !exists && why.contains("cannot read the repository"),
            "not repo: {exists} {why}"
        );
        let (exists, why) = super::branch_exists(
            not_repo.join("gone").display().to_string(),
            "hive/delta/x".into(),
        );
        assert!(
            !exists && why.contains("cannot read"),
            "gone: {exists} {why}"
        );
        for kind in ["task", "experiment"] {
            let (job, _) = crate::jobs::add_job(
                &s,
                "proj".into(),
                kind.into(),
                format!("t {kind}"),
                "Suggestion: 20260101T000000Z-x\nHypothesis: h\n".into(),
                1,
                30,
                format!("src-{kind}"),
                "aurora".into(),
                true,
            )
            .unwrap();
            exec1(
                &s,
                "UPDATE jobs SET status = 'done', finished_at = ?, branch = ? WHERE id = ?",
                &[&TEST_NOW, &format!("hive/delta/{kind}"), &job.str("id")],
            );
        }
        std::fs::rename(&dir, format!("{dir}.away")).expect("hide checkout");
        let res = super::land_pending(&s, proj.clone(), "daemon", TEST_NOW, true, 0, false);
        assert_eq!(res.len(), 1, "unreadable checkout: {res:?}");
        assert_eq!(res[0].state, "unreadable");
        assert!(
            res[0].note.contains("kept: cannot read"),
            "note {}",
            res[0].note
        );
        for kind in ["task", "experiment"] {
            assert_eq!(
                count(
                    &s,
                    "SELECT COUNT(*) AS n FROM jobs WHERE project = 'proj' AND kind = ? AND status = 'done' AND branch = ?",
                    &[&kind, &format!("hive/delta/{kind}")],
                ),
                1
            );
        }
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'land.missing'",
                &[]
            ),
            0
        );
        std::fs::rename(format!("{dir}.away"), &dir).expect("restore checkout");
        let res = super::land_pending(&s, proj, "daemon", TEST_NOW, true, 0, false);
        assert_eq!(res.len(), 2, "readable again: {res:?}");
        assert!(
            res.iter().all(|r| r.state == "missing"),
            "readable again: {res:?}"
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM jobs WHERE project = 'proj' AND status = 'done' AND branch != ''",
                &[],
            ),
            0
        );
    }

    #[test]
    fn daemon_holds_unreadable_checkout() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        hive_bus::reset_default();
        let s = test_helpers::new_store();
        let (_proj, dir) = new_bare_repo(&s);
        join(&s, "aurora");
        set_setting(&s, "landing", "agents");
        set_setting(&s, "jobs_per_day", "20");
        let (j, _) = crate::jobs::add_job(
            &s,
            "proj".into(),
            "task".into(),
            "held".into(),
            "b".into(),
            1,
            0,
            String::new(),
            "aurora".into(),
            false,
        )
        .unwrap();
        let mut probes = crate::checkout::CheckoutProbes::default();
        let rows = crate::board::project_rows(&s.conn().unwrap(), false);
        let (ok_rows, held, lines) = probes.ready(rows, std::time::Duration::from_secs(1));
        assert!(
            ok_rows.len() == 1 && held.is_empty() && lines.is_empty(),
            "readable: ok={} held={held:?} lines={lines:?}",
            ok_rows.len()
        );
        std::fs::rename(&dir, format!("{dir}.away")).expect("hide checkout");
        let rows = crate::board::project_rows(&s.conn().unwrap(), false);
        let (ok_rows, held, lines) = probes.ready(rows, std::time::Duration::from_secs(1));
        assert!(
            ok_rows.is_empty()
                && held.get("proj").is_some_and(|h| h.contains("cannot read"))
                && lines.len() == 1
                && lines[0].starts_with("holding proj this loop: cannot read"),
            "gone: ok={} held={held:?} lines={lines:?}",
            ok_rows.len()
        );
        let rows = crate::board::project_rows(&s.conn().unwrap(), false);
        let (_, _, lines_again) = probes.ready(rows, std::time::Duration::from_secs(1));
        assert!(
            lines_again.is_empty(),
            "same reason noted twice: {lines_again:?}"
        );
        let (job, _, why) = crate::run::take_job(
            &s,
            "aurora",
            "",
            "",
            false,
            TEST_NOW,
            crate::executor::LOCAL_EXECUTOR,
            &[],
            &Default::default(),
            &[],
        )
        .unwrap();
        assert!(
            job.0.is_empty()
                && why.contains("cannot read the checkout for proj")
                && why.contains("permission dialog"),
            "take_job while held: job={job:?} why={why:?}"
        );
        crate::checkout::hold_checkouts(std::collections::BTreeMap::new());

        let out = crate::test_helpers::OutBuf::new();
        let result = crate::daemon::daemon(
            &hive_bus::CancellationToken::new(),
            &s,
            crate::daemon::DaemonOpts {
                worker_cmd: "sh -c 'echo SUMMARY: ran'".into(),
                max_loops: 1,
                out: Some(out.writer()),
                ..Default::default()
            },
        );
        assert_eq!(result, "done");
        let log = out.string();
        assert!(
            log.contains("holding proj this loop: cannot read")
                && log.contains("cannot read the checkout for proj")
                && !format!("\n{log}").contains("\nlanding "),
            "daemon log:\n{log}"
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action LIKE 'land.%'",
                &[]
            ),
            0
        );
        let row = job_row(&s, &j.str("id"));
        assert!(
            row.str("status") == "queued" && row.int("attempts") == 0,
            "held job touched: {row:?}"
        );
        assert!(crate::checkout::held_checkouts().is_empty());

        std::fs::rename(format!("{dir}.away"), &dir).expect("restore checkout");
        let out = crate::test_helpers::OutBuf::new();
        let result = crate::daemon::daemon(
            &hive_bus::CancellationToken::new(),
            &s,
            crate::daemon::DaemonOpts {
                worker_cmd: "sh -c 'echo SUMMARY: ran'".into(),
                max_loops: 1,
                out: Some(out.writer()),
                ..Default::default()
            },
        );
        assert_eq!(result, "done");
        let log = out.string();
        assert!(
            !log.contains("holding proj") && log.contains(&j.str("id")),
            "daemon log after return:\n{log}"
        );
        assert_eq!(job_row(&s, &j.str("id")).str("status"), "done");
    }

    #[test]
    fn protected_folders_note() {
        let _serial = crate::test_helpers::serial();
        let s = test_helpers::new_store();
        let home_dir = tempfile::tempdir().expect("home");
        let home = home_dir.path();
        for (slug, rel) in [
            ("desk", "Desktop/work/desk"),
            ("docs", "Documents"),
            ("src", "src/Desktop"),
        ] {
            let path = home.join(rel);
            std::fs::create_dir_all(&path).expect("project dir");
            exec1(
                &s,
                "INSERT INTO projects (slug, name, path, added_at, added_by) VALUES (?, ?, ?, ?, 'test')",
                &[&slug, &slug, &path.display().to_string(), &TEST_NOW],
            );
        }
        let note =
            crate::service::protected_folders_note(&s, "darwin".into(), home.display().to_string());
        assert!(
            note.contains("desk (")
                && note.contains("docs (")
                && !note.contains("src (")
                && note.contains("answer Allow"),
            "note:\n{note}"
        );
        assert_eq!(
            crate::service::protected_folders_note(&s, "linux".into(), home.display().to_string()),
            ""
        );
    }

    #[test]
    fn landing_records_code_delivery_evidence_and_work_snapshot() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = test_helpers::new_store();
        let (project, root) = new_repo(&s);
        join(&s, "aurora");
        exec1(
            &s,
            "INSERT INTO agents (name, display, runner, model, kind, status, created_at, last_active_at) VALUES ('aurora', 'aurora', 'r', 'm', 'worker', 'active', ?, ?) ON CONFLICT(name) DO UPDATE SET runner = 'r', model = 'm'",
            &[&TEST_NOW, &TEST_NOW],
        );
        for (path, body) in [
            ("internal/old.go", "package internal\n"),
            ("cmd/deleted/main.go", "package main\n"),
        ] {
            let full = std::path::Path::new(&root).join(path);
            std::fs::create_dir_all(full.parent().unwrap()).expect("parent");
            std::fs::write(full, body).expect("write");
        }
        run(&root, &["git", "add", "-A"]);
        run(&root, &["git", "commit", "-q", "-m", "seed source files"]);
        let before = ref_of(&root, "HEAD");
        let branch = "hive/aurora/code-delivery";
        run(&root, &["git", "switch", "-q", "-c", branch]);
        run(&root, &["git", "mv", "internal/old.go", "internal/new.go"]);
        std::fs::remove_file(std::path::Path::new(&root).join("cmd/deleted/main.go")).unwrap();
        for (path, body) in [
            ("web/hub/src/card.css", ".card { color: green; }\n"),
            ("web/hub/out/index.js", "generated();\n"),
            ("README.md", "# proj\n\nDocs.\n"),
        ] {
            let full = std::path::Path::new(&root).join(path);
            std::fs::create_dir_all(full.parent().unwrap()).expect("parent");
            std::fs::write(full, body).expect("write");
        }
        run(&root, &["git", "add", "-A"]);
        run(
            &root,
            &["git", "commit", "-q", "-m", "deliver source and docs"],
        );
        run(&root, &["git", "switch", "-q", "main"]);
        crate::test_helpers::task_for_source(&s, "proj", "task:TASK-001");
        let (job, _) = crate::jobs::add_job(
            &s,
            "proj".into(),
            "task".into(),
            "Deliver source".into(),
            "do it".into(),
            1,
            0,
            "task:TASK-001".into(),
            hive_store::HUMAN_AGENT.into(),
            false,
        )
        .unwrap();
        exec1(
            &s,
            "UPDATE jobs SET status = 'done', branch = ?, lease_agent = ? WHERE id = ?",
            &[&branch, &"aurora", &job.str("id")],
        );
        exec1(
            &s,
            "INSERT INTO runs(id, job_id, agent, project, started_at, finished_at, status, executor) VALUES('run-code-delivery', ?, 'aurora', 'proj', ?, ?, 'done', 'local')",
            &[&job.str("id"), &TEST_NOW, &TEST_NOW],
        );
        // card.css has a face; what its report costs is another test's.
        set_setting(&s, "landing.ui_report", "warn");
        let (state, note) = super::land_branch(
            &s,
            project,
            branch.into(),
            "daemon".into(),
            TEST_NOW.into(),
            super::LandOpts {
                job: job_row(&s, &job.str("id")),
                verify: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            (state.as_str(), note.is_empty()),
            ("landed", false),
            "note {note}"
        );
        let detail = must_rows(
            &s,
            "SELECT detail FROM events WHERE action = 'land.landed'",
            &[],
        )[0]
        .str("detail");
        let detail: serde_json::Value = serde_json::from_str(&detail).unwrap();
        let (evidence, ok) = hive_codedelivery::decode_evidence(detail.get("code_delivery"));
        assert!(ok, "detail={detail}");
        assert_eq!(evidence.evidence, hive_codedelivery::EVIDENCE_RECORDED);
        assert_eq!(evidence.before, before);
        assert_eq!(evidence.after, ref_of(&root, "HEAD"));
        assert_eq!(evidence.files_changed, 5, "evidence={evidence:?}");
        assert_eq!(evidence.code_files, 3, "evidence={evidence:?}");
        assert_eq!(evidence.docs_files, 1, "evidence={evidence:?}");
        assert_eq!(evidence.non_code_files, 1, "evidence={evidence:?}");
        assert_eq!(
            evidence.code_paths.join(","),
            "cmd/deleted/main.go,internal/new.go,web/hub/src/card.css"
        );
        let work = hive_codedelivery::decode_work_snapshot(detail.get("work"));
        let work_job = work.job.as_ref().expect("work job");
        let worker = work.worker.as_ref().expect("worker");
        assert_eq!(work_job.id, job.str("id"));
        assert_eq!(work_job.source, "task:TASK-001");
        assert_eq!(worker.name, "aurora");
        assert_eq!(worker.runner, "r");
        assert_eq!(worker.model, "m");
        assert_eq!(worker.run_id, "run-code-delivery");
        assert_eq!(worker.executor, "local");
    }

    /// A finished job whose branch `hive/aurora/<name>` adds `file` with
    /// `content` on top of main, done at `finished`. Returns the job id and
    /// the branch.
    fn finished_branch(
        s: &hive_store::Store,
        root: &str,
        name: &str,
        file: &str,
        content: &str,
        finished: &str,
    ) -> (String, String) {
        let branch = format!("hive/aurora/{name}");
        run(root, &["git", "switch", "-q", "-c", &branch, "main"]);
        std::fs::write(std::path::Path::new(root).join(file), content).unwrap();
        run(root, &["git", "add", file]);
        run(root, &["git", "commit", "-q", "-m", name]);
        run(root, &["git", "switch", "-q", "main"]);
        let (job, _) = crate::jobs::add_job(
            s,
            "proj".into(),
            "task".into(),
            format!("job {name}"),
            "b".into(),
            1,
            30,
            format!("src-{name}"),
            "aurora".into(),
            true,
        )
        .unwrap();
        exec1(
            s,
            "UPDATE jobs SET status = 'done', finished_at = ?, branch = ? WHERE id = ?",
            &[&finished, &branch, &job.str("id")],
        );
        (job.str("id"), branch)
    }

    /// A project whose check appends a line to `log` on every run and fails
    /// when the tree holds a file named BAD, with landing by agents on.
    fn checked_project() -> (test_helpers::TestStore, crate::util::Row, String, String) {
        let s = test_helpers::new_store();
        let (mut project, root) = crate::test_helpers::new_repo(&s);
        join(&s, "aurora");
        set_setting(&s, "landing", "agents");
        let log = std::path::Path::new(&s.home)
            .join("verify-runs.log")
            .display()
            .to_string();
        let verify_cmd = format!(
            "sh -c 'echo ran >> {} && test ! -e BAD'",
            crate::util::shell_quote(&log)
        );
        project.insert("verify_cmd", serde_json::json!(verify_cmd));
        exec1(
            &s,
            "UPDATE projects SET verify_cmd = ? WHERE slug = 'proj'",
            &[&verify_cmd],
        );
        (s, project, root, log)
    }

    fn verify_runs(log: &str) -> usize {
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .count()
    }

    #[test]
    fn pending_branches_land_one_by_one_each_with_its_own_check() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (s, project, root, log) = checked_project();
        finished_branch(&s, &root, "one", "one.txt", "one", "2026-09-06T09:00:00Z");
        finished_branch(&s, &root, "two", "two.txt", "two", "2026-09-06T09:01:00Z");

        let res = super::land_pending(&s, project, "daemon", TEST_NOW, true, 0, false);
        let states = res.iter().map(|r| r.state.as_str()).collect::<Vec<_>>();
        assert_eq!(states, ["landed", "landed"], "{res:?}");
        assert_eq!(verify_runs(&log), 2);
    }

    /// `brain.code none` (ADR-070 rule 6, TASK-107): a finished job branch
    /// is held with the reason said, the check never runs and nothing is
    /// made under `HIVE_HOME/work`; the record is written once, and the
    /// daemon's next pass skips the branch until the recheck. With the code
    /// back the same branch lands.
    #[test]
    fn brain_code_none_holds_a_finished_branch_without_a_worktree() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (s, project, root, log) = checked_project();
        set_setting(&s, "brain.code", "none");
        let (job, branch) = finished_branch(
            &s,
            &root,
            "nocode",
            "nocode.txt",
            "x",
            "2026-09-06T09:00:00Z",
        );
        let work = std::path::Path::new(&s.home).join("work");
        let work_entries = || -> Vec<String> {
            std::fs::read_dir(&work)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        };
        let before = work_entries();
        let main_before = run(&root, &["git", "rev-parse", "main"]);

        let res = super::land_pending(&s, project.clone(), "daemon", TEST_NOW, true, 0, false);
        assert_eq!(res.len(), 1, "{res:?}");
        assert_eq!(res[0].state, "held", "{}", res[0].note);
        assert!(
            res[0].note.contains("brain.code is none"),
            "{}",
            res[0].note
        );
        assert!(res[0].note.contains(&branch), "{}", res[0].note);
        assert_eq!(
            verify_runs(&log),
            0,
            "the check ran on a brain without code"
        );
        assert_eq!(
            work_entries(),
            before,
            "the landing made something under work/"
        );
        let worktrees = run(&root, &["git", "worktree", "list", "--porcelain"]);
        assert_eq!(
            worktrees
                .lines()
                .filter(|l| l.starts_with("worktree "))
                .count(),
            1,
            "{worktrees}"
        );
        assert_eq!(
            run(&root, &["git", "rev-parse", "main"]),
            main_before,
            "main moved"
        );
        assert!(
            !run(&root, &["git", "ls-tree", "--name-only", "main"]).contains("nocode.txt"),
            "the branch was merged"
        );
        let held = event_details(&s, "land.held");
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!(held[0]["reason"], super::BRAIN_CODE_NONE_REASON);
        assert_eq!(held[0]["job"], job);
        assert_eq!(job_row(&s, &job).str("status"), "done");
        assert!(super::held_branch_waits(&s, "proj", &branch, TEST_NOW));

        // The daemon's next pass skips the held branch; `hive land` by
        // hand (force) looks again, holds again, and records nothing new.
        let quiet = super::land_pending(&s, project.clone(), "daemon", TEST_NOW, true, 0, false);
        assert!(quiet.is_empty(), "{quiet:?}");
        let by_hand = super::land_pending(&s, project.clone(), "human", TEST_NOW, true, 0, true);
        assert_eq!(by_hand[0].state, "held", "{}", by_hand[0].note);
        assert_eq!(event_details(&s, "land.held").len(), 1);
        assert_eq!(work_entries(), before);

        // With the code back the same branch lands.
        set_setting(&s, "brain.code", "clone");
        let landed = super::land_pending(&s, project, "daemon", TEST_NOW, true, 0, true);
        assert_eq!(landed[0].state, "landed", "{}", landed[0].note);
        assert!(run(&root, &["git", "ls-tree", "--name-only", "main"]).contains("nocode.txt"));
    }

    /// A job's change that has a face waits for its before/after report
    /// (`landing.ui_report = require`): the branch is held and the owner asked
    /// once, a second look only renews the hold, and once the report shows
    /// the change the branch lands with a post that links the page.
    #[test]
    fn a_ui_change_waits_for_its_report_then_lands_with_a_link_to_it() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (s, project, root, _log) = checked_project();
        let (id, branch) = finished_branch(
            &s,
            &root,
            "face",
            "page.tsx",
            "export default 1;\n",
            "2026-09-06T09:00:00Z",
        );
        let land = || {
            super::land_branch(
                &s,
                project.clone(),
                branch.clone(),
                "daemon".into(),
                TEST_NOW.into(),
                super::LandOpts {
                    job: job_row(&s, &id),
                    verify: true,
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let asked = || {
            must_rows(
                &s,
                "SELECT summary FROM posts WHERE kind = 'question' AND area = 'jobs' AND thread = lower(?)",
                &[&id],
            )
        };
        let (state, note) = land();
        assert_eq!(state, "held", "{note}");
        assert!(
            note.contains("changes 1 UI file and its worker left no before/after report (there is no report.json"),
            "{note}"
        );
        assert!(
            note.contains(&format!("hive land --project proj --branch {branch}")),
            "{note}"
        );
        assert_eq!(asked().len(), 1);
        assert!(
            asked()[0]
                .str("summary")
                .contains("waits for its before/after report")
        );
        let (state, _) = land();
        assert_eq!(state, "held");
        assert_eq!(asked().len(), 1, "the owner is asked once");
        let held = must_rows(
            &s,
            "SELECT detail FROM events WHERE action = 'land.held' AND subject = ?",
            &[&branch],
        );
        assert_eq!(held.len(), 1);
        let detail: serde_json::Value = serde_json::from_str(&held[0].str("detail")).unwrap();
        assert_eq!(detail["reason"], "ui-report", "{detail}");
        assert_eq!(detail["ui_paths"][0], "page.tsx", "{detail}");

        let dir = crate::ui_evidence::prepare_dir(&s.home, &id).unwrap();
        std::fs::write(dir.join("before.png"), b"\x89PNG\r\n\x1a\n-1").unwrap();
        std::fs::write(dir.join("after.png"), b"\x89PNG\r\n\x1a\n-2").unwrap();
        std::fs::write(
            dir.join("report.json"),
            r#"{"title":"Page","changes":[{"title":"Page","was":"w","now":"n","before":"before.png","after":"after.png"}]}"#,
        )
        .unwrap();
        let (state, note) = land();
        assert_eq!(state, "landed", "{note}");
        let body = must_rows(
            &s,
            "SELECT body FROM posts WHERE kind = 'result' AND area = 'jobs' AND thread = lower(?) ORDER BY created_at DESC LIMIT 1",
            &[&id],
        )[0]
        .str("body");
        assert!(
            body.contains(&format!("See [the before/after report](/api/v1/jobs/{id}/artifacts/report.html) (1 change, 1 before/after pair) for 1 UI file.")),
            "{body}"
        );
        assert!(
            dir.join("report.html").is_file(),
            "the landing built the page"
        );
    }

    /// The owner landing a UI change by hand has looked at it: it lands as it
    /// is, and its post says it has no report.
    #[test]
    fn the_owner_lands_a_ui_change_without_its_report_by_hand() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (s, project, root, _log) = checked_project();
        let (id, branch) = finished_branch(
            &s,
            &root,
            "face",
            "page.css",
            "body{}\n",
            "2026-09-06T09:00:00Z",
        );
        let (state, note) = super::land_branch(
            &s,
            project,
            branch,
            hive_store::HUMAN_AGENT.into(),
            TEST_NOW.into(),
            super::LandOpts {
                job: job_row(&s, &id),
                verify: true,
                by_hand: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(state, "landed", "{note}");
        let body = must_rows(
            &s,
            "SELECT body FROM posts WHERE kind = 'result' AND area = 'jobs' AND thread = lower(?) ORDER BY created_at DESC LIMIT 1",
            &[&id],
        )[0]
        .str("body");
        assert!(
            body.contains("Landed without a before/after report: 1 UI file changed (`page.css`)"),
            "{body}"
        );
    }
}

#[cfg(test)]
mod auto_stash_tests {
    use crate::test_helpers::*;
    use crate::test_helpers_daemon::{exec1, set_setting};

    /// A landing that fails after the owner's uncommitted work was auto-stashed pops
    /// the stash again: the work is back in the checkout and `git stash list` is
    /// empty, so a red branch never buries the owner's edits.
    #[test]
    fn failed_landing_restores_the_auto_stash() {
        let _serial = crate::test_helpers::serial();
        hive_bus::reset_default();
        let s = new_store();
        let (_, dir) = new_bare_repo(&s);
        join(&s, "aurora");
        set_setting(&s, "landing", "agents");
        // Green on main (no feature.txt), red once the branch is merged in.
        exec1(
            &s,
            "UPDATE projects SET verify_cmd = ? WHERE slug = 'proj'",
            &[&"test ! -e feature.txt"],
        );
        let proj = crate::board::project_by_slug(&s.conn().expect("conn"), "proj".into());

        let branch = "hive/aurora/red";
        run(&dir, &["git", "checkout", "-q", "-b", branch, "main"]);
        std::fs::write(std::path::Path::new(&dir).join("feature.txt"), b"feature\n").unwrap();
        run(&dir, &["git", "add", "-A"]);
        run(&dir, &["git", "commit", "-q", "-m", "add feature"]);
        run(&dir, &["git", "checkout", "-q", "main"]);
        let (j, _) = hive_board::add_job(
            &s,
            hive_board::JobInput {
                project: "proj".into(),
                kind: "task".into(),
                title: "red branch".into(),
                brief: "b".into(),
                tier: 1,
                created_by: "aurora".into(),
                ..Default::default()
            },
        )
        .unwrap_or_else(|err| panic!("{err}"));
        exec1(
            &s,
            "UPDATE jobs SET status = 'done', finished_at = ?, branch = ? WHERE id = ?",
            &[&TEST_NOW, &branch, &j.id],
        );

        let owner_work = b"# proj\n\nowner's work\n";
        let readme = std::path::Path::new(&dir).join("README.md");
        std::fs::write(&readme, owner_work).unwrap();

        let lines: Vec<String> = super::land_pending(&s, proj, "daemon", TEST_NOW, true, 0, true)
            .into_iter()
            .map(|r| format!("landing {} {}", r.state, r.note))
            .collect();
        let joined = lines.join("\n");
        if joined.contains("landing landed") {
            panic!("expected the landing to fail verify; lines={lines:?}");
        }
        let n = count(
            &s,
            "SELECT COUNT(*) AS n FROM events WHERE action = 'land.failed-verify' AND subject = ?",
            &[&branch],
        );
        if n != 1 {
            panic!("land.failed-verify events: {n}; lines={lines:?}");
        }

        let stash_list = run(&dir, &["git", "stash", "list"]);
        if stash_list.trim() != "" {
            panic!("auto-stash left behind after a failed landing: {stash_list:?}");
        }
        let restored = std::fs::read(&readme).unwrap();
        if restored != owner_work {
            panic!(
                "owner's uncommitted work not restored: {:?}",
                String::from_utf8_lossy(&restored)
            );
        }
        let status = run(
            &dir,
            &["git", "status", "--porcelain", "--untracked-files=no"],
        );
        if status.trim() != "M README.md" {
            panic!("checkout should show the owner's edit again: {status:?}");
        }
    }

    /// A landing whose stash pop conflicts with the landed commits keeps the owner's
    /// work in `git stash list` and leaves the checkout on the clean landed tree -
    /// no conflict markers - with the landing note saying where the work is.
    #[test]
    fn conflicting_pop_keeps_the_stash_and_a_clean_checkout() {
        let _serial = crate::test_helpers::serial();
        hive_bus::reset_default();
        let s = new_store();
        let (_, dir) = new_bare_repo(&s);
        join(&s, "aurora");
        set_setting(&s, "landing", "agents");
        exec1(
            &s,
            "UPDATE projects SET verify_cmd = ? WHERE slug = 'proj'",
            &[&"true"],
        );
        let proj = crate::board::project_by_slug(&s.conn().expect("conn"), "proj".into());

        let branch = "hive/aurora/readme";
        let readme = std::path::Path::new(&dir).join("README.md");
        run(&dir, &["git", "checkout", "-q", "-b", branch, "main"]);
        std::fs::write(&readme, b"# proj\n\nagent's line\n").unwrap();
        run(&dir, &["git", "add", "-A"]);
        run(&dir, &["git", "commit", "-q", "-m", "agent edits readme"]);
        run(&dir, &["git", "checkout", "-q", "main"]);
        let (j, _) = hive_board::add_job(
            &s,
            hive_board::JobInput {
                project: "proj".into(),
                kind: "task".into(),
                title: "readme branch".into(),
                brief: "b".into(),
                tier: 1,
                created_by: "aurora".into(),
                ..Default::default()
            },
        )
        .unwrap_or_else(|err| panic!("{err}"));
        exec1(
            &s,
            "UPDATE jobs SET status = 'done', finished_at = ?, branch = ? WHERE id = ?",
            &[&TEST_NOW, &branch, &j.id],
        );

        // The owner edits the same line the branch changes: the pop must conflict.
        std::fs::write(&readme, b"# proj\n\nowner's line\n").unwrap();

        let lines: Vec<String> = super::land_pending(&s, proj, "daemon", TEST_NOW, true, 0, true)
            .into_iter()
            .map(|r| format!("landing {} {}", r.state, r.note))
            .collect();
        let joined = lines.join("\n");
        if !joined.contains("landed") {
            panic!("expected the landing to land; lines={lines:?}");
        }
        let stash_list = run(&dir, &["git", "stash", "list"]);
        if !stash_list.contains("hive auto-stash before landing") {
            panic!("the conflicting pop should keep the stash entry: {stash_list:?}");
        }
        let tree = String::from_utf8_lossy(&std::fs::read(&readme).unwrap()).to_string();
        if tree.contains("<<<<<<<") || tree.contains(">>>>>>>") {
            panic!("landing left conflict markers in the checkout: {tree:?}");
        }
        let status = run(
            &dir,
            &["git", "status", "--porcelain", "--untracked-files=no"],
        );
        if status.trim() != "" {
            panic!("checkout should be on the clean landed tree: {status:?}");
        }
        let n = count(
            &s,
            "SELECT COUNT(*) AS n FROM events WHERE action = 'land.landed' AND subject = ? AND detail LIKE '%stash_held_seconds%' AND detail LIKE '%stayed in `git stash list`%'",
            &[&branch],
        );
        if n != 1 {
            panic!(
                "land.landed event should carry the stash note and held seconds: {n}; lines={lines:?}"
            );
        }
    }

    /// A pop that fails once while the landing unwinds is retried: a stale
    /// `index.lock` blocks the first `git stash pop`, a helper removes it during
    /// the retry wait, and the second pop puts the work back in the checkout.
    #[test]
    fn armed_drop_retries_the_pop_once() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap().to_string();
        run(&root, &["git", "init", "-q", "-b", "main"]);
        run(&root, &["git", "config", "user.email", "t@t"]);
        run(&root, &["git", "config", "user.name", "t"]);
        std::fs::write(tmp.path().join("a.txt"), "base\n").unwrap();
        run(&root, &["git", "add", "."]);
        run(&root, &["git", "commit", "-q", "-m", "base"]);
        std::fs::write(tmp.path().join("a.txt"), "edited\n").unwrap();
        run(&root, &["git", "stash", "push", "-q", "-m", "test"]);
        let id = run(&root, &["git", "rev-parse", "--verify", "refs/stash"])
            .trim()
            .to_string();
        let lock = tmp.path().join(".git").join("index.lock");
        std::fs::write(&lock, "").unwrap();
        let unlock = lock.clone();
        let helper = std::thread::spawn(move || {
            std::thread::sleep(super::AUTO_STASH_POP_RETRY_WAIT / 4);
            std::fs::remove_file(&unlock).unwrap();
        });
        let mut stash = super::AutoStash {
            root: root.clone(),
            armed: true,
            since: std::time::Instant::now(),
            id,
        };
        assert!(
            stash.restore(),
            "second pop succeeds after the lock is gone"
        );
        helper.join().unwrap();
        assert!(!stash.armed);
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("a.txt")).unwrap(),
            "edited\n"
        );
        assert_eq!(run(&root, &["git", "stash", "list"]).trim(), "");
    }

    /// Both pops failing leaves the entry in `git stash list` and reports false,
    /// so Drop logs the stash id instead of popping some other entry.
    #[test]
    fn armed_drop_leaves_the_stash_when_both_pops_fail() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap().to_string();
        run(&root, &["git", "init", "-q", "-b", "main"]);
        run(&root, &["git", "config", "user.email", "t@t"]);
        run(&root, &["git", "config", "user.name", "t"]);
        std::fs::write(tmp.path().join("a.txt"), "base\n").unwrap();
        run(&root, &["git", "add", "."]);
        run(&root, &["git", "commit", "-q", "-m", "base"]);
        std::fs::write(tmp.path().join("a.txt"), "edited\n").unwrap();
        run(&root, &["git", "stash", "push", "-q", "-m", "test"]);
        let id = run(&root, &["git", "rev-parse", "--verify", "refs/stash"])
            .trim()
            .to_string();
        std::fs::write(tmp.path().join(".git").join("index.lock"), "").unwrap();
        let mut stash = super::AutoStash {
            root: root.clone(),
            armed: true,
            since: std::time::Instant::now(),
            id: id.clone(),
        };
        assert!(!stash.restore());
        std::fs::remove_file(tmp.path().join(".git").join("index.lock")).unwrap();
        assert_eq!(
            run(&root, &["git", "stash", "list", "--format=%H"]).trim(),
            id,
            "the entry is still there for the owner"
        );
    }

    /// A checkout that already carries an older stash: the landing pops the entry
    /// it pushed and leaves the older one where it was, so the owner's tree never
    /// receives a stranger's stash with conflict markers (2026-10-04: a September
    /// auto-stash of files that no longer exist was popped onto the brain checkout).
    #[test]
    fn landing_pops_only_its_own_stash() {
        let _serial = crate::test_helpers::serial();
        hive_bus::reset_default();
        let s = new_store();
        let (_, dir) = new_bare_repo(&s);
        join(&s, "aurora");
        set_setting(&s, "landing", "agents");
        exec1(
            &s,
            "UPDATE projects SET verify_cmd = ? WHERE slug = 'proj'",
            &[&"true"],
        );
        let proj = crate::board::project_by_slug(&s.conn().expect("conn"), "proj".into());

        let branch = "hive/aurora/feature";
        run(&dir, &["git", "checkout", "-q", "-b", branch, "main"]);
        std::fs::write(std::path::Path::new(&dir).join("feature.txt"), b"feature\n").unwrap();
        run(&dir, &["git", "add", "-A"]);
        run(&dir, &["git", "commit", "-q", "-m", "add feature"]);
        run(&dir, &["git", "checkout", "-q", "main"]);
        let (j, _) = hive_board::add_job(
            &s,
            hive_board::JobInput {
                project: "proj".into(),
                kind: "task".into(),
                title: "feature branch".into(),
                brief: "b".into(),
                tier: 1,
                created_by: "aurora".into(),
                ..Default::default()
            },
        )
        .unwrap_or_else(|err| panic!("{err}"));
        exec1(
            &s,
            "UPDATE jobs SET status = 'done', finished_at = ?, branch = ? WHERE id = ?",
            &[&TEST_NOW, &branch, &j.id],
        );

        // An older stash from another day, with its own version of the README,
        // then the owner's uncommitted work on top.
        let readme = std::path::Path::new(&dir).join("README.md");
        std::fs::write(&readme, b"# proj\n\nan old stash\n").unwrap();
        run(&dir, &["git", "stash", "push", "-q", "-m", "old stash"]);
        let old_stash = run(&dir, &["git", "rev-parse", "refs/stash"]);
        let owner_work = b"# proj\n\nowner's work\n";
        std::fs::write(&readme, owner_work).unwrap();

        let lines: Vec<String> = super::land_pending(&s, proj, "daemon", TEST_NOW, true, 0, true)
            .into_iter()
            .map(|r| format!("landing {} {}", r.state, r.note))
            .collect();
        let joined = lines.join("\n");
        if !joined.contains("landed") {
            panic!("expected the landing to land; lines={lines:?}");
        }

        let stash_list = run(&dir, &["git", "stash", "list", "--format=%H"]);
        if stash_list.trim() != old_stash.trim() {
            panic!("only the older stash should remain: {stash_list:?}; lines={lines:?}");
        }
        let restored = std::fs::read(&readme).unwrap();
        if restored != owner_work {
            panic!(
                "owner's uncommitted work not restored: {:?}",
                String::from_utf8_lossy(&restored)
            );
        }
        let status = run(
            &dir,
            &["git", "status", "--porcelain", "--untracked-files=no"],
        );
        if status.trim() != "M README.md" {
            panic!("checkout should show the owner's edit again, no conflict: {status:?}");
        }
        if !std::path::Path::new(&dir).join("feature.txt").exists() {
            panic!("the landed branch should be in the checkout; lines={lines:?}");
        }
    }
}
