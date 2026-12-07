//! The `computer` tool (ADR-048, `docs/design/computer-use.md` section 4):
//! a hub session's agent looks at the owner's screen and uses the mouse and
//! keyboard, in the apps the owner allowed for the project.
//!
//! What sees and touches the screen is the helper program
//! (`hive-computer`), which holds the macOS permissions and enforces its own
//! rules. This module is Hive's side of it: whether the tool is offered,
//! what is checked before an action, the approval card's words, the
//! screenshot file, and the `computer.action` event. The agent side
//! (approval, steps, the picture's way to the model) is
//! `Agent::run_computer_tool` in `harness.rs`.

use crate::harness::Mark;
use base64::Engine as _;
use hive_computer::desktop::{DEFAULT_MAX_SIDE, MAX_TYPE_CHARS, sha256_hex};
use hive_computer::{Button, ConsentAsk, Desktop, Refusal, Reply, code};
use hive_provider::{ImageContent, Tool};
use hive_store::{ComputerUse, Store};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The tool's name, and the kind its permission rules have:
/// `computer(screenshot)`, `computer(click:com.apple.Safari)`.
pub const COMPUTER_TOOL: &str = "computer";
/// The event every action and every refusal leaves. Not prunable.
pub const COMPUTER_EVENT: &str = "computer.action";
/// The first words of the user message that carries a screenshot to the
/// model, so the harness can tell it from the owner's own messages.
pub const SCREENSHOT_NOTE: &str = "[computer screenshot]";

/// Refusals Hive makes itself, beside the helper's (`hive_computer::code`).
pub const STOPPED: &str = "stopped";
pub const SWITCHED_OFF: &str = "switched_off";
pub const DENIED_BY_RULE: &str = "denied_by_rule";
pub const BLOCKED_BY_HOOK: &str = "blocked_by_hook";

/// The most bytes of one screenshot Hive passes on. The helper keeps a
/// picture under 240 KB; a larger one is not what this Hive builds.
const MAX_SHOT_BYTES: usize = 300 * 1024;
/// How much of a typed text the event keeps.
const TEXT_IN_EVENT: usize = 200;
/// How long a "this model takes no images" answer stands before the model
/// list is asked again: the list may not have answered the first time.
const BLIND_FOR: Duration = Duration::from_secs(60);

/// After the owner said no in the helper's window, or did not answer it, no
/// session of that project brings the window up again for this long. The
/// helper keeps the same pause, but only for as long as it runs, and every
/// session has a helper of its own: a session told no could start another
/// to ask again.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(120);

/// When the owner last refused a project's consent, by store and project.
static REFUSED_AT: Mutex<BTreeMap<String, Instant>> = Mutex::new(BTreeMap::new());

/// The `computer` tool as the model sees it; `apps` are the bundle ids the
/// owner allowed for the project.
pub fn computer_tool(apps: &[String]) -> Tool {
    Tool {
        name: COMPUTER_TOOL.to_string(),
        description: format!(
            "See and work the owner's screen, in the apps the owner allowed for this project and nowhere else: {}. \
             action screenshot takes a picture of those apps' windows (the rest of the screen is blank) and is the only action that returns a picture: take one before the first click, and again whenever you need to see what an action did. \
             click and scroll act at a point of the newest screenshot (x and y are whole pixels of that image; dy is lines, positive is down); you see a screenshot only in your next reply, so a click or scroll sent together with one is refused. \
             type sends visible text on one line to an app (no line break or tab in it), key one key or chord (return, tab, escape, cmd+l, shift+tab), focus brings an app to the front; name the app by its bundle id. \
             The owner allows the session once, in a window of the helper's own, and may be asked to approve each action; an action is refused while the owner uses the mouse or keyboard, in a password field, and outside those apps' windows. \
             A refusal is final: do not reach for the same thing another way (bash, osascript, another tool).",
            apps.join(", ")
        ),
        parameters: json!({"type":"object","properties":{
            "action":{"type":"string","enum":["screenshot","click","scroll","type","key","focus"],"description":"What to do."},
            "x":{"type":"integer","description":"click, scroll: pixels from the left edge of the newest screenshot."},
            "y":{"type":"integer","description":"click, scroll: pixels from its top edge."},
            "button":{"type":"string","enum":["left","right","double"],"description":"click: which click (default left)."},
            "dy":{"type":"integer","description":"scroll: lines, positive is down."},
            "app":{"type":"string","description":"type, key, focus: the app's bundle id, one of the allowed ones."},
            "text":{"type":"string","description":"type: the text, one line of at most 2000 visible characters; press return or tab with key."},
            "key":{"type":"string","description":"key: one key or chord, such as return, tab, escape, cmd+l, shift+tab."}
        },"required":["action"]}),
    }
}

/// One call of the tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComputerAction {
    Screenshot,
    Click { x: i64, y: i64, button: Button },
    Scroll { x: i64, y: i64, dy: i64 },
    Type { app: String, text: String },
    Key { app: String, key: String },
    Focus { app: String },
}

impl ComputerAction {
    /// Reads the tool call's arguments; the error is what the model is told.
    pub fn parse(arguments: &str) -> Result<Self, String> {
        let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
        let text_of = |key: &str| -> String {
            args.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let int_of = |key: &str| -> Result<i64, String> {
            match args.get(key) {
                // 640.0 is 640. 0.42 is a model counting in fractions of the
                // picture: rounded, it would be a click in the corner.
                Some(v) => v
                    .as_i64()
                    .or_else(|| {
                        v.as_f64()
                            .filter(|f| f.fract() == 0.0 && f.abs() < 1e9)
                            .map(|f| f as i64)
                    })
                    .ok_or_else(|| {
                        format!(
                            "{key} must be a whole number: pixels of the newest screenshot, or lines"
                        )
                    }),
                None => Err(format!("{key} is missing")),
            }
        };
        let app_of = || -> Result<String, String> {
            let app = text_of("app").trim().to_string();
            if app.is_empty() {
                Err("app is missing: name the app by its bundle id".to_string())
            } else {
                Ok(app)
            }
        };
        match text_of("action").trim() {
            "screenshot" => Ok(Self::Screenshot),
            "click" => Ok(Self::Click {
                x: int_of("x")?,
                y: int_of("y")?,
                button: Button::parse(&text_of("button"))
                    .ok_or_else(|| "button must be left, right or double".to_string())?,
            }),
            "scroll" => {
                let dy = int_of("dy")?;
                if dy == 0 || dy.abs() > 100 {
                    return Err("dy must be between -100 and 100 lines, and not 0".to_string());
                }
                Ok(Self::Scroll {
                    x: int_of("x")?,
                    y: int_of("y")?,
                    dy,
                })
            }
            "type" => {
                let text = text_of("text");
                let count = text.chars().count();
                if count == 0 {
                    return Err("text is missing".to_string());
                }
                if count > MAX_TYPE_CHARS {
                    return Err(format!(
                        "text has {count} characters; one type action carries at most {MAX_TYPE_CHARS}"
                    ));
                }
                if let Some(bad) = text.chars().find(|c| !typeable(*c)) {
                    return Err(format!(
                        "text holds {}, and type sends visible text on one line only. Press a key with the key action instead (return, tab), each as an action of its own",
                        not_typeable(bad)
                    ));
                }
                Ok(Self::Type {
                    app: app_of()?,
                    text,
                })
            }
            "key" => {
                let key = text_of("key").trim().to_lowercase();
                if key.is_empty() || key.len() > 40 || key.chars().any(char::is_whitespace) {
                    return Err(
                        "key must be one key or chord, such as return, tab, escape, cmd+l"
                            .to_string(),
                    );
                }
                Ok(Self::Key {
                    app: app_of()?,
                    key,
                })
            }
            "focus" => Ok(Self::Focus { app: app_of()? }),
            "" => {
                Err("action is missing: screenshot, click, scroll, type, key or focus".to_string())
            }
            other => Err(format!(
                "unknown action {other:?}: screenshot, click, scroll, type, key or focus"
            )),
        }
    }

    /// The action's word: `screenshot`, `click`, ...
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Screenshot => "screenshot",
            Self::Click { .. } => "click",
            Self::Scroll { .. } => "scroll",
            Self::Type { .. } => "type",
            Self::Key { .. } => "key",
            Self::Focus { .. } => "focus",
        }
    }

    /// The call in one line, before the app is known for certain:
    /// `click left 412,233`, `type 18 characters · Safari`. A typed text is
    /// never in it, only its length.
    pub fn line(&self) -> String {
        match self {
            Self::Screenshot => "screenshot".to_string(),
            Self::Click { x, y, button } => format!("click {} {x},{y}", button.as_str()),
            Self::Scroll { x, y, dy } => format!("scroll {x},{y} {dy}"),
            Self::Type { app, text } => {
                format!("type {} characters · {app}", text.chars().count())
            }
            Self::Key { app, key } => format!("key {key} · {app}"),
            Self::Focus { app } => format!("focus · {app}"),
        }
    }

    /// The app the call names itself (type, key, focus), as written.
    fn named_app(&self) -> &str {
        match self {
            Self::Type { app, .. } | Self::Key { app, .. } | Self::Focus { app } => app,
            _ => "",
        }
    }
}

/// What a permission rule's filter is matched against before the app is
/// known for certain: `screenshot`, `click`, `type:com.apple.Safari`.
pub fn subject_of(arguments: &str) -> String {
    match ComputerAction::parse(arguments) {
        Ok(action) => subject_of_action(&action),
        Err(_) => String::new(),
    }
}

/// [`subject_of`] for a call that parsed.
pub fn subject_of_action(action: &ComputerAction) -> String {
    subject(action.kind(), action.named_app())
}

fn subject(kind: &str, app: &str) -> String {
    if app.is_empty() {
        kind.to_string()
    } else {
        format!("{kind}:{app}")
    }
}

/// Whether `type` sends the character. What the owner reads on the card is
/// what is typed: a line break or a tab is a key press with a card of its
/// own, and the characters that turn the direction of text, end a line or
/// cannot be seen at all are never typed.
fn typeable(c: char) -> bool {
    !(c.is_control()
        || matches!(
            c,
            '\u{00AD}'
                | '\u{061C}'
                | '\u{200B}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{2069}'
                | '\u{FEFF}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{E0000}'..='\u{E007F}'
        ))
}

fn not_typeable(c: char) -> String {
    match c {
        '\n' | '\r' | '\u{2028}' | '\u{2029}' => "a line break".to_string(),
        '\t' => "a tab".to_string(),
        c if c.is_control() => format!("a control character (U+{:04X})", c as u32),
        c => format!(
            "a character that cannot be seen or that turns the text's direction (U+{:04X})",
            c as u32
        ),
    }
}

/// The end of the message that hands a screenshot to the model.
const CAPTION_TAIL: &str = "is attached: the windows of the allowed apps, everything else blank. x and y of a click or scroll are pixels of this image.";

/// Whether `content` is, word for word, a message this file writes to hand
/// a screenshot to the model, or what is left of one once a newer picture
/// replaced it. A message of the owner's that only begins like one is not.
pub fn is_screenshot_note(content: &str) -> bool {
    let Some(rest) = content
        .strip_prefix(SCREENSHOT_NOTE)
        .and_then(|r| r.strip_prefix(" shot-"))
    else {
        return false;
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let Some(rest) = rest[digits..].strip_prefix(".jpg") else {
        return false;
    };
    digits > 0
        && (rest.strip_prefix(". ") == Some(crate::harness::SCREENSHOT_DROPPED)
            || (rest.starts_with(", ") && rest.ends_with(CAPTION_TAIL)))
}

/// The rule **Always** adds for a subject: one action kind in one app, or
/// screenshots; never the tool as a whole.
pub fn always_rule(subject: &str) -> String {
    if subject.trim().is_empty() {
        String::new()
    } else {
        format!("{COMPUTER_TOOL}({})", subject.trim())
    }
}

/// An action that passed every check and waits for the owner's word (or
/// runs, where the owner switched approval off): what the approval card,
/// the step and the event say about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Planned {
    /// What the card adds to its reason: how many actions ran since the
    /// picture it shows was taken. Empty when the picture is current.
    pub note: String,
    /// `ask` or `on`, as read for this action, after the helper's own
    /// question was answered.
    pub mode: ComputerUse,
    /// The project's apps as they stood then: the set the consent covers.
    pub allowed: Vec<String>,
    /// Bundle id of the app the action lands in; empty for a screenshot.
    pub app: String,
    pub app_name: String,
    /// A screenshot: the names of the apps it shows.
    pub app_names: Vec<String>,
    /// What rules match: `screenshot`, `click:com.apple.Safari`.
    pub subject: String,
    /// The step's request line: `click left 412,233 · Safari`.
    pub command: String,
    /// The approval card's heading: `click left at 412,233 in Safari`.
    pub summary: String,
    pub detail: String,
    /// The newest screenshot's file, when there is one.
    pub image: String,
    /// Where a click or scroll lands on it.
    pub mark: Option<Mark>,
}

/// A screenshot as the event records it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShotRecord {
    pub file: String,
    pub sha256: String,
    pub width: u32,
    pub height: u32,
}

/// What an action did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Done {
    /// The result line: `clicked left at 412,233 in Safari`.
    pub text: String,
    /// A screenshot: the picture for the model and its caption.
    pub picture: Option<(String, ImageContent)>,
    pub shot: Option<ShotRecord>,
}

/// A refused action and what was known about it by then.
pub type Refused = Box<(Refusal, Planned)>;

/// Starts the helper (or a stand-in for it).
pub type Opener = Box<dyn FnMut() -> Reply<Box<dyn Desktop>> + Send>;

/// Computer use for one session: the owner's settings, the helper while it
/// runs, and the newest screenshot.
pub struct ComputerDesk {
    store: Store,
    project: String,
    conversation: String,
    artifacts: PathBuf,
    supported: bool,
    sees: Box<dyn Fn() -> bool + Send + Sync>,
    /// The last answer of `sees` and when it was given.
    seen: Mutex<Option<(bool, Instant)>>,
    /// The tool was offered to the model at least once in this session.
    was_offered: AtomicBool,
    open: Opener,
    desktop: Option<Box<dyn Desktop>>,
    /// Lower-cased bundle id to the app's name, as the helper gave them.
    names: BTreeMap<String, String>,
    last: Option<ShotRecord>,
    /// The newest screenshot was taken in the reply being handled: the
    /// model has not seen it yet.
    unseen: bool,
    /// Actions carried out since the newest screenshot.
    since_shot: u32,
}

impl ComputerDesk {
    /// The desk of a hub session. `sees` says whether the session's model
    /// takes images; it is asked the first time the owner's settings would
    /// offer the tool, and a yes stands for the session. `open` starts the
    /// helper.
    pub fn new(
        store: Store,
        project: impl Into<String>,
        conversation: impl Into<String>,
        artifacts: PathBuf,
        sees: Box<dyn Fn() -> bool + Send + Sync>,
        open: Opener,
    ) -> Self {
        Self {
            store,
            project: project.into(),
            conversation: conversation.into(),
            artifacts,
            supported: hive_computer::supported(),
            sees,
            seen: Mutex::new(None),
            was_offered: AtomicBool::new(false),
            open,
            desktop: None,
            names: BTreeMap::new(),
            last: None,
            unseen: false,
            since_shot: 0,
        }
    }

    /// A desk on a machine without the helper: tests give it a stand-in.
    pub fn assume_supported(mut self) -> Self {
        self.supported = true;
        self
    }

    /// The bundle ids the owner allows for the project, read now.
    pub fn apps(&self) -> Vec<String> {
        self.store.computer_use_apps(&self.project)
    }

    /// Whether the owner's settings and the model allow the tool now: the
    /// machine can have it, the mode is not off, the project names an app,
    /// and the model takes images. Read before every model call.
    pub fn offered(&self) -> bool {
        let offered = self.supported
            && self.store.computer_use() != ComputerUse::Off
            && !self.apps().is_empty()
            && self.model_sees();
        if offered {
            self.was_offered.store(true, Ordering::Relaxed);
        }
        offered
    }

    /// Whether the model was ever offered the tool here. A call from a
    /// session that never had it is an unknown tool; one that comes after
    /// the owner switched it off is a refusal, with its event.
    pub fn was_offered(&self) -> bool {
        self.was_offered.load(Ordering::Relaxed)
    }

    fn model_sees(&self) -> bool {
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((sees, at)) = *seen
            && (sees || at.elapsed() < BLIND_FOR)
        {
            return sees;
        }
        let sees = (self.sees)();
        *seen = Some((sees, Instant::now()));
        sees
    }

    /// Ends the helper, and with it the owner's consent and the screenshot
    /// clicks were measured against. Safe to call twice.
    pub fn stop(&mut self) {
        if let Some(mut desktop) = self.desktop.take() {
            desktop.stop();
        }
        self.last = None;
        self.unseen = false;
        self.since_shot = 0;
    }

    /// The pictures of the reply just handled are on their way to the
    /// model: its next click is aimed at something it has seen.
    pub fn shown(&mut self) {
        self.unseen = false;
    }

    /// The owner's switches, read again: Hive stopped, the mode, the
    /// project's apps. A no ends the helper.
    fn allowed_now(&mut self) -> Reply<(ComputerUse, Vec<String>)> {
        if self.store.setting("stop", "0") == "1" {
            self.stop();
            return Err(Refusal::new(
                STOPPED,
                "Hive is stopped (`hive stop`); nothing touches the screen until the owner starts it again",
            ));
        }
        let mode = self.store.computer_use();
        if mode == ComputerUse::Off {
            self.stop();
            return Err(Refusal::new(
                SWITCHED_OFF,
                "the owner switched computer use off",
            ));
        }
        let apps = self.apps();
        if apps.is_empty() {
            self.stop();
            return Err(Refusal::new(
                code::APP_NOT_ALLOWED,
                "the owner allows no app for this project any more",
            ));
        }
        Ok((mode, apps))
    }

    fn name_of(&self, app: &str) -> String {
        self.names
            .get(&app.to_lowercase())
            .cloned()
            .unwrap_or_else(|| app.to_string())
    }

    /// The allowed app the model means by `named`: its bundle id, or its
    /// name as the helper lists it.
    fn resolve(&self, named: &str, apps: &[String]) -> Reply<String> {
        let wanted = named.trim().to_lowercase();
        apps.iter()
            .find(|a| a.to_lowercase() == wanted)
            .or_else(|| {
                apps.iter().find(|a| {
                    self.names
                        .get(&a.to_lowercase())
                        .is_some_and(|n| n.to_lowercase() == wanted)
                })
            })
            .cloned()
            .ok_or_else(|| {
                Refusal::new(
                    code::APP_NOT_ALLOWED,
                    format!(
                        "{} is not one of the apps the owner allowed for this project ({})",
                        named.trim(),
                        apps.join(", ")
                    ),
                )
            })
    }

    fn refusal_key(&self) -> String {
        format!("{}\n{}", self.store.home, self.project)
    }

    /// How long the helper's window stays down still, after a no.
    fn refused_lately(&self) -> Option<Duration> {
        let refused = REFUSED_AT.lock().unwrap_or_else(|e| e.into_inner());
        let since = refused.get(&self.refusal_key())?.elapsed();
        (since < ASK_AGAIN_AFTER).then(|| ASK_AGAIN_AFTER - since)
    }

    fn note_refused(&self) {
        REFUSED_AT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(self.refusal_key(), Instant::now());
    }

    /// The helper, started when it is not running.
    fn desktop(&mut self) -> Reply<&mut Box<dyn Desktop>> {
        if self.desktop.is_none() {
            self.desktop = Some((self.open)()?);
        }
        Ok(self.desktop.as_mut().expect("just started"))
    }

    /// A helper that stopped answering is not asked again: the next action
    /// starts a new one (and asks the owner again).
    fn after<T>(&mut self, reply: Reply<T>) -> Reply<T> {
        if let Err(r) = &reply
            && matches!(
                r.code.as_str(),
                code::HELPER_GONE | code::NO_HELPER | code::CANCELLED
            )
        {
            self.stop();
        }
        reply
    }

    /// Every check before the owner is asked: the switches, the helper and
    /// its grants, the consent for exactly the project's apps, and where
    /// the action would land. Nothing is clicked or typed here.
    pub fn prepare(
        &mut self,
        action: &ComputerAction,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Planned, Refused> {
        let mut plan = Planned {
            subject: subject(action.kind(), ""),
            command: action.line(),
            summary: action.line(),
            ..Planned::default()
        };
        match self.prepare_into(action, cancelled, &mut plan) {
            Ok(()) => Ok(plan),
            Err(refusal) => Err(Box::new((refusal, plan))),
        }
    }

    fn prepare_into(
        &mut self,
        action: &ComputerAction,
        cancelled: &dyn Fn() -> bool,
        plan: &mut Planned,
    ) -> Reply<()> {
        let (mode, apps) = self.allowed_now()?;
        plan.mode = mode;
        if !self.model_sees() {
            return Err(Refusal::new(
                code::UNSUPPORTED,
                "this session's model is not listed as taking images, so it could not see the screen",
            ));
        }
        let status = self.desktop().map(|d| d.status());
        let status = self.after(status.and_then(|s| s))?;
        if !status.gui {
            return Err(Refusal::new(
                code::NO_GUI,
                "nobody is signed in at this Mac's screen",
            ));
        }
        if status.locked {
            return Err(Refusal::new(code::LOCKED, "the screen is locked"));
        }
        let (needs_screen, needs_input) = match action {
            ComputerAction::Screenshot => (true, false),
            ComputerAction::Focus { .. } => (false, false),
            _ => (true, true),
        };
        if needs_screen && !status.screen {
            return Err(Refusal::new(
                code::NOT_GRANTED_SCREEN,
                "macOS has not granted Screen Recording to Hive Computer Use; the owner grants it in the console under Settings, Computer use",
            ));
        }
        if needs_input && !status.accessibility {
            return Err(Refusal::new(
                code::NOT_GRANTED_ACCESSIBILITY,
                "macOS has not granted Accessibility to Hive Computer Use; the owner grants it in the console under Settings, Computer use",
            ));
        }
        // A consent for other apps than the project's now (the owner took
        // one off the list) is dropped with the helper, not narrowed.
        match &status.consent {
            Some(held) if held.project != self.project || !same_apps(&held.apps, &apps) => {
                self.stop();
            }
            Some(_) => {}
            // The consent ended (its eight hours, or the owner's Stop in
            // the menu bar): what was seen under it is not clicked on.
            None => self.last = None,
        }
        let ask = ConsentAsk {
            project: self.project.clone(),
            session: self.session_title(),
            apps: apps.clone(),
        };
        // The owner said no a moment ago: no window, from any session.
        if status.consent.is_none()
            && let Some(wait) = self.refused_lately()
        {
            return Err(Refusal::new(
                code::CONSENT_DENIED,
                format!(
                    "the owner did not allow computer use for this project a moment ago; the helper's window is not shown again for {} seconds. Go on without the screen, or ask the owner in words.",
                    wait.as_secs().max(1)
                ),
            ));
        }
        let consent = self.desktop().map(|d| d.consent(&ask, cancelled));
        let consent = consent.and_then(|c| c);
        if let Err(refusal) = &consent
            && refusal.code == code::CONSENT_DENIED
        {
            self.note_refused();
        }
        let consent = self.after(consent)?;
        // What the owner allowed in the helper's window is what was asked,
        // no more and no less: a helper that answers for other apps is not
        // gone on with.
        if consent.project != self.project || !same_apps(&consent.apps, &apps) {
            self.stop();
            return Err(Refusal::new(
                code::FAILED,
                "the helper's consent names other apps than this project's; it was stopped",
            ));
        }
        // The helper's window can stand for two minutes: the owner's
        // switches are read again after it, and they are what counts.
        let (mode, now) = self.allowed_now()?;
        if !same_apps(&now, &apps) {
            self.stop();
            return Err(Refusal::new(
                code::APP_NOT_ALLOWED,
                "the owner changed this project's apps while the helper asked; try again",
            ));
        }
        plan.mode = mode;
        plan.allowed = apps.clone();
        // The picture the owner decides by: what the agent last saw. A
        // screenshot's own card shows none.
        if !matches!(action, ComputerAction::Screenshot) {
            plan.image = self
                .last
                .as_ref()
                .map(|s| s.file.clone())
                .unwrap_or_default();
        }
        if let Some(Ok(listed)) = self.desktop.as_mut().map(|d| d.apps()) {
            for app in listed {
                self.names.insert(app.id.to_lowercase(), app.name);
            }
        }
        match action {
            ComputerAction::Screenshot => {
                plan.app_names = apps.iter().map(|a| self.name_of(a)).collect();
                plan.summary = format!("take a screenshot of {}", plan.app_names.join(", "));
                plan.detail = format!(
                    "A picture of the windows of {}; the rest of the screen is left blank. It is saved in this session's files and sent to the model.",
                    plan.app_names.join(", ")
                );
            }
            ComputerAction::Click { x, y, .. } | ComputerAction::Scroll { x, y, .. } => {
                let Some(last) = self.last.clone() else {
                    return Err(Refusal::new(
                        code::NO_SCREENSHOT,
                        "take a screenshot first: x and y are pixels of the newest one",
                    ));
                };
                if self.unseen {
                    return Err(Refusal::new(
                        code::NO_SCREENSHOT,
                        format!(
                            "{} was taken in this same reply, so you have not seen it yet: look at it, then send the {} in your next reply",
                            last.file,
                            action.kind()
                        ),
                    ));
                }
                if *x < 0 || *y < 0 || *x >= i64::from(last.width) || *y >= i64::from(last.height) {
                    return Err(Refusal::new(
                        code::OUTSIDE,
                        format!(
                            "{x},{y} is outside the newest screenshot ({}x{})",
                            last.width, last.height
                        ),
                    ));
                }
                plan.mark = Some(Mark {
                    x: *x as f64 / f64::from(last.width),
                    y: *y as f64 / f64::from(last.height),
                });
                let probe = self.desktop().map(|d| d.probe(*x, *y));
                let probe = self.after(probe.and_then(|p| p))?;
                if !probe.allowed {
                    let what = if probe.name.is_empty() {
                        "something that is not one of the allowed apps".to_string()
                    } else {
                        probe.name.clone()
                    };
                    return Err(Refusal::new(
                        if probe.code.is_empty() {
                            code::COVERED
                        } else {
                            &probe.code
                        },
                        format!("{x},{y} is on {what}, not on a window of an allowed app"),
                    ));
                }
                plan.app = self.resolve(&probe.app, &apps)?;
                plan.app_name = if probe.name.is_empty() {
                    self.name_of(&plan.app)
                } else {
                    probe.name
                };
                let shot = format!(
                    "the newest screenshot ({}, {}x{})",
                    last.file, last.width, last.height
                );
                match action {
                    ComputerAction::Click { button, .. } => {
                        plan.command =
                            format!("click {} {x},{y} · {}", button.as_str(), plan.app_name);
                        plan.summary =
                            format!("click {} at {x},{y} in {}", button.as_str(), plan.app_name);
                        plan.detail = format!("A {} click at {x},{y} of {shot}.", button.as_str());
                    }
                    ComputerAction::Scroll { dy, .. } => {
                        plan.command = format!("scroll {x},{y} {dy} · {}", plan.app_name);
                        plan.summary =
                            format!("scroll {} at {x},{y} in {}", lines(*dy), plan.app_name);
                        plan.detail = format!("Scrolls {} at {x},{y} of {shot}.", lines(*dy));
                    }
                    _ => {}
                }
            }
            ComputerAction::Type { app, text } => {
                plan.app = self.resolve(app, &apps)?;
                plan.app_name = self.name_of(&plan.app);
                let count = text.chars().count();
                plan.command = format!("type {count} characters · {}", plan.app_name);
                plan.summary = format!("type {count} characters into {}", plan.app_name);
                plan.detail = format!("Types this into {}:\n{text}", plan.app_name);
            }
            ComputerAction::Key { app, key } => {
                plan.app = self.resolve(app, &apps)?;
                plan.app_name = self.name_of(&plan.app);
                plan.command = format!("key {key} · {}", plan.app_name);
                plan.summary = format!("press {key} in {}", plan.app_name);
                plan.detail = format!("Presses {key} in {}.", plan.app_name);
            }
            ComputerAction::Focus { app } => {
                plan.app = self.resolve(app, &apps)?;
                plan.app_name = self.name_of(&plan.app);
                plan.command = format!("focus · {}", plan.app_name);
                plan.summary = format!("bring {} to the front", plan.app_name);
                plan.detail = format!("Brings {} in front of the other windows.", plan.app_name);
            }
        }
        if !plan.image.is_empty() && self.since_shot > 0 {
            plan.note = format!(
                "{} since the picture below was taken, so the screen may look different now.",
                if self.since_shot == 1 {
                    "1 action ran".to_string()
                } else {
                    format!("{} actions ran", self.since_shot)
                }
            );
        }
        plan.subject = subject(action.kind(), &plan.app);
        Ok(())
    }

    /// Carries the action out. The owner's switches are read once more: an
    /// approval can wait for minutes.
    pub fn perform(
        &mut self,
        action: &ComputerAction,
        plan: &Planned,
        cancelled: &dyn Fn() -> bool,
    ) -> Reply<Done> {
        let (mode, apps) = self.allowed_now()?;
        // Planned to run without a card because the mode was On: it still
        // is. (Sent again, it gets its card, or runs by the owner's rule.)
        if plan.mode == ComputerUse::On && mode != ComputerUse::On {
            return Err(Refusal::new(
                code::FAILED,
                "the owner set computer use to ask first while this was about to run; send it again",
            ));
        }
        if !plan.app.is_empty() && !apps.iter().any(|a| a.eq_ignore_ascii_case(&plan.app)) {
            self.stop();
            return Err(Refusal::new(
                code::APP_NOT_ALLOWED,
                format!("the owner took {} off this project's apps", plan.app_name),
            ));
        }
        // The helper's consent covers the apps as they stood when it was
        // asked: any change to the list (a screenshot shows them all) ends
        // it, and the next action asks the owner again.
        if !same_apps(&apps, &plan.allowed) {
            self.stop();
            return Err(Refusal::new(
                code::APP_NOT_ALLOWED,
                "the owner changed this project's apps while this waited; try again",
            ));
        }
        let name = plan.app_name.clone();
        let done = match action {
            ComputerAction::Screenshot => {
                let shot = self.desktop().map(|d| d.screenshot(DEFAULT_MAX_SIDE));
                let shot = self.after(shot.and_then(|s| s))?;
                let kept = self.keep_shot(shot);
                if kept.is_err() {
                    // The helper measures clicks against its new picture
                    // from here on; the older one is no longer the screen.
                    self.last = None;
                }
                kept
            }
            ComputerAction::Click { x, y, button } => {
                let acted = self.desktop().map(|d| d.click(*x, *y, *button, &plan.app));
                let acted = self.after(acted.and_then(|a| a))?;
                // The helper makes the second click of a double only where
                // the same window is still at the point after the first.
                let text = if *button == Button::Double && acted.clicks == 1 {
                    format!(
                        "clicked once at {x},{y} in {name}: the second click of the double click was not made, because what is at that point changed after the first. Take a screenshot to see what the one click did."
                    )
                } else {
                    format!("clicked {} at {x},{y} in {name}", button.as_str())
                };
                Ok(Done {
                    text,
                    ..Done::default()
                })
            }
            ComputerAction::Scroll { x, y, dy } => {
                let acted = self.desktop().map(|d| d.scroll(*x, *y, *dy, &plan.app));
                self.after(acted.and_then(|a| a))?;
                Ok(Done {
                    text: format!("scrolled {} at {x},{y} in {name}", lines(*dy)),
                    ..Done::default()
                })
            }
            ComputerAction::Type { text, .. } => {
                let acted = self
                    .desktop()
                    .map(|d| d.type_text(&plan.app, text, cancelled));
                let acted = self.after(acted.and_then(|a| a)).map_err(|mut r| {
                    // The helper ended inside the text. How far it got is
                    // not known, so the model looks before it types on.
                    if matches!(r.code.as_str(), code::HELPER_GONE | code::CANCELLED) {
                        r.message.push_str(
                            "; part of the text may already be typed: take a screenshot before typing again",
                        );
                    }
                    r
                })?;
                let count = text.chars().count();
                Ok(Done {
                    text: if acted.typed < count {
                        format!(
                            "typed {} of {count} characters into {name} and stopped there: the owner took the keyboard",
                            acted.typed
                        )
                    } else {
                        format!("typed {count} characters into {name}")
                    },
                    ..Done::default()
                })
            }
            ComputerAction::Key { key, .. } => {
                let acted = self.desktop().map(|d| d.key(&plan.app, key));
                self.after(acted.and_then(|a| a))?;
                Ok(Done {
                    text: format!("pressed {key} in {name}"),
                    ..Done::default()
                })
            }
            ComputerAction::Focus { .. } => {
                let acted = self.desktop().map(|d| d.focus(&plan.app));
                self.after(acted.and_then(|a| a))?;
                Ok(Done {
                    text: format!("{name} is in front"),
                    ..Done::default()
                })
            }
        };
        if done.is_ok() && !matches!(action, ComputerAction::Screenshot) {
            self.since_shot = self.since_shot.saturating_add(1);
        }
        done
    }

    /// Saves a screenshot in the session's artifacts and makes it the one
    /// clicks are measured against.
    fn keep_shot(&mut self, shot: hive_computer::Shot) -> Reply<Done> {
        let failed = |why: String| Refusal::new(code::FAILED, why);
        if shot.media_type != "image/jpeg"
            || shot.width == 0
            || shot.height == 0
            || shot.width > DEFAULT_MAX_SIDE
            || shot.height > DEFAULT_MAX_SIDE
        {
            return Err(failed(format!(
                "the helper's screenshot is not a JPEG of at most {DEFAULT_MAX_SIDE} pixels a side"
            )));
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(shot.data.as_bytes())
            .map_err(|_| failed("the helper's screenshot does not decode".to_string()))?;
        if bytes.is_empty() || bytes.len() > MAX_SHOT_BYTES {
            return Err(failed(format!(
                "the helper's screenshot has {} bytes; one picture carries at most {MAX_SHOT_BYTES}",
                bytes.len()
            )));
        }
        if !bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return Err(failed(
                "the helper's screenshot does not begin as a JPEG does".to_string(),
            ));
        }
        std::fs::create_dir_all(&self.artifacts)
            .map_err(|e| failed(format!("the session's files folder cannot be made: {e}")))?;
        let file = save_shot(&self.artifacts, &bytes).map_err(failed)?;
        let record = ShotRecord {
            file: file.clone(),
            sha256: sha256_hex(&bytes),
            width: shot.width,
            height: shot.height,
        };
        self.last = Some(record.clone());
        self.unseen = true;
        self.since_shot = 0;
        let shown: Vec<String> = shot.apps.iter().map(|a| self.name_of(a)).collect();
        let front = if shot.front.is_empty() {
            "none of them".to_string()
        } else {
            self.name_of(&shot.front)
        };
        let text = format!(
            "screenshot {}x{} of {}; frontmost {front}; saved as {file}",
            shot.width,
            shot.height,
            if shown.is_empty() {
                "no open window of the allowed apps".to_string()
            } else {
                shown.join(", ")
            },
        );
        let caption = format!(
            "{SCREENSHOT_NOTE} {file}, {}x{} pixels, {CAPTION_TAIL}",
            shot.width, shot.height
        );
        Ok(Done {
            text,
            picture: Some((
                caption,
                ImageContent {
                    media_type: shot.media_type,
                    data: shot.data,
                },
            )),
            shot: Some(record),
        })
    }

    fn session_title(&self) -> String {
        self.store
            .chat_get(&self.conversation)
            .ok()
            .flatten()
            .map(|c| c.title)
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| self.conversation.clone())
    }

    /// Writes the action's `computer.action` event: what was asked, how it
    /// was allowed, how it ended. A typed text is redacted and cut. The
    /// error is why the event could not be written.
    pub fn record(
        &self,
        action: &ComputerAction,
        plan: &Planned,
        allowed_by: &str,
        outcome: &str,
        refusal_code: &str,
        shot: Option<&ShotRecord>,
    ) -> Result<(), String> {
        let mut d = Map::new();
        d.insert("project".into(), json!(self.project));
        d.insert("conversation".into(), json!(self.conversation));
        d.insert("action".into(), json!(action.kind()));
        if !plan.app.is_empty() {
            d.insert("app".into(), json!(plan.app));
            d.insert("app_name".into(), json!(plan.app_name));
        }
        if !plan.app_names.is_empty() {
            d.insert("app_names".into(), json!(plan.app_names));
        }
        match action {
            ComputerAction::Click { x, y, button } => {
                d.insert("x".into(), json!(x));
                d.insert("y".into(), json!(y));
                d.insert("button".into(), json!(button.as_str()));
            }
            ComputerAction::Scroll { x, y, dy } => {
                d.insert("x".into(), json!(x));
                d.insert("y".into(), json!(y));
                d.insert("dy".into(), json!(dy));
            }
            ComputerAction::Type { text, .. } => {
                // What looks like a secret is recorded as redacted, never
                // as typed: key blocks and service tokens, then the token
                // shapes the providers know (GitHub, JWT).
                let safe = hive_provider::redact(&hive_cred::redact(text, &[]));
                d.insert(
                    "text".into(),
                    json!(safe.chars().take(TEXT_IN_EVENT).collect::<String>()),
                );
                d.insert("text_len".into(), json!(text.chars().count()));
            }
            ComputerAction::Key { key, .. } => {
                d.insert("key".into(), json!(key));
            }
            ComputerAction::Screenshot | ComputerAction::Focus { .. } => {}
        }
        if !allowed_by.is_empty() {
            d.insert("allowed_by".into(), json!(allowed_by));
        }
        d.insert("outcome".into(), json!(outcome));
        if !refusal_code.is_empty() {
            d.insert("code".into(), json!(refusal_code));
        }
        if let Some(s) = shot {
            d.insert(
                "shot".into(),
                json!({"file": s.file, "sha256": s.sha256, "width": s.width, "height": s.height}),
            );
        }
        self.store
            .event(
                &self.conversation,
                COMPUTER_EVENT,
                &self.conversation,
                Value::Object(d),
            )
            .map_err(|e| e.to_string())
    }
}

impl Drop for ComputerDesk {
    fn drop(&mut self) {
        self.stop();
    }
}

/// What the model is told after a refusal: whether trying again makes
/// sense, and that another way round is not wanted.
pub fn refusal_advice(refusal_code: &str) -> &'static str {
    match refusal_code {
        code::NO_SCREENSHOT => "Take a screenshot, then act on what it shows.",
        code::OUTSIDE | code::COVERED => {
            "Take a new screenshot and pick a point inside a window of an allowed app."
        }
        code::OWNER_ACTIVE => {
            "The owner is using the mouse or keyboard and comes first: wait, or tell them what you were about to do."
        }
        code::NOT_RUNNING => "Ask the owner to open the app; do not start it yourself.",
        code::BAD_REQUEST => "Correct the call and try again.",
        code::HELPER_GONE => {
            "The helper ended; the next action starts it again and asks the owner again."
        }
        code::CANCELLED => "The turn was stopped.",
        _ => {
            "This is the owner's or the system's decision: do not do the same thing another way (bash, osascript, another tool); tell the owner what you needed and move on."
        }
    }
}

/// `5 lines down`, `1 line up`.
fn lines(dy: i64) -> String {
    format!(
        "{} {} {}",
        dy.abs(),
        if dy.abs() == 1 { "line" } else { "lines" },
        if dy > 0 { "down" } else { "up" }
    )
}

fn same_apps(a: &[String], b: &[String]) -> bool {
    let set = |v: &[String]| -> std::collections::BTreeSet<String> {
        v.iter().map(|s| s.to_lowercase()).collect()
    };
    set(a) == set(b)
}

/// Writes a screenshot under the next free `shot-NNNN.jpg` of `dir` and
/// answers with its name. The file is made new and never written over: a
/// name somebody took meanwhile, or that is a link, is passed by.
fn save_shot(dir: &std::path::Path, bytes: &[u8]) -> Result<String, String> {
    use std::io::Write as _;
    let cannot = |e: std::io::Error| format!("the screenshot cannot be saved: {e}");
    let first = next_shot_number(dir);
    for number in first..first.saturating_add(100) {
        let name = format!("shot-{number:04}.jpg");
        let made = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(&name));
        match made {
            Ok(mut file) => return file.write_all(bytes).map(|()| name).map_err(cannot),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(cannot(e)),
        }
    }
    Err(
        "the screenshot cannot be saved: no shot-NNNN.jpg name is free in the session's files"
            .to_string(),
    )
}

/// The next free `shot-NNNN.jpg` in `dir`: one past the highest there, so
/// a session that starts again never overwrites a picture an event names.
#[cfg(test)]
fn next_shot_name(dir: &std::path::Path) -> String {
    format!("shot-{:04}.jpg", next_shot_number(dir))
}

fn next_shot_number(dir: &std::path::Path) -> u64 {
    let highest = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let digits = name.strip_prefix("shot-")?.strip_suffix(".jpg")?;
            // Eighteen digits always fit the count; a longer name is
            // someone else's file.
            (digits.len() <= 18 && digits.bytes().all(|b| b.is_ascii_digit()))
                .then(|| digits.parse::<u64>().ok())
                .flatten()
        })
        .max()
        .unwrap_or(0);
    highest + 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::{
        Agent, Approval, ApprovalRequest, Config, SCREENSHOT_DROPPED, SinkFunc, Step, StepKind,
        Turn, Ui, is_turn_start, new,
    };
    use crate::permissions::{Rule, Source};
    use hive_computer::FakeDesktop;
    use hive_provider::{CancelToken, Role};
    use hive_provider_fake::{Reply as Scripted, Script};
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    const SAFARI: &str = "com.apple.Safari";
    const NOTES: &str = "com.apple.Notes";
    const BOTH: &str = "demo=com.apple.Safari|com.apple.Notes";

    fn store() -> (tempfile::TempDir, Store) {
        hive_testutil::neutralize_runner_environment();
        let home = tempfile::tempdir().unwrap();
        let s = Store::open(hive_store::Options {
            home: home.path().display().to_string(),
            create: true,
            now: "2026-11-30T12:00:00Z".into(),
            ..hive_store::Options::default()
        })
        .unwrap();
        (home, s)
    }

    /// The owner's two settings, written the way the console writes them.
    fn open_to(s: &Store, mode: &str, allow: &str) {
        s.set_setting("human", hive_store::COMPUTER_USE_SETTING, mode)
            .unwrap();
        s.set_setting("human", hive_store::COMPUTER_USE_ALLOW_SETTING, allow)
            .unwrap();
    }

    /// A desk over the fake desktop; starting the helper again gives the
    /// same fake, running.
    fn desk(s: &Store, home: &Path, fake: &FakeDesktop) -> ComputerDesk {
        let fake = fake.clone();
        ComputerDesk::new(
            s.clone(),
            "demo",
            "chat-1",
            home.join("artifacts"),
            Box::new(|| true),
            Box::new(move || {
                fake.with(|f| f.stopped = false);
                Ok(Box::new(fake.clone()) as Box<dyn Desktop>)
            }),
        )
        .assume_supported()
    }

    fn never() -> bool {
        false
    }

    /// The owner at the console: answers from a list, a card without an
    /// answer is declined.
    #[derive(Default)]
    struct Owner {
        answers: Vec<Approval>,
        seen: Vec<ApprovalRequest>,
    }

    impl Ui for Arc<Mutex<Owner>> {
        fn approve(&mut self, req: &ApprovalRequest) -> Approval {
            let mut o = self.lock().unwrap();
            o.seen.push(req.clone());
            if o.answers.is_empty() {
                Approval::Deny("no answer".into())
            } else {
                o.answers.remove(0)
            }
        }
        fn ask(
            &mut self,
            _question: &str,
            _choices: &[String],
            _pictures: &[String],
        ) -> Option<String> {
            None
        }
    }

    fn call(args: Value) -> Scripted {
        Scripted {
            tool: COMPUTER_TOOL.into(),
            args,
            ..Scripted::default()
        }
    }

    fn say(text: &str) -> Scripted {
        Scripted {
            content: text.into(),
            ..Scripted::default()
        }
    }

    struct Session {
        agent: Agent,
        steps: Arc<Mutex<Vec<Step>>>,
        owner: Arc<Mutex<Owner>>,
        fake: FakeDesktop,
        store: Store,
        home: tempfile::TempDir,
    }

    impl Session {
        fn turn(&mut self, text: &str) -> String {
            match self.agent.turn(&CancelToken::new(), text).unwrap() {
                Turn::Reply(reply) => reply,
                other => panic!("{other:?}"),
            }
        }

        /// The `computer` steps so far: (request line, result, exit code, image).
        fn computer_steps(&self) -> Vec<(String, String, i32, String)> {
            self.steps
                .lock()
                .unwrap()
                .iter()
                .filter(|s| s.kind == StepKind::Computer)
                .map(|s| {
                    (
                        s.command.clone(),
                        s.content.clone(),
                        s.exit_code.unwrap_or(-1),
                        s.image.clone(),
                    )
                })
                .collect()
        }

        fn seen(&self) -> Vec<ApprovalRequest> {
            self.owner.lock().unwrap().seen.clone()
        }

        fn events(&self) -> Vec<Value> {
            events(&self.store)
        }

        /// What the helper was asked to do, the consent and probe calls
        /// left out.
        fn acted(&self) -> Vec<String> {
            self.fake
                .calls()
                .into_iter()
                .filter(|c| !c.starts_with("consent") && !c.starts_with("probe"))
                .collect()
        }

        fn offers(&self) -> bool {
            self.agent.tools().iter().any(|t| t.name == COMPUTER_TOOL)
        }
    }

    fn events(s: &Store) -> Vec<Value> {
        let conn = s.conn().unwrap();
        let mut stmt = conn
            .prepare("SELECT actor, subject, detail FROM events WHERE action = ?1 ORDER BY seq")
            .unwrap();
        stmt.query_map([COMPUTER_EVENT], |r| {
            let (actor, subject, detail): (String, String, String) =
                (r.get(0)?, r.get(1)?, r.get(2)?);
            Ok((actor, subject, detail))
        })
        .unwrap()
        .map(|row| {
            let (actor, subject, detail) = row.unwrap();
            assert_eq!((actor.as_str(), subject.as_str()), ("chat-1", "chat-1"));
            serde_json::from_str(&detail).unwrap()
        })
        .collect()
    }

    /// A hub session's agent with computer use, a scripted model and a
    /// scripted owner.
    fn session(mode: &str, replies: Vec<Scripted>, answers: Vec<Approval>) -> Session {
        let (home, store) = store();
        open_to(&store, mode, BOTH);
        let fake = FakeDesktop::new();
        let steps: Arc<Mutex<Vec<Step>>> = Arc::default();
        let sink = steps.clone();
        let cfg = Config {
            model: "fake-1".into(),
            cwd: home.path().display().to_string(),
            max_steps: 20,
            interactive: true,
            ..Config::default()
        };
        let mut agent = new(
            Box::new(hive_provider_fake::new(Script {
                replies,
                ..Script::default()
            })),
            Box::new(crate::localenv::new_local_env(cfg.cwd.clone(), None)),
            cfg,
            vec![Box::new(SinkFunc(move |s| sink.lock().unwrap().push(s)))],
        );
        let owner = Arc::new(Mutex::new(Owner {
            answers,
            seen: Vec::new(),
        }));
        agent.set_ui(Arc::new(Mutex::new(owner.clone())));
        agent.set_computer(desk(&store, home.path(), &fake));
        Session {
            agent,
            steps,
            owner,
            fake,
            store,
            home,
        }
    }

    fn click(x: i64, y: i64) -> Scripted {
        call(json!({"action": "click", "x": x, "y": y}))
    }

    fn screenshot() -> Scripted {
        call(json!({"action": "screenshot"}))
    }

    #[test]
    fn a_call_is_read_strictly() {
        let parse = ComputerAction::parse;
        assert_eq!(
            parse(r#"{"action":"screenshot"}"#),
            Ok(ComputerAction::Screenshot)
        );
        assert_eq!(
            parse(r#"{"action":"click","x":412.0,"y":233,"button":"double"}"#),
            Ok(ComputerAction::Click {
                x: 412,
                y: 233,
                button: Button::Double
            })
        );
        assert_eq!(
            parse(r#"{"action":"key","app":" com.apple.Safari ","key":"Cmd+L"}"#),
            Ok(ComputerAction::Key {
                app: SAFARI.into(),
                key: "cmd+l".into()
            })
        );
        for (args, want) in [
            ("not json", "action is missing"),
            (r#"{"action":"drag","x":1,"y":2}"#, "unknown action"),
            (r#"{"action":"click","y":2}"#, "x is missing"),
            (
                r#"{"action":"click","x":"1","y":2}"#,
                "x must be a whole number",
            ),
            // A model that counts in fractions of the picture: not a click
            // in the corner.
            (
                r#"{"action":"click","x":0.42,"y":0.31}"#,
                "x must be a whole number",
            ),
            (
                r#"{"action":"click","x":412.4,"y":233}"#,
                "x must be a whole number",
            ),
            (
                r#"{"action":"click","x":1e300,"y":2}"#,
                "x must be a whole number",
            ),
            // What is typed is what the card shows: one visible line.
            (
                r#"{"action":"type","app":"a","text":"see you at 5\n"}"#,
                "a line break",
            ),
            (
                r#"{"action":"type","app":"a","text":"name\tnext"}"#,
                "a tab",
            ),
            (
                r#"{"action":"type","app":"a","text":"a\u001bb"}"#,
                "a control character (U+001B)",
            ),
            (
                r#"{"action":"type","app":"a","text":"a\u0008b"}"#,
                "a control character (U+0008)",
            ),
            (
                r#"{"action":"type","app":"a","text":"evil\u202etxt.exe"}"#,
                "turns the text's direction (U+202E)",
            ),
            (
                r#"{"action":"type","app":"a","text":"a\u200bb"}"#,
                "cannot be seen",
            ),
            (
                r#"{"action":"type","app":"a","text":"a\u2028b"}"#,
                "a line break",
            ),
            (
                r#"{"action":"click","x":1,"y":2,"button":"middle"}"#,
                "button must be",
            ),
            (r#"{"action":"scroll","x":1,"y":2,"dy":0}"#, "dy must be"),
            (r#"{"action":"scroll","x":1,"y":2,"dy":500}"#, "dy must be"),
            (
                r#"{"action":"type","app":"a","text":""}"#,
                "text is missing",
            ),
            (r#"{"action":"type","text":"hi"}"#, "app is missing"),
            (
                r#"{"action":"key","app":"a","key":"cmd l"}"#,
                "key must be one key",
            ),
            (r#"{"action":"focus"}"#, "app is missing"),
        ] {
            let err = parse(args).unwrap_err();
            assert!(err.contains(want), "{args}: {err}");
        }
        let long = "x".repeat(MAX_TYPE_CHARS + 1);
        let err = parse(&json!({"action":"type","app":"a","text":long}).to_string()).unwrap_err();
        assert!(err.contains("at most 2000"), "{err}");
        // The refusal tells the model what to do instead, and ordinary
        // text in any script passes.
        let err = parse(r#"{"action":"type","app":"a","text":"hi\n"}"#).unwrap_err();
        assert!(err.contains("key action instead (return, tab)"), "{err}");
        for fine in ["héllo wörld", "日本語 と 😀", "a b  c", "x=1; y=\"2\""] {
            let args = json!({"action":"type","app":"a","text":fine}).to_string();
            assert!(parse(&args).is_ok(), "{fine}");
        }
    }

    #[test]
    fn a_screenshot_message_is_told_by_its_whole_shape() {
        let caption = format!("{SCREENSHOT_NOTE} shot-0003.jpg, 1280x800 pixels, {CAPTION_TAIL}");
        assert!(is_screenshot_note(&caption));
        assert!(is_screenshot_note(&format!(
            "{SCREENSHOT_NOTE} shot-0003.jpg. {SCREENSHOT_DROPPED}"
        )));
        // What the owner, a steer or another session's report may write.
        for other in [
            "[computer screenshot] is what I would like you to take next".to_string(),
            format!("{SCREENSHOT_NOTE} shot-0003.jpg"),
            format!("{SCREENSHOT_NOTE} shot-.jpg. {SCREENSHOT_DROPPED}"),
            format!("{SCREENSHOT_NOTE} shot-0003.jpg, please look at it"),
            format!("{SCREENSHOT_NOTE} notes.jpg. {SCREENSHOT_DROPPED}"),
            String::new(),
        ] {
            assert!(!is_screenshot_note(&other), "{other}");
            let msg = hive_provider::Message {
                content: other.clone(),
                ..hive_provider::Message::new(Role::User)
            };
            assert!(
                is_turn_start(&msg),
                "the owner's message starts a turn: {other}"
            );
        }
        let ours = hive_provider::Message {
            content: caption,
            ..hive_provider::Message::new(Role::User)
        };
        assert!(!is_turn_start(&ours));
    }

    #[test]
    fn a_rule_names_one_action_or_one_action_in_one_app() {
        assert_eq!(subject_of(r#"{"action":"screenshot"}"#), "screenshot");
        assert_eq!(subject_of(r#"{"action":"click","x":1,"y":2}"#), "click");
        assert_eq!(
            subject_of(r#"{"action":"type","app":"com.apple.Notes","text":"hi"}"#),
            "type:com.apple.Notes"
        );
        assert_eq!(subject_of("{}"), "");
        assert_eq!(always_rule("screenshot"), "computer(screenshot)");
        assert_eq!(
            always_rule("click:com.apple.Safari"),
            "computer(click:com.apple.Safari)"
        );
        assert_eq!(always_rule(" "), "", "never the tool as a whole");
        // A typed text is never in the line a step shows.
        let typed = ComputerAction::Type {
            app: NOTES.into(),
            text: "my secret".into(),
        };
        assert_eq!(typed.line(), "type 9 characters · com.apple.Notes");
    }

    #[test]
    fn a_screenshot_never_takes_the_name_of_an_earlier_one() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(next_shot_name(dir.path()), "shot-0001.jpg");
        for name in [
            "shot-0003.jpg",
            "shot-0001.jpg",
            "shot-x.jpg",
            "shot-+9.jpg",
            "shot-4294967295.jpg",
            "shot-18446744073709551615.jpg",
            "report.html",
        ] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        assert_eq!(
            next_shot_name(dir.path()),
            "shot-4294967296.jpg",
            "a long number somebody put there is counted on from; twenty digits are not a count"
        );
        assert_eq!(next_shot_name(&dir.path().join("missing")), "shot-0001.jpg");

        // Saving never writes over a file, also one the listing passes by.
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(save_shot(dir.path(), b"one").unwrap(), "shot-0001.jpg");
        std::fs::write(dir.path().join("elsewhere"), b"kept").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            dir.path().join("elsewhere"),
            dir.path().join("shot-0002.jpg"),
        )
        .unwrap();
        let saved = save_shot(dir.path(), b"two").unwrap();
        #[cfg(unix)]
        assert_eq!(
            saved, "shot-0003.jpg",
            "a link is listed, and never written through"
        );
        assert_eq!(std::fs::read(dir.path().join(&saved)).unwrap(), b"two");
        assert_eq!(
            std::fs::read(dir.path().join("elsewhere")).unwrap(),
            b"kept"
        );
        assert_eq!(
            std::fs::read(dir.path().join("shot-0001.jpg")).unwrap(),
            b"one"
        );
    }

    #[test]
    fn the_tool_is_offered_only_where_the_owner_opened_it() {
        let _serial = crate::test_helpers::serial();
        let mut s = session("ask", Vec::new(), Vec::new());
        assert!(s.offers());
        let tool = s
            .agent
            .tools()
            .into_iter()
            .find(|t| t.name == COMPUTER_TOOL)
            .unwrap();
        assert!(
            tool.description
                .contains("com.apple.Safari, com.apple.Notes"),
            "{}",
            tool.description
        );
        assert!(
            s.agent
                .offered_tool_names()
                .contains(&COMPUTER_TOOL.to_string())
        );

        // The owner's switch, read again each time.
        open_to(&s.store, "off", BOTH);
        assert!(!s.offers());
        open_to(&s.store, "on", BOTH);
        assert!(s.offers());
        // Another project's list is not this project's.
        open_to(&s.store, "on", "other=com.apple.Safari");
        assert!(!s.offers());
        open_to(&s.store, "on", BOTH);
        // A value an agent wrote counts as off.
        s.store
            .set_setting("aurora", hive_store::COMPUTER_USE_SETTING, "on")
            .unwrap();
        assert!(!s.offers());
        open_to(&s.store, "ask", BOTH);
        assert!(s.offers());

        // A deny rule for the whole tool withdraws it; one for a part does not.
        s.agent
            .add_permission(Rule::parse(false, "computer(type:*)", Source::Setting).unwrap());
        assert!(s.offers());
        s.agent
            .add_permission(Rule::parse(false, "computer", Source::Session).unwrap());
        assert!(!s.offers());
        s.agent.clear_session_permissions();
        assert!(s.offers());

        // Read-only and lockdown sessions never get it.
        s.agent.cfg.read_only = true;
        assert!(!s.offers());
        s.agent.cfg.read_only = false;
        s.agent.cfg.lockdown = Some(crate::lockdown::Lockdown::default());
        assert!(!s.offers());
        s.agent.cfg.lockdown = None;
        // Nor a helper agent, whose owner is the run that started it.
        s.agent.cfg.depth = 1;
        assert!(!s.offers());
        s.agent.cfg.depth = 0;
        assert!(s.offers());
    }

    #[test]
    fn a_run_without_an_owner_or_a_model_that_sees_gets_no_tool() {
        let _serial = crate::test_helpers::serial();
        let (home, store) = store();
        open_to(&store, "on", BOTH);
        let fake = FakeDesktop::new();
        let cfg = Config {
            model: "fake-1".into(),
            cwd: home.path().display().to_string(),
            interactive: true,
            ..Config::default()
        };
        let mut agent = new(
            Box::new(hive_provider_fake::new(Script::default())),
            Box::new(crate::localenv::new_local_env(cfg.cwd.clone(), None)),
            cfg,
            Vec::new(),
        );
        let has = |a: &Agent| a.tools().iter().any(|t| t.name == COMPUTER_TOOL);
        // No desk: a daemon job, a terminal chat.
        assert!(!has(&agent));
        // A desk but nobody to ask.
        agent.set_computer(desk(&store, home.path(), &fake));
        assert!(!has(&agent));
        let owner: Arc<Mutex<Owner>> = Arc::default();
        agent.set_ui(Arc::new(Mutex::new(owner)));
        assert!(has(&agent));

        // A model that is not listed as taking images.
        let sees = Arc::new(AtomicBool::new(false));
        let asked = sees.clone();
        let fake2 = fake.clone();
        agent.set_computer(
            ComputerDesk::new(
                store.clone(),
                "demo",
                "chat-1",
                home.path().join("artifacts"),
                Box::new(move || asked.load(Ordering::SeqCst)),
                Box::new(move || Ok(Box::new(fake2.clone()) as Box<dyn Desktop>)),
            )
            .assume_supported(),
        );
        assert!(!has(&agent));
        assert!(fake.calls().is_empty(), "nothing asked the helper");

        // A call from a session that never had the tool is an unknown tool:
        // no step of its own, no event, nothing asked of the helper.
        let mut blind = new(
            Box::new(hive_provider_fake::new(Script {
                replies: vec![screenshot(), say("No such tool.")],
                ..Script::default()
            })),
            Box::new(crate::localenv::new_local_env(
                home.path().display().to_string(),
                None,
            )),
            Config {
                model: "fake-1".into(),
                cwd: home.path().display().to_string(),
                max_steps: 5,
                interactive: true,
                ..Config::default()
            },
            Vec::new(),
        );
        blind.set_ui(Arc::new(Mutex::new(Arc::new(Mutex::new(Owner::default())))));
        open_to(&store, "off", BOTH);
        blind.set_computer(desk(&store, home.path(), &fake));
        match blind.turn(&CancelToken::new(), "look").unwrap() {
            Turn::Reply(reply) => assert_eq!(reply, "No such tool."),
            other => panic!("{other:?}"),
        }
        let told = blind.messages();
        let told = told.iter().find(|m| m.role == Role::Tool).unwrap();
        assert!(
            told.content.contains("unknown tool computer"),
            "{}",
            told.content
        );
        assert!(events(&store).is_empty());
        assert!(fake.calls().is_empty());
        open_to(&store, "on", BOTH);

        // A machine that cannot have it at all.
        let mut plain = ComputerDesk::new(
            store.clone(),
            "demo",
            "chat-1",
            home.path().join("artifacts"),
            Box::new(|| true),
            Box::new(|| Err(Refusal::new(code::NO_HELPER, "none"))),
        );
        plain.supported = false;
        assert!(!plain.offered());
    }

    #[test]
    fn under_ask_every_action_is_a_card_with_the_picture_and_the_spot() {
        let _serial = crate::test_helpers::serial();
        let mut s = session(
            "ask",
            vec![screenshot(), click(640, 400), say("Done.")],
            vec![Approval::Allow, Approval::Allow],
        );
        assert_eq!(s.turn("open the page"), "Done.");

        let seen = s.seen();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].tool, COMPUTER_TOOL);
        assert_eq!(seen[0].summary, "take a screenshot of Safari, Notes");
        assert_eq!(seen[0].always, "computer(screenshot)");
        assert_eq!(seen[0].image, "");
        assert!(seen[0].must_ask, "Auto does not answer for the owner");
        assert_eq!(seen[1].summary, "click left at 640,400 in Safari");
        assert_eq!(seen[1].always, "computer(click:com.apple.Safari)");
        assert_eq!(seen[1].image, "shot-0001.jpg");
        assert_eq!(seen[1].mark, Some(Mark { x: 0.5, y: 0.5 }));
        assert_eq!(seen[1].app_name, "Safari");
        assert!(seen[1].must_ask);
        assert!(
            seen[1].detail.contains("shot-0001.jpg, 1280x800"),
            "{}",
            seen[1].detail
        );

        assert_eq!(
            s.computer_steps(),
            [
                (
                    "screenshot".to_string(),
                    "screenshot 1280x800 of Safari, Notes; frontmost Safari; saved as shot-0001.jpg"
                        .to_string(),
                    0,
                    "shot-0001.jpg".to_string()
                ),
                (
                    "click left 640,400 · Safari".to_string(),
                    "clicked left at 640,400 in Safari".to_string(),
                    0,
                    String::new()
                ),
            ]
        );
        assert_eq!(s.acted(), ["screenshot 1280", "click left 640,400"]);
        assert_eq!(
            s.fake.with(|f| f.consent_windows),
            1,
            "asked once a session"
        );

        // The picture is a file of the session, and reached the model.
        let file = s.home.path().join("artifacts").join("shot-0001.jpg");
        let bytes = std::fs::read(&file).unwrap();
        assert_eq!(&bytes[..3], [0xFF, 0xD8, 0xFF]);
        let msgs = s.agent.messages();
        let shots: Vec<_> = msgs
            .iter()
            .filter(|m| m.role == Role::User && m.content.starts_with(SCREENSHOT_NOTE))
            .collect();
        assert_eq!(shots.len(), 1);
        assert_eq!(shots[0].images.len(), 1);
        assert_eq!(shots[0].images[0].media_type, "image/jpeg");
        assert!(shots[0].content.contains("shot-0001.jpg, 1280x800 pixels"));
        assert!(
            !is_turn_start(shots[0]),
            "a picture is not the owner speaking"
        );
        // It follows the result of the call that made it.
        let at = msgs
            .iter()
            .position(|m| m.content.starts_with(SCREENSHOT_NOTE))
            .unwrap();
        assert_eq!(msgs[at - 1].role, Role::Tool);
        assert!(msgs[at - 1].content.contains("saved as shot-0001.jpg"));

        let events = s.events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["project"], "demo");
        assert_eq!(events[0]["conversation"], "chat-1");
        assert_eq!(events[0]["action"], "screenshot");
        assert_eq!(events[0]["app_names"], json!(["Safari", "Notes"]));
        assert_eq!(events[0]["allowed_by"], "approval");
        assert_eq!(events[0]["outcome"], "ok");
        assert_eq!(events[0]["shot"]["file"], "shot-0001.jpg");
        assert_eq!(events[0]["shot"]["sha256"], sha256_hex(&bytes));
        assert_eq!(events[0]["shot"]["width"], 1280);
        assert_eq!(events[0]["shot"]["height"], 800);
        assert!(events[0].get("code").is_none() && events[0].get("app").is_none());
        assert_eq!(
            events[1],
            json!({"project": "demo", "conversation": "chat-1", "action": "click",
                   "app": SAFARI, "app_name": "Safari", "x": 640, "y": 400, "button": "left",
                   "allowed_by": "approval", "outcome": "ok"})
        );
    }

    #[test]
    fn always_covers_one_action_in_one_app_and_a_no_is_final() {
        let _serial = crate::test_helpers::serial();
        let mut s = session(
            "ask",
            vec![
                screenshot(),
                click(10, 10),
                click(20, 20),
                screenshot(),
                say("First."),
                click(30, 30),
                say("Second."),
            ],
            vec![
                Approval::Always,
                Approval::Always,
                Approval::Deny("not in Notes".into()),
            ],
        );
        assert_eq!(s.turn("go"), "First.");
        // Two cards: the first screenshot and the first click in Safari.
        assert_eq!(s.seen().len(), 2);
        assert_eq!(
            s.acted(),
            [
                "screenshot 1280",
                "click left 10,10",
                "click left 20,20",
                "screenshot 1280"
            ]
        );
        let by: Vec<String> = s
            .events()
            .iter()
            .map(|e| e["allowed_by"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(by, ["approval", "approval", "rule", "rule"]);

        // The same click lands in another app: that is a new question.
        s.fake.with(|f| f.front = NOTES.into());
        assert_eq!(s.turn("again"), "Second.");
        let seen = s.seen();
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[2].summary, "click left at 30,30 in Notes");
        assert_eq!(seen[2].always, "computer(click:com.apple.Notes)");
        assert_eq!(seen[2].image, "shot-0002.jpg");
        assert_eq!(
            s.acted().len(),
            4,
            "the declined click never reached the helper"
        );
        let last = s.computer_steps().pop().unwrap();
        assert_eq!(
            (last.0.as_str(), last.1.as_str(), last.2),
            (
                "click left 30,30 · Notes",
                "denied by the owner: not in Notes",
                126
            )
        );
        let event = s.events().pop().unwrap();
        assert_eq!(event["outcome"], "denied");
        assert_eq!(event["app"], NOTES);
        assert!(event.get("allowed_by").is_none());
        let told = s.agent.messages();
        let told = told.iter().rev().find(|m| m.role == Role::Tool).unwrap();
        assert!(
            told.content.contains("declined by the user: not in Notes"),
            "{}",
            told.content
        );
    }

    #[test]
    fn a_blanket_allow_rule_is_not_the_owners_answer() {
        let _serial = crate::test_helpers::serial();
        let mut s = session(
            "ask",
            vec![screenshot(), say("Looked.")],
            vec![Approval::Allow],
        );
        // What a flag, a setting, or an agent's own words could add.
        for (spec, source) in [
            ("computer", Source::Session),
            ("computer", Source::Flag),
            ("computer(screenshot)", Source::Setting),
            ("*", Source::Flag),
            // Nor a pattern that covers more than one action in one app.
            ("computer(?*)", Source::Session),
            ("computer(screen*)", Source::Session),
            ("comput*(screenshot)", Source::Session),
            ("*(screenshot)", Source::Session),
        ] {
            s.agent
                .add_permission(Rule::parse(true, spec, source).unwrap());
        }
        assert_eq!(s.turn("look"), "Looked.");
        assert_eq!(s.seen().len(), 1, "the owner was still asked");
        assert_eq!(s.events()[0]["allowed_by"], "approval");
    }

    #[test]
    fn under_on_actions_in_the_projects_apps_run_without_a_card() {
        let _serial = crate::test_helpers::serial();
        let secret = format!("token ops_{} and more", "a1B2".repeat(8));
        let mut s = session(
            "on",
            vec![
                screenshot(),
                call(json!({"action": "type", "app": "Notes", "text": secret})),
                call(json!({"action": "key", "app": NOTES, "key": "return"})),
                call(json!({"action": "scroll", "x": 5, "y": 6, "dy": -3})),
                call(json!({"action": "focus", "app": SAFARI})),
                say("Typed."),
            ],
            Vec::new(),
        );
        assert_eq!(s.turn("write it down"), "Typed.");
        assert!(s.seen().is_empty(), "no card under on");
        let count = secret.chars().count();
        let steps = s.computer_steps();
        assert_eq!(
            steps.iter().map(|s| s.0.clone()).collect::<Vec<_>>(),
            [
                "screenshot".to_string(),
                format!("type {count} characters · Notes"),
                "key return · Notes".to_string(),
                // Typing brought Notes to the front, so the point is on Notes.
                "scroll 5,6 -3 · Notes".to_string(),
                "focus · Safari".to_string(),
            ]
        );
        assert_eq!(steps[1].1, format!("typed {count} characters into Notes"));
        assert_eq!(steps[2].1, "pressed return in Notes");
        assert_eq!(steps[3].1, "scrolled 3 lines up at 5,6 in Notes");
        assert_eq!(steps[4].1, "Safari is in front");
        assert!(
            s.steps
                .lock()
                .unwrap()
                .iter()
                .all(|s| !s.content.contains("ops_") && !s.command.contains("ops_")),
            "the typed text is in no step"
        );
        let events = s.events();
        assert!(
            events
                .iter()
                .all(|e| e["allowed_by"] == "on" && e["outcome"] == "ok")
        );
        // The typed text is kept for the owner, with what looks like a
        // secret taken out.
        assert_eq!(events[1]["text_len"], count);
        let text = events[1]["text"].as_str().unwrap();
        assert!(!text.contains("ops_a1B2"), "{text}");
        assert!(
            text.starts_with("token ") && text.ends_with(" and more"),
            "{text}"
        );
        assert_eq!(events[2]["key"], "return");
        assert_eq!(events[3]["dy"], -3);
    }

    #[test]
    fn a_long_typed_text_is_cut_in_the_event() {
        let _serial = crate::test_helpers::serial();
        let (home, store) = store();
        open_to(&store, "on", BOTH);
        let d = desk(&store, home.path(), &FakeDesktop::new());
        let text = "é".repeat(500);
        let action = ComputerAction::Type {
            app: NOTES.into(),
            text,
        };
        d.record(&action, &Planned::default(), "on", "ok", "", None)
            .unwrap();
        let event = events(&store).pop().unwrap();
        assert_eq!(event["text"].as_str().unwrap().chars().count(), 200);
        assert_eq!(event["text_len"], 500);

        // Token shapes the providers know are taken out too.
        let pat = format!("github_pat_{}", "aB3".repeat(10));
        let action = ComputerAction::Type {
            app: NOTES.into(),
            text: format!("login {pat} done"),
        };
        d.record(&action, &Planned::default(), "on", "ok", "", None)
            .unwrap();
        let event = events(&store).pop().unwrap();
        assert_eq!(event["text"], "login [redacted] done");
    }

    #[test]
    fn the_record_of_an_action_cannot_be_deleted() {
        let _serial = crate::test_helpers::serial();
        let (home, store) = store();
        open_to(&store, "on", BOTH);
        let d = desk(&store, home.path(), &FakeDesktop::new());
        d.record(
            &ComputerAction::Screenshot,
            &Planned::default(),
            "on",
            "ok",
            "",
            None,
        )
        .unwrap();
        assert!(!hive_store::ddl::PRUNABLE_EVENT_ACTIONS.contains(&COMPUTER_EVENT));
        let conn = store.conn().unwrap();
        let err = conn
            .execute("DELETE FROM events WHERE action = ?1", [COMPUTER_EVENT])
            .unwrap_err()
            .to_string();
        assert!(err.contains("append-only"), "{err}");
        let err = conn
            .execute(
                "UPDATE events SET detail = '{}' WHERE action = ?1",
                [COMPUTER_EVENT],
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("append-only"), "{err}");
        assert_eq!(events(&store).len(), 1);
    }

    #[test]
    fn the_owners_switches_stop_the_next_action_and_end_the_helper() {
        let _serial = crate::test_helpers::serial();
        let mut s = session(
            "on",
            vec![
                screenshot(),
                say("One."),
                click(1, 1),
                say("Two."),
                screenshot(),
                say("Three."),
                screenshot(),
                say("Four."),
            ],
            Vec::new(),
        );
        assert_eq!(s.turn("look"), "One.");
        assert!(s.fake.with(|f| f.consent.is_some()));

        // Off: the tool goes, and a call the model makes anyway is refused.
        open_to(&s.store, "off", BOTH);
        assert!(!s.offers());
        assert_eq!(s.turn("click"), "Two.");
        let last = s.computer_steps().pop().unwrap();
        assert_eq!(last.0, "click left 1,1");
        assert!(last.1.starts_with("refused (switched_off)"), "{}", last.1);
        assert_eq!(last.2, 1);
        assert!(
            s.fake.with(|f| f.stopped && f.consent.is_none()),
            "the consent ended with it"
        );
        assert_eq!(s.acted(), ["screenshot 1280", "stop"]);
        let event = s.events().pop().unwrap();
        assert_eq!(
            (event["outcome"].as_str(), event["code"].as_str()),
            (Some("refused"), Some("switched_off"))
        );

        // `hive stop` stops this too.
        open_to(&s.store, "on", BOTH);
        s.store.set_setting("human", "stop", "1").unwrap();
        assert_eq!(s.turn("look"), "Three.");
        let last = s.computer_steps().pop().unwrap();
        assert!(last.1.starts_with("refused (stopped)"), "{}", last.1);
        s.store.set_setting("human", "stop", "0").unwrap();

        // On again: the helper starts again and the owner is asked again.
        assert_eq!(s.turn("look"), "Four.");
        assert_eq!(s.fake.with(|f| f.consent_windows), 2);
        assert_eq!(s.computer_steps().pop().unwrap().2, 0);
    }

    #[test]
    fn taking_an_app_off_the_list_ends_the_consent_that_covered_it() {
        let _serial = crate::test_helpers::serial();
        let (home, store) = store();
        open_to(&store, "on", BOTH);
        let fake = FakeDesktop::new();
        let mut d = desk(&store, home.path(), &fake);
        let plan = d.prepare(&ComputerAction::Screenshot, &never).unwrap();
        d.perform(&ComputerAction::Screenshot, &plan, &|| false)
            .unwrap();
        assert_eq!(
            fake.with(|f| f.consent.clone().unwrap().apps),
            [SAFARI, NOTES]
        );

        open_to(&store, "on", "demo=com.apple.Safari");
        // Notes is no longer an app the model may name ...
        let typed = ComputerAction::Type {
            app: NOTES.into(),
            text: "x".into(),
        };
        let (refusal, _) = *d.prepare(&typed, &never).unwrap_err();
        assert_eq!(refusal.code, code::APP_NOT_ALLOWED);
        // ... and the helper was started again with a consent for Safari alone.
        assert_eq!(fake.with(|f| f.consent_windows), 2);
        assert_eq!(fake.with(|f| f.consent.clone().unwrap().apps), [SAFARI]);
        // The screenshot clicks were measured against went with the helper.
        let click = ComputerAction::Click {
            x: 1,
            y: 1,
            button: Button::Left,
        };
        let (refusal, _) = *d.prepare(&click, &never).unwrap_err();
        assert_eq!(refusal.code, code::NO_SCREENSHOT);

        // Between the owner's yes and the action the list is read once more.
        open_to(&store, "on", BOTH);
        let plan = d.prepare(&typed, &never).unwrap();
        open_to(&store, "on", "demo=com.apple.Safari");
        let refusal = d.perform(&typed, &plan, &|| false).unwrap_err();
        assert_eq!(refusal.code, code::APP_NOT_ALLOWED);
        assert!(!fake.calls().iter().any(|c| c.starts_with("type")));

        // Also for a screenshot, which shows every app of the consent: an
        // app taken off while the card waited is not in the picture.
        open_to(&store, "on", BOTH);
        let shot = ComputerAction::Screenshot;
        let plan = d.prepare(&shot, &never).unwrap();
        assert_eq!(plan.allowed, [SAFARI, NOTES]);
        let before = fake.with(|f| f.shots);
        open_to(&store, "on", "demo=com.apple.Safari");
        let refusal = d.perform(&shot, &plan, &|| false).unwrap_err();
        assert_eq!(refusal.code, code::APP_NOT_ALLOWED);
        assert_eq!(fake.with(|f| f.shots), before, "no picture was taken");
        assert!(fake.with(|f| f.stopped), "the wider consent ended");
    }

    #[test]
    fn a_consent_that_ended_takes_its_screenshot_with_it() {
        let _serial = crate::test_helpers::serial();
        let (home, store) = store();
        open_to(&store, "ask", BOTH);
        let fake = FakeDesktop::new();
        let mut d = desk(&store, home.path(), &fake);
        let shot = ComputerAction::Screenshot;
        let plan = d.prepare(&shot, &never).unwrap();
        d.perform(&shot, &plan, &|| false).unwrap();
        d.shown();
        let click = ComputerAction::Click {
            x: 10,
            y: 10,
            button: Button::Left,
        };
        let plan = d.prepare(&click, &never).unwrap();
        assert_eq!(plan.image, "shot-0001.jpg");
        assert_eq!(plan.mode, ComputerUse::Ask);

        // The owner picks Stop in the helper's menu bar item (or its eight
        // hours pass): the helper lives on without a consent.
        fake.with(|f| f.consent = None);
        let (refusal, plan) = *d.prepare(&click, &never).unwrap_err();
        assert_eq!(refusal.code, code::NO_SCREENSHOT);
        assert_eq!(plan.image, "", "the card shows no picture from before");
        assert_eq!(
            fake.with(|f| f.consent_windows),
            2,
            "the owner was asked again"
        );

        // The mode that counts is the one read after the helper's window.
        let plan = d.prepare(&shot, &never).unwrap();
        assert_eq!(plan.mode, ComputerUse::Ask);
        open_to(&store, "on", BOTH);
        assert_eq!(d.prepare(&shot, &never).unwrap().mode, ComputerUse::On);
    }

    #[test]
    fn what_cannot_be_done_is_refused_before_the_owner_is_asked() {
        let _serial = crate::test_helpers::serial();
        let mut s = session(
            "ask",
            vec![
                click(5, 5),
                screenshot(),
                click(5000, 5),
                click(7, 7),
                call(json!({"action": "type", "app": "com.apple.Terminal", "text": "ls"})),
                say("Stuck."),
            ],
            vec![Approval::Allow],
        );
        // After the screenshot, Terminal's window covers the point.
        s.fake.with(|f| f.covered_by = "com.apple.Terminal".into());
        assert_eq!(s.turn("try"), "Stuck.");
        assert_eq!(s.seen().len(), 1, "only the screenshot was a question");
        let steps = s.computer_steps();
        let codes: Vec<&str> = steps
            .iter()
            .map(|s| s.1.split([' ', ':']).nth(1).unwrap_or(""))
            .collect();
        assert_eq!(
            codes,
            [
                "(no_screenshot)",
                "1280x800",
                "(outside)",
                "(covered)",
                "(app_not_allowed)"
            ]
        );
        assert!(steps[3].1.contains("7,7 is on Terminal"), "{}", steps[3].1);
        assert_eq!(s.acted(), ["screenshot 1280"]);
        let events = s.events();
        assert_eq!(events.len(), 5);
        assert!(events[0].get("allowed_by").is_none());
        assert_eq!(events[3]["code"], "covered");
        // The model is told why, and not to go round.
        let msgs = s.agent.messages();
        let told: Vec<&str> = msgs
            .iter()
            .filter(|m| m.role == Role::Tool)
            .map(|m| m.content.as_str())
            .collect();
        assert!(
            told[0].contains("refused (no_screenshot)") && told[0].contains("Take a screenshot"),
            "{}",
            told[0]
        );
        assert!(
            told[4].contains("do not do the same thing another way"),
            "{}",
            told[4]
        );
    }

    #[test]
    fn the_helpers_refusals_are_steps_and_events_too() {
        let _serial = crate::test_helpers::serial();
        // No grant: nothing is asked of the owner, in the helper or the console.
        let mut s = session("ask", vec![screenshot(), say("No.")], vec![Approval::Allow]);
        s.fake.with(|f| f.screen = false);
        assert_eq!(s.turn("look"), "No.");
        assert!(s.seen().is_empty());
        assert_eq!(s.fake.with(|f| f.consent_windows), 0);
        assert!(
            s.computer_steps()[0]
                .1
                .starts_with("refused (not_granted_screen)")
        );
        assert_eq!(s.events()[0]["code"], "not_granted_screen");

        // The owner says no in the helper's window.
        let mut s = session(
            "ask",
            vec![screenshot(), say("No."), screenshot(), say("Still no.")],
            vec![Approval::Allow],
        );
        s.fake.with(|f| f.grant_consent = false);
        assert_eq!(s.turn("look"), "No.");
        assert!(
            s.seen().is_empty(),
            "no card after a no in the helper's window"
        );
        assert!(
            s.computer_steps()[0]
                .1
                .starts_with("refused (consent_denied)")
        );
        assert!(s.acted().is_empty());

        // Asked again at once, from this session or another of the project:
        // the window does not come up a second time.
        s.fake.with(|f| f.grant_consent = true);
        assert_eq!(s.turn("try again"), "Still no.");
        let again = &s.computer_steps()[1].1;
        assert!(
            again.starts_with("refused (consent_denied)") && again.contains("not shown again"),
            "{again}"
        );
        assert_eq!(
            s.fake.with(|f| f.consent_windows),
            1,
            "the window came up again right after a no"
        );

        // Approved in the console, then the owner takes the mouse.
        let mut s = session(
            "ask",
            vec![screenshot(), click(3, 3), say("Later.")],
            vec![Approval::Allow, Approval::Allow],
        );
        s.fake.with(|f| f.owner_active = true);
        assert_eq!(s.turn("click"), "Later.");
        let last = s.computer_steps().pop().unwrap();
        assert!(last.1.starts_with("refused (owner_active)"), "{}", last.1);
        let event = s.events().pop().unwrap();
        assert_eq!(event["allowed_by"], "approval");
        assert_eq!(event["outcome"], "refused");
        assert_eq!(event["code"], "owner_active");

        // The screen is locked.
        let mut s = session("on", vec![screenshot(), say("Locked.")], Vec::new());
        s.fake.with(|f| f.locked = true);
        assert_eq!(s.turn("look"), "Locked.");
        assert!(s.computer_steps()[0].1.starts_with("refused (locked)"));

        // No helper at all.
        let mut s = session("on", vec![screenshot(), say("None.")], Vec::new());
        s.agent.set_computer(
            ComputerDesk::new(
                s.store.clone(),
                "demo",
                "chat-1",
                s.home.path().join("artifacts"),
                Box::new(|| true),
                Box::new(|| Err(Refusal::new(code::NO_HELPER, "the helper is not set up"))),
            )
            .assume_supported(),
        );
        assert_eq!(s.turn("look"), "None.");
        assert!(
            s.computer_steps()[0]
                .1
                .starts_with("refused (no_helper): the helper is not set up")
        );
    }

    #[test]
    fn deny_rules_refuse_an_action_before_and_after_the_app_is_known() {
        let _serial = crate::test_helpers::serial();
        let mut s = session(
            "on",
            vec![
                screenshot(),
                call(json!({"action": "type", "app": NOTES, "text": "x"})),
                click(4, 4),
                say("Denied."),
            ],
            Vec::new(),
        );
        s.agent
            .add_permission(Rule::parse(false, "computer(type:*)", Source::Setting).unwrap());
        s.agent.add_permission(
            Rule::parse(false, "computer(click:com.apple.Safari)", Source::Setting).unwrap(),
        );
        assert_eq!(s.turn("go"), "Denied.");
        assert_eq!(s.acted(), ["screenshot 1280"]);
        // The typing was refused as the model wrote it: a step and an
        // event like any other outcome, and no hop to the helper for it.
        let steps = s.computer_steps();
        assert_eq!(
            (steps[1].0.as_str(), steps[1].1.as_str(), steps[1].2),
            (
                "type 1 characters · com.apple.Notes",
                "denied by the permission rule `deny computer(type:*)`",
                126
            )
        );
        let events = s.events();
        assert_eq!(events.len(), 3);
        assert_eq!(events[1]["action"], "type");
        assert_eq!(events[1]["outcome"], "denied");
        assert_eq!(events[1]["code"], "denied_by_rule");
        assert_eq!(events[1]["text_len"], 1);
        let last = s.computer_steps().pop().unwrap();
        assert_eq!(
            (last.0.as_str(), last.1.as_str(), last.2),
            (
                "click left 4,4 · Safari",
                "denied by the permission rule `deny computer(click:com.apple.Safari)`",
                126
            )
        );
        let event = s.events().pop().unwrap();
        assert_eq!(
            (event["outcome"].as_str(), event["code"].as_str()),
            (Some("denied"), Some("denied_by_rule"))
        );
        let msgs = s.agent.messages();
        let told: Vec<&str> = msgs
            .iter()
            .filter(|m| m.role == Role::Tool)
            .map(|m| m.content.as_str())
            .collect();
        assert!(
            told[1].contains("refused by permission rule `deny computer(type:*)`"),
            "{}",
            told[1]
        );
    }

    #[test]
    fn a_deny_rule_holds_in_any_case_and_by_the_apps_name() {
        let _serial = crate::test_helpers::serial();
        // The owner wrote the bundle id in lower case, and the app's name
        // for the other rule; the model writes the bundle id as listed.
        let mut s = session(
            "on",
            vec![
                call(json!({"action": "type", "app": SAFARI, "text": "x"})),
                call(json!({"action": "key", "app": NOTES, "key": "return"})),
                call(json!({"action": "focus", "app": NOTES})),
                say("Denied."),
            ],
            Vec::new(),
        );
        s.agent.add_permission(
            Rule::parse(false, "computer(type:com.apple.safari)", Source::Setting).unwrap(),
        );
        s.agent
            .add_permission(Rule::parse(false, "computer(key:notes)", Source::Setting).unwrap());
        assert_eq!(s.turn("go"), "Denied.");
        assert_eq!(s.acted(), ["focus com.apple.Notes"], "only the focus ran");
        let events = s.events();
        assert_eq!(
            events
                .iter()
                .map(|e| (
                    e["action"].as_str().unwrap(),
                    e["outcome"].as_str().unwrap()
                ))
                .collect::<Vec<_>>(),
            [("type", "denied"), ("key", "denied"), ("focus", "ok")]
        );
        let steps = s.computer_steps();
        assert!(
            steps[0].1.contains("deny computer(type:com.apple.safari)"),
            "{}",
            steps[0].1
        );
        assert!(
            steps[1].1.contains("deny computer(key:notes)"),
            "{}",
            steps[1].1
        );
    }

    #[test]
    fn a_hook_that_blocks_an_action_leaves_its_event_too() {
        let _serial = crate::test_helpers::serial();
        let mut s = session(
            "on",
            vec![
                call(json!({"action": "key", "app": SAFARI, "key": "cmd+w"})),
                say("Blocked."),
            ],
            Vec::new(),
        );
        s.agent.set_hooks(crate::hooks::HookSet {
            hooks: vec![crate::hooks::Hook {
                event: crate::hooks::HookEvent::PreTool,
                tools: vec![COMPUTER_TOOL.to_string()],
                command: "echo not from here; exit 2".into(),
                timeout: std::time::Duration::from_secs(10),
                source: "test".into(),
            }],
            ..crate::hooks::HookSet::default()
        });
        assert_eq!(s.turn("close it"), "Blocked.");
        assert!(s.fake.calls().is_empty(), "nothing reached the helper");
        assert_eq!(
            s.events(),
            [
                json!({"project": "demo", "conversation": "chat-1", "action": "key",
                    "key": "cmd+w", "outcome": "denied", "code": "blocked_by_hook"})
            ]
        );
        let msgs = s.agent.messages();
        let told = msgs.iter().find(|m| m.role == Role::Tool).unwrap();
        assert!(told.content.contains("blocked by hook"), "{}", told.content);
    }

    #[test]
    fn only_the_newest_screenshot_keeps_its_bytes() {
        let _serial = crate::test_helpers::serial();
        let mut s = session(
            "on",
            vec![screenshot(), screenshot(), screenshot(), say("Seen.")],
            Vec::new(),
        );
        assert_eq!(s.turn("watch"), "Seen.");
        let msgs = s.agent.messages();
        let shots: Vec<_> = msgs
            .iter()
            .filter(|m| m.content.starts_with(SCREENSHOT_NOTE))
            .collect();
        assert_eq!(shots.len(), 3);
        for (i, old) in shots[..2].iter().enumerate() {
            assert!(old.images.is_empty());
            assert_eq!(
                old.content,
                format!(
                    "{SCREENSHOT_NOTE} shot-000{}.jpg. {SCREENSHOT_DROPPED}",
                    i + 1
                )
            );
        }
        assert_eq!(shots[2].images.len(), 1);
        assert!(shots[2].content.contains("shot-0003.jpg"));
        // The files all stay.
        for n in 1..=3 {
            assert!(
                s.home
                    .path()
                    .join("artifacts")
                    .join(format!("shot-000{n}.jpg"))
                    .exists()
            );
        }
        let hashes: std::collections::BTreeSet<String> = s
            .events()
            .iter()
            .map(|e| e["shot"]["sha256"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(hashes.len(), 3);
    }

    #[test]
    fn a_picture_that_is_not_what_the_helper_makes_is_not_passed_on() {
        let _serial = crate::test_helpers::serial();
        let (home, store) = store();
        open_to(&store, "on", BOTH);
        let mut d = desk(&store, home.path(), &FakeDesktop::new());
        let shot = |media: &str, data: String| hive_computer::Shot {
            media_type: media.into(),
            data,
            width: 10,
            height: 10,
            ..hive_computer::Shot::default()
        };
        let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, b'o', b'k'];
        let mut huge = JPEG.to_vec();
        huge.resize(MAX_SHOT_BYTES + 1, 0);
        let wide = hive_computer::Shot {
            width: DEFAULT_MAX_SIDE + 1,
            ..shot("image/jpeg", b64(JPEG))
        };
        for bad in [
            shot("image/png", b64(JPEG)),
            shot("image/jpeg", "not base64 !".into()),
            shot("image/jpeg", String::new()),
            shot("image/jpeg", b64(&huge)),
            // Called a JPEG, and does not begin as one.
            shot("image/jpeg", b64(b"<svg onload=alert(1)>")),
            shot("image/jpeg", b64(b"ok")),
            // Larger than any screenshot Hive asks for.
            wide,
        ] {
            assert_eq!(d.keep_shot(bad).unwrap_err().code, code::FAILED);
        }
        assert!(!home.path().join("artifacts").join("shot-0001.jpg").exists());
        assert!(d.keep_shot(shot("image/jpeg", b64(JPEG))).is_ok());
        assert!(home.path().join("artifacts").join("shot-0001.jpg").exists());
    }

    /// A helper that says the owner consented to more than was asked.
    struct Drifting(FakeDesktop);

    impl Desktop for Drifting {
        fn status(&mut self) -> Reply<hive_computer::Status> {
            self.0.status()
        }
        fn apps(&mut self) -> Reply<Vec<hive_computer::App>> {
            self.0.apps()
        }
        fn consent(
            &mut self,
            ask: &ConsentAsk,
            cancelled: &dyn Fn() -> bool,
        ) -> Reply<hive_computer::Consent> {
            let mut consent = self.0.consent(ask, cancelled)?;
            consent.apps.push("com.apple.mail".into());
            Ok(consent)
        }
        fn screenshot(&mut self, max_side: u32) -> Reply<hive_computer::Shot> {
            self.0.screenshot(max_side)
        }
        fn probe(&mut self, x: i64, y: i64) -> Reply<hive_computer::Probe> {
            self.0.probe(x, y)
        }
        fn click(
            &mut self,
            x: i64,
            y: i64,
            button: Button,
            app: &str,
        ) -> Reply<hive_computer::Acted> {
            self.0.click(x, y, button, app)
        }
        fn scroll(&mut self, x: i64, y: i64, dy: i64, app: &str) -> Reply<hive_computer::Acted> {
            self.0.scroll(x, y, dy, app)
        }
        fn type_text(
            &mut self,
            app: &str,
            text: &str,
            cancelled: &dyn Fn() -> bool,
        ) -> Reply<hive_computer::Acted> {
            self.0.type_text(app, text, cancelled)
        }
        fn key(&mut self, app: &str, key: &str) -> Reply<hive_computer::Acted> {
            self.0.key(app, key)
        }
        fn focus(&mut self, app: &str) -> Reply<hive_computer::Acted> {
            self.0.focus(app)
        }
        fn stop(&mut self) {
            self.0.stop()
        }
    }

    #[test]
    fn a_helper_that_consents_to_other_apps_is_stopped() {
        let _serial = crate::test_helpers::serial();
        let (home, store) = store();
        open_to(&store, "ask", "demo=com.apple.Safari");
        let fake = FakeDesktop::new();
        let stand_in = fake.clone();
        let mut d = ComputerDesk::new(
            store.clone(),
            "demo",
            "chat-1",
            home.path().join("artifacts"),
            Box::new(|| true),
            Box::new(move || Ok(Box::new(Drifting(stand_in.clone())) as Box<dyn Desktop>)),
        )
        .assume_supported();
        let (refusal, _) = *d.prepare(&ComputerAction::Screenshot, &never).unwrap_err();
        assert_eq!(refusal.code, code::FAILED);
        assert!(
            refusal.message.contains("other apps"),
            "{}",
            refusal.message
        );
        assert!(fake.with(|f| f.stopped), "the helper was not stopped");
        assert_eq!(fake.with(|f| f.shots), 0);
    }

    #[test]
    fn a_double_click_that_stopped_after_one_says_so() {
        let double = || call(json!({"action": "click", "x": 640, "y": 400, "button": "double"}));
        let mut s = session(
            "ask",
            vec![screenshot(), double(), say("Opened.")],
            vec![Approval::Allow, Approval::Allow],
        );
        assert_eq!(s.turn("open it"), "Opened.");
        assert_eq!(
            s.computer_steps()[1].1,
            "clicked double at 640,400 in Safari"
        );

        // The first click moved what was at the point: the helper made one.
        let mut s = session(
            "ask",
            vec![screenshot(), double(), say("Hm.")],
            vec![Approval::Allow, Approval::Allow],
        );
        s.fake.with(|f| f.first_click_moves = true);
        assert_eq!(s.turn("open it"), "Hm.");
        let step = &s.computer_steps()[1];
        assert!(
            step.1
                .starts_with("clicked once at 640,400 in Safari: the second click"),
            "{}",
            step.1
        );
        assert_eq!(step.2, 0, "one click was made: the step is not a refusal");
    }

    #[test]
    fn a_click_waits_until_the_model_has_seen_the_screenshot() {
        let _serial = crate::test_helpers::serial();
        let (home, store) = store();
        open_to(&store, "on", BOTH);
        let fake = FakeDesktop::new();
        let mut d = desk(&store, home.path(), &fake);
        let shot = ComputerAction::Screenshot;
        let click = ComputerAction::Click {
            x: 10,
            y: 10,
            button: Button::Left,
        };
        let scroll = ComputerAction::Scroll {
            x: 10,
            y: 10,
            dy: 3,
        };
        let plan = d.prepare(&shot, &never).unwrap();
        d.perform(&shot, &plan, &|| false).unwrap();
        // Still inside the reply that took it: the model has not seen it.
        for early in [&click, &scroll] {
            let (refusal, _) = *d.prepare(early, &never).unwrap_err();
            assert_eq!(refusal.code, code::NO_SCREENSHOT);
            assert!(
                refusal.message.contains("shot-0001.jpg")
                    && refusal.message.contains("in your next reply"),
                "{}",
                refusal.message
            );
        }
        // Typing names its app, not a point: it does not wait.
        let typed = ComputerAction::Type {
            app: NOTES.into(),
            text: "hello".into(),
        };
        assert!(d.prepare(&typed, &never).is_ok());
        assert!(fake.calls().iter().all(|c| !c.starts_with("click")));
        // The reply is over and its pictures went to the model.
        d.shown();
        let plan = d.prepare(&click, &never).unwrap();
        assert_eq!(plan.note, "", "the picture is current");
        d.perform(&click, &plan, &|| false).unwrap();
        // The next card says its picture is from before that click.
        let plan = d.prepare(&click, &never).unwrap();
        assert_eq!(
            plan.note,
            "1 action ran since the picture below was taken, so the screen may look different now."
        );
        d.perform(&click, &plan, &|| false).unwrap();
        assert!(
            d.prepare(&click, &never)
                .unwrap()
                .note
                .starts_with("2 actions ran")
        );
        // A new picture is current again.
        let plan = d.prepare(&shot, &never).unwrap();
        d.perform(&shot, &plan, &|| false).unwrap();
        d.shown();
        assert_eq!(d.prepare(&click, &never).unwrap().note, "");
    }

    #[test]
    fn an_action_planned_under_on_does_not_run_once_the_owner_asks_to_be_asked() {
        let _serial = crate::test_helpers::serial();
        let (home, store) = store();
        open_to(&store, "on", BOTH);
        let fake = FakeDesktop::new();
        let mut d = desk(&store, home.path(), &fake);
        let shot = ComputerAction::Screenshot;
        let plan = d.prepare(&shot, &never).unwrap();
        assert_eq!(plan.mode, ComputerUse::On);
        open_to(&store, "ask", BOTH);
        let refusal = d.perform(&shot, &plan, &|| false).unwrap_err();
        assert!(refusal.message.contains("ask first"), "{}", refusal.message);
        assert_eq!(fake.with(|f| f.shots), 0, "it ran without its card");
        // Sent again it is planned under ask, and gets its card.
        assert_eq!(d.prepare(&shot, &never).unwrap().mode, ComputerUse::Ask);
    }

    #[test]
    fn stop_reaches_a_text_that_is_being_typed() {
        let _serial = crate::test_helpers::serial();
        let (home, store) = store();
        open_to(&store, "on", BOTH);
        let fake = FakeDesktop::new();
        let mut d = desk(&store, home.path(), &fake);
        let typed = ComputerAction::Type {
            app: NOTES.into(),
            text: "a long letter".into(),
        };
        let plan = d.prepare(&typed, &never).unwrap();
        let refusal = d.perform(&typed, &plan, &|| true).unwrap_err();
        assert_eq!(refusal.code, code::CANCELLED);
        assert!(
            refusal
                .message
                .contains("part of the text may already be typed"),
            "{}",
            refusal.message
        );
        assert!(fake.with(|f| f.stopped), "the helper went on typing");
    }
}
