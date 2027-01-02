//! A session's task. Every session that works on a project's code has one
//! row in `tasks`, so the Tasks page lists what the owner asked for in a
//! session beside what they gave the project's team.
//!
//! The task is the session seen from the board: its title is the session's,
//! its brief the owner's first message, and its status follows the session
//! (`in_progress` while it works or stands open, `review` while it asks the
//! owner something or awaits its independent check, `done` once verified
//! (or when an answer-only session finishes), `in_progress` again when
//! the owner writes in it once more, `cancelled` when it is put away
//! unfinished). Its origin is `session:<conversation id>` and it never has
//! a job or a lead: nobody but the session works on it, so everything that
//! plans, holds or closes tasks leaves it alone ([`origin_session`]).
//!
//! The store keeps it in step itself, at the writes a session's row goes
//! through ([`Store::chat_set_status`], [`Store::chat_add_message`], the
//! title and workspace writes), so no caller has to remember to. A session
//! in no project, a `work` session and a sub-session have none: a task
//! belongs to a project, and a sub-session is a step of its parent's work.
use crate::store::{Detail, Store};
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;

/// How a session's task names its session in `tasks.origin`.
pub const SESSION_ORIGIN_PREFIX: &str = "session:";

/// The priority a session's task is filed with: the board's "normal". The
/// session works at once whatever it says; it only places the card.
pub const SESSION_TASK_PRIORITY: i64 = 10;

/// The longest brief kept on a session's task. The first message can carry
/// a pasted log; the session holds it whole.
const BRIEF_CHARS: usize = 4000;
const TITLE_CHARS: usize = 200;

const ARCHIVED_REASON: &str = "the session was archived before it finished";
const REMOVED_REASON: &str = "the session was removed";

/// The `origin` of the task that is session `id`'s work.
pub fn session_origin(id: &str) -> String {
    format!("{SESSION_ORIGIN_PREFIX}{id}")
}

/// The session a stored `origin` names when the task is a session's own
/// work; `None` for every other origin (a task the owner filed, one a
/// session's agent filed for the fleet as `chat:<id>`, a tracker's).
pub fn origin_session(origin: &str) -> Option<&str> {
    origin
        .strip_prefix(SESSION_ORIGIN_PREFIX)
        .filter(|id| !id.is_empty())
}

/// The SQL test that leaves sessions' tasks out, over the origin column
/// `col` (`origin`, `t.origin`): for the reads that plan, hold or count the
/// work a project's team carries.
pub fn not_session_task(col: &str) -> String {
    format!("{col} NOT LIKE '{SESSION_ORIGIN_PREFIX}%'")
}

/// The status a session's task has while its session is `session`. A
/// session put away keeps a finished task finished and ends any other.
pub fn session_task_status(session: &str, task: &str) -> &'static str {
    match session {
        "waiting" | "decision" => "review",
        "closed" => "done",
        "archived" if task == "done" => "done",
        "archived" => "cancelled",
        _ => "in_progress",
    }
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('\u{2026}');
    out
}

fn title_of(title: &str) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        "Session".to_string()
    } else {
        clip(&title, TITLE_CHARS)
    }
}

struct Session {
    title: String,
    project: String,
    status: String,
    created_by: String,
    task_id: String,
}

struct Kept {
    project: String,
    title: String,
    status: String,
}

enum Step {
    /// Nothing to write; the session's task id, if it has one.
    Leave(Option<String>),
    File(Session, String),
    Follow(Session, Kept),
}

fn registered(conn: &Connection, project: &str) -> Result<bool> {
    Ok(conn
        .query_row("SELECT 1 FROM projects WHERE slug = ?", [project], |_| {
            Ok(())
        })
        .optional()?
        .is_some())
}

// Closing a conversation ends the turn, not an outstanding implementation.
// Keep this decision identical in the read fast path and the write transaction.
fn followed_status(conn: &Connection, session: &Session, task: &Kept) -> Result<&'static str> {
    if session.status == "closed"
        && conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM task_outcomes WHERE task_id=? AND phase NOT IN ('verified','answer','finished'))",
            [&session.task_id],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Ok("review");
    }
    Ok(session_task_status(&session.status, &task.status))
}

/// What the session's task needs now, read on `conn`.
fn step(conn: &Connection, id: &str) -> Result<Step> {
    let row = conn
        .query_row(
            "SELECT title, project, status, created_by, task_id, parent, mode FROM conversations WHERE id = ?",
            [id],
            |r| {
                Ok((
                    Session {
                        title: r.get(0)?,
                        project: r.get(1)?,
                        status: r.get(2)?,
                        created_by: r.get(3)?,
                        task_id: r.get(4)?,
                    },
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                ))
            },
        )
        .optional()?;
    let Some((c, parent, mode)) = row else {
        return Ok(Step::Leave(None));
    };
    if !parent.is_empty() || mode == "work" {
        return Ok(Step::Leave(None));
    }
    let kept = if c.task_id.is_empty() {
        None
    } else {
        conn.query_row(
            "SELECT project, title, status FROM tasks WHERE id = ?",
            [&c.task_id],
            |r| {
                Ok(Kept {
                    project: r.get(0)?,
                    title: r.get(1)?,
                    status: r.get(2)?,
                })
            },
        )
        .optional()?
    };
    match kept {
        Some(t) => {
            let moved =
                !c.project.is_empty() && c.project != t.project && registered(conn, &c.project)?;
            if !moved && title_of(&c.title) == t.title && followed_status(conn, &c, &t)? == t.status
            {
                return Ok(Step::Leave(Some(c.task_id)));
            }
            Ok(Step::Follow(c, t))
        }
        None => {
            // A session that is over gets no task after the fact: one from
            // before sessions had tasks is filed when it is taken up again.
            if c.project.is_empty()
                || c.status == "closed"
                || c.status == "archived"
                || !registered(conn, &c.project)?
            {
                return Ok(Step::Leave(None));
            }
            // The owner's first words are the brief; until they are stored
            // there is nothing to file.
            let first: Option<String> = conn
                .query_row(
                    "SELECT content FROM conversation_messages WHERE conversation_id = ? AND role = 'user' ORDER BY n LIMIT 1",
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            match first {
                Some(text) => Ok(Step::File(c, clip(text.trim(), BRIEF_CHARS))),
                None => Ok(Step::Leave(None)),
            }
        }
    }
}

impl Store {
    /// Brings the task of session `id` in step with the session: files it
    /// once the session has a project and the owner's first message, then
    /// keeps its title, project and status the session's. Returns the
    /// task's id, or `None` for a session that has none. Writes nothing
    /// when nothing changed, so it is cheap to call after every write.
    ///
    /// The events are the task's usual ones (`task.created`, `task.status`,
    /// `task.cancelled`) with the session as their actor and the origin in
    /// their detail - never the owner, whose task events make the daemon
    /// plan at once, and there is nothing here to plan.
    pub fn session_task_sync(&self, id: &str) -> Result<Option<String>> {
        {
            let conn = self.conn()?;
            if let Step::Leave(task) = step(&conn, id)? {
                return Ok(task);
            }
        }
        let now = self.now();
        let tx = self.begin()?;
        // Read again under the write lock: the title's thread and the
        // turn's can both come here for one session.
        let task = match step(&tx, id)? {
            Step::Leave(task) => return Ok(task),
            Step::File(c, brief) => {
                let task = crate::mcp_servers::next_id(&tx, "tasks", "TASK-")?;
                let title = title_of(&c.title);
                // Whoever started the session gave the task; a row with no
                // name on it is the owner's, as a task filed by hand is.
                let by = if c.created_by.is_empty() {
                    crate::store::HUMAN_AGENT
                } else {
                    c.created_by.as_str()
                };
                let status = session_task_status(&c.status, "");
                let origin = session_origin(id);
                tx.execute(
                    "INSERT INTO tasks (id, project, title, status, priority, created_by, created_at, updated_at, current_rev, origin) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1, ?)",
                    params![task, c.project, title, status, SESSION_TASK_PRIORITY, by, now, now, origin],
                )?;
                tx.execute(
                    "INSERT INTO task_revisions (task_id, rev, title, brief, note, author, at) VALUES (?, 1, ?, ?, '', ?, ?)",
                    params![task, title, brief, by, now],
                )?;
                tx.execute(
                    "UPDATE conversations SET task_id = ? WHERE id = ?",
                    params![task, id],
                )?;
                tx.event(
                    id,
                    "task.created",
                    &task,
                    json!({"project": c.project, "title": title, "priority": SESSION_TASK_PRIORITY, "origin": origin}),
                )?;
                if status != "in_progress" {
                    tx.event(
                        id,
                        "task.status",
                        &task,
                        json!({"project": c.project, "from": "in_progress", "to": status, "origin": origin}),
                    )?;
                }
                task
            }
            Step::Follow(c, t) => {
                let project = if !c.project.is_empty()
                    && c.project != t.project
                    && registered(&tx, &c.project)?
                {
                    c.project.clone()
                } else {
                    t.project.clone()
                };
                let status = followed_status(&tx, &c, &t)?;
                tx.execute(
                    "UPDATE tasks SET project = ?, title = ?, status = ?, updated_at = ? WHERE id = ?",
                    params![project, title_of(&c.title), status, now, c.task_id],
                )?;
                if status != t.status {
                    status_event(
                        &tx,
                        id,
                        &c.task_id,
                        &project,
                        &t.status,
                        status,
                        ARCHIVED_REASON,
                    )?;
                }
                c.task_id
            }
        };
        tx.commit()?;
        Ok(Some(task))
    }

    /// [`Store::session_task_sync`] for the session's own writes: a task
    /// that could not be written never fails the write that came first.
    /// The next write of the session, or [`Store::session_tasks_reconcile`],
    /// brings it in step.
    pub(crate) fn session_task_follow(&self, id: &str) {
        if let Err(e) = self.session_task_sync(id) {
            eprintln!("session {id}: its task was not brought in step: {e:#}");
        }
    }

    /// The owner wrote in the session: its task moved, so the board lists
    /// it first, as it does a task that changed.
    pub(crate) fn session_task_touch(&self, id: &str) {
        self.session_task_follow(id);
        let touched = (|| -> Result<()> {
            let now = self.now();
            let conn = self.conn()?;
            conn.execute(
                "UPDATE tasks SET updated_at = ?1 WHERE updated_at < ?1 AND id = (SELECT task_id FROM conversations WHERE id = ?2 AND task_id <> '')",
                params![now, id],
            )?;
            Ok(())
        })();
        if let Err(e) = touched {
            eprintln!("session {id}: its task was not brought in step: {e:#}");
        }
    }

    /// Ends the task of a session that is being removed: one still open is
    /// cancelled (tasks are never deleted), a finished one stays.
    pub(crate) fn session_task_end(&self, id: &str) {
        let ended = (|| -> Result<()> {
            let tx = self.begin()?;
            let open: Option<(String, String, String)> = tx
                .query_row(
                    "SELECT t.id, t.project, t.status FROM tasks t JOIN conversations c ON c.task_id = t.id \
                     WHERE c.id = ? AND t.status NOT IN ('done', 'cancelled')",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((task, project, from)) = open else {
                return Ok(());
            };
            tx.execute(
                "UPDATE tasks SET status = 'cancelled', updated_at = ? WHERE id = ?",
                params![self.now(), task],
            )?;
            status_event(&tx, id, &task, &project, &from, "cancelled", REMOVED_REASON)?;
            tx.commit()
        })();
        if let Err(e) = ended {
            eprintln!("session {id}: its task was not ended: {e:#}");
        }
    }

    /// Files the task of every open session that has none yet (a store
    /// from before sessions had tasks) and brings the open tasks of
    /// sessions in step with their sessions (a write that failed). Finished
    /// and archived sessions without a task are left as they are: history
    /// is not rewritten. Returns how many sessions it looked at.
    pub fn session_tasks_reconcile(&self) -> Result<usize> {
        let ids: Vec<String> = {
            let conn = self.conn()?;
            let mut stmt = conn.prepare(
                "SELECT c.id FROM conversations c LEFT JOIN tasks t ON t.id = c.task_id \
                 WHERE c.parent = '' AND c.mode = 'code' AND ( \
                   (c.task_id = '' AND c.project <> '' AND c.status NOT IN ('closed', 'archived')) \
                   OR (t.id IS NOT NULL AND t.status NOT IN ('done', 'cancelled'))) \
                 ORDER BY c.created_at, c.id",
            )?;
            stmt.query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for id in &ids {
            self.session_task_sync(id)?;
        }
        Ok(ids.len())
    }
}

/// The event of a session's task changing status, shaped as the task
/// crate's own: `task.cancelled` for a cancellation, `task.status` else.
fn status_event(
    tx: &crate::store::Tx,
    session: &str,
    task: &str,
    project: &str,
    from: &str,
    to: &str,
    reason: &str,
) -> Result<()> {
    let origin = session_origin(session);
    if to == "cancelled" {
        return tx.event(
            session,
            "task.cancelled",
            task,
            Detail::json(json!({"project": project, "reason": reason, "cancelled_jobs": 0, "blocked_jobs": 0, "leased_jobs": 0, "stopped_runs": 0, "lead": "", "origin": origin}))?,
        );
    }
    tx.event(
        session,
        "task.status",
        task,
        Detail::json(json!({"project": project, "from": from, "to": to, "origin": origin}))?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::Conversation;
    use crate::store::Options;
    use serde_json::Value;

    fn new_store() -> (Store, tempfile::TempDir) {
        let _guard = crate::test_helpers::serial();
        // See chat.rs: a store opened under a Hive job needs HIVE_JOB clear.
        unsafe { std::env::set_var("HIVE_JOB", "") };
        let home = tempfile::tempdir().unwrap();
        let s = Store::open(Options {
            home: home.path().display().to_string(),
            create: true,
            now: "2026-12-13T10:00:00Z".into(),
            ..Options::default()
        })
        .unwrap();
        for slug in ["demo", "other"] {
            s.conn()
                .unwrap()
                .execute(
                    "INSERT INTO projects (slug, name, path, status, added_at) VALUES (?1, ?1, ?2, 'active', ?3)",
                    params![slug, format!("/x/{slug}"), s.now()],
                )
                .unwrap();
        }
        (s, home)
    }

    fn session(s: &Store, id: &str, project: &str) -> Conversation {
        s.chat_create(&Conversation {
            id: id.into(),
            title: "Fix the flaky checkout test".into(),
            project: project.into(),
            status: "idle".into(),
            created_by: "human".into(),
            ..Conversation::default()
        })
        .unwrap()
    }

    fn say(s: &Store, id: &str, text: &str) {
        s.chat_add_message(id, "user", text, &Value::Null).unwrap();
    }

    /// (id, project, title, status, origin, lead, job_id, created_by, brief)
    fn tasks(s: &Store) -> Vec<[String; 9]> {
        let conn = s.conn().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT t.id, t.project, t.title, t.status, t.origin, t.lead, t.job_id, t.created_by, r.brief \
                 FROM tasks t JOIN task_revisions r ON r.task_id = t.id AND r.rev = t.current_rev ORDER BY t.id",
            )
            .unwrap();
        stmt.query_map([], |r| {
            Ok([
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
            ])
        })
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
    }

    fn status(s: &Store, task: &str) -> String {
        s.conn()
            .unwrap()
            .query_row("SELECT status FROM tasks WHERE id = ?", [task], |r| {
                r.get(0)
            })
            .unwrap()
    }

    /// (actor, action, detail) of the task events, oldest first.
    fn events(s: &Store) -> Vec<(String, String, Value)> {
        let conn = s.conn().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT actor, action, detail FROM events WHERE action LIKE 'task.%' ORDER BY seq",
            )
            .unwrap();
        stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .unwrap()
        .map(|r| {
            let (actor, action, detail) = r.unwrap();
            (actor, action, serde_json::from_str(&detail).unwrap())
        })
        .collect()
    }

    #[test]
    fn a_session_of_a_project_has_a_task_from_its_first_message() {
        let (s, _home) = new_store();
        session(&s, "chat-1", "demo");
        assert!(
            tasks(&s).is_empty(),
            "nothing is filed before the owner's words"
        );
        assert_eq!(s.chat_get("chat-1").unwrap().unwrap().task_id, "");
        say(
            &s,
            "chat-1",
            "  The checkout test fails one run in ten.\nFind out why.  ",
        );
        let all = tasks(&s);
        assert_eq!(
            all,
            [[
                "TASK-001".to_string(),
                "demo".into(),
                "Fix the flaky checkout test".into(),
                "in_progress".into(),
                "session:chat-1".into(),
                String::new(),
                String::new(),
                "human".into(),
                "The checkout test fails one run in ten.\nFind out why.".into(),
            ]],
            "in progress at once, with no lead and no job: the session is the work"
        );
        assert_eq!(s.chat_get("chat-1").unwrap().unwrap().task_id, "TASK-001");
        // A second message files nothing more.
        say(&s, "chat-1", "and the docs");
        assert_eq!(tasks(&s).len(), 1);
        assert_eq!(
            s.session_task_sync("chat-1").unwrap().as_deref(),
            Some("TASK-001")
        );
    }

    #[test]
    fn the_task_follows_the_session() {
        let (s, _home) = new_store();
        session(&s, "chat-1", "demo");
        say(&s, "chat-1", "do it");
        let at = |s: &Store| status(s, "TASK-001");
        s.chat_set_status("chat-1", "running", "").unwrap();
        assert_eq!(at(&s), "in_progress");
        s.chat_set_status("chat-1", "waiting", "a question waits")
            .unwrap();
        assert_eq!(at(&s), "review", "the session asked the owner");
        s.chat_set_status("chat-1", "running", "").unwrap();
        assert_eq!(at(&s), "in_progress", "answered");
        s.chat_set_status("chat-1", "idle", "").unwrap();
        assert_eq!(at(&s), "in_progress", "an open session is still its task");
        s.chat_set_status("chat-1", "ended", "session ended")
            .unwrap();
        assert_eq!(
            at(&s),
            "in_progress",
            "the agent's process ending finishes nothing"
        );
        s.chat_set_status("chat-1", "closed", "finished").unwrap();
        assert_eq!(at(&s), "done");
        s.chat_set_status("chat-1", "running", "").unwrap();
        assert_eq!(
            at(&s),
            "in_progress",
            "the owner wrote again: the task is open again"
        );
        s.chat_set_status("chat-1", "closed", "finished").unwrap();
        s.chat_set_status("chat-1", "archived", "").unwrap();
        assert_eq!(
            at(&s),
            "done",
            "putting a finished session away changes nothing"
        );

        session(&s, "chat-2", "demo");
        say(&s, "chat-2", "another");
        s.chat_set_status("chat-2", "archived", "").unwrap();
        assert_eq!(status(&s, "TASK-002"), "cancelled", "put away unfinished");

        let seen: Vec<(String, String, String)> = events(&s)
            .into_iter()
            .map(|(actor, action, d)| {
                let to = d["to"].as_str().unwrap_or_default().to_string();
                assert_eq!(d["origin"], format!("session:{actor}"), "{action}");
                assert_eq!(d["project"], "demo", "{action}");
                (actor, action, to)
            })
            .collect();
        let e = |actor: &str, action: &str, to: &str| {
            (actor.to_string(), action.to_string(), to.to_string())
        };
        assert_eq!(
            seen,
            [
                e("chat-1", "task.created", ""),
                e("chat-1", "task.status", "review"),
                e("chat-1", "task.status", "in_progress"),
                e("chat-1", "task.status", "done"),
                e("chat-1", "task.status", "in_progress"),
                e("chat-1", "task.status", "done"),
                e("chat-2", "task.created", ""),
                e("chat-2", "task.cancelled", ""),
            ],
            "the session is the actor of every event, never the owner"
        );
        let cancelled = &events(&s)[7].2;
        assert_eq!(cancelled["reason"], ARCHIVED_REASON);
        assert_eq!(cancelled["cancelled_jobs"], 0);
    }

    #[test]
    fn a_decision_puts_the_session_task_in_review_until_work_resumes_or_finishes() {
        let (s, _home) = new_store();
        session(&s, "chat-1", "demo");
        say(&s, "chat-1", "compare the options");
        for (state, expected) in [
            ("decision", "review"),
            ("running", "in_progress"),
            ("decision", "review"),
            ("closed", "done"),
        ] {
            s.chat_set_status("chat-1", state, "").unwrap();
            assert_eq!(status(&s, "TASK-001"), expected, "{state}");
        }
    }

    #[test]
    fn only_a_code_session_of_a_registered_project_has_a_task() {
        let (s, _home) = new_store();
        session(&s, "chat-none", "");
        say(&s, "chat-none", "no project yet");
        session(&s, "chat-unknown", "nowhere");
        say(&s, "chat-unknown", "a project the store does not hold");
        s.chat_create(&Conversation {
            id: "chat-work".into(),
            title: "The quarter's numbers".into(),
            status: "idle".into(),
            mode: "work".into(),
            created_by: "human".into(),
            ..Conversation::default()
        })
        .unwrap();
        say(&s, "chat-work", "desk work");
        session(&s, "chat-parent", "demo");
        say(&s, "chat-parent", "the parent");
        s.chat_create(&Conversation {
            id: "chat-child".into(),
            title: "A part of it".into(),
            project: "demo".into(),
            status: "idle".into(),
            created_by: "chat-parent".into(),
            parent: "chat-parent".into(),
            ..Conversation::default()
        })
        .unwrap();
        say(
            &s,
            "chat-child",
            "a sub-session is a step of its parent's work",
        );
        let all = tasks(&s);
        assert_eq!(all.len(), 1, "{all:?}");
        assert_eq!(all[0][4], "session:chat-parent");

        // A session that gets its project later is filed then, with the
        // words it began with; one that moves takes its task along.
        s.chat_set_workspace("chat-none", "demo", "/x/demo/w", "hive/chat-none")
            .unwrap();
        let all = tasks(&s);
        assert_eq!(all.len(), 2, "{all:?}");
        assert_eq!(
            (all[1][1].as_str(), all[1][8].as_str()),
            ("demo", "no project yet")
        );
        s.chat_set_workspace("chat-none", "other", "/x/other/w", "hive/chat-none")
            .unwrap();
        assert_eq!(tasks(&s)[1][1], "other");
        // Leaving its worktree (the sweep clears cwd and branch) or naming
        // a project the store does not hold leaves the task where it is.
        s.chat_set_workspace("chat-none", "", "", "").unwrap();
        s.chat_set_workspace("chat-none", "nowhere", "", "")
            .unwrap();
        assert_eq!(tasks(&s)[1][1], "other");
        assert_eq!(tasks(&s).len(), 2);
    }

    #[test]
    fn the_task_keeps_the_sessions_title_without_a_new_revision() {
        let (s, _home) = new_store();
        session(&s, "chat-1", "demo");
        say(&s, "chat-1", "do it");
        assert!(
            s.chat_retitle("chat-1", "Find  why checkout\nflakes")
                .unwrap()
        );
        assert_eq!(tasks(&s)[0][2], "Find why checkout flakes");
        s.chat_set_title("chat-1", &"x".repeat(300)).unwrap();
        let title = tasks(&s)[0][2].clone();
        assert_eq!(
            title.chars().count(),
            200,
            "a task's title is 200 characters at most"
        );
        assert!(title.ends_with('\u{2026}'));
        let revisions: i64 = s
            .conn()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM task_revisions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(revisions, 1, "a new name is not a new brief");
        let created = events(&s).len();
        assert_eq!(created, 1, "and no event: nothing was asked or decided");
    }

    #[test]
    fn a_long_first_message_is_clipped_in_the_brief() {
        let (s, _home) = new_store();
        session(&s, "chat-1", "demo");
        say(&s, "chat-1", &"log line\n".repeat(2000));
        let brief = tasks(&s)[0][8].clone();
        assert_eq!(brief.chars().count(), BRIEF_CHARS);
        assert!(brief.ends_with('\u{2026}'));
    }

    #[test]
    fn the_owners_next_message_moves_the_task_up_the_board() {
        let home = tempfile::tempdir().unwrap();
        let _guard = crate::test_helpers::serial();
        unsafe { std::env::set_var("HIVE_JOB", "") };
        let open = |now: &str| {
            Store::open(Options {
                home: home.path().display().to_string(),
                create: true,
                now: now.into(),
                ..Options::default()
            })
            .unwrap()
        };
        let s = open("2026-12-13T10:00:00Z");
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug, name, path, status, added_at) VALUES ('demo', 'demo', '/x/demo', 'active', ?)",
                [s.now()],
            )
            .unwrap();
        session(&s, "chat-1", "demo");
        say(&s, "chat-1", "do it");
        s.close().unwrap();
        let s = open("2026-12-13T11:30:00Z");
        s.chat_add_message("chat-1", "assistant", "done", &Value::Null)
            .unwrap();
        let updated = |s: &Store| -> String {
            s.conn()
                .unwrap()
                .query_row(
                    "SELECT updated_at FROM tasks WHERE id = 'TASK-001'",
                    [],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert_eq!(
            updated(&s),
            "2026-12-13T10:00:00Z",
            "the agent's reply is not the owner's move"
        );
        say(&s, "chat-1", "one more thing");
        assert_eq!(updated(&s), "2026-12-13T11:30:00Z");
    }

    #[test]
    fn removing_a_session_ends_its_open_task() {
        let (s, _home) = new_store();
        session(&s, "chat-1", "demo");
        say(&s, "chat-1", "do it");
        session(&s, "chat-2", "demo");
        say(&s, "chat-2", "and this");
        s.chat_set_status("chat-2", "closed", "finished").unwrap();
        s.chat_delete("chat-1").unwrap();
        s.chat_delete("chat-2").unwrap();
        assert_eq!(status(&s, "TASK-001"), "cancelled");
        assert_eq!(
            status(&s, "TASK-002"),
            "done",
            "a finished task stays finished"
        );
        let last = events(&s).pop().unwrap();
        assert_eq!(
            (last.1.as_str(), last.2["reason"].as_str()),
            ("task.cancelled", Some(REMOVED_REASON))
        );
    }

    #[test]
    fn reconcile_files_the_open_sessions_of_an_older_store() {
        let (s, _home) = new_store();
        // Sessions from before sessions had tasks: rows with messages and
        // no task, written the way an older binary left them.
        let conn = s.conn().unwrap();
        for (id, status, project, parent) in [
            ("chat-open", "idle", "demo", ""),
            ("chat-asks", "waiting", "demo", ""),
            ("chat-done", "closed", "demo", ""),
            ("chat-away", "archived", "demo", ""),
            ("chat-free", "idle", "", ""),
            ("chat-sub", "idle", "demo", "chat-open"),
        ] {
            conn.execute(
                "INSERT INTO conversations (id, title, project, status, created_by, created_at, updated_at, parent) \
                 VALUES (?1, ?1, ?2, ?3, 'human', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', ?4)",
                params![id, project, status, parent],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO conversation_messages (conversation_id, n, at, role, content, extra) \
                 VALUES (?1, 1, '2026-12-01T00:00:00Z', 'user', 'the first words', '{}')",
                [id],
            )
            .unwrap();
        }
        drop(conn);
        assert_eq!(s.session_tasks_reconcile().unwrap(), 2);
        let all = tasks(&s);
        let of: Vec<(&str, &str)> = all.iter().map(|t| (t[4].as_str(), t[3].as_str())).collect();
        assert_eq!(
            of,
            [
                ("session:chat-asks", "review"),
                ("session:chat-open", "in_progress")
            ],
            "only what is still open; history is not rewritten"
        );
        // A second run looks at the two open tasks and writes nothing.
        let before = events(&s).len();
        assert_eq!(s.session_tasks_reconcile().unwrap(), 2);
        assert_eq!(events(&s).len(), before);
        // A finished session taken up again is filed then.
        s.chat_set_status("chat-done", "running", "").unwrap();
        assert_eq!(tasks(&s).len(), 3);
        assert_eq!(tasks(&s)[2][4], "session:chat-done");
        // A task that fell out of step (a write that failed) is caught up.
        s.conn()
            .unwrap()
            .execute(
                "UPDATE conversations SET status = 'closed' WHERE id = 'chat-open'",
                [],
            )
            .unwrap();
        s.session_tasks_reconcile().unwrap();
        assert_eq!(
            status(&s, &s.chat_get("chat-open").unwrap().unwrap().task_id),
            "done"
        );
    }

    /// A store written by a build from before sessions had tasks has no
    /// `task_id` column: opening it adds the column, and its sessions get
    /// their tasks like any other.
    #[test]
    fn an_older_store_gains_the_column_and_its_sessions_their_tasks() {
        let _guard = crate::test_helpers::serial();
        unsafe { std::env::set_var("HIVE_JOB", "") };
        let home = tempfile::tempdir().unwrap();
        let open = || {
            Store::open(Options {
                home: home.path().display().to_string(),
                create: true,
                now: "2026-12-13T10:00:00Z".into(),
                ..Options::default()
            })
            .unwrap()
        };
        let s = open();
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug, name, path, status, added_at) VALUES ('demo', 'demo', '/x/demo', 'active', ?)",
                [s.now()],
            )
            .unwrap();
        {
            let conn = s.conn().unwrap();
            conn.execute("ALTER TABLE conversations DROP COLUMN task_id", [])
                .unwrap();
            // What the older build wrote: a row and a message, no task.
            conn.execute(
                "INSERT INTO conversations (id, title, project, status, created_by, created_at, updated_at) \
                 VALUES ('chat-old', 'From before', 'demo', 'idle', 'human', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO conversation_messages (conversation_id, n, at, role, content, extra) \
                 VALUES ('chat-old', 1, '2026-12-01T00:00:00Z', 'user', 'the first words', '{}')",
                [],
            )
            .unwrap();
            assert!(!crate::store::has_column(&conn, "conversations", "task_id").unwrap());
        }
        assert!(!s.additive_complete(), "a missing column is seen");
        s.close().unwrap();
        let s = open();
        assert!(crate::store::has_column(&s.conn().unwrap(), "conversations", "task_id").unwrap());
        assert_eq!(s.chat_get("chat-old").unwrap().unwrap().task_id, "");
        assert_eq!(s.session_tasks_reconcile().unwrap(), 1);
        let all = tasks(&s);
        assert_eq!(all.len(), 1, "{all:?}");
        assert_eq!(
            (all[0][4].as_str(), all[0][8].as_str()),
            ("session:chat-old", "the first words")
        );
        assert_eq!(s.chat_get("chat-old").unwrap().unwrap().task_id, all[0][0]);
    }

    #[test]
    fn origins_name_their_session() {
        assert_eq!(session_origin("chat-1"), "session:chat-1");
        assert_eq!(origin_session("session:chat-1"), Some("chat-1"));
        assert_eq!(origin_session("session:"), None);
        assert_eq!(
            origin_session("chat:chat-1"),
            None,
            "a task a session's agent filed is the team's"
        );
        assert_eq!(origin_session(""), None);
        assert_eq!(
            not_session_task("t.origin"),
            "t.origin NOT LIKE 'session:%'"
        );
        assert_eq!(session_task_status("idle", ""), "in_progress");
        assert_eq!(session_task_status("archived", "review"), "cancelled");
    }
}
