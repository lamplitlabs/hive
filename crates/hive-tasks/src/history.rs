//! Read-only, project-scoped pull request history. A session task can be
//! backfilled *after* its PR, and its branch and conversation may be gone.
//! Resolve only durable identities; never guess from titles or timestamps.
use std::collections::{HashMap, HashSet};

use anyhow::Result;
use rusqlite::{Connection, params};
use serde_json::Value;

use crate::delivery::{LandEvent, PR_ACTIONS, field, hold_state, pr_state_of};
use crate::proof;

/// The task's current PR or hold. A SHA here is a merge SHA, not a head.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Link {
    pub state: String,
    pub at: String,
    pub url: String,
    pub sha: String,
    pub reviewer: String,
    pub note: String,
    pub number: i64,
}

/// One project read including closed and session tasks. Tasks without a
/// recorded PR or hold have no entry. No forge lookup or event replay.
pub fn links(s: &hive_store::Store, project: &str) -> Result<HashMap<String, Link>> {
    let conn = s.conn()?;
    let tasks = conn
        .prepare("SELECT id, origin FROM tasks WHERE project=?")?
        .query_map([project], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let events = read(
        &conn,
        project,
        tasks
            .iter()
            .map(|(id, origin)| (id.as_str(), origin.as_str())),
    )?;
    Ok(events
        .into_iter()
        .map(|(id, events)| (id, link(&events)))
        .collect())
}

pub(crate) type Histories = HashMap<String, Vec<LandEvent>>;

/// An opening selects the task's current number. Later settlements for an
/// older number still belong to that PR but cannot select it again.
pub(crate) fn read<'a>(
    conn: &Connection,
    project: &str,
    tasks: impl Iterator<Item = (&'a str, &'a str)>,
) -> Result<Histories> {
    let mut ids = HashSet::new();
    let mut sessions = HashMap::new();
    for (id, origin) in tasks {
        ids.insert(id);
        if let Some(session) = hive_store::origin_session(origin) {
            sessions.insert(session, id);
        }
    }
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    // Keep the phase list bounded by its oldest open task, except for
    // sessions: their task.created may be newer than the PR itself.
    let actions: Vec<_> = PR_ACTIONS
        .iter()
        .copied()
        .chain(["land.pr-held", "land.evidence", proof::PROOF_EVENT])
        .collect();
    let mut stmt = conn.prepare(
        // Read the repair map first, in the same statement. Seq is always
        // positive on bus events; this keeps the phase list at five reads.
        "SELECT 0 AS seq, '', '', task_id, j.value FROM task_outcomes, json_each(repair_jobs) j
         WHERE repair_jobs != '[]' AND task_id IN (SELECT value FROM json_each(?4))
         UNION ALL
         SELECT seq, at, actor, action, detail FROM events WHERE subject=?1
         AND action IN (SELECT value FROM json_each(?2))
         AND seq >= CASE WHEN ?3 THEN 0 ELSE (
           SELECT CASE WHEN count(*) = json_array_length(?4) THEN min(seq) ELSE 0 END
           FROM events WHERE action='task.created' AND subject IN (SELECT value FROM json_each(?4))
         ) END ORDER BY seq",
    )?;
    let mut rows = stmt.query(params![
        project,
        serde_json::to_string(&actions)?,
        !sessions.is_empty(),
        serde_json::to_string(&ids)?
    ])?;
    let mut repairs = HashMap::new();
    let mut current = HashMap::new();
    let mut histories = HashMap::<&str, Vec<LandEvent>>::new();
    let mut owners = HashMap::new();
    let mut merges = HashMap::<i64, (&str, i64)>::new();
    while let Some(row) = rows.next()? {
        let mut e = LandEvent {
            seq: row.get(0)?,
            at: row.get(1)?,
            actor: row.get(2)?,
            action: row.get(3)?,
            detail: row.get(4)?,
        };
        if e.seq == 0 {
            if let Some(&id) = ids.get(e.action.as_str()) {
                repairs.insert(e.detail, id);
            }
            continue;
        }
        let Ok(mut v) = serde_json::from_str::<Value>(&e.detail) else {
            continue;
        };
        let text = |key: &str| v[key].as_str().unwrap_or_default();
        if !text("project").is_empty() && text("project") != project {
            continue;
        }
        let number = v["number"]
            .as_i64()
            .or_else(|| text("number").parse().ok())
            .unwrap_or_default();
        if e.action == "land.evidence" {
            if let Some((id, n)) = v["merged_seq"]
                .as_i64()
                .and_then(|seq| merges.get(&seq))
                .copied()
                && (v["number"].is_null() || number == n)
                && current.get(id) == Some(&n)
                && !text("sha").is_empty()
            {
                histories.entry(id).or_default().push(e);
            }
            continue;
        }
        let session = text("conversation");
        let head = text("head").strip_prefix("hive/chat-").unwrap_or_default();
        let named = if !text("task").is_empty() {
            let Some(id) = ids.get(text("task")) else {
                continue;
            };
            Some(*id)
        } else if !session.is_empty() || !head.is_empty() {
            let Some(id) = sessions.get(if session.is_empty() { head } else { session }) else {
                continue;
            };
            Some(*id)
        } else {
            repairs.get(text("job")).copied()
        };
        let hold = e.action == "land.pr-held";
        if !hold && number <= 0 {
            continue;
        }
        let land = e.action.starts_with("land.");
        let id = if let Some(id) = named.filter(|_| land) {
            if !hold && owners.get(&number).is_some_and(|owner| *owner != id) {
                continue;
            }
            if hold || e.action == "land.pr" || !owners.contains_key(&number) {
                if current.insert(id, number) != Some(number) || hold {
                    histories.remove(id);
                }
                if !hold {
                    owners.insert(number, id);
                }
            }
            id
        } else {
            let Some(&id) = owners.get(&number) else {
                continue;
            };
            if named.is_some_and(|n| n != id) {
                continue;
            }
            id
        };
        if current.get(id) != Some(&number) {
            continue;
        }
        if e.action == "land.merged" {
            merges.insert(e.seq, (id, number));
        }
        // The existing lifecycle reducer consumes task-scoped land events.
        // Supply the resolved identity on this in-memory copy only.
        if land && text("task").is_empty() {
            v["task"] = Value::String(id.into());
            e.detail = v.to_string();
        }
        histories.entry(id).or_default().push(e);
    }
    Ok(histories
        .into_iter()
        .map(|(id, events)| (id.to_owned(), events))
        .collect())
}

pub(crate) fn last(events: &[LandEvent]) -> Option<&LandEvent> {
    events.iter().rev().find(|e| {
        matches!(
            e.action.as_str(),
            "land.pr" | "land.merged" | "land.pr-closed" | "land.pr-held"
        )
    })
}

/// Only for an already scoped trail (one task's latest PR).
pub(crate) fn link(events: &[LandEvent]) -> Link {
    let Some(last) = last(events) else {
        return Link::default();
    };
    let mut link = Link {
        number: field(&last.detail, "number").parse().unwrap_or_default(),
        url: field(&last.detail, "url"),
        at: last.at.clone(),
        note: field(&last.detail, "note"),
        ..Link::default()
    };
    if last.action == "land.pr-held" {
        link.state = hold_state(&last.detail).into();
        return link;
    }
    let pr = pr_state_of(events);
    link.state = pr.state;
    if link.url.is_empty() {
        link.url = pr.url;
    }
    if !pr.at.is_empty() {
        link.at = pr.at;
    }
    if !pr.note.is_empty() {
        link.note = pr.note;
    }
    for e in events.iter().rev() {
        match e.action.as_str() {
            "land.merged" | "review.merged" if link.state == "merged" && link.sha.is_empty() => {
                link.sha = field(&e.detail, "sha");
                if link.sha.is_empty()
                    && let Some(evidence) = events.iter().rev().find(|x| {
                        x.action == "land.evidence"
                            && field(&x.detail, "merged_seq") == e.seq.to_string()
                    })
                {
                    link.sha = field(&evidence.detail, "sha");
                }
            }
            // A merge actor can be a daemon acting on behalf of the owner.
            proof::PROOF_EVENT | "review.changes" | "review.owner" if link.reviewer.is_empty() => {
                link.reviewer = e.actor.clone()
            }
            _ => (),
        }
    }
    link
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn store() -> (tempfile::TempDir, hive_store::Store) {
        let home = tempfile::tempdir().unwrap();
        let s = hive_store::Store::open(hive_store::Options {
            home: home.path().display().to_string(),
            create: true,
            now: "2026-12-30T14:00:00Z".into(),
            ..Default::default()
        })
        .unwrap();
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug,name,path,added_at) VALUES ('demo','Demo','demo',?)",
                [s.now()],
            )
            .unwrap();
        (home, s)
    }

    fn task(s: &hive_store::Store, origin: &str) -> crate::Task {
        let t = crate::new(s, "demo", "Shared title", "Proof:\n- Works", 0, "human").unwrap();
        s.conn()
            .unwrap()
            .execute(
                "UPDATE tasks SET status='done', origin=? WHERE id=?",
                [origin, &t.id],
            )
            .unwrap();
        crate::get(s, &t.id).unwrap().0
    }

    #[test]
    fn backfilled_session_conversation_number_only_merge_and_proof() {
        let (_home, s) = store();
        let emit =
            |action: &str, detail| hive_bus::emit(&s, "reviewer", action, "demo", detail).unwrap();
        emit(
            "land.pr",
            json!({"conversation":"chat-session","number":21,"url":"pr21","to":"head"}),
        );
        emit(
            "review.proof",
            json!({"number":21,"verdict":"merge","proof":[{"n":1,"text":"Works","state":"met"}]}),
        );
        let merge = emit("land.merged", json!({"number":21}));
        emit(
            "land.evidence",
            json!({"merged_seq":merge.id,"sha":"merge-sha"}),
        );
        let t = task(&s, "session:chat-session");
        let other = task(&s, "chat:chat-session");
        let links = links(&s, "demo").unwrap();
        assert!(!links.contains_key(&other.id));
        let pr = &links[&t.id];
        assert_eq!(
            (pr.number, pr.state.as_str(), pr.url.as_str()),
            (21, "merged", "pr21")
        );
        assert_eq!(pr.sha, "merge-sha");
        assert_eq!(pr.reviewer, "reviewer");
        let d = crate::delivery_for(&s, &t.id).unwrap();
        assert_eq!(
            (d.number, d.state.as_str(), d.url.as_str()),
            (21, "merged", "pr21")
        );
        let r = serde_json::to_value(crate::receipt::receipt(&s, &t, &[]).unwrap()).unwrap();
        assert_eq!(r["outcome"], "delivered");
        assert_eq!(r["sha"], "merge-sha");
        assert_eq!(r["proof"]["items"][0]["state"], "met");
    }

    #[test]
    fn repair_job_without_task_links_only_the_explicit_repair() {
        let (_home, s) = store();
        let t = task(&s, "");
        s.conn().unwrap().execute("INSERT INTO task_outcomes(task_id,at,repair_jobs) VALUES (?,?,json_array('JOB-1')) ON CONFLICT(task_id) DO UPDATE SET repair_jobs=json_array('JOB-1')", params![t.id,s.now()]).unwrap();
        let emit =
            |action: &str, detail| hive_bus::emit(&s, "daemon", action, "demo", detail).unwrap();
        emit("land.pr", json!({"job":"JOB-1","number":22,"url":"repair"}));
        emit("land.pr", json!({"job":"JOB-11","number":23}));
        emit(
            "land.pr",
            json!({"task":"TASK-99","job":"JOB-1","number":24}),
        );
        emit(
            "land.pr",
            json!({"conversation":"unrelated","job":"JOB-1","number":25}),
        );
        emit("land.merged", json!({"number":22}));
        let links = links(&s, "demo").unwrap();
        let pr = &links[&t.id];
        assert_eq!(
            (pr.number, pr.state.as_str(), pr.url.as_str()),
            (22, "merged", "repair")
        );
        assert_eq!(crate::delivery_for(&s, &t.id).unwrap().number, 22);
    }

    #[test]
    fn exact_legacy_head_and_project_and_newer_pr_win() {
        let (_home, s) = store();
        let t = task(&s, "session:chat-123");
        let other = task(&s, "session:chat-1234");
        let emit =
            |action: &str, detail| hive_bus::emit(&s, "daemon", action, "demo", detail).unwrap();
        emit(
            "land.pr",
            json!({"head":"hive/chat-chat-123","number":7,"url":"old"}),
        );
        emit("land.merged", json!({"number":7,"sha":"oldsha"}));
        emit("land.pr", json!({"head":"hive/chat-chat-1234","number":80}));
        emit(
            "land.pr",
            json!({"head":"hive/chat-chat-123","number":8,"url":"new"}),
        );
        emit("land.merged", json!({"number":7,"conversation":"chat-123"}));
        emit("land.merged", json!({"number":80}));
        emit("land.merged", json!({"number":8,"project":"elsewhere"}));
        emit("land.merged", json!({"number":8,"task":"TASK-999"}));
        hive_bus::emit(&s, "daemon", "land.merged", "other", json!({"number":8})).unwrap();
        let batch = links(&s, "demo").unwrap();
        assert_eq!(batch[&other.id].state, "merged");
        let pr = &batch[&t.id];
        assert_eq!(
            (pr.number, pr.state.as_str(), pr.url.as_str()),
            (8, "pr_open", "new")
        );
        assert!(pr.sha.is_empty());
        let r = serde_json::to_value(crate::receipt::receipt(&s, &t, &[]).unwrap()).unwrap();
        assert_eq!(r["outcome"], "in_review");
        emit("review.owner", json!({"number":8,"note":"check this"}));
        assert_eq!(links(&s, "demo").unwrap()[&t.id].state, "needs_owner");
        emit("land.pr-closed", json!({"number":8}));
        assert_eq!(links(&s, "demo").unwrap()[&t.id].state, "closed");
    }
}
