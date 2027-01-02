//! Work projects: the owner's way to keep the Work sessions of one piece of
//! desk work together (a tax year, a client, a house move). A project has a
//! name, optionally a folder its sessions start in and a note in the owner's
//! words on what it is about; its sessions (`conversations.work_project`)
//! share one memory file and are told of each other. It is not a Code
//! project: no repository, no board, no lead. See `chat_ddl.rs` for the
//! table.
use crate::store::{Store, input_err};
use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

/// The most characters a Work project's name keeps.
pub const WORK_PROJECT_NAME_MAX: usize = 80;
/// The most characters of the owner's note on a Work project: it is read
/// into the brief of every session of the project.
pub const WORK_PROJECT_NOTE_MAX: usize = 2000;
/// The `meta` key of the highest number a Work project id was ever given,
/// so the id of a removed project is never handed to a new one: an event,
/// a transcript note or a memory file that names it keeps meaning the
/// project that is gone.
const LAST_ID_KEY: &str = "work_projects.last_id";
const ID_PREFIX: &str = "WP-";

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct WorkProject {
    /// `WP-001`.
    pub id: String,
    pub name: String,
    /// The folder a session of the project starts in when the owner names
    /// none; empty when each session picks.
    pub folder: String,
    /// The owner's words on what the project is about.
    pub note: String,
    pub created_at: String,
    pub updated_at: String,
}

/// A Work project as the list shows it: with how many of its sessions are
/// in sight (top level, not archived) and when the newest of them moved.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct WorkProjectListed {
    #[serde(flatten)]
    pub project: WorkProject,
    pub sessions: i64,
    /// Empty when the project has no session in sight.
    pub last_at: String,
}

const COLS: &str = "id, name, folder, note, created_at, updated_at";

fn scan(r: &rusqlite::Row<'_>) -> rusqlite::Result<WorkProject> {
    Ok(WorkProject {
        id: r.get(0)?,
        name: r.get(1)?,
        folder: r.get(2)?,
        note: r.get(3)?,
        created_at: r.get(4)?,
        updated_at: r.get(5)?,
    })
}

/// The name as the store keeps it: trimmed, one line of 1 to
/// [`WORK_PROJECT_NAME_MAX`] characters.
pub fn work_project_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(input_err(
            "A Work project needs a name; give it one of up to 80 characters".to_string(),
        ));
    }
    if name.contains(['\n', '\r']) {
        return Err(input_err(
            "A Work project's name is one line; write the rest in its note".to_string(),
        ));
    }
    let n = name.chars().count();
    if n > WORK_PROJECT_NAME_MAX {
        return Err(input_err(format!(
            "A Work project's name has at most {WORK_PROJECT_NAME_MAX} characters, not {n}; write the rest in its note"
        )));
    }
    Ok(name.to_string())
}

/// The note as the store keeps it: trimmed, at most
/// [`WORK_PROJECT_NOTE_MAX`] characters.
pub fn work_project_note(note: &str) -> Result<String> {
    let note = note.trim();
    let n = note.chars().count();
    if n > WORK_PROJECT_NOTE_MAX {
        return Err(input_err(format!(
            "A Work project's note has at most {WORK_PROJECT_NOTE_MAX} characters, not {n}; keep what every session of the project should know"
        )));
    }
    Ok(note.to_string())
}

/// The key of a Work project's memory file under `~/.hive/memory/`:
/// `WP-001` reads and writes `work-project-wp-001.md`.
pub fn work_project_memory_key(id: &str) -> String {
    format!("work-project-{}", id.trim().to_lowercase())
}

/// Refuses a name another Work project already has, whatever its case.
fn name_free(conn: &rusqlite::Connection, name: &str, but: &str) -> Result<()> {
    let wanted = name.to_lowercase();
    let mut stmt = conn.prepare("SELECT id, name FROM work_projects")?;
    let taken = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    match taken
        .iter()
        .find(|(id, have)| id != but && have.to_lowercase() == wanted)
    {
        Some((id, have)) => Err(input_err(format!(
            "A Work project is already called {have} ({id}); pick another name or use that project"
        ))),
        None => Ok(()),
    }
}

impl Store {
    /// Starts a Work project. `folder` is kept as given: the caller checks
    /// it is a folder a Work session may work in.
    pub fn work_project_create(&self, name: &str, folder: &str, note: &str) -> Result<WorkProject> {
        let name = work_project_name(name)?;
        let note = work_project_note(note)?;
        let now = self.now();
        let tx = self.begin()?;
        name_free(&tx, &name, "")?;
        let next = crate::mcp_servers::next_id(&tx, "work_projects", ID_PREFIX)?;
        let from_rows: i64 = next[ID_PREFIX.len()..].parse().unwrap_or(1);
        let last: i64 = tx
            .query_row("SELECT value FROM meta WHERE key = ?", [LAST_ID_KEY], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let n = from_rows.max(last + 1);
        let id = format!("{ID_PREFIX}{n:03}");
        tx.execute(
            "INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![LAST_ID_KEY, n.to_string()],
        )?;
        tx.execute(
            &format!("INSERT INTO work_projects ({COLS}) VALUES (?, ?, ?, ?, ?, ?)"),
            params![id, name, folder.trim(), note, now, now],
        )?;
        tx.commit()?;
        self.work_project(&id)?
            .ok_or_else(|| input_err(format!("Work project {id} was not written")))
    }

    pub fn work_project(&self, id: &str) -> Result<Option<WorkProject>> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                &format!("SELECT {COLS} FROM work_projects WHERE id = ?"),
                params![id.trim()],
                scan,
            )
            .optional()?)
    }

    /// Every Work project with the count of its sessions in sight (top
    /// level, not archived) and the newest movement among them: the one
    /// worked in last first, then by name.
    pub fn work_projects(&self) -> Result<Vec<WorkProjectListed>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT p.id, p.name, p.folder, p.note, p.created_at, p.updated_at, \
               (SELECT COUNT(*) FROM conversations c \
                 WHERE c.work_project = p.id AND c.parent = '' AND c.status != 'archived'), \
               (SELECT COALESCE(MAX(COALESCE(NULLIF(c.last_at, ''), c.updated_at)), '') FROM conversations c \
                 WHERE c.work_project = p.id AND c.parent = '' AND c.status != 'archived') AS moved \
             FROM work_projects p ORDER BY moved DESC, p.name COLLATE NOCASE, p.id",
        )?;
        Ok(stmt
            .query_map([], |r| {
                Ok(WorkProjectListed {
                    project: scan(r)?,
                    sessions: r.get(6)?,
                    last_at: r.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// One Work project as [`Store::work_projects`] lists it.
    pub fn work_project_listed(&self, id: &str) -> Result<Option<WorkProjectListed>> {
        Ok(self
            .work_projects()?
            .into_iter()
            .find(|p| p.project.id == id.trim()))
    }

    /// Changes what is given of a Work project's name, folder and note; an
    /// empty folder clears it. `folder` is kept as given: the caller checks
    /// it.
    pub fn work_project_update(
        &self,
        id: &str,
        name: Option<&str>,
        folder: Option<&str>,
        note: Option<&str>,
    ) -> Result<WorkProject> {
        let id = id.trim();
        let name = name.map(work_project_name).transpose()?;
        let note = note.map(work_project_note).transpose()?;
        let now = self.now();
        let tx = self.begin()?;
        let have = tx
            .query_row(
                &format!("SELECT {COLS} FROM work_projects WHERE id = ?"),
                params![id],
                scan,
            )
            .optional()?
            .ok_or_else(|| input_err(format!("No Work project {id}")))?;
        if let Some(name) = &name {
            name_free(&tx, name, id)?;
        }
        tx.execute(
            "UPDATE work_projects SET name = ?1, folder = ?2, note = ?3, updated_at = ?4 WHERE id = ?5",
            params![
                name.unwrap_or(have.name),
                folder.map(str::trim).unwrap_or(&have.folder),
                note.unwrap_or(have.note),
                now,
                id
            ],
        )?;
        tx.commit()?;
        self.work_project(id)?
            .ok_or_else(|| input_err(format!("Work project {id} was not written")))
    }

    /// Removes a Work project. Its sessions stay, in no project; the count
    /// returned is how many of them were in sight (top level, not
    /// archived), the number the list showed for it. The project's memory
    /// file is the caller's to remove (the hub does).
    pub fn work_project_delete(&self, id: &str) -> Result<i64> {
        let id = id.trim();
        let tx = self.begin()?;
        let there: Option<String> = tx
            .query_row(
                "SELECT id FROM work_projects WHERE id = ?",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        if there.is_none() {
            return Err(input_err(format!("No Work project {id}")));
        }
        let sessions: i64 = tx.query_row(
            "SELECT COUNT(*) FROM conversations WHERE work_project = ? AND parent = '' AND status != 'archived'",
            params![id],
            |r| r.get(0),
        )?;
        tx.execute(
            "UPDATE conversations SET work_project = '' WHERE work_project = ?",
            params![id],
        )?;
        tx.execute("DELETE FROM work_projects WHERE id = ?", params![id])?;
        tx.commit()?;
        Ok(sessions)
    }

    /// The sessions of a Work project the owner sees (top level, not
    /// archived), newest movement first; at most `limit`.
    pub fn work_project_sessions(
        &self,
        id: &str,
        limit: i64,
    ) -> Result<Vec<crate::chat::Conversation>> {
        self.chat_in_work_project(id.trim(), limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::Conversation;
    use crate::store::Options;

    fn new_store() -> (Store, tempfile::TempDir) {
        let _guard = crate::test_helpers::serial();
        // Clear HIVE_JOB so the worker guard does not refuse a store opened
        // in a tempdir under a Hive job (as every store module's does).
        unsafe { std::env::set_var("HIVE_JOB", "") };
        let home = tempfile::tempdir().unwrap();
        let s = Store::open(Options {
            home: home.path().display().to_string(),
            create: true,
            ..Options::default()
        })
        .unwrap();
        (s, home)
    }

    fn work(id: &str, wp: &str) -> Conversation {
        Conversation {
            id: id.into(),
            title: "sort the receipts".into(),
            status: "idle".into(),
            mode: "work".into(),
            work_project: wp.into(),
            auto_approve: true,
            ..Conversation::default()
        }
    }

    #[test]
    fn a_work_project_is_made_listed_changed_and_removed() {
        let (s, _home) = new_store();
        let tax = s
            .work_project_create("  Tax 2026 ", "/Users/me/Documents/Tax", " the return ")
            .expect("create");
        assert_eq!(tax.id, "WP-001");
        assert_eq!(tax.name, "Tax 2026");
        assert_eq!(tax.folder, "/Users/me/Documents/Tax");
        assert_eq!(tax.note, "the return");
        let house = s.work_project_create("House move", "", "").expect("second");
        assert_eq!(house.id, "WP-002");
        assert_eq!(work_project_memory_key(&house.id), "work-project-wp-002");

        // A name is one line of 1 to 80 characters, and no two projects
        // share one, whatever the case.
        for (bad, says) in [
            ("   ", "needs a name"),
            ("two\nlines", "one line"),
            (&"n".repeat(81), "at most 80 characters, not 81"),
            ("tax 2026", "already called Tax 2026 (WP-001)"),
        ] {
            let err = s.work_project_create(bad, "", "").unwrap_err().to_string();
            assert!(err.contains(says), "{bad:?}: {err}");
        }
        assert!(
            s.work_project_create("x", "", &"n".repeat(WORK_PROJECT_NOTE_MAX + 1))
                .unwrap_err()
                .to_string()
                .contains("at most 2000 characters")
        );

        // Sessions: only top-level ones that are not archived count, and
        // the newest movement among them orders the list.
        s.chat_create(&work("chat-a", &tax.id)).expect("a");
        s.chat_create(&work("chat-b", &tax.id)).expect("b");
        s.chat_create(&Conversation {
            parent: "chat-a".into(),
            ..work("chat-a-sub", &tax.id)
        })
        .expect("sub");
        s.chat_create(&work("chat-put-away", &tax.id)).expect("c");
        s.chat_set_status("chat-put-away", "archived", "")
            .expect("archive");
        let listed = s.work_projects().expect("list");
        assert_eq!(
            listed
                .iter()
                .map(|p| (p.project.id.as_str(), p.sessions))
                .collect::<Vec<_>>(),
            [("WP-001", 2), ("WP-002", 0)]
        );
        assert!(!listed[0].last_at.is_empty());
        assert_eq!(listed[1].last_at, "");
        assert_eq!(
            s.work_project_sessions(&tax.id, 12)
                .expect("sessions")
                .len(),
            2
        );
        // A session cannot name a project that is not there, and a code
        // session has none.
        assert!(
            s.chat_create(&work("chat-x", "WP-009"))
                .unwrap_err()
                .to_string()
                .contains("No Work project WP-009")
        );
        assert!(
            s.chat_create(&Conversation {
                mode: "code".into(),
                ..work("chat-y", &tax.id)
            })
            .unwrap_err()
            .to_string()
            .contains("only a work session belongs to a Work project")
        );

        // Each of name, folder and note changes alone; an empty folder
        // clears it; a taken name is refused, its own is not.
        let changed = s
            .work_project_update(&tax.id, Some("Tax 2027"), None, None)
            .expect("rename");
        assert_eq!(
            (
                changed.name.as_str(),
                changed.folder.as_str(),
                changed.note.as_str()
            ),
            ("Tax 2027", "/Users/me/Documents/Tax", "the return")
        );
        let changed = s
            .work_project_update(&tax.id, None, Some(""), Some("for the accountant"))
            .expect("folder and note");
        assert_eq!(
            (
                changed.name.as_str(),
                changed.folder.as_str(),
                changed.note.as_str()
            ),
            ("Tax 2027", "", "for the accountant")
        );
        s.work_project_update(&tax.id, Some("TAX 2027"), None, None)
            .expect("its own name in another case");
        assert!(
            s.work_project_update(&tax.id, Some("house MOVE"), None, None)
                .unwrap_err()
                .to_string()
                .contains("already called House move (WP-002)")
        );
        assert!(
            s.work_project_update("WP-077", Some("x"), None, None)
                .unwrap_err()
                .to_string()
                .contains("No Work project WP-077")
        );

        // Removing it keeps its sessions, in no project, and its number is
        // never given to another project.
        assert_eq!(s.work_project_delete(&tax.id).expect("delete"), 2);
        for id in ["chat-a", "chat-b", "chat-a-sub", "chat-put-away"] {
            assert_eq!(s.chat_get(id).unwrap().unwrap().work_project, "", "{id}");
        }
        assert!(s.work_project(&tax.id).unwrap().is_none());
        assert!(s.work_project_delete(&tax.id).is_err());
        s.work_project_delete(&house.id).expect("delete the last");
        assert_eq!(
            s.work_project_create("Fresh", "", "").expect("third").id,
            "WP-003"
        );
    }

    #[test]
    fn a_session_moves_between_work_projects_with_its_sub_sessions() {
        let (s, _home) = new_store();
        let tax = s.work_project_create("Tax", "", "").unwrap();
        let house = s.work_project_create("House", "", "").unwrap();
        s.chat_create(&work("chat-a", "")).unwrap();
        s.chat_create(&Conversation {
            parent: "chat-a".into(),
            ..work("chat-a-1", "")
        })
        .unwrap();
        s.chat_create(&Conversation {
            parent: "chat-a-1".into(),
            ..work("chat-a-1-1", "")
        })
        .unwrap();
        s.chat_create(&work("chat-other", &house.id)).unwrap();
        s.chat_create(&Conversation {
            id: "chat-code".into(),
            status: "idle".into(),
            ..Conversation::default()
        })
        .unwrap();

        assert_eq!(s.chat_set_work_project("chat-a", &tax.id).unwrap(), 3);
        for id in ["chat-a", "chat-a-1", "chat-a-1-1"] {
            assert_eq!(s.chat_get(id).unwrap().unwrap().work_project, tax.id);
        }
        assert_eq!(
            s.chat_get("chat-other").unwrap().unwrap().work_project,
            house.id
        );
        // Already there: nothing moves.
        assert_eq!(s.chat_set_work_project("chat-a", &tax.id).unwrap(), 0);
        // Out of every project.
        assert_eq!(s.chat_set_work_project("chat-a", "").unwrap(), 3);
        assert_eq!(s.chat_get("chat-a-1-1").unwrap().unwrap().work_project, "");
        assert!(
            s.chat_set_work_project("chat-a", "WP-044")
                .unwrap_err()
                .to_string()
                .contains("No Work project WP-044")
        );
        assert!(
            s.chat_set_work_project("chat-code", &tax.id)
                .unwrap_err()
                .to_string()
                .contains("only a Work session belongs to a Work project")
        );
        assert!(s.chat_set_work_project("chat-nowhere", &tax.id).is_err());
    }

    #[test]
    fn work_sessions_page_whatever_their_status_and_closed_ones_reopen() {
        let _guard = crate::test_helpers::serial();
        unsafe { std::env::set_var("HIVE_JOB", "") };
        let home = tempfile::tempdir().unwrap();
        let open_at = |now: &str| {
            Store::open(Options {
                home: home.path().display().to_string(),
                create: true,
                now: now.into(),
                ..Options::default()
            })
            .unwrap()
        };
        // Five work sessions a day apart, one code session, one archived.
        for day in 1..=5 {
            let s = open_at(&format!("2026-03-0{day}T10:00:00Z"));
            s.chat_create(&work(&format!("chat-w{day}"), "")).unwrap();
            s.close().unwrap();
        }
        let s = open_at("2026-03-06T10:00:00Z");
        s.chat_create(&Conversation {
            id: "chat-code".into(),
            status: "closed".into(),
            ..Conversation::default()
        })
        .unwrap();
        s.chat_create(&work("chat-gone", "")).unwrap();
        s.chat_set_status("chat-gone", "archived", "").unwrap();
        s.close().unwrap();
        // Statuses change without moving the rows in time.
        let s = open_at("2026-03-01T10:00:00Z");
        s.chat_set_status("chat-w1", "closed", "The owner finished it")
            .unwrap();
        let s = open_at("2026-03-02T10:00:00Z");
        s.chat_set_status("chat-w2", "ended", "stopped").unwrap();
        s.chat_create(&Conversation {
            parent: "chat-w2".into(),
            status: "closed".into(),
            note: "Finished".into(),
            ..work("chat-w2-sub", "")
        })
        .unwrap();

        let ids = |rows: &[Conversation]| rows.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
        let first = s.chat_list_work_page(None, 2).unwrap();
        assert_eq!(ids(&first), ["chat-w5", "chat-w4", "chat-w3"], "limit + 1");
        let cursor = (
            crate::chat::chat_moved(&first[1]).to_string(),
            first[1].id.clone(),
        );
        let second = s
            .chat_list_work_page(Some((&cursor.0, &cursor.1)), 10)
            .unwrap();
        assert_eq!(
            ids(&second),
            ["chat-w3", "chat-w2-sub", "chat-w2", "chat-w1"],
            "closed and ended ones are listed, archived and code ones are not"
        );

        // A top-level Work session only the owner finishes: closed by
        // anything else it goes idle, its note dropped; its sub-session and
        // the code session stay closed.
        assert_eq!(s.chat_reopen_work().unwrap(), 1);
        let w1 = s.chat_get("chat-w1").unwrap().unwrap();
        assert_eq!((w1.status.as_str(), w1.note.as_str()), ("idle", ""));
        assert_eq!(s.chat_get("chat-w2").unwrap().unwrap().status, "ended");
        assert_eq!(s.chat_get("chat-w2-sub").unwrap().unwrap().status, "closed");
        assert_eq!(s.chat_get("chat-code").unwrap().unwrap().status, "closed");
        assert_eq!(s.chat_reopen_work().unwrap(), 0);
        s.chat_set_status("chat-w1", "closed", crate::chat::CLOSED_BY_OWNER_NOTE)
            .unwrap();
        assert_eq!(s.chat_reopen_work().unwrap(), 0, "the owner finished it");
        assert_eq!(s.chat_get("chat-w1").unwrap().unwrap().status, "closed");
    }
}
