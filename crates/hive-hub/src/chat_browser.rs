//! `/api/v1/chat/{id}/browser`: a session's shared browser - one browser
//! without a window that the agent drives with its `browser` tool
//! ([`hive_harness::browser`]) and that the console's Browser tab shows
//! live, passing the owner's mouse and keys to the same page.
//!
//! `GET  …/browser`         where it stands: `{browser: STATE}`
//! `GET  …/browser/poll`    `?version&seq&wait`: the state and a picture of the page, held until either is new
//! `POST …/browser/open`    `{url, width, height, fit}`: starts it when none runs, goes to `url`
//! `POST …/browser/nav`     `{action}`: back, forward, reload, stop
//! `POST …/browser/input`   `{events}`: the owner's mouse, wheel, keys and text
//! `POST …/browser/select`  `{ref, value}`: a choice in a list the console drew
//! `POST …/browser/resize`  `{width, height, fit, scheme}`
//! `POST …/browser/dialog`  `{accept, text}`: answers a message the page shows
//! `POST …/browser/tab`     `{id, close}`: brings a page to the front, or closes it
//! `POST …/browser/probe`   `{x, y}`: the box of what is under the pointer
//! `POST …/browser/pick`    `{x, y}`: the element there, for a note to the agent
//! `POST …/browser/close`   ends the browser; its sign-ins stay for the session
//!
//! The browser runs on the machine that runs Hive and is signed in as the
//! owner wherever they signed in, so it is the owner's alone: the team
//! front gets "not here" and no picture. Every write carries
//! `X-Hive-Browser: yes`, as the terminal's writes carry theirs. A refusal
//! of these routes is `{error, hint}`: what happened and what to do.
//!
//! One long-poll and no stream: a browser gives a page six connections
//! per host and the console holds several streams already, so a second
//! one here would make the owner's clicks wait.

use crate::additions::{addition_method, addition_not_found};
use crate::httpx::{Request, ResponseWriter};
use crate::server::{Handler, JsonMap, read_payload, write_error, write_json};
use hive_browser::guard::{self, Actor};
use hive_browser::{Browser, Frame};
use hive_harness::conversation::Manager;
use hive_store::Conversation;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The header a write to the browser carries.
pub(crate) const BROWSER_HEADER: &str = "X-Hive-Browser";
/// The longest a poll is held.
const POLL_MAX: Duration = Duration::from_secs(25);
/// How long a held poll waits before it looks again at whether the hub
/// is stopping and whether a browser has started or ended.
const POLL_TICK: Duration = Duration::from_millis(250);
/// The most events one `input` carries: what a hand does in a moment.
const INPUT_EVENTS_MAX: usize = 400;

/// Why the team front has no browser.
const FRONT_WHY: &str =
    "The browser runs on the Mac that runs Hive. Open the console there to see and use it.";

impl Handler {
    /// The routes under `chat/{id}/browser`; `rest` is what follows it.
    pub(crate) fn chat_browser(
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
            "" | "poll" => "GET",
            "open" | "nav" | "input" | "select" | "resize" | "dialog" | "tab" | "probe"
            | "pick" | "close" => "POST",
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
        let state = |chats: &Manager| state_json(chats, &row, r.via_front);
        if action.is_empty() {
            write_json(w, 200, json!({"browser": state(chats)}));
            return;
        }
        if action == "poll" {
            let (browser, frame) = poll(r, chats, &row);
            write_json(w, 200, json!({"browser": browser, "frame": frame}));
            return;
        }
        if r.via_front {
            write_error(
                w,
                403,
                "The browser is used on the Mac that runs Hive".to_string(),
                FRONT_WHY.to_string(),
                "Open the console on 127.0.0.1 on that Mac.".to_string(),
            );
            return;
        }
        if r.header(BROWSER_HEADER) != "yes" {
            write_error(
                w,
                403,
                format!("missing {BROWSER_HEADER}: yes"),
                "An explicit confirmation header is required.".to_string(),
                "Use the page in the Browser tab of the session.".to_string(),
            );
            return;
        }
        let (payload, ok) = read_payload(w, r);
        if !ok {
            return;
        }
        if action == "open" {
            open(w, chats, &row, &payload);
            return;
        }
        if action == "close" {
            chats.browser_close(id);
            write_json(w, 200, json!({"browser": state(chats)}));
            return;
        }
        let Some(browser) = chats.browser(id) else {
            refuse(
                w,
                409,
                "No browser is open in this session",
                "Open one from the Browser tab, or ask the agent to open a page.",
            );
            return;
        };
        let text = |key: &str| payload.get(key).and_then(Value::as_str).unwrap_or("");
        let number = |key: &str| payload.get(key).and_then(Value::as_f64);
        let done = |w: &mut ResponseWriter| write_json(w, 200, json!({"browser": state(chats)}));
        match action {
            "nav" => {
                let way = text("action");
                if !matches!(way, "back" | "forward" | "reload" | "stop") {
                    refuse(
                        w,
                        400,
                        "Unknown action",
                        "Use back, forward, reload or stop.",
                    );
                    return;
                }
                match browser.nav(way, Actor::Owner) {
                    Ok(()) => done(w),
                    Err(why) => refuse(w, 409, "The page did not do that", &sentence(&why)),
                }
            }
            "input" => {
                let events = match payload.get("events") {
                    Some(Value::Array(events)) if events.len() <= INPUT_EVENTS_MAX => events,
                    _ => {
                        refuse(
                            w,
                            400,
                            "That is not what a hand does on a page",
                            &format!(
                                "Send events: a list of at most {INPUT_EVENTS_MAX} mouse, wheel, key and text events."
                            ),
                        );
                        return;
                    }
                };
                match browser.input(events) {
                    Ok(answer) => write_json(w, 200, answer),
                    Err(why) => refuse(w, 409, "The page did not take that", &sentence(&why)),
                }
            }
            "select" => match browser.choose(text("ref"), text("value")) {
                Ok(()) => write_json(w, 200, json!({"ok": true})),
                Err(_) => refuse(
                    w,
                    400,
                    "That list is not on the page any more",
                    "Click the list again.",
                ),
            },
            "resize" => {
                let (now_w, now_h, _) = browser.size();
                let side = |key: &str, now: u32| match payload.get(key) {
                    None | Some(Value::Null) => Some(now),
                    Some(v) => v
                        .as_f64()
                        .filter(|n| *n >= 1.0 && *n <= 100_000.0)
                        .map(|n| n as u32),
                };
                let (Some(width), Some(height)) = (side("width", now_w), side("height", now_h))
                else {
                    refuse(
                        w,
                        400,
                        "That is not a size",
                        "Send width and height in pixels, such as 390 and 844.",
                    );
                    return;
                };
                let fit = payload.get("fit").and_then(Value::as_bool);
                let scheme = payload.get("scheme").and_then(Value::as_str);
                match browser.resize(width, height, fit, scheme) {
                    Ok(()) => done(w),
                    Err(why) => refuse(w, 400, "The page's size was not changed", &sentence(&why)),
                }
            }
            "dialog" => {
                let accept = payload
                    .get("accept")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                match browser.dialog(accept, text("text")) {
                    Ok(()) => done(w),
                    Err(_) => refuse(
                        w,
                        409,
                        "The page asks nothing",
                        "The question was answered already.",
                    ),
                }
            }
            "tab" => {
                let close = payload
                    .get("close")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                match browser.tab(text("id"), close) {
                    Ok(()) => done(w),
                    Err(_) => refuse(w, 404, "No such page", "It was closed already."),
                }
            }
            "probe" | "pick" => {
                let (Some(x), Some(y)) = (number("x"), number("y")) else {
                    refuse(
                        w,
                        400,
                        "That is not a place on the page",
                        "Send x and y, in pixels from the page's top left corner.",
                    );
                    return;
                };
                if action == "probe" {
                    match browser.probe(x, y) {
                        Ok(found) => write_json(w, 200, found),
                        Err(_) => write_json(w, 200, json!({"rect": null, "label": ""})),
                    }
                    return;
                }
                match browser.pick(x, y) {
                    Ok(Some(found)) => write_json(w, 200, json!({"pick": found})),
                    Ok(None) => refuse(
                        w,
                        404,
                        "Nothing is there",
                        "Point at something on the page.",
                    ),
                    Err(why) => refuse(w, 409, "The page did not answer", &sentence(&why)),
                }
            }
            _ => addition_not_found(w),
        }
    }
}

/// `POST …/browser/open`: starts the browser when none runs and goes to
/// the address, when one came.
fn open(w: &mut ResponseWriter, chats: &Manager, row: &Conversation, payload: &JsonMap) {
    if let Some(why) = chats.browser_refusal(row) {
        refuse(w, 409, "There is no browser here", &why);
        return;
    }
    // The address is read before a browser starts for it.
    let typed = payload
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let url = if typed.is_empty() {
        None
    } else {
        match guard::address(typed) {
            Ok(url) => Some(url),
            Err(why) => {
                refuse(w, 400, "That address is not opened here", &sentence(&why));
                return;
            }
        }
    };
    let side = |key: &str| {
        payload
            .get(key)
            .and_then(Value::as_f64)
            .filter(|n| *n >= 1.0 && *n <= 100_000.0)
            .map(|n| n as u32)
    };
    // What a new one starts at; one that runs keeps its size.
    let size = match (side("width"), side("height")) {
        (Some(width), Some(height)) => Some((
            width.clamp(
                hive_browser::session::MIN_SIZE.0,
                hive_browser::session::MAX_SIZE.0,
            ),
            height.clamp(
                hive_browser::session::MIN_SIZE.1,
                hive_browser::session::MAX_SIZE.1,
            ),
            payload.get("fit").and_then(Value::as_bool).unwrap_or(true),
        )),
        _ => None,
    };
    let browser = match chats.browser_open(&row.id, size) {
        Ok(browser) => browser,
        Err(e) => {
            refuse(
                w,
                409,
                "The browser did not start",
                &sentence(&e.to_string()),
            );
            return;
        }
    };
    if let Some(url) = url
        && let Err(why) = browser.go(&url)
    {
        refuse(w, 400, "That address is not opened here", &sentence(&why));
        return;
    }
    write_json(w, 200, json!({"browser": state_json(chats, row, false)}));
}

/// `GET …/browser/poll`: the state, and a picture of the page when there
/// is one newer than the viewer's. Answers at once when either is new;
/// else it waits for one, as long as the viewer asked and no longer than
/// [`POLL_MAX`]. It starts no browser, and it sees one start and end.
fn poll(r: &Request, chats: &Manager, row: &Conversation) -> (Value, Value) {
    let whole = |key: &str| r.query(key).trim().parse::<u64>().unwrap_or(0);
    let (version, seq) = (whole("version"), whole("seq"));
    let wait = r
        .query("wait")
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|s| s.is_finite() && *s > 0.0)
        .map_or(Duration::ZERO, |s| {
            Duration::from_secs_f64(s.min(POLL_MAX.as_secs_f64()))
        });
    let deadline = Instant::now() + wait;
    // Read once: whether this machine has a browser to run does not change
    // while one answer is held.
    let refusal = if r.via_front {
        Some(FRONT_WHY.to_string())
    } else {
        chats.browser_refusal(row)
    };
    let closed = || chats.browser_state(row, refusal.clone());
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let running: Option<Arc<Browser>> = if refusal.is_some() {
            None
        } else {
            chats.browser(&row.id)
        };
        let Some(browser) = running else {
            let state = closed();
            // Nobody can start a browser that is not here: nothing to wait for.
            if refusal.is_some()
                || left.is_zero()
                || r.ctx.is_cancelled()
                || state["version"].as_u64() != Some(version)
            {
                return (state, Value::Null);
            }
            std::thread::sleep(left.min(POLL_TICK));
            continue;
        };
        let (state, frame) = browser.poll(version, seq, left.min(POLL_TICK));
        if state["open"] != true {
            // One that has just ended is told by the session, which knows
            // what the next one starts from.
            return (closed(), Value::Null);
        }
        if frame.is_some()
            || left.is_zero()
            || r.ctx.is_cancelled()
            || state["version"].as_u64() != Some(version)
        {
            return (state, frame.map_or(Value::Null, frame_json));
        }
    }
}

fn frame_json(frame: Frame) -> Value {
    json!({
        "seq": frame.seq, "width": frame.width, "height": frame.height,
        "mime": "image/jpeg", "data": frame.data,
    })
}

/// Where the session's browser stands, as the console reads it.
fn state_json(chats: &Manager, row: &Conversation, via_front: bool) -> Value {
    let refusal = if via_front {
        Some(FRONT_WHY.to_string())
    } else {
        chats.browser_refusal(row)
    };
    chats.browser_state(row, refusal)
}

/// A refusal of these routes: what happened and what to do, `hint` being
/// the one line the console shows under it.
fn refuse(w: &mut ResponseWriter, status: i64, error: &str, hint: &str) {
    write_json(w, status, json!({"error": error, "hint": hint}));
}

/// The browser's own words as a sentence: a capital first and a full stop.
fn sentence(words: &str) -> String {
    let words = words.trim();
    let mut out = String::with_capacity(words.len() + 1);
    let mut chars = words.chars();
    if let Some(first) = chars.next() {
        out.extend(first.to_uppercase());
        out.push_str(chars.as_str());
    }
    if !out.is_empty() && !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers_http::{additions_store, handler, json_body};
    use hive_runner::{p256, webauthn, webauthn::b64url};

    const YES: (&str, &str) = (BROWSER_HEADER, "yes");
    const WRITES: [&str; 10] = [
        "open", "nav", "input", "select", "resize", "dialog", "tab", "probe", "pick", "close",
    ];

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

    fn get(h: &Handler, path: &str) -> (u16, JsonMap, String) {
        crate::test_helpers_http::request(h.clone(), "GET", path, "", &[])
    }

    /// A write as the Browser tab sends it: with the owner's header.
    fn post(h: &Handler, path: &str, body: Value) -> (u16, JsonMap, String) {
        crate::test_helpers_http::request(h.clone(), "POST", path, &json_body(body), &[YES])
    }

    /// A session that has had its turn; its id.
    fn session(h: &Handler, text: &str) -> String {
        let (code, body, raw) = crate::test_helpers_http::request(
            h.clone(),
            "POST",
            "/api/v1/chat",
            &json_body(json!({"text": text, "auto_approve": true})),
            &[],
        );
        assert_eq!(code, 201, "{raw}");
        let id = body["conversation"]["id"].as_str().unwrap().to_string();
        for _ in 0..600 {
            let (code, body, _) = get(h, &format!("/api/v1/chat/{id}"));
            assert_eq!(code, 200);
            if body["live"]["status"] == "idle" && body["live"]["pending"].is_null() {
                return id;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("session {id} never went idle");
    }

    /// The browser's state once `ready` holds for it.
    fn wait_state(h: &Handler, base: &str, what: &str, ready: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..400 {
            let (code, body, raw) = get(h, base);
            assert_eq!(code, 200, "{raw}");
            if ready(&body["browser"]) {
                return body["browser"].clone();
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("the browser never got to: {what}");
    }

    /// Where this machine has no browser to run (here: the setting names
    /// a program that is not there) the routes say so in the owner's words
    /// and start nothing; a write without the owner's header is refused;
    /// and the team front is told the browser is not there for it, also
    /// when a member's passkey signed the write.
    #[test]
    fn the_routes_say_when_there_is_no_browser_and_take_only_the_owners_press() {
        let _env = hive_testutil::env_lock();
        let ts = additions_store(false);
        ts.set_setting("human", "harness.browser_path", "/nowhere/chrome")
            .unwrap();
        let why = "The setting harness.browser_path names /nowhere/chrome, and no program is there. Correct it, or empty it so Hive finds a browser itself.";
        let (h, _script) = fake_handler(&ts, json!([{"content": "Ready."}]));
        let id = session(&h, "hello");
        let base = format!("/api/v1/chat/{id}/browser");
        let none = json!({
            "available": false, "why": why, "open": false,
            "url": "", "title": "", "loading": false, "can_back": false, "can_forward": false,
            "width": 1280, "height": 800, "fit": true, "agent": false, "dialog": null,
            "tabs": [], "engine": "", "scheme": "auto", "version": 0,
        });
        let (code, body, raw) = get(&h, &base);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["browser"], none);
        // A poll does not wait for a browser nobody can start.
        let asked = Instant::now();
        let (code, body, raw) = get(&h, &format!("{base}/poll?version=0&seq=0&wait=20"));
        assert_eq!(code, 200, "{raw}");
        assert_eq!((&body["browser"], &body["frame"]), (&none, &Value::Null));
        assert!(
            asked.elapsed() < Duration::from_secs(10),
            "{:?}",
            asked.elapsed()
        );
        let (_, shown, _) = get(&h, &format!("/api/v1/chat/{id}"));
        assert_eq!(shown["live"]["browser"], false);

        // Opening says why not; the rest say no browser is open.
        let (code, body, raw) = post(
            &h,
            &format!("{base}/open"),
            json!({"url": "localhost:3000"}),
        );
        assert_eq!(code, 409, "{raw}");
        assert_eq!(
            body,
            json_map(json!({"error": "There is no browser here", "hint": why}))
        );
        for action in WRITES.iter().filter(|a| !matches!(**a, "open" | "close")) {
            let (code, body, raw) = post(&h, &format!("{base}/{action}"), json!({"x": 1, "y": 1}));
            assert_eq!(code, 409, "{action}: {raw}");
            assert_eq!(
                body["error"], "No browser is open in this session",
                "{action}"
            );
            assert_eq!(
                body["hint"],
                "Open one from the Browser tab, or ask the agent to open a page."
            );
        }
        let (code, body, raw) = post(&h, &format!("{base}/close"), json!({}));
        assert_eq!(code, 200, "closing what is closed is not an error: {raw}");
        assert_eq!(body["browser"], none);

        // A write states the owner's press; without it nothing happens.
        for action in WRITES {
            let (code, body, raw) = crate::test_helpers_http::request(
                h.clone(),
                "POST",
                &format!("{base}/{action}"),
                "{}",
                &[],
            );
            assert_eq!(code, 403, "{action}: {raw}");
            assert_eq!(body["error"], "missing X-Hive-Browser: yes", "{action}");
        }
        // The wrong method, a route that is not one, a session that is not one.
        let (code, _, raw) = get(&h, &format!("{base}/open"));
        assert_eq!(code, 405, "{raw}");
        let (code, _, raw) = post(&h, &format!("{base}/poll"), json!({}));
        assert_eq!(code, 405, "{raw}");
        for path in [format!("{base}/fly"), format!("{base}/open/now")] {
            let (code, _, raw) = post(&h, &path, json!({}));
            assert_eq!(code, 404, "{path}: {raw}");
        }
        let (code, body, raw) = get(&h, "/api/v1/chat/chat-nobody/browser");
        assert_eq!(code, 404, "{raw}");
        assert_eq!(body["error"], "No such session");

        // The team front: the browser is on the Mac that runs Hive.
        const FRONT: &str = "https://team.example.com";
        const ALICE: [u8; 32] = [7; 32];
        ts.set_setting("human", "harness.browser_path", "").unwrap();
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
        let read = |path: &str| {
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
        let (code, body) = read(&base);
        assert_eq!(code, 200, "{body}");
        assert_eq!(
            (
                &body["browser"]["available"],
                &body["browser"]["open"],
                &body["browser"]["why"]
            ),
            (&json!(false), &json!(false), &json!(FRONT_WHY)),
            "{body}"
        );
        let asked = Instant::now();
        let (code, body) = read(&format!("{base}/poll?version=0&seq=0&wait=20"));
        assert_eq!(code, 200, "{body}");
        assert_eq!(
            (&body["browser"]["why"], &body["frame"]),
            (&json!(FRONT_WHY), &Value::Null)
        );
        assert!(
            asked.elapsed() < Duration::from_secs(10),
            "{:?}",
            asked.elapsed()
        );
        // A write a member's passkey signed passes the front's gate; what
        // refuses it is the route.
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
                .header(BROWSER_HEADER, "yes")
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
        for action in ["open", "input", "close"] {
            let (code, body) = signed(
                &format!("{base}/{action}"),
                json!({"url": "localhost:3000"}),
            );
            assert_eq!(code, 403, "{action}: {body}");
            assert_eq!(
                body["error"], "The browser is used on the Mac that runs Hive",
                "{action}"
            );
        }
        drop(front);
        let (_, shown, _) = get(&h, &format!("/api/v1/chat/{id}"));
        assert_eq!(shown["live"]["browser"], false, "nothing was started");
    }

    fn json_map(v: Value) -> JsonMap {
        v.as_object()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect()
    }

    /// The agent opens a page with its tool; the console then shows that
    /// same browser: its state, a picture of the page, and the owner's
    /// click, which reaches the page the agent opened. Back, a size, a
    /// pick and the close work from there, and what cannot be done is
    /// said as what happened and what to do. Skipped where no browser a
    /// test may start is installed.
    #[test]
    fn the_console_shows_and_uses_the_browser_the_agent_opened() {
        let _env = hive_testutil::env_lock();
        if let Err(why) = hive_browser::chrome::find_for_tests() {
            eprintln!("skipped: {why}");
            return;
        }
        let ts = additions_store(false);
        let pages = hive_testutil::httptest::Server::new(|r| {
            let body = if r.path() == "/two" {
                "<!doctype html><title>Two</title><h1>Second page</h1>"
            } else {
                "<!doctype html><title>Shop</title><a id=more href='/two' style='position:fixed;left:0;top:0;width:300px;height:100px;display:block'>More</a>"
            };
            hive_testutil::httptest::Response::new(200)
                .header("Content-Type", "text/html; charset=utf-8")
                .body(body.as_bytes().to_vec())
        });
        let home = format!("{}/", pages.url());
        let (h, _script) = fake_handler(
            &ts,
            json!([
                {"tool": "browser", "args": {"action": "open", "url": pages.url()}},
                {"content": "Opened."}
            ]),
        );
        let id = session(&h, "open the shop");
        let base = format!("/api/v1/chat/{id}/browser");

        // What the agent did is a step of its own kind, and the session
        // says a browser runs.
        let (_, shown, raw) = get(&h, &format!("/api/v1/chat/{id}"));
        assert_eq!(shown["live"]["browser"], true, "{raw}");
        let step = shown["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["kind"] == "browser")
            .unwrap_or_else(|| panic!("no browser step in {raw}"));
        assert_eq!(step["command"], format!("open {home}"));
        assert_eq!(step["exit_code"], 0);
        assert!(
            step["content"]
                .as_str()
                .unwrap()
                .starts_with("Page: Shop\nAddress: "),
            "{step}"
        );

        // The console's side: the same browser, at the page the agent opened.
        let state = wait_state(&h, &base, "loaded", |b| b["loading"] == false);
        assert_eq!(
            (
                &state["available"],
                &state["open"],
                &state["url"],
                &state["title"],
                &state["fit"]
            ),
            (
                &json!(true),
                &json!(true),
                &json!(home),
                &json!("Shop"),
                &json!(true)
            ),
            "{state}"
        );
        assert_eq!(state["tabs"].as_array().unwrap().len(), 1, "{state}");
        assert_eq!(state["tabs"][0]["current"], true);
        assert!(state["engine"].as_str().unwrap().contains(' '), "{state}");
        // A picture of the page, for a viewer that holds none: asked the
        // way the tab asks, again with the version each answer carried. A
        // state that is news answers at once and may bring no picture yet.
        let (mut version, mut asks) = (0, 0);
        let (body, raw) = loop {
            let (code, body, raw) =
                get(&h, &format!("{base}/poll?version={version}&seq=0&wait=20"));
            assert_eq!(code, 200, "{}", &raw[..raw.len().min(300)]);
            assert_eq!(body["browser"]["open"], true);
            asks += 1;
            if !body["frame"].is_null() {
                break (body, raw);
            }
            assert!(asks < 20, "no picture came: {raw}");
            assert_ne!(
                body["browser"]["version"],
                json!(version),
                "held for nothing: {raw}"
            );
            version = body["browser"]["version"].as_u64().unwrap();
        };
        let frame = &body["frame"];
        assert_eq!(
            frame["mime"],
            "image/jpeg",
            "{}",
            &raw[..raw.len().min(300)]
        );
        assert_eq!(
            (&frame["width"], &frame["height"]),
            (&state["width"], &state["height"])
        );
        assert!(frame["seq"].as_u64().unwrap() > 0);
        {
            use base64::Engine;
            let jpeg = base64::engine::general_purpose::STANDARD
                .decode(frame["data"].as_str().unwrap())
                .expect("base64");
            assert!(jpeg.starts_with(&[0xFF, 0xD8]), "a JPEG");
        }

        // The owner's click on the link takes the page there.
        let click = json!({"events": [
            {"type": "mouse", "action": "move", "x": 50, "y": 50, "button": "none"},
            {"type": "mouse", "action": "down", "x": 50, "y": 50, "button": "left", "clicks": 1},
            {"type": "mouse", "action": "up", "x": 50, "y": 50, "button": "left", "clicks": 1},
        ]});
        let (code, body, raw) = post(&h, &format!("{base}/input"), click);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["ok"], true);
        let two = wait_state(&h, &base, "the second page", |b| {
            b["title"] == "Two" && b["loading"] == false
        });
        assert_eq!(two["url"], format!("{}/two", pages.url()));
        assert_eq!(two["can_back"], true);
        assert!(two["version"].as_u64().unwrap() > state["version"].as_u64().unwrap());
        // Back, from the toolbar.
        let (code, _, raw) = post(&h, &format!("{base}/nav"), json!({"action": "back"}));
        assert_eq!(code, 200, "{raw}");
        wait_state(&h, &base, "back at the shop", |b| {
            b["title"] == "Shop" && b["loading"] == false
        });
        let (code, body, raw) = post(&h, &format!("{base}/nav"), json!({"action": "jump"}));
        assert_eq!(code, 400, "{raw}");
        assert_eq!(
            body,
            json_map(
                json!({"error": "Unknown action", "hint": "Use back, forward, reload or stop."})
            )
        );

        // What is under the pointer, and the element as a pick.
        let (code, body, raw) = post(&h, &format!("{base}/probe"), json!({"x": 50, "y": 50}));
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["rect"]["w"], 300, "{raw}");
        assert!(
            body["label"].as_str().unwrap().starts_with("a#more"),
            "{raw}"
        );
        let (code, body, raw) = post(&h, &format!("{base}/pick"), json!({"x": 50, "y": 50}));
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            (
                &body["pick"]["tag"],
                &body["pick"]["id"],
                &body["pick"]["text"]
            ),
            (&json!("a"), &json!("more"), &json!("More")),
            "{raw}"
        );
        assert_eq!(body["pick"]["url"], home);
        let (code, body, raw) = post(&h, &format!("{base}/pick"), json!({"x": -5, "y": -5}));
        assert_eq!(code, 404, "{raw}");
        assert_eq!(body["error"], "Nothing is there");
        let (code, body, raw) = post(&h, &format!("{base}/pick"), json!({"x": "left"}));
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["error"], "That is not a place on the page");

        // A phone's size and the dark scheme, as the size menu sends them.
        let (code, body, raw) = post(
            &h,
            &format!("{base}/resize"),
            json!({"width": 390, "height": 844, "fit": false, "scheme": "dark"}),
        );
        assert_eq!(code, 200, "{raw}");
        let b = &body["browser"];
        assert_eq!(
            (&b["width"], &b["height"], &b["fit"], &b["scheme"]),
            (&json!(390), &json!(844), &json!(false), &json!("dark")),
            "{raw}"
        );
        let (code, body, raw) = post(
            &h,
            &format!("{base}/resize"),
            json!({"width": 390, "height": 844, "scheme": "sepia"}),
        );
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["error"], "The page's size was not changed");

        // Addresses the browser does not open, and answers to nothing.
        for url in ["javascript:alert(1)", "chrome://settings"] {
            let (code, body, raw) = post(&h, &format!("{base}/open"), json!({"url": url}));
            assert_eq!(code, 400, "{url}: {raw}");
            assert_eq!(body["error"], "That address is not opened here", "{url}");
            assert!(body["hint"].as_str().unwrap().ends_with('.'), "{raw}");
        }
        let (code, body, raw) = post(&h, &format!("{base}/dialog"), json!({"accept": true}));
        assert_eq!(code, 409, "{raw}");
        assert_eq!(body["error"], "The page asks nothing");
        let (code, body, raw) = post(&h, &format!("{base}/tab"), json!({"id": "no-such-page"}));
        assert_eq!(code, 404, "{raw}");
        assert_eq!(body["error"], "No such page");
        let (code, body, raw) = post(
            &h,
            &format!("{base}/select"),
            json!({"ref": "at:1,1", "value": "x"}),
        );
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["error"], "That list is not on the page any more");
        let (code, body, raw) = post(&h, &format!("{base}/input"), json!({"events": "a click"}));
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["error"], "That is not what a hand does on a page");

        // Closed from the tab: the session says so, a held poll answers,
        // and the state the console holds stays behind what comes next.
        let stood = wait_state(&h, &base, "settled", |b| b["loading"] == false)["version"]
            .as_u64()
            .unwrap();
        let (code, body, raw) = post(&h, &format!("{base}/close"), json!({}));
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            (&body["browser"]["available"], &body["browser"]["open"]),
            (&json!(true), &json!(false)),
            "{raw}"
        );
        assert!(
            body["browser"]["version"].as_u64().unwrap() >= stood,
            "{raw}"
        );
        let closed_at = body["browser"]["version"].as_u64().unwrap();
        let (_, shown, _) = get(&h, &format!("/api/v1/chat/{id}"));
        assert_eq!(shown["live"]["browser"], false);
        let (code, body, raw) = post(&h, &format!("{base}/nav"), json!({"action": "reload"}));
        assert_eq!(code, 409, "{raw}");
        assert_eq!(body["error"], "No browser is open in this session");
        let (code, body, raw) = get(
            &h,
            &format!("{base}/poll?version={closed_at}&seq=0&wait=0.2"),
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            (&body["browser"]["open"], &body["frame"]),
            (&json!(false), &Value::Null),
            "{raw}"
        );

        // Opened again from the tab, as large as its panel, at an address.
        let (code, body, raw) = post(
            &h,
            &format!("{base}/open"),
            json!({"url": format!("{}/two", pages.url()), "width": 800, "height": 500, "fit": true}),
        );
        assert_eq!(code, 200, "{raw}");
        let b = &body["browser"];
        assert_eq!(
            (&b["open"], &b["width"], &b["height"], &b["fit"]),
            (&json!(true), &json!(800), &json!(500), &json!(true)),
            "{raw}"
        );
        assert!(b["version"].as_u64().unwrap() > closed_at, "{raw}");
        wait_state(&h, &base, "the second page again", |b| b["title"] == "Two");

        // The session is put away, and its browser ends with it.
        h.chats
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .archive(&id)
            .unwrap();
        let (_, body, _) = get(&h, &base);
        assert_eq!(
            body["browser"]["open"], false,
            "the session's end is its browser's"
        );
    }
}
