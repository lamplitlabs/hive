//! What Hive does about macOS's own list of permissions. Each is a press of
//! the owner's on the Computer use card, never something a session does:
//!
//! - [`clear_stale_once`] removes macOS's entry for the helper, so that
//!   macOS asks afresh. macOS keeps one entry per bundle id and ties it to the
//!   code of the helper that first asked. The helper is signed ad hoc, so a
//!   helper built from changed sources, or by a new compiler, is another
//!   program under the same id: the old entry never matches it, macOS shows
//!   no new question, and the switch the owner turns on in System Settings
//!   is the old program's. `tccutil reset` takes that entry away. It only
//!   ever removes, only for the helper's id, and grants nothing. It is done
//!   once for each build of the helper (`<home>/computer/cleared.json`).
//! - [`open_pane`] opens the pane of System Settings a permission is
//!   switched in.
//! - [`caller_as_installed`] reads what macOS grants the program
//!   responsible for this process (`hive` itself, as launchd or Hive.app runs it). A `hive` that
//!   holds a permission hands it to every agent's shell, around every rule
//!   the helper enforces, so the card says so.
//!
//! `docs/design/computer-use.md`, sections 1 and 3.4.

use crate::desktop::HELPER_BUNDLE_ID;
use crate::helper::{HelperState, Paths, inspect, paths, run_tool, supported, tool};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

const NEEDS_MACOS: &str = "computer use needs macOS";
const TCCUTIL_LIMIT: Duration = Duration::from_secs(20);
const OPEN_LIMIT: Duration = Duration::from_secs(20);
const CALLER_LIMIT: Duration = Duration::from_secs(10);

/// One of the two macOS permissions the helper needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    /// Screen Recording: to see.
    Screen,
    /// Accessibility: to click and type.
    Accessibility,
}

impl Permission {
    /// `screen` or `accessibility`, as the helper's protocol and the
    /// console's routes name them.
    pub fn parse(what: &str) -> Option<Self> {
        match what {
            "screen" => Some(Self::Screen),
            "accessibility" => Some(Self::Accessibility),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Screen => "screen",
            Self::Accessibility => "accessibility",
        }
    }

    /// macOS's names for what the helper asks for under this permission,
    /// the one that decides first: clicking and typing is Accessibility,
    /// and the helper also asks to post events where that alone is not
    /// enough (`Permission.swift`).
    fn services(self) -> &'static [&'static str] {
        match self {
            Self::Screen => &["ScreenCapture"],
            Self::Accessibility => &["Accessibility", "PostEvent"],
        }
    }

    /// The pane of System Settings, Privacy & Security, it is switched in:
    /// the address the helper itself opens.
    pub fn pane(self) -> &'static str {
        match self {
            Self::Screen => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            }
            Self::Accessibility => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
        }
    }
}

/// The programs of macOS this module runs. A caller under test names
/// stand-ins, so no test touches the real list of permissions or opens
/// System Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tools {
    pub tccutil: PathBuf,
    pub open: PathBuf,
    /// LaunchServices' own tool. `tccutil` finds an app by its id through
    /// LaunchServices, which has not always seen a helper that was only
    /// ever started from a pipe.
    pub lsregister: PathBuf,
}

impl Tools {
    /// macOS's own, by their fixed paths.
    pub fn system() -> Self {
        Self {
            tccutil: PathBuf::from("/usr/bin/tccutil"),
            open: PathBuf::from("/usr/bin/open"),
            lsregister: PathBuf::from(
                "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister",
            ),
        }
    }
}

/// Whether macOS's entry for the helper was taken away.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Cleared {
    pub ok: bool,
    /// Why not, in one line; empty when `ok`.
    pub why: String,
}

impl Cleared {
    fn done() -> Self {
        Self {
            ok: true,
            why: String::new(),
        }
    }

    fn failed(why: impl Into<String>) -> Self {
        Self {
            ok: false,
            why: why.into(),
        }
    }
}

/// What was cleared for the helper that is installed:
/// `<home>/computer/cleared.json`. Any program of the owner's can write it,
/// so it is a note to this code and no boundary: without it an entry is
/// cleared once more, with a forged one the owner is told the minus button.
#[derive(Debug, Default, Serialize, Deserialize)]
struct ClearedRecord {
    /// SHA-256 of the helper's program the entries were cleared for.
    #[serde(default)]
    program: String,
    /// `screen`, `accessibility`.
    #[serde(default)]
    cleared: Vec<String>,
}

const CLEARED_FILE: &str = "cleared.json";

/// Removes macOS's entry for the helper under `what`, so that the next
/// request makes macOS ask and the owner's switch goes to the helper that is
/// installed under `home` now. Once for each build of the helper.
///
/// Once is enough: after it, the entry macOS makes is the installed
/// helper's own and the owner's switch works. And a second time could undo
/// what the owner has just done: the helper reads Accessibility as held
/// only when macOS also lets it post events, which it asks for at the next
/// press when Accessibility alone was not enough, and clearing then would
/// take the switch the owner turned on away again, press after press.
///
/// Call it only when the helper does not hold the permission: it would take
/// a permission that works away too. A failure is told and is no reason not
/// to ask: without an old entry there was nothing to clear.
pub fn clear_stale_once(tools: &Tools, what: Permission, home: &str) -> Cleared {
    if !supported() {
        return Cleared::failed(NEEDS_MACOS);
    }
    clear_once_with(tools, what, &paths(home))
}

fn clear_once_with(tools: &Tools, what: Permission, paths: &Paths) -> Cleared {
    let Ok(program) = std::fs::read(&paths.binary) else {
        return Cleared::failed("the helper's program cannot be read");
    };
    let program = crate::desktop::sha256_hex(&program);
    let file = paths.root.join(CLEARED_FILE);
    let mut record = std::fs::read(&file)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ClearedRecord>(&bytes).ok())
        .filter(|record| record.program == program)
        .unwrap_or_else(|| ClearedRecord {
            program,
            cleared: Vec::new(),
        });
    if record.cleared.iter().any(|done| done == what.as_str()) {
        return Cleared::done();
    }
    let cleared = clear_with(tools, what, &paths.app);
    if cleared.ok {
        record.cleared.push(what.as_str().to_string());
        // Not written: the entry is cleared once more at the next press.
        if let Ok(text) = serde_json::to_string_pretty(&record) {
            let partial = paths.root.join(format!("{CLEARED_FILE}.part"));
            if std::fs::write(&partial, text + "\n").is_ok() {
                let _ = std::fs::rename(&partial, &file);
            }
        }
    }
    cleared
}

fn clear_with(tools: &Tools, what: Permission, app: &Path) -> Cleared {
    for (n, service) in what.services().iter().enumerate() {
        let mut reset = reset_once(tools, service);
        if matches!(reset, Reset::UnknownApp(_)) {
            register(tools, app);
            reset = reset_once(tools, service);
        }
        match reset {
            Reset::Done => {}
            // The first service is the entry that stands in the way. The
            // rest is what the helper may also have asked for; a macOS
            // that does not know the name has no such entry.
            Reset::UnknownApp(why) | Reset::Failed(why) if n == 0 => {
                return Cleared::failed(why);
            }
            _ => {}
        }
    }
    Cleared::done()
}

enum Reset {
    Done,
    /// LaunchServices knows no app by the helper's id.
    UnknownApp(String),
    Failed(String),
}

/// `tccutil reset SERVICE <the helper's id>`: the id is this crate's
/// constant and nothing a caller wrote.
fn reset_once(tools: &Tools, service: &str) -> Reset {
    let mut cmd = tool(&tools.tccutil);
    cmd.args(["reset", service, HELPER_BUNDLE_ID]);
    let ran = match run_tool(cmd, "tccutil", TCCUTIL_LIMIT) {
        Ok(ran) => ran,
        Err(e) => return Reset::Failed(one_line(&format!("{e:#}"))),
    };
    let said = one_line(&ran.output);
    // By its words, not its exit code: it exits 0 for a service it could
    // not reset too.
    if ran.output.contains("Successfully reset") && !ran.output.contains("Failed to reset") {
        return Reset::Done;
    }
    if ran.output.contains("No such bundle identifier") {
        return Reset::UnknownApp(said);
    }
    Reset::Failed(if said.is_empty() {
        "tccutil said nothing".to_string()
    } else {
        said
    })
}

/// Shows LaunchServices the installed helper. What it answers does not
/// matter: the `tccutil` after it says whether the app is known now.
fn register(tools: &Tools, app: &Path) {
    let mut cmd = tool(&tools.lsregister);
    cmd.arg("-f").arg(app);
    let _ = run_tool(cmd, "lsregister", TCCUTIL_LIMIT);
}

/// Opens the pane of System Settings where `what` is switched. macOS asks
/// nothing for it.
pub fn open_pane(tools: &Tools, what: Permission) -> Result<()> {
    if !supported() {
        bail!(NEEDS_MACOS);
    }
    open_with(tools, what)
}

fn open_with(tools: &Tools, what: Permission) -> Result<()> {
    let mut cmd = tool(&tools.open);
    cmd.arg(what.pane());
    let ran = run_tool(cmd, "open", OPEN_LIMIT)?;
    if !ran.ok {
        bail!(
            "System Settings could not be opened: {}",
            one_line(&ran.output)
        );
    }
    Ok(())
}

/// What macOS grants the program it holds responsible for this process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Caller {
    /// That program's path.
    pub program: String,
    /// What the owner knows it as: an app's name, or the program's file
    /// name (`hive`).
    pub name: String,
    pub screen: bool,
    pub accessibility: bool,
}

/// What macOS grants the program responsible for this process: `hive`
/// itself when launchd or Hive.app started it, a terminal when the owner
/// started it there. None when it cannot be told: no helper, no desktop
/// session, a helper that answers for itself.
///
/// The installed helper is asked as it is installed (its `caller` mode,
/// which asks macOS nothing and shows nothing). Call it for a helper that
/// was found to be, file for file, what this Hive builds
/// ([`crate::helper::verified`]): another program in its place could say
/// anything.
pub fn caller_as_installed(home: &str) -> Option<Caller> {
    if inspect(home).state != HelperState::Ready {
        return None;
    }
    let mut cmd = tool(&paths(home).binary);
    cmd.arg("caller");
    let ran = run_tool(cmd, "the helper", CALLER_LIMIT).ok()?;
    if !ran.ok {
        return None;
    }
    parse_caller(&ran.output)
}

fn parse_caller(output: &str) -> Option<Caller> {
    #[derive(Deserialize)]
    struct Line {
        #[serde(default)]
        responsible: String,
        screen: Option<bool>,
        accessibility: Option<bool>,
    }
    let line = output.lines().rev().find(|l| !l.trim().is_empty())?;
    let line: Line = serde_json::from_str(line.trim()).ok()?;
    let program = one_line(&line.responsible);
    if program.is_empty() {
        return None;
    }
    Some(Caller {
        name: program_name(&program),
        program,
        screen: line.screen?,
        accessibility: line.accessibility?,
    })
}

/// An app's name for a program inside one (`Terminal` for
/// `/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal`),
/// else the program's file name.
pub fn program_name(program: &str) -> String {
    let path = Path::new(program);
    let app = path.ancestors().find(|p| {
        p.extension().is_some_and(|e| e == "app")
            && path
                .strip_prefix(p)
                .is_ok_and(|rest| rest.starts_with("Contents/MacOS"))
    });
    app.and_then(Path::file_stem)
        .or_else(|| path.file_name())
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| program.to_string())
}

/// A tool's words as one line of at most 300 characters.
fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_permission_has_one_name_and_one_pane() {
        assert_eq!(Permission::parse("screen"), Some(Permission::Screen));
        assert_eq!(
            Permission::parse("accessibility"),
            Some(Permission::Accessibility)
        );
        for other in ["", "Screen", "camera", "screen ", "all"] {
            assert_eq!(Permission::parse(other), None, "{other:?}");
        }
        for what in [Permission::Screen, Permission::Accessibility] {
            assert_eq!(Permission::parse(what.as_str()), Some(what));
            assert!(
                what.pane().starts_with(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_"
                ),
                "{}",
                what.pane()
            );
        }
        assert_ne!(Permission::Screen.pane(), Permission::Accessibility.pane());
        // The helper opens the same two addresses (Permission.swift).
        let swift = crate::helper::SOURCES
            .iter()
            .find(|(name, _)| *name == "Permission.swift")
            .map(|(_, text)| *text)
            .expect("Permission.swift");
        for what in [Permission::Screen, Permission::Accessibility] {
            assert!(swift.contains(what.pane()), "{}", what.pane());
        }
    }

    #[test]
    fn the_real_tools_are_macoss_own_by_their_full_paths() {
        let tools = Tools::system();
        assert_eq!(tools.tccutil, Path::new("/usr/bin/tccutil"));
        assert_eq!(tools.open, Path::new("/usr/bin/open"));
        assert!(tools.lsregister.starts_with("/System/Library/Frameworks"));
        assert!(tools.lsregister.ends_with("lsregister"));
    }

    #[test]
    fn a_program_is_named_as_the_owner_knows_it() {
        for (program, name) in [
            ("/Users/work/.hive/bin/hive", "hive"),
            (
                "/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal",
                "Terminal",
            ),
            (
                "/Applications/Visual Studio Code.app/Contents/MacOS/Electron",
                "Visual Studio Code",
            ),
            // An app folder on the way that the program is not the app of.
            ("/Users/work/Old.app/bin/tool", "tool"),
            ("hive", "hive"),
        ] {
            assert_eq!(program_name(program), name, "{program}");
        }
    }

    #[test]
    fn what_the_helper_says_of_the_caller_is_read_whole_or_not_at_all() {
        let holds = parse_caller(
            "{\"accessibility\":false,\"responsible\":\"/Users/work/.hive/bin/hive\",\"screen\":true}\n",
        )
        .expect("a full line");
        assert_eq!(
            holds,
            Caller {
                program: "/Users/work/.hive/bin/hive".into(),
                name: "hive".into(),
                screen: true,
                accessibility: false,
            }
        );
        for said in [
            "",
            "\n\n",
            "not json",
            // No desktop session, or the helper answers for itself.
            "{\"responsible\":\"/Users/work/.hive/bin/hive\"}",
            "{\"responsible\":\"\"}",
            "{\"responsible\":\"\",\"screen\":true,\"accessibility\":true}",
            // Half an answer is no answer.
            "{\"responsible\":\"/x/hive\",\"screen\":true}",
            "{\"responsible\":\"/x/hive\",\"screen\":\"yes\",\"accessibility\":true}",
        ] {
            assert_eq!(parse_caller(said), None, "{said:?}");
        }
        // The last line that says something counts.
        assert!(
            parse_caller(
                "noise\n{\"responsible\":\"/x/hive\",\"screen\":false,\"accessibility\":false}\n\n"
            )
            .is_some()
        );
    }

    #[cfg(unix)]
    mod with_stand_ins {
        use super::super::*;
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        /// Stand-ins for the three tools in a folder of their own. Each
        /// writes its name and arguments to `calls.log`; `tccutil` answers
        /// as the script in `tccutil.sh` says.
        struct Fake {
            dir: tempfile::TempDir,
        }

        impl Fake {
            fn new(tccutil: &str) -> Self {
                let dir = tempfile::tempdir().unwrap();
                let fake = Self { dir };
                fake.write("tccutil", tccutil);
                fake.write("open", "exit 0");
                fake.write("lsregister", ": > \"$here/registered\"; exit 0");
                fake
            }

            fn write(&self, name: &str, body: &str) {
                let path = self.dir.path().join(name);
                let script = format!(
                    "#!/bin/sh\nhere=$(dirname \"$0\")\necho \"{name} $*\" >> \"$here/calls.log\"\n{body}\n"
                );
                fs::write(&path, script).unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            }

            fn tools(&self) -> Tools {
                Tools {
                    tccutil: self.dir.path().join("tccutil"),
                    open: self.dir.path().join("open"),
                    lsregister: self.dir.path().join("lsregister"),
                }
            }

            fn calls(&self) -> Vec<String> {
                fs::read_to_string(self.dir.path().join("calls.log"))
                    .unwrap_or_default()
                    .lines()
                    .map(str::to_string)
                    .collect()
            }
        }

        const OK: &str = "echo \"Successfully reset $2 approval status for $3\"; exit 0";
        const APP: &str = "/h/computer/Hive Computer Use.app";

        #[test]
        fn screen_recording_is_cleared_for_the_helper_and_nothing_else() {
            let fake = Fake::new(OK);
            let cleared = clear_with(&fake.tools(), Permission::Screen, Path::new(APP));
            assert_eq!(cleared, Cleared::done());
            assert_eq!(
                fake.calls(),
                ["tccutil reset ScreenCapture dev.hivefleet.hive.computer-use"],
                "one entry, the helper's: never `reset All`, never another id"
            );
        }

        #[test]
        fn accessibility_clears_what_clicking_and_typing_asks_for() {
            let fake = Fake::new(OK);
            let cleared = clear_with(&fake.tools(), Permission::Accessibility, Path::new(APP));
            assert_eq!(cleared, Cleared::done());
            assert_eq!(
                fake.calls(),
                [
                    "tccutil reset Accessibility dev.hivefleet.hive.computer-use",
                    "tccutil reset PostEvent dev.hivefleet.hive.computer-use",
                ]
            );
        }

        #[test]
        fn an_app_launchservices_has_not_seen_is_shown_to_it_and_tried_again() {
            // As macOS answers: 64 until the app is registered.
            let fake = Fake::new(
                "if [ -e \"$here/registered\" ]; then echo \"Successfully reset $2 approval status for $3\"; exit 0; fi\n\
                 echo \"tccutil: No such bundle identifier \\\"$3\\\": The operation couldn't be completed. (OSStatus error -10814.)\" >&2; exit 64",
            );
            let cleared = clear_with(&fake.tools(), Permission::Screen, Path::new(APP));
            assert_eq!(cleared, Cleared::done());
            assert_eq!(
                fake.calls(),
                [
                    "tccutil reset ScreenCapture dev.hivefleet.hive.computer-use",
                    "lsregister -f /h/computer/Hive Computer Use.app",
                    "tccutil reset ScreenCapture dev.hivefleet.hive.computer-use",
                ]
            );
        }

        #[test]
        fn an_entry_that_could_not_be_cleared_is_told_in_one_line() {
            let fake = Fake::new(
                "echo \"tccutil: No such bundle identifier \\\"$3\\\":\nThe operation couldn't be completed.\" >&2; exit 64",
            );
            let cleared = clear_with(&fake.tools(), Permission::Screen, Path::new(APP));
            assert!(!cleared.ok);
            assert!(
                cleared.why.contains("No such bundle identifier") && !cleared.why.contains('\n'),
                "{}",
                cleared.why
            );
            assert_eq!(fake.calls().len(), 3, "tried, registered, tried once more");

            // macOS's words for a service it could not reset; exit 0.
            let fake =
                Fake::new("echo \"tccutil: Failed to reset $2 approval status for $3\"; exit 0");
            let cleared = clear_with(&fake.tools(), Permission::Screen, Path::new(APP));
            assert!(!cleared.ok);
            assert!(cleared.why.contains("Failed to reset"), "{}", cleared.why);
            assert_eq!(fake.calls().len(), 1, "nothing to register for that");

            let fake = Fake::new("exit 1");
            let cleared = clear_with(&fake.tools(), Permission::Screen, Path::new(APP));
            assert_eq!(cleared, Cleared::failed("tccutil said nothing"));

            // It goes by tccutil's words: a reset that it says worked is
            // done whatever it exits with.
            let fake = Fake::new("echo \"Successfully reset $2 approval status for $3\"; exit 3");
            let cleared = clear_with(&fake.tools(), Permission::Screen, Path::new(APP));
            assert_eq!(cleared, Cleared::done());
        }

        #[test]
        fn only_the_entry_that_decides_must_be_cleared() {
            // PostEvent under a macOS that does not know the name.
            let fake = Fake::new(
                "if [ \"$2\" = PostEvent ]; then echo \"tccutil: Failed to reset $2 approval status for $3\"; exit 0; fi\n\
                 echo \"Successfully reset $2 approval status for $3\"; exit 0",
            );
            let cleared = clear_with(&fake.tools(), Permission::Accessibility, Path::new(APP));
            assert_eq!(cleared, Cleared::done());

            // Accessibility itself not cleared: said, and PostEvent is not tried.
            let fake = Fake::new(
                "if [ \"$2\" = Accessibility ]; then echo \"tccutil: Failed to reset $2 approval status for $3\"; exit 0; fi\n\
                 echo \"Successfully reset $2 approval status for $3\"; exit 0",
            );
            let cleared = clear_with(&fake.tools(), Permission::Accessibility, Path::new(APP));
            assert!(!cleared.ok, "{cleared:?}");
            assert_eq!(fake.calls().len(), 1);
        }

        /// A Hive home with a program in the helper's place.
        fn home_with(program: &[u8]) -> (tempfile::TempDir, Paths) {
            let dir = tempfile::tempdir().unwrap();
            let paths = paths(&dir.path().display().to_string());
            fs::create_dir_all(paths.binary.parent().unwrap()).unwrap();
            fs::write(&paths.binary, program).unwrap();
            (dir, paths)
        }

        #[test]
        fn an_entry_is_cleared_once_for_a_build_of_the_helper() {
            let fake = Fake::new(OK);
            let (_dir, paths) = home_with(b"build one");
            let screen = "tccutil reset ScreenCapture dev.hivefleet.hive.computer-use";
            let count = |fake: &Fake| fake.calls().iter().filter(|c| *c == screen).count();

            assert_eq!(
                clear_once_with(&fake.tools(), Permission::Screen, &paths),
                Cleared::done()
            );
            assert_eq!(count(&fake), 1);
            // A second press, and one after `hive` started again (nothing
            // is kept in memory): the entry is the helper's own by now.
            for _ in 0..2 {
                assert_eq!(
                    clear_once_with(&fake.tools(), Permission::Screen, &paths),
                    Cleared::done()
                );
            }
            assert_eq!(count(&fake), 1, "{:?}", fake.calls());
            // The other permission is its own entry.
            clear_once_with(&fake.tools(), Permission::Accessibility, &paths);
            assert_eq!(fake.calls().len(), 3, "{:?}", fake.calls());
            clear_once_with(&fake.tools(), Permission::Accessibility, &paths);
            assert_eq!(fake.calls().len(), 3, "{:?}", fake.calls());

            // Another build is another program to macOS: what is on file
            // is not its own, whatever was cleared before.
            fs::write(&paths.binary, b"build two").unwrap();
            clear_once_with(&fake.tools(), Permission::Screen, &paths);
            assert_eq!(count(&fake), 2);
            // And back to the first build: the entry is the second's now.
            fs::write(&paths.binary, b"build one").unwrap();
            clear_once_with(&fake.tools(), Permission::Screen, &paths);
            assert_eq!(count(&fake), 3);
            let record: ClearedRecord =
                serde_json::from_slice(&fs::read(paths.root.join(CLEARED_FILE)).unwrap()).unwrap();
            assert_eq!(record.cleared, ["screen"]);
            assert_eq!(record.program, crate::desktop::sha256_hex(b"build one"));
        }

        #[test]
        fn a_clearing_that_failed_is_tried_again_and_a_broken_note_is_no_note() {
            let fake =
                Fake::new("echo \"tccutil: Failed to reset $2 approval status for $3\"; exit 0");
            let (_dir, paths) = home_with(b"build one");
            for _ in 0..2 {
                assert!(!clear_once_with(&fake.tools(), Permission::Screen, &paths).ok);
            }
            assert_eq!(fake.calls().len(), 2, "a failure was remembered as done");
            assert!(!paths.root.join(CLEARED_FILE).exists());

            // A note that does not read: cleared, and written afresh.
            let fake = Fake::new(OK);
            fs::write(paths.root.join(CLEARED_FILE), "{ not json").unwrap();
            assert!(clear_once_with(&fake.tools(), Permission::Screen, &paths).ok);
            assert_eq!(fake.calls().len(), 1);
            assert!(clear_once_with(&fake.tools(), Permission::Screen, &paths).ok);
            assert_eq!(fake.calls().len(), 1);

            // No helper there: nothing is run.
            let fake = Fake::new(OK);
            fs::remove_file(&paths.binary).unwrap();
            let cleared = clear_once_with(&fake.tools(), Permission::Screen, &paths);
            assert!(
                !cleared.ok && cleared.why.contains("cannot be read"),
                "{cleared:?}"
            );
            assert!(fake.calls().is_empty());
        }

        #[test]
        fn a_tool_that_is_not_there_is_a_failure_and_no_panic() {
            let tools = Tools {
                tccutil: PathBuf::from("/nonexistent/hive-test/tccutil"),
                open: PathBuf::from("/nonexistent/hive-test/open"),
                lsregister: PathBuf::from("/nonexistent/hive-test/lsregister"),
            };
            let cleared = clear_with(&tools, Permission::Screen, Path::new(APP));
            assert!(!cleared.ok);
            assert!(cleared.why.contains("tccutil"), "{}", cleared.why);
            assert!(open_with(&tools, Permission::Screen).is_err());
        }

        #[test]
        fn the_pane_is_opened_by_its_address() {
            let fake = Fake::new(OK);
            open_with(&fake.tools(), Permission::Accessibility).unwrap();
            assert_eq!(
                fake.calls(),
                [
                    "open x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
                ]
            );
            fake.write(
                "open",
                "echo 'No application knows how to open it' >&2; exit 1",
            );
            let failed = open_with(&fake.tools(), Permission::Screen).unwrap_err();
            assert!(
                format!("{failed:#}").contains("No application knows"),
                "{failed:#}"
            );
        }
    }
}
