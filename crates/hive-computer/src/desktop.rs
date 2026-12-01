//! The desktop as the `computer` tool sees it: the calls the helper program
//! answers (`docs/design/computer-use.md` section 3.1), as a trait, so the
//! harness is tested against [`FakeDesktop`] with no screen and no macOS
//! permission.
//!
//! Every call can be refused, and a refusal is data ([`Refusal`]: a code
//! from [`code`] and words for the model), not an error to unwind: the
//! helper refusing is the feature working.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::sync::{Arc, Mutex};

/// The protocol the helper and this crate speak; the helper's `hello`
/// names its own and a different one is not used.
pub const PROTOCOL: u32 = 1;
/// The helper's bundle id: the program macOS grants the permissions to.
pub const HELPER_BUNDLE_ID: &str = "dev.hivefleet.hive.computer-use";
/// The most characters one `type` action carries.
pub const MAX_TYPE_CHARS: usize = 2000;
/// The long side of a screenshot, in pixels, unless the caller says less.
pub const DEFAULT_MAX_SIDE: u32 = 1280;
/// How long the helper's consent window waits for the owner, in seconds.
pub const CONSENT_TIMEOUT_S: u64 = 120;

/// SHA-256 of `bytes`, in hex: what a screenshot's event records.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The codes of a refusal. The helper's own (section 3.1) and three this
/// crate adds: the helper is not there, it stopped answering, the turn was
/// cancelled.
pub mod code {
    pub const BAD_REQUEST: &str = "bad_request";
    pub const UNSUPPORTED: &str = "unsupported";
    pub const NO_GUI: &str = "no_gui";
    pub const LOCKED: &str = "locked";
    pub const NOT_GRANTED_SCREEN: &str = "not_granted_screen";
    pub const NOT_GRANTED_ACCESSIBILITY: &str = "not_granted_accessibility";
    pub const NOT_CONSENTED: &str = "not_consented";
    pub const CONSENT_DENIED: &str = "consent_denied";
    pub const NEVER_ALLOWED: &str = "never_allowed";
    pub const APP_NOT_ALLOWED: &str = "app_not_allowed";
    pub const NOT_RUNNING: &str = "not_running";
    pub const NO_SCREENSHOT: &str = "no_screenshot";
    pub const OUTSIDE: &str = "outside";
    pub const COVERED: &str = "covered";
    pub const CONSOLE: &str = "console";
    pub const SECURE_INPUT: &str = "secure_input";
    pub const OWNER_ACTIVE: &str = "owner_active";
    pub const FAILED: &str = "failed";
    /// The helper is not set up, or is not the one this Hive builds.
    pub const NO_HELPER: &str = "no_helper";
    /// The helper ended or did not answer in time.
    pub const HELPER_GONE: &str = "helper_gone";
    /// The turn was cancelled while the helper worked.
    pub const CANCELLED: &str = "cancelled";
}

/// Why a call was not carried out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    /// One of [`code`].
    pub code: String,
    /// What the model (and the owner, in the step) reads.
    pub message: String,
}

impl Refusal {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Refusal {}

/// What a call gives: its answer, or why not.
pub type Reply<T> = Result<T, Refusal>;

/// The consent the helper holds: the owner's click in the helper's own
/// window, for one project and a set of apps, until the helper ends.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Consent {
    #[serde(default)]
    pub project: String,
    /// Bundle ids, in the order asked.
    #[serde(default)]
    pub apps: Vec<String>,
    /// When it lapses on its own (RFC 3339).
    #[serde(default)]
    pub until: String,
}

/// What the helper says about the machine and itself. Reading it never
/// makes macOS prompt.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// Screen Recording is granted to the helper.
    #[serde(default)]
    pub screen: bool,
    /// Accessibility is granted to the helper.
    #[serde(default)]
    pub accessibility: bool,
    /// The helper runs in the owner's logged-in desktop session.
    #[serde(default)]
    pub gui: bool,
    /// The screen is locked.
    #[serde(default)]
    pub locked: bool,
    /// A password field has the keyboard.
    #[serde(default)]
    pub secure_input: bool,
    #[serde(default)]
    pub consent: Option<Consent>,
}

/// One app the owner could allow, or already did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    /// Bundle id.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub running: bool,
    /// The name of the never-allowed app this is, empty when it may be
    /// allowed.
    #[serde(default)]
    pub refused: String,
}

/// What a consent asks for, shown to the owner in the helper's window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConsentAsk {
    pub project: String,
    /// The session's title, as the owner knows it.
    pub session: String,
    /// Bundle ids.
    pub apps: Vec<String>,
}

/// A screenshot: the consented apps' windows, the rest blank.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shot {
    /// `image/jpeg`.
    #[serde(default)]
    pub media_type: String,
    /// The image, base64.
    #[serde(default)]
    pub data: String,
    /// Pixels of the image; clicks are given in these.
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    /// SHA-256 of the image bytes, hex.
    #[serde(default)]
    pub sha256: String,
    /// Bundle ids of the apps that have a window in it.
    #[serde(default)]
    pub apps: Vec<String>,
    /// Bundle id of the frontmost app, empty when it is not a consented one.
    #[serde(default)]
    pub front: String,
}

/// What is under a point of the last screenshot, without touching it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Probe {
    /// Bundle id of the app whose window is topmost there; empty for none.
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub name: String,
    /// A click there would be carried out.
    #[serde(default)]
    pub allowed: bool,
    /// Why not, one of [`code`]; empty when `allowed`.
    #[serde(default)]
    pub code: String,
}

/// What an action did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Acted {
    /// Bundle id of the app that got it.
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub name: String,
    /// Bundle id of the frontmost app afterwards.
    #[serde(default)]
    pub front: String,
    /// For `type`: how many characters went out.
    #[serde(default)]
    pub typed: usize,
    /// For `click`: how many clicks went out. A double click is one when
    /// the first changed what is at the point, and the second was not made.
    #[serde(default)]
    pub clicks: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Button {
    #[default]
    Left,
    Right,
    Double,
}

impl Button {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Double => "double",
        }
    }

    /// The button `word` names; empty is the left one.
    pub fn parse(word: &str) -> Option<Self> {
        match word.trim() {
            "" | "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "double" => Some(Self::Double),
            _ => None,
        }
    }
}

/// The helper, or a stand-in for it. One call at a time. Points are pixels
/// of the last screenshot's image.
pub trait Desktop: Send {
    fn status(&mut self) -> Reply<Status>;
    /// The running apps with a Dock presence.
    fn apps(&mut self) -> Reply<Vec<App>>;
    /// Asks the owner, in the helper's own window, when the helper does not
    /// already hold a consent that covers `ask`. Blocks until the owner
    /// answers, the window times out, or `cancelled` says true.
    fn consent(&mut self, ask: &ConsentAsk, cancelled: &dyn Fn() -> bool) -> Reply<Consent>;
    fn screenshot(&mut self, max_side: u32) -> Reply<Shot>;
    fn probe(&mut self, x: i64, y: i64) -> Reply<Probe>;
    /// Clicks at a point. `app` is the bundle id of the app the caller
    /// expects there (what the owner approved): when the window at the
    /// point belongs to another app the click is refused (`covered`), also
    /// when that other app is a consented one. Empty takes any consented
    /// app.
    fn click(&mut self, x: i64, y: i64, button: Button, app: &str) -> Reply<Acted>;
    /// `dy` lines, positive is down. `app` as for [`Desktop::click`].
    fn scroll(&mut self, x: i64, y: i64, dy: i64, app: &str) -> Reply<Acted>;
    /// Types `text` into `app`. A long text takes the helper a while:
    /// `cancelled` is asked while it types, and a yes ends the helper.
    fn type_text(&mut self, app: &str, text: &str, cancelled: &dyn Fn() -> bool) -> Reply<Acted>;
    fn key(&mut self, app: &str, key: &str) -> Reply<Acted>;
    fn focus(&mut self, app: &str) -> Reply<Acted>;
    /// Drops the consent and ends the helper. Safe to call twice.
    fn stop(&mut self);
}

/// What [`FakeDesktop`] is and has seen. Tests set the fields and read
/// `calls`.
#[derive(Debug, Clone)]
pub struct FakeState {
    pub screen: bool,
    pub accessibility: bool,
    pub gui: bool,
    pub locked: bool,
    pub secure_input: bool,
    /// What `apps` lists, and where names come from.
    pub apps: Vec<App>,
    /// Bundle id of the frontmost app.
    pub front: String,
    pub consent: Option<Consent>,
    /// The owner's answer to the next consent window.
    pub grant_consent: bool,
    /// The owner is at the keyboard: actions are refused.
    pub owner_active: bool,
    /// Bundle id of an app whose window covers every point; empty for none.
    pub covered_by: String,
    /// The first click of a double click changes what is at the point: the
    /// second is not made.
    pub first_click_moves: bool,
    /// The next call is refused with this, once.
    pub fail_next: Option<Refusal>,
    /// Every call, in order: `consent a|b`, `screenshot 1280`,
    /// `click left 10,20`, `scroll 10,20 3`, `type app 5`, `key app cmd+l`,
    /// `focus app`, `stop`. A typed text is never recorded, only its length.
    pub calls: Vec<String>,
    /// How many consent windows were shown.
    pub consent_windows: u32,
    pub shots: u32,
    pub stopped: bool,
}

impl Default for FakeState {
    fn default() -> Self {
        Self {
            screen: true,
            accessibility: true,
            gui: true,
            locked: false,
            secure_input: false,
            apps: vec![
                App {
                    id: "com.apple.Safari".into(),
                    name: "Safari".into(),
                    running: true,
                    refused: String::new(),
                },
                App {
                    id: "com.apple.Notes".into(),
                    name: "Notes".into(),
                    running: true,
                    refused: String::new(),
                },
                App {
                    id: "com.apple.Terminal".into(),
                    name: "Terminal".into(),
                    running: true,
                    refused: "Terminal".into(),
                },
            ],
            front: "com.apple.Safari".into(),
            consent: None,
            grant_consent: true,
            owner_active: false,
            covered_by: String::new(),
            first_click_moves: false,
            fail_next: None,
            calls: Vec::new(),
            consent_windows: 0,
            shots: 0,
            stopped: false,
        }
    }
}

impl FakeState {
    fn name_of(&self, app: &str) -> String {
        self.apps
            .iter()
            .find(|a| a.id.eq_ignore_ascii_case(app))
            .map(|a| a.name.clone())
            .unwrap_or_else(|| app.to_string())
    }

    fn consented(&self, app: &str) -> bool {
        self.consent
            .as_ref()
            .is_some_and(|c| c.apps.iter().any(|a| a.eq_ignore_ascii_case(app)))
    }

    /// The refusals every action shares, in the helper's order.
    fn ready(&mut self, needs_screen: bool, needs_input: bool) -> Reply<()> {
        if let Some(r) = self.fail_next.take() {
            return Err(r);
        }
        if self.stopped {
            return Err(Refusal::new(code::HELPER_GONE, "the helper has ended"));
        }
        if !self.gui {
            return Err(Refusal::new(
                code::NO_GUI,
                "there is no desktop session to work in",
            ));
        }
        if self.locked {
            return Err(Refusal::new(code::LOCKED, "the screen is locked"));
        }
        if self.consent.is_none() {
            return Err(Refusal::new(
                code::NOT_CONSENTED,
                "the owner has not allowed this session to use the screen",
            ));
        }
        if needs_screen && !self.screen {
            return Err(Refusal::new(
                code::NOT_GRANTED_SCREEN,
                "Screen Recording is not granted to Hive Computer Use",
            ));
        }
        if needs_input && !self.accessibility {
            return Err(Refusal::new(
                code::NOT_GRANTED_ACCESSIBILITY,
                "Accessibility is not granted to Hive Computer Use",
            ));
        }
        if needs_input && self.owner_active {
            return Err(Refusal::new(
                code::OWNER_ACTIVE,
                "the owner is using the keyboard or mouse",
            ));
        }
        Ok(())
    }

    /// The app a click or scroll at any point lands on; `expect` as in
    /// [`Desktop::click`].
    fn target_for(&self, expect: &str) -> Reply<String> {
        let app = self.target_at()?;
        if !expect.is_empty() && !expect.eq_ignore_ascii_case(&app) {
            return Err(Refusal::new(
                code::COVERED,
                format!(
                    "{} is there now, not {}",
                    self.name_of(&app),
                    self.name_of(expect)
                ),
            ));
        }
        Ok(app)
    }

    /// The app a click or scroll at any point lands on.
    fn target_at(&self) -> Reply<String> {
        if self.shots == 0 {
            return Err(Refusal::new(
                code::NO_SCREENSHOT,
                "take a screenshot first: points are pixels of the last one",
            ));
        }
        let app = if self.covered_by.is_empty() {
            self.front.clone()
        } else {
            self.covered_by.clone()
        };
        if !self.consented(&app) {
            return Err(Refusal::new(
                code::COVERED,
                format!(
                    "{} is in the way there, and it is not an allowed app",
                    self.name_of(&app)
                ),
            ));
        }
        Ok(app)
    }

    /// The app a key, a text or a focus goes to.
    fn target_named(&mut self, app: &str) -> Reply<String> {
        if !self.consented(app) {
            return Err(Refusal::new(
                code::APP_NOT_ALLOWED,
                format!("{app} is not an app the owner allowed for this session"),
            ));
        }
        let Some(found) = self.apps.iter().find(|a| a.id.eq_ignore_ascii_case(app)) else {
            return Err(Refusal::new(
                code::NOT_RUNNING,
                format!("{app} is not running"),
            ));
        };
        if !found.running {
            return Err(Refusal::new(
                code::NOT_RUNNING,
                format!("{} is not running", found.name),
            ));
        }
        let id = found.id.clone();
        self.front = id.clone();
        Ok(id)
    }

    fn acted(&self, app: String, typed: usize) -> Acted {
        Acted {
            name: self.name_of(&app),
            app,
            front: self.front.clone(),
            typed,
            clicks: 0,
        }
    }
}

/// A desktop that is a few fields in memory: it refuses what the helper
/// refuses, in the same order, and records what it was asked. Clones share
/// one state, so a test keeps a handle after giving one away.
#[derive(Debug, Clone, Default)]
pub struct FakeDesktop(pub Arc<Mutex<FakeState>>);

impl FakeDesktop {
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs `f` on the state: to set it up, or to read what was called.
    pub fn with<T>(&self, f: impl FnOnce(&mut FakeState) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// The calls so far.
    pub fn calls(&self) -> Vec<String> {
        self.with(|s| s.calls.clone())
    }
}

/// The bytes of the fake's screenshot: enough of a JPEG to be told from
/// other data, different for every shot so its hash is.
fn fake_jpeg(n: u32) -> Vec<u8> {
    let mut bytes = vec![
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00,
    ];
    bytes.extend_from_slice(format!("fake screenshot {n}").as_bytes());
    bytes.extend_from_slice(&[0xFF, 0xD9]);
    bytes
}

impl Desktop for FakeDesktop {
    fn status(&mut self) -> Reply<Status> {
        self.with(|s| {
            if s.stopped {
                return Err(Refusal::new(code::HELPER_GONE, "the helper has ended"));
            }
            Ok(Status {
                screen: s.screen,
                accessibility: s.accessibility,
                gui: s.gui,
                locked: s.locked,
                secure_input: s.secure_input,
                consent: s.consent.clone(),
            })
        })
    }

    fn apps(&mut self) -> Reply<Vec<App>> {
        self.with(|s| Ok(s.apps.clone()))
    }

    fn consent(&mut self, ask: &ConsentAsk, cancelled: &dyn Fn() -> bool) -> Reply<Consent> {
        self.with(|s| {
            s.calls.push(format!("consent {}", ask.apps.join("|")));
            if let Some(r) = s.fail_next.take() {
                return Err(r);
            }
            if s.stopped {
                return Err(Refusal::new(code::HELPER_GONE, "the helper has ended"));
            }
            if ask.apps.is_empty() {
                return Err(Refusal::new(code::BAD_REQUEST, "consent names no app"));
            }
            if let Some(name) = ask.apps.iter().find_map(|a| hive_store::never_allowed(a)) {
                return Err(Refusal::new(
                    code::NEVER_ALLOWED,
                    format!("{name} is never allowed"),
                ));
            }
            if let Some(held) = &s.consent
                && held.project == ask.project
                && ask
                    .apps
                    .iter()
                    .all(|a| held.apps.iter().any(|h| h.eq_ignore_ascii_case(a)))
            {
                return Ok(held.clone());
            }
            if cancelled() {
                return Err(Refusal::new(code::CANCELLED, "cancelled"));
            }
            s.consent_windows += 1;
            if !s.grant_consent {
                s.consent = None;
                return Err(Refusal::new(
                    code::CONSENT_DENIED,
                    "the owner did not allow this session to use the screen",
                ));
            }
            let consent = Consent {
                project: ask.project.clone(),
                apps: ask.apps.clone(),
                until: "2099-01-01T00:00:00Z".into(),
            };
            s.consent = Some(consent.clone());
            Ok(consent)
        })
    }

    fn screenshot(&mut self, max_side: u32) -> Reply<Shot> {
        self.with(|s| {
            s.calls.push(format!("screenshot {max_side}"));
            s.ready(true, false)?;
            s.shots += 1;
            let bytes = fake_jpeg(s.shots);
            let consent = s.consent.clone().unwrap_or_default();
            let front = if s.consented(&s.front) {
                s.front.clone()
            } else {
                String::new()
            };
            let side = max_side.clamp(1, DEFAULT_MAX_SIDE);
            Ok(Shot {
                media_type: "image/jpeg".into(),
                data: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes),
                width: side,
                height: side * 5 / 8,
                sha256: hex::encode(Sha256::digest(&bytes)),
                apps: consent.apps,
                front,
            })
        })
    }

    fn probe(&mut self, x: i64, y: i64) -> Reply<Probe> {
        self.with(|s| {
            s.calls.push(format!("probe {x},{y}"));
            s.ready(false, false)?;
            Ok(match s.target_at() {
                Ok(app) => Probe {
                    name: s.name_of(&app),
                    app,
                    allowed: true,
                    code: String::new(),
                },
                Err(r) => {
                    let app = if s.covered_by.is_empty() {
                        s.front.clone()
                    } else {
                        s.covered_by.clone()
                    };
                    Probe {
                        name: s.name_of(&app),
                        app,
                        allowed: false,
                        code: r.code,
                    }
                }
            })
        })
    }

    fn click(&mut self, x: i64, y: i64, button: Button, app: &str) -> Reply<Acted> {
        self.with(|s| {
            s.calls.push(format!("click {} {x},{y}", button.as_str()));
            s.ready(false, true)?;
            let app = s.target_for(app)?;
            s.front = app.clone();
            let mut acted = s.acted(app, 0);
            acted.clicks = match button {
                Button::Double if s.first_click_moves => 1,
                Button::Double => 2,
                _ => 1,
            };
            Ok(acted)
        })
    }

    fn scroll(&mut self, x: i64, y: i64, dy: i64, app: &str) -> Reply<Acted> {
        self.with(|s| {
            s.calls.push(format!("scroll {x},{y} {dy}"));
            s.ready(false, true)?;
            let app = s.target_for(app)?;
            Ok(s.acted(app, 0))
        })
    }

    fn type_text(&mut self, app: &str, text: &str, cancelled: &dyn Fn() -> bool) -> Reply<Acted> {
        self.with(|s| {
            let count = text.chars().count();
            s.calls.push(format!("type {app} {count}"));
            if cancelled() {
                return Err(Refusal::new(code::CANCELLED, "cancelled"));
            }
            s.ready(false, true)?;
            if count > MAX_TYPE_CHARS {
                return Err(Refusal::new(
                    code::BAD_REQUEST,
                    format!("type carries at most {MAX_TYPE_CHARS} characters, this has {count}"),
                ));
            }
            if s.secure_input {
                return Err(Refusal::new(
                    code::SECURE_INPUT,
                    "a password field has the keyboard",
                ));
            }
            let app = s.target_named(app)?;
            Ok(s.acted(app, count))
        })
    }

    fn key(&mut self, app: &str, key: &str) -> Reply<Acted> {
        self.with(|s| {
            s.calls.push(format!("key {app} {key}"));
            s.ready(false, true)?;
            if s.secure_input {
                return Err(Refusal::new(
                    code::SECURE_INPUT,
                    "a password field has the keyboard",
                ));
            }
            let app = s.target_named(app)?;
            Ok(s.acted(app, 0))
        })
    }

    fn focus(&mut self, app: &str) -> Reply<Acted> {
        self.with(|s| {
            s.calls.push(format!("focus {app}"));
            s.ready(false, false)?;
            let app = s.target_named(app)?;
            Ok(s.acted(app, 0))
        })
    }

    fn stop(&mut self) {
        self.with(|s| {
            s.calls.push("stop".into());
            s.consent = None;
            s.stopped = true;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(apps: &[&str]) -> ConsentAsk {
        ConsentAsk {
            project: "web".into(),
            session: "Try the sign-up page".into(),
            apps: apps.iter().map(|a| a.to_string()).collect(),
        }
    }

    #[test]
    fn nothing_is_seen_or_touched_before_the_owner_consents() {
        let mut d = FakeDesktop::new();
        for refused in [
            d.screenshot(1280).map(|_| ()),
            d.click(10, 10, Button::Left, "").map(|_| ()),
            d.type_text("com.apple.Safari", "hello", &|| false)
                .map(|_| ()),
            d.key("com.apple.Safari", "return").map(|_| ()),
            d.focus("com.apple.Safari").map(|_| ()),
        ] {
            assert_eq!(refused.unwrap_err().code, code::NOT_CONSENTED);
        }
    }

    #[test]
    fn a_consent_is_asked_once_and_asked_again_for_more_apps() {
        let mut d = FakeDesktop::new();
        let never = || false;
        d.consent(&ask(&["com.apple.Safari"]), &never).unwrap();
        d.consent(&ask(&["com.apple.Safari"]), &never).unwrap();
        assert_eq!(d.with(|s| s.consent_windows), 1, "a held consent is reused");
        d.consent(&ask(&["com.apple.Safari", "com.apple.Notes"]), &never)
            .unwrap();
        assert_eq!(d.with(|s| s.consent_windows), 2, "more apps ask again");
    }

    #[test]
    fn a_consent_never_covers_a_never_allowed_app_and_shows_no_window_for_one() {
        let mut d = FakeDesktop::new();
        let r = d
            .consent(&ask(&["com.apple.Safari", "com.apple.Terminal"]), &|| false)
            .unwrap_err();
        assert_eq!(r.code, code::NEVER_ALLOWED);
        assert_eq!(d.with(|s| s.consent_windows), 0);
        assert!(d.with(|s| s.consent.is_none()));
    }

    #[test]
    fn a_denied_consent_leaves_nothing_allowed() {
        let mut d = FakeDesktop::new();
        d.with(|s| s.grant_consent = false);
        let r = d
            .consent(&ask(&["com.apple.Safari"]), &|| false)
            .unwrap_err();
        assert_eq!(r.code, code::CONSENT_DENIED);
        assert_eq!(d.screenshot(1280).unwrap_err().code, code::NOT_CONSENTED);
    }

    #[test]
    fn a_click_lands_only_on_a_consented_app_and_only_after_a_screenshot() {
        let mut d = FakeDesktop::new();
        d.consent(&ask(&["com.apple.Safari"]), &|| false).unwrap();
        assert_eq!(
            d.click(5, 5, Button::Left, "").unwrap_err().code,
            code::NO_SCREENSHOT
        );
        d.screenshot(1280).unwrap();
        assert_eq!(
            d.click(5, 5, Button::Left, "").unwrap().app,
            "com.apple.Safari"
        );
        d.with(|s| s.covered_by = "com.apple.Notes".into());
        let r = d.click(5, 5, Button::Left, "").unwrap_err();
        assert_eq!(r.code, code::COVERED);
        assert!(r.message.contains("Notes"), "{}", r.message);
        assert_eq!(d.probe(5, 5).unwrap().code, code::COVERED);
    }

    #[test]
    fn a_click_approved_for_one_app_does_not_land_in_another_allowed_app() {
        let mut d = FakeDesktop::new();
        d.consent(&ask(&["com.apple.Safari", "com.apple.Notes"]), &|| false)
            .unwrap();
        d.screenshot(1280).unwrap();
        // The owner approved a click in Safari; Notes came to the front
        // before it was posted.
        d.with(|s| s.front = "com.apple.Notes".into());
        let r = d.click(5, 5, Button::Left, "com.apple.Safari").unwrap_err();
        assert_eq!(r.code, code::COVERED);
        assert!(r.message.contains("Notes"), "{}", r.message);
        assert_eq!(
            d.scroll(5, 5, 3, "com.apple.Safari").unwrap_err().code,
            code::COVERED
        );
        assert_eq!(
            d.click(5, 5, Button::Left, "COM.APPLE.NOTES").unwrap().app,
            "com.apple.Notes"
        );
    }

    #[test]
    fn keys_go_only_to_a_consented_running_app_and_never_past_a_password_field() {
        let mut d = FakeDesktop::new();
        d.consent(&ask(&["com.apple.Safari", "org.example.Gone"]), &|| false)
            .unwrap();
        assert_eq!(
            d.type_text("com.apple.Notes", "x", &|| false)
                .unwrap_err()
                .code,
            code::APP_NOT_ALLOWED
        );
        assert_eq!(
            d.key("org.example.Gone", "return").unwrap_err().code,
            code::NOT_RUNNING
        );
        assert_eq!(
            d.type_text("com.apple.Safari", "héllo", &|| false)
                .unwrap()
                .typed,
            5
        );
        d.with(|s| s.secure_input = true);
        assert_eq!(
            d.type_text("com.apple.Safari", "hunter2", &|| false)
                .unwrap_err()
                .code,
            code::SECURE_INPUT
        );
        assert!(
            d.calls()
                .iter()
                .all(|c| !c.contains("hunter2") && !c.contains("héllo")),
            "a typed text is never recorded: {:?}",
            d.calls()
        );
    }

    #[test]
    fn the_owner_at_the_keyboard_and_a_missing_grant_refuse_an_action() {
        let mut d = FakeDesktop::new();
        d.consent(&ask(&["com.apple.Safari"]), &|| false).unwrap();
        d.screenshot(1280).unwrap();
        d.with(|s| s.owner_active = true);
        assert_eq!(
            d.click(1, 1, Button::Left, "").unwrap_err().code,
            code::OWNER_ACTIVE
        );
        d.with(|s| {
            s.owner_active = false;
            s.accessibility = false;
        });
        assert_eq!(
            d.key("com.apple.Safari", "tab").unwrap_err().code,
            code::NOT_GRANTED_ACCESSIBILITY
        );
        d.with(|s| s.screen = false);
        assert_eq!(
            d.screenshot(1280).unwrap_err().code,
            code::NOT_GRANTED_SCREEN
        );
    }

    #[test]
    fn stop_drops_the_consent() {
        let mut d = FakeDesktop::new();
        d.consent(&ask(&["com.apple.Safari"]), &|| false).unwrap();
        d.stop();
        d.stop();
        assert_eq!(d.screenshot(1280).unwrap_err().code, code::HELPER_GONE);
        assert!(d.with(|s| s.consent.is_none()));
    }

    #[test]
    fn every_screenshot_has_its_own_hash() {
        let mut d = FakeDesktop::new();
        d.consent(&ask(&["com.apple.Safari"]), &|| false).unwrap();
        let (a, b) = (d.screenshot(1280).unwrap(), d.screenshot(640).unwrap());
        assert_ne!(a.sha256, b.sha256);
        assert_eq!((a.width, a.height), (1280, 800));
        assert_eq!((b.width, b.height), (640, 400));
        assert_eq!(a.media_type, "image/jpeg");
        assert_eq!(a.front, "com.apple.Safari");
    }
}
