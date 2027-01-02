//! The hub's side of work sessions - desk work on the owner's files
//! (`hive_harness::work`): the files a session made or changed, a file of
//! its folder or the kept original of it, putting an original back, opening
//! a file on this machine, and the Files page's list.
//!
//! Three rules hold for every route here.
//!
//! - **The owner's files stay on this machine.** A request that came
//!   through the team front's relay gets the names of the changed files
//!   and nothing else: no bytes of a file, no put back, nothing opened.
//!   Opening is stricter still, like the folder browser: only a console on
//!   loopback, on the machine whose screen the file opens on.
//! - **A path is a path under the session's folder.** The harness checks
//!   it (`work::inside`): no `..`, no absolute path, no link that leads
//!   out.
//! - **A file from the folder is never rendered by the console's origin.**
//!   It is sent as a download with its type, `nosniff`, and a sandbox
//!   policy, whatever it is.

use crate::additions::{addition_failure, addition_method, addition_not_found, addition_string};
use crate::httpx::{Request, ResponseWriter};
use crate::server::{Handler, write_error, write_json};
use hive_harness::conversation::Manager;
use hive_store::Conversation;
use hyper::header::{self, HeaderValue};
use serde_json::{Value, json};

/// The most bytes of one file of a session's folder the console downloads.
pub(crate) const WORK_FILE_LIMIT: u64 = 200 * 1024 * 1024;
/// How many work sessions the Files page lists.
const FILES_SESSIONS: i64 = 100;

/// Refuses a request that came through the team front: what it asks for is
/// the owner's own files. Returns true when the request may go on.
fn on_this_machine(w: &mut ResponseWriter, r: &Request, what: &str) -> bool {
    if !r.via_front {
        return true;
    }
    write_error(
        w,
        403,
        format!("{what} on the machine that runs Hive"),
        "The files of a work session are the owner's own, so the team front does not serve or change them.".to_string(),
        "Open the console on 127.0.0.1 on that machine.".to_string(),
    );
    false
}

/// Says there is no Work project `id`: 404 where the address names it, 400
/// where a request's body does.
pub(crate) fn no_work_project(w: &mut ResponseWriter, id: &str, code: i64) {
    write_error(
        w,
        code,
        "No such Work project".to_string(),
        format!("There is no Work project {id}."),
        "Pick one of the Work projects (GET /api/v1/work/projects lists them), or leave work_project out.".to_string(),
    );
}

/// A refusal of the store's (`hive_store::work_projects`) as what / why /
/// fix: its words are "what; what to do", the why is the rule they come
/// from. 404 for a project that is not there, 400 for a value it refused.
fn work_project_failure(w: &mut ResponseWriter, e: anyhow::Error) {
    let text = e.to_string();
    if text.contains("\n  why: ") {
        addition_failure(w, e);
        return;
    }
    let (what, fix) = match text.split_once("; ") {
        Some((what, fix)) => {
            let mut fix = fix.to_string();
            if let Some(first) = fix.get(..1) {
                fix = format!("{}{}.", first.to_uppercase(), &fix[1..]);
            }
            (what.to_string(), fix)
        }
        None => (
            text.clone(),
            "Correct the value and send it again.".to_string(),
        ),
    };
    if what.starts_with("No Work project") {
        write_error(
            w,
            404,
            "No such Work project".to_string(),
            format!("{what}."),
            "Pick one of the Work projects (GET /api/v1/work/projects lists them).".to_string(),
        );
        return;
    }
    write_error(
        w,
        400,
        what,
        format!(
            "A Work project has a name of one line, up to {} characters, that no other Work project has, and a note of up to {} characters.",
            hive_store::WORK_PROJECT_NAME_MAX,
            hive_store::WORK_PROJECT_NOTE_MAX
        ),
        fix,
    );
}

/// A Work project as the console lists it: the row, its sessions in sight
/// and when the newest of them moved, the key of its memory file and how
/// many memories that holds.
fn work_project_json(home: &str, p: &hive_store::WorkProjectListed) -> Value {
    let key = hive_store::work_project_memory_key(&p.project.id);
    let memories = hive_harness::memory::Memory::new(home, &key)
        .entries(hive_harness::memory::Scope::Project)
        .len();
    json!({
        "id": p.project.id,
        "name": p.project.name,
        "folder": p.project.folder,
        "note": p.project.note,
        "created_at": p.project.created_at,
        "updated_at": p.project.updated_at,
        "sessions": p.sessions,
        "last_at": p.last_at,
        "memory_key": key,
        "memories": memories,
    })
}

fn not_work(w: &mut ResponseWriter, id: &str) {
    write_error(
        w,
        409,
        "This is not a work session".to_string(),
        format!("Session {id} works on a project's code; its changes are on its branch."),
        "Open the session's Changes.".to_string(),
    );
}

/// Answers a refusal of the harness (`hive_harness::work`) with a status
/// chosen on purpose: 404 for a file or an original that is not there, 409
/// when the session's folder itself is gone, 400 for a path that is not a
/// file inside the folder. The words are the harness's own when it gave a
/// why and a fix.
fn work_failure(w: &mut ResponseWriter, e: anyhow::Error) {
    let text = format!("{e:#}");
    let (what, why, fix) = match text.split_once("\n  why: ") {
        Some((what, rest)) => match rest.split_once("\n  fix: ") {
            Some((why, fix)) => (what.to_string(), why.to_string(), fix.to_string()),
            None => (
                what.to_string(),
                rest.to_string(),
                "Reload the list of files.".to_string(),
            ),
        },
        None => (
            text.clone(),
            "The path must name a file inside the session's folder.".to_string(),
            "Pick a file from the session's list of files.".to_string(),
        ),
    };
    let code = if what.starts_with("There is no ") {
        404
    } else if what.starts_with("the folder of this session is not there") {
        409
    } else {
        400
    };
    let mut what = what;
    if let Some(first) = what.get(..1) {
        what = format!("{}{}", first.to_uppercase(), &what[1..]);
    }
    write_error(w, code, what, why, fix);
}

impl Handler {
    /// The `files` of `GET chat/{id}`: what a work session did to its
    /// folder; null for a code session.
    pub(crate) fn work_files_json(chats: &Manager, row: &Conversation) -> Value {
        chats
            .work_files(row)
            .and_then(|f| serde_json::to_value(f).ok())
            .unwrap_or(Value::Null)
    }

    /// `GET /api/v1/chat/{id}/file?path=REL[&original=1]`: one file of a
    /// work session's folder, or the kept original of it, as a download.
    pub(crate) fn work_file(&self, w: &mut ResponseWriter, r: &Request, chats: &Manager, id: &str) {
        if !on_this_machine(w, r, "Files are downloaded") {
            return;
        }
        let Some(row) = self.work_row(w, id) else {
            return;
        };
        let rel = r.query("path");
        let original = matches!(r.query("original").as_str(), "1" | "true" | "yes");
        let path = match chats.work_file_path(&row, &rel, original) {
            Ok(p) => p,
            Err(e) => {
                work_failure(w, e);
                return;
            }
        };
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if size > WORK_FILE_LIMIT {
            write_error(
                w,
                413,
                "That file is too large to download here".to_string(),
                format!(
                    "{rel} is {size} bytes; the console downloads files up to {WORK_FILE_LIMIT} bytes."
                ),
                "Open the session's folder and take the file from there.".to_string(),
            );
            return;
        }
        let data = match std::fs::read(&path) {
            Ok(d) => d,
            Err(e) => {
                addition_failure(w, format!("read {rel}: {e}"));
                return;
            }
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".to_string());
        let ext = path
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy().to_ascii_lowercase()))
            .unwrap_or_default();
        let mime = crate::httpx::mime_type_by_extension(&ext);
        let mime = if mime.is_empty() {
            "application/octet-stream".to_string()
        } else {
            mime
        };
        if let Ok(v) = HeaderValue::from_str(&mime) {
            w.header_mut().insert(header::CONTENT_TYPE, v);
        }
        // Always a download, never a page of the console's origin: the
        // name goes in both forms so one with spaces or accents survives.
        let plain: String = name
            .chars()
            .map(|c| {
                if c.is_ascii() && c != '"' && c != '\\' && !c.is_ascii_control() {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let encoded: String = url::form_urlencoded::byte_serialize(name.as_bytes())
            .collect::<String>()
            .replace('+', "%20");
        let shown = if original {
            format!("original of {plain}")
        } else {
            plain
        };
        let disposition = format!(
            "attachment; filename=\"{shown}\"; filename*=UTF-8''{}{encoded}",
            if original { "original%20of%20" } else { "" }
        );
        if let Ok(v) = HeaderValue::from_str(&disposition) {
            w.header_mut().insert(header::CONTENT_DISPOSITION, v);
        }
        w.header_mut().insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        w.header_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("sandbox; default-src 'none'"),
        );
        w.header_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        crate::httpx::serve_content(w, r, &name, &data);
    }

    /// `POST /api/v1/chat/{id}/restore {path}`: puts the original of a
    /// file back into the session's folder. Answers `{files}` as they
    /// stand afterwards.
    pub(crate) fn work_restore(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        chats: &Manager,
        id: &str,
        payload: &crate::server::JsonMap,
    ) {
        if !on_this_machine(w, r, "A file is put back") {
            return;
        }
        let Some(row) = self.work_row(w, id) else {
            return;
        };
        let (path, ok) = addition_string(w, payload, "path", true);
        if !ok {
            return;
        }
        match chats.work_restore(&row.id, &path) {
            Ok(files) => write_json(w, 200, json!({"files": files})),
            Err(e) => work_failure(w, e),
        }
    }

    /// `POST /api/v1/chat/{id}/open {path, reveal?}`: opens a file of the
    /// session's folder with its program on this machine (`path` empty:
    /// the folder), or shows it in its folder. A file that could run is
    /// only ever shown. Answers `{ok, revealed}`.
    pub(crate) fn work_open(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        chats: &Manager,
        id: &str,
        payload: &crate::server::JsonMap,
    ) {
        if !crate::folders::loopback_host(r) {
            write_error(
                w,
                403,
                "Files are opened on the machine that runs Hive".to_string(),
                "Opening a file starts its program on that machine's screen, and this console is not on it.".to_string(),
                "Open the console on 127.0.0.1 on that machine, or download the file.".to_string(),
            );
            return;
        }
        let Some(row) = self.work_row(w, id) else {
            return;
        };
        let (path, ok) = addition_string(w, payload, "path", false);
        if !ok {
            return;
        }
        let reveal = payload
            .get("reveal")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let (target, is_dir) = match chats.work_open_target(&row, &path) {
            Ok(t) => t,
            Err(e) => {
                work_failure(w, e);
                return;
            }
        };
        let (program, args, revealed) = hive_harness::work::open_command(&target, is_dir, reveal);
        match (self.opener)(&program, &args) {
            Ok(()) => write_json(w, 200, json!({"ok": true, "revealed": revealed})),
            Err(e) => write_error(
                w,
                500,
                "The file did not open".to_string(),
                format!("{program} said: {e}"),
                "Open the session's folder by hand.".to_string(),
            ),
        }
    }

    /// Opens `dir` in the file manager of this machine (Finder, Explorer,
    /// the desktop's own). Only for a console on this machine.
    pub(crate) fn open_folder(&self, w: &mut ResponseWriter, r: &Request, dir: &str) {
        if !crate::folders::loopback_host(r) {
            write_error(
                w,
                403,
                "Folders are opened on the machine that runs Hive".to_string(),
                "Opening a folder shows it on that machine's screen, and this console is not on it.".to_string(),
                "Open the console on 127.0.0.1 on that machine.".to_string(),
            );
            return;
        }
        let path = std::path::Path::new(dir);
        if dir.is_empty() || !path.is_dir() {
            write_error(
                w,
                404,
                "That folder is not there".to_string(),
                format!(
                    "no folder at {dir:?}: it was moved, removed or is on a disk that is not connected"
                ),
                "Check the path, or move the project to where it lives now.".to_string(),
            );
            return;
        }
        let (program, args, _) = hive_harness::work::open_command(path, true, false);
        match (self.opener)(&program, &args) {
            Ok(()) => write_json(w, 200, json!({"ok": true, "path": dir})),
            Err(e) => write_error(
                w,
                500,
                "The folder did not open".to_string(),
                format!("{program} said: {e}"),
                "Open it by hand.".to_string(),
            ),
        }
    }

    /// `POST /api/v1/chat/{id}/folder {which?}`: opens a session's working
    /// folder (`which` "artifacts": its artifacts folder) in the file manager.
    pub(crate) fn chat_open_folder(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        chats: &Manager,
        row: &Conversation,
        payload: &crate::server::JsonMap,
    ) {
        let which = payload.get("which").and_then(Value::as_str).unwrap_or("");
        let dir = if which == "artifacts" {
            let d = chats.artifacts_dir(&row.id);
            let _ = std::fs::create_dir_all(&d);
            d.to_string_lossy().into_owned()
        } else {
            row.cwd.clone()
        };
        self.open_folder(w, r, &dir);
    }

    /// `GET /api/v1/work/files`: the work sessions, newest first, each
    /// with what it made or changed in its folder and the files it left in
    /// its artifacts. `work/projects[/ID]` are the Work projects
    /// ([`Handler::work_projects`]).
    pub(crate) fn addition_work(&self, w: &mut ResponseWriter, r: &Request, parts: Vec<String>) {
        if parts.get(1).is_some_and(|p| p == "projects") && parts.len() <= 3 {
            self.work_projects(w, r, parts.get(2).map(String::as_str));
            return;
        }
        if parts.len() != 2 || parts[1] != "files" {
            addition_not_found(w);
            return;
        }
        if !addition_method(w, r, vec!["GET".to_string()])
            || !self.addition_available(w, r, vec!["conversations".to_string()])
        {
            return;
        }
        let (Some(store), Some(chats)) = (self.store.as_deref(), self.chats()) else {
            addition_not_found(w);
            return;
        };
        let rows = match store.chat_list_work(FILES_SESSIONS) {
            Ok(rows) => rows,
            Err(e) => {
                addition_failure(w, e);
                return;
            }
        };
        let sessions: Vec<Value> = rows
            .iter()
            // A sub-session works in its parent's folder; the parent's row
            // carries the files.
            .filter(|row| row.parent.is_empty())
            .map(|row| {
                let files = chats.work_files(row).unwrap_or_default();
                let live = chats.live(row);
                json!({
                    "id": row.id,
                    "title": row.title,
                    "status": live.status,
                    "last_at": hive_store::chat_moved(row),
                    "folder": files.folder,
                    "own": files.own,
                    "originals": files.originals,
                    "truncated": files.truncated,
                    "missing": files.missing,
                    "changed": files.changed,
                    "artifacts": chats.artifacts(&row.id),
                })
            })
            .collect();
        write_json(w, 200, json!({"sessions": sessions}));
    }

    /// The Work projects - what keeps the Work sessions of one piece of
    /// desk work together, with one memory they share:
    ///
    /// - `GET work/projects`: every project, the one worked in last first.
    /// - `POST work/projects {name, folder?, note?}`: a new one (201).
    /// - `POST work/projects/ID {name?, folder?, note?}`: changes what is
    ///   sent; an empty folder clears it.
    /// - `DELETE work/projects/ID`: removes it and its memory file (what
    ///   its sessions remembered about it). Its sessions stay, in no
    ///   project.
    ///
    /// A folder is a place on this machine's disk, so only a console on
    /// this machine may name one, and it must be a folder a Work session
    /// may work in ([`hive_harness::work::validate_folder`]).
    fn work_projects(&self, w: &mut ResponseWriter, r: &Request, id: Option<&str>) {
        let methods = match id {
            None => vec!["GET".to_string(), "POST".to_string()],
            Some(_) => vec!["POST".to_string(), "DELETE".to_string()],
        };
        if !addition_method(w, r, methods)
            || !self.addition_available(
                w,
                r,
                vec!["conversations".to_string(), "work_projects".to_string()],
            )
        {
            return;
        }
        let Some(store) = self.store.as_deref() else {
            addition_not_found(w);
            return;
        };
        if r.method == "GET" {
            match store.work_projects() {
                Ok(rows) => {
                    let projects: Vec<Value> = rows
                        .iter()
                        .map(|p| work_project_json(&store.home, p))
                        .collect();
                    write_json(w, 200, json!({"projects": projects}));
                }
                Err(e) => addition_failure(w, e),
            }
            return;
        }
        if r.method == "DELETE" {
            let id = id.unwrap_or_default();
            let _lock = crate::additions::ADDITION_WRITES
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let Some(was) = self.work_project_row(w, store, id) else {
                return;
            };
            // What the project's sessions remembered goes with it: the
            // file is the project's alone, and left behind it would show
            // on the Memory page under no name.
            let memory = hive_harness::memory::Memory::new(
                &store.home,
                &hive_store::work_project_memory_key(id),
            );
            let scope = hive_harness::memory::Scope::Project;
            let memories = memory.entries(scope).len();
            let sessions = match store.work_project_delete(id) {
                Ok(n) => n,
                Err(e) => {
                    work_project_failure(w, e);
                    return;
                }
            };
            let file = memory.path(scope);
            let removed = match std::fs::remove_file(&file) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            };
            let _ = store.event(
                hive_store::HUMAN_AGENT,
                "work_project.removed",
                id,
                json!({"name": was.name, "sessions": sessions, "memories": memories, "file_removed": removed.is_ok(), "from": "hub"}),
            );
            match removed {
                Ok(()) => write_json(
                    w,
                    200,
                    json!({"ok": true, "sessions": sessions, "memories": memories}),
                ),
                Err(e) => write_error(
                    w,
                    500,
                    "The project is removed, but not what it remembered".to_string(),
                    format!("{} could not be deleted: {e}.", memory.shown_path(scope)),
                    "Delete that file by hand; nothing reads it any more.".to_string(),
                ),
            }
            return;
        }
        let (payload, ok) = crate::server::read_payload(w, r);
        if !ok {
            return;
        }
        let mut sent: [Option<String>; 3] = [None, None, None];
        for (slot, key) in sent.iter_mut().zip(["name", "folder", "note"]) {
            if !payload.contains_key(key) {
                continue;
            }
            // A new project needs its name; everything else may be empty.
            let (text, ok) = addition_string(w, &payload, key, key == "name");
            if !ok {
                return;
            }
            *slot = Some(text);
        }
        let [name, folder, note] = sent;
        if id.is_none() && name.is_none() {
            let _ = addition_string(w, &payload, "name", true);
            return;
        }
        // The folder as the store keeps it: its real path, or empty for
        // none. Checked before anything is written.
        let folder = match folder.map(|f| f.trim().to_string()) {
            Some(f) if !f.is_empty() => {
                if !crate::folders::loopback_host(r) {
                    write_error(
                        w,
                        403,
                        "A folder is picked on the machine that runs Hive".to_string(),
                        "The request names a folder on that machine's disk and did not come from a console on it.".to_string(),
                        "Open the console on 127.0.0.1 on that machine, or leave the folder out.".to_string(),
                    );
                    return;
                }
                let checked = store.projects(false).and_then(|projects| {
                    hive_harness::work::validate_folder(
                        &f,
                        &std::env::var("HOME").unwrap_or_default(),
                        &store.home,
                        &projects,
                    )
                });
                match checked {
                    Ok(path) => Some(path.display().to_string()),
                    Err(e) => {
                        addition_failure(w, e);
                        return;
                    }
                }
            }
            other => other,
        };
        let _lock = crate::additions::ADDITION_WRITES
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (written, code, action) = match id {
            None => (
                store.work_project_create(
                    name.as_deref().unwrap_or_default(),
                    folder.as_deref().unwrap_or_default(),
                    note.as_deref().unwrap_or_default(),
                ),
                201,
                "work_project.added",
            ),
            Some(id) => {
                if self.work_project_row(w, store, id).is_none() {
                    return;
                }
                (
                    store.work_project_update(
                        id,
                        name.as_deref(),
                        folder.as_deref(),
                        note.as_deref(),
                    ),
                    200,
                    "work_project.updated",
                )
            }
        };
        let project = match written {
            Ok(p) => p,
            Err(e) => {
                work_project_failure(w, e);
                return;
            }
        };
        let changed: Vec<&str> = [
            ("name", name.is_some()),
            ("folder", folder.is_some()),
            ("note", note.is_some()),
        ]
        .iter()
        .filter(|(_, sent)| *sent)
        .map(|(k, _)| *k)
        .collect();
        let _ = store.event(
            hive_store::HUMAN_AGENT,
            action,
            &project.id,
            json!({"name": project.name, "folder": project.folder, "changed": changed, "from": "hub"}),
        );
        match store.work_project_listed(&project.id) {
            Ok(Some(listed)) => write_json(
                w,
                code,
                json!({"project": work_project_json(&store.home, &listed)}),
            ),
            Ok(None) => no_work_project(w, &project.id, 404),
            Err(e) => addition_failure(w, e),
        }
    }

    /// The Work project `id`, or the 404 that says there is none.
    fn work_project_row(
        &self,
        w: &mut ResponseWriter,
        store: &hive_store::Store,
        id: &str,
    ) -> Option<hive_store::WorkProject> {
        match store.work_project(id) {
            Ok(Some(p)) => Some(p),
            Ok(None) => {
                no_work_project(w, id, 404);
                None
            }
            Err(e) => {
                addition_failure(w, e);
                None
            }
        }
    }

    /// `POST chat/{id}/project {"work_project": "WP-001" or ""}`: moves a
    /// Work session into a Work project, or out of every one, its
    /// sub-sessions with it. From its next turn the session reads that
    /// project's memory.
    pub(crate) fn work_move(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        chats: &Manager,
        row: &Conversation,
        payload: &crate::server::JsonMap,
    ) {
        let (to, ok) = addition_string(w, payload, "work_project", false);
        if !ok {
            return;
        }
        if !payload.contains_key("work_project") {
            write_error(
                w,
                400,
                "Invalid work_project".to_string(),
                "work_project is the id of a Work project, or empty for none.".to_string(),
                "Send work_project: \"WP-001\", or \"\" to take the session out of its project."
                    .to_string(),
            );
            return;
        }
        let to = to.trim();
        match chats.set_work_project(&row.id, to) {
            Ok(moved) => {
                if moved > 0
                    && let Some(store) = self.store.as_deref()
                {
                    let _ = store.event(
                        hive_store::HUMAN_AGENT,
                        "work_project.moved",
                        &row.id,
                        json!({"work_project": to, "was": row.work_project, "sessions": moved, "from": "hub"}),
                    );
                }
                self.work_answer(w, r, chats, &row.id);
            }
            Err(e) => addition_failure(w, e),
        }
    }

    /// `POST chat/{id}/unarchive`: an archived Work session stands idle
    /// again; a message would have brought it back as well.
    pub(crate) fn work_unarchive(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        chats: &Manager,
        row: &Conversation,
    ) {
        match chats.unarchive(&row.id) {
            Ok(()) => self.work_answer(w, r, chats, &row.id),
            Err(e) => addition_failure(w, e),
        }
    }

    /// `{"conversation": ...}` of the row as it stands now.
    fn work_answer(&self, w: &mut ResponseWriter, r: &Request, chats: &Manager, id: &str) {
        if let Some(row) = self.chat_row(w, id) {
            write_json(
                w,
                200,
                json!({"conversation": crate::chat::conversation_json_one(self.store.as_deref(), &row, chats, r.via_front)}),
            );
        }
    }

    /// The row of a work session, or the answer that says why not.
    fn work_row(&self, w: &mut ResponseWriter, id: &str) -> Option<Conversation> {
        let row = self.chat_row(w, id)?;
        if !row.is_work() {
            not_work(w, id);
            return None;
        }
        Some(row)
    }
}

/// Starts `program` with `args` and does not wait for it: how a file is
/// opened on this machine. (Unused under test: a test's handler never
/// opens anything, see `server::default_opener`.)
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn start_program(program: &str, args: &[String]) -> Result<(), String> {
    std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::JsonMap;
    use crate::test_helpers_http::{additions_project, additions_store, handler, json_body};
    use hive_runner::{p256, webauthn, webauthn::b64url};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// A handler whose conversations run on the scripted provider, and the
    /// list of what it was asked to open (nothing is really opened).
    #[allow(clippy::type_complexity)]
    fn fake_handler(
        store: &hive_store::Store,
        script: Value,
    ) -> (
        Handler,
        Arc<Mutex<Vec<(String, Vec<String>)>>>,
        hive_testutil::SetenvGuard,
    ) {
        hive_provider_fake::register();
        let path = std::path::Path::new(&store.home).join("script.json");
        std::fs::write(&path, json!({"replies": script}).to_string()).expect("script");
        let guard = hive_testutil::setenv("HIVE_HARNESS_FAKE_SCRIPT", path.display().to_string());
        let mut h = handler(store);
        let manager = Manager::new(&store.home, store.clone()).with_provider("fake", "fake-1");
        *h.chats.lock().unwrap() = Some(Arc::new(manager));
        let opened = Arc::new(Mutex::new(Vec::new()));
        let log = opened.clone();
        h.opener = Arc::new(move |program: &str, args: &[String]| {
            log.lock()
                .unwrap()
                .push((program.to_string(), args.to_vec()));
            Ok(())
        });
        (h, opened, guard)
    }

    fn call(h: &Handler, method: &str, path: &str, body: Value) -> (u16, JsonMap, String) {
        let body = if body.is_null() { json!({}) } else { body };
        crate::test_helpers_http::request(h.clone(), method, path, &json_body(body), &[])
    }

    fn wait_idle(h: &Handler, id: &str) -> JsonMap {
        for _ in 0..400 {
            let (code, body, _) = call(h, "GET", &format!("/api/v1/chat/{id}"), Value::Null);
            assert_eq!(code, 200);
            let status = body["live"]["status"].as_str().unwrap_or("").to_string();
            let queued = body["live"]["queued"]
                .as_array()
                .map(|a| a.len())
                .unwrap_or(0);
            if (status == "idle" || status == "ended") && queued == 0 {
                return body;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("session {id} never came to rest");
    }

    fn enc(s: &str) -> String {
        url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
    }

    /// The owner's folder for a test: outside the Hive home, by its real path.
    fn owners_folder(top: &tempfile::TempDir) -> std::path::PathBuf {
        let folder = std::fs::canonicalize(top.path()).unwrap().join("Finance");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("q3.csv"), "region,revenue\nnorth,10\n").unwrap();
        std::fs::write(folder.join("run me.sh"), "#!/bin/sh\necho hi\n").unwrap();
        folder
    }

    #[test]
    fn a_work_session_over_http_lists_serves_puts_back_and_opens_its_files() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let top = tempfile::tempdir().unwrap();
        let folder = owners_folder(&top);
        let (h, opened, _script) = fake_handler(
            &ts,
            json!([
                {"command": "printf 'region,revenue\\nnorth,10\\ntotal,10\\n' > q3.csv && printf 'north 10\\n' > 'q3 - summary.txt'"},
                {"content": "Added a total row."},
                {"content": "A code reply."}
            ]),
        );

        // What create refuses.
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "x", "mode": "play"}),
        );
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["error"], "That is not a kind of session");
        additions_project(&ts, "demo");
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "x", "mode": "work", "project": "demo"}),
        );
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["error"], "A work session has no project");
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "x", "folder": folder.display().to_string()}),
        );
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["error"], "Only a work session has a folder");
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "x", "mode": "work", "folder": ts.home.clone()}),
        );
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["error"], "That folder is Hive's own");
        assert!(
            body["why"].as_str().unwrap().contains("keeps its store"),
            "{raw}"
        );
        assert!(
            body["fix"].as_str().unwrap().contains("Pick a folder"),
            "{raw}"
        );
        // A folder is a place on this machine's disk: a console that is
        // not on it may not name one.
        let (code, body, raw) = crate::test_helpers_http::request(
            h.clone(),
            "POST",
            "/api/v1/chat",
            &json_body(
                json!({"text": "x", "mode": "work", "folder": folder.display().to_string()}),
            ),
            &[("Host", "192.168.1.5:8765")],
        );
        assert_eq!(code, 403, "{raw}");
        assert_eq!(
            body["error"],
            "A folder is picked on the machine that runs Hive"
        );

        // A work session on the owner's folder.
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "total q3.csv", "mode": "work", "folder": folder.display().to_string()}),
        );
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        assert_eq!(body["conversation"]["mode"], "work");
        assert_eq!(body["conversation"]["folder"], folder.display().to_string());
        assert_eq!(body["conversation"]["project"], "");
        let shown = wait_idle(&h, &id);
        assert_eq!(shown["conversation"]["status"], "idle", "{shown:?}");
        assert!(shown["changes"].is_null(), "a work session has no branch");
        let files = &shown["files"];
        assert_eq!(files["folder"], folder.display().to_string());
        assert_eq!(files["own"], false);
        assert_eq!(files["originals"], "kept");
        assert_eq!(files["missing"], false);
        let mut changed: Vec<(String, String, bool)> = files["changed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["path"].as_str().unwrap().to_string(),
                    c["state"].as_str().unwrap().to_string(),
                    c["original"].as_bool().unwrap(),
                )
            })
            .collect();
        changed.sort();
        assert_eq!(
            changed,
            [
                ("q3 - summary.txt".to_string(), "added".to_string(), false),
                ("q3.csv".to_string(), "changed".to_string(), true),
            ]
        );

        // A code session beside it, and the lists by mode.
        let (code, body, raw) = call(&h, "POST", "/api/v1/chat", json!({"text": "hello"}));
        assert_eq!(code, 201, "{raw}");
        let code_id = body["conversation"]["id"].as_str().unwrap().to_string();
        assert_eq!(body["conversation"]["mode"], "code");
        let code_shown = wait_idle(&h, &code_id);
        assert!(
            code_shown["files"].is_null(),
            "a code session has no files of the work kind"
        );
        let ids = |path: &str| {
            let (code, body, raw) = call(&h, "GET", path, Value::Null);
            assert_eq!(code, 200, "{raw}");
            let mut ids: Vec<String> = body["conversations"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["id"].as_str().unwrap().to_string())
                .collect();
            ids.sort();
            (ids, body)
        };
        let (work_ids, work_body) = ids("/api/v1/chat?mode=work");
        assert_eq!(work_ids.as_slice(), std::slice::from_ref(&id));
        assert_eq!(work_body["tasks"], json!([]), "desk work has no tasks");
        assert_eq!(
            ids("/api/v1/chat?mode=code").0.as_slice(),
            std::slice::from_ref(&code_id)
        );
        let mut both = vec![id.clone(), code_id.clone()];
        both.sort();
        assert_eq!(ids("/api/v1/chat").0, both, "no mode is every session");
        let (code, body, _) = call(&h, "GET", "/api/v1/chat?mode=play", Value::Null);
        assert_eq!(code, 400);
        assert_eq!(body["error"], "That is not a kind of session");

        // A file of the folder and its original, as downloads.
        let srv = crate::test_helpers_http::server(h.clone());
        let get = |path: &str| {
            crate::test_helpers::client()
                .get(format!("{}{}", srv.url, path))
                .send()
                .unwrap()
        };
        let resp = get(&format!("/api/v1/chat/{id}/file?path=q3.csv"));
        assert_eq!(resp.status().as_u16(), 200);
        let disposition = resp.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .to_string();
        assert!(
            disposition.starts_with("attachment; filename=\"q3.csv\""),
            "{disposition}"
        );
        assert_eq!(resp.headers()["x-content-type-options"], "nosniff");
        assert_eq!(
            resp.headers()["content-security-policy"],
            "sandbox; default-src 'none'"
        );
        assert_eq!(resp.text().unwrap(), "region,revenue\nnorth,10\ntotal,10\n");
        let resp = get(&format!("/api/v1/chat/{id}/file?path=q3.csv&original=1"));
        assert_eq!(resp.status().as_u16(), 200);
        assert!(
            resp.headers()["content-disposition"]
                .to_str()
                .unwrap()
                .starts_with("attachment; filename=\"original of q3.csv\""),
            "{:?}",
            resp.headers()["content-disposition"]
        );
        assert_eq!(resp.text().unwrap(), "region,revenue\nnorth,10\n");
        let resp = get(&format!(
            "/api/v1/chat/{id}/file?path={}",
            enc("q3 - summary.txt")
        ));
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(resp.text().unwrap(), "north 10\n");
        // Out of the folder: a bad request. Not there: not found.
        for (bad, want, error) in [
            (
                "../script.json",
                400,
                "../script.json is not a file inside the session's folder",
            ),
            (
                "/etc/hosts",
                400,
                "/etc/hosts is not a file inside the session's folder",
            ),
            ("", 400, "No file was named"),
            (
                "nope.txt",
                404,
                "There is no file nope.txt in the session's folder",
            ),
        ] {
            let resp = get(&format!("/api/v1/chat/{id}/file?path={}", enc(bad)));
            assert_eq!(resp.status().as_u16(), want, "{bad:?}");
            let body: Value = resp.json().unwrap();
            assert_eq!(body["error"], error, "{bad:?}");
            assert!(!body["why"].as_str().unwrap().is_empty(), "{bad:?}");
            assert!(!body["fix"].as_str().unwrap().is_empty(), "{bad:?}");
        }
        let resp = get(&format!(
            "/api/v1/chat/{id}/file?path={}&original=1",
            enc("q3 - summary.txt")
        ));
        assert_eq!(resp.status().as_u16(), 404, "a new file has no original");
        let resp = get(&format!("/api/v1/chat/{code_id}/file?path=q3.csv"));
        assert_eq!(
            resp.status().as_u16(),
            409,
            "a code session has no such files"
        );

        // Open: a document with its program, a script only shown, the folder.
        let open = |body: Value| call(&h, "POST", &format!("/api/v1/chat/{id}/open"), body);
        let (code, body, raw) = open(json!({"path": "q3.csv"}));
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            (body["ok"].clone(), body["revealed"].clone()),
            (json!(true), json!(false))
        );
        let (code, body, raw) = open(json!({"path": "run me.sh"}));
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["revealed"], true, "a script is shown, never started");
        let (code, body, _) = open(json!({"path": "q3.csv", "reveal": true}));
        assert_eq!(code, 200);
        assert_eq!(body["revealed"], true);
        let (code, body, _) = open(json!({"path": ""}));
        assert_eq!(code, 200);
        assert_eq!(body["revealed"], false);
        let (code, _, raw) = open(json!({"path": "../script.json"}));
        assert_eq!(code, 400, "{raw}");
        let (code, _, raw) = open(json!({"path": "nope.txt"}));
        assert_eq!(code, 404, "{raw}");
        // Folder: the session's own folder, and its artifacts folder.
        let (code, body, raw) = call(&h, "POST", &format!("/api/v1/chat/{id}/folder"), json!({}));
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["path"], folder.display().to_string());
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/folder"),
            json!({"which": "artifacts"}),
        );
        assert_eq!(code, 200, "{raw}");
        assert!(
            body["path"].as_str().unwrap().ends_with("artifacts"),
            "{raw}"
        );
        opened.lock().unwrap().truncate(4);
        {
            let opened = opened.lock().unwrap();
            assert_eq!(opened.len(), 4, "{opened:?}");
            let last = |i: usize| opened[i].1.last().unwrap().clone();
            assert_eq!(last(0), folder.join("q3.csv").display().to_string());
            assert_eq!(last(3), folder.display().to_string());
            #[cfg(target_os = "macos")]
            {
                assert_eq!(opened[0].1, [folder.join("q3.csv").display().to_string()]);
                assert_eq!(
                    opened[1].1,
                    [
                        "-R".to_string(),
                        folder.join("run me.sh").display().to_string()
                    ],
                    "the script is revealed with -R, not handed to a program"
                );
            }
        }
        // Opening is for a console on this machine only.
        let (code, body, raw) = crate::test_helpers_http::request(
            h.clone(),
            "POST",
            &format!("/api/v1/chat/{id}/open"),
            &json_body(json!({"path": "q3.csv"})),
            &[("Host", "192.168.1.5:8765")],
        );
        assert_eq!(code, 403, "{raw}");
        assert_eq!(
            body["error"],
            "Files are opened on the machine that runs Hive"
        );
        assert_eq!(opened.lock().unwrap().len(), 4, "nothing more was opened");

        // Put back.
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/restore"),
            json!({"path": "q3.csv"}),
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            std::fs::read_to_string(folder.join("q3.csv")).unwrap(),
            "region,revenue\nnorth,10\n"
        );
        let left: Vec<&str> = body["files"]["changed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["path"].as_str().unwrap())
            .collect();
        assert_eq!(left, ["q3 - summary.txt"]);
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/restore"),
            json!({"path": "q3 - summary.txt"}),
        );
        assert_eq!(code, 404, "{raw}");
        assert_eq!(body["error"], "There is no original of q3 - summary.txt");
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/restore"),
            json!({"path": "../../etc/hosts"}),
        );
        assert_eq!(code, 400, "{raw}");
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{code_id}/restore"),
            json!({"path": "q3.csv"}),
        );
        assert_eq!(code, 409, "a code session has nothing to put back");
        let shown = wait_idle(&h, &id);
        assert!(
            shown["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["role"] == "note"
                    && m["content"] == "You put q3.csv back as it was before this session."),
            "{:?}",
            shown["messages"]
        );

        // The Files page's list: the work session, with what it made.
        let (code, body, raw) = call(&h, "GET", "/api/v1/work/files", Value::Null);
        assert_eq!(code, 200, "{raw}");
        let sessions = body["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 1, "{raw}");
        assert_eq!(sessions[0]["id"], id);
        assert_eq!(sessions[0]["folder"], folder.display().to_string());
        assert_eq!(sessions[0]["originals"], "kept");
        assert_eq!(sessions[0]["changed"][0]["path"], "q3 - summary.txt");
        assert!(sessions[0]["artifacts"].is_array());
        assert!(!sessions[0]["last_at"].as_str().unwrap().is_empty());
        let (code, _, _) = call(&h, "GET", "/api/v1/work/nothing", Value::Null);
        assert_eq!(code, 404);

        for sid in [&id, &code_id] {
            let (code, _, _) = call(
                &h,
                "POST",
                &format!("/api/v1/chat/{sid}/archive"),
                Value::Null,
            );
            assert_eq!(code, 200);
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    fn events_of(store: &hive_store::Store, action: &str) -> Vec<(String, Value)> {
        let conn = store.conn().unwrap();
        let mut stmt = conn
            .prepare("SELECT subject, detail FROM events WHERE action = ? ORDER BY seq")
            .unwrap();
        stmt.query_map([action], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .unwrap()
        .map(|row| {
            let (subject, detail) = row.unwrap();
            (
                subject,
                serde_json::from_str(&detail).unwrap_or(Value::Null),
            )
        })
        .collect()
    }

    /// Work projects over HTTP: made, listed with their sessions and
    /// memories, changed a field at a time, removed with their sessions
    /// kept; a session starts in one, moves between them and out, and
    /// comes back from the archive.
    #[test]
    fn work_projects_hold_sessions_that_move_between_them_over_http() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let top = tempfile::tempdir().unwrap();
        let folder = owners_folder(&top);
        let (h, _opened, _script) = fake_handler(
            &ts,
            json!([
                {"content": "Sorted."},
                {"content": "A code reply."},
                {"content": "Sorted again."}
            ]),
        );
        let (code, body, raw) = call(&h, "GET", "/api/v1/work/projects", Value::Null);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["projects"], json!([]));

        // What a new project refuses, each with what, why and fix.
        for (sent, error) in [
            (json!({"note": "no name"}), "Invalid name"),
            (json!({"name": "   "}), "Invalid name"),
            (
                json!({"name": "n".repeat(81)}),
                "A Work project's name has at most 80 characters, not 81",
            ),
            (
                json!({"name": "x", "folder": "/no/such/folder/anywhere"}),
                "That folder is not there",
            ),
            (
                json!({"name": "x", "folder": ts.home.clone()}),
                "That folder is Hive's own",
            ),
        ] {
            let (code, body, raw) = call(&h, "POST", "/api/v1/work/projects", sent);
            assert_eq!(code, 400, "{raw}");
            assert_eq!(body["error"], error, "{raw}");
            assert!(!body["fix"].as_str().unwrap_or("").is_empty(), "{raw}");
        }
        // A folder is a place on this machine's disk.
        let (code, body, raw) = crate::test_helpers_http::request(
            h.clone(),
            "POST",
            "/api/v1/work/projects",
            &json_body(json!({"name": "x", "folder": folder.display().to_string()})),
            &[("Host", "192.168.1.5:8765")],
        );
        assert_eq!(code, 403, "{raw}");
        assert_eq!(
            body["error"],
            "A folder is picked on the machine that runs Hive"
        );
        assert!(ts.work_projects().unwrap().is_empty(), "nothing was made");

        // Made, with the exact shape the console reads.
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/work/projects",
            json!({"name": "  Tax 2026 ", "folder": folder.display().to_string(), "note": " for the accountant "}),
        );
        assert_eq!(code, 201, "{raw}");
        let made = &body["project"];
        assert_eq!(made["id"], "WP-001");
        assert_eq!(made["name"], "Tax 2026");
        assert_eq!(made["folder"], folder.display().to_string());
        assert_eq!(made["note"], "for the accountant");
        assert_eq!(made["sessions"], 0);
        assert_eq!(made["last_at"], "");
        assert_eq!(made["memory_key"], "work-project-wp-001");
        assert_eq!(made["memories"], 0);
        assert!(!made["created_at"].as_str().unwrap().is_empty());
        assert_eq!(made["created_at"], made["updated_at"]);
        let mut keys: Vec<&String> = made.as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "created_at",
                "folder",
                "id",
                "last_at",
                "memories",
                "memory_key",
                "name",
                "note",
                "sessions",
                "updated_at"
            ]
        );
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/work/projects",
            json!({"name": "tax 2026"}),
        );
        assert_eq!(code, 400, "{raw}");
        assert_eq!(
            body["error"],
            "A Work project is already called Tax 2026 (WP-001)"
        );
        assert_eq!(body["fix"], "Pick another name or use that project.");
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/work/projects",
            json!({"name": "House move"}),
        );
        assert_eq!(code, 201, "{raw}");
        assert_eq!(body["project"]["id"], "WP-002");
        assert_eq!(body["project"]["folder"], "");

        // Changed a field at a time; an empty folder clears it.
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/work/projects/WP-002",
            json!({"note": "boxes, movers, the lease"}),
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["project"]["name"], "House move");
        assert_eq!(body["project"]["note"], "boxes, movers, the lease");
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/work/projects/WP-002",
            json!({"name": "House move 2027", "folder": folder.display().to_string()}),
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["project"]["name"], "House move 2027");
        assert_eq!(body["project"]["folder"], folder.display().to_string());
        assert_eq!(body["project"]["note"], "boxes, movers, the lease");
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/work/projects/WP-002",
            json!({"folder": ""}),
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["project"]["folder"], "");
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/work/projects/WP-002",
            json!({"name": "TAX 2026"}),
        );
        assert_eq!(code, 400, "{raw}");
        assert_eq!(
            body["error"],
            "A Work project is already called Tax 2026 (WP-001)"
        );
        for (method, path) in [
            ("POST", "/api/v1/work/projects/WP-009"),
            ("DELETE", "/api/v1/work/projects/WP-009"),
        ] {
            let (code, body, raw) = call(&h, method, path, json!({"name": "x"}));
            assert_eq!(code, 404, "{method} {raw}");
            assert_eq!(body["error"], "No such Work project", "{raw}");
        }
        let (code, _, _) = call(&h, "GET", "/api/v1/work/projects/WP-001", Value::Null);
        assert_eq!(code, 405);
        let (code, _, _) = call(&h, "DELETE", "/api/v1/work/projects", Value::Null);
        assert_eq!(code, 405);

        // A session starts in a project: it works in the project's folder
        // when it names none, and every session's JSON names its project.
        for (sent, error) in [
            (
                json!({"text": "x", "mode": "work", "work_project": "WP-009"}),
                "No such Work project",
            ),
            (
                json!({"text": "x", "work_project": "WP-001"}),
                "Only a work session belongs to a Work project",
            ),
        ] {
            let (code, body, raw) = call(&h, "POST", "/api/v1/chat", sent);
            assert_eq!(code, 400, "{raw}");
            assert_eq!(body["error"], error, "{raw}");
            assert!(!body["fix"].as_str().unwrap_or("").is_empty(), "{raw}");
        }
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "sort the receipts", "mode": "work", "work_project": "WP-001"}),
        );
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        assert_eq!(body["conversation"]["work_project"], "WP-001");
        assert_eq!(body["conversation"]["folder"], folder.display().to_string());
        let shown = wait_idle(&h, &id);
        assert_eq!(shown["conversation"]["work_project"], "WP-001");
        let (code, body, raw) = call(&h, "POST", "/api/v1/chat", json!({"text": "hello"}));
        assert_eq!(code, 201, "{raw}");
        let code_id = body["conversation"]["id"].as_str().unwrap().to_string();
        assert_eq!(body["conversation"]["work_project"], "");
        wait_idle(&h, &code_id);

        // The list: the project worked in last first, with its sessions
        // and its memories counted.
        let (code, _, raw) = call(
            &h,
            "POST",
            "/api/v1/memory",
            json!({"key": "work-project-wp-001", "text": "the accountant is Ms Rao"}),
        );
        assert_eq!(code, 201, "{raw}");
        let (code, body, raw) = call(&h, "GET", "/api/v1/work/projects", Value::Null);
        assert_eq!(code, 200, "{raw}");
        let listed = body["projects"].as_array().unwrap();
        assert_eq!(listed.len(), 2, "{raw}");
        assert_eq!(listed[0]["id"], "WP-001");
        assert_eq!(listed[0]["sessions"], 1);
        assert_eq!(listed[0]["memories"], 1);
        assert_eq!(listed[0]["last_at"], shown["conversation"]["last_at"]);
        assert_eq!(listed[1]["id"], "WP-002");
        assert_eq!(listed[1]["sessions"], 0);
        assert_eq!(listed[1]["last_at"], "");

        // Moved to another project, out of every one, and back.
        let moved = |to: Value| {
            call(
                &h,
                "POST",
                &format!("/api/v1/chat/{id}/project"),
                json!({"work_project": to}),
            )
        };
        let (code, body, raw) = moved(json!("WP-002"));
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["conversation"]["work_project"], "WP-002");
        assert_eq!(
            body["conversation"]["folder"],
            folder.display().to_string(),
            "the session keeps its folder"
        );
        let (code, body, raw) = moved(json!(""));
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["conversation"]["work_project"], "");
        let (code, body, raw) = moved(json!("WP-009"));
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["error"], "No such Work project");
        let (code, body, raw) = call(&h, "POST", &format!("/api/v1/chat/{id}/project"), json!({}));
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["error"], "Invalid work_project");
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{code_id}/project"),
            json!({"work_project": "WP-002"}),
        );
        assert_eq!(code, 400, "{raw}");
        assert_eq!(
            body["error"],
            "Only a Work session belongs to a Work project"
        );
        let (code, body, raw) = moved(json!("WP-002"));
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["conversation"]["work_project"], "WP-002");

        // The owner finishes it; it stays in the list, finished.
        let (code, body, raw) = call(&h, "POST", &format!("/api/v1/chat/{id}/close"), Value::Null);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["conversation"]["status"], "closed");
        assert_eq!(body["conversation"]["note"], "closed by you");
        let (_, body, _) = call(&h, "GET", "/api/v1/chat?mode=work", Value::Null);
        assert_eq!(body["conversations"][0]["id"], id.as_str());

        // Put away and brought back: Work only.
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/archive"),
            Value::Null,
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["conversation"]["status"], "archived");
        let (_, body, _) = call(&h, "GET", "/api/v1/work/projects", Value::Null);
        assert_eq!(
            body["projects"][0]["sessions"], 0,
            "an archived session is not counted"
        );
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/unarchive"),
            Value::Null,
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["conversation"]["status"], "idle");
        assert_eq!(body["conversation"]["work_project"], "WP-002");
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/unarchive"),
            Value::Null,
        );
        assert_eq!(
            code, 200,
            "one that is not archived is left as it is: {raw}"
        );
        assert_eq!(body["conversation"]["status"], "idle");
        // A message brings an archived one back too, and its turn runs.
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/archive"),
            Value::Null,
        );
        assert_eq!(code, 200);
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/message"),
            json!({"text": "one more receipt came in"}),
        );
        assert_eq!(code, 200, "{raw}");
        assert_ne!(body["conversation"]["status"], "archived", "{raw}");
        let shown = wait_idle(&h, &id);
        assert_eq!(shown["conversation"]["status"], "idle");
        assert_eq!(
            shown["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|x| x["role"] == "assistant")
                .count(),
            2,
            "the agent answered the message that brought it back: {shown:?}"
        );
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{code_id}/archive"),
            Value::Null,
        );
        assert_eq!(code, 200);
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{code_id}/unarchive"),
            Value::Null,
        );
        assert_eq!(code, 400, "{raw}");
        assert_eq!(
            body["error"],
            "Only a Work session comes back from the archive"
        );

        // Removed: its sessions stay, in no project; what it remembered
        // goes with it, and its number is never given to another project.
        let (code, body, raw) = call(&h, "DELETE", "/api/v1/work/projects/WP-002", Value::Null);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            body,
            json_map(json!({"ok": true, "sessions": 1, "memories": 0}))
        );
        let shown = wait_idle(&h, &id);
        assert_eq!(shown["conversation"]["work_project"], "");
        let kept = std::path::Path::new(&ts.home).join("memory/work-project-wp-001.md");
        assert!(kept.is_file());
        let (code, body, raw) = call(&h, "DELETE", "/api/v1/work/projects/WP-001", Value::Null);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            body,
            json_map(json!({"ok": true, "sessions": 0, "memories": 1}))
        );
        assert!(!kept.exists(), "the project's memory file went with it");
        let (_, body, _) = call(&h, "GET", "/api/v1/work/projects", Value::Null);
        assert_eq!(body["projects"], json!([]));
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/work/projects",
            json!({"name": "Tax 2026"}),
        );
        assert_eq!(code, 201, "{raw}");
        assert_eq!(
            body["project"]["id"], "WP-003",
            "a removed project's id is not handed out again"
        );
        assert_eq!(body["project"]["memories"], 0);
        let (code, _, _) = call(&h, "DELETE", "/api/v1/work/projects/WP-003", Value::Null);
        assert_eq!(code, 200);

        // Each write left an event.
        let added = events_of(&ts, "work_project.added");
        assert_eq!(
            added.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(),
            ["WP-001", "WP-002", "WP-003"]
        );
        assert_eq!(added[0].1["name"], "Tax 2026");
        let updated = events_of(&ts, "work_project.updated");
        assert_eq!(updated.len(), 3, "{updated:?}");
        assert_eq!(updated[1].1["changed"], json!(["name", "folder"]));
        let moves = events_of(&ts, "work_project.moved");
        assert_eq!(
            moves
                .iter()
                .map(|(s, d)| (
                    s.as_str(),
                    d["was"].as_str().unwrap(),
                    d["work_project"].as_str().unwrap()
                ))
                .collect::<Vec<_>>(),
            [
                (id.as_str(), "WP-001", "WP-002"),
                (id.as_str(), "WP-002", ""),
                (id.as_str(), "", "WP-002")
            ]
        );
        let removed = events_of(&ts, "work_project.removed");
        assert_eq!(removed.len(), 3, "{removed:?}");
        assert_eq!(removed[0].1["sessions"], 1);
        assert_eq!(removed[1].1["memories"], 1);

        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/archive"),
            Value::Null,
        );
        assert_eq!(code, 200);
        std::thread::sleep(Duration::from_millis(100));
    }

    /// A Work session that stood closed before Work sessions stayed open
    /// (its agent finished it, or the owner did) is open again when the
    /// hub starts; its sub-session and a Code session stay as they were.
    #[test]
    fn a_work_session_closed_before_is_open_again_when_the_hub_starts() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        for (id, mode, parent) in [
            ("chat-w", "work", ""),
            ("chat-w-owner", "work", ""),
            ("chat-w-sub", "work", "chat-w"),
            ("chat-c", "code", ""),
        ] {
            let note = if id == "chat-w-owner" {
                hive_store::CLOSED_BY_OWNER_NOTE
            } else {
                "Finished: all sorted"
            };
            ts.chat_create(&Conversation {
                id: id.into(),
                status: "closed".into(),
                note: note.into(),
                mode: mode.into(),
                parent: parent.into(),
                ..Conversation::default()
            })
            .unwrap();
        }
        // The hub builds its manager on the first request.
        let h = handler(&ts);
        let (code, body, raw) = call(&h, "GET", "/api/v1/chat?mode=work", Value::Null);
        assert_eq!(code, 200, "{raw}");
        let status = |id: &str| -> (String, String) {
            let row = body["conversations"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == id)
                .unwrap_or_else(|| panic!("{id} is not listed: {raw}"));
            (
                row["status"].as_str().unwrap().to_string(),
                row["note"].as_str().unwrap().to_string(),
            )
        };
        assert_eq!(status("chat-w"), ("idle".to_string(), String::new()));
        assert_eq!(
            status("chat-w-owner"),
            ("closed".to_string(), "closed by you".to_string()),
            "the owner finished this one"
        );
        assert_eq!(
            status("chat-w-sub"),
            ("closed".to_string(), "Finished: all sorted".to_string())
        );
        assert_eq!(ts.chat_get("chat-c").unwrap().unwrap().status, "closed");
    }

    fn json_map(v: Value) -> JsonMap {
        v.as_object().cloned().unwrap().into_iter().collect()
    }

    /// `GET chat?mode=work` is every Work session that is not archived,
    /// whatever its status or age, newest first and a page at a time; the
    /// Code list and the archived page stay as they were.
    #[test]
    fn the_work_list_is_every_work_session_a_page_at_a_time() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _opened, _script) = fake_handler(&ts, json!([]));
        let row = |id: &str, mode: &str, status: &str, day: u32| {
            ts.chat_create(&Conversation {
                id: id.into(),
                title: id.into(),
                status: status.into(),
                mode: mode.into(),
                last_at: format!("2026-01-{day:02}T09:00:00Z"),
                auto_approve: true,
                ..Conversation::default()
            })
            .unwrap();
        };
        // Months old, in every status a Work session can stand in.
        row("chat-w1", "work", "idle", 1);
        row("chat-w2", "work", "closed", 2);
        row("chat-w3", "work", "ended", 3);
        row("chat-w4", "work", "idle", 4);
        row("chat-w5", "work", "idle", 5);
        row("chat-gone", "work", "archived", 6);
        row("chat-code", "code", "idle", 7);
        // Not counted as put away: a sub-session that went with its
        // session, and a Code session.
        ts.chat_create(&Conversation {
            id: "chat-gone-sub".into(),
            status: "archived".into(),
            mode: "work".into(),
            parent: "chat-gone".into(),
            last_at: "2026-01-06T09:00:00Z".into(),
            ..Conversation::default()
        })
        .unwrap();
        row("chat-code-gone", "code", "archived", 8);
        let list = |query: &str| {
            let (code, body, raw) = call(&h, "GET", &format!("/api/v1/chat?{query}"), Value::Null);
            assert_eq!(code, 200, "{raw}");
            let ids: Vec<String> = body["conversations"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["id"].as_str().unwrap().to_string())
                .collect();
            (ids, body)
        };

        let (ids, body) = list("mode=work");
        assert_eq!(ids, ["chat-w5", "chat-w4", "chat-w3", "chat-w2", "chat-w1"]);
        assert_eq!(body["tasks"], json!([]));
        assert_eq!(body["done_total"], 0);
        assert_eq!(body["archived_total"], 1);
        assert_eq!(body["has_more"], false);
        assert_eq!(body["next_before"], Value::Null);
        assert_eq!(body["conversations"][0]["work_project"], "");

        let (ids, body) = list("mode=work&limit=2");
        assert_eq!(ids, ["chat-w5", "chat-w4"]);
        assert_eq!(body["has_more"], true);
        assert_eq!(body["next_before"], "2026-01-04T09:00:00Z~chat-w4");
        let (ids, body) = list("mode=work&limit=2&before=2026-01-04T09:00:00Z~chat-w4");
        assert_eq!(ids, ["chat-w3", "chat-w2"]);
        assert_eq!(body["has_more"], true);
        assert_eq!(body["next_before"], "2026-01-02T09:00:00Z~chat-w2");
        let (ids, body) = list("mode=work&before=2026-01-02T09:00:00Z~chat-w2");
        assert_eq!(ids, ["chat-w1"]);
        assert_eq!(body["archived_total"], 1, "every page carries it");
        assert_eq!(body["has_more"], false);
        assert_eq!(body["next_before"], Value::Null);
        let (code, _, _) = call(&h, "GET", "/api/v1/chat?mode=work&limit=x", Value::Null);
        assert_eq!(code, 400);

        // The archived page and the Code list are as they were.
        let (ids, body) = list("archived=1&mode=work");
        assert_eq!(ids, ["chat-gone-sub", "chat-gone"]);
        assert!(!body.contains_key("archived_total"), "{body:?}");
        assert_eq!(body["has_more"], false);
        let (ids, body) = list("mode=code");
        assert_eq!(ids, ["chat-code"]);
        assert!(!body.contains_key("has_more"), "{body:?}");
        assert_eq!(body["done_total"], 0);
        let (ids, _) = list("");
        assert_eq!(
            ids,
            ["chat-code", "chat-w5", "chat-w4", "chat-w3", "chat-w1"],
            "no mode is the default list: open sessions and the ones closed this week"
        );
    }

    /// Through the team front the changed files are named and nothing of
    /// them leaves the machine: no bytes, no put back, nothing opened, no
    /// folder named for a new session.
    #[test]
    fn the_team_front_reads_the_names_and_none_of_the_files() {
        let _env = hive_testutil::env_lock();
        let _serial = crate::test_helpers::serial();
        let ts = additions_store(false);
        let top = tempfile::tempdir().unwrap();
        let folder = owners_folder(&top);
        let (h, opened, _script) = fake_handler(
            &ts,
            json!([
                {"command": "printf 'changed\\n' > q3.csv"},
                {"content": "Done."}
            ]),
        );
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "change q3.csv", "mode": "work", "folder": folder.display().to_string()}),
        );
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        wait_idle(&h, &id);

        const FRONT: &str = "https://team.example.com";
        const ALICE: [u8; 32] = [7; 32];
        ts.set_setting("human", "hub.allow_remote", FRONT).unwrap();
        // A member whose passkey signs writes: the front's gate lets her
        // writes through, so what refuses them below is the route itself.
        ts.member_put(
            "human",
            &hive_store::MemberInput {
                credential_id: "alice-key".into(),
                member: "user_alice".into(),
                name: "Alice".into(),
                role: "owner".into(),
                public_key: b64url(&p256::public_key_for_tests(&ALICE).unwrap().to_spki()),
            },
        )
        .unwrap();
        let hh = Arc::new(h.clone());
        let front = crate::test_helpers::TestServer::start_on(
            Arc::new(move |w, r| hh.serve_http(w, r)),
            true,
        );
        let client = crate::test_helpers::client();
        let get = |path: &str| {
            let resp = client
                .get(format!("{}{}", front.url, path))
                .header("Host", "team.example.com")
                .send()
                .unwrap();
            (
                resp.status().as_u16(),
                resp.json::<Value>().unwrap_or(Value::Null),
            )
        };
        // The session and the names of what it changed are readable.
        let (code, body) = get(&format!("/api/v1/chat/{id}"));
        assert_eq!(code, 200, "{body}");
        assert_eq!(body["files"]["changed"][0]["path"], "q3.csv");
        // The bytes are not.
        for path in [
            format!("/api/v1/chat/{id}/file?path=q3.csv"),
            format!("/api/v1/chat/{id}/file?path=q3.csv&original=1"),
        ] {
            let (code, body) = get(&path);
            assert_eq!(code, 403, "{path}: {body}");
            assert_eq!(
                body["error"], "Files are downloaded on the machine that runs Hive",
                "{path}"
            );
        }
        // Writes signed by a member's passkey pass the front's gate (an
        // unsigned one would stop there and prove nothing about these
        // routes); each is then refused by the route's own rule.
        let mut count = 0u32;
        let mut signed = |path: &str, body: Value| {
            let nonce = {
                let resp = client
                    .get(format!("{}/api/v1/nonce", front.url))
                    .header("Host", "team.example.com")
                    .send()
                    .unwrap();
                assert_eq!(resp.status().as_u16(), 200);
                let body: Value = resp.json().unwrap();
                body["nonce"].as_str().unwrap().to_string()
            };
            let body = json_body(body);
            count += 1;
            let challenge = webauthn::write_challenge(&nonce, "POST", path, body.as_bytes());
            let a = webauthn::assertion_for_tests(&ALICE, "alice-key", FRONT, &challenge, count);
            let resp = client
                .post(format!("{}{}", front.url, path))
                .header("Host", "team.example.com")
                .header("Origin", FRONT)
                .header("Content-Type", "application/json")
                .header(webauthn::NONCE_HEADER, nonce)
                .header(webauthn::CREDENTIAL_HEADER, "alice-key")
                .header(
                    webauthn::AUTHENTICATOR_HEADER,
                    b64url(&a.authenticator_data),
                )
                .header(webauthn::CLIENT_DATA_HEADER, b64url(&a.client_data_json))
                .header(webauthn::SIGNATURE_HEADER, b64url(&a.signature))
                .body(body)
                .send()
                .unwrap();
            (
                resp.status().as_u16(),
                resp.json::<Value>().unwrap_or(Value::Null),
            )
        };
        // The gate does let her writes through: a signed write that these
        // rules do not cover succeeds.
        let (code, body) = signed(&format!("/api/v1/chat/{id}/title"), json!({"title": "Q3"}));
        assert_eq!(code, 200, "{body}");
        let (code, body) = signed(
            &format!("/api/v1/chat/{id}/restore"),
            json!({"path": "q3.csv"}),
        );
        assert_eq!(code, 403, "{body}");
        assert_eq!(
            body["error"],
            "A file is put back on the machine that runs Hive"
        );
        let (code, body) = signed(
            &format!("/api/v1/chat/{id}/open"),
            json!({"path": "q3.csv"}),
        );
        assert_eq!(code, 403, "{body}");
        assert_eq!(
            body["error"],
            "Files are opened on the machine that runs Hive"
        );
        let (code, body) = signed(
            "/api/v1/chat",
            json!({"text": "x", "mode": "work", "folder": folder.display().to_string()}),
        );
        assert_eq!(code, 403, "{body}");
        assert_eq!(
            body["error"],
            "A folder is picked on the machine that runs Hive"
        );
        assert_eq!(
            ts.chat_list_work(10).unwrap().len(),
            1,
            "no second work session was made"
        );
        assert_eq!(
            std::fs::read_to_string(folder.join("q3.csv")).unwrap(),
            "changed\n",
            "nothing was put back"
        );
        assert!(opened.lock().unwrap().is_empty(), "nothing was opened");
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/archive"),
            Value::Null,
        );
        assert_eq!(code, 200);
        std::thread::sleep(Duration::from_millis(100));
    }
}
