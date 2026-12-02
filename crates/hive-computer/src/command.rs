//! `hive computer`: what computer use is set to and whether the helper is
//! there (`status`), and the three things only the owner does from a
//! terminal of their own: build the helper (`setup`), try it on its own
//! window (`check`), take it away (`remove`).

use crate::client::{Check, HelperDesktop};
use crate::desktop::{Consent, Desktop, Refusal, code};
use crate::helper::{Helper, HelperState, inspect, paths, remove, setup, supported};
use anyhow::Result;
use hive_cli::{Command, Context, FlagSet, errorf, register as cli_register, write_json};
use hive_store::{COMPUTER_USE_ALLOW_SETTING, COMPUTER_USE_SETTING, ComputerUse};
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Once;

static REGISTER: Once = Once::new();

const NO_DESKTOP: &str = "there is no desktop session here: the permissions are read, and the check runs, only in a terminal on the Mac's own desktop";
/// What the owner should know before switching the permissions on
/// (`docs/design/computer-use.md`, section 2).
const BEFORE_GRANTING: &str = "macOS gives the two permissions to this helper on this Mac, not to one session. Hive's rules stop an agent's mistakes; they do not stop an agent that sets out to break the helper from its own shell. The permissions stay until you remove Hive Computer Use in System Settings";

const HOW_TO_GRANT: &str = "in the console: Settings, Computer use, Set up (it reads Continue once the helper is built) - macOS shows its question and opens System Settings, Privacy & Security; switch on Hive Computer Use there, and the console sees it by itself";

pub fn register() {
    REGISTER.call_once(|| {
        cli_register(Command {
            name: "computer".into(),
            group: "human".into(),
            summary: "computer use: what it is set to, and the helper program that holds the macOS permissions - build it, try it, remove it".into(),
            usage: "hive computer [status] [--json]   the mode, each project's apps, the helper, the two permissions\n       hive computer setup [--json]     build the helper into HIVE_HOME/computer (the owner, about fifteen seconds)\n       hive computer check [--json]     the helper captures, clicks and types in a window of its own (the owner, after granting)\n       hive computer remove [--json]    remove the helper (the owner); the settings stay, and so do the macOS permissions until you remove them in System Settings\n\nThe permissions are read from the owner's own terminal only; a shell Hive started gets the mode, the apps and the helper's state.".into(),
            aliases: vec![],
            no_store: false,
            read_only: true,
            raw: false,
            run,
            flags: None,
        });
    });
}

/// The two macOS permissions; `None` when no helper was asked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
struct Grants {
    screen: Option<bool>,
    accessibility: Option<bool>,
}

/// What `hive computer status` answers; the names are those of
/// `GET /api/v1/computer`.
#[derive(Debug, Clone, Serialize)]
struct Report {
    supported: bool,
    mode: &'static str,
    allow: BTreeMap<String, Vec<String>>,
    helper: Helper,
    grants: Grants,
    consent: Option<Consent>,
    /// Why the permissions were not read.
    detail: String,
    /// A stored setting that does not count, and why.
    notes: Vec<String>,
}

fn home_of(c: &Context) -> String {
    c.store
        .as_ref()
        .map(|s| s.home.clone())
        .unwrap_or_else(|| c.home.clone())
}

fn run(c: &mut Context, _fs: &FlagSet, args: &[String]) -> Result<()> {
    let sub = args.first().map(String::as_str).unwrap_or("status");
    if args.len() > 1 || !matches!(sub, "status" | "setup" | "check" | "remove") {
        return Err(errorf(
            2,
            "Invalid computer command",
            "Use status, setup, check or remove.",
            "hive help computer",
        )
        .into());
    }
    let home = home_of(c);
    if sub == "status" {
        return status(c, &home);
    }
    owners_own(c, sub)?;
    match sub {
        "setup" => set_up(c, &home),
        "check" => check(c, &home),
        _ => take_away(c, &home),
    }
}

/// `setup`, `check` and `remove` are the owner's: not an agent's, and not
/// from a shell Hive started.
fn owners_own(c: &Context, sub: &str) -> Result<()> {
    let named = !c.agent.is_empty() && !hive_store::human_actor(&c.agent);
    let why = match hive_store::run_marker() {
        Some(marker) => format!(
            "only the owner runs it, from a terminal of their own; this shell was started by Hive ({marker} is set), so it would be an agent's"
        ),
        None if named => {
            "only the owner runs it, from a terminal of their own without HIVE_AGENT".to_string()
        }
        None => return Ok(()),
    };
    Err(errorf(
        2,
        &format!("hive: computer {sub} is the owner's"),
        &why,
        "hive computer status",
    )
    .into())
}

fn report(c: &Context, home: &str) -> Report {
    let mut notes = Vec::new();
    let mut allow = BTreeMap::new();
    let mut mode = ComputerUse::Off;
    if let Some(store) = c.store.as_ref() {
        mode = store.computer_use();
        let stored = store.setting(COMPUTER_USE_SETTING, "off");
        if ComputerUse::parse(&stored) != mode {
            notes.push(format!(
                "{COMPUTER_USE_SETTING} holds `{}`, and the owner was not the last to write it: it counts as off",
                stored.trim()
            ));
        }
        let stored = store.setting(COMPUTER_USE_ALLOW_SETTING, "");
        let listed = hive_store::parse_computer_use_allow(&stored).unwrap_or_default();
        for project in listed.keys() {
            // What the tool is given: the owner's list, never-allowed apps
            // dropped.
            let apps = store.computer_use_apps(project);
            if !apps.is_empty() {
                allow.insert(project.clone(), apps);
            }
        }
        if allow.is_empty() && !stored.trim().is_empty() {
            notes.push(format!(
                "{COMPUTER_USE_ALLOW_SETTING} is set, and the owner was not the last to write it or it no longer reads: it counts as empty"
            ));
        }
    }
    let helper = inspect(home);
    let mut grants = Grants::default();
    let mut consent = None;
    let mut detail = String::new();
    if mode == ComputerUse::Off {
        detail = "computer use is off".to_string();
    } else if helper.state != HelperState::Ready {
        detail = "the helper is not ready".to_string();
    } else if owners_own(c, "status").is_err() {
        // Asking starts the helper, and starting it is the owner's.
        detail = "asked only from the owner's own terminal, or on the console's Settings card"
            .to_string();
    } else {
        // A helper started for the question and stopped after it.
        let answer = start_helper(home).and_then(|mut helper| {
            let status = helper.status();
            helper.stop();
            status
        });
        match answer {
            // The helper reads a grant only where there is a screen.
            Ok(status) if !status.gui => detail = NO_DESKTOP.to_string(),
            Ok(status) => {
                grants = Grants {
                    screen: Some(status.screen),
                    accessibility: Some(status.accessibility),
                };
                consent = status.consent;
            }
            Err(refusal) => detail = refusal.message,
        }
    }
    Report {
        supported: supported(),
        mode: mode.as_str(),
        allow,
        helper,
        grants,
        consent,
        detail,
        notes,
    }
}

/// Starts the helper for the owner's question. What is installed is first
/// compared with what this Hive builds (some fifteen seconds, the helper
/// is compiled for it), so "granted" is said by Hive's own helper and not
/// by a program put in its place: that one is not started.
#[cfg(not(test))]
fn start_helper(home: &str) -> crate::desktop::Reply<HelperDesktop> {
    HelperDesktop::start_verified(home)
}

/// The tests speak to a stand-in in `/bin/sh`, which no build compares to.
#[cfg(test)]
fn start_helper(home: &str) -> crate::desktop::Reply<HelperDesktop> {
    HelperDesktop::start(home)
}

fn granted(grant: Option<bool>) -> &'static str {
    match grant {
        Some(true) => "granted",
        Some(false) => "not granted",
        None => "not checked",
    }
}

fn status(c: &mut Context, home: &str) -> Result<()> {
    let r = report(c, home);
    if c.json {
        return write_json(c.out.as_mut(), &r);
    }
    if c.quiet {
        return Ok(());
    }
    if !r.supported {
        writeln!(
            c.out,
            "computer use needs macOS; this is {}",
            std::env::consts::OS
        )?;
    }
    let how = match r.mode {
        "ask" => "every action waits for your approval",
        "on" => "actions in an allowed app run without a prompt",
        _ => "the tool is not offered",
    };
    writeln!(
        c.out,
        "computer use: {} - {how} ({COMPUTER_USE_SETTING})",
        r.mode
    )?;
    if r.allow.is_empty() {
        writeln!(c.out, "apps: none allowed ({COMPUTER_USE_ALLOW_SETTING})")?;
    } else {
        writeln!(c.out, "apps:")?;
        for (project, apps) in &r.allow {
            writeln!(c.out, "  {project}: {}", apps.join(", "))?;
        }
    }
    for note in &r.notes {
        writeln!(c.out, "  note: {note}")?;
    }
    match r.helper.state {
        HelperState::Ready => writeln!(c.out, "helper: ready - {}", r.helper.path)?,
        state => {
            writeln!(c.out, "helper: {} - {}", state.as_str(), r.helper.detail)?;
            writeln!(c.out, "  where: {}", r.helper.path)?;
            if r.supported && state != HelperState::NoToolchain {
                writeln!(
                    c.out,
                    "  next: hive computer setup (or in the console: Settings, Computer use, Set up)"
                )?;
            }
        }
    }
    let (Some(screen), Some(accessibility)) = (r.grants.screen, r.grants.accessibility) else {
        writeln!(c.out, "permissions: not checked - {}", r.detail)?;
        return Ok(());
    };
    writeln!(
        c.out,
        "permissions: Screen Recording {}, Accessibility {}",
        granted(Some(screen)),
        granted(Some(accessibility))
    )?;
    if !screen || !accessibility {
        writeln!(c.out, "  next: {HOW_TO_GRANT}")?;
    }
    match &r.consent {
        Some(consent) => writeln!(
            c.out,
            "consent: {} ({}) until {}",
            consent.project,
            consent.apps.join(", "),
            consent.until
        )?,
        None => writeln!(
            c.out,
            "consent: none - the helper asks you the first time a session uses the screen"
        )?,
    }
    Ok(())
}

fn set_up(c: &mut Context, home: &str) -> Result<()> {
    if !supported() {
        return Err(errorf(1, "computer use needs macOS", "", "").into());
    }
    if !c.quiet && !c.json {
        writeln!(c.err, "building the helper (about fifteen seconds)...")?;
    }
    let helper = setup(home)?;
    if c.json {
        return write_json(c.out.as_mut(), &helper);
    }
    if c.quiet {
        return Ok(());
    }
    writeln!(c.out, "built and installed {}", helper.path)?;
    writeln!(c.out, "before you grant: {BEFORE_GRANTING}")?;
    writeln!(
        c.out,
        "next: give it Screen Recording and Accessibility - {HOW_TO_GRANT}"
    )?;
    writeln!(
        c.out,
        "then: hive computer check (the helper captures, clicks and types in a window of its own)"
    )?;
    Ok(())
}

fn refused(what: &str, refusal: &Refusal) -> anyhow::Error {
    let fix = match refusal.code.as_str() {
        code::NO_HELPER => "hive computer setup",
        code::NOT_GRANTED_SCREEN | code::NOT_GRANTED_ACCESSIBILITY => HOW_TO_GRANT,
        _ => "hive computer status",
    };
    errorf(1, what, &refusal.message, fix).into()
}

fn check(c: &mut Context, home: &str) -> Result<()> {
    let mut helper =
        start_helper(home).map_err(|r| refused("the helper could not be started", &r))?;
    let status = helper
        .status()
        .map_err(|r| refused("the helper did not say what it is granted", &r))?;
    if !status.gui || status.locked {
        helper.stop();
        let what = if status.gui {
            "the screen is locked: unlock it, then run `hive computer check` again"
        } else {
            NO_DESKTOP
        };
        return Err(errorf(1, "the check needs the screen", what, "").into());
    }
    let missing: Vec<&str> = [
        (status.screen, "Screen Recording"),
        (status.accessibility, "Accessibility"),
    ]
    .into_iter()
    .filter_map(|(granted, name)| (!granted).then_some(name))
    .collect();
    if !missing.is_empty() {
        helper.stop();
        return Err(errorf(
            1,
            &format!(
                "Hive Computer Use is not granted {}",
                missing.join(" or ")
            ),
            "the check captures, clicks and types in the helper's own window, and macOS allows that only with both",
            &format!("{HOW_TO_GRANT}; then run `hive computer check` again"),
        )
        .into());
    }
    let result = helper.check();
    helper.stop();
    let result: Check = result.map_err(|r| refused("the check could not run", &r))?;
    let parts = [
        ("capture", result.capture),
        ("click", result.click),
        ("type", result.r#type),
        ("key", result.key),
    ];
    let failed: Vec<&str> = parts
        .iter()
        .filter_map(|(name, ok)| (!ok).then_some(*name))
        .collect();
    if c.json {
        write_json(c.out.as_mut(), &result)?;
    } else if !c.quiet {
        for (name, ok) in parts {
            writeln!(c.out, "{name:<8}{}", if ok { "ok" } else { "failed" })?;
        }
        if !result.detail.trim().is_empty() {
            writeln!(c.out, "{}", result.detail.trim())?;
        }
    }
    if failed.is_empty() {
        return Ok(());
    }
    Err(errorf(
        1,
        &format!("the check did not pass: {}", failed.join(", ")),
        result.detail.trim(),
        "hive computer status",
    )
    .into())
}

fn take_away(c: &mut Context, home: &str) -> Result<()> {
    let root = paths(home).root.display().to_string();
    let removed = remove(home)?;
    if c.json {
        return write_json(
            c.out.as_mut(),
            &serde_json::json!({"removed": removed, "path": root}),
        );
    }
    if c.quiet {
        return Ok(());
    }
    if removed {
        writeln!(c.out, "removed {root}")?;
    } else {
        writeln!(c.out, "nothing to remove: there is no helper under {root}")?;
    }
    writeln!(
        c.out,
        "Hive Computer Use keeps Screen Recording and Accessibility until you remove it from both in System Settings, Privacy & Security (select it, then the minus button): the same helper built again would hold them at once. The settings {COMPUTER_USE_SETTING} and {COMPUTER_USE_ALLOW_SETTING} stay as they are."
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hive_cli::Buffer;
    use hive_store::{Options, Store};
    use hive_testutil::{env_lock, setenv};
    use std::fs;
    use std::path::Path;

    fn context(home: &Path, json: bool) -> (Context, Buffer) {
        let home = home.display().to_string();
        let store = Store::open(Options {
            home: home.clone(),
            create: true,
            now: "2026-11-30T10:00:00Z".into(),
            ..Options::default()
        })
        .unwrap();
        let out = Buffer::new();
        let c = Context {
            store: Some(store),
            home,
            out: Box::new(out.clone()),
            err: Box::new(Buffer::new()),
            json,
            quiet: false,
            color: false,
            agent: String::new(),
            project: String::new(),
            session: String::new(),
            now: "2026-11-30T10:00:00Z".into(),
            args: Vec::new(),
        };
        (c, out)
    }

    /// The environment of the owner's own terminal, while the value lives.
    fn owners_terminal() -> impl Sized {
        let lock = env_lock();
        let cleared: Vec<_> = hive_store::RUN_MARKERS
            .iter()
            .map(|marker| setenv(marker, ""))
            .collect();
        (cleared, lock)
    }

    fn go(c: &mut Context, args: &[&str]) -> Result<()> {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        run(c, &FlagSet::new("computer"), &args)
    }

    /// The exit code and the words of a refused command.
    fn refusal(result: Result<()>) -> (i32, String) {
        let err = result.expect_err("the command went through");
        let code = err.downcast_ref::<hive_cli::Error>().map(|e| e.code);
        (code.expect("not a command error"), err.to_string())
    }

    #[test]
    fn status_with_the_mode_off_names_the_mode_and_the_helper() {
        let _owner = owners_terminal();
        let dir = tempfile::tempdir().unwrap();
        let (mut c, out) = context(dir.path(), false);
        let state = inspect(&home_of(&c)).state;
        go(&mut c, &[]).unwrap();
        let text = out.string();
        assert!(text.contains("computer use: off"), "{text}");
        assert!(text.contains("apps: none allowed"), "{text}");
        assert!(
            text.contains(&format!("helper: {}", state.as_str())),
            "{text}"
        );
        assert!(
            text.contains("permissions: not checked - computer use is off"),
            "{text}"
        );
        assert_eq!(text.contains("needs macOS"), !supported(), "{text}");

        let (mut c, out) = context(dir.path(), true);
        go(&mut c, &["status"]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
        assert_eq!(v["supported"], supported());
        assert_eq!(v["mode"], "off");
        assert_eq!(v["helper"]["state"], state.as_str());
        assert!(v["grants"]["screen"].is_null() && v["grants"]["accessibility"].is_null());
        assert!(v["consent"].is_null());
        assert!(!dir.path().join("computer").exists(), "status wrote a file");
    }

    #[test]
    fn setup_check_and_remove_are_the_owners_and_status_is_open() {
        let _owner = owners_terminal();
        let dir = tempfile::tempdir().unwrap();
        let (mut c, out) = context(dir.path(), false);
        {
            let _session = setenv("HIVE_CONVERSATION", "chat-20261130T000000-abcdef");
            for sub in ["setup", "check", "remove"] {
                let (code, words) = refusal(go(&mut c, &[sub]));
                assert_eq!(code, 2, "{sub}");
                assert!(
                    words.contains(&format!("computer {sub} is the owner's")),
                    "{words}"
                );
                assert!(words.contains("HIVE_CONVERSATION"), "{words}");
            }
            go(&mut c, &["status"]).unwrap();
            assert!(out.string().contains("computer use: off"));
        }
        // An agent by name, in a shell with no marker left.
        c.agent = "aurora".into();
        for sub in ["setup", "check", "remove"] {
            let (code, words) = refusal(go(&mut c, &[sub]));
            assert_eq!(code, 2, "{sub}");
            assert!(words.contains("HIVE_AGENT"), "{words}");
        }
        go(&mut c, &["status"]).unwrap();
        assert!(
            !dir.path().join("computer").exists(),
            "a refused command wrote a file"
        );

        c.agent = String::new();
        for args in [&["grant"][..], &["status", "now"], &["setup", "again"]] {
            assert_eq!(refusal(go(&mut c, args)).0, 2, "{args:?}");
        }
    }

    #[test]
    fn remove_takes_the_folder_and_says_what_stays() {
        let _owner = owners_terminal();
        let dir = tempfile::tempdir().unwrap();
        let (mut c, out) = context(dir.path(), false);
        // The store names its home by its real path.
        let root = paths(&home_of(&c)).root;
        fs::create_dir_all(root.join("Hive Computer Use.app")).unwrap();
        go(&mut c, &["remove"]).unwrap();
        let text = out.string();
        assert!(
            text.contains(&format!("removed {}", root.display())),
            "{text}"
        );
        assert!(
            text.contains("keeps Screen Recording and Accessibility until you remove it")
                && text.contains("System Settings"),
            "{text}"
        );
        assert!(!root.exists());
        out.clear();
        go(&mut c, &["remove"]).unwrap();
        assert!(
            out.string().contains("nothing to remove"),
            "{}",
            out.string()
        );

        let (mut c, out) = context(dir.path(), true);
        go(&mut c, &["remove"]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
        assert_eq!(v["removed"], false);
    }

    /// A helper in `/bin/sh` that `inspect` calls ready: it notes that it
    /// was started and what it was sent, and answers `hello`, `status`
    /// (with these grants, and a desktop or none) and `check` (with typing
    /// as `typed`).
    #[cfg(target_os = "macos")]
    fn install_fake(home: &str, screen: bool, accessibility: bool, typed: bool) {
        install_fake_on(home, screen, accessibility, typed, true);
    }

    #[cfg(target_os = "macos")]
    fn install_fake_on(home: &str, screen: bool, accessibility: bool, typed: bool, gui: bool) {
        use std::os::unix::fs::PermissionsExt;
        let script = format!(
            r##"#!/bin/sh
echo $$ > started
while IFS= read -r line; do
  printf '%s\n' "$line" >> requests.log
  id=${{line#*\"id\":}}; id=${{id%%[,\}}]*}}
  op=${{line#*\"op\":\"}}; op=${{op%%\"*}}
  case "$op" in
    hello) printf '{{"id":%s,"ok":true,"protocol":1,"version":"t","pid":%s,"self_responsible":true,"macos":"15","parent":"hive"}}\n' "$id" "$$" ;;
    status) printf '{{"id":%s,"ok":true,"screen":{screen},"accessibility":{accessibility},"gui":{gui},"locked":false,"secure_input":false,"consent":null}}\n' "$id" ;;
    check) printf '{{"id":%s,"ok":true,"capture":true,"click":true,"type":{typed},"key":true,"detail":"the field held 3 of 5 letters"}}\n' "$id" ;;
    stop) exit 0 ;;
  esac
done
"##
        );
        let paths = paths(home);
        fs::create_dir_all(paths.binary.parent().unwrap()).unwrap();
        fs::write(&paths.binary, &script).unwrap();
        fs::set_permissions(&paths.binary, fs::Permissions::from_mode(0o755)).unwrap();
        let built = serde_json::json!({
            "source": crate::helper::source_hash(),
            "sha256": crate::desktop::sha256_hex(script.as_bytes()),
            "built_at": "2026-11-30T10:00:00Z",
            "toolchain": "test",
        });
        fs::write(&paths.built, built.to_string()).unwrap();
        assert_eq!(inspect(home).state, HelperState::Ready);
    }

    #[cfg(target_os = "macos")]
    fn started_pid(home: &str) -> Option<i32> {
        let text = fs::read_to_string(paths(home).root.join("started")).ok()?;
        text.trim().parse().ok()
    }

    #[cfg(target_os = "macos")]
    fn asked(home: &str) -> String {
        fs::read_to_string(paths(home).root.join("requests.log")).unwrap_or_default()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn status_asks_a_helper_only_when_the_owner_turned_computer_use_on() {
        let _owner = owners_terminal();
        let dir = tempfile::tempdir().unwrap();
        let (mut c, out) = context(dir.path(), false);
        let home = home_of(&c);
        install_fake(&home, true, false, true);
        go(&mut c, &["status"]).unwrap();
        assert!(out.string().contains("helper: ready"), "{}", out.string());
        assert_eq!(started_pid(&home), None, "off, and a helper was started");

        // An agent's write counts as off, and status says so.
        let store = c.store.as_ref().unwrap();
        store
            .set_setting("aurora", COMPUTER_USE_SETTING, "on")
            .unwrap();
        out.clear();
        go(&mut c, &["status"]).unwrap();
        let text = out.string();
        assert!(text.contains("computer use: off"), "{text}");
        assert!(
            text.contains("holds `on`") && text.contains("counts as off"),
            "{text}"
        );
        assert_eq!(started_pid(&home), None, "an agent's `on` started a helper");

        let store = c.store.as_ref().unwrap();
        let owner = hive_store::HUMAN_AGENT;
        store
            .set_setting(owner, COMPUTER_USE_SETTING, "ask")
            .unwrap();
        store
            .set_setting(
                owner,
                COMPUTER_USE_ALLOW_SETTING,
                "demo=com.apple.Notes|com.apple.Safari",
            )
            .unwrap();
        out.clear();
        go(&mut c, &["status"]).unwrap();
        let text = out.string();
        assert!(text.contains("computer use: ask"), "{text}");
        assert!(
            text.contains("demo: com.apple.Notes, com.apple.Safari"),
            "{text}"
        );
        assert!(
            text.contains("permissions: Screen Recording granted, Accessibility not granted"),
            "{text}"
        );
        assert!(text.contains("Computer use, Set up"), "{text}");
        assert!(text.contains("consent: none"), "{text}");
        let pid = started_pid(&home).expect("no helper was asked");
        // SAFETY: signal 0 sends nothing; it only asks whether the pid is.
        assert!(
            unsafe { libc::kill(pid, 0) } != 0,
            "the helper was left running"
        );
        assert!(asked(&home).contains("\"op\":\"status\""));

        // From a shell Hive started, status says the mode, the apps and
        // the helper's state, and starts nothing: reading the permissions
        // starts the helper, and that is the owner's.
        fs::remove_file(paths(&home).root.join("started")).unwrap();
        {
            let _session = setenv("HIVE_CONVERSATION", "chat-20261130T000000-abcdef");
            out.clear();
            go(&mut c, &["status"]).unwrap();
            let text = out.string();
            assert!(text.contains("computer use: ask"), "{text}");
            assert!(text.contains("helper: ready"), "{text}");
            assert!(
                text.contains("not checked") && text.contains("the owner's own terminal"),
                "{text}"
            );
            assert_eq!(
                started_pid(&home),
                None,
                "an agent's shell started the helper"
            );
        }

        let (mut c, out) = context(dir.path(), true);
        go(&mut c, &["status"]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
        assert_eq!(v["mode"], "ask");
        assert_eq!(v["allow"]["demo"][1], "com.apple.Safari");
        assert_eq!(v["grants"]["screen"], true);
        assert_eq!(v["grants"]["accessibility"], false);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn check_wants_both_permissions_and_every_part() {
        let _owner = owners_terminal();
        let dir = tempfile::tempdir().unwrap();
        let (mut c, out) = context(dir.path(), false);
        let home = home_of(&c);

        let (code, words) = refusal(go(&mut c, &["check"]));
        assert_eq!(code, 1);
        assert!(words.contains("hive computer setup"), "no helper: {words}");

        // Over ssh the helper reads no grant; that is not "not granted".
        install_fake_on(&home, false, false, true, false);
        let (code, words) = refusal(go(&mut c, &["check"]));
        assert_eq!(code, 1);
        assert!(words.contains("no desktop session"), "{words}");
        assert!(!words.contains("not granted"), "{words}");

        install_fake(&home, true, false, true);
        let (code, words) = refusal(go(&mut c, &["check"]));
        assert_eq!(code, 1);
        assert!(words.contains("is not granted Accessibility"), "{words}");
        assert!(!words.contains("Screen Recording or"), "{words}");
        assert!(words.contains("Computer use, Set up"), "{words}");
        assert!(
            !asked(&home).contains("\"op\":\"check\""),
            "the check ran without the grant"
        );
        assert_eq!(out.string(), "");

        install_fake(&home, true, true, true);
        go(&mut c, &["check"]).unwrap();
        let text = out.string();
        for part in ["capture ok", "click   ok", "type    ok", "key     ok"] {
            assert!(text.contains(part), "{part}: {text}");
        }

        install_fake(&home, true, true, false);
        out.clear();
        let (code, words) = refusal(go(&mut c, &["check"]));
        assert_eq!(code, 1);
        assert!(words.contains("did not pass: type"), "{words}");
        assert!(out.string().contains("type    failed"), "{}", out.string());
        assert!(out.string().contains("3 of 5 letters"), "{}", out.string());
        let pid = started_pid(&home).unwrap();
        // SAFETY: as above.
        assert!(
            unsafe { libc::kill(pid, 0) } != 0,
            "the helper was left running"
        );
    }
}
