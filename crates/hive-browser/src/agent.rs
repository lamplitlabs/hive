//! What the agent does with the session's browser: open a page, read it,
//! click, type, choose, press keys, scroll, wait, take a picture.
//!
//! The agent reads a page as an outline ([`crate::outline`]) and names
//! what it acts on by the names there (`e12`). Every action that can
//! change the page answers with what changed - the lines that went and
//! the lines that came - so the agent sees the effect of a click without
//! reading the whole page again; a page that moved somewhere else is
//! read out anew.

use crate::cdp::CallError;
use crate::guard::Actor;
use crate::outline::{self, Line, Named};
use crate::session::{Browser, CALL, SCALE};
use crate::{keys, page_js};
use base64::Engine as _;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use url::Url;

/// About how many bytes of outline one reading gives back.
pub const OUTLINE_MAX: usize = 12_000;
/// The same for a page an action moved to.
const MOVED_MAX: usize = 6_000;
/// Changed lines named after an action.
const CHANGES_MAX: usize = 40;
/// How long a page may take to load before the agent is told it still does.
const LOAD_WAIT: Duration = Duration::from_secs(20);
/// The tallest whole-page picture, in CSS pixels.
const FULL_SHOT_HEIGHT: f64 = 8000.0;

/// A picture of the page: a PNG at one pixel per CSS pixel.
pub struct Shot {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Says when to give up waiting (the turn was stopped).
pub type Stop<'a> = &'a dyn Fn() -> bool;

fn gone(name: &str, e: CallError) -> String {
    match e {
        CallError::Failed(m)
            if m.contains("No node")
                || m.contains("not belong")
                || m.contains("Could not find node") =>
        {
            format!("{name} is no longer on the page. Read the page again for its names.")
        }
        CallError::Failed(m) if m.contains("not visible") || m.contains("layout object") => {
            format!("{name} is hidden: it has no place on the page right now.")
        }
        other => other.words(),
    }
}

fn load_error(url: &Url, error: &str) -> String {
    let host = match (url.host_str(), url.port()) {
        (Some(h), Some(p)) => format!("{h}:{p}"),
        (Some(h), None) => h.to_string(),
        _ => url.to_string(),
    };
    if error.contains("ERR_CONNECTION_REFUSED") {
        format!("nothing answers at {host}. Is the server running?")
    } else if error.contains("ERR_NAME_NOT_RESOLVED") {
        format!("there is no host named {host}")
    } else if error.contains("ERR_PROXY_CONNECTION_FAILED") {
        format!(
            "{host} is not on this machine, and this session is in lockdown: its browser opens pages on this machine only"
        )
    } else if error.contains("ERR_ABORTED") {
        "the address gave no page (a download, or an answer with nothing in it)".to_string()
    } else if error.contains("ERR_FILE_NOT_FOUND") {
        "there is no such file".to_string()
    } else {
        format!("the browser said {error}")
    }
}

/// The lines without the mark of where the focus is. The focus moves
/// with every click and every key, so it is not named as a change; a
/// reading of the page still shows it.
fn unfocused(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|l| l.replace(" [focused]", ""))
        .collect()
}

/// What a page was before an action, to tell what the action changed.
struct Before {
    session: String,
    moves: u64,
    url: String,
    lines: Vec<String>,
}

impl Browser {
    fn dialog_words(&self) -> Option<String> {
        let st = self.shared.lock();
        let d = st.front()?.dialog.as_ref()?;
        let kind = match d.kind.as_str() {
            "alert" => "a message",
            "confirm" => "a question to confirm",
            "prompt" => "a question with a field to type into",
            "beforeunload" => "a question whether to leave the page",
            _ => "a message",
        };
        Some(format!(
            "The page shows {kind}: {:?}. Nothing else works on it until that is answered: use the dialog action (accept true or false{}).",
            d.message,
            if d.kind == "prompt" {
                ", text for what to type"
            } else {
                ""
            }
        ))
    }

    /// The session of the page in front, for an action; an open dialog
    /// is the answer instead.
    fn ready(&self) -> Result<String, String> {
        self.touch();
        let (session, dialog) = self.front()?;
        if dialog.is_some() {
            return Err(self.dialog_words().unwrap_or_default());
        }
        Ok(session)
    }

    /// The page in front in two or three lines: its title, its address,
    /// the other pages open.
    pub fn header(&self) -> String {
        let st = self.shared.lock();
        let Some(page) = st.front() else {
            return "The browser has no page open.".to_string();
        };
        let title = if page.title.trim().is_empty() || page.title == page.url {
            "(no title)"
        } else {
            page.title.trim()
        };
        let mut out = format!("Page: {title}\nAddress: {}", page.url);
        if page.loading {
            out.push_str(" (still loading)");
        }
        out.push_str(&format!("\nSize: {}x{}", st.width, st.height));
        if st.pages.len() > 1 {
            out.push_str("\nTabs:");
            for (i, p) in st.pages.iter().enumerate() {
                out.push_str(&format!(
                    "\n  {}{} {} - {}",
                    i + 1,
                    if p.target == st.current {
                        " (in front)"
                    } else {
                        ""
                    },
                    if p.title.trim().is_empty() {
                        "(no title)"
                    } else {
                        p.title.trim()
                    },
                    p.url
                ));
            }
        }
        out
    }

    fn frames(&self, session: &str) -> Vec<(String, String)> {
        fn walk(node: &Value, out: &mut Vec<(String, String)>) {
            for child in node["childFrames"].as_array().into_iter().flatten() {
                let frame = &child["frame"];
                out.push((
                    frame["id"].as_str().unwrap_or_default().to_string(),
                    frame["url"].as_str().unwrap_or_default().to_string(),
                ));
                walk(child, out);
            }
        }
        let mut out = Vec::new();
        if let Ok(tree) = self.ask(session, "Page.getFrameTree", json!({}), CALL) {
            walk(&tree["frameTree"], &mut out);
        }
        out.truncate(12);
        out
    }

    /// The page's outline, the frames inside it after it.
    pub(crate) fn outline(&self, session: &str) -> Result<Vec<Line>, String> {
        let main = self
            .ask(session, "Accessibility.getFullAXTree", json!({}), CALL)
            .map_err(|e| e.words())?;
        let mut trees = vec![(String::new(), main)];
        for (id, url) in self.frames(session) {
            if let Ok(tree) = self.ask(
                session,
                "Accessibility.getFullAXTree",
                json!({"frameId": id}),
                CALL,
            ) {
                trees.push((url, tree));
            }
        }
        let mut st = self.shared.lock();
        let Some(page) = st.page_mut(session) else {
            return Err("that page has closed".to_string());
        };
        let mut lines = Vec::new();
        for (url, tree) in &trees {
            let Some(nodes) = tree["nodes"].as_array() else {
                continue;
            };
            let built = outline::build(nodes, &mut page.refs);
            if url.is_empty() {
                lines.extend(built);
            } else if !built.is_empty() {
                lines.push(Line {
                    depth: 0,
                    text: format!("- frame {url}"),
                    name: String::new(),
                });
                lines.extend(built.into_iter().map(|l| Line {
                    depth: l.depth + 1,
                    ..l
                }));
            }
        }
        Ok(lines)
    }

    fn before(&self, session: &str) -> Before {
        let lines = unfocused(outline::render(&self.outline(session).unwrap_or_default()));
        let st = self.shared.lock();
        let page = st.page(session);
        Before {
            session: session.to_string(),
            moves: page.map_or(0, |p| p.moves),
            url: page.map(|p| p.url.clone()).unwrap_or_default(),
            lines,
        }
    }

    /// Waits for the page to come to rest after an action: a load to
    /// end, then two readings in a row that say the same.
    fn settle(&self, stop: Stop) -> Vec<Line> {
        std::thread::sleep(Duration::from_millis(120));
        let deadline = Instant::now() + LOAD_WAIT;
        while Instant::now() < deadline && !stop() {
            let loading = {
                let st = self.shared.lock();
                !st.closed && st.front().is_some_and(|p| p.loading && p.dialog.is_none())
            };
            if !loading {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let read = |b: &Browser| -> Vec<Line> {
            match b.front() {
                Ok((session, None)) => b.outline(&session).unwrap_or_default(),
                _ => Vec::new(),
            }
        };
        let mut last = read(self);
        for _ in 0..6 {
            if stop() {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
            let now = read(self);
            if now == last {
                break;
            }
            last = now;
        }
        last
    }

    /// What an action did, in words for the agent.
    fn report(&self, was: &Before, note: &str, stop: Stop) -> String {
        let after = self.settle(stop);
        let mut out = String::new();
        if !note.is_empty() {
            out.push_str(note);
            out.push('\n');
        }
        let (refused, downloaded) = {
            let mut st = self.shared.lock();
            (
                std::mem::take(&mut st.refused),
                std::mem::take(&mut st.downloaded),
            )
        };
        for (url, words) in &refused {
            out.push_str(&format!(
                "Not opened: {url}: {words}. To go there, use the open action with that address; the owner is asked.\n"
            ));
        }
        for path in &downloaded {
            out.push_str(&format!("The page downloaded a file: {path}\n"));
        }
        if let Some(dialog) = self.dialog_words() {
            out.push_str(&dialog);
            return out;
        }
        let (session, moves, url) = {
            let st = self.shared.lock();
            match st.front() {
                Some(p) => (p.session.clone(), p.moves, p.url.clone()),
                None => return format!("{out}The browser has closed."),
            }
        };
        let now = outline::render(&after);
        if session != was.session {
            out.push_str("Another page is in front now.\n");
            out.push_str(&self.header());
            out.push_str("\n\n");
            out.push_str(&outline::fit(now, MOVED_MAX));
        } else if moves != was.moves || url != was.url {
            out.push_str("The page moved.\n");
            out.push_str(&self.header());
            out.push_str("\n\n");
            out.push_str(&outline::fit(now, MOVED_MAX));
        } else {
            let changes = outline::changes(&was.lines, &unfocused(now), CHANGES_MAX);
            if changes.is_empty() {
                out.push_str("Nothing on the page changed.");
            } else {
                out.push_str("Changed on the page (- went, + came):\n");
                out.push_str(&changes);
            }
        }
        out
    }

    /// Opens `url` in the page in front and reads it. The address must
    /// be one the session may open ([`Browser::check`]).
    pub fn open(&self, url: &Url, stop: Stop) -> Result<String, String> {
        self.check(url, Actor::Agent)?;
        let session = self.ready()?;
        let loads = self.shared.lock().page(&session).map_or(0, |p| p.loads);
        let answer = self
            .conn
            .call_until(
                "Page.navigate",
                json!({"url": url.as_str()}),
                &session,
                LOAD_WAIT + Duration::from_secs(10),
                &|| stop() || self.dialog_open(&session),
            )
            .map_err(|e| format!("{url} did not open: {}", e.words()))?;
        if let Some(error) = answer["errorText"].as_str().filter(|e| !e.is_empty()) {
            return Err(format!("{url} did not open: {}.", load_error(url, error)));
        }
        let loaded = self.wait_for_load(&session, loads, stop);
        let lines = self.settle(stop);
        let mut out = String::new();
        let refused = std::mem::take(&mut self.shared.lock().refused);
        for (address, words) in &refused {
            out.push_str(&format!(
                "Not opened: {address}: {words}. To go there, use the open action with that address; the owner is asked.\n"
            ));
        }
        out.push_str(&self.header());
        if !loaded {
            out.push_str("\nThe page is still loading; what it shows so far:");
        }
        if let Some(dialog) = self.dialog_words() {
            out.push('\n');
            out.push_str(&dialog);
            return Ok(out);
        }
        out.push_str("\n\n");
        let text = outline::fit(outline::render(&lines), OUTLINE_MAX);
        out.push_str(if text.is_empty() {
            "(the page shows nothing)"
        } else {
            &text
        });
        Ok(out)
    }

    /// Waits until the page has finished a load after `loads`; false
    /// when it still loads at the end of the time.
    fn wait_for_load(&self, session: &str, loads: u64, stop: Stop) -> bool {
        let deadline = Instant::now() + LOAD_WAIT;
        loop {
            {
                let st = self.shared.lock();
                match st.page(session) {
                    None => return true,
                    Some(p) if p.dialog.is_some() => return true,
                    Some(p) if p.loads > loads && !p.loading => return true,
                    Some(_) if st.closed => return true,
                    Some(_) => {}
                }
            }
            if Instant::now() >= deadline || stop() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Reads the page in front: its outline, or the lines under the
    /// element `part`, or the lines that hold `find`, or (`text`) the
    /// page's words as plain text.
    pub fn read(
        &self,
        part: Option<&str>,
        find: Option<&str>,
        text: bool,
    ) -> Result<String, String> {
        let session = self.ready()?;
        let mut out = self.header();
        if let Ok(scroll) = self.script(&session, page_js::SCROLL, &[], CALL)
            && let (Some(y), Some(height), Some(view)) = (
                scroll["y"].as_f64(),
                scroll["height"].as_f64(),
                scroll["view"].as_f64(),
            )
            && height > view + 1.0
        {
            out.push_str(&format!(
                "\nScrolled: {} to {} of {} (the outline holds the whole page, also what is out of view)",
                y as i64,
                (y + view) as i64,
                height as i64
            ));
        }
        out.push_str("\n\n");
        if text {
            let words = self
                .script(
                    &session,
                    "function(){return (document.body ? document.body.innerText : '').slice(0, 60000)}",
                    &[],
                    CALL,
                )
                .map_err(|e| e.words())?;
            let words = words.as_str().unwrap_or_default().trim();
            let lines: Vec<String> = words.lines().map(|l| l.trim_end().to_string()).collect();
            out.push_str(&outline::fit(lines, OUTLINE_MAX));
            return Ok(out);
        }
        let lines = self.outline(&session)?;
        let shown = match (part, find) {
            (Some(name), _) => {
                self.node(&session, name)?;
                let under = outline::under(&lines, name.trim().trim_matches(['[', ']']));
                if under.is_empty() {
                    return Err(format!(
                        "{name} is no longer on the page. Read the page again for its names."
                    ));
                }
                under
            }
            (None, Some(words)) => {
                let found = outline::matching(&lines, words);
                if found.is_empty() {
                    out.push_str(&format!("No line of the page holds {words:?}."));
                    return Ok(out);
                }
                found
            }
            (None, None) => lines,
        };
        let text = outline::fit(outline::render(&shown), OUTLINE_MAX);
        out.push_str(if text.is_empty() {
            "(the page shows nothing)"
        } else {
            &text
        });
        Ok(out)
    }

    /// The browser's own id of the element the agent named.
    fn node(&self, session: &str, name: &str) -> Result<i64, String> {
        let st = self.shared.lock();
        let Some(page) = st.page(session) else {
            return Err("that page has closed".to_string());
        };
        match page.refs.find(name) {
            Named::Node(node) => Ok(node),
            Named::Stale => Err(format!(
                "{name} is a name from a page that has been left. Read the page again for its names."
            )),
            Named::Unknown => Err(format!(
                "There is no {name} on this page. Read the page: what can be used there has a name like e12."
            )),
        }
    }

    /// Runs a page script on the element (`this` in it).
    fn on_node(
        &self,
        session: &str,
        node: i64,
        function: &str,
        args: &[Value],
    ) -> Result<Value, CallError> {
        let object = self.ask(
            session,
            "DOM.resolveNode",
            json!({"backendNodeId": node}),
            CALL,
        )?;
        let Some(id) = object["object"]["objectId"].as_str() else {
            return Err(CallError::Failed("No node".to_string()));
        };
        let answer = self.ask(
            session,
            "Runtime.callFunctionOn",
            json!({
                "objectId": id, "functionDeclaration": function, "returnByValue": true,
                "arguments": args.iter().map(|a| json!({"value": a})).collect::<Vec<_>>(),
            }),
            CALL,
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

    /// Brings the element into view and gives the middle of it.
    fn centre(&self, session: &str, node: i64, name: &str) -> Result<(f64, f64), String> {
        self.ask(
            session,
            "DOM.scrollIntoViewIfNeeded",
            json!({"backendNodeId": node}),
            CALL,
        )
        .map_err(|e| gone(name, e))?;
        let quads = self
            .ask(
                session,
                "DOM.getContentQuads",
                json!({"backendNodeId": node}),
                CALL,
            )
            .map_err(|e| gone(name, e))?;
        for quad in quads["quads"].as_array().into_iter().flatten() {
            let p: Vec<f64> = quad
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_f64)
                .collect();
            if p.len() == 8 {
                let (xs, ys) = ([p[0], p[2], p[4], p[6]], [p[1], p[3], p[5], p[7]]);
                let span = |v: [f64; 4]| {
                    v.iter().cloned().fold(f64::MIN, f64::max)
                        - v.iter().cloned().fold(f64::MAX, f64::min)
                };
                if span(xs) >= 1.0 && span(ys) >= 1.0 {
                    return Ok((xs.iter().sum::<f64>() / 4.0, ys.iter().sum::<f64>() / 4.0));
                }
            }
        }
        Err(format!(
            "{name} is hidden: it has no place on the page right now."
        ))
    }

    /// One mouse event; a dialog the event opened is not a failure.
    fn mouse(&self, session: &str, params: Value) -> Result<(), String> {
        match self.ask(session, "Input.dispatchMouseEvent", params, CALL) {
            Ok(_) | Err(CallError::Stopped) => Ok(()),
            Err(e) => Err(e.words()),
        }
    }

    fn press_key(&self, session: &str, key: &keys::Key) -> Result<(), String> {
        for down in [true, false] {
            match self.ask(
                session,
                "Input.dispatchKeyEvent",
                keys::event(key, down, false, self.shared.mac),
                CALL,
            ) {
                Ok(_) | Err(CallError::Stopped) => {}
                Err(e) => return Err(e.words()),
            }
        }
        Ok(())
    }

    /// Clicks the element `name`: once, twice (`double`) or with the
    /// right button.
    pub fn click(
        &self,
        name: &str,
        double: bool,
        right: bool,
        stop: Stop,
    ) -> Result<String, String> {
        let session = self.ready()?;
        let node = self.node(&session, name)?;
        let was = self.before(&session);
        let what = self
            .on_node(&session, node, page_js::WHAT, &[])
            .map_err(|e| gone(name, e))?;
        let tag = what["tag"].as_str().unwrap_or_default();
        if tag == "SELECT" {
            return Err(format!(
                "{name} is a list to choose from: use the select action with its name and the choice."
            ));
        }
        if tag == "OPTION" {
            let chosen = self
                .on_node(&session, node, page_js::CHOOSE, &[json!("")])
                .map_err(|e| gone(name, e))?;
            if chosen["ok"] != true {
                return Err(format!(
                    "{name} was not chosen: {}.",
                    chosen["why"].as_str().unwrap_or("the list refused")
                ));
            }
            let note = format!("Chose {:?}.", chosen["label"].as_str().unwrap_or_default());
            return Ok(self.report(&was, &note, stop));
        }
        if what["disabled"] == true {
            return Err(format!(
                "{name} is switched off (disabled): a click does nothing there."
            ));
        }
        let (x, y) = self.centre(&session, node, name)?;
        // After the scroll: what lies at the middle of it now.
        let over = self
            .on_node(&session, node, page_js::WHAT, &[])
            .ok()
            .and_then(|w| w["over"].as_str().map(str::to_string))
            .unwrap_or_default();
        let button = if right { "right" } else { "left" };
        let bit = if right { 2 } else { 1 };
        self.mouse(&session, json!({"type": "mouseMoved", "x": x, "y": y}))?;
        for count in 1..=(if double { 2 } else { 1 }) {
            self.mouse(
                &session,
                json!({"type": "mousePressed", "x": x, "y": y, "button": button, "buttons": bit, "clickCount": count}),
            )?;
            self.mouse(
                &session,
                json!({"type": "mouseReleased", "x": x, "y": y, "button": button, "buttons": 0, "clickCount": count}),
            )?;
        }
        let note = if over.is_empty() {
            String::new()
        } else {
            format!(
                "Note: {over} lies over {name} where it was clicked, so the click went to that, as a person's would."
            )
        };
        Ok(self.report(&was, &note, stop))
    }

    /// Moves the pointer over the element `name` (a menu that opens on
    /// hover, a tooltip).
    pub fn hover(&self, name: &str, stop: Stop) -> Result<String, String> {
        let session = self.ready()?;
        let node = self.node(&session, name)?;
        let was = self.before(&session);
        let (x, y) = self.centre(&session, node, name)?;
        self.mouse(&session, json!({"type": "mouseMoved", "x": x, "y": y}))?;
        Ok(self.report(&was, "", stop))
    }

    /// Types `text`: into the element `name`, in place of what it holds
    /// (or after it, with `append`), or with no name where the focus is.
    /// `submit` presses Enter afterwards.
    pub fn type_text(
        &self,
        name: Option<&str>,
        text: &str,
        append: bool,
        submit: bool,
        stop: Stop,
    ) -> Result<String, String> {
        let session = self.ready()?;
        let was = self.before(&session);
        let mut set_directly = false;
        if let Some(name) = name {
            let node = self.node(&session, name)?;
            let what = self
                .on_node(&session, node, page_js::WHAT, &[])
                .map_err(|e| gone(name, e))?;
            let tag = what["tag"].as_str().unwrap_or_default();
            let kind = what["type"].as_str().unwrap_or_default();
            if tag == "SELECT" {
                return Err(format!(
                    "{name} is a list to choose from: use the select action with its name and the choice."
                ));
            }
            if what["disabled"] == true {
                return Err(format!(
                    "{name} is switched off (disabled): nothing can be typed there."
                ));
            }
            let typed_into = matches!(tag, "INPUT" | "TEXTAREA") || what["editable"] == true;
            if tag == "INPUT"
                && matches!(
                    kind,
                    "checkbox" | "radio" | "button" | "submit" | "reset" | "file" | "image"
                )
            {
                return Err(format!(
                    "{name} is a {kind} field: it takes a click, not text."
                ));
            }
            self.centre(&session, node, name)?;
            if tag == "INPUT"
                && matches!(
                    kind,
                    "date" | "time" | "datetime-local" | "month" | "week" | "color" | "range"
                )
            {
                // A field with a picker of its own takes its value whole
                // (a date as 2026-12-31, a colour as #0f8f8a).
                let set = self
                    .on_node(&session, node, page_js::SET_VALUE, &[json!(text)])
                    .map_err(|e| gone(name, e))?;
                if set != true {
                    return Err(format!(
                        "{name} is a {kind} field and did not take {text:?}: give it in the field's own form (a date as 2026-12-31, a time as 14:30, a colour as #0f8f8a, a number for a slider)."
                    ));
                }
                set_directly = true;
            } else {
                if self
                    .ask(&session, "DOM.focus", json!({"backendNodeId": node}), CALL)
                    .is_err()
                {
                    // Not something the browser can focus by itself: a
                    // click puts the cursor there, as a person would.
                    let (x, y) = self.centre(&session, node, name)?;
                    self.mouse(&session, json!({"type": "mouseMoved", "x": x, "y": y}))?;
                    self.mouse(&session, json!({"type": "mousePressed", "x": x, "y": y, "button": "left", "buttons": 1, "clickCount": 1}))?;
                    self.mouse(&session, json!({"type": "mouseReleased", "x": x, "y": y, "button": "left", "buttons": 0, "clickCount": 1}))?;
                }
                if typed_into {
                    let chord = if append {
                        // To the end of what is there.
                        if self.shared.mac {
                            "cmd+ArrowDown"
                        } else {
                            "ctrl+End"
                        }
                    } else {
                        "mod+a"
                    };
                    self.press_key(
                        &session,
                        &keys::parse(chord).expect("a chord this module names"),
                    )?;
                }
            }
        }
        if !set_directly && !text.is_empty() {
            match self.ask(&session, "Input.insertText", json!({"text": text}), CALL) {
                Ok(_) | Err(CallError::Stopped) => {}
                Err(e) => return Err(e.words()),
            }
        } else if !set_directly && name.is_some() && !append {
            // Nothing to type in place of what was selected: it is removed.
            self.press_key(&session, &keys::parse("Backspace").expect("a named key"))?;
        }
        if submit {
            self.press_key(&session, &keys::parse("Enter").expect("a named key"))?;
        }
        Ok(self.report(&was, "", stop))
    }

    /// Chooses `choice` (a value or a label) in the list `name`.
    pub fn select(&self, name: &str, choice: &str, stop: Stop) -> Result<String, String> {
        let session = self.ready()?;
        let node = self.node(&session, name)?;
        let was = self.before(&session);
        let chosen = self
            .on_node(&session, node, page_js::CHOOSE, &[json!(choice)])
            .map_err(|e| gone(name, e))?;
        if chosen["ok"] != true {
            let why = chosen["why"].as_str().unwrap_or("the list refused");
            if why == "not a dropdown" {
                return Err(format!(
                    "{name} is not a list the browser can choose in by itself (it is built by the page). Click it, read what opens, and click the choice."
                ));
            }
            let options: Vec<String> = chosen["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| o.as_str().map(|s| format!("{s:?}")))
                .collect();
            return Err(format!(
                "{name} has no choice {choice:?} ({why}). Its choices: {}.",
                options.join(", ")
            ));
        }
        let note = format!("Chose {:?}.", chosen["label"].as_str().unwrap_or_default());
        Ok(self.report(&was, &note, stop))
    }

    /// Presses a key or a chord (`Enter`, `Escape`, `cmd+a`) where the
    /// focus is.
    pub fn press(&self, key: &str, stop: Stop) -> Result<String, String> {
        let key = keys::parse(key)?;
        let session = self.ready()?;
        let was = self.before(&session);
        self.press_key(&session, &key)?;
        Ok(self.report(&was, "", stop))
    }

    /// Scrolls: `down`, `up`, `top`, `bottom`, or to the element named.
    pub fn scroll(&self, to: &str, stop: Stop) -> Result<String, String> {
        let session = self.ready()?;
        let was = self.before(&session);
        let (width, height) = {
            let st = self.shared.lock();
            (f64::from(st.width), f64::from(st.height))
        };
        match to.trim().to_ascii_lowercase().as_str() {
            way @ ("down" | "up") => {
                let delta = if way == "down" {
                    height * 0.85
                } else {
                    -height * 0.85
                };
                self.mouse(
                    &session,
                    json!({"type": "mouseWheel", "x": width / 2.0, "y": height / 2.0, "deltaX": 0, "deltaY": delta}),
                )?;
            }
            way @ ("top" | "bottom") => {
                let script = if way == "top" {
                    "function(){window.scrollTo(0, 0)}"
                } else {
                    "function(){window.scrollTo(0, Math.max(document.documentElement.scrollHeight, document.body ? document.body.scrollHeight : 0))}"
                };
                self.script(&session, script, &[], CALL)
                    .map_err(|e| e.words())?;
            }
            _ => {
                let node = self.node(&session, to).map_err(|e| {
                    format!("{e} (scroll takes down, up, top, bottom, or the name of an element)")
                })?;
                self.centre(&session, node, to)?;
            }
        }
        let report = self.report(&was, "", stop);
        let at = self
            .script(&session, page_js::SCROLL, &[], CALL)
            .ok()
            .map(|s| {
                format!(
                    "Showing {} to {} of {}.",
                    s["y"].as_f64().unwrap_or(0.0) as i64,
                    (s["y"].as_f64().unwrap_or(0.0) + s["view"].as_f64().unwrap_or(0.0)) as i64,
                    s["height"].as_f64().unwrap_or(0.0) as i64
                )
            })
            .unwrap_or_default();
        Ok(format!("{at}\n{report}"))
    }

    /// Waits up to `seconds` for the page to show `text`; with no text,
    /// waits that long and says what changed meanwhile.
    pub fn wait(&self, text: Option<&str>, seconds: f64, stop: Stop) -> Result<String, String> {
        let session = self.ready()?;
        let was = self.before(&session);
        let limit = Duration::from_secs_f64(seconds.clamp(0.1, 60.0));
        let deadline = Instant::now() + limit;
        let mut seen = text.is_none();
        while Instant::now() < deadline && !stop() {
            if let Some(words) = text {
                if self.dialog_open(&session) {
                    break;
                }
                // The page in front may be another one by now.
                let now = self.front().map(|(s, _)| s).unwrap_or_default();
                if self.script(&now, page_js::HAS_TEXT, &[json!(words)], CALL) == Ok(json!(true)) {
                    seen = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        let note = match text {
            Some(words) if seen => format!("The page shows {words:?}."),
            Some(words) => format!(
                "The page did not show {words:?} within {} seconds.",
                limit.as_secs_f64().round() as i64
            ),
            None => String::new(),
        };
        Ok(self.report(&was, &note, stop))
    }

    /// Back, forward or reload, and what the page shows then.
    pub fn travel(&self, action: &str, stop: Stop) -> Result<String, String> {
        let session = self.ready()?;
        let was = self.before(&session);
        let loads = self.shared.lock().page(&session).map_or(0, |p| p.loads);
        self.nav(action, Actor::Agent)?;
        // Going back within one page (a hash, a pushState) loads nothing.
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(600) && !stop() {
            let st = self.shared.lock();
            if st
                .page(&session)
                .is_none_or(|p| p.loading || p.loads > loads)
            {
                break;
            }
            drop(st);
            std::thread::sleep(Duration::from_millis(40));
        }
        if self.shared.lock().page(&session).is_some_and(|p| p.loading) || action == "reload" {
            self.wait_for_load(&session, loads, stop);
        }
        let mut report = self.report(&was, "", stop);
        if action == "reload" && report.ends_with("Nothing on the page changed.") {
            report = "Reloaded; the page shows the same as before.".to_string();
        }
        Ok(report)
    }

    /// A picture: of what the page shows, of the whole page (`full`), or
    /// of the element `name`.
    pub fn screenshot(&self, name: Option<&str>, full: bool) -> Result<Shot, String> {
        let session = self.ready()?;
        let metrics = |b: &Browser| {
            b.ask(&session, "Page.getLayoutMetrics", json!({}), CALL)
                .map_err(|e| e.words())
        };
        let number = |v: &Value| v.as_f64().unwrap_or(0.0);
        let (x, y, width, height) = match name {
            Some(name) => {
                let node = self.node(&session, name)?;
                self.centre(&session, node, name)?;
                let model = self
                    .ask(
                        &session,
                        "DOM.getBoxModel",
                        json!({"backendNodeId": node}),
                        CALL,
                    )
                    .map_err(|e| gone(name, e))?;
                let p: Vec<f64> = model["model"]["border"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_f64)
                    .collect();
                if p.len() != 8 {
                    return Err(format!(
                        "{name} is hidden: it has no place on the page right now."
                    ));
                }
                let (xs, ys) = ([p[0], p[2], p[4], p[6]], [p[1], p[3], p[5], p[7]]);
                let min = |v: [f64; 4]| v.iter().cloned().fold(f64::MAX, f64::min);
                let max = |v: [f64; 4]| v.iter().cloned().fold(f64::MIN, f64::max);
                // The box is where the element shows; a picture is cut
                // from the page, so the scroll is added.
                let m = metrics(self)?;
                let view = &m["cssVisualViewport"];
                (
                    (min(xs) + number(&view["pageX"])).max(0.0),
                    (min(ys) + number(&view["pageY"])).max(0.0),
                    (max(xs) - min(xs)).max(1.0),
                    (max(ys) - min(ys)).clamp(1.0, FULL_SHOT_HEIGHT),
                )
            }
            None => {
                let m = metrics(self)?;
                if full {
                    let content = &m["cssContentSize"];
                    (
                        0.0,
                        0.0,
                        number(&content["width"]).max(1.0),
                        number(&content["height"]).clamp(1.0, FULL_SHOT_HEIGHT),
                    )
                } else {
                    let view = &m["cssVisualViewport"];
                    (
                        number(&view["pageX"]),
                        number(&view["pageY"]),
                        number(&view["clientWidth"]).max(1.0),
                        number(&view["clientHeight"]).max(1.0),
                    )
                }
            }
        };
        let shot = self
            .ask(
                &session,
                "Page.captureScreenshot",
                json!({
                    "format": "png", "captureBeyondViewport": full || name.is_some(),
                    "clip": {"x": x, "y": y, "width": width, "height": height, "scale": 1.0 / f64::from(SCALE)},
                }),
                Duration::from_secs(20),
            )
            .map_err(|e| e.words())?;
        let png = base64::engine::general_purpose::STANDARD
            .decode(shot["data"].as_str().unwrap_or_default())
            .map_err(|_| "the browser sent a picture that cannot be read".to_string())?;
        if png.is_empty() {
            return Err("the browser sent no picture".to_string());
        }
        Ok(Shot {
            png,
            width: width.round() as u32,
            height: height.round() as u32,
        })
    }

    /// What the page wrote to its console and the errors it threw, the
    /// newest last; the list starts anew afterwards.
    pub fn console(&self) -> Result<String, String> {
        let mut st = self.shared.lock();
        if st.closed {
            return Err("the browser has closed".to_string());
        }
        let current = st.current.clone();
        let Some(page) = st.pages.iter_mut().find(|p| p.target == current) else {
            return Err("the browser has no page open".to_string());
        };
        let lines: Vec<String> = page.console.drain(..).collect();
        if lines.is_empty() {
            return Ok("The page wrote nothing to its console since it was last read.".to_string());
        }
        Ok(lines.join("\n"))
    }

    /// Runs a JavaScript expression in the page and gives its value.
    pub fn evaluate(&self, expression: &str, stop: Stop) -> Result<String, String> {
        let session = self.ready()?;
        let answer = self
            .conn
            .call_until(
                "Runtime.evaluate",
                json!({"expression": expression, "returnByValue": true, "awaitPromise": true,
                       "userGesture": true, "timeout": 10_000}),
                &session,
                Duration::from_secs(20),
                &|| stop() || self.dialog_open(&session),
            )
            .map_err(|e| match e {
                CallError::Stopped => self.dialog_words().unwrap_or_else(|| e.words()),
                other => other.words(),
            })?;
        if let Some(details) = answer.get("exceptionDetails") {
            let what = details["exception"]["description"]
                .as_str()
                .or(details["text"].as_str())
                .unwrap_or("an error");
            return Err(format!(
                "the script threw: {}",
                what.chars().take(1500).collect::<String>()
            ));
        }
        let result = &answer["result"];
        let text = match result.get("value") {
            Some(Value::String(s)) => s.clone(),
            Some(v) => serde_json::to_string_pretty(v).unwrap_or_default(),
            None => result["description"]
                .as_str()
                .or(result["type"].as_str())
                .unwrap_or("undefined")
                .to_string(),
        };
        let mut cut: String = text.chars().take(8000).collect();
        if cut.len() < text.len() {
            cut.push_str("\n… (cut)");
        }
        Ok(cut)
    }

    /// Brings the page numbered `number` (as [`Browser::header`] lists
    /// them, from 1) to the front, or closes it, and reads what is in
    /// front then.
    pub fn tab_by_number(&self, number: usize, close: bool, stop: Stop) -> Result<String, String> {
        let id = {
            let st = self.shared.lock();
            match number.checked_sub(1).and_then(|i| st.pages.get(i)) {
                Some(p) => p.target.clone(),
                None => {
                    return Err(format!(
                        "there is no tab {number}: the browser has {} open",
                        st.pages.len()
                    ));
                }
            }
        };
        let count = self.shared.lock().pages.len();
        self.tab(&id, close)?;
        if close {
            self.wait_for(Duration::from_secs(3), |st| {
                st.pages.len() != count || st.closed
            });
        }
        std::thread::sleep(Duration::from_millis(100));
        let _ = stop;
        self.read(None, None, false)
    }

    /// Answers the page's message for the agent and says what the page
    /// shows then.
    pub fn answer(&self, accept: bool, text: &str, stop: Stop) -> Result<String, String> {
        let (session, dialog) = self.front()?;
        if dialog.is_none() {
            return Err("the page shows no message to answer".to_string());
        }
        // What the page looked like before its message cannot be read
        // now; what it shows after the answer is read whole.
        self.dialog(accept, text)?;
        let was = Before {
            session,
            moves: u64::MAX,
            url: String::new(),
            lines: Vec::new(),
        };
        Ok(self.report(&was, if accept { "Accepted." } else { "Dismissed." }, stop))
    }
}
