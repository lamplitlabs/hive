//! Conversations: the owner's chats with an agent from the hub, and their
//! messages. See `chat_ddl.rs` for the tables.
use crate::store::{Store, input_err};
use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CHAT_STATUSES: &[&str] = &[
    "idle", "running", "waiting", "decision", "ended", "closed", "archived",
];
pub const CHAT_ROLES: &[&str] = &[
    "user",
    "assistant",
    "question",
    "answer",
    "approval",
    "note",
];

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub project: String,
    pub cwd: String,
    pub branch: String,
    pub status: String,
    pub session_id: String,
    pub provider: String,
    pub model: String,
    /// The reasoning effort the agent runs with; empty for the provider's
    /// default.
    pub reasoning: String,
    pub auto_approve: bool,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub last_at: String,
    pub turns: i64,
    pub cost: f64,
    pub note: String,
    /// The conversation this one is a sub-conversation of (its agent
    /// started it and hears how it ends); empty at the top level.
    #[serde(default)]
    pub parent: String,
    /// True once the owner named the conversation by hand: the title then
    /// stays as written, and the agent's retitling after a reply leaves it.
    #[serde(default)]
    pub title_owner: bool,
    /// True when the conversation runs in lockdown (sandbox) mode: the agent
    /// works with the network off and writes confined to its worktree,
    /// without web, MCP or credential access; only work inside the sandbox.
    #[serde(default)]
    pub lockdown: bool,
    /// What kind of work the conversation is ([`CHAT_MODES`]): `code` is a
    /// project's code on a branch of its own; `work` is desk work on the
    /// owner's files (spreadsheets, documents, slides) in a folder, with
    /// no project, no branch and no pull request.
    #[serde(default = "code_mode")]
    pub mode: String,
    /// The folder the owner picked for a `work` conversation, as they named
    /// it; empty when the conversation works in a folder of its own.
    #[serde(default)]
    pub folder: String,
    /// The Work project (`work_projects.id`, WP-001) a `work` conversation
    /// belongs to: its sessions share one memory and know of each other.
    /// Empty for a session in no project and for every `code` one.
    #[serde(default)]
    pub work_project: String,
    /// The owner's original job, independent of the transcript and title.
    /// Only the flag belongs in conversation summaries, never the job text.
    #[serde(skip)]
    pub reusable_job: String,
    /// The task that is this session's work (`TASK-012`), kept by the store
    /// itself ([`Store::session_task_sync`]): the Tasks page lists it and it
    /// follows the session. Empty for a session that has none - one in no
    /// project, a `work` one, a sub-session.
    #[serde(default)]
    pub task_id: String,
}

/// The row note of a conversation the owner finished.
pub const CLOSED_BY_OWNER_NOTE: &str = "closed by you";

/// The kinds of work a conversation can be; the first is the default.
pub const CHAT_MODES: &[&str] = &["code", "work"];

fn code_mode() -> String {
    CHAT_MODES[0].to_string()
}

/// `mode` as the store keeps it: empty reads as `code`, anything else must
/// be one of [`CHAT_MODES`].
pub fn chat_mode(mode: &str) -> Result<String> {
    let mode = mode.trim();
    if mode.is_empty() {
        return Ok(code_mode());
    }
    if !CHAT_MODES.contains(&mode) {
        return Err(input_err(format!(
            "session mode {mode:?} is not one of {}",
            CHAT_MODES.join(", ")
        )));
    }
    Ok(mode.to_string())
}

impl Conversation {
    /// True for desk work on the owner's files, false for a project's code.
    pub fn is_work(&self) -> bool {
        self.mode == "work"
    }

    pub fn is_reusable_agent(&self) -> bool {
        !self.reusable_job.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct ConversationMessage {
    pub conversation_id: String,
    pub n: i64,
    pub at: String,
    pub role: String,
    pub content: String,
    pub extra: Value,
}

const CHAT_COLS: &str = "id, title, project, cwd, branch, status, session_id, provider, model, auto_approve, created_by, created_at, updated_at, last_at, turns, cost, note, reasoning, parent, title_owner, lockdown, mode, folder, work_project, task_id, reusable_job";
const MESSAGE_COLS: &str = "conversation_id, n, at, role, content, extra";
/// When a conversation last moved: its newest message, else its last change.
const CHAT_MOVED: &str = "COALESCE(NULLIF(last_at, ''), updated_at)";

/// [`CHAT_MOVED`] of a row already read.
pub fn chat_moved(c: &Conversation) -> &str {
    if c.last_at.is_empty() {
        &c.updated_at
    } else {
        &c.last_at
    }
}

fn scan_chat(r: &rusqlite::Row<'_>) -> rusqlite::Result<Conversation> {
    let auto: i64 = r.get(9)?;
    let title_owner: i64 = r.get(19)?;
    let lockdown: i64 = r.get(20)?;
    Ok(Conversation {
        id: r.get(0)?,
        title: r.get(1)?,
        project: r.get(2)?,
        cwd: r.get(3)?,
        branch: r.get(4)?,
        status: r.get(5)?,
        session_id: r.get(6)?,
        provider: r.get(7)?,
        model: r.get(8)?,
        auto_approve: auto != 0,
        created_by: r.get(10)?,
        created_at: r.get(11)?,
        updated_at: r.get(12)?,
        last_at: r.get(13)?,
        turns: r.get(14)?,
        cost: r.get(15)?,
        note: r.get(16)?,
        reasoning: r.get(17)?,
        parent: r.get(18)?,
        title_owner: title_owner != 0,
        lockdown: lockdown != 0,
        mode: r.get(21)?,
        folder: r.get(22)?,
        work_project: r.get(23)?,
        task_id: r.get(24)?,
        reusable_job: r.get(25)?,
    })
}

fn scan_message(r: &rusqlite::Row<'_>) -> rusqlite::Result<ConversationMessage> {
    let extra: String = r.get(5)?;
    Ok(ConversationMessage {
        conversation_id: r.get(0)?,
        n: r.get(1)?,
        at: r.get(2)?,
        role: r.get(3)?,
        content: r.get(4)?,
        extra: serde_json::from_str(&extra).unwrap_or(Value::Object(Default::default())),
    })
}

impl Store {
    /// Rebuilds a `conversations` table whose CHECK would refuse the
    /// newest status. `conversation_messages` references the
    /// table, so it cannot be moved aside by name like `WIDENED_CHECKS`
    /// does (the rename would follow into the children's constraint): the
    /// current shape is built beside it, the rows copied over by column
    /// name, the old table dropped and the new one renamed into place, with
    /// foreign keys off for the span so the messages stay where they are.
    pub(crate) fn widen_chat_statuses(&self) -> Result<()> {
        use crate::store::{table_columns, table_present, table_sql_has};
        let conn = self.conn()?;
        if !table_present(&conn, "conversations")?
            || table_sql_has(&conn, "conversations", crate::chat_ddl::CHAT_STATUS_MARKER)?
        {
            return Ok(());
        }
        let create = crate::chat_ddl::CHAT_DDL[0].replacen(
            "CREATE TABLE IF NOT EXISTS conversations (",
            "CREATE TABLE conversations_widened (",
            1,
        );
        conn.pragma_update(None, "foreign_keys", 0)?;
        let rebuilt = (|| -> Result<()> {
            conn.execute_batch("BEGIN IMMEDIATE; DROP TABLE IF EXISTS conversations_widened;")?;
            let work = (|| -> Result<i64> {
                conn.execute_batch(&create)?;
                let old = table_columns(&conn, "conversations")?;
                let shared = table_columns(&conn, "conversations_widened")?
                    .into_iter()
                    .filter(|c| old.contains(c))
                    .collect::<Vec<_>>()
                    .join(", ");
                let rows = conn.execute(
                    &format!(
                        "INSERT INTO conversations_widened ({shared}) SELECT {shared} FROM conversations"
                    ),
                    [],
                )?;
                conn.execute_batch(
                    "DROP TABLE conversations; ALTER TABLE conversations_widened RENAME TO conversations;",
                )?;
                for stmt in crate::chat_ddl::CHAT_DDL {
                    conn.execute(stmt, [])?;
                }
                crate::store::event_insert(
                    &conn,
                    &self.now(),
                    "hive",
                    "schema.widened",
                    "conversations",
                    &format!("rows={rows}"),
                )?;
                Ok(rows as i64)
            })();
            match work {
                Ok(_) => Ok(conn.execute_batch("COMMIT")?),
                Err(e) => {
                    let _ = conn.execute_batch("ROLLBACK");
                    Err(e)
                }
            }
        })();
        let restored = conn.pragma_update(None, "foreign_keys", 1);
        rebuilt?;
        Ok(restored?)
    }

    /// Records a new conversation; `c.id` is the caller's, the clock stamps
    /// fill in.
    pub fn chat_create(&self, c: &Conversation) -> Result<Conversation> {
        if c.id.trim().is_empty() {
            return Err(input_err("conversation id is empty"));
        }
        if !CHAT_STATUSES.contains(&c.status.as_str()) {
            return Err(input_err(format!(
                "conversation status {:?} is not one of {}",
                c.status,
                CHAT_STATUSES.join(", ")
            )));
        }
        let mode = chat_mode(&c.mode)?;
        if c.is_reusable_agent() && (mode != "work" || !c.parent.is_empty()) {
            return Err(input_err(
                "only a top-level Work session can be a reusable agent",
            ));
        }
        if c.is_reusable_agent() && c.reusable_job.trim().is_empty() {
            return Err(input_err("a reusable agent needs a job"));
        }
        if mode != "work" && !c.folder.is_empty() {
            return Err(input_err(
                "only a work session has a folder; a code session works in its project's worktree"
                    .to_string(),
            ));
        }
        if mode == "work" && !c.project.is_empty() {
            return Err(input_err(format!(
                "a work session has no project, and this one names {}",
                c.project
            )));
        }
        if !c.work_project.is_empty() {
            if mode != "work" {
                return Err(input_err(
                    "only a work session belongs to a Work project; a code session has its project's worktree"
                        .to_string(),
                ));
            }
            if self.work_project(&c.work_project)?.is_none() {
                return Err(input_err(format!(
                    "No Work project {}; `GET /api/v1/work/projects` lists them",
                    c.work_project
                )));
            }
        }
        let now = self.now();
        let tx = self.begin()?;
        tx.execute(
            // A session starts with no task: the store files one at its
            // first message (`session_task_sync`), whatever the caller named.
            &format!("INSERT INTO conversations ({CHAT_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, '', ?)"),
            params![
                c.id,
                c.title,
                c.project,
                c.cwd,
                c.branch,
                c.status,
                c.session_id,
                c.provider,
                c.model,
                c.auto_approve as i64,
                c.created_by,
                now,
                now,
                c.last_at,
                c.turns,
                c.cost,
                c.note,
                c.reasoning,
                c.parent,
                c.title_owner as i64,
                c.lockdown as i64,
                mode,
                c.folder,
                c.work_project,
                c.reusable_job.trim()
            ],
        )?;
        tx.commit()?;
        self.chat_get(&c.id)?
            .ok_or_else(|| input_err(format!("conversation {} was not written", c.id)))
    }

    pub fn chat_get(&self, id: &str) -> Result<Option<Conversation>> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                &format!("SELECT {CHAT_COLS} FROM conversations WHERE id = ?"),
                params![id],
                scan_chat,
            )
            .optional()?)
    }

    /// The conversations, newest activity first; archived ones only when
    /// asked for.
    pub fn chat_list(&self, archived: bool, limit: i64) -> Result<Vec<Conversation>> {
        let conn = self.conn()?;
        let where_ = if archived {
            "WHERE status = 'archived'"
        } else {
            "WHERE status != 'archived'"
        };
        let mut stmt = conn.prepare(&format!(
            "SELECT {CHAT_COLS} FROM conversations {where_} ORDER BY COALESCE(NULLIF(last_at, ''), updated_at) DESC, id DESC LIMIT ?"
        ))?;
        Ok(stmt
            .query_map(params![limit.max(1)], scan_chat)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// The Sessions page's default list (TASK-206): every conversation
    /// still open (not closed, not archived) whatever its age, plus the
    /// closed ones that moved at or after `closed_since` (all of them when
    /// it is empty), at most `limit` of those; newest movement first. An
    /// open session never drops off behind a pile of newer closed ones.
    pub fn chat_list_recent(&self, closed_since: &str, limit: i64) -> Result<Vec<Conversation>> {
        self.chat_list_recent_in("", closed_since, limit)
    }

    /// [`Store::chat_list_recent`] for the conversations of one `mode`
    /// (`code` or `work`); an empty mode is every conversation.
    pub fn chat_list_recent_in(
        &self,
        mode: &str,
        closed_since: &str,
        limit: i64,
    ) -> Result<Vec<Conversation>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {CHAT_COLS} FROM conversations WHERE status NOT IN ('closed','archived') \
             AND (?1 = '' OR mode = ?1) \
             ORDER BY {CHAT_MOVED} DESC, id DESC"
        ))?;
        let mut rows: Vec<Conversation> = stmt
            .query_map(params![mode], scan_chat)?
            .collect::<rusqlite::Result<_>>()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {CHAT_COLS} FROM conversations WHERE status = 'closed' AND {CHAT_MOVED} >= ?1 \
             AND (?3 = '' OR mode = ?3) \
             ORDER BY {CHAT_MOVED} DESC, id DESC LIMIT ?2"
        ))?;
        let closed: Vec<Conversation> = stmt
            .query_map(params![closed_since, limit.max(1), mode], scan_chat)?
            .collect::<rusqlite::Result<_>>()?;
        rows.extend(closed);
        rows.sort_by(|a, b| {
            chat_moved(b)
                .cmp(chat_moved(a))
                .then_with(|| b.id.cmp(&a.id))
        });
        Ok(rows)
    }

    /// One page of the conversations in `status` (`closed` or `archived`),
    /// newest movement first, strictly before the cursor `(at, id)` when
    /// one is given: an empty id means everything that moved before `at`.
    /// Returns up to `limit + 1` rows so the caller can tell there is more.
    pub fn chat_list_page(
        &self,
        status: &str,
        before: Option<(&str, &str)>,
        limit: i64,
    ) -> Result<Vec<Conversation>> {
        self.chat_list_page_in("", status, before, limit)
    }

    /// [`Store::chat_list_page`] for the conversations of one `mode`; an
    /// empty mode is every conversation.
    pub fn chat_list_page_in(
        &self,
        mode: &str,
        status: &str,
        before: Option<(&str, &str)>,
        limit: i64,
    ) -> Result<Vec<Conversation>> {
        let conn = self.conn()?;
        let (at, id) = before.unwrap_or(("", ""));
        let mut stmt = conn.prepare(&format!(
            "SELECT {CHAT_COLS} FROM conversations WHERE status = ?1 \
             AND (?5 = '' OR mode = ?5) \
             AND (?2 = '' OR {CHAT_MOVED} < ?2 OR ({CHAT_MOVED} = ?2 AND id < ?3)) \
             ORDER BY {CHAT_MOVED} DESC, id DESC LIMIT ?4"
        ))?;
        Ok(stmt
            .query_map(params![status, at, id, limit.max(1) + 1, mode], scan_chat)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// How many conversations are in `status`.
    pub fn chat_count(&self, status: &str) -> Result<i64> {
        self.chat_count_in("", status)
    }

    /// [`Store::chat_count`] for the conversations of one `mode`; an empty
    /// mode counts every conversation.
    pub fn chat_count_in(&self, mode: &str, status: &str) -> Result<i64> {
        let conn = self.conn()?;
        Ok(conn.query_row(
            "SELECT count(*) FROM conversations WHERE status = ?1 AND (?2 = '' OR mode = ?2)",
            params![status, mode],
            |r| r.get(0),
        )?)
    }

    /// The work conversations (desk work on the owner's files), newest
    /// movement first, archived ones left out; at most `limit`.
    pub fn chat_list_work(&self, limit: i64) -> Result<Vec<Conversation>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {CHAT_COLS} FROM conversations WHERE mode = 'work' AND status != 'archived' \
             ORDER BY {CHAT_MOVED} DESC, id DESC LIMIT ?"
        ))?;
        Ok(stmt
            .query_map(params![limit.max(1)], scan_chat)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// One page of the Work sessions that are not archived, whatever their
    /// status or age (one the owner finished keeps its place, so there is no
    /// "closed a week ago" to cut the list at): newest movement first,
    /// strictly before the cursor `(at, id)` when one is given, an empty id
    /// meaning everything that moved before `at`. Returns up to `limit + 1`
    /// rows so the caller can tell there is more.
    pub fn chat_list_work_page(
        &self,
        before: Option<(&str, &str)>,
        limit: i64,
    ) -> Result<Vec<Conversation>> {
        let conn = self.conn()?;
        let (at, id) = before.unwrap_or(("", ""));
        let mut stmt = conn.prepare(&format!(
            "SELECT {CHAT_COLS} FROM conversations WHERE mode = 'work' AND status != 'archived' \
             AND (?1 = '' OR {CHAT_MOVED} < ?1 OR ({CHAT_MOVED} = ?1 AND id < ?2)) \
             ORDER BY {CHAT_MOVED} DESC, id DESC LIMIT ?3"
        ))?;
        Ok(stmt
            .query_map(params![at, id, limit.max(1) + 1], scan_chat)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// The sessions of one Work project the owner sees (top level, not
    /// archived), newest movement first; at most `limit`.
    pub fn chat_in_work_project(
        &self,
        work_project: &str,
        limit: i64,
    ) -> Result<Vec<Conversation>> {
        if work_project.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {CHAT_COLS} FROM conversations WHERE work_project = ? AND parent = '' \
             AND status != 'archived' ORDER BY {CHAT_MOVED} DESC, id DESC LIMIT ?"
        ))?;
        Ok(stmt
            .query_map(params![work_project, limit.max(1)], scan_chat)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// How many Work sessions the owner put away: the archived ones at the
    /// top level (a sub-session goes with the session that started it).
    pub fn chat_count_work_archived(&self) -> Result<i64> {
        let conn = self.conn()?;
        Ok(conn.query_row(
            "SELECT count(*) FROM conversations WHERE mode = 'work' AND parent = '' AND status = 'archived'",
            [],
            |r| r.get(0),
        )?)
    }

    /// Opens every top-level Work session that stands closed without the
    /// owner having finished it: only the owner closes one, so the ones
    /// closed by something else before that rule go idle again, their
    /// closing note dropped. Returns how many were reopened; `updated_at`
    /// stays, so nothing moves in the list.
    pub fn chat_reopen_work(&self) -> Result<usize> {
        let conn = self.conn()?;
        Ok(conn.execute(
            "UPDATE conversations SET status = 'idle', note = '' \
             WHERE mode = 'work' AND parent = '' AND status = 'closed' AND note <> ?",
            [CLOSED_BY_OWNER_NOTE],
        )?)
    }

    /// Moves a Work session into the Work project `work_project` (empty:
    /// out of every project), its sub-sessions with it at every depth.
    /// Returns how many rows moved, the session itself included.
    pub fn chat_set_work_project(&self, id: &str, work_project: &str) -> Result<usize> {
        let work_project = work_project.trim();
        let row = self
            .chat_get(id)?
            .ok_or_else(|| input_err(format!("no conversation {id}")))?;
        if !row.is_work() {
            return Err(input_err(format!(
                "session {id} works on a project's code; only a Work session belongs to a Work project"
            )));
        }
        if !work_project.is_empty() && self.work_project(work_project)?.is_none() {
            return Err(input_err(format!(
                "No Work project {work_project}; `GET /api/v1/work/projects` lists them"
            )));
        }
        let now = self.now();
        let tx = self.begin()?;
        let moved = tx.execute(
            "WITH RECURSIVE family(id) AS (\
               SELECT ?1 \
               UNION \
               SELECT c.id FROM conversations c JOIN family f ON c.parent = f.id\
             ) \
             UPDATE conversations SET work_project = ?2, updated_at = ?3 \
             WHERE id IN (SELECT id FROM family) AND mode = 'work' AND work_project != ?2",
            params![id, work_project, now],
        )?;
        tx.commit()?;
        Ok(moved)
    }

    /// The sub-conversations of `parent`, oldest first; archived ones
    /// only when asked for.
    pub fn chat_children(&self, parent: &str, archived: bool) -> Result<Vec<Conversation>> {
        let conn = self.conn()?;
        let where_ = if archived {
            ""
        } else {
            "AND status != 'archived'"
        };
        let mut stmt = conn.prepare(&format!(
            "SELECT {CHAT_COLS} FROM conversations WHERE parent = ? AND parent != '' {where_} ORDER BY created_at, id"
        ))?;
        Ok(stmt
            .query_map(params![parent], scan_chat)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// How many conversations stand above this one: 0 at the top level, 1
    /// for a sub-conversation, and so on up the `parent` links (a missing
    /// parent row ends the count).
    pub fn chat_depth(&self, id: &str) -> Result<usize> {
        let conn = self.conn()?;
        let mut depth = 0;
        let mut at = id.to_string();
        let mut seen = vec![at.clone()];
        loop {
            let parent: Option<String> = conn
                .query_row(
                    "SELECT parent FROM conversations WHERE id = ?",
                    params![at],
                    |r| r.get(0),
                )
                .optional()?;
            match parent {
                Some(p) if !p.is_empty() && !seen.contains(&p) => {
                    depth += 1;
                    seen.push(p.clone());
                    at = p;
                }
                _ => return Ok(depth),
            }
        }
    }

    /// Sets the status and the one-line note that explains it.
    pub fn chat_set_status(&self, id: &str, status: &str, note: &str) -> Result<()> {
        if !CHAT_STATUSES.contains(&status) {
            return Err(input_err(format!(
                "conversation status {status:?} is not one of {}",
                CHAT_STATUSES.join(", ")
            )));
        }
        self.chat_update(id, "status = ?1, note = ?2", params![status, note])?;
        // The session's task follows it: asked, working again, finished.
        self.session_task_follow(id);
        Ok(())
    }

    /// Records the harness session the conversation now runs in.
    pub fn chat_set_session(
        &self,
        id: &str,
        session_id: &str,
        provider: &str,
        model: &str,
    ) -> Result<()> {
        self.chat_update(
            id,
            "session_id = ?1, provider = ?2, model = ?3",
            params![session_id, provider, model],
        )
    }

    /// Moves the conversation into a project's worktree (or out of one).
    pub fn chat_set_workspace(
        &self,
        id: &str,
        project: &str,
        cwd: &str,
        branch: &str,
    ) -> Result<()> {
        self.chat_update(
            id,
            "project = ?1, cwd = ?2, branch = ?3",
            params![project, cwd, branch],
        )?;
        // A session that got its project now has a place for its task, and
        // one that changed project takes its task along.
        self.session_task_follow(id);
        Ok(())
    }

    pub fn chat_set_auto_approve(&self, id: &str, on: bool) -> Result<()> {
        self.chat_update(id, "auto_approve = ?1", params![on as i64])
    }

    /// Lockdown (sandbox) mode for the next turn: on, the agent runs with the
    /// network off and writes confined to its worktree; the runtime restarts
    /// its session like for a model change.
    pub fn chat_set_lockdown(&self, id: &str, on: bool) -> Result<()> {
        self.chat_update(id, "lockdown = ?1", params![on as i64])
    }

    /// The owner names the conversation: the title is kept as written and
    /// marked theirs, so [`Store::chat_retitle`] no longer touches it.
    pub fn chat_set_title(&self, id: &str, title: &str) -> Result<()> {
        self.chat_update(id, "title = ?1, title_owner = 1", params![title.trim()])?;
        self.session_task_follow(id);
        Ok(())
    }

    /// The agent renames the conversation after what it has become, unless
    /// the owner named it by hand. Returns whether the title changed.
    pub fn chat_retitle(&self, id: &str, title: &str) -> Result<bool> {
        let title = title.trim();
        if title.is_empty() {
            return Ok(false);
        }
        let now = self.now();
        let conn = self.conn()?;
        let changed = conn.execute(
            "UPDATE conversations SET title = ?1, updated_at = ?2 \
             WHERE id = ?3 AND title_owner = 0 AND title <> ?1",
            params![title, now, id],
        )?;
        drop(conn);
        if changed > 0 {
            self.session_task_follow(id);
        }
        Ok(changed > 0)
    }

    /// The model the next turn runs on (the runtime restarts its session
    /// onto it with the conversation carried over).
    pub fn chat_set_model(&self, id: &str, model: &str) -> Result<()> {
        self.chat_update(id, "model = ?1", params![model.trim()])
    }

    /// The reasoning effort the next turn runs with (empty: the provider's
    /// default); the runtime restarts its session like for a model change.
    pub fn chat_set_reasoning(&self, id: &str, reasoning: &str) -> Result<()> {
        self.chat_update(id, "reasoning = ?1", params![reasoning.trim()])
    }

    /// Adds a finished turn's cost and count.
    pub fn chat_add_turn(&self, id: &str, cost: f64) -> Result<()> {
        self.chat_update(id, "turns = turns + 1, cost = cost + ?1", params![cost])
    }

    fn chat_update(&self, id: &str, set: &str, values: &[&dyn rusqlite::ToSql]) -> Result<()> {
        let now = self.now();
        let conn = self.conn()?;
        let n = values.len() + 1;
        let mut all: Vec<&dyn rusqlite::ToSql> = values.to_vec();
        all.push(&now);
        let id_index = n + 1;
        all.push(&id);
        let changed = conn.execute(
            &format!("UPDATE conversations SET {set}, updated_at = ?{n} WHERE id = ?{id_index}"),
            all.as_slice(),
        )?;
        if changed == 0 {
            return Err(input_err(format!("conversation {id:?} does not exist")));
        }
        Ok(())
    }

    /// Appends a message and returns it with its number.
    pub fn chat_add_message(
        &self,
        id: &str,
        role: &str,
        content: &str,
        extra: &Value,
    ) -> Result<ConversationMessage> {
        if !CHAT_ROLES.contains(&role) {
            return Err(input_err(format!(
                "message role {role:?} is not one of {}",
                CHAT_ROLES.join(", ")
            )));
        }
        let now = self.now();
        let tx = self.begin()?;
        let n: i64 = tx.query_row(
            "SELECT COALESCE(MAX(n), 0) + 1 FROM conversation_messages WHERE conversation_id = ?",
            params![id],
            |r| r.get(0),
        )?;
        let extra_text = if extra.is_null() {
            "{}".to_string()
        } else {
            extra.to_string()
        };
        tx.execute(
            &format!(
                "INSERT INTO conversation_messages ({MESSAGE_COLS}) VALUES (?, ?, ?, ?, ?, ?)"
            ),
            params![id, n, now, role, content, extra_text],
        )?;
        let changed = tx.execute(
            "UPDATE conversations SET last_at = ?, updated_at = ? WHERE id = ?",
            params![now, now, id],
        )?;
        if changed == 0 {
            return Err(input_err(format!("conversation {id:?} does not exist")));
        }
        tx.commit()?;
        // The owner's first words are the brief of the session's task, so the
        // task is filed once they are here; their later words move it.
        if role == "user" {
            self.session_task_touch(id);
        }
        Ok(ConversationMessage {
            conversation_id: id.to_string(),
            n,
            at: now,
            role: role.to_string(),
            content: content.to_string(),
            extra: extra.clone(),
        })
    }

    /// One message by its sequence number within the conversation.
    pub fn chat_message(&self, id: &str, n: i64) -> Result<Option<ConversationMessage>> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                &format!(
                    "SELECT {MESSAGE_COLS} FROM conversation_messages WHERE conversation_id = ? AND n = ?"
                ),
                params![id, n],
                scan_message,
            )
            .optional()?)
    }

    /// The messages after number `after`, oldest first.
    pub fn chat_messages(&self, id: &str, after: i64) -> Result<Vec<ConversationMessage>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {MESSAGE_COLS} FROM conversation_messages WHERE conversation_id = ? AND n > ? ORDER BY n"
        ))?;
        Ok(stmt
            .query_map(params![id, after], scan_message)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// How a conversation began and where it stands, in its own words:
    /// the owner's first message and the agent's newest reply, each empty
    /// when there is none.
    pub fn chat_gist(&self, id: &str) -> Result<(String, String)> {
        let conn = self.conn()?;
        let one = |role: &str, order: &str| -> Result<String> {
            Ok(conn
                .query_row(
                    &format!(
                        "SELECT content FROM conversation_messages \
                         WHERE conversation_id = ?1 AND role = ?2 ORDER BY n {order} LIMIT 1"
                    ),
                    params![id, role],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or_default())
        };
        Ok((one("user", "ASC")?, one("assistant", "DESC")?))
    }

    /// Removes a conversation and its messages.
    pub fn chat_delete(&self, id: &str) -> Result<()> {
        // Its task is not removed (tasks never are): one still open ends
        // cancelled, like an archived session's.
        self.session_task_end(id);
        let tx = self.begin()?;
        tx.execute(
            "DELETE FROM conversation_messages WHERE conversation_id = ?",
            params![id],
        )?;
        tx.execute("DELETE FROM conversations WHERE id = ?", params![id])?;
        tx.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Options;

    fn new_store() -> (Store, tempfile::TempDir) {
        let _guard = crate::test_helpers::serial();
        // Clear HIVE_JOB so the worker guard does not refuse a store opened
        // inside this job's checkout-adjacent tempdir (every other store
        // module's new_store does this; without it these tests fail under a
        // Hive job whenever they run before a crate that clears it).
        unsafe { std::env::set_var("HIVE_JOB", "") };
        let home = tempfile::tempdir().unwrap();
        let s = Store::open(Options {
            home: home.path().display().to_string(),
            create: true,
            now: "2026-10-19T10:00:00Z".into(),
            ..Options::default()
        })
        .unwrap();
        (s, home)
    }

    fn chat(id: &str) -> Conversation {
        Conversation {
            id: id.into(),
            title: "fix the login".into(),
            status: "idle".into(),
            auto_approve: true,
            ..Conversation::default()
        }
    }

    #[test]
    fn conversations_round_trip_with_messages() {
        let (s, _home) = new_store();
        let c = s.chat_create(&chat("chat-1")).expect("create");
        assert_eq!(c.status, "idle");
        assert!(c.auto_approve);
        assert!(!c.created_at.is_empty());
        let m = s
            .chat_add_message("chat-1", "user", "hello", &Value::Null)
            .expect("message");
        assert_eq!(m.n, 1);
        let m2 = s
            .chat_add_message(
                "chat-1",
                "assistant",
                "hi",
                &serde_json::json!({"session": "hs-1"}),
            )
            .expect("message");
        assert_eq!(m2.n, 2);
        let all = s.chat_messages("chat-1", 0).expect("messages");
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].extra["session"], "hs-1");
        assert_eq!(s.chat_messages("chat-1", 1).expect("after").len(), 1);
        let got = s.chat_get("chat-1").expect("get").expect("row");
        assert_eq!(got.last_at, m2.at);
        s.chat_set_status("chat-1", "waiting", "a question waits")
            .expect("status");
        s.chat_set_workspace("chat-1", "proj", "/tmp/w", "hive/chat-1")
            .expect("workspace");
        s.chat_set_session("chat-1", "hs-2", "fake", "m1")
            .expect("session");
        s.chat_add_turn("chat-1", 0.5).expect("turn");
        s.chat_set_auto_approve("chat-1", false).expect("auto");
        s.chat_set_title("chat-1", " a title ").expect("title");
        let got = s.chat_get("chat-1").expect("get").expect("row");
        assert_eq!(got.status, "waiting");
        assert_eq!(got.note, "a question waits");
        assert_eq!(got.project, "proj");
        assert_eq!(got.branch, "hive/chat-1");
        assert_eq!(got.session_id, "hs-2");
        assert_eq!(got.turns, 1);
        assert_eq!(got.cost, 0.5);
        assert!(!got.auto_approve);
        assert_eq!(got.title, "a title");
        assert!(got.title_owner, "a hand-given title is marked the owner's");
        assert!(!got.lockdown, "a conversation starts outside lockdown");
        s.chat_set_lockdown("chat-1", true).expect("lockdown");
        assert!(s.chat_get("chat-1").unwrap().unwrap().lockdown);
        s.chat_set_lockdown("chat-1", false).expect("lockdown off");
        assert!(!s.chat_get("chat-1").unwrap().unwrap().lockdown);
        let locked = s
            .chat_create(&Conversation {
                lockdown: true,
                ..chat("chat-locked")
            })
            .expect("create locked");
        assert!(locked.lockdown, "lockdown set at creation is kept");
    }

    #[test]
    fn a_conversation_is_code_or_work_and_the_lists_can_ask_for_one() {
        let (s, _home) = new_store();
        let code = s.chat_create(&chat("chat-code")).expect("create");
        assert_eq!(code.mode, "code", "no mode named is a code conversation");
        assert!(!code.is_work());
        let work = s
            .chat_create(&Conversation {
                mode: "work".into(),
                folder: "/Users/me/Documents/Finance".into(),
                ..chat("chat-work")
            })
            .expect("create work");
        assert!(work.is_work());
        assert_eq!(work.folder, "/Users/me/Documents/Finance");
        let own = s
            .chat_create(&Conversation {
                mode: "work".into(),
                ..chat("chat-work-own")
            })
            .expect("create work in a folder of its own");
        assert_eq!(own.folder, "");

        let ids = |rows: Vec<Conversation>| {
            let mut ids: Vec<String> = rows.into_iter().map(|c| c.id).collect();
            ids.sort();
            ids
        };
        assert_eq!(
            ids(s.chat_list_recent_in("work", "", 50).unwrap()),
            ["chat-work", "chat-work-own"]
        );
        assert_eq!(
            ids(s.chat_list_recent_in("code", "", 50).unwrap()),
            ["chat-code"]
        );
        assert_eq!(s.chat_list_recent("", 50).unwrap().len(), 3);
        assert_eq!(
            ids(s.chat_list_work(50).unwrap()),
            ["chat-work", "chat-work-own"]
        );

        s.chat_set_status("chat-work", "closed", "done").unwrap();
        s.chat_set_status("chat-code", "closed", "done").unwrap();
        assert_eq!(s.chat_count("closed").unwrap(), 2);
        assert_eq!(s.chat_count_in("work", "closed").unwrap(), 1);
        assert_eq!(s.chat_count_in("code", "closed").unwrap(), 1);
        assert_eq!(
            ids(s.chat_list_page_in("work", "closed", None, 10).unwrap()),
            ["chat-work"]
        );
        assert_eq!(s.chat_list_page("closed", None, 10).unwrap().len(), 2);
        s.chat_set_status("chat-work", "archived", "").unwrap();
        assert_eq!(
            ids(s.chat_list_work(50).unwrap()),
            ["chat-work-own"],
            "an archived work conversation is put away"
        );

        // What the store refuses: a mode it does not know, a folder on a
        // code conversation, a project on a work one.
        let refused = |c: Conversation| s.chat_create(&c).unwrap_err().to_string();
        let e = refused(Conversation {
            mode: "play".into(),
            ..chat("chat-x1")
        });
        assert!(e.contains("is not one of code, work"), "{e}");
        let e = refused(Conversation {
            folder: "/tmp/f".into(),
            ..chat("chat-x2")
        });
        assert!(e.contains("only a work session has a folder"), "{e}");
        let e = refused(Conversation {
            mode: "work".into(),
            project: "proj".into(),
            ..chat("chat-x3")
        });
        assert!(e.contains("a work session has no project"), "{e}");
        assert_eq!(chat_mode("").unwrap(), "code");
        assert_eq!(chat_mode(" work ").unwrap(), "work");
    }

    #[test]
    fn the_agent_retitles_until_the_owner_names_the_conversation() {
        let (s, _home) = new_store();
        let c = s.chat_create(&chat("chat-1")).expect("create");
        assert!(
            !c.title_owner,
            "a fresh conversation's title is the agent's"
        );
        assert!(
            s.chat_retitle("chat-1", " Login fix ").expect("retitle"),
            "a new title is written"
        );
        let got = s.chat_get("chat-1").unwrap().unwrap();
        assert_eq!(got.title, "Login fix");
        assert!(!got.title_owner);
        assert!(
            !s.chat_retitle("chat-1", "Login fix").expect("same"),
            "the same title again is not a change"
        );
        assert!(!s.chat_retitle("chat-1", "   ").expect("blank"));
        assert_eq!(s.chat_get("chat-1").unwrap().unwrap().title, "Login fix");

        s.chat_set_title("chat-1", "My name").expect("owner");
        assert!(
            !s.chat_retitle("chat-1", "Something else").expect("kept"),
            "the owner's title is left alone"
        );
        let got = s.chat_get("chat-1").unwrap().unwrap();
        assert_eq!(got.title, "My name");
        assert!(got.title_owner);
        assert!(!s.chat_retitle("chat-missing", "x").expect("missing"));
    }

    #[test]
    fn list_hides_archived_and_rejects_bad_values() {
        let (s, _home) = new_store();
        s.chat_create(&chat("chat-a")).expect("a");
        s.chat_create(&chat("chat-b")).expect("b");
        s.chat_set_status("chat-a", "archived", "")
            .expect("archive");
        let open = s.chat_list(false, 10).expect("list");
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].id, "chat-b");
        let archived = s.chat_list(true, 10).expect("archived");
        assert_eq!(archived.len(), 1);
        assert_eq!(archived[0].id, "chat-a");
        assert!(s.chat_set_status("chat-a", "gone", "").is_err());
        assert!(
            s.chat_add_message("chat-a", "robot", "x", &Value::Null)
                .is_err()
        );
        assert!(
            s.chat_add_message("chat-zzz", "user", "x", &Value::Null)
                .is_err()
        );
        assert!(s.chat_set_title("chat-zzz", "t").is_err());
        s.chat_delete("chat-a").expect("delete");
        assert!(s.chat_get("chat-a").expect("get").is_none());
    }

    /// TASK-206: the default list keeps every open conversation whatever
    /// its age, cuts the closed ones to a window, and the pages walk back
    /// through the closed (or archived) ones, each row once.
    #[test]
    fn recent_list_keeps_open_rows_and_pages_walk_back_once() {
        let (s, _home) = new_store();
        let at = |n: i64| format!("2026-10-{:02}T{:02}:00:00Z", 1 + n / 24, n % 24);
        // An open session older than 250 newer closed ones.
        s.chat_create(&Conversation {
            last_at: at(0),
            ..chat("chat-old-open")
        })
        .unwrap();
        for n in 1..=250 {
            s.chat_create(&Conversation {
                status: "closed".into(),
                last_at: at(n),
                ..chat(&format!("chat-closed-{n:03}"))
            })
            .unwrap();
        }
        // Two rows moved in the same second: the id breaks the tie.
        for id in ["chat-tie-a", "chat-tie-b"] {
            s.chat_create(&Conversation {
                status: "closed".into(),
                last_at: at(100),
                ..chat(id)
            })
            .unwrap();
        }
        s.chat_create(&Conversation {
            status: "archived".into(),
            last_at: at(5),
            ..chat("chat-arch")
        })
        .unwrap();

        let recent = s.chat_list_recent(&at(240), 200).unwrap();
        let ids: Vec<&str> = recent.iter().map(|c| c.id.as_str()).collect();
        assert!(
            ids.contains(&"chat-old-open"),
            "an open session is listed whatever its age"
        );
        assert_eq!(
            ids.len(),
            1 + 11,
            "the open one and the closed ones from the window"
        );
        assert_eq!(ids[0], "chat-closed-250", "newest movement first");
        assert_eq!(*ids.last().unwrap(), "chat-old-open");
        assert!(!ids.contains(&"chat-arch"));
        // Even with no window the closed ones stop at the limit, and the
        // open one is still there.
        let capped = s.chat_list_recent("", 5).unwrap();
        assert_eq!(capped.len(), 6);
        assert!(capped.iter().any(|c| c.id == "chat-old-open"));

        // Walk every closed row back, 50 at a time.
        let mut seen = std::collections::BTreeSet::new();
        let mut cursor: Option<(String, String)> = None;
        let mut pages = 0;
        loop {
            let page = s
                .chat_list_page(
                    "closed",
                    cursor.as_ref().map(|(a, i)| (a.as_str(), i.as_str())),
                    50,
                )
                .unwrap();
            let more = page.len() > 50;
            for c in page.iter().take(50) {
                assert!(seen.insert(c.id.clone()), "{} came twice", c.id);
                assert_eq!(c.status, "closed");
            }
            pages += 1;
            if !more {
                break;
            }
            let last = &page[49];
            cursor = Some((chat_moved(last).to_string(), last.id.clone()));
        }
        assert_eq!(seen.len(), 252);
        assert_eq!(pages, 6);
        assert_eq!(s.chat_count("closed").unwrap(), 252);
        // A bare time cursor: everything that moved before it.
        let older = s.chat_list_page("closed", Some((&at(3), "")), 50).unwrap();
        assert_eq!(
            older.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            vec!["chat-closed-002", "chat-closed-001"]
        );
        let archived = s.chat_list_page("archived", None, 50).unwrap();
        assert_eq!(archived.len(), 1);
        assert_eq!(archived[0].id, "chat-arch");
    }

    #[test]
    fn closed_and_reasoning_round_trip() {
        let (s, _home) = new_store();
        s.chat_create(&chat("chat-c")).expect("c");
        s.chat_set_status("chat-c", "closed", "done: the login works")
            .expect("closed");
        s.chat_set_reasoning("chat-c", " high ").expect("reasoning");
        let got = s.chat_get("chat-c").expect("get").expect("row");
        assert_eq!(got.status, "closed");
        assert_eq!(got.reasoning, "high");
        // Closed conversations stay in the open list; archived leave it.
        assert_eq!(s.chat_list(false, 10).expect("list").len(), 1);
        let made = s
            .chat_create(&Conversation {
                reasoning: "low".into(),
                ..chat("chat-d")
            })
            .expect("d");
        assert_eq!(made.reasoning, "low");
    }

    /// A sub-conversation keeps its parent's id; the parent lists its
    /// children (archived ones on request) and the depth counts the links
    /// up to the top.
    #[test]
    fn sub_conversations_link_to_their_parent() {
        let (s, _home) = new_store();
        let top = s.chat_create(&chat("chat-top")).expect("top");
        assert_eq!(top.parent, "");
        let child = s
            .chat_create(&Conversation {
                parent: "chat-top".into(),
                ..chat("chat-child")
            })
            .expect("child");
        assert_eq!(child.parent, "chat-top");
        s.chat_create(&Conversation {
            parent: "chat-top".into(),
            ..chat("chat-child-2")
        })
        .expect("child 2");
        s.chat_set_status("chat-child-2", "archived", "")
            .expect("archive");
        s.chat_create(&Conversation {
            parent: "chat-child".into(),
            ..chat("chat-grandchild")
        })
        .expect("grandchild");
        let open: Vec<String> = s
            .chat_children("chat-top", false)
            .expect("children")
            .into_iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(open, ["chat-child"]);
        let all: Vec<String> = s
            .chat_children("chat-top", true)
            .expect("children")
            .into_iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(all, ["chat-child", "chat-child-2"]);
        assert!(
            s.chat_children("chat-grandchild", true)
                .expect("none")
                .is_empty()
        );
        assert!(
            s.chat_children("", true).expect("no parent").is_empty(),
            "top-level rows are nobody's children"
        );
        assert_eq!(s.chat_depth("chat-top").expect("depth"), 0);
        assert_eq!(s.chat_depth("chat-child").expect("depth"), 1);
        assert_eq!(s.chat_depth("chat-grandchild").expect("depth"), 2);
        assert_eq!(s.chat_depth("chat-missing").expect("depth"), 0);
        // The list still carries every row, children included, each with
        // its parent for the hub to group by.
        let listed = s.chat_list(false, 10).expect("list");
        assert_eq!(listed.len(), 3);
        assert!(
            listed
                .iter()
                .any(|c| c.id == "chat-grandchild" && c.parent == "chat-child")
        );
    }

    fn work_chat(id: &str) -> Conversation {
        Conversation {
            mode: "work".into(),
            ..chat(id)
        }
    }

    #[test]
    fn reusable_agent_job_survives_reopen_and_is_only_for_top_level_work() -> Result<()> {
        let (s, home) = new_store();
        let job = "Organize my notes by topic";
        let mut row = Conversation {
            reusable_job: job.into(),
            ..chat("agent")
        };
        assert!(s.chat_create(&row).is_err());
        row.mode = "work".into();
        row.parent = "parent".into();
        assert!(s.chat_create(&row).is_err());
        row.parent.clear();
        s.chat_create(&row)?;
        s.chat_set_title(&row.id, "Notebook")?;
        s.chat_add_message(&row.id, "user", "Review the changes", &Value::Null)?;
        s.close()?;
        let s = Store::open(Options {
            home: home.path().display().to_string(),
            ..Options::default()
        })?;
        let got = s.chat_get(&row.id)?.unwrap();
        assert!(got.is_reusable_agent());
        assert_eq!(got.reusable_job, job);
        assert_eq!(s.chat_list_work(10)?[0].reusable_job, job);
        assert!(!serde_json::to_string(&got)?.contains(job));
        Ok(())
    }

    #[test]
    fn work_automations_are_idempotent_and_scoped_to_top_level_work() -> Result<()> {
        let (s, _dir) = new_store();
        s.chat_create(&work_chat("a"))?;
        s.chat_create(&work_chat("b"))?;
        s.chat_create(&chat("code"))?;
        s.chat_create(&Conversation {
            parent: "a".into(),
            ..work_chat("child")
        })?;
        let create = |id| s.work_automation_create(id, "title", "prompt", "{}", 10);
        for id in ["code", "child", "missing"] {
            assert!(create(id).is_err());
        }
        s.chat_set_status("a", "running", "")?;
        s.set_setting("human", "schedule.max_per_project", "1")?;
        let a = create("a")?;
        let b = create("b")?;
        let another = || s.work_automation_create("a", "title", "different", "{}", 10);
        assert!(another().is_err());
        assert_eq!(s.work_automation_create("a", "new", "prompt", "{}", 25)?, a);
        assert_eq!(s.work_automations("a")?, std::slice::from_ref(&a));
        assert!(!s.work_automation_cancel("b", a.id)?);
        assert!(s.work_automation_cancel("a", a.id)?);
        assert_eq!(s.work_automations("b")?, [b]);
        s.set_setting("human", "schedule.max_per_project", "0")?;
        create("a")?;
        another()?;
        assert_eq!(s.work_automations("a")?.len(), 2);
        Ok(())
    }

    #[test]
    fn work_automations_only_claim_each_idle_occurrence_once() -> Result<()> {
        let (s, _dir) = new_store();
        s.chat_create(&work_chat("a"))?;
        let due = s.work_automation_create("a", "title", "prompt", "{}", 10)?;
        assert!(s.work_automations_due(9)?.is_empty());
        assert_eq!(s.work_automations_due(10)?, std::slice::from_ref(&due));
        let claim = |row: &crate::WorkAutomation, next| -> Result<bool> {
            let tx = s.begin()?;
            let won = tx.work_automation_claim(row, next)?;
            if won {
                tx.event("hub", "chat.wake", &row.conversation_id, "prompt")?;
            }
            tx.commit()?;
            Ok(won)
        };
        let tx = s.begin()?;
        assert!(tx.work_automation_claim(&due, None)?);
        tx.event("hub", "chat.wake", "a", "prompt")?;
        tx.rollback()?;
        for status in ["running", "waiting", "closed"] {
            s.chat_set_status("a", status, "")?;
            assert!(s.work_automations_due(10)?.is_empty());
            assert!(!claim(&due, None)?);
        }
        s.chat_set_status("a", "ended", "could not start the agent")?;
        assert_eq!(s.work_automations_due(10)?, std::slice::from_ref(&due));
        assert!(!claim(&due, Some(10))?);
        assert!(claim(&due, Some(20))?);
        assert!(!claim(&due, Some(30))?);
        assert!(!claim(&due, None)?);
        let next = s.work_automations_due(20)?.remove(0);
        assert_eq!(next.next_at, 20);
        assert!(claim(&next, None)?);
        assert!(!claim(&next, None)?);
        let replacement = s.work_automation_create("a", "title", "prompt", "{}", 20)?;
        assert!(replacement.id > next.id);
        assert!(!claim(&next, None)?);
        let wakes: i64 = s.conn()?.query_row(
            "SELECT count(*) FROM events WHERE action = 'chat.wake'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(wakes, 2);
        Ok(())
    }

    #[test]
    fn work_automations_upgrade_and_never_return_after_archive_or_delete() -> Result<()> {
        let (s, _dir) = new_store();
        s.chat_create(&work_chat("a"))?;
        s.conn()?.execute_batch(
            "DROP TRIGGER work_automations_archive;
             DROP TABLE work_automations;
             UPDATE meta SET value = '7' WHERE key = 'records_version';",
        )?;
        s.ensure_records()?;
        let create = || s.work_automation_create("a", "title", "prompt", "{}", 10);
        create()?;
        s.chat_set_status("a", "archived", "")?;
        assert!(create().is_err());
        s.chat_set_status("a", "idle", "")?;
        assert!(s.work_automations("a")?.is_empty());
        create()?;
        s.chat_delete("a")?;
        assert!(s.work_automations("a")?.is_empty());
        Ok(())
    }

    #[test]
    fn decision_widens_the_closed_era_check_and_keeps_sessions_and_children() -> Result<()> {
        let (s, home) = new_store();
        // Recreate the v8 schema, including the indexes and archive trigger.
        {
            let conn = s.conn()?;
            conn.execute("DROP TABLE conversations", [])?;
            for stmt in crate::chat_ddl::CHAT_DDL {
                conn.execute(&stmt.replace("'decision',", ""), [])?;
            }
            assert!(crate::store::table_sql_has(
                &conn,
                "conversations",
                "'closed'"
            )?);
            assert!(!crate::store::table_sql_has(
                &conn,
                "conversations",
                "'decision'"
            )?);
        }
        assert!(!s.additive_complete(), "the CHECK alone needs widening");
        s.conn()?.execute(
            "UPDATE meta SET value = '8' WHERE key = 'records_version'",
            [],
        )?;
        s.chat_create(&chat("done"))?;
        s.chat_set_status("done", "closed", "finished")?;
        s.chat_create(&work_chat("scheduled"))?;
        s.chat_create(&chat("open"))?;
        s.chat_add_message("open", "user", "Which option?", &Value::Null)?;
        s.chat_add_message("open", "assistant", "Pick A.", &Value::Null)?;
        let automation = s.work_automation_create("scheduled", "title", "prompt", "{}", 10)?;
        let before = s.chat_list(false, 10)?;
        let messages = s.chat_messages("open", 0)?;
        s.close()?;

        let s = Store::open(Options {
            home: home.path().display().to_string(),
            ..Options::default()
        })?;
        assert!(s.additive_complete());
        assert_eq!(s.chat_list(false, 10)?, before);
        assert_eq!(s.chat_messages("open", 0)?, messages);
        s.chat_set_status("open", "decision", "Ready to decide")?;
        let recent = s.chat_list_recent("9999", 10)?;
        assert_eq!(recent.len(), 2);
        assert!(
            recent
                .iter()
                .any(|c| c.id == "open" && c.status == "decision")
        );
        assert_eq!(s.work_automations_due(10)?, [automation]);
        s.chat_set_status("scheduled", "archived", "")?;
        assert!(s.work_automations("scheduled")?.is_empty());
        Ok(())
    }

    /// A store from before the `closed` status (and the `reasoning`
    /// column) is rebuilt on open: the conversations and their messages
    /// survive, `closed` is accepted, and it is not rebuilt again.
    #[test]
    fn an_older_conversations_table_is_widened_for_closed() {
        let _serial = crate::test_helpers::serial();
        unsafe { std::env::set_var("HIVE_JOB", "") };
        let dir = tempfile::tempdir().unwrap();
        let open = || {
            Store::open(Options {
                home: dir.path().display().to_string(),
                create: true,
                now: "2026-10-30T10:00:00Z".into(),
                ..Options::default()
            })
            .unwrap()
        };
        let s = open();
        s.chat_create(&chat("chat-old")).expect("create");
        s.chat_add_message("chat-old", "user", "hello", &Value::Null)
            .expect("message");
        s.chat_add_message("chat-old", "assistant", "hi", &Value::Null)
            .expect("message");
        // Give the table the shape a store made before `closed` has: no
        // `closed` in the CHECK, no `reasoning`, `parent`, `title_owner`,
        // `lockdown`, `mode`, `folder`, `work_project`, `reusable_job` or `task_id` column.
        let narrow = crate::chat_ddl::CHAT_DDL[0]
            .replace("'decision',", "")
            .replace("'closed',", "")
            .replace(
                "  reasoning TEXT NOT NULL DEFAULT '',  -- effort the agent runs with; '' = the provider's default\n",
                "",
            )
            .replace(
                "  note TEXT NOT NULL DEFAULT '',       -- why it ended or waits, one line\n  parent TEXT NOT NULL DEFAULT '',     -- the conversation this one is a sub-conversation of; '' = top level\n  title_owner INTEGER NOT NULL DEFAULT 0, -- 1 once the owner named it by hand; the agent then leaves the title\n  lockdown INTEGER NOT NULL DEFAULT 0, -- 1 = sandbox: the agent works offline, confined to its worktree\n  mode TEXT NOT NULL DEFAULT 'code',   -- code = a project's code on a branch; work = desk work on the owner's files\n  folder TEXT NOT NULL DEFAULT '',     -- work: the folder the owner picked; '' = a folder of the session's own\n  work_project TEXT NOT NULL DEFAULT '', -- work: the Work project (work_projects.id) the session belongs to; '' = none\n  reusable_job TEXT NOT NULL DEFAULT '', -- original job of a reusable Work agent; '' = ordinary session\n  task_id TEXT NOT NULL DEFAULT ''     -- the task that is this session's work (tasks.origin = session:<id>); '' = none\n",
                "  note TEXT NOT NULL DEFAULT ''\n",
            )
            .replacen(
                "CREATE TABLE IF NOT EXISTS conversations (",
                "CREATE TABLE conversations_old (",
                1,
            );
        assert!(!narrow.contains("reasoning"), "{narrow}");
        assert!(!narrow.contains("parent"), "{narrow}");
        assert!(!narrow.contains("title_owner"), "{narrow}");
        assert!(!narrow.contains("lockdown"), "{narrow}");
        assert!(!narrow.contains(" mode TEXT"), "{narrow}");
        assert!(!narrow.contains(" folder TEXT"), "{narrow}");
        assert!(!narrow.contains("work_project"), "{narrow}");
        assert!(!narrow.contains("task_id"), "{narrow}");
        {
            let conn = s.conn().unwrap();
            conn.pragma_update(None, "foreign_keys", 0).unwrap();
            let cols = "id, title, project, cwd, branch, status, session_id, provider, model, auto_approve, created_by, created_at, updated_at, last_at, turns, cost, note";
            conn.execute_batch(&format!(
                "BEGIN; {narrow}; INSERT INTO conversations_old ({cols}) SELECT {cols} FROM conversations; \
                 DROP TABLE conversations; ALTER TABLE conversations_old RENAME TO conversations; \
                 UPDATE meta SET value = '6' WHERE key = 'records_version'; COMMIT;"
            ))
            .unwrap();
            conn.pragma_update(None, "foreign_keys", 1).unwrap();
            assert!(!crate::store::table_sql_has(&conn, "conversations", "'closed'").unwrap());
            assert!(!crate::store::has_column(&conn, "conversations", "reasoning").unwrap());
            assert!(!crate::store::has_column(&conn, "conversations", "parent").unwrap());
            assert!(!crate::store::has_column(&conn, "conversations", "title_owner").unwrap());
            assert!(!crate::store::has_column(&conn, "conversations", "lockdown").unwrap());
            assert!(!crate::store::has_column(&conn, "conversations", "mode").unwrap());
            assert!(!crate::store::has_column(&conn, "conversations", "folder").unwrap());
        }
        s.close().unwrap();
        let s = open();
        {
            let conn = s.conn().unwrap();
            assert!(crate::store::table_sql_has(&conn, "conversations", "'closed'").unwrap());
            assert!(crate::store::has_column(&conn, "conversations", "reasoning").unwrap());
            assert!(crate::store::has_column(&conn, "conversations", "parent").unwrap());
            assert!(crate::store::has_column(&conn, "conversations", "title_owner").unwrap());
            assert!(crate::store::has_column(&conn, "conversations", "lockdown").unwrap());
            assert!(crate::store::has_column(&conn, "conversations", "mode").unwrap());
            assert!(crate::store::has_column(&conn, "conversations", "folder").unwrap());
            assert!(crate::store::has_column(&conn, "conversations", "work_project").unwrap());
            assert!(crate::store::has_column(&conn, "conversations", "task_id").unwrap());
            assert!(crate::store::table_present(&conn, "work_projects").unwrap());
            assert!(!crate::store::table_present(&conn, "conversations_widened").unwrap());
            let fk: i64 = conn
                .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(fk, 0, "the messages still point at their conversation");
            let widened: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM events WHERE action = 'schema.widened' AND subject = 'conversations' AND detail = 'rows=1'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(widened, 1);
        }
        let got = s.chat_get("chat-old").expect("get").expect("row");
        assert_eq!(got.title, "fix the login");
        assert_eq!(got.reasoning, "");
        assert!(!got.lockdown);
        assert!(!got.is_reusable_agent());
        assert_eq!(
            (got.mode.as_str(), got.folder.as_str()),
            ("code", ""),
            "a conversation from before the modes is a code one"
        );
        assert_eq!(s.chat_messages("chat-old", 0).expect("messages").len(), 2);
        s.chat_set_status("chat-old", "closed", "done")
            .expect("closed");
        assert!(s.additive_complete());
        s.close().unwrap();
        let s = open();
        let again: i64 = s
            .conn()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM events WHERE action = 'schema.widened' AND subject = 'conversations'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(again, 1, "a widened table is not rebuilt again");
    }
}
