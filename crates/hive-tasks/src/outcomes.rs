//! Execution, delivery and acceptance are different facts. Keep the work queue's
//! lifecycle separate: a finished worker must not cause a lead to plan it again.
//! Only a current, independently checked delivery can be called verified.
use crate::{
    Task,
    history::{self, Link},
};
use anyhow::{Result, ensure};
use hive_store::Store;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

const MAX_REPAIRS: i64 = 2;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Outcome {
    pub id: String,
    pub session: String,
    pub project: String,
    pub title: String,
    pub request: String,
    pub state: String,
    pub note: String,
    pub at: String,
    pub job: String,
    pub revision: i64,
    pub checks: Vec<String>,
    pub evidence: Vec<String>,
    pub can_resume: bool,
    /// The owner can end it as it stands ([`finish`]).
    pub can_finish: bool,
    pub url: String,
    pub sha: String,
    pub reviewer: String,
    pub number: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub task: String,
    pub request: String,
    pub checks: Vec<String>,
    pub sha: String,
    pub url: String,
    pub revision: i64,
    pub attempt: i64,
    pub kind: String,
    pub feedback: String,
    pub job: String,
}

#[derive(Default)]
struct Record {
    revision: i64,
    checks: Vec<String>,
    phase: String,
    target: String,
    attempt: i64,
    job: String,
    evidence: Vec<String>,
    note: String,
    at: String,
}

fn records(conn: &Connection, project: &str) -> Result<HashMap<String, Record>> {
    let mut q=conn.prepare("SELECT task_id,revision,checks,phase,target,attempt,job,evidence,note,at FROM task_outcomes o JOIN tasks t ON t.id=o.task_id WHERE ?1='' OR t.project=?1")?;
    let rows = q.query_map([project], |r| {
        Ok((
            r.get::<_, String>(0)?,
            Record {
                revision: r.get(1)?,
                checks: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(),
                phase: r.get(3)?,
                target: r.get(4)?,
                attempt: r.get(5)?,
                job: r.get(6)?,
                evidence: serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default(),
                note: r.get(8)?,
                at: r.get(9)?,
            },
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn requirements(t: &Task, saved: Vec<String>) -> Vec<String> {
    if !saved.is_empty() {
        return saved;
    }
    let proof = crate::proof::proof_items(&t.brief);
    if proof.is_empty() {
        vec![if t.brief.trim().is_empty() {
            t.title.clone()
        } else {
            t.brief.clone()
        }]
    } else {
        proof.into_iter().map(|p| p.text).collect()
    }
}

fn validated(items: &[String]) -> Result<String> {
    ensure!(
        (1..=64).contains(&items.len()),
        "Give between one and 64 checks."
    );
    let items: Vec<_> = items.iter().map(|s| s.trim()).collect();
    ensure!(
        items.iter().all(|s| !s.is_empty() && s.len() <= 4096),
        "Each check needs text and may be at most 4096 bytes."
    );
    Ok(serde_json::to_string(&items)?)
}

/// A later plan can refine the agent's draft, never the owner's corrections.
pub fn plan(s: &Store, id: &str, items: &[String]) -> Result<()> {
    let text = validated(items)?;
    s.conn()?.execute("INSERT INTO task_outcomes(task_id,checks,at) VALUES(?1,?2,?3)
        ON CONFLICT(task_id) DO UPDATE SET checks=?2,revision=revision+1,phase='pending',target='',job='',attempt=0,evidence='[]',note='',at=?3
        WHERE owner_edit=0 AND checks<>?2",params![id,text,s.now()])?;
    Ok(())
}

pub fn checks(s: &Store, id: &str) -> Result<Vec<String>> {
    let (t, _) = crate::get(s, id)?;
    let text = s
        .conn()?
        .query_row(
            "SELECT checks FROM task_outcomes WHERE task_id=?",
            [id],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    Ok(requirements(
        &t,
        serde_json::from_str(text.as_deref().unwrap_or("[]"))?,
    ))
}

/// Reserve merged board work for the checker, not the lead. A second pass
/// (including restart) must not create a second task or reset an active job.
pub fn after_merge(s: &Store, id: &str, actor: &str) -> Result<()> {
    let (task, _) = crate::get(s, id)?;
    if matches!(task.status.as_str(), "cancelled" | "done") {
        return Ok(());
    }
    s.conn()?.execute("INSERT INTO task_outcomes(task_id,awaiting,at) VALUES(?,1,?) ON CONFLICT(task_id) DO UPDATE SET awaiting=1",params![id,s.now()])?;
    if task.status != "review" {
        crate::set_status(s, id, "review", actor)?;
    }
    Ok(())
}

pub fn awaiting_check(s: &Store, id: &str) -> Result<bool> {
    Ok(s.conn()?.query_row("SELECT EXISTS(SELECT 1 FROM task_outcomes WHERE task_id=? AND awaiting=1 AND phase NOT IN ('verified','finished'))",[id],|r|r.get(0))?)
}

/// The phases of a check Hive still moves by itself. `blocked` and `partial`
/// ended without a verdict it can act on, `verified` and `finished` (the
/// owner's own word, [`finish`]) are over.
const HIVES_PHASES: &str = "'pending','verify','repair','landing'";

/// The one rule for "Hive is checking this merged task": the ids of the
/// tasks (of `project`, or of every project for "") that stand in `review`
/// only because their change merged and its independent check is still
/// Hive's to run ([`after_merge`]). None of them waits on the owner.
///
/// A check that ended `blocked` or `partial`, one the outcome view offers
/// to resume, and one whose repair's pull request was closed unmerged or
/// waits for the owner are not here: nobody but the owner moves those. Nor
/// is a session's task while its session is open: there `review` says the
/// session asked something.
pub fn checking(conn: &Connection, project: &str) -> Result<HashSet<String>> {
    let tasks = conn
        .prepare(&format!(
            "SELECT {} {} JOIN task_outcomes o ON o.task_id=t.id
             WHERE (?1='' OR t.project=?1) AND t.status='review' AND o.awaiting=1
               AND o.phase IN ({HIVES_PHASES})
               AND ({} OR EXISTS(SELECT 1 FROM conversations c WHERE c.task_id=t.id AND c.status='closed'))",
            crate::tasks::TASK_COLS,
            crate::tasks::TASK_FROM,
            hive_store::not_session_task("t.origin"),
        ))?
        .query_map([project], crate::tasks::scan_task)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if tasks.is_empty() {
        return Ok(HashSet::new());
    }
    let mut records = records(conn, project)?;
    let mut by_project: HashMap<String, Vec<Task>> = HashMap::new();
    for t in tasks {
        by_project.entry(t.project.clone()).or_default().push(t);
    }
    let mut out = HashSet::new();
    for (project, tasks) in by_project {
        let histories = history::read(
            conn,
            &project,
            tasks.iter().map(|t| (t.id.as_str(), t.origin.as_str())),
        )?;
        for t in tasks {
            let link = histories
                .get(&t.id)
                .map(|events| history::link(events.as_slice()))
                .unwrap_or_default();
            let record = records.remove(&t.id).unwrap_or_default();
            let id = t.id.clone();
            // The repair's own pull request can need the owner too.
            let owners =
                link.state == "closed" || crate::OWNER_PR_STATES.contains(&link.state.as_str());
            if !owners && !derive(t, link, record).0.can_resume {
                out.insert(id);
            }
        }
    }
    Ok(out)
}

pub(crate) fn pending_delivery(s: &Store, t: &Task) -> Result<bool> {
    if awaiting_check(s, &t.id)? {
        return Ok(true);
    }
    let Some(link) = history::links(s, &t.project)?.remove(&t.id) else {
        return Ok(false);
    };
    let r = records(&*s.conn()?, &t.project)?
        .remove(&t.id)
        .unwrap_or_default();
    let state = derive(t.clone(), link, r).0.state;
    Ok(!matches!(state.as_str(), "verified" | "finished"))
}

fn target(number: i64, sha: &str, url: &str) -> String {
    format!("{number}:{sha}:{url}")
}

fn derive(t: Task, l: Link, r: Record) -> (Outcome, Option<Run>) {
    let mut o = Outcome {
        id: t.id.clone(),
        session: hive_store::origin_session(&t.origin)
            .unwrap_or_default()
            .into(),
        project: t.project.clone(),
        title: t.title.clone(),
        request: t.brief.clone(),
        at: t.updated_at.clone().max(l.at).max(r.at),
        number: l.number,
        url: l.url,
        sha: l.sha,
        reviewer: l.reviewer,
        checks: requirements(&t, r.checks),
        revision: r.revision,
        ..Default::default()
    };
    let mut run = None;
    let tracked = r.revision > 0;
    // A pull request finished before its merge commit was recorded is the same
    // change once the commit is there.
    let current = r.target == target(o.number, &o.sha, &o.url)
        || (r.phase == "finished"
            && o.number > 0
            && r.target.starts_with(&format!("{}::", o.number)));
    let mut note = l.note;
    let (state, default) = match l.state.as_str() {
        _ if t.status == "cancelled" => ("cancelled", "Cancelled. No more checks will run."),
        // The owner's word holds for the change they saw. Written in again,
        // the request works on; a newer change is checked like any other.
        merged
            if r.phase == "finished" && current && (t.status == "done" || merged == "merged") =>
        {
            o.can_resume = merged == "merged" && !o.sha.is_empty();
            o.evidence = r.evidence;
            note.clear();
            ("finished", "You finished this without a check.")
        }
        "needs_owner" | "held_for_owner" | "review_failed" => {
            ("needs_you", "Open the review to decide how to continue.")
        }
        "held" | "closed" => (
            "blocked",
            "Delivery stopped. Open the original request to continue.",
        ),
        "changes_requested" => (
            "working",
            "The reviewer requested changes. Hive follows the repair.",
        ),
        "merge_waiting" => ("review", "Approved. Waiting for checks or the merge."),
        "merged" if !tracked => {
            o.can_resume = true;
            (
                "unknown",
                "Merged before tracking began. Run an independent check to verify this request.",
            )
        }
        "merged" if o.sha.is_empty() => (
            "blocked",
            "Waiting for the merge commit. Hive will check it when the commit is recorded.",
        ),
        "merged"
            if !r.target.is_empty()
                && !current
                && !matches!(r.phase.as_str(), "landing" | "finished") =>
        {
            o.can_resume = true;
            (
                "blocked",
                "A different change landed. Check the new version before accepting it.",
            )
        }
        "merged" => {
            note = r.note.clone();
            o.job = r.job.clone();
            o.evidence = r.evidence;
            match r.phase.as_str() {
                "verified"
                    if current
                        && o.evidence.len() == o.checks.len()
                        && o.evidence.iter().all(|x| !x.trim().is_empty()) =>
                {
                    ("verified", "Every check passed on the delivered change.")
                }
                "blocked" | "partial" => {
                    o.can_resume = true;
                    (
                        if r.phase == "blocked" {
                            "blocked"
                        } else {
                            "partial"
                        },
                        "Open the original request or retry the check.",
                    )
                }
                "landing" if current => {
                    ("review", "Repair committed. Waiting for its pull request.")
                }
                phase => {
                    let repair = phase == "repair";
                    if phase == "landing" {
                        o.job.clear();
                        o.evidence.clear();
                        note.clear();
                    }
                    run = Some(Run {
                        task: o.id.clone(),
                        request: o.request.clone(),
                        checks: o.checks.clone(),
                        sha: o.sha.clone(),
                        url: o.url.clone(),
                        revision: o.revision,
                        attempt: r.attempt,
                        kind: if repair { "repair" } else { "verify" }.into(),
                        feedback: r.note,
                        job: o.job.clone(),
                    });
                    if repair {
                        note = format!(
                            "Hive is repairing unmet checks ({} of {MAX_REPAIRS}). {note}",
                            r.attempt
                        );
                        ("partial", "")
                    } else {
                        (
                            "verifying",
                            "Hive will independently check the merged change.",
                        )
                    }
                }
            }
        }
        "" if t.status == "done" && r.phase == "answer" => {
            o.checks.clear();
            (
                "answered",
                "Session ended without a code change. Open the request to read the answer.",
            )
        }
        "" if t.status == "review" && !o.session.is_empty() && r.phase == "pending" => (
            "blocked",
            "No delivery recorded yet. Open the session to check the work or continue.",
        ),
        "" if t.status == "review" => ("needs_you", "Open the request to reply."),
        "" if t.status == "done" && !tracked => (
            "unknown",
            "Closed without recorded delivery. Open the original request for details.",
        ),
        "" if t.status == "done" => (
            "blocked",
            "Work stopped without recorded delivery. Open the request to continue.",
        ),
        "" => ("working", "Waiting for the work and its delivery record."),
        _ => (
            "review",
            "Waiting for review. Hive will check the result after the merge.",
        ),
    };
    // The owner can end what nobody moves any more. An open pull request that
    // waits for them is decided in its review, not here.
    let open_pr = l.state == "held" || crate::OWNER_PR_STATES.contains(&l.state.as_str());
    o.can_finish = run.is_none()
        && matches!(state, "needs_you" | "blocked" | "partial" | "unknown")
        && (t.status == "done" || (t.status == "review" && !open_pr));
    o.state = state.into();
    o.note = if note.trim().is_empty() {
        default.into()
    } else {
        note
    };
    (o, run)
}

fn read(s: &Store, project: &str, jobs_only: bool) -> Result<Vec<(Outcome, Option<Run>)>> {
    let mut records = records(&*s.conn()?, project)?;
    if jobs_only && records.is_empty() {
        return Ok(vec![]);
    }
    let tasks = crate::list(s, project, "")?;
    // A session that still stands open is finished in the session.
    let open: HashSet<String> = s
        .conn()?
        .prepare("SELECT task_id FROM conversations WHERE task_id<>'' AND status NOT IN ('closed','archived')")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut links = HashMap::new();
    let mut out = Vec::new();
    for t in tasks {
        let record = records.remove(&t.id);
        if jobs_only && (record.is_none() || t.status == "cancelled") {
            continue;
        }
        if !links.contains_key(&t.project) {
            links.insert(t.project.clone(), history::links(s, &t.project)?);
        }
        let l = links
            .get_mut(&t.project)
            .and_then(|m| m.remove(&t.id))
            .unwrap_or_default();
        let (mut o, run) = derive(t, l, record.unwrap_or_default());
        o.can_finish &= !open.contains(&o.id);
        out.push((o, run));
    }
    Ok(out)
}

pub fn list(s: &Store, project: &str) -> Result<Vec<Outcome>> {
    let mut items: Vec<_> = read(s, project, false)?
        .into_iter()
        .map(|(o, _)| o)
        .collect();
    items.sort_by(|a, b| b.at.cmp(&a.at));
    Ok(items)
}

pub fn pending(s: &Store, project: &str) -> Result<Vec<Run>> {
    Ok(read(s, project, true)?
        .into_iter()
        .filter_map(|(_, r)| r)
        .collect())
}

/// The owner ends results nobody moves any more, without a check: each
/// `(task, revision)` they were shown becomes `finished`, never `verified`.
/// One that moved on meanwhile is left alone. Returns how many were ended.
pub fn finish(s: &Store, project: &str, items: &[(String, i64)]) -> Result<usize> {
    ensure!(!items.is_empty(), "Nothing to finish.");
    let wanted: HashMap<&str, i64> = items.iter().map(|(id, r)| (id.as_str(), *r)).collect();
    let found: Vec<Outcome> = list(s, project)?
        .into_iter()
        .filter(|o| o.can_finish && wanted.get(o.id.as_str()) == Some(&o.revision))
        .collect();
    let tx = s.begin()?;
    let mut ended = 0;
    for o in found {
        let target = target(o.number, &o.sha, &o.url);
        let n = if o.revision == 0 {
            tx.execute(
                "INSERT OR IGNORE INTO task_outcomes(task_id,phase,target,at) VALUES(?,'finished',?,?)",
                params![o.id, target, s.now()],
            )?
        } else {
            tx.execute("UPDATE task_outcomes SET revision=revision+1,phase='finished',target=?,attempt=0,job='',note='',at=? WHERE task_id=? AND revision=?",params![target,s.now(),o.id,o.revision])?
        };
        if n == 0 {
            continue;
        }
        ended += 1;
        let closed = tx.execute(
            "UPDATE tasks SET status='done',updated_at=? WHERE id=? AND status='review'",
            params![s.now(), o.id],
        )?;
        if closed == 1 {
            tx.event(
                hive_store::HUMAN_AGENT,
                "task.status",
                &o.id,
                hive_store::Detail::json(
                    serde_json::json!({"project":o.project,"from":"review","to":"done"}),
                )?,
            )?;
        }
    }
    tx.commit()?;
    ensure!(ended > 0, "This request changed. Refresh and try again.");
    Ok(ended)
}

/// Edits invalidate stale verdicts. A resume is explicit opt-in even for
/// a pre-upgrade task. Both operations are scoped by the hub's project.
pub fn change(
    s: &Store,
    project: &str,
    id: &str,
    revision: i64,
    action: &str,
    items: &[String],
) -> Result<()> {
    let (t, _) = crate::get(s, id)?;
    ensure!(
        project.is_empty() || t.project == project,
        "Task is outside this project."
    );
    ensure!(t.status != "cancelled", "This task is cancelled.");
    let edit = action == "edit";
    let reopen = t.status == "done" && history::links(s, &t.project)?.contains_key(id);
    ensure!(edit || action == "resume", "Expected edit or resume.");
    let checks = if edit {
        validated(items)?
    } else {
        let o = list(s, &t.project)?
            .into_iter()
            .find(|o| o.id == id && o.can_resume)
            .ok_or_else(|| anyhow::anyhow!("No paused verification to resume."))?;
        serde_json::to_string(&o.checks)?
    };
    let tx = s.begin()?;
    let n = if revision == 0 {
        tx.execute(
            "INSERT OR IGNORE INTO task_outcomes(task_id,checks,owner_edit,at) VALUES(?,?,?,?)",
            params![id, checks, edit, s.now()],
        )?
    } else {
        tx.execute("UPDATE task_outcomes SET revision=revision+1,checks=?,owner_edit=owner_edit OR ?,phase='pending',target='',attempt=0,job='',evidence='[]',note='',at=? WHERE task_id=? AND revision=?",params![checks,edit,s.now(),id,revision])?
    };
    ensure!(n == 1, "This request changed. Refresh and try again.");
    // Correcting checks must revoke the previous completion, including on
    // a recovered task. Leave non-code answers alone until a PR exists.
    if reopen {
        tx.execute("UPDATE task_outcomes SET awaiting=1 WHERE task_id=?", [id])?;
        tx.execute(
            "UPDATE tasks SET status='review', updated_at=? WHERE id=? AND status='done'",
            params![s.now(), id],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub fn claim(s: &Store, run: &Run, job: &str) -> Result<()> {
    ensure!(
        !job.is_empty() && run.job.is_empty(),
        "Invalid outcome job."
    );
    let l = delivery(s, run)?;
    let n=s.conn()?.execute("UPDATE task_outcomes SET job=?,phase=?,target=?,at=? WHERE task_id=? AND revision=? AND attempt=? AND job='' AND phase IN ('answer','pending','repair','landing','finished')",params![job,run.kind,target(l.number,&l.sha,&l.url),s.now(),run.task,run.revision,run.attempt])?;
    if n != 1 {
        // Another poller may already have bound this same job. A different
        // job or a superseded request is still a hard failure.
        let same:bool=s.conn()?.query_row("SELECT EXISTS(SELECT 1 FROM task_outcomes WHERE task_id=? AND revision=? AND attempt=? AND job=? AND phase=? AND target=?)",params![run.task,run.revision,run.attempt,job,run.kind,target(l.number,&l.sha,&l.url)],|r|r.get(0))?;
        ensure!(same, "Stale outcome job.");
    }
    Ok(())
}

fn delivery(s: &Store, run: &Run) -> Result<Link> {
    let (t, _) = crate::get(s, &run.task)?;
    let l = history::links(s, &t.project)?
        .remove(&run.task)
        .unwrap_or_default();
    ensure!(
        t.status != "cancelled" && l.state == "merged" && l.sha == run.sha && l.url == run.url,
        "Delivery changed."
    );
    Ok(l)
}

pub fn settle(s: &Store, run: &Run, verdict: &str, evidence: &[String], note: &str) -> Result<()> {
    ensure!(!run.job.is_empty(), "No outcome job.");
    let exact = !run.checks.is_empty() && evidence.len() == run.checks.len();
    let missing = evidence.iter().any(|s| s.trim().is_empty());
    let (phase, attempt) = match (run.kind.as_str(), verdict) {
        ("verify", "verified") if exact && !missing => ("verified", run.attempt),
        ("verify", "unmet") if exact && missing && !note.trim().is_empty() => {
            if run.attempt < MAX_REPAIRS {
                ("repair", run.attempt + 1)
            } else {
                ("partial", run.attempt)
            }
        }
        ("repair", "repaired") => ("landing", run.attempt),
        (_, "blocked") if !note.trim().is_empty() => ("blocked", run.attempt),
        _ => anyhow::bail!("No complete, independent verdict for these checks."),
    };
    let l = delivery(s, run)?;
    let tx = s.begin()?;
    let n = tx.execute(
        "UPDATE task_outcomes SET phase=?1,attempt=?2,evidence=?3,note=?4,at=?5,
        repair_jobs=CASE WHEN ?1='landing' THEN json_insert(repair_jobs,'$[#]',job) ELSE repair_jobs END,
        job=CASE WHEN ?1 IN ('repair','landing') THEN '' ELSE job END
        WHERE task_id=?6 AND revision=?7 AND attempt=?8 AND job=?9 AND phase=?10 AND target=?11",
        params![
            phase,
            attempt,
            serde_json::to_string(evidence)?,
            note,
            s.now(),
            run.task,
            run.revision,
            run.attempt,
            run.job,
            run.kind,
            target(l.number, &l.sha, &l.url)
        ],
    )?;
    ensure!(
        n == 1,
        "The request or its checks changed. Discarded this verdict."
    );
    if phase == "verified" {
        let closed=tx.execute("UPDATE tasks SET status='done',updated_at=? WHERE id=? AND status='review' AND (
            (origin NOT LIKE 'session:%' AND EXISTS(SELECT 1 FROM task_outcomes WHERE task_id=tasks.id AND awaiting=1)) OR
            EXISTS (SELECT 1 FROM conversations WHERE task_id=tasks.id AND status='closed'))",params![s.now(),run.task])?;
        if closed == 1 {
            let project: String =
                tx.query_row("SELECT project FROM tasks WHERE id=?", [&run.task], |r| {
                    r.get(0)
                })?;
            tx.event("outcomes","task.status",&run.task,hive_store::Detail::json(serde_json::json!({"project":project,"from":"review","to":"done","job":run.job}))?)?;
        }
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn store() -> (tempfile::TempDir, Store, Task) {
        let home = tempfile::tempdir().unwrap();
        let s = Store::open(hive_store::Options {
            home: home.path().display().to_string(),
            create: true,
            now: "2026-12-30T14:00:00Z".into(),
            ..Default::default()
        })
        .unwrap();
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects(slug,name,path,added_at) VALUES ('demo','Demo','demo',?)",
                [s.now()],
            )
            .unwrap();
        let t = crate::new(
            &s,
            "demo",
            "Cards",
            "Proof:\n- Send a card\n- Open a card",
            0,
            "human",
        )
        .unwrap();
        (home, s, t)
    }
    fn merge(s: &Store, id: &str, n: i64) {
        hive_bus::emit(
            s,
            "reviewer",
            "land.pr",
            "demo",
            json!({"task":id,"number":n,"url":format!("pr{n}")}),
        )
        .unwrap();
        hive_bus::emit(
            s,
            "reviewer",
            "land.merged",
            "demo",
            json!({"number":n,"sha":format!("commit{n}")}),
        )
        .unwrap();
    }
    fn next(s: &Store) -> Run {
        let mut p = pending(s, "demo").unwrap();
        assert_eq!(p.len(), 1, "{p:?}");
        p.pop().unwrap()
    }
    fn state(s: &Store) -> String {
        list(s, "demo").unwrap()[0].state.clone()
    }
    #[test]
    fn ordinary_answer_does_not_start_work_but_a_new_pr_still_gets_checked() {
        let (_home, s, t) = store();
        s.conn()
            .unwrap()
            .execute(
                "UPDATE tasks SET origin='session:chat-demo',status='done' WHERE id=?",
                [&t.id],
            )
            .unwrap();
        s.conn()
            .unwrap()
            .execute(
                "UPDATE task_outcomes SET phase='answer' WHERE task_id=?",
                [&t.id],
            )
            .unwrap();
        assert_eq!(state(&s), "answered");
        assert!(pending(&s, "demo").unwrap().is_empty());
        merge(&s, &t.id, 77);
        assert_eq!(state(&s), "verifying");
        claim(&s, &next(&s), "verify-demo").unwrap();
        assert_eq!(next(&s).job, "verify-demo");
    }

    #[test]
    fn a_merged_task_is_hives_turn_until_its_check_needs_the_owner() {
        let (_home, s, t) = store();
        let checking = |project: &str| {
            super::checking(&s.conn().unwrap(), project)
                .unwrap()
                .contains(&t.id)
        };
        let phase = |p: &str| {
            s.conn()
                .unwrap()
                .execute(
                    "UPDATE task_outcomes SET phase=? WHERE task_id=?",
                    [p, t.id.as_str()],
                )
                .unwrap();
        };
        // The lead's question: no change merged, so no check is pending.
        crate::set_status(&s, &t.id, "review", "demo-lead").unwrap();
        assert!(!checking("demo"));
        merge(&s, &t.id, 1);
        after_merge(&s, &t.id, "daemon").unwrap();
        assert!(checking("demo"));
        assert!(checking(""));
        assert!(!checking("other"));
        for p in ["verify", "repair", "landing"] {
            phase(p);
            assert!(checking("demo"), "{p}");
        }
        for p in ["blocked", "partial", "verified", "answer"] {
            phase(p);
            assert!(!checking("demo"), "{p}");
        }
        // Another change merged than the one under check: the owner resumes.
        phase("pending");
        claim(&s, &next(&s), "verify-demo").unwrap();
        assert!(checking("demo"));
        merge(&s, &t.id, 2);
        assert!(!checking("demo"));
    }

    #[test]
    fn owner_corrections_override_agent_and_invalidate_old_evidence() {
        let (_home, s, t) = store();
        merge(&s, &t.id, 1);
        after_merge(&s, &t.id, "daemon").unwrap();
        assert!(awaiting_check(&s, &t.id).unwrap());
        assert!(crate::set_status(&s, &t.id, "done", "lead").is_err());
        let v = next(&s);
        assert_eq!(v.checks.len(), 2);
        claim(&s, &v, "a").unwrap();
        let old = next(&s);
        assert!(change(&s, "wrong", &t.id, 1, "edit", &["Wrong".into()]).is_err());
        change(&s, "demo", &t.id, 1, "edit", &["No names required".into()]).unwrap();
        plan(&s, &t.id, &["Other".into()]).unwrap();
        assert_eq!(checks(&s, &t.id).unwrap(), ["No names required"]);
        assert!(settle(&s, &old, "verified", &["pass".into(), "pass".into()], "").is_err());
        assert_eq!(state(&s), "verifying");
        claim(&s, &next(&s), "b").unwrap();
        assert!(settle(&s, &next(&s), "verified", &[], "").is_err());
        settle(
            &s,
            &next(&s),
            "verified",
            &["sent card without names".into()],
            "",
        )
        .unwrap();
        assert_eq!(state(&s), "verified");
        assert_eq!(crate::get(&s, &t.id).unwrap().0.status, "done");
        assert!(pending(&s, "demo").unwrap().is_empty());
    }
    #[test]
    fn open_then_merge_unmet_repair_reverify_and_bound_retries() {
        let (_home, s, t) = store();
        hive_bus::emit(
            &s,
            "daemon",
            "land.pr",
            "demo",
            json!({"task":t.id,"number":1}),
        )
        .unwrap();
        assert_eq!(state(&s), "review");
        assert!(pending(&s, "demo").unwrap().is_empty());
        merge(&s, &t.id, 1);
        for attempt in 0..=MAX_REPAIRS {
            let v = next(&s);
            assert_eq!(v.kind, "verify");
            assert_eq!(v.attempt, attempt);
            claim(&s, &v, &format!("v{attempt}")).unwrap();
            assert!(claim(&s, &v, "duplicate").is_err());
            settle(
                &s,
                &next(&s),
                "unmet",
                &["sent".into(), String::new()],
                "cannot open",
            )
            .unwrap();
            assert_eq!(state(&s), "partial");
            if attempt == MAX_REPAIRS {
                break;
            }
            let r = next(&s);
            assert_eq!(r.kind, "repair");
            let job = format!("repair{attempt}");
            claim(&s, &r, &job).unwrap();
            settle(&s, &next(&s), "repaired", &[], "fixed").unwrap();
            assert!(pending(&s, "demo").unwrap().is_empty());
            let number = attempt + 2;
            hive_bus::emit(
                &s,
                "daemon",
                "land.pr",
                "demo",
                json!({"number":number,"job":job,"url":format!("pr{number}")}),
            )
            .unwrap();
            assert_eq!(state(&s), "review");
            hive_bus::emit(
                &s,
                "daemon",
                "land.merged",
                "demo",
                json!({"number":number,"sha":format!("commit{number}")}),
            )
            .unwrap();
        }
        assert!(pending(&s, "demo").unwrap().is_empty());
        change(&s, "demo", &t.id, 1, "resume", &[]).unwrap();
        assert_eq!(next(&s).revision, 2);
    }
    #[test]
    fn historical_merges_are_read_only_and_running_work_survives_restarts() {
        let (home, s, old) = store();
        s.conn()
            .unwrap()
            .execute("DELETE FROM task_outcomes", [])
            .unwrap();
        merge(&s, &old.id, 2);
        assert_eq!(state(&s), "unknown");
        let t = crate::new(&s, "demo", "Active", "Proof:\n- Test", 0, "human").unwrap();
        merge(&s, &t.id, 3);
        claim(&s, &next(&s), "persistent").unwrap();
        drop(s);
        for _ in 0..2 {
            let s = Store::open(hive_store::Options {
                home: home.path().display().to_string(),
                ..Default::default()
            })
            .unwrap();
            assert_eq!(list(&s, "demo").unwrap().len(), 2);
            assert_eq!(next(&s).job, "persistent");
        }
    }

    fn shown(s: &Store) -> (String, i64) {
        let o = list(s, "demo").unwrap().remove(0);
        (o.id, o.revision)
    }

    #[test]
    fn the_owner_finishes_a_stopped_check_without_calling_it_verified() {
        let (_home, s, t) = store();
        merge(&s, &t.id, 8);
        after_merge(&s, &t.id, "reviewer").unwrap();
        // Hive's own check is on its way: nothing to end yet.
        assert!(!list(&s, "demo").unwrap()[0].can_finish);
        assert!(finish(&s, "demo", &[shown(&s)]).is_err());
        claim(&s, &next(&s), "verify").unwrap();
        settle(&s, &next(&s), "blocked", &[], "no browser").unwrap();
        assert_eq!(state(&s), "blocked");
        assert!(list(&s, "demo").unwrap()[0].can_finish);
        assert!(crate::set_status(&s, &t.id, "done", "human").is_err());

        let (id, revision) = shown(&s);
        assert!(
            finish(&s, "demo", &[(id.clone(), revision + 1)]).is_err(),
            "a result that moved on is left alone"
        );
        assert!(finish(&s, "other", &[(id.clone(), revision)]).is_err());
        assert_eq!(finish(&s, "demo", &[(id, revision)]).unwrap(), 1);
        let o = list(&s, "demo").unwrap().remove(0);
        assert_eq!(o.state, "finished");
        assert_eq!(o.note, "You finished this without a check.");
        assert!(!o.can_finish && o.can_resume);
        assert_eq!(crate::get(&s, &t.id).unwrap().0.status, "done");
        assert!(pending(&s, "demo").unwrap().is_empty());
        assert!(!awaiting_check(&s, &t.id).unwrap());

        // The owner can still ask for the check, and a newer change gets one.
        change(&s, "demo", &o.id, o.revision, "resume", &[]).unwrap();
        assert_eq!(next(&s).kind, "verify");
        claim(&s, &next(&s), "verify-2").unwrap();
        settle(&s, &next(&s), "blocked", &[], "no browser").unwrap();
        finish(&s, "demo", &[shown(&s)]).unwrap();
        merge(&s, &t.id, 9);
        assert_eq!(state(&s), "verifying");
        claim(&s, &next(&s), "verify-3").unwrap();
    }

    #[test]
    fn a_finish_holds_when_the_merge_commit_is_recorded_late() {
        let (_home, s, t) = store();
        let emit = |action: &str, detail| hive_bus::emit(&s, "reviewer", action, "demo", detail);
        emit("land.pr", json!({"task":t.id,"number":8,"url":"pr8"})).unwrap();
        emit("land.merged", json!({"number":8,"sha":""})).unwrap();
        after_merge(&s, &t.id, "reviewer").unwrap();
        assert_eq!(state(&s), "blocked", "no commit to check yet");
        finish(&s, "demo", &[shown(&s)]).unwrap();
        emit("land.merged", json!({"number":8,"sha":"commit8"})).unwrap();
        let o = list(&s, "demo").unwrap().remove(0);
        assert_eq!((o.state.as_str(), o.sha.as_str()), ("finished", "commit8"));
        assert!(pending(&s, "demo").unwrap().is_empty());
        merge(&s, &t.id, 9);
        assert_ne!(
            state(&s),
            "finished",
            "another change is not the one they ended"
        );
    }

    #[test]
    fn finishing_many_takes_the_old_untracked_ones_and_leaves_open_sessions() {
        let (_home, s, old) = store();
        let talk = crate::new(&s, "demo", "Talk", "ask", 0, "human").unwrap();
        let conn = s.conn().unwrap();
        conn.execute("DELETE FROM task_outcomes", []).unwrap();
        conn.execute("UPDATE tasks SET status='done'", []).unwrap();
        drop(conn);
        merge(&s, &old.id, 2);
        s.chat_create(&hive_store::Conversation {
            id: "chat-open".into(),
            status: "idle".into(),
            ..Default::default()
        })
        .unwrap();
        s.conn()
            .unwrap()
            .execute(
                "UPDATE conversations SET task_id=? WHERE id='chat-open'",
                [&talk.id],
            )
            .unwrap();
        let all = |s: &Store| {
            list(s, "demo")
                .unwrap()
                .into_iter()
                .map(|o| (o.id, o.revision))
                .collect::<Vec<_>>()
        };
        assert_eq!(finish(&s, "demo", &all(&s)).unwrap(), 1);
        let states = |s: &Store| {
            list(s, "demo")
                .unwrap()
                .into_iter()
                .map(|o| (o.id, o.state))
                .collect::<HashMap<_, _>>()
        };
        assert_eq!(states(&s)[&old.id], "finished");
        assert_eq!(states(&s)[&talk.id], "unknown", "its session is still open");
        s.chat_set_status("chat-open", "closed", "").unwrap();
        assert_eq!(finish(&s, "demo", &all(&s)).unwrap(), 1);
        assert_eq!(states(&s)[&talk.id], "finished");
    }
}
