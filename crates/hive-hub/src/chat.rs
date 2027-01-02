//! `/api/v1/chat`: the hub's conversations - ask an agent to work, watch
//! it, answer its questions, see what it made.
//!
//! The agents run inside the hub process (one worker thread per
//! conversation with a turn in flight) through
//! [`hive_harness::conversation::Manager`]; this module is the HTTP skin:
//! rows and messages from the store, live state from the manager, steps
//! from the harness session the conversation currently runs, the
//! artifacts folder as files, the branch's changes from git.
use crate::additions::{
    ADDITION_WRITES, addition_failure, addition_method, addition_not_found, addition_string,
};
use crate::httpx::{Request, ResponseWriter};
use crate::server::{Handler, JsonMap, write_error, write_json};
use hive_harness::conversation::{ImageAttachment, Manager};
use hive_store::Conversation;
use hyper::header::{self, HeaderValue};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// The manager, built on first use from the handler's store; tests seed it
/// with a pinned provider.
pub(crate) type Chats = Arc<Mutex<Option<Arc<Manager>>>>;

/// The most bytes one artifact may be served at.
pub(crate) const ARTIFACT_LIMIT: u64 = 20 * 1024 * 1024;
const AGENT_APP: &str = "app.html";
/// How many conversations a list returns.
const LIST_LIMIT: i64 = 200;
/// How many closed or archived conversations one "Show older" page holds.
const PAGE_LIMIT: i64 = 50;
/// How large a `/message` body may be: every inline image a message may
/// carry at its largest, base64 (4/3), plus the text.
const MESSAGE_BODY_LIMIT: usize = hive_harness::conversation::ATTACHMENTS_PER_MESSAGE
    * hive_harness::conversation::IMAGE_LIMIT
    / 3
    * 4
    + crate::server::JSON_BODY_LIMIT;

/// How often the hub looks for conversations that have sat idle long
/// enough to let their agents go.
const IDLE_RELEASE_TICK: std::time::Duration = std::time::Duration::from_secs(30);

/// Lets go of the agents of conversations idle for `chat.idle_release_minutes`
/// or longer ([`Manager::release_idle`]), every [`IDLE_RELEASE_TICK`],
/// until the hub stops. The setting is read on each pass, so a change
/// takes effect without a restart; 0 keeps every agent.
pub(crate) fn idle_release_loop(ctx: &hive_bus::CancellationToken, chats: &Chats) {
    // `done` is a receiver that disconnects when the token is cancelled, so
    // the wait ends early on a shutdown instead of at the next tick.
    let done = ctx.done();
    loop {
        let _ = done.recv_timeout(IDLE_RELEASE_TICK);
        if ctx.is_cancelled() {
            return;
        }
        let manager = chats.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(m) = manager {
            m.release_idle_by_setting();
        }
    }
}

/// How long the wake loop waits on the bus between checks of the stop flag.
const WAKE_RECV: std::time::Duration = std::time::Duration::from_secs(15);

/// Turns every `chat.wake` event (`hive chat wake`, run by a script an
/// agent left running) into a turn of the conversation it names
/// ([`Manager::wake`]), and every `chat.finish` (the daemon's delivery pass
/// saw the conversation's pull request merged) into its finish
/// ([`Manager::finish_from`]), until the hub stops. The bus sequence delivered up
/// to is kept in the store (`chat.wake.cursor`), so a wake sent while no
/// hub ran reaches its agent when the next hub starts.
pub(crate) fn wake_loop(
    ctx: &hive_bus::CancellationToken,
    store: &hive_store::Store,
    chats: &Chats,
) {
    use hive_harness::conversation::{FINISH_ACTION, START_ACTION, WAKE_ACTION, WAKE_CURSOR_KEY};
    let since = match store
        .meta(WAKE_CURSOR_KEY)
        .ok()
        .filter(|(_, found)| *found)
        .and_then(|(v, _)| v.trim().parse::<i64>().ok())
    {
        Some(seq) => seq,
        None => {
            // First hub with the feature: nothing could have woken a
            // conversation before now, so start here and say so, so the
            // next start has a cursor to resume from.
            let seq = hive_bus::last_id(store).unwrap_or(0);
            let _ = store.set_meta(WAKE_CURSOR_KEY, &seq.to_string());
            seq
        }
    };
    let tail = hive_bus::tail(
        ctx.clone(),
        store.clone(),
        since,
        hive_bus::Filter {
            actions: vec![
                WAKE_ACTION.to_string(),
                FINISH_ACTION.to_string(),
                START_ACTION.to_string(),
            ],
            ..Default::default()
        },
        std::time::Duration::from_secs(1),
    );
    // Start after the cursor exists, so even a run due at startup reaches
    // the wake stream. Check on elapsed time, not just on a quiet bus.
    let mut check_at = std::time::Instant::now();
    loop {
        if ctx.is_cancelled() {
            return;
        }
        if std::time::Instant::now() >= check_at {
            if let Err(e) = hive_harness::work_automation::fire_due(store, chrono::Utc::now()) {
                eprintln!("checking Work automations: {e:#}");
            }
            check_at = std::time::Instant::now() + WAKE_RECV;
        }
        let event = match tail
            .recv_timeout(check_at.saturating_duration_since(std::time::Instant::now()))
        {
            Ok(event) => event,
            Err(err) if err.is_timeout() => continue,
            Err(_) => return,
        };
        let manager = chats.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(m) = manager {
            deliver_wake(&m, &event);
        }
        let _ = store.set_meta(WAKE_CURSOR_KEY, &event.id.to_string());
    }
}

/// Hands one `chat.wake` event to its conversation as a turn, or one
/// `chat.finish` (the daemon saw the conversation's pull request merged)
/// as its finish; an event for a conversation that is gone or archived is
/// dropped with a log line, not an error that stops the loop.
pub(crate) fn deliver_wake(m: &Manager, event: &hive_bus::Event) {
    let detail = serde_json::from_str::<Value>(&event.detail).ok();
    let text = detail
        .as_ref()
        .and_then(|d| d.get("text").and_then(Value::as_str))
        .unwrap_or(&event.detail);
    let done = if event.action == hive_harness::conversation::FINISH_ACTION {
        m.finish_from(&event.subject, text).map(|_| ())
    } else if event.action == hive_harness::conversation::START_ACTION {
        start_from(m, event)
    } else if detail
        .as_ref()
        .is_some_and(|d| d["work_automation"].is_i64())
    {
        // The scheduler marks its events; an ordinary wake's actor name is not proof.
        m.automation_wake(&event.subject, text, &event.actor)
    } else {
        m.wake(&event.subject, text, &event.actor)
    };
    if let Err(err) = done {
        eprintln!("{} {}: {err:#}", event.action, event.subject);
    }
}

/// Starts the session one `chat.start` event asks for (`hive session
/// start`, the daemon's doctor): its title, project and first message come
/// from the event. A doctor's start (`"doctor": true`) is created by
/// [`hive_harness::conversation::DOCTOR_ACTOR`], so its agent asks the
/// owner before anything outside Hive.
fn start_from(m: &Manager, event: &hive_bus::Event) -> anyhow::Result<()> {
    let d: Value = serde_json::from_str(&event.detail).unwrap_or(Value::Null);
    let field = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let project = match field("project") {
        p if p.is_empty() => event.subject.clone(),
        p => p,
    };
    let by = if d.get("doctor").and_then(Value::as_bool).unwrap_or(false) {
        hive_harness::conversation::DOCTOR_ACTOR.to_string()
    } else {
        event.actor.clone()
    };
    // `hive session start --from ID`: a session split off that one, which
    // carries its conversation; the project is the event's own when it
    // names one, else the source's.
    let split_from = field("split_from");
    if !split_from.is_empty() {
        let upto = d.get("upto").and_then(Value::as_i64).unwrap_or(0);
        return m
            .split(
                &split_from,
                &field("title"),
                &field("project"),
                upto,
                &field("text"),
                &event.actor,
            )
            .map(|_| ());
    }
    m.create(&field("title"), &project, false, &field("text"), &by)
        .map(|_| ())
}

impl Handler {
    pub(crate) fn chats(&self) -> Option<Arc<Manager>> {
        self.open_chats().map(|(m, _, _)| m)
    }

    /// The manager, built now when it was not yet, with the ids of the
    /// conversations whose turn the last hub left cut and of those whose
    /// turn it stopped to restart and that carry on now (both empty when
    /// the manager already existed). A new manager holds no runtime, so
    /// rows that still say "running" are the last hub's: they go idle with
    /// a note before anything is served.
    pub(crate) fn open_chats(&self) -> Option<(Arc<Manager>, Vec<String>, Vec<String>)> {
        let store = self.store.as_deref()?;
        let mut slot = self.chats.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = slot.as_ref() {
            return Some((m.clone(), Vec::new(), Vec::new()));
        }
        let manager = Manager::new(&store.home, store.clone());
        // Only the owner finishes a Work session: one that an older Hive let
        // its agent close is open again, as it was left. An older store
        // without the column has none.
        let _ = store.chat_reopen_work();
        // Every open session of a project has a task on the board: the
        // sessions of a store from before that rule get theirs now, and a
        // task a failed write left behind its session is caught up.
        if let Err(e) = store.session_tasks_reconcile() {
            eprintln!("sessions: their tasks were not brought in step: {e:#}");
        }
        let cut = manager.recover();
        let carried = manager.carry_on_restarted();
        let manager = Arc::new(manager);
        *slot = Some(manager.clone());
        Some((manager, cut, carried))
    }

    pub(crate) fn addition_chat(&self, w: &mut ResponseWriter, r: &Request, parts: Vec<String>) {
        // The fleet's own sessions are jobs, not conversations: they are
        // read before the conversations table and the manager are asked for.
        if parts.get(1).is_some_and(|p| p == "background") {
            self.addition_chat_background(w, r, &parts);
            return;
        }
        if !self.addition_available(w, r, vec!["conversations".to_string()]) {
            return;
        }
        let Some(chats) = self.chats() else {
            addition_not_found(w);
            return;
        };
        match parts.as_slice() {
            [_] => {
                if !addition_method(w, r, vec!["GET".to_string(), "POST".to_string()]) {
                    return;
                }
                if r.method == "POST" {
                    self.chat_create(w, r, &chats);
                } else {
                    self.chat_list(w, r, &chats);
                }
            }
            [_, id] => {
                if addition_method(w, r, vec!["GET".to_string()]) {
                    self.chat_show(w, r, &chats, id);
                }
            }
            [_, id, action] if action == "diff" => {
                if addition_method(w, r, vec!["GET".to_string()]) {
                    self.chat_diff(w, &chats, id);
                }
            }
            [_, id, action] if action == "file" => {
                if addition_method(w, r, vec!["GET".to_string(), "HEAD".to_string()]) {
                    self.work_file(w, r, &chats, id);
                }
            }
            [_, id, action] if action == "upload" => {
                if addition_method(w, r, vec!["POST".to_string()]) {
                    self.chat_upload(w, r, &chats, id);
                }
            }
            [_, id, action, rest @ ..] if action == "terminal" => {
                self.chat_terminal(w, r, &chats, id, rest);
            }
            [_, id, action, rest @ ..] if action == "browser" => {
                self.chat_browser(w, r, &chats, id, rest);
            }
            [_, id, action] => {
                if addition_method(w, r, vec!["POST".to_string()]) {
                    self.chat_action(w, r, &chats, id, action);
                }
            }
            [_, id, kind, name] if kind == "artifacts" || kind == "attachments" => {
                if addition_method(w, r, vec!["GET".to_string(), "HEAD".to_string()]) {
                    self.chat_file(w, r, &chats, id, kind, name);
                }
            }
            [_, id, kind, message_n, n] if kind == "image" => {
                if addition_method(w, r, vec!["GET".to_string(), "HEAD".to_string()]) {
                    self.chat_image(w, r, &chats, id, message_n, n);
                }
            }
            _ => addition_not_found(w),
        }
    }

    fn chat_list(&self, w: &mut ResponseWriter, r: &Request, chats: &Manager) {
        let Some(store) = self.store.as_deref() else {
            return;
        };
        // TASK-206: the default list is every open conversation plus the
        // ones closed in the last week (`done_total` counts every closed
        // one); `closed=1` or `archived=1` is one page of those, newest
        // first, `before=<time>~<id>` the page after it, and the console
        // adds the pages to the list it holds. `all=1` is the archived
        // page, as older consoles asked for it.
        let flag = |k: &str| matches!(r.query(k).as_str(), "1" | "true" | "yes");
        let page_of = if flag("archived") || flag("all") {
            "archived"
        } else if flag("closed") {
            "closed"
        } else {
            ""
        };
        // `mode=code` or `mode=work` lists the sessions of that kind of
        // work alone; without it the list is every session, as before.
        let Some(mode) = list_mode(w, r) else {
            return;
        };
        if !page_of.is_empty() {
            self.chat_list_page(w, r, chats, store, page_of, &mode);
            return;
        }
        // A finished Work session keeps its place, so Work has no "closed in
        // the last week": `mode=work` is every Work session that is not
        // archived, whatever its status or age, a page at a time.
        if mode == "work" {
            self.chat_list_work(w, r, chats, store);
            return;
        }
        let since = crate::chat_tasks::keep_since(&store.now());
        let rows = match store.chat_list_recent_in(&mode, &since, LIST_LIMIT) {
            Ok(rows) => rows,
            Err(e) => {
                addition_failure(w, e);
                return;
            }
        };
        let done_total = match store.chat_count_in(&mode, "closed") {
            Ok(n) => n,
            Err(e) => {
                addition_failure(w, e);
                return;
            }
        };
        let waiting = chats.waiting_to_land(&rows);
        let reviewing = chats.reviewing(&rows);
        let mut prs = ProjectPrs::new(store, chats);
        let items: Vec<Value> = rows
            .iter()
            .map(|row| {
                conversation_json(
                    row,
                    chats,
                    waiting.contains(&row.id),
                    reviewing.contains(&row.id),
                    prs.of(row),
                    r.via_front,
                )
            })
            .collect();
        // The tasks the page groups conversations under (chat_tasks); an
        // older store without the task tables lists none. Desk work has
        // no tasks: they belong to projects.
        let tasks = if mode == "work" {
            Vec::new()
        } else {
            match crate::chat_tasks::task_groups(store, false) {
                Ok(tasks) => tasks,
                Err(e) => {
                    addition_failure(w, e);
                    return;
                }
            }
        };
        write_json(
            w,
            200,
            json!({"conversations": items, "tasks": tasks, "done_total": done_total}),
        );
    }

    /// `GET chat?mode=work`: one page of the Work sessions that are not
    /// archived, newest movement first: the first holds up to
    /// [`LIST_LIMIT`], `before=<time>~<id>` asks for the one after it
    /// (`limit` rows, [`PAGE_LIMIT`] when left out). Work has no tasks and
    /// no finished pile, so `tasks` is empty and `done_total` 0;
    /// `archived_total` counts the top-level Work sessions put away.
    fn chat_list_work(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        chats: &Manager,
        store: &hive_store::Store,
    ) {
        let before = r.query("before");
        let fallback = if before.is_empty() {
            LIST_LIMIT
        } else {
            PAGE_LIMIT
        };
        let (limit, ok) =
            crate::additions::addition_integer(w, &r.query("limit"), "limit", fallback, LIST_LIMIT);
        if !ok {
            return;
        }
        let limit = limit.max(1);
        let cursor =
            (!before.is_empty()).then(|| before.split_once('~').unwrap_or((before.as_str(), "")));
        let mut rows = match store.chat_list_work_page(cursor, limit) {
            Ok(rows) => rows,
            Err(e) => {
                addition_failure(w, e);
                return;
            }
        };
        let has_more = rows.len() as i64 > limit;
        rows.truncate(limit as usize);
        let next_before = match rows.last() {
            Some(c) if has_more => json!(format!("{}~{}", hive_store::chat_moved(c), c.id)),
            _ => Value::Null,
        };
        // How many are put away, so the console offers the archive only
        // when it holds something.
        let archived_total = match store.chat_count_work_archived() {
            Ok(n) => n,
            Err(e) => {
                addition_failure(w, e);
                return;
            }
        };
        let items: Vec<Value> = rows
            .iter()
            .map(|row| conversation_json(row, chats, false, false, Value::Null, r.via_front))
            .collect();
        write_json(
            w,
            200,
            json!({"conversations": items, "tasks": [], "done_total": 0, "archived_total": archived_total, "has_more": has_more, "next_before": next_before}),
        );
    }

    /// One page of the closed or archived conversations (`status`), newest
    /// movement first, with `has_more` and `next_before`; the page of
    /// closed ones carries the finished tasks of the same stretch of time.
    fn chat_list_page(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        chats: &Manager,
        store: &hive_store::Store,
        status: &str,
        mode: &str,
    ) {
        let (limit, ok) = crate::additions::addition_integer(
            w,
            &r.query("limit"),
            "limit",
            PAGE_LIMIT,
            LIST_LIMIT,
        );
        if !ok {
            return;
        }
        let limit = limit.max(1);
        // The closed page starts where the default list stops (a week
        // back), so its first page adds rows the list does not hold.
        let edge = crate::chat_tasks::keep_since(&store.now());
        let before = match r.query("before") {
            b if b.is_empty() && status == "closed" => edge.clone(),
            b => b,
        };
        let cursor =
            (!before.is_empty()).then(|| before.split_once('~').unwrap_or((before.as_str(), "")));
        let mut rows = match store.chat_list_page_in(mode, status, cursor, limit) {
            Ok(rows) => rows,
            Err(e) => {
                addition_failure(w, e);
                return;
            }
        };
        let has_more = rows.len() as i64 > limit;
        rows.truncate(limit as usize);
        let next_before = match rows.last() {
            Some(c) if has_more => json!(format!("{}~{}", hive_store::chat_moved(c), c.id)),
            _ => Value::Null,
        };
        // The finished tasks that moved in the same stretch: from the
        // oldest row of this page (or the dawn of time on the last page)
        // up to the cursor (or the start of the default list's window).
        let tasks = if status == "closed" && mode != "work" {
            let to = cursor.map(|(at, _)| at.to_string()).unwrap_or(edge);
            let from = if has_more {
                rows.last()
                    .map(|c| hive_store::chat_moved(c).to_string())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            match crate::chat_tasks::finished_task_groups(store, &from, &to) {
                Ok(tasks) => tasks,
                Err(e) => {
                    addition_failure(w, e);
                    return;
                }
            }
        } else {
            Vec::new()
        };
        let waiting = chats.waiting_to_land(&rows);
        let reviewing = chats.reviewing(&rows);
        let mut prs = ProjectPrs::new(store, chats);
        let items: Vec<Value> = rows
            .iter()
            .map(|row| {
                conversation_json(
                    row,
                    chats,
                    waiting.contains(&row.id),
                    reviewing.contains(&row.id),
                    prs.of(row),
                    r.via_front,
                )
            })
            .collect();
        write_json(
            w,
            200,
            json!({"conversations": items, "tasks": tasks, "has_more": has_more, "next_before": next_before}),
        );
    }

    fn chat_create(&self, w: &mut ResponseWriter, r: &Request, chats: &Manager) {
        let (payload, ok) = crate::server::read_payload(w, r);
        if !ok {
            return;
        }
        let (text, ok) = addition_string(w, &payload, "text", true);
        if !ok {
            return;
        }
        let (title, ok) = addition_string(w, &payload, "title", false);
        if !ok {
            return;
        }
        let (mut project, ok) = addition_string(w, &payload, "project", false);
        if !ok {
            return;
        }
        let (split_from, ok) = addition_string(w, &payload, "split_from", false);
        if !ok {
            return;
        }
        let reusable_agent = match payload.get("reusable_agent") {
            None => false,
            Some(Value::Bool(value)) => *value,
            _ => {
                invalid_bool(w, "reusable_agent");
                return;
            }
        };
        let split_from = split_from.trim().to_string();
        if !split_from.is_empty() && !reusable_agent {
            self.chat_split(w, r, chats, &payload, &split_from, &title, &project, &text);
            return;
        }
        let (mode, ok) = addition_string(w, &payload, "mode", false);
        if !ok {
            return;
        }
        let mode = match hive_store::chat_mode(&mode) {
            Ok(m) => m,
            Err(e) => {
                write_error(
                    w,
                    400,
                    "That is not a kind of session".to_string(),
                    e.to_string(),
                    "Send mode code or work, or leave it out for code.".to_string(),
                );
                return;
            }
        };
        let work = mode == "work";
        let (folder, ok) = addition_string(w, &payload, "folder", false);
        if !ok {
            return;
        }
        if work && !project.is_empty() {
            write_error(
                w,
                400,
                "A work session has no project".to_string(),
                format!("The request names project {project} and mode work."),
                "Leave the project out, or start the session in Code.".to_string(),
            );
            return;
        }
        let (work_project, ok) = addition_string(w, &payload, "work_project", false);
        if !ok {
            return;
        }
        let work_project = work_project.trim().to_string();
        if !work && !work_project.is_empty() {
            write_error(
                w,
                400,
                "Only a work session belongs to a Work project".to_string(),
                format!(
                    "The request names Work project {work_project} and a code session works in a project's worktree."
                ),
                "Leave work_project out, or start the session in Work.".to_string(),
            );
            return;
        }
        if !work_project.is_empty()
            && !matches!(
                self.store.as_deref().map(|s| s.work_project(&work_project)),
                Some(Ok(Some(_)))
            )
        {
            crate::work::no_work_project(w, &work_project, 400);
            return;
        }
        if !work && !folder.is_empty() {
            write_error(
                w,
                400,
                "Only a work session has a folder".to_string(),
                "A code session works in its project's worktree, on a branch of its own."
                    .to_string(),
                "Leave the folder out, or start the session in Work.".to_string(),
            );
            return;
        }
        // The folder is a place on this machine's disk: only a console on
        // this machine may name one (like the folder browser it comes from).
        if !folder.is_empty() && !crate::folders::loopback_host(r) {
            write_error(
                w,
                403,
                "A folder is picked on the machine that runs Hive".to_string(),
                "The request names a folder on that machine's disk and did not come from a console on it.".to_string(),
                "Open the console on 127.0.0.1 on that machine, or start the session without a folder.".to_string(),
            );
            return;
        }
        if project.is_empty() && !work {
            project = self.project.clone();
        }
        let (model, ok) = addition_string(w, &payload, "model", false);
        if !ok {
            return;
        }
        let (reasoning, ok) = addition_string(w, &payload, "reasoning", false);
        if !ok {
            return;
        }
        let Some(auto) = payload_bool(w, &payload, "auto_approve", !reusable_agent) else {
            return;
        };
        let Some(lockdown) = payload_bool(w, &payload, "lockdown", false) else {
            return;
        };
        let (parent, ok) = addition_string(w, &payload, "parent", false);
        if !ok {
            return;
        }
        if reusable_agent && (!work || !parent.is_empty() || !split_from.is_empty()) {
            write_error(
                w,
                400,
                "Only a new top-level Work session can be a reusable agent".into(),
                "A code session, sub-session or split cannot start a reusable agent.".into(),
                "Send mode work without parent or split_from, or omit reusable_agent.".into(),
            );
            return;
        }
        let reusable_job = reusable_agent.then_some(text.as_str());
        let Some(refs) = crate::references::parse(w, &payload) else {
            return;
        };
        let Some(text) = crate::references::with_context(w, self.store.as_deref(), &refs, &text)
        else {
            return;
        };
        let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        // A sub-conversation of `parent` (the owner starting one from the
        // parent's page) takes the parent's workspace and settings; the
        // other fields are the parent's.
        let created = if !parent.is_empty() {
            chats.create_child(&parent, &title, &text)
        } else if work {
            chats.create_work_session(
                &work_project,
                &title,
                &folder,
                &model,
                &reasoning,
                auto,
                lockdown,
                &text,
                hive_store::HUMAN_AGENT,
                reusable_job,
            )
        } else {
            chats.create_with_lockdown(
                &title,
                &project,
                &model,
                &reasoning,
                auto,
                lockdown,
                &text,
                hive_store::HUMAN_AGENT,
            )
        };
        match created {
            Ok(row) => write_json(
                w,
                201,
                json!({"conversation": conversation_json_one(self.store.as_deref(), &row, chats, r.via_front)}),
            ),
            Err(e) => addition_failure(w, e),
        }
    }

    /// `POST /chat` with `split_from`: a new session of its own, at the top
    /// level, that carries the conversation of session `source` up to row
    /// `upto` (0: all of it) and starts on `text` ([`Manager::split`]).
    /// Its kind, folder, model, effort, approval and lockdown are the
    /// source's, so the payload's own are not read; `project` is the
    /// payload's when it names one, else the source's.
    #[allow(clippy::too_many_arguments)]
    fn chat_split(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        chats: &Manager,
        payload: &JsonMap,
        source: &str,
        title: &str,
        project: &str,
        text: &str,
    ) {
        let (parent, ok) = addition_string(w, payload, "parent", false);
        if !ok {
            return;
        }
        let parent = parent.trim();
        if !parent.is_empty() {
            write_error(
                w,
                400,
                "A split session is not a sub-session".to_string(),
                format!(
                    "The request names split_from {source} and parent {parent}: a session split off another stands on its own at the top level, and a sub-session works for its parent."
                ),
                "Send split_from alone for a new session that carries the conversation, or parent alone for a sub-session.".to_string(),
            );
            return;
        }
        let upto = match payload.get("upto") {
            None | Some(Value::Null) => Some(0),
            Some(Value::Number(n)) => n.as_i64().filter(|n| *n >= 0),
            Some(_) => None,
        };
        let Some(upto) = upto else {
            write_error(
                w,
                400,
                "Invalid upto".to_string(),
                "upto is the number of the last message to carry: a whole number, 0 or more."
                    .to_string(),
                "Send upto as a JSON number, or leave it out to carry the whole conversation."
                    .to_string(),
            );
            return;
        };
        let Some(refs) = crate::references::parse(w, payload) else {
            return;
        };
        let Some(text) = crate::references::with_context(w, self.store.as_deref(), &refs, text)
        else {
            return;
        };
        let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        match chats.split(
            source,
            title,
            project.trim(),
            upto,
            &text,
            hive_store::HUMAN_AGENT,
        ) {
            Ok(row) => write_json(
                w,
                201,
                json!({"conversation": conversation_json_one(self.store.as_deref(), &row, chats, r.via_front)}),
            ),
            Err(e) => addition_failure(w, e),
        }
    }

    fn chat_show(&self, w: &mut ResponseWriter, r: &Request, chats: &Manager, id: &str) {
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let Some(row) = self.chat_row(w, id) else {
            return;
        };
        // Messages count from 1 and steps from 0, so "everything" is
        // `since=0` for messages and `after=-1` for steps.
        let (since, ok) = query_int(w, r.query("since"), "since", 0, 0);
        if !ok {
            return;
        }
        let (after, ok) = query_int(w, r.query("after"), "after", -1, -1);
        if !ok {
            return;
        }
        let live = chats.live(&row);
        let session_id = if live.session_id.is_empty() {
            row.session_id.clone()
        } else {
            live.session_id.clone()
        };
        let live = live_json(&live, r.via_front);
        let messages = match store.chat_messages(id, since) {
            Ok(m) => m,
            Err(e) => {
                addition_failure(w, e);
                return;
            }
        };
        let steps = if session_id.is_empty() {
            Vec::new()
        } else {
            match store.harness_steps(&session_id, after) {
                Ok(s) => s,
                Err(e) => {
                    addition_failure(w, e);
                    return;
                }
            }
        };
        // A finished session that left something to show has its report:
        // Hive builds the page the first time the session is shown without
        // one. A session that only talked has none.
        let dir = chats.artifacts_dir(id);
        let page = hive_harness::report::PAGE;
        let empty = self.session_left_nothing(&row, &dir);
        if hive_runner::work_report::session_finished(&row.status)
            && !empty
            && !dir.join(page).is_file()
            && let Err(e) = hive_runner::work_report::session(store, id, &dir)
        {
            eprintln!("session {id}: the report page could not be built: {e:#}");
        }
        let mut artifacts = hive_harness::artifacts::list_with_precise_modified(
            &dir,
            row.is_reusable_agent().then_some(AGENT_APP),
        );
        if empty {
            artifacts.retain(|a| a.name != page);
        }
        let changes = chats.changes(&row);
        // The family: the conversation this one is a sub-conversation of,
        // and its own sub-conversations (every one, put-away ones too,
        // each with its live state).
        let parent_title = if row.parent.is_empty() {
            String::new()
        } else {
            store
                .chat_get(&row.parent)
                .ok()
                .flatten()
                .map(|p| p.title)
                .unwrap_or_default()
        };
        let children = match store.chat_children(id, true) {
            Ok(rows) => rows,
            Err(e) => {
                addition_failure(w, e);
                return;
            }
        };
        // One git question for the family: the row and its children share
        // the row's branch, and the page words each from the same answer.
        let mut family = children.clone();
        family.push(row.clone());
        let waiting = chats.waiting_to_land(&family);
        let reviewing = chats.reviewing(&family);
        let mut prs = ProjectPrs::new(store, chats);
        let children: Vec<Value> = children
            .iter()
            .map(|c| {
                conversation_json(
                    c,
                    chats,
                    waiting.contains(&c.id),
                    reviewing.contains(&c.id),
                    prs.of(c),
                    r.via_front,
                )
            })
            .collect();
        let conversation = conversation_fields(
            &row,
            waiting.contains(&row.id),
            reviewing.contains(&row.id),
            prs.of(&row),
        );
        write_json(
            w,
            200,
            json!({
                "conversation": conversation,
                "live": live,
                "session_id": session_id,
                "messages": messages,
                "since": since,
                "steps": steps,
                "after": after,
                "artifacts": artifacts,
                "changes": changes,
                "files": Self::work_files_json(chats, &row),
                "parent_title": parent_title,
                "children": children,
            }),
        );
    }

    fn chat_diff(&self, w: &mut ResponseWriter, chats: &Manager, id: &str) {
        let Some(row) = self.chat_row(w, id) else {
            return;
        };
        let diff = chats.diff(&row).unwrap_or_default();
        write_json(
            w,
            200,
            json!({"id": id, "branch": row.branch, "diff": diff}),
        );
    }

    /// `POST /api/v1/chat/ID/upload?name=FILE` with the file's bytes as the
    /// body: keeps it for a message to carry (`attachments` on `message`).
    fn chat_upload(&self, w: &mut ResponseWriter, r: &Request, chats: &Manager, id: &str) {
        if !crate::server::same_origin_write(w, r) {
            return;
        }
        if self.chat_row(w, id).is_none() {
            return;
        }
        let name = r.query("name");
        if name.trim().is_empty() {
            write_error(
                w,
                400,
                "Missing name".to_string(),
                "The upload needs the file's name in the query string.".to_string(),
                "Send POST /api/v1/chat/ID/upload?name=FILE with the bytes as the body."
                    .to_string(),
            );
            return;
        }
        if r.body.is_empty() || r.body.len() > hive_harness::conversation::ATTACHMENT_LIMIT {
            write_error(
                w,
                413,
                "File too large or empty".to_string(),
                format!(
                    "The body is {} bytes; attachments go from 1 to {} bytes.",
                    r.body.len(),
                    hive_harness::conversation::ATTACHMENT_LIMIT
                ),
                "Attach a smaller file, or put it in the project and name its path.".to_string(),
            );
            return;
        }
        let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        match chats.save_attachment(id, &name, &r.body) {
            Ok(a) => write_json(w, 201, json!({"attachment": a})),
            Err(e) => addition_failure(w, e),
        }
    }

    fn chat_action(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        chats: &Manager,
        id: &str,
        action: &str,
    ) {
        let limit = if action == "message" || action == "steer" {
            MESSAGE_BODY_LIMIT
        } else {
            crate::server::JSON_BODY_LIMIT
        };
        let (payload, ok) = crate::server::read_payload_up_to(w, r, limit);
        if !ok {
            return;
        }
        let Some(row) = self.chat_row(w, id) else {
            return;
        };
        // Before the lock below: a press on an access card can ask macOS
        // (a few seconds at worst), and every other write of the console
        // must not wait behind that. The session's own lock makes the
        // answer one step.
        if action == "access" {
            self.chat_access(w, r, chats, id, &payload);
            return;
        }
        let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let result = match action {
            "message" | "steer" => {
                let (text, ok) = addition_string(w, &payload, "text", false);
                if !ok {
                    return;
                }
                let Some(attachments) = payload_names(w, &payload, "attachments") else {
                    return;
                };
                let Some(images) = payload_images(w, &payload, "images") else {
                    return;
                };
                // A steer reaches the agent inside the running turn; a
                // message waits behind it.
                match (action, images.is_empty()) {
                    ("steer", true) => chats.steer_with(id, &text, &attachments),
                    ("steer", false) => chats.steer_with_images(id, &text, &attachments, &images),
                    (_, true) => chats.send_with(id, &text, &attachments),
                    (_, false) => chats.send_with_images(id, &text, &attachments, &images),
                }
            }
            "answer" => {
                let (text, ok) = addition_string(w, &payload, "text", true);
                if !ok {
                    return;
                }
                chats.answer(id, &text)
            }
            "approve" => {
                let (decision, ok) = addition_string(w, &payload, "decision", true);
                if !ok {
                    return;
                }
                let (reason, ok) = addition_string(w, &payload, "reason", false);
                if !ok {
                    return;
                }
                let card = match payload.get("id") {
                    None | Some(Value::Null) => None,
                    Some(v) => match v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()) {
                        Some(n) => Some(n),
                        None => {
                            write_error(
                                w,
                                400,
                                "Invalid id".to_string(),
                                "id is the number of the approval card the answer is for."
                                    .to_string(),
                                "Send the id of the card that is waiting.".to_string(),
                            );
                            return;
                        }
                    },
                };
                // A card that needs the owner's own answer is answered at
                // the owner's Mac, not through the team front.
                if r.via_front && owners_card(&chats.live(&row).pending) {
                    write_error(
                        w,
                        403,
                        "This approval is answered on the Mac that runs Hive".to_string(),
                        "It lets an agent act on that Mac's screen, so the team front does not answer it."
                            .to_string(),
                        "Open the console on 127.0.0.1 on that Mac.".to_string(),
                    );
                    return;
                }
                chats.approve_card(id, card, decision.trim(), &reason)
            }
            // The owner's answer to a step of theirs (the `owner_step`
            // card): done, or that they cannot. Answered wherever the
            // console is open: it says a thing was done, and opens nothing.
            "step" => {
                let (decision, ok) = addition_string(w, &payload, "decision", true);
                if !ok {
                    return;
                }
                let (reason, ok) = addition_string(w, &payload, "reason", false);
                if !ok {
                    return;
                }
                let card = match payload.get("pending") {
                    None | Some(Value::Null) => None,
                    Some(v) => match v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()) {
                        Some(n) => Some(n),
                        None => {
                            write_error(
                                w,
                                400,
                                "Invalid pending".to_string(),
                                "pending is the number of the step card the answer is for."
                                    .to_string(),
                                "Send the id of the card that is waiting.".to_string(),
                            );
                            return;
                        }
                    },
                };
                let decision = decision.trim();
                if !matches!(decision, "done" | "cant") {
                    write_error(
                        w,
                        400,
                        "Invalid decision".to_string(),
                        "decision must be done or cant.".to_string(),
                        "Send one of the two.".to_string(),
                    );
                    return;
                }
                // A card that went meanwhile (the program ended, the turn
                // was stopped, the answer came from another window) is
                // said in words the card can show.
                if let Err(e) = chats.step(id, card, decision, &reason) {
                    use hive_harness::conversation::{NO_STEP_CARD, STALE_STEP_CARD};
                    let said = e.to_string();
                    if said == NO_STEP_CARD {
                        write_error(
                            w,
                            409,
                            "Nothing waits for you".to_string(),
                            "This session is not waiting for a step of yours: it was answered, the program ended, or the turn was stopped."
                                .to_string(),
                            "Refresh the page.".to_string(),
                        );
                    } else if said == STALE_STEP_CARD {
                        write_error(
                            w,
                            409,
                            "That step is no longer waiting".to_string(),
                            "The session moved on since this card was drawn.".to_string(),
                            "Answer the card that waits now.".to_string(),
                        );
                    } else {
                        addition_failure(w, e);
                    }
                    return;
                }
                Ok(())
            }
            "restore" => {
                self.work_restore(w, r, chats, id, &payload);
                return;
            }
            "open" => {
                self.work_open(w, r, chats, id, &payload);
                return;
            }
            "folder" => {
                self.chat_open_folder(w, r, chats, &row, &payload);
                return;
            }
            "project" => {
                self.work_move(w, r, chats, &row, &payload);
                return;
            }
            "unarchive" => {
                self.work_unarchive(w, r, chats, &row);
                return;
            }
            "cancel" => chats.cancel(id),
            "archive" => chats.archive(id),
            "close" => chats.close(id),
            "restart" => chats.restart_session(id),
            "auto" => {
                let Some(on) = payload_bool(w, &payload, "on", true) else {
                    return;
                };
                chats.set_auto_approve(id, on)
            }
            "lockdown" => {
                let Some(on) = payload_bool(w, &payload, "on", true) else {
                    return;
                };
                chats.set_lockdown(id, on)
            }
            "attach" => {
                let (project, ok) = addition_string(w, &payload, "project", true);
                if !ok {
                    return;
                }
                match chats.attach(id, project.trim()) {
                    Ok(attached) => {
                        if let Some(row) = self.chat_row(w, id) {
                            write_json(
                                w,
                                200,
                                json!({"conversation": conversation_json_one(self.store.as_deref(), &row, chats, r.via_front), "attached": attached}),
                            );
                        }
                        return;
                    }
                    Err(e) => Err(e),
                }
            }
            "title" => {
                let (title, ok) = addition_string(w, &payload, "title", true);
                if !ok {
                    return;
                }
                chats.set_title(id, title.trim())
            }
            "model" => {
                let (model, ok) = addition_string(w, &payload, "model", false);
                if !ok {
                    return;
                }
                chats.set_model(id, &model)
            }
            "reasoning" => {
                let (reasoning, ok) = addition_string(w, &payload, "reasoning", false);
                if !ok {
                    return;
                }
                chats.set_reasoning(id, &reasoning)
            }
            _ => {
                addition_not_found(w);
                return;
            }
        };
        let _ = row;
        match result {
            Ok(()) => {
                if let Some(row) = self.chat_row(w, id) {
                    write_json(
                        w,
                        200,
                        json!({"conversation": conversation_json_one(self.store.as_deref(), &row, chats, r.via_front)}),
                    );
                }
            }
            Err(e) => addition_failure(w, e),
        }
    }

    /// `POST /api/v1/chat/ID/access` `{id, decision, files?, reason?}`: the
    /// owner's press on the card an agent's access ask shows
    /// (`hive_harness::access`). `files`, `allow` and `deny` answer the
    /// card; `open` opens System Settings and `check` tries the path
    /// again, and the card waits on unless it reads now. The answer
    /// carries `opened` or `granted` when the press was one of those two.
    ///
    /// Answered on the Mac that runs Hive only: what is opened is that
    /// Mac's folders and its 1Password.
    fn chat_access(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        chats: &Manager,
        id: &str,
        payload: &JsonMap,
    ) {
        if r.via_front {
            write_error(
                w,
                403,
                "This is answered on the Mac that runs Hive".to_string(),
                "It opens that Mac's files or its 1Password to an agent, so the team front does not answer it."
                    .to_string(),
                "Open the console on 127.0.0.1 on that Mac.".to_string(),
            );
            return;
        }
        let (decision, ok) = addition_string(w, payload, "decision", true);
        if !ok {
            return;
        }
        let (reason, ok) = addition_string(w, payload, "reason", false);
        if !ok {
            return;
        }
        let Some(card) = payload
            .get("id")
            .and_then(|v| v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()))
        else {
            write_error(
                w,
                400,
                "Invalid id".to_string(),
                "id is the number of the access card the answer is for.".to_string(),
                "Send the id of the card that is waiting.".to_string(),
            );
            return;
        };
        let files: Vec<String> = match payload.get("files") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(list)) if list.iter().all(Value::is_string) => list
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            Some(_) => {
                write_error(
                    w,
                    400,
                    "Invalid files".to_string(),
                    "files is a list of the names the uploads were kept under.".to_string(),
                    "Upload each file with POST /api/v1/chat/ID/upload, then send the names it answered."
                        .to_string(),
                );
                return;
            }
        };
        match chats.access(id, card, decision.trim(), &files, &reason) {
            Ok(outcome) => {
                let Some(row) = self.chat_row(w, id) else {
                    return;
                };
                let mut body = json!({"conversation": conversation_json_one(self.store.as_deref(), &row, chats, r.via_front)});
                if let Some(granted) = outcome.granted {
                    body["granted"] = Value::Bool(granted);
                }
                if let Some(opened) = outcome.opened {
                    body["opened"] = Value::Bool(opened);
                }
                write_json(w, 200, body);
            }
            Err(e) => {
                use hive_harness::conversation::{NO_ACCESS_CARD, STALE_ACCESS_CARD};
                let said = e.to_string();
                if said == NO_ACCESS_CARD {
                    write_error(
                        w,
                        409,
                        "No access card waits in this session".to_string(),
                        "The agent is not asking for access now: the card was answered, or its turn was stopped."
                            .to_string(),
                        "Refresh the page.".to_string(),
                    );
                } else if said.starts_with(STALE_ACCESS_CARD) {
                    write_error(
                        w,
                        409,
                        "That card was already answered".to_string(),
                        "Another card waits in this session now.".to_string(),
                        "Refresh the page, read the card that shows, then answer it.".to_string(),
                    );
                } else {
                    addition_failure(w, e);
                }
            }
        }
    }

    fn chat_file(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        chats: &Manager,
        id: &str,
        kind: &str,
        name: &str,
    ) {
        // Before the session is looked up: the front learns nothing from
        // the answer, not even whether there is such a picture.
        if r.via_front && kind == "artifacts" && screenshot_name(name) {
            write_error(
                w,
                403,
                "Screenshots are shown on the Mac that runs Hive".to_string(),
                "The picture is of that Mac's screen, so the team front does not serve it."
                    .to_string(),
                "Open the console on 127.0.0.1 on that Mac.".to_string(),
            );
            return;
        }
        let Some(row) = self.chat_row(w, id) else {
            return;
        };
        // Keep Work reports and their individual evidence files local even
        // when the direct session URL is used instead of the library.
        if kind == "artifacts" && row.is_work() && !crate::folders::loopback_host(r) {
            write_error(
                w,
                403,
                "Work artifacts are local".into(),
                "Work reports and their files stay on the machine that runs Hive.".into(),
                "Open the console on 127.0.0.1 on that machine.".into(),
            );
            return;
        }
        // The report says where the session stands now: Hive builds it
        // again each time it is opened.
        if kind == "artifacts"
            && name == hive_harness::report::PAGE
            && !self.session_left_nothing(&row, &chats.artifacts_dir(id))
            && let Some(store) = self.store.as_deref()
            && let Err(e) = hive_runner::work_report::session(store, id, &chats.artifacts_dir(id))
        {
            eprintln!("session {id}: the report page could not be built: {e:#}");
        }
        let path = if kind == "attachments" {
            chats.attachment_path(id, name)
        } else {
            chats.artifact_path(id, name)
        };
        let Some(path) = path else {
            let what = if kind == "attachments" {
                "attachment"
            } else {
                "artifact"
            };
            write_error(
                w,
                404,
                format!("No such {what}"),
                format!("{name} is not a file in this session's {kind} folder."),
                "Open the session and pick a file from its list.".to_string(),
            );
            return;
        };
        let agent_app =
            kind == "artifacts" && row.is_reusable_agent() && name.eq_ignore_ascii_case(AGENT_APP);
        serve_artifact_file(w, r, name, &path, agent_app);
    }

    /// Whether a session that is over left nothing a report could show
    /// (`dir` is its artifacts folder). One that cannot be read keeps its
    /// report.
    fn session_left_nothing(&self, row: &Conversation, dir: &std::path::Path) -> bool {
        hive_runner::work_report::session_finished(&row.status)
            && self.store.as_deref().is_some_and(|store| {
                !hive_runner::work_report::session_has_report(store, &row.id, dir).unwrap_or_else(
                    |e| {
                        eprintln!("session {}: what it left could not be read: {e:#}", row.id);
                        true
                    },
                )
            })
    }

    /// One image of one message: `GET /api/v1/chat/{id}/image/{n}/{i}` is
    /// the `i`-th image of message `n`, served with the mime it arrived
    /// with. Nothing to delete: images go with the conversation.
    fn chat_image(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        chats: &Arc<Manager>,
        id: &str,
        message_n: &str,
        n: &str,
    ) {
        let Ok(message_n) = message_n.parse::<i64>() else {
            addition_not_found(w);
            return;
        };
        let Ok(n) = n.parse::<usize>() else {
            addition_not_found(w);
            return;
        };
        match chats.image(id, message_n, n) {
            Ok(Some((mime, data))) => {
                if let Ok(v) = HeaderValue::from_str(&mime) {
                    w.header_mut().insert(header::CONTENT_TYPE, v);
                }
                w.header_mut().insert(
                    header::X_CONTENT_TYPE_OPTIONS,
                    HeaderValue::from_static("nosniff"),
                );
                w.header_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                crate::httpx::serve_content(w, r, "image", &data);
            }
            Ok(None) => addition_not_found(w),
            Err(e) => addition_failure(w, e.to_string()),
        }
    }

    pub(crate) fn chat_row(&self, w: &mut ResponseWriter, id: &str) -> Option<Conversation> {
        let store = self.store.as_deref()?;
        match store.chat_get(id) {
            Ok(Some(row)) => Some(row),
            Ok(None) => {
                write_error(
                    w,
                    404,
                    "No such session".to_string(),
                    format!("There is no session {id}."),
                    "Pick one from the list.".to_string(),
                );
                None
            }
            Err(e) => {
                addition_failure(w, e);
                None
            }
        }
    }
}

/// The row with its live state, whether its branch waits for its pull
/// request (commits the project's default branch lacks;
/// `Manager::waiting_to_land`), `reviewing` (a landing of the older flow is
/// merging its branch) and `pr`: where the pull request opened from its
/// branch stands (`ProjectPrs::of`), null without one, with `behind` when
/// the branch holds commits it has not got. The page groups by `pr` first
/// and falls back to `waiting_to_land`.
/// Whether the approval that waits needs the owner's own answer (a
/// `computer` action under "ask first").
fn owners_card(pending: &Option<hive_harness::conversation::Pending>) -> bool {
    matches!(
        pending,
        Some(hive_harness::conversation::Pending::Approval { must_ask: true, .. })
    )
}

/// `shot-NNNN.jpg`: a picture of the owner's screen in a session's files.
fn screenshot_name(name: &str) -> bool {
    name.strip_prefix("shot-")
        .and_then(|rest| rest.strip_suffix(".jpg"))
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// A session's live state as JSON. Through the team front a card that
/// needs the owner's own answer shows that it waits and what kind of
/// action it is, and nothing of what is on the owner's screen: no text to
/// be typed, no picture, no point on it.
fn live_json(live: &hive_harness::conversation::Live, via_front: bool) -> Value {
    let mut v = serde_json::to_value(live).unwrap_or(Value::Null);
    if via_front
        && owners_card(&live.pending)
        && let Some(Value::Object(card)) = v.get_mut("pending")
    {
        card.insert("detail".to_string(), Value::String(String::new()));
        card.remove("image");
        card.remove("mark");
        card.insert("local_only".to_string(), Value::Bool(true));
    }
    // An access card is answered on the Mac that runs Hive: the files to
    // hand over and the switch to flip are that Mac's. Nothing is taken
    // off the card: the session's steps name the same path.
    if via_front
        && matches!(
            live.pending,
            Some(hive_harness::conversation::Pending::Access { .. })
        )
        && let Some(Value::Object(card)) = v.get_mut("pending")
    {
        card.insert("local_only".to_string(), Value::Bool(true));
    }
    v
}

/// The `mode` of a list request: `code`, `work`, or empty for every
/// session; None after answering 400 for anything else.
fn list_mode(w: &mut ResponseWriter, r: &Request) -> Option<String> {
    let mode = r.query("mode");
    let mode = mode.trim();
    if mode.is_empty() || hive_store::CHAT_MODES.contains(&mode) {
        return Some(mode.to_string());
    }
    write_error(
        w,
        400,
        "That is not a kind of session".to_string(),
        format!(
            "mode={mode} is not one of {}.",
            hive_store::CHAT_MODES.join(", ")
        ),
        "Ask for mode=code or mode=work, or leave it out for every session.".to_string(),
    );
    None
}

fn conversation_json(
    row: &Conversation,
    chats: &Manager,
    waiting_to_land: bool,
    reviewing: bool,
    pr: Value,
    via_front: bool,
) -> Value {
    let mut v = conversation_fields(row, waiting_to_land, reviewing, pr);
    if let Value::Object(map) = &mut v {
        map.insert("live".to_string(), live_json(&chats.live(row), via_front));
    }
    v
}

fn conversation_fields(
    row: &Conversation,
    waiting_to_land: bool,
    reviewing: bool,
    pr: Value,
) -> Value {
    let mut v = serde_json::to_value(row).unwrap_or(Value::Null);
    if let Value::Object(map) = &mut v {
        map.insert(
            "reusable_agent".to_string(),
            Value::Bool(row.is_reusable_agent()),
        );
        map.insert("waiting_to_land".to_string(), Value::Bool(waiting_to_land));
        map.insert("reviewing".to_string(), Value::Bool(reviewing));
        map.insert("pr".to_string(), pr);
    }
    v
}

/// `conversation_json` for one row, asking git about its branch.
pub(crate) fn conversation_json_one(
    store: Option<&hive_store::Store>,
    row: &Conversation,
    chats: &Manager,
    via_front: bool,
) -> Value {
    let one = std::slice::from_ref(row);
    let waiting = chats.waiting_to_land(one);
    let reviewing = chats.reviewing(one);
    conversation_json(
        row,
        chats,
        waiting.contains(&row.id),
        reviewing.contains(&row.id),
        store
            .map(|s| ProjectPrs::new(s, chats).of(row))
            .unwrap_or(Value::Null),
        via_front,
    )
}

/// The projects' pull requests, read once per project while a list is
/// worded: `pr_states_for` is one query over the project's events, and the
/// list of two hundred conversations would otherwise run it per row.
struct ProjectPrs<'a> {
    store: &'a hive_store::Store,
    chats: &'a Manager,
    by_project: BTreeMap<String, Vec<hive_tasks::PrState>>,
    /// Whether a branch is ahead of its pull request's head, asked of git
    /// once per project, branch and head: a session and its sub-sessions
    /// share one branch.
    behind: BTreeMap<(String, String, String), bool>,
}

impl<'a> ProjectPrs<'a> {
    fn new(store: &'a hive_store::Store, chats: &'a Manager) -> Self {
        Self {
            store,
            chats,
            by_project: BTreeMap::new(),
            behind: BTreeMap::new(),
        }
    }

    /// The conversation's pull request, newest first: the one opened for
    /// the conversation itself (`kind: proposed`) or from its branch. A
    /// list must not fail because the events could not be read, so an
    /// error reads as no pull request.
    ///
    /// With it comes `behind`: whether the conversation's branch holds
    /// commits the pull request has not got (`Manager::ahead_of_pr`) that
    /// the daemon is about to push. The owner wrote again and the agent
    /// committed: the daemon pushes those commits and the pull request is
    /// reviewed afresh, so what a review said of the older head - "needs
    /// your review" - asks nobody until then, and the Sessions page words
    /// the row by it. False for a pull request that is merged or closed,
    /// and while the push of the branch's head is held
    /// (`hive_tasks::branch_push_held`; also when that cannot be read):
    /// nothing is coming, so the review of the commit it has stands.
    fn of(&mut self, row: &Conversation) -> Value {
        if row.project.is_empty() {
            return Value::Null;
        }
        let prs = self
            .by_project
            .entry(row.project.clone())
            .or_insert_with(|| {
                hive_tasks::pr_states_for(self.store, &row.project).unwrap_or_default()
            });
        let Some(pr) = prs
            .iter()
            .find(|p| p.conversation == row.id || (!row.branch.is_empty() && p.head == row.branch))
            .cloned()
        else {
            return Value::Null;
        };
        let (chats, store) = (self.chats, self.store);
        let behind = !pr.settled()
            && *self
                .behind
                .entry((row.project.clone(), row.branch.clone(), pr.sha.clone()))
                .or_insert_with(|| {
                    chats
                        .ahead_of_pr(row, &pr.sha)
                        .is_some_and(|tip| !push_held(store, row, &tip))
                });
        let mut v = serde_json::to_value(&pr).unwrap_or(Value::Null);
        if let Value::Object(map) = &mut v {
            map.insert("behind".to_string(), Value::Bool(behind));
        }
        v
    }
}

/// Whether the push of the conversation's branch at `tip` is held
/// (`hive_tasks::branch_push_held`). A store that cannot be read counts as
/// held: the row then keeps what the review said, the answer it gave before
/// anyone looked at the branch.
fn push_held(store: &hive_store::Store, row: &Conversation, tip: &str) -> bool {
    let Ok(conn) = store.conn() else {
        return true;
    };
    hive_tasks::branch_push_held(&conn, &row.project, &row.branch, tip).unwrap_or(true)
}

fn payload_bool(
    w: &mut ResponseWriter,
    payload: &JsonMap,
    key: &str,
    fallback: bool,
) -> Option<bool> {
    match payload.get(key) {
        None | Some(Value::Null) => Some(fallback),
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::String(s)) => match s.trim() {
            "true" | "1" | "yes" | "on" => Some(true),
            "false" | "0" | "no" | "off" => Some(false),
            _ => {
                invalid_bool(w, key);
                None
            }
        },
        Some(Value::Number(n)) => Some(n.as_i64().unwrap_or(0) != 0),
        _ => {
            invalid_bool(w, key);
            None
        }
    }
}

fn invalid_bool(w: &mut ResponseWriter, key: &str) {
    write_error(
        w,
        400,
        format!("Invalid {key}"),
        format!("{key} must be true or false."),
        format!("Send {key} as a JSON boolean."),
    );
}

/// An optional list of file names under `key` (a JSON array of strings).
fn payload_names(w: &mut ResponseWriter, payload: &JsonMap, key: &str) -> Option<Vec<String>> {
    match payload.get(key) {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                match item.as_str() {
                    Some(s) if !s.trim().is_empty() => out.push(s.trim().to_string()),
                    _ => {
                        invalid_names(w, key);
                        return None;
                    }
                }
            }
            Some(out)
        }
        _ => {
            invalid_names(w, key);
            None
        }
    }
}

fn invalid_names(w: &mut ResponseWriter, key: &str) {
    write_error(
        w,
        400,
        format!("Invalid {key}"),
        format!("{key} must be a list of file names."),
        format!("Send {key} as a JSON array of the names the upload returned."),
    );
}

/// The `images` of a message body: a list of `{mime, data}` with the bytes
/// base64. Missing means none. `None` back (after an error is written) when
/// the shape is wrong.
fn payload_images(
    w: &mut ResponseWriter,
    payload: &JsonMap,
    key: &str,
) -> Option<Vec<ImageAttachment>> {
    match payload.get(key) {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(v) => match serde_json::from_value::<Vec<ImageAttachment>>(v.clone()) {
            Ok(images) => Some(images),
            Err(e) => {
                write_error(
                    w,
                    400,
                    format!("Invalid {key}"),
                    format!(
                        "{key} must be a list of images, each a {{mime, data}} with the bytes base64: {e}"
                    ),
                    format!(
                        "Send {key} as a JSON array like [{{\"mime\": \"image/png\", \"data\": \"<base64>\"}}]."
                    ),
                );
                None
            }
        },
    }
}

fn query_int(
    w: &mut ResponseWriter,
    value: String,
    name: &str,
    default: i64,
    min: i64,
) -> (i64, bool) {
    if value.is_empty() {
        return (default, true);
    }
    match value.parse::<i64>() {
        Ok(n) if n >= min => (n, true),
        _ => {
            write_error(
                w,
                400,
                format!("Invalid {name}"),
                format!("{name} must be a whole number of at least {min}."),
                format!("Use a valid {name} query parameter."),
            );
            (default, false)
        }
    }
}

pub(crate) fn looks_like_text(data: &[u8]) -> bool {
    let head = &data[..data.len().min(4096)];
    !head.contains(&0) && std::str::from_utf8(head).is_ok()
}

/// Serve one artifact file (a conversation's or a job's) at `path`, already
/// resolved inside its folder: 413 above [`ARTIFACT_LIMIT`], the mime by
/// extension (text/plain or octet-stream when unknown) and the headers that
/// let the hub page frame it without the file reaching the hub's origin.
pub(crate) fn serve_artifact_file(
    w: &mut ResponseWriter,
    r: &Request,
    name: &str,
    path: &std::path::Path,
    agent_app: bool,
) {
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if size > ARTIFACT_LIMIT {
        write_error(
            w,
            413,
            "Artifact too large".to_string(),
            format!("{name} is {size} bytes; the hub serves files up to {ARTIFACT_LIMIT} bytes."),
            format!("Open it from disk: {}", path.display()),
        );
        return;
    }
    let Ok(data) = std::fs::read(path) else {
        addition_not_found(w);
        return;
    };
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let mut mime = crate::httpx::mime_type_by_extension(&ext);
    if mime.is_empty() {
        mime = if looks_like_text(&data) {
            "text/plain; charset=utf-8".to_string()
        } else {
            "application/octet-stream".to_string()
        };
    }
    if let Ok(v) = HeaderValue::from_str(&mime) {
        w.header_mut().insert(header::CONTENT_TYPE, v);
    }
    w.header_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    w.header_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    // The chat page frames artifacts (an HTML page in a sandboxed
    // iframe, a PDF in the browser's viewer), so the hub's blanket
    // "never frame" headers give way to same-origin framing here. A page
    // an agent wrote still runs with no access to the hub's origin; a
    // PDF keeps its viewer (CSP `sandbox` would switch plugins off).
    w.header_mut().insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("SAMEORIGIN"),
    );
    let csp = if agent_app {
        // All data lives in the page. A script may update its view but has
        // no hub origin, external resources, network requests or forms.
        "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; connect-src 'none'; form-action 'none'; base-uri 'none'; frame-ancestors 'self'"
    } else if mime.starts_with("text/html") || mime.contains("svg") {
        "sandbox allow-scripts"
    } else {
        "default-src 'none'; style-src 'unsafe-inline'"
    };
    w.header_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(csp),
    );
    crate::httpx::serve_content(w, r, name, &data);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers_http::{additions_project, additions_store, handler, json_body};
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use std::time::Duration;

    fn computer_card(must_ask: bool) -> hive_harness::conversation::Live {
        hive_harness::conversation::Live {
            status: "waiting".into(),
            pending: Some(hive_harness::conversation::Pending::Approval {
                id: 7,
                tool: "computer".into(),
                summary: "type 9 characters into Notes".into(),
                detail: "Types this into Notes:\nmy secret".into(),
                reason: "Computer use is set to ask, so every action waits for you.".into(),
                always: "computer(type:com.apple.Notes)".into(),
                image: "shot-0003.jpg".into(),
                mark: Some(hive_harness::harness::Mark { x: 0.5, y: 0.25 }),
                app_name: "Notes".into(),
                must_ask,
            }),
            ..hive_harness::conversation::Live::default()
        }
    }

    /// Through the team front the owner's card shows that it waits and
    /// what kind of action it is, and nothing of the owner's screen; at
    /// the owner's Mac, and for any other card, it is whole.
    #[test]
    fn the_front_sees_that_a_computer_card_waits_and_not_what_it_holds() {
        let live = computer_card(true);
        let at_the_mac = live_json(&live, false);
        assert_eq!(
            at_the_mac["pending"]["detail"],
            "Types this into Notes:\nmy secret"
        );
        assert_eq!(at_the_mac["pending"]["image"], "shot-0003.jpg");
        assert_eq!(at_the_mac["pending"].get("local_only"), None);

        let remote = live_json(&live, true);
        let card = &remote["pending"];
        assert_eq!(card["local_only"], true);
        assert_eq!(card["detail"], "");
        assert_eq!(card.get("image"), None);
        assert_eq!(card.get("mark"), None);
        // What stays says nothing that was typed or shown.
        assert_eq!(card["summary"], "type 9 characters into Notes");
        assert_eq!(card["id"], 7);
        assert_eq!(card["must_ask"], true);
        assert!(!remote.to_string().contains("my secret"), "{remote}");
        assert_eq!(remote["status"], "waiting");

        // Any other approval is the team's to read and answer.
        let other = live_json(&computer_card(false), true);
        assert_eq!(
            other["pending"]["detail"],
            "Types this into Notes:\nmy secret"
        );
        assert_eq!(other["pending"].get("local_only"), None);
        assert!(owners_card(&live.pending));
        assert!(!owners_card(&computer_card(false).pending));
        assert!(!owners_card(&None));
    }

    #[test]
    fn a_screenshot_is_told_from_the_other_files_of_a_session() {
        for name in ["shot-0001.jpg", "shot-1.jpg", "shot-4294967296.jpg"] {
            assert!(screenshot_name(name), "{name}");
        }
        for name in [
            "report.html",
            "shot-.jpg",
            "shot-0001.png",
            "shot-0001.jpg.txt",
            "after-shot-0001.jpg",
            "shot-00a1.jpg",
            "",
        ] {
            assert!(!screenshot_name(name), "{name}");
        }
    }

    fn fake_handler(
        store: &hive_store::Store,
        script: Value,
    ) -> (Handler, hive_testutil::SetenvGuard) {
        hive_provider_fake::register();
        let path = std::path::Path::new(&store.home).join("script.json");
        std::fs::write(&path, json!({"replies": script}).to_string()).expect("script");
        let guard = hive_testutil::setenv("HIVE_HARNESS_FAKE_SCRIPT", path.display().to_string());
        let h = handler(store);
        let manager = Manager::new(&store.home, store.clone()).with_provider("fake", "fake-1");
        *h.chats.lock().unwrap() = Some(Arc::new(manager));
        (h, guard)
    }

    /// A hub whose sessions run a scripted model and ask a stand-in for
    /// macOS: `blocked` are the paths it keeps from Hive, `opened` the
    /// panes of System Settings that were opened. No test opens the
    /// owner's System Settings.
    fn access_handler(
        store: &hive_store::Store,
        script: Value,
        blocked: Arc<Mutex<Vec<std::path::PathBuf>>>,
        opened: Arc<Mutex<Vec<String>>>,
    ) -> (Handler, hive_testutil::SetenvGuard) {
        hive_provider_fake::register();
        let path = std::path::Path::new(&store.home).join("script.json");
        std::fs::write(&path, json!({"replies": script}).to_string()).expect("script");
        let guard = hive_testutil::setenv("HIVE_HARNESS_FAKE_SCRIPT", path.display().to_string());
        let h = handler(store);
        let tools = hive_harness::access::AccessTools {
            offered: true,
            home: "/Users/owner".to_string(),
            program: "hive".to_string(),
            probe: Arc::new(move |p: &std::path::Path| {
                if blocked.lock().unwrap().iter().any(|b| b == p) {
                    hive_harness::access::Probe::Blocked
                } else {
                    hive_harness::access::Probe::Readable
                }
            }),
            open: Arc::new(move |url: &str| {
                opened.lock().unwrap().push(url.to_string());
                Ok(())
            }),
        };
        let manager = Manager::new(&store.home, store.clone())
            .with_provider("fake", "fake-1")
            .with_access(tools);
        *h.chats.lock().unwrap() = Some(Arc::new(manager));
        (h, guard)
    }

    /// The card an agent's access ask shows, answered over HTTP the way
    /// the console does: what does not fit is refused and the card waits,
    /// opening and checking keep it, handing files over answers it.
    #[test]
    fn an_access_card_is_answered_over_http_press_by_press() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let blocked = Arc::new(Mutex::new(vec![std::path::PathBuf::from(
            "/Users/owner/Downloads",
        )]));
        let opened = Arc::new(Mutex::new(Vec::new()));
        let (h, _script) = access_handler(
            &ts,
            json!([
                {"tool": "access", "args": {"what": "folder", "path": "~/Downloads", "why": "To find the invoice."}},
                {"tool": "access", "args": {"what": "folder", "path": "~/Downloads", "why": "Once more."}},
                {"content": "Checked it."}
            ]),
            blocked.clone(),
            opened.clone(),
        );
        let (code, body, _) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "check the invoice", "auto_approve": true}),
        );
        assert_eq!(code, 201);
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        let shown = wait_status(&h, &id, &["waiting"]);
        let card = shown["live"]["pending"].clone();
        assert_eq!(
            card,
            json!({
                "kind": "access", "id": card["id"], "what": "folder", "path": "~/Downloads",
                "label": "Downloads", "why": "To find the invoice.", "opens": "folder",
                "program": "hive"
            })
        );
        let n = card["id"].as_u64().unwrap();
        let access = |body: Value| call(&h, "POST", &format!("/api/v1/chat/{id}/access"), body);
        let waits = || {
            let (_, body, _) = call(&h, "GET", &format!("/api/v1/chat/{id}"), Value::Null);
            body["live"]["pending"].clone()
        };

        // Refused, and the card waits on.
        let (code, body, _) = access(json!({"decision": "deny"}));
        assert_eq!((code, body["error"].as_str()), (400, Some("Invalid id")));
        let (code, body, _) = access(json!({"id": n, "decision": "files", "files": "a.pdf"}));
        assert_eq!((code, body["error"].as_str()), (400, Some("Invalid files")));
        let (code, body, _) = access(json!({"id": n, "decision": "files", "files": [1]}));
        assert_eq!((code, body["error"].as_str()), (400, Some("Invalid files")));
        let (code, body, raw) = access(json!({"id": n + 1, "decision": "deny"}));
        assert_eq!(code, 409, "{raw}");
        assert_eq!(body["error"], "That card was already answered");
        let (code, body, raw) = access(json!({"id": n, "decision": "allow"}));
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["error"], "Invalid decision: \"allow\"");
        assert_eq!(
            body["why"],
            "a folder card takes files, open, check or deny."
        );
        let (code, body, raw) =
            access(json!({"id": n, "decision": "files", "files": ["nope.pdf"]}));
        assert_eq!(code, 400, "{raw}");
        assert!(
            body["error"].as_str().unwrap().contains("no file named"),
            "{raw}"
        );
        // An approval's route does not answer it either.
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/approve"),
            json!({"decision": "allow"}),
        );
        assert_eq!(code, 409, "{raw}");
        assert_eq!(waits(), card);
        assert!(opened.lock().unwrap().is_empty());

        // Open System Settings, check while the switch is still off: the
        // card stays, and the answer says what happened.
        let (code, body, raw) = access(json!({"id": n, "decision": "open"}));
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["opened"], true);
        assert_eq!(body.get("granted"), None);
        assert_eq!(body["conversation"]["id"], id.as_str());
        assert_eq!(
            *opened.lock().unwrap(),
            vec!["x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders"]
        );
        let (code, body, raw) = access(json!({"id": n, "decision": "check"}));
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["granted"], false);
        assert_eq!(body.get("opened"), None);
        assert_eq!(body["conversation"]["live"]["pending"], card);

        // Hand a file over: uploaded first, then named.
        let srv = crate::test_helpers_http::server(h.clone());
        let saved: Value = crate::test_helpers::client()
            .post(format!(
                "{}/api/v1/chat/{id}/upload?name=invoice.pdf",
                srv.url
            ))
            .body(b"%PDF-1.7".to_vec())
            .send()
            .unwrap()
            .json()
            .unwrap();
        let name = saved["attachment"]["name"].as_str().unwrap().to_string();
        let (code, body, raw) = access(json!({"id": n, "decision": "files", "files": [name]}));
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body.get("granted"), None);
        assert_eq!(body.get("opened"), None);

        // The second ask: the owner flips the switch, and check answers it.
        let second = loop {
            let card = waits();
            if card["id"].as_u64().is_some_and(|m| m != n) {
                break card;
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        let m = second["id"].as_u64().unwrap();
        let (code, body, _) = access(json!({"id": n, "decision": "deny"}));
        assert_eq!(
            (code, body["error"].as_str()),
            (409, Some("That card was already answered"))
        );
        blocked.lock().unwrap().clear();
        let (code, body, raw) = access(json!({"id": m.to_string(), "decision": "check"}));
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["granted"], true);

        let shown = wait_status(&h, &id, &["idle"]);
        let rows: Vec<&Value> = shown["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "approval")
            .collect();
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows[0]["content"], "~/Downloads");
        assert_eq!(
            rows[0]["extra"],
            json!({"tool": "access", "what": "folder", "decision": "allow", "how": "files", "files": 1, "reason": ""})
        );
        assert_eq!(rows[1]["extra"]["how"], "folder");

        // Nothing waits now, and a session that is not there is not found.
        let (code, body, _) = access(json!({"id": m, "decision": "deny"}));
        assert_eq!(code, 409);
        assert_eq!(body["error"], "No access card waits in this session");
        let (code, _, _) = call(
            &h,
            "POST",
            "/api/v1/chat/chat-none/access",
            json!({"id": 1, "decision": "deny"}),
        );
        assert_eq!(code, 404);
    }

    /// Through the team front an access card is whole (the session's steps
    /// name the same path) and marked as answered on the owner's Mac; at
    /// that Mac it carries no such mark.
    #[test]
    fn the_front_sees_an_access_card_marked_as_the_macs_to_answer() {
        let live = hive_harness::conversation::Live {
            status: "waiting".into(),
            pending: Some(hive_harness::conversation::Pending::Access {
                id: 4,
                what: hive_harness::access::What::Folder,
                path: "~/Downloads".into(),
                label: "Downloads".into(),
                why: "To find the invoice.".into(),
                opens: Some(hive_harness::access::Opens::Folder),
                program: "hive".into(),
                full: std::path::PathBuf::from("/Users/owner/Downloads"),
            }),
            ..hive_harness::conversation::Live::default()
        };
        let at_the_mac = live_json(&live, false);
        assert_eq!(at_the_mac["pending"].get("local_only"), None);
        assert_eq!(at_the_mac["pending"]["path"], "~/Downloads");
        let remote = live_json(&live, true);
        assert_eq!(remote["pending"]["local_only"], true);
        assert_eq!(remote["pending"]["kind"], "access");
        assert_eq!(remote["pending"]["label"], "Downloads");
        assert_eq!(remote["pending"]["why"], "To find the invoice.");
        // The path in full is never sent, to either.
        for v in [&at_the_mac, &remote] {
            assert!(!v.to_string().contains("/Users/owner"), "{v}");
            assert_eq!(v["pending"].get("full"), None);
        }
        // It is not one of the cards an approval's route guards.
        assert!(!owners_card(&live.pending));
    }

    fn call(h: &Handler, method: &str, path: &str, body: Value) -> (u16, JsonMap, String) {
        let body = if body.is_null() { json!({}) } else { body };
        crate::test_helpers_http::request(h.clone(), method, path, &json_body(body), &[])
    }

    fn wait_status(h: &Handler, id: &str, want: &[&str]) -> JsonMap {
        for _ in 0..400 {
            let (code, body, _) = call(h, "GET", &format!("/api/v1/chat/{id}"), Value::Null);
            assert_eq!(code, 200);
            let status = body["live"]["status"].as_str().unwrap_or("").to_string();
            let queued = body["live"]["queued"]
                .as_array()
                .map(|a| a.len())
                .unwrap_or(0);
            if want.contains(&status.as_str()) && queued == 0 {
                return body;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("conversation {id} never reached {want:?}");
    }

    #[test]
    fn create_show_message_and_archive_over_http() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) =
            fake_handler(&ts, json!([{"content": "Hi there."}, {"content": "Done."}]));
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "hello agent", "title": ""}),
        );
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        assert_eq!(body["conversation"]["title"], "hello agent");
        assert!(body["conversation"]["live"]["status"].is_string());
        let shown = wait_status(&h, &id, &["idle"]);
        let roles: Vec<&str> = shown["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["role"].as_str().unwrap())
            .collect();
        assert_eq!(roles, ["user", "assistant"]);
        assert_eq!(shown["messages"][1]["content"], "Hi there.");
        assert!(!shown["session_id"].as_str().unwrap().is_empty());
        assert!(
            !shown["steps"].as_array().unwrap().is_empty(),
            "live steps come from the harness session"
        );
        assert_eq!(shown["after"], -1, "no after means every step, from n = 0");
        assert_eq!(shown["steps"][0]["n"], 0, "the first step is included");
        let (code, _, _) = call(
            &h,
            "GET",
            &format!("/api/v1/chat/{id}?after=-2"),
            Value::Null,
        );
        assert_eq!(code, 400);
        assert!(shown["changes"].is_null(), "no project, no branch");
        // Incremental fetch: only what is new.
        let (_, inc, _) = call(
            &h,
            "GET",
            &format!("/api/v1/chat/{id}?since=2&after=100"),
            Value::Null,
        );
        assert_eq!(inc["messages"].as_array().unwrap().len(), 0);
        assert_eq!(inc["steps"].as_array().unwrap().len(), 0);
        assert_eq!(inc["since"], 2);
        // A second message, then the list shows the conversation idle.
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/message"),
            json!({"text": "more"}),
        );
        assert_eq!(code, 200, "{raw}");
        let shown = wait_status(&h, &id, &["idle"]);
        assert_eq!(shown["messages"].as_array().unwrap().len(), 4);
        assert_eq!(shown["conversation"]["turns"], 2);
        let (code, list, _) = call(&h, "GET", "/api/v1/chat", Value::Null);
        assert_eq!(code, 200);
        let items = list["conversations"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["live"]["status"], "idle");
        // Title, then archive; archived rows leave the default list.
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/title"),
            json!({"title": "Greetings"}),
        );
        assert_eq!(code, 200);
        let (code, body, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/archive"),
            Value::Null,
        );
        assert_eq!(code, 200);
        assert_eq!(body["conversation"]["status"], "archived");
        assert_eq!(body["conversation"]["title"], "Greetings");
        let (_, list, _) = call(&h, "GET", "/api/v1/chat", Value::Null);
        assert!(list["conversations"].as_array().unwrap().is_empty());
        let (_, list, _) = call(&h, "GET", "/api/v1/chat?all=1", Value::Null);
        assert_eq!(list["conversations"].as_array().unwrap().len(), 1);
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/message"),
            json!({"text": "x"}),
        );
        assert_eq!(code, 409, "an archived conversation takes no messages");
        std::thread::sleep(Duration::from_millis(100));
    }

    /// A steer while the turn runs goes into the turn (the agent takes it
    /// before its next model call), not behind it: the live state lists it
    /// under `steered`, never `queued`, and the row is in the transcript at
    /// once, marked. Steering an idle conversation is a plain message.
    #[test]
    fn a_steer_over_http_reaches_the_running_turn() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(
            &ts,
            json!([
                {"content": "First."},
                {"command": "sleep 1"},
                {"content": "Second."},
                {"content": "Third."}
            ]),
        );
        let (code, body, raw) = call(&h, "POST", "/api/v1/chat", json!({"text": "one"}));
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        wait_status(&h, &id, &["idle"]);
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/message"),
            json!({"text": "two"}),
        );
        assert_eq!(code, 200, "{raw}");
        for _ in 0..400 {
            let (_, body, _) = call(&h, "GET", &format!("/api/v1/chat/{id}"), Value::Null);
            if body["live"]["status"] == "running" {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        std::thread::sleep(Duration::from_millis(200));
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/steer"),
            json!({"text": "actually, b"}),
        );
        assert_eq!(code, 200, "{raw}");
        let live = &body["conversation"]["live"];
        assert_eq!(live["queued"], json!([]), "a steer does not queue: {live}");
        assert_eq!(live["steered"], json!(["actually, b"]), "{live}");
        let shown = wait_status(&h, &id, &["idle"]);
        let rows: Vec<(&str, &str)> = shown["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| (m["role"].as_str().unwrap(), m["content"].as_str().unwrap()))
            .collect();
        assert_eq!(
            rows,
            [
                ("user", "one"),
                ("assistant", "First."),
                ("user", "two"),
                ("user", "actually, b"),
                ("assistant", "Second."),
            ],
            "the steer ran inside the turn"
        );
        assert_eq!(shown["messages"][3]["extra"]["steered"], true);
        assert_eq!(shown["live"]["steered"], json!([]));
        assert_eq!(shown["live"]["background"], json!([]));
        // Idle, a steer is a message of its own.
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/steer"),
            json!({"text": "four"}),
        );
        assert_eq!(code, 200, "{raw}");
        let shown = wait_status(&h, &id, &["idle"]);
        let msgs = shown["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 7, "{msgs:#?}");
        assert_eq!(msgs[5]["content"], "four");
        assert!(msgs[5]["extra"]["steered"].is_null(), "{:?}", msgs[5]);
        assert_eq!(msgs[6]["content"], "Third.");
        std::thread::sleep(Duration::from_millis(100));
    }

    /// Polls the conversation until its last message is `content` (the
    /// agent's reply to a turn it was given from outside), returning the
    /// full view.
    fn wait_last(h: &Handler, id: &str, content: &str) -> JsonMap {
        for _ in 0..400 {
            let (code, body, _) = call(h, "GET", &format!("/api/v1/chat/{id}"), Value::Null);
            assert_eq!(code, 200);
            let last = body["messages"]
                .as_array()
                .and_then(|m| m.last())
                .map(|m| m["content"].clone());
            if last.as_ref().and_then(Value::as_str) == Some(content) {
                return body;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("conversation {id} never answered {content:?}");
    }

    #[test]
    fn a_one_off_work_automation_wakes_its_session_once() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(
            &ts,
            json!([
                {"tool": "automation", "args": {
                    "action": "create", "title": "Summary",
                    "prompt": "Write the summary now.", "after": "5m"
                }},
                {"content": "Scheduled."},
                // Cover the real hub dispatch, not just Manager::automation_wake.
                {"tool": "artifact", "args": {"action": "create", "draft": {
                    "title": "Summary", "kind": "app", "html": "<p>All checks passed.</p>"
                }}},
                // The agent is reused, but an automatic wake must not
                // inherit the owner's power to schedule another run.
                {"tool": "automation", "args": {
                    "action": "create", "title": "Another",
                    "prompt": "Run again.", "after": "5m"
                }},
                {"content": "Summary: all checks passed."}
            ]),
        );
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({
                "mode": "work", "auto_approve": true,
                "text": "Write a summary in five minutes."
            }),
        );
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap();
        wait_last(&h, id, "Scheduled.");
        let initial = wait_status(&h, id, &["idle"]);
        let scheduled = ts.work_automations(id).unwrap();
        assert_eq!(scheduled.len(), 1, "{initial:#?}");
        assert_eq!(scheduled[0].title, "Summary");
        assert_eq!(scheduled[0].prompt, "Write the summary now.");

        // Make the one-off overdue before the hub starts polling.
        ts.conn()
            .unwrap()
            .execute(
                "UPDATE work_automations SET next_at = 1 WHERE id = ?1",
                [scheduled[0].id],
            )
            .unwrap();
        let ctx = hive_bus::CancellationToken::new();
        let loop_ctx = ctx.clone();
        let loop_store = ts.store.clone();
        let loop_chats = h.chats.clone();
        let worker = std::thread::spawn(move || wake_loop(&loop_ctx, &loop_store, &loop_chats));
        wait_last(&h, id, "Summary: all checks passed.");
        ctx.cancel();
        worker.join().unwrap();

        assert!(ts.work_automations(id).unwrap().is_empty());
        let saved = ts.artifact_list().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].title, "Summary");
        let shown = wait_status(&h, id, &["idle"]);
        let wakes: Vec<_> = shown["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "note" && m["extra"]["wake"].is_object())
            .collect();
        assert_eq!(wakes.len(), 1, "{wakes:?}");
        assert!(
            wakes[0]["content"]
                .as_str()
                .unwrap()
                .contains("Write the summary now.")
        );
    }

    #[test]
    fn a_chat_wake_event_on_the_bus_gives_the_agent_a_turn() {
        use hive_harness::conversation::{WAKE_ACTION, WAKE_CURSOR_KEY};
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(
            &ts,
            json!([
                {"content": "Started the soak; I will hear from it."},
                {"content": "The soak passed; closing."},
                {"content": "Second wake seen."}
            ]),
        );
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "run the soak", "title": ""}),
        );
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        wait_status(&h, &id, &["idle"]);

        // A wake written while no loop ran (the hub was down) is picked up
        // from where the last hub's loop left its cursor.
        let stopped_at = hive_bus::last_id(&ts).expect("last id");
        ts.set_meta(WAKE_CURSOR_KEY, &stopped_at.to_string())
            .expect("cursor");
        ts.event(
            "soak.sh",
            WAKE_ACTION,
            &id,
            json!({"text": "soak passed: 0 errors"}),
        )
        .expect("event");
        let ctx = hive_bus::CancellationToken::new();
        let loop_ctx = ctx.clone();
        let loop_store = ts.store.clone();
        let loop_chats = h.chats.clone();
        let worker = std::thread::spawn(move || wake_loop(&loop_ctx, &loop_store, &loop_chats));
        let shown = wait_last(&h, &id, "The soak passed; closing.");
        let msgs = shown["messages"].as_array().unwrap();
        let note = msgs
            .iter()
            .find(|m| m["role"] == "note" && m["extra"]["wake"].is_object())
            .unwrap_or_else(|| panic!("no wake note in {msgs:?}"));
        assert_eq!(note["extra"]["wake"]["from"], "soak.sh");
        assert!(
            note["content"]
                .as_str()
                .unwrap()
                .contains("soak passed: 0 errors"),
            "{note}"
        );
        for _ in 0..200 {
            if ts
                .meta(WAKE_CURSOR_KEY)
                .ok()
                .is_some_and(|(_, found)| found)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let (cursor, found) = ts.meta(WAKE_CURSOR_KEY).expect("meta");
        assert!(found, "the loop keeps where it got to");
        let cursor: i64 = cursor.parse().expect("cursor is a sequence number");
        assert!(cursor > 0);

        // A second wake while the loop runs: delivered too, the cursor moves.
        ts.event(
            "soak.sh",
            WAKE_ACTION,
            &id,
            json!({"text": "report written"}),
        )
        .expect("event");
        wait_last(&h, &id, "Second wake seen.");
        let (after, _) = ts.meta(WAKE_CURSOR_KEY).expect("meta");
        assert!(after.parse::<i64>().unwrap() > cursor);

        // A wake for a conversation that is not there is logged, not fatal:
        // the loop goes on and stops with the token.
        ts.event("x", WAKE_ACTION, "chat-nowhere", json!({"text": "hello?"}))
            .expect("event");
        std::thread::sleep(Duration::from_millis(50));
        ctx.cancel();
        worker.join().expect("the wake loop ends with the token");
    }

    /// The daemon's `chat.finish` (the conversation's pull request merged)
    /// reaches the conversation through the same loop: it stands closed,
    /// finished by Hive with the reason, and the page says so.
    #[test]
    fn a_chat_finish_event_on_the_bus_finishes_the_conversation() {
        use hive_harness::conversation::FINISH_ACTION;
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(&ts, json!([{"content": "Committed the fix."}]));
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "fix the login", "title": ""}),
        );
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        wait_status(&h, &id, &["idle"]);
        let ctx = hive_bus::CancellationToken::new();
        let loop_ctx = ctx.clone();
        let loop_store = ts.store.clone();
        let loop_chats = h.chats.clone();
        let worker = std::thread::spawn(move || wake_loop(&loop_ctx, &loop_store, &loop_chats));
        // The loop starts from the bus's end when it has no cursor yet.
        for _ in 0..200 {
            if ts
                .meta(hive_harness::conversation::WAKE_CURSOR_KEY)
                .is_ok_and(|(_, f)| f)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        ts.event(
            "daemon",
            FINISH_ACTION,
            &id,
            json!({"text": "pull request #7 merged: https://github.com/o/r/pull/7"}),
        )
        .expect("event");
        let body = wait_last(
            &h,
            &id,
            "Hive finished this conversation: pull request #7 merged: https://github.com/o/r/pull/7",
        );
        assert_eq!(body["live"]["status"], "closed");
        let last = body["messages"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(last["extra"]["closed"], "hive");
        ctx.cancel();
        worker.join().expect("the wake loop ends with the token");
    }

    /// The daemon's doctor (and `hive session start`) publish `chat.start`;
    /// the same loop turns it into a session on the named project whose
    /// first message is the event's text, created by the doctor so its
    /// agent asks before acting outside Hive. A start written while no hub
    /// ran is picked up from the cursor.
    #[test]
    fn a_chat_start_event_on_the_bus_starts_a_session() {
        use hive_harness::conversation::{DOCTOR_ACTOR, START_ACTION, WAKE_CURSOR_KEY};
        let _env = hive_testutil::env_lock();
        let _nosys = hive_testutil::setenv("GIT_CONFIG_NOSYSTEM", "1");
        let _noglobal = hive_testutil::setenv("GIT_CONFIG_GLOBAL", "/dev/null");
        let ts = additions_store(false);
        additions_project(&ts, "brain");
        let path = std::path::Path::new(&ts.home).join("brain");
        std::fs::write(path.join("README.md"), "brain\n").unwrap();
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec!["add", "."],
            vec![
                "-c",
                "user.email=t@example.com",
                "-c",
                "user.name=t",
                "commit",
                "-q",
                "-m",
                "first",
            ],
        ] {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(&path)
                .args(&args)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        }
        ts.conn()
            .unwrap()
            .execute(
                "UPDATE projects SET default_branch = 'main' WHERE slug = 'brain'",
                [],
            )
            .unwrap();
        let (h, _script) = fake_handler(&ts, json!([{"content": "Reading hive status first."}]));
        let stopped_at = hive_bus::last_id(&ts).expect("last id");
        ts.set_meta(WAKE_CURSOR_KEY, &stopped_at.to_string())
            .expect("cursor");
        ts.event(
            "daemon",
            START_ACTION,
            "brain",
            json!({
                "project": "brain",
                "title": "Doctor: the queue stands still since 06:10",
                "text": "FINDING: 12 jobs queued, nothing started for 45 minutes.",
                "doctor": true,
            }),
        )
        .expect("event");
        let ctx = hive_bus::CancellationToken::new();
        let loop_ctx = ctx.clone();
        let loop_store = ts.store.clone();
        let loop_chats = h.chats.clone();
        let worker = std::thread::spawn(move || wake_loop(&loop_ctx, &loop_store, &loop_chats));
        let mut found = None;
        for _ in 0..500 {
            if let Some(row) = ts
                .chat_list(false, 20)
                .unwrap_or_default()
                .into_iter()
                .find(|c| c.title.starts_with("Doctor:"))
            {
                found = Some(row);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let row = found.expect("the loop started the doctor session");
        assert_eq!(row.project, "brain");
        assert_eq!(row.created_by, DOCTOR_ACTOR);
        assert_eq!(row.title, "Doctor: the queue stands still since 06:10");
        let shown = wait_last(&h, &row.id, "Reading hive status first.");
        let first = shown["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["role"] == "user")
            .cloned()
            .expect("a first message");
        assert!(
            first["content"]
                .as_str()
                .unwrap()
                .contains("12 jobs queued, nothing started"),
            "{first}"
        );
        ctx.cancel();
        worker.join().expect("the wake loop ends with the token");
    }

    /// `hive session start --from ID` publishes `chat.start` with
    /// `split_from`: the loop starts a session split off that one, at the
    /// top level, created by whoever ran the command, in the source's
    /// project when the event names none.
    #[test]
    fn a_chat_start_event_with_split_from_starts_a_split_session() {
        use hive_harness::conversation::{START_ACTION, WAKE_CURSOR_KEY};
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(&ts, json!([{"content": "The lease was never released."}]));
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "the queue stands still", "title": "Queue"}),
        );
        assert_eq!(code, 201, "{raw}");
        let sid = body["conversation"]["id"].as_str().unwrap().to_string();
        let source = wait_status(&h, &sid, &["idle"]);
        let stopped_at = hive_bus::last_id(&ts).expect("last id");
        ts.set_meta(WAKE_CURSOR_KEY, &stopped_at.to_string())
            .expect("cursor");
        ts.event(
            "build.sh",
            START_ACTION,
            "",
            json!({
                "project": "",
                "title": "Retry",
                "text": "Now look at the retry.",
                "split_from": sid,
            }),
        )
        .expect("event");
        let ctx = hive_bus::CancellationToken::new();
        let loop_ctx = ctx.clone();
        let loop_store = ts.store.clone();
        let loop_chats = h.chats.clone();
        let worker = std::thread::spawn(move || wake_loop(&loop_ctx, &loop_store, &loop_chats));
        let mut found = None;
        for _ in 0..500 {
            if let Some(row) = ts
                .chat_list(false, 20)
                .unwrap_or_default()
                .into_iter()
                .find(|c| c.title == "Retry")
            {
                found = Some(row);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let row = found.expect("the loop started the split session");
        assert_eq!(row.parent, "");
        assert_eq!(row.created_by, "build.sh");
        assert_eq!(
            row.project,
            source["conversation"]["project"].as_str().unwrap()
        );
        // Each session plays the script from its start.
        let shown = wait_last(&h, &row.id, "The lease was never released.");
        let rows = shown["messages"].as_array().unwrap();
        assert_eq!(rows[0]["role"], "note", "{rows:?}");
        assert_eq!(rows[0]["content"], "Split from: Queue");
        assert_eq!(rows[0]["extra"]["split_from"], sid);
        assert_eq!(rows[1]["content"], "Now look at the retry.");
        ctx.cancel();
        worker.join().expect("the wake loop ends with the token");
        std::thread::sleep(Duration::from_millis(100));
    }

    #[test]
    fn questions_and_approvals_round_trip_over_http() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(
            &ts,
            json!([
                {"tool": "question", "args": {"question": "Which colour?", "choices": ["red", "blue"], "recommended": "red"}},
                {"tool": "write", "args": {"path": "colour.txt", "content": "blue\n"}},
                {"content": "Saved blue."}
            ]),
        );
        let (code, body, _) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "pick a colour", "auto_approve": false}),
        );
        assert_eq!(code, 201);
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        let shown = wait_status(&h, &id, &["waiting"]);
        assert_eq!(shown["live"]["pending"]["kind"], "question");
        assert_eq!(shown["live"]["pending"]["question"], "Which colour?");
        assert_eq!(shown["live"]["pending"]["choices"][1], "blue");
        assert_eq!(shown["live"]["pending"]["recommended"], "red");
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/approve"),
            json!({"decision": "allow"}),
        );
        assert_eq!(code, 409, "no approval waits yet: {raw}");
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/answer"),
            json!({"text": "blue"}),
        );
        assert_eq!(code, 200, "{raw}");
        // Next stop: the write wants an approval.
        let mut shown = wait_status(&h, &id, &["waiting"]);
        for _ in 0..200 {
            if shown["live"]["pending"]["kind"] == "approval" {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
            shown = wait_status(&h, &id, &["waiting"]);
        }
        assert_eq!(shown["live"]["pending"]["kind"], "approval");
        assert_eq!(shown["live"]["pending"]["tool"], "write");
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/approve"),
            json!({"decision": "allow"}),
        );
        assert_eq!(code, 200);
        let shown = wait_status(&h, &id, &["idle"]);
        let roles: Vec<&str> = shown["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["role"].as_str().unwrap())
            .collect();
        assert_eq!(
            roles,
            ["user", "question", "answer", "approval", "assistant"]
        );
        assert_eq!(shown["messages"][3]["extra"]["decision"], "allow");
        let cwd = shown["conversation"]["cwd"].as_str().unwrap();
        assert_eq!(
            std::fs::read_to_string(std::path::Path::new(cwd).join("colour.txt")).unwrap(),
            "blue\n"
        );
        // Auto-approve flips on and sticks on the row.
        let (code, body, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/auto"),
            json!({"on": true}),
        );
        assert_eq!(code, 200);
        assert_eq!(body["conversation"]["auto_approve"], true);
        assert_eq!(body["conversation"]["live"]["auto_approve"], true);
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/archive"),
            Value::Null,
        );
        assert_eq!(code, 200);
        std::thread::sleep(Duration::from_millis(100));
    }

    /// A question whose choices are looks reaches the console with one
    /// picture per choice, each served from the session's artifacts; the
    /// transcript keeps them beside the pick. A picture that is not in the
    /// folder is refused before anything is asked.
    #[test]
    fn a_question_shows_a_picture_per_choice_over_http() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(
            &ts,
            json!([
                {"content": "Ready."},
                {"tool": "question", "args": {
                    "question": "Which header?",
                    "choices": ["rail - a side rail", "tabs - tabs on top", "plain - leave it"],
                    "recommended": "tabs",
                    "pictures": ["option-a.png", "missing.png", ""]
                }},
                {"tool": "question", "args": {
                    "question": "Which header?",
                    "choices": ["rail - a side rail", "tabs - tabs on top", "plain - leave it"],
                    "recommended": "tabs",
                    "pictures": ["option-a.png", "option-b.png", ""]
                }},
                {"content": "Building the rail."}
            ]),
        );
        let (code, body, raw) = call(&h, "POST", "/api/v1/chat", json!({"text": "hello"}));
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        wait_status(&h, &id, &["idle"]);
        // The agent's takes, where it saves them: the session's artifacts.
        let dir = h.chats().unwrap().artifacts_dir(&id);
        for name in ["option-a.png", "option-b.png"] {
            std::fs::write(dir.join(name), b"\x89PNG fake bytes").unwrap();
        }
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/message"),
            json!({"text": "a new header please"}),
        );
        assert_eq!(code, 200, "{raw}");
        let shown = wait_status(&h, &id, &["waiting"]);
        let pending = &shown["live"]["pending"];
        assert_eq!(pending["kind"], "question", "{pending}");
        // The recommended choice is first, and its picture with it.
        assert_eq!(
            pending["choices"],
            json!([
                "tabs - tabs on top",
                "rail - a side rail",
                "plain - leave it"
            ])
        );
        assert_eq!(
            pending["pictures"],
            json!(["option-b.png", "option-a.png", ""]),
            "{pending}"
        );
        // The call that named a file the folder does not hold never asked.
        let asked: Vec<&Value> = shown["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "question")
            .collect();
        assert_eq!(asked.len(), 1, "{:?}", shown["messages"]);
        // Each picture is a file the console can load.
        let srv = crate::test_helpers_http::server(h.clone());
        let client = crate::test_helpers::client();
        for name in ["option-a.png", "option-b.png"] {
            let resp = client
                .get(format!("{}/api/v1/chat/{id}/artifacts/{name}", srv.url))
                .send()
                .unwrap();
            assert_eq!(resp.status().as_u16(), 200, "{name}");
            assert_eq!(resp.headers()["content-type"], "image/png", "{name}");
        }
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/answer"),
            json!({"text": "rail - a side rail"}),
        );
        assert_eq!(code, 200, "{raw}");
        let shown = wait_status(&h, &id, &["idle"]);
        let rows = shown["messages"].as_array().unwrap();
        let at = rows.iter().position(|m| m["role"] == "question").unwrap();
        assert_eq!(
            rows[at]["extra"]["pictures"],
            json!(["option-b.png", "option-a.png", ""]),
            "the answered question keeps what it showed"
        );
        assert_eq!(rows[at + 1]["role"], "answer");
        assert_eq!(rows[at + 1]["content"], "rail - a side rail");
        assert_eq!(rows.last().unwrap()["content"], "Building the rail.");
    }

    #[test]
    fn a_restart_waits_for_working_conversations_and_a_new_hub_recovers_cut_ones() {
        let _env = hive_testutil::env_lock();
        let _serial = crate::test_helpers::serial();
        let old_poll = {
            let mut poll = crate::register::RESTART_POLL.lock().expect("restart poll");
            let old = *poll;
            *poll = Duration::from_millis(10);
            old
        };
        struct Restore(Duration);
        impl Drop for Restore {
            fn drop(&mut self) {
                *crate::register::RESTART_POLL.lock().expect("restart poll") = self.0;
            }
        }
        let _restore = Restore(old_poll);
        let ts = additions_store(false);
        let (h, _script) = fake_handler(
            &ts,
            json!([{"content": "First."}, {"command": "sleep 2"}, {"content": "Done."}]),
        );
        let ctx = hive_bus::CancellationToken::new();
        // Nothing works: the drain returns at once with nothing to say.
        assert_eq!(
            crate::register::drain_conversations(&ctx, &h.chats, Duration::from_secs(5)),
            ""
        );
        let (code, body, _) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "take your time"}),
        );
        assert_eq!(code, 201);
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        wait_status(&h, &id, &["idle"]);
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/message"),
            json!({"text": "go on"}),
        );
        assert_eq!(code, 200);
        wait_status(&h, &id, &["running"]);
        // Capped: the hub goes anyway, and says so.
        let started = std::time::Instant::now();
        let line = crate::register::drain_conversations(&ctx, &h.chats, Duration::from_millis(50));
        assert!(
            line.ends_with("for 1 conversation(s) and stopped them to restart"),
            "{line}"
        );
        assert!(started.elapsed() < Duration::from_secs(1));
        // Within the cap: the drain lasts until the turn is over.
        let line = crate::register::drain_conversations(&ctx, &h.chats, Duration::from_secs(20));
        assert!(line.ends_with("for 1 conversation(s) to finish"), "{line}");
        assert!(
            started.elapsed() >= Duration::from_millis(1500),
            "{:?}",
            started.elapsed()
        );
        let shown = wait_status(&h, &id, &["idle"]);
        assert_eq!(shown["messages"].as_array().unwrap().len(), 4);

        // The hub dies with a turn in flight: the row keeps saying running.
        // A handler built over the same store recovers it as it opens.
        ts.store.chat_set_status(&id, "running", "").unwrap();
        let fresh = handler(&ts);
        let (_, cut, carried) = fresh.open_chats().expect("manager");
        assert_eq!(cut, [id.as_str()]);
        assert!(carried.is_empty(), "a cut turn is left to the owner");
        let (code, shown, _) = call(&fresh, "GET", &format!("/api/v1/chat/{id}"), Value::Null);
        assert_eq!(code, 200);
        assert_eq!(shown["live"]["status"], "idle");
        let messages = shown["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 5);
        let note = &messages[4];
        assert_eq!(note["role"], "note");
        assert_eq!(note["extra"]["restart"], true);
        assert_eq!(note["extra"]["session"], shown["session_id"]);
        assert!(
            note["content"]
                .as_str()
                .unwrap()
                .starts_with("Hive restarted while the agent was working"),
            "{note}"
        );
        let (_, again, _) = fresh.open_chats().expect("manager");
        assert!(again.is_empty(), "the manager is built once");
    }

    #[test]
    fn reusable_agent_requires_new_top_level_work() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(&ts, json!([{"content":"ok"}]));
        for payload in [
            json!({"text":"job", "reusable_agent":true}),
            json!({"text":"job", "mode":"work", "parent":"other", "reusable_agent":true}),
            json!({"text":"job", "mode":"work", "split_from":"other", "reusable_agent":true}),
            json!({"text":"job", "mode":"work", "reusable_agent":"yes"}),
        ] {
            let (code, _, raw) = call(&h, "POST", "/api/v1/chat", payload);
            assert_eq!(code, 400, "{raw}");
            assert!(raw.contains("reusable_agent"), "{raw}");
        }
        assert!(ts.chat_list(true, 10).unwrap().is_empty());
    }

    #[test]
    fn reusable_agent_is_listed_and_only_its_app_gets_the_isolated_policy() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(&ts, json!([{"content":"ok"}]));
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"mode":"work", "text":"Organize my work", "reusable_agent":true}),
        );
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap();
        let shown = wait_status(&h, id, &["idle"]);
        let (_, list, _) = call(&h, "GET", "/api/v1/chat?mode=work", Value::Null);
        for row in [
            &body["conversation"],
            &shown["conversation"],
            &list["conversations"][0],
        ] {
            assert_eq!(row["id"], id);
            assert_eq!(row["reusable_agent"], true);
            assert_eq!(row["auto_approve"], false);
            assert!(row.get("reusable_job").is_none());
        }
        let dir = h.chats().unwrap().artifacts_dir(id);
        let app = dir.join("app.html");
        std::fs::write(&app, "<h1>My work</h1>").unwrap();
        std::fs::write(dir.join("old.html"), "<h1>Prior</h1>").unwrap();
        let modified = |ms: u64| {
            std::fs::File::open(&app)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + Duration::from_millis(1_800_000_000_000 + ms))
                .unwrap();
            let (_, detail, _) = call(&h, "GET", &format!("/api/v1/chat/{id}"), Value::Null);
            detail["artifacts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a["name"] == "app.html")
                .unwrap()["modified"]
                .clone()
        };
        assert_ne!(modified(1), modified(2), "same-size updates must reload");
        let srv = crate::test_helpers_http::server(h.clone());
        let client = crate::test_helpers::client();
        let policy = |id: &str, file: &str| {
            let resp = client
                .get(format!("{}/api/v1/chat/{id}/artifacts/{file}", srv.url))
                .send()
                .unwrap();
            assert_eq!(resp.status().as_u16(), 200);
            resp.headers()["content-security-policy"]
                .to_str()
                .unwrap()
                .to_string()
        };
        let app_policy = policy(id, "app.html");
        assert_eq!(
            app_policy,
            "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; connect-src 'none'; form-action 'none'; base-uri 'none'; frame-ancestors 'self'"
        );
        assert_eq!(policy(id, "old.html"), "sandbox allow-scripts");
        let (_, plain, _) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"mode":"work", "text":"Hello"}),
        );
        let other = plain["conversation"]["id"].as_str().unwrap();
        let shown = wait_status(&h, other, &["idle"]);
        assert_eq!(shown["conversation"]["reusable_agent"], false);
        std::fs::write(
            h.chats().unwrap().artifacts_dir(other).join("app.html"),
            "plain",
        )
        .unwrap();
        assert_eq!(policy(other, "app.html"), "sandbox allow-scripts");
    }

    #[test]
    fn artifacts_are_listed_and_served_safely() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(&ts, json!([{"content": "ok"}]));
        let (code, body, _) = call(&h, "POST", "/api/v1/chat", json!({"text": "make a report"}));
        assert_eq!(code, 201);
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        wait_status(&h, &id, &["idle"]);
        let chats = h.chats().unwrap();
        let dir = chats.artifacts_dir(&id);
        std::fs::write(dir.join("report.html"), "<h1>hi</h1>").unwrap();
        std::fs::write(dir.join("notes.md"), "# notes\n").unwrap();
        std::fs::write(dir.join("data.bin"), [0u8, 1, 2, 3]).unwrap();
        let (_, shown, _) = call(&h, "GET", &format!("/api/v1/chat/{id}"), Value::Null);
        let names: Vec<&str> = shown["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["name"].as_str().unwrap())
            .collect();
        assert_eq!(names.len(), 3);
        assert!(names.contains(&"report.html"));
        let srv = crate::test_helpers_http::server(h.clone());
        let client = crate::test_helpers::client();
        let resp = client
            .get(format!(
                "{}/api/v1/chat/{id}/artifacts/report.html",
                srv.url
            ))
            .send()
            .unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        assert!(
            resp.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
        assert_eq!(
            resp.headers()["content-security-policy"],
            "sandbox allow-scripts"
        );
        // The chat page frames artifacts; the hub's blanket DENY gives way.
        assert_eq!(resp.headers()["x-frame-options"], "SAMEORIGIN");
        // The report is Hive's, built again as it is opened.
        let page = resp.text().unwrap();
        assert!(page.contains("Built by Hive"), "{page}");
        assert!(page.contains(">Session</p>"), "{page}");
        let resp = client
            .get(format!("{}/api/v1/chat/{id}/artifacts/data.bin", srv.url))
            .send()
            .unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(resp.headers()["content-type"], "application/octet-stream");
        assert_eq!(resp.headers()["x-frame-options"], "SAMEORIGIN");
        assert!(
            !resp.headers()["content-security-policy"]
                .to_str()
                .unwrap()
                .contains("frame-ancestors"),
            "a non-page artifact may be framed by the hub page"
        );
        let resp = client
            .get(format!(
                "{}/api/v1/chat/{id}/artifacts/missing.txt",
                srv.url
            ))
            .send()
            .unwrap();
        assert_eq!(resp.status().as_u16(), 404);
        let resp = client
            .get(format!(
                "{}/api/v1/chat/{id}/artifacts/..%2Fscript.json",
                srv.url
            ))
            .send()
            .unwrap();
        assert_ne!(resp.status().as_u16(), 200, "no path escapes");
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/archive"),
            Value::Null,
        );
        assert_eq!(code, 200);
        std::thread::sleep(Duration::from_millis(100));
    }

    #[test]
    fn attachments_upload_ride_with_a_message_and_the_model_can_change() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(&ts, json!([{"content": "ok"}, {"content": "read it"}]));
        let (code, _, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "hello", "model": "no spaces"}),
        );
        assert_eq!(code, 400, "{raw}");
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "hello", "model": "fake-1"}),
        );
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        assert_eq!(body["conversation"]["model"], "fake-1");
        wait_status(&h, &id, &["idle"]);

        let srv = crate::test_helpers_http::server(h.clone());
        let client = crate::test_helpers::client();
        let upload = |name: &str, bytes: &[u8]| {
            client
                .post(format!("{}/api/v1/chat/{id}/upload?name={name}", srv.url))
                .body(bytes.to_vec())
                .send()
                .unwrap()
        };
        let resp = upload("", b"x");
        assert_eq!(resp.status().as_u16(), 400, "a name is required");
        let resp = upload("notes.txt", b"");
        assert_eq!(resp.status().as_u16(), 413, "an empty body is refused");
        let resp = upload("..%2Fscript.json", b"evil");
        assert_eq!(resp.status().as_u16(), 400, "no path escapes");
        let resp = upload("my%20notes.txt", b"remember the milk");
        assert_eq!(resp.status().as_u16(), 201);
        let saved: Value = resp.json().unwrap();
        assert_eq!(saved["attachment"]["name"], "my notes.txt");
        assert_eq!(saved["attachment"]["size"], 17);
        let resp = upload("my%20notes.txt", b"again");
        assert_eq!(resp.status().as_u16(), 201);
        let again: Value = resp.json().unwrap();
        assert_eq!(again["attachment"]["name"], "my notes-2.txt");
        // A cross-site page cannot push files in.
        let resp = client
            .post(format!("{}/api/v1/chat/{id}/upload?name=x.txt", srv.url))
            .header("Origin", "http://evil.example")
            .body(b"x".to_vec())
            .send()
            .unwrap();
        assert_eq!(resp.status().as_u16(), 403);

        // The upload is served back, under its own route only.
        let resp = client
            .get(format!(
                "{}/api/v1/chat/{id}/attachments/my%20notes.txt",
                srv.url
            ))
            .send()
            .unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(resp.text().unwrap(), "remember the milk");
        let resp = client
            .get(format!(
                "{}/api/v1/chat/{id}/artifacts/my%20notes.txt",
                srv.url
            ))
            .send()
            .unwrap();
        assert_eq!(resp.status().as_u16(), 404);
        let resp = client
            .get(format!(
                "{}/api/v1/chat/{id}/attachments/missing.txt",
                srv.url
            ))
            .send()
            .unwrap();
        assert_eq!(resp.status().as_u16(), 404);
        let missing = resp.text().unwrap();
        assert!(
            missing.contains("missing.txt is not a file in this session's attachments folder."),
            "{missing}"
        );

        // The message names the uploads; unknown names and bad shapes are refused.
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/message"),
            json!({"text": "read", "attachments": "my notes.txt"}),
        );
        assert_eq!(code, 400);
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/message"),
            json!({"text": "read", "attachments": ["nope.txt"]}),
        );
        assert_eq!(code, 400);
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/message"),
            json!({"attachments": ["my notes.txt", "my notes-2.txt"]}),
        );
        assert_eq!(code, 200, "{raw}");
        let shown = wait_status(&h, &id, &["idle"]);
        let msgs = shown["messages"].as_array().unwrap();
        let user = msgs.iter().rev().find(|m| m["role"] == "user").unwrap();
        assert_eq!(user["content"], "Look at the attached files.");
        assert_eq!(user["extra"]["attachments"][0]["name"], "my notes.txt");
        assert_eq!(user["extra"]["attachments"][1]["name"], "my notes-2.txt");

        // The model changes for the next turn; a bad id is refused.
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/model"),
            json!({"model": "bad model"}),
        );
        assert_eq!(code, 400);
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/model"),
            json!({"model": "fake-2"}),
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["conversation"]["model"], "fake-2");
        // So does the reasoning effort; a word outside the list is refused.
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/reasoning"),
            json!({"reasoning": "extreme"}),
        );
        assert_eq!(code, 400);
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/reasoning"),
            json!({"reasoning": "high"}),
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["conversation"]["reasoning"], "high");
        // Lockdown (sandbox) mode flips the same way and shows live.
        assert_eq!(body["conversation"]["lockdown"], false);
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/lockdown"),
            json!({"on": true}),
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["conversation"]["lockdown"], true);
        assert_eq!(body["conversation"]["live"]["lockdown"], true);
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/lockdown"),
            json!({"on": false}),
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["conversation"]["lockdown"], false);
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/lockdown"),
            json!({"on": "maybe"}),
        );
        assert_eq!(code, 400);
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/archive"),
            Value::Null,
        );
        assert_eq!(code, 200);
        std::thread::sleep(Duration::from_millis(100));
    }

    /// The owner finishes a conversation from the hub: it reads closed with
    /// the owner's line in the transcript, stays in the open list, and the
    /// next message reopens it. The first message may name the effort.
    #[test]
    fn close_finishes_a_conversation_and_a_message_reopens_it() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(&ts, json!([{"content": "ok"}, {"content": "again"}]));
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "hi", "reasoning": "low", "lockdown": true}),
        );
        assert_eq!(code, 201, "{raw}");
        assert_eq!(body["conversation"]["reasoning"], "low");
        assert_eq!(
            body["conversation"]["lockdown"], true,
            "the first message may start the conversation in lockdown"
        );
        assert_eq!(body["conversation"]["live"]["lockdown"], true);
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        wait_status(&h, &id, &["idle"]);
        let (code, body, raw) = call(&h, "POST", &format!("/api/v1/chat/{id}/close"), Value::Null);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["conversation"]["status"], "closed");
        assert_eq!(body["conversation"]["live"]["status"], "closed");
        let shown = wait_status(&h, &id, &["closed"]);
        let msgs = shown["messages"].as_array().unwrap();
        let last = msgs.last().unwrap();
        assert_eq!(last["role"], "note");
        assert_eq!(last["extra"]["closed"], "owner");
        let (code, body, _) = call(&h, "GET", "/api/v1/chat", Value::Null);
        assert_eq!(code, 200);
        assert_eq!(body["conversations"].as_array().unwrap().len(), 1);
        // Closing again changes nothing; a message reopens.
        let (code, _, _) = call(&h, "POST", &format!("/api/v1/chat/{id}/close"), Value::Null);
        assert_eq!(code, 200);
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/message"),
            json!({"text": "one more"}),
        );
        assert_eq!(code, 200, "{raw}");
        let shown = wait_status(&h, &id, &["idle"]);
        assert_eq!(shown["conversation"]["status"], "idle");
        let msgs = shown["messages"].as_array().unwrap();
        assert_eq!(msgs.last().unwrap()["content"], "again");
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/archive"),
            Value::Null,
        );
        assert_eq!(code, 200);
        std::thread::sleep(Duration::from_millis(100));
    }

    /// `POST /chat/ID/restart` ends the session in memory and the next
    /// message reloads the conversation from its saved transcript, which
    /// the harness repairs on the way in: a transcript carrying a tool
    /// call whose arguments the gateway cut mid-stream (what used to stick
    /// a conversation on `Invalid JSON format in tool call arguments`)
    /// goes back to the provider with `{}` for it, and the turn succeeds.
    #[test]
    fn restart_reloads_a_conversation_from_its_transcript_repaired() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(&ts, json!([{"content": "ok"}, {"content": "again"}]));
        let (code, body, raw) = call(&h, "POST", "/api/v1/chat", json!({"text": "hi"}));
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        let shown = wait_status(&h, &id, &["idle"]);
        let session = shown["session_id"].as_str().unwrap().to_string();
        assert!(!session.is_empty());
        // Let the worker stand down before the restart.
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/restart"),
            Value::Null,
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["conversation"]["status"], "idle");
        assert_eq!(body["conversation"]["live"]["status"], "idle");
        assert_eq!(
            body["conversation"]["session_id"], session,
            "the row keeps the session whose transcript the next message loads"
        );
        let shown = wait_status(&h, &id, &["idle"]);
        let msgs = shown["messages"].as_array().unwrap();
        let note = msgs.last().unwrap();
        assert_eq!(note["role"], "note");
        assert_eq!(note["extra"]["restarted"], "owner");
        assert_eq!(note["extra"]["repaired"], 0);
        assert!(
            note["content"]
                .as_str()
                .unwrap()
                .starts_with("The session was restarted from the transcript."),
            "{note}"
        );
        // The session's memory is what its trajectory holds; the stuck
        // conversation's last message was a cut `edit` call with the
        // result the old harness gave it.
        let path = std::path::Path::new(&ts.home)
            .join("harness")
            .join(format!("{session}.json"));
        let mut traj: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let cut = r#"{"path": "AGENTS.md", "replace": "  with the GitHub noreply address.\n\n## Rollback Planning""#;
        let messages = traj["messages"].as_array_mut().unwrap();
        messages.push(json!({"role": "assistant", "tool_calls": [{"id": "toolu_01D9XWUQtuVBTWixzvum3zYd", "name": "edit", "arguments": cut}]}));
        messages.push(json!({"role": "tool", "content": "edit: arguments are not JSON: EOF while parsing an object at line 1 column 93", "tool_call_id": "toolu_01D9XWUQtuVBTWixzvum3zYd", "name": "edit"}));
        std::fs::write(&path, serde_json::to_vec(&traj).unwrap()).unwrap();
        // Restarting with nothing open in memory counts what the load
        // will repair.
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/restart"),
            Value::Null,
        );
        assert_eq!(code, 200, "{raw}");
        let shown = wait_status(&h, &id, &["idle"]);
        let note = shown["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        assert_eq!(note["extra"]["repaired"], 1);
        assert!(
            note["content"]
                .as_str()
                .unwrap()
                .ends_with("; it repairs 1 tool call whose arguments are not JSON."),
            "{note}"
        );
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/message"),
            json!({"text": "land it"}),
        );
        assert_eq!(code, 200, "{raw}");
        let shown = wait_status(&h, &id, &["idle"]);
        let new_session = shown["session_id"].as_str().unwrap().to_string();
        assert_ne!(new_session, session, "a new session was opened");
        let msgs = shown["messages"].as_array().unwrap();
        assert_eq!(msgs.last().unwrap()["role"], "assistant");
        assert_eq!(
            msgs.last().unwrap()["content"],
            "ok",
            "the turn succeeded (the fake's script starts over in the new session)"
        );
        let steps = shown["steps"].as_array().unwrap();
        assert!(
            steps.iter().any(|st| st["kind"] == "note"
                && st["content"].as_str().unwrap_or("").starts_with(
                    "repaired 1 carried-over tool call whose arguments were not JSON (edit toolu_01D9XWUQtuVBTWixzvum3zYd)"
                )),
            "{steps:?}"
        );
        // What the provider got is what the new session's trajectory holds:
        // the cut call with `{}`, nothing that is not JSON.
        let traj: Value = serde_json::from_slice(
            &std::fs::read(
                std::path::Path::new(&ts.home)
                    .join("harness")
                    .join(format!("{new_session}.json")),
            )
            .unwrap(),
        )
        .unwrap();
        let mut seen_cut = false;
        for m in traj["messages"].as_array().unwrap() {
            for c in m["tool_calls"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                let args = c["arguments"].as_str().unwrap_or("");
                assert!(
                    serde_json::from_str::<Value>(args).is_ok(),
                    "arguments sent back are JSON: {c}"
                );
                if c["id"] == "toolu_01D9XWUQtuVBTWixzvum3zYd" {
                    seen_cut = true;
                    assert_eq!(args, "{}");
                }
            }
        }
        assert!(seen_cut, "the cut call was carried over");
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/archive"),
            Value::Null,
        );
        assert_eq!(code, 200);
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/restart"),
            Value::Null,
        );
        assert_eq!(
            code, 409,
            "an archived conversation has nothing to restart: {raw}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    /// `POST /chat` with `parent` starts a sub-conversation in the parent's
    /// workspace; the parent's page lists it under `children` and the
    /// child's names its `parent_title`; the child's reply reaches the
    /// parent as a report note; the list carries `parent` on every row.
    #[test]
    fn a_sub_conversation_is_started_shown_and_reports_over_http() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(
            &ts,
            json!([{"content": "First."}, {"content": "Second."}, {"content": "Third."}]),
        );
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "plan the release", "title": "Release"}),
        );
        assert_eq!(code, 201, "{raw}");
        let pid = body["conversation"]["id"].as_str().unwrap().to_string();
        assert_eq!(body["conversation"]["parent"], "");
        let parent = wait_status(&h, &pid, &["idle"]);
        let cwd = parent["conversation"]["cwd"].as_str().unwrap().to_string();
        assert!(!cwd.is_empty());
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "check the changelog", "title": "Changelog", "parent": pid}),
        );
        assert_eq!(code, 201, "{raw}");
        let cid = body["conversation"]["id"].as_str().unwrap().to_string();
        assert_eq!(body["conversation"]["parent"], pid);
        assert_eq!(body["conversation"]["cwd"], cwd);
        let (code, _, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "x", "parent": "chat-missing"}),
        );
        assert_eq!(code, 409, "{raw}");
        assert!(raw.contains("no such session"), "{raw}");
        let child = wait_status(&h, &cid, &["idle"]);
        assert_eq!(child["parent_title"], "Release");
        assert_eq!(child["children"].as_array().unwrap().len(), 0);
        // The child's reply is a report in the parent, which ran on it.
        let mut parent = JsonMap::new();
        for _ in 0..400 {
            parent = wait_status(&h, &pid, &["idle"]);
            let got = parent["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["extra"]["report"]["child"] == cid);
            if got {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let msgs = parent["messages"].as_array().unwrap();
        let report = msgs
            .iter()
            .find(|m| m["extra"]["report"]["child"] == cid)
            .unwrap_or_else(|| panic!("no report: {msgs:#?}"));
        assert_eq!(report["role"], "note");
        assert_eq!(report["content"], "First.");
        assert_eq!(report["extra"]["report"]["kind"], "replied");
        assert_eq!(report["extra"]["report"]["title"], "Changelog");
        assert!(
            msgs.iter()
                .any(|m| m["extra"]["child"] == cid && m["role"] == "note"),
            "the parent notes the start: {msgs:#?}"
        );
        let children = parent["children"].as_array().unwrap();
        assert_eq!(children.len(), 1);
        assert_eq!(children[0]["id"], cid);
        assert_eq!(children[0]["title"], "Changelog");
        assert!(children[0]["live"]["status"].is_string());
        assert_eq!(parent["parent_title"], "");
        let (code, body, _) = call(&h, "GET", "/api/v1/chat", Value::Null);
        assert_eq!(code, 200);
        let rows = body["conversations"].as_array().unwrap();
        let row = rows.iter().find(|r| r["id"] == cid).unwrap();
        assert_eq!(row["parent"], pid);
        std::thread::sleep(Duration::from_millis(100));
    }

    /// `POST /chat` with `split_from` starts a session of its own that
    /// carries the source's conversation: it stands at the top level, its
    /// page opens with the split note, the source's page says a session
    /// was split off it and lists no sub-session, and `upto` names the
    /// last message carried.
    #[test]
    fn a_split_session_is_started_at_the_top_level_and_shows_its_split_note_first() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (mut h, _script) = fake_handler(
            &ts,
            json!([{"content": "First."}, {"content": "Second."}, {"content": "Third."}]),
        );
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "plan the release", "title": "Release"}),
        );
        assert_eq!(code, 201, "{raw}");
        let sid = body["conversation"]["id"].as_str().unwrap().to_string();
        let source = wait_status(&h, &sid, &["idle"]);
        let newest = source["messages"].as_array().unwrap().last().unwrap()["n"]
            .as_i64()
            .unwrap();
        // The hub's default project is not put in the place of the
        // source's: the source of this one has none, and a hub that stands
        // in a project (one that is not even registered here) changes
        // nothing about that.
        h.project = "nowhere".to_string();
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({
                "split_from": sid,
                "text": "and the changelog",
                "title": "Changelog",
                "mode": "work",
                "model": "another-model",
                "lockdown": true,
            }),
        );
        assert_eq!(code, 201, "{raw}");
        let nid = body["conversation"]["id"].as_str().unwrap().to_string();
        assert_ne!(nid, sid);
        assert_eq!(body["conversation"]["parent"], "");
        assert_eq!(body["conversation"]["title"], "Changelog");
        assert_eq!(body["conversation"]["created_by"], hive_store::HUMAN_AGENT);
        assert_eq!(
            body["conversation"]["project"],
            source["conversation"]["project"]
        );
        assert_eq!(
            body["conversation"]["mode"], source["conversation"]["mode"],
            "the kind is the source's, whatever the request names"
        );
        assert_eq!(body["conversation"]["lockdown"], false);
        let new = wait_status(&h, &nid, &["idle"]);
        assert_ne!(
            new["conversation"]["cwd"], source["conversation"]["cwd"],
            "a workspace of its own"
        );
        assert_eq!(new["parent_title"], "");
        let rows = new["messages"].as_array().unwrap();
        assert_eq!(rows[0]["role"], "note", "{rows:?}");
        assert_eq!(rows[0]["content"], "Split from: Release");
        assert_eq!(
            rows[0]["extra"],
            json!({"split_from": sid, "title": "Release", "upto": newest, "messages": 2})
        );
        assert_eq!(rows[1]["role"], "user");
        assert_eq!(rows[1]["content"], "and the changelog");
        let source = wait_status(&h, &sid, &["idle"]);
        assert_eq!(source["children"].as_array().unwrap().len(), 0);
        let last = source["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        assert_eq!(last["role"], "note");
        assert_eq!(last["content"], "Split off a new session: Changelog");
        assert_eq!(last["extra"], json!({"split": nid, "title": "Changelog"}));

        // `upto` names the last message carried.
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"split_from": sid, "upto": 1, "text": "only the plan"}),
        );
        assert_eq!(code, 201, "{raw}");
        let eid = body["conversation"]["id"].as_str().unwrap().to_string();
        let early = wait_status(&h, &eid, &["idle"]);
        let first = &early["messages"].as_array().unwrap()[0];
        assert_eq!(first["extra"]["upto"], 1);
        assert_eq!(first["extra"]["messages"], 1);
        std::thread::sleep(Duration::from_millis(100));
    }

    /// What `POST /chat` refuses of a split: one that is a sub-session
    /// too, a message that is not in the source, an `upto` that is no
    /// number, a source that does not exist. Nothing is started.
    #[test]
    fn a_split_with_a_parent_or_a_message_that_is_not_there_is_refused() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(&ts, json!([{"content": "First."}]));
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "plan the release", "title": "Release"}),
        );
        assert_eq!(code, 201, "{raw}");
        let sid = body["conversation"]["id"].as_str().unwrap().to_string();
        wait_status(&h, &sid, &["idle"]);
        let count = |h: &Handler| {
            let (_, body, _) = call(h, "GET", "/api/v1/chat", Value::Null);
            body["conversations"].as_array().unwrap().len()
        };
        let before = count(&h);

        let (code, _, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"split_from": sid, "parent": sid, "text": "x"}),
        );
        assert_eq!(code, 400, "{raw}");
        assert!(
            raw.contains("A split session is not a sub-session"),
            "{raw}"
        );
        assert!(raw.contains("Send split_from alone"), "{raw}");
        let (code, _, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"split_from": sid, "upto": 99, "text": "x"}),
        );
        assert_eq!(code, 400, "{raw}");
        assert!(raw.contains("That message is not in the session"), "{raw}");
        for upto in [json!(-1), json!("2"), json!(1.5)] {
            let (code, _, raw) = call(
                &h,
                "POST",
                "/api/v1/chat",
                json!({"split_from": sid, "upto": upto, "text": "x"}),
            );
            assert_eq!(code, 400, "{upto}: {raw}");
            assert!(raw.contains("Invalid upto"), "{raw}");
        }
        let (code, _, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"split_from": "chat-missing", "text": "x"}),
        );
        assert_eq!(code, 409, "{raw}");
        assert!(raw.contains("no such session: chat-missing"), "{raw}");
        let (code, _, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"split_from": sid, "project": "nowhere", "text": "x"}),
        );
        assert_eq!(code, 409, "{raw}");
        assert!(raw.contains("no such project: nowhere"), "{raw}");
        assert_eq!(count(&h), before, "nothing was started");
        std::thread::sleep(Duration::from_millis(100));
    }

    #[test]
    fn images_post_stores_the_bytes_and_the_image_route_serves_them() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let (h, _script) = fake_handler(&ts, json!([{"content": "ok"}, {"content": "saw it"}]));
        let (code, body, raw) = call(&h, "POST", "/api/v1/chat", json!({"text": "hi"}));
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        wait_status(&h, &id, &["idle"]);
        let png = b"\x89PNG fake bytes";
        let b64 = STANDARD.encode(png);
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/message"),
            json!({"text": "see", "images": [{"mime": "image/png", "data": b64}]}),
        );
        assert_eq!(code, 200, "{raw}");
        let shown = wait_status(&h, &id, &["idle"]);
        let msgs = shown["messages"].as_array().unwrap();
        let user = msgs.iter().rev().find(|m| m["role"] == "user").unwrap();
        assert_eq!(user["content"], "see");
        assert_eq!(user["extra"]["images"][0]["name"], "image-1.png");
        assert_eq!(user["extra"]["images"][0]["mime"], "image/png");
        let n = user["n"].as_i64().unwrap();

        // The image route serves the stored bytes with the stored mime.
        let srv = crate::test_helpers_http::server(h.clone());
        let client = crate::test_helpers::client();
        let resp = client
            .get(format!("{}/api/v1/chat/{id}/image/{n}/0", srv.url))
            .send()
            .unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(resp.headers()["content-type"], "image/png");
        let got = resp.bytes().unwrap();
        assert_eq!(got.as_ref(), png);
        for (path, want) in [
            (format!("/api/v1/chat/{id}/image/{n}/1"), 404),
            (format!("/api/v1/chat/{id}/image/9999/0"), 404),
            (format!("/api/v1/chat/{id}/image/x/0"), 404),
            // a missing conversation answers like the rest of the chat
            // surface: 409 with "no such session".
            ("/api/v1/chat/missing/image/1/0".to_string(), 409),
        ] {
            let resp = client.get(format!("{}{path}", srv.url)).send().unwrap();
            assert_eq!(resp.status().as_u16(), want, "{path}");
        }

        // Bad shapes are refused before anything is stored.
        for body in [
            json!({"text": "x", "images": "one.png"}),
            json!({"text": "x", "images": [{"mime": "image/bmp", "data": b64}]}),
            json!({"text": "x", "images": [{"mime": "image/png", "data": "nope!!!"}]}),
            json!({"text": "x", "images": [{"mime": "image/png", "data": STANDARD.encode(vec![0u8; hive_harness::conversation::IMAGE_LIMIT + 1])}]}),
        ] {
            let (code, _, _) = call(&h, "POST", &format!("/api/v1/chat/{id}/message"), body);
            assert_eq!(code, 400);
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    #[test]
    fn a_project_conversation_reports_its_branch_and_attach_validates() {
        let _env = hive_testutil::env_lock();
        let _nosys = hive_testutil::setenv("GIT_CONFIG_NOSYSTEM", "1");
        let _noglobal = hive_testutil::setenv("GIT_CONFIG_GLOBAL", "/dev/null");
        let ts = additions_store(false);
        additions_project(&ts, "demo");
        let path = std::path::Path::new(&ts.home).join("demo");
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec!["config", "user.email", "t@example.com"],
            vec!["config", "user.name", "t"],
        ] {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(&path)
                .args(&args)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        }
        std::fs::write(path.join("README.md"), "hello\n").unwrap();
        for args in [vec!["add", "."], vec!["commit", "-q", "-m", "first"]] {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(&path)
                .args(&args)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        }
        ts.conn()
            .unwrap()
            .execute(
                "UPDATE projects SET default_branch = 'main' WHERE slug = 'demo'",
                [],
            )
            .unwrap();
        let (h, _script) = fake_handler(
            &ts,
            json!([
                {"command": "printf 'more\\n' >> README.md && git add README.md && git -c user.email=a@b.c -c user.name=a commit -q -m 'chat change' && echo done"},
                {"content": "Committed."}
            ]),
        );
        let (code, _, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "x", "project": "nope"}),
        );
        assert_eq!(code, 409, "unknown project: {raw}");
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "add a line", "project": "demo"}),
        );
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        let shown = wait_status(&h, &id, &["idle"]);
        assert_eq!(shown["conversation"]["project"], "demo");
        assert_eq!(shown["conversation"]["branch"], format!("hive/chat-{id}"));
        assert_eq!(shown["changes"]["commits"], 1, "{}", shown["changes"]);
        assert!(
            shown["changes"]["stat"]
                .as_str()
                .unwrap()
                .contains("README.md")
        );
        // A commit main lacks: the conversation waits to land, on its page
        // and in the list alike.
        assert_eq!(
            shown["conversation"]["waiting_to_land"], true,
            "{}",
            shown["conversation"]
        );
        let (code, list, raw) = call(&h, "GET", "/api/v1/chat", Value::Null);
        assert_eq!(code, 200, "{raw}");
        let listed = list["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id.as_str())
            .expect("listed");
        assert_eq!(listed["waiting_to_land"], true, "{raw}");
        assert!(listed["pr"].is_null(), "no pull request yet: {raw}");
        // The daemon proposes the branch as a pull request and the reviewer
        // hands it to the owner: the page reads both from `pr`, found by
        // the conversation's id or its branch.
        let worktree = shown["conversation"]["cwd"].as_str().unwrap().to_string();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&worktree)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let pushed = git(&["rev-parse", "HEAD"]);
        hive_bus::emit(
            &ts.store,
            "daemon",
            "land.pr",
            "demo",
            format!(
                r#"{{"project":"demo","kind":"proposed","conversation":"{id}","number":4,"url":"https://github.com/o/r/pull/4","head":"hive/chat-{id}","base":"main","title":"Chat: add a line","opened":true,"to":"{pushed}"}}"#
            ),
        )
        .unwrap();
        hive_bus::emit(
            &ts.store,
            "daemon",
            "review.owner",
            "demo",
            r#"{"project":"demo","number":4,"url":"https://github.com/o/r/pull/4","reasons":["no tests"],"note":"the change has no test"}"#,
        )
        .unwrap();
        let (code, list, raw) = call(&h, "GET", "/api/v1/chat", Value::Null);
        assert_eq!(code, 200, "{raw}");
        let listed = list["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id.as_str())
            .expect("listed");
        assert_eq!(listed["pr"]["number"], 4, "{raw}");
        assert_eq!(listed["pr"]["state"], "needs_owner");
        assert_eq!(listed["pr"]["reasons"][0], "no tests");
        assert_eq!(listed["pr"]["can_merge"], true);
        assert_eq!(
            listed["pr"]["behind"], false,
            "the branch stands at the commit handed over: {raw}"
        );
        let (code, shown, raw) = call(&h, "GET", &format!("/api/v1/chat/{id}"), Value::Null);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            shown["conversation"]["pr"]["url"],
            "https://github.com/o/r/pull/4"
        );
        assert_eq!(
            shown["conversation"]["pr"]["note"],
            "the change has no test"
        );
        assert_eq!(shown["conversation"]["pr"]["behind"], false, "{raw}");
        // The owner asks for more and the agent commits it: the branch is
        // past the commit the reviewer handed over, so the pull request is
        // behind it until the daemon pushes - in the list and on the page.
        std::fs::write(std::path::Path::new(&worktree).join("MORE.md"), "more\n").unwrap();
        git(&["add", "MORE.md"]);
        git(&[
            "-c",
            "user.email=a@b.c",
            "-c",
            "user.name=a",
            "commit",
            "-q",
            "-m",
            "what the owner asked for next",
        ]);
        let (code, list, raw) = call(&h, "GET", "/api/v1/chat", Value::Null);
        assert_eq!(code, 200, "{raw}");
        let listed = list["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id.as_str())
            .expect("listed");
        assert_eq!(listed["pr"]["state"], "needs_owner", "{raw}");
        assert_eq!(listed["pr"]["behind"], true, "{raw}");
        let (code, shown, raw) = call(&h, "GET", &format!("/api/v1/chat/{id}"), Value::Null);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(shown["conversation"]["pr"]["behind"], true, "{raw}");
        // The push of that commit is held (the forge refused it): nothing
        // is on its way, so what the review said of the commit the pull
        // request has stands.
        let again = git(&["rev-parse", "HEAD"]);
        hive_bus::emit(
            &ts.store,
            "daemon",
            "land.pr-held",
            "demo",
            format!(
                r#"{{"project":"demo","conversation":"{id}","head":"hive/chat-{id}","work":"{}","note":"the push was refused"}}"#,
                hive_tasks::branch_work_key(&format!("hive/chat-{id}"), &again)
            ),
        )
        .unwrap();
        let (code, shown, raw) = call(&h, "GET", &format!("/api/v1/chat/{id}"), Value::Null);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(shown["conversation"]["pr"]["state"], "needs_owner", "{raw}");
        assert_eq!(shown["conversation"]["pr"]["behind"], false, "{raw}");
        // The daemon pushes the new commit after all: the pull request is
        // level again and waits for its review afresh.
        hive_bus::emit(
            &ts.store,
            "daemon",
            "land.pr",
            "demo",
            format!(
                r#"{{"project":"demo","kind":"proposed","conversation":"{id}","number":4,"url":"https://github.com/o/r/pull/4","head":"hive/chat-{id}","base":"main","from":"{pushed}","to":"{again}"}}"#
            ),
        )
        .unwrap();
        let (code, shown, raw) = call(&h, "GET", &format!("/api/v1/chat/{id}"), Value::Null);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(shown["conversation"]["pr"]["state"], "pr_open", "{raw}");
        assert_eq!(shown["conversation"]["pr"]["behind"], false, "{raw}");
        hive_bus::emit(
            &ts.store,
            "daemon",
            "review.owner",
            "demo",
            r#"{"project":"demo","number":4,"url":"https://github.com/o/r/pull/4","reasons":["no tests"],"note":"the change has no test"}"#,
        )
        .unwrap();
        let (code, diff, _) = call(&h, "GET", &format!("/api/v1/chat/{id}/diff"), Value::Null);
        assert_eq!(code, 200);
        assert!(diff["diff"].as_str().unwrap().contains("+more"));
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/attach"),
            json!({"project": "nope"}),
        );
        assert_eq!(code, 409, "{raw}");
        let (code, body, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/attach"),
            json!({"project": "demo"}),
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            body["attached"]["created"], false,
            "the worktree already exists"
        );
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/archive"),
            Value::Null,
        );
        assert_eq!(code, 200);
        let (code, _, raw) = call(&h, "GET", "/api/v1/chat/nope", Value::Null);
        assert_eq!(code, 404);
        assert!(
            raw.contains("No such session") && raw.contains("There is no session nope."),
            "the hub names a session the way its Sessions page does: {raw}"
        );
        let (code, _, _) = call(&h, "POST", "/api/v1/chat", json!({"text": ""}));
        assert_eq!(code, 400);
        std::thread::sleep(Duration::from_millis(100));
    }

    // The list carries the tasks the page groups conversations under: each
    // with its thread with the lead summed up and one session per step the
    // lead planned - a queued step with no agent yet, a running one with
    // its harness session. A task finished long ago is listed only on the
    // `closed=1` page; the newest change sorts first.
    #[test]
    fn the_list_groups_a_tasks_sessions_and_keeps_old_finished_tasks_for_all() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        additions_project(&ts, "one");
        let h = handler(&ts);
        let task = hive_tasks::new(&ts, "one", "Ship the spec", "the brief", 10, "human").unwrap();
        let old = hive_tasks::new(&ts, "one", "Long done", "the brief", 10, "human").unwrap();
        let conn = ts.conn().unwrap();
        conn.execute(
            "UPDATE tasks SET status='in_progress', lead='one-lead' WHERE id=?",
            [&task.id],
        )
        .unwrap();
        conn.execute(
            "UPDATE tasks SET status='done', updated_at='2026-01-01T00:00:00Z' WHERE id=?",
            [&old.id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (id, project, task_id, author, body, at) VALUES ('MSG-1', 'one', ?, 'one-lead', 'Planned 2 steps.', '2026-10-31T10:00:00Z')",
            [&task.id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO jobs (id, project, kind, title, source, status, lease_agent, created_at, branch) VALUES \
             ('job-a', 'one', 'task', 'Write the page', ?1, 'leased', 'iris', '2026-10-31T10:01:00Z', ''), \
             ('job-b', 'one', 'task', 'Add the test', ?1 || ':ui', 'queued', '', '2026-10-31T10:02:00Z', ''), \
             ('job-c', 'one', 'task', 'Wire it up', ?1 || ':api', 'done', 'iris', '2026-10-31T10:03:00Z', 'hive/iris/job-c')",
            [format!("task:{}", task.id)],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO harness_sessions (id, job_id, agent, project, status, steps, cost, started_at, updated_at) VALUES \
             ('run-a', 'job-a', 'iris', 'one', 'running', 12, 0.25, '2026-10-31T10:05:00Z', '2026-10-31T10:09:00Z')",
            [],
        )
        .unwrap();
        drop(conn);

        let (code, body, raw) = call(&h, "GET", "/api/v1/chat", Value::Null);
        assert_eq!(code, 200, "{raw}");
        let tasks = body["tasks"].as_array().unwrap();
        assert_eq!(tasks.len(), 1, "the old finished task stays out: {raw}");
        let g = &tasks[0];
        assert_eq!(g["id"], task.id);
        assert_eq!(g["lead"], "one-lead");
        assert_eq!(g["messages"], 1);
        assert_eq!(g["last_author"], "one-lead");
        assert_eq!(g["needs_you"], false);
        assert_eq!(
            g["last_at"], "2026-10-31T10:09:00Z",
            "the newest change of any session"
        );
        let sessions = g["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 3);
        assert_eq!(sessions[0]["job"], "job-a");
        assert_eq!(sessions[0]["session"], "run-a");
        assert_eq!(sessions[0]["agent"], "iris");
        assert_eq!(sessions[0]["status"], "running");
        assert_eq!(sessions[0]["job_status"], "leased");
        assert_eq!(sessions[0]["steps"], 12);
        assert_eq!(sessions[1]["job"], "job-b");
        assert_eq!(sessions[1]["title"], "Add the test");
        assert_eq!(sessions[1]["session"], "");
        assert_eq!(sessions[1]["job_status"], "queued");
        assert_eq!(sessions[1]["branch"], "");
        // A done step keeps its branch until the landing clears it: the
        // page lists the step, and the task, as waiting to land.
        assert_eq!(sessions[2]["job"], "job-c");
        assert_eq!(sessions[2]["job_status"], "done");
        assert_eq!(sessions[2]["branch"], "hive/iris/job-c");
        assert!(g["pr"].is_null(), "no pull request yet: {raw}");

        // The task's pull request, once opened, comes with the group.
        hive_bus::emit(
            &ts.store,
            "daemon",
            "land.pr",
            "one",
            format!(
                r#"{{"project":"one","kind":"task","task":"{}","number":5,"url":"https://github.com/o/r/pull/5","head":"hive/task/{}","base":"main","opened":true}}"#,
                task.id, task.id
            ),
        )
        .unwrap();
        hive_bus::emit(
            &ts.store,
            "daemon",
            "review.queued",
            "one",
            r#"{"project":"one","number":5,"url":"https://github.com/o/r/pull/5","job":"JOB-rev","kind":"task","reasons":[]}"#,
        )
        .unwrap();
        let (code, body, raw) = call(&h, "GET", "/api/v1/chat", Value::Null);
        assert_eq!(code, 200, "{raw}");
        let g = &body["tasks"].as_array().unwrap()[0];
        assert_eq!(g["pr"]["number"], 5, "{raw}");
        assert_eq!(g["pr"]["state"], "in_review");

        // TASK-206: the old finished task comes with the "Show older"
        // page of closed sessions, beside the ones of its stretch of time.
        let (code, body, raw) = call(&h, "GET", "/api/v1/chat?closed=1", Value::Null);
        assert_eq!(code, 200, "{raw}");
        let ids: Vec<&str> = body["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec![old.id.as_str()]);
        assert_eq!(body["has_more"], false);
    }

    /// TASK-206: the Sessions list keeps every open session and the week's
    /// closed ones and counts every closed one; `closed=1` pages start a
    /// week back and walk through every older closed session once, and the
    /// archived page lists the archived.
    #[test]
    fn the_list_pages_closed_sessions_back_and_keeps_open_ones() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        additions_project(&ts, "one");
        let h = handler(&ts);
        // The store's clock is 2026-09-06T12:00:00Z: a week back is 08-30.
        let mk = |id: &str, status: &str, at: &str| {
            ts.chat_create(&hive_store::Conversation {
                id: id.into(),
                title: id.into(),
                status: status.into(),
                last_at: at.into(),
                updated_at: at.into(),
                created_at: at.into(),
                ..hive_store::Conversation::default()
            })
            .unwrap();
        };
        mk("chat-open-old", "idle", "2026-01-01T00:00:00Z");
        mk("chat-new-closed", "closed", "2026-09-05T00:00:00Z");
        for n in 0..120 {
            mk(
                &format!("chat-c{n:03}"),
                "closed",
                &format!("2026-08-{:02}T{:02}:00:00Z", 1 + n / 24, n % 24),
            );
        }
        mk("chat-arch", "archived", "2026-08-01T00:00:00Z");

        let (code, body, raw) = call(&h, "GET", "/api/v1/chat", Value::Null);
        assert_eq!(code, 200, "{raw}");
        let ids: Vec<&str> = body["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["chat-new-closed", "chat-open-old"]);
        assert_eq!(body["done_total"], 121);

        let mut seen = Vec::new();
        let mut path = "/api/v1/chat?closed=1".to_string();
        loop {
            let (code, body, raw) = call(&h, "GET", &path, Value::Null);
            assert_eq!(code, 200, "{raw}");
            let page = body["conversations"].as_array().unwrap();
            assert!(page.len() <= 50);
            seen.extend(page.iter().map(|c| c["id"].as_str().unwrap().to_string()));
            if body["has_more"] != true {
                break;
            }
            path = format!(
                "/api/v1/chat?closed=1&before={}",
                body["next_before"].as_str().unwrap()
            );
        }
        // The pages start a week back, under what the list holds.
        assert_eq!(seen.len(), 120);
        assert_eq!(seen[0], "chat-c119");
        assert!(!seen.contains(&"chat-new-closed".to_string()));
        assert_eq!(seen.last().unwrap(), "chat-c000");
        let unique: std::collections::BTreeSet<_> = seen.iter().collect();
        assert_eq!(unique.len(), 120, "every closed session once");

        let (_, body, _) = call(&h, "GET", "/api/v1/chat?archived=1", Value::Null);
        let ids: Vec<&str> = body["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["chat-arch"]);
        let (code, _, _) = call(&h, "GET", "/api/v1/chat?closed=1&limit=x", Value::Null);
        assert_eq!(code, 400);
    }

    // A pull request that could not be opened: a hold the runner tries
    // again (`tries`, a fault on the way to the forge) leaves the task to
    // the runner; a hold without (a conflict, "this one is for you") stands
    // until the work changes and nobody is woken to change it, so the task
    // waits on the owner - the lifecycle view's rule (TASK-153).
    #[test]
    fn the_list_says_a_pull_request_held_for_a_conflict_is_the_owners_turn() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        additions_project(&ts, "one");
        let h = handler(&ts);
        let task = hive_tasks::new(&ts, "one", "Ship the spec", "the brief", 10, "human").unwrap();
        let conn = ts.conn().unwrap();
        conn.execute(
            "UPDATE tasks SET status='in_progress', lead='one-lead' WHERE id=?",
            [&task.id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO jobs (id, project, kind, title, source, status, lease_agent, created_at, branch) VALUES \
             ('job-c', 'one', 'task', 'Wire it up', ?1, 'done', 'iris', '2026-10-31T10:03:00Z', 'hive/iris/job-c')",
            [format!("task:{}", task.id)],
        )
        .unwrap();
        drop(conn);
        let group = || {
            let (code, body, raw) = call(&h, "GET", "/api/v1/chat", Value::Null);
            assert_eq!(code, 200, "{raw}");
            body["tasks"].as_array().unwrap()[0].clone()
        };
        let g = group();
        assert!(g["hold"].is_null(), "{g}");
        assert_eq!(g["owner_turn"], false);

        let hold = |detail: Value| {
            hive_bus::emit(
                &ts.store,
                "daemon",
                "land.pr-held",
                "one",
                detail.to_string(),
            )
            .unwrap();
            group()
        };
        let g = hold(
            json!({"project": "one", "task": task.id, "note": "gh: could not resolve host", "tries": 2}),
        );
        assert_eq!(g["hold"]["state"], "held", "{g}");
        assert_eq!(g["owner_turn"], false);
        let g = hold(
            json!({"project": "one", "task": task.id, "note": "does not merge cleanly; this one is for you"}),
        );
        assert_eq!(g["hold"]["state"], "held_for_owner", "{g}");
        assert_eq!(
            g["hold"]["note"],
            "does not merge cleanly; this one is for you"
        );
        assert_eq!(g["owner_turn"], true);
        // The lifecycle view says the same.
        let l = hive_tasks::lifecycle_for(&ts.store, &task.id).unwrap();
        assert_eq!(l.waits_on, hive_tasks::WaitsOn::Owner, "{l:?}");

        // Once the step's branch is delivered the hold is old news.
        ts.conn()
            .unwrap()
            .execute("UPDATE jobs SET branch = '' WHERE id = 'job-c'", [])
            .unwrap();
        let g = group();
        assert!(g["hold"].is_null(), "{g}");
        assert_eq!(g["owner_turn"], false);
    }

    // A merged task stands in `review` while Hive checks it. Every view says
    // whose turn that is: Hive's, until the check ends without a verdict.
    #[test]
    fn a_merged_task_hive_is_checking_is_not_the_owners_turn() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        additions_project(&ts, "one");
        let h = handler(&ts);
        let task = hive_tasks::new(&ts, "one", "Ship the spec", "the brief", 10, "human").unwrap();
        for (action, detail) in [
            (
                "land.pr",
                json!({"project": "one", "task": task.id, "number": 7, "url": "https://x/7"}),
            ),
            (
                "land.merged",
                json!({"project": "one", "task": task.id, "number": 7, "sha": "abc"}),
            ),
        ] {
            hive_bus::emit(&ts.store, "daemon", action, "one", detail).unwrap();
        }
        hive_tasks::outcomes::after_merge(&ts.store, &task.id, "daemon").unwrap();
        let group = || call(&h, "GET", "/api/v1/chat", Value::Null).1["tasks"][0].clone();
        let list = || call(&h, "GET", "/api/v1/tasks?project=one", Value::Null).1;
        let detail = || {
            call(
                &h,
                "GET",
                &format!("/api/v1/tasks/{}", task.id),
                Value::Null,
            )
            .1["task"]
                .clone()
        };
        let g = group();
        assert_eq!(g["status"], "review", "{g}");
        assert_eq!(g["needs_you"], false, "{g}");
        assert_eq!(g["owner_turn"], false, "{g}");
        assert_eq!(g["checking"], true, "{g}");
        let l = list();
        assert_eq!(l["tasks"][0]["checking"], true, "{l:?}");
        assert_eq!(l["counts"]["review"], 1, "{l:?}");
        assert_eq!(l["checking"], 1, "{l:?}");
        assert_eq!(detail()["checking"], true);

        for phase in ["blocked", "partial"] {
            ts.conn()
                .unwrap()
                .execute("UPDATE task_outcomes SET phase = ?", [phase])
                .unwrap();
            let g = group();
            assert_eq!(g["needs_you"], true, "{phase}: {g}");
            assert_eq!(g["owner_turn"], true, "{phase}: {g}");
            assert_eq!(g["checking"], false, "{phase}: {g}");
            let l = list();
            assert_eq!(l["tasks"][0]["checking"], false, "{phase}: {l:?}");
            assert_eq!(l["checking"], 0, "{phase}: {l:?}");
            assert_eq!(detail()["checking"], false, "{phase}");
        }
    }

    // TASK-158 was done and its work on main, yet its list entry said
    // "Merge conflict" for days: a rebase step finished with its branch
    // still set (merged by hand, never by a landing), so the step read as
    // waiting and the old "No commits between" hold as the owner's turn. A
    // finished task waits on no hold (TASK-202).
    #[test]
    fn a_done_task_with_a_landed_step_still_naming_its_branch_shows_no_hold() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        additions_project(&ts, "one");
        let h = handler(&ts);
        let task = hive_tasks::new(&ts, "one", "Ship the spec", "the brief", 10, "human").unwrap();
        let conn = ts.conn().unwrap();
        conn.execute(
            "UPDATE tasks SET status='done', lead='one-lead' WHERE id=?",
            [&task.id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO jobs (id, project, kind, title, source, status, lease_agent, created_at, branch) VALUES \
             ('job-r', 'one', 'task', 'Rebase it', ?1, 'done', 'cinder', '2026-10-31T10:03:00Z', 'hive/cinder/job-r')",
            [format!("task:{}", task.id)],
        )
        .unwrap();
        drop(conn);
        hive_bus::emit(
            &ts.store,
            "daemon",
            "land.pr-held",
            "one",
            json!({"project": "one", "task": task.id,
                "note": "nothing to open a pull request for: gh pr create failed: No commits between hive/task-TASK-186 and hive/task-TASK-158"})
            .to_string(),
        )
        .unwrap();
        let (code, body, raw) = call(&h, "GET", "/api/v1/chat", Value::Null);
        assert_eq!(code, 200, "{raw}");
        let g = &body["tasks"].as_array().unwrap()[0];
        assert_eq!(g["id"], task.id);
        assert!(g["hold"].is_null(), "{g}");
        assert_eq!(g["owner_turn"], false, "{g}");
        let d = hive_tasks::delivery_for(&ts.store, &task.id).unwrap();
        assert_ne!(d.state, hive_tasks::HELD_FOR_OWNER, "{d:?}");
        let l = hive_tasks::lifecycle_for(&ts.store, &task.id).unwrap();
        assert_ne!(l.waits_on, hive_tasks::WaitsOn::Owner, "{l:?}");
    }
}
