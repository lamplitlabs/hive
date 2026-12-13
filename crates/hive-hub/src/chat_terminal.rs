//! `/api/v1/chat/{id}/terminal`: a session's shared terminal - one live
//! shell in the session's folder that the owner types into from the
//! console and the agent types into with its `terminal` tool
//! ([`hive_harness::shell`]).
//!
//! `GET  …/terminal`         what the console can have: `{terminal: {available, open, why, cols, rows}}`
//! `POST …/terminal/open`    `{cols, rows}`: starts the shell when none runs
//! `GET  …/terminal/stream`  server-sent events: `state`, `out` (base64 bytes with their offset), `closed`
//! `POST …/terminal/input`   `{data}`: base64 of the bytes typed
//! `POST …/terminal/resize`  `{cols, rows}`
//! `POST …/terminal/close`   ends the shell and what runs in it
//!
//! A shell is this machine's, as the screen is: nothing here answers
//! through the team front. A read says so (`available: false` with the
//! reason), a write and the stream are refused. A write also carries
//! `X-Hive-Terminal: yes`, the owner's press stated in a header, as the
//! computer-use and credential routes ask for theirs.
//!
//! The stream sends what the terminal prints as it prints it. A viewer
//! that reconnects names the offset it has (`since`); one that names none,
//! or one this hub does not hold any more, gets what is kept from a clear
//! screen (`reset`). While no shell runs the stream stays open and says
//! `open: false`: the agent may start one.

use crate::additions::{addition_method, addition_not_found};
use crate::httpx::{Request, ResponseWriter};
use crate::server::{Handler, JsonMap, read_payload, write_error, write_json};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hive_harness::conversation::Manager;
use hive_harness::shell::{self, Shell, Status};
use hive_store::Conversation;
use hyper::header::{self, HeaderValue};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The header a write to the terminal carries.
pub(crate) const TERMINAL_HEADER: &str = "X-Hive-Terminal";
/// The most one `input` may type: a paste, not a file.
const INPUT_LIMIT: usize = 64 * 1024;
/// How long the stream waits for the terminal to print before it looks
/// again at who is in front, and how often it says it is still there.
const STREAM_TICK: Duration = Duration::from_millis(250);
const STREAM_PING: Duration = Duration::from_secs(15);

/// Why the team front has no terminal.
const FRONT_WHY: &str = "The terminal is a shell on the Mac that runs Hive, so it opens in the console on that Mac only, not at your team's address.";

impl Handler {
    /// The routes under `chat/{id}/terminal`; `rest` is what follows it.
    pub(crate) fn chat_terminal(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        chats: &Manager,
        id: &str,
        rest: &[String],
    ) {
        let action = match rest {
            [] => "",
            [one] => one.as_str(),
            _ => {
                addition_not_found(w);
                return;
            }
        };
        let method = match action {
            "" | "stream" => "GET",
            "open" | "input" | "resize" | "close" => "POST",
            _ => {
                addition_not_found(w);
                return;
            }
        };
        if !addition_method(w, r, vec![method.to_string()]) {
            return;
        }
        let Some(row) = self.chat_row(w, id) else {
            return;
        };
        if action.is_empty() {
            write_json(
                w,
                200,
                json!({"terminal": terminal_json(chats, &row, r.via_front)}),
            );
            return;
        }
        if r.via_front {
            write_error(
                w,
                403,
                "The terminal opens on the Mac that runs Hive".to_string(),
                FRONT_WHY.to_string(),
                "Open the console on 127.0.0.1 on that Mac.".to_string(),
            );
            return;
        }
        if action == "stream" {
            terminal_stream(w, r, chats, &row);
            return;
        }
        if r.header(TERMINAL_HEADER) != "yes" {
            write_error(
                w,
                403,
                format!("missing {TERMINAL_HEADER}: yes"),
                "An explicit confirmation header is required.".to_string(),
                "Type in the Terminal tab of the session.".to_string(),
            );
            return;
        }
        let (payload, ok) = read_payload(w, r);
        if !ok {
            return;
        }
        match action {
            "open" => {
                let Some((cols, rows)) = size_of(w, &payload) else {
                    return;
                };
                match chats.terminal_open(id, cols, rows) {
                    Ok(_) => write_json(
                        w,
                        200,
                        json!({"terminal": terminal_json(chats, &row, false)}),
                    ),
                    Err(e) => write_error(
                        w,
                        409,
                        "The shell did not start".to_string(),
                        e.to_string(),
                        "Send the session a message first if it has no folder yet; otherwise try again.".to_string(),
                    ),
                }
            }
            "close" => {
                chats.terminal_close(id);
                write_json(
                    w,
                    200,
                    json!({"terminal": terminal_json(chats, &row, false)}),
                );
            }
            "input" => {
                let Some(shell) = open_shell(w, chats, id) else {
                    return;
                };
                let bytes = match payload.get("data").and_then(Value::as_str) {
                    Some(data) => STANDARD.decode(data.trim()).ok(),
                    None => None,
                };
                let Some(bytes) = bytes.filter(|b| b.len() <= INPUT_LIMIT) else {
                    write_error(
                        w,
                        400,
                        "Invalid data".to_string(),
                        format!("data is the bytes typed, base64, at most {INPUT_LIMIT} of them."),
                        "Send what was typed as base64 in data.".to_string(),
                    );
                    return;
                };
                match shell.write(&bytes) {
                    Ok(()) => write_json(w, 200, json!({"ok": true})),
                    Err(why) => write_error(
                        w,
                        409,
                        "The terminal did not take it".to_string(),
                        why,
                        "Start a new shell in the Terminal tab.".to_string(),
                    ),
                }
            }
            "resize" => {
                let Some((cols, rows)) = size_of(w, &payload) else {
                    return;
                };
                let Some(shell) = open_shell(w, chats, id) else {
                    return;
                };
                shell.resize(cols, rows);
                write_json(w, 200, json!({"ok": true}));
            }
            _ => addition_not_found(w),
        }
    }
}

/// What the console can have of this session's terminal.
fn terminal_json(chats: &Manager, row: &Conversation, via_front: bool) -> Value {
    let refusal = if via_front {
        Some(FRONT_WHY.to_string())
    } else {
        chats.terminal_refusal(row)
    };
    let status = match (&refusal, chats.terminal(&row.id)) {
        (None, Some(shell)) => shell.status(),
        _ => Status::default(),
    };
    json!({
        "available": refusal.is_none(),
        "open": status.open,
        "why": refusal.unwrap_or_default(),
        "cols": status.cols,
        "rows": status.rows,
    })
}

/// The session's running shell; answers 409 and None when none runs.
fn open_shell(w: &mut ResponseWriter, chats: &Manager, id: &str) -> Option<Arc<Shell>> {
    let shell = chats.terminal(id);
    if shell.is_none() {
        write_error(
            w,
            409,
            "No shell is open".to_string(),
            "This session's terminal has no shell running.".to_string(),
            "Open one in the Terminal tab.".to_string(),
        );
    }
    shell
}

/// `cols` and `rows` of a body: whole numbers a terminal can be, 0 (or
/// absent) for the default. Answers 400 and None for anything else.
fn size_of(w: &mut ResponseWriter, payload: &JsonMap) -> Option<(u16, u16)> {
    let one = |key: &str| -> Option<u16> {
        match payload.get(key) {
            None | Some(Value::Null) => Some(0),
            Some(v) => v.as_u64().and_then(|n| u16::try_from(n).ok()),
        }
    };
    match (one("cols"), one("rows")) {
        (Some(cols), Some(rows)) => Some((cols, rows)),
        _ => {
            write_error(
                w,
                400,
                "Invalid size".to_string(),
                "cols and rows are whole numbers: the terminal's width and height in characters."
                    .to_string(),
                "Send the size of the terminal on the page.".to_string(),
            );
            None
        }
    }
}

/// The state event's data: where the terminal stands for a viewer.
fn state_json(status: &Status, at: u64) -> Value {
    json!({
        "open": status.open,
        "cols": status.cols,
        "rows": status.rows,
        "front": status.front,
        "hidden": status.hidden,
        "typing": if status.agent { "agent" } else { "" },
        "at": at,
    })
}

fn send(w: &mut ResponseWriter, event: &str, data: &Value) -> bool {
    let text = format!("event: {event}\ndata: {data}\n\n");
    w.write(text.as_bytes()).is_ok() && w.flush().is_ok()
}

/// Sends `bytes` starting at offset `at` as `out` events of at most
/// [`shell::CHUNK`] each; the first carries `reset` when asked.
fn send_out(w: &mut ResponseWriter, mut at: u64, bytes: &[u8], mut reset: bool) -> bool {
    for piece in bytes.chunks(shell::CHUNK) {
        let mut data = json!({"at": at, "data": STANDARD.encode(piece)});
        if reset {
            data["reset"] = json!(true);
            reset = false;
        }
        if !send(w, "out", &data) {
            return false;
        }
        at += piece.len() as u64;
    }
    true
}

/// The stream: what the session's terminal prints, as it prints it, and
/// where it stands whenever that changes, until the page goes away.
fn terminal_stream(w: &mut ResponseWriter, r: &Request, chats: &Manager, row: &Conversation) {
    let since = r.query("since");
    let mut cursor: Option<u64> = since.trim().parse().ok();
    w.header_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    w.header_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    w.header_mut().insert(
        header::HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    if w.write(b": connected\n\n").is_err() || w.flush().is_err() {
        return;
    }
    let mut said: Option<Value> = None;
    let mut pinged = Instant::now();
    // The shell this stream is following, to tell its end from none having
    // run yet.
    let mut following: Option<Arc<Shell>> = None;
    loop {
        if r.ctx.is_cancelled() {
            return;
        }
        let shell = chats.terminal(&row.id);
        if let Some(sh) = &shell {
            if following.as_ref().is_none_or(|f| !Arc::ptr_eq(f, sh)) {
                following = Some(sh.clone());
            }
            // Everything printed since the viewer's offset, then the state.
            loop {
                let chunk = sh.read_from(cursor, shell::CHUNK);
                if chunk.data.is_empty() && !chunk.reset {
                    cursor = Some(chunk.at);
                    break;
                }
                if !send_out(w, chunk.at, &chunk.data, chunk.reset) {
                    return;
                }
                cursor = Some(chunk.at + chunk.data.len() as u64);
                pinged = Instant::now();
                if chunk.data.len() < shell::CHUNK {
                    break;
                }
            }
            let state = state_json(&sh.status(), cursor.unwrap_or_default());
            if said.as_ref() != Some(&state) {
                if !send(w, "state", &state) {
                    return;
                }
                said = Some(state);
                pinged = Instant::now();
            }
            let seen = sh.version();
            if sh.at() == cursor.unwrap_or_default() {
                sh.wait_change(seen, STREAM_TICK);
            }
        } else {
            // No shell runs. One this stream followed has ended: its last
            // words first, then that it closed.
            if let Some(ended) = following.take() {
                let chunk = ended.read_from(cursor, shell::SCROLLBACK);
                if !chunk.data.is_empty() && !send_out(w, chunk.at, &chunk.data, chunk.reset) {
                    return;
                }
                cursor = Some(chunk.at + chunk.data.len() as u64);
                if !send(w, "closed", &json!({"exit": ended.status().exit})) {
                    return;
                }
            }
            // What the last shell left, for a viewer that has none of it.
            let (end, kept) = chats.terminal_rest(&row.id);
            let start = end - kept.len() as u64;
            if cursor.is_none_or(|c| c < start || c > end) {
                if !kept.is_empty() && !send_out(w, start, &kept, true) {
                    return;
                }
                cursor = Some(end);
            } else if let Some(c) = cursor.filter(|c| *c < end) {
                if !send_out(w, c, &kept[(c - start) as usize..], false) {
                    return;
                }
                cursor = Some(end);
            }
            let state = state_json(&Status::default(), cursor.unwrap_or_default());
            if said.as_ref() != Some(&state) {
                if !send(w, "state", &state) {
                    return;
                }
                said = Some(state);
                pinged = Instant::now();
            }
            std::thread::sleep(STREAM_TICK);
        }
        if pinged.elapsed() >= STREAM_PING {
            if w.write(b": ping\n\n").is_err() || w.flush().is_err() {
                return;
            }
            pinged = Instant::now();
        }
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::*;
    use crate::test_helpers_http::{additions_store, handler, json_body};
    use hive_runner::{p256, webauthn, webauthn::b64url};
    use std::io::BufRead;

    const YES: (&str, &str) = (TERMINAL_HEADER, "yes");

    /// A hub whose sessions run a scripted model.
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

    fn call(h: &Handler, method: &str, path: &str, body: Value) -> (u16, JsonMap, String) {
        call_with(h, method, path, body, &[])
    }

    fn call_with(
        h: &Handler,
        method: &str,
        path: &str,
        body: Value,
        headers: &[(&str, &str)],
    ) -> (u16, JsonMap, String) {
        let body = if body.is_null() { json!({}) } else { body };
        crate::test_helpers_http::request(h.clone(), method, path, &json_body(body), headers)
    }

    /// The session once `ready` holds for what `GET chat/ID` answers.
    fn wait_for(h: &Handler, id: &str, what: &str, ready: impl Fn(&JsonMap) -> bool) -> JsonMap {
        for _ in 0..600 {
            let (code, body, _) = call(h, "GET", &format!("/api/v1/chat/{id}"), Value::Null);
            assert_eq!(code, 200);
            if ready(&body) {
                return body;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("session {id} never got to: {what}");
    }

    fn wait_step(h: &Handler, id: &str, step: &str) -> JsonMap {
        wait_for(h, id, step, |b| {
            b["live"]["pending"]["kind"] == "step" && b["live"]["pending"]["step"] == step
        })
    }

    fn wait_idle(h: &Handler, id: &str) -> JsonMap {
        wait_for(h, id, "idle", |b| {
            b["live"]["status"] == "idle" && b["live"]["pending"].is_null()
        })
    }

    /// How each step of the owner's went, as the transcript keeps it.
    fn step_notes(shown: &JsonMap) -> Vec<(String, String)> {
        shown["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "note" && m["extra"]["step"].is_object())
            .map(|m| {
                (
                    m["extra"]["step"]["state"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                    m["content"].as_str().unwrap_or("").to_string(),
                )
            })
            .collect()
    }

    /// One viewer of a session's terminal stream: the events as they came
    /// and everything printed, as text.
    struct Viewer {
        reader: std::io::BufReader<reqwest::blocking::Response>,
        events: Vec<(String, Value)>,
        screen: Vec<u8>,
    }

    impl Viewer {
        fn open(url: &str) -> Self {
            // The test client gives up on a whole request after 30 s; a
            // stream is read for as long as the test takes.
            let client = reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(90))
                .build()
                .unwrap();
            let resp = client.get(url).send().unwrap();
            assert_eq!(resp.status().as_u16(), 200);
            assert_eq!(
                resp.headers().get("Content-Type").unwrap(),
                "text/event-stream"
            );
            assert_eq!(
                resp.headers().get("Cache-Control").unwrap(),
                "no-cache, no-transform"
            );
            Self {
                reader: std::io::BufReader::new(resp),
                events: Vec::new(),
                screen: Vec::new(),
            }
        }

        fn text(&self) -> String {
            String::from_utf8_lossy(&self.screen).to_string()
        }

        /// Reads events until `done` holds for this viewer.
        fn until(&mut self, what: &str, done: impl Fn(&Viewer) -> bool) {
            let (mut event, mut data) = (String::new(), String::new());
            while !done(self) {
                let mut line = String::new();
                let n = self
                    .reader
                    .read_line(&mut line)
                    .unwrap_or_else(|e| panic!("the stream broke before {what}: {e}"));
                assert!(n > 0, "the stream ended before {what}: {:?}", self.text());
                let line = line.trim_end_matches('\n');
                if let Some(name) = line.strip_prefix("event: ") {
                    event = name.to_string();
                } else if let Some(body) = line.strip_prefix("data: ") {
                    data = body.to_string();
                } else if line.is_empty() && !event.is_empty() {
                    let value: Value = serde_json::from_str(&data).expect("event data is JSON");
                    if event == "out" {
                        if value["reset"] == true {
                            self.screen.clear();
                        }
                        self.screen.extend(
                            STANDARD
                                .decode(value["data"].as_str().unwrap())
                                .expect("out data is base64"),
                        );
                    }
                    self.events.push((std::mem::take(&mut event), value));
                    data.clear();
                }
            }
        }
    }

    fn typed(text: &str) -> Value {
        json!({"data": STANDARD.encode(text)})
    }

    /// The owner's side over HTTP: the agent starts a program that asks
    /// for a code and hands the step over; the card and the open shell
    /// show on the session; the owner types the code into the same shell
    /// through the routes and sees what it prints on the stream; the agent
    /// carries on by itself. Then the owner closes the shell, opens one of
    /// their own, and the archived session has none.
    #[test]
    fn the_owner_types_into_the_agents_program_over_http_and_the_agent_carries_on() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        // A plain sh: the session's shell is the owner's `$SHELL`.
        let _shell = hive_testutil::setenv("SHELL", "/bin/sh");
        let publish = "sh -c 'printf \"Enter OTP: \"; read code; echo published with $code'";
        let (h, _script) = fake_handler(
            &ts,
            json!([
                {"tool": "plan", "args": {"items": [
                    {"text": "Build the package", "status": "done"},
                    {"text": "Type the one-time code", "status": "todo", "owner": true}
                ]}},
                {"tool": "terminal", "args": {"action": "type", "text": publish, "wait": 30}},
                {"tool": "owner_step", "args": {"step": "Type the one-time code", "why": "Only you have the code.", "until": "program"}},
                {"content": "Published."}
            ]),
        );
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "publish it", "auto_approve": true}),
        );
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        let base = format!("/api/v1/chat/{id}/terminal");

        // The card says whose turn it is and what the agent started.
        let shown = wait_step(&h, &id, "Type the one-time code");
        let card = shown["live"]["pending"].clone();
        assert_eq!(
            card,
            json!({"kind": "step", "id": card["id"], "step": "Type the one-time code", "why": "Only you have the code.", "command": publish, "until": "program"})
        );
        assert_eq!(shown["live"]["status"], "waiting");
        assert_eq!(shown["live"]["terminal"], true, "a shell is open");
        let (code, body, raw) = call(&h, "GET", &base, Value::Null);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            body["terminal"],
            json!({"available": true, "open": true, "why": "", "cols": shell::DEFAULT_COLS, "rows": shell::DEFAULT_ROWS})
        );

        // What the terminal printed so far reaches a viewer that has none
        // of it, from a clear screen.
        let srv = crate::test_helpers_http::server(h.clone());
        let mut viewer = Viewer::open(&format!("{}{base}/stream", srv.url));
        viewer.until("the program's question", |v| {
            v.text().ends_with("Enter OTP: ")
        });
        let first = viewer.events.iter().find(|(e, _)| e == "out").unwrap();
        assert_eq!(first.1["reset"], true, "{:?}", first.1);
        assert_eq!(first.1["at"], 0);
        viewer.until("the state", |v| v.events.iter().any(|(e, _)| e == "state"));
        let state = &viewer
            .events
            .iter()
            .rev()
            .find(|(e, _)| e == "state")
            .unwrap()
            .1;
        assert_eq!(state["open"], true, "{state}");
        assert_eq!(state["hidden"], false, "{state}");
        assert!(state["at"].as_u64().unwrap() > 0, "{state}");
        assert!(
            !state["front"].as_str().unwrap().is_empty(),
            "a program is in front: {state}"
        );

        // A write states the owner's press; without it nothing is typed.
        for action in ["open", "input", "resize", "close"] {
            let (code, body, raw) = call(&h, "POST", &format!("{base}/{action}"), typed("no\r"));
            assert_eq!(code, 403, "{action}: {raw}");
            assert_eq!(body["error"], "missing X-Hive-Terminal: yes", "{action}");
        }
        let (code, body, raw) = call_with(
            &h,
            "POST",
            &format!("{base}/input"),
            json!({"data": "not base64!"}),
            &[YES],
        );
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["error"], "Invalid data");
        let (code, body, raw) = call_with(
            &h,
            "POST",
            &format!("{base}/resize"),
            json!({"cols": "wide"}),
            &[YES],
        );
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["error"], "Invalid size");
        let (code, body, raw) = call_with(
            &h,
            "POST",
            &format!("{base}/resize"),
            json!({"cols": 120, "rows": 40}),
            &[YES],
        );
        assert_eq!((code, &body["ok"]), (200, &json!(true)), "{raw}");
        let (_, body, _) = call(&h, "GET", &base, Value::Null);
        assert_eq!(
            (&body["terminal"]["cols"], &body["terminal"]["rows"]),
            (&json!(120), &json!(40))
        );
        // Open is harmless while one runs: the same shell, at its size.
        let (code, body, raw) = call_with(
            &h,
            "POST",
            &format!("{base}/open"),
            json!({"cols": 80, "rows": 24}),
            &[YES],
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            (&body["terminal"]["open"], &body["terminal"]["cols"]),
            (&json!(true), &json!(120))
        );
        // A GET does not type, and an unknown action is no route.
        let (code, _, _) = call(&h, "GET", &format!("{base}/input"), Value::Null);
        assert_eq!(code, 405);
        let (code, _, _) = call_with(&h, "POST", &format!("{base}/paste"), typed("x"), &[YES]);
        assert_eq!(code, 404);

        // The owner's part, in the terminal the agent typed into.
        let (code, body, raw) = call_with(
            &h,
            "POST",
            &format!("{base}/input"),
            typed("482913\r"),
            &[YES],
        );
        assert_eq!((code, &body["ok"]), (200, &json!(true)), "{raw}");
        viewer.until("the program's answer", |v| {
            v.text().contains("published with 482913")
        });
        // The program ended, so the agent carried on without a press.
        let shown = wait_idle(&h, &id);
        assert_eq!(
            shown["messages"].as_array().unwrap().last().unwrap()["content"],
            "Published."
        );
        assert_eq!(
            step_notes(&shown),
            vec![
                (
                    "asked".to_string(),
                    "Your step: Type the one-time code".to_string()
                ),
                (
                    "program".to_string(),
                    "The program ended, so the agent carried on: Type the one-time code"
                        .to_string()
                ),
            ]
        );
        assert_eq!(
            shown["live"]["terminal"], true,
            "the shell outlives the turn"
        );

        // A viewer that comes back names the offset it has and gets only
        // what is new; one that names an offset this hub never reached
        // starts from a clear screen.
        let at = viewer
            .events
            .iter()
            .rev()
            .find(|(e, _)| e == "out")
            .map(|(_, v)| {
                v["at"].as_u64().unwrap()
                    + STANDARD.decode(v["data"].as_str().unwrap()).unwrap().len() as u64
            })
            .unwrap();
        let (code, _, raw) = call_with(
            &h,
            "POST",
            &format!("{base}/input"),
            typed("echo back-again\r"),
            &[YES],
        );
        assert_eq!(code, 200, "{raw}");
        let mut again = Viewer::open(&format!("{}{base}/stream?since={at}", srv.url));
        again.until("the new line", |v| v.text().contains("back-again"));
        let out = again.events.iter().find(|(e, _)| e == "out").unwrap();
        assert_eq!(out.1["at"], at, "{:?}", out.1);
        assert!(out.1.get("reset").is_none(), "{:?}", out.1);
        assert!(
            !again.text().contains("published with"),
            "{:?}",
            again.text()
        );
        let mut lost = Viewer::open(&format!("{}{base}/stream?since=99999999", srv.url));
        lost.until("the whole screen", |v| v.text().contains("back-again"));
        assert_eq!(
            lost.events.iter().find(|(e, _)| e == "out").unwrap().1["reset"],
            true
        );
        assert!(
            lost.text().contains("published with 482913"),
            "{:?}",
            lost.text()
        );
        drop(again);
        drop(lost);

        // Close ends the shell: the viewer is told, the session says none
        // is open, and typing is refused until one is opened again.
        let (code, body, raw) =
            call_with(&h, "POST", &format!("{base}/close"), Value::Null, &[YES]);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["terminal"]["open"], false);
        viewer.until("the end of the shell", |v| {
            v.events.iter().any(|(e, _)| e == "closed")
        });
        // Ended on purpose: no exit code that would read as a failure.
        let closed = &viewer.events.iter().find(|(e, _)| e == "closed").unwrap().1;
        assert_eq!(closed, &json!({"exit": null}));
        viewer.until("the closed state", |v| {
            v.events
                .last()
                .is_some_and(|(e, s)| e == "state" && s["open"] == false)
        });
        let shown = wait_for(&h, &id, "no shell", |b| b["live"]["terminal"] != true);
        assert!(shown["live"]["pending"].is_null());
        for (action, body) in [
            ("input", typed("ls\r")),
            ("resize", json!({"cols": 80, "rows": 24})),
        ] {
            let (code, answer, raw) =
                call_with(&h, "POST", &format!("{base}/{action}"), body, &[YES]);
            assert_eq!(code, 409, "{action}: {raw}");
            assert_eq!(answer["error"], "No shell is open", "{action}");
        }

        // The owner opens one of their own, at the size of their page; the
        // stream that stayed connected says so and carries on its offsets.
        let (code, body, raw) = call_with(
            &h,
            "POST",
            &format!("{base}/open"),
            json!({"cols": 80, "rows": 24}),
            &[YES],
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            body["terminal"],
            json!({"available": true, "open": true, "why": "", "cols": 80, "rows": 24})
        );
        let (code, _, raw) = call_with(
            &h,
            "POST",
            &format!("{base}/input"),
            typed("echo mine-$((40+2))\r"),
            &[YES],
        );
        assert_eq!(code, 200, "{raw}");
        viewer.until("the owner's own command", |v| v.text().contains("mine-42"));
        assert!(
            viewer.text().contains("published with 482913"),
            "no clear screen between shells"
        );
        let shown = wait_for(&h, &id, "a shell", |b| b["live"]["terminal"] == true);
        assert_eq!(shown["live"]["status"], "idle", "typing starts no turn");
        drop(viewer);
        drop(srv);

        // An archived session has no terminal, and says why.
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/archive"),
            Value::Null,
        );
        assert_eq!(code, 200, "{raw}");
        let (code, body, raw) = call(&h, "GET", &base, Value::Null);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["terminal"]["available"], false);
        assert_eq!(body["terminal"]["open"], false);
        assert!(
            body["terminal"]["why"]
                .as_str()
                .unwrap()
                .contains("archived"),
            "{raw}"
        );
        let (code, body, raw) = call_with(&h, "POST", &format!("{base}/open"), json!({}), &[YES]);
        assert_eq!(code, 409, "{raw}");
        assert_eq!(body["error"], "The shell did not start");
        let (code, _, _) = call(&h, "GET", "/api/v1/chat/chat-nope/terminal", Value::Null);
        assert_eq!(code, 404);
        std::thread::sleep(Duration::from_millis(100));
    }

    /// A step with nothing running is answered with a press: "I can't"
    /// with the owner's reason, or done. An answer that fits no card says
    /// so in words the card can show, and opens no shell.
    #[test]
    fn a_step_is_answered_over_http_with_done_or_cant() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let _shell = hive_testutil::setenv("SHELL", "/bin/sh");
        let (h, _script) = fake_handler(
            &ts,
            json!([
                {"tool": "owner_step", "args": {"step": "Plug in the signing key", "why": "It is on your USB stick."}},
                {"tool": "owner_step", "args": {"step": "Approve the sign-in on your phone", "why": "The prompt went to your phone."}},
                {"content": "Signed in; the key was not there."}
            ]),
        );
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "sign it", "auto_approve": true}),
        );
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        let step = format!("/api/v1/chat/{id}/step");

        let shown = wait_step(&h, &id, "Plug in the signing key");
        let card = &shown["live"]["pending"];
        assert_eq!(
            (&card["until"], &card["command"]),
            (&json!("you"), &json!(""))
        );
        assert_ne!(shown["live"]["terminal"], true, "the card opened no shell");
        let first = card["id"].as_u64().unwrap();

        let (code, body, raw) = call(
            &h,
            "POST",
            &step,
            json!({"pending": first, "decision": "maybe"}),
        );
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["error"], "Invalid decision");
        let (code, body, raw) = call(
            &h,
            "POST",
            &step,
            json!({"pending": "the first", "decision": "done"}),
        );
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["error"], "Invalid pending");
        let (code, body, raw) = call(
            &h,
            "POST",
            &step,
            json!({"pending": first + 7, "decision": "done"}),
        );
        assert_eq!(code, 409, "{raw}");
        assert_eq!(body["error"], "That step is no longer waiting");
        // Another kind of answer does not fit the card.
        let (code, _, raw) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/answer"),
            json!({"text": "done"}),
        );
        assert_eq!(code, 409, "{raw}");
        let still = wait_step(&h, &id, "Plug in the signing key");
        assert_eq!(
            still["live"]["pending"]["id"], first,
            "the card still waits"
        );

        let (code, body, raw) = call(
            &h,
            "POST",
            &step,
            json!({"pending": first, "decision": "cant", "reason": "it is at\nthe office"}),
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["conversation"]["id"], id.as_str());

        let shown = wait_step(&h, &id, "Approve the sign-in on your phone");
        let second = shown["live"]["pending"]["id"].as_u64().unwrap();
        assert_ne!(second, first);
        // The first card's id answers nothing now.
        let (code, body, raw) = call(
            &h,
            "POST",
            &step,
            json!({"pending": first, "decision": "done"}),
        );
        assert_eq!(code, 409, "{raw}");
        assert_eq!(body["error"], "That step is no longer waiting");
        let (code, _, raw) = call(
            &h,
            "POST",
            &step,
            json!({"pending": second, "decision": "done"}),
        );
        assert_eq!(code, 200, "{raw}");

        let shown = wait_idle(&h, &id);
        assert_eq!(
            step_notes(&shown),
            vec![
                (
                    "asked".to_string(),
                    "Your step: Plug in the signing key".to_string()
                ),
                (
                    "cant".to_string(),
                    "You could not do it: Plug in the signing key (it is at the office)"
                        .to_string()
                ),
                (
                    "asked".to_string(),
                    "Your step: Approve the sign-in on your phone".to_string()
                ),
                (
                    "done".to_string(),
                    "You did it: Approve the sign-in on your phone".to_string()
                ),
            ]
        );
        let note = shown["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["extra"]["step"]["state"] == "cant")
            .unwrap();
        assert_eq!(note["extra"]["step"]["reason"], "it is at the office");
        assert_eq!(note["extra"]["step"]["id"], first);
        assert_ne!(
            shown["live"]["terminal"], true,
            "no shell was opened for either step"
        );
        let (code, body, raw) = call(
            &h,
            "POST",
            &step,
            json!({"pending": second, "decision": "done"}),
        );
        assert_eq!(code, 409, "{raw}");
        assert_eq!(body["error"], "Nothing waits for you");
        let (code, _, _) = call(
            &h,
            "POST",
            &format!("/api/v1/chat/{id}/archive"),
            Value::Null,
        );
        assert_eq!(code, 200);
        std::thread::sleep(Duration::from_millis(100));
    }

    /// At the team's address there is no shell: a read says why, the
    /// stream and every write are refused, also when a member's passkey
    /// signed them. The card itself is answered there: it says a thing was
    /// done and opens nothing.
    #[test]
    fn the_team_front_has_no_terminal_and_still_answers_a_step() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        let _shell = hive_testutil::setenv("SHELL", "/bin/sh");
        let (h, _script) = fake_handler(
            &ts,
            json!([
                {"tool": "terminal", "args": {"action": "type", "text": "echo ready", "wait": 30}},
                {"tool": "owner_step", "args": {"step": "Approve the sign-in on your phone", "why": "The prompt went to your phone."}},
                {"content": "Signed in."}
            ]),
        );
        let (code, body, raw) = call(
            &h,
            "POST",
            "/api/v1/chat",
            json!({"text": "sign in", "auto_approve": true}),
        );
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        let shown = wait_step(&h, &id, "Approve the sign-in on your phone");
        let card = shown["live"]["pending"]["id"].as_u64().unwrap();
        assert_eq!(shown["live"]["terminal"], true, "the agent opened a shell");

        const FRONT: &str = "https://team.example.com";
        const ALICE: [u8; 32] = [7; 32];
        ts.set_setting("human", "hub.allow_remote", FRONT).unwrap();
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
        let base = format!("/api/v1/chat/{id}/terminal");
        let (code, body) = get(&base);
        assert_eq!(code, 200, "{body}");
        assert_eq!(
            body["terminal"],
            json!({"available": false, "open": false, "why": FRONT_WHY, "cols": 0, "rows": 0})
        );
        let (code, body) = get(&format!("{base}/stream"));
        assert_eq!(code, 403, "{body}");
        assert_eq!(
            body["error"],
            "The terminal opens on the Mac that runs Hive"
        );

        // Writes signed by a member's passkey pass the front's gate; what
        // refuses them is the route itself.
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
                .header(TERMINAL_HEADER, "yes")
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
        for (action, body) in [
            ("open", json!({"cols": 80, "rows": 24})),
            ("input", typed("touch from-the-front\r")),
            ("resize", json!({"cols": 80, "rows": 24})),
            ("close", json!({})),
        ] {
            let (code, answer) = signed(&format!("{base}/{action}"), body);
            assert_eq!(code, 403, "{action}: {answer}");
            assert_eq!(
                answer["error"], "The terminal opens on the Mac that runs Hive",
                "{action}"
            );
        }
        // Nothing was typed and the shell was not closed.
        let (_, body, _) = call(&h, "GET", &base, Value::Null);
        assert_eq!(body["terminal"]["open"], true);
        let folder = ts.chat_get(&id).unwrap().unwrap().cwd;
        assert!(
            !std::path::Path::new(&folder)
                .join("from-the-front")
                .exists()
        );

        // The card is answered there.
        let (code, body) = signed(
            &format!("/api/v1/chat/{id}/step"),
            json!({"pending": card, "decision": "done"}),
        );
        assert_eq!(code, 200, "{body}");
        drop(front);
        let shown = wait_idle(&h, &id);
        assert_eq!(
            step_notes(&shown).last().unwrap(),
            &(
                "done".to_string(),
                "You did it: Approve the sign-in on your phone".to_string()
            )
        );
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
