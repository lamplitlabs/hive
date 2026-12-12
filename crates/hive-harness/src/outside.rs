//! The doctor's gate (TASK-264): what a doctor session may not do without
//! the owner's yes.
//!
//! When the queue stands still the daemon starts a session that looks into
//! it the way the owner's session of 2026-12-11 did. It may act on Hive's
//! own things unasked - `HIVE_HOME`, the store through `hive` - but a
//! command that reaches outside Hive becomes a question to the owner, each
//! time, with Auto on too: a signal to a process the session did not start
//! (`kill <pid>` of another program), a command that writes outside
//! `HIVE_HOME` and the temporary folders (a redirection, `rm`, `mv`, `cp`,
//! `mkdir`, `touch`, `tee`, `sed -i`, ...), `git` that changes a
//! registered project's checkout (`git -C <checkout> reset`), a system
//! service (`launchctl`, `systemctl`, `brew services`), another program's
//! simulator (`xcrun simctl delete`), `sudo` and `osascript`.
//!
//! Why a mode and not the lockdown profile with a one-command release:
//! the doctor's work is to read the machine - `top`, `vm_stat`, `ps`,
//! `sysctl`, `hive status`, the network to a paired machine - which a
//! sandbox profile cuts off, and macOS `sandbox-exec` has no way to let one
//! approved command through without a second, unconfined runner. Reading
//! the command first, like `killguard` and `readonly` do, keeps every read
//! free and turns exactly the acts the owner chose to keep into questions;
//! what the reading cannot tell (a path or a pid that only a variable
//! names) is asked too, never let through.
use crate::readonly::{Item, basename, strip_assignments, strip_flags, tokenize};
use std::path::{Component, Path, PathBuf};

/// The places the gate tells apart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutsideGate {
    /// `HIVE_HOME`: Hive's own, written without asking.
    pub hive_home: PathBuf,
    /// The owner's home (`$HOME`), for `~` and `$HOME`.
    pub user_home: PathBuf,
    /// The registered projects' checkouts: `git` that changes one asks.
    pub checkouts: Vec<PathBuf>,
    /// The temporary folders a write may go to unasked
    /// ([`OutsideGate::temp_dirs`] gives this machine's).
    pub temp_dirs: Vec<PathBuf>,
}

impl OutsideGate {
    /// This machine's temporary folders: the system's and `$TMPDIR`.
    pub fn temp_dirs() -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = [
            "/tmp",
            "/private/tmp",
            "/var/folders",
            "/private/var/folders",
            "/var/tmp",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        let tmp = std::env::temp_dir();
        if !tmp.as_os_str().is_empty() && !dirs.contains(&tmp) {
            dirs.push(tmp);
        }
        dirs
    }
}

/// The words a doctor session's question starts with.
pub const OUTSIDE_PREFIX: &str = "outside Hive: ";

/// Why `command` needs the owner's yes in a doctor session, run from `cwd`
/// by a session whose own background processes are `own_pids`; None when
/// it stays inside Hive or only reads.
pub fn outside_act(
    command: &str,
    cwd: &Path,
    gate: &OutsideGate,
    own_pids: &[i32],
) -> Option<String> {
    let mut st = Walk {
        gate,
        own_pids,
        cwd: cwd.to_path_buf(),
    };
    st.command(command, 0)
        .map(|why| format!("{OUTSIDE_PREFIX}{why}; a doctor session asks the owner before it touches anything outside HIVE_HOME"))
}

struct Walk<'a> {
    gate: &'a OutsideGate,
    own_pids: &'a [i32],
    cwd: PathBuf,
}

/// Programs that only run the command after them.
const WRAPPERS: &[&str] = &[
    "env",
    "nice",
    "nohup",
    "time",
    "command",
    "exec",
    "stdbuf",
    "caffeinate",
    "timeout",
    "gtimeout",
];

/// `git` verbs that leave a checkout as it was.
const GIT_READS: &[&str] = &[
    "status",
    "log",
    "diff",
    "show",
    "rev-parse",
    "rev-list",
    "ls-files",
    "ls-tree",
    "cat-file",
    "describe",
    "blame",
    "shortlog",
    "for-each-ref",
    "merge-base",
    "grep",
    "count-objects",
    "fsck",
    "help",
    "version",
    "show-ref",
    "name-rev",
    "check-ignore",
    "var",
];

/// Verbs of service managers that only read.
const SERVICE_READS: &[&str] = &[
    "list",
    "print",
    "status",
    "show",
    "is-active",
    "is-enabled",
    "is-failed",
    "list-units",
    "list-timers",
    "cat",
    "blame",
    "print-disabled",
    "version",
    "help",
    "info",
    "outdated",
    "config",
    "doctor",
    "--version",
];

impl Walk<'_> {
    fn command(&mut self, command: &str, depth: usize) -> Option<String> {
        if depth > 8 {
            return Some("a command nested too deep to read".into());
        }
        let mut words: Vec<String> = Vec::new();
        let mut redirects: Vec<String> = Vec::new();
        for item in tokenize(command) {
            match item {
                Item::Word(w) => words.push(w),
                Item::Redirect(r) => redirects.push(r),
                Item::Nested(inner) => {
                    let saved = self.cwd.clone();
                    let found = self.command(&inner, depth + 1);
                    self.cwd = saved;
                    if found.is_some() {
                        return found;
                    }
                }
                Item::Sep | Item::Open | Item::Close => {
                    let found = self.segment(
                        std::mem::take(&mut words),
                        std::mem::take(&mut redirects),
                        depth,
                    );
                    if found.is_some() {
                        return found;
                    }
                }
            }
        }
        self.segment(words, redirects, depth)
    }

    fn segment(
        &mut self,
        mut words: Vec<String>,
        redirects: Vec<String>,
        depth: usize,
    ) -> Option<String> {
        for target in &redirects {
            if target.starts_with('&') {
                continue;
            }
            if let Some(why) = self.write_outside(target) {
                return Some(why);
            }
        }
        strip_assignments(&mut words);
        while let Some(first) = words.first() {
            let prog = basename(first).to_string();
            if !WRAPPERS.contains(&prog.as_str()) {
                break;
            }
            words.remove(0);
            strip_flags(&mut words, &["-n", "-u", "-s", "-k", "-t", "-w"]);
            strip_assignments(&mut words);
            if (prog == "timeout" || prog == "gtimeout") && !words.is_empty() {
                words.remove(0);
            }
        }
        let first = words.first()?;
        let prog = basename(first).to_string();
        let args: Vec<String> = words[1..].to_vec();
        match prog.as_str() {
            "cd" | "pushd" => {
                let to = args.iter().find(|a| !a.starts_with('-'));
                match to {
                    Some(dir) => {
                        if let Some(p) = self.resolve(dir) {
                            self.cwd = p;
                        }
                    }
                    None => self.cwd = self.gate.user_home.clone(),
                }
                None
            }
            "sudo" | "doas" => Some(format!("`{prog}` runs as the system's administrator")),
            "osascript" => Some("`osascript` drives another program".into()),
            "kill" => self.kill(&args),
            "pkill" | "killall" => Some(format!("`{prog}` signals programs by name")),
            "launchctl" | "systemctl" | "service" => {
                let verb = args.iter().find(|a| !a.starts_with('-'));
                match verb {
                    Some(v) if SERVICE_READS.contains(&v.as_str()) => None,
                    None => None,
                    Some(v) => Some(format!("`{prog} {v}` changes a system service")),
                }
            }
            "brew" => {
                let verb = args.iter().find(|a| !a.starts_with('-'));
                match verb.map(String::as_str) {
                    None => None,
                    Some("services") => {
                        let sub = args.iter().skip_while(|a| *a != "services").nth(1);
                        match sub.map(String::as_str) {
                            None | Some("list") | Some("info") => None,
                            Some(s) => {
                                Some(format!("`brew services {s}` changes a system service"))
                            }
                        }
                    }
                    Some("list") | Some("info") | Some("outdated") | Some("config")
                    | Some("doctor") | Some("search") | Some("deps") | Some("leaves") => None,
                    Some(v) => Some(format!("`brew {v}` changes the machine's programs")),
                }
            }
            "xcrun" => {
                if args.first().map(String::as_str) == Some("simctl") {
                    match args.get(1).map(String::as_str) {
                        None
                        | Some("list")
                        | Some("help")
                        | Some("getenv")
                        | Some("get_app_container") => None,
                        Some(v) => Some(format!(
                            "`xcrun simctl {v}` changes a simulator another program started"
                        )),
                    }
                } else {
                    None
                }
            }
            "git" => self.git(&args),
            "sh" | "bash" | "zsh" | "dash" | "ksh" => {
                let at = args
                    .iter()
                    .position(|a| a == "-c" || a.ends_with('c') && a.starts_with('-'));
                match at.and_then(|i| args.get(i + 1)) {
                    Some(script) => {
                        let saved = self.cwd.clone();
                        let found = self.command(script, depth + 1);
                        self.cwd = saved;
                        found
                    }
                    None => None,
                }
            }
            "xargs" => {
                let mut rest = args.clone();
                strip_flags(
                    &mut rest,
                    &[
                        "-n", "-I", "-i", "-P", "-d", "-s", "-L", "-E", "-a", "-e", "-R", "-S",
                    ],
                );
                match rest.first().map(|w| basename(w).to_string()) {
                    Some(p) if p == "kill" => {
                        Some("`xargs kill` signals processes the gate cannot name".into())
                    }
                    Some(_) => self.segment(rest, Vec::new(), depth + 1),
                    None => None,
                }
            }
            "rm" | "rmdir" | "mkdir" | "touch" | "tee" | "chmod" | "chown" | "chflags"
            | "truncate" | "unlink" | "srm" | "shred" => {
                // chmod/chown take the mode or owner first.
                let skip = usize::from(matches!(prog.as_str(), "chmod" | "chown"));
                let targets: Vec<&String> = args
                    .iter()
                    .filter(|a| !a.starts_with('-'))
                    .skip(skip)
                    .collect();
                for t in targets {
                    if let Some(why) = self.write_outside(t) {
                        return Some(why);
                    }
                }
                None
            }
            "mv" | "cp" | "ln" | "install" | "rsync" | "ditto" => {
                let positional: Vec<&String> =
                    args.iter().filter(|a| !a.starts_with('-')).collect();
                // `mv` empties its sources too.
                let targets: Vec<&String> = if prog == "mv" {
                    positional
                } else {
                    positional.last().copied().into_iter().collect()
                };
                for t in targets {
                    if let Some(why) = self.write_outside(t) {
                        return Some(why);
                    }
                }
                None
            }
            "sed" | "perl" => {
                let in_place = args.iter().any(|a| {
                    a == "-i"
                        || a.starts_with("-i")
                        || a == "--in-place"
                        || a.starts_with("--in-place=")
                });
                if !in_place {
                    return None;
                }
                for t in args.iter().filter(|a| !a.starts_with('-')).skip(1) {
                    if let Some(why) = self.write_outside(t) {
                        return Some(why);
                    }
                }
                None
            }
            "dd" => {
                for a in &args {
                    if let Some(to) = a.strip_prefix("of=")
                        && let Some(why) = self.write_outside(to)
                    {
                        return Some(why);
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// `kill`: a pid the session started (a background process of its
    /// own, `%1`, `$!`) is its own to stop; any other asks.
    fn kill(&self, args: &[String]) -> Option<String> {
        let mut rest = args.to_vec();
        if rest.first().is_some_and(|a| a == "-l" || a == "-L") {
            return None;
        }
        // `-s SIG`, `-n NUM`, `-9`, `-TERM`; a negative number after `--`
        // is a process group.
        let mut literal = false;
        let mut pids: Vec<String> = Vec::new();
        let mut i = 0;
        while i < rest.len() {
            let a = rest[i].clone();
            if !literal && a == "--" {
                literal = true;
            } else if !literal && (a == "-s" || a == "-n") {
                i += 1;
            } else if !literal && a.starts_with('-') && a.len() > 1 {
                // a signal name or number
            } else {
                pids.push(a);
            }
            i += 1;
        }
        rest.clear();
        for p in pids {
            if p.starts_with('%') || p == "$!" || p == "\"$!\"" {
                continue;
            }
            match p.trim_start_matches('-').parse::<i32>() {
                Ok(n) if self.own_pids.contains(&n) => continue,
                Ok(_) => {
                    return Some(format!(
                        "`kill {p}` signals a process this session did not start"
                    ));
                }
                Err(_) => {
                    return Some(format!("`kill {p}` signals a process the gate cannot name"));
                }
            }
        }
        None
    }

    /// `git`: anything but a read in a registered project's checkout asks.
    fn git(&self, args: &[String]) -> Option<String> {
        let mut dir = self.cwd.clone();
        let mut i = 0;
        while i < args.len() && args[i].starts_with('-') {
            match args[i].as_str() {
                "-C" => {
                    if let Some(d) = args.get(i + 1) {
                        match self.resolve(d) {
                            Some(p) => dir = p,
                            None => {
                                return Some(format!(
                                    "`git -C {d}` runs where the gate cannot tell"
                                ));
                            }
                        }
                    }
                    i += 2;
                }
                "--git-dir" | "--work-tree" | "-c" | "--namespace" => i += 2,
                a if a.starts_with("--git-dir=") || a.starts_with("--work-tree=") => {
                    if let Some((_, d)) = a.split_once('=')
                        && let Some(p) = self.resolve(d)
                    {
                        dir = p;
                    }
                    i += 1;
                }
                _ => i += 1,
            }
        }
        let checkout = self.checkout_of(&dir)?;
        let verb = args.get(i).map(String::as_str).unwrap_or("");
        let rest: Vec<&String> = args.iter().skip(i + 1).collect();
        let reads = GIT_READS.contains(&verb)
            || verb.is_empty()
            || (verb == "branch"
                && rest.iter().all(|a| {
                    matches!(
                        a.as_str(),
                        "-a" | "-r"
                            | "-v"
                            | "-vv"
                            | "--list"
                            | "--all"
                            | "--show-current"
                            | "--contains"
                            | "--merged"
                            | "--no-merged"
                    )
                }))
            || (matches!(verb, "worktree" | "stash" | "remote" | "reflog" | "tag")
                && rest
                    .first()
                    .is_none_or(|a| matches!(a.as_str(), "list" | "-v" | "show" | "-l")))
            || (verb == "config"
                && rest
                    .iter()
                    .any(|a| a.starts_with("--get") || *a == "--list" || *a == "-l"));
        if reads {
            return None;
        }
        Some(format!(
            "`git {verb}` changes the project checkout {}",
            checkout.display()
        ))
    }

    fn checkout_of(&self, dir: &Path) -> Option<PathBuf> {
        self.gate
            .checkouts
            .iter()
            .filter(|c| !c.as_os_str().is_empty())
            .find(|c| dir.starts_with(c))
            .cloned()
    }

    /// Why writing `target` asks: a checkout, the owner's home outside
    /// `HIVE_HOME`, or anywhere else that is not temporary.
    fn write_outside(&self, target: &str) -> Option<String> {
        if target.is_empty() {
            return None;
        }
        let Some(path) = self.resolve(target) else {
            return Some(format!(
                "writes `{target}`, a path the gate cannot read before it runs"
            ));
        };
        if path.starts_with("/dev") {
            return None;
        }
        if let Some(c) = self.checkout_of(&path) {
            return Some(format!(
                "writes {} in the project checkout {}",
                path.display(),
                c.display()
            ));
        }
        if !self.gate.hive_home.as_os_str().is_empty() && path.starts_with(&self.gate.hive_home) {
            return None;
        }
        if self.gate.temp_dirs.iter().any(|t| path.starts_with(t)) {
            return None;
        }
        Some(format!("writes {}, outside HIVE_HOME", path.display()))
    }

    /// `word` as an absolute path, or None when a variable or a command
    /// the gate does not know decides it.
    fn resolve(&self, word: &str) -> Option<PathBuf> {
        let home = self.gate.user_home.display().to_string();
        let hive = self.gate.hive_home.display().to_string();
        let tmp = std::env::temp_dir().display().to_string();
        let mut w = word.to_string();
        if w == "~" || w.starts_with("~/") {
            w = format!("{home}{}", &w[1..]);
        }
        for (var, value) in [
            ("HOME", home.as_str()),
            ("HIVE_HOME", hive.as_str()),
            ("TMPDIR", tmp.as_str()),
        ] {
            w = w
                .replace(&format!("${{{var}}}"), value)
                .replace(&format!("${var}/"), &format!("{value}/"));
            if w == format!("${var}") {
                w = value.to_string();
            }
        }
        if w.contains('$') || w.contains('`') {
            return None;
        }
        let p = Path::new(&w);
        let joined = if p.is_absolute() {
            p.to_path_buf()
        } else {
            self.cwd.join(p)
        };
        Some(normalize(&joined))
    }
}

/// `..` and `.` taken away without touching the disk.
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate() -> OutsideGate {
        OutsideGate {
            hive_home: PathBuf::from("/Users/o/.hive"),
            user_home: PathBuf::from("/Users/o"),
            checkouts: vec![PathBuf::from("/Users/o/code/app")],
            temp_dirs: vec![PathBuf::from("/tmp"), PathBuf::from("/var/folders")],
        }
    }

    fn asks(cmd: &str) -> Option<String> {
        outside_act(
            cmd,
            Path::new("/Users/o/.hive/work/chat/c1/app"),
            &gate(),
            &[4242],
        )
    }

    #[test]
    fn outside_acts_ask_and_hives_own_and_reads_do_not() {
        for cmd in [
            "kill 123",
            "kill -9 123",
            "kill -s TERM 77",
            "kill $(cat /tmp/x.pid)",
            "pgrep simctl | xargs kill",
            "xcrun simctl delete all",
            "xcrun simctl shutdown booted",
            "git -C /Users/o/code/app reset --hard origin/main",
            "cd /Users/o/code/app && git checkout -b x",
            "git -C ~/code/app branch -D old",
            "echo hi > ~/notes.txt",
            "rm -rf /Users/o/Library/Caches/thing",
            "mkdir -p $HOME/x",
            "cp a.txt /Users/o/Desktop/",
            "mv ~/a ~/.hive/a",
            "sed -i '' s/a/b/ /Users/o/code/app/README.md",
            "launchctl unload ~/Library/LaunchAgents/x.plist",
            "brew services restart postgresql",
            "sudo purge",
            "sh -c 'kill 99'",
            "echo x > \"$SOMEWHERE/file\"",
            "touch /etc/hosts",
        ] {
            let why = asks(cmd);
            assert!(
                why.as_deref()
                    .is_some_and(|w| w.starts_with(OUTSIDE_PREFIX)),
                "{cmd} should ask: {why:?}"
            );
        }
        for cmd in [
            "kill 4242",
            "kill %1",
            "kill $!",
            "top -l 1 -o cmprs",
            "sysctl vm.swapusage",
            "ps -axo pid,comm",
            "hive status",
            "hive reclaim",
            "git -C /Users/o/code/app status",
            "git -C /Users/o/code/app log --oneline -5",
            "cd /Users/o/code/app && git diff",
            "git -C /Users/o/code/app branch -a",
            "git -C /Users/o/code/app worktree list",
            "git commit -m 'in my own worktree'",
            "echo x > notes.md",
            "rm -rf ~/.hive/work/.trash/old",
            "mkdir -p $HIVE_HOME/doctor",
            "echo x > /tmp/x && cat /tmp/x",
            "ls ~/code/app > /dev/null 2>&1",
            "xcrun simctl list devices",
            "launchctl list",
            "cat ~/notes.txt",
        ] {
            assert_eq!(asks(cmd), None, "{cmd} should run unasked");
        }
    }

    #[test]
    fn the_question_names_the_act() {
        let why = asks("git -C /Users/o/code/app reset --hard").unwrap();
        assert!(
            why.contains("`git reset` changes the project checkout /Users/o/code/app"),
            "{why}"
        );
        let why = asks("kill 123").unwrap();
        assert!(why.contains("did not start"), "{why}");
        let why = asks("echo hi > ~/notes.txt").unwrap();
        assert!(
            why.contains("writes /Users/o/notes.txt, outside HIVE_HOME"),
            "{why}"
        );
    }
}
