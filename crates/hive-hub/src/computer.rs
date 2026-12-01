//! Computer use in the console (ADR-048, `docs/design/computer-use.md`
//! section 5): what the Settings card shows, the helper's setup, and the
//! owner's "Ask macOS".
//!
//! `GET  /api/v1/computer`           the mode, the apps per project, the apps on this Mac, the helper, what the last check saw
//! `GET  /api/v1/computer/icon?id=`  one installed app's picture (PNG)
//! `POST /api/v1/computer/check`     starts the helper, reads its grants and the running apps
//! `POST /api/v1/computer/setup`     builds and installs the helper; answers with the same object
//! `POST /api/v1/computer/request`   `{what: screen|accessibility}`: the helper asks macOS
//!
//! Every route answers this machine only: a request that came through the
//! team front, or that names another host, gets 403. The three writes need
//! `X-Hive-Computer: yes` and come from the console's own origin. The two
//! settings are saved through the settings route.
//!
//! A read starts nothing: it answers with what the last check saw
//! (`checked_at`, null when this hub has not checked yet). The helper is
//! started by the three writes only, while the mode is not `off`, and is
//! ended before the answer. It never holds a consent here.
//!
//! The apps the owner picks from are read by the hub itself from the
//! Applications folders (`hive_computer::installed`): no helper and no
//! macOS permission, so the list is there while the mode is `off` and
//! before the helper is set up.

use crate::additions::{addition_method, addition_not_found};
use crate::httpx::{Request, ResponseWriter};
use crate::server::{Handler, read_payload, same_origin_write, write_error, write_json};
use hive_computer::{App, Desktop, Helper, HelperDesktop, HelperState, InstalledApp};
use hive_store::{ComputerUse, Store};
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

/// What a started helper said: its two grants and the apps it lists.
#[derive(Clone)]
struct Seen {
    screen: bool,
    accessibility: bool,
    apps: Vec<App>,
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
                let Some(payload) = self.computer_write(w, r) else {
                    return;
                };
                let what = payload
                    .get("what")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                if what != "screen" && what != "accessibility" {
                    write_error(
                        w,
                        400,
                        "what must be screen or accessibility".to_string(),
                        "The request names the macOS permission to ask for.".to_string(),
                        "Send {\"what\": \"screen\"} or {\"what\": \"accessibility\"}.".to_string(),
                    );
                    return;
                }
                let Some(store) = self.computer_store(w) else {
                    return;
                };
                if store.computer_use() == ComputerUse::Off {
                    write_error(
                        w,
                        409,
                        "Computer use is off".to_string(),
                        "Nothing asks macOS about the screen while it is off.".to_string(),
                        "Set Computer use to Ask first, then ask macOS.".to_string(),
                    );
                    return;
                }
                let _one = HELPER.lock().unwrap_or_else(|e| e.into_inner());
                // What asks macOS, and what the owner then switches on, is
                // what this Hive builds, not whatever sits in the folder:
                // on this press of the owner's it is built again and put in
                // place when the installed one is another.
                let asked = hive_computer::ensure_current(&store.home)
                    .map_err(|e| format!("{e:#}"))
                    .and_then(|_| {
                        let mut helper =
                            HelperDesktop::start(&store.home).map_err(|r| r.message)?;
                        let seen = helper
                            .request(&what)
                            .map(|granted| Seen {
                                screen: granted.screen,
                                accessibility: granted.accessibility,
                                apps: helper.apps().unwrap_or_default(),
                            })
                            .map_err(|r| r.message);
                        helper.stop();
                        seen
                    });
                let _ = store.event(
                    hive_store::HUMAN_AGENT,
                    "computer.permission.asked",
                    &what,
                    json!({"what": what, "ok": asked.is_ok()}),
                );
                match asked {
                    Ok(seen) => {
                        remember(&store.home, &seen);
                        write_json(w, 200, status(store, None))
                    }
                    // The card keeps what it shows and says why in a toast.
                    Err(why) => write_error(
                        w,
                        502,
                        "macOS was not asked".to_string(),
                        one_line(&why),
                        "Press Set up, then Ask macOS again.".to_string(),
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
}

/// Starts the helper where the owner opened the feature and it is set up,
/// and remembers what it said. Some(why) when it could not be asked;
/// nothing is started, and None is the answer, while the mode is `off` or
/// the helper is not ready.
fn check(store: &Store) -> Option<String> {
    if !hive_computer::supported()
        || store.computer_use() == ComputerUse::Off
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
            "checked_at": null,
            "apps": [],
            "projects": [],
            "project_names": {},
        });
    }
    let mode = store.computer_use();
    let allow = store.computer_use_allow();
    let mut helper = hive_computer::inspect(&store.home);
    // What was seen counts while the feature is open and the helper is the
    // one that was asked.
    let mut seen = (mode != ComputerUse::Off && helper.state == HelperState::Ready)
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
    let (grants, checked_at, running) = match seen {
        Some((at, s)) => (
            json!({"screen": s.screen, "accessibility": s.accessibility}),
            json!(at),
            s.apps,
        ),
        None => (
            json!({"screen": null, "accessibility": null}),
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

/// Starts the helper, reads its grants and its apps, and ends it. What is
/// started is what this hub builds: a program somebody put in its place,
/// with a record that calls it the right one, is not started and reads
/// `differs` afterwards, so "Granted" on the card is said by Hive's own
/// helper.
fn look(home: &str) -> Result<Seen, String> {
    let mut helper = HelperDesktop::start_verified(home).map_err(|r| r.message)?;
    let seen = helper
        .status()
        .map(|s| Seen {
            screen: s.screen,
            accessibility: s.accessibility,
            apps: helper.apps().unwrap_or_default(),
        })
        .map_err(|r| r.message);
    helper.stop();
    seen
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
            // Off: nothing asks macOS, whatever is asked for.
            (
                "POST",
                "/api/v1/computer/request",
                r#"{"what":"screen"}"#,
                &[YES][..],
                409,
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
