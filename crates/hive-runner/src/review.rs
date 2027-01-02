//! The pull request reviewer: every finished branch becomes a pull request
//! on the project's upstream (`task_pr.rs` and the job flow emit `land.pr`),
//! and a review agent, not the daemon, decides it. The maintenance pass
//! queues one `review` job per open Hive pull request, the agent works it
//! with the `hive review` commands (`review_cli.rs`), and ends with exactly
//! one verdict: merge, ask for changes, or hand it to the owner.
//!
//! The complexity rule ([`reasons_for`]) is computed here, in code, before
//! the job is queued: a pull request the owner asked to see (`review.merge`
//! `ask`), one touching a guarded path, or one not from a Hive branch is
//! reviewed all the same, but the agent may only hand it to the owner with
//! its findings. The rule lives in code rather than in the brief so the
//! agent cannot talk itself past it, and so the hub can show the owner why
//! a pull request waits for them. Size is not a reason ([`care_for`]): a
//! pull request over `review.max_files` / `review.max_lines`, or one that
//! mostly deletes, is read file by file and merged by the reviewer when
//! the whole diff is what the title and body say. On 2026-11-04 the two
//! pull requests size alone handed to the owner (a blog post with its
//! data, 81 dictionary entries) carried the reviewer's own "fine to merge"
//! and then waited a day for a click.
//!
//! One review job per project at a time: a review clones the project and
//! runs its check, and two reviews of pull requests that may conflict with
//! each other waste that work, so the next pull request waits for the
//! verdict on the first. A review job that ends without a verdict is a
//! `review.failed`; the pass queues one more attempt for the same head,
//! with the reason the first one failed in its brief and
//! [`RETRY_BUDGET_FACTOR`] times the time and steps. After a second
//! failure a small pull request with green checks and no reason of the
//! owner's ([`reasons_for`]) merges on its checks; any other goes to the
//! owner (TASK-212: #359, a 20-line green fix, held 17 pull requests
//! stacked on it because its two reviews ended without a verdict).

use serde_json::{Value, json};
use std::time::Duration;

use crate::util::Row;

/// The actor the daemon's own review events carry.
pub(crate) const ACTOR: &str = "daemon";
/// The job kind the reviewer queues (`hive_store::kinds`).
pub(crate) const KIND: &str = "review";
/// The source prefix of a review job: `review:<slug>:<number>`.
pub(crate) const SOURCE_PREFIX: &str = "review:";
/// The source prefix of the follow-up an `improve` job gets after a
/// `changes` verdict on a job or experiment pull request.
pub(crate) const FIX_SOURCE_PREFIX: &str = "pr-fix:";
/// Review attempts per pull request head before the owner is asked.
pub(crate) const MAX_ATTEMPTS: i64 = 2;
/// The reason a pull request goes to the owner after two failed reviews.
pub(crate) const FAILED_TWICE: &str = "the reviewer failed twice";
/// Review jobs per pull request head that may fail to check the head out
/// (`review.again` with `checkout`) before the owner is asked instead of
/// queueing another: a checkout that fails this often fails every time.
pub(crate) const MAX_CHECKOUT_FAILURES: i64 = 3;
/// Review jobs per pull request head that may end on a provider error
/// (`review.again` with `provider`) without counting as a failed review:
/// each waits longer (`failure::recover_backoff`: 5, 15, 45, 135 and 360
/// minutes, a little over nine hours together). Past it a provider error
/// counts like any other failure, so the wait ends.
pub(crate) const MAX_PROVIDER_WAITS: i64 = 5;
/// How many times the time (`minutes_per_job`) and the steps
/// (`harness.max_steps`) of a first review a retry gets, after a review
/// job ended without a verdict.
pub(crate) const RETRY_BUDGET_FACTOR: i32 = 2;
/// Minutes a review may take, written into the brief (no per-kind time
/// budget exists in the runner; `minutes_per_job` is global).
pub(crate) const REVIEW_MINUTES: i32 = 20;
/// A review is the owner's work ([`crate::jobs::OWNER_DRIVEN_SQL`]); the
/// number only orders it among the project's other owner-driven jobs.
const REVIEW_PRIORITY: i32 = 60;
const FOLLOW_UP_PRIORITY: i32 = 60;
const GH_TIMEOUT: Duration = Duration::from_secs(60);
const MERGE_TIMEOUT: Duration = Duration::from_secs(180);
/// The branch `hive review checkout` puts a pull request's head on.
pub(crate) fn review_branch(number: i64) -> String {
    format!("review/pr-{number}")
}

/// The events that end a pull request's review: once the newest of these
/// for a number is not `land.pr`, nothing is queued for it. `review.failed`
/// is not among them: a failed review is tried once more (`MAX_ATTEMPTS`).
/// `review.merge-wait` is: the reviewer said merge and the merge waits for
/// its checks or the forge ([`retry_merges`]), with no second review.
/// `review.again` (a waiting merge whose head moved on the forge) opens
/// the pull request for review again, as a `land.pr` does.
const STATE_ACTIONS: &str = "('land.pr', 'land.merged', 'land.pr-closed', 'review.merged', 'review.owner', 'review.changes', 'review.merge-wait', 'review.again')";

/// Whether the newest state event `action` leaves the pull request open
/// for review: a `land.pr`, or a `review.again`.
pub(crate) fn opens_review(action: &str) -> bool {
    action == "land.pr" || action == AGAIN_ACTION
}

/// Whether the newest state event `action` leaves the pull request open on
/// the forge, whoever it waits for: a review, its author, the owner or its
/// checks. Only a merge or a close ends it.
pub(crate) fn still_open(action: &str) -> bool {
    !matches!(action, "land.merged" | "land.pr-closed" | "review.merged")
}

/// An open Hive pull request as the newest `land.pr` for its number
/// describes it.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub(crate) struct OpenPr {
    pub number: i64,
    pub url: String,
    pub title: String,
    /// `task`, `job`, `experiment` or `proposed`; a `land.pr` without a
    /// kind and with a task is a task pull request (the first flow emitted
    /// no kind).
    pub kind: String,
    pub task: String,
    pub job: String,
    pub head: String,
    pub base: String,
    /// The pull request `base` is the head of, when the pull request stacks
    /// on one (`delivery.rs`); 0 when it targets the default branch.
    pub stack_on: i64,
    /// The head commit the pull request was last pushed at.
    pub sha: String,
    /// The event's sequence number: later verdicts are the ones after it.
    pub seq: i64,
}

impl OpenPr {
    fn from_event(seq: i64, detail: &Value) -> Self {
        let s = |k: &str| detail[k].as_str().unwrap_or_default().to_string();
        let task = s("task");
        let mut kind = s("kind");
        if kind.is_empty() {
            kind = if task.is_empty() { "job" } else { "task" }.to_string();
        }
        OpenPr {
            number: detail["number"].as_i64().unwrap_or(0),
            url: s("url"),
            title: s("title"),
            kind,
            task,
            job: s("job"),
            head: s("head"),
            base: s("base"),
            stack_on: detail["stack_on"].as_i64().unwrap_or(0),
            sha: s("to"),
            seq,
        }
    }
}

/// What a pull request stacks on, when it does not target the default
/// branch `def`: `#N` for the pull request below, or the base branch when
/// the `land.pr` did not name one. Such a pull request is reviewed and
/// merged after the one below, never before: merging it would merge it
/// into the branch below, not land it.
pub(crate) fn stacked_on(pr: &OpenPr, def: &str) -> Option<String> {
    if pr.base.is_empty() || pr.base == def {
        None
    } else if pr.stack_on != 0 {
        Some(format!("#{}", pr.stack_on))
    } else {
        Some(pr.base.clone())
    }
}

/// The open Hive pull requests of a project, oldest number first: every
/// number whose newest state event is a `land.pr`.
pub(crate) fn open_prs(q: &(impl crate::util::Querier + ?Sized), slug: &str) -> Vec<OpenPr> {
    pr_states(q, slug)
        .into_iter()
        .filter(|(action, _)| opens_review(action))
        .map(|(_, pr)| pr)
        .collect()
}

/// Every Hive pull request of a project with a `land.pr`, oldest number
/// first, with the newest state event that stands for it.
fn pr_states(q: &(impl crate::util::Querier + ?Sized), slug: &str) -> Vec<(String, OpenPr)> {
    read_pr_states(q, slug).unwrap_or_default()
}

#[cfg(test)]
thread_local! {
    /// Tests: every read through `read_pr_states` fails while set and the
    /// store's other reads go on, as when one read fails and the next one
    /// succeeds.
    static PR_STATES_UNREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// [`pr_states`], or why the store could not be read.
fn read_pr_states(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
) -> Result<Vec<(String, OpenPr)>, String> {
    #[cfg(test)]
    if PR_STATES_UNREAD.get() {
        return Err(format!(
            "the pull requests of {slug} could not be read: disk I/O error"
        ));
    }
    let rows = crate::util::query_rows(
        q,
        &format!(
            "SELECT seq, action, detail FROM events WHERE subject = ? AND action IN {STATE_ACTIONS} ORDER BY seq"
        ),
        &[&slug],
    )
    .map_err(|e| format!("the pull requests of {slug} could not be read: {e}"))?;
    let mut latest: std::collections::BTreeMap<i64, (String, Option<OpenPr>)> = Default::default();
    for r in rows {
        let detail: Value = serde_json::from_str(&r.str("detail")).unwrap_or(Value::Null);
        let Some(number) = detail["number"].as_i64() else {
            continue;
        };
        let action = r.str("action");
        let entry = latest.entry(number).or_insert((String::new(), None));
        entry.1 = opened_by(entry.1.take(), &action, r.int("seq") as i64, &detail);
        entry.0 = action;
    }
    Ok(latest
        .into_values()
        .filter_map(|(action, pr)| Some((action, pr?)))
        .collect())
}

/// The Hive pull requests of a project that are still open on the forge,
/// oldest number first: every number whose newest state event neither
/// merged nor closed it. Unlike [`open_prs`] (the ones open for review),
/// a pull request under a "changes" verdict, a waiting merge or a hand-off
/// to the owner is here too: its branch and its base are still the
/// forge's. `Err` when the store could not be read: no answer is not "none
/// open", and a merge that took it so would delete a branch another pull
/// request is based on.
pub(crate) fn forge_open_prs(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
) -> Result<Vec<OpenPr>, String> {
    Ok(read_pr_states(q, slug)?
        .into_iter()
        .filter(|(action, _)| still_open(action))
        .map(|(_, pr)| pr)
        .collect())
}

/// The pull request as its state events so far describe it: a `land.pr`
/// names it afresh; a `review.again` keeps it and moves its head to the
/// one the forge held when the waiting merge found it moved (the head the
/// next review reads, and the one its attempts are counted at). A wait for
/// the provider (`provider`) is no new push: the failed reviews before it
/// still belong to this head, so it leaves `seq` where it was.
fn opened_by(pr: Option<OpenPr>, action: &str, seq: i64, detail: &Value) -> Option<OpenPr> {
    match action {
        "land.pr" => Some(OpenPr::from_event(seq, detail)),
        AGAIN_ACTION => pr.map(|mut p| {
            p.sha = detail["head_sha"].as_str().unwrap_or_default().to_string();
            if detail["provider"].as_bool() != Some(true) {
                p.seq = seq;
            }
            p
        }),
        _ => pr,
    }
}

/// The newest `land.pr` of one number, open or not, with the action that
/// currently stands for it (`land.pr` when open).
pub(crate) fn pr_state(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
) -> Option<(OpenPr, String)> {
    let rows = crate::util::query_rows(
        q,
        &format!(
            "SELECT seq, action, detail FROM events WHERE subject = ? AND action IN {STATE_ACTIONS}
             AND json_extract(detail, '$.number') = ? ORDER BY seq"
        ),
        &[&slug, &number],
    )
    .unwrap_or_default();
    let last = rows.last()?;
    let mut pr = None;
    for r in &rows {
        let detail: Value = serde_json::from_str(&r.str("detail")).unwrap_or(Value::Null);
        pr = opened_by(pr, &r.str("action"), r.int("seq") as i64, &detail);
    }
    let action = last.str("action");
    // `review.again` stands for an open pull request, as `land.pr` does.
    let action = if action == AGAIN_ACTION {
        "land.pr".to_string()
    } else {
        action
    };
    Some((pr?, action))
}

/// What `gh pr view` says about a pull request: the fields the complexity
/// rule and the review brief read.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub(crate) struct PrView {
    pub number: i64,
    pub title: String,
    pub body: String,
    pub url: String,
    /// `OPEN`, `MERGED` or `CLOSED`.
    pub state: String,
    pub head: String,
    pub head_sha: String,
    pub base: String,
    pub author: String,
    pub additions: i64,
    pub deletions: i64,
    /// (path, additions, deletions) per changed file.
    pub files: Vec<(String, i64, i64)>,
    /// A draft (`isDraft`): the forge will not merge it.
    pub is_draft: bool,
    /// `mergeStateStatus`: `CLEAN`, `DIRTY` (conflicts), `BLOCKED` (a
    /// required check or review is missing), `BEHIND`, `UNSTABLE`,
    /// `HAS_HOOKS` or `UNKNOWN`; empty from an older gh.
    pub merge_state: String,
    /// How many checks the head reports (`statusCheckRollup` entries).
    pub checks: usize,
    /// The checks that failed, were cancelled, timed out or want action.
    pub failing_checks: Vec<String>,
    /// The same checks with how each ended: one GitHub cancelled is not one
    /// the code failed.
    #[serde(skip)]
    pub(crate) failed: Vec<crate::landing_pr::FailedCheck>,
    /// The checks still queued or running.
    pub pending_checks: Vec<String>,
}

impl PrView {
    pub(crate) fn from_json(v: &Value) -> Self {
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        let forge = crate::landing_pr::pr_state(v);
        PrView {
            number: v["number"].as_i64().unwrap_or(0),
            title: s("title"),
            body: s("body"),
            url: s("url"),
            state: s("state"),
            head: s("headRefName"),
            head_sha: s("headRefOid"),
            base: s("baseRefName"),
            author: v["author"]["login"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            additions: v["additions"].as_i64().unwrap_or(0),
            deletions: v["deletions"].as_i64().unwrap_or(0),
            files: v["files"]
                .as_array()
                .map(|fs| {
                    fs.iter()
                        .map(|f| {
                            (
                                f["path"].as_str().unwrap_or_default().to_string(),
                                f["additions"].as_i64().unwrap_or(0),
                                f["deletions"].as_i64().unwrap_or(0),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default(),
            is_draft: forge.is_draft,
            merge_state: forge.merge_state,
            checks: v["statusCheckRollup"].as_array().map(Vec::len).unwrap_or(0),
            failing_checks: forge.failing_checks,
            failed: forge.failed,
            pending_checks: forge.pending_checks,
        }
    }
}

/// The repository `gh --repo` wants for a project: the one the pull
/// request's url names (`OWNER/REPO`, or `HOST/OWNER/REPO` off github.com),
/// else the one the default branch's upstream points at, else the project's
/// recorded remote.
pub(crate) fn repo_of(project: &Row, pr_url: &str) -> String {
    if let Some(repo) = repo_from_pr_url(pr_url) {
        return repo;
    }
    let root = project.str("path");
    let def = crate::baseline::default_branch(project.clone());
    if !root.is_empty()
        && let Some((remote, _, _)) = crate::forge::tracking_of(&root, &def)
        && let Some(repo) = crate::landing_pr::repo_slug(&crate::forge::push_url(&root, &remote))
    {
        return repo;
    }
    crate::landing_pr::repo_slug(&project.str("remote")).unwrap_or_default()
}

/// `https://github.com/o/r/pull/7` -> `o/r`; another host keeps its name
/// in front, as `gh --repo` reads it.
pub(crate) fn repo_from_pr_url(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let mut segs = rest.split('/');
    let host = segs.next()?;
    let owner = segs.next()?;
    let repo = segs.next()?;
    if host.is_empty() || owner.is_empty() || repo.is_empty() || segs.next() != Some("pull") {
        return None;
    }
    Some(if host == "github.com" {
        format!("{owner}/{repo}")
    } else {
        format!("{host}/{owner}/{repo}")
    })
}

/// Whether gh's error says the account it ran as cannot see the repository
/// (the same reading as `pipeline.rs`): 404 for a repository the account
/// has no access to, 403 for one it may not write, 401 for a token that
/// is no longer good, and an account whose token cannot be read at all.
fn account_failed(err: &str) -> bool {
    crate::pipeline::account_failed(err)
}

fn gh_meta_key(slug: &str) -> String {
    format!("review-gh:{slug}")
}

/// Runs `gh <args> --repo <repo>` as the account that can see the
/// repository. The account that last worked for the project goes first
/// (the active login when none is remembered); when it cannot see the
/// repository every other logged-in account is tried once and the one that
/// answers is remembered for the project. gh runs in the store's home, not
/// in a checkout, so `pr merge --delete-branch` never touches a local
/// branch of the owner's checkout. Returns stdout, or the failure in words
/// (never the environment: a token is never put in words).
pub(crate) fn gh(
    s: &hive_store::Store,
    slug: &str,
    repo: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<String, String> {
    let mut argv: Vec<String> = std::iter::once("gh".to_string())
        .chain(args.iter().map(|a| a.to_string()))
        .collect();
    if !repo.is_empty() {
        argv.push("--repo".into());
        argv.push(repo.to_string());
    }
    let what = format!(
        "gh {}",
        args.iter().take(2).copied().collect::<Vec<_>>().join(" ")
    );
    let remembered = s.meta(&gh_meta_key(slug)).map(|m| m.0).unwrap_or_default();
    let run_env = |env: Vec<String>| -> Result<String, String> {
        let out = crate::proc::run_group(
            &hive_bus::CancellationToken::new(),
            &argv,
            &s.home,
            &env,
            &[],
            timeout,
        )
        .map_err(|e| format!("{what} could not start: {e}"))?;
        if out.timeout {
            return Err(format!(
                "{what} did not finish within {}s",
                timeout.as_secs()
            ));
        }
        if out.exit_code != 0 {
            return Err(format!(
                "{what} failed: {}",
                crate::run::squeeze(&format!("{} {}", out.stderr, out.stdout), 300)
            ));
        }
        Ok(out.stdout)
    };
    let run_as = |user: &str| -> Result<String, String> {
        let env = if user.is_empty() {
            crate::proc::environ()
        } else {
            crate::gh_auth::env_as(user)?
        };
        run_env(env)
    };
    // The GitHub App's token for this repository first (ADR-070 step 3);
    // a call it cannot make falls back to the machine's logins.
    if let Some(Ok(env)) = crate::gitapp::gh_env(s, repo) {
        match run_env(env) {
            Ok(out) => return Ok(out),
            Err(e) if !account_failed(&e) => return Err(e),
            Err(_) => {}
        }
    }
    let first = match run_as(&remembered) {
        Ok(out) => return Ok(out),
        Err(e) if !account_failed(&e) => return Err(e),
        Err(e) => e,
    };
    let logins = crate::gh_auth::logins();
    let mut candidates: Vec<String> = Vec::new();
    if !remembered.is_empty() && remembered != logins.active {
        candidates.push(String::new());
    }
    candidates.extend(logins.others(&remembered));
    for user in candidates {
        match run_as(&user) {
            Ok(out) => {
                let _ = s.set_meta(&gh_meta_key(slug), &user);
                return Ok(out);
            }
            Err(e) if account_failed(&e) => continue,
            Err(e) => return Err(e),
        }
    }
    Err(first)
}

/// `gh pr view` of one pull request: the fields the rule and brief read,
/// and what the forge says stands between it and its merge.
pub(crate) fn pr_view(
    s: &hive_store::Store,
    slug: &str,
    repo: &str,
    number: i64,
) -> Result<PrView, String> {
    let out = gh(
        s,
        slug,
        repo,
        &[
            "pr",
            "view",
            &number.to_string(),
            "--json",
            "number,title,body,url,state,headRefName,headRefOid,baseRefName,author,additions,deletions,files,isDraft,mergeStateStatus,statusCheckRollup",
        ],
        GH_TIMEOUT,
    )?;
    let v: Value = serde_json::from_str(out.trim())
        .map_err(|e| format!("gh pr view {number} answered no JSON: {e}"))?;
    Ok(PrView::from_json(&v))
}

/// `gh pr diff` of one pull request.
pub(crate) fn pr_diff(
    s: &hive_store::Store,
    slug: &str,
    repo: &str,
    number: i64,
) -> Result<String, String> {
    gh(
        s,
        slug,
        repo,
        &["pr", "diff", &number.to_string()],
        GH_TIMEOUT,
    )
}

/// Paths whose size says nothing about the review: build output and
/// lockfiles are regenerated, not written, so they do not count toward
/// `review.max_lines` (a hub rebuild alone is thousands of lines).
pub(crate) fn generated_path(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.ends_with(".lock")
        || name == "Cargo.lock"
        || name == "package-lock.json"
        || name.contains(".min.")
        || path
            .split('/')
            .any(|seg| matches!(seg, "dist" | "out" | "target"))
}

/// Paths a review agent may never merge a change to: the landing's refused
/// paths (`land.rs`: the constitution, the evaluators, STOP, the workflows,
/// and the owner's paths for a `hive/` branch), plus environment files,
/// anything named like a secret or a credential, and the CI configuration
/// of the other forges.
pub(crate) fn guarded_paths(files: &[String], head: &str) -> Vec<String> {
    let mut out = crate::land::refused_paths(files.to_vec(), head.to_string());
    for f in files {
        let name = f.rsplit('/').next().unwrap_or(f);
        let low = name.to_ascii_lowercase();
        let env_file =
            low.starts_with(".env") && !low.ends_with(".example") && !low.ends_with(".sample");
        let secret = [
            "secret",
            "credential",
            "password",
            ".pem",
            "id_rsa",
            "id_ed25519",
        ]
        .iter()
        .any(|w| low.contains(w));
        let ci = matches!(
            name,
            ".gitlab-ci.yml"
                | ".travis.yml"
                | "azure-pipelines.yml"
                | "Jenkinsfile"
                | "bitbucket-pipelines.yml"
        ) || f.starts_with(".circleci/");
        if (env_file || secret || ci) && !out.contains(f) {
            out.push(f.clone());
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Why the review agent may not merge this pull request itself; empty when
/// it may. Computed from `gh pr view` before the job is queued and again
/// by every verdict command, so the brief and the command agree.
pub(crate) fn reasons_for(s: &hive_store::Store, pr: &PrView) -> Vec<String> {
    let mut reasons = Vec::new();
    if s.setting("review.merge", "auto").trim() == "ask" {
        reasons.push("the owner asked to merge every pull request".to_string());
    }
    let paths: Vec<String> = pr.files.iter().map(|(p, _, _)| p.clone()).collect();
    for p in guarded_paths(&paths, &pr.head) {
        reasons.push(format!("touches {p}"));
    }
    // A change that has a face shows it before and after (`hive report`,
    // `landing.ui_report = require`); without that page it is the owner's.
    if let Some(why) = crate::ui_evidence::pr_report_reason(s, &pr.head, &paths) {
        reasons.push(why);
    }
    // Hive's own heads are `hive/...` (jobs, tasks, conversations; `pulse/...`
    // on a pull request opened before the rename) and `evolve/<id>` (a kept
    // experiment, already measured against its card); anything else was
    // pushed by a person or another tool and gets the owner.
    if !hive_head(&pr.head) {
        reasons.push(format!(
            "opened by a human/other tool (branch {})",
            if pr.head.is_empty() {
                "unknown"
            } else {
                &pr.head
            }
        ));
    }
    // A task that builds a Tier 2 decision record the owner has not
    // accepted is the owner's to merge: PR 280 built ADR-073 while it was
    // Proposed and the reviewer merged it by itself (TASK-147).
    reasons.extend(crate::record_gate::reasons(s, pr));
    reasons
}

/// What the reviewer must read with extra care: the shape of the change,
/// not a bar to merging it. More than `review.max_files` files or
/// `review.max_lines` lines (generated paths left out), or a change that
/// mostly deletes, is still the reviewer's to merge once every file of it
/// is explained by the title and body; what it cannot account for goes to
/// the owner through the verdict, as for any other pull request.
pub(crate) fn care_for(s: &hive_store::Store, pr: &PrView) -> Vec<String> {
    let mut care = Vec::new();
    let max_files = crate::util::setting_int(s, "review.max_files").max(1) as i64;
    let max_lines = crate::util::setting_int(s, "review.max_lines").max(1) as i64;
    let counted: Vec<&(String, i64, i64)> = pr
        .files
        .iter()
        .filter(|(p, _, _)| !generated_path(p))
        .collect();
    let files = counted.len() as i64;
    let added: i64 = counted.iter().map(|(_, a, _)| a).sum();
    let deleted: i64 = counted.iter().map(|(_, _, d)| d).sum();
    let lines = added + deleted;
    if files > max_files || lines > max_lines {
        care.push(format!(
            "{files} files / {lines} lines changed (the usual reading is {max_files} files / {max_lines} lines)"
        ));
    }
    if deleted > 200 && deleted > 2 * added {
        care.push(format!(
            "removes more than it adds ({deleted} lines removed, {added} added)"
        ));
    }
    care
}

/// True for a branch Hive itself pushes: `hive/<agent>/<job>`,
/// `hive/task-<id>`, `hive/chat-<id>` or an experiment's `evolve/<id>`. A
/// pull request opened before the rename has its head under `pulse/`; it
/// was Hive's then and is now, and calling it a person's would hand every
/// one of them to the owner.
pub(crate) fn hive_head(head: &str) -> bool {
    hive_store::agent_branch(head) || head.starts_with("evolve/")
}

/// The project's check command when the store knows one.
fn verify_cmd_of(s: &hive_store::Store, slug: &str) -> String {
    s.project(slug)
        .ok()
        .flatten()
        .map(|p| p.verify_cmd.trim().to_string())
        .unwrap_or_default()
}

/// The review job's brief: what the pull request is, whether it may be
/// merged by the agent, and the exact procedure ending in one verdict.
pub(crate) fn review_brief(
    slug: &str,
    pr: &OpenPr,
    view: &PrView,
    reasons: &[String],
    care: &[String],
    verify_cmd: &str,
) -> String {
    let n = pr.number;
    let title = if view.title.is_empty() {
        &pr.title
    } else {
        &view.title
    };
    let mut b = Vec::new();
    b.push(format!("Review pull request #{n} of {slug}: {title}"));
    b.push(pr.url.clone());
    let what = match pr.kind.as_str() {
        "task" => format!("the work of task {}", pr.task),
        "job" => format!("the branch of job {}", pr.job),
        "experiment" => "an experiment's branch".to_string(),
        "proposed" => "a branch proposed with hive land --propose".to_string(),
        other => format!("a {other} branch"),
    };
    b.push(format!(
        "This is a Hive pull request ({what}): head `{}` into `{}`.",
        view.head, view.base
    ));
    b.push(String::new());
    if reasons.is_empty() {
        b.push(
            "You may merge it yourself when it is correct, safe, in scope and its check is green."
                .into(),
        );
        if !care.is_empty() {
            b.push(format!(
                "Read it with extra care: {}. Size is not a reason to hand it over: go file by file, and merge only when every file is what the title and body say and the check is green; a file the body does not account for, or anything you cannot judge, goes to the owner with `hive review owner {n} --note`.",
                care.join("; ")
            ));
        }
    } else {
        b.push("You may NOT merge this pull request. Hand it to the owner because:".into());
        for r in reasons {
            b.push(format!("- {r}"));
        }
        b.push(format!(
            "Review it all the same and end with `hive review owner {n} --note \"<your findings>\"`: the note is what the owner reads before deciding."
        ));
    }
    b.push(String::new());
    if verify_cmd.is_empty() {
        b.push(format!(
            "The project's check: not recorded; `hive env show --project {slug}` or the README names it."
        ));
    } else {
        b.push(format!("The project's check: `{verify_cmd}`"));
    }
    b.push(String::new());
    b.push("Procedure, in this order, in this clone:".into());
    b.push(format!(
        "1. `hive review show {n}` - the title, body, changed files and the reasons above, then what was asked: the brief of the pull request's task or job, and the checks of its proof by number when it names one. The brief is the measure: a pull request's own body can say less than was asked."
    ));
    b.push(format!(
        "2. `hive review checkout {n}` - puts this clone on `{}`, the pull request's head. When it cannot, it records this review's verdict itself (`review.again`: a fresh review is queued, the owner is not asked); finish the job with what it said and give no other verdict.",
        review_branch(n)
    ));
    b.push(format!(
        "3. `hive review check {n}` - runs the project's check here, on the pull request's head, and records the head, the exit and the log. Do not run the check by hand instead: `hive review merge {n}` refuses without a green check of this head recorded for this review. A check that fails in one or two tests re-runs them alone once and is red only when one fails again; a red check is never merged. A check that could not run (a full disk, a verify lock that stayed held) records this review's verdict itself (`review.again`: a fresh review is queued, the owner is not asked); finish the job with what it said and give no other verdict."
    ));
    b.push(format!(
        "4. `hive review diff {n}` and read the whole diff as a reviewer: does it do what was asked (the brief `show` printed) and what the title and body say, is it correct, is it tested, does it touch anything the body does not explain (secrets, deletions, paths outside its scope), does it break a convention the README or an ADR states."
    ));
    b.push(format!(
        "   After the checkout, `hive review show {n}` and `hive review diff {n}` read the merge result (`git merge-tree --write-tree` of the base and the head): when the merge changes fewer of the files the forge lists, they say so and name the files already on the base. Those are not this pull request's change - a stacked or refreshed head with two merge bases makes the forge list them - so judge the merge result alone, and never hand it to the owner as larger than its title for files the base already holds."
    ));
    b.push("5. Exactly ONE verdict command:".into());
    if reasons.is_empty() {
        b.push(format!(
            "   - `hive review merge {n}` - correct, safe, in scope, check green: it merges on GitHub and records review.merged. The command reads the pull request on GitHub first and refuses, without a verdict, a head with no green `hive review check {n}` recorded (it names the check and its log), a head that moved since this review was queued, a draft, a failing or still running check, or a merge GitHub blocks; a refusal is not a failure, so read the reason and finish the job with it. Checks still running, or GitHub refusing the merge with a 5xx or an internal error, keep your verdict: the command says the merge waits, and the daemon merges once the checks pass or GitHub answers - finish the job, do not review again."
        ));
        b.push(format!(
            "   - `hive review changes {n} --note \"<the exact fixes>\"` - fixable: GitHub gets the request, and one follow-up job makes the fixes on the pull request's head; your note is its brief, so name files and what to change."
        ));
        b.push(format!(
            "   - `hive review owner {n} --note \"<your findings>\"` - a real decision (money, auth, data, dependencies, deploy, a surface no ADR covers), a conflict with the base, or anything you are not sure of."
        ));
    } else {
        b.push(format!(
            "   - `hive review owner {n} --note \"<your findings>\"` - the only verdict allowed for this pull request; `hive review merge {n}` refuses it."
        ));
    }
    b.push(format!(
        "6. `hive job finish $HIVE_JOB done --result 'SUMMARY: reviewed #{n}: <verdict> - <one line>'` (no `--branch`: a review leaves no branch)."
    ));
    b.push(String::new());
    b.push(format!(
        "Do not fix the code yourself: a fix is a `changes` note, and the follow-up job does it. Do not call gh or git push yourself: `hive review` talks to GitHub for you. Never merge a red check or a diff you did not read. A review takes at most {REVIEW_MINUTES} minutes; a job that ends without a verdict counts as a failed review."
    ));
    b.join("\n")
}

fn source_of(slug: &str, number: i64) -> String {
    format!("{SOURCE_PREFIX}{slug}:{number}")
}

/// Whether a job is a pull request review. A review's clone holds the
/// pull request's own commits once the agent runs `hive review checkout`,
/// so the run that carries it lands nothing: its outcome is the verdict.
pub(crate) fn is_review_job(job: &Row) -> bool {
    job.str("kind") == "review" && job.str("source").starts_with(SOURCE_PREFIX)
}

/// A queued or running review job of the project, when there is one.
fn active_review_job(q: &(impl crate::util::Querier + ?Sized), slug: &str) -> Option<Row> {
    crate::util::query_rows(
        q,
        "SELECT * FROM jobs WHERE project = ? AND kind = 'review' AND status IN ('queued', 'leased', 'waiting') ORDER BY created_at LIMIT 1",
        &[&slug],
    )
    .unwrap_or_default()
    .into_iter()
    .next()
}

/// The newest review job queued for one pull request, with the sequence
/// number of its `review.queued`: the event log orders attempts, where
/// `created_at` (to the second) cannot tell two apart.
pub(crate) fn newest_review_job(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
) -> Option<(Row, i64)> {
    let queued = crate::util::query_rows(
        q,
        "SELECT seq, json_extract(detail, '$.job') AS job FROM events WHERE subject = ? AND action = 'review.queued' AND json_extract(detail, '$.number') = ? ORDER BY seq DESC LIMIT 1",
        &[&slug, &number],
    )
    .unwrap_or_default()
    .into_iter()
    .next()?;
    let job = crate::util::query_rows(
        q,
        "SELECT * FROM jobs WHERE id = ? AND kind = 'review'",
        &[&queued.str("job")],
    )
    .unwrap_or_default()
    .into_iter()
    .next()?;
    Some((job, queued.int("seq") as i64))
}

/// The events of one number after a sequence number, actions only.
fn actions_after(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
    seq: i64,
    actions: &str,
) -> Vec<String> {
    crate::util::query_rows(
        q,
        &format!(
            "SELECT action FROM events WHERE subject = ? AND seq > ? AND action IN {actions} AND json_extract(detail, '$.number') = ? ORDER BY seq"
        ),
        &[&slug, &seq, &number],
    )
    .unwrap_or_default()
    .iter()
    .map(|r| r.str("action"))
    .collect()
}

/// How many review jobs were queued for the pull request at its current
/// head (`review.queued` events carrying that sha; those without a sha
/// count when the head is unknown). A review whose job could not check the
/// head out ended with its own `review.again` (`checkout`), and so did one
/// whose check could not run (`did_not_run`: a disk under
/// `daemon.min_free_mb`, a verify lock that stayed held) or that ended on a
/// provider error (`provider`, up to [`MAX_PROVIDER_WAITS`]): none is a
/// failed reading of the pull request, and none counts towards the
/// hand-over to the owner.
fn attempts_at(q: &(impl crate::util::Querier + ?Sized), slug: &str, pr: &OpenPr) -> i64 {
    let rows = crate::util::query_rows(
        q,
        "SELECT COALESCE(json_extract(detail, '$.sha'), '') AS sha, COALESCE(json_extract(detail, '$.job'), '') AS job FROM events WHERE subject = ? AND action = 'review.queued' AND json_extract(detail, '$.number') = ?",
        &[&slug, &pr.number],
    )
    .unwrap_or_default();
    let requeued: std::collections::BTreeSet<String> = crate::util::query_rows(
        q,
        "SELECT COALESCE(json_extract(detail, '$.job'), '') AS job FROM events WHERE subject = ? AND action = 'review.again' AND json_extract(detail, '$.number') = ? AND (json_extract(detail, '$.checkout') = 1 OR json_extract(detail, '$.did_not_run') = 1 OR json_extract(detail, '$.provider') = 1)",
        &[&slug, &pr.number],
    )
    .unwrap_or_default()
    .iter()
    .map(|r| r.str("job"))
    .filter(|j| !j.is_empty())
    .collect();
    rows.iter()
        .filter(|r| pr.sha.is_empty() || r.str("sha").is_empty() || r.str("sha") == pr.sha)
        .filter(|r| !requeued.contains(&r.str("job")))
        .count() as i64
}

/// Whether a review job ended because its model provider failed (`harness
/// stopped: provider_error`): that says nothing about the pull request. The
/// review pass alone queues the next review ([`settle_finished`]), so the
/// recovery pass leaves such a job to it (`recover::recovery_owned_elsewhere`).
pub(crate) fn provider_stopped(job: &Row) -> bool {
    is_review_job(job)
        && job.str("status") == "failed"
        && job
            .str("result")
            .to_lowercase()
            .contains("harness stopped: provider_error")
}

/// The provider waits recorded for the pull request at `head`
/// (`review.again` with `provider`), oldest first.
fn provider_waits_at(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
    head: &str,
) -> Vec<Value> {
    crate::util::query_rows(
        q,
        "SELECT detail FROM events WHERE subject = ? AND action = 'review.again' AND json_valid(detail)
         AND json_extract(detail, '$.number') = ? AND json_extract(detail, '$.provider') = 1
         AND COALESCE(json_extract(detail, '$.head_sha'), '') = ? ORDER BY seq",
        &[&slug, &number, &head],
    )
    .unwrap_or_default()
    .iter()
    .filter_map(|r| serde_json::from_str(&r.str("detail")).ok())
    .collect()
}

/// When the next review of the pull request at `head` may be queued, while
/// that is still ahead: the `due` of its newest provider wait.
fn provider_wait_until(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
    head: &str,
    now: &str,
) -> Option<String> {
    let due = provider_waits_at(q, slug, number, head).pop()?["due"]
        .as_str()?
        .to_string();
    (now < due.as_str()).then_some(due)
}

/// The errors of the review jobs that could not check the pull request's
/// current head out (`review.again` with `checkout` at `pr.sha`), oldest
/// first. A head that moves (a new `land.pr`, or a `review.again` at
/// another sha) starts the count again.
fn checkout_failures_at(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    pr: &OpenPr,
) -> Vec<String> {
    if pr.sha.is_empty() {
        return Vec::new();
    }
    crate::util::query_rows(
        q,
        "SELECT COALESCE(json_extract(detail, '$.note'), '') AS note FROM events WHERE subject = ? AND action = 'review.again' AND json_valid(detail)
         AND json_extract(detail, '$.number') = ? AND json_extract(detail, '$.checkout') = 1
         AND json_extract(detail, '$.head_sha') = ? ORDER BY seq",
        &[&slug, &pr.number, &pr.sha],
    )
    .unwrap_or_default()
    .iter()
    .map(|r| r.str("note"))
    .collect()
}

/// Pull request `pr` after [`MAX_CHECKOUT_FAILURES`] review jobs at its
/// head could not check it out: no further review is queued at that head
/// (a review job is spent for nothing each time), and the owner gets it
/// with the error in plain words. A new head is reviewed again.
fn hand_over_checkout(
    s: &hive_store::Store,
    project: &Row,
    pr: &OpenPr,
    failures: &[String],
    now: &str,
) -> String {
    let slug = project.str("slug");
    let error = failures.last().cloned().unwrap_or_default();
    let error = error
        .strip_prefix("the review job could not check out the pull request's head: ")
        .unwrap_or(&error)
        .trim()
        .to_string();
    let reason = format!(
        "{} review jobs could not check out its head {}: {error}",
        failures.len(),
        short(&pr.sha)
    );
    let note = format!(
        "Hive stopped queueing reviews of pull request #{} at {}: each of the last {} review jobs failed to put the head in its clone ({error}). Review it yourself, or push a new head; a new head is reviewed again.",
        pr.number,
        short(&pr.sha),
        failures.len()
    );
    hand_to_owner(
        s,
        project,
        pr,
        std::slice::from_ref(&reason),
        &note,
        ACTOR,
        now,
    );
    format!(
        "review {slug}: #{} handed to the owner: {reason}",
        pr.number
    )
}

/// The review job running this command (`HIVE_JOB`) when it is the one
/// queued for pull request `number` of `slug`.
pub(crate) fn running_review_job(s: &hive_store::Store, slug: &str, number: i64) -> Option<Row> {
    let id = std::env::var("HIVE_JOB").unwrap_or_default();
    if id.trim().is_empty() {
        return None;
    }
    let conn = s.conn().ok()?;
    let job = crate::jobs::job_row(&conn, id.trim().to_string());
    (is_review_job(&job) && job.str("source") == source_of(slug, number)).then_some(job)
}

/// A review job that could not put the pull request's head in its clone
/// (`hive review checkout`) ends with this verdict of its own:
/// `review.again` with `checkout: true`, the job and the error. The pull
/// request is open for review again at the same head, the next pass queues
/// a fresh review, and the attempt is not counted as a failed review
/// ([`attempts_at`]): a clone that cannot fetch is the harness's trouble,
/// never a reason to hand the pull request to the owner. Only the pull
/// request's own review job (`HIVE_JOB`) records it, and only while the
/// pull request is open for review; returns whether it did.
pub(crate) fn requeue_after_checkout(
    s: &hive_store::Store,
    slug: &str,
    view: &PrView,
    error: &str,
    actor: &str,
    now: &str,
) -> bool {
    let Some(job) = running_review_job(s, slug, view.number) else {
        return false;
    };
    let Some((pr, action)) = s.conn().ok().and_then(|q| pr_state(&q, slug, view.number)) else {
        return false;
    };
    if action != "land.pr" {
        return false;
    }
    let head = if view.head_sha.is_empty() {
        pr.sha.clone()
    } else {
        view.head_sha.clone()
    };
    event(
        s,
        now,
        actor,
        AGAIN_ACTION,
        slug,
        json!({"project": slug, "number": pr.number, "url": pr.url, "head_sha": head,
            "was": pr.sha, "checkout": true, "job": job.str("id"),
            "note": format!("the review job could not check out the pull request's head: {}", hive_cred::redact(error, &[]))}),
    );
    true
}

/// A review job whose `hive review check` could not run the project's check
/// (the verify prelude's own exits: a disk under `daemon.min_free_mb`, a
/// verify lock still held after `minutes_per_job`) ends with this verdict of
/// its own, as one that could not check the head out does:
/// `review.again` with `did_not_run: true`, the reason, the job and the
/// head the check was to run on. A check that did not run says nothing
/// about the pull request, so it is never a reason to hand it to the owner:
/// the next pass queues a fresh review of the same head - the daemon leases
/// it once the disk is back above the floor - and the attempt is not counted
/// as a failed review ([`attempts_at`]). Only the pull request's own review
/// job (`HIVE_JOB`) records it, and only while the pull request is open for
/// review; returns whether the job's verdict is this one (recorded now, or
/// by an earlier run of the check in the same job).
pub(crate) fn requeue_after_unrun_check(
    s: &hive_store::Store,
    slug: &str,
    view: &PrView,
    head_sha: &str,
    reason: &str,
    actor: &str,
    now: &str,
) -> bool {
    let Some(job) = running_review_job(s, slug, view.number) else {
        return false;
    };
    let Ok(conn) = s.conn() else {
        return false;
    };
    if requeued_by(&conn, slug, view.number, &job.str("id")) {
        return true;
    }
    let Some((pr, action)) = pr_state(&conn, slug, view.number) else {
        return false;
    };
    drop(conn);
    if action != "land.pr" {
        return false;
    }
    let head = [head_sha, view.head_sha.as_str(), pr.sha.as_str()]
        .into_iter()
        .find(|h| !h.is_empty())
        .unwrap_or_default()
        .to_string();
    event(
        s,
        now,
        actor,
        AGAIN_ACTION,
        slug,
        json!({"project": slug, "number": pr.number, "url": pr.url, "head_sha": head,
            "was": pr.sha, "did_not_run": true, "reason": reason, "job": job.str("id"),
            "note": format!("the review's check did not run ({reason}): a fresh review is queued at the same head")}),
    );
    true
}

/// Whether the newest state event of pull request `number` is a
/// `review.again` the review job `job` recorded because it could not check
/// the head out or its check could not run: that job has given its verdict.
pub(crate) fn requeued_by(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
    job: &str,
) -> bool {
    requeue_of(q, slug, number, job).is_some()
}

/// The note of the `review.again` the review job `job` recorded for pull
/// request `number` (see [`requeued_by`]), when it is the newest state event.
pub(crate) fn requeue_of(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
    job: &str,
) -> Option<String> {
    crate::util::query_rows(
        q,
        &format!(
            "SELECT action, detail FROM events WHERE subject = ? AND action IN {STATE_ACTIONS} AND json_extract(detail, '$.number') = ? ORDER BY seq DESC LIMIT 1"
        ),
        &[&slug, &number],
    )
    .unwrap_or_default()
    .first()
    .and_then(|r| {
        let d: Value = serde_json::from_str(&r.str("detail")).unwrap_or(Value::Null);
        (r.str("action") == AGAIN_ACTION
            && (d["checkout"].as_bool() == Some(true) || d["did_not_run"].as_bool() == Some(true))
            && d["job"].as_str() == Some(job))
        .then(|| d["note"].as_str().unwrap_or_default().to_string())
    })
}

/// A pull request handed to the owner (`review.owner`) on no reason of its
/// own (no complexity reason) right after a check of its head that did not
/// run (`did_not_run`: a disk under `daemon.min_free_mb`, a verify lock that
/// stayed held) was handed over for nothing: such a check says nothing
/// about the pull request. Reviews before [`requeue_after_unrun_check`]
/// existed did that, and the pull request then waited on the owner for
/// ever (an experiment's held the evolve lane for days). While the owner
/// has neither pressed Merge (`review.ask`) nor answered its merge question,
/// the hand-over is taken back: `review.again` (`did_not_run`, the review's
/// job, so the attempt is not counted) opens it for a fresh review of the
/// same head, and the owner's open merge question is answered so it leaves
/// their inbox. Returns the log lines.
fn reopen_unrun_handovers(s: &hive_store::Store, project: &Row, now: &str) -> Vec<String> {
    let slug = project.str("slug");
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    let mut reopened = Vec::new();
    for (action, pr) in pr_states(&conn, &slug) {
        if action != "review.owner" {
            continue;
        }
        if let Some(again) = unrun_handover(&conn, &slug, &pr) {
            reopened.push((pr, again));
        }
    }
    drop(conn);
    let mut lines = Vec::new();
    for (pr, (job, head, reason)) in reopened {
        let note = format!(
            "handed to the owner only because the review's check did not run ({reason}): taken back and queued for a fresh review at the same head"
        );
        event(
            s,
            now,
            ACTOR,
            AGAIN_ACTION,
            &slug,
            json!({"project": slug, "number": pr.number, "url": pr.url, "head_sha": head,
                "was": pr.sha, "did_not_run": true, "reason": reason, "job": job,
                "handover": true, "note": note}),
        );
        let answered = crate::delivery::answer_merge_question(
            s,
            &slug,
            pr.number,
            &format!(
                "#{} is no longer waiting for you: it was handed over only because its check did not run ({reason}); Hive reviews it again.",
                pr.number
            ),
            now,
        )
        .map(|n| format!("; {n}"))
        .unwrap_or_default();
        lines.push(format!("review {slug}: #{} {note}{answered}", pr.number));
    }
    lines
}

/// For a pull request whose newest state is `review.owner`: the review job,
/// the head and the reason when that hand-over is one
/// [`reopen_unrun_handovers`] takes back - no reasons of its own, the
/// newest check of that review did not run at the pull request's head, and
/// the owner neither pressed Merge since nor answered its merge question.
fn unrun_handover(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    pr: &OpenPr,
) -> Option<(String, String, String)> {
    let owner = crate::util::query_rows(
        q,
        "SELECT seq, at, detail FROM events WHERE subject = ? AND action = 'review.owner' AND json_extract(detail, '$.number') = ? ORDER BY seq DESC LIMIT 1",
        &[&slug, &pr.number],
    )
    .unwrap_or_default()
    .into_iter()
    .next()?;
    let owner_seq = owner.int("seq") as i64;
    let detail: Value = serde_json::from_str(&owner.str("detail")).unwrap_or(Value::Null);
    if detail["reasons"].as_array().is_some_and(|r| !r.is_empty()) {
        return None;
    }
    let queued = crate::util::query_rows(
        q,
        "SELECT seq FROM events WHERE subject = ? AND action = 'review.queued' AND json_extract(detail, '$.number') = ? AND seq < ? ORDER BY seq DESC LIMIT 1",
        &[&slug, &pr.number, &owner_seq],
    )
    .unwrap_or_default()
    .first()
    .map(|r| r.int("seq") as i64)
    .unwrap_or(0);
    let check = crate::util::query_rows(
        q,
        "SELECT detail FROM events WHERE subject = ? AND action = 'review.check' AND json_extract(detail, '$.number') = ? AND seq > ? AND seq < ? ORDER BY seq DESC LIMIT 1",
        &[&slug, &pr.number, &queued, &owner_seq],
    )
    .unwrap_or_default()
    .into_iter()
    .next()?;
    let check: Value = serde_json::from_str(&check.str("detail")).unwrap_or(Value::Null);
    let reason = check["did_not_run"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let head = check["head_sha"].as_str().unwrap_or_default().to_string();
    if reason.is_empty() || (!pr.sha.is_empty() && !head.is_empty() && head != pr.sha) {
        return None;
    }
    if !actions_after(q, slug, pr.number, owner_seq, "('review.ask')").is_empty() {
        return None;
    }
    let asked = format!("Merge pull request #{}?", pr.number);
    let titled = format!("Merge pull request #{}: %", pr.number);
    let answered = !crate::util::query_rows(
        q,
        "SELECT q.id FROM posts q WHERE q.project = ? AND q.kind = 'question' AND (q.summary = ? OR q.summary LIKE ?) AND q.date >= ?
         AND EXISTS (SELECT 1 FROM posts r WHERE r.on_post = q.id AND r.kind IN ('answer', 'result'))",
        &[&slug, &asked, &titled, &owner.str("at")],
    )
    .unwrap_or_default()
    .is_empty();
    if answered {
        return None;
    }
    let head = if head.is_empty() {
        pr.sha.clone()
    } else {
        head
    };
    Some((
        check["job"].as_str().unwrap_or_default().to_string(),
        head,
        reason,
    ))
}

fn event(s: &hive_store::Store, now: &str, actor: &str, action: &str, slug: &str, detail: Value) {
    if let Ok(conn) = s.conn() {
        crate::util::event_at(&conn, now, actor, action, slug, detail);
    }
}

/// Queues the review job of one pull request and records `review.queued`.
pub(crate) fn queue_review(
    s: &hive_store::Store,
    project: &Row,
    pr: &OpenPr,
    view: &PrView,
    reasons: &[String],
    now: &str,
) -> Result<Row, String> {
    let slug = project.str("slug");
    let title = if view.title.is_empty() {
        &pr.title
    } else {
        &view.title
    };
    // A head with two merge bases (stacked, refreshed) makes the forge list
    // files the base already holds: the size rule and the brief read what
    // the merge would change (TASK-193).
    let merged = merge_result_at_root(project, view).filter(|mr| mr.narrows(view));
    let sized = merged
        .as_ref()
        .map_or_else(|| view.clone(), |mr| mr.applied_to(view));
    let mut brief = review_brief(
        &slug,
        pr,
        view,
        reasons,
        &care_for(s, &sized),
        &verify_cmd_of(s, &slug),
    );
    if let Some(mr) = &merged {
        brief.push_str("\n\n");
        brief.push_str(&merge_result_note(view, mr).join("\n"));
    }
    // The proof the brief of the task or job asks for, and how a verdict
    // answers it.
    if let Some(note) = crate::review_proof::asked_of(s, &slug, pr.number)
        .ok()
        .and_then(|asked| crate::review_proof::brief_note(s, &asked))
    {
        brief.push_str("\n\n");
        brief.push_str(&note);
    }
    if let Some(note) = crate::new_project::review_note(s, &slug, &pr.task, &pr.job) {
        brief.push_str("\n\n");
        brief.push_str(&note);
    }
    // A retry after a review that ended without a verdict reads why the
    // first one failed, and gets a bigger budget to finish (TASK-212).
    let retry = s
        .conn()
        .ok()
        .and_then(|c| failed_review_at(&c, &slug, pr, &view.head_sha));
    if let Some(error) = &retry {
        brief.push_str("\n\n");
        brief.push_str(&retry_note(pr.number, error));
    }
    let (job, _) = crate::jobs::add_job(
        s,
        slug.clone(),
        KIND.into(),
        format!("Review PR #{}: {title}", pr.number),
        brief,
        0,
        REVIEW_PRIORITY,
        source_of(&slug, pr.number),
        ACTOR.into(),
        true,
    )
    .map_err(|e| format!("could not queue the review job: {e}"))?;
    let mut detail = json!({
        "project": slug, "number": pr.number, "url": pr.url, "job": job.str("id"),
        "kind": pr.kind, "reasons": reasons, "sha": view.head_sha,
    });
    if !pr.task.is_empty() {
        detail["task"] = json!(pr.task);
    }
    if let Some(error) = &retry {
        detail["retry"] = json!(error);
        detail["budget"] = json!(RETRY_BUDGET_FACTOR);
    }
    event(s, now, ACTOR, "review.queued", &slug, detail);
    Ok(job)
}

/// The error of the newest `review.failed` of pull request `pr` that ended
/// a review queued at `head` (the head unknown on either side counts), or
/// None when no review of this head has failed: the next review is then a
/// retry ([`retry_note`], [`budget_factor`]).
fn failed_review_at(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    pr: &OpenPr,
    head: &str,
) -> Option<String> {
    let head = if head.is_empty() {
        pr.sha.as_str()
    } else {
        head
    };
    crate::util::query_rows(
        q,
        "SELECT COALESCE(json_extract(f.detail, '$.error'), '') AS error,
                COALESCE((SELECT json_extract(qd.detail, '$.sha') FROM events qd
                   WHERE qd.subject = f.subject AND qd.action = 'review.queued' AND json_valid(qd.detail)
                     AND json_extract(qd.detail, '$.job') = json_extract(f.detail, '$.job')
                   ORDER BY qd.seq DESC LIMIT 1), '') AS sha
         FROM events f WHERE f.subject = ? AND f.action = 'review.failed'
           AND json_extract(f.detail, '$.number') = ? AND f.seq > ?
         ORDER BY f.seq DESC",
        &[&slug, &pr.number, &pr.seq],
    )
    .unwrap_or_default()
    .into_iter()
    .find(|r| head.is_empty() || r.str("sha").is_empty() || r.str("sha") == head)
    .map(|r| r.str("error"))
}

/// What a retried review reads after its brief: the reason the review
/// before it ended without a verdict, the bigger budget, and that it must
/// end with a verdict - a merge the forge refuses is a verdict to give
/// (`changes` or `owner`), not a reason to finish without one.
pub(crate) fn retry_note(number: i64, error: &str) -> String {
    format!(
        "This is a retry. The review before it ended without a verdict: {}\n\
         This review has {RETRY_BUDGET_FACTOR} times the time and steps of the first. End with one verdict whatever happens: when `hive review merge {number}` is refused (a conflict with the base, a red or missing check, a rule of the repository), give `hive review changes {number} --note` with what must change, or `hive review owner {number} --note` with why - never finish the job without a verdict. If this review also ends without one, a small pull request with green checks and nothing for the owner merges on its checks; any other goes to the owner.",
        crate::util::trunc(error.trim(), 600)
    )
}

/// How many times the time and steps of a first review the review job
/// `job` gets: [`RETRY_BUDGET_FACTOR`] for a retry after a review that
/// ended without a verdict (`review.queued` with `budget`), 1 otherwise.
pub(crate) fn budget_factor(q: &(impl crate::util::Querier + ?Sized), job: &Row) -> i32 {
    if !is_review_job(job) {
        return 1;
    }
    crate::util::query_rows(
        q,
        "SELECT COALESCE(json_extract(detail, '$.budget'), 1) AS budget FROM events
         WHERE action = 'review.queued' AND json_valid(detail) AND json_extract(detail, '$.job') = ?
         ORDER BY seq DESC LIMIT 1",
        &[&job.str("id")],
    )
    .unwrap_or_default()
    .first()
    .map(|r| r.int("budget"))
    .unwrap_or(1)
    .clamp(1, RETRY_BUDGET_FACTOR)
}

/// The maintenance pass over the projects' pull requests: honours the
/// owner's Merge clicks (`review.ask`), merges the approved pull requests
/// whose merge waited (`review.merge-wait`), records review jobs that
/// ended without a verdict, and queues one review job per project.
pub(crate) fn tend_reviews(s: &hive_store::Store, projects: &[Row], now: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for p in projects {
        if p.str("path").is_empty() {
            continue;
        }
        lines.extend(answer_lapses(s, p, now));
        lines.extend(answer_merge_yes(s, p));
        lines.extend(honour_asks(s, p, now));
        lines.extend(reopen_unrun_handovers(s, p, now));
        lines.extend(reconcile_failed_fixes(s, p, now));
        lines.extend(retry_merges(s, p, now));
        lines.extend(tend_project(s, p, now));
    }
    lines
}

/// The owner clicked Merge in the hub: the newest `review.ask` of a number
/// with no `review.merged` or `review.failed` after it is merged as the
/// owner, whatever the complexity rule says - at the head Hive held when
/// it was pressed: an ask a newer head outran ([`ask_outrun`]) lapses.
/// An ask the owner's `hive review merge N --by owner` left on a pull
/// request that moved since it was reviewed (`after_review`,
/// [`merge_for_owner`]) waits for the review of its head and is merged
/// once that review hands it over; a review that asks for changes drops it.
fn honour_asks(s: &hive_store::Store, project: &Row, now: &str) -> Vec<String> {
    let slug = project.str("slug");
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    let asks = crate::util::query_rows(
        &conn,
        "SELECT seq, detail FROM events WHERE subject = ? AND action = 'review.ask' ORDER BY seq",
        &[&slug],
    )
    .unwrap_or_default();
    // Per number, the newest ask: its seq, the head it was pressed for, and
    // whether it waits for that head's review first.
    let mut newest: std::collections::BTreeMap<i64, (i64, String, bool)> = Default::default();
    for a in asks {
        let detail: Value = serde_json::from_str(&a.str("detail")).unwrap_or(Value::Null);
        if detail["action"].as_str().unwrap_or("merge") != "merge" {
            continue;
        }
        if let Some(n) = detail["number"].as_i64() {
            let sha = detail["sha"].as_str().unwrap_or_default().to_string();
            let after_review = detail[AFTER_REVIEW].as_bool() == Some(true) && !sha.is_empty();
            newest.insert(n, (a.int("seq") as i64, sha, after_review));
        }
    }
    let mut lines = Vec::new();
    for (number, (seq, asked, after_review)) in newest {
        if ask_ended(&conn, &slug, number, seq, after_review) {
            continue;
        }
        // A click on a pull request somebody merged or closed on GitHub in
        // the meantime (the landing poll recorded it) asks for nothing.
        if matches!(
            pr_state(&conn, &slug, number).map(|(_, a)| a).as_deref(),
            Some("land.merged" | "land.pr-closed")
        ) {
            continue;
        }
        // The click was for the head the hub showed then. A newer head
        // Hive recorded since (pushed, its base merged in, found moved
        // while a merge waited, queued for review) is reviewed on its own;
        // the click does not merge it, even when its checks are green
        // before its verdict. The owner is told once, where they pressed.
        // A lapse is for good: an ask once told as lapsed is never honoured
        // again, even when the head comes back to the commit it was pressed
        // for (a force-push back, a review queued at a stale commit). The
        // owner's answer to the lapse ([`answer_lapses`]) or a new press is
        // a new ask.
        if ask_lapsed(s, &conn, &slug, number, seq) {
            continue;
        }
        if let Some(outrun) = ask_outrun(&conn, &slug, number, seq, &asked) {
            let _ = s.set_meta(&lapsed_key(&slug, number), &seq.to_string());
            let told = tell_lapsed(s, &conn, &slug, number, seq, &outrun, now);
            lines.push(format!(
                "review {slug}: #{number} not merged for the owner: Merge was pressed at {}, the pull request is at {} now ({}); it is reviewed again{told}",
                crate::recipe::short(&outrun.was, 12),
                crate::recipe::short(&outrun.head, 12),
                outrun.why,
            ));
            continue;
        }
        // Asked to merge after the review of its head: nothing until that
        // review hands it over (`review.owner`: the owner's rule, a reviewer
        // who failed twice). A reviewer's own merge, or its changes verdict,
        // ended the ask above.
        if after_review && !handed_over_after(&conn, &slug, number, seq) {
            continue;
        }
        match merge_as_owner(s, project, number, &asked, now) {
            Ok(url) => lines.push(format!(
                "review {slug}: #{number} merged for the owner {url}"
            )),
            // The ask stands and each pass tries again; a refusal that
            // says what the last pass said is not said again (one red
            // check wrote the same line 357 times in a day).
            Err(e) => {
                if refusal_is_new(s, &slug, number, seq, &e) {
                    lines.push(format!(
                        "review {slug}: #{number} could not be merged for the owner: {e}"
                    ));
                }
            }
        }
    }
    lines
}

/// Whether `why`, the reason the owner's ask at `seq` on `number` was not
/// merged this pass, differs from the one said for it last; it is noted as
/// said. Another ask (a new seq) or another reason is new.
fn refusal_is_new(s: &hive_store::Store, slug: &str, number: i64, seq: i64, why: &str) -> bool {
    let key = format!("review-owner-refused:{slug}:{number}");
    let said = format!("{seq}\n{why}");
    if s.meta(&key).map(|m| m.0).unwrap_or_default() == said {
        return false;
    }
    let _ = s.set_meta(&key, &said);
    true
}

/// The meta key that held the seq of the newest lapsed ask of a number
/// before `review.ask-lapsed` was recorded; still read for those.
fn lapsed_key(slug: &str, number: i64) -> String {
    format!("review-ask-lapsed:{slug}:{number}")
}

/// The event that says an owner's Merge lapsed: `ask` is the seq of the
/// `review.ask`, `was` the commit it was pressed for, `head` the one Hive
/// holds now, `post` the owner's question with the two answers.
pub(crate) const LAPSED_ACTION: &str = "review.ask-lapsed";

/// Whether the `review.ask` at `seq` lapsed already: a `review.ask-lapsed`
/// names it, or (before that event) the lapse mark does.
fn ask_lapsed(
    s: &hive_store::Store,
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
    seq: i64,
) -> bool {
    if s.meta(&lapsed_key(slug, number))
        .map(|m| m.0)
        .unwrap_or_default()
        == seq.to_string()
    {
        return true;
    }
    !crate::util::query_rows(
        q,
        "SELECT 1 AS one FROM events WHERE subject = ? AND action = 'review.ask-lapsed'
         AND json_extract(detail, '$.number') = ? AND json_extract(detail, '$.ask') = ? LIMIT 1",
        &[&slug, &number, &seq],
    )
    .unwrap_or_default()
    .is_empty()
}

/// The two answers of a lapse, as the owner picks them.
pub(crate) const LAPSE_MERGE: &str = "Merge this commit";
pub(crate) const LAPSE_WAIT: &str = "Wait for the review of the new commit";

/// The owner answered a lapse ([`tell_lapsed`]'s question): "Merge this
/// commit" asks for the merge of the commit the question named - a new
/// `review.ask` pinned to it, honoured on this pass like a press of Merge,
/// and lapsing in turn if the head moved again; "Wait for the review of the
/// new commit" asks nothing, the review goes on. Each answer is acted on
/// once.
fn answer_lapses(s: &hive_store::Store, project: &Row, now: &str) -> Vec<String> {
    let slug = project.str("slug");
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    let rows = crate::util::query_rows(
        &conn,
        "SELECT e.detail, d.answer, d.decided_by FROM events e JOIN decisions d ON d.post_id = json_extract(e.detail, '$.post')
         WHERE e.subject = ? AND e.action = 'review.ask-lapsed' ORDER BY e.seq",
        &[&slug],
    )
    .unwrap_or_default();
    let mut lines = Vec::new();
    for r in rows {
        let detail: Value = serde_json::from_str(&r.str("detail")).unwrap_or(Value::Null);
        let post = detail["post"].as_str().unwrap_or_default().to_string();
        let key = format!("review-ask-lapsed-answered:{post}");
        if post.is_empty() || s.meta(&key).is_ok_and(|m| !m.0.is_empty()) {
            continue;
        }
        let _ = s.set_meta(&key, now);
        let number = detail["number"].as_i64().unwrap_or(0);
        let head = detail["head"].as_str().unwrap_or_default().to_string();
        // A merge is the owner's alone: only the owner's own pick asks it.
        if r.str("answer") != LAPSE_MERGE || r.str("decided_by") != hive_store::HUMAN_AGENT {
            lines.push(format!(
                "review {slug}: #{number} the owner waits for the review of {}",
                crate::recipe::short(&head, 12)
            ));
            continue;
        }
        let Some((pr, action)) = pr_state(&conn, &slug, number) else {
            continue;
        };
        if matches!(
            action.as_str(),
            "land.merged" | "land.pr-closed" | "review.merged"
        ) {
            continue;
        }
        match hive_tasks::ask_merge(s, &slug, number, &pr.task, &head, hive_store::HUMAN_AGENT) {
            Ok(()) => lines.push(format!(
                "review {slug}: #{number} the owner picked {LAPSE_MERGE:?}: Merge asked for {}",
                crate::recipe::short(&head, 12)
            )),
            Err(e) => lines.push(format!(
                "review {slug}: #{number} the owner's {LAPSE_MERGE:?} was not asked: {e}"
            )),
        }
    }
    lines
}

/// The owner said yes to a merge question ([`notify_owner`]): the merge of
/// the commit the question named is asked for, once, like a press of Merge
/// (`review.ask`), and honoured on this pass. A head that moved since lapses
/// that ask and the owner is asked again ([`tell_lapsed`]); the forge's gate
/// ([`refusal_of`]) stands as for a press. Which yes counts is
/// [`hive_board::owner_asks::yes_asks_the_merge`]: the same test keeps the
/// decision from queueing a job. An ask that could not be written is tried
/// again on the next pass.
fn answer_merge_yes(s: &hive_store::Store, project: &Row) -> Vec<String> {
    let slug = project.str("slug");
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    let rows = crate::util::query_rows(
        &conn,
        "SELECT e.detail, d.post_id, d.words, d.decided_by, p.body FROM events e
         JOIN decisions d ON d.post_id = json_extract(e.detail, '$.post')
         JOIN posts p ON p.id = d.post_id
         WHERE e.subject = ? AND e.action = ? AND d.answer = 'yes' ORDER BY e.seq",
        &[&slug, &hive_board::owner_asks::MERGE_QUESTION_ACTION],
    )
    .unwrap_or_default();
    let mut lines = Vec::new();
    for r in rows {
        let post = r.str("post_id");
        let key = format!("review-owner-asked-answered:{post}");
        if s.meta(&key).is_ok_and(|m| !m.0.is_empty())
            || !hive_board::owner_asks::yes_asks_the_merge(
                &conn,
                &post,
                &r.str("body"),
                &r.str("words"),
                &r.str("decided_by"),
            )
        {
            continue;
        }
        let detail: Value = serde_json::from_str(&r.str("detail")).unwrap_or(Value::Null);
        let number = detail["number"].as_i64().unwrap_or(0);
        let head = detail["head"].as_str().unwrap_or_default().to_string();
        let Some((pr, action)) = pr_state(&conn, &slug, number) else {
            continue;
        };
        if !matches!(
            action.as_str(),
            "land.merged" | "land.pr-closed" | "review.merged"
        ) {
            if let Err(e) =
                hive_tasks::ask_merge(s, &slug, number, &pr.task, &head, hive_store::HUMAN_AGENT)
            {
                lines.push(format!(
                    "review {slug}: #{number} the owner said yes, but the merge was not asked: {e}"
                ));
                continue;
            }
            lines.push(format!(
                "review {slug}: #{number} the owner said yes: Merge asked for {}",
                crate::recipe::short(&head, 12)
            ));
        }
        let _ = s.set_meta(&key, &post);
    }
    lines
}

/// Merges a pull request as the owner (`review.merged` with `by: owner`),
/// bypassing the complexity rule: the hub's Merge button and `hive review
/// merge N --by owner` come here. The forge's own gate ([`refusal_of`])
/// is not bypassed: a red or running check, a draft, a blocked pull
/// request or a head that moved since the hub showed it is refused, and
/// the ask stands for the next pass. A failure of gh is a `review.failed`.
pub(crate) fn merge_as_owner(
    s: &hive_store::Store,
    project: &Row,
    number: i64,
    pressed: &str,
    now: &str,
) -> Result<String, String> {
    merge_pinned(s, project, number, None, pressed, "owner", ACTOR, now)
}

/// The `review.ask` field that makes an owner's merge wait for the review
/// of the head it names ([`merge_for_owner`]).
pub(crate) const AFTER_REVIEW: &str = "after_review";

/// What the owner's `hive review merge N --by owner` came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OwnerMerge {
    /// Merged on the forge; the pull request's url.
    Merged(String),
    /// The head moved since it was reviewed: it is reviewed again and the
    /// daemon merges it for the owner afterwards. The words say so.
    Reviewing(String),
}

/// The owner's `hive review merge N --by owner`, with the view the command
/// read: [`merge_pinned`] as the owner, except that a pull request whose
/// head moved since it was reviewed (or pushed) is not refused. That head
/// is opened for review (`review.again`) and the owner's yes is kept as a
/// `review.ask` pinned to it with `after_review`: [`honour_asks`] merges it
/// once the review of that head hands it over, and drops it when the
/// review merges it itself, asks for changes, or the head moves again
/// (the lapse the owner is asked about). Every other gate refuses as before
/// (TASK-212: `hive review merge 359 --by owner` failed with "the pull
/// request moved since it was reviewed", so the owner's yes could not get
/// through).
pub(crate) fn merge_for_owner(
    s: &hive_store::Store,
    project: &Row,
    number: i64,
    view: &PrView,
    actor: &str,
    now: &str,
) -> Result<OwnerMerge, String> {
    let tried = try_merge(s, project, number, Some(view), "", "owner", actor, now);
    let why = match tried {
        Tried::Refused(Gate::Moved, why) if !view.head_sha.is_empty() => why,
        other => {
            return settle_tried(s, project, number, other, actor, now).map(OwnerMerge::Merged);
        }
    };
    let slug = project.str("slug");
    let head = view.head_sha.clone();
    let known = s.conn().ok().and_then(|c| pr_state(&c, &slug, number));
    let (url, task) = known
        .as_ref()
        .map(|(p, _)| (p.url.clone(), p.task.clone()))
        .unwrap_or_default();
    let url = if url.is_empty() {
        view.url.clone()
    } else {
        url
    };
    // Open the moved head for review, unless Hive already holds it open
    // at that very head (a refresh it pushed itself).
    let open_at_head = known
        .as_ref()
        .is_some_and(|(p, action)| opens_review(action) && p.sha == head);
    if !open_at_head {
        let was = s
            .conn()
            .ok()
            .and_then(|c| seen_head(&c, &slug, number))
            .map(|h| h.sha)
            .unwrap_or_default();
        event(
            s,
            now,
            ACTOR,
            AGAIN_ACTION,
            &slug,
            json!({"project": slug, "number": number, "url": url,
                "head_sha": head, "was": was, "note": why, "owner_merge": true}),
        );
    }
    let mut detail = json!({
        "project": slug, "number": number, "action": "merge", "sha": head, AFTER_REVIEW: true,
    });
    if !task.is_empty() {
        detail["task"] = json!(task);
    }
    hive_bus::emit(s, actor, hive_tasks::MERGE_ASKED, &slug, detail)
        .map_err(|e| format!("could not keep the owner's merge of #{number}: {e}"))?;
    Ok(OwnerMerge::Reviewing(format!(
        "{why}; Hive merges it for you once the review of {} hands it over",
        crate::recipe::short(&head, 12)
    )))
}

/// Whether the owner's `review.ask` at `seq` was answered: a merge (or a
/// failed merge) after it. One kept until the review of its head
/// (`after_review`) also ends at that review's changes verdict, and not at
/// a review job that ended without a verdict (`review.failed` naming its
/// `job`): the next review, or the hand-over after the second, answers it.
fn ask_ended(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
    seq: i64,
    after_review: bool,
) -> bool {
    let sql = if after_review {
        "SELECT 1 AS one FROM events WHERE subject = ? AND seq > ? AND json_extract(detail, '$.number') = ?
         AND (action IN ('review.merged', 'review.changes')
              OR (action = 'review.failed' AND COALESCE(json_extract(detail, '$.job'), '') = ''))
         LIMIT 1"
    } else {
        "SELECT 1 AS one FROM events WHERE subject = ? AND seq > ? AND json_extract(detail, '$.number') = ?
         AND action IN ('review.merged', 'review.failed') LIMIT 1"
    };
    !crate::util::query_rows(q, sql, &[&slug, &seq, &number])
        .unwrap_or_default()
        .is_empty()
}

/// Whether pull request `number` was handed to the owner (`review.owner`)
/// after the event at `seq`.
fn handed_over_after(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
    seq: i64,
) -> bool {
    !actions_after(q, slug, number, seq, "('review.owner')").is_empty()
}

/// The head an event of a pull request records: the commit `land.pr`
/// pushed (`to`), the one a waiting merge found on the forge
/// (`review.again`, `head_sha`), or the one a review was queued at
/// (`review.queued`, `sha`).
const HEAD_ACTIONS: &str = "('land.pr', 'review.again', 'review.queued')";

fn head_of_event(action: &str, detail: &Value) -> String {
    let key = match action {
        "land.pr" => "to",
        AGAIN_ACTION => "head_sha",
        _ => "sha",
    };
    detail[key].as_str().unwrap_or_default().to_string()
}

/// An owner's Merge a newer head outran: the head it was pressed for, the
/// head Hive holds now, and why the head moved, in the owner's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outrun {
    pub was: String,
    pub head: String,
    pub why: String,
    /// The new head is Hive's own (its base merged in, or an empty commit
    /// that starts the checks again): nothing new to review in the work.
    pub refresh: bool,
}

/// Whether the owner's Merge (the `review.ask` at `seq`, pressed for
/// `asked`) was outrun by a newer head. The head it was for is the one the
/// ask stores (`sha`, written by the hub from the state it judged the press
/// on); an older ask without one is read as the newest head an event
/// recorded before it. It is outrun when the newest head Hive recorded is
/// another one - whether that event was written before the ask (a press
/// on a page that was a moment behind) or after it. None when nothing
/// moved, or when no head was known at the click (an older ask is
/// honoured as before, behind the forge's gate).
fn ask_outrun(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
    seq: i64,
    asked: &str,
) -> Option<Outrun> {
    let rows = crate::util::query_rows(
        q,
        &format!(
            "SELECT seq, action, detail FROM events WHERE subject = ? AND action IN {HEAD_ACTIONS}
             AND json_extract(detail, '$.number') = ? ORDER BY seq"
        ),
        &[&slug, &number],
    )
    .unwrap_or_default();
    let mut was = asked.to_string();
    // The head Hive holds now, and the event that first recorded it (a
    // review queued at a head a refresh pushed names the refresh).
    let mut current: Option<(String, String, Value)> = None;
    for r in rows {
        let detail: Value = serde_json::from_str(&r.str("detail")).unwrap_or(Value::Null);
        let action = r.str("action");
        let head = head_of_event(&action, &detail);
        if head.is_empty() {
            continue;
        }
        if asked.is_empty() && (r.int("seq") as i64) < seq {
            was = head.clone();
        }
        if current.as_ref().is_none_or(|(h, _, _)| *h != head) {
            current = Some((head, action, detail));
        }
    }
    let (head, action, detail) = current?;
    if was.is_empty() || head == was {
        return None;
    }
    Some(Outrun {
        was,
        head,
        why: moved_because(&action, &detail),
        refresh: action == "land.pr"
            && (restarted(&detail) || detail["refreshed"].as_bool() == Some(true)),
    })
}

/// Whether the head a `land.pr` recorded is an empty commit Hive pushed to
/// start the checks again (`delivery/restart.rs`): `restarted` names it.
fn restarted(detail: &Value) -> bool {
    detail["restarted"]
        .as_str()
        .is_some_and(|sha| !sha.is_empty() && detail["to"] == sha)
}

/// Why a pull request's head moved, read from the event that recorded the
/// new one, in the owner's words.
fn moved_because(action: &str, detail: &Value) -> String {
    match action {
        "land.pr" if restarted(detail) => {
            "Hive pushed an empty commit onto it so that its checks run again".to_string()
        }
        "land.pr" if detail["refreshed"].as_bool() == Some(true) => {
            "Hive merged its base into it so that it can merge".to_string()
        }
        "land.pr" if !detail["fix"].as_str().unwrap_or_default().is_empty() => format!(
            "job {} pushed a fix onto it",
            detail["fix"].as_str().unwrap_or_default()
        ),
        "land.pr" => "new commits were pushed to it".to_string(),
        AGAIN_ACTION => "a new commit reached it on GitHub while its merge waited".to_string(),
        _ => "a newer commit was queued for review".to_string(),
    }
}

/// Says once that the owner's press lapsed, and hands the pull request
/// back with answers to pick (`review.ask-lapsed` names the question): a
/// question for the owner - on the Sessions strip, whatever the pull
/// request carries - with "Merge this commit" (the commit it is at now)
/// and "Wait for the review of the new commit", the second recommended
/// unless the new commit is Hive's own refresh; plus a message on the
/// task's conversation for a task's pull request, or a note in the chat's
/// transcript for a conversation's. Returns the log line's tail.
fn tell_lapsed(
    s: &hive_store::Store,
    conn: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
    seq: i64,
    outrun: &Outrun,
    now: &str,
) -> String {
    let pr = pr_state(conn, slug, number).map(|(p, _)| p);
    let url = pr
        .as_ref()
        .map(|p| p.url.clone())
        .filter(|u| !u.is_empty())
        .map(|u| format!(" ({u})"))
        .unwrap_or_default();
    let was = crate::recipe::short(&outrun.was, 12);
    let head = crate::recipe::short(&outrun.head, 12);
    let text = format!(
        "Pull request #{number}{url} was not merged: your Merge was for commit {was}, and {} - it is at {head} now. \
         The new commit is reviewed on its own; pick an answer on the Sessions strip to merge it now, or press Merge again if it comes back to you.",
        outrun.why,
    );
    let merge =
        format!("{LAPSE_MERGE} - merges commit {head} now, as you, without waiting for its review");
    let wait = format!(
        "{LAPSE_WAIT} - the reviewer reads commit {head}; it is merged, or comes back to you if it is still yours"
    );
    let answers = hive_board::option_lines(
        &[&merge, &wait],
        if outrun.refresh { 0 } else { 1 },
        if outrun.refresh {
            "the new commit is Hive's own and adds no work; what you approved is unchanged"
        } else {
            "the new commit changes what you approved; let it be reviewed first"
        },
    );
    let title = pr
        .as_ref()
        .map(|p| p.title.clone())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| format!("commit {head}"));
    let body = format!(
        "{text}\n\nWas: commit {was} (your Merge)\nNow: commit {head} ({})\n\n{answers}",
        outrun.why
    );
    let post = crate::board::create_post(
        s,
        now.to_string(),
        crate::board::PostOpts {
            kind: "question".into(),
            project: slug.to_string(),
            area: "runner".into(),
            thread: "review".into(),
            summary: format!("Merge pull request #{number}: {title}? Your Merge lapsed"),
            body,
            agent: crate::board::actor_agent(s, ACTOR.to_string()),
            date: now.to_string(),
            for_owner: true,
            ..Default::default()
        },
    )
    .map(|p| p.str("id"))
    .unwrap_or_default();
    event(
        s,
        now,
        ACTOR,
        LAPSED_ACTION,
        slug,
        json!({"project": slug, "number": number, "ask": seq, "was": outrun.was,
            "head": outrun.head, "why": outrun.why, "refresh": outrun.refresh, "post": post}),
    );
    let mut told = if post.is_empty() {
        String::new()
    } else {
        format!("; asked the owner ({post})")
    };
    let task = pr.as_ref().map(|p| p.task.clone()).unwrap_or_default();
    if !task.is_empty() {
        told.push_str(
            &match hive_tasks::send_message(s, slug, &task, ACTOR, &text) {
                Ok(_) => format!("; task {task} told"),
                Err(e) => format!("; task {task} not told: {e}"),
            },
        );
        return told;
    }
    let conversation = land_pr_field(conn, slug, number, "conversation");
    if conversation.is_empty() {
        return told;
    }
    match s.chat_get(&conversation) {
        Ok(Some(c)) if c.status != "archived" => {}
        _ => return told,
    }
    told.push_str(&match s.chat_add_message(
        &conversation,
        "note",
        &text,
        &json!({"pr": {"number": number, "url": pr.map(|p| p.url).unwrap_or_default(), "state": "merge_lapsed", "post": post}}),
    ) {
        Ok(_) => format!("; conversation {conversation} told"),
        Err(e) => format!("; conversation {conversation} not told: {e}"),
    });
    told
}

/// A field of the newest `land.pr` of one pull request.
fn land_pr_field(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
    key: &str,
) -> String {
    crate::util::query_rows(
        q,
        "SELECT detail FROM events WHERE subject = ? AND action = 'land.pr'
         AND json_extract(detail, '$.number') = ? ORDER BY seq DESC LIMIT 1",
        &[&slug, &number],
    )
    .unwrap_or_default()
    .first()
    .and_then(|r| serde_json::from_str::<Value>(&r.str("detail")).ok())
    .and_then(|d| d[key].as_str().map(ToString::to_string))
    .unwrap_or_default()
}

/// The head of a pull request as Hive last saw it: the sha its newest
/// review was queued at (`review.queued`: what the reviewer read), or,
/// when no review was queued yet, the one its newest `land.pr` pushed
/// (what the hub shows the owner).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SeenHead {
    pub sha: String,
    /// The sha is the one a review was queued at.
    pub reviewed: bool,
}

fn seen_head(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
) -> Option<SeenHead> {
    let reviewed = crate::util::query_rows(
        q,
        "SELECT COALESCE(json_extract(detail, '$.sha'), '') AS sha FROM events WHERE subject = ? AND action = 'review.queued'
         AND json_extract(detail, '$.number') = ? AND COALESCE(json_extract(detail, '$.sha'), '') != '' ORDER BY seq DESC LIMIT 1",
        &[&slug, &number],
    )
    .unwrap_or_default()
    .into_iter()
    .next()
    .map(|r| r.str("sha"));
    if let Some(sha) = reviewed {
        return Some(SeenHead {
            sha,
            reviewed: true,
        });
    }
    pr_state(q, slug, number)
        .map(|(pr, _)| pr.sha)
        .filter(|sha| !sha.is_empty())
        .map(|sha| SeenHead {
            sha,
            reviewed: false,
        })
}

/// What kind of thing stands between a pull request and its merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    /// Merged or closed on the forge already: the landing poll records it.
    Settled,
    /// Only checks still queued or running: nothing failed yet, so a
    /// reviewer's merge verdict waits for them ([`merge_or_wait`]).
    Pending,
    /// The head moved since it was reviewed (or pushed): what the verdict
    /// approved is not what the forge would merge. Never merged; a
    /// waiting merge is reviewed again ([`retry_merges`]).
    Moved,
    /// A red check, a conflict, a rule of the repository, a draft: a person
    /// decides.
    Stop,
}

/// Why `gh pr merge` must not be asked for this pull request as the forge
/// shows it now, or None when nothing stands in the way: the head moved
/// since Hive reviewed (or pushed) it, it is a draft, a check failed or
/// still runs, or `mergeStateStatus` says the forge would refuse (`DIRTY`:
/// conflicts, `BLOCKED`: a rule of the repository, `BEHIND`: the base must
/// be merged in first). A pull request with no checks at all passes: the
/// project may have no CI, and the caller records that none reported.
/// The [`Gate`] says what kind of refusal it is.
fn refusal_of(view: &PrView, seen: Option<&SeenHead>) -> Option<(Gate, String)> {
    let n = view.number;
    let other = |why: String| Some((Gate::Stop, why));
    if !view.state.is_empty() && view.state != "OPEN" {
        return Some((
            Gate::Settled,
            format!(
                "pull request #{n} is {} on GitHub; nothing to merge",
                view.state.to_ascii_lowercase()
            ),
        ));
    }
    if let Some(seen) = seen
        && !view.head_sha.is_empty()
        && seen.sha != view.head_sha
    {
        let was = crate::recipe::short(&seen.sha, 12);
        let now = crate::recipe::short(&view.head_sha, 12);
        return Some((
            Gate::Moved,
            if seen.reviewed {
                format!(
                    "the pull request moved since it was reviewed: reviewed {was}, now {now}; it is reviewed again"
                )
            } else {
                format!(
                    "the pull request moved since Hive pushed it: pushed {was}, now {now}; it is reviewed again"
                )
            },
        ));
    }
    if view.is_draft {
        return other(format!(
            "pull request #{n} is a draft; GitHub does not merge a draft"
        ));
    }
    if !view.failing_checks.is_empty() {
        return other(format!(
            "pull request #{n} has failing checks: {}; a red check is never merged",
            view.failing_checks.join(", ")
        ));
    }
    if !view.pending_checks.is_empty() {
        return Some((
            Gate::Pending,
            format!(
                "pull request #{n} has checks pending: {}; it is merged when they are green",
                view.pending_checks.join(", ")
            ),
        ));
    }
    match view.merge_state.as_str() {
        "DIRTY" => other(format!(
            "pull request #{n} conflicts with its base (mergeStateStatus DIRTY); delivery merges the base in when that is clean"
        )),
        "BLOCKED" => other(format!(
            "pull request #{n} is blocked on GitHub (mergeStateStatus BLOCKED: a required check, review or rule of the repository is not met)"
        )),
        "BEHIND" => other(format!(
            "pull request #{n} is behind its base (mergeStateStatus BEHIND); the base must be merged in before GitHub takes it"
        )),
        _ => None,
    }
}

/// Whether the project expects checks on a pull request: `pipeline.watch`
/// is on and the checkout has a workflow under `.github/workflows`. A merge
/// with no check reported is fine without; with, it is recorded as such.
fn ci_expected(s: &hive_store::Store, project: &Row) -> bool {
    if s.setting(crate::pipeline::WATCH, "fix").trim() == "off" {
        return false;
    }
    let dir = std::path::Path::new(&project.str("path")).join(".github/workflows");
    std::fs::read_dir(dir)
        .map(|d| {
            d.flatten().any(|e| {
                let name = e.file_name().to_string_lossy().to_ascii_lowercase();
                name.ends_with(".yml") || name.ends_with(".yaml")
            })
        })
        .unwrap_or(false)
}

/// `gh pr view`, then `gh pr merge --merge --delete-branch
/// --match-head-commit <the head read>` (without `--delete-branch` while
/// an open pull request is based on its head: `branch_kept_for` names
/// them), then `review.merged`; on a gh failure of the merge `review.failed` with the
/// error. Returns the pull request's url. Refused before gh is asked to
/// merge, and without a `review.failed`: a pull request stacked on another
/// (its turn has not come), and whatever [`refusal_of`] names from the
/// forge's view - the head moved since it was reviewed, a draft, a red or
/// running check, a blocked or dirty merge state. None of these is a
/// failure of the merge; an owner's ask stands until the next pass finds
/// the pull request ready. The `review.merged` records the head sha merged
/// and how many checks reported (`no_checks` when none did although the
/// project has workflows). The daemon's callers go through
/// [`merge_for_owner`], [`merge_or_wait`] or [`merge_as_owner`]; the
/// tests call this.
#[cfg(test)]
pub(crate) fn merge(
    s: &hive_store::Store,
    project: &Row,
    number: i64,
    by: &str,
    actor: &str,
    now: &str,
) -> Result<String, String> {
    merge_pinned(s, project, number, None, "", by, actor, now)
}

/// [`merge`] with the `gh pr view` a caller has read (or `None`), pinned
/// to `pin`, the commit the owner pressed Merge for (empty: the head the
/// forge is read at).
#[allow(clippy::too_many_arguments)]
fn merge_pinned(
    s: &hive_store::Store,
    project: &Row,
    number: i64,
    viewed: Option<&PrView>,
    pin: &str,
    by: &str,
    actor: &str,
    now: &str,
) -> Result<String, String> {
    settle_tried(
        s,
        project,
        number,
        try_merge(s, project, number, viewed, pin, by, actor, now),
        actor,
        now,
    )
}

/// A merge attempt as a result: the url when it merged, the words why not
/// otherwise; a failed `gh pr merge` is recorded as `review.failed`.
fn settle_tried(
    s: &hive_store::Store,
    project: &Row,
    number: i64,
    tried: Tried,
    actor: &str,
    now: &str,
) -> Result<String, String> {
    match tried {
        Tried::Merged(url) => Ok(url),
        Tried::Refused(_, why) | Tried::Unread(why) | Tried::Outrun(why) => Err(why),
        Tried::Failed { url, error } => {
            let slug = project.str("slug");
            event(
                s,
                now,
                actor,
                "review.failed",
                &slug,
                json!({"project": slug, "number": number, "url": url, "error": error}),
            );
            Err(error)
        }
    }
}

/// What one merge attempt came to.
enum Tried {
    /// Merged: `review.merged` is recorded; the pull request's url.
    Merged(String),
    /// Not asked of gh: the gate ([`refusal_of`]) or the stack said no.
    Refused(Gate, String),
    /// `gh pr view` could not be read.
    Unread(String),
    /// `gh pr merge` failed; nothing is recorded yet.
    Failed { url: String, error: String },
    /// The forge refused `gh pr merge --match-head-commit`: a commit
    /// reached the pull request between the read and the merge. Nothing is
    /// merged; the new head is recorded (`review.again`) and reviewed on
    /// its own. The words say what moved.
    Outrun(String),
}

/// Whether a failed `gh pr merge --match-head-commit` says the head is no
/// longer the commit it was pinned to (GitHub: "Head branch was modified.
/// Review and try the merge again."). Not a failure that passes: the
/// commit that was approved is not the one the forge would merge.
pub(crate) fn forge_head_moved(error: &str) -> bool {
    let low = error.to_ascii_lowercase();
    low.contains("head branch was modified")
        || low.contains("expectedheadoid")
        || low.contains("expected head")
}

/// The merge itself: the gate, `gh pr merge --match-head-commit`, and
/// `review.merged` when it went through. The merge is pinned to `pin` (the
/// commit the owner pressed Merge for) or, when it is empty, to the head
/// the forge was read at: a forge holding another commit than `pin` is
/// refused before gh is asked, and a commit pushed between the read and
/// the merge makes the forge refuse it ([`Tried::Outrun`]). A failure is
/// returned, not recorded: [`merge_pinned`] records it as `review.failed`,
/// [`merge_or_wait`] may wait instead.
#[allow(clippy::too_many_arguments)]
fn try_merge(
    s: &hive_store::Store,
    project: &Row,
    number: i64,
    viewed: Option<&PrView>,
    pin: &str,
    by: &str,
    actor: &str,
    now: &str,
) -> Tried {
    let slug = project.str("slug");
    let (known, seen) = match s.conn().ok() {
        Some(c) => (
            pr_state(&c, &slug, number).map(|(pr, _)| pr),
            seen_head(&c, &slug, number),
        ),
        None => (None, None),
    };
    let def = crate::baseline::default_branch(project.clone());
    let url = known.as_ref().map(|p| p.url.clone()).unwrap_or_default();
    let repo = repo_of(project, &url);
    let stacked = known.as_ref().and_then(|p| stacked_on(p, &def));
    // The record can lag the forge: a pull request rebuilt by hand and
    // retargeted onto the default branch reads as stacked until the
    // delivery's next pass. Its base is read from the forge before the
    // merge is refused; one the forge has on the default branch lands
    // when merged (TASK-143).
    let view = match (viewed, &stacked) {
        (Some(v), _) => Ok(v.clone()),
        (None, Some(_)) => pr_view(s, &slug, &repo, number).map_err(|_| String::new()),
        (None, None) => pr_view(s, &slug, &repo, number),
    };
    if let Some(below) = stacked
        && !view
            .as_ref()
            .is_ok_and(|v| !def.is_empty() && v.base == def)
    {
        return Tried::Refused(
            Gate::Stop,
            format!("pull request #{number} is stacked on {below}; {below} must merge first"),
        );
    }
    let view = match view {
        Ok(v) => v,
        Err(e) => return Tried::Unread(e),
    };
    // The owner pressed Merge (or picked "Merge this commit") for the very
    // commit the forge holds: that it moved since the last review does not
    // stop it - the owner approved this commit - but every other gate does.
    let pressed_for_head = !pin.is_empty() && pin == view.head_sha;
    let refusal = match refusal_of(&view, seen.as_ref()) {
        Some((Gate::Moved, _)) if pressed_for_head => refusal_of(&view, None),
        other => other,
    };
    let off_pin = !pin.is_empty() && !view.head_sha.is_empty() && view.head_sha != pin;
    if let Some((gate, why)) = refusal {
        // A commit Hive has not recorded (pushed straight to the forge):
        // without this the owner's ask would wait on it with no word.
        if gate == Gate::Moved && off_pin {
            record_forge_head(s, &slug, number, &url, &view.head_sha, pin, &why, now);
        }
        return Tried::Refused(gate, why);
    }
    if off_pin {
        let why = format!(
            "the pull request moved since Merge was pressed: pressed {}, now {}; it is reviewed again",
            crate::recipe::short(pin, 12),
            crate::recipe::short(&view.head_sha, 12)
        );
        record_forge_head(s, &slug, number, &url, &view.head_sha, pin, &why, now);
        return Tried::Refused(Gate::Moved, why);
    }
    let pinned = if pin.is_empty() {
        view.head_sha.clone()
    } else {
        pin.to_string()
    };
    // A branch another open pull request is based on stays: GitHub closes
    // the pull requests whose base branch `--delete-branch` deletes, and a
    // closed one never reopens (#170 closed so when #168 merged). Delivery
    // moves them onto this one's base and deletes the branch after
    // (`delivery::retarget_stacked`).
    let head = if view.head.is_empty() {
        known.as_ref().map(|p| p.head.clone()).unwrap_or_default()
    } else {
        view.head.clone()
    };
    // Every pull request the forge still has open counts, whatever its
    // review said: one under a "changes" verdict (its fix job is running),
    // one whose approved merge waits, one handed to the owner (#267 closed
    // when #266 merged while its fix job ran).
    // A store that cannot say which are open keeps the branch: the merge
    // goes through, and delivery deletes the branch once a pass reads that
    // nothing is based on it (`delivery::delete_kept_head`).
    let (stacked_above, unread): (Vec<i64>, Option<String>) = if head.is_empty() {
        (Vec::new(), None)
    } else {
        match s
            .conn()
            .map_err(|e| format!("the store could not be opened: {e}"))
            .and_then(|c| forge_open_prs(&c, &slug))
        {
            Ok(open) => (
                open.into_iter()
                    .filter(|p| p.number != number && p.base == head)
                    .map(|p| p.number)
                    .collect(),
                None,
            ),
            Err(e) => (Vec::new(), Some(e)),
        }
    };
    let number_arg = number.to_string();
    let mut args = vec!["pr", "merge", number_arg.as_str(), "--merge"];
    if stacked_above.is_empty() && unread.is_none() {
        args.push("--delete-branch");
    }
    // Only the commit that was read (or pressed for) merges: a push onto
    // the pull request after the read makes the forge refuse it.
    if !pinned.is_empty() {
        args.extend(["--match-head-commit", pinned.as_str()]);
    }
    let result = gh(s, &slug, &repo, &args, MERGE_TIMEOUT);
    let job = std::env::var("HIVE_JOB").unwrap_or_default();
    match result {
        Ok(_) => {
            let mut detail = json!({"project": slug, "number": number, "url": url, "by": by,
                "head_sha": view.head_sha, "checks": view.checks});
            if !job.is_empty() {
                detail["job"] = json!(job);
            }
            if !stacked_above.is_empty() {
                detail["branch_kept_for"] = json!(stacked_above);
            }
            if let Some(why) = &unread {
                detail["branch_kept"] = json!(why);
            }
            if view.checks == 0 && ci_expected(s, project) {
                detail["no_checks"] = json!(true);
                detail["note"] = json!(
                    "merged with no checks reported, although the project has workflows under .github/workflows"
                );
            }
            event(s, now, actor, "review.merged", &slug, detail);
            Tried::Merged(url)
        }
        Err(e) if !pinned.is_empty() && forge_head_moved(&e) => {
            // Read the head the forge holds now, so Hive reviews that one.
            let head = pr_view(s, &slug, &repo, number)
                .map(|v| v.head_sha)
                .unwrap_or_default();
            let why = format!(
                "a commit reached the pull request after it was read: GitHub refused the merge at {}{}; it is reviewed again",
                crate::recipe::short(&pinned, 12),
                if head.is_empty() || head == pinned {
                    String::new()
                } else {
                    format!(", it is at {} now", crate::recipe::short(&head, 12))
                }
            );
            if !head.is_empty() && head != pinned {
                record_forge_head(s, &slug, number, &url, &head, &pinned, &why, now);
            }
            Tried::Outrun(why)
        }
        Err(e) => Tried::Failed {
            url,
            error: hive_cred::redact(&e, &[]),
        },
    }
}

/// The forge holds `head`, not the commit `was` a merge was pinned to:
/// `review.again` records it, so the pull request is open for review at
/// the new head and an owner's Merge pressed for `was` lapses. Written
/// once per head.
#[allow(clippy::too_many_arguments)]
fn record_forge_head(
    s: &hive_store::Store,
    slug: &str,
    number: i64,
    url: &str,
    head: &str,
    was: &str,
    why: &str,
    now: &str,
) {
    let known = s
        .conn()
        .ok()
        .and_then(|c| pr_state(&c, slug, number))
        .map(|(p, _)| p.sha)
        .unwrap_or_default();
    if known == head {
        return;
    }
    event(
        s,
        now,
        ACTOR,
        AGAIN_ACTION,
        slug,
        json!({"project": slug, "number": number, "url": url,
            "head_sha": head, "was": was, "note": why}),
    );
}

/// What a reviewer's merge verdict came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Merged on the forge; the pull request's url.
    Merged(String),
    /// The verdict stands and the merge waits (`review.merge-wait`): for
    /// checks still running, or for the forge after it refused the merge
    /// for a passing reason. The words say what is waited for.
    Waits(String),
}

/// Whether a failed `gh pr merge` (or `gh pr view`) failed for a reason
/// that passes on its own: GitHub answered 5xx or an internal error, a
/// rate limit (429, or a 403 that says so), the call timed out or lost its
/// connection (reset, refused, the network unreachable, no route to the
/// host, a broken pipe), or the base moved under the merge. A conflict, a red check,
/// a rule of the repository, a refused credential (401, 403) or a pull
/// request the forge does not know (404) does not.
pub(crate) fn passing_forge_error(error: &str) -> bool {
    static FIVE_XX: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)\b(http|status|error)[ :]*(5\d\d|429)\b|\b5\d\d (internal|bad gateway|service|gateway)",
        )
        .expect("5xx pattern")
    });
    // Go's net/http says a dropped connection as `EOF` / `unexpected EOF`.
    static EOF: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\bEOF\b").expect("EOF pattern"));
    let low = error.to_ascii_lowercase();
    FIVE_XX.is_match(error)
        || EOF.is_match(error)
        || [
            "internal server error",
            "bad gateway",
            "service unavailable",
            "gateway timeout",
            "something went wrong",
            "an internal error",
            "did not finish within",
            "base branch was modified",
            "connection reset",
            "connection refused",
            "error connecting",
            "network is unreachable",
            "no route to host",
            "broken pipe",
            "i/o timeout",
            "tls handshake timeout",
            "rate limit",
            "too many requests",
        ]
        .iter()
        .any(|m| low.contains(m))
}

/// The reviewer's merge verdict: [`merge_pinned`], except that a verdict
/// the forge cannot honour yet for a passing reason is kept rather than
/// failed. Checks still running record `review.merge-wait` (`waiting:
/// checks`) and the pass merges once they pass; a `gh pr merge` (or `gh pr
/// view`) that failed for a passing reason ([`passing_forge_error`])
/// records it (`waiting: forge`) and the pass tries again on the recovery
/// back-off ([`retry_merges`]). Neither queues a new review nor asks the
/// owner. Everything else - a conflict, a red check, a rule of the
/// repository, a moved head - is refused or failed as before.
pub(crate) fn merge_or_wait(
    s: &hive_store::Store,
    project: &Row,
    number: i64,
    viewed: Option<&PrView>,
    by: &str,
    actor: &str,
    now: &str,
) -> Result<Verdict, String> {
    let slug = project.str("slug");
    let head = viewed.map(|v| v.head_sha.as_str()).unwrap_or_default();
    let wait = |waiting: &str, error: &str, attempt: i64| {
        Verdict::Waits(start_wait(
            s, &slug, number, head, waiting, error, attempt, by, actor, now,
        ))
    };
    match try_merge(s, project, number, viewed, "", by, actor, now) {
        Tried::Merged(url) => Ok(Verdict::Merged(url)),
        Tried::Refused(Gate::Pending, why) => Ok(wait("checks", &why, 0)),
        Tried::Unread(e) if passing_forge_error(&e) => Ok(wait("forge", &e, 1)),
        Tried::Refused(_, why) | Tried::Unread(why) | Tried::Outrun(why) => Err(why),
        Tried::Failed { error, .. } if passing_forge_error(&error) => Ok(wait("forge", &error, 1)),
        Tried::Failed { url, error } => {
            event(
                s,
                now,
                actor,
                "review.failed",
                &slug,
                json!({"project": slug, "number": number, "url": url, "error": error}),
            );
            Err(error)
        }
    }
}

/// The reviewer's merge verdict when `gh pr view` itself failed for a
/// passing reason before anything could be judged (`hive review merge`
/// reads the pull request first): the verdict stands as a forge wait, its
/// first try spent, and [`retry_merges`] reads the pull request again -
/// the owner's rule ([`reasons_for`]) and the forge's gate included -
/// before anything is merged. Returns the words of what is waited for.
pub(crate) fn wait_unread(
    s: &hive_store::Store,
    project: &Row,
    number: i64,
    error: &str,
    by: &str,
    actor: &str,
    now: &str,
) -> String {
    start_wait(
        s,
        &project.str("slug"),
        number,
        "",
        "forge",
        error,
        1,
        by,
        actor,
        now,
    )
}

/// Records the first `review.merge-wait` of a verdict: the wait starts now.
#[allow(clippy::too_many_arguments)]
fn start_wait(
    s: &hive_store::Store,
    slug: &str,
    number: i64,
    head_sha: &str,
    waiting: &str,
    error: &str,
    attempt: i64,
    by: &str,
    actor: &str,
    now: &str,
) -> String {
    let url = s
        .conn()
        .ok()
        .and_then(|c| pr_state(&c, slug, number))
        .map(|(p, _)| p.url)
        .unwrap_or_default();
    let w = MergeWait {
        number,
        url,
        by: by.to_string(),
        reviewer: actor.to_string(),
        head_sha: head_sha.to_string(),
        waiting: waiting.to_string(),
        error: error.to_string(),
        attempt,
        due: String::new(),
        since: now.to_string(),
        last: false,
    };
    record_wait(s, slug, w, actor, now)
}

/// A merge verdict that waits, as its `review.merge-wait` event carries it.
#[derive(Debug, Clone, Default, PartialEq)]
struct MergeWait {
    number: i64,
    url: String,
    /// Who the merge is for (`review.merged`'s `by`).
    by: String,
    /// The reviewer whose verdict it is.
    reviewer: String,
    head_sha: String,
    /// `checks` (a check still runs) or `forge` (GitHub refused the merge,
    /// or could not be read, for a passing reason).
    waiting: String,
    /// The refusal or gh's error: the forge's last answer.
    error: String,
    /// How many times the forge failed the merge so far - refused it or
    /// could not be read (0 while checks run and nothing failed).
    attempt: i64,
    /// When the next merge is tried; empty: on every pass.
    due: String,
    /// When the verdict started to wait: the time bound counts from it.
    since: String,
    /// The wait is past its hours and its last try is still to come: the
    /// read before it failed for a passing reason, so the try waits for
    /// `due` like any other instead of being made at once.
    last: bool,
}

impl MergeWait {
    fn from_detail(d: &Value) -> Self {
        let s = |k: &str| d[k].as_str().unwrap_or_default().to_string();
        MergeWait {
            number: d["number"].as_i64().unwrap_or(0),
            url: s("url"),
            by: s("by"),
            reviewer: s("reviewer"),
            head_sha: s("head_sha"),
            waiting: s("waiting"),
            error: s("error"),
            attempt: d["attempt"].as_i64().unwrap_or(0),
            due: s("due"),
            since: s("since"),
            last: d["last"].as_bool().unwrap_or(false),
        }
    }
}

/// The forge's answer without gh's prefix, as the one line shows it.
fn forge_answer(error: &str) -> String {
    crate::run::squeeze(
        error
            .strip_prefix("gh pr merge failed: ")
            .or_else(|| error.strip_prefix("gh pr view failed: "))
            .unwrap_or(error),
        120,
    )
}

/// The one line that says what a waiting merge waits for: the Sessions
/// page shows it under the pull request (the event's `note`) and the
/// daemon log prints it.
fn wait_words(w: &MergeWait) -> String {
    if w.waiting == "checks" {
        let names = w
            .error
            .split_once("checks pending: ")
            .map(|(_, rest)| rest.split(';').next().unwrap_or(rest).trim().to_string())
            .unwrap_or_default();
        if names.is_empty() {
            "approved; the merge waits for the checks still running".to_string()
        } else {
            format!("approved; the merge waits for the checks still running ({names})")
        }
    } else {
        format!(
            "approved; GitHub refused the merge ({}); retried at {} (attempt {})",
            forge_answer(&w.error),
            w.due,
            w.attempt + 1
        )
    }
}

/// Records `review.merge-wait` for `w`, its `due` set from the recovery
/// back-off when the forge refused (5, 15, 45, 135 minutes, then 6 hours);
/// returns the words of what is waited for.
fn record_wait(
    s: &hive_store::Store,
    slug: &str,
    mut w: MergeWait,
    actor: &str,
    now: &str,
) -> String {
    w.due = if w.waiting == "forge" {
        crate::util::format_iso(
            crate::util::must_iso(now)
                + chrono::Duration::from_std(crate::failure::recover_backoff(
                    (w.attempt - 1).max(0) as i32,
                ))
                .unwrap_or_else(|_| chrono::Duration::zero()),
        )
    } else {
        String::new()
    };
    if w.since.is_empty() {
        w.since = now.to_string();
    }
    let words = wait_words(&w);
    event(
        s,
        now,
        actor,
        "review.merge-wait",
        slug,
        json!({"project": slug, "number": w.number, "url": w.url, "by": w.by,
            "reviewer": w.reviewer, "head_sha": w.head_sha, "waiting": w.waiting,
            "error": w.error, "attempt": w.attempt, "due": w.due, "since": w.since,
            "last": w.last, "note": words}),
    );
    words
}

/// The pull requests whose reviewer's merge waits: the newest state event
/// of the number is a `review.merge-wait`. (seq, wait) oldest number first.
fn waiting_merges(q: &(impl crate::util::Querier + ?Sized), slug: &str) -> Vec<(i64, MergeWait)> {
    let rows = crate::util::query_rows(
        q,
        &format!(
            "SELECT seq, action, detail FROM events WHERE subject = ? AND action IN {STATE_ACTIONS} ORDER BY seq"
        ),
        &[&slug],
    )
    .unwrap_or_default();
    let mut latest: std::collections::BTreeMap<i64, (i64, String, Value)> = Default::default();
    for r in rows {
        let detail: Value = serde_json::from_str(&r.str("detail")).unwrap_or(Value::Null);
        if let Some(n) = detail["number"].as_i64() {
            latest.insert(n, (r.int("seq") as i64, r.str("action"), detail));
        }
    }
    latest
        .into_values()
        .filter(|(_, action, _)| action == WAIT_ACTION)
        .map(|(seq, _, d)| (seq, MergeWait::from_detail(&d)))
        .collect()
}

/// The event a reviewer's merge verdict that waits records.
pub(crate) const WAIT_ACTION: &str = "review.merge-wait";

/// The event that ends a merge wait whose head moved on the forge: the
/// pull request is open for review again at the new head, as after a
/// `land.pr`, with no merge.
pub(crate) const AGAIN_ACTION: &str = "review.again";

/// How many times the forge may fail an approved merge (refuse it, or not
/// be read) before the wait ends.
pub(crate) const WAIT_TRIES: &str = "review.merge_wait_tries";
/// How many hours an approved merge may wait, for its checks or for the
/// forge, before the wait ends.
pub(crate) const WAIT_HOURS: &str = "review.merge_wait_hours";

/// The bounds of a merge wait: (tries, hours), each at least 1.
fn wait_bounds(s: &hive_store::Store) -> (i64, i64) {
    (
        s.setting_int(WAIT_TRIES).max(1),
        s.setting_int(WAIT_HOURS).max(1),
    )
}

/// Why the wait `w` ends at `now`, when it reached one of its bounds:
/// `tries` failures of the forge, or `hours` since it began. `failures`
/// counts the one just met.
fn wait_spent(w: &MergeWait, failures: i64, tries: i64, hours: i64, now: &str) -> Option<String> {
    if failures >= tries {
        return Some(format!(
            "the forge failed the approved merge {failures} time(s) (review.merge_wait_tries = {tries})"
        ));
    }
    if !w.since.is_empty()
        && crate::util::must_iso(now)
            >= crate::util::must_iso(&w.since) + chrono::Duration::hours(hours)
    {
        return Some(format!(
            "the approved merge waited since {} (review.merge_wait_hours = {hours})",
            w.since
        ));
    }
    None
}

fn wait_logged_key(slug: &str, number: i64) -> String {
    format!("review-wait-logged:{slug}:{number}")
}

/// The pass over merge verdicts that wait (`review.merge-wait`): once due,
/// the pull request is read again, the owner's rule ([`reasons_for`]) is
/// applied again (a reviewer's merge only), and it is merged when the gate
/// is clear - no new review run, no owner. Checks still running keep it
/// waiting (read on every pass); a passing forge error - of the merge or
/// of the read - waits for the next step of the recovery back-off. A wait
/// is bounded: after `review.merge_wait_tries` failures of the forge, or
/// `review.merge_wait_hours` since it began, it ends ([`give_up_wait`]):
/// the pull request goes to the owner and the project's lead is told once,
/// with the forge's last answer; a forge wait first found past its hours
/// with tries left makes one last try before it ends. A head that moved on the forge ends the
/// wait with `review.again` and a new review, no merge. A gate that turned
/// (a failed check, a conflict, a rule of the repository), a merge or read
/// error that does not pass, or a rule of the owner hands the pull request
/// to the owner as a refused merge always did. A pull request merged or
/// closed on the forge meanwhile is left to the landing poll. Each wait is
/// said once in the daemon log.
fn retry_merges(s: &hive_store::Store, project: &Row, now: &str) -> Vec<String> {
    let slug = project.str("slug");
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    let (tries, hours) = wait_bounds(s);
    let mut lines = Vec::new();
    for (_, w) in waiting_merges(&conn, &slug) {
        let n = w.number;
        // A forge wait with tries left is read when due; one already past
        // its bounds is read now. Out of tries (the verdict spent the last
        // one, or the bound was lowered meanwhile) it ends without a merge.
        // Past only its hours (the machine slept, the daemon was down) it
        // makes one last try first, as a checks wait at its bound merges
        // when the checks passed: a failure then ends it ([`wait_spent`]
        // still says so). A checks wait is read on every pass and ends at
        // its bound while a check still runs.
        let spent = if w.waiting == "forge" {
            wait_spent(&w, w.attempt, tries, hours, now)
        } else {
            None
        };
        let last_try = spent.is_some() && w.attempt < tries;
        let spent_already = if last_try { None } else { spent };
        // A last try whose read failed waits for its due like any try.
        if spent_already.is_none()
            && (!last_try || w.last)
            && !w.due.is_empty()
            && crate::util::must_iso(&w.due) > crate::util::must_iso(now)
        {
            continue;
        }
        let by = if w.by.is_empty() {
            ACTOR
        } else {
            w.by.as_str()
        };
        let again = |waiting: &str, error: &str, attempt: i64| MergeWait {
            waiting: waiting.to_string(),
            error: error.to_string(),
            attempt,
            last: false,
            ..w.clone()
        };
        // A failure of the forge (the read or the merge): wait for the next
        // try, or end the wait at its bound. The last try past the hours is
        // the merge's: a read that fails for a passing reason before it
        // counts as a failure of the forge but does not spend it - the
        // next due pass makes the last try. That grace is given once: a
        // read that fails again on the deferred last try (`w.last`) ends
        // the wait on its hours, so a large `review.merge_wait_tries` does
        // not go on in 6-hour steps past `review.merge_wait_hours`.
        let forge_failed = |error: &str, merge_asked: bool, lines: &mut Vec<String>| {
            let failures = w.attempt + 1;
            let bound = if last_try && !merge_asked && !w.last {
                wait_spent(&w, failures, tries, hours, now).filter(|_| failures >= tries)
            } else {
                wait_spent(&w, failures, tries, hours, now)
            };
            match bound {
                Some(bound) => lines.push(give_up_wait(s, project, &w, &bound, error, now)),
                None => {
                    let next = MergeWait {
                        last: last_try && !merge_asked,
                        ..again("forge", error, failures)
                    };
                    record_wait(s, &slug, next, ACTOR, now);
                }
            }
        };
        let url = if w.url.is_empty() {
            pr_state(&conn, &slug, n)
                .map(|(p, _)| p.url)
                .unwrap_or_default()
        } else {
            w.url.clone()
        };
        let view = match pr_view(s, &slug, &repo_of(project, &url), n) {
            Ok(v) => v,
            Err(e) if passing_forge_error(&e) => {
                forge_failed(&e, false, &mut lines);
                continue;
            }
            Err(e) => {
                hand_waiting_to_owner(s, project, &w, std::slice::from_ref(&e), now);
                lines.push(format!(
                    "review {slug}: #{n} handed to the owner: the approved merge cannot be read: {e}"
                ));
                continue;
            }
        };
        // Merged or closed on the forge meanwhile: the landing poll
        // records it, and that ends the wait.
        if !view.state.is_empty() && view.state != "OPEN" {
            continue;
        }
        // The owner's rule, read again: `review.merge = ask` set while the
        // merge waited, a guarded path, a missing report.
        if by != "owner" {
            let reasons = reasons_for(s, &view);
            if !reasons.is_empty() {
                hand_waiting_to_owner(s, project, &w, &reasons, now);
                lines.push(format!(
                    "review {slug}: #{n} handed to the owner: the approved merge is the owner's now: {}",
                    reasons.join("; ")
                ));
                continue;
            }
        }
        if let Some(bound) = &spent_already
            && !matches!(
                refusal_of(&view, seen_head(&conn, &slug, n).as_ref()),
                Some((Gate::Moved, _))
            )
        {
            lines.push(give_up_wait(s, project, &w, bound, &w.error, now));
            continue;
        }
        match try_merge(s, project, n, Some(&view), "", by, ACTOR, now) {
            Tried::Merged(url) => {
                let _ = s.set_meta(&wait_logged_key(&slug, n), "");
                lines.push(format!(
                    "review {slug}: #{n} merged after waiting ({}) {url}",
                    if w.waiting == "checks" {
                        "for its checks".to_string()
                    } else {
                        format!("{} refused merges", w.attempt)
                    }
                ));
            }
            Tried::Refused(Gate::Settled, _) => {}
            Tried::Refused(Gate::Pending, why) => {
                if let Some(bound) = wait_spent(&w, 0, tries, hours, now) {
                    lines.push(give_up_wait(s, project, &w, &bound, &why, now));
                } else if w.waiting != "checks" || w.error != why {
                    record_wait(s, &slug, again("checks", &why, w.attempt), ACTOR, now);
                }
            }
            Tried::Refused(Gate::Moved, why) => {
                review_again(s, &slug, &w, &view, &why, now);
                lines.push(format!("review {slug}: #{n} not merged: {why}"));
            }
            // The forge refused the pinned merge: the head moved after the
            // read. `try_merge` recorded the new head (`review.again`) when
            // it could read it; otherwise the next pass finds it moved.
            Tried::Outrun(why) => {
                let _ = s.set_meta(&wait_logged_key(&slug, n), "");
                lines.push(format!("review {slug}: #{n} not merged: {why}"));
            }
            Tried::Refused(Gate::Stop, why) => {
                hand_waiting_to_owner(s, project, &w, std::slice::from_ref(&why), now);
                lines.push(format!(
                    "review {slug}: #{n} handed to the owner: the approved merge cannot go through: {why}"
                ));
            }
            Tried::Unread(e) if passing_forge_error(&e) => {
                forge_failed(&e, false, &mut lines);
            }
            Tried::Failed { error: e, .. } if passing_forge_error(&e) => {
                forge_failed(&e, true, &mut lines);
            }
            Tried::Unread(error) | Tried::Failed { error, .. } => {
                hand_waiting_to_owner(s, project, &w, std::slice::from_ref(&error), now);
                lines.push(format!(
                    "review {slug}: #{n} handed to the owner: the approved merge failed: {error}"
                ));
            }
        }
    }
    // One line per wait, when it starts or changes: the newest
    // review.merge-wait not said yet.
    for (seq, w) in waiting_merges(&conn, &slug) {
        let key = wait_logged_key(&slug, w.number);
        let said = s.meta(&key).map(|m| m.0).unwrap_or_default();
        if said == seq.to_string() {
            continue;
        }
        let _ = s.set_meta(&key, &seq.to_string());
        lines.push(format!("review {slug}: #{} {}", w.number, wait_words(&w)));
    }
    lines
}

/// A head that moved on the forge while the merge waited: nothing is
/// merged, and `review.again` opens the pull request for a new review at
/// the head the forge holds now.
fn review_again(
    s: &hive_store::Store,
    slug: &str,
    w: &MergeWait,
    view: &PrView,
    why: &str,
    now: &str,
) {
    let _ = s.set_meta(&wait_logged_key(slug, w.number), "");
    event(
        s,
        now,
        ACTOR,
        AGAIN_ACTION,
        slug,
        json!({"project": slug, "number": w.number, "url": w.url,
            "head_sha": view.head_sha, "was": w.head_sha, "note": why}),
    );
}

/// A merge wait that reached its bound ends: the pull request goes to the
/// owner (`review.owner`, the question, the Merge button) and the
/// project's lead is told once on the same thread, with the forge's last
/// answer. Returns the daemon log line.
fn give_up_wait(
    s: &hive_store::Store,
    project: &Row,
    w: &MergeWait,
    bound: &str,
    last: &str,
    now: &str,
) -> String {
    let slug = project.str("slug");
    let n = w.number;
    let answer = forge_answer(last);
    let why = format!("{bound}; the forge's last answer: {answer}");
    hand_waiting_to_owner(s, project, w, std::slice::from_ref(&why), now);
    let lead = crate::lead::lead_name(slug.clone());
    let url = if w.url.is_empty() {
        String::new()
    } else {
        format!(" ({})", w.url)
    };
    let body = format!(
        "@{lead}: the reviewer's approved merge of pull request #{n}{url} stopped waiting: {bound}.\n\n\
         The forge's last answer: {}\n\n\
         The pull request is with the owner now (review.owner, its Merge button and the question on this thread); \
         a pull request stacked on it waits until it merges. Decide whether it merges as it is, needs a fix, or is closed.\n",
        crate::run::squeeze(last, 600)
    );
    let _ = crate::board::create_post(
        s,
        now.to_string(),
        crate::board::PostOpts {
            kind: "finding".into(),
            project: slug.clone(),
            area: "runner".into(),
            thread: "review".into(),
            summary: format!("The approved merge of #{n} stopped waiting: {answer}"),
            body,
            agent: crate::board::actor_agent(s, ACTOR.to_string()),
            date: now.to_string(),
            ..Default::default()
        },
    );
    format!("review {slug}: #{n} handed to the owner, the lead told: {why}")
}

/// A merge that waited and can no longer go through goes to the owner the
/// way a refused merge does: `review.owner` with the refusal as its reason.
fn hand_waiting_to_owner(
    s: &hive_store::Store,
    project: &Row,
    w: &MergeWait,
    reasons: &[String],
    now: &str,
) {
    let slug = project.str("slug");
    let _ = s.set_meta(&wait_logged_key(&slug, w.number), "");
    let pr = s
        .conn()
        .ok()
        .and_then(|c| pr_state(&c, &slug, w.number))
        .map(|(p, _)| p)
        .unwrap_or_else(|| OpenPr {
            number: w.number,
            url: w.url.clone(),
            ..Default::default()
        });
    let reviewer = if w.reviewer.is_empty() {
        "The reviewer".to_string()
    } else {
        w.reviewer.clone()
    };
    let note = format!(
        "{reviewer} approved pull request #{} and its merge waited; it cannot go through now: {}",
        w.number,
        reasons.join("; ")
    );
    hand_to_owner(s, project, &pr, reasons, &note, ACTOR, now);
}

/// One project's pass: review jobs that ended without a verdict become
/// `review.failed` (or a wait, after a provider error); then, when no
/// review job is queued or running, the oldest open pull request gets one
/// (or, after `MAX_ATTEMPTS` failed reviews of its head, goes to the
/// owner). A pull request stacked on
/// another waits: the stack is reviewed bottom up, and delivery moves it
/// onto the default branch when the one below merges.
fn tend_project(s: &hive_store::Store, project: &Row, now: &str) -> Vec<String> {
    let slug = project.str("slug");
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    let open = open_prs(&conn, &slug);
    if open.is_empty() {
        return Vec::new();
    }
    let def = crate::baseline::default_branch(project.clone());
    let mut lines = Vec::new();
    let mut settled_now = std::collections::BTreeSet::new();
    for pr in &open {
        if let Some(line) = settle_finished(s, &conn, project, pr, now) {
            lines.push(line);
            settled_now.insert(pr.number);
        }
    }
    if active_review_job(&conn, &slug).is_some() {
        return lines;
    }
    for pr in &open {
        if settled_now.contains(&pr.number) {
            continue;
        }
        if let Some(below) = stacked_on(pr, &def) {
            lines.push(format!(
                "review {slug}: #{} stacked on {below}: reviewed after {below} merges",
                pr.number
            ));
            continue;
        }
        let failed_checkouts = checkout_failures_at(&conn, &slug, pr);
        if failed_checkouts.len() as i64 >= MAX_CHECKOUT_FAILURES {
            lines.push(hand_over_checkout(s, project, pr, &failed_checkouts, now));
            continue;
        }
        if attempts_at(&conn, &slug, pr) >= MAX_ATTEMPTS {
            if let Some(line) = merge_on_checks(s, project, pr, now) {
                lines.push(line);
            }
            continue;
        }
        let repo = repo_of(project, &pr.url);
        let view = match pr_view(s, &slug, &repo, pr.number) {
            Ok(v) => v,
            Err(e) => {
                lines.push(format!("review {slug}: #{} not queued: {e}", pr.number));
                continue;
            }
        };
        if view.state != "OPEN" && !view.state.is_empty() {
            // Merged or closed on the forge and the landing poll has not
            // recorded it yet: that poll owns the bookkeeping.
            continue;
        }
        if crate::delivery::lands_nothing_on_upstream(project, &view.head_sha, view.is_draft) {
            // Its merge would leave the default branch as it is: the
            // delivery pass closes it as landed, no review needed
            // (TASK-185).
            lines.push(format!(
                "review {slug}: #{} not queued: its merge leaves {def} unchanged, so the delivery pass closes it as landed",
                pr.number
            ));
            continue;
        }
        let head = if view.head_sha.is_empty() {
            &pr.sha
        } else {
            &view.head_sha
        };
        if let Some(due) = provider_wait_until(&conn, &slug, pr.number, head, now) {
            lines.push(format!(
                "review {slug}: #{} waits for the model provider: its last review ended on a provider error, the next is queued after {due}",
                pr.number
            ));
            continue;
        }
        if !view.failing_checks.is_empty()
            && red_check_owned(&conn, &slug, pr.number, &view.head_sha, || {
                Some(view.failed.clone())
            })
        {
            lines.push(format!(
                "review {slug}: #{} has failing checks ({}) that wait for a fix or a runner: reviewed once they are green",
                pr.number,
                view.failing_checks.join(", ")
            ));
            continue;
        }
        let reasons = reasons_for(s, &view);
        match queue_review(s, project, pr, &view, &reasons, now) {
            Ok(job) => lines.push(format!(
                "review {slug}: #{} queued for review ({}){}",
                pr.number,
                job.str("id"),
                if reasons.is_empty() {
                    String::new()
                } else {
                    format!("; for the owner: {}", reasons.join("; "))
                }
            )),
            Err(e) => lines.push(format!("review {slug}: #{}: {e}", pr.number)),
        }
        // One review job per project at a time.
        return lines;
    }
    lines
}

/// Pull request `pr` after [`MAX_ATTEMPTS`] reviews of its head ended
/// without a verdict (the second one a retry with the first one's reason
/// and a bigger budget). A small pull request - within `review.max_files`
/// and `review.max_lines`, not mostly deletions ([`care_for`]) - whose
/// checks are green and that has no reason of the owner's ([`reasons_for`]:
/// a guarded path, a Tier 2 record, `review.merge = ask`, a head not
/// Hive's, a missing report), and whose brief names no proof for a review
/// to check off (`review_proof::unchecked_on_checks`), merges on its
/// checks, through the forge's gate
/// as a reviewer's merge does ([`merge_or_wait`]: checks still running
/// wait, a conflict or a red check is refused). Any other goes to the
/// owner with [`FAILED_TWICE`] and why it could not merge on its checks.
/// None when the pull request could not be read: the next pass tries again.
fn merge_on_checks(s: &hive_store::Store, project: &Row, pr: &OpenPr, now: &str) -> Option<String> {
    let slug = project.str("slug");
    let n = pr.number;
    let repo = repo_of(project, &pr.url);
    let view = match pr_view(s, &slug, &repo, n) {
        Ok(v) => v,
        Err(e) => {
            return Some(format!(
                "review {slug}: #{n} not merged on its checks after two reviews without a verdict: {e}"
            ));
        }
    };
    if view.state != "OPEN" && !view.state.is_empty() {
        // Merged or closed on the forge: the landing poll records it.
        return None;
    }
    let mut why_not = reasons_for(s, &view);
    if why_not.is_empty() {
        let merged = merge_result_at_root(project, &view).filter(|mr| mr.narrows(&view));
        let sized = merged
            .as_ref()
            .map_or_else(|| view.clone(), |mr| mr.applied_to(&view));
        why_not.extend(
            care_for(s, &sized)
                .into_iter()
                .map(|c| format!("not small enough to merge on its checks alone: {c}")),
        );
    }
    if why_not.is_empty() {
        let recorded_green = s
            .conn()
            .is_ok_and(|c| crate::review_check::merge_gate(&c, &slug, n, &view.head_sha).is_ok());
        if !view.failing_checks.is_empty() {
            why_not.push(format!(
                "its checks are not green: {} failed",
                view.failing_checks.join(", ")
            ));
        } else if view.checks == 0 && !recorded_green {
            why_not.push("no check reported on its head, so it cannot merge on its checks".into());
        }
    }
    // Green checks say nothing of the proof a brief asks for: with
    // `review.proof = require`, a pull request whose brief names one is
    // merged only by a verdict that checked it off, a reviewer's or the
    // owner's.
    if why_not.is_empty()
        && let Some(why) = crate::review_proof::unchecked_on_checks(s, &slug, n)
    {
        why_not.push(why);
    }
    if why_not.is_empty() {
        match merge_or_wait(s, project, n, Some(&view), ACTOR, ACTOR, now) {
            Ok(Verdict::Merged(url)) => {
                return Some(format!(
                    "review {slug}: #{n} merged on its green checks after two reviews without a verdict {url}"
                ));
            }
            Ok(Verdict::Waits(words)) => {
                return Some(format!(
                    "review {slug}: #{n} merges on its checks after two reviews without a verdict: {words}"
                ));
            }
            Err(why) => why_not.push(format!("the merge on its checks did not go through: {why}")),
        }
    }
    let mut reasons = vec![FAILED_TWICE.to_string()];
    reasons.extend(why_not);
    let note = format!(
        "Two review jobs of pull request #{n} ended without a verdict and it could not merge on its checks; the pull request waits for you."
    );
    hand_to_owner(s, project, pr, &reasons, &note, ACTOR, now);
    Some(format!(
        "review {slug}: #{n} handed to the owner: {}",
        reasons.join("; ")
    ))
}

/// The newest review job of the pull request ended and no verdict (or
/// failure) was recorded after it was queued: records `review.failed`
/// with the job's result so the next pass may queue one more attempt. A
/// job that ended on a provider error ([`provider_stopped`]) is no attempt:
/// it records `review.again` (`provider`, with the `due` of the next
/// review) instead, up to [`MAX_PROVIDER_WAITS`] times at one head.
fn settle_finished(
    s: &hive_store::Store,
    conn: &hive_store::PooledConn,
    project: &Row,
    pr: &OpenPr,
    now: &str,
) -> Option<String> {
    let slug = &project.str("slug");
    let (job, queued_seq) = newest_review_job(conn, slug, pr.number)?;
    let status = job.str("status");
    if matches!(status.as_str(), "queued" | "leased" | "waiting") {
        return None;
    }
    if !actions_after(
        conn,
        slug,
        pr.number,
        queued_seq,
        "('review.merged', 'review.changes', 'review.owner', 'review.failed', 'review.merge-wait', 'review.again')",
    )
    .is_empty()
    {
        return None;
    }
    // A review that ended on a red check Hive is already fixing, or that
    // waits for a runner (the merge was refused for it), is no review
    // without a verdict. The forge is asked what fails now, so a shortage
    // recorded earlier does not hide a check the code failed since; a head
    // that moved is reviewed anew, whatever this one's checks say.
    let queued_sha = crate::util::query_rows(
        conn,
        "SELECT COALESCE(json_extract(detail, '$.sha'), '') AS sha FROM events WHERE seq = ?",
        &[&queued_seq],
    )
    .unwrap_or_default()
    .first()
    .map(|r| r.str("sha"))
    .unwrap_or_default();
    let failing_now = || {
        pr_view(s, slug, &repo_of(project, &pr.url), pr.number)
            .ok()
            .filter(|v| v.head_sha == queued_sha)
            .map(|v| v.failed)
    };
    if red_check_owned(conn, slug, pr.number, &queued_sha, failing_now) {
        return None;
    }
    let result = job.str("result");
    if provider_stopped(&job) {
        let head = if queued_sha.is_empty() {
            &pr.sha
        } else {
            &queued_sha
        };
        if pr.seq > queued_seq && *head != pr.sha {
            // Pushed anew while the review ran: the new head is reviewed
            // right away, and this event must not put the old one back.
            return None;
        }
        let waited = provider_waits_at(conn, slug, pr.number, head).len() as i64;
        if waited < MAX_PROVIDER_WAITS {
            let ended = job.str("finished_at");
            let ended = if ended.is_empty() {
                now.to_string()
            } else {
                ended
            };
            let due = crate::failure::recover_due(ended, waited as i32);
            let wait = waited + 1;
            event(
                s,
                now,
                ACTOR,
                AGAIN_ACTION,
                slug,
                json!({"project": slug, "number": pr.number, "url": pr.url, "head_sha": head,
                    "provider": true, "job": job.str("id"), "wait": wait, "due": due,
                    "error": crate::util::trunc(result.trim(), 400),
                    "note": format!("the review stopped on a model provider error, which is no verdict: a fresh review of the same head is queued after {due} (wait {wait} of {MAX_PROVIDER_WAITS})")}),
            );
            return Some(format!(
                "review {slug}: #{} review {} ended on a provider error, which is no verdict: queued again after {due} (wait {wait} of {MAX_PROVIDER_WAITS})",
                pr.number,
                job.str("id")
            ));
        }
    }
    let error = if result.trim().is_empty() {
        format!(
            "review job {} ended {status} without a verdict",
            job.str("id")
        )
    } else {
        format!(
            "review job {} ended {status} without a verdict: {}",
            job.str("id"),
            crate::util::trunc(result.trim(), 400)
        )
    };
    event(
        s,
        now,
        ACTOR,
        "review.failed",
        slug,
        json!({"project": slug, "number": pr.number, "url": pr.url, "error": error, "job": job.str("id")}),
    );
    Some(format!(
        "review {slug}: #{} review {} ended {status} without a verdict",
        pr.number,
        job.str("id")
    ))
}

fn latest_verdict(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
) -> anyhow::Result<Option<Row>> {
    crate::util::query_one(
        q,
        &format!(
            "SELECT seq, action, detail FROM events WHERE subject = ? AND action IN {STATE_ACTIONS}
         AND json_extract(detail, '$.number') = ? ORDER BY seq DESC LIMIT 1"
        ),
        &[&slug, &number],
    )
}

/// Only the current changes verdict can hand back its fix. Older verdicts
/// did not store a head: they belong to the preceding push. Recheck both
/// the verdict and the recovery chain under the writer lock after the
/// forge read so a retry, push or concurrent pass wins over a stale read.
fn held_fix(
    q: &(impl crate::util::Querier + 'static),
    slug: &str,
    pr: &OpenPr,
) -> anyhow::Result<Option<(i64, String, String)>> {
    let Some(event) = latest_verdict(q, slug, pr.number)? else {
        return Ok(None);
    };
    if event.str("action") != "review.changes" || pr.sha.is_empty() {
        return Ok(None);
    }
    let changes: Value = serde_json::from_str(&event.str("detail"))?;
    let seq = i64::from(event.int("seq"));
    let Some(id) = changes["follow_up"].as_str() else {
        return Ok(None);
    };
    let head = changes["head_sha"].as_str().unwrap_or(&pr.sha);
    if head != pr.sha || ask_outrun(q, slug, pr.number, seq, head).is_some() {
        return Ok(None);
    }
    Ok(crate::recover::held_review_fix(q, slug, pr.number, id)?.map(|(job, why)| (seq, job, why)))
}

/// Revisit holds made before this pass (including before an upgrade). No
/// repair is queued automatically: the owner must supply a corrected note.
fn reconcile_failed_fixes(s: &hive_store::Store, project: &Row, now: &str) -> Vec<String> {
    let slug = project.str("slug");
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    let states = pr_states(&conn, &slug);
    drop(conn);
    states
        .into_iter()
        .filter(|(action, _)| action == "review.changes")
        .filter_map(|(_, pr)| reconcile_failed_fix(s, project, &pr, now))
        .collect()
}

pub(crate) fn reconcile_failed_fix(
    s: &hive_store::Store,
    project: &Row,
    pr: &OpenPr,
    now: &str,
) -> Option<String> {
    let slug = project.str("slug");
    let n = pr.number;
    let candidate = held_fix(&s.conn().ok()?, &slug, pr).ok()??;
    let view = pr_view(s, &slug, &repo_of(project, &pr.url), n).ok()?;
    if view.state != "OPEN" || view.head_sha != pr.sha {
        return None;
    }
    let (_, job, why) = &candidate;
    let reasons = [format!("Repair {job} failed and recovery stopped: {why}")];
    let note = format!(
        "To retry with corrected instructions, run `hive review changes {n} --project {slug} --by owner --note \"...\"`."
    );
    crate::db::immediate(s, |q| {
        anyhow::ensure!(held_fix(q, &slug, pr)?.as_ref() == Some(&candidate), "repair changed");
        let detail = json!({"project": slug, "number": n, "url": pr.url, "head_sha": pr.sha,
            "failed_fix": job, "reasons": reasons, "note": note});
        q.execute("INSERT INTO events (at, actor, action, subject, detail) VALUES (?, ?, 'review.owner', ?, ?)",
            &[&now, &ACTOR, &slug, &detail.to_string()])?;
        Ok(())
    }).ok()?;
    notify_owner(s, project, pr, &reasons, &note, ACTOR, now);
    Some(format!(
        "review {slug}: #{n} repair {job} failed; handed to owner"
    ))
}

/// A retry or a push can also arrive *after* the handoff, before the
/// owner answers. Such a handoff is no longer permission to queue a fix.
pub(crate) fn repair_handoff_current(
    s: &hive_store::Store,
    slug: &str,
    pr: &OpenPr,
    view: &PrView,
) -> anyhow::Result<bool> {
    let conn = s.conn()?;
    let Some(row) = latest_verdict(&conn, slug, pr.number)? else {
        return Ok(true);
    };
    // Repeat the owner verdict gate after the forge read in case another
    // answer has already replaced the handoff.
    if row.str("action") != "review.owner" {
        return Ok(matches!(
            row.str("action").as_str(),
            "land.pr" | AGAIN_ACTION | "review.failed"
        ));
    }
    let detail: Value = serde_json::from_str(&row.str("detail"))?;
    let Some(id) = detail["failed_fix"].as_str() else {
        return Ok(true);
    };
    Ok(detail["head_sha"] == view.head_sha
        && crate::recover::held_review_fix(&conn, slug, pr.number, id)?.is_some())
}

/// Hands a pull request to the owner: `review.owner`, a question on the
/// project's board marked for the owner, and a message on the task's
/// conversation when it is a task pull request.
pub(crate) fn hand_to_owner(
    s: &hive_store::Store,
    project: &Row,
    pr: &OpenPr,
    reasons: &[String],
    note: &str,
    actor: &str,
    now: &str,
) -> String {
    let slug = project.str("slug");
    let n = pr.number;
    event(
        s,
        now,
        actor,
        "review.owner",
        &slug,
        json!({"project": slug, "number": n, "url": pr.url, "reasons": reasons, "note": note}),
    );
    notify_owner(s, project, pr, reasons, note, actor, now)
}

fn notify_owner(
    s: &hive_store::Store,
    project: &Row,
    pr: &OpenPr,
    reasons: &[String],
    note: &str,
    actor: &str,
    now: &str,
) -> String {
    let slug = project.str("slug");
    let n = pr.number;
    let title = if pr.title.is_empty() {
        String::new()
    } else {
        format!(": {}", pr.title)
    };
    let mut body = format!("Pull request #{n}{title}\n{}\n\n", pr.url);
    if !reasons.is_empty() {
        body.push_str("Why it waits for you:\n");
        for r in reasons {
            body.push_str(&format!("- {r}\n"));
        }
        body.push('\n');
    }
    if !note.trim().is_empty() {
        body.push_str(&format!("The review:\n\n{}\n\n", note.trim()));
    }
    // The commit the question is about: what the reviewer read, as a yes
    // merges that one and no other.
    let head = s
        .conn()
        .ok()
        .and_then(|c| seen_head(&*c, &slug, n))
        .map(|h| h.sha)
        .unwrap_or_else(|| pr.sha.clone());
    let yes = if head.is_empty() {
        "your go-ahead is recorded; the merge itself is the Merge button on the pull request's card"
            .to_string()
    } else {
        body.push_str(&format!(
            "Commit: {}. A yes merges this commit; if the pull request has moved on by then, you are asked again. A yes with a note merges nothing: an agent acts on the note.\n\n",
            crate::recipe::short(&head, 12)
        ));
        format!(
            "Hive merges commit {} as you once GitHub allows it",
            crate::recipe::short(&head, 12)
        )
    };
    body.push_str(&format!(
        "You can also merge it from the task's sheet or the pull request's card in the hub, or with `hive review merge {n} --by owner --project {slug}`; close it on GitHub to drop it.\n\n{}",
        hive_board::yes_no_lines(
            ("Merge it", &yes),
            ("Not yet", "it stays open; close it on GitHub to drop it"),
            false,
            "read the reasons above first; a merge is yours alone and cannot be undone by Hive",
        )
    ));
    let post = crate::board::create_post(
        s,
        now.to_string(),
        crate::board::PostOpts {
            kind: "question".into(),
            project: slug.clone(),
            area: "runner".into(),
            thread: "review".into(),
            summary: format!("Merge pull request #{n}{title}?"),
            body,
            agent: crate::board::actor_agent(s, actor.to_string()),
            date: now.to_string(),
            for_owner: true,
            ..Default::default()
        },
    )
    .map(|p| p.str("id"))
    .unwrap_or_default();
    if !post.is_empty() && !head.is_empty() {
        event(
            s,
            now,
            actor,
            hive_board::owner_asks::MERGE_QUESTION_ACTION,
            &slug,
            json!({"project": slug, "number": n, "head": head, "post": post}),
        );
    }
    if !pr.task.is_empty() {
        let mut msg = format!("Pull request #{n} ({}) waits for your merge.", pr.url);
        if !reasons.is_empty() {
            msg.push_str(&format!(" Why: {}.", reasons.join("; ")));
        }
        if !note.trim().is_empty() {
            msg.push_str(&format!("\n\nThe review:\n\n{}", note.trim()));
        }
        let _ = hive_tasks::send_message(s, &slug, &pr.task, actor, &msg);
    }
    post
}

/// Whether nothing about the failing checks of pull request `number` at
/// head `sha` waits on a review: they are Hive's to fix already
/// (`land.pr-checks` of that head with a fix `job`, or `inherited_from` the
/// pull request below, whose fix reaches this one as a refresh), or every
/// one was cancelled for want of a runner (`capacity` names them all). A
/// reviewer cannot merge such a head, and one that tried is not a failed
/// review: two of those once sent a sound pull request to the owner (#601).
///
/// The record is written once per head, so a shortage holds only while
/// every check failing now (`failing_now`, asked only for a shortage) is one
/// it names and is still cancelled: another check that failed since, or the
/// rerun of a cancelled one that failed, is the code's, and nobody else acts
/// on it. When what fails now is unknown (None) the record stands until a
/// pass can read it.
pub(crate) fn red_check_owned(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
    sha: &str,
    failing_now: impl FnOnce() -> Option<Vec<crate::landing_pr::FailedCheck>>,
) -> bool {
    if sha.is_empty() {
        return false;
    }
    let records: Vec<Value> = crate::util::query_rows(
        q,
        "SELECT detail FROM events WHERE subject = ? AND action = 'land.pr-checks' AND json_valid(detail)
         AND json_extract(detail, '$.number') = ? AND json_extract(detail, '$.head_sha') = ? ORDER BY seq DESC",
        &[&slug, &number, &sha],
    )
    .unwrap_or_default()
    .iter()
    .filter_map(|r| serde_json::from_str(&r.str("detail")).ok())
    .collect();
    if records.iter().any(|d| {
        d["job"].as_str().is_some_and(|j| !j.is_empty())
            || d["inherited_from"].as_i64().is_some_and(|n| n != 0)
    }) {
        return true;
    }
    let len = |v: &Value| v.as_array().map_or(0, Vec::len);
    let Some(short) = records
        .iter()
        .find(|d| len(&d["capacity"]) > 0 && len(&d["capacity"]) == len(&d["checks"]))
        .and_then(|d| d["capacity"].as_array())
    else {
        return false;
    };
    failing_now().is_none_or(|failed| {
        failed.iter().all(|c| {
            c.conclusion == "CANCELLED" && short.iter().any(|s| s["name"].as_str() == Some(&c.name))
        })
    })
}

/// The job fixing pull request `number`'s failing checks
/// (`pr-fix:<slug>:<number>`, queued by the delivery for a red check) while
/// it is queued or running.
fn open_check_fix(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
) -> Option<Row> {
    crate::util::query_rows(
        q,
        "SELECT * FROM jobs WHERE project = ? AND source = ? AND status IN ('queued', 'leased', 'waiting', 'blocked') ORDER BY created_at, id LIMIT 1",
        &[&slug, &format!("{FIX_SOURCE_PREFIX}{slug}:{number}")],
    )
    .unwrap_or_default()
    .into_iter()
    .next()
}

/// The follow-up job after a `changes` verdict: a task pull request gets a
/// `task` job on the task's source (the delivery folds its branch into the
/// task's pull request); any other kind gets an `improve` job on
/// `pr-fix:<slug>:<number>` (the delivery pushes its branch onto the pull
/// request's head). Both briefs start by putting the clone on the head.
pub(crate) fn queue_follow_up(
    s: &hive_store::Store,
    project: &Row,
    pr: &OpenPr,
    view: &PrView,
    note: &str,
    actor: &str,
) -> Result<Row, String> {
    let slug = project.str("slug");
    let n = pr.number;
    let title = if view.title.is_empty() {
        &pr.title
    } else {
        &view.title
    };
    // A job fixing the pull request's failing checks is queued or running
    // already: the reviewer's changes go to it, not to a second job (a red
    // check asked for twice became two fixes of one line). A queued one
    // carries the note in its brief; a running one is the one at work.
    if let Some(open) = s.conn().ok().and_then(|c| open_check_fix(&c, &slug, n)) {
        if open.str("status") == "queued"
            && let Ok(conn) = s.conn()
        {
            crate::util::exec1(
                &conn,
                "UPDATE jobs SET brief = brief || ? WHERE id = ? AND status = 'queued'",
                &[
                    &format!(
                        "\n\nThe reviewer of pull request #{n} asked for these changes too:\n\n{}",
                        note.trim()
                    ),
                    &open.str("id"),
                ],
            );
        }
        return Ok(open);
    }
    let (kind, source, dedupe) = if pr.kind == "task" && !pr.task.is_empty() {
        ("task", format!("task:{}", pr.task), false)
    } else {
        ("improve", format!("{FIX_SOURCE_PREFIX}{slug}:{n}"), true)
    };
    let brief = format!(
        "Run `hive review checkout {n}` first so your work sits on the pull request's head.\n\n\
         Pull request #{n} ({}) - {title} - was reviewed and the reviewer asked for these changes:\n\n{}\n\n\
         Make exactly these fixes on top of the pull request's head (`{}` after the checkout), run the project's check, and commit. \
         Do not rewrite the pull request's history and do not widen its scope; the reviewer reads the new commits next.",
        pr.url,
        note.trim(),
        review_branch(n)
    );
    let (job, _) = crate::jobs::add_job(
        s,
        slug,
        kind.into(),
        format!("Address the review of PR #{n}: {title}"),
        brief,
        1,
        FOLLOW_UP_PRIORITY,
        source,
        actor.into(),
        dedupe,
    )
    .map_err(|e| format!("could not queue the follow-up job: {e}"))?;
    Ok(job)
}

/// Asks for changes on GitHub and records `review.changes` with the
/// follow-up job. GitHub refuses a review verdict from the pull request's
/// own author, and Hive opens its pull requests as the same gh account
/// that reviews them, so a refused `--request-changes` becomes a comment.
pub(crate) fn request_changes(
    s: &hive_store::Store,
    project: &Row,
    pr: &OpenPr,
    view: &PrView,
    note: &str,
    actor: &str,
    now: &str,
) -> Result<Row, String> {
    let slug = project.str("slug");
    let repo = repo_of(project, &pr.url);
    let n = pr.number.to_string();
    let body = format!("Changes requested by the Hive reviewer:\n\n{}", note.trim());
    let posted = gh(
        s,
        &slug,
        &repo,
        &["pr", "review", &n, "--request-changes", "--body", &body],
        GH_TIMEOUT,
    );
    if let Err(e) = posted {
        if !e.to_ascii_lowercase().contains("own pull request") {
            fail(s, &slug, pr, &e, actor, now);
            return Err(e);
        }
        if let Err(e) = gh(
            s,
            &slug,
            &repo,
            &["pr", "comment", &n, "--body", &body],
            GH_TIMEOUT,
        ) {
            fail(s, &slug, pr, &e, actor, now);
            return Err(e);
        }
    }
    let job = queue_follow_up(s, project, pr, view, note, actor)?;
    event(
        s,
        now,
        actor,
        "review.changes",
        &slug,
        json!({"project": slug, "number": pr.number, "url": pr.url, "head_sha": view.head_sha,
            "note": note.trim(), "follow_up": job.str("id")}),
    );
    if !pr.task.is_empty() {
        let _ = hive_tasks::send_message(
            s,
            &slug,
            &pr.task,
            actor,
            &format!(
                "The review of pull request #{} ({}) asked for changes; job {} makes them on the pull request's head.\n\n{}",
                pr.number,
                pr.url,
                job.str("id"),
                note.trim()
            ),
        );
    }
    Ok(job)
}

/// Comments the review on GitHub and hands the pull request to the owner.
pub(crate) fn escalate(
    s: &hive_store::Store,
    project: &Row,
    pr: &OpenPr,
    reasons: &[String],
    note: &str,
    actor: &str,
    now: &str,
) -> Result<String, String> {
    let slug = project.str("slug");
    let repo = repo_of(project, &pr.url);
    let mut body = String::from("The Hive reviewer handed this pull request to the owner.");
    if !reasons.is_empty() {
        body.push_str("\n\nWhy:\n");
        for r in reasons {
            body.push_str(&format!("- {r}\n"));
        }
    }
    if !note.trim().is_empty() {
        body.push_str(&format!("\n\nThe review:\n\n{}", note.trim()));
    }
    if let Err(e) = gh(
        s,
        &slug,
        &repo,
        &["pr", "comment", &pr.number.to_string(), "--body", &body],
        GH_TIMEOUT,
    ) {
        fail(s, &slug, pr, &e, actor, now);
        return Err(e);
    }
    Ok(hand_to_owner(s, project, pr, reasons, note, actor, now))
}

fn fail(s: &hive_store::Store, slug: &str, pr: &OpenPr, error: &str, actor: &str, now: &str) {
    event(
        s,
        now,
        actor,
        "review.failed",
        slug,
        json!({"project": slug, "number": pr.number, "url": pr.url, "error": hive_cred::redact(error, &[])}),
    );
}

/// Puts the pull request's head on `review/pr-N` in `dir` (a job clone)
/// and checks it out. The head is fetched from the project's local checkout
/// first - the branch the daemon pushed is there and the clone has no
/// remote of its own - and from the upstream's `refs/pull/N/head` when the
/// local branch is not at the pull request's head commit (the daemon's
/// checkout may be behind a push made elsewhere).
pub(crate) fn checkout_into(
    s: &hive_store::Store,
    project: &Row,
    view: &PrView,
    dir: &str,
) -> Result<String, String> {
    let root = project.str("path");
    let number = view.number;
    let branch = review_branch(number);
    let inside = crate::util::git_timeout(
        dir,
        Duration::from_secs(10),
        &["rev-parse", "--show-toplevel"],
    );
    if !inside.ok() {
        return Err(format!("{dir} is not a git checkout"));
    }
    let top = std::fs::canonicalize(inside.stdout.trim()).unwrap_or_default();
    let root_canon = std::fs::canonicalize(&root).unwrap_or_default();
    if !root.is_empty() && top == root_canon {
        return Err(format!(
            "{dir} is the project's own checkout; run the review inside a job clone"
        ));
    }
    let refspec = format!("+refs/heads/{}:refs/heads/{branch}", view.head);
    let mut have = String::new();
    if !root.is_empty() && !view.head.is_empty() {
        let fetched = crate::util::git_timeout(
            dir,
            Duration::from_secs(120),
            &["fetch", "--quiet", "--no-tags", &root, &refspec],
        );
        if fetched.ok() {
            have = crate::util::git_timeout(
                dir,
                Duration::from_secs(10),
                &["rev-parse", &format!("refs/heads/{branch}")],
            )
            .stdout
            .trim()
            .to_string();
        }
    }
    if !root.is_empty()
        && !view.head.is_empty()
        && !view.head_sha.is_empty()
        && have != view.head_sha
        && let Some(source) = local_source_of(&root, &view.head, &view.head_sha)
    {
        // The local branch is behind a push the daemon made by url: a
        // refresh that merged the base in (the checkout's remote-tracking
        // ref holds the head), or a fix job's branch pushed onto the pull
        // request's head (that branch holds it). Either way the project's
        // checkout has the commit, and the job needs no upstream for it -
        // a run never resolves push credentials (ADR-041 D4).
        let fetched = crate::util::git_timeout(
            dir,
            Duration::from_secs(120),
            &[
                "fetch",
                "--quiet",
                "--no-tags",
                &root,
                &format!("+{source}:refs/heads/{branch}"),
            ],
        );
        if fetched.ok() {
            have = crate::util::git_timeout(
                dir,
                Duration::from_secs(10),
                &["rev-parse", &format!("refs/heads/{branch}")],
            )
            .stdout
            .trim()
            .to_string();
        }
    }
    if have.is_empty() || (!view.head_sha.is_empty() && have != view.head_sha) {
        let url = upstream_url(project, &view.url);
        if url.is_empty() {
            return Err(format!(
                "the local checkout does not hold {} at {} and no upstream url is known",
                view.head,
                short(&view.head_sha)
            ));
        }
        let (env, cleanup, why) = crate::forge::remote_credential_env(s, root.clone(), &url);
        if !why.is_empty() {
            return Err(why);
        }
        let pull_ref = format!("+refs/pull/{number}/head:refs/heads/{branch}");
        let fetched = crate::forge::git_upstream(
            dir,
            Duration::from_secs(300),
            &env,
            &url,
            &["fetch", "--quiet", "--no-tags", &url, &pull_ref],
        );
        cleanup("", &[]);
        if !fetched.ok() {
            return Err(hive_cred::redact(
                &format!(
                    "fetch of pull/{number}/head failed: {}",
                    crate::run::squeeze(&fetched.stderr, 200)
                ),
                &[],
            ));
        }
        have = crate::util::git_timeout(
            dir,
            Duration::from_secs(10),
            &["rev-parse", &format!("refs/heads/{branch}")],
        )
        .stdout
        .trim()
        .to_string();
    }
    let co = crate::util::git_timeout(
        dir,
        Duration::from_secs(60),
        &["checkout", "--quiet", &branch],
    );
    if !co.ok() {
        return Err(format!(
            "checkout of {branch} failed: {}",
            crate::run::squeeze(&co.stderr, 200)
        ));
    }
    Ok(have)
}

/// Where the project's checkout holds commit `sha`, as a source a review
/// clone fetches it from: the remote-tracking ref of `head` at `sha`
/// ([`tracking_at`]), else any branch or remote-tracking ref at `sha` (a
/// fix job's branch the delivery pushed onto the pull request's head),
/// else the full sha itself when the checkout has that commit at all.
fn local_source_of(root: &str, head: &str, sha: &str) -> Option<String> {
    if let Some(tracking) = tracking_at(root, head, sha) {
        return Some(tracking);
    }
    if sha.len() < 40 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let at = crate::util::git_timeout(
        root,
        Duration::from_secs(10),
        &[
            "for-each-ref",
            &format!("--points-at={sha}"),
            "--format=%(refname)",
            "refs/heads/",
            "refs/remotes/",
        ],
    );
    if let Some(name) = at
        .stdout
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.ends_with("/HEAD"))
    {
        return Some(name.to_string());
    }
    crate::util::git_timeout(
        root,
        Duration::from_secs(10),
        &["cat-file", "-e", &format!("{sha}^{{commit}}")],
    )
    .ok()
    .then(|| sha.to_string())
}

/// The checkout's remote-tracking ref of `head` (`refs/remotes/<remote>/
/// <head>`, any remote) that is at `sha`, when one is.
fn tracking_at(root: &str, head: &str, sha: &str) -> Option<String> {
    crate::util::git_timeout(
        root,
        Duration::from_secs(10),
        &[
            "for-each-ref",
            "--format=%(objectname) %(refname)",
            "refs/remotes/",
        ],
    )
    .stdout
    .lines()
    .filter_map(|l| l.trim().split_once(' '))
    .find(|(oid, name)| {
        *oid == sha
            && name
                .strip_prefix("refs/remotes/")
                .and_then(|r| r.split_once('/'))
                .is_some_and(|(_, b)| b == head)
    })
    .map(|(_, name)| name.to_string())
}

/// The url the pull request's upstream is fetched from: the default
/// branch's tracking remote, else the project's recorded remote.
fn upstream_url(project: &Row, _pr_url: &str) -> String {
    let root = project.str("path");
    let def = crate::baseline::default_branch(project.clone());
    if !root.is_empty()
        && let Some((remote, _, _)) = crate::forge::tracking_of(&root, &def)
    {
        return crate::forge::push_url(&root, &remote);
    }
    project.str("remote")
}

fn short(sha: &str) -> &str {
    if sha.len() > 12 { &sha[..12] } else { sha }
}

/// What merging a pull request's head into its base changes, read from
/// objects in the review clone (`git merge-tree --write-tree BASE HEAD`,
/// then the diff of the base against that tree). The forge lists the
/// change from one merge base of the two; a head with two of them (stacked
/// on a pull request that was refreshed, or cut from a newer default
/// branch than its base holds) lists files the base already gained as the
/// pull request's own (#318 showed ~30 of them, TASK-193). The merge
/// result is what the merge would really change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MergeResult {
    /// The base commit merged into.
    pub base_sha: String,
    /// (path, additions, deletions) of every file the merge changes.
    pub files: Vec<(String, i64, i64)>,
    /// `git diff BASE MERGED`.
    pub diff: String,
}

impl MergeResult {
    /// The paths the forge lists that the merge leaves as they are on the
    /// base: already there, not this pull request's change.
    pub(crate) fn already_on_base(&self, view: &PrView) -> Vec<String> {
        view.files
            .iter()
            .map(|(p, _, _)| p)
            .filter(|p| !self.files.iter().any(|(m, _, _)| m == *p))
            .cloned()
            .collect()
    }

    /// Whether the merge result narrows the forge's file list: every file
    /// it changes is one the forge lists, and the forge lists more. Only
    /// then is it read instead of the forge's list; a merge result with a
    /// file the forge does not list means the checkout's base is behind
    /// the forge's, and the forge is right.
    pub(crate) fn narrows(&self, view: &PrView) -> bool {
        self.files
            .iter()
            .all(|(m, _, _)| view.files.iter().any(|(p, _, _)| p == m))
            && !self.already_on_base(view).is_empty()
    }

    /// The view with the merge result's files and line counts, for the
    /// size rule: files already on the base are not read.
    pub(crate) fn applied_to(&self, view: &PrView) -> PrView {
        PrView {
            files: self.files.clone(),
            additions: self.files.iter().map(|f| f.1).sum(),
            deletions: self.files.iter().map(|f| f.2).sum(),
            ..view.clone()
        }
    }
}

/// The ref a review clone holds the pull request's base at.
fn review_base_ref(number: i64) -> String {
    format!("refs/review/pr-{number}-base")
}

/// The merge result of the pull request in `dir`, the review clone `hive
/// review checkout` put on `review/pr-N`: None when the clone does not
/// hold the head the forge reports (no checkout yet), the base cannot be
/// fetched from the project's checkout, or the head does not merge clean.
/// The base is the newest of the project checkout's `<base>` and its
/// remote-tracking refs of it.
pub(crate) fn merge_result(project: &Row, view: &PrView, dir: &str) -> Option<MergeResult> {
    let git = |args: &[&str]| crate::util::git_timeout(dir, Duration::from_secs(60), args);
    let head = git(&[
        "rev-parse",
        "--verify",
        "--quiet",
        &format!("refs/heads/{}", review_branch(view.number)),
    ]);
    let head = head.stdout.trim().to_string();
    if head.is_empty() || (!view.head_sha.is_empty() && head != view.head_sha) {
        return None;
    }
    let root = project.str("path");
    if root.is_empty() || view.base.is_empty() {
        return None;
    }
    let base_ref = newest_base_ref(&root, &view.base)?;
    let dest = review_base_ref(view.number);
    if !git(&[
        "fetch",
        "--quiet",
        "--no-tags",
        &root,
        &format!("+{base_ref}:{dest}"),
    ])
    .ok()
    {
        return None;
    }
    let base_sha = git(&["rev-parse", "--verify", "--quiet", &dest])
        .stdout
        .trim()
        .to_string();
    if base_sha.is_empty() {
        return None;
    }
    merge_of(dir, &base_sha, &head)
}

/// The merge result read in the project's own checkout, without moving a
/// ref there (`merge-tree` adds the merged tree's objects, nothing else): for the brief of
/// a review queued before any clone holds the head. None when the
/// checkout lacks the head commit or the merge does not come out clean.
pub(crate) fn merge_result_at_root(project: &Row, view: &PrView) -> Option<MergeResult> {
    let root = project.str("path");
    if root.is_empty() || view.base.is_empty() || view.head_sha.is_empty() {
        return None;
    }
    let have = crate::util::git_timeout(
        &root,
        Duration::from_secs(10),
        &["cat-file", "-e", &format!("{}^{{commit}}", view.head_sha)],
    );
    if !have.ok() {
        return None;
    }
    let base_ref = newest_base_ref(&root, &view.base)?;
    let base_sha = crate::util::git_timeout(
        &root,
        Duration::from_secs(10),
        &["rev-parse", "--verify", "--quiet", &base_ref],
    )
    .stdout
    .trim()
    .to_string();
    if base_sha.is_empty() {
        return None;
    }
    merge_of(&root, &base_sha, &view.head_sha)
}

/// `git merge-tree --write-tree BASE HEAD` in `dir` and the diff of the
/// base against the tree it writes; None on a conflict or any git error.
fn merge_of(dir: &str, base_sha: &str, head: &str) -> Option<MergeResult> {
    let git = |args: &[&str]| crate::util::git_timeout(dir, Duration::from_secs(60), args);
    let merged = git(&["merge-tree", "--write-tree", base_sha, head]);
    if !merged.ok() {
        return None;
    }
    let tree = merged.stdout.lines().next()?.trim().to_string();
    let numstat = git(&["diff", "--numstat", "--no-renames", base_sha, &tree]);
    let diff = git(&["diff", "--no-renames", base_sha, &tree]);
    if !numstat.ok() || !diff.ok() {
        return None;
    }
    let files = numstat
        .stdout
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, '\t');
            let a = f.next()?.parse().unwrap_or(0);
            let d = f.next()?.parse().unwrap_or(0);
            Some((f.next()?.to_string(), a, d))
        })
        .collect();
    Some(MergeResult {
        base_sha: base_sha.to_string(),
        files,
        diff: diff.stdout,
    })
}

/// The project checkout's ref of branch `base` that holds every other one
/// (`refs/heads/<base>` or a `refs/remotes/<remote>/<base>`): the daemon
/// may have pushed a refreshed base by url, ahead of the local branch.
/// The local branch when none holds the rest.
fn newest_base_ref(root: &str, base: &str) -> Option<String> {
    let git = |args: &[&str]| crate::util::git_timeout(root, Duration::from_secs(10), args);
    let listed = git(&[
        "for-each-ref",
        "--format=%(refname)",
        &format!("refs/heads/{base}"),
        "refs/remotes/",
    ]);
    let refs: Vec<String> = listed
        .stdout
        .lines()
        .map(str::trim)
        .filter(|name| {
            *name == format!("refs/heads/{base}")
                || name
                    .strip_prefix("refs/remotes/")
                    .and_then(|r| r.split_once('/'))
                    .is_some_and(|(_, b)| b == base)
        })
        .map(str::to_string)
        .collect();
    let holds_all = |r: &String| {
        refs.iter()
            .all(|o| o == r || git(&["merge-base", "--is-ancestor", o, r]).ok())
    };
    refs.iter()
        .find(|r| holds_all(r))
        .or_else(|| refs.iter().find(|r| r.starts_with("refs/heads/")))
        .or(refs.first())
        .cloned()
}

/// The note `hive review show`/`diff` print when the forge's file list is
/// not the merge result's.
pub(crate) fn merge_result_note(view: &PrView, mr: &MergeResult) -> Vec<String> {
    let mut lines = vec![format!(
        "The forge lists {} files for #{}, but merging its head into {} ({}) changes {}: the forge reads the change from another merge base (a stacked or refreshed head). Judge the merge result; it is what lands.",
        view.files.len(),
        view.number,
        view.base,
        short(&mr.base_sha),
        mr.files.len()
    )];
    let already = mr.already_on_base(view);
    if !already.is_empty() {
        lines.push(format!(
            "Already on {}, not this pull request's change ({}):",
            view.base,
            already.len()
        ));
        lines.extend(already.into_iter().map(|p| format!("  {p}")));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::*;
    use crate::test_helpers_daemon::*;

    /// A `gh` on PATH that answers like GitHub: `pr view` prints the JSON in
    /// the `view` file (the test writes it), `pr diff` a one-line diff,
    /// `pr merge`/`pr review`/`pr comment` succeed unless the `fail` file
    /// names the verb, and `auth status` knows no accounts. Every call is
    /// logged. A `pushed` file holding a sha is a push that lands while
    /// `pr merge` runs: the view becomes `view.next`, and a merge pinned
    /// with `--match-head-commit` to another commit is refused as GitHub
    /// refuses it; an unpinned one merges whatever the head is.
    fn fake_gh() -> (
        tempfile::TempDir,
        hive_testutil::SetenvGuard,
        String,
        std::path::PathBuf,
    ) {
        let bin = tempfile::tempdir().unwrap();
        let log = bin.path().join("gh.log").display().to_string();
        let view = bin.path().join("view");
        std::fs::write(
            &view,
            view_json(7, "hive/task/TASK-001", &[("src/a.rs", 5, 2)]),
        )
        .unwrap();
        let fail = bin.path().join("fail");
        std::fs::write(&fail, "").unwrap();
        let body = format!(
            "#!/bin/sh\necho \"$@\" >> '{log}'\nif grep -q \"^$2$\" '{fail}'; then echo \"$(cat '{failmsg}')\" >&2; exit 1; fi\ncase \"$1 $2\" in\n\"pr view\") cat '{view}' ;;\n\"pr diff\") echo 'diff --git a/src/a.rs b/src/a.rs' ;;\n\"pr merge\") if [ -s '{pushed}' ]; then cp '{next}' '{view}'; want=$(cat '{pushed}'); pin=''; prev=''; for a in \"$@\"; do [ \"$prev\" = --match-head-commit ] && pin=\"$a\"; prev=\"$a\"; done; if [ -n \"$pin\" ] && [ \"$pin\" != \"$want\" ]; then echo 'GraphQL: Head branch was modified. Review and try the merge again. (mergePullRequest)' >&2; exit 1; fi; fi; echo merged ;;\n\"pr review\") echo reviewed ;;\n\"pr comment\") echo commented ;;\n\"auth status\") exit 1 ;;\n*) echo \"unexpected gh $*\" >&2; exit 2 ;;\nesac\n",
            view = view.display(),
            fail = fail.display(),
            failmsg = bin.path().join("failmsg").display(),
            pushed = bin.path().join("pushed").display(),
            next = bin.path().join("view.next").display(),
        );
        std::fs::write(bin.path().join("failmsg"), "HTTP 422: boom").unwrap();
        let path = bin.path().join("gh");
        std::fs::write(&path, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let guard = hive_testutil::setenv(
            "PATH",
            format!(
                "{}:{}",
                bin.path().display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        );
        (bin, guard, log, view)
    }

    fn view_json(number: i64, head: &str, files: &[(&str, i64, i64)]) -> String {
        view_value(number, head, files).to_string()
    }

    /// The `gh pr view` answer for an open pull request at `abc123` with
    /// one green check; a test edits the fields it wants otherwise.
    fn view_value(number: i64, head: &str, files: &[(&str, i64, i64)]) -> Value {
        let adds: i64 = files.iter().map(|f| f.1).sum();
        let dels: i64 = files.iter().map(|f| f.2).sum();
        json!({
            "number": number, "title": format!("PR {number} title"), "body": "what it does",
            "url": format!("https://github.com/o/r/pull/{number}"), "state": "OPEN",
            "headRefName": head, "headRefOid": "abc123", "baseRefName": "main",
            "author": {"login": "hive-bot"}, "additions": adds, "deletions": dels,
            "files": files.iter().map(|(p, a, d)| json!({"path": p, "additions": a, "deletions": d})).collect::<Vec<_>>(),
            "isDraft": false, "mergeStateStatus": "CLEAN",
            "statusCheckRollup": [{"__typename": "CheckRun", "name": "check", "status": "COMPLETED", "conclusion": "SUCCESS"}],
        })
    }

    /// Rewrites the fake gh's `pr view` answer for #7 with `edit` applied.
    fn view_with(view: &std::path::Path, edit: impl FnOnce(&mut Value)) {
        let mut v = view_value(7, "hive/task/TASK-001", &[("src/a.rs", 5, 2)]);
        edit(&mut v);
        std::fs::write(view, v.to_string()).unwrap();
    }

    fn view_of(number: i64, head: &str, files: &[(&str, i64, i64)]) -> PrView {
        PrView::from_json(&serde_json::from_str(&view_json(number, head, files)).unwrap())
    }

    fn calls(log: &str) -> Vec<String> {
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with("pr "))
            .map(|l| l.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
            .collect()
    }

    fn land_pr(s: &hive_store::Store, number: i64, kind: &str, task: &str, job: &str) {
        let head = if kind == "task" {
            format!("hive/task/{task}")
        } else {
            format!("hive/worker/{job}")
        };
        let mut d = json!({
            "project": "proj", "kind": kind, "number": number, "url": format!("https://github.com/o/r/pull/{number}"),
            "head": head, "base": "main", "remote": "origin", "from": "f00", "to": "abc123",
            "jobs": [job], "commits": 1, "opened": true, "title": format!("PR {number} title"),
        });
        if !task.is_empty() {
            d["task"] = json!(task);
        }
        if !job.is_empty() {
            d["job"] = json!(job);
        }
        event(s, TEST_NOW, "daemon", "land.pr", "proj", d);
    }

    fn events(s: &hive_store::Store, action: &str) -> Vec<Value> {
        crate::util::must_rows(
            &*s.conn().unwrap(),
            "SELECT detail FROM events WHERE action = ? ORDER BY seq",
            &[&action],
        )
        .iter()
        .map(|r| serde_json::from_str(&r.str("detail")).unwrap())
        .collect()
    }

    const PROVIDER_STOP: &str = "worker exited 3: harness stopped: provider_error after 5 model calls and 6 commands; format_errors=0; error: copilot: error sending request for url (https://api.business.githubcopilot.com/chat/completions)";

    /// The queued review job fails with `result` at `at`.
    fn end_review(s: &hive_store::Store, result: &str, at: &str) {
        exec1(
            s,
            "UPDATE jobs SET status = 'failed', result = ?, finished_at = ? WHERE kind = 'review' AND status = 'queued'",
            &[&result, &at],
        );
    }

    fn jobs_of(s: &hive_store::Store, kind: &str) -> Vec<Row> {
        crate::util::must_rows(
            &*s.conn().unwrap(),
            "SELECT * FROM jobs WHERE kind = ? ORDER BY created_at, id",
            &[&kind],
        )
    }

    #[test]
    fn the_complexity_rule_names_every_reason() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        let small = view_of(
            7,
            "hive/task/TASK-001",
            &[("src/a.rs", 5, 2), ("Cargo.lock", 900, 900)],
        );
        assert!(
            reasons_for(&s, &small).is_empty(),
            "lockfile lines do not count"
        );

        let many: Vec<(String, i64, i64)> =
            (0..21).map(|i| (format!("src/f{i}.rs"), 1, 0)).collect();
        let files: Vec<(&str, i64, i64)> =
            many.iter().map(|(p, a, d)| (p.as_str(), *a, *d)).collect();
        let big = view_of(7, "hive/x/y", &files);
        assert!(
            reasons_for(&s, &big).is_empty(),
            "size alone never hands a pull request to the owner"
        );
        assert_eq!(
            care_for(&s, &big),
            ["21 files / 21 lines changed (the usual reading is 20 files / 600 lines)"]
        );

        let long = view_of(
            7,
            "hive/x/y",
            &[("src/a.rs", 400, 201), ("web/hub/out/x.js", 5000, 5000)],
        );
        assert!(reasons_for(&s, &long).is_empty());
        assert_eq!(
            care_for(&s, &long),
            ["1 files / 601 lines changed (the usual reading is 20 files / 600 lines)"]
        );
        set_setting(&s, "review.max_lines", "700");
        assert!(care_for(&s, &view_of(7, "hive/x/y", &[("src/a.rs", 400, 201)])).is_empty());

        let r = reasons_for(
            &s,
            &view_of(
                7,
                "hive/x/y",
                &[
                    (".github/workflows/ci.yml", 1, 1),
                    (".env.local", 1, 0),
                    ("ops/db_password.txt", 1, 0),
                    ("src/a.rs", 1, 0),
                ],
            ),
        );
        assert_eq!(
            r,
            [
                "touches .env.local",
                "touches .github/workflows/ci.yml",
                "touches ops/db_password.txt"
            ]
        );
        let r = reasons_for(
            &s,
            &view_of(7, "hive/x/y", &[("docs/decisions/adr-1.md", 1, 0)]),
        );
        assert_eq!(
            r,
            ["touches docs/decisions/adr-1.md"],
            "the owner's paths are guarded on a hive/ branch"
        );

        let mostly_deletes = view_of(7, "hive/x/y", &[("src/a.rs", 10, 250)]);
        assert!(reasons_for(&s, &mostly_deletes).is_empty());
        assert_eq!(
            care_for(&s, &mostly_deletes),
            ["removes more than it adds (250 lines removed, 10 added)"]
        );
        assert!(care_for(&s, &view_of(7, "hive/x/y", &[("src/a.rs", 100, 150)])).is_empty());

        let r = reasons_for(&s, &view_of(7, "feature/by-hand", &[("src/a.rs", 1, 0)]));
        assert_eq!(r, ["opened by a human/other tool (branch feature/by-hand)"]);
        assert!(
            reasons_for(&s, &view_of(7, "evolve/B-013", &[("src/a.rs", 1, 0)])).is_empty(),
            "a kept experiment's branch is Hive's own"
        );
        // A pull request opened before the rename has its head under
        // `pulse/`. It is Hive's own, with the owner's paths closed to it
        // like any agent's branch.
        for head in [
            "pulse/fjord-55/job-20261115T175900Z-cef603",
            "pulse/task-TASK-116",
        ] {
            assert!(
                reasons_for(&s, &view_of(7, head, &[("src/a.rs", 1, 0)])).is_empty(),
                "{head}"
            );
            assert_eq!(
                reasons_for(&s, &view_of(7, head, &[(".github/dependabot.yml", 1, 0)])),
                ["touches .github/dependabot.yml"],
                "{head}"
            );
        }
        let r = reasons_for(&s, &view_of(7, "pulsed/x", &[("src/a.rs", 1, 0)]));
        assert_eq!(r, ["opened by a human/other tool (branch pulsed/x)"]);

        set_setting(&s, "review.merge", "ask");
        let r = reasons_for(&s, &view_of(7, "hive/x/y", &[("src/a.rs", 1, 0)]));
        assert_eq!(r, ["the owner asked to merge every pull request"]);
    }

    #[test]
    fn a_large_pull_request_gets_a_brief_that_reads_with_care_and_may_merge() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        let pr = OpenPr {
            kind: "job".into(),
            number: 7,
            url: "https://github.com/o/r/pull/7".into(),
            title: "PR 7 title".into(),
            head: "hive/x/y".into(),
            base: "main".into(),
            ..Default::default()
        };
        let view = view_of(7, "hive/x/y", &[("data/words.json", 900, 100)]);
        let care = care_for(&s, &view);
        let brief = review_brief("proj", &pr, &view, &[], &care, "npm test");
        assert!(brief.contains("You may merge it yourself"), "{brief}");
        assert!(
            brief.contains("Read it with extra care: 1 files / 1000 lines changed"),
            "{brief}"
        );
        assert!(brief.contains("`hive review merge 7`"), "{brief}");
        assert!(!brief.contains("You may NOT merge"), "{brief}");
    }

    /// The review job of a task whose brief names its proof is told to
    /// check it off, and that its merge needs every check named; a brief
    /// without a proof adds nothing.
    #[test]
    fn a_review_job_is_told_of_the_proof_its_brief_asks_for() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        let task = hive_tasks::new(
            &s,
            "proj",
            "Fair lane",
            "Make it fair.\n\nProof:\n- a unit test\n- the check\n",
            0,
            hive_store::HUMAN_AGENT,
        )
        .unwrap();
        land_pr(&s, 7, "task", &task.id, "JOB-a");
        tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        let jobs = jobs_of(&s, "review");
        assert_eq!(jobs.len(), 1);
        let brief = jobs[0].str("brief");
        assert!(
            brief.contains(&format!(
                "The brief of task {} names its proof: 2 checks, which `hive review show 7` lists by number.",
                task.id
            )),
            "{brief}"
        );
        assert!(brief.contains("`--met 1,2`"), "{brief}");
        assert!(
            brief.contains("`hive review merge 7` is refused while a check is unnamed or not met (review.proof)"),
            "{brief}"
        );
        // The procedure says where what was asked is printed.
        assert!(
            brief.contains("then what was asked: the brief of the pull request's task or job"),
            "{brief}"
        );
    }

    #[test]
    fn one_review_job_per_project_and_none_while_one_runs() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        land_pr(&s, 8, "job", "", "JOB-b");

        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(
            lines.iter().any(|l| l.contains("#7 queued for review")),
            "{lines:?}"
        );
        let jobs = jobs_of(&s, "review");
        assert_eq!(jobs.len(), 1, "one review job per project at a time");
        let job = &jobs[0];
        assert_eq!(job.str("source"), "review:proj:7");
        assert_eq!(job.str("title"), "Review PR #7: PR 7 title");
        assert_eq!(job.str("status"), "queued");
        assert!(crate::jobs::is_owner_driven(job));
        let brief = job.str("brief");
        assert!(brief.contains("hive review show 7"), "{brief}");
        assert!(brief.contains("hive review checkout 7"), "{brief}");
        assert!(brief.contains("hive review diff 7"), "{brief}");
        assert!(brief.contains("hive review merge 7"), "{brief}");
        assert!(brief.contains("hive review changes 7 --note"), "{brief}");
        assert!(brief.contains("hive review owner 7 --note"), "{brief}");
        assert!(
            brief.contains("hive job finish $HIVE_JOB done --result"),
            "{brief}"
        );
        assert!(brief.contains("the work of task TASK-001"), "{brief}");
        assert!(!brief.contains("You may NOT merge"), "{brief}");
        assert!(!brief.contains("names its proof"), "{brief}");
        let queued = events(&s, "review.queued");
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0]["number"], 7);
        assert_eq!(queued[0]["job"], job.str("id"));
        assert_eq!(queued[0]["kind"], "task");
        assert_eq!(queued[0]["task"], "TASK-001");
        assert_eq!(queued[0]["reasons"], json!([]));
        assert_eq!(calls(&log), ["pr view 7"]);

        // Queued: nothing more is queued, nothing is asked of GitHub.
        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(lines.is_empty(), "{lines:?}");
        for status in ["leased", "waiting"] {
            exec1(
                &s,
                "UPDATE jobs SET status = ? WHERE id = ?",
                &[&status, &job.str("id")],
            );
            let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
            assert!(lines.is_empty(), "{status}: {lines:?}");
            assert_eq!(jobs_of(&s, "review").len(), 1);
            assert_eq!(calls(&log), ["pr view 7"]);
        }

        // The verdict came (merged by the agent): the next pass reviews #8.
        event(
            &s,
            TEST_NOW,
            "reviewer",
            "review.merged",
            "proj",
            json!({"project": "proj", "number": 7, "url": "u", "by": "reviewer"}),
        );
        exec1(
            &s,
            "UPDATE jobs SET status = 'done' WHERE id = ?",
            &[&job.str("id")],
        );
        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(
            lines.iter().any(|l| l.contains("#8 queued for review")),
            "{lines:?}"
        );
        let jobs = jobs_of(&s, "review");
        assert_eq!(jobs.len(), 2);
        let eight = jobs
            .iter()
            .find(|j| j.str("source") == "review:proj:8")
            .expect("a review job of #8");
        assert!(
            eight.str("brief").contains("the branch of job JOB-b"),
            "{}",
            eight.str("brief")
        );
        assert_eq!(events(&s, "review.failed").len(), 0);
    }

    #[test]
    fn a_complex_pull_request_is_reviewed_for_the_owner() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "experiment", "", "JOB-a");
        std::fs::write(
            &view,
            view_json(
                7,
                "hive/worker/JOB-a",
                &[("src/a.rs", 1, 0), (".github/workflows/ci.yml", 1, 0)],
            ),
        )
        .unwrap();
        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(
            lines
                .iter()
                .any(|l| l.contains("for the owner: touches .github/workflows/ci.yml")),
            "{lines:?}"
        );
        let job = &jobs_of(&s, "review")[0];
        let brief = job.str("brief");
        assert!(
            brief.contains("You may NOT merge this pull request"),
            "{brief}"
        );
        assert!(
            brief.contains("- touches .github/workflows/ci.yml"),
            "{brief}"
        );
        assert!(brief.contains("the only verdict allowed"), "{brief}");
        assert!(!brief.contains("`hive review changes 7"), "{brief}");
        assert_eq!(
            events(&s, "review.queued")[0]["reasons"],
            json!(["touches .github/workflows/ci.yml"])
        );
    }

    #[test]
    fn the_owners_merge_click_merges_as_owner_once() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        event(
            &s,
            TEST_NOW,
            "human",
            "review.ask",
            "proj",
            json!({"project": "proj", "number": 7, "action": "merge", "task": "TASK-001"}),
        );

        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(
            lines.iter().any(|l| l.contains("#7 merged for the owner")),
            "{lines:?}"
        );
        let merged = events(&s, "review.merged");
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0]["by"], "owner");
        assert_eq!(merged[0]["number"], 7);
        assert_eq!(merged[0]["url"], "https://github.com/o/r/pull/7");
        assert_eq!(merged[0]["head_sha"], "abc123");
        assert_eq!(merged[0]["checks"], 1);
        assert!(merged[0].get("no_checks").is_none(), "{}", merged[0]);
        assert_eq!(calls(&log), ["pr view 7", "pr merge 7"]);
        assert!(
            jobs_of(&s, "review").is_empty(),
            "a merged pull request needs no review"
        );

        // Settled: the ask is not honoured twice.
        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(lines.is_empty(), "{lines:?}");
        assert_eq!(calls(&log), ["pr view 7", "pr merge 7"]);
    }

    /// A merge whose head another open pull request is based on keeps the
    /// branch: GitHub closes the pull requests whose base `--delete-branch`
    /// deletes (#170 was lost so when #168 merged), so delivery moves them
    /// first and deletes the branch after. With nothing on it, the branch
    /// goes with the merge.
    #[test]
    fn a_merge_keeps_its_branch_while_a_pull_request_is_based_on_it() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        event(
            &s,
            TEST_NOW,
            "daemon",
            "land.pr",
            "proj",
            json!({"project": "proj", "kind": "task", "task": "TASK-002", "number": 8,
                "url": "https://github.com/o/r/pull/8", "head": "hive/task/TASK-002",
                "base": "hive/task/TASK-001", "stack_on": 7, "to": "def456", "opened": true,
                "title": "PR 8 title"}),
        );
        let merge_lines = |log: &str| -> Vec<String> {
            std::fs::read_to_string(log)
                .unwrap_or_default()
                .lines()
                .filter(|l| l.starts_with("pr merge"))
                .map(str::to_string)
                .collect()
        };

        merge(&s, &proj, 7, "reviewer-1", "reviewer-1", TEST_NOW).unwrap();
        let merges = merge_lines(&log);
        assert_eq!(merges.len(), 1, "{merges:?}");
        assert!(merges[0].contains("--merge"), "{merges:?}");
        assert!(!merges[0].contains("--delete-branch"), "{merges:?}");
        let merged = events(&s, "review.merged");
        assert_eq!(merged[0]["branch_kept_for"], json!([8]), "{}", merged[0]);

        // Nothing is based on #9's head: its branch goes with the merge.
        land_pr(&s, 9, "task", "TASK-003", "JOB-c");
        view_with(&view, |v| {
            v["number"] = json!(9);
            v["url"] = json!("https://github.com/o/r/pull/9");
            v["headRefName"] = json!("hive/task/TASK-003");
        });
        merge(&s, &proj, 9, "reviewer-1", "reviewer-1", TEST_NOW).unwrap();
        let merges = merge_lines(&log);
        assert_eq!(merges.len(), 2, "{merges:?}");
        assert!(merges[1].contains("--delete-branch"), "{merges:?}");
        let merged = events(&s, "review.merged");
        assert!(merged[1].get("branch_kept_for").is_none(), "{}", merged[1]);
    }

    /// A merge whose store cannot say which pull requests are open keeps
    /// its branch: an empty answer read as "nothing is based on it" passed
    /// `--delete-branch`, and the forge closes for good whatever is stacked
    /// on that branch. The merge itself goes through and says why the
    /// branch stayed.
    #[test]
    fn a_merge_keeps_its_branch_when_the_store_cannot_say_what_is_open() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        PR_STATES_UNREAD.set(true);
        let merged = merge(&s, &proj, 7, "reviewer-1", "reviewer-1", TEST_NOW);
        PR_STATES_UNREAD.set(false);
        merged.unwrap();
        let merges: Vec<String> = std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with("pr merge"))
            .map(str::to_string)
            .collect();
        assert_eq!(merges.len(), 1, "{merges:?}");
        assert!(!merges[0].contains("--delete-branch"), "{merges:?}");
        let merged = events(&s, "review.merged");
        assert!(
            merged[0]["branch_kept"]
                .as_str()
                .is_some_and(|w| w.contains("could not be read")),
            "{}",
            merged[0]
        );
    }

    /// A pull request stacked on the one that merges keeps that branch
    /// whatever its own review said: under a "changes" verdict (its fix job
    /// running) or handed to the owner it is out of the review queue but
    /// still open on the forge, and `--delete-branch` would close it for
    /// good (#267 closed so when #266 merged on 26 November).
    #[test]
    fn a_merge_keeps_its_branch_for_a_stacked_pull_request_under_changes_or_with_the_owner() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        let merge_lines = |log: &str| -> Vec<String> {
            std::fs::read_to_string(log)
                .unwrap_or_default()
                .lines()
                .filter(|l| l.starts_with("pr merge"))
                .map(str::to_string)
                .collect()
        };
        for (i, verdict) in ["review.changes", "review.owner"].into_iter().enumerate() {
            let below = 7 + 10 * i as i64;
            let above = below + 1;
            land_pr(&s, below, "task", "TASK-001", "JOB-a");
            view_with(&view, |v| {
                v["number"] = json!(below);
                v["url"] = json!(format!("https://github.com/o/r/pull/{below}"));
            });
            event(
                &s,
                TEST_NOW,
                "daemon",
                "land.pr",
                "proj",
                json!({"project": "proj", "kind": "task", "task": "TASK-002", "number": above,
                    "url": format!("https://github.com/o/r/pull/{above}"), "head": "hive/task/TASK-002",
                    "base": "hive/task/TASK-001", "stack_on": below, "to": "def456", "opened": true,
                    "title": "stacked"}),
            );
            event(
                &s,
                TEST_NOW,
                "reviewer-1",
                verdict,
                "proj",
                json!({"project": "proj", "number": above, "note": "fix it"}),
            );
            assert!(
                open_prs(&s.conn().unwrap(), "proj")
                    .iter()
                    .all(|p| p.number != above),
                "out of the review queue under {verdict}"
            );

            merge(&s, &proj, below, "owner", "owner", TEST_NOW).unwrap();
            let merges = merge_lines(&log);
            assert_eq!(merges.len(), i + 1, "{merges:?}");
            assert!(
                !merges[i].contains("--delete-branch"),
                "{verdict}: {merges:?}"
            );
            let merged = events(&s, "review.merged");
            assert_eq!(merged[i]["branch_kept_for"], json!([above]), "{verdict}");
            // The one below is merged now; the next round starts afresh.
            event(
                &s,
                TEST_NOW,
                "daemon",
                "land.merged",
                "proj",
                json!({"project": "proj", "number": above}),
            );
        }
    }

    /// The owner's click, like the reviewer's verdict, goes through the
    /// forge's gate: a red or running check, a draft, a blocked merge state
    /// or a head that moved is refused without a `review.failed`, and the
    /// ask stands for the pass that finds the pull request ready.
    #[test]
    fn the_owners_merge_click_waits_for_green_checks_and_the_shown_head() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        event(
            &s,
            TEST_NOW,
            "human",
            "review.ask",
            "proj",
            json!({"project": "proj", "number": 7, "action": "merge", "task": "TASK-001"}),
        );
        // Before any review was queued, the head the hub showed is the one
        // the newest land.pr pushed; the forge holds another commit now.
        view_with(&view, |v| v["headRefOid"] = json!("def456def456def456"));
        assert_eq!(
            merge_as_owner(&s, &proj, 7, "", TEST_NOW).unwrap_err(),
            "the pull request moved since Hive pushed it: pushed abc123, now def456def456; it is reviewed again"
        );
        assert!(events(&s, "review.failed").is_empty());
        let refused = |why: &str| {
            let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
            let line = lines
                .iter()
                .find(|l| l.contains("#7 could not be merged for the owner"))
                .unwrap_or_else(|| panic!("{lines:?}"));
            assert!(line.contains(why), "{line}");
            assert!(events(&s, "review.merged").is_empty());
            assert!(
                events(&s, "review.failed").is_empty(),
                "a refusal is no failure"
            );
            assert!(
                !calls(&log).iter().any(|c| c.starts_with("pr merge")),
                "{:?}",
                calls(&log)
            );
        };

        view_with(&view, |v| {
            v["statusCheckRollup"] = json!([
                {"__typename": "CheckRun", "name": "check", "status": "COMPLETED", "conclusion": "FAILURE"},
                {"__typename": "CheckRun", "name": "lint", "status": "IN_PROGRESS", "conclusion": null}
            ]);
        });
        refused("pull request #7 has failing checks: check; a red check is never merged");
        // The next pass finds the same red check: the ask still stands and
        // nothing is merged, but the refusal is said once, not every pass.
        let again = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(
            !again
                .iter()
                .any(|l| l.contains("#7 could not be merged for the owner")),
            "{again:?}"
        );
        assert!(events(&s, "review.merged").is_empty());

        view_with(&view, |v| {
            v["statusCheckRollup"] = json!([
                {"__typename": "CheckRun", "name": "check", "status": "QUEUED", "conclusion": null},
                {"__typename": "StatusContext", "context": "ci/slow", "state": "PENDING"}
            ]);
        });
        refused(
            "pull request #7 has checks pending: check, ci/slow; it is merged when they are green",
        );

        view_with(&view, |v| v["isDraft"] = json!(true));
        refused("pull request #7 is a draft");

        view_with(&view, |v| v["mergeStateStatus"] = json!("BLOCKED"));
        refused("pull request #7 is blocked on GitHub (mergeStateStatus BLOCKED");

        view_with(&view, |v| v["mergeStateStatus"] = json!("DIRTY"));
        refused("pull request #7 conflicts with its base (mergeStateStatus DIRTY)");

        view_with(&view, |v| v["mergeStateStatus"] = json!("BEHIND"));
        refused("pull request #7 is behind its base (mergeStateStatus BEHIND)");

        // The pass queued a review at abc123; the forge holds another commit
        // now: the refusal names the review.
        assert_eq!(events(&s, "review.queued")[0]["sha"], "abc123");
        view_with(&view, |v| v["headRefOid"] = json!("def456def456def456"));
        refused(
            "the pull request moved since it was reviewed: reviewed abc123, now def456def456; it is reviewed again",
        );

        // Green, clean and at the head the owner saw: merged, the ask honoured.
        view_with(&view, |_| {});
        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(
            lines.iter().any(|l| l.contains("#7 merged for the owner")),
            "{lines:?}"
        );
        assert_eq!(events(&s, "review.merged").len(), 1);
        assert_eq!(
            calls(&log)
                .iter()
                .filter(|c| c.starts_with("pr merge"))
                .count(),
            1
        );
    }

    /// A pull request with no check at all merges: the project may have no
    /// CI. When it has workflows, the `review.merged` says none reported.
    #[test]
    fn a_merge_with_no_checks_reported_is_allowed_and_noted_when_the_project_has_workflows() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, view) = fake_gh();
        let s = new_store();
        let (proj, repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        view_with(&view, |v| v["statusCheckRollup"] = json!([]));
        merge(&s, &proj, 7, "reviewer", "reviewer", TEST_NOW).unwrap();
        let merged = events(&s, "review.merged");
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0]["checks"], 0);
        assert!(
            merged[0].get("no_checks").is_none(),
            "no workflows, no note: {}",
            merged[0]
        );

        land_pr(&s, 8, "job", "", "JOB-b");
        let wf = std::path::Path::new(&repo).join(".github/workflows");
        std::fs::create_dir_all(&wf).unwrap();
        std::fs::write(wf.join("ci.yml"), "name: ci\n").unwrap();
        view_with(&view, |v| {
            v["number"] = json!(8);
            v["statusCheckRollup"] = json!([]);
        });
        merge(&s, &proj, 8, "reviewer", "reviewer", TEST_NOW).unwrap();
        let merged = events(&s, "review.merged");
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[1]["no_checks"], true);
        assert!(
            merged[1]["note"]
                .as_str()
                .unwrap()
                .contains("merged with no checks reported"),
            "{}",
            merged[1]
        );

        // pipeline.watch off: the project watches no CI, no note.
        land_pr(&s, 9, "job", "", "JOB-c");
        s.set_setting("owner", crate::pipeline::WATCH, "off")
            .unwrap();
        view_with(&view, |v| {
            v["number"] = json!(9);
            v["statusCheckRollup"] = json!([]);
        });
        merge(&s, &proj, 9, "reviewer", "reviewer", TEST_NOW).unwrap();
        let merged = events(&s, "review.merged");
        assert_eq!(merged.len(), 3);
        assert!(merged[2].get("no_checks").is_none(), "{}", merged[2]);
    }

    #[test]
    fn a_failed_owner_merge_is_recorded_and_not_retried() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (bin, _path, log, _view) = fake_gh();
        std::fs::write(bin.path().join("fail"), "merge\n").unwrap();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        event(
            &s,
            TEST_NOW,
            "human",
            "review.ask",
            "proj",
            json!({"project": "proj", "number": 7, "action": "merge"}),
        );
        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(
            lines.iter().any(|l| l.contains(
                "#7 could not be merged for the owner: gh pr merge failed: HTTP 422: boom"
            )),
            "{lines:?}"
        );
        let failed = events(&s, "review.failed");
        assert_eq!(failed.len(), 1);
        assert!(failed[0]["error"].as_str().unwrap().contains("HTTP 422"));
        // The pull request is still open, so the pass queues its review.
        assert_eq!(jobs_of(&s, "review").len(), 1);
        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(lines.is_empty(), "{lines:?}");
        assert_eq!(
            calls(&log)
                .iter()
                .filter(|c| c.starts_with("pr merge"))
                .count(),
            1
        );
    }

    /// TASK-147: a review job that cannot check the pull request out ends
    /// with its own verdict, `review.again` (`checkout`): the next pass
    /// queues a fresh review of the same head, and that attempt never counts
    /// as a failed reading. But a checkout that failed
    /// [`MAX_CHECKOUT_FAILURES`] times at one head fails every time (amistio
    /// #199 and blog #96 got 500 review jobs each): no further review is
    /// queued at that head, and the owner gets the pull request with the
    /// checkout's error. A new head is reviewed again, its count from zero.
    #[test]
    fn a_review_that_cannot_check_out_is_queued_again_then_handed_to_the_owner() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, view_file) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        let tend = |s: &hive_store::Store| tend_reviews(s, std::slice::from_ref(&proj), TEST_NOW);
        let mut view = view_of(7, "hive/worker/JOB-a", &[("src/a.rs", 5, 2)]);
        let queued_at = |s: &hive_store::Store, sha: &str| {
            events(s, "review.queued")
                .iter()
                .filter(|e| e["sha"] == sha)
                .count()
        };
        // Records the failed checkout of the queued review and ends its job.
        let fail_checkout = |s: &hive_store::Store, view: &PrView| {
            let job = jobs_of(s, "review")
                .iter()
                .find(|j| j.str("status") == "queued")
                .expect("a queued review")
                .str("id");
            {
                let _job = hive_testutil::setenv("HIVE_JOB", &job);
                assert!(requeue_after_checkout(
                    s,
                    "proj",
                    view,
                    "push credentials are never resolved inside a run (ADR-041 D4)",
                    "xenon",
                    TEST_NOW
                ));
                let conn = s.conn().unwrap();
                assert!(requeued_by(&conn, "proj", 7, &job));
            }
            exec1(
                s,
                "UPDATE jobs SET status = 'done', result = 'SUMMARY: could not check out' WHERE id = ?",
                &[&job],
            );
        };

        // Outside the pull request's review job nothing is recorded.
        assert!(!requeue_after_checkout(
            &s, "proj", &view, "boom", "xenon", TEST_NOW
        ));
        tend(&s);
        for round in 1..=MAX_CHECKOUT_FAILURES {
            assert_eq!(
                jobs_of(&s, "review").len() as i64,
                round,
                "one fresh review per round"
            );
            fail_checkout(&s, &view);
            let lines = tend(&s);
            if round < MAX_CHECKOUT_FAILURES {
                assert!(
                    lines.iter().any(|l| l.contains("#7 queued for review")),
                    "round {round}: {lines:?}"
                );
                assert!(events(&s, "review.owner").is_empty(), "round {round}");
            } else {
                assert!(
                    lines.iter().any(|l| l.contains("#7 handed to the owner")),
                    "round {round}: {lines:?}"
                );
            }
        }
        let again = events(&s, AGAIN_ACTION);
        assert_eq!(again.len() as i64, MAX_CHECKOUT_FAILURES);
        assert_eq!(again[0]["checkout"], true);
        assert_eq!(again[0]["head_sha"], "abc123");
        assert!(
            again[0]["note"]
                .as_str()
                .unwrap()
                .contains("could not check out"),
            "{again:?}"
        );
        assert!(events(&s, "review.failed").is_empty());
        let owner = events(&s, "review.owner");
        assert_eq!(owner.len(), 1);
        let reason = owner[0]["reasons"][0].as_str().unwrap();
        assert!(
            reason.contains("3 review jobs could not check out its head abc123")
                && reason.contains("ADR-041 D4"),
            "{owner:?}"
        );
        assert!(owner[0]["note"].as_str().unwrap().contains("ADR-041 D4"));

        // Further passes queue nothing at that head and ask nobody twice.
        for _ in 0..3 {
            let lines = tend(&s);
            assert!(lines.is_empty(), "{lines:?}");
        }
        assert_eq!(queued_at(&s, "abc123") as i64, MAX_CHECKOUT_FAILURES);
        assert_eq!(events(&s, "review.owner").len(), 1);

        // A new head (a fix pushed onto the pull request) is reviewed again,
        // and its failed checkouts count from zero.
        event(
            &s,
            TEST_NOW,
            "daemon",
            "land.pr",
            "proj",
            json!({
                "project": "proj", "kind": "job", "number": 7, "url": "https://github.com/o/r/pull/7",
                "head": "hive/worker/JOB-a", "base": "main", "remote": "origin", "from": "abc123", "to": "def456",
                "jobs": ["JOB-a", "JOB-fix"], "fix": "JOB-fix", "commits": 1, "opened": false, "title": "PR 7 title",
            }),
        );
        view_with(&view_file, |v| v["headRefOid"] = json!("def456"));
        view.head_sha = "def456".into();
        let lines = tend(&s);
        assert!(
            lines.iter().any(|l| l.contains("#7 queued for review")),
            "{lines:?}"
        );
        assert_eq!(queued_at(&s, "def456"), 1);
        fail_checkout(&s, &view);
        let lines = tend(&s);
        assert!(
            lines.iter().any(|l| l.contains("#7 queued for review")),
            "{lines:?}"
        );
        assert_eq!(queued_at(&s, "def456"), 2);
        assert_eq!(events(&s, "review.owner").len(), 1);
    }

    /// B-148: a review job whose check could not run (a disk under
    /// `daemon.min_free_mb`, a verify lock that stayed held) ends with its
    /// own `review.again` (`did_not_run`). The attempt is not counted by
    /// [`attempts_at`], so every later pass queues a fresh review of the
    /// same head - past [`MAX_ATTEMPTS`] - and nothing goes to the owner.
    #[test]
    fn a_review_whose_check_did_not_run_is_queued_again_without_counting() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, _view_file) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        let tend = |s: &hive_store::Store| tend_reviews(s, std::slice::from_ref(&proj), TEST_NOW);
        let view = view_of(7, "hive/worker/JOB-a", &[("src/a.rs", 5, 2)]);
        let reason = crate::verify_lock::did_not_run_reason(crate::verify_lock::DISK_FULL_EXIT);

        // Outside the pull request's review job nothing is recorded.
        assert!(!requeue_after_unrun_check(
            &s, "proj", &view, "abc123", reason, "xenon", TEST_NOW
        ));
        let rounds = MAX_ATTEMPTS + 1;
        for round in 1..=rounds {
            let lines = tend(&s);
            assert!(
                lines.iter().any(|l| l.contains("#7 queued for review")),
                "round {round}: {lines:?}"
            );
            let job = jobs_of(&s, "review")
                .iter()
                .find(|j| j.str("status") == "queued")
                .expect("a queued review")
                .str("id");
            {
                let _job = hive_testutil::setenv("HIVE_JOB", &job);
                assert!(requeue_after_unrun_check(
                    &s, "proj", &view, "abc123", reason, "xenon", TEST_NOW
                ));
                let conn = s.conn().unwrap();
                assert!(requeued_by(&conn, "proj", 7, &job));
                let pr = pr_state(&conn, "proj", 7).unwrap().0;
                assert_eq!(attempts_at(&conn, "proj", &pr), 0, "round {round}");
            }
            exec1(
                &s,
                "UPDATE jobs SET status = 'done', result = 'SUMMARY: reviewed #7: the check did not run, queued again' WHERE id = ?",
                &[&job],
            );
        }
        let lines = tend(&s);
        assert!(
            lines.iter().any(|l| l.contains("#7 queued for review")),
            "{lines:?}"
        );
        assert_eq!(jobs_of(&s, "review").len() as i64, rounds + 1);
        let again = events(&s, AGAIN_ACTION);
        assert_eq!(again.len() as i64, rounds);
        assert!(again.iter().all(|e| e["did_not_run"] == true
            && e["reason"] == reason
            && e["head_sha"] == "abc123"));
        assert!(events(&s, "review.failed").is_empty());
        assert!(events(&s, "review.owner").is_empty());
        assert!(
            events(&s, "review.queued")
                .iter()
                .all(|e| e["sha"] == "abc123")
        );
    }

    /// PR #479: a review that handed its pull request to the owner only
    /// because its check did not run (before `requeue_after_unrun_check`)
    /// is taken back on the next pass: `review.again` (`did_not_run`,
    /// `handover`), the owner's merge question answered, a fresh review of
    /// the same head queued - once. A hand-over with a reason of its own, one
    /// after a check that ran red, or one the owner already pressed Merge on
    /// stays with the owner.
    #[test]
    fn a_hand_over_whose_only_ground_was_an_unrun_check_is_reviewed_again() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, _view_file) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        let tend = |s: &hive_store::Store| tend_reviews(s, std::slice::from_ref(&proj), TEST_NOW);
        let reason = crate::verify_lock::did_not_run_reason(crate::verify_lock::DISK_FULL_EXIT);
        let ev = |action: &str, d: Value| event(&s, TEST_NOW, "xenon", action, "proj", d);
        // One pull request per case: queued, checked, handed over.
        let handed = |n: i64, check: Value, reasons: Value| {
            land_pr(&s, n, "experiment", "", &format!("JOB-{n}"));
            let job = format!("REVIEW-{n}");
            ev(
                "review.queued",
                json!({"project": "proj", "number": n, "sha": "abc123", "job": job}),
            );
            let mut c = check;
            c["number"] = json!(n);
            c["job"] = json!(job);
            ev(crate::review_check::ACTION, c);
            let pr = pr_state(&*s.conn().unwrap(), "proj", n).unwrap().0;
            hand_to_owner(
                &s,
                &proj,
                &pr,
                &serde_json::from_value::<Vec<String>>(reasons).unwrap(),
                "the check could not run",
                "xenon",
                TEST_NOW,
            );
        };
        let unrun = json!({"project": "proj", "head_sha": "abc123", "exit": 71, "green": false, "did_not_run": reason});
        let red = json!({"project": "proj", "head_sha": "abc123", "exit": 1, "green": false, "did_not_run": ""});
        handed(7, unrun.clone(), json!([]));
        handed(8, red, json!([]));
        handed(9, unrun.clone(), json!(["it touches 40 files"]));
        handed(10, unrun, json!([]));
        ev(
            "review.ask",
            json!({"project": "proj", "number": 10, "sha": "abc123"}),
        );

        let lines = tend(&s);
        let again = events(&s, AGAIN_ACTION);
        assert_eq!(again.len(), 1, "{again:?} {lines:?}");
        assert_eq!(again[0]["number"], 7);
        assert_eq!(again[0]["did_not_run"], true);
        assert_eq!(again[0]["handover"], true);
        assert_eq!(again[0]["head_sha"], "abc123");
        assert_eq!(again[0]["job"], "REVIEW-7");
        assert!(
            lines.iter().any(|l| l
                .contains("#7 handed to the owner only because the review's check did not run")
                && l.contains("merge question answered")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("#7 queued for review")),
            "{lines:?}"
        );
        let conn = s.conn().unwrap();
        let (pr, action) = pr_state(&conn, "proj", 7).unwrap();
        assert_eq!(action, "land.pr");
        assert_eq!(
            attempts_at(&conn, "proj", &pr),
            1,
            "only the fresh review counts"
        );
        for n in [8, 9] {
            assert_eq!(
                pr_state(&conn, "proj", n).unwrap().1,
                "review.owner",
                "#{n}"
            );
        }
        // The owner's Merge press is honoured, never taken back.
        assert_eq!(pr_state(&conn, "proj", 10).unwrap().1, "review.merged");
        let open: i64 = crate::util::must_rows(
            &conn,
            "SELECT COUNT(*) AS n FROM posts q WHERE q.kind = 'question' AND q.summary LIKE 'Merge pull request #7:%' AND NOT EXISTS (SELECT 1 FROM posts r WHERE r.on_post = q.id)",
            &[],
        )[0]
        .int("n") as i64;
        assert_eq!(open, 0, "the owner's question for #7 is answered");
        drop(conn);

        // Once: the next pass leaves it to its fresh review.
        let lines = tend(&s);
        assert_eq!(events(&s, AGAIN_ACTION).len(), 1, "{lines:?}");
    }

    /// TASK-189: a red check Hive is fixing (a `land.pr-checks` of the
    /// head naming its fix job) queues no review, a review that ended on it
    /// (its merge refused for the red) is no `review.failed`, and changes
    /// asked for meanwhile go to that fix job, not to a second one.
    #[test]
    fn a_red_check_hive_is_fixing_waits_for_its_fix_not_for_a_review() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        let tend = |s: &hive_store::Store| tend_reviews(s, std::slice::from_ref(&proj), TEST_NOW);
        let red = |v: &mut Value| {
            v["statusCheckRollup"] = json!([{"__typename": "CheckRun", "name": "build", "status": "COMPLETED", "conclusion": "FAILURE"}]);
        };

        // Reviewed while green; the review ends with its merge refused for
        // a check that went red, and the delivery queued its fix.
        tend(&s);
        let review = jobs_of(&s, "review")[0].str("id");
        view_with(&view, red);
        let (fix, _) = crate::jobs::add_job(
            &s,
            "proj".into(),
            "improve".into(),
            "Make the checks of PR #7 green: build".into(),
            "brief".into(),
            1,
            60,
            format!("{FIX_SOURCE_PREFIX}proj:7"),
            "daemon".into(),
            true,
        )
        .unwrap();
        let fix = fix.str("id");
        event(
            &s,
            TEST_NOW,
            "daemon",
            "land.pr-checks",
            "proj",
            json!({"project": "proj", "kind": "job", "number": 7, "head": "hive/worker/JOB-a",
                "head_sha": "abc123", "checks": ["build"], "job": fix}),
        );
        exec1(
            &s,
            "UPDATE jobs SET status = 'done', result = 'SUMMARY: blocked: merge refused, pull request #7 has failing checks' WHERE id = ?",
            &[&review],
        );
        let lines = tend(&s);
        assert!(events(&s, "review.failed").is_empty(), "{lines:?}");
        assert_eq!(
            jobs_of(&s, "review").len(),
            1,
            "no review of a red head: {lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains(
                "#7 has failing checks (build) that wait for a fix or a runner: reviewed once they are green"
            )),
            "{lines:?}"
        );

        // Changes asked for while the fix is queued join its brief.
        let conn = s.conn().unwrap();
        let (pr, _) = pr_state(&conn, "proj", 7).unwrap();
        drop(conn);
        let mut v = view_value(7, "hive/worker/JOB-a", &[("src/a.rs", 5, 2)]);
        red(&mut v);
        let pv = PrView::from_json(&v);
        let job = request_changes(
            &s,
            &proj,
            &pr,
            &pv,
            "Rename the helper.",
            "reviewer",
            TEST_NOW,
        )
        .unwrap();
        assert_eq!(job.str("id"), fix, "the fix job takes the changes");
        let fixes = crate::util::must_rows(
            &*s.conn().unwrap(),
            "SELECT id, brief FROM jobs WHERE source = ?",
            &[&format!("{FIX_SOURCE_PREFIX}proj:7")],
        );
        assert_eq!(fixes.len(), 1, "no second job for one red check");
        assert!(fixes[0].str("brief").contains("Rename the helper."));
        assert_eq!(events(&s, "review.changes")[0]["follow_up"], fix);

        // A new head (the fix pushed) that is green is reviewed again.
        view_with(&view, |v| v["headRefOid"] = json!("def456"));
        exec1(&s, "UPDATE jobs SET status = 'done' WHERE id = ?", &[&fix]);
        land_pr(&s, 7, "job", "", "JOB-a");
        let lines = tend(&s);
        assert!(
            lines.iter().any(|l| l.contains("#7 queued for review")),
            "{lines:?}"
        );
    }

    /// A head red only because no runner took a job is no failed review:
    /// the reviewer that could not merge it is not counted, and no other
    /// is queued until the checks are green. A code failure beside the
    /// shortage with nobody fixing it is still a review's to judge.
    #[test]
    fn a_review_of_a_head_red_for_want_of_a_runner_is_not_a_failed_one() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        let task =
            hive_tasks::new(&s, "proj", "Add the thing", "b", 0, hive_store::HUMAN_AGENT).unwrap();
        land_pr(&s, 7, "task", &task.id, "JOB-a");
        let tend = |s: &hive_store::Store| tend_reviews(s, std::slice::from_ref(&proj), TEST_NOW);
        tend(&s);
        let first = jobs_of(&s, "review")[0].str("id");
        exec1(
            &s,
            "UPDATE jobs SET status = 'done', result = 'SUMMARY: not merged: a check is failing' WHERE id = ?",
            &[&first],
        );
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&view).unwrap()).unwrap();
        v["statusCheckRollup"] =
            json!([{"name": "Analyze (swift)", "status": "COMPLETED", "conclusion": "CANCELLED"}]);
        std::fs::write(&view, v.to_string()).unwrap();
        let head = v["headRefOid"].as_str().unwrap().to_string();
        event(
            &s,
            TEST_NOW,
            ACTOR,
            "land.pr-checks",
            "proj",
            json!({"number": 7, "head_sha": head, "checks": ["Analyze (swift)"], "capacity": [{"name": "Analyze (swift)"}]}),
        );
        for _ in 0..2 {
            tend(&s);
        }
        assert!(events(&s, "review.failed").is_empty());
        assert_eq!(jobs_of(&s, "review").len(), 1);

        let conn = s.conn().unwrap();
        assert!(red_check_owned(&*conn, "proj", 7, &head, || None));
        drop(conn);
        event(
            &s,
            TEST_NOW,
            ACTOR,
            "land.pr-checks",
            "proj",
            json!({"number": 8, "head_sha": head, "checks": ["Analyze (swift)", "test"], "capacity": [{"name": "Analyze (swift)"}]}),
        );
        assert!(!red_check_owned(
            &*s.conn().unwrap(),
            "proj",
            8,
            &head,
            || None
        ));
    }

    /// `land.pr-checks` is written once per head, so a shortage it recorded
    /// goes stale when the code fails a check of the same head later:
    /// another check, or the rerun of the cancelled one under its old name.
    /// Nobody else acts on that failure, so the head is reviewed, and a
    /// review that ended without a verdict on it is a failed one.
    #[test]
    fn a_code_failure_after_a_recorded_shortage_is_reviewed() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, view) = fake_gh();
        let check = |name: &str, conclusion: &str| json!({"__typename": "CheckRun", "name": name, "status": "COMPLETED", "conclusion": conclusion});
        let short = check("Analyze (swift)", "CANCELLED");
        for later in [
            json!([short, check("test", "FAILURE")]),
            json!([check("Analyze (swift)", "FAILURE")]),
        ] {
            for reviewed in [false, true] {
                let case = format!("{later}, reviewed before: {reviewed}");
                let s = new_store();
                let (proj, _repo, _bare) = push_fixture(&s);
                land_pr(&s, 7, "job", "", "JOB-a");
                let tend =
                    |s: &hive_store::Store| tend_reviews(s, std::slice::from_ref(&proj), TEST_NOW);
                if reviewed {
                    view_with(&view, |_| {});
                    tend(&s);
                    exec1(
                        &s,
                        "UPDATE jobs SET status = 'done', result = 'SUMMARY: not merged: a check is failing' WHERE kind = 'review'",
                        &[],
                    );
                }
                let before = usize::from(reviewed);
                event(
                    &s,
                    TEST_NOW,
                    ACTOR,
                    "land.pr-checks",
                    "proj",
                    json!({"number": 7, "head_sha": "abc123", "checks": ["Analyze (swift)"], "capacity": [{"name": "Analyze (swift)"}]}),
                );

                // Short of a runner only: no review, and no failed one.
                view_with(&view, |v| v["statusCheckRollup"] = json!([short]));
                let lines = tend(&s);
                assert_eq!(jobs_of(&s, "review").len(), before, "{case}: {lines:?}");
                assert!(events(&s, "review.failed").is_empty(), "{case}: {lines:?}");

                // The code failed a check of the same head since.
                view_with(&view, |v| v["statusCheckRollup"] = later.clone());
                let mut lines = tend(&s);
                if reviewed {
                    assert_eq!(events(&s, "review.failed").len(), 1, "{case}: {lines:?}");
                    lines = tend(&s);
                }
                assert_eq!(jobs_of(&s, "review").len(), before + 1, "{case}: {lines:?}");
                assert!(
                    lines.iter().any(|l| l.contains("#7 queued for review")),
                    "{case}: {lines:?}"
                );
            }
        }
    }

    /// A review job that ends without a verdict is retried with the reason
    /// it failed and a bigger budget; when the retry ends without one too,
    /// a small pull request with green checks and nothing for the owner
    /// merges on its checks instead of waiting for the owner (TASK-212:
    /// #359, a 20-line green fix, held the 17 pull requests stacked on it).
    #[test]
    fn a_review_without_a_verdict_is_retried_then_merged_on_its_green_checks() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        let task =
            hive_tasks::new(&s, "proj", "Add the thing", "b", 0, hive_store::HUMAN_AGENT).unwrap();
        land_pr(&s, 7, "task", &task.id, "JOB-a");
        let tend = |s: &hive_store::Store| tend_reviews(s, std::slice::from_ref(&proj), TEST_NOW);

        tend(&s);
        let first_job = jobs_of(&s, "review")[0].clone();
        let first = first_job.str("id");
        assert!(!first_job.str("brief").contains("This is a retry"));
        assert_eq!(budget_factor(&*s.conn().unwrap(), &first_job), 1);
        exec1(
            &s,
            "UPDATE jobs SET status = 'done', result = 'SUMMARY: reviewed #7: the merge was refused, so there is no verdict' WHERE id = ?",
            &[&first],
        );
        let lines = tend(&s);
        assert!(
            lines
                .iter()
                .any(|l| l.contains(&format!("#7 review {first} ended done without a verdict"))),
            "{lines:?}"
        );
        let failed = events(&s, "review.failed");
        assert_eq!(failed.len(), 1);
        assert!(
            failed[0]["error"]
                .as_str()
                .unwrap()
                .contains("the merge was refused"),
            "{failed:?}"
        );
        assert_eq!(
            jobs_of(&s, "review").len(),
            1,
            "the next pass re-queues, not this one"
        );

        // The retry: the reason the first failed in its brief, and the
        // bigger budget recorded for the runner.
        let lines = tend(&s);
        assert!(
            lines.iter().any(|l| l.contains("#7 queued for review")),
            "{lines:?}"
        );
        let jobs = jobs_of(&s, "review");
        assert_eq!(jobs.len(), 2);
        let retry = jobs
            .iter()
            .find(|j| j.str("id") != first)
            .expect("a second review job")
            .clone();
        let second = retry.str("id");
        let brief = retry.str("brief");
        assert!(brief.contains("This is a retry"), "{brief}");
        assert!(brief.contains("the merge was refused"), "{brief}");
        assert!(
            brief.contains("never finish the job without a verdict"),
            "{brief}"
        );
        let queued = events(&s, "review.queued");
        assert_eq!(queued.len(), 2);
        assert!(queued[0].get("budget").is_none(), "{queued:?}");
        assert_eq!(queued[1]["budget"], RETRY_BUDGET_FACTOR);
        assert!(
            queued[1]["retry"]
                .as_str()
                .unwrap()
                .contains("the merge was refused"),
            "{queued:?}"
        );
        assert_eq!(
            budget_factor(&*s.conn().unwrap(), &retry),
            RETRY_BUDGET_FACTOR
        );
        // The run gets the factor on its deadline, steps and minutes.
        assert_eq!(
            crate::baseline::job_budget(&s, retry.clone()),
            crate::daemon::run_budget(&s) * RETRY_BUDGET_FACTOR as u32
        );
        assert_eq!(
            crate::baseline::job_budget(&s, first_job.clone()),
            crate::daemon::run_budget(&s)
        );

        // Still running: the failed event is not repeated.
        exec1(
            &s,
            "UPDATE jobs SET status = 'leased' WHERE id = ?",
            &[&second],
        );
        assert!(tend(&s).is_empty());
        assert_eq!(events(&s, "review.failed").len(), 1);

        exec1(
            &s,
            "UPDATE jobs SET status = 'failed' WHERE id = ?",
            &[&second],
        );
        let lines = tend(&s);
        assert!(
            lines
                .iter()
                .any(|l| l.contains("ended failed without a verdict")),
            "{lines:?}"
        );
        assert_eq!(events(&s, "review.failed").len(), 2);
        assert!(
            !calls(&log).iter().any(|c| c.starts_with("pr merge")),
            "{:?}",
            calls(&log)
        );

        // Two reviews without a verdict: the small green pull request
        // merges on its checks, not through the owner.
        let lines = tend(&s);
        assert!(
            lines
                .iter()
                .any(|l| l
                    .contains("#7 merged on its green checks after two reviews without a verdict")),
            "{lines:?}"
        );
        assert!(
            calls(&log).iter().any(|c| c.starts_with("pr merge 7")),
            "{:?}",
            calls(&log)
        );
        let merged = events(&s, "review.merged");
        assert_eq!(merged.len(), 1, "{merged:?}");
        assert_eq!(merged[0]["number"], 7);
        assert_eq!(merged[0]["by"], ACTOR);
        assert!(events(&s, "review.owner").is_empty());
        assert_eq!(jobs_of(&s, "review").len(), 2, "no third attempt");
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM posts WHERE kind = 'question' AND json_extract(extra, '$.for_owner') = 1",
                &[]
            ),
            0
        );
        // Settled: nothing more.
        assert!(tend(&s).is_empty());
        assert_eq!(events(&s, "review.merged").len(), 1);
    }

    /// Two reviews without a verdict of a small green pull request whose
    /// brief names a proof: green checks do not check a proof off, so it
    /// goes to the owner, unless `review.proof` is `show`.
    #[test]
    fn a_pull_request_with_a_proof_does_not_merge_on_its_checks_alone() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        let task = hive_tasks::new(
            &s,
            "proj",
            "Fair lane",
            "Make it fair.\n\nProof:\n- a unit test\n- the check\n",
            0,
            hive_store::HUMAN_AGENT,
        )
        .unwrap();
        land_pr(&s, 7, "task", &task.id, "JOB-a");
        let pr = pr_state(&*s.conn().unwrap(), "proj", 7).unwrap().0;

        let line = merge_on_checks(&s, &proj, &pr, TEST_NOW).unwrap();
        assert!(line.contains("#7 handed to the owner"), "{line}");
        assert!(
            line.contains("the brief of task")
                && line.contains("names a proof of 2 checks that no review checked off"),
            "{line}"
        );
        assert!(
            !calls(&log).iter().any(|c| c.starts_with("pr merge")),
            "{:?}",
            calls(&log)
        );
        assert!(events(&s, "review.merged").is_empty());
        let owner = events(&s, "review.owner");
        assert_eq!(owner.len(), 1, "{owner:?}");
        assert_eq!(owner[0]["reasons"][0], FAILED_TWICE);

        // `show`: the proof holds no merge, so the green checks merge it.
        set_setting(&s, "review.proof", "show");
        land_pr(&s, 8, "task", &task.id, "JOB-b");
        let pr = pr_state(&*s.conn().unwrap(), "proj", 8).unwrap().0;
        let line = merge_on_checks(&s, &proj, &pr, TEST_NOW).unwrap();
        assert!(line.contains("#8 merged on its green checks"), "{line}");
    }

    #[test]
    fn provider_errors_wait_and_queue_the_review_again() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        let at = |min: f64| crate::util::plus_minutes(TEST_NOW, min);
        let tend = |now: &str| tend_reviews(&s, std::slice::from_ref(&proj), now);
        let reviews = || jobs_of(&s, "review").len();

        tend(TEST_NOW);
        assert_eq!(reviews(), 1);
        // The first stop waits 5 minutes, the second 15.
        let mut ended = 0.0;
        for (n, pause) in [(1, 5.0), (2, 15.0)] {
            end_review(&s, PROVIDER_STOP, &at(ended));
            let lines = tend(&at(ended));
            assert!(
                lines
                    .iter()
                    .any(|l| l.contains("ended on a provider error, which is no verdict")),
                "{lines:?}"
            );
            let again = events(&s, AGAIN_ACTION);
            assert_eq!(again.len(), n, "{again:?}");
            assert_eq!(again[n - 1]["provider"], true);
            assert_eq!(again[n - 1]["head_sha"], "abc123");
            assert_eq!(again[n - 1]["due"], at(ended + pause));
            assert!(
                again[n - 1]["error"]
                    .as_str()
                    .unwrap()
                    .contains("error sending request"),
                "{again:?}"
            );
            // The console shows an open pull request and what it waits for.
            let shown = hive_tasks::pr_states_for(&s, "proj").unwrap();
            assert_eq!(shown[0].state, "pr_open");
            assert_eq!(shown[0].sha, "abc123");
            assert!(shown[0].note.contains("provider error"), "{shown:?}");

            let lines = tend(&at(ended + pause - 1.0));
            assert_eq!(reviews(), n, "queued before the pause: {lines:?}");
            assert!(
                lines.iter().any(|l| l.contains(&format!(
                    "#7 waits for the model provider: its last review ended on a provider error, the next is queued after {}",
                    at(ended + pause)
                ))),
                "{lines:?}"
            );
            // The recovery pass leaves the job to the review pass, also
            // once its own pause is over.
            let lines = crate::recover::recover_failed_jobs(
                &s,
                proj.clone(),
                at(ended + pause),
                "daemon".into(),
            );
            assert!(lines.is_empty(), "{lines:?}");
            assert_eq!(
                count(
                    &s,
                    "SELECT COUNT(*) AS n FROM jobs WHERE kind = 'review' AND status = 'queued'",
                    &[]
                ),
                0
            );

            let lines = tend(&at(ended + pause));
            assert_eq!(reviews(), n + 1, "not queued after the pause: {lines:?}");
            ended += pause;
        }
        assert!(events(&s, "review.failed").is_empty());
        assert!(events(&s, "review.owner").is_empty());
        assert!(events(&s, "review.merged").is_empty());
    }

    #[test]
    fn provider_errors_past_the_bound_count_again() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        // Too large to merge on its checks alone.
        view_with(&view, |v| {
            v["files"] = json!([{"path": "src/a.rs", "additions": 900, "deletions": 10}]);
        });
        let tend = |now: &str| tend_reviews(&s, std::slice::from_ref(&proj), now);
        let mut now = TEST_NOW.to_string();
        tend(&now);
        for _ in 0..MAX_PROVIDER_WAITS {
            end_review(&s, PROVIDER_STOP, &now);
            tend(&now);
            now = events(&s, AGAIN_ACTION).last().unwrap()["due"]
                .as_str()
                .unwrap()
                .to_string();
            tend(&now);
        }
        assert_eq!(
            now,
            crate::util::plus_minutes(TEST_NOW, 5.0 + 15.0 + 45.0 + 135.0 + 360.0)
        );
        assert!(events(&s, "review.failed").is_empty());
        for n in 1..=MAX_ATTEMPTS as usize {
            assert!(events(&s, "review.owner").is_empty());
            end_review(&s, PROVIDER_STOP, &now);
            tend(&now);
            assert_eq!(events(&s, "review.failed").len(), n);
            tend(&now);
        }
        assert_eq!(events(&s, AGAIN_ACTION).len() as i64, MAX_PROVIDER_WAITS);
        let owner = events(&s, "review.owner");
        assert_eq!(owner.len(), 1);
        assert_eq!(owner[0]["reasons"][0], FAILED_TWICE);
        assert_eq!(
            jobs_of(&s, "review").len() as i64,
            MAX_PROVIDER_WAITS + MAX_ATTEMPTS
        );
    }

    /// A push while the review ran, or while the provider wait lasts, is
    /// reviewed at once, and its own waits start again.
    #[test]
    fn a_new_head_does_not_wait_for_the_provider() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        for during_the_review in [true, false] {
            let (_bin, _path, _log, view) = fake_gh();
            let s = new_store();
            let (proj, _repo, _bare) = push_fixture(&s);
            land_pr(&s, 7, "job", "", "JOB-a");
            let tend = || tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
            let push = || {
                new_head(&s, "def456", false);
                view_with(&view, |v| v["headRefOid"] = json!("def456"));
            };
            tend();
            if during_the_review {
                push();
            }
            end_review(&s, PROVIDER_STOP, TEST_NOW);
            tend();
            if !during_the_review {
                assert_eq!(jobs_of(&s, "review").len(), 1);
                push();
                tend();
            }
            let queued = events(&s, "review.queued");
            assert_eq!(queued.len(), 2, "{during_the_review}: {queued:?}");
            assert_eq!(queued[1]["sha"], "def456");
            end_review(&s, PROVIDER_STOP, TEST_NOW);
            tend();
            let again = events(&s, AGAIN_ACTION);
            let last = again.last().unwrap();
            assert_eq!(last["head_sha"], "def456", "{again:?}");
            assert_eq!(last["wait"], 1, "{again:?}");
        }
    }

    /// A provider error between two real failures neither counts nor hides
    /// the first one: the review after it is still a retry, and the second
    /// real failure still goes to the owner.
    #[test]
    fn two_other_failures_go_to_the_owner_across_a_provider_wait() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        view_with(&view, |v| {
            v["files"] = json!([{"path": "src/a.rs", "additions": 900, "deletions": 10}]);
        });
        let tend = |now: &str| tend_reviews(&s, std::slice::from_ref(&proj), now);
        let later = crate::util::plus_minutes(TEST_NOW, 5.0);
        let other = "worker exited 3: harness stopped: step_limit after 150 model calls";
        tend(TEST_NOW);
        end_review(&s, other, TEST_NOW);
        tend(TEST_NOW);
        tend(TEST_NOW);
        end_review(&s, PROVIDER_STOP, TEST_NOW);
        tend(TEST_NOW);
        assert!(events(&s, "review.owner").is_empty());
        tend(&later);
        let queued = events(&s, "review.queued");
        assert_eq!(queued.len(), 3, "{queued:?}");
        assert_eq!(queued[2]["budget"], RETRY_BUDGET_FACTOR, "{queued:?}");
        end_review(&s, other, &later);
        tend(&later);
        tend(&later);
        assert_eq!(events(&s, "review.failed").len(), 2);
        let owner = events(&s, "review.owner");
        assert_eq!(owner.len(), 1, "{owner:?}");
        assert_eq!(owner[0]["reasons"][0], FAILED_TWICE);
    }

    /// Two reviews of the same head without a verdict, and the pull request
    /// cannot merge on its checks: too large to merge unread, a red check,
    /// or a reason of the owner's. Each goes to the owner with
    /// [`FAILED_TWICE`] and why, and nothing is merged.
    #[test]
    fn two_reviews_without_a_verdict_go_to_the_owner_when_the_pull_request_is_not_small_and_green()
    {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        for (case, edit, expect) in [
            (
                "large",
                (|v: &mut Value| {
                    v["files"] = json!([{"path": "src/a.rs", "additions": 900, "deletions": 10}]);
                    v["additions"] = json!(900);
                    v["deletions"] = json!(10);
                }) as fn(&mut Value),
                "not small enough to merge on its checks alone",
            ),
            (
                "red",
                |v: &mut Value| {
                    v["statusCheckRollup"] = json!([{"__typename": "CheckRun", "name": "check", "status": "COMPLETED", "conclusion": "FAILURE"}]);
                },
                "its checks are not green: check failed",
            ),
            (
                "guarded",
                |v: &mut Value| {
                    v["files"] = json!([{"path": ".github/workflows/ci.yml", "additions": 3, "deletions": 1}]);
                },
                "touches .github/workflows/ci.yml",
            ),
            (
                "conflict",
                |v: &mut Value| {
                    v["mergeStateStatus"] = json!("DIRTY");
                },
                "the merge on its checks did not go through",
            ),
        ] {
            let (_bin, _path, log, view) = fake_gh();
            let s = new_store();
            let (proj, _repo, _bare) = push_fixture(&s);
            let task =
                hive_tasks::new(&s, "proj", "Add the thing", "b", 0, hive_store::HUMAN_AGENT)
                    .unwrap();
            land_pr(&s, 7, "task", &task.id, "JOB-a");
            let tend =
                |s: &hive_store::Store| tend_reviews(s, std::slice::from_ref(&proj), TEST_NOW);
            for _ in 0..MAX_ATTEMPTS {
                tend(&s);
                exec1(
                    &s,
                    "UPDATE jobs SET status = 'done', result = 'SUMMARY: no verdict' WHERE kind = 'review' AND status = 'queued'",
                    &[],
                );
                tend(&s);
            }
            assert_eq!(events(&s, "review.failed").len(), 2, "{case}");
            // The forge shows the pull request as the case has it now.
            view_with(&view, edit);
            let lines = tend(&s);
            assert!(
                lines.iter().any(|l| l
                    .contains(&format!("#7 handed to the owner: {FAILED_TWICE}"))
                    && l.contains(expect)),
                "{case}: {lines:?}"
            );
            let owner = events(&s, "review.owner");
            assert_eq!(owner.len(), 1, "{case}");
            assert_eq!(owner[0]["reasons"][0], FAILED_TWICE, "{case}");
            assert!(
                owner[0]["reasons"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r.as_str().unwrap_or_default().contains(expect)),
                "{case}: {owner:?}"
            );
            assert!(events(&s, "review.merged").is_empty(), "{case}");
            assert!(
                !calls(&log).iter().any(|c| c.starts_with("pr merge")),
                "{case}: {:?}",
                calls(&log)
            );
            assert_eq!(jobs_of(&s, "review").len(), 2, "{case}: no third attempt");
            assert_eq!(
                count(
                    &s,
                    "SELECT COUNT(*) AS n FROM posts WHERE kind = 'question' AND json_extract(extra, '$.for_owner') = 1 AND summary LIKE 'Merge pull request #7%'",
                    &[]
                ),
                1,
                "{case}"
            );
            let msgs = hive_tasks::messages(&s, "proj", &task.id, "", "").unwrap();
            assert!(
                msgs.iter().any(|m| m.body.contains("waits for your merge")),
                "{case}: {msgs:?}"
            );
            // Settled: nothing more.
            assert!(tend(&s).is_empty(), "{case}");
            assert_eq!(events(&s, "review.owner").len(), 1, "{case}");
        }
    }

    /// Queues the review of #7 and ends its job, as a reviewer that gave
    /// its verdict and finished does; returns the job's id.
    fn reviewed(s: &hive_store::Store, proj: &Row) -> String {
        tend_reviews(s, std::slice::from_ref(proj), TEST_NOW);
        let job = jobs_of(s, "review")[0].str("id");
        exec1(
            s,
            "UPDATE jobs SET status = 'done', result = 'SUMMARY: reviewed #7: merge' WHERE id = ?",
            &[&job],
        );
        job
    }

    fn merges(log: &str) -> usize {
        calls(log)
            .iter()
            .filter(|c| c.starts_with("pr merge"))
            .count()
    }

    #[test]
    fn an_approved_merge_the_forge_refuses_with_5xx_is_retried_on_the_back_off() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        let task =
            hive_tasks::new(&s, "proj", "Add the thing", "b", 0, hive_store::HUMAN_AGENT).unwrap();
        land_pr(&s, 7, "task", &task.id, "JOB-a");
        reviewed(&s, &proj);
        std::fs::write(bin.path().join("fail"), "merge\n").unwrap();
        std::fs::write(
            bin.path().join("failmsg"),
            "HTTP 502: Bad Gateway (https://api.github.com/graphql)",
        )
        .unwrap();
        let tend = |at: &str| tend_reviews(&s, std::slice::from_ref(&proj), at);

        // The reviewer's verdict: GitHub answers 502, the verdict stands.
        let v = merge_or_wait(&s, &proj, 7, None, "reviewer-1", "reviewer-1", TEST_NOW).unwrap();
        let Verdict::Waits(words) = v else {
            panic!("{v:?}")
        };
        assert!(
            words.contains("GitHub refused the merge (HTTP 502"),
            "{words}"
        );
        assert!(
            words.contains("retried at 2026-09-06T10:05:00Z (attempt 2)"),
            "{words}"
        );
        assert!(
            events(&s, "review.failed").is_empty(),
            "a passing refusal is no failure"
        );
        let wait = events(&s, WAIT_ACTION);
        assert_eq!(wait.len(), 1);
        assert_eq!(wait[0]["waiting"], "forge");
        assert_eq!(wait[0]["due"], "2026-09-06T10:05:00Z");
        assert_eq!(merges(&log), 1);

        // Inside the back-off: no merge, no review, no owner; the daemon log
        // says once what is waited for.
        let lines = tend(TEST_NOW);
        assert_eq!(
            lines,
            [format!("review proj: #7 {words}")],
            "one line for the wait"
        );
        assert!(
            tend(&crate::util::plus_minutes(TEST_NOW, 2)).is_empty(),
            "said once"
        );
        assert_eq!(merges(&log), 1);

        // Due: the second 502 waits for the next step, 15 minutes on.
        let at = crate::util::plus_minutes(TEST_NOW, 5);
        let lines = tend(&at);
        assert_eq!(merges(&log), 2);
        assert!(
            lines
                .iter()
                .any(|l| l.contains("retried at 2026-09-06T10:20:00Z (attempt 3)")),
            "{lines:?}"
        );
        assert!(tend(&crate::util::plus_minutes(TEST_NOW, 19)).is_empty());
        assert_eq!(merges(&log), 2);

        // GitHub answers again: merged, with the one review run it had.
        std::fs::write(bin.path().join("fail"), "").unwrap();
        let lines = tend(&crate::util::plus_minutes(TEST_NOW, 20));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("#7 merged after waiting (2 refused merges)")),
            "{lines:?}"
        );
        assert_eq!(merges(&log), 3);
        let merged = events(&s, "review.merged");
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0]["by"], "reviewer-1");
        assert_eq!(jobs_of(&s, "review").len(), 1, "no second review run");
        assert!(
            events(&s, "review.owner").is_empty(),
            "the owner was not asked"
        );
        assert!(events(&s, "review.failed").is_empty());
        let msgs = hive_tasks::messages(&s, "proj", &task.id, "", "").unwrap();
        assert!(
            !msgs.iter().any(|m| m.body.contains("waits for your merge")),
            "{msgs:?}"
        );
        let pr = hive_tasks::pr_states_for(&s, "proj")
            .unwrap()
            .into_iter()
            .find(|p| p.number == 7)
            .unwrap();
        assert_eq!(pr.state, "merged");
        assert!(tend(&crate::util::plus_minutes(TEST_NOW, 400)).is_empty());
        assert_eq!(merges(&log), 3);
    }

    #[test]
    fn an_approved_merge_waits_for_a_pending_check_and_merges_when_it_passes() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        reviewed(&s, &proj);
        view_with(&view, |v| {
            v["statusCheckRollup"] = json!([
                {"__typename": "CheckRun", "name": "check", "status": "COMPLETED", "conclusion": "SUCCESS"},
                {"__typename": "CheckRun", "name": "ci/build", "status": "IN_PROGRESS", "conclusion": null}
            ]);
        });
        let tend = |at: &str| tend_reviews(&s, std::slice::from_ref(&proj), at);

        let v = merge_or_wait(&s, &proj, 7, None, "reviewer-1", "reviewer-1", TEST_NOW).unwrap();
        assert_eq!(
            v,
            Verdict::Waits(
                "approved; the merge waits for the checks still running (ci/build)".into()
            )
        );
        assert_eq!(merges(&log), 0, "a running check is not merged");
        let wait = events(&s, WAIT_ACTION);
        assert_eq!(wait[0]["waiting"], "checks");
        assert_eq!(wait[0]["due"], "", "checks are read on every pass");
        let pr = hive_tasks::pr_states_for(&s, "proj")
            .unwrap()
            .into_iter()
            .find(|p| p.number == 7)
            .unwrap();
        assert_eq!(pr.state, "merge_waiting");
        assert_eq!(
            pr.note,
            "approved; the merge waits for the checks still running (ci/build)"
        );
        assert!(pr.can_merge, "the owner may merge it now");

        // Still running: one log line, then quiet; nothing new recorded.
        let lines = tend(TEST_NOW);
        assert_eq!(
            lines,
            ["review proj: #7 approved; the merge waits for the checks still running (ci/build)"]
        );
        assert!(tend(&crate::util::plus_minutes(TEST_NOW, 1)).is_empty());
        assert_eq!(events(&s, WAIT_ACTION).len(), 1);
        assert_eq!(merges(&log), 0);

        // The check passed: merged on the next pass, without a review.
        view_with(&view, |_| {});
        let lines = tend(&crate::util::plus_minutes(TEST_NOW, 2));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("#7 merged after waiting (for its checks)")),
            "{lines:?}"
        );
        assert_eq!(merges(&log), 1);
        assert_eq!(events(&s, "review.merged").len(), 1);
        assert_eq!(jobs_of(&s, "review").len(), 1);
        assert!(events(&s, "review.owner").is_empty());
    }

    #[test]
    fn an_approved_merge_that_meets_a_conflict_goes_to_the_owner() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        reviewed(&s, &proj);
        let tend = |at: &str| tend_reviews(&s, std::slice::from_ref(&proj), at);

        // A conflict at the verdict is refused as it always was: no wait.
        view_with(&view, |v| v["mergeStateStatus"] = json!("DIRTY"));
        let e =
            merge_or_wait(&s, &proj, 7, None, "reviewer-1", "reviewer-1", TEST_NOW).unwrap_err();
        assert!(e.contains("conflicts with its base"), "{e}");
        assert!(events(&s, WAIT_ACTION).is_empty());
        // A merge gh refuses for a reason that does not pass fails as before.
        view_with(&view, |_| {});
        std::fs::write(bin.path().join("fail"), "merge\n").unwrap();
        std::fs::write(
            bin.path().join("failmsg"),
            "GraphQL: Pull Request is not mergeable (mergePullRequest)",
        )
        .unwrap();
        let e =
            merge_or_wait(&s, &proj, 7, None, "reviewer-1", "reviewer-1", TEST_NOW).unwrap_err();
        assert!(e.contains("not mergeable"), "{e}");
        assert_eq!(events(&s, "review.failed").len(), 1);
        assert!(events(&s, WAIT_ACTION).is_empty());

        // A 503 waits; by the time it is due the base moved into a conflict:
        // the pull request goes to the owner with the reason.
        std::fs::write(bin.path().join("failmsg"), "HTTP 503: Service Unavailable").unwrap();
        let v = merge_or_wait(&s, &proj, 7, None, "reviewer-1", "reviewer-1", TEST_NOW).unwrap();
        assert!(matches!(v, Verdict::Waits(_)), "{v:?}");
        std::fs::write(bin.path().join("fail"), "").unwrap();
        view_with(&view, |v| v["mergeStateStatus"] = json!("DIRTY"));
        let lines = tend(&crate::util::plus_minutes(TEST_NOW, 5));
        assert!(
            lines.iter().any(|l| l.contains(
                "#7 handed to the owner: the approved merge cannot go through: pull request #7 conflicts with its base"
            )),
            "{lines:?}"
        );
        let owner = events(&s, "review.owner");
        assert_eq!(owner.len(), 1);
        assert!(
            owner[0]["reasons"][0]
                .as_str()
                .unwrap()
                .contains("conflicts with its base"),
            "{owner:?}"
        );
        assert!(
            owner[0]["note"]
                .as_str()
                .unwrap()
                .contains("reviewer-1 approved pull request #7"),
            "{owner:?}"
        );
        assert_eq!(merges(&log), 2, "the conflict was not sent to gh");
        // Settled with the owner: no retry, no new review.
        assert!(tend(&crate::util::plus_minutes(TEST_NOW, 500)).is_empty());
        assert_eq!(jobs_of(&s, "review").len(), 1);
    }

    /// A reviewer's verdict on #7 that waits for a running check.
    fn waiting_for_checks(s: &hive_store::Store, proj: &Row, view: &std::path::Path) {
        view_with(view, |v| {
            v["statusCheckRollup"] = json!([
                {"__typename": "CheckRun", "name": "ci/build", "status": "IN_PROGRESS", "conclusion": ""},
            ]);
        });
        let v = merge_or_wait(s, proj, 7, None, "reviewer-1", "reviewer-1", TEST_NOW).unwrap();
        assert!(matches!(v, Verdict::Waits(_)), "{v:?}");
    }

    /// A reviewer's verdict on #7 that waits because GitHub answered 502.
    fn waiting_for_forge(s: &hive_store::Store, proj: &Row, bin: &std::path::Path) {
        std::fs::write(bin.join("fail"), "merge\n").unwrap();
        std::fs::write(bin.join("failmsg"), "HTTP 502: Bad Gateway").unwrap();
        let v = merge_or_wait(s, proj, 7, None, "reviewer-1", "reviewer-1", TEST_NOW).unwrap();
        assert!(matches!(v, Verdict::Waits(_)), "{v:?}");
        std::fs::write(bin.join("fail"), "").unwrap();
    }

    fn lead_posts(s: &hive_store::Store) -> Vec<Row> {
        crate::util::query_rows(
            &s.conn().unwrap(),
            "SELECT * FROM posts WHERE project = 'proj' AND area = 'runner' AND thread = 'review' AND kind = 'finding'",
            &[],
        )
        .unwrap()
    }

    #[test]
    fn a_pending_check_that_then_fails_is_not_merged_and_goes_to_the_owner() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        reviewed(&s, &proj);
        waiting_for_checks(&s, &proj, &view);
        view_with(&view, |v| {
            v["statusCheckRollup"] = json!([
                {"__typename": "CheckRun", "name": "ci/build", "status": "COMPLETED", "conclusion": "FAILURE"},
            ]);
        });
        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(
            lines
                .iter()
                .any(|l| l.contains("#7 handed to the owner: the approved merge cannot go through")),
            "{lines:?}"
        );
        assert_eq!(merges(&log), 0, "a failed check is never merged");
        assert_eq!(events(&s, "review.owner").len(), 1);
        assert!(
            tend_reviews(
                &s,
                std::slice::from_ref(&proj),
                &crate::util::plus_minutes(TEST_NOW, 600)
            )
            .is_empty()
        );
        assert_eq!(merges(&log), 0);
    }

    #[test]
    fn a_head_that_moved_while_the_merge_waited_is_reviewed_again() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        reviewed(&s, &proj);
        waiting_for_checks(&s, &proj, &view);
        // Someone pushed to the branch on GitHub; its checks are green.
        view_with(&view, |v| v["headRefOid"] = json!("def456"));
        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(
            lines.iter().any(|l| l.contains("#7 not merged")),
            "{lines:?}"
        );
        assert_eq!(merges(&log), 0, "a head nobody reviewed is never merged");
        let again = events(&s, AGAIN_ACTION);
        assert_eq!(again.len(), 1);
        assert_eq!(again[0]["head_sha"], "def456");
        assert!(events(&s, "review.owner").is_empty());
        let pr = hive_tasks::pr_states_for(&s, "proj")
            .unwrap()
            .into_iter()
            .find(|p| p.number == 7)
            .unwrap();
        // Open for review again, and the same pass queues the review of
        // the new head (the old head's review job is done).
        assert_eq!(pr.state, "in_review");
        assert!(
            lines.iter().any(|l| l.contains("#7 queued for review")),
            "{lines:?}"
        );
        let reviews = jobs_of(&s, "review");
        assert_eq!(reviews.len(), 2, "a new review of the new head");
        assert!(events(&s, WAIT_ACTION).len() == 1, "the wait ended");
        assert!(
            tend_reviews(
                &s,
                std::slice::from_ref(&proj),
                &crate::util::plus_minutes(TEST_NOW, 5)
            )
            .iter()
            .all(|l| !l.contains("merged"))
        );
        assert_eq!(merges(&log), 0);
    }

    #[test]
    fn a_new_land_pr_while_the_merge_waits_ends_the_wait() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        reviewed(&s, &proj);
        waiting_for_forge(&s, &proj, bin.path());
        assert_eq!(merges(&log), 1);
        // Delivery pushed more work onto the pull request.
        land_pr(&s, 7, "task", "TASK-001", "JOB-b");
        let lines = tend_reviews(
            &s,
            std::slice::from_ref(&proj),
            &crate::util::plus_minutes(TEST_NOW, 10),
        );
        assert_eq!(merges(&log), 1, "the old verdict merges nothing: {lines:?}");
        assert!(events(&s, "review.owner").is_empty());
        assert!(lead_posts(&s).is_empty());
        assert!(
            lines.iter().any(|l| l.contains("#7 queued for review")),
            "{lines:?}"
        );
        assert_eq!(jobs_of(&s, "review").len(), 2);
    }

    #[test]
    fn a_failed_read_at_a_retry_waits_only_when_it_passes() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        reviewed(&s, &proj);
        waiting_for_forge(&s, &proj, bin.path());
        let tend = |at: &str| tend_reviews(&s, std::slice::from_ref(&proj), at);

        // Due at +5: the read answers 503, the wait goes on to its next step.
        std::fs::write(bin.path().join("fail"), "view\n").unwrap();
        std::fs::write(bin.path().join("failmsg"), "HTTP 503: Service Unavailable").unwrap();
        let lines = tend(&crate::util::plus_minutes(TEST_NOW, 5));
        assert!(lines.iter().any(|l| l.contains("(attempt 3)")), "{lines:?}");
        assert_eq!(events(&s, WAIT_ACTION).len(), 2);
        assert!(events(&s, "review.owner").is_empty());

        // Due again: a 404 does not pass - the owner has it, with the error.
        std::fs::write(
            bin.path().join("failmsg"),
            "GraphQL: Could not resolve to a PullRequest with the number of 7. (HTTP 404)",
        )
        .unwrap();
        let lines = tend(&crate::util::plus_minutes(TEST_NOW, 20));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("#7 handed to the owner: the approved merge cannot be read")),
            "{lines:?}"
        );
        let owner = events(&s, "review.owner");
        assert_eq!(owner.len(), 1);
        assert!(
            owner[0]["reasons"][0]
                .as_str()
                .unwrap()
                .contains("Could not resolve"),
            "{owner:?}"
        );
        assert_eq!(merges(&log), 1, "only the first, refused, merge");
        assert!(tend(&crate::util::plus_minutes(TEST_NOW, 600)).is_empty());
    }

    #[test]
    fn a_pull_request_merged_or_closed_on_the_forge_ends_the_wait() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        for (state, ended) in [("MERGED", "land.merged"), ("CLOSED", "land.pr-closed")] {
            let (bin, _path, log, view) = fake_gh();
            let s = new_store();
            let (proj, _repo, _bare) = push_fixture(&s);
            land_pr(&s, 7, "task", "TASK-001", "JOB-a");
            reviewed(&s, &proj);
            waiting_for_forge(&s, &proj, bin.path());
            view_with(&view, |v| v["state"] = json!(state));
            let lines = tend_reviews(
                &s,
                std::slice::from_ref(&proj),
                &crate::util::plus_minutes(TEST_NOW, 5),
            );
            assert!(
                !lines
                    .iter()
                    .any(|l| l.contains("merged after") || l.contains("handed to the owner")),
                "{state}: {lines:?}"
            );
            assert_eq!(merges(&log), 1, "{state}: no second merge");
            assert!(events(&s, "review.owner").is_empty(), "{state}");
            // The landing poll records it; the wait is over for good.
            event(
                &s,
                TEST_NOW,
                "daemon",
                ended,
                "proj",
                json!({"project": "proj", "kind": "task", "task": "TASK-001", "number": 7}),
            );
            assert!(
                tend_reviews(
                    &s,
                    std::slice::from_ref(&proj),
                    &crate::util::plus_minutes(TEST_NOW, 600)
                )
                .is_empty(),
                "{state}"
            );
            assert_eq!(merges(&log), 1, "{state}");
            assert!(lead_posts(&s).is_empty(), "{state}");
        }
    }

    #[test]
    fn a_pull_request_stacked_on_a_waiting_one_waits_and_follows_its_bound() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        set_setting(&s, WAIT_TRIES, "2");
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        reviewed(&s, &proj);
        waiting_for_forge(&s, &proj, bin.path());
        event(
            &s,
            TEST_NOW,
            "daemon",
            "land.pr",
            "proj",
            json!({"project": "proj", "kind": "job", "job": "JOB-b", "number": 8,
                "url": "https://github.com/o/r/pull/8", "head": "hive/worker/JOB-b",
                "base": "hive/task/TASK-001", "stack_on": 7, "to": "abc123", "opened": true,
                "title": "PR 8 title"}),
        );
        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(
            lines
                .iter()
                .any(|l| l == "review proj: #8 stacked on #7: reviewed after #7 merges"),
            "{lines:?}"
        );
        assert_eq!(jobs_of(&s, "review").len(), 1, "#8 is not reviewed yet");
        // #7's second refusal is its bound: #7 is the owner's, the lead is
        // told, and #8 still waits below it - never merged around it.
        std::fs::write(bin.path().join("fail"), "merge\n").unwrap();
        let lines = tend_reviews(
            &s,
            std::slice::from_ref(&proj),
            &crate::util::plus_minutes(TEST_NOW, 5),
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("#7 handed to the owner, the lead told")),
            "{lines:?}"
        );
        assert_eq!(lead_posts(&s).len(), 1);
        assert!(
            lead_posts(&s)[0]
                .str("body")
                .contains("a pull request stacked on it waits until it merges"),
        );
        assert!(
            !calls(&log).iter().any(|c| c == "pr merge 8"),
            "{:?}",
            calls(&log)
        );
        assert_eq!(jobs_of(&s, "review").len(), 1);
    }

    #[test]
    fn a_bound_of_one_ends_the_wait_at_the_next_pass_and_tells_the_lead_once() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        set_setting(&s, WAIT_TRIES, "1");
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        reviewed(&s, &proj);
        waiting_for_forge(&s, &proj, bin.path());
        // Not even due yet: one failure is the whole bound.
        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(
            lines.iter().any(|l| l.contains(
                "#7 handed to the owner, the lead told: the forge failed the approved merge 1 time(s) (review.merge_wait_tries = 1); the forge's last answer: HTTP 502: Bad Gateway"
            )),
            "{lines:?}"
        );
        assert_eq!(merges(&log), 1, "no second try");
        let owner = events(&s, "review.owner");
        assert_eq!(owner.len(), 1);
        let posts = lead_posts(&s);
        assert_eq!(posts.len(), 1);
        assert!(posts[0].str("body").starts_with("@proj-lead:"), "{posts:?}");
        assert!(
            posts[0].str("body").contains("HTTP 502: Bad Gateway"),
            "{posts:?}"
        );
        let pr = hive_tasks::pr_states_for(&s, "proj")
            .unwrap()
            .into_iter()
            .find(|p| p.number == 7)
            .unwrap();
        assert_eq!(pr.state, "needs_owner");
        assert!(pr.can_merge);
        // Told once.
        assert!(
            tend_reviews(
                &s,
                std::slice::from_ref(&proj),
                &crate::util::plus_minutes(TEST_NOW, 600)
            )
            .is_empty()
        );
        assert_eq!(lead_posts(&s).len(), 1);
        assert_eq!(merges(&log), 1);
    }

    /// A forge wait found past its hour bound with tries left (the machine
    /// slept, the daemon was down) tries the merge once more before it
    /// goes to the owner: merged when the forge takes it, handed over with
    /// the hour bound and the forge's answer when it fails again.
    #[test]
    fn a_forge_wait_past_its_hours_tries_the_merge_once_more() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let late = crate::util::plus_minutes(TEST_NOW, 7 * 60);
        for forge_fails in [false, true] {
            let (bin, _path, log, _view) = fake_gh();
            let s = new_store();
            let (proj, _repo, _bare) = push_fixture(&s);
            land_pr(&s, 7, "task", "TASK-001", "JOB-a");
            reviewed(&s, &proj);
            waiting_for_forge(&s, &proj, bin.path());
            if forge_fails {
                std::fs::write(bin.path().join("fail"), "merge\n").unwrap();
            }
            let lines = tend_reviews(&s, std::slice::from_ref(&proj), &late);
            assert_eq!(merges(&log), 2, "one last try ({forge_fails}): {lines:?}");
            if forge_fails {
                assert!(
                    lines.iter().any(|l| l.contains(
                        "#7 handed to the owner, the lead told: the approved merge waited since"
                    ) && l.contains("(review.merge_wait_hours = 6)")
                        && l.contains("HTTP 502: Bad Gateway")),
                    "{lines:?}"
                );
                assert_eq!(events(&s, "review.owner").len(), 1);
                assert!(events(&s, "review.merged").is_empty());
            } else {
                assert!(
                    lines
                        .iter()
                        .any(|l| l.contains("#7 merged after waiting (1 refused merges)")),
                    "{lines:?}"
                );
                assert_eq!(events(&s, "review.merged").len(), 1);
                assert!(events(&s, "review.owner").is_empty());
            }
            // Settled either way: no third try.
            assert!(
                tend_reviews(
                    &s,
                    std::slice::from_ref(&proj),
                    &crate::util::plus_minutes(&late, 600)
                )
                .is_empty()
            );
            assert_eq!(merges(&log), 2);
        }
    }

    /// The owner's Merge is for the head the hub showed: pressed while the
    /// approved merge waits for its checks, then a new commit lands on the
    /// forge. The wait is reviewed again, and the click does not merge the
    /// new head when its checks go green before its review gives a verdict.
    #[test]
    fn the_owners_merge_beside_a_wait_does_not_merge_a_head_that_moved() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        reviewed(&s, &proj);
        waiting_for_checks(&s, &proj, &view);
        event(
            &s,
            TEST_NOW,
            "human",
            "review.ask",
            "proj",
            json!({"project": "proj", "number": 7, "action": "merge", "task": "TASK-001"}),
        );
        // A new commit on the forge, its checks green.
        view_with(&view, |v| v["headRefOid"] = json!("def456def456def456"));
        let tend = |minutes: i32| {
            tend_reviews(
                &s,
                std::slice::from_ref(&proj),
                &crate::util::plus_minutes(TEST_NOW, minutes),
            )
        };
        let lines = tend(1);
        assert!(
            lines.iter().any(|l| l.contains("#7 not merged")),
            "{lines:?}"
        );
        assert_eq!(events(&s, "review.again").len(), 1);
        // The next passes queue the new head's review and leave the click
        // alone: it was for abc123.
        let mut said = Vec::new();
        for minutes in [2, 3, 4] {
            said.extend(tend(minutes));
        }
        assert_eq!(merges(&log), 0, "{said:?}");
        assert!(events(&s, "review.merged").is_empty());
        assert!(events(&s, "review.failed").is_empty());
        let queued = events(&s, "review.queued");
        assert_eq!(queued.last().unwrap()["sha"], "def456def456def456");
        assert_eq!(
            said.iter()
                .filter(|l| l.contains(
                    "#7 not merged for the owner: Merge was pressed at abc123, the pull request is at def456def456 now"
                ))
                .count(),
            1,
            "said once: {said:?}"
        );
        let pr = hive_tasks::pr_states_for(&s, "proj")
            .unwrap()
            .into_iter()
            .find(|p| p.number == 7)
            .unwrap();
        assert_ne!(pr.state, "merge_asked");

        // Pressed again at the new head, it merges.
        event(
            &s,
            TEST_NOW,
            "human",
            "review.ask",
            "proj",
            json!({"project": "proj", "number": 7, "action": "merge", "task": "TASK-001"}),
        );
        let lines = tend(5);
        assert!(
            lines.iter().any(|l| l.contains("#7 merged for the owner")),
            "{lines:?}"
        );
        assert_eq!(merges(&log), 1);
    }

    #[test]
    fn a_check_that_stays_queued_ends_the_wait_at_the_time_bound() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        set_setting(&s, WAIT_HOURS, "1");
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        reviewed(&s, &proj);
        waiting_for_checks(&s, &proj, &view);
        let tend = |at: &str| tend_reviews(&s, std::slice::from_ref(&proj), at);
        assert!(
            !tend(&crate::util::plus_minutes(TEST_NOW, 59))
                .iter()
                .any(|l| l.contains("handed to the owner"))
        );
        let lines = tend(&crate::util::plus_minutes(TEST_NOW, 60));
        assert!(
            lines.iter().any(|l| l.contains(
                "#7 handed to the owner, the lead told: the approved merge waited since 2026-09-06T10:00:00Z (review.merge_wait_hours = 1)"
            )),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("ci/build")),
            "the forge's last answer names the check: {lines:?}"
        );
        assert_eq!(merges(&log), 0);
        assert_eq!(lead_posts(&s).len(), 1);
        assert!(tend(&crate::util::plus_minutes(TEST_NOW, 600)).is_empty());
        assert_eq!(lead_posts(&s).len(), 1);
    }

    #[test]
    fn the_owners_rule_is_read_again_at_a_retry() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        reviewed(&s, &proj);
        waiting_for_forge(&s, &proj, bin.path());
        set_setting(&s, "review.merge", "ask");
        let lines = tend_reviews(
            &s,
            std::slice::from_ref(&proj),
            &crate::util::plus_minutes(TEST_NOW, 5),
        );
        assert!(
            lines.iter().any(|l| l.contains(
                "#7 handed to the owner: the approved merge is the owner's now: the owner asked to merge every pull request"
            )),
            "{lines:?}"
        );
        assert_eq!(merges(&log), 1, "the daemon does not merge it");
        assert_eq!(events(&s, "review.owner").len(), 1);
    }

    /// The owner's Merge on a pull request that needs a cure first: the
    /// forge refuses it (a conflict), delivery merges the base in and
    /// records the new head, and the ask lapses. The owner is told once,
    /// where they pressed - the task's conversation, or the chat's
    /// transcript - with why the head moved, not only the daemon log.
    #[test]
    fn a_merge_that_lapses_on_a_cure_is_said_to_the_owner_once() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        for chat in [false, true] {
            let (_bin, _path, log, view) = fake_gh();
            let s = new_store();
            let (proj, repo, _bare) = push_fixture(&s);
            let task = if chat {
                s.chat_create(&hive_store::Conversation {
                    id: "chat-1".into(),
                    title: "a chat".into(),
                    project: "proj".into(),
                    cwd: repo.clone(),
                    branch: "hive/chat-chat-1".into(),
                    status: "idle".into(),
                    ..Default::default()
                })
                .unwrap();
                event(
                    &s,
                    TEST_NOW,
                    "daemon",
                    "land.pr",
                    "proj",
                    json!({"project": "proj", "kind": "proposed", "conversation": "chat-1", "number": 7,
                        "url": "https://github.com/o/r/pull/7", "head": "hive/chat-chat-1", "base": "main",
                        "remote": "origin", "to": "abc123", "opened": true, "title": "PR 7 title"}),
                );
                String::new()
            } else {
                let task =
                    hive_tasks::new(&s, "proj", "Add the thing", "b", 0, hive_store::HUMAN_AGENT)
                        .unwrap();
                land_pr(&s, 7, "task", &task.id, "JOB-a");
                task.id
            };
            event(
                &s,
                TEST_NOW,
                "reviewer-1",
                "review.owner",
                "proj",
                json!({"project": "proj", "number": 7, "url": "https://github.com/o/r/pull/7", "reasons": ["touches 40 files"]}),
            );
            hive_tasks::ask_merge(&s, "proj", 7, &task, "", hive_store::HUMAN_AGENT).unwrap();
            // The forge refuses it: it conflicts with its base.
            view_with(&view, |v| v["mergeStateStatus"] = json!("DIRTY"));
            let tend = |minutes: i32| {
                tend_reviews(
                    &s,
                    std::slice::from_ref(&proj),
                    &crate::util::plus_minutes(TEST_NOW, minutes),
                )
            };
            let lines = tend(1);
            assert!(
                lines
                    .iter()
                    .any(|l| l.contains("#7 could not be merged for the owner")
                        && l.contains("DIRTY")),
                "{lines:?}"
            );
            // Delivery cures it: the base merged in and pushed.
            let mut cured = crate::util::must_rows(
                &*s.conn().unwrap(),
                "SELECT detail FROM events WHERE action = 'land.pr' ORDER BY seq DESC LIMIT 1",
                &[],
            )[0]
            .str("detail");
            let mut d: Value = serde_json::from_str(&cured).unwrap();
            d["from"] = json!("abc123");
            d["to"] = json!("def456def456def456");
            d["opened"] = json!(false);
            d["refreshed"] = json!(true);
            cured = d.to_string();
            event(
                &s,
                TEST_NOW,
                "daemon",
                "land.pr",
                "proj",
                serde_json::from_str(&cured).unwrap(),
            );
            view_with(&view, |v| v["headRefOid"] = json!("def456def456def456"));
            let mut said = Vec::new();
            for minutes in [2, 3, 4] {
                said.extend(tend(minutes));
            }
            assert_eq!(merges(&log), 0, "{said:?}");
            assert_eq!(
                said.iter()
                    .filter(|l| l.contains(
                        "#7 not merged for the owner: Merge was pressed at abc123, the pull request is at def456def456 now (Hive merged its base into it so that it can merge)"
                    ))
                    .count(),
                1,
                "said once in the log: {said:?}"
            );
            let words = "Pull request #7 (https://github.com/o/r/pull/7) was not merged: your Merge was for commit abc123, and Hive merged its base into it so that it can merge - it is at def456def456 now.";
            let told: Vec<String> = if chat {
                s.chat_messages("chat-1", 0)
                    .unwrap()
                    .into_iter()
                    .filter(|m| m.role == "note")
                    .map(|m| m.content)
                    .collect()
            } else {
                hive_tasks::messages(&s, "proj", &task, "", "")
                    .unwrap()
                    .into_iter()
                    .map(|m| m.body)
                    .collect()
            };
            assert_eq!(
                told.iter().filter(|m| m.contains(words)).count(),
                1,
                "told once where Merge was pressed (chat: {chat}): {told:?} / {said:?}"
            );
            assert!(
                told.iter().any(|m| m.contains("press Merge again")),
                "{told:?}"
            );
        }
    }

    /// An empty commit of Hive's own moved the head: the words say so, not
    /// that the base was merged in, and only for that very commit - a later
    /// `land.pr` copies the field with another `to`.
    #[test]
    fn a_head_hive_restarted_says_an_empty_commit_moved_it() {
        let empty = json!({"to": "e1", "restarted": "e1", "refreshed": false});
        assert!(moved_because("land.pr", &empty).contains("an empty commit"));
        let later = json!({"to": "m2", "restarted": "e1", "refreshed": true});
        assert!(moved_because("land.pr", &later).contains("merged its base"));
        let work = json!({"to": "w3", "restarted": "e1"});
        assert_eq!(
            moved_because("land.pr", &work),
            "new commits were pushed to it"
        );
    }

    /// The ask stores the head the owner pressed Merge for, and that is
    /// the head it merges: a press the hub judged on the old state but
    /// wrote just after the daemon recorded a new head lapses, and a head
    /// recorded again (a review queued at the same commit) keeps it.
    #[test]
    fn the_owners_merge_is_for_the_head_it_stores() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        for moved in [true, false] {
            let (_bin, _path, log, view) = fake_gh();
            let s = new_store();
            let (proj, _repo, _bare) = push_fixture(&s);
            land_pr(&s, 7, "task", "TASK-001", "JOB-a");
            event(
                &s,
                TEST_NOW,
                "reviewer-1",
                "review.owner",
                "proj",
                json!({"project": "proj", "number": 7, "url": "https://github.com/o/r/pull/7", "reasons": ["touches 40 files"]}),
            );
            // The hub judged the press on #7 at abc123 ...
            let shown = hive_tasks::pr_states_for(&s, "proj")
                .unwrap()
                .into_iter()
                .find(|p| p.number == 7)
                .unwrap();
            assert_eq!((shown.sha.as_str(), shown.can_merge), ("abc123", true));
            if moved {
                // ... and the daemon recorded a new head before the ask was
                // written.
                event(
                    &s,
                    TEST_NOW,
                    "daemon",
                    "land.pr",
                    "proj",
                    json!({"project": "proj", "kind": "task", "task": "TASK-001", "number": 7,
                        "url": "https://github.com/o/r/pull/7", "head": "hive/task/TASK-001", "base": "main",
                        "remote": "origin", "from": "abc123", "to": "def456def456def456", "opened": false}),
                );
                view_with(&view, |v| v["headRefOid"] = json!("def456def456def456"));
            } else {
                // ... and a review was queued at the same commit meanwhile.
                event(
                    &s,
                    TEST_NOW,
                    "daemon",
                    "review.queued",
                    "proj",
                    json!({"project": "proj", "number": 7, "sha": "abc123", "reasons": ["touches 40 files"]}),
                );
            }
            hive_tasks::ask_merge(
                &s,
                "proj",
                7,
                "TASK-001",
                &shown.sha,
                hive_store::HUMAN_AGENT,
            )
            .unwrap();
            assert_eq!(events(&s, "review.ask")[0]["sha"], "abc123");
            let lines = tend_reviews(
                &s,
                std::slice::from_ref(&proj),
                &crate::util::plus_minutes(TEST_NOW, 1),
            );
            if moved {
                assert_eq!(merges(&log), 0, "{lines:?}");
                assert!(
                    lines.iter().any(|l| l.contains(
                        "#7 not merged for the owner: Merge was pressed at abc123, the pull request is at def456def456 now (new commits were pushed to it)"
                    )),
                    "{lines:?}"
                );
            } else {
                assert_eq!(merges(&log), 1, "{lines:?}");
                assert!(
                    lines.iter().any(|l| l.contains("#7 merged for the owner")),
                    "{lines:?}"
                );
            }
        }
    }

    /// The last try after a sleep is the merge's: a read of the pull
    /// request that fails for a passing reason on that pass does not end
    /// the wait with no merge tried - the try waits for its back-off and
    /// is made then, merged or handed over on its own answer. Out of tries,
    /// the failed read still ends it.
    #[test]
    fn a_failed_read_does_not_spend_the_last_try_after_the_hours() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let late = crate::util::plus_minutes(TEST_NOW, 7 * 60);
        for (tries, merge_fails) in [(5, false), (5, true), (2, false)] {
            let (bin, _path, log, _view) = fake_gh();
            let s = new_store();
            let (proj, _repo, _bare) = push_fixture(&s);
            set_setting(&s, WAIT_TRIES, &tries.to_string());
            land_pr(&s, 7, "task", "TASK-001", "JOB-a");
            reviewed(&s, &proj);
            waiting_for_forge(&s, &proj, bin.path());
            assert_eq!(merges(&log), 1);
            // The machine slept past the hours; on waking the read fails.
            std::fs::write(bin.path().join("fail"), "view\n").unwrap();
            std::fs::write(bin.path().join("failmsg"), "HTTP 502: Bad Gateway").unwrap();
            let tend = |at: &str| tend_reviews(&s, std::slice::from_ref(&proj), at);
            let lines = tend(&late);
            assert_eq!(merges(&log), 1, "no merge could be tried: {lines:?}");
            if tries == 2 {
                assert!(
                    lines.iter().any(|l| l.contains(
                        "#7 handed to the owner, the lead told: the forge failed the approved merge 2 time(s)"
                    )),
                    "out of tries, the read ends it: {lines:?}"
                );
                assert_eq!(events(&s, "review.owner").len(), 1);
                continue;
            }
            assert!(
                events(&s, "review.owner").is_empty(),
                "the last try is not spent on the read: {lines:?}"
            );
            assert!(lead_posts(&s).is_empty(), "{lines:?}");
            let waits = events(&s, "review.merge-wait");
            assert_eq!(waits.last().unwrap()["attempt"], 2, "{waits:?}");
            assert_eq!(waits.last().unwrap()["last"], true, "{waits:?}");
            // Before its back-off, nothing; then the last try is made.
            std::fs::write(
                bin.path().join("fail"),
                if merge_fails { "merge\n" } else { "" },
            )
            .unwrap();
            assert!(tend(&crate::util::plus_minutes(&late, 1)).is_empty());
            assert_eq!(merges(&log), 1);
            let lines = tend(&crate::util::plus_minutes(&late, 20));
            assert_eq!(merges(&log), 2, "the last try ({merge_fails}): {lines:?}");
            if merge_fails {
                assert!(
                    lines.iter().any(|l| l.contains(
                        "#7 handed to the owner, the lead told: the approved merge waited since"
                    )),
                    "{lines:?}"
                );
                assert_eq!(events(&s, "review.owner").len(), 1);
                assert!(events(&s, "review.merged").is_empty());
            } else {
                assert!(
                    lines
                        .iter()
                        .any(|l| l.contains("#7 merged after waiting (2 refused merges)")),
                    "{lines:?}"
                );
                assert_eq!(events(&s, "review.merged").len(), 1);
            }
            // Settled: no third try.
            assert!(tend(&crate::util::plus_minutes(&late, 600)).is_empty());
            assert_eq!(merges(&log), 2);
        }
    }

    #[test]
    fn passing_forge_errors_are_5xx_and_internal_errors_only() {
        for e in [
            "gh pr merge failed: HTTP 502: Bad Gateway (https://api.github.com/graphql)",
            "gh pr merge failed: HTTP 500: Internal Server Error",
            "gh pr merge failed: GraphQL: Something went wrong while executing your query. This may be the result of a timeout",
            "gh pr merge failed: GraphQL: Base branch was modified. Review and try the merge again. (mergePullRequest)",
            "gh pr merge did not finish within 180s",
            "gh pr merge failed: HTTP 503",
            "gh pr view failed: HTTP 429: Too Many Requests",
            "gh pr view failed: HTTP 403: API rate limit exceeded for installation ID 1",
            "gh pr view failed: HTTP 403: You have exceeded a secondary rate limit",
            "gh pr view failed: error connecting to api.github.com",
            "gh pr view failed: Post \"https://api.github.com/graphql\": dial tcp: connect: connection refused",
            "gh pr view failed: Post \"https://api.github.com/graphql\": EOF",
            "gh pr view failed: Post \"https://api.github.com/graphql\": unexpected EOF",
            "gh pr view failed: Post \"https://api.github.com/graphql\": dial tcp 140.82.121.6:443: connect: network is unreachable",
            "gh pr merge failed: Post \"https://api.github.com/graphql\": dial tcp 140.82.121.6:443: connect: no route to host",
            "gh pr merge failed: Post \"https://api.github.com/graphql\": write tcp 192.168.1.5:50122->140.82.121.6:443: write: broken pipe",
        ] {
            assert!(passing_forge_error(e), "{e}");
        }
        for e in [
            "gh pr merge failed: GraphQL: Pull Request is not mergeable (mergePullRequest)",
            "gh pr merge failed: HTTP 405: Required status check \"ci\" is failing",
            "gh pr merge failed: HTTP 422: Changes must be made through a pull request",
            "gh pr merge failed: HTTP 403: Resource not accessible by integration",
            "gh pr merge failed: merge conflict between base and head",
            "gh pr merge failed: Pull request #502 is not mergeable",
            "gh pr view failed: HTTP 401: Bad credentials",
            "gh pr view failed: GraphQL: Could not resolve to a PullRequest with the number of 7. (HTTP 404)",
        ] {
            assert!(!passing_forge_error(e), "{e}");
        }
    }

    #[test]
    fn a_new_head_while_the_review_runs_waits_for_the_verdict() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        let job = jobs_of(&s, "review")[0].str("id");
        exec1(
            &s,
            "UPDATE jobs SET status = 'leased' WHERE id = ?",
            &[&job],
        );
        // New commits on the pull request: a second land.pr, opened:false.
        let mut d = json!({"project": "proj", "kind": "job", "job": "JOB-a", "number": 7, "url": "https://github.com/o/r/pull/7", "head": "hive/worker/JOB-a", "base": "main", "to": "def456", "opened": false});
        d["title"] = json!("PR 7 title");
        event(&s, TEST_NOW, "daemon", "land.pr", "proj", d);
        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(lines.is_empty(), "{lines:?}");
        assert_eq!(jobs_of(&s, "review").len(), 1);
        assert_eq!(calls(&log), ["pr view 7"]);
    }

    #[test]
    fn repo_names_read_from_pull_request_urls() {
        assert_eq!(
            repo_from_pr_url("https://github.com/o/r/pull/7").as_deref(),
            Some("o/r")
        );
        assert_eq!(
            repo_from_pr_url("https://ghe.corp/o/r/pull/7").as_deref(),
            Some("ghe.corp/o/r")
        );
        assert_eq!(repo_from_pr_url("https://github.com/o/r"), None);
        assert_eq!(repo_from_pr_url(""), None);
        assert!(generated_path("web/hub/out/_next/x.js"));
        assert!(generated_path("Cargo.lock"));
        assert!(generated_path("web/hub/package-lock.json"));
        assert!(generated_path("vendor/lib.min.js"));
        assert!(generated_path("target/debug/x"));
        assert!(!generated_path("src/outer.rs"));
        assert!(!generated_path("crates/hive-runner/src/review.rs"));
    }

    #[test]
    fn checkout_fetches_the_head_from_the_local_checkout_then_the_upstream() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = new_store();
        let (proj, repo, bare) = push_fixture(&s);
        let job = push_branch(&s, &proj, &repo, "hive/worker/a");
        let _ = job;
        let sha = ref_of(&repo, "refs/heads/hive/worker/a");
        let clone = std::path::Path::new(&s.home)
            .join("tmp")
            .join("clone-review");
        let clone = clone.display().to_string();
        run(".", &["git", "clone", "-q", &repo, &clone]);
        run(&clone, &["git", "remote", "remove", "origin"]);

        let mut view = view_of(7, "hive/worker/a", &[("x", 1, 0)]);
        view.head_sha = sha.clone();
        let got = checkout_into(&s, &proj, &view, &clone).unwrap();
        assert_eq!(got, sha);
        assert_eq!(crate::util::git_branch(&clone), "review/pr-7");
        assert_eq!(ref_of(&clone, "HEAD"), sha);

        // The local branch is behind the pull request (pushed elsewhere):
        // the head comes from the upstream's refs/pull/N/head.
        run(&repo, &["git", "checkout", "-q", "hive/worker/a"]);
        std::fs::write(std::path::Path::new(&repo).join("more.txt"), "more\n").unwrap();
        run(&repo, &["git", "add", "-A"]);
        run(&repo, &["git", "commit", "-q", "-m", "more"]);
        let newer = ref_of(&repo, "refs/heads/hive/worker/a");
        run(
            &repo,
            &[
                "git",
                "push",
                "-q",
                "origin",
                "hive/worker/a:refs/pull/7/head",
            ],
        );
        run(&repo, &["git", "reset", "-q", "--hard", &sha]);
        run(&repo, &["git", "checkout", "-q", "main"]);
        assert_eq!(bare_ref(&bare, "refs/pull/7/head"), newer);
        view.head_sha = newer.clone();
        run(&clone, &["git", "checkout", "-q", "main"]);
        let got = checkout_into(&s, &proj, &view, &clone).unwrap();
        assert_eq!(got, newer);
        assert_eq!(ref_of(&clone, "HEAD"), newer);

        // The project's own checkout is refused.
        let err = checkout_into(&s, &proj, &view, &repo).unwrap_err();
        assert!(err.contains("project's own checkout"), "{err}");
    }

    /// amistio #199, blog #96: a fix job's branch the delivery pushed onto
    /// the pull request's head (by url, so no tracking ref moved) holds the
    /// head only under the fix job's own branch name. The review clone
    /// fetches it from the project's checkout; the upstream, whose fetch a
    /// run may lack credentials for (ADR-041 D4), is never asked.
    #[test]
    fn checkout_finds_a_head_pushed_from_a_fix_branch_in_the_local_checkout() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = new_store();
        let (proj, repo, _bare) = push_fixture(&s);
        push_branch(&s, &proj, &repo, "hive/worker/a");
        // The fix job's branch: one more commit on the pull request's head,
        // never pushed under its own name, the head branch left behind.
        run(
            &repo,
            &[
                "git",
                "checkout",
                "-q",
                "-b",
                "hive/fixer/b",
                "hive/worker/a",
            ],
        );
        std::fs::write(std::path::Path::new(&repo).join("fix.txt"), "fix\n").unwrap();
        run(&repo, &["git", "add", "-A"]);
        run(&repo, &["git", "commit", "-q", "-m", "fix"]);
        let fixed = ref_of(&repo, "refs/heads/hive/fixer/b");
        run(&repo, &["git", "checkout", "-q", "main"]);
        assert_ne!(ref_of(&repo, "refs/heads/hive/worker/a"), fixed);
        let clone = std::path::Path::new(&s.home)
            .join("tmp")
            .join("clone-review-fix");
        let clone = clone.display().to_string();
        run(".", &["git", "clone", "-q", &repo, &clone]);
        run(&clone, &["git", "remote", "remove", "origin"]);

        let mut view = view_of(7, "hive/worker/a", &[("x", 1, 0)]);
        view.head_sha = fixed.clone();
        let got = checkout_into(&s, &proj, &view, &clone).unwrap();
        assert_eq!(got, fixed);
        assert_eq!(ref_of(&clone, "HEAD"), fixed);

        // A head the checkout holds under no ref at all still comes from it.
        run(&repo, &["git", "branch", "-q", "-D", "hive/fixer/b"]);
        assert_eq!(
            local_source_of(&repo, "hive/worker/a", &fixed),
            Some(fixed.clone())
        );
        assert_eq!(local_source_of(&repo, "hive/worker/a", "0123abcd"), None);
    }

    /// A pull request stacked on another waits for it: no review while it
    /// targets the branch below, no merge either; once delivery moves it
    /// onto main (a fresh `land.pr`), it is reviewed like any other.
    #[test]
    fn a_stacked_pull_request_is_reviewed_and_merged_after_the_one_below() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        // The forge has #8 on #7's branch as the record does.
        let main_view = std::fs::read_to_string(&view).unwrap();
        let mut on_seven: Value = serde_json::from_str(&main_view).unwrap();
        on_seven["baseRefName"] = json!("hive/task/TASK-001");
        std::fs::write(&view, on_seven.to_string()).unwrap();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        event(
            &s,
            TEST_NOW,
            "reviewer",
            "review.owner",
            "proj",
            json!({"project": "proj", "number": 7, "url": "u", "reasons": ["big"]}),
        );
        event(
            &s,
            TEST_NOW,
            "daemon",
            "land.pr",
            "proj",
            json!({"project": "proj", "kind": "job", "job": "JOB-b", "number": 8,
                "url": "https://github.com/o/r/pull/8", "head": "hive/worker/JOB-b",
                "base": "hive/task/TASK-001", "stack_on": 7, "to": "abc123", "opened": true,
                "title": "PR 8 title"}),
        );

        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert_eq!(
            lines,
            ["review proj: #8 stacked on #7: reviewed after #7 merges"]
        );
        assert!(jobs_of(&s, "review").is_empty());
        assert_eq!(
            merge_as_owner(&s, &proj, 8, "", TEST_NOW).unwrap_err(),
            "pull request #8 is stacked on #7; #7 must merge first"
        );
        assert_eq!(
            calls(&log),
            vec!["pr view 8"],
            "the base is read, nothing else"
        );
        assert!(events(&s, "review.failed").is_empty());
        std::fs::write(&view, &main_view).unwrap();

        // Delivery moved #8 onto main.
        event(
            &s,
            TEST_NOW,
            "daemon",
            "land.pr",
            "proj",
            json!({"project": "proj", "kind": "job", "job": "JOB-b", "number": 8,
                "url": "https://github.com/o/r/pull/8", "head": "hive/worker/JOB-b",
                "base": "main", "to": "abc123", "opened": false,
                "retargeted_from": "hive/task/TASK-001", "title": "PR 8 title"}),
        );
        let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(
            lines.iter().any(|l| l.contains("#8 queued for review")),
            "{lines:?}"
        );
        assert_eq!(jobs_of(&s, "review").len(), 1);
    }

    /// The owner's #7, handed over at abc123 and asked to merge there.
    fn owner_asked(s: &hive_store::Store) {
        land_pr(s, 7, "task", "TASK-001", "JOB-a");
        event(
            s,
            TEST_NOW,
            "reviewer-1",
            "review.owner",
            "proj",
            json!({"project": "proj", "number": 7, "url": "https://github.com/o/r/pull/7", "reasons": ["touches 40 files"]}),
        );
        hive_tasks::ask_merge(s, "proj", 7, "TASK-001", "", hive_store::HUMAN_AGENT).unwrap();
    }

    /// A commit the daemon records for #7 (a fix job's push, a refresh).
    fn new_head(s: &hive_store::Store, to: &str, refreshed: bool) {
        event(
            s,
            TEST_NOW,
            "daemon",
            "land.pr",
            "proj",
            json!({"project": "proj", "kind": "task", "task": "TASK-001", "number": 7,
                "url": "https://github.com/o/r/pull/7", "head": "hive/task/TASK-001", "base": "main",
                "remote": "origin", "to": to, "opened": false, "refreshed": refreshed, "title": "PR 7 title"}),
        );
    }

    fn merge_args(log: &str) -> Vec<String> {
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with("pr merge"))
            .map(str::to_string)
            .collect()
    }

    /// TASK-147 item 1: every merge Hive makes is pinned to the commit it
    /// read (`--match-head-commit`), the owner's and the reviewer's; a
    /// commit pushed between the read and the merge is not merged. The
    /// forge refuses it, the new head is recorded (`review.again`) and the
    /// owner's ask lapses as for any moved head.
    #[test]
    fn a_head_that_moves_between_the_read_and_the_merge_is_not_merged() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        for owner in [true, false] {
            let (bin, _path, log, view) = fake_gh();
            let s = new_store();
            let (proj, _repo, _bare) = push_fixture(&s);
            // A push of def456 lands while `gh pr merge` runs.
            std::fs::write(bin.path().join("pushed"), "def456def456def456").unwrap();
            let mut next = view_value(7, "hive/task/TASK-001", &[("src/a.rs", 5, 2)]);
            next["headRefOid"] = json!("def456def456def456");
            std::fs::write(bin.path().join("view.next"), next.to_string()).unwrap();
            let lines = if owner {
                owner_asked(&s);
                tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW)
            } else {
                land_pr(&s, 7, "task", "TASK-001", "JOB-a");
                reviewed(&s, &proj);
                let err = merge_or_wait(&s, &proj, 7, None, "reviewer-1", "reviewer-1", TEST_NOW)
                    .unwrap_err();
                vec![err]
            };
            let args = merge_args(&log);
            assert_eq!(args.len(), 1, "{args:?}");
            assert!(
                args[0].contains("--match-head-commit abc123"),
                "pinned to the commit read: {args:?}"
            );
            assert!(events(&s, "review.merged").is_empty(), "{lines:?}");
            assert!(
                events(&s, "review.failed").is_empty(),
                "no failure: {lines:?}"
            );
            let again = events(&s, "review.again");
            assert_eq!(again.len(), 1, "{lines:?}");
            assert_eq!(again[0]["head_sha"], "def456def456def456");
            assert_eq!(again[0]["was"], "abc123");
            assert!(
                lines
                    .iter()
                    .any(|l| l.contains("a commit reached the pull request after it was read")),
                "{lines:?}"
            );
            let _ = view;
            if owner {
                // The next pass: the ask was for abc123; it lapses, once.
                let lines = tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
                assert!(
                    lines
                        .iter()
                        .any(|l| l.contains("#7 not merged for the owner")),
                    "{lines:?}"
                );
                assert_eq!(events(&s, LAPSED_ACTION).len(), 1);
                assert_eq!(merge_args(&log).len(), 1, "no second merge");
            }
        }
    }

    /// TASK-147 item 2: a lapse is for good. When the head comes back to
    /// the commit Merge was pressed for (a force-push back, a review queued
    /// at a stale commit), the ask already told as lapsed is not honoured
    /// again: nothing is merged and nothing is said twice.
    #[test]
    fn a_lapsed_ask_whose_head_returns_stays_lapsed() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        owner_asked(&s);
        new_head(&s, "def456def456def456", false);
        view_with(&view, |v| v["headRefOid"] = json!("def456def456def456"));
        let tend = || tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        let lines = tend();
        assert!(
            lines
                .iter()
                .any(|l| l.contains("#7 not merged for the owner")),
            "{lines:?}"
        );
        // The head returns to abc123, green and clean on the forge.
        new_head(&s, "abc123", false);
        view_with(&view, |_| {});
        let lines = tend();
        assert_eq!(merges(&log), 0, "the lapsed ask is not honoured: {lines:?}");
        assert!(events(&s, "review.merged").is_empty());
        assert_eq!(events(&s, LAPSED_ACTION).len(), 1, "said once: {lines:?}");
        assert!(
            !lines.iter().any(|l| l.contains("for the owner")),
            "{lines:?}"
        );
    }

    /// TASK-147 item 3: the hours end a forge wait whose reads keep
    /// failing, whatever `review.merge_wait_tries` says. Past the hours the
    /// failed read gives the last try one more back-off; when that read
    /// fails too, the wait ends then - not 6-hour steps later.
    #[test]
    fn reads_that_keep_failing_end_the_wait_on_its_hours() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        set_setting(&s, WAIT_TRIES, "50");
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        reviewed(&s, &proj);
        waiting_for_forge(&s, &proj, bin.path());
        std::fs::write(bin.path().join("fail"), "view\n").unwrap();
        std::fs::write(bin.path().join("failmsg"), "HTTP 502: Bad Gateway").unwrap();
        let late = crate::util::plus_minutes(TEST_NOW, 7 * 60);
        let tend = |at: &str| tend_reviews(&s, std::slice::from_ref(&proj), at);
        let lines = tend(&late);
        assert!(events(&s, "review.owner").is_empty(), "{lines:?}");
        assert_eq!(
            events(&s, "review.merge-wait").last().unwrap()["last"],
            true
        );
        // The deferred last try: its read fails too, and the hours end it.
        let lines = tend(&crate::util::plus_minutes(&late, 20));
        assert!(
            lines.iter().any(|l| l.contains(
                "#7 handed to the owner, the lead told: the approved merge waited since"
            )),
            "{lines:?}"
        );
        assert_eq!(events(&s, "review.owner").len(), 1);
        assert_eq!(merges(&log), 1, "no merge was tried past the hours");
        assert!(tend(&crate::util::plus_minutes(&late, 600)).is_empty());
    }

    /// TASK-147 item 6: reads that fail on every try end the wait when the
    /// tries are spent, with the forge's last answer.
    #[test]
    fn reads_that_fail_until_the_tries_end_hand_it_to_the_owner() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        set_setting(&s, WAIT_TRIES, "3");
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        reviewed(&s, &proj);
        waiting_for_forge(&s, &proj, bin.path());
        std::fs::write(bin.path().join("fail"), "view\n").unwrap();
        std::fs::write(bin.path().join("failmsg"), "HTTP 503: Service Unavailable").unwrap();
        let mut said = Vec::new();
        for minutes in [6, 25] {
            said.extend(tend_reviews(
                &s,
                std::slice::from_ref(&proj),
                &crate::util::plus_minutes(TEST_NOW, minutes),
            ));
        }
        assert!(
            said.iter().any(|l| l.contains(
                "#7 handed to the owner, the lead told: the forge failed the approved merge 3 time(s)"
            )),
            "{said:?}"
        );
        assert_eq!(events(&s, "review.owner").len(), 1);
        assert_eq!(merges(&log), 1, "only the first merge was tried");
    }

    /// The owner's yes on a merge question is the merge: of the commit the
    /// question named, once, with no job for an agent that may not merge. A
    /// yes with a note and a no merge nothing, and nobody else's yes counts;
    /// a head that moved since is not merged and the owner is asked again.
    #[test]
    fn the_owners_yes_on_a_merge_question_merges_the_commit_it_named() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        struct Case {
            name: &'static str,
            answer: &'static str,
            note: &'static str,
            moved: bool,
            // The new commit is on the forge only: Hive recorded no push.
            unseen: bool,
            merges: usize,
            job: bool,
        }
        let base = Case {
            name: "yes",
            answer: "yes",
            note: "",
            moved: false,
            unseen: false,
            merges: 1,
            job: false,
        };
        for c in [
            Case { ..base },
            Case {
                name: "yes with a note",
                note: "but fix the title first",
                merges: 0,
                job: true,
                ..base
            },
            Case {
                name: "no",
                answer: "no",
                merges: 0,
                ..base
            },
            Case {
                name: "moved",
                moved: true,
                merges: 0,
                ..base
            },
            Case {
                name: "moved on the forge only",
                moved: true,
                unseen: true,
                merges: 0,
                ..base
            },
        ] {
            let (_bin, _path, log, view) = fake_gh();
            let s = new_store();
            let (proj, _repo, _bare) = push_fixture(&s);
            land_pr(&s, 7, "job", "", "JOB-a");
            let pr = pr_state(&s.conn().unwrap(), "proj", 7).unwrap().0;
            let post = hand_to_owner(
                &s,
                &proj,
                &pr,
                &["touches 40 files".to_string()],
                "read it",
                "reviewer-1",
                TEST_NOW,
            );
            let asked = events(&s, hive_board::owner_asks::MERGE_QUESTION_ACTION);
            assert_eq!(asked.len(), 1, "{}", c.name);
            assert_eq!(asked[0]["head"], "abc123", "{}", c.name);
            assert_eq!(asked[0]["post"], post.as_str(), "{}", c.name);
            let body = crate::board::post_row(&*s.conn().unwrap(), post.clone()).str("body");
            assert!(body.contains("Commit: abc123."), "{body}");
            let options = hive_board::ask_options(&body);
            let picked = options
                .options
                .iter()
                .find(|o| o.answer == c.answer)
                .unwrap_or_else(|| panic!("{}: {body}", c.name));
            let words = hive_board::jobs::option_words(picked, c.note);
            if c.moved && !c.unseen {
                event(
                    &s,
                    TEST_NOW,
                    "daemon",
                    "land.pr",
                    "proj",
                    json!({"project": "proj", "kind": "job", "job": "JOB-a", "number": 7,
                        "url": "https://github.com/o/r/pull/7", "head": "hive/worker/JOB-a", "base": "main",
                        "remote": "origin", "to": "def456def456def456", "opened": false, "title": "PR 7 title"}),
                );
            }
            if c.moved {
                view_with(&view, |v| v["headRefOid"] = json!("def456def456def456"));
            }
            // Only the owner's own word asks for a merge.
            assert!(
                !hive_board::owner_asks::yes_asks_the_merge(
                    &s.conn().unwrap(),
                    &post,
                    &body,
                    &words,
                    "proj-lead"
                ),
                "{}",
                c.name
            );
            let decision = hive_board::decide(&s, &post, c.answer, &words, hive_store::HUMAN_AGENT)
                .unwrap_or_else(|e| panic!("{}: {e}", c.name));
            assert_eq!(decision.job.is_some(), c.job, "{}", c.name);
            let tend = || tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
            let mut lines = tend();
            if c.unseen {
                // The first pass finds the commit on the forge and opens it
                // for review; the next one tells the owner.
                assert_eq!(events(&s, AGAIN_ACTION).len(), 1, "{lines:?}");
                lines.extend(tend());
                assert_eq!(
                    events(&s, "review.queued").last().unwrap()["sha"],
                    "def456def456def456",
                    "{lines:?}"
                );
            }
            assert_eq!(merges(&log), c.merges, "{}: {lines:?}", c.name);
            let asks = events(&s, "review.ask");
            assert_eq!(
                asks.len(),
                usize::from(c.merges == 1 || c.moved),
                "{}: {lines:?}",
                c.name
            );
            if let Some(ask) = asks.first() {
                assert_eq!(ask["sha"], "abc123", "{}", c.name);
            }
            assert_eq!(
                events(&s, LAPSED_ACTION).len(),
                usize::from(c.moved),
                "{}: {lines:?}",
                c.name
            );
            // Acted on once.
            tend();
            assert_eq!(merges(&log), c.merges, "{}", c.name);
            assert_eq!(events(&s, "review.ask").len(), asks.len(), "{}", c.name);
        }
    }

    /// TASK-147 item 4: a lapse hands the pull request back with answers
    /// to pick, one recommended, as a question for the owner - also for a
    /// pull request with neither a task nor a chat. "Wait for the review of
    /// the new commit" is recommended when the new commit is not Hive's own
    /// refresh; "Merge this commit" when it is. The owner's "Merge this
    /// commit" merges the commit the question named and nothing else; a
    /// pick of "Wait ..." merges nothing; neither queues a job.
    #[test]
    fn a_lapse_comes_back_with_answers_and_the_owners_pick_is_acted_on() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        for (refresh, pick) in [(false, LAPSE_MERGE), (true, LAPSE_WAIT)] {
            let (_bin, _path, log, view) = fake_gh();
            let s = new_store();
            let (proj, _repo, _bare) = push_fixture(&s);
            // A job's pull request: no task, no chat.
            land_pr(&s, 7, "job", "", "JOB-a");
            event(
                &s,
                TEST_NOW,
                "reviewer-1",
                "review.owner",
                "proj",
                json!({"project": "proj", "number": 7, "url": "https://github.com/o/r/pull/7", "reasons": ["touches 40 files"]}),
            );
            hive_tasks::ask_merge(&s, "proj", 7, "", "", hive_store::HUMAN_AGENT).unwrap();
            let mut d = json!({"project": "proj", "kind": "job", "job": "JOB-a", "number": 7,
                "url": "https://github.com/o/r/pull/7", "head": "hive/worker/JOB-a", "base": "main",
                "remote": "origin", "to": "def456def456def456", "opened": false, "title": "PR 7 title"});
            if refresh {
                d["refreshed"] = json!(true);
            }
            event(&s, TEST_NOW, "daemon", "land.pr", "proj", d);
            view_with(&view, |v| v["headRefOid"] = json!("def456def456def456"));
            let tend = || tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
            let lines = tend();
            let lapsed = events(&s, LAPSED_ACTION);
            assert_eq!(lapsed.len(), 1, "{lines:?}");
            let post = lapsed[0]["post"].as_str().unwrap().to_string();
            assert!(!post.is_empty(), "{lines:?}");
            let q = crate::board::post_row(&*s.conn().unwrap(), post.clone());
            assert_eq!(q.str("kind"), "question");
            assert!(
                q.str("summary")
                    .starts_with("Merge pull request #7: PR 7 title?"),
                "{}",
                q.str("summary")
            );
            let body = q.str("body");
            let options = hive_board::ask_options(&body);
            let mut labels: Vec<&str> = options.options.iter().map(|o| o.label.as_str()).collect();
            labels.sort_unstable();
            assert_eq!(labels, [LAPSE_MERGE, LAPSE_WAIT], "{body}");
            assert!(options.ready(), "{body}");
            let recommended = if refresh { LAPSE_MERGE } else { LAPSE_WAIT };
            assert_eq!(
                options
                    .options
                    .iter()
                    .find(|o| o.recommended)
                    .unwrap()
                    .label,
                recommended
            );
            assert!(
                body.contains(&format!("Recommended: {recommended} - ")),
                "{body}"
            );
            assert!(body.contains("Was: commit abc123"), "{body}");
            assert!(body.contains("Now: commit def456def456"), "{body}");
            // The owner picks.
            let decision =
                hive_board::decide_option(&s, &post, pick, "", hive_store::HUMAN_AGENT).unwrap();
            assert!(decision.job.is_none(), "the daemon acts on the pick itself");
            let lines = tend();
            if pick == LAPSE_MERGE {
                assert!(
                    lines.iter().any(|l| l.contains("#7 merged for the owner")),
                    "{lines:?}"
                );
                let args = merge_args(&log);
                assert_eq!(args.len(), 1, "{args:?}");
                assert!(
                    args[0].contains("--match-head-commit def456def456def456"),
                    "{args:?}"
                );
            } else {
                assert_eq!(merges(&log), 0, "{lines:?}");
                assert!(
                    lines
                        .iter()
                        .any(|l| l.contains("the owner waits for the review")),
                    "{lines:?}"
                );
            }
            // Acted on once.
            assert!(
                !tend()
                    .iter()
                    .any(|l| l.contains("the owner picked") || l.contains("the owner waits")),
            );
        }
    }
}
