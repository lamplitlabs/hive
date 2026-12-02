//! Finished work whose commits are on the default branch already is
//! landed, not held (TASK-202).
//!
//! A done job keeps its branch until a landing clears it, and the Sessions
//! list reads a done step with a branch as one waiting to land. When the
//! branch reached the default branch some other way - merged by hand into
//! another task's branch whose pull request merged (TASK-158 into
//! TASK-144's on 27 November), a stack whose top merged first, a squash -
//! nothing cleared it: the delivery tried to open a pull request for it,
//! the forge answered "No commits between", and the hold that wrote stood
//! for days as a "Merge conflict" the owner was to settle, on a task that
//! was done.
//!
//! Each pass, before the delivery, every done job's branch that no open
//! pull request carries is read against the default branch (the
//! upstream's as last fetched, and the checkout's own): one that is in its
//! history, or whose merge would leave its tree as it is
//! (`landed::lands_nothing`), is marked landed - its branch cleared and a
//! `land.merged` naming the job with `landed: "already in <branch>"`. The
//! same is done when the forge answers a pull request onto the default
//! branch with "No commits between" ([`forge_says_landed`]).
//!
//! The fix of a pull request still open is not read: its branch is owed to
//! that pull request (`owed_to`), where a merge that leaves the default
//! branch as it is is what lets the pull request be closed as landed.
//!
//! The `land.merged` names the job (`job`, `jobs`) and not its task: the
//! task's pull request is another, and a task-level `land.merged` would
//! read as the task's pull request merged.
//!
//! A done task's step whose branch is not on the default branch is never
//! delivered (the delivery leaves done tasks alone) and nothing here can
//! tell whether it is still wanted: the owner is told once, plainly, for
//! that branch at that commit (`land.stale`).

use super::*;

/// Merge-tree reads a pass makes for branches that are not in the default
/// branch's history: each can take a while on a large repository, and a
/// branch read and not landed is read again next pass.
const TREE_READS_PER_PASS: usize = 10;

/// The event that says the owner was told of a done task's branch that is
/// not on the default branch, once per branch and commit.
pub(super) const STALE_ACTION: &str = "land.stale";

/// One pass: marks landed every done job's branch the default branch holds
/// already, and tells the owner once of a done task's branch it does not.
/// Returns the log lines.
pub(super) fn sweep(s: &hive_store::Store, project: &Row, now: &str) -> Vec<String> {
    let slug = project.str("slug");
    let root = project.str("path");
    if root.is_empty() {
        return Vec::new();
    }
    let def = crate::baseline::default_branch(project.clone());
    let up = crate::forge::upstream_of(&root, &def);
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    let pending = crate::land::pending_landings(&conn, &slug);
    drop(conn);
    if pending.is_empty() {
        return Vec::new();
    }
    let tips = default_tips(&root, &def, up.as_ref());
    if tips.is_empty() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut tree_reads = 0usize;
    for job in pending {
        if matches!(job.str("kind").as_str(), "experiment" | "review") {
            continue;
        }
        let id = job.str("id");
        let branch = job.str("branch");
        if branch.ends_with(crate::land::REFUSED_SUFFIX) {
            continue;
        }
        let sha = rev(&root, &format!("refs/heads/{branch}"));
        if sha.is_empty() {
            // A branch gone from the checkout is the delivery's to say.
            continue;
        }
        let Ok(conn) = s.conn() else { break };
        // Carried by a pull request still open: the pull request settles it
        // (merged, or closed as landed by `landed.rs`).
        match open_pr_for_job(&conn, &slug, &id) {
            Ok(None) => {}
            _ => continue,
        }
        // A fix goes onto the pull request it fixes while that one is open
        // (`deliver_fix`), whatever its tree. One that merged the default
        // branch in and found the pull request's change there already
        // merges to nothing, and the pull request needs that head all the
        // same: with it the pull request merges cleanly and is closed as
        // landed (`landed.rs`). Cleared here on 1 December, the fix of #389
        // never reached it: the pull request stood under its changes
        // verdict and TASK-215 waited for a fix that could not come.
        if owed_to(&conn, &slug, &job).is_some() {
            continue;
        }
        let task = hive_store::task_source_id(&job.str("source"))
            .map(str::to_string)
            .unwrap_or_default();
        let task_status = if task.is_empty() {
            String::new()
        } else {
            crate::util::query_one(&conn, "SELECT status FROM tasks WHERE id = ?", &[&task])
                .ok()
                .flatten()
                .map(|r| r.str("status"))
                .unwrap_or_default()
        };
        drop(conn);
        let mut landed_in = tips
            .iter()
            .find(|(_, tip)| is_ancestor(&root, &sha, tip))
            .cloned();
        if landed_in.is_none() && tree_reads < TREE_READS_PER_PASS {
            tree_reads += 1;
            let (name, tip) = &tips[0];
            if landed::lands_nothing(&root, tip, &sha) {
                landed_in = Some((name.clone(), tip.clone()));
            }
        }
        match landed_in {
            Some((name, tip)) => {
                if let Some(line) =
                    mark_landed(s, &slug, &job, &sha, &name, &tip, "already in", now)
                {
                    lines.push(line);
                }
            }
            None if task_status == "done" => {
                if let Some(line) = tell_owner_once(s, &slug, &task, &job, &sha, &def, now) {
                    lines.push(line);
                }
            }
            None => {}
        }
    }
    lines
}

/// The default branch's tips to read work against, as (name, sha): the
/// upstream's as last fetched first, then the checkout's own when it is
/// another commit.
fn default_tips(root: &str, def: &str, up: Option<&Upstream>) -> Vec<(String, String)> {
    let mut tips: Vec<(String, String)> = Vec::new();
    if let Some(up) = up {
        let sha = rev(root, &up.upstream_ref);
        if !sha.is_empty() {
            tips.push((up.name(), sha));
        }
    }
    let local = rev(root, &format!("refs/heads/{def}"));
    if !local.is_empty() && !tips.iter().any(|(_, t)| *t == local) {
        tips.push((def.to_string(), local));
    }
    tips
}

/// Whether the forge's answer to a pull request is that its head holds
/// nothing the default branch `def` has not: "No commits between main and
/// hive/w/a". A base other than the default branch (a stacked pull
/// request's head) says the work is carried below, not landed.
pub(super) fn forge_says_landed(note: &str, def: &str) -> bool {
    !def.is_empty()
        && note.starts_with("nothing to open a pull request for")
        && note.contains(&format!("No commits between {def} and "))
}

/// Marks the done jobs of `branches` (job id, branch) landed because the
/// forge says the default branch holds them already. Returns the log line
/// tail naming them, empty when none was marked.
pub(super) fn forge_landed(
    s: &hive_store::Store,
    project: &Row,
    up: &Upstream,
    branches: &[(String, String)],
    now: &str,
) -> Vec<String> {
    let slug = project.str("slug");
    let root = project.str("path");
    let base_sha = rev(&root, &up.upstream_ref);
    let mut lines = Vec::new();
    for (id, branch) in branches {
        let Ok(conn) = s.conn() else { break };
        let job = crate::util::query_one(
            &conn,
            "SELECT * FROM jobs WHERE id = ? AND project = ? AND status = 'done' AND branch = ?",
            &[id, &slug, branch],
        )
        .ok()
        .flatten();
        drop(conn);
        let Some(job) = job else { continue };
        let sha = rev(&root, &format!("refs/heads/{branch}"));
        if let Some(line) = mark_landed(
            s,
            &slug,
            &job,
            &sha,
            &up.name(),
            &base_sha,
            "the forge finds no commits beyond",
            now,
        ) {
            lines.push(line);
        }
    }
    lines
}

/// Clears the done job's branch and records `land.merged` for it, in one
/// transaction, when the branch is still the one read. Returns the log
/// line, None when the job moved on meanwhile.
#[allow(clippy::too_many_arguments)]
fn mark_landed(
    s: &hive_store::Store,
    slug: &str,
    job: &Row,
    sha: &str,
    base: &str,
    base_sha: &str,
    how: &str,
    now: &str,
) -> Option<String> {
    let id = job.str("id");
    let branch = job.str("branch");
    let mut conn = s.conn().ok()?;
    let tx = conn.transaction().ok()?;
    let changed = tx
        .execute(
            "UPDATE jobs SET branch = '' WHERE id = ? AND project = ? AND status = 'done' AND branch = ?",
            rusqlite::params![id, slug, branch],
        )
        .unwrap_or(0);
    if changed == 0 {
        return None;
    }
    let landed = format!("{how} {base}");
    crate::util::event_at(
        &*tx,
        now,
        ACTOR,
        "land.merged",
        slug,
        json!({
            "project": slug, "kind": "job", "job": id, "jobs": [id], "head": branch,
            "to": sha, "base": base, "base_sha": base_sha, "landed": landed,
        }),
    );
    tx.commit().ok()?;
    Some(format!(
        "job pr {slug} {id}: {branch} at {} is landed: {landed} at {}; branch cleared",
        crate::recipe::short(sha, 12),
        crate::recipe::short(base_sha, 12)
    ))
}

/// Tells the owner, once for this branch at this commit, that a done task
/// has a step whose branch is not on the default branch and that nothing
/// will deliver it. Returns the log line when told.
fn tell_owner_once(
    s: &hive_store::Store,
    slug: &str,
    task: &str,
    job: &Row,
    sha: &str,
    def: &str,
    now: &str,
) -> Option<String> {
    let id = job.str("id");
    let branch = job.str("branch");
    let conn = s.conn().ok()?;
    let told = crate::util::query_one(
        &conn,
        "SELECT 1 AS x FROM events WHERE subject = ? AND action = ? AND json_valid(detail)
         AND json_extract(detail, '$.job') = ? AND json_extract(detail, '$.sha') = ? LIMIT 1",
        &[&slug, &STALE_ACTION, &id, &sha],
    );
    // A store that cannot say whether it told is no reason to tell twice.
    if !matches!(told, Ok(None)) {
        return None;
    }
    drop(conn);
    let short = crate::recipe::short(sha, 12);
    let summary = format!(
        "{task} is done, but step {id}'s branch {branch} ({short}) is not on {def} and no pull request carries it"
    );
    let body = format!(
        "{summary}.\n\nHive does not deliver the steps of a finished task, so this work stays where it is. \
         If it is still wanted, reopen {task} and its next pass delivers it; if not, delete the branch {branch}.\n"
    );
    let post = crate::board::create_post(
        s,
        now.to_string(),
        crate::board::PostOpts {
            kind: "finding".into(),
            project: slug.to_string(),
            area: "runner".into(),
            thread: "delivery".into(),
            summary: crate::util::trunc(&summary, 236),
            body,
            for_owner: true,
            agent: crate::board::actor_agent(s, ACTOR.to_string()),
            date: now.to_string(),
            ..Default::default()
        },
    )
    .map(|p| p.str("id"))
    .unwrap_or_default();
    event(
        s,
        now,
        STALE_ACTION,
        slug,
        json!({"project": slug, "task": task, "job": id, "branch": branch, "sha": sha, "post": post}),
    );
    Some(format!(
        "job pr {slug} {id}: {task} is done and {branch} at {short} is not on {def}; owner told"
    ))
}
