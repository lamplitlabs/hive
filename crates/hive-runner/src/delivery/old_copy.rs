//! A job branch an old copy on the upstream blocks (TASK-266).
//!
//! A job branch cut from a default branch whose history was rewritten
//! afterwards is rebuilt on the new history before it is delivered
//! (TASK-255). When a try before the rewrite pushed the branch and failed
//! after the push, the upstream still holds the branch as it was then: a
//! copy on the old history, which the rebuilt branch is not built on. A
//! try after a failed one never pushes over commits the local branch has
//! not got (`first_push_lease`), so the rebuild was held with "which the
//! branch here is not built on ... take those commits into B, or delete B
//! on origin", a note only a log carried, and the owner was left to type
//! git commands. Nine finished jobs sat so on 2026-12-12.
//!
//! What the copy carries decides, by patch (`git rev-list --cherry-pick`):
//!
//! - nothing that is not on the default branch already, on the old history
//!   Hive kept (`refs/hive/backup/<def>/`, the job's run base), or in the
//!   rebuilt branch: the copy is the same work. The rebuilt branch goes out
//!   under a new name (`B-r1`, or the next one free), with its own pull
//!   request; nothing is pushed over the copy, which the sweep of
//!   delivered branches leaves to whoever owns it.
//! - a patch found nowhere else, on a copy that shares no commit with the
//!   upstream's default branch: the owner is asked once, with three
//!   answers - deliver the rebuilt branch under a new name, drop the job's
//!   work, leave it - and the pick is acted on by the next pass.
//! - a patch found nowhere else on the upstream's own history: somebody
//!   pushed onto the branch, and the hold stands as before until the work
//!   takes those commits in.
//!
//! A hold written with the refusal before this existed names no outcome
//! (`old_copy`): it lapses once, so the job is tried again and settled by
//! the rules above.

use super::*;

/// The `coalesce_kind` of the owner question about an old copy.
pub(crate) const OLD_COPY_ASK: &str = "old-remote-copy";

/// The event that says a job's work is settled without a pull request:
/// `outcome` is `dropped` (the owner's pick) or `overtaken` (a security
/// update whose alerts a later merged pull request closed).
pub(crate) const SETTLED: &str = "land.settled";

/// How the refusal to push over a copy on the upstream reads.
const NOT_BUILT_ON: &str = "which the branch here is not built on";

/// The answers of the owner question.
const RENAME: &str = "Deliver it renamed";
const DROP: &str = "Drop this job's work";
const LEAVE: &str = "Leave it";

/// The highest `-rN` tried for a new name.
const MAX_RENAMES: u32 = 9;

/// Whether a delivery's note is the refusal to push over a copy on the
/// upstream the local branch is not built on.
pub(super) fn refused(note: &str) -> bool {
    note.contains(NOT_BUILT_ON)
}

/// Whether a job's hold for an old copy (`refused`) still stands at `now`.
/// One from before the copy was weighed names no outcome and lapses, once:
/// the try it lets through writes one that does. A question to the owner
/// stands until it is answered, a copy git could not read for the wait of
/// a failed try, any other outcome until the work changes. Holds of other
/// work (a task's, an experiment's, a conversation's) stand as before.
pub(super) fn hold_stands(
    q: &(impl crate::util::Querier + ?Sized),
    hold: &Value,
    at: &str,
    now: &str,
) -> bool {
    match field(hold, "old_copy") {
        "" => {
            !(refused(field(hold, "note"))
                && !field(hold, "job").is_empty()
                && hold.get("experiment").is_none()
                && hold.get("task").is_none())
        }
        "asked" => answer_of(q, field(hold, "asked")).is_none(),
        "unread" => {
            crate::failure::recover_due(at.to_string(), forge_tries(hold) - 1).as_str() > now
        }
        _ => true,
    }
}

/// The owner's pick on question `post`, None while it is not answered (or
/// the store cannot say).
fn answer_of(q: &(impl crate::util::Querier + ?Sized), post: &str) -> Option<String> {
    if post.is_empty() {
        return None;
    }
    crate::util::query_one(
        q,
        "SELECT answer FROM decisions WHERE post_id = ?",
        &[&post],
    )
    .ok()
    .flatten()
    .map(|r| r.str("answer"))
}

/// The newest question about job `job`'s old copy, as (post id, answer
/// when picked).
fn question_of(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    job: &str,
) -> Option<(String, Option<String>)> {
    let row = crate::util::query_one(
        q,
        "SELECT p.id FROM posts p WHERE p.project = ? AND p.kind = 'question' \
         AND json_valid(p.extra) AND json_extract(p.extra, '$.job') = ? AND json_extract(p.extra, '$.coalesce_kind') = ? \
         ORDER BY p.date DESC, p.id DESC LIMIT 1",
        &[&slug, &job, &OLD_COPY_ASK],
    )
    .ok()
    .flatten()?;
    let id = row.str("id");
    let answer = answer_of(q, &id);
    Some((id, answer))
}

/// What the copy on the upstream holds beside the rebuilt branch.
struct Copy {
    /// It shares a commit with the upstream's default branch.
    shared: bool,
    /// Its commits whose patch is found nowhere else: not on the default
    /// branch, not on the old history Hive kept, not in the rebuilt branch.
    unique: Vec<String>,
}

/// The commits of the history before the default branch `def` was
/// rewritten that Hive knows: the tips it kept under
/// `refs/hive/backup/<def>/` and the job's last run base.
fn old_history(s: &hive_store::Store, root: &str, def: &str, job: &str) -> Vec<String> {
    let git = |args: &[&str]| crate::util::git_timeout(root, Duration::from_secs(30), args);
    let mut refs: Vec<String> = git(&[
        "for-each-ref",
        "--format=%(objectname)",
        &format!("refs/hive/backup/{def}/"),
    ])
    .stdout
    .lines()
    .map(str::trim)
    .filter(|l| !l.is_empty())
    .map(str::to_string)
    .collect();
    let base = crate::experiment::run_base(s, &crate::experiment::last_run_id(s, job.to_string()));
    let base = rev(root, &format!("{}^{{commit}}", base.trim()));
    if !base.trim().is_empty() && !refs.contains(&base) {
        refs.push(base);
    }
    refs
}

/// The commits `git rev-list` prints for `args`, `Err` when git failed.
fn rev_list(root: &str, args: &[&str]) -> Result<Vec<String>, String> {
    let mut argv = vec!["rev-list"];
    argv.extend_from_slice(args);
    let out = crate::util::git_timeout(root, Duration::from_secs(120), &argv);
    if !out.ok() {
        return Err(git_said(&out).replace(REPEAT_UNREAD, ""));
    }
    Ok(out
        .stdout
        .lines()
        .map(|l| l.trim().trim_start_matches(['+', '=']).to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

/// Weighs the copy at `there` against the rebuilt branch at `sha`.
fn weigh(
    s: &hive_store::Store,
    root: &str,
    def: &str,
    up: &Upstream,
    job: &str,
    there: &str,
    sha: &str,
) -> Result<Copy, String> {
    let shared = crate::util::git_timeout(
        root,
        Duration::from_secs(60),
        &["merge-base", there, &up.upstream_ref],
    );
    // Exit 1 with nothing said is git's "no common ancestor".
    let shared = if !shared.stdout.trim().is_empty() {
        true
    } else if shared.err.is_none() && shared.code == 1 {
        false
    } else {
        return Err(git_said(&shared).replace(REPEAT_UNREAD, ""));
    };
    let old = old_history(s, root, def, job);
    let local_def = format!("refs/heads/{def}");
    // The copy's own commits: on none of the histories the work came from.
    let mut args: Vec<&str> = vec![
        "--no-merges",
        "--full-history",
        there,
        "--not",
        &up.upstream_ref,
        &local_def,
        sha,
    ];
    args.extend(old.iter().map(String::as_str));
    args.extend(WITH_CHANGES);
    let mut unique = rev_list(root, &args)?;
    if unique.is_empty() {
        return Ok(Copy { shared, unique });
    }
    // Of those, the ones whose patch the rebuilt branch has not got, and
    // the ones whose patch the upstream's default branch has not got.
    for left in [sha, up.upstream_ref.as_str()] {
        let range = format!("{left}...{there}");
        let mut args: Vec<&str> = vec!["--cherry-pick", "--right-only", "--no-merges", &range];
        if !old.is_empty() {
            args.push("--not");
            args.extend(old.iter().map(String::as_str));
        }
        let missing = rev_list(root, &args)?;
        unique.retain(|c| missing.contains(c));
    }
    Ok(Copy { shared, unique })
}

/// A name for the rebuilt branch the upstream has free: `B-r1`, or the
/// next one; one that holds nothing but the rebuild's own commits (a try
/// before this one pushed it) is the rebuild's still.
fn free_name(
    s: &hive_store::Store,
    root: &str,
    up: &Upstream,
    branch: &str,
    sha: &str,
) -> Result<String, String> {
    for n in 1..=MAX_RENAMES {
        let name = format!("{branch}-r{n}");
        let there = fetch_head(s, root, up, &name)?;
        if there.is_empty() || there == sha || is_ancestor(root, &there, sha) {
            return Ok(name);
        }
    }
    Err(format!(
        "{branch}-r1 to {branch}-r{MAX_RENAMES} on {} all hold other commits, so the rebuilt {branch} has no free name to go out under",
        up.remote
    ))
}

/// Settles a job whose delivery `note` refused to push over the copy of
/// its branch on the upstream (`refused`): delivers it under a new name,
/// asks the owner once, acts on the owner's pick, or holds it as before.
/// `key` is the work's hold key, `sha` the rebuilt branch's tip. Returns
/// the pass's lines.
#[allow(clippy::too_many_arguments)]
pub(super) fn settle(
    s: &hive_store::Store,
    project: &Row,
    up: &Upstream,
    job: &Row,
    sha: &str,
    top: Option<&Value>,
    key: &str,
    note: &str,
    now: &str,
) -> Vec<String> {
    let slug = project.str("slug");
    let root = project.str("path");
    let def = crate::baseline::default_branch(project.clone());
    let id = job.str("id");
    let branch = job.str("branch");
    let held = |outcome: Value, why: &str| -> String {
        let mut detail = json!({"job": id, "work": key});
        if let Value::Object(more) = outcome {
            for (k, v) in more {
                detail[k] = v;
            }
        }
        // A copy that could not be read is read again after the wait of a
        // failed try, growing with the tries in a row (`hold_stands`).
        if field(&detail, "old_copy") == "unread" {
            let before = s.conn().ok().and_then(|conn| {
                let (action, last) = last_event(&conn, &slug, "job", &id, true).ok().flatten()?;
                (action == "land.pr-held" && field(&last, "old_copy") == "unread")
                    .then(|| forge_tries(&last))
            });
            detail["tries"] = json!(before.unwrap_or(0).saturating_add(1));
        }
        hold(s, now, &slug, detail, why);
        format!("job pr {slug} {id}: held: {why}")
    };
    let there = match fetch_head(s, &root, up, &branch) {
        Ok(there) if !there.is_empty() => there,
        // Gone since the refusal: the next try pushes it under its name.
        Ok(_) => return vec![held(json!({"old_copy": "unread"}), note)],
        Err(why) => return vec![held(json!({}), &why)],
    };
    let short = crate::recipe::short(&there, 12);
    let copy = match weigh(s, &root, &def, up, &id, &there, sha) {
        Ok(copy) => copy,
        Err(why) => {
            return vec![held(
                json!({"old_copy": "unread"}),
                &format!("{note} (what {short} holds could not be read: {why})"),
            )];
        }
    };
    let rename = |why: &str| -> Vec<String> {
        let head = match free_name(s, &root, up, &branch, sha) {
            Ok(head) => head,
            Err(fault) => return vec![held(json!({"old_copy": "unread"}), &fault)],
        };
        match deliver_job(s, project, up, job, sha, Next::Open, top, Some(&head), now) {
            Ok(d) => vec![format!(
                "{} (delivered as {head}: {why}; {branch} on {} is left as it is)",
                d.line, up.remote
            )],
            Err(fault) => vec![held(json!({}), &fault)],
        }
    };
    if copy.unique.is_empty() {
        return rename(&format!(
            "{branch} on {} at {short} carries no patch the rebuilt branch or {} has not got",
            up.remote,
            up.name()
        ));
    }
    if copy.shared {
        return vec![held(json!({"old_copy": "shared"}), note)];
    }
    let waits = |post: &str| {
        format!(
            "{branch} waits for the owner on {post}: {}'s old copy at {short}, on the history before {} was rewritten, carries {} found nowhere else",
            up.remote,
            up.name(),
            patches(copy.unique.len())
        )
    };
    let Ok(conn) = s.conn() else {
        return vec![held(json!({"old_copy": "unread"}), note)];
    };
    let asked = question_of(&conn, &slug, &id);
    drop(conn);
    match asked {
        Some((post, Some(answer))) if answer == RENAME => {
            rename(&format!("the owner picked it on {post}"))
        }
        Some((post, Some(answer))) if answer == DROP => {
            drop_work(s, &slug, &id, &branch, &there, &post, up, now)
        }
        Some((post, Some(_))) => vec![held(
            json!({"old_copy": "left", "asked": post}),
            &format!(
                "{branch} is left as it is on the owner's word ({post}): {}'s old copy at {short} carries {} found nowhere else; the job waits until its branch changes",
                up.remote,
                patches(copy.unique.len())
            ),
        )],
        Some((post, None)) => vec![held(
            json!({"old_copy": "asked", "asked": post}),
            &waits(&post),
        )],
        None => match ask(s, &root, &slug, &def, up, job, &there, &copy.unique, now) {
            Ok(post) => vec![held(
                json!({"old_copy": "asked", "asked": post}),
                &waits(&post),
            )],
            Err(why) => vec![held(
                json!({"old_copy": "unread"}),
                &format!("{note} (the owner could not be asked: {why})"),
            )],
        },
    }
}

/// The owner's pick to drop the job's work: the job lets its branch go,
/// with a `land.settled` event, and nothing is delivered. The branch stays
/// in the checkout and on the upstream as it is.
#[allow(clippy::too_many_arguments)]
fn drop_work(
    s: &hive_store::Store,
    slug: &str,
    id: &str,
    branch: &str,
    there: &str,
    post: &str,
    up: &Upstream,
    now: &str,
) -> Vec<String> {
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    crate::util::exec1(&conn, "UPDATE jobs SET branch = '' WHERE id = ?", &[&id]);
    crate::util::event_at(
        &conn,
        now,
        ACTOR,
        SETTLED,
        slug,
        json!({"project": slug, "job": id, "branch": branch, "outcome": "dropped",
            "post": post, "remote_copy": there}),
    );
    vec![format!(
        "job pr {slug} {id}: dropped on the owner's word ({post}): nothing is delivered; {branch} stays in the checkout and on {} as it is",
        up.remote
    )]
}

fn patches(n: usize) -> String {
    if n == 1 {
        "1 patch".into()
    } else {
        format!("{n} patches")
    }
}

/// Asks the owner once what becomes of a job whose old copy on the
/// upstream carries patches found nowhere else; the question's id.
#[allow(clippy::too_many_arguments)]
fn ask(
    s: &hive_store::Store,
    root: &str,
    slug: &str,
    def: &str,
    up: &Upstream,
    job: &Row,
    there: &str,
    unique: &[String],
    now: &str,
) -> anyhow::Result<String> {
    let id = job.str("id");
    let branch = job.str("branch");
    let remote = &up.remote;
    let name = up.name();
    let shown: Vec<&str> = unique.iter().take(10).map(String::as_str).collect();
    let mut argv = vec!["log", "--no-walk=unsorted", "--format=- %h %s"];
    argv.extend_from_slice(&shown);
    let mut listed = crate::util::git_timeout(root, Duration::from_secs(30), &argv)
        .stdout
        .trim_end()
        .to_string();
    if unique.len() > shown.len() {
        listed.push_str(&format!("\n- and {} more", unique.len() - shown.len()));
    }
    let title = job.str("title");
    let body = format!(
        "Job {id} ({title}) is finished, but its branch `{branch}` cannot be delivered as it stands. {name} was rewritten after the job began and Hive rebuilt the branch on it; {remote} still holds `{branch}` as an earlier try pushed it, at {}, on the old history, and that copy carries {} found nowhere else - not on {def}, not in the rebuilt branch:\n\n{listed}\n\nHive does not push over them.\n\n\
Option: {RENAME} - Hive pushes the rebuilt branch as `{branch}-r1` (or the next name free) and opens its pull request; the copy on {remote} stays as it is\n\
Option: {DROP} - nothing is delivered; the job lets its branch go, and the copy on {remote} stays as it is\n\
Option: {LEAVE} - nothing changes; the job stays held until its branch changes\n\
Recommended: {RENAME} - the job's work reaches review, and nothing on {remote} is lost\n",
        crate::recipe::short(there, 12),
        patches(unique.len()),
    );
    // Posted as the daemon's other owner questions are, but keyed by the
    // job itself: their key folds digits away, and two jobs' questions
    // that read alike but for their ids would fold into one.
    let mut extra = std::collections::BTreeMap::new();
    extra.insert(
        "coalesce_key".to_string(),
        json!(format!("{slug}\0{OLD_COPY_ASK}\0{id}")),
    );
    extra.insert("coalesce_kind".to_string(), json!(OLD_COPY_ASK));
    extra.insert("job".to_string(), json!(id));
    let post = crate::board::create_post(
        s,
        now.to_string(),
        crate::board::PostOpts {
            kind: "question".into(),
            project: slug.to_string(),
            area: "delivery".into(),
            thread: id.clone(),
            summary: crate::util::trunc(
                &format!(
                    "Deliver job {id} under a new name? {remote}'s old copy of {branch} carries {} found nowhere else",
                    patches(unique.len())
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
    )?;
    Ok(post.str("id"))
}

/// Settles a finished job whose work another change made needless - a
/// security update whose alerts a later merged pull request closed - as
/// overtaken: the job lets its branch go, with a `land.settled` event
/// naming `why`, so no pass tries to deliver it again and nothing covers
/// alerts with it. A question about its old copy still open is answered
/// with the same words. Returns the line saying so; empty when the store
/// could not be written.
pub(crate) fn settle_overtaken(
    s: &hive_store::Store,
    slug: &str,
    job: &Row,
    why: &str,
    now: &str,
) -> String {
    let Ok(conn) = s.conn() else {
        return String::new();
    };
    let id = job.str("id");
    let branch = job.str("branch");
    if conn
        .execute(
            "UPDATE jobs SET branch = '' WHERE id = ?1 AND branch = ?2",
            rusqlite::params![id, branch],
        )
        .unwrap_or(0)
        == 0
    {
        return String::new();
    }
    crate::util::event_at(
        &conn,
        now,
        ACTOR,
        SETTLED,
        slug,
        json!({"project": slug, "job": id, "branch": branch, "outcome": "overtaken", "why": why}),
    );
    let open = crate::util::query_rows(
        &conn,
        "SELECT q.id, q.area, q.thread FROM posts q WHERE q.project = ? AND q.kind = 'question' \
         AND json_valid(q.extra) AND json_extract(q.extra, '$.job') = ? AND json_extract(q.extra, '$.coalesce_kind') = ? \
         AND NOT EXISTS (SELECT 1 FROM decisions d WHERE d.post_id = q.id) \
         AND NOT EXISTS (SELECT 1 FROM posts a WHERE a.on_post = q.id AND a.kind = 'answer')",
        &[&slug, &id, &OLD_COPY_ASK],
    )
    .unwrap_or_default();
    drop(conn);
    for q in open {
        let _ = crate::board::create_post(
            s,
            now.to_string(),
            crate::board::PostOpts {
                kind: "answer".into(),
                project: slug.to_string(),
                area: q.str("area"),
                thread: q.str("thread"),
                summary: crate::util::trunc(
                    &format!("Job {id} is settled as overtaken; nothing to decide"),
                    230,
                ),
                body: format!(
                    "Job {id} is settled as overtaken: {why}. Its branch {branch} is not delivered, so there is nothing left to decide here.\n"
                ),
                on: q.str("id"),
                agent: crate::board::actor_agent(s, ACTOR.to_string()),
                date: now.to_string(),
                ..Default::default()
            },
        );
    }
    format!("job {id} of {slug} settled as overtaken: {why}; {branch} is not delivered")
}
