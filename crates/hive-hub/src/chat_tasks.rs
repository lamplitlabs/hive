//! The task groups the Chat page lists beside the owner's own
//! conversations. A task is a group of conversations: the owner's thread
//! with the project's lead agent, and one agent session per step (job) the
//! lead planned. The page shows every conversation Hive holds, grouped by
//! the task it serves, so giving a task and talking to one agent start
//! from the same place and read the same way.
use anyhow::Result;
use hive_store::Store;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// How many tasks a list returns.
const TASK_LIMIT: i64 = 200;
/// A finished or cancelled task stays in the list this long after its last
/// change; `all` lists every task.
const KEEP_FINISHED_DAYS: i64 = 7;

/// The tasks the Chat page groups conversations under: every task still in
/// progress, plus those finished in the last week (all of them with
/// `all`), newest change first. An older store without the task tables
/// yields none. A session's own task (`session:<id>`) is not one of them:
/// the page lists that session itself, and would show it twice.
pub(crate) fn task_groups(store: &Store, all: bool) -> Result<Vec<Value>> {
    let conn = store.conn()?;
    if !has_task_tables(&conn)? {
        return Ok(Vec::new());
    }
    let since = if all {
        String::new()
    } else {
        keep_since(&store.now())
    };
    groups_of(
        store,
        &conn,
        &format!(
            "WHERE {} AND (?1 = '' OR status IN ('open','planned','in_progress','review') OR updated_at >= ?1)",
            hive_store::not_session_task("origin")
        ),
        params![since, TASK_LIMIT],
    )
}

/// The finished and cancelled tasks whose last change falls in
/// `[from, to)` (an empty bound is open), newest change first: the tasks
/// the Sessions page's "Show older" page adds beside its closed
/// conversations of the same stretch (TASK-206).
pub(crate) fn finished_task_groups(store: &Store, from: &str, to: &str) -> Result<Vec<Value>> {
    let conn = store.conn()?;
    if !has_task_tables(&conn)? {
        return Ok(Vec::new());
    }
    groups_of(
        store,
        &conn,
        &format!(
            "WHERE {} AND status IN ('done','cancelled') AND (?1 = '' OR updated_at >= ?1) AND (?2 = '' OR updated_at < ?2)",
            hive_store::not_session_task("origin")
        ),
        params![from, to, TASK_LIMIT],
    )
}

fn has_task_tables(conn: &Connection) -> Result<bool> {
    for table in ["tasks", "messages", "jobs", "harness_sessions"] {
        let n: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?",
            [table],
            |r| r.get(0),
        )?;
        if n == 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The task groups of the tasks `where_` picks, newest change first: its
/// parameters are `args`, whose last is the row limit.
fn groups_of(
    store: &Store,
    conn: &Connection,
    where_: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<Value>> {
    let limit_param = if where_.contains("?2") { 3 } else { 2 };
    let mut stmt = conn.prepare(&format!(
        "SELECT id, project, title, status, priority, lead, created_by, created_at, updated_at \
         FROM tasks {where_} ORDER BY updated_at DESC, id DESC LIMIT ?{limit_param}"
    ))?;
    let tasks = stmt
        .query_map(args, |r| {
            Ok(TaskRow {
                id: r.get(0)?,
                project: r.get(1)?,
                title: r.get(2)?,
                status: r.get(3)?,
                priority: r.get(4)?,
                lead: r.get(5)?,
                created_by: r.get(6)?,
                created_at: r.get(7)?,
                updated_at: r.get(8)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // The projects' pull requests, read once per project: the page words
    // each task from the state of its own pull request, and
    // `pr_states_for` is one query over the project's events.
    let mut prs: BTreeMap<String, Vec<hive_tasks::PrState>> = BTreeMap::new();
    // The merged tasks Hive is checking: in `review`, and nobody's to answer.
    let checking = if tasks.iter().any(|t| t.status == "review") {
        hive_tasks::outcomes::checking(conn, "")?
    } else {
        Default::default()
    };
    let mut out = Vec::with_capacity(tasks.len());
    for t in tasks {
        let pr = prs
            .entry(t.project.clone())
            .or_insert_with(|| hive_tasks::pr_states_for(store, &t.project).unwrap_or_default())
            .iter()
            .find(|p| p.task == t.id)
            .map(|p| serde_json::to_value(p).unwrap_or(Value::Null))
            .unwrap_or(Value::Null);
        out.push(group_json(conn, &t, pr, checking.contains(&t.id))?);
    }
    Ok(out)
}

struct TaskRow {
    id: String,
    project: String,
    title: String,
    status: String,
    priority: i64,
    lead: String,
    created_by: String,
    created_at: String,
    updated_at: String,
}

/// The task as the page lists it; `pr` is the state of the task's pull
/// request (`hive_tasks::PrState`) or null before one is opened; `checking`
/// says Hive is checking its merged change (`hive_tasks::outcomes::checking`).
fn group_json(conn: &Connection, t: &TaskRow, pr: Value, checking: bool) -> Result<Value> {
    let (messages, last_message_at, last_author): (i64, String, String) = conn.query_row(
        "SELECT count(*), coalesce(max(at), ''), \
         coalesce((SELECT author FROM messages WHERE task_id = ?1 ORDER BY at DESC, rowid DESC LIMIT 1), '') \
         FROM messages WHERE task_id = ?1",
        [&t.id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let (exact, labelled) = hive_store::task_source_params(&t.id);
    let mut stmt = conn.prepare(&format!(
        "SELECT id, kind, title, status, coalesce(nullif(lease_agent, ''), agent), created_at, coalesce(finished_at, ''), \
         coalesce((SELECT hs.id FROM harness_sessions hs WHERE hs.job_id = jobs.id ORDER BY hs.started_at DESC LIMIT 1), ''), \
         coalesce(branch, '') \
         FROM jobs WHERE +project = ? AND {} ORDER BY created_at, id",
        hive_store::task_source_clause("source")
    ))?;
    let jobs = stmt
        .query_map(params![t.project, exact, labelled], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut last_at = t.updated_at.clone();
    if last_message_at > last_at {
        last_at = last_message_at.clone();
    }
    // The branch a landing of the task's project is checking now: that
    // step is "Reviewing" rather than waiting to land.
    let landing: Option<String> = conn
        .query_row(
            "SELECT path FROM projects WHERE slug = ?",
            [&t.project],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|path| hive_harness::conversation::landing_branch(&path));
    let mut sessions = Vec::with_capacity(jobs.len());
    for (job, kind, title, job_status, agent, created_at, finished_at, session, branch) in jobs {
        // The branch stays on a done job until its landing clears it, so a
        // done step with a branch is one waiting to land (land.rs
        // pending_landings); the page words it so.
        let mut item = json!({
            "job": job,
            "kind": kind,
            "title": title,
            "job_status": job_status,
            "reviewing": !branch.is_empty() && landing.as_deref() == Some(branch.as_str()),
            "branch": branch,
            "agent": agent,
            "session": session,
            "status": "",
            "started_at": created_at,
            "updated_at": if finished_at.is_empty() { created_at.clone() } else { finished_at.clone() },
            "ended_at": finished_at,
            "cost": 0.0,
            "steps": 0,
        });
        if !session.is_empty() {
            let row: Option<(String, String, String, String, String, f64, i64)> = conn
                .query_row(
                    "SELECT status, agent, started_at, coalesce(updated_at, started_at), coalesce(ended_at, ''), cost, steps \
                     FROM harness_sessions WHERE id = ?",
                    [&session],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                            r.get(6)?,
                        ))
                    },
                )
                .optional()?;
            if let Some((status, agent, started_at, updated_at, ended_at, cost, steps)) = row {
                let o = item.as_object_mut().expect("object");
                o.insert("status".into(), json!(status));
                if o.get("agent")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .is_empty()
                {
                    o.insert("agent".into(), json!(agent));
                }
                o.insert("started_at".into(), json!(started_at));
                o.insert("updated_at".into(), json!(updated_at));
                o.insert("ended_at".into(), json!(ended_at));
                o.insert("cost".into(), json!(cost));
                o.insert("steps".into(), json!(steps));
            }
        }
        if let Some(u) = item.get("updated_at").and_then(Value::as_str)
            && u > last_at.as_str()
        {
            last_at = u.to_string();
        }
        sessions.push(item);
    }
    // A pull request that could not be opened: the task's newest pull
    // request event is a hold while a finished step still waits on it.
    // `held` the runner tries again; `held_for_owner` only the owner moves
    // (`hive_tasks::hold_state`). A finished task waits on nobody: a step
    // left with its branch set after its work reached the default branch
    // some other way read an old hold as "Merge conflict" for days
    // (TASK-158, TASK-202).
    let finished = matches!(t.status.as_str(), "done" | "cancelled");
    let waiting = !finished
        && sessions
            .iter()
            .any(|s| s["job_status"] == "done" && !s["branch"].as_str().unwrap_or("").is_empty());
    let hold = if waiting {
        hive_tasks::task_pr_event(conn, &t.project, &t.id)?
            .filter(|e| e.action == "land.pr-held")
            .map(|e| {
                json!({
                    "state": hive_tasks::hold_state(&e.detail),
                    "note": hive_tasks::detail_field(&e.detail, "note"),
                    "at": e.at,
                })
            })
    } else {
        None
    };
    // The state the owner rule reads: the hold when there is one, else the
    // open pull request's review state.
    let pr_state = hold
        .as_ref()
        .and_then(|h| h["state"].as_str())
        .or_else(|| pr["state"].as_str())
        .unwrap_or("")
        .to_string();
    Ok(json!({
        "id": t.id,
        "project": t.project,
        "title": t.title,
        "status": t.status,
        "priority": t.priority,
        "lead": t.lead,
        "created_by": t.created_by,
        "created_at": t.created_at,
        "updated_at": t.updated_at,
        "last_at": last_at,
        "messages": messages,
        "last_message_at": last_message_at,
        "last_author": last_author,
        "needs_you": t.status == "review" && !checking,
        "checking": checking,
        // The one rule for "waits on you" (`hive_tasks::owner_turn`), the
        // lifecycle view's too.
        "owner_turn": hive_tasks::owner_turn(&t.status, &pr_state, checking),
        "pr": pr,
        "hold": hold,
        "sessions": sessions,
    }))
}

/// The oldest `updated_at` a finished task may have and still be listed.
pub(crate) fn keep_since(now: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(now)
        .map(|t| {
            (t.with_timezone(&chrono::Utc) - chrono::Duration::days(KEEP_FINISHED_DAYS))
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_since_is_a_week_before_now_and_empty_for_a_bad_clock() {
        assert_eq!(keep_since("2026-10-31T13:00:00Z"), "2026-10-24T13:00:00Z");
        assert_eq!(keep_since("not a time"), "");
    }
}
