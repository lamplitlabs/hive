//! One session's browser: the process, the pages open in it, what they
//! show, and what the owner does there from the console.
//!
//! The reading thread of the connection keeps [`State`] current from the
//! browser's events and never waits for anything; everything that asks
//! the browser a question runs on the caller's thread. Nothing is sent to
//! the browser while the state is locked: a browser whose pipe to us is
//! full waits for the reading thread, which may be waiting for that lock.

use crate::cdp::{CallError, Conn, Event};
use crate::chrome::{self, Found, Launch};
use crate::guard::{self, Actor, Kind, Policy};
use crate::keys;
use crate::outline::Refs;
use crate::page_js;
use base64::Engine as _;
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use url::Url;

/// The smallest and largest page a session's browser shows.
pub const MIN_SIZE: (u32, u32) = (320, 240);
pub const MAX_SIZE: (u32, u32) = (2560, 1600);
/// The page's size when nobody chose one.
pub const DEFAULT_SIZE: (u32, u32) = (1280, 800);
/// Device pixels per CSS pixel: pictures sharp on the owner's screen.
pub const SCALE: u32 = 2;
/// A browser nobody used or looked at for this long is closed.
pub const IDLE_CLOSE: Duration = Duration::from_secs(30 * 60);

/// How long one question to the browser may take.
pub(crate) const CALL: Duration = Duration::from_secs(10);
/// The page is filmed until nobody has asked for a picture for this long.
const CAST_IDLE: Duration = Duration::from_secs(5);
/// A page is asked for its title until nobody has used it for this long.
const WATCH: Duration = Duration::from_secs(10);
const CONSOLE_KEEP: usize = 200;
const TICK: Duration = Duration::from_millis(500);

/// What starting a session's browser needs.
#[derive(Clone)]
pub struct Config {
    pub found: Found,
    /// The browser's profile folder: kept for the session, so a sign-in
    /// outlives a closed browser.
    pub profile: PathBuf,
    /// Where a file the page downloads lands.
    pub downloads: PathBuf,
    pub width: u32,
    pub height: u32,
    /// Whether the page's size follows the console's panel.
    pub fit: bool,
    pub policy: Policy,
    /// Where this browser's state version starts: past the last one the
    /// session's console saw.
    pub version: u64,
}

/// A picture of the page.
#[derive(Clone)]
pub struct Frame {
    pub seq: u64,
    /// The CSS size of what it shows.
    pub width: u32,
    pub height: u32,
    /// The JPEG, in base64 as the browser sent it.
    pub data: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialog {
    pub kind: String,
    pub message: String,
    pub default: String,
}

pub(crate) struct Page {
    pub(crate) target: String,
    pub(crate) session: String,
    pub(crate) url: String,
    pub(crate) title: String,
    /// The title was read from the page itself since it last moved.
    titled: bool,
    pub(crate) loading: bool,
    /// Counts the page's finished loads, so a wait can tell a new one.
    pub(crate) loads: u64,
    /// Counts moves of the page to another document.
    pub(crate) moves: u64,
    pub(crate) can_back: bool,
    pub(crate) can_forward: bool,
    pub(crate) dialog: Option<Dialog>,
    pub(crate) refs: Refs,
    pub(crate) console: VecDeque<String>,
    child_frames: HashSet<String>,
    /// A press on a dropdown was kept from the page: so is its release.
    swallow_up: bool,
    buttons: u8,
}

impl Page {
    fn new(target: &str, session: &str, url: &str, title: &str) -> Self {
        Page {
            target: target.to_string(),
            session: session.to_string(),
            url: url.to_string(),
            title: title.to_string(),
            titled: false,
            loading: false,
            loads: 0,
            moves: 0,
            can_back: false,
            can_forward: false,
            dialog: None,
            refs: Refs::default(),
            console: VecDeque::new(),
            child_frames: HashSet::new(),
            swallow_up: false,
            buttons: 0,
        }
    }

    fn note(&mut self, line: String) {
        let line: String = line.chars().take(600).collect();
        if self.console.len() >= CONSOLE_KEEP {
            self.console.pop_front();
        }
        self.console.push_back(line);
    }
}

pub(crate) struct State {
    pub(crate) version: u64,
    pub(crate) closed: bool,
    pub(crate) pages: Vec<Page>,
    /// The target id of the page in front.
    pub(crate) current: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) fit: bool,
    pub(crate) scheme: String,
    /// How many of the agent's actions run right now.
    agent: u32,
    /// Who touched the page last.
    pub(crate) actor: Actor,
    pub(crate) policy: Policy,
    frame: Option<Frame>,
    /// The session of the page being filmed.
    cast: Option<String>,
    last_poll: Instant,
    last_used: Instant,
    /// Pages the rules kept from opening since the agent last asked:
    /// the address and why.
    pub(crate) refused: Vec<(String, String)>,
    /// Files the pages downloaded since the agent last asked.
    pub(crate) downloaded: Vec<String>,
    downloading: Vec<(String, String)>,
    user_agent: String,
    /// What runs, for the console: `Chromium 159`.
    engine: String,
}

impl State {
    pub(crate) fn page(&self, session: &str) -> Option<&Page> {
        self.pages.iter().find(|p| p.session == session)
    }

    pub(crate) fn page_mut(&mut self, session: &str) -> Option<&mut Page> {
        self.pages.iter_mut().find(|p| p.session == session)
    }

    pub(crate) fn front(&self) -> Option<&Page> {
        self.pages.iter().find(|p| p.target == self.current)
    }
}

pub(crate) struct Shared {
    pub(crate) state: Mutex<State>,
    pub(crate) changed: Condvar,
    pub(crate) mac: bool,
    downloads: PathBuf,
}

impl Shared {
    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn bump(&self, st: &mut State) {
        st.version += 1;
        self.changed.notify_all();
    }
}

/// Pictures are numbered across every browser of this process, so a
/// console that saw one browser's pictures takes the next browser's as newer.
static FRAME_SEQ: AtomicU64 = AtomicU64::new(0);

/// Commands to send once the state is unlocked: method, parameters, session.
type Out = Vec<(&'static str, Value, String)>;

fn flush(conn: &Conn, out: Out) {
    for (method, params, session) in out {
        conn.send(method, params, &session);
    }
}

/// What the state is while no browser runs, in the same shape.
pub fn closed_state(available: bool, why: &str, size: (u32, u32), version: u64) -> Value {
    json!({
        "available": available, "why": why, "open": false,
        "url": "", "title": "", "loading": false, "can_back": false, "can_forward": false,
        "width": size.0, "height": size.1, "fit": true, "agent": false, "dialog": null,
        "tabs": [], "engine": "", "scheme": "auto", "version": version,
    })
}

fn state_json(st: &State) -> Value {
    if st.closed {
        return closed_state(true, "", (st.width, st.height), st.version);
    }
    let front = st.front();
    json!({
        "available": true, "why": "", "open": true,
        "url": front.map(|p| shown_url(&p.url)).unwrap_or_default(),
        "title": front.map(|p| p.title.clone()).unwrap_or_default(),
        "loading": front.is_some_and(|p| p.loading),
        "can_back": front.is_some_and(|p| p.can_back),
        "can_forward": front.is_some_and(|p| p.can_forward),
        "width": st.width, "height": st.height, "fit": st.fit,
        "agent": st.agent > 0,
        "dialog": front.and_then(|p| p.dialog.as_ref()).map(|d| json!({"kind": d.kind, "message": d.message, "default": d.default})),
        "tabs": st.pages.iter().map(|p| json!({
            "id": p.target, "title": p.title, "url": shown_url(&p.url), "current": p.target == st.current,
        })).collect::<Vec<_>>(),
        "engine": st.engine, "scheme": st.scheme, "version": st.version,
    })
}

/// A blank page shows no address.
fn shown_url(url: &str) -> String {
    if url == "about:blank" {
        String::new()
    } else {
        url.to_string()
    }
}

fn clamp_size(width: u32, height: u32) -> (u32, u32) {
    (
        width.clamp(MIN_SIZE.0, MAX_SIZE.0),
        height.clamp(MIN_SIZE.1, MAX_SIZE.1),
    )
}

fn cast_start(st: &mut State, out: &mut Out) {
    let Some(session) = st.front().map(|p| p.session.clone()) else {
        return;
    };
    out.push((
        "Page.startScreencast",
        json!({"format": "jpeg", "quality": 72, "everyNthFrame": 1,
               "maxWidth": st.width * SCALE, "maxHeight": st.height * SCALE}),
        session.clone(),
    ));
    st.cast = Some(session);
}

fn cast_stop(st: &mut State, out: &mut Out) {
    if let Some(session) = st.cast.take() {
        out.push(("Page.stopScreencast", json!({}), session));
    }
    // What was filmed says nothing about the page once filming stops.
    st.frame = None;
}

/// Films the page in front when a page is being filmed at all.
fn cast_follow(st: &mut State, out: &mut Out) {
    if st.cast.is_none() {
        return;
    }
    let front = st.front().map(|p| p.session.clone());
    if st.cast != front {
        cast_stop(st, out);
        cast_start(st, out);
    }
}

fn page_setup(st: &State, session: &str, out: &mut Out) {
    let s = || session.to_string();
    out.push(("Page.enable", json!({}), s()));
    out.push(("Runtime.enable", json!({}), s()));
    out.push(("Log.enable", json!({}), s()));
    out.push((
        "Emulation.setDeviceMetricsOverride",
        json!({"width": st.width, "height": st.height, "deviceScaleFactor": 0, "mobile": false}),
        s(),
    ));
    if !st.user_agent.is_empty() {
        out.push((
            "Emulation.setUserAgentOverride",
            json!({"userAgent": st.user_agent}),
            s(),
        ));
    }
    // No `Emulation.setFocusEmulationEnabled` here: sent while a page's
    // first load is under way it crashes the page (Chromium 159, headless
    // shell), and a page of a browser without a window has the focus
    // anyway, in every tab.
    if st.scheme != "auto" {
        out.push(("Emulation.setEmulatedMedia", scheme_media(&st.scheme), s()));
    }
}

fn scheme_media(scheme: &str) -> Value {
    let value = if scheme == "auto" { "" } else { scheme };
    json!({"features": [{"name": "prefers-color-scheme", "value": value}]})
}

fn refusal_page(url: &str, words: &str) -> String {
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Not opened</title>\
         <body style=\"font:16px/1.5 system-ui,sans-serif;margin:12vh auto;max-width:34rem;padding:0 1.5rem;color:#1f2933\">\
         <h1 style=\"font-size:1.4rem\">This page was not opened</h1><p>{}</p>\
         <p style=\"color:#52606d;word-break:break-all\">{}</p></body>",
        esc(&capitalised(words)),
        esc(url)
    )
}

fn capitalised(words: &str) -> String {
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => format!(
            "{}{}.",
            first.to_uppercase(),
            chars.as_str().trim_end_matches('.')
        ),
        None => String::new(),
    }
}

fn console_line(kind: &str, params: &Value) -> String {
    let args: Vec<String> = params["args"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| match a.get("value") {
            Some(Value::String(s)) => s.clone(),
            Some(v) if !v.is_null() => v.to_string(),
            _ => a["description"]
                .as_str()
                .unwrap_or(a["type"].as_str().unwrap_or(""))
                .to_string(),
        })
        .collect();
    format!("[{kind}] {}", args.join(" "))
}

fn handle(shared: &Arc<Shared>, conn: &Conn, pid: i32, event: Event) {
    let (method, params, session) = match event {
        Event::Message {
            method,
            params,
            session,
        } => (method, params, session),
        Event::Closed => {
            {
                let mut st = shared.lock();
                st.closed = true;
                st.frame = None;
                st.cast = None;
                shared.bump(&mut st);
            }
            // The last thing this thread does: whatever is left of the
            // browser's process group goes, and the process is collected.
            chrome::kill(pid);
            chrome::wait(pid);
            return;
        }
    };
    let mut out: Out = Vec::new();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    match method.as_str() {
        "Fetch.requestPaused" => {
            let id = text(&params["requestId"]);
            let url = text(&params["request"]["url"]);
            let frame = text(&params["frameId"]);
            let mut st = shared.lock();
            let top = params["resourceType"] == "Document"
                && !st.pages.iter().any(|p| p.child_frames.contains(&frame));
            let kind = if top { Kind::Page } else { Kind::Part };
            match st.policy.request(&url, kind, st.actor) {
                Ok(()) => {
                    // Where the owner goes themself is allowed from then on.
                    if top
                        && st.actor == Actor::Owner
                        && let Ok(u) = Url::parse(&url)
                        && matches!(u.scheme(), "http" | "https")
                    {
                        st.policy.allow_host(&guard::host_of(&u));
                    }
                    out.push((
                        "Fetch.continueRequest",
                        json!({"requestId": id}),
                        String::new(),
                    ));
                }
                Err(refusal) if top => {
                    let words = refusal.words();
                    let body = base64::engine::general_purpose::STANDARD
                        .encode(refusal_page(&url, &words));
                    out.push((
                        "Fetch.fulfillRequest",
                        json!({"requestId": id, "responseCode": 403,
                               "responseHeaders": [{"name": "Content-Type", "value": "text/html; charset=utf-8"}],
                               "body": body}),
                        String::new(),
                    ));
                    if st.refused.len() >= 8 {
                        st.refused.remove(0);
                    }
                    st.refused.push((url, words));
                }
                Err(_) => {
                    out.push((
                        "Fetch.failRequest",
                        json!({"requestId": id, "errorReason": "BlockedByClient"}),
                        String::new(),
                    ));
                }
            }
        }
        "Target.attachedToTarget" => {
            let info = &params["targetInfo"];
            if info["type"] == "page" {
                let target = text(&info["targetId"]);
                let page_session = text(&params["sessionId"]);
                let mut st = shared.lock();
                if !st.pages.iter().any(|p| p.target == target) {
                    st.pages.push(Page::new(
                        &target,
                        &page_session,
                        &text(&info["url"]),
                        &text(&info["title"]),
                    ));
                    // A page that opens comes to the front.
                    st.current = target.clone();
                    page_setup(&st, &page_session, &mut out);
                    out.push((
                        "Target.activateTarget",
                        json!({"targetId": target}),
                        String::new(),
                    ));
                    cast_follow(&mut st, &mut out);
                    shared.bump(&mut st);
                }
            }
        }
        "Target.detachedFromTarget" => {
            let gone = text(&params["sessionId"]);
            let mut st = shared.lock();
            if let Some(at) = st.pages.iter().position(|p| p.session == gone) {
                let page = st.pages.remove(at);
                if st.current == page.target {
                    st.current = st
                        .pages
                        .last()
                        .map(|p| p.target.clone())
                        .unwrap_or_default();
                }
                if st.pages.is_empty() && !st.closed {
                    // A browser with no page shows nothing: it gets a blank one.
                    out.push((
                        "Target.createTarget",
                        json!({"url": "about:blank"}),
                        String::new(),
                    ));
                }
                if st.cast.as_deref() == Some(gone.as_str()) {
                    st.cast = None;
                    st.frame = None;
                    if !st.pages.is_empty() {
                        cast_start(&mut st, &mut out);
                    }
                }
                shared.bump(&mut st);
            }
        }
        "Target.targetInfoChanged" => {
            let info = &params["targetInfo"];
            let target = text(&info["targetId"]);
            let mut st = shared.lock();
            if let Some(page) = st.pages.iter_mut().find(|p| p.target == target) {
                // The browser reports a page's title late, and first as its
                // address: the page is asked itself ([`title`]), and this
                // one stands only until it has answered.
                let (url, title) = (text(&info["url"]), text(&info["title"]));
                let title = if page.titled {
                    page.title.clone()
                } else {
                    title
                };
                if page.url != url || page.title != title {
                    page.url = url;
                    page.title = title;
                    shared.bump(&mut st);
                }
            }
        }
        "Page.frameAttached" => {
            let mut st = shared.lock();
            if let Some(page) = st.page_mut(&session) {
                page.child_frames.insert(text(&params["frameId"]));
            }
        }
        "Page.frameDetached" => {
            let mut st = shared.lock();
            if let Some(page) = st.page_mut(&session) {
                page.child_frames
                    .remove(params["frameId"].as_str().unwrap_or_default());
            }
        }
        "Page.frameNavigated" => {
            let frame = &params["frame"];
            let mut st = shared.lock();
            if let Some(page) = st.page_mut(&session) {
                if frame.get("parentId").and_then(Value::as_str).is_some() {
                    page.child_frames.insert(text(&frame["id"]));
                } else {
                    page.url = text(&frame["url"]);
                    page.titled = false;
                    page.moves += 1;
                    // The names read on the page that was left stand for nothing now.
                    page.refs.clear();
                    shared.bump(&mut st);
                }
            }
        }
        "Page.navigatedWithinDocument" => {
            let mut st = shared.lock();
            if let Some(page) = st.page_mut(&session)
                && !page
                    .child_frames
                    .contains(params["frameId"].as_str().unwrap_or_default())
            {
                page.url = text(&params["url"]);
                shared.bump(&mut st);
            }
            history(shared, conn, &session);
            title(shared, conn, &session);
        }
        "Page.frameStartedLoading" | "Page.frameStoppedLoading" => {
            let started = method.ends_with("StartedLoading");
            let mut st = shared.lock();
            let mut main = false;
            if let Some(page) = st.page_mut(&session)
                && !page
                    .child_frames
                    .contains(params["frameId"].as_str().unwrap_or_default())
            {
                main = true;
                page.loading = started;
                if !started {
                    page.loads += 1;
                }
                shared.bump(&mut st);
            }
            drop(st);
            if main && !started {
                history(shared, conn, &session);
                title(shared, conn, &session);
            }
        }
        "Page.domContentEventFired" | "Page.loadEventFired" => title(shared, conn, &session),
        "Page.javascriptDialogOpening" => {
            let mut st = shared.lock();
            if let Some(page) = st.page_mut(&session) {
                page.dialog = Some(Dialog {
                    kind: text(&params["type"]),
                    message: text(&params["message"]),
                    default: text(&params["defaultPrompt"]),
                });
                shared.bump(&mut st);
            }
        }
        "Page.javascriptDialogClosed" => {
            let mut st = shared.lock();
            if let Some(page) = st.page_mut(&session) {
                page.dialog = None;
                shared.bump(&mut st);
            }
        }
        "Page.screencastFrame" => {
            out.push((
                "Page.screencastFrameAck",
                json!({"sessionId": params["sessionId"]}),
                session.clone(),
            ));
            let mut st = shared.lock();
            if st.cast.as_deref() == Some(session.as_str()) {
                st.frame = Some(Frame {
                    seq: FRAME_SEQ.fetch_add(1, Ordering::SeqCst) + 1,
                    width: params["metadata"]["deviceWidth"]
                        .as_f64()
                        .unwrap_or(0.0)
                        .round() as u32,
                    height: params["metadata"]["deviceHeight"]
                        .as_f64()
                        .unwrap_or(0.0)
                        .round() as u32,
                    data: text(&params["data"]),
                });
                shared.changed.notify_all();
            }
        }
        "Runtime.consoleAPICalled" => {
            let kind = text(&params["type"]);
            let mut st = shared.lock();
            if let Some(page) = st.page_mut(&session) {
                page.note(console_line(&kind, &params));
            }
        }
        "Runtime.exceptionThrown" => {
            let details = &params["exceptionDetails"];
            let what = details["exception"]["description"]
                .as_str()
                .unwrap_or(details["text"].as_str().unwrap_or("an error"))
                .to_string();
            let mut st = shared.lock();
            if let Some(page) = st.page_mut(&session) {
                page.note(format!("[exception] {what}"));
            }
        }
        "Log.entryAdded" => {
            let entry = &params["entry"];
            let level = text(&entry["level"]);
            if level == "error" || level == "warning" {
                let mut line = format!("[{level}] {}", text(&entry["text"]));
                if let Some(url) = entry["url"].as_str().filter(|u| !u.is_empty()) {
                    line.push_str(&format!(" ({url})"));
                }
                let mut st = shared.lock();
                if let Some(page) = st.page_mut(&session) {
                    page.note(line);
                }
            }
        }
        "Inspector.targetCrashed" => {
            let mut st = shared.lock();
            if let Some(page) = st.page_mut(&session) {
                page.note("[error] the page crashed; reload it".to_string());
                page.loading = false;
                shared.bump(&mut st);
            }
        }
        "Browser.downloadWillBegin" => {
            let mut st = shared.lock();
            st.downloading
                .push((text(&params["guid"]), text(&params["suggestedFilename"])));
        }
        "Browser.downloadProgress" => {
            let state = text(&params["state"]);
            if state == "completed" || state == "canceled" {
                let guid = text(&params["guid"]);
                let mut st = shared.lock();
                if let Some(at) = st.downloading.iter().position(|d| d.0 == guid) {
                    let (_, name) = st.downloading.remove(at);
                    if state == "completed" {
                        // The browser saves under its own id: the file gets its name back.
                        let from = shared.downloads.join(&guid);
                        let safe: String = name
                            .chars()
                            .map(|c| {
                                if c == '/' || c == '\\' || c.is_control() {
                                    '_'
                                } else {
                                    c
                                }
                            })
                            .collect();
                        let safe = if safe.trim_matches('.').is_empty() {
                            guid.clone()
                        } else {
                            safe
                        };
                        let to = shared.downloads.join(&safe);
                        let landed = if from.exists() && std::fs::rename(&from, &to).is_ok()
                            || to.exists()
                        {
                            to
                        } else {
                            from
                        };
                        st.downloaded.push(landed.display().to_string());
                    }
                }
            }
        }
        _ => {}
    }
    flush(conn, out);
}

/// Asks where the page stands in its history; the answer sets whether
/// back and forward lead anywhere.
fn history(shared: &Arc<Shared>, conn: &Conn, session: &str) {
    let shared = shared.clone();
    let of = session.to_string();
    conn.send_with(
        "Page.getNavigationHistory",
        json!({}),
        session,
        move |answer| {
            let Ok(answer) = answer else {
                return;
            };
            let at = answer["currentIndex"].as_i64().unwrap_or(0);
            let count = answer["entries"].as_array().map_or(0, Vec::len) as i64;
            let mut st = shared.lock();
            if let Some(page) = st.page_mut(&of) {
                let (back, forward) = (at > 0, at + 1 < count);
                if (page.can_back, page.can_forward) != (back, forward) {
                    page.can_back = back;
                    page.can_forward = forward;
                    shared.bump(&mut st);
                }
            }
        },
    );
}

/// Asks the page for its title; the answer sets it.
fn title(shared: &Arc<Shared>, conn: &Conn, session: &str) {
    let shared = shared.clone();
    let of = session.to_string();
    conn.send_with(
        "Runtime.evaluate",
        json!({"expression": "document.title", "returnByValue": true}),
        session,
        move |answer| {
            let Ok(answer) = answer else {
                return;
            };
            let Some(title) = answer["result"]["value"].as_str() else {
                return;
            };
            let mut st = shared.lock();
            if let Some(page) = st.page_mut(&of) {
                let changed = page.title != title;
                page.titled = true;
                if changed {
                    page.title = title.chars().take(300).collect();
                    shared.bump(&mut st);
                }
            }
        },
    );
}

/// Passes the owner's input on to a page in order, holding the newest
/// event back so that it can be waited for.
///
/// The browser takes input events one after another and answers each
/// once the page has taken it, but a question to the page (what is
/// selected, what is under the pointer) goes to the page by another way
/// and can overtake them. So before such a question, and at the end of
/// every batch, the last event is sent as a question of its own and its
/// answer is waited for: everything before it has then been taken too.
struct Typist<'a> {
    browser: &'a Browser,
    session: &'a str,
    held: Option<(&'static str, Value)>,
}

impl Typist<'_> {
    fn send(&mut self, method: &'static str, params: Value) {
        if let Some((m, p)) = self.held.replace((method, params)) {
            self.browser.conn.send(m, p, self.session);
        }
    }

    /// Sends what is held and waits until the page has taken it. A page
    /// that is busy, or that a click made show a message, is not waited
    /// for beyond a moment: the input is with the browser either way.
    fn settle(&mut self) {
        if let Some((m, p)) = self.held.take() {
            let _ = self.browser.ask(self.session, m, p, Duration::from_secs(3));
        }
    }
}

/// A session's browser. Dropping it closes it.
pub struct Browser {
    pub(crate) shared: Arc<Shared>,
    pub(crate) conn: Conn,
    pid: i32,
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Browser")
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

/// While it lives the state says the agent is using the page.
pub struct Acting(Arc<Shared>);

impl Drop for Acting {
    fn drop(&mut self) {
        let mut st = self.0.lock();
        st.agent = st.agent.saturating_sub(1);
        self.0.bump(&mut st);
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.close();
    }
}

impl Browser {
    /// Starts the browser and waits for its first page.
    pub fn start(cfg: &Config) -> Result<Browser, String> {
        std::fs::create_dir_all(&cfg.profile)
            .and_then(|()| std::fs::create_dir_all(&cfg.downloads))
            .map_err(|e| format!("the browser's folders cannot be made: {e}"))?;
        let mut no_sandbox = chrome::is_root();
        loop {
            match Self::start_once(cfg, no_sandbox) {
                Ok(browser) => return Ok(browser),
                // A Linux that gives a program no way to build Chromium's
                // sandbox: the browser says so and ends. It runs without.
                Err(e)
                    if cfg!(target_os = "linux")
                        && !no_sandbox
                        && e.to_lowercase().contains("sandbox") =>
                {
                    no_sandbox = true;
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn start_once(cfg: &Config, no_sandbox: bool) -> Result<Browser, String> {
        let (width, height) = clamp_size(cfg.width, cfg.height);
        let log = cfg.profile.join("hive-browser.log");
        let closed: Vec<u16> = crate::guard::closed_ports().into_iter().collect();
        let args = chrome::arguments(&Launch {
            found: &cfg.found,
            profile: &cfg.profile,
            width,
            height,
            scale: SCALE,
            local_only: cfg.policy.local_only,
            no_sandbox,
            closed_ports: &closed,
        });
        let started = chrome::start(
            &cfg.found.program,
            &args,
            &chrome::environment(),
            &cfg.profile,
            &log,
        )?;
        let pid = started.pid;
        let now = Instant::now();
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                version: cfg.version,
                closed: false,
                pages: Vec::new(),
                current: String::new(),
                width,
                height,
                fit: cfg.fit,
                scheme: "auto".to_string(),
                agent: 0,
                actor: Actor::Agent,
                policy: cfg.policy.clone(),
                frame: None,
                cast: None,
                last_poll: now,
                last_used: now,
                refused: Vec::new(),
                downloaded: Vec::new(),
                downloading: Vec::new(),
                user_agent: String::new(),
                engine: String::new(),
            }),
            changed: Condvar::new(),
            mac: cfg!(target_os = "macos"),
            downloads: cfg.downloads.clone(),
        });
        let for_events = shared.clone();
        let conn = Conn::start(started.commands, started.answers, move |conn, event| {
            handle(&for_events, conn, pid, event)
        })
        .map_err(|e| {
            chrome::kill(pid);
            chrome::wait(pid);
            format!("the browser's reading thread did not start: {e}")
        })?;
        let browser = Browser { shared, conn, pid };
        // From here a failure drops `browser`, which ends the process.
        let fail = |what: &str, e: CallError| -> String {
            let said = chrome::last_log_line(&log);
            let why = if said.is_empty() { e.words() } else { said };
            format!("The browser did not start ({what}): {why}")
        };
        let ask = |method: &str, params: Value| browser.conn.call(method, params, "", CALL);
        let version =
            ask("Browser.getVersion", json!({})).map_err(|e| fail("it gave no answer", e))?;
        {
            let product = version["product"].as_str().unwrap_or("Chromium");
            let mut st = browser.shared.lock();
            st.engine = match product.split_once('/') {
                Some((_, number)) => {
                    format!("Chromium {}", number.split('.').next().unwrap_or(number))
                }
                None => product.to_string(),
            };
            // Sites treat a browser that calls itself headless as a robot.
            st.user_agent = version["userAgent"]
                .as_str()
                .unwrap_or_default()
                .replace("HeadlessChrome", "Chrome");
        }
        // Every request of every page, frame and worker is shown to the
        // rules before it leaves: set before any page is looked at.
        ask("Fetch.enable", json!({"patterns": [{"urlPattern": "*"}]}))
            .map_err(|e| fail("its requests cannot be watched", e))?;
        let _ = ask(
            "Browser.setDownloadBehavior",
            json!({"behavior": "allowAndName", "downloadPath": cfg.downloads, "eventsEnabled": true}),
        );
        ask("Target.setDiscoverTargets", json!({"discover": true}))
            .map_err(|e| fail("its pages cannot be followed", e))?;
        ask(
            "Target.setAutoAttach",
            json!({"autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true,
                   "filter": [{"type": "page"}, {"exclude": true}]}),
        )
        .map_err(|e| fail("its pages cannot be reached", e))?;
        if !browser.wait_for(Duration::from_secs(3), |st| !st.pages.is_empty()) {
            let _ = ask("Target.createTarget", json!({"url": "about:blank"}));
            if !browser.wait_for(CALL, |st| !st.pages.is_empty()) {
                return Err(fail(
                    "it opened no page",
                    CallError::Timeout("first page".into()),
                ));
            }
        }
        browser.tick();
        Ok(browser)
    }

    /// Waits until `done` holds of the state, or the time is over, or the
    /// browser has closed; whether it held.
    pub(crate) fn wait_for(&self, limit: Duration, done: impl Fn(&State) -> bool) -> bool {
        let deadline = Instant::now() + limit;
        let mut st = self.shared.lock();
        loop {
            if done(&st) {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if st.closed || left.is_zero() {
                return false;
            }
            st = self
                .shared
                .changed
                .wait_timeout(st, left.min(Duration::from_millis(100)))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// The thread that stops filming a page nobody looks at and closes a
    /// browser nobody uses.
    fn tick(&self) {
        let shared = Arc::downgrade(&self.shared);
        let conn = self.conn.clone();
        let _ = std::thread::Builder::new()
            .name("hive-browser-tick".to_string())
            .spawn(move || {
                loop {
                    std::thread::sleep(TICK);
                    let Some(shared) = shared.upgrade() else {
                        return;
                    };
                    let mut out: Out = Vec::new();
                    let mut idle = false;
                    let mut watched = None;
                    {
                        let mut st = shared.lock();
                        if st.closed {
                            return;
                        }
                        // A page changes its title whenever it likes: while
                        // somebody looks at it or uses it, it is asked.
                        if st.last_poll.elapsed() < CAST_IDLE || st.last_used.elapsed() < WATCH {
                            watched = st
                                .front()
                                .filter(|p| p.dialog.is_none())
                                .map(|p| p.session.clone());
                        }
                        if st.cast.is_some() && st.last_poll.elapsed() > CAST_IDLE {
                            cast_stop(&mut st, &mut out);
                        }
                        if st.agent == 0
                            && st.last_used.elapsed() > IDLE_CLOSE
                            && st.last_poll.elapsed() > IDLE_CLOSE
                        {
                            idle = true;
                        }
                    }
                    flush(&conn, out);
                    if let Some(session) = watched {
                        title(&shared, &conn, &session);
                    }
                    if idle {
                        conn.send("Browser.close", json!({}), "");
                        std::thread::sleep(Duration::from_secs(2));
                        conn.shutdown();
                        return;
                    }
                }
            });
    }

    pub fn is_open(&self) -> bool {
        !self.shared.lock().closed
    }

    /// Waits up to `limit` for the browser to end; whether it has.
    pub fn wait_closed(&self, limit: Duration) -> bool {
        self.wait_for(limit, |st| st.closed)
    }

    /// The page's size, and whether it follows the console's panel.
    pub fn size(&self) -> (u32, u32, bool) {
        let st = self.shared.lock();
        (st.width, st.height, st.fit)
    }

    #[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
    pub(crate) fn pid(&self) -> i32 {
        self.pid
    }

    pub fn version(&self) -> u64 {
        self.shared.lock().version
    }

    /// Where the browser stands, as the console reads it.
    pub fn state(&self) -> Value {
        state_json(&self.shared.lock())
    }

    /// The state and, when there is one newer than `seq`, a picture of
    /// the page: at once when the state is not at `version` or such a
    /// picture exists, else when either comes, else after `wait`. The
    /// page is filmed for as long as somebody keeps asking.
    pub fn poll(&self, version: u64, seq: u64, wait: Duration) -> (Value, Option<Frame>) {
        let deadline = Instant::now() + wait;
        let mut out: Out = Vec::new();
        {
            let mut st = self.shared.lock();
            st.last_poll = Instant::now();
            if !st.closed && st.cast.is_none() && !st.pages.is_empty() {
                cast_start(&mut st, &mut out);
            }
        }
        flush(&self.conn, out);
        let mut st = self.shared.lock();
        loop {
            st.last_poll = Instant::now();
            let newer = st.frame.as_ref().filter(|f| f.seq > seq).cloned();
            let left = deadline.saturating_duration_since(Instant::now());
            if st.closed || st.version != version || newer.is_some() || left.is_zero() {
                return (state_json(&st), newer);
            }
            st = self
                .shared
                .changed
                .wait_timeout(st, left.min(Duration::from_secs(1)))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// Marks the agent as using the page until the guard is dropped.
    pub fn acting(&self) -> Acting {
        let mut st = self.shared.lock();
        st.agent += 1;
        st.actor = Actor::Agent;
        st.last_used = Instant::now();
        self.shared.bump(&mut st);
        Acting(self.shared.clone())
    }

    pub(crate) fn touch(&self) {
        self.shared.lock().last_used = Instant::now();
    }

    fn owner(&self) {
        let mut st = self.shared.lock();
        st.actor = Actor::Owner;
        st.last_used = Instant::now();
    }

    /// Allows a web site as a page for the rest of the session.
    pub fn allow_host(&self, host: &str) {
        self.shared.lock().policy.allow_host(host);
    }

    /// Whether `host` opens as a page without asking.
    pub fn host_allowed(&self, host: &str) -> bool {
        self.shared.lock().policy.host_allowed(host)
    }

    /// The web sites allowed as pages so far, as the policy holds them:
    /// what the session's next browser starts with.
    pub fn allowed_hosts(&self) -> std::collections::BTreeSet<String> {
        self.shared.lock().policy.allowed.clone()
    }

    /// The session of the page in front and whether it shows a dialog.
    pub(crate) fn front(&self) -> Result<(String, Option<Dialog>), String> {
        let st = self.shared.lock();
        if st.closed {
            return Err("the browser has closed".to_string());
        }
        st.front()
            .map(|p| (p.session.clone(), p.dialog.clone()))
            .ok_or_else(|| "the browser has no page open".to_string())
    }

    pub(crate) fn dialog_open(&self, session: &str) -> bool {
        self.shared
            .lock()
            .page(session)
            .is_some_and(|p| p.dialog.is_some())
    }

    /// Asks the page's browser something; gives up early when the page
    /// shows a dialog, which keeps it from answering.
    pub(crate) fn ask(
        &self,
        session: &str,
        method: &str,
        params: Value,
        limit: Duration,
    ) -> Result<Value, CallError> {
        self.conn.call_until(method, params, session, limit, &|| {
            self.dialog_open(session)
        })
    }

    /// Runs one of Hive's page scripts (a function, as text) with
    /// `args` and gives back what it returned.
    pub(crate) fn script(
        &self,
        session: &str,
        function: &str,
        args: &[Value],
        limit: Duration,
    ) -> Result<Value, CallError> {
        let expression = format!(
            "({function}).apply(null, {})",
            serde_json::to_string(args).unwrap_or_else(|_| "[]".to_string())
        );
        let answer = self.ask(
            session,
            "Runtime.evaluate",
            json!({"expression": expression, "returnByValue": true}),
            limit,
        )?;
        if let Some(details) = answer.get("exceptionDetails") {
            return Err(CallError::Failed(
                details["exception"]["description"]
                    .as_str()
                    .unwrap_or("the page's script failed")
                    .to_string(),
            ));
        }
        Ok(answer["result"]["value"].clone())
    }

    /// Whether `url` may open as a page for `actor`; the refusal's words
    /// when not. The owner going to a site allows it from then on.
    pub fn check(&self, url: &Url, actor: Actor) -> Result<(), String> {
        let mut st = self.shared.lock();
        st.policy
            .request(url.as_str(), Kind::Page, actor)
            .map_err(|r| r.words())?;
        if actor == Actor::Owner && matches!(url.scheme(), "http" | "https") {
            st.policy.allow_host(&guard::host_of(url));
        }
        Ok(())
    }

    /// The owner goes to an address (the console's address bar). Does not
    /// wait for the page: the state says when it has loaded.
    pub fn go(&self, url: &Url) -> Result<(), String> {
        self.owner();
        self.check(url, Actor::Owner)?;
        let (session, dialog) = self.front()?;
        if dialog.is_some() {
            return Err("the page shows a message; answer it first".to_string());
        }
        self.conn
            .send("Page.navigate", json!({"url": url.as_str()}), &session);
        Ok(())
    }

    /// Back, forward, reload or stop, for whoever asks.
    pub fn nav(&self, action: &str, actor: Actor) -> Result<(), String> {
        if actor == Actor::Owner {
            self.owner();
        }
        let (session, dialog) = self.front()?;
        if dialog.is_some() {
            return Err("the page shows a message; answer it first".to_string());
        }
        match action {
            "reload" => self.conn.send("Page.reload", json!({}), &session),
            "stop" => self.conn.send("Page.stopLoading", json!({}), &session),
            "back" | "forward" => {
                let history = self
                    .ask(&session, "Page.getNavigationHistory", json!({}), CALL)
                    .map_err(|e| e.words())?;
                let at = history["currentIndex"].as_i64().unwrap_or(0);
                let to = if action == "back" { at - 1 } else { at + 1 };
                let entry = usize::try_from(to)
                    .ok()
                    .and_then(|i| history["entries"].get(i))
                    .and_then(|e| e["id"].as_i64());
                let Some(entry) = entry else {
                    return Err(format!("there is no page to go {action} to"));
                };
                self.conn.send(
                    "Page.navigateToHistoryEntry",
                    json!({"entryId": entry}),
                    &session,
                );
            }
            other => return Err(format!("{other:?} is not back, forward, reload or stop")),
        }
        Ok(())
    }

    /// What the owner did on the page in the console: mouse, wheel, keys
    /// and text, in order. The answer says what the console needs back:
    /// the cursor to show, a dropdown to draw, text that was copied.
    pub fn input(&self, events: &[Value]) -> Result<Value, String> {
        self.owner();
        let (session, dialog) = self.front()?;
        let mut answer = json!({"ok": true});
        if dialog.is_some() {
            // The page takes nothing while its message is up.
            return Ok(answer);
        }
        let mac = self.shared.mac;
        let number = |v: &Value| v.as_f64().unwrap_or(0.0);
        let mut pointer: Option<(f64, f64)> = None;
        let mut page = Typist {
            browser: self,
            session: &session,
            held: None,
        };
        for event in events.iter().take(400) {
            let modifiers = event["modifiers"].as_u64().unwrap_or(0) as u8 & 15;
            match event["type"].as_str().unwrap_or_default() {
                "mouse" => {
                    let (x, y) = (number(&event["x"]), number(&event["y"]));
                    let action = event["action"].as_str().unwrap_or("move");
                    let button = match event["button"].as_str().unwrap_or("none") {
                        b @ ("left" | "right" | "middle") => b,
                        _ => "none",
                    };
                    let bit = match button {
                        "left" => 1u8,
                        "right" => 2,
                        "middle" => 4,
                        _ => 0,
                    };
                    pointer = Some((x, y));
                    if action == "down" && button == "left" {
                        // A dropdown: the console draws its menu, since a
                        // browser without a window draws none.
                        page.settle();
                        let found = self.script(
                            &session,
                            &page_js::select_at(),
                            &[json!(x), json!(y)],
                            Duration::from_secs(2),
                        );
                        if let Ok(mut select) = found
                            && select.is_object()
                        {
                            select["ref"] = json!(format!("at:{x},{y}"));
                            answer["select"] = select;
                            if let Some(page) = self.shared.lock().page_mut(&session) {
                                page.swallow_up = true;
                            }
                            continue;
                        }
                    }
                    let buttons = {
                        let mut st = self.shared.lock();
                        let Some(page) = st.page_mut(&session) else {
                            continue;
                        };
                        if action == "up" && button == "left" && page.swallow_up {
                            page.swallow_up = false;
                            continue;
                        }
                        match action {
                            "down" => page.buttons |= bit,
                            "up" => page.buttons &= !bit,
                            _ => {}
                        }
                        page.buttons
                    };
                    let kind = match action {
                        "down" => "mousePressed",
                        "up" => "mouseReleased",
                        _ => "mouseMoved",
                    };
                    let mut params = json!({
                        "type": kind, "x": x, "y": y, "modifiers": modifiers, "buttons": buttons,
                        "button": if kind == "mouseMoved" { "none" } else { button },
                    });
                    if kind != "mouseMoved" {
                        params["clickCount"] =
                            json!(event["clicks"].as_u64().unwrap_or(1).clamp(1, 3));
                    }
                    page.send("Input.dispatchMouseEvent", params);
                }
                "wheel" => {
                    let (x, y) = (number(&event["x"]), number(&event["y"]));
                    pointer = Some((x, y));
                    page.send(
                        "Input.dispatchMouseEvent",
                        json!({"type": "mouseWheel", "x": x, "y": y, "modifiers": modifiers,
                               "deltaX": number(&event["dx"]).clamp(-4000.0, 4000.0),
                               "deltaY": number(&event["dy"]).clamp(-4000.0, 4000.0)}),
                    );
                }
                "key" => {
                    let down = event["action"].as_str() != Some("up");
                    let key = keys::from_dom(
                        event["key"].as_str().unwrap_or_default(),
                        event["code"].as_str().unwrap_or_default(),
                        event["key_code"].as_u64().unwrap_or(0) as u32,
                        event["text"].as_str().unwrap_or_default(),
                        modifiers,
                    );
                    if key.key.is_empty() || keys::is_paste(&key, mac) {
                        // What was pasted comes as text of its own.
                        continue;
                    }
                    if let Some(which) = keys::copy_or_cut(&key, mac) {
                        if !down {
                            continue;
                        }
                        // The browser has no clipboard of the owner's: what
                        // is selected goes back to the console, which has.
                        page.settle();
                        let selected = self
                            .script(&session, page_js::SELECTION, &[], Duration::from_secs(2))
                            .unwrap_or(Value::Null);
                        let text = selected["text"].as_str().unwrap_or_default();
                        if !text.is_empty() {
                            answer["copied"] = json!(text);
                            if which == 'x' && selected["editable"] == true {
                                let delete = keys::parse("Delete").expect("a named key");
                                for down in [true, false] {
                                    page.send(
                                        "Input.dispatchKeyEvent",
                                        keys::event(&delete, down, false, mac),
                                    );
                                }
                            }
                        }
                        continue;
                    }
                    page.send(
                        "Input.dispatchKeyEvent",
                        keys::event(&key, down, event["repeat"] == true, mac),
                    );
                }
                "text" => {
                    let text: String = event["text"]
                        .as_str()
                        .unwrap_or_default()
                        .chars()
                        .take(200_000)
                        .collect();
                    if !text.is_empty() {
                        page.send("Input.insertText", json!({"text": text}));
                    }
                }
                _ => {}
            }
        }
        // Whoever asks about the page after this call - the next call,
        // the agent - finds everything done here already taken by it.
        page.settle();
        if let Some((x, y)) = pointer
            && let Ok(Value::String(cursor)) = self.script(
                &session,
                &page_js::cursor_at(),
                &[json!(x), json!(y)],
                Duration::from_secs(2),
            )
        {
            answer["cursor"] = json!(cursor);
        }
        Ok(answer)
    }

    /// The owner's choice in a dropdown the console drew: `reference` is
    /// what [`Browser::input`] named it (`at:x,y`).
    pub fn choose(&self, reference: &str, value: &str) -> Result<(), String> {
        self.owner();
        let (session, _) = self.front()?;
        let point = reference
            .strip_prefix("at:")
            .and_then(|p| p.split_once(','))
            .and_then(|(x, y)| {
                Some((x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?))
            });
        let Some((x, y)) = point else {
            return Err("that is not a list the page showed".to_string());
        };
        match self.script(
            &session,
            &page_js::choose_at(),
            &[json!(x), json!(y), json!(value)],
            CALL,
        ) {
            Ok(Value::Bool(true)) => Ok(()),
            Ok(_) => Err("the list is no longer there, or has no such choice".to_string()),
            Err(e) => Err(e.words()),
        }
    }

    /// Sets the page's size, whether it follows the console's panel, and
    /// the colour scheme the page is told the system has.
    pub fn resize(
        &self,
        width: u32,
        height: u32,
        fit: Option<bool>,
        scheme: Option<&str>,
    ) -> Result<(), String> {
        if let Some(s) = scheme
            && !matches!(s, "auto" | "light" | "dark")
        {
            return Err(format!("{s:?} is not auto, light or dark"));
        }
        let (width, height) = clamp_size(width, height);
        let mut out: Out = Vec::new();
        {
            let mut st = self.shared.lock();
            if st.closed {
                return Err("the browser has closed".to_string());
            }
            st.last_used = Instant::now();
            let resized = (st.width, st.height) != (width, height);
            st.width = width;
            st.height = height;
            if let Some(fit) = fit {
                st.fit = fit;
            }
            let recoloured = scheme.is_some_and(|s| s != st.scheme);
            if let Some(s) = scheme {
                st.scheme = s.to_string();
            }
            for page in &st.pages {
                if resized {
                    out.push((
                        "Emulation.setDeviceMetricsOverride",
                        json!({"width": width, "height": height, "deviceScaleFactor": 0, "mobile": false}),
                        page.session.clone(),
                    ));
                }
                if recoloured {
                    out.push((
                        "Emulation.setEmulatedMedia",
                        scheme_media(&st.scheme),
                        page.session.clone(),
                    ));
                }
            }
            if resized && st.cast.is_some() {
                // Pictures are filmed at the size they were asked for.
                cast_stop(&mut st, &mut out);
                cast_start(&mut st, &mut out);
            }
            self.shared.bump(&mut st);
        }
        flush(&self.conn, out);
        Ok(())
    }

    /// Answers the message the page shows (alert, confirm, prompt).
    pub fn dialog(&self, accept: bool, text: &str) -> Result<(), String> {
        let (session, dialog) = self.front()?;
        if dialog.is_none() {
            return Err("the page shows no message to answer".to_string());
        }
        self.shared.lock().last_used = Instant::now();
        let mut params = json!({"accept": accept});
        if accept && !text.is_empty() {
            params["promptText"] = json!(text);
        }
        self.conn
            .call("Page.handleJavaScriptDialog", params, &session, CALL)
            .map_err(|e| e.words())?;
        let mut st = self.shared.lock();
        if let Some(page) = st.page_mut(&session)
            && page.dialog.take().is_some()
        {
            self.shared.bump(&mut st);
        }
        Ok(())
    }

    /// Brings the page `id` to the front, or closes it.
    pub fn tab(&self, id: &str, close: bool) -> Result<(), String> {
        let mut out: Out = Vec::new();
        {
            let mut st = self.shared.lock();
            st.last_used = Instant::now();
            if !st.pages.iter().any(|p| p.target == id) {
                return Err("that page is not open in the browser".to_string());
            }
            if close {
                out.push(("Target.closeTarget", json!({"targetId": id}), String::new()));
            } else if st.current != id {
                st.current = id.to_string();
                out.push((
                    "Target.activateTarget",
                    json!({"targetId": id}),
                    String::new(),
                ));
                cast_follow(&mut st, &mut out);
                self.shared.bump(&mut st);
            }
        }
        flush(&self.conn, out);
        Ok(())
    }

    /// The box of what is under a point, for the outline shown while the
    /// owner picks an element: `{rect, label}`, or `{rect: null}`.
    pub fn probe(&self, x: f64, y: f64) -> Result<Value, String> {
        let (session, _) = self.front()?;
        match self.script(
            &session,
            &page_js::probe(),
            &[json!(x), json!(y)],
            Duration::from_secs(2),
        ) {
            Ok(found) if found.is_object() => Ok(found),
            Ok(_) | Err(CallError::Stopped) => Ok(json!({"rect": null, "label": ""})),
            Err(e) => Err(e.words()),
        }
    }

    /// The element under a point, as the console's Pick describes one;
    /// None when nothing is there.
    pub fn pick(&self, x: f64, y: f64) -> Result<Option<Value>, String> {
        let (session, _) = self.front()?;
        match self.script(&session, &page_js::pick(), &[json!(x), json!(y)], CALL) {
            Ok(found) if found.is_object() => Ok(Some(found)),
            Ok(_) => Ok(None),
            Err(e) => Err(e.words()),
        }
    }

    /// Ends the browser. Its profile stays where it is.
    pub fn close(&self) {
        if self.shared.lock().closed {
            return;
        }
        // Asked first, so it writes its profile (a sign-in) down.
        self.conn.send("Browser.close", json!({}), "");
        if !self.wait_for(Duration::from_secs(3), |st| st.closed) {
            self.conn.shutdown();
            self.wait_for(Duration::from_secs(1), |st| st.closed);
        }
        // Still there: killed, while the reading thread - which collects
        // the process once it has marked the browser closed - cannot have
        // done so yet, so the number is still this browser's.
        let st = self.shared.lock();
        if !st.closed {
            chrome::kill(self.pid);
        }
        drop(st);
        self.wait_for(Duration::from_secs(2), |st| st.closed);
    }
}
