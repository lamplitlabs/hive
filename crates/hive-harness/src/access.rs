//! Access a session's agent asks the owner for, instead of saying "macOS
//! blocks me, copy the file over by hand".
//!
//! macOS ties a privacy decision to the program it holds *responsible* for
//! a process, and for everything an agent's shell starts that program is
//! `hive` (docs/design/computer-use.md section 1). Measured on macOS 27.0.1
//! on 2026-12-09, from an agent's shell in a hub session:
//!
//! - `ls ~/Downloads` answers `Operation not permitted`. macOS's log names
//!   `hive` as the program it judged and a "no" already on file for it, so
//!   macOS does not ask again: only the owner's switch in System Settings
//!   opens the folder, and it opens it to every session, not to one.
//! - 1Password's command line finds no account, because the 1Password
//!   app's own files are kept from `hive` the same way and macOS shows no
//!   question for them. Started so that macOS judges the program itself
//!   (the disclaim the computer-use helper uses), `op` reads them: it is
//!   1Password's own program. In the one trial 1Password then asked the
//!   owner on screen (Touch ID, in macOS's log) before `op vault list`
//!   answered; when it asks, and for how long its yes holds, is
//!   1Password's setting and was not measured further.
//!
//! So there are two asks, both shown as a card in the session
//! ([`crate::conversation::Pending::Access`]) and answered by the owner
//! alone:
//!
//! - a **folder**: the owner hands over the files they pick (copies in the
//!   session, nothing else of the folder is read), or switches the folder
//!   on for `hive` in macOS, or says no;
//! - **1Password**: the owner allows this session to start 1Password's
//!   programs as themselves (`hive access run -- op ...`), or says no.
//!
//! What this is worth: it is how an agent that does as it is told asks,
//! and how the owner sees and decides. It is not a wall. A program running
//! as the owner can start another program disclaimed without Hive, and can
//! write the store row that records the owner's yes; what stands between
//! such a program and a 1Password item is whatever 1Password itself asks.
//!
//! The yes is for programs signed by 1Password, whatever they are asked
//! to do: once 1Password has said yes, `op` reads any item its account
//! holds, not only the one the request was about.
use serde::Serialize;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// What an agent asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum What {
    /// A file or folder macOS keeps from the agent.
    #[serde(rename = "folder")]
    Folder,
    /// 1Password's own programs, started as themselves.
    #[serde(rename = "1password")]
    OnePassword,
}

impl What {
    pub fn word(self) -> &'static str {
        match self {
            What::Folder => "folder",
            What::OnePassword => "1password",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        match word.trim() {
            "folder" => Some(What::Folder),
            "1password" => Some(What::OnePassword),
            _ => None,
        }
    }
}

/// One call of the `access` tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessRequest {
    pub what: What,
    /// The file or folder, as the agent wrote it; empty for 1Password.
    pub path: String,
    /// What the agent needs it for: one line the owner reads on the card.
    pub why: String,
}

/// What the model reads back: `Ok` when it got what it asked for (and how
/// to use it), `Err` when it did not (and why).
pub type AccessReply = std::result::Result<String, String>;

/// Which switch in macOS opens a path to `hive`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Opens {
    /// The folder's own switch under Files and Folders: Desktop, Documents
    /// and Downloads have one each.
    Folder,
    /// Full Disk Access: the one switch for everything else macOS guards
    /// (another app's files, Mail, a backup).
    Disk,
}

impl Opens {
    pub fn word(self) -> &'static str {
        match self {
            Opens::Folder => "folder",
            Opens::Disk => "disk",
        }
    }

    /// The pane of System Settings that holds the switch. Both names are
    /// in macOS's own list of them (27.0.1: `PrivacySecurity.searchTerms`
    /// in the Privacy & Security settings extension, where
    /// `Privacy_FilesAndFolders` is indexed as "files, folders, desktop,
    /// download, documents" and `Privacy_AllFiles` as "full disk access").
    /// Neither was opened on the owner's screen to see where it lands, so
    /// the card also says in words which switch to turn on.
    pub fn pane(self) -> &'static str {
        match self {
            Opens::Folder => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders"
            }
            Opens::Disk => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles"
            }
        }
    }
}

/// The folders of the owner's home that have a switch of their own.
const OWN_SWITCH: &[&str] = &["Desktop", "Documents", "Downloads"];

/// The path an agent named, made absolute and tidied: `~` is the owner's
/// home, `.` and `..` are taken out by name (a card that reads
/// `~/Downloads/../.ssh` would show the owner the wrong folder). A relative
/// path is refused: the owner must be able to tell what it means.
pub fn resolve(path: &str, home: &str) -> std::result::Result<PathBuf, String> {
    let path = path.trim();
    if path.is_empty() {
        return Err(
            "access: a folder ask needs `path`, the file or folder you were refused".into(),
        );
    }
    if path.chars().any(char::is_control) {
        return Err("access: `path` holds a control character".into());
    }
    let full = if path == "~" {
        PathBuf::from(home)
    } else if let Some(rest) = path.strip_prefix("~/") {
        Path::new(home).join(rest)
    } else if Path::new(path).is_absolute() {
        PathBuf::from(path)
    } else {
        return Err(format!(
            "access: `path` must be absolute or start with ~/ (got {path:?})"
        ));
    };
    let mut out = PathBuf::new();
    for part in full.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    Ok(out)
}

/// The path as the owner reads it: their home as `~`.
pub fn shown(path: &Path, home: &str) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if !home.is_empty() && rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) if !home.is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

/// The folder of the owner's home with a switch of its own that holds
/// `path`, if one does.
fn own_switch(path: &Path, home: &str) -> Option<&'static str> {
    if home.is_empty() {
        return None;
    }
    let rest = path.strip_prefix(home).ok()?;
    let first = rest.components().next()?.as_os_str().to_str()?;
    OWN_SWITCH.iter().copied().find(|name| *name == first)
}

/// What the owner knows the place as: `Downloads` for anything in it, else
/// the name of the file or folder itself.
pub fn label(path: &Path, home: &str) -> String {
    if let Some(name) = own_switch(path, home) {
        return name.to_string();
    }
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

pub fn opens(path: &Path, home: &str) -> Opens {
    if own_switch(path, home).is_some() {
        Opens::Folder
    } else {
        Opens::Disk
    }
}

/// What trying to read a path says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Probe {
    Readable,
    /// macOS keeps it from `hive`: the case there is a card for.
    Blocked,
    Missing,
    /// macOS did not answer in time. With no decision on file it asks the
    /// owner on screen and holds the read until they answer: that is its
    /// own question, and no card of Hive's goes on top of it.
    Slow,
    /// Anything else, in the system's words: file permissions, a volume
    /// that is gone. No switch of the owner's helps, so there is no card.
    Other(String),
}

/// Reads a tool's answer to "can you read this": pure, so it is tested
/// without a folder macOS guards.
pub fn classify(ok: bool, stderr: &str) -> Probe {
    if ok {
        return Probe::Readable;
    }
    let line = stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("it cannot be read");
    if line.contains("Operation not permitted") {
        Probe::Blocked
    } else if line.contains("No such file or directory") {
        Probe::Missing
    } else {
        Probe::Other(line.chars().take(200).collect())
    }
}

/// Tries to read `path` the way an agent's shell would: with a program
/// started for it. A new process is asked about afresh; the hub's own
/// process may be held to an answer macOS gave it before the owner changed
/// the switch.
#[cfg(target_os = "macos")]
pub fn probe(path: &Path) -> Probe {
    use std::process::{Command, Stdio};
    use std::time::Duration;
    // How long a probe may take. macOS answers from a decision on file in
    // milliseconds; when it has none it asks the owner on screen and holds
    // the read until they answer, and the hub's request must not wait there.
    const PROBE_LIMIT: Duration = Duration::from_secs(5);
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Probe::Missing,
        Err(e) if e.raw_os_error() == Some(libc::EPERM) => return Probe::Blocked,
        Err(e) => return Probe::Other(e.to_string()),
    };
    // By full path: nothing here depends on the caller's PATH.
    let mut cmd = if meta.is_dir() {
        let mut c = Command::new("/bin/ls");
        c.arg(path);
        c
    } else {
        let mut c = Command::new("/usr/bin/head");
        c.args(["-c", "1"]).arg(path);
        c
    };
    cmd.env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Probe::Other(format!("could not try it: {e}")),
    };
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() >= PROBE_LIMIT => {
                let _ = child.kill();
                let _ = child.wait();
                return Probe::Slow;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Probe::Other(e.to_string()),
        }
    }
    match child.wait_with_output() {
        Ok(out) => classify(out.status.success(), &String::from_utf8_lossy(&out.stderr)),
        Err(e) => Probe::Other(e.to_string()),
    }
}

/// Only macOS keeps a folder behind a switch of the owner's.
#[cfg(not(target_os = "macos"))]
pub fn probe(path: &Path) -> Probe {
    match std::fs::metadata(path) {
        Ok(_) => Probe::Other("only macOS keeps a folder behind a switch of the owner's".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Probe::Missing,
        Err(e) => Probe::Other(e.to_string()),
    }
}

/// Opens a pane of System Settings.
pub fn open_pane(url: &str) -> std::result::Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err("System Settings is a macOS program".to_string());
    }
    let out = std::process::Command::new("/usr/bin/open")
        .arg(url)
        .output()
        .map_err(|e| format!("could not start /usr/bin/open: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let said = String::from_utf8_lossy(&out.stderr);
        Err(said
            .lines()
            .next()
            .unwrap_or("open failed")
            .trim()
            .to_string())
    }
}

/// The path of the program macOS holds responsible for this process (and
/// so for every shell an agent of this hub starts): `hive` itself when
/// launchd or Hive.app started the hub, a terminal when the owner started
/// it there. None when macOS does not say.
#[cfg(target_os = "macos")]
pub fn responsible_program() -> Option<String> {
    type Responsible = unsafe extern "C" fn(libc::pid_t) -> libc::pid_t;
    // SAFETY: the symbol is called with the signature libSystem gives it
    // (the computer-use helper calls the same one, `Disclaim.swift`), and
    // the buffer outlives the call that fills it.
    unsafe {
        let symbol = libc::dlsym(
            libc::RTLD_DEFAULT,
            c"responsibility_get_pid_responsible_for_pid".as_ptr(),
        );
        if symbol.is_null() {
            return None;
        }
        let responsible: Responsible = std::mem::transmute(symbol);
        let pid = responsible(libc::getpid());
        if pid <= 0 {
            return None;
        }
        let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        let length = libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32);
        if length <= 0 {
            return None;
        }
        buffer.truncate(length as usize);
        String::from_utf8(buffer).ok()
    }
}

#[cfg(not(target_os = "macos"))]
pub fn responsible_program() -> Option<String> {
    None
}

/// The name System Settings lists that program under: an app's name for a
/// program inside one, else the program's file name. `hive` when macOS
/// does not say.
pub fn responsible_name() -> String {
    responsible_program()
        .map(|path| hive_computer::permissions::program_name(&path))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "hive".to_string())
}

pub type Prober = Arc<dyn Fn(&Path) -> Probe + Send + Sync>;
pub type PaneOpener = Arc<dyn Fn(&str) -> std::result::Result<(), String> + Send + Sync>;

/// What the session's side of an access ask works with; tests put
/// stand-ins here, since no test can make macOS guard a folder.
#[derive(Clone)]
pub struct AccessTools {
    /// Whether the `access` tool is offered: on macOS.
    pub offered: bool,
    /// The owner's home folder.
    pub home: String,
    /// The program macOS judges for what an agent's shell opens, by the
    /// name System Settings lists it under: the row whose switch opens a
    /// folder ([`responsible_name`]).
    pub program: String,
    pub probe: Prober,
    pub open: PaneOpener,
}

impl AccessTools {
    pub fn real() -> Self {
        Self {
            offered: cfg!(target_os = "macos"),
            home: std::env::var("HOME").unwrap_or_default(),
            program: responsible_name(),
            probe: Arc::new(probe),
            open: Arc::new(open_pane),
        }
    }
}

impl std::fmt::Debug for AccessTools {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccessTools")
            .field("offered", &self.offered)
            .field("home", &self.home)
            .finish_non_exhaustive()
    }
}

// ----- 1Password -----------------------------------------------------------

/// The team every program of 1Password's is signed by (AgileBits Inc.).
pub const ONEPASSWORD_TEAM: &str = "2BUA8C4S2C";

/// The `meta` row that says the owner allowed 1Password in a session: the
/// time they did, empty or absent for no. It goes when the session is
/// archived.
pub fn onepassword_key(session: &str) -> String {
    format!("access.1password.{session}")
}

/// What macOS's `codesign` must find true of a program before Hive starts
/// it as itself: signed by 1Password's team under Apple's root. An ad hoc
/// signature, or a copy someone changed, fails it.
pub fn onepassword_requirement() -> String {
    format!("=anchor apple generic and certificate leaf[subject.OU] = \"{ONEPASSWORD_TEAM}\"")
}

/// Whether `program` is one of 1Password's own, by its signature.
pub fn signed_by_onepassword(program: &Path) -> std::result::Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err("signatures are checked with macOS's codesign".to_string());
    }
    let out = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", "-R"])
        .arg(onepassword_requirement())
        .arg(program)
        .output()
        .map_err(|e| format!("could not start /usr/bin/codesign: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{} is not signed by 1Password (team {ONEPASSWORD_TEAM})",
            program.display()
        ))
    }
}

/// The program a name means: a path as it is, a bare name the first match
/// on `path_var`. Links are followed, so the signature checked is that of
/// the file that would run (Homebrew's `op` is a link into its Caskroom).
pub fn find_program(name: &str, path_var: &str) -> Option<PathBuf> {
    let found = if name.contains('/') {
        PathBuf::from(name)
    } else {
        std::env::split_paths(path_var)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(name))
            .find(|p| p.is_file())?
    };
    let real = found.canonicalize().ok()?;
    real.is_file().then_some(real)
}

/// The environment a program started as itself gets: the caller's, without
/// the variables that load code into a program (`DYLD_*`). 1Password's
/// programs ignore those anyway (hardened runtime); nothing of Hive's
/// passes them on.
pub fn passed_environment(vars: impl Iterator<Item = (String, String)>) -> Vec<String> {
    vars.filter(|(name, _)| !name.starts_with("DYLD_"))
        .map(|(name, value)| format!("{name}={value}"))
        .collect()
}

/// Replaces this process with `program`, started so that macOS holds the
/// program itself responsible for what it opens and not `hive`. On success
/// it does not return; what it returns is why it could not.
///
/// The same private call the computer-use helper restarts itself with
/// (`Disclaim.swift`). The pid, the exit code and stdin, stdout and stderr
/// stay the caller's, so a shell pipeline around it works as if the
/// program had been started plainly; every other open file is closed (the
/// store's among them).
#[cfg(target_os = "macos")]
pub fn exec_as_itself(program: &Path, args: &[String]) -> std::io::Error {
    use std::ffi::CString;
    use std::io::Error;
    use std::os::unix::ffi::OsStrExt;
    type Disclaim = unsafe extern "C" fn(*mut libc::posix_spawnattr_t, libc::c_int) -> libc::c_int;
    unsafe extern "C" {
        // In libSystem; the libc crate does not declare it.
        fn posix_spawn_file_actions_addinherit_np(
            actions: *mut libc::posix_spawn_file_actions_t,
            fd: libc::c_int,
        ) -> libc::c_int;
    }

    let Ok(path) = CString::new(program.as_os_str().as_bytes()) else {
        return Error::other("the program's path holds a NUL byte");
    };
    let mut argv_owned = vec![path.clone()];
    for arg in args {
        match CString::new(arg.as_bytes()) {
            Ok(a) => argv_owned.push(a),
            Err(_) => return Error::other("an argument holds a NUL byte"),
        }
    }
    let mut envp_owned = Vec::new();
    for line in passed_environment(
        std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))),
    ) {
        if let Ok(l) = CString::new(line) {
            envp_owned.push(l);
        }
    }
    let mut argv: Vec<*mut libc::c_char> =
        argv_owned.iter().map(|a| a.as_ptr().cast_mut()).collect();
    argv.push(std::ptr::null_mut());
    let mut envp: Vec<*mut libc::c_char> =
        envp_owned.iter().map(|e| e.as_ptr().cast_mut()).collect();
    envp.push(std::ptr::null_mut());

    // SAFETY: every pointer handed over outlives the call (the vectors
    // above); the attribute and file-action objects are initialised before
    // use and destroyed after; the two symbols are called with the
    // signatures libSystem gives them.
    unsafe {
        let symbol = libc::dlsym(
            libc::RTLD_DEFAULT,
            c"responsibility_spawnattrs_setdisclaim".as_ptr(),
        );
        if symbol.is_null() {
            return Error::other("this macOS cannot start a program as itself");
        }
        let disclaim: Disclaim = std::mem::transmute(symbol);
        let mut attrs: libc::posix_spawnattr_t = std::ptr::null_mut();
        let rc = libc::posix_spawnattr_init(&mut attrs);
        if rc != 0 {
            return Error::from_raw_os_error(rc);
        }
        let mut actions: libc::posix_spawn_file_actions_t = std::ptr::null_mut();
        let rc = libc::posix_spawn_file_actions_init(&mut actions);
        if rc != 0 {
            libc::posix_spawnattr_destroy(&mut attrs);
            return Error::from_raw_os_error(rc);
        }
        // In place of this process, with nothing open but stdin, stdout
        // and stderr.
        let flags =
            (libc::POSIX_SPAWN_SETEXEC | libc::POSIX_SPAWN_CLOEXEC_DEFAULT) as libc::c_short;
        let mut rc = libc::posix_spawnattr_setflags(&mut attrs, flags);
        if rc == 0 {
            rc = disclaim(&mut attrs, 1);
        }
        for fd in 0..=2 {
            if rc == 0 && libc::fcntl(fd, libc::F_GETFD) != -1 {
                rc = posix_spawn_file_actions_addinherit_np(&mut actions, fd);
            }
        }
        if rc == 0 {
            let mut pid: libc::pid_t = 0;
            // On success this does not return.
            rc = libc::posix_spawn(
                &mut pid,
                path.as_ptr(),
                &actions,
                &attrs,
                argv.as_ptr(),
                envp.as_ptr(),
            );
        }
        libc::posix_spawn_file_actions_destroy(&mut actions);
        libc::posix_spawnattr_destroy(&mut attrs);
        Error::from_raw_os_error(rc)
    }
}

/// [`exec_as_itself`] where there is such a thing; elsewhere the reason
/// there is not.
pub fn exec_target(program: &Path, args: &[String]) -> std::io::Error {
    #[cfg(target_os = "macos")]
    {
        exec_as_itself(program, args)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (program, args);
        std::io::Error::other("only macOS judges a program by who started it")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/Users/owner";

    #[test]
    fn a_path_is_made_absolute_and_tidied_by_name() {
        assert_eq!(
            resolve("~/Downloads/", HOME).unwrap(),
            Path::new("/Users/owner/Downloads")
        );
        assert_eq!(resolve("~", HOME).unwrap(), Path::new(HOME));
        assert_eq!(
            resolve("  /Volumes/Stick/a.pdf ", HOME).unwrap(),
            Path::new("/Volumes/Stick/a.pdf")
        );
        // The card must name the folder that would be opened, not the one
        // the path starts in.
        assert_eq!(
            resolve("~/Downloads/../.ssh/./id", HOME).unwrap(),
            Path::new("/Users/owner/.ssh/id")
        );
        for bad in ["", "   ", "Downloads", "./x", "~other/x", "~/a\nb"] {
            assert!(resolve(bad, HOME).is_err(), "{bad:?} was taken");
        }
    }

    #[test]
    fn the_owner_reads_their_home_as_a_tilde_and_the_folder_by_its_name() {
        let inside = Path::new("/Users/owner/Downloads/2026/invoice.pdf");
        assert_eq!(shown(inside, HOME), "~/Downloads/2026/invoice.pdf");
        assert_eq!(label(inside, HOME), "Downloads");
        assert_eq!(opens(inside, HOME), Opens::Folder);
        assert_eq!(shown(Path::new(HOME), HOME), "~");

        let app = Path::new("/Users/owner/Library/Group Containers/X.com.example");
        assert_eq!(label(app, HOME), "X.com.example");
        assert_eq!(opens(app, HOME), Opens::Disk);

        let other = Path::new("/Volumes/Stick/a.pdf");
        assert_eq!(shown(other, HOME), "/Volumes/Stick/a.pdf");
        assert_eq!(label(other, HOME), "a.pdf");
        assert_eq!(opens(other, HOME), Opens::Disk);
        // A folder that only starts with the same letters is not Downloads.
        assert_eq!(
            opens(Path::new("/Users/owner/Downloads-old/a"), HOME),
            Opens::Disk
        );
        // Without a home there is no tilde to write.
        assert_eq!(shown(inside, ""), inside.display().to_string());
        assert_eq!(opens(inside, ""), Opens::Disk);
    }

    #[test]
    fn each_kind_of_switch_has_its_pane() {
        assert!(Opens::Folder.pane().ends_with("?Privacy_FilesAndFolders"));
        assert!(Opens::Disk.pane().ends_with("?Privacy_AllFiles"));
        for o in [Opens::Folder, Opens::Disk] {
            assert!(o.pane().starts_with("x-apple.systempreferences:"));
            assert_eq!(serde_json::to_value(o).unwrap(), o.word());
        }
    }

    #[test]
    fn a_refusal_is_told_apart_by_what_the_tool_said() {
        assert_eq!(classify(true, "anything"), Probe::Readable);
        assert_eq!(
            classify(
                false,
                "ls: /Users/owner/Downloads: Operation not permitted\n"
            ),
            Probe::Blocked
        );
        assert_eq!(
            classify(false, "\nhead: /x/y: No such file or directory"),
            Probe::Missing
        );
        // File permissions are not a switch of the owner's: no card.
        assert_eq!(
            classify(false, "ls: /private/x: Permission denied"),
            Probe::Other("ls: /private/x: Permission denied".to_string())
        );
        assert_eq!(
            classify(false, ""),
            Probe::Other("it cannot be read".to_string())
        );
    }

    #[test]
    fn what_is_asked_for_has_one_word_each_way() {
        for what in [What::Folder, What::OnePassword] {
            assert_eq!(What::parse(what.word()), Some(what));
            assert_eq!(serde_json::to_value(what).unwrap(), what.word());
        }
        assert_eq!(What::parse(" 1password "), Some(What::OnePassword));
        assert_eq!(What::parse("disk"), None);
        assert_eq!(What::parse(""), None);
    }

    #[test]
    fn a_missing_path_is_missing_and_a_plain_file_is_not_a_card() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(probe(&dir.path().join("nope")), Probe::Missing);
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "x").unwrap();
        // Readable on macOS; elsewhere there is no switch to ask about.
        // Either way it is never Blocked, so no card is shown for it.
        assert_ne!(probe(&file), Probe::Blocked);
        assert_ne!(probe(dir.path()), Probe::Blocked);
        #[cfg(target_os = "macos")]
        {
            assert_eq!(probe(&file), Probe::Readable);
            assert_eq!(probe(dir.path()), Probe::Readable);
        }
    }

    #[test]
    fn a_program_is_found_by_name_or_path_and_links_are_followed() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real-op");
        std::fs::write(&real, "#!/bin/sh\n").unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real, bin.join("op")).unwrap();
        #[cfg(not(unix))]
        std::fs::copy(&real, bin.join("op")).unwrap();
        let path_var = std::env::join_paths([dir.path().join("empty"), bin.clone()])
            .unwrap()
            .to_string_lossy()
            .to_string();

        let found = find_program("op", &path_var).expect("found on PATH");
        #[cfg(unix)]
        assert_eq!(found, real.canonicalize().unwrap());
        assert!(found.is_file());
        assert_eq!(
            find_program(&bin.join("op").display().to_string(), ""),
            Some(found)
        );
        assert_eq!(find_program("op", ""), None);
        assert_eq!(find_program("nope", &path_var), None);
        // A relative PATH entry is the working directory's say, not the
        // owner's: it is not searched.
        assert_eq!(find_program("op", "bin"), None);
        // A folder is not a program.
        assert_eq!(find_program(&bin.display().to_string(), ""), None);
    }

    #[test]
    fn code_loading_variables_are_not_passed_on() {
        let vars = [
            ("HOME", "/Users/owner"),
            ("DYLD_INSERT_LIBRARIES", "/tmp/x.dylib"),
            ("OP_ACCOUNT", "my"),
            ("DYLD_LIBRARY_PATH", "/tmp"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()));
        assert_eq!(
            passed_environment(vars),
            vec!["HOME=/Users/owner".to_string(), "OP_ACCOUNT=my".to_string()]
        );
    }

    #[test]
    fn the_grant_is_kept_per_session_and_the_check_names_the_team() {
        assert_eq!(onepassword_key("chat-1"), "access.1password.chat-1");
        assert_ne!(onepassword_key("chat-1"), onepassword_key("chat-2"));
        let req = onepassword_requirement();
        assert!(req.contains("anchor apple generic"), "{req}");
        assert!(req.contains("\"2BUA8C4S2C\""), "{req}");
    }

    /// The program takes this process's place: its output goes where
    /// ours went, its exit code is ours, and no code-loading variable
    /// reaches it. Run in a copy of this test program, since the copy is
    /// what gets replaced.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_program_started_as_itself_keeps_the_pipes_and_the_exit_code() {
        const MARK: &str = "HIVE_ACCESS_EXEC_TEST";
        if std::env::var(MARK).is_ok() {
            let why = exec_as_itself(
                Path::new("/bin/sh"),
                &[
                    "-c".to_string(),
                    "echo \"out:$1:${DYLD_HIVE_TEST:-unset}\"; echo err >&2; exit 7".to_string(),
                    "sh".to_string(),
                    "an arg".to_string(),
                ],
            );
            panic!("it was not started: {why}");
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "access::tests::a_program_started_as_itself_keeps_the_pipes_and_the_exit_code",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(MARK, "1")
            .env("DYLD_HIVE_TEST", "passed-on")
            .output()
            .expect("run this test program again");
        let (stdout, stderr) = (
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        assert_eq!(out.status.code(), Some(7), "{stdout}\n{stderr}");
        assert!(stdout.contains("out:an arg:unset"), "{stdout}");
        assert!(stderr.contains("err"), "{stderr}");
        assert!(
            !stdout.contains("test result"),
            "the test program went on: {stdout}"
        );

        // A program that is not there is said, and this process goes on.
        let why = exec_as_itself(Path::new("/nonexistent/hive-test-program"), &[]);
        assert_eq!(why.kind(), std::io::ErrorKind::NotFound, "{why}");
    }

    /// macOS names a program for this process, by a path that is there;
    /// its name is never empty.
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_names_the_program_it_judges_for_this_process() {
        let path = responsible_program().expect("macOS names one");
        assert!(Path::new(&path).is_absolute(), "{path}");
        assert!(Path::new(&path).exists(), "{path}");
        assert!(!responsible_name().is_empty());
        assert!(!responsible_name().contains('/'));
    }

    /// The system's own programs are Apple's, not 1Password's.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_program_of_someone_else_is_not_taken_for_1passwords() {
        let err = signed_by_onepassword(Path::new("/bin/ls")).unwrap_err();
        assert!(err.contains("not signed by 1Password"), "{err}");
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("op");
        std::fs::write(&script, "#!/bin/sh\necho hi\n").unwrap();
        assert!(signed_by_onepassword(&script).is_err());
    }
}
