//! Computer use in the console (ADR-048, `docs/design/computer-use.md`
//! section 5): what the Settings card shows, the helper's setup, and the
//! owner's "Ask macOS".
//!
//! `GET  /api/v1/computer`           the mode, the apps per project, the helper, what the last check saw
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

use crate::additions::{addition_method, addition_not_found};
use crate::httpx::{Request, ResponseWriter};
use crate::server::{Handler, read_payload, same_origin_write, write_error, write_json};
use hive_computer::{App, Desktop, Helper, HelperDesktop, HelperState};
use hive_store::{ComputerUse, Store};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Mutex;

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
    let (grants, checked_at, apps) = match seen {
        Some((at, s)) => (
            json!({"screen": s.screen, "accessibility": s.accessibility}),
            json!(at),
            with_allowed(s.apps, allow.values().flatten()),
        ),
        None => (
            json!({"screen": null, "accessibility": null}),
            Value::Null,
            with_allowed(Vec::new(), allow.values().flatten()),
        ),
    };
    let projects: Vec<String> = store
        .projects(true)
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.slug)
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
    })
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

/// The helper's apps plus every allowed app it did not list (not running).
fn with_allowed<'a>(mut apps: Vec<App>, allowed: impl Iterator<Item = &'a String>) -> Vec<App> {
    for id in allowed {
        if !apps.iter().any(|a| a.id.eq_ignore_ascii_case(id)) {
            apps.push(App {
                id: id.clone(),
                name: id.clone(),
                running: false,
                refused: hive_store::never_allowed(id)
                    .unwrap_or_default()
                    .to_string(),
            });
        }
    }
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
        assert_eq!(
            body["apps"],
            json!([
                {"id": "com.apple.Safari", "name": "com.apple.Safari", "running": false, "refused": ""},
                {"id": "com.apple.Notes", "name": "com.apple.Notes", "running": false, "refused": ""},
            ]),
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
        let apps = with_allowed(running, allowed.iter());
        assert_eq!(apps.len(), 2);
        assert_eq!(
            (apps[1].id.as_str(), apps[1].name.as_str(), apps[1].running),
            ("com.apple.Notes", "com.apple.Notes", false)
        );
        assert_eq!(one_line("a\n  b\tc"), "a b c");
        assert_eq!(one_line(&"é".repeat(700)).chars().count(), 601);
    }
}
