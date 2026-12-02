//! Computer use in the console (ADR-048, `docs/design/computer-use.md`
//! section 5): what the Settings card shows and the owner's one **Set up**
//! there: the helper built, macOS asked for its two permissions, and the
//! card told when each is on.
//!
//! `GET  /api/v1/computer`           the mode, the apps per project, the apps on this Mac, the helper, what the last check saw
//! `GET  /api/v1/computer/icon?id=`  one installed app's picture (PNG)
//! `POST /api/v1/computer/check`     starts the helper, reads its grants, the running apps, and what `hive` itself holds
//! `POST /api/v1/computer/setup`     builds and installs the helper, then checks; answers with the same object
//! `POST /api/v1/computer/request`   `{what: screen|accessibility}`: macOS's old entry for the helper is cleared, then the helper asks macOS
//! `POST /api/v1/computer/open`      `{what: screen|accessibility}`: opens that pane of System Settings
//!
//! Every route answers this machine only: a request that came through the
//! team front or names another host is refused, because the screen is the
//! owner's Mac. A write also carries `X-Hive-Computer: yes`. The mode and
//! the app list are not written here: they are owner settings and those
//! settings are saved through the settings route.
//!
//! A read starts nothing: it answers with what the last check saw
//! (`checked_at`, null when this hub has not checked yet). The helper is
//! started by the writes only, which are the owner's press on the card, in
//! every mode: setting up comes before switching on. It is ended before
//! the answer and never holds a consent here. A session is offered nothing
//! while the mode is `off`, whatever was set up.
//!
//! The apps the owner picks from are read by the hub itself from the
//! Applications folders (`hive_computer::installed`): no helper and no
//! macOS permission, so the list is there while the mode is `off` and
//! before the helper is set up.

use crate::additions::{addition_method, addition_not_found};
use crate::httpx::{Request, ResponseWriter};
use crate::server::{Handler, read_payload, same_origin_write, write_error, write_json};
use hive_computer::{
    App, Caller, Cleared, Desktop, Helper, HelperDesktop, HelperState, InstalledApp, Permission,
    Tools,
};
use hive_store::Store;
use hyper::header::{self, HeaderValue};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The header a write carries: the console sets it, a form on another page
/// cannot.
const HEADER: &str = "X-Hive-Computer";

/// One helper at a time for the console: a build, a permission request and
/// the reads that start the helper do not overlap.
static HELPER: Mutex<()> = Mutex::new(());

/// When a pane of System Settings was last opened, and how soon the next
/// opening counts as the same press.
static OPENED: Mutex<Option<Instant>> = Mutex::new(None);
const OPEN_AGAIN: Duration = Duration::from_secs(2);

/// What a started helper said: its two grants and the apps it lists. And
/// what macOS grants the program responsible for this hub (`hive` itself),
/// read at the same time; None when that could not be told.
#[derive(Clone)]
struct Seen {
    screen: bool,
    accessibility: bool,
    apps: Vec<App>,
    hive: Option<Caller>,
}

/// What the last check of each Hive home saw, and when. Kept in memory: a
/// hub that starts again has checked nothing yet.
static CHECKED: Mutex<BTreeMap<String, (String, Seen)>> = Mutex::new(BTreeMap::new());

fn remember(home: &str, seen: &Seen) {
    CHECKED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(home.to_string(), (hive_store::now(), seen.clone()));
}

fn forget(home: &str) {
    CHECKED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(home);
}

fn remembered(home: &str) -> Option<(String, Seen)> {
    CHECKED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(home)
        .cloned()
}

/// How long one reading of the Applications folders serves the card and
/// its pictures: the card asks for some eighty pictures at once.
const APPS_FRESH: Duration = Duration::from_secs(20);

struct AppsRead {
    read: Option<(Instant, Arc<Vec<InstalledApp>>)>,
    /// The folders to read in place of this Mac's own. Tests set it; unset,
    /// a test reads no folder at all, so no test depends on what is
    /// installed on the machine it runs on.
    #[cfg(test)]
    only: Option<Vec<PathBuf>>,
}

static APPS: Mutex<AppsRead> = Mutex::new(AppsRead {
    read: None,
    #[cfg(test)]
    only: None,
});

fn app_folders(_apps: &AppsRead) -> Vec<PathBuf> {
    #[cfg(test)]
    {
        _apps.only.clone().unwrap_or_default()
    }
    #[cfg(not(test))]
    {
        hive_computer::app_folders()
    }
}

/// The apps installed on this machine, read at most every twenty seconds.
fn installed() -> Arc<Vec<InstalledApp>> {
    let mut apps = APPS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, read)) = &apps.read
        && at.elapsed() < APPS_FRESH
    {
        return read.clone();
    }
    let read = Arc::new(hive_computer::installed_in(&app_folders(&apps)));
    apps.read = Some((Instant::now(), read.clone()));
    read
}

impl Handler {
    pub(crate) fn addition_computer(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        parts: Vec<String>,
    ) {
        // The screen is this Mac's and so is the say over it: nothing here
        // answers the team front or another host.
        if !crate::loopback_host(r) {
            write_error(
                w,
                403,
                "Computer use is set up on the Mac that runs Hive".to_string(),
                "The request came through the team front or named another host.".to_string(),
                "Open the console on 127.0.0.1 on that Mac.".to_string(),
            );
            return;
        }
        match parts.as_slice() {
            [_] => {
                // A read starts nothing and waits for nothing: any page the
                // owner has open can make the browser send one.
                if addition_method(w, r, vec!["GET".to_string()])
                    && let Some(store) = self.computer_store(w)
                {
                    write_json(w, 200, status(store, None));
                }
            }
            [_, action] if action == "icon" => {
                if addition_method(w, r, vec!["GET".to_string()]) {
                    icon(w, r);
                }
            }
            [_, action] if action == "check" => {
                if self.computer_write(w, r).is_some()
                    && let Some(store) = self.computer_store(w)
                {
                    let _one = HELPER.lock().unwrap_or_else(|e| e.into_inner());
                    let failed = check(store);
                    write_json(w, 200, status(store, failed));
                }
            }
            [_, action] if action == "setup" => {
                if self.computer_write(w, r).is_some()
                    && let Some(store) = self.computer_store(w)
                {
                    let _one = HELPER.lock().unwrap_or_else(|e| e.into_inner());
                    // Another program from here on: what was seen of the
                    // old one says nothing about it.
                    forget(&store.home);
                    let mut failed = match hive_computer::setup(&store.home) {
                        Ok(_) => None,
                        Err(e) => Some(format!("{e:#}")),
                    };
                    let _ = store.event(
                        hive_store::HUMAN_AGENT,
                        "computer.helper.setup",
                        "",
                        json!({"ok": failed.is_none()}),
                    );
                    if failed.is_none() {
                        failed = check(store);
                    }
                    write_json(w, 200, status(store, failed));
                }
            }
            [_, action] if action == "request" => {
                let Some(what) = self.computer_permission(w, r) else {
                    return;
                };
                let Some(store) = self.computer_store(w) else {
                    return;
                };
                if !hive_computer::supported() {
                    return needs_macos(w);
                }
                let _one = HELPER.lock().unwrap_or_else(|e| e.into_inner());
                let asked = ask(&store.home, what);
                let _ = store.event(
                    hive_store::HUMAN_AGENT,
                    "computer.permission.asked",
                    what.as_str(),
                    json!({
                        "what": what.as_str(),
                        "ok": asked.is_ok(),
                        "cleared": asked.as_ref().is_ok_and(|a| a.cleared.ok),
                    }),
                );
                match asked {
                    Ok(asked) => {
                        remember(&store.home, &asked.seen);
                        let mut body = status(store, None);
                        body["asked"] = json!({
                            "what": what.as_str(),
                            "cleared": asked.cleared.ok,
                            "why": asked.cleared.why,
                        });
                        write_json(w, 200, body)
                    }
                    // Said on the card, with what the owner can do by hand.
                    Err(not_asked) => {
                        // What was seen before says nothing about a helper
                        // that was built again or could not be started.
                        forget(&store.home);
                        write_error(
                            w,
                            502,
                            "macOS was not asked".to_string(),
                            one_line(&not_asked.why),
                            not_asked.fix(what),
                        )
                    }
                }
            }
            [_, action] if action == "open" => {
                let Some(what) = self.computer_permission(w, r) else {
                    return;
                };
                let Some(store) = self.computer_store(w) else {
                    return;
                };
                if !hive_computer::supported() {
                    return needs_macos(w);
                }
                // One at a time, and not over and over: a pane that was
                // just opened is in front already.
                let _one = HELPER.lock().unwrap_or_else(|e| e.into_inner());
                let mut opened = OPENED.lock().unwrap_or_else(|e| e.into_inner());
                if opened.is_some_and(|at| at.elapsed() < OPEN_AGAIN) {
                    return write_json(w, 200, status(store, None));
                }
                *opened = Some(Instant::now());
                match hive_computer::open_pane(&tools(), what) {
                    Ok(()) => write_json(w, 200, status(store, None)),
                    Err(e) => write_error(
                        w,
                        502,
                        "System Settings was not opened".to_string(),
                        one_line(&format!("{e:#}")),
                        format!(
                            "Open System Settings yourself: Privacy & Security, {}.",
                            pane_name(what)
                        ),
                    ),
                }
            }
            _ => addition_not_found(w),
        }
    }

    fn computer_store(&self, w: &mut ResponseWriter) -> Option<&Store> {
        let store = self.store.as_deref();
        if store.is_none() {
            write_error(
                w,
                503,
                "The store is unavailable".to_string(),
                "The hub has no open Hive store.".to_string(),
                "Run hive init, then restart hive hub.".to_string(),
            );
        }
        store
    }

    /// The guards of a write: POST, the console's own origin, the header,
    /// a JSON body. Some(payload) when the request may go on.
    fn computer_write(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
    ) -> Option<crate::server::JsonMap> {
        if !addition_method(w, r, vec!["POST".to_string()]) || !same_origin_write(w, r) {
            return None;
        }
        if r.header(HEADER) != "yes" {
            write_error(
                w,
                403,
                format!("missing {HEADER}: yes"),
                "An explicit confirmation header is required.".to_string(),
                "Use the Computer use card under Settings.".to_string(),
            );
            return None;
        }
        let (payload, ok) = read_payload(w, r);
        ok.then_some(payload)
    }

    /// A write that names one of the two permissions in `what`.
    fn computer_permission(&self, w: &mut ResponseWriter, r: &Request) -> Option<Permission> {
        let payload = self.computer_write(w, r)?;
        let what = payload
            .get("what")
            .and_then(Value::as_str)
            .and_then(|what| Permission::parse(what.trim()));
        if what.is_none() {
            write_error(
                w,
                400,
                "what must be screen or accessibility".to_string(),
                "The request names the macOS permission.".to_string(),
                "Send {\"what\": \"screen\"} or {\"what\": \"accessibility\"}.".to_string(),
            );
        }
        what
    }
}

fn needs_macos(w: &mut ResponseWriter) {
    write_error(
        w,
        409,
        "Computer use needs macOS".to_string(),
        "This machine is not a Mac.".to_string(),
        "Run Hive on a Mac to use it.".to_string(),
    );
}

/// The pane of System Settings, Privacy & Security, as macOS names it.
fn pane_name(what: Permission) -> &'static str {
    match what {
        Permission::Screen => "Screen & System Audio Recording",
        Permission::Accessibility => "Accessibility",
    }
}

/// macOS's own tools, by their fixed paths.
#[cfg(not(test))]
fn tools() -> Tools {
    Tools::system()
}

/// In a test: the stand-ins the test named, else programs that are not
/// there. No test of this crate runs `tccutil` or opens System Settings.
#[cfg(test)]
fn tools() -> Tools {
    TEST_TOOLS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_else(|| Tools {
            tccutil: PathBuf::from("/nonexistent/hive-hub-test/tccutil"),
            open: PathBuf::from("/nonexistent/hive-hub-test/open"),
            lsregister: PathBuf::from("/nonexistent/hive-hub-test/lsregister"),
        })
}

#[cfg(test)]
static TEST_TOOLS: Mutex<Option<Tools>> = Mutex::new(None);

/// Makes sure the installed helper is the one this hub builds, building it
/// when there is none or another: the owner's press, so what asks macOS,
/// and what the owner then switches on, is Hive's own.
///
/// A helper this hub set up or compared before is compared file for file
/// with that build and nothing is compiled, so the second permission of a
/// Set up does not wait another fifteen seconds for the compiler.
#[cfg(not(test))]
fn make_current(home: &str) -> Result<(), String> {
    // Only with a record that reads ready too: the same program with a
    // lost record is not started, and `ensure_current` writes it again.
    if hive_computer::inspect(home).state == HelperState::Ready
        && matches!(hive_computer::verified(home), Ok(true))
    {
        return Ok(());
    }
    hive_computer::ensure_current(home)
        .map(|_| ())
        .map_err(|e| format!("{e:#}"))
}

/// A test's helper is a stand-in in `/bin/sh` that no build compares to,
/// and nothing is ever built: the real helper would ask the real macOS.
#[cfg(test)]
fn make_current(home: &str) -> Result<(), String> {
    let helper = hive_computer::inspect(home);
    if helper.state == HelperState::Ready {
        Ok(())
    } else {
        Err(format!("the helper is not set up: {}", helper.detail))
    }
}

/// Starts the helper for a check: only the one this hub builds.
#[cfg(not(test))]
fn start_checked(home: &str) -> hive_computer::Reply<HelperDesktop> {
    HelperDesktop::start_verified(home)
}

#[cfg(test)]
fn start_checked(home: &str) -> hive_computer::Reply<HelperDesktop> {
    HelperDesktop::start(home)
}

/// What a request for a permission came to.
struct Asked {
    seen: Seen,
    /// Whether macOS's old entry for the helper was taken away first.
    cleared: Cleared,
}

/// Why macOS was not asked.
struct NotAsked {
    why: String,
    at: Stopped,
}

/// Where a request for a permission stopped.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stopped {
    /// The helper could not be put in place: nothing in System Settings
    /// helps before there is one.
    NoHelper,
    /// The helper has no screen to ask on: no desktop session, or the
    /// screen is locked. Nothing was cleared.
    NoScreen,
    /// The helper did not start, or did not ask.
    Helper,
}

impl NotAsked {
    /// What the owner can do instead.
    fn fix(&self, what: Permission) -> String {
        match self.at {
            Stopped::NoHelper if hive_computer::toolchain().is_none() => {
                "Run xcode-select --install in Terminal, wait for the install to finish, then set up again.".to_string()
            }
            Stopped::NoHelper => {
                "Press Set up again. If it fails again, run `hive computer setup` in Terminal to see why.".to_string()
            }
            Stopped::NoScreen => {
                "Unlock this Mac and open the console on it, in your own desktop session. Then press Continue.".to_string()
            }
            Stopped::Helper => format!(
                "Open System Settings, Privacy & Security, {}, and switch on Hive Computer Use there. Then press Continue.",
                pane_name(what)
            ),
        }
    }
}

/// The owner's press for one permission. The installed helper is made the
/// one this hub builds; when it does not hold the permission, macOS's entry
/// for it is cleared and a helper started afresh asks macOS, which shows
/// its question and opens the pane of System Settings. It does not wait
/// for the owner: what comes back is what the helper holds right then, and
/// a later check sees the switch.
///
/// The clearing is what makes the switch work after the helper changed:
/// macOS ties its entry to the code of the helper that first asked, and a
/// helper built since is another program under the same id (section 3.4).
/// Nothing is cleared for a permission that is held.
fn ask(home: &str, what: Permission) -> Result<Asked, NotAsked> {
    make_current(home).map_err(|why| NotAsked {
        why,
        at: Stopped::NoHelper,
    })?;
    let failed = |why: String| NotAsked {
        why,
        at: Stopped::Helper,
    };
    let (situation, before) = read_all(home, false).map_err(failed)?;
    // Without a screen the helper reads every permission as not granted
    // (its grants count only in the owner's desktop session), so nothing
    // may be cleared on its word: a permission that works would go.
    if !situation.gui || situation.locked {
        return Err(NotAsked {
            why: if situation.gui {
                "The screen is locked, so macOS cannot ask.".to_string()
            } else {
                "The helper is not in your desktop session (Hive was reached over ssh, or another user has the screen), so macOS cannot ask.".to_string()
            },
            at: Stopped::NoScreen,
        });
    }
    let held = match what {
        Permission::Screen => before.screen,
        Permission::Accessibility => before.accessibility,
    };
    if held {
        return Ok(Asked {
            seen: before,
            cleared: Cleared {
                ok: true,
                why: String::new(),
            },
        });
    }
    // Once for each build of the helper, also across restarts of this hub.
    let cleared = hive_computer::clear_stale_once(&tools(), what, home);
    // A helper of its own for the question: one that read its grants before
    // the entry went may not see macOS's answer.
    let mut helper = HelperDesktop::start(home).map_err(|r| failed(r.message))?;
    let after = helper.request(what.as_str()).map_err(|r| r.message);
    helper.stop();
    let after = after.map_err(failed)?;
    Ok(Asked {
        seen: Seen {
            screen: after.screen,
            accessibility: after.accessibility,
            ..before
        },
        cleared,
    })
}

/// Starts the helper where it is set up and remembers what it said, in
/// every mode: a check is the owner's press. Some(why) when it could not be
/// asked; nothing is started, and None is the answer, while the helper is
/// not ready.
fn check(store: &Store) -> Option<String> {
    if !hive_computer::supported()
        || hive_computer::inspect(&store.home).state != HelperState::Ready
    {
        return None;
    }
    match look(&store.home) {
        Ok(seen) => {
            remember(&store.home, &seen);
            None
        }
        Err(why) => {
            forget(&store.home);
            // Compared and found to be another program: the helper's state
            // says so from now on, with Set up again beside it.
            if hive_computer::inspect(&store.home).state == HelperState::Differs {
                return None;
            }
            Some(why)
        }
    }
}

/// The object the card reads (section 5.1), from the settings, the files
/// and what the last check saw; nothing is started for it. `failed` is why
/// a setup, a check or a request just went wrong.
fn status(store: &Store, failed: Option<String>) -> Value {
    if !hive_computer::supported() {
        return json!({
            "supported": false,
            "mode": "off",
            "allow": {},
            "helper": hive_computer::inspect(&store.home),
            "grants": {"screen": null, "accessibility": null},
            "hive": hive_json(None),
            "checked_at": null,
            "apps": [],
            "projects": [],
            "project_names": {},
        });
    }
    let mode = store.computer_use();
    let allow = store.computer_use_allow();
    let mut helper = hive_computer::inspect(&store.home);
    // What was seen counts while the helper is the one that was asked,
    // whatever the mode.
    let mut seen = (helper.state == HelperState::Ready)
        .then(|| remembered(&store.home))
        .flatten();
    if let Some(why) = failed {
        // A missing compiler has its own state and words; anything else is
        // told as it happened.
        if helper.state != HelperState::NoToolchain {
            helper = Helper {
                state: HelperState::Failed,
                detail: one_line(&why),
                path: helper.path,
            };
        }
        seen = None;
    }
    let (grants, hive, checked_at, running) = match seen {
        Some((at, s)) => (
            json!({"screen": s.screen, "accessibility": s.accessibility}),
            hive_json(s.hive.as_ref()),
            json!(at),
            s.apps,
        ),
        None => (
            json!({"screen": null, "accessibility": null}),
            hive_json(None),
            Value::Null,
            Vec::new(),
        ),
    };
    let apps = app_list(&installed(), &running, allow.values().flatten());
    // The projects the owner can pick, and a name for each of them and for
    // every project on the list (an archived one stays there until the
    // owner takes it off).
    let all = store.projects(false).unwrap_or_default();
    let projects: Vec<&str> = all
        .iter()
        .filter(|p| p.status == "active")
        .map(|p| p.slug.as_str())
        .collect();
    let project_names: BTreeMap<&str, &str> = all
        .iter()
        .filter(|p| p.status == "active" || allow.contains_key(&p.slug))
        .map(|p| {
            let name = p.name.trim();
            (
                p.slug.as_str(),
                if name.is_empty() {
                    p.slug.as_str()
                } else {
                    name
                },
            )
        })
        .collect();
    json!({
        "supported": true,
        "mode": mode.as_str(),
        "allow": allow,
        "helper": helper,
        "grants": grants,
        "hive": hive,
        "checked_at": checked_at,
        "apps": apps,
        "projects": projects,
        "project_names": project_names,
    })
}

/// `GET /api/v1/computer/icon?id=`: the picture of one installed app, as
/// its own icon file holds it. The caller is this machine's console (the
/// route's gate saw to that); a picture another website's page asks for is
/// refused, so a page cannot learn which apps are on this Mac from which
/// pictures load.
fn icon(w: &mut ResponseWriter, r: &Request) {
    let site = r.header("Sec-Fetch-Site");
    if !matches!(site.as_str(), "" | "same-origin" | "none") {
        write_error(
            w,
            403,
            "App pictures are for this console".to_string(),
            "The browser reports a request from another site.".to_string(),
            "Open the console on 127.0.0.1.".to_string(),
        );
        return;
    }
    let id = r.query("id");
    if !hive_store::bundle_id_shaped(&id) {
        write_error(
            w,
            400,
            "Not a bundle id".to_string(),
            "id names an app by its bundle id, such as com.apple.Safari.".to_string(),
            "Ask for the picture of an app that GET /api/v1/computer lists with icon: true."
                .to_string(),
        );
        return;
    }
    let apps = installed();
    let mut carrying = apps.iter().filter(|a| a.id.eq_ignore_ascii_case(&id));
    // Several apps with one id: no name and no picture is trusted.
    let png = match (carrying.next(), carrying.next()) {
        (Some(app), None) => hive_computer::icon_png(app),
        _ => None,
    };
    let Some(png) = png else {
        write_error(
            w,
            404,
            "No picture for this app".to_string(),
            "No single installed app with this bundle id has an icon Hive can show.".to_string(),
            "The console draws a plain mark instead.".to_string(),
        );
        return;
    };
    let headers = [
        (header::CONTENT_TYPE, "image/png"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        // The same picture until the app is updated; the owner's browser
        // keeps it for the hour, nothing in between does.
        (header::CACHE_CONTROL, "private, max-age=3600"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'"),
        (
            header::HeaderName::from_static("cross-origin-resource-policy"),
            "same-origin",
        ),
    ];
    for (name, value) in headers {
        w.header_mut().insert(name, HeaderValue::from_static(value));
    }
    crate::httpx::serve_content(w, r, "icon.png", &png);
}

/// What macOS grants `hive` itself, as the card reads it: true is the
/// owner's to switch off, because every agent's shell then holds it too.
/// Nulls and empty names while it was not read.
fn hive_json(hive: Option<&Caller>) -> Value {
    match hive {
        Some(c) => json!({
            "screen": c.screen,
            "accessibility": c.accessibility,
            "name": c.name,
            "program": c.program,
        }),
        None => json!({"screen": null, "accessibility": null, "name": "", "program": ""}),
    }
}

/// Starts the helper, reads its grants and its apps, and ends it. What is
/// started is what this hub builds: a program somebody put in its place,
/// with a record that calls it the right one, is not started and reads
/// `differs` afterwards, so "Granted" on the card is said by Hive's own
/// helper.
fn look(home: &str) -> Result<Seen, String> {
    read_all(home, true).map(|(_, seen)| seen)
}

/// What [`look`] reads, with the helper's own words about the session.
/// With `compared` false the helper is started as it is installed: for a
/// caller that made it this hub's own a moment ago ([`make_current`]).
fn read_all(home: &str, compared: bool) -> Result<(hive_computer::Status, Seen), String> {
    let mut helper = if compared {
        start_checked(home)
    } else {
        HelperDesktop::start(home)
    }
    .map_err(|r| r.message)?;
    let read = helper.status().map_err(|r| r.message).map(|status| {
        let seen = Seen {
            screen: status.screen,
            accessibility: status.accessibility,
            apps: helper.apps().unwrap_or_default(),
            hive: None,
        };
        (status, seen)
    });
    helper.stop();
    // The helper was just found to be this hub's own, so it is asked as it
    // is installed. It answers for the program responsible for this hub.
    read.map(|(status, seen)| {
        let seen = Seen {
            hive: hive_computer::caller_as_installed(home),
            ..seen
        };
        (status, seen)
    })
}

/// One app as the card reads it (section 5.1).
fn app_json(id: &str, name: &str, installed: bool, icon: bool, several: bool) -> Value {
    json!({
        "id": id,
        "name": name,
        "running": false,
        "installed": installed,
        "icon": icon,
        "several": several,
        "refused": hive_store::never_allowed(id).unwrap_or_default(),
    })
}

/// Every app the owner could mean: the installed ones, the ones the helper
/// saw open at the last check, and the ones already on the list, each id
/// once (ids are compared without regard to case), sorted by name.
///
/// A name is only a claim of the bundle that carries the id. When more
/// than one installed bundle carries it, a made-up one could lend its name
/// or its picture to the real one, so such an app is shown by its id, with
/// no picture (`several`), as the helper's own window shows it.
///
/// An id is whatever an app's `Info.plist` says, and the list is written
/// as `project=id|id, project=id`. An id with a comma, `=` or `|` in it
/// would, once picked, name apps and projects the owner never chose. So
/// only an id with the shape of a bundle id is listed, whoever reported it.
fn app_list<'a>(
    installed: &[InstalledApp],
    running: &[App],
    allowed: impl Iterator<Item = &'a String>,
) -> Vec<Value> {
    let mut apps: Vec<Value> = Vec::new();
    let mut at: BTreeMap<String, usize> = BTreeMap::new();
    for app in installed {
        match at.get(&app.id.to_ascii_lowercase()) {
            Some(&n) => {
                let id = apps[n]["id"].as_str().unwrap_or_default().to_string();
                apps[n] = app_json(&id, &id, true, false, true);
            }
            None => {
                at.insert(app.id.to_ascii_lowercase(), apps.len());
                apps.push(app_json(&app.id, &app.name, true, app.has_icon(), false));
            }
        }
    }
    for app in running {
        if !hive_store::bundle_id_shaped(&app.id) {
            continue;
        }
        let n = *at.entry(app.id.to_ascii_lowercase()).or_insert_with(|| {
            // Open, and not in an Applications folder: by the name the
            // helper read from the running app.
            let name = hive_computer::clean_name(&app.name);
            let name = if name.is_empty() {
                app.id.as_str()
            } else {
                name.as_str()
            };
            apps.push(app_json(&app.id, name, false, false, false));
            apps.len() - 1
        });
        apps[n]["running"] = json!(true);
    }
    for id in allowed {
        // What the store hands out it has checked already; this keeps the
        // rule in one place for whoever calls this next.
        if !hive_store::bundle_id_shaped(id) {
            continue;
        }
        if let std::collections::btree_map::Entry::Vacant(slot) = at.entry(id.to_ascii_lowercase())
        {
            slot.insert(apps.len());
            apps.push(app_json(id, id, false, false, false));
        }
    }
    apps.sort_by_cached_key(|app| {
        (
            app["name"].as_str().unwrap_or_default().to_lowercase(),
            app["id"].as_str().unwrap_or_default().to_string(),
        )
    });
    apps
}

/// An error as one line the card can show.
fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(600) {
        Some((cut, _)) => format!("{}…", &line[..cut]),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers_http::{additions_project, additions_store, handler, request};

    const YES: (&str, &str) = ("X-Hive-Computer", "yes");

    #[test]
    fn the_card_reads_what_the_owner_set_and_starts_nothing_for_it() {
        let _serial = crate::test_helpers::serial();
        let store = additions_store(true);
        additions_project(&store, "demo");
        additions_project(&store, "blog");
        let h = handler(&store);
        let (code, body, raw) = request(h.clone_for_test(), "GET", "/api/v1/computer", "", &[]);
        assert_eq!(code, 200, "{raw}");
        if !hive_computer::supported() {
            assert_eq!(body["supported"], false);
            assert_eq!(body["mode"], "off");
            return;
        }
        assert_eq!(body["supported"], true);
        assert_eq!(body["mode"], "off");
        assert_eq!(body["allow"], json!({}));
        assert_eq!(body["helper"]["state"], "missing");
        assert!(
            body["helper"]["path"]
                .as_str()
                .unwrap()
                .ends_with("/computer/Hive Computer Use.app"),
            "{raw}"
        );
        assert_eq!(
            body["grants"],
            json!({"screen": null, "accessibility": null})
        );
        assert_eq!(body["apps"], json!([]));
        assert_eq!(body["projects"], json!(["blog", "demo"]));
        assert_eq!(
            body["project_names"],
            json!({"blog": "blog", "demo": "demo"})
        );

        // The owner's settings, as the console saves them.
        store
            .set_setting("human:dashboard", hive_store::COMPUTER_USE_SETTING, "ask")
            .unwrap();
        store
            .set_setting(
                "human:dashboard",
                hive_store::COMPUTER_USE_ALLOW_SETTING,
                "demo=com.apple.Safari|com.apple.Notes",
            )
            .unwrap();
        let (_, body, raw) = request(h.clone_for_test(), "GET", "/api/v1/computer", "", &[]);
        assert_eq!(body["mode"], "ask", "{raw}");
        assert_eq!(
            body["allow"],
            json!({"demo": ["com.apple.Safari", "com.apple.Notes"]})
        );
        // No helper is set up in this home, so none was asked: the apps
        // are the allowed ones, by their ids, and nothing says "granted".
        assert_eq!(body["helper"]["state"], "missing");
        assert_eq!(body["grants"]["screen"], Value::Null);
        assert_eq!(body["checked_at"], Value::Null);
        // No app folder is read in a test that names none.
        let plain = |id: &str| json!({"id": id, "name": id, "running": false, "installed": false, "icon": false, "several": false, "refused": ""});
        assert_eq!(
            body["apps"],
            json!([plain("com.apple.Notes"), plain("com.apple.Safari")]),
            "{raw}"
        );
        // A check with no helper starts nothing and says so the same way.
        let (code, body, raw) = request(
            h.clone_for_test(),
            "POST",
            "/api/v1/computer/check",
            "{}",
            &[YES],
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["checked_at"], Value::Null);
        assert_eq!(body["helper"]["state"], "missing");

        // What an agent wrote does not count, and the card says what counts.
        store
            .set_setting("aurora", hive_store::COMPUTER_USE_SETTING, "on")
            .unwrap();
        let (_, body, _) = request(h.clone_for_test(), "GET", "/api/v1/computer", "", &[]);
        assert_eq!(body["mode"], "off");
        assert!(!store.home.is_empty());
        assert!(
            !std::path::Path::new(&store.home).join("computer").exists(),
            "a read builds and installs nothing"
        );
    }

    #[test]
    fn a_write_needs_the_consoles_header_and_a_known_permission() {
        let _serial = crate::test_helpers::serial();
        let store = additions_store(true);
        let h = handler(&store);
        for (method, path, body, headers, want) in [
            ("POST", "/api/v1/computer", "{}", &[YES][..], 405),
            ("GET", "/api/v1/computer/setup", "", &[][..], 405),
            ("GET", "/api/v1/computer/check", "", &[][..], 405),
            ("POST", "/api/v1/computer/check", "{}", &[][..], 403),
            (
                "POST",
                "/api/v1/computer/check",
                "{}",
                &[YES, ("Origin", "https://example.com")][..],
                403,
            ),
            // Another host than this machine: not even the read.
            (
                "GET",
                "/api/v1/computer",
                "",
                &[("Host", "hive.example.com")][..],
                403,
            ),
            (
                "POST",
                "/api/v1/computer/setup",
                "{}",
                &[YES, ("Host", "hive.example.com")][..],
                403,
            ),
            ("GET", "/api/v1/computer/request", "", &[][..], 405),
            ("POST", "/api/v1/computer/setup", "{}", &[][..], 403),
            (
                "POST",
                "/api/v1/computer/request",
                r#"{"what":"screen"}"#,
                &[][..],
                403,
            ),
            (
                "POST",
                "/api/v1/computer/request",
                r#"{"what":"screen"}"#,
                &[("X-Hive-Computer", "no")][..],
                403,
            ),
            (
                "POST",
                "/api/v1/computer/setup",
                "{}",
                &[YES, ("Origin", "https://example.com")][..],
                403,
            ),
            (
                "POST",
                "/api/v1/computer/request",
                r#"{"what":"camera"}"#,
                &[YES][..],
                400,
            ),
            ("POST", "/api/v1/computer/request", "{}", &[YES][..], 400),
            ("GET", "/api/v1/computer/open", "", &[][..], 405),
            (
                "POST",
                "/api/v1/computer/open",
                r#"{"what":"screen"}"#,
                &[][..],
                403,
            ),
            (
                "POST",
                "/api/v1/computer/open",
                r#"{"what":"screen"}"#,
                &[YES, ("Origin", "https://example.com")][..],
                403,
            ),
            (
                "POST",
                "/api/v1/computer/open",
                r#"{"what":"screen"}"#,
                &[YES, ("Host", "hive.example.com")][..],
                403,
            ),
            (
                "POST",
                "/api/v1/computer/open",
                r#"{"what":"microphone"}"#,
                &[YES][..],
                400,
            ),
            ("POST", "/api/v1/computer/remove", "{}", &[YES][..], 404),
        ] {
            let (code, _, raw) = request(h.clone_for_test(), method, path, body, headers);
            assert_eq!(code, want, "{method} {path} {body}: {raw}");
        }
        assert!(
            !std::path::Path::new(&store.home).join("computer").exists(),
            "no refused write built anything"
        );
        let events: i64 = store
            .conn()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM events WHERE action LIKE 'computer.%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(events, 0);
    }

    /// Stand-ins for a test of the owner's press: a helper in `/bin/sh`
    /// under the store's home, and `tccutil`, `open` and `lsregister` in a
    /// folder of their own. Nothing of macOS is asked, cleared or opened.
    ///
    /// The helper holds a permission when its file under `granted/` is
    /// there, and reads that when it starts, as the real one does. What
    /// `request` does to that is the test's (`on_request`), which is how a
    /// test says whether macOS still had an entry for another build.
    #[cfg(target_os = "macos")]
    struct Mac {
        home: String,
        dir: tempfile::TempDir,
    }

    #[cfg(target_os = "macos")]
    impl Mac {
        /// `on_request`: shell run when the helper is asked to ask macOS;
        /// `$what` is the permission, `$tools` the stand-ins' folder,
        /// `$granted` the helper's folder of grants.
        fn new(home: &str, tccutil: &str, on_request: &str) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::tempdir().unwrap();
            let tools = dir.path().display().to_string();
            let write = |path: &std::path::Path, script: String| {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, script).unwrap();
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
            };
            for (name, body) in [
                ("tccutil", tccutil),
                ("open", "exit 0"),
                ("lsregister", "exit 0"),
            ] {
                write(
                    &dir.path().join(name),
                    format!(
                        "#!/bin/sh\nhere=$(dirname \"$0\")\necho \"{name} $*\" >> \"$here/calls.log\"\n{body}\n"
                    ),
                );
            }
            let paths = hive_computer::paths(home);
            let script = format!(
                r##"#!/bin/sh
tools='{tools}'
granted="$tools/granted"
if [ "$1" = caller ]; then
  echo "helper caller" >> "$tools/calls.log"
  cat "$tools/caller.json" 2>/dev/null
  exit 0
fi
echo "helper serve" >> "$tools/calls.log"
screen=false; [ -e "$granted/screen" ] && screen=true
accessibility=false; [ -e "$granted/accessibility" ] && accessibility=true
gui=true; [ -e "$tools/no-desktop" ] && gui=false
locked=false; [ -e "$tools/locked" ] && locked=true
while IFS= read -r line; do
  id=${{line#*\"id\":}}; id=${{id%%[,\}}]*}}
  op=${{line#*\"op\":\"}}; op=${{op%%\"*}}
  case "$op" in
    hello) printf '{{"id":%s,"ok":true,"protocol":1,"version":"t","pid":%s,"self_responsible":true,"macos":"15","parent":"hive"}}\n' "$id" "$$" ;;
    status) printf '{{"id":%s,"ok":true,"screen":%s,"accessibility":%s,"gui":%s,"locked":%s,"secure_input":false,"consent":null}}\n' "$id" "$screen" "$accessibility" "$gui" "$locked" ;;
    apps) printf '{{"id":%s,"ok":true,"apps":[]}}\n' "$id" ;;
    request)
      what=${{line#*\"what\":\"}}; what=${{what%%\"*}}
      echo "helper request $what" >> "$tools/calls.log"
      {on_request}
      printf '{{"id":%s,"ok":true,"screen":%s,"accessibility":%s}}\n' "$id" "$screen" "$accessibility" ;;
    stop) exit 0 ;;
  esac
done
"##
            );
            write(&paths.binary, script.clone());
            let built = json!({
                "source": hive_computer::source_hash(),
                "sha256": hive_computer::desktop::sha256_hex(script.as_bytes()),
                "built_at": "2026-12-02T10:00:00Z",
                "toolchain": "test",
            });
            std::fs::write(&paths.built, built.to_string()).unwrap();
            assert_eq!(hive_computer::inspect(home).state, HelperState::Ready);
            *TEST_TOOLS.lock().unwrap_or_else(|e| e.into_inner()) = Some(Tools {
                tccutil: dir.path().join("tccutil"),
                open: dir.path().join("open"),
                lsregister: dir.path().join("lsregister"),
            });
            forget(home);
            *OPENED.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Self {
                home: home.to_string(),
                dir,
            }
        }

        /// What macOS has on file as the owner's switch for the helper.
        fn grant(&self, what: &str) {
            let granted = self.dir.path().join("granted");
            std::fs::create_dir_all(&granted).unwrap();
            std::fs::write(granted.join(what), "").unwrap();
        }

        /// What the helper's `caller` mode prints.
        fn caller_says(&self, line: &str) {
            std::fs::write(self.dir.path().join("caller.json"), line).unwrap();
        }

        fn calls(&self) -> Vec<String> {
            std::fs::read_to_string(self.dir.path().join("calls.log"))
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }

        fn forget_calls(&self) {
            let _ = std::fs::remove_file(self.dir.path().join("calls.log"));
        }
    }

    #[cfg(target_os = "macos")]
    impl Drop for Mac {
        fn drop(&mut self) {
            *TEST_TOOLS.lock().unwrap_or_else(|e| e.into_inner()) = None;
            forget(&self.home);
        }
    }

    /// `tccutil` as macOS answers when it removed an entry. It leaves a
    /// mark, so the helper stand-in can tell an entry that was cleared.
    #[cfg(target_os = "macos")]
    const TCCUTIL_CLEARS: &str =
        ": > \"$here/cleared-$2\"; echo \"Successfully reset $2 approval status for $3\"; exit 0";

    /// macOS as it is: while its entry for another build of the helper is
    /// there (not cleared), a request changes nothing and nothing is asked.
    /// Once the entry is gone, macOS asks and the owner switches it on.
    #[cfg(target_os = "macos")]
    const MACOS_ASKS_ONLY_AFTER_CLEARING: &str = r#"service=ScreenCapture; [ "$what" = accessibility ] && service=Accessibility
      if [ -e "$tools/cleared-$service" ]; then mkdir -p "$granted"; : > "$granted/$what"; fi"#;

    #[cfg(target_os = "macos")]
    fn post(h: &Handler, path: &str, body: &str) -> (u16, crate::server::JsonMap, String) {
        request(h.clone_for_test(), "POST", path, body, &[YES])
    }

    /// A second press for the same helper asks again and clears nothing:
    /// the entry macOS holds by then is that helper's own, and where the
    /// owner has switched it on, clearing would switch it off again.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_entry_is_cleared_once_for_a_helper_build() {
        let _serial = crate::test_helpers::serial();
        let store = additions_store(true);
        // A macOS that never grants: the helper reads "not granted" at
        // every press, as it does while Accessibility alone is not enough.
        let mac = Mac::new(&store.home, TCCUTIL_CLEARS, "");
        let h = handler(&store);
        let reset = "tccutil reset Accessibility dev.hivefleet.hive.computer-use".to_string();
        let ask = |mac: &Mac| {
            mac.forget_calls();
            let (code, body, raw) = post(
                &h,
                "/api/v1/computer/request",
                r#"{"what":"accessibility"}"#,
            );
            assert_eq!(code, 200, "{raw}");
            assert_eq!(body["asked"]["cleared"], true, "{raw}");
            mac.calls()
        };
        let first = ask(&mac);
        assert!(first.contains(&reset), "{first:?}");
        let second = ask(&mac);
        assert!(
            !second.iter().any(|call| call.starts_with("tccutil")),
            "cleared a second time: {second:?}"
        );
        assert_eq!(
            second.last().map(String::as_str),
            Some("helper request accessibility"),
            "macOS is asked all the same: {second:?}"
        );
        // The other permission is its own entry.
        mac.forget_calls();
        let (code, _, raw) = post(&h, "/api/v1/computer/request", r#"{"what":"screen"}"#);
        assert_eq!(code, 200, "{raw}");
        assert!(
            mac.calls().contains(
                &"tccutil reset ScreenCapture dev.hivefleet.hive.computer-use".to_string()
            ),
            "{:?}",
            mac.calls()
        );

        // What was cleared is on file, not in this hub's memory: a hub
        // that started again clears nothing either.
        let note = std::path::Path::new(&store.home).join("computer/cleared.json");
        let note: Value = serde_json::from_slice(&std::fs::read(note).unwrap()).unwrap();
        assert_eq!(
            note["cleared"],
            json!(["accessibility", "screen"]),
            "{note}"
        );

        // Another build of the helper is another program to macOS: the
        // entry that is on file now is not its own.
        drop(mac);
        let mac = Mac::new(&store.home, TCCUTIL_CLEARS, ": another build");
        let third = ask(&mac);
        assert!(third.contains(&reset), "{third:?}");
    }

    /// With no screen to ask on the helper reads every permission as not
    /// granted. Clearing on that word would take a working permission away.
    #[cfg(target_os = "macos")]
    #[test]
    fn nothing_is_cleared_where_macos_cannot_ask() {
        let _serial = crate::test_helpers::serial();
        let store = additions_store(true);
        let mac = Mac::new(&store.home, TCCUTIL_CLEARS, "");
        mac.grant("screen");
        let h = handler(&store);
        for (flag, word) in [("no-desktop", "desktop session"), ("locked", "locked")] {
            std::fs::write(mac.dir.path().join(flag), "").unwrap();
            mac.forget_calls();
            let (code, body, raw) = post(
                &h,
                "/api/v1/computer/request",
                r#"{"what":"accessibility"}"#,
            );
            assert_eq!(code, 502, "{raw}");
            assert_eq!(body["error"], "macOS was not asked", "{raw}");
            assert!(body["why"].as_str().unwrap().contains(word), "{raw}");
            let fix = body["fix"].as_str().unwrap();
            assert!(
                fix.contains("Unlock this Mac") && !fix.contains("System Settings"),
                "{fix}"
            );
            assert_eq!(
                mac.calls(),
                ["helper serve", "helper caller"],
                "{flag}: something was cleared or asked"
            );
            std::fs::remove_file(mac.dir.path().join(flag)).unwrap();
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_stale_entry_of_macos_is_cleared_before_the_helper_asks() {
        let _serial = crate::test_helpers::serial();
        let store = additions_store(true);
        let mac = Mac::new(&store.home, TCCUTIL_CLEARS, MACOS_ASKS_ONLY_AFTER_CLEARING);
        let h = handler(&store);

        // The mode is Off, as on a Mac where nothing was set up yet: the
        // owner's press works all the same.
        assert_eq!(store.computer_use(), hive_store::ComputerUse::Off);
        let (code, body, raw) = post(&h, "/api/v1/computer/request", r#"{"what":"screen"}"#);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            body["asked"],
            json!({"what": "screen", "cleared": true, "why": ""}),
            "{raw}"
        );
        assert_eq!(
            mac.calls(),
            [
                "helper serve",
                "helper caller",
                "tccutil reset ScreenCapture dev.hivefleet.hive.computer-use",
                "helper serve",
                "helper request screen",
            ],
            "read, cleared, then asked by a helper started afresh"
        );
        // The request does not wait for the owner: the helper that asked
        // read its grants before macOS had an answer.
        assert_eq!(
            body["grants"],
            json!({"screen": false, "accessibility": false}),
            "{raw}"
        );
        assert!(body["checked_at"].is_string(), "{raw}");

        // The owner switched it on; the card's next look sees it, Off or not.
        let (code, body, raw) = post(&h, "/api/v1/computer/check", "{}");
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["mode"], "off");
        assert_eq!(
            body["grants"],
            json!({"screen": true, "accessibility": false}),
            "{raw}"
        );
        // And a read after it says the same, starting nothing.
        mac.forget_calls();
        let (_, body, raw) = request(h.clone_for_test(), "GET", "/api/v1/computer", "", &[]);
        assert_eq!(body["grants"]["screen"], true, "{raw}");
        assert!(
            mac.calls().is_empty(),
            "a read started something: {:?}",
            mac.calls()
        );

        let asked: String = store
            .conn()
            .unwrap()
            .query_row(
                "SELECT detail FROM events WHERE action = 'computer.permission.asked'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let asked: Value = serde_json::from_str(&asked).unwrap();
        assert_eq!(
            asked,
            json!({"what": "screen", "ok": true, "cleared": true})
        );
    }

    /// What went wrong on 2026-12-02, kept as a test: without the clearing
    /// the same macOS never asks, whatever the owner switches on.
    #[cfg(target_os = "macos")]
    #[test]
    fn without_the_clearing_the_same_macos_never_grants() {
        let _serial = crate::test_helpers::serial();
        let store = additions_store(true);
        // A tccutil that removes nothing, and says so.
        let mac = Mac::new(
            &store.home,
            "echo \"tccutil: Failed to reset $2 approval status for $3\"; exit 0",
            MACOS_ASKS_ONLY_AFTER_CLEARING,
        );
        let h = handler(&store);
        let (code, body, raw) = post(&h, "/api/v1/computer/request", r#"{"what":"screen"}"#);
        assert_eq!(code, 200, "macOS is asked all the same: {raw}");
        assert_eq!(body["asked"]["cleared"], false, "{raw}");
        let why = body["asked"]["why"].as_str().unwrap();
        assert!(why.contains("Failed to reset ScreenCapture"), "{why}");
        assert!(mac.calls().contains(&"helper request screen".to_string()));
        let (_, body, raw) = post(&h, "/api/v1/computer/check", "{}");
        assert_eq!(body["grants"]["screen"], false, "{raw}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_permission_that_is_held_is_neither_cleared_nor_asked_for() {
        let _serial = crate::test_helpers::serial();
        let store = additions_store(true);
        let mac = Mac::new(&store.home, TCCUTIL_CLEARS, "");
        mac.grant("screen");
        let h = handler(&store);
        let (code, body, raw) = post(&h, "/api/v1/computer/request", r#"{"what":"screen"}"#);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            body["asked"],
            json!({"what": "screen", "cleared": true, "why": ""})
        );
        assert_eq!(body["grants"]["screen"], true, "{raw}");
        assert_eq!(
            mac.calls(),
            ["helper serve", "helper caller"],
            "a working permission was touched"
        );

        // The other one is not held: only its own entries go.
        mac.forget_calls();
        let (code, body, raw) = post(
            &h,
            "/api/v1/computer/request",
            r#"{"what":"accessibility"}"#,
        );
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            body["grants"],
            json!({"screen": true, "accessibility": false}),
            "{raw}"
        );
        let calls = mac.calls();
        assert!(
            calls.contains(
                &"tccutil reset Accessibility dev.hivefleet.hive.computer-use".to_string()
            ) && !calls.iter().any(|c| c.contains("ScreenCapture")),
            "{calls:?}"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_card_is_told_what_hive_itself_holds() {
        let _serial = crate::test_helpers::serial();
        let store = additions_store(true);
        let mac = Mac::new(&store.home, TCCUTIL_CLEARS, "");
        let h = handler(&store);
        let none = json!({"screen": null, "accessibility": null, "name": "", "program": ""});

        // Not read by a GET, and not known before a check.
        let (_, body, raw) = request(h.clone_for_test(), "GET", "/api/v1/computer", "", &[]);
        assert_eq!(body["hive"], none, "{raw}");
        assert!(mac.calls().is_empty(), "{:?}", mac.calls());

        mac.caller_says(
            r#"{"accessibility":false,"responsible":"/Users/owner/.hive/bin/hive","screen":true}"#,
        );
        let (code, body, raw) = post(&h, "/api/v1/computer/check", "{}");
        assert_eq!(code, 200, "{raw}");
        let holds = json!({
            "screen": true,
            "accessibility": false,
            "name": "hive",
            "program": "/Users/owner/.hive/bin/hive",
        });
        assert_eq!(body["hive"], holds, "{raw}");
        // It stays on the card: a read serves what the check saw.
        let (_, body, raw) = request(h.clone_for_test(), "GET", "/api/v1/computer", "", &[]);
        assert_eq!(body["hive"], holds, "{raw}");

        // A helper that cannot tell says nothing, and the card warns of nothing.
        mac.caller_says(r#"{"responsible":""}"#);
        let (_, body, raw) = post(&h, "/api/v1/computer/check", "{}");
        assert_eq!(body["hive"], none, "{raw}");
        assert!(body["checked_at"].is_string(), "{raw}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn open_shows_the_pane_and_asks_macos_nothing() {
        let _serial = crate::test_helpers::serial();
        let store = additions_store(true);
        let mac = Mac::new(&store.home, TCCUTIL_CLEARS, "");
        let h = handler(&store);
        let (code, body, raw) = post(&h, "/api/v1/computer/open", r#"{"what":"accessibility"}"#);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body["supported"], true, "the card's object: {raw}");
        assert_eq!(
            mac.calls(),
            ["open x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"],
            "no helper, no tccutil"
        );
        // Pressed again at once: the pane is in front already, nothing opens twice.
        let (code, _, raw) = post(&h, "/api/v1/computer/open", r#"{"what":"accessibility"}"#);
        assert_eq!(code, 200, "{raw}");
        assert_eq!(mac.calls().len(), 1, "{:?}", mac.calls());
        *OPENED.lock().unwrap_or_else(|e| e.into_inner()) = None;

        // System Settings that does not open: said, with what to do by hand.
        std::fs::write(
            mac.dir.path().join("open"),
            "#!/bin/sh\necho 'No application knows how to open it' >&2\nexit 1\n",
        )
        .unwrap();
        let (code, body, raw) = post(&h, "/api/v1/computer/open", r#"{"what":"screen"}"#);
        assert_eq!(code, 502, "{raw}");
        assert_eq!(body["error"], "System Settings was not opened");
        assert!(
            body["fix"]
                .as_str()
                .unwrap()
                .contains("Screen & System Audio Recording"),
            "{raw}"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_helper_that_cannot_ask_is_told_with_what_to_do_by_hand() {
        let _serial = crate::test_helpers::serial();
        let store = additions_store(true);
        // No helper at all: nothing is built in a test, so this is the
        // "could not be built" answer.
        let h = handler(&store);
        let (code, body, raw) = post(&h, "/api/v1/computer/request", r#"{"what":"screen"}"#);
        assert_eq!(code, 502, "{raw}");
        assert_eq!(body["error"], "macOS was not asked");
        // What to do depends on whether this Mac can build the helper.
        let fix = body["fix"].as_str().unwrap();
        assert!(
            fix.contains("xcode-select --install") || fix.contains("hive computer setup"),
            "{raw}"
        );
        assert!(
            !fix.contains("System Settings"),
            "no switch helps without a helper: {fix}"
        );

        // A helper that dies when it is asked to ask.
        let mac = Mac::new(&store.home, TCCUTIL_CLEARS, "exit 1");
        let (code, body, raw) = post(
            &h,
            "/api/v1/computer/request",
            r#"{"what":"accessibility"}"#,
        );
        assert_eq!(code, 502, "{raw}");
        assert_eq!(body["error"], "macOS was not asked");
        let fix = body["fix"].as_str().unwrap();
        assert!(
            fix.contains("Privacy & Security, Accessibility")
                && fix.contains("Hive Computer Use")
                && fix.contains("Continue"),
            "{fix}"
        );
        assert!(!body["why"].as_str().unwrap().contains('\n'), "{raw}");
        // Nothing is remembered of a helper that failed.
        let (_, body, raw) = request(h.clone_for_test(), "GET", "/api/v1/computer", "", &[]);
        assert_eq!(body["checked_at"], Value::Null, "{raw}");
        drop(mac);
    }

    #[test]
    fn no_test_of_this_crate_reaches_the_real_tools() {
        let _serial = crate::test_helpers::serial();
        let named = tools();
        for tool in [&named.tccutil, &named.open, &named.lsregister] {
            assert!(
                tool.starts_with("/nonexistent/"),
                "a test would run {}",
                tool.display()
            );
        }
    }

    #[test]
    fn allowed_apps_that_are_not_running_are_listed_too() {
        let running = vec![App {
            id: "com.apple.Safari".into(),
            name: "Safari".into(),
            running: true,
            refused: String::new(),
        }];
        let allowed = [
            "com.apple.safari".to_string(),
            "com.apple.Notes".to_string(),
        ];
        let apps = app_list(&[], &running, allowed.iter());
        assert_eq!(apps.len(), 2);
        assert_eq!(
            apps[0],
            json!({"id": "com.apple.Notes", "name": "com.apple.Notes", "running": false, "installed": false, "icon": false, "several": false, "refused": ""})
        );
        // Open, and allowed under another spelling of its id: one row.
        assert_eq!(
            apps[1],
            json!({"id": "com.apple.Safari", "name": "Safari", "running": true, "installed": false, "icon": false, "several": false, "refused": ""})
        );
        assert_eq!(one_line("a\n  b\tc"), "a b c");
        assert_eq!(one_line(&"é".repeat(700)).chars().count(), 601);
    }

    /// While it lives, the hub reads these folders for apps, not this
    /// machine's. Hold `serial()` with it.
    struct Folders;

    impl Folders {
        fn only(folders: Vec<PathBuf>) -> Folders {
            let mut apps = APPS.lock().unwrap_or_else(|e| e.into_inner());
            apps.only = Some(folders);
            apps.read = None;
            Folders
        }
    }

    impl Drop for Folders {
        fn drop(&mut self) {
            let mut apps = APPS.lock().unwrap_or_else(|e| e.into_inner());
            apps.only = None;
            apps.read = None;
        }
    }

    /// A PNG's first bytes, `side` pixels a side, `len` bytes long.
    fn png(side: u32, len: usize) -> Vec<u8> {
        let mut data = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
        data.extend_from_slice(b"IHDR");
        data.extend_from_slice(&side.to_be_bytes());
        data.extend_from_slice(&side.to_be_bytes());
        data.resize(len, 7);
        data
    }

    /// Makes `folder/<name>.app` with this bundle id and, when `icon`, an
    /// icon file that holds one 64 pixel picture.
    fn bundle(folder: &std::path::Path, name: &str, id: &str, icon: Option<&[u8]>) {
        let contents = folder.join(format!("{name}.app")).join("Contents");
        std::fs::create_dir_all(contents.join("Resources")).unwrap();
        let named = if icon.is_some() {
            "<key>CFBundleIconFile</key><string>AppIcon</string>"
        } else {
            ""
        };
        std::fs::write(
            contents.join("Info.plist"),
            format!(
                "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>{named}<key>CFBundleIdentifier</key><string>{id}</string></dict></plist>"
            ),
        )
        .unwrap();
        if let Some(picture) = icon {
            let mut file = b"icns".to_vec();
            file.extend_from_slice(&(picture.len() as u32 + 16).to_be_bytes());
            file.extend_from_slice(b"ic12");
            file.extend_from_slice(&(picture.len() as u32 + 8).to_be_bytes());
            file.extend_from_slice(picture);
            std::fs::write(contents.join("Resources").join("AppIcon.icns"), file).unwrap();
        }
    }

    /// GET `path` with these headers: the status, the headers, the body.
    fn fetch(
        h: Handler,
        path: &str,
        headers: &[(&str, &str)],
    ) -> (u16, reqwest::header::HeaderMap, Vec<u8>) {
        let srv = crate::test_helpers_http::server(h);
        let mut req = crate::test_helpers::client().get(format!("{}{}", srv.url, path));
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let resp = req.send().expect("send");
        let (status, head) = (resp.status().as_u16(), resp.headers().clone());
        (status, head, resp.bytes().expect("body").to_vec())
    }

    #[test]
    fn the_card_lists_the_apps_installed_on_this_mac_while_the_mode_is_off() {
        let _serial = crate::test_helpers::serial();
        if !hive_computer::supported() {
            return;
        }
        let store = additions_store(true);
        additions_project(&store, "demo");
        // A project with a name of its own, and an archived one that is on
        // the list.
        store
            .conn()
            .unwrap()
            .execute_batch(
                "UPDATE projects SET name = 'Demo App' WHERE slug = 'demo';
                 INSERT INTO projects(slug,name,path,added_at,status) VALUES('old','Old One','/tmp/old','2026-01-01T00:00:00Z','archived');
                 INSERT INTO projects(slug,name,path,added_at,status) VALUES('gone','Gone','/tmp/gone','2026-01-01T00:00:00Z','archived');",
            )
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Applications");
        let second = dir.path().join("More");
        let picture = png(64, 400);
        bundle(&folder, "Notes", "com.apple.Notes", Some(&picture));
        bundle(&folder, "Plain", "com.example.plain", None);
        bundle(
            &folder.join("Utilities"),
            "Terminal",
            "com.apple.Terminal",
            Some(&picture),
        );
        // Two bundles that carry one id: a look-alike beside the real one.
        bundle(&folder, "Safari", "com.apple.Safari", Some(&picture));
        bundle(&second, "Safari Helper", "com.apple.safari", Some(&picture));
        let _folders = Folders::only(vec![folder, second]);
        store
            .set_setting(
                "human:dashboard",
                hive_store::COMPUTER_USE_ALLOW_SETTING,
                "demo=com.apple.notes|com.example.absent, old=com.apple.Notes",
            )
            .unwrap();

        let h = handler(&store);
        let (code, body, raw) = request(h.clone_for_test(), "GET", "/api/v1/computer", "", &[]);
        assert_eq!(code, 200, "{raw}");
        // Off, no helper, nothing checked: the apps are there all the same.
        assert_eq!(body["mode"], "off");
        assert_eq!(body["helper"]["state"], "missing");
        assert_eq!(body["checked_at"], Value::Null);
        let app = |id: &str,
                   name: &str,
                   installed: bool,
                   icon: bool,
                   several: bool,
                   refused: &str| {
            json!({"id": id, "name": name, "running": false, "installed": installed, "icon": icon, "several": several, "refused": refused})
        };
        assert_eq!(
            body["apps"],
            json!([
                // Shown by its id and without a picture: two apps carry it.
                app(
                    "com.apple.Safari",
                    "com.apple.Safari",
                    true,
                    false,
                    true,
                    ""
                ),
                // On the list, not on this Mac.
                app(
                    "com.example.absent",
                    "com.example.absent",
                    false,
                    false,
                    false,
                    ""
                ),
                // On the list under another spelling: one row, the bundle's.
                app("com.apple.Notes", "Notes", true, true, false, ""),
                app("com.example.plain", "Plain", true, false, false, ""),
                app(
                    "com.apple.Terminal",
                    "Terminal",
                    true,
                    true,
                    false,
                    "Terminal"
                ),
            ]),
            "{raw}"
        );
        assert_eq!(body["projects"], json!(["demo"]));
        assert_eq!(
            body["project_names"],
            json!({"demo": "Demo App", "old": "Old One"}),
            "an archived project is named while it is on the list, and only then"
        );
        assert!(
            !std::path::Path::new(&store.home).join("computer").exists(),
            "listing the apps builds and installs nothing"
        );

        // The picture of one app, as its icon file holds it.
        let (code, head, got) = fetch(
            h.clone_for_test(),
            "/api/v1/computer/icon?id=com.apple.notes",
            &[],
        );
        assert_eq!(code, 200);
        assert_eq!(got, picture);
        assert_eq!(head["content-type"], "image/png");
        assert_eq!(head["x-content-type-options"], "nosniff");
        assert_eq!(head["cache-control"], "private, max-age=3600");
        assert_eq!(head["cross-origin-resource-policy"], "same-origin");
        // The console's own page asks; another website's page does not.
        let same = [("Sec-Fetch-Site", "same-origin")];
        assert_eq!(
            fetch(
                h.clone_for_test(),
                "/api/v1/computer/icon?id=com.apple.Notes",
                &same
            )
            .0,
            200
        );
        for site in ["cross-site", "same-site"] {
            let (code, _, got) = fetch(
                h.clone_for_test(),
                "/api/v1/computer/icon?id=com.apple.Notes",
                &[("Sec-Fetch-Site", site)],
            );
            assert_eq!(code, 403, "{site}");
            assert!(
                !got.starts_with(&picture[..8]),
                "{site}: the picture was sent"
            );
        }
        for (path, headers, want) in [
            // No picture: no icon file, several apps, not installed.
            ("/api/v1/computer/icon?id=com.example.plain", &[][..], 404),
            ("/api/v1/computer/icon?id=com.apple.Safari", &[][..], 404),
            ("/api/v1/computer/icon?id=com.example.absent", &[][..], 404),
            // Not a bundle id: nothing is looked up.
            ("/api/v1/computer/icon", &[][..], 400),
            ("/api/v1/computer/icon?id=", &[][..], 400),
            (
                "/api/v1/computer/icon?id=..%2F..%2Fetc%2Fpasswd",
                &[][..],
                400,
            ),
            ("/api/v1/computer/icon?id=Notes", &[][..], 400),
            ("/api/v1/computer/icon?id=com.apple.*", &[][..], 400),
            // Another host than this machine.
            (
                "/api/v1/computer/icon?id=com.apple.Notes",
                &[("Host", "hive.example.com")][..],
                403,
            ),
        ] {
            let (code, _, got) = fetch(h.clone_for_test(), path, headers);
            assert_eq!(code, want, "{path}: {}", String::from_utf8_lossy(&got));
            assert!(
                !got.starts_with(&picture[..8]),
                "{path}: a picture was sent"
            );
        }
        let (code, _, _) = request(
            h.clone_for_test(),
            "POST",
            "/api/v1/computer/icon?id=com.apple.Notes",
            "{}",
            &[YES],
        );
        assert_eq!(code, 405);
    }

    #[test]
    fn open_apps_are_marked_and_one_outside_the_folders_is_still_listed() {
        let dir = tempfile::tempdir().unwrap();
        bundle(dir.path(), "Notes", "com.apple.Notes", None);
        bundle(
            dir.path(),
            "Keychain Access",
            "com.apple.keychainaccess",
            None,
        );
        let installed = hive_computer::installed_in(&[dir.path().to_path_buf()]);
        let open = |id: &str, name: &str| App {
            id: id.into(),
            name: name.into(),
            running: true,
            refused: String::new(),
        };
        let running = vec![
            open("com.apple.notes", "Notes (the helper's name for it)"),
            open("com.example.Downloaded", "Down\u{202E}loaded\n"),
            open("com.example.nameless", " "),
            // An app whose id was written to rewrite the list once picked:
            // a second project, a second app, a wildcard, a line break.
            open("x.y, other-project=com.apple.mail", "Photo Viewer"),
            open("x.y|com.apple.Music", "Tune Viewer"),
            open("com.example.*", "Star"),
            open("com.example.a\nb=com.c.d", "Two Lines"),
            open("single", "One Word"),
            open("", "No Id"),
        ];
        let listed = ["com.apple.Notes".to_string(), "x.y, z=com.q.r".to_string()];
        let apps = app_list(&installed, &running, listed.iter());
        // Every id that is listed can be written into the setting and read
        // back as the one app it is.
        for app in &apps {
            let id = app["id"].as_str().unwrap();
            let read = hive_store::parse_computer_use_allow(&format!("p={id}"));
            assert!(
                read.as_ref()
                    .is_ok_and(|list| list.len() == 1 && list["p"].len() == 1)
                    || hive_store::never_allowed(id).is_some(),
                "{id}: {read:?}"
            );
        }
        let rows: Vec<(String, String, bool, bool, String)> = apps
            .iter()
            .map(|a| {
                (
                    a["id"].as_str().unwrap().to_string(),
                    a["name"].as_str().unwrap().to_string(),
                    a["running"].as_bool().unwrap(),
                    a["installed"].as_bool().unwrap(),
                    a["refused"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        let row = |id: &str, name: &str, running: bool, installed: bool, refused: &str| {
            (
                id.to_string(),
                name.to_string(),
                running,
                installed,
                refused.to_string(),
            )
        };
        assert_eq!(
            rows,
            [
                row(
                    "com.example.nameless",
                    "com.example.nameless",
                    true,
                    false,
                    ""
                ),
                // Run from outside the Applications folders: by the name
                // the helper read, as one plain line.
                row("com.example.Downloaded", "Down loaded", true, false, ""),
                // The store's rule decides what is never allowed, whatever
                // the helper said.
                row(
                    "com.apple.keychainaccess",
                    "Keychain Access",
                    false,
                    true,
                    "Keychain Access"
                ),
                // The bundle's name and spelling of the id, marked open.
                row("com.apple.Notes", "Notes", true, true, ""),
            ]
        );
    }

    /// The console's mock keeps a copy of the never-allowed apps, so its
    /// picker and its refusals read like the real ones. The copy follows
    /// the store's list or this fails.
    #[test]
    fn the_mock_refuses_the_apps_the_store_refuses() {
        let src = match std::fs::read_to_string(
            hive_testutil::manifest_dir(env!("CARGO_MANIFEST_DIR"))
                .join("../../web/hub/mock/computer.mjs"),
        ) {
            Ok(src) => src,
            Err(err) => {
                eprintln!("mock/computer.mjs not in this checkout: {err}");
                return;
            }
        };
        let pairs = |name: &str| -> Vec<(String, String)> {
            let open = format!("const {name} = [\n");
            let from = src
                .find(&open)
                .unwrap_or_else(|| panic!("mock/computer.mjs has no `{}`", open.trim()));
            let body = &src[from + open.len()..];
            let body = &body[..body.find("\n];").expect("the list closes with ];")];
            body.lines()
                .map(|line| {
                    let inner = line
                        .trim()
                        .strip_prefix("[\"")
                        .and_then(|l| l.strip_suffix("\"],"))
                        .unwrap_or_else(|| {
                            panic!("{name}: one [\"id\", \"name\"], per line, got {line:?}")
                        });
                    let (id, title) = inner
                        .split_once("\", \"")
                        .unwrap_or_else(|| panic!("{name}: a pair, got {line:?}"));
                    (id.to_string(), title.to_string())
                })
                .collect()
        };
        let own = |list: &[(&str, &str)]| -> Vec<(String, String)> {
            list.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        assert_eq!(pairs("NEVER"), own(hive_store::NEVER_ALLOWED_APPS));
        assert_eq!(
            pairs("NEVER_PREFIXES"),
            own(hive_store::NEVER_ALLOWED_PREFIXES)
        );
    }
}
