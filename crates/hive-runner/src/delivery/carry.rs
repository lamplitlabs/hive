//! The branches a delivery follow-up job works with, carried into its clone.
//!
//! A join job (`land.rebase` with `join`), a rebase job (`land.rebase`) and
//! a merge-fix job (`land.merge-broken`) are told to start from the task's
//! base and merge job branches into it. A job's clone is made of the
//! project's default branch alone - a local `git clone -b main` whose origin
//! is then removed, or a hand's clone of a bundle of `main` - so neither the
//! base (`hive/task-TASK-117`, the head of the pull request the task stacks
//! on) nor the job branches were there: the joins of TASK-149 and TASK-151
//! onto `hive/task-TASK-117` stopped on 27 November 2026 with nothing to
//! merge. [`plan_for_job`] names the branches such a job needs and the
//! commit of the checkout each is made from - the one the queuing event
//! recorded, so the clone holds what the brief names even when a branch
//! moved on - and the base the clone starts on; the executor carries them
//! into the clone as branches of the same names
//! (`hive_hand_core::local::fetch_branches`), and the bundle a hand is sent
//! holds them beside the default branch.

use serde_json::Value;

/// The actions whose `follow_up` job merges branches onto a base.
const FOLLOW_UP_ACTIONS: [&str; 2] = ["land.rebase", "land.merge-broken"];

/// What a delivery follow-up job's clone carries beside the branch it is
/// cloned on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Carry {
    /// Each branch to carry as (its name, the rev of the checkout it is made
    /// from): the commit the queuing event recorded when the checkout still
    /// has it (the base and the branches the brief names by commit), else
    /// the branch's ref as it stands.
    pub(crate) branches: Vec<(String, String)>,
    /// The base the job starts from when that is not the default branch -
    /// the head of the pull request the task stacks on. The clone starts on
    /// it, so the run's base is the commit the job builds on and the landing
    /// answers for the job's merges alone, not for the base's commits
    /// (TASK-183 item a).
    pub(crate) start: String,
    /// One line for each branch the checkout could not give - neither its
    /// recorded commit nor a ref of its name is there - and for each carried
    /// at a commit other than its ref's.
    pub(crate) notes: Vec<String>,
}

impl Carry {
    pub(crate) fn is_empty(&self) -> bool {
        self.branches.is_empty()
    }

    /// The names carried, in order.
    pub(crate) fn names(&self) -> Vec<String> {
        self.branches.iter().map(|(n, _)| n.clone()).collect()
    }
}

/// The branches of the checkout at `root` that job `job_id` of project
/// `slug` merges - the base it starts from when that is not
/// `default_branch`, then each branch it is told to merge - in the order
/// its brief names them. A job no delivery pass queued needs none. A copy
/// queued by `hive job retry --as-new` needs what the job it copies needed.
pub(crate) fn plan_for_job(
    s: &hive_store::Store,
    slug: &str,
    job_id: &str,
    root: &str,
    default_branch: &str,
) -> Carry {
    let mut plan = Carry::default();
    if slug.is_empty() || job_id.is_empty() || root.is_empty() {
        return plan;
    }
    let detail = queuing_event(s, slug, job_id);
    if detail.is_null() {
        return plan;
    }
    let text = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or_default().to_string();
    // (name, the commit the event recorded for it, if any).
    let mut wanted: Vec<(String, String)> = Vec::new();
    let mut add = |name: String, sha: String| {
        if !name.is_empty() && name != default_branch && !wanted.iter().any(|(n, _)| *n == name) {
            wanted.push((name, sha));
        }
    };
    let base = text(detail.get("base"));
    add(base.clone(), text(detail.get("base_sha")));
    match detail.get("branches").and_then(Value::as_array) {
        Some(list) => {
            let shas = detail.get("shas").and_then(Value::as_array);
            for (i, b) in list.iter().enumerate() {
                let sha = text(shas.and_then(|v| v.get(i)));
                add(text(Some(b)), sha);
            }
        }
        None => add(text(detail.get("branch")), text(detail.get("sha"))),
    }
    let remotes = remote_refs(root);
    // A review follow-up's brief works on `review/pr-N`: carried beside the
    // head at the same commit, it is there without `hive review checkout`.
    let alias = text(detail.get("review_branch"));
    for (name, sha) in wanted {
        let at_ref = ref_of(root, &remotes, &name);
        let rev = if !sha.is_empty() && has_commit(root, &sha) {
            if let Some(r) = &at_ref
                && rev_of(root, r) != sha
            {
                plan.notes.push(format!(
                    "{name}: carried at {}, the commit the job was given; {r} is at {} now",
                    crate::recipe::short(&sha, 12),
                    crate::recipe::short(&rev_of(root, r), 12)
                ));
            }
            Some(sha.clone())
        } else {
            at_ref
        };
        match rev {
            Some(rev) => {
                let start = name == base;
                if start {
                    plan.start = name.clone();
                }
                plan.branches.push((name, rev.clone()));
                if start && !alias.is_empty() && alias != base && alias != default_branch {
                    plan.branches.push((alias.clone(), rev));
                }
            }
            None => plan.notes.push(if sha.is_empty() {
                format!("{name}: the checkout has no branch of that name, here or as an upstream's")
            } else {
                format!(
                    "{name}: the checkout has neither the commit {} the job was given nor a branch of that name",
                    crate::recipe::short(&sha, 12)
                )
            }),
        }
    }
    plan
}

/// The `land.rebase` / `land.merge-broken` detail that queued `job_id`, or
/// the job a `hive job retry --as-new` copy was made from; for a pipeline
/// fix job planned on a pull request's push, the pull request's head as its
/// base (`pipeline_base`); null for any other job.
fn queuing_event(s: &hive_store::Store, slug: &str, job_id: &str) -> Value {
    let Ok(conn) = s.conn() else {
        return Value::Null;
    };
    let mut ids = vec![job_id.to_string()];
    let mut job = crate::util::Row::new();
    job.insert("id", serde_json::json!(job_id));
    // A store too busy to read the chain looks at the job's own events only.
    let chain_root = crate::recover::recovery_chain_from(&conn, job)
        .map(|(root, _)| root)
        .unwrap_or_else(|_| job_id.to_string());
    if chain_root != job_id {
        ids.push(chain_root);
    }
    for id in &ids {
        let row = crate::util::query_one(
            &conn,
            "SELECT detail FROM events WHERE subject = ? AND action IN (?, ?) AND json_valid(detail)
             AND json_extract(detail, '$.follow_up') = ? ORDER BY seq DESC LIMIT 1",
            &[&slug, &FOLLOW_UP_ACTIONS[0], &FOLLOW_UP_ACTIONS[1], id],
        )
        .ok()
        .flatten();
        if let Some(row) = row {
            return serde_json::from_str(&row.str("detail")).unwrap_or(Value::Null);
        }
    }
    if let Some(v) = ids
        .iter()
        .map(|id| review_follow_up(&conn, slug, id))
        .find(|v| !v.is_null())
    {
        return v;
    }
    ids.iter()
        .map(|id| match pipeline_base(&conn, slug, id) {
            Value::Null => crate::review_check::head_base(&conn, slug, id),
            v => v,
        })
        .find(|v| !v.is_null())
        .unwrap_or(Value::Null)
}

/// The base of a pipeline fix job (`pipeline:<slug>`) whose newest
/// failure was a pull request's push: `{"base": HEAD, "base_sha": SHA}`,
/// the pull request's head branch at the red commit, so the clone starts
/// on the code that is red instead of the default branch, which does not
/// hold it (TASK-179: the fix job for PR #320 started from main, where
/// the failing test did not exist). Null for a push of the default branch
/// and for any other job.
pub(crate) fn pipeline_base(conn: &rusqlite::Connection, slug: &str, job_id: &str) -> Value {
    let row = crate::util::query_one(
        conn,
        "SELECT detail FROM events WHERE subject = ? AND action = 'pipeline.failed' AND json_valid(detail)
         AND json_extract(detail, '$.job') = ? ORDER BY seq DESC LIMIT 1",
        &[&slug, &job_id],
    )
    .ok()
    .flatten();
    let Some(row) = row else {
        return Value::Null;
    };
    let d: Value = serde_json::from_str(&row.str("detail")).unwrap_or(Value::Null);
    let text = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or_default();
    let number = d.get("number").and_then(Value::as_i64).unwrap_or(0);
    if number <= 0 || text("pr_head").is_empty() {
        return Value::Null;
    }
    serde_json::json!({"base": text("pr_head"), "base_sha": text("sha"), "number": number})
}

/// The base of the job a reviewer's `changes` verdict queued
/// (`review.changes` with `follow_up`, "Address the review of PR #N"):
/// `{"base": HEAD, "base_sha": SHA, "number": N, "review_branch":
/// "review/pr-N"}` while the pull request is still open, so its clone
/// starts on the head and holds `review/pr-N` beside it - a worker on a
/// hand with no store or credentials cannot run `hive review checkout N`.
/// Null otherwise.
fn review_follow_up(conn: &rusqlite::Connection, slug: &str, job_id: &str) -> Value {
    let row = crate::util::query_one(
        conn,
        "SELECT detail FROM events WHERE subject = ? AND action = 'review.changes' AND json_valid(detail)
         AND json_extract(detail, '$.follow_up') = ? ORDER BY seq DESC LIMIT 1",
        &[&slug, &job_id],
    )
    .ok()
    .flatten();
    let Some(row) = row else {
        return Value::Null;
    };
    let d: Value = serde_json::from_str(&row.str("detail")).unwrap_or(Value::Null);
    let number = d.get("number").and_then(Value::as_i64).unwrap_or(0);
    if number <= 0 {
        return Value::Null;
    }
    match crate::review::pr_state(conn, slug, number) {
        Some((pr, action)) if crate::review::still_open(&action) && !pr.head.is_empty() => {
            serde_json::json!({
                "base": pr.head,
                "base_sha": pr.sha,
                "number": number,
                "review_branch": crate::review::review_branch(number),
            })
        }
        _ => Value::Null,
    }
}

/// Whether the checkout holds commit `sha`.
fn has_commit(root: &str, sha: &str) -> bool {
    sha.chars().all(|c| c.is_ascii_hexdigit())
        && crate::util::git(root, &["cat-file", "-e", &format!("{sha}^{{commit}}")]).ok()
}

/// The commit `r` names in the checkout; empty when none.
fn rev_of(root: &str, r: &str) -> String {
    crate::util::git(root, &["rev-parse", "--verify", "--quiet", r])
        .stdout
        .trim()
        .to_string()
}

/// Every remote-tracking ref of the checkout.
fn remote_refs(root: &str) -> Vec<String> {
    crate::util::git(
        root,
        &["for-each-ref", "--format=%(refname)", "refs/remotes"],
    )
    .stdout
    .lines()
    .map(str::to_string)
    .collect()
}

/// The ref of the checkout that holds branch `name`: its own branch, else
/// the upstream's as last fetched (a stacked base is fetched there and has
/// no local branch). `None` when it has neither.
fn ref_of(root: &str, remotes: &[String], name: &str) -> Option<String> {
    let own = format!("refs/heads/{name}");
    if crate::util::git(root, &["rev-parse", "--verify", "--quiet", &own]).ok() {
        return Some(own);
    }
    remotes
        .iter()
        .find(|r| {
            r.strip_prefix("refs/remotes/")
                .and_then(|rest| rest.split_once('/'))
                .is_some_and(|(_, branch)| branch == name)
        })
        .cloned()
}

#[cfg(test)]
mod tests {
    use crate::test_helpers::{new_repo, new_store, run};

    fn git(dir: &str, args: &[&str]) -> String {
        let mut argv = vec![
            "git",
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@x",
            "-c",
            "commit.gpgsign=false",
        ];
        argv.extend_from_slice(args);
        run(dir, &argv).trim().to_string()
    }

    fn event(s: &hive_store::Store, action: &str, detail: serde_json::Value) {
        let c = s.conn().unwrap();
        crate::util::event_at(&c, &s.now(), "daemon", action, "proj", detail);
    }

    /// A reviewer's `changes` verdict queues "Address the review of PR #N",
    /// whose brief works on `review/pr-N` after `hive review checkout N`. A
    /// worker on a hand with no store or credentials cannot run that, and
    /// once `review.changes` is the pull request's newest state the head was
    /// not carried either: the clone held the default branch alone. Its
    /// clone now starts on the head and carries `review/pr-N` at the same
    /// commit; a merged pull request carries nothing.
    #[test]
    fn review_follow_up_carries_the_head() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = new_store();
        let (_proj, root) = new_repo(&s);
        let head = "hive/worker/job-a";
        git(&root, &["checkout", "-q", "-b", head, "main"]);
        std::fs::write(std::path::Path::new(&root).join("pr.txt"), "pr\n").unwrap();
        git(&root, &["add", "pr.txt"]);
        git(&root, &["commit", "-q", "-m", "pr work"]);
        let sha = git(&root, &["rev-parse", "HEAD"]);
        git(&root, &["checkout", "-q", "main"]);
        event(
            &s,
            "land.pr",
            serde_json::json!({"project": "proj", "kind": "job", "job": "job-a", "number": 7,
                "url": "https://github.com/o/r/pull/7", "head": head, "base": "main",
                "to": sha, "opened": true, "title": "t"}),
        );
        let (fix, _) = crate::jobs::add_job(
            &s,
            "proj".into(),
            "improve".into(),
            "Address the review of PR #7: t".into(),
            "b".into(),
            1,
            0,
            "pr-fix:proj:7".into(),
            "daemon".into(),
            true,
        )
        .unwrap();
        let fix = fix.str("id");
        event(
            &s,
            "review.changes",
            serde_json::json!({"project": "proj", "number": 7,
                "url": "https://github.com/o/r/pull/7", "note": "fix it", "follow_up": fix}),
        );

        let plan = super::plan_for_job(&s, "proj", &fix, &root, "main");
        assert_eq!(
            plan.branches,
            vec![
                (head.to_string(), sha.clone()),
                ("review/pr-7".to_string(), sha.clone()),
            ],
            "{plan:?}"
        );
        assert_eq!(plan.start, head);

        // A clone of the default branch alone, its origin removed as a
        // hand's is, gets both branches and starts on the head.
        let clone = std::path::Path::new(&s.home).join("clone-review-7");
        let clone = clone.display().to_string();
        git(".", &["clone", "-q", "-b", "main", &root, &clone]);
        git(&clone, &["remote", "remove", "origin"]);
        let (made, failed) = hive_hand_core::local::fetch_branches(&clone, &root, &plan.branches);
        assert_eq!(
            made,
            vec![head.to_string(), "review/pr-7".to_string()],
            "{failed:?}"
        );
        git(&clone, &["checkout", "-q", &plan.start]);
        assert_eq!(git(&clone, &["rev-parse", "HEAD"]), sha);
        assert_eq!(git(&clone, &["rev-parse", "refs/heads/review/pr-7"]), sha);

        // A later verdict that leaves the pull request open changes nothing.
        event(
            &s,
            "review.owner",
            serde_json::json!({"project": "proj", "number": 7, "note": "yours"}),
        );
        let owners = super::plan_for_job(&s, "proj", &fix, &root, "main");
        assert_eq!(owners.branches, plan.branches);
        assert_eq!(owners.start, head);

        // Once the pull request is merged nothing is carried.
        event(
            &s,
            "land.merged",
            serde_json::json!({"project": "proj", "number": 7}),
        );
        let gone = super::plan_for_job(&s, "proj", &fix, &root, "main");
        assert!(gone.is_empty(), "{gone:?}");
    }
}
