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
//! tell whether it is still wanted: the owner is asked once for that branch
//! at that commit (`land.stale`) whether to keep or delete it
//! ([`ask_once`]). The daemon acts on the pick itself ([`answer`],
//! `land.stale-answered`), because no worker can: a job works in a clone and
//! never reaches the checkout. Until TASK-479 the owner was told in a
//! finding, the lead made a question of it, and the job its pick queued
//! ended blocked, so the question came back.
//!
//! A branch is deleted only on the owner's own pick, only at the commit the
//! question named, only while nothing else holds it, and only once its
//! commits are saved under `<HIVE_HOME>/patches/<project>/` ([`delete`]).
//! Whatever stands in the way keeps the branch, and the owner is told once.
//! Nothing here touches a branch on a remote.

use std::path::Path;

use super::*;

/// Merge-tree reads a pass makes for branches that are not in the default
/// branch's history: each can take a while on a large repository, and a
/// branch read and not landed is read again next pass.
const TREE_READS_PER_PASS: usize = 10;

/// The event that says the owner was asked about a done task's branch that
/// is not on the default branch, once per job and commit; `question` is the
/// post. One without a `question` is from before TASK-479, when the owner
/// was only told (`post`, a finding).
pub(super) const STALE_ACTION: &str = "land.stale";

/// The event that says the pick on that question was acted on; its subject
/// is the question's post id.
pub(super) const STALE_ANSWERED: &str = "land.stale-answered";

/// The `coalesce_kind` of the question.
pub(super) const STALE_ASK: &str = "stale-branch";
/// The answers of that question.
pub(super) const STALE_KEEP: &str = "Keep the branch";
pub(super) const STALE_DELETE: &str = "Delete the branch";

/// One pass: marks landed every done job's branch the default branch holds
/// already, and asks the owner once about a done task's branch it does not.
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
                if let Some(line) = ask_once(s, &slug, &task, &job, &sha, &def, now) {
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

/// Asks the owner, once for this job at this commit, whether to keep or
/// delete a done task's step branch that is not on the default branch. A
/// store that only told the owner before (`land.stale` with no question)
/// asks once too: those picks reached nobody who could act on them. Returns
/// the log line when asked.
fn ask_once(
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
    let asked = crate::util::query_one(
        &conn,
        "SELECT 1 AS x FROM posts WHERE project = ?1 AND kind = 'question' AND json_valid(extra) \
           AND json_extract(extra, '$.coalesce_kind') = ?2 AND json_extract(extra, '$.job') = ?3 AND json_extract(extra, '$.sha') = ?4 \
         UNION ALL \
         SELECT 1 AS x FROM events WHERE subject = ?1 AND action = ?5 AND json_valid(detail) \
           AND json_extract(detail, '$.job') = ?3 AND json_extract(detail, '$.sha') = ?4 \
           AND COALESCE(json_extract(detail, '$.question'), '') <> '' LIMIT 1",
        &[&slug, &STALE_ASK, &id, &sha, &STALE_ACTION],
    );
    // A store that cannot say whether it asked is no reason to ask twice.
    if !matches!(asked, Ok(None)) {
        return None;
    }
    let told = crate::util::query_rows(
        &conn,
        "SELECT DISTINCT json_extract(detail, '$.post') AS post FROM events WHERE subject = ? AND action = ? AND json_valid(detail) \
           AND json_extract(detail, '$.job') = ? AND COALESCE(json_extract(detail, '$.post'), '') <> ''",
        &[&slug, &STALE_ACTION, &id],
    )
    .unwrap_or_default();
    drop(conn);
    let short = crate::recipe::short(sha, 12);
    let title = job.str("title");
    let days = s.setting_int("daemon.sweep_keep_days").max(1);
    let body = format!(
        "{task} is done, but the branch `{branch}` of its step {id} ({title}) was never merged. It stands at commit {short}, that commit is not on {def}, and no pull request carries it. \
Hive does not deliver the steps of a finished task, so the branch stays in your checkout until you decide. If the work is still wanted, keep the branch and reopen {task}.\n\n\
Hard stop: deletion\n\
Option: {STALE_KEEP} - nothing changes, and you are not asked about this commit again\n\
Option: {STALE_DELETE} - its commits are saved as a patch first, kept for {days} days; a copy on the remote is not touched\n\
Recommended: {STALE_KEEP} - it costs nothing, and only you know whether the work is still wanted\n"
    );
    let mut extra = BTreeMap::new();
    extra.insert(
        "coalesce_key".to_string(),
        json!(format!("{slug}\0{STALE_ASK}\0{id}\0{sha}")),
    );
    extra.insert("coalesce_kind".to_string(), json!(STALE_ASK));
    extra.insert("job".to_string(), json!(id));
    extra.insert("branch".to_string(), json!(branch));
    extra.insert("sha".to_string(), json!(sha));
    extra.insert("task".to_string(), json!(task));
    let post = match crate::board::create_post(
        s,
        now.to_string(),
        crate::board::PostOpts {
            kind: "question".into(),
            project: slug.to_string(),
            area: "delivery".into(),
            // A thread for each commit asked about: an answer on one
            // settles no other.
            thread: format!("{id}-{short}"),
            summary: crate::util::trunc(
                &format!(
                    "{} keep or delete {branch}? {task} is done and this work never reached {def}",
                    hive_store::LEFTOVER_BRANCH_SUMMARY
                ),
                230,
            ),
            body,
            for_owner: true,
            agent: crate::board::actor_agent(s, ACTOR.to_string()),
            date: now.to_string(),
            extra,
            ..Default::default()
        },
    ) {
        Ok(p) => p.str("id"),
        Err(e) => {
            // Nothing is recorded, so the next pass asks.
            eprintln!(
                "delivery: job {id}: the owner could not be asked about branch {branch}: {}",
                crate::run::err_message(&e)
            );
            return None;
        }
    };
    event(
        s,
        now,
        STALE_ACTION,
        slug,
        json!({"project": slug, "task": task, "job": id, "branch": branch, "sha": sha, "post": post, "question": post}),
    );
    // The finding of the days before, and a question about an earlier
    // commit of this branch, are this question now.
    for old in told.iter().map(|r| r.str("post")).filter(|p| *p != post) {
        let open = s
            .conn()
            .is_ok_and(|c| crate::lead::owner_ask_is_open(&c, &old));
        if open {
            close(
                s,
                slug,
                &old,
                &format!("{id}-{short}-was"),
                &format!("Branch {branch} is asked about in {post} now"),
                now,
            );
        }
    }
    Some(format!(
        "job pr {slug} {id}: {task} is done and {branch} at {short} is not on {def}; asked the owner to keep or delete it ({post})"
    ))
}

/// Answers the daemon's own post `on` with why nothing is left to decide on
/// it, on `thread` of the delivery area.
fn close(s: &hive_store::Store, slug: &str, on: &str, thread: &str, why: &str, now: &str) {
    let _ = crate::board::create_post(
        s,
        now.to_string(),
        crate::board::PostOpts {
            kind: "answer".into(),
            project: slug.to_string(),
            area: "delivery".into(),
            thread: thread.to_string(),
            summary: crate::util::trunc(why, 230),
            body: format!("{why}. Nothing is left to decide on {on}.\n"),
            on: on.to_string(),
            agent: crate::board::actor_agent(s, ACTOR.to_string()),
            date: now.to_string(),
            ..Default::default()
        },
    );
}

/// What became of one pick.
struct Outcome {
    /// `kept` (picked so), `refused` (a delete that was not carried out),
    /// `deleted`, or `gone` (somebody deleted it first).
    outcome: &'static str,
    why: String,
    /// The files the commits were saved in.
    patch: String,
    bundle: String,
}

impl Outcome {
    fn new(outcome: &'static str, why: impl Into<String>) -> Self {
        Self {
            outcome,
            why: why.into(),
            patch: String::new(),
            bundle: String::new(),
        }
    }
}

/// The step branch one question is about.
struct Asked<'a> {
    slug: &'a str,
    root: &'a str,
    job: String,
    branch: String,
    sha: String,
}

/// Acts, once each, on the picks under [`ask_once`]'s questions of
/// `project`: "keep" leaves the branch, "delete" by the owner deletes it
/// ([`delete`]), and a delete picked by anybody else leaves it. Then closes
/// the questions still open whose job let the branch go some other way (it
/// merged, or it landed by hand). Returns the log lines.
pub(super) fn answer(s: &hive_store::Store, project: &Row, now: &str) -> Vec<String> {
    let slug = project.str("slug");
    let root = project.str("path");
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    let picked = crate::util::query_rows(
        &conn,
        "SELECT p.id AS post, json_extract(p.extra, '$.job') AS job, json_extract(p.extra, '$.branch') AS branch, \
           json_extract(p.extra, '$.sha') AS sha, json_extract(p.extra, '$.task') AS task, d.answer AS answer, d.decided_by AS decided_by \
         FROM posts p JOIN decisions d ON d.post_id = p.id \
         WHERE p.project = ? AND p.kind = 'question' AND json_valid(p.extra) \
         AND json_extract(p.extra, '$.coalesce_kind') = ? \
         AND NOT EXISTS (SELECT 1 FROM events e WHERE e.action = ? AND e.subject = p.id) \
         ORDER BY p.date, p.id",
        &[&slug, &STALE_ASK, &STALE_ANSWERED],
    )
    .unwrap_or_default();
    let settled = crate::util::query_rows(
        &conn,
        "SELECT p.id AS post, p.thread AS thread, json_extract(p.extra, '$.branch') AS branch \
         FROM posts p JOIN jobs j ON j.id = json_extract(p.extra, '$.job') \
         WHERE p.project = ? AND p.kind = 'question' AND json_valid(p.extra) \
         AND json_extract(p.extra, '$.coalesce_kind') = ? AND j.branch <> json_extract(p.extra, '$.branch') \
         AND NOT EXISTS (SELECT 1 FROM decisions d WHERE d.post_id = p.id) \
         AND NOT EXISTS (SELECT 1 FROM posts a WHERE a.on_post = p.id AND a.kind = 'answer') \
         ORDER BY p.date, p.id",
        &[&slug, &STALE_ASK],
    )
    .unwrap_or_default();
    drop(conn);
    for r in settled {
        close(
            s,
            &slug,
            &r.str("post"),
            &r.str("thread"),
            &format!("Branch {} is no longer waiting", r.str("branch")),
            now,
        );
    }
    let mut lines = Vec::new();
    for r in picked {
        let (post, by) = (r.str("post"), r.str("decided_by"));
        let asked = Asked {
            slug: &slug,
            root: &root,
            job: r.str("job"),
            branch: r.str("branch"),
            sha: r.str("sha"),
        };
        let done = if r.str("answer") != STALE_DELETE {
            Outcome::new("kept", format!("the answer was \"{}\"", r.str("answer")))
        } else if by != hive_store::HUMAN_AGENT {
            Outcome::new(
                "refused",
                format!("{by} picked it, and only you can have a branch deleted"),
            )
        } else {
            match delete(s, project, &asked) {
                Some(done) => done,
                // Git or the store could not be read: the next pass looks
                // again, and nothing is said on a guess.
                None => continue,
            }
        };
        if !record(s, &asked, &post, &by, &done, now) {
            continue;
        }
        tell(s, &r.str("task"), &asked, &done);
        lines.push(format!(
            "job pr {slug} {}: leftover branch {} {}: {} ({post})",
            asked.job, asked.branch, done.outcome, done.why
        ));
    }
    lines
}

/// Writes what became of the pick. A job whose branch is gone lets go of its
/// name in the same transaction, so nothing reads it as a finished job whose
/// branch is missing. False when the store could not be written: the pick is
/// then read again, and a branch deleted already reads as gone.
fn record(
    s: &hive_store::Store,
    asked: &Asked,
    post: &str,
    by: &str,
    done: &Outcome,
    now: &str,
) -> bool {
    let write = || -> anyhow::Result<()> {
        let mut conn = s.conn()?;
        let tx = conn.transaction()?;
        if matches!(done.outcome, "deleted" | "gone") {
            tx.execute(
                "UPDATE jobs SET branch = '' WHERE project = ? AND status = 'done' AND branch = ?",
                rusqlite::params![asked.slug, asked.branch],
            )?;
        }
        let mut detail = json!({
            "project": asked.slug, "job": asked.job, "branch": asked.branch, "sha": asked.sha,
            "outcome": done.outcome, "why": done.why, "decided_by": by,
        });
        for (key, file) in [("patch", &done.patch), ("bundle", &done.bundle)] {
            if !file.is_empty() {
                detail[key] = json!(file);
            }
        }
        crate::util::event_at(&*tx, now, ACTOR, STALE_ANSWERED, post, detail);
        tx.commit()?;
        Ok(())
    };
    match write() {
        Ok(()) => true,
        Err(e) => {
            eprintln!(
                "delivery: job {}: the pick on {post} could not be recorded: {e}",
                asked.job
            );
            false
        }
    }
}

/// Tells the owner on the task what became of a pick to delete; a branch
/// kept as they picked needs no word. The lead is not woken for it: there is
/// nothing to decide, and a finding for the owner is what it used to make
/// the next question of.
fn tell(s: &hive_store::Store, task: &str, asked: &Asked, done: &Outcome) {
    let (branch, why) = (&asked.branch, &done.why);
    let body = match done.outcome {
        "deleted" => format!("Branch {branch} is deleted: {why}."),
        "gone" => format!("Branch {branch} is gone: {why}."),
        "refused" => format!(
            "Branch {branch} was not deleted: {why}. It stays as it is, and this pick is not tried again."
        ),
        _ => return,
    };
    match hive_tasks::send_message(s, asked.slug, task, ACTOR, &body) {
        Ok(m) => {
            let lead = crate::lead::lead_name(asked.slug.to_string());
            let _ = hive_tasks::mark_read(s, &[m.id], &lead);
        }
        Err(e) => eprintln!("delivery: job {}: {body} Not told: {e}", asked.job),
    }
}

/// Deletes the branch of `asked` from the checkout on the owner's pick, once
/// nothing holds it and its commits are saved. `None` when git or the store
/// could not say how things stand.
fn delete(s: &hive_store::Store, project: &Row, asked: &Asked) -> Option<Outcome> {
    let Asked {
        root, branch, sha, ..
    } = asked;
    let refused = |why: String| Some(Outcome::new("refused", why));
    let full = format!("refs/heads/{branch}");
    let at = crate::util::git_timeout(
        root,
        Duration::from_secs(10),
        &["rev-parse", "--verify", "--quiet", &full],
    );
    if !at.ok() {
        // Exit 1 is git's "no such ref"; anything else says nothing of it.
        return (at.err.is_none() && at.code == 1).then(|| {
            Outcome::new(
                "gone",
                "it was no longer in the checkout when Hive came to it",
            )
        });
    }
    let tip = at.stdout.trim();
    if tip != *sha {
        return refused(format!(
            "it moved from {} to {} after you were asked",
            crate::recipe::short(sha, 12),
            crate::recipe::short(tip, 12)
        ));
    }
    match held(s, asked)? {
        why if !why.is_empty() => return refused(why),
        _ => {}
    }
    match checked_out(root, branch) {
        Ok(None) => {}
        Ok(Some(why)) | Err(why) => return refused(why),
    }
    let def = crate::baseline::default_branch(project.clone());
    let up = crate::forge::upstream_of(root, &def);
    let tips = default_tips(root, &def, up.as_ref());
    let Some((_, base)) = tips.first() else {
        return refused(format!("git could not read {def} to save its commits"));
    };
    if *branch == def {
        return refused("it is the default branch".into());
    }
    let (patch, bundle) = match save(&s.home, asked, base) {
        Ok(files) => files,
        Err(why) => return refused(format!("its commits could not be saved first ({why})")),
    };
    // Git compares the commit and deletes in one step: a push onto the
    // branch since the read above keeps it.
    let del = crate::util::git_timeout(
        root,
        Duration::from_secs(30),
        &["update-ref", "--no-deref", "-d", &full, sha],
    );
    if !del.ok() {
        return refused(format!("git would not delete it ({})", said(&del)));
    }
    let files = [patch.as_str(), bundle.as_str()]
        .into_iter()
        .filter(|f| !f.is_empty())
        .collect::<Vec<_>>()
        .join(" and ");
    Some(Outcome {
        outcome: "deleted",
        why: format!("its commits are saved in {files}"),
        patch,
        bundle,
    })
}

/// Why a pull request, a job or the task still needs the branch, empty when
/// nothing does. `None` when the store could not be read.
fn held(s: &hive_store::Store, asked: &Asked) -> Option<String> {
    let Asked {
        slug, job, branch, ..
    } = asked;
    let conn = s.conn().ok()?;
    let row = crate::util::query_one(
        &conn,
        "SELECT * FROM jobs WHERE id = ? AND project = ?",
        &[job, slug],
    )
    .ok()?;
    let Some(row) = row.filter(|r| r.str("branch") == *branch) else {
        return Some(format!("job {job} no longer waits with it"));
    };
    let carried = open_pr_for_job(&conn, slug, job).ok()?.or_else(|| {
        open_prs(&conn, slug)
            .into_iter()
            .find(|pr| field_of(pr, "head") == *branch || field_of(pr, "base") == *branch)
    });
    if let Some(pr) = carried {
        return Some(format!("pull request #{} is open on it", number_of(&pr)));
    }
    if let Some(n) = owed_to(&conn, slug, &row) {
        return Some(format!("pull request #{n} still waits for it"));
    }
    // Every job naming the branch, this one among them: at work, or
    // finished for a task that will still deliver it.
    let jobs = crate::util::query_rows(
        &conn,
        "SELECT id, status, source, EXISTS (SELECT 1 FROM runs r WHERE r.job_id = jobs.id AND r.status = 'running') AS running \
         FROM jobs WHERE project = ? AND branch = ? AND (status IN ('queued', 'leased', 'waiting', 'blocked', 'done') \
           OR EXISTS (SELECT 1 FROM runs r WHERE r.job_id = jobs.id AND r.status = 'running'))",
        &[slug, branch],
    )
    .ok()?;
    for j in jobs {
        let (id, status) = (j.str("id"), j.str("status"));
        if j.int("running") != 0 {
            return Some(format!("job {id} is at work on it"));
        }
        if status != "done" {
            return Some(format!("job {id} ({status}) needs it"));
        }
        let source = j.str("source");
        let Some(task) = hive_store::task_source_id(&source) else {
            return Some(format!("job {id} still delivers it"));
        };
        let state = crate::util::query_one(
            &conn,
            "SELECT status FROM tasks WHERE id = ?",
            &[&task.to_string()],
        )
        .ok()?
        .map(|t| t.str("status"))
        .unwrap_or_default();
        if !matches!(state.as_str(), "done" | "cancelled") {
            return Some(format!("{task} is open again and may still deliver it"));
        }
    }
    Some(String::new())
}

/// Where the branch is checked out, or being rebased or bisected; `Err` when
/// a worktree could not be read. A worktree whose folder is gone still
/// counts while git lists it as on the branch: it may sit on a disk that is
/// not mounted.
fn checked_out(root: &str, branch: &str) -> Result<Option<String>, String> {
    let list = crate::util::git_timeout(
        root,
        Duration::from_secs(30),
        &["worktree", "list", "--porcelain"],
    );
    if !list.ok() {
        return Err(format!(
            "git could not list the worktrees ({})",
            said(&list)
        ));
    }
    for wt in hive_hand_core::worktree::parse_worktrees(&list.stdout) {
        if wt.bare {
            continue;
        }
        if wt.branch == branch {
            return Ok(Some(format!("it is checked out in {}", wt.path)));
        }
        if !Path::new(&wt.path).is_dir() {
            continue;
        }
        let dir = crate::util::git_timeout(
            &wt.path,
            Duration::from_secs(10),
            &["rev-parse", "--absolute-git-dir"],
        );
        if !dir.ok() || dir.stdout.trim().is_empty() {
            return Err(format!(
                "git could not read the worktree at {} ({})",
                wt.path,
                said(&dir)
            ));
        }
        match crate::forge::under_way(Path::new(dir.stdout.trim()), branch, false) {
            Ok(None) => {}
            Ok(Some(what)) => {
                return Ok(Some(format!("a {what} of it is under way in {}", wt.path)));
            }
            Err(why) => {
                return Err(format!(
                    "the worktree at {} could not be read ({why})",
                    wt.path
                ));
            }
        }
    }
    Ok(None)
}

/// Saves the commits of `asked` that `base` has not got under
/// `<home>/patches/<project>/`: a patch, and a bundle as well when the range
/// holds a merge, which a patch leaves out. Returns the two files, empty for
/// the one not needed. Git writes the patch itself, so a file that is not
/// UTF-8 comes through as it is.
fn save(home: &str, asked: &Asked, base: &str) -> Result<(String, String), String> {
    let Asked {
        slug,
        root,
        branch,
        sha,
        ..
    } = asked;
    let range = format!("{base}..{sha}");
    let count = |merges: &str| -> Result<usize, String> {
        let out = crate::util::git_timeout(
            root,
            Duration::from_secs(60),
            &["rev-list", "--count", merges, &range],
        );
        match out.stdout.trim().parse() {
            Ok(n) if out.ok() => Ok(n),
            _ => Err(said(&out)),
        }
    };
    let (plain, merges) = (count("--no-merges")?, count("--merges")?);
    if plain + merges == 0 {
        return Err("all of them are on the default branch already".into());
    }
    let folder = Path::new(home).join("patches").join(slug);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let name = format!(
        "{}-{}",
        branch.replace('/', "__"),
        crate::recipe::short(sha, 12)
    );
    let write = |ext: &str, args: &[&str]| -> Result<String, String> {
        let file = folder.join(format!("{name}.{ext}")).display().to_string();
        let args: Vec<String> = args.iter().map(|a| a.replace("{file}", &file)).collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = crate::util::git_timeout(root, Duration::from_secs(120), &args);
        let failed = if !out.ok() {
            said(&out)
        } else if std::fs::metadata(&file).map_or(0, |m| m.len()) == 0 {
            format!("git wrote no {ext}")
        } else {
            return Ok(file);
        };
        let _ = std::fs::remove_file(&file);
        Err(failed)
    };
    let mut patch = String::new();
    let mut bundle = String::new();
    if plain > 0 {
        patch = write(
            "patch",
            &[
                "format-patch",
                "--always",
                "--binary",
                "--full-index",
                "--no-ext-diff",
                "--no-color",
                "--output={file}",
                &range,
            ],
        )?;
    }
    if merges > 0 {
        bundle = write(
            "bundle",
            &[
                "bundle",
                "create",
                "--quiet",
                "{file}",
                &format!("refs/heads/{branch}"),
                &format!("^{base}"),
            ],
        )?;
    }
    Ok((patch, bundle))
}

/// Git's own words for a call that failed, short and with secrets removed.
fn said(failed: &crate::util::GitResult) -> String {
    hive_cred::redact(
        &crate::run::squeeze(&crate::land::git_failure_result(failed), 160),
        &[],
    )
}
