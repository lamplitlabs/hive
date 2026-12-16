//! Finding a Chromium on this machine and starting it for a session.
//!
//! The browser is started with `--remote-debugging-pipe`: it takes its
//! commands on descriptor 3 and answers on descriptor 4, two pipes only
//! this process holds. Nothing listens on a port, so no other program on
//! the machine - and no page - can drive it, and when this process ends
//! the pipe closes and the browser ends with it.

use std::fs::File;
use std::path::{Path, PathBuf};

/// Names a browser program for every session of this process, ahead of
/// what [`find`] would pick (also the tests' way to choose one).
pub const PROGRAM_ENV: &str = "HIVE_BROWSER";

/// Why no browser can run here, in the owner's words.
pub const NONE_FOUND: &str = "No Chrome, Edge, Chromium or Brave was found on this machine. Install one, or name the program in the setting harness.browser_path.";

/// Why this system has none at all.
pub const UNSUPPORTED: &str =
    "A session's browser needs macOS or Linux; on this system the agent has none.";

/// A browser program found on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub program: PathBuf,
    /// Chromium's headless shell: a build with no window at all.
    pub headless_shell: bool,
}

impl Found {
    fn at(program: PathBuf) -> Self {
        let name = program
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        Found {
            headless_shell: name.contains("headless-shell") || name.contains("headless_shell"),
            program,
        }
    }
}

/// Whether this system can run a session's browser at all.
pub fn supported() -> bool {
    sys::AVAILABLE
}

/// Browsers by their usual place, in the order they are taken: the ones
/// people install, Chrome first.
const INSTALLED: &[&str] = &[
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
    "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
    "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    "/usr/bin/google-chrome",
    "/usr/bin/google-chrome-stable",
    "/opt/google/chrome/chrome",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
    "/snap/bin/chromium",
    "/usr/bin/brave-browser",
    "/usr/bin/microsoft-edge",
    "/usr/bin/microsoft-edge-stable",
];

/// The browser a session uses: `configured` (the setting
/// `harness.browser_path`) when it names one, else [`PROGRAM_ENV`], else a
/// Chromium that Playwright downloaded (its headless shell first: it
/// starts fastest and is nobody's own browser), else an installed one.
pub fn find(configured: &str) -> Result<Found, String> {
    find_with(
        configured,
        std::env::var(PROGRAM_ENV).ok().as_deref(),
        &playwright_caches(),
        &|p: &Path| p.is_file(),
    )
}

/// A browser a test may start on this machine, or why there is none: one
/// that was downloaded for automation or named with [`PROGRAM_ENV`], never
/// a person's own installed browser on their desktop. Tests that drive a
/// real browser skip where this says no.
pub fn find_for_tests() -> Result<Found, String> {
    let found = find("")?;
    if found.headless_shell
        || std::env::var_os(PROGRAM_ENV).is_some()
        || cfg!(target_os = "linux")
        || found.program.to_string_lossy().contains("ms-playwright")
    {
        Ok(found)
    } else {
        Err("only a person's own browser is installed here".to_string())
    }
}

fn find_with(
    configured: &str,
    from_env: Option<&str>,
    caches: &[PathBuf],
    is_file: &dyn Fn(&Path) -> bool,
) -> Result<Found, String> {
    if !sys::AVAILABLE {
        return Err(UNSUPPORTED.to_string());
    }
    let configured = configured.trim();
    if !configured.is_empty() {
        let p = PathBuf::from(configured);
        return if is_file(&p) {
            Ok(Found::at(p))
        } else {
            Err(format!(
                "The setting harness.browser_path names {configured}, and no program is there. Correct it, or empty it so Hive finds a browser itself."
            ))
        };
    }
    if let Some(named) = from_env.map(str::trim).filter(|v| !v.is_empty()) {
        let p = PathBuf::from(named);
        return if is_file(&p) {
            Ok(Found::at(p))
        } else {
            Err(format!(
                "{PROGRAM_ENV} names {named}, and no program is there."
            ))
        };
    }
    for shell in [true, false] {
        for cache in caches {
            if let Some(p) = newest_in_cache(cache, shell, is_file) {
                return Ok(Found::at(p));
            }
        }
    }
    INSTALLED
        .iter()
        .map(PathBuf::from)
        .find(|p| is_file(p))
        .map(Found::at)
        .ok_or_else(|| NONE_FOUND.to_string())
}

fn playwright_caches() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(p) =
        std::env::var_os("PLAYWRIGHT_BROWSERS_PATH").filter(|v| !v.is_empty() && v != "0")
    {
        out.push(PathBuf::from(p));
    }
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        let home = PathBuf::from(home);
        out.push(home.join("Library/Caches/ms-playwright"));
        out.push(home.join(".cache/ms-playwright"));
    }
    out
}

/// The newest build in a Playwright cache: `chromium_headless_shell-N`
/// folders when `shell`, else `chromium-N` ones.
fn newest_in_cache(cache: &Path, shell: bool, is_file: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    let prefix = if shell {
        "chromium_headless_shell-"
    } else {
        "chromium-"
    };
    let mut builds: Vec<(u64, PathBuf)> = std::fs::read_dir(cache)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let n = name.strip_prefix(prefix)?.parse::<u64>().ok()?;
            Some((n, e.path()))
        })
        .collect();
    builds.sort_by_key(|b| std::cmp::Reverse(b.0));
    builds.into_iter().find_map(|(_, dir)| {
        // A download that did not finish has no marker and may be half there.
        if !dir.join("INSTALLATION_COMPLETE").exists() {
            return None;
        }
        program_in(&dir, shell, is_file)
    })
}

/// The program inside one downloaded build: one folder down, by the
/// names the builds use on macOS and Linux.
fn program_in(build: &Path, shell: bool, is_file: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    let inner: Vec<PathBuf> = std::fs::read_dir(build)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    for dir in inner {
        let candidates: Vec<PathBuf> = if shell {
            vec![
                dir.join("chrome-headless-shell"),
                dir.join("headless_shell"),
            ]
        } else {
            vec![
                dir.join("Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing"),
                dir.join("Chromium.app/Contents/MacOS/Chromium"),
                dir.join("chrome"),
            ]
        };
        if let Some(p) = candidates.into_iter().find(|p| is_file(p)) {
            return Some(p);
        }
    }
    None
}

/// What starting the browser needs to know.
pub struct Launch<'a> {
    pub found: &'a Found,
    pub profile: &'a Path,
    pub width: u32,
    pub height: u32,
    /// Device pixels per CSS pixel of the pictures.
    pub scale: u32,
    /// Send every request that is not for this machine to a proxy that
    /// does not exist (a lockdown session).
    pub local_only: bool,
    /// Linux only: run without Chromium's own sandbox, for a system that
    /// gives an ordinary program no way to make one.
    pub no_sandbox: bool,
    /// Ports the browser finds no host on at all: the console's own
    /// ([`crate::guard::close_port`]).
    pub closed_ports: &'a [u16],
}

/// Name lookups of a lockdown session's browser: this machine's own names
/// and addresses, each as itself, and no other name. Rules in order, the
/// first that matches wins, so the closed ports can stand in front of
/// them; an `EXCLUDE` would lift those as well.
const LOCAL_NAMES_ONLY: &str = "MAP localhost localhost, MAP *.localhost localhost, MAP 127.* 127.0.0.1, MAP ::1 [::1], MAP 0.0.0.0 0.0.0.0, MAP * ~NOTFOUND";

/// The browser's rules for looking up a host (`--host-resolver-rules`),
/// or nothing when it needs none.
///
/// The rules of [`crate::guard`] see every request DevTools pauses; a
/// socket a page opens (`new WebSocket`) is not one of them. So the
/// closed ports are closed here too, below the page: no name, and no
/// address, is found on them, whatever asks.
fn resolver_rules(l: &Launch) -> Option<String> {
    let mut rules: Vec<String> = l
        .closed_ports
        .iter()
        .map(|port| format!("MAP *:{port} ~NOTFOUND"))
        .collect();
    if l.local_only {
        rules.push(LOCAL_NAMES_ONLY.to_string());
    }
    (!rules.is_empty()).then(|| rules.join(", "))
}

/// The browser's command line, the program aside.
pub fn arguments(l: &Launch) -> Vec<String> {
    let mut args: Vec<String> = [
        "--remote-debugging-pipe",
        "--no-first-run",
        "--no-default-browser-check",
        // The session's profile is its own: nothing of it goes into the
        // owner's keychain, and no dialog asks for it.
        "--use-mock-keychain",
        "--password-store=basic",
        "--disable-background-networking",
        "--disable-sync",
        "--disable-component-update",
        "--disable-default-apps",
        "--disable-extensions",
        "--disable-features=Translate,MediaRouter,OptimizationHints,DialMediaRouteProvider",
        // Nobody looks at a window, yet the page must keep running as if
        // somebody did.
        "--disable-background-timer-throttling",
        "--disable-backgrounding-occluded-windows",
        "--disable-renderer-backgrounding",
        "--mute-audio",
        "--hide-scrollbars",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.push(if l.found.headless_shell {
        "--headless".to_string()
    } else {
        "--headless=new".to_string()
    });
    args.push(format!("--user-data-dir={}", l.profile.display()));
    args.push(format!("--force-device-scale-factor={}", l.scale));
    args.push(format!("--window-size={},{}", l.width, l.height));
    if l.local_only {
        // A lockdown session's browser reaches this machine and nothing
        // else. The rules refuse every other request before it leaves
        // ([`crate::guard`]); these are a second and third wall for what
        // is not a request: every other host goes to a proxy that does
        // not exist, no outside name is looked up, and a page's calls
        // (WebRTC) send nothing around the proxy.
        args.push("--proxy-server=http://127.0.0.1:9".to_string());
        args.push("--force-webrtc-ip-handling-policy=disable_non_proxied_udp".to_string());
        args.push("--disable-quic".to_string());
    }
    if let Some(rules) = resolver_rules(l) {
        args.push(format!("--host-resolver-rules={rules}"));
    }
    if cfg!(target_os = "linux") {
        args.push("--disable-dev-shm-usage".to_string());
        if l.no_sandbox {
            args.push("--no-sandbox".to_string());
        }
    }
    args.push("about:blank".to_string());
    args
}

/// Environment the browser is given: what a program needs to find its
/// way (home, language, temp folder, a proxy the machine is behind) and
/// none of the tokens this process may hold.
pub fn environment() -> Vec<(String, String)> {
    environment_of(std::env::vars())
}

fn environment_of(vars: impl Iterator<Item = (String, String)>) -> Vec<(String, String)> {
    const KEEP: &[&str] = &[
        "HOME",
        "USER",
        "LOGNAME",
        "PATH",
        "LANG",
        "LANGUAGE",
        "TZ",
        "TMPDIR",
        "SHELL",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "no_proxy",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "XDG_RUNTIME_DIR",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "FONTCONFIG_PATH",
        "FONTCONFIG_FILE",
        "DBUS_SESSION_BUS_ADDRESS",
    ];
    vars.filter(|(k, _)| KEEP.contains(&k.as_str()) || k.starts_with("LC_"))
        .collect()
}

/// A started browser: its process and the two ends of its pipes.
pub struct Started {
    pub pid: i32,
    /// What is written here the browser reads as commands.
    pub commands: File,
    /// What the browser answers is read here.
    pub answers: File,
}

/// Starts the browser in `cwd` (the profile folder: never a session's
/// worktree, whose stray processes are swept) as the leader of a process
/// group of its own.
pub fn start(
    program: &Path,
    args: &[String],
    env: &[(String, String)],
    cwd: &Path,
    log: &Path,
) -> Result<Started, String> {
    sys::start(program, args, env, cwd, log)
}

/// The last line the browser wrote to its log that says something, for
/// an error about a browser that ended as soon as it started.
pub fn last_log_line(log: &Path) -> String {
    let text = std::fs::read(log).unwrap_or_default();
    let text = String::from_utf8_lossy(&text[text.len().saturating_sub(4000)..]).to_string();
    text.lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.chars().take(300).collect())
        .unwrap_or_default()
}

/// Whether this process runs as root, where Chromium refuses its own
/// sandbox on Linux.
pub fn is_root() -> bool {
    sys::is_root()
}

/// Ends the browser's whole process group at once.
pub fn kill(pid: i32) {
    sys::kill(pid);
}

/// Waits for the browser's process to end; its exit code, or 128 plus the
/// signal that ended it.
pub fn wait(pid: i32) -> Option<i32> {
    sys::wait(pid)
}

/// Whether the browser's process has ended, without waiting for it. An
/// ended process is collected by the asking.
pub fn has_ended(pid: i32) -> bool {
    sys::has_ended(pid)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod sys {
    use super::Started;
    use nix::fcntl::{FcntlArg, OFlag, fcntl};
    use nix::spawn::{PosixSpawnAttr, PosixSpawnFileActions, PosixSpawnFlags, posix_spawn};
    use nix::sys::signal::{SigSet, Signal, killpg};
    use nix::sys::stat::Mode;
    use nix::sys::wait::{WaitStatus, waitpid};
    use nix::unistd::{Pid, pipe};
    use std::ffi::CString;
    use std::fs::File;
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::path::Path;

    pub(super) const AVAILABLE: bool = true;

    /// The child starts a session of its own. nix does not name the flag;
    /// the values are the systems' own (`<spawn.h>`).
    #[cfg(target_os = "macos")]
    const SETSID: nix::libc::c_int = 0x0400;
    #[cfg(target_os = "linux")]
    const SETSID: nix::libc::c_int = nix::libc::POSIX_SPAWN_SETSID as nix::libc::c_int;
    /// macOS only: the child keeps no descriptor of this process but the
    /// ones the file actions give it.
    #[cfg(target_os = "macos")]
    const CLOSE_OTHERS: nix::libc::c_int = 0x4000;
    #[cfg(target_os = "linux")]
    const CLOSE_OTHERS: nix::libc::c_int = 0;

    /// The spawned `/bin/sh` goes to the folder and becomes the browser,
    /// keeping the descriptors it was given.
    const BECOME: &str = r#"cd "$1" || exit 126; shift; exec "$@""#;

    fn c_string(s: &str) -> Result<CString, String> {
        CString::new(s).map_err(|_| format!("{s:?} holds a NUL byte"))
    }

    /// A pipe whose two ends sit above the descriptors the child is
    /// given (so no `dup2` there lands on one of them) and close in every
    /// other program this process starts.
    fn high_pipe() -> Result<(OwnedFd, OwnedFd), String> {
        let cannot = |e: nix::errno::Errno| format!("open a pipe to the browser: {e}");
        let (read, write) = pipe().map_err(cannot)?;
        let lift = |fd: OwnedFd| -> Result<OwnedFd, String> {
            let raw = fcntl(&fd, FcntlArg::F_DUPFD_CLOEXEC(10)).map_err(cannot)?;
            // SAFETY: `raw` is a descriptor F_DUPFD_CLOEXEC just made, owned by nothing else.
            Ok(unsafe { <OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(raw) })
        };
        Ok((lift(read)?, lift(write)?))
    }

    pub(super) fn is_root() -> bool {
        nix::unistd::Uid::effective().is_root()
    }

    pub(super) fn start(
        program: &Path,
        args: &[String],
        env: &[(String, String)],
        cwd: &Path,
        log: &Path,
    ) -> Result<Started, String> {
        let prepare = |e: nix::errno::Errno| format!("prepare the browser: {e}");
        let (commands_read, commands_write) = high_pipe()?;
        let (answers_read, answers_write) = high_pipe()?;
        let mut argv = vec![
            c_string("sh")?,
            c_string("-c")?,
            c_string(BECOME)?,
            c_string("hive-browser")?,
            c_string(&cwd.to_string_lossy())?,
            c_string(&program.to_string_lossy())?,
        ];
        for a in args {
            argv.push(c_string(a)?);
        }
        let envp: Vec<CString> = env
            .iter()
            .map(|(k, v)| c_string(&format!("{k}={v}")))
            .collect::<Result<_, _>>()?;
        let mut actions = PosixSpawnFileActions::init().map_err(prepare)?;
        actions
            .add_open(0, "/dev/null", OFlag::O_RDWR, Mode::empty())
            .and_then(|()| actions.add_dup2(0, 1))
            .and_then(|()| {
                actions.add_open(
                    2,
                    log,
                    OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_TRUNC,
                    Mode::S_IRUSR | Mode::S_IWUSR,
                )
            })
            .and_then(|()| actions.add_dup2(commands_read.as_raw_fd(), 3))
            .and_then(|()| actions.add_dup2(answers_write.as_raw_fd(), 4))
            .map_err(prepare)?;
        // What Rust's own spawn gives a child: no signal blocked, and the
        // ones this process ignores or handles back at their defaults.
        let mut defaults = SigSet::empty();
        for signal in [
            Signal::SIGPIPE,
            Signal::SIGINT,
            Signal::SIGQUIT,
            Signal::SIGTERM,
            Signal::SIGHUP,
            Signal::SIGCHLD,
        ] {
            defaults.add(signal);
        }
        let mut attr = PosixSpawnAttr::init().map_err(prepare)?;
        attr.set_sigdefault(&defaults)
            .and_then(|()| attr.set_sigmask(&SigSet::empty()))
            .and_then(|()| {
                attr.set_flags(
                    PosixSpawnFlags::POSIX_SPAWN_SETSIGDEF
                        | PosixSpawnFlags::POSIX_SPAWN_SETSIGMASK
                        | PosixSpawnFlags::from_bits_retain(SETSID | CLOSE_OTHERS),
                )
            })
            .map_err(prepare)?;
        let pid = posix_spawn(c"/bin/sh", &actions, &attr, &argv, &envp)
            .map_err(|e| format!("start the browser: {e}"))?;
        // The child holds its ends now; this process keeps the other two.
        drop(commands_read);
        drop(answers_write);
        Ok(Started {
            pid: pid.as_raw(),
            commands: File::from(commands_write),
            answers: File::from(answers_read),
        })
    }

    pub(super) fn kill(pid: i32) {
        if pid > 1 {
            let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
        }
    }

    pub(super) fn has_ended(pid: i32) -> bool {
        use nix::sys::wait::WaitPidFlag;
        !matches!(
            waitpid(Pid::from_raw(pid), Some(WaitPidFlag::WNOHANG)),
            Ok(WaitStatus::StillAlive) | Err(nix::errno::Errno::EINTR)
        )
    }

    pub(super) fn wait(pid: i32) -> Option<i32> {
        loop {
            match waitpid(Pid::from_raw(pid), None) {
                Ok(WaitStatus::Exited(_, code)) => return Some(code),
                Ok(WaitStatus::Signaled(_, signal, _)) => return Some(128 + signal as i32),
                Ok(_) | Err(nix::errno::Errno::EINTR) => {}
                Err(_) => return None,
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod sys {
    use super::Started;
    use std::path::Path;

    pub(super) const AVAILABLE: bool = false;

    pub(super) fn is_root() -> bool {
        false
    }

    pub(super) fn start(
        _program: &Path,
        _args: &[String],
        _env: &[(String, String)],
        _cwd: &Path,
        _log: &Path,
    ) -> Result<Started, String> {
        Err(super::UNSUPPORTED.to_string())
    }

    pub(super) fn kill(_pid: i32) {}

    pub(super) fn has_ended(_pid: i32) -> bool {
        true
    }

    pub(super) fn wait(_pid: i32) -> Option<i32> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn real(p: &Path) -> bool {
        p.is_file()
    }

    #[test]
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn the_newest_finished_download_is_taken_headless_shell_first() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("ms-playwright");
        let shell = |n: u32| {
            cache.join(format!(
                "chromium_headless_shell-{n}/chrome-headless-shell-mac-arm64/chrome-headless-shell"
            ))
        };
        let full = cache.join("chromium-1300/chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing");
        for n in [1252, 1255, 1260] {
            touch(&shell(n));
        }
        touch(&full);
        // 1260 never finished downloading; the other builds did.
        for done in [
            "chromium_headless_shell-1252",
            "chromium_headless_shell-1255",
            "chromium-1300",
        ] {
            touch(&cache.join(done).join("INSTALLATION_COMPLETE"));
        }
        let caches = [cache.clone()];
        let found = find_with("", None, &caches, &real).unwrap();
        assert_eq!(found.program, shell(1255));
        assert!(found.headless_shell);
        // With no shell at all the full build is next.
        std::fs::remove_dir_all(cache.join("chromium_headless_shell-1252")).unwrap();
        std::fs::remove_dir_all(cache.join("chromium_headless_shell-1255")).unwrap();
        let found = find_with("", None, &caches, &real).unwrap();
        assert_eq!(found.program, full);
        assert!(!found.headless_shell);
    }

    #[test]
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn a_named_program_wins_and_a_wrong_name_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let mine = dir.path().join("my/chrome");
        touch(&mine);
        let other = dir.path().join("other/headless_shell");
        touch(&other);
        let mine_s = mine.to_string_lossy().to_string();
        let other_s = other.to_string_lossy().to_string();
        let found = find_with(&mine_s, Some(&other_s), &[], &real).unwrap();
        assert_eq!(
            found.program, mine,
            "the setting is ahead of the environment"
        );
        let found = find_with("  ", Some(&other_s), &[], &real).unwrap();
        assert_eq!((found.program, found.headless_shell), (other, true));
        let gone = find_with("/nowhere/chrome", None, &[], &real).unwrap_err();
        assert!(
            gone.contains("harness.browser_path") && gone.contains("/nowhere/chrome"),
            "{gone}"
        );
        // Nothing named, nothing downloaded, nothing installed.
        let none = find_with("", None, &[], &|_: &Path| false).unwrap_err();
        assert_eq!(none, NONE_FOUND);
        // An installed browser is found by its usual place.
        let chrome = Path::new("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
        let found = find_with("", None, &[], &|p: &Path| p == chrome).unwrap();
        assert_eq!(found.program, chrome);
    }

    #[test]
    fn the_command_line_keeps_the_browser_private_and_windowless() {
        let found = Found::at(PathBuf::from("/x/chrome-headless-shell"));
        let profile = PathBuf::from("/tmp/profile dir");
        let mut launch = Launch {
            found: &found,
            profile: &profile,
            width: 1280,
            height: 800,
            scale: 2,
            local_only: false,
            no_sandbox: false,
            closed_ports: &[],
        };
        let args = arguments(&launch);
        for want in [
            "--remote-debugging-pipe",
            "--headless",
            "--use-mock-keychain",
            "--user-data-dir=/tmp/profile dir",
            "--window-size=1280,800",
            "--force-device-scale-factor=2",
        ] {
            assert!(
                args.iter().any(|a| a == want),
                "{want} is missing from {args:?}"
            );
        }
        assert_eq!(args.last().unwrap(), "about:blank");
        assert!(
            !args
                .iter()
                .any(|a| a.starts_with("--remote-debugging-port")),
            "a port another program could reach"
        );
        assert!(!args.iter().any(|a| a.starts_with("--proxy-server")
            || a.starts_with("--host-resolver-rules")
            || a == "--no-sandbox"));
        // The console's ports are closed below the page, to a socket too.
        launch.closed_ports = &[8765, 8766];
        let args = arguments(&launch);
        assert!(
            args.iter()
                .any(|a| a == "--host-resolver-rules=MAP *:8765 ~NOTFOUND, MAP *:8766 ~NOTFOUND"),
            "{args:?}"
        );
        let full = Found::at(PathBuf::from(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        ));
        launch.found = &full;
        launch.local_only = true;
        let args = arguments(&launch);
        assert!(args.iter().any(|a| a == "--headless=new"));
        for wall in [
            "--proxy-server=http://127.0.0.1:9",
            // The closed ports first: the first rule that matches wins.
            "--host-resolver-rules=MAP *:8765 ~NOTFOUND, MAP *:8766 ~NOTFOUND, MAP localhost localhost, MAP *.localhost localhost, MAP 127.* 127.0.0.1, MAP ::1 [::1], MAP 0.0.0.0 0.0.0.0, MAP * ~NOTFOUND",
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
        ] {
            assert!(
                args.iter().any(|a| a == wall),
                "{wall} is missing from {args:?}"
            );
        }
    }

    #[test]
    fn the_browser_is_given_no_token_of_this_process() {
        let vars = [
            ("GH_TOKEN", "secret"),
            ("HIVE_CONVERSATION", "chat-1"),
            ("ANTHROPIC_API_KEY", "k"),
            ("HOME", "/home/me"),
            ("LC_ALL", "de_DE.UTF-8"),
            ("https_proxy", "http://proxy:3128"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()));
        let env = environment_of(vars.into_iter());
        let names: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["HOME", "LC_ALL", "https_proxy"]);
    }
}
