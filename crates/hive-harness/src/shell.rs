//! The shared terminal of a session: one live shell on a pseudo-terminal
//! that the owner (in the console's Terminal tab) and the agent (with the
//! `terminal` tool) both type into.
//!
//! The agent's `bash` tool runs each command as a process of its own with
//! its input closed, so a program that asks for something - a one-time
//! code, a password, a yes at a prompt - could only fail there, and the
//! owner was told to go and run it in a terminal of their own. Here the
//! program runs where both can reach it: the agent starts it, the owner
//! types what only they know, and the agent reads what it printed and
//! carries on.
//!
//! What a [`Shell`] keeps: the terminal's raw output in a bounded ring
//! with a running offset (a viewer that reconnects asks for what came
//! after the last byte it has), the size, whether the shell has ended.
//! What it works out when asked ([`Shell::status`]): the program in front
//! of the shell and whether that program reads without showing what is
//! typed.
//!
//! The shell is started without forking this process (a fork of a
//! threaded hub is not safe, and the rest of Hive spawns the same way):
//! `/bin/sh` is spawned as the leader of a new session, opens the
//! terminal itself - which is what makes it the session's controlling
//! terminal, so Ctrl+C and a password prompt on `/dev/tty` work - and
//! becomes the shell.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How much of the terminal's output is kept for a viewer that opens the
/// tab later, in bytes.
pub const SCROLLBACK: usize = 512 * 1024;
/// The most one read hands out; a stream sends it as one event.
pub const CHUNK: usize = 48 * 1024;
/// The size a shell starts at when nobody said one.
pub const DEFAULT_COLS: u16 = 100;
pub const DEFAULT_ROWS: u16 = 30;
const MAX_COLS: u16 = 500;
const MAX_ROWS: u16 = 200;

/// How long the output must have been still before a shell counts as
/// settled at its prompt, and how long before a program that printed a
/// line without an end counts as asking for input.
const QUIET_AT_PROMPT: Duration = Duration::from_millis(400);
const QUIET_ASKING: Duration = Duration::from_millis(2000);
/// How much of the raw output a reading of the terminal as text looks at.
const TEXT_WINDOW: usize = 64 * 1024;

/// What a shell is started with.
#[derive(Clone, Debug, Default)]
pub struct Spec {
    /// The folder the shell starts in.
    pub cwd: PathBuf,
    /// The whole environment, `KEY=VALUE` each.
    pub env: Vec<String>,
    /// The shell and its arguments; [`program_for`] picks the owner's.
    pub program: Vec<String>,
    pub cols: u16,
    pub rows: u16,
    /// The offset the first byte this shell prints gets: a session's
    /// offsets go on across the shells it has had.
    pub origin: u64,
    /// What the session's earlier shell left on the screen, shown before
    /// this one's output to a viewer that asks from the start.
    pub scrollback: Vec<u8>,
}

/// A shell as it stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub open: bool,
    pub cols: u16,
    pub rows: u16,
    /// The program in front of the shell; empty at the prompt.
    pub front: String,
    /// The program reads without showing what is typed (a password).
    pub hidden: bool,
    /// The agent is typing, or waits on what it typed.
    pub agent: bool,
    /// The offset after the last byte printed.
    pub at: u64,
    /// The shell's exit code once it has ended, when it had one.
    pub exit: Option<i32>,
}

/// A piece of the terminal's output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chunk {
    /// The offset of the first byte of `data`.
    pub at: u64,
    pub data: Vec<u8>,
    /// What came before `at` is gone (or was never asked for): the viewer
    /// starts from a clear screen.
    pub reset: bool,
}

/// Why [`Shell::settle`] came back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The shell is back at its prompt.
    Prompt,
    /// A program waits for input it does not show (a password).
    Hidden,
    /// A program is in front, has gone quiet and its last line has no end:
    /// it most likely waits for input.
    Asks,
    /// A program is still running when the wait ran out.
    Running,
    /// The shell has ended.
    Ended,
    /// The run was cancelled while waiting.
    Cancelled,
}

/// The terminal after a wait: what it printed and where it stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settled {
    pub why: Why,
    /// What was printed since the offset the wait started from, as text.
    pub text: String,
    pub front: String,
    /// The offset after the last byte printed.
    pub at: u64,
}

/// The output kept: the last `cap` bytes and the offset of the first.
struct Ring {
    buf: VecDeque<u8>,
    start: u64,
    cap: usize,
}

impl Ring {
    fn new(origin: u64, scrollback: &[u8], cap: usize) -> Ring {
        let kept = &scrollback[scrollback.len().saturating_sub(cap)..];
        let kept = &kept[kept
            .len()
            .saturating_sub(origin.min(usize::MAX as u64) as usize)..];
        Ring {
            buf: kept.iter().copied().collect(),
            start: origin - kept.len() as u64,
            cap,
        }
    }

    fn end(&self) -> u64 {
        self.start + self.buf.len() as u64
    }

    fn push(&mut self, data: &[u8]) {
        self.buf.extend(data);
        let over = self.buf.len().saturating_sub(self.cap);
        if over > 0 {
            self.buf.drain(..over);
            self.start += over as u64;
        }
    }

    /// Up to `max` bytes from `since`; from the oldest byte kept, marked
    /// `reset`, when `since` is not an offset this ring holds.
    fn read(&self, since: Option<u64>, max: usize) -> Chunk {
        let (at, reset) = match since {
            Some(s) if s >= self.start && s <= self.end() => (s, false),
            _ => (self.start, true),
        };
        let skip = (at - self.start) as usize;
        Chunk {
            at,
            data: self.buf.iter().skip(skip).take(max).copied().collect(),
            reset,
        }
    }

    /// The last `max` bytes at or after `from`.
    fn tail_from(&self, from: u64, max: usize) -> Vec<u8> {
        let skip = from.saturating_sub(self.start).min(self.buf.len() as u64) as usize;
        let have = self.buf.len() - skip;
        let skip = skip + have.saturating_sub(max);
        self.buf.iter().skip(skip).copied().collect()
    }
}

struct State {
    ring: Ring,
    /// Moves on every change a viewer may want to hear of: output, a
    /// resize, the agent starting or ending to type, the end.
    version: u64,
    cols: u16,
    rows: u16,
    /// Set once the shell has ended, with its exit code when it had one.
    ended: Option<Option<i32>>,
    last_output: Instant,
    /// This shell has printed something: its prompt, most likely.
    printed: bool,
}

struct Inner {
    pty: sys::Pty,
    state: Mutex<State>,
    cv: Condvar,
    /// One writer at a time, so the owner's and the agent's bytes do not
    /// land inside each other.
    writing: Mutex<()>,
    agent: AtomicUsize,
    closing: AtomicBool,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn ended(&self) -> bool {
        self.lock().ended.is_some()
    }

    fn bump(&self) {
        self.lock().version += 1;
        self.cv.notify_all();
    }

    fn wait_ended(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        let mut st = self.lock();
        while st.ended.is_none() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            st = self
                .cv
                .wait_timeout(st, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        true
    }
}

/// A live shell on a pseudo-terminal. Dropping the last handle ends it.
pub struct Shell {
    inner: Arc<Inner>,
}

/// While it lives, the shell's status says the agent is typing.
pub struct AgentTyping(Arc<Inner>);

impl Drop for AgentTyping {
    fn drop(&mut self) {
        self.0.agent.fetch_sub(1, Ordering::SeqCst);
        self.0.bump();
    }
}

/// Whether this system can run a shared terminal at all.
pub fn available() -> bool {
    sys::AVAILABLE
}

/// Why there is none here, in the owner's words.
pub const UNAVAILABLE: &str = "A shared terminal needs macOS or Linux; on this system the agent's commands show under Commands.";

impl Shell {
    /// Starts the shell of `spec` in its folder.
    pub fn open(spec: Spec) -> Result<Arc<Shell>, String> {
        if !available() {
            return Err(UNAVAILABLE.to_string());
        }
        if spec.program.is_empty() {
            return Err("no shell to start".to_string());
        }
        if !spec.cwd.is_dir() {
            return Err(format!(
                "the folder {} is not there to start a shell in",
                spec.cwd.display()
            ));
        }
        let (cols, rows) = clamp(spec.cols, spec.rows);
        let pty = sys::Pty::open(&spec, cols, rows)?;
        let inner = Arc::new(Inner {
            pty,
            state: Mutex::new(State {
                ring: Ring::new(spec.origin, &spec.scrollback, SCROLLBACK),
                version: 0,
                cols,
                rows,
                ended: None,
                last_output: Instant::now(),
                printed: false,
            }),
            cv: Condvar::new(),
            writing: Mutex::new(()),
            agent: AtomicUsize::new(0),
            closing: AtomicBool::new(false),
        });
        let shell = Arc::new(Shell {
            inner: inner.clone(),
        });
        let reader = inner.clone();
        let waiter = inner.clone();
        let started = std::thread::Builder::new()
            .name("shell-read".to_string())
            .spawn(move || pump(&reader))
            .and_then(|_| {
                std::thread::Builder::new()
                    .name("shell-wait".to_string())
                    .spawn(move || reap(&waiter))
            });
        if let Err(e) = started {
            // Without its threads nobody would read the shell or notice its
            // end: it goes, and with nobody to reap it, it is reaped here.
            inner.closing.store(true, Ordering::SeqCst);
            inner.pty.kill();
            let code = inner.pty.wait();
            inner.lock().ended = Some(code);
            inner.pty.release();
            return Err(format!("start the shell's threads: {e}"));
        }
        Ok(shell)
    }

    /// Types `bytes` into the terminal, as the keyboard would.
    pub fn write(&self, bytes: &[u8]) -> Result<(), String> {
        if bytes.is_empty() {
            return Ok(());
        }
        let _one = self.inner.writing.lock().unwrap_or_else(|e| e.into_inner());
        if self.inner.ended() {
            return Err("the shell has ended".to_string());
        }
        self.inner.pty.write(bytes)
    }

    /// Gives the terminal a new size; the program in front hears of it.
    pub fn resize(&self, cols: u16, rows: u16) {
        let (cols, rows) = clamp(cols, rows);
        {
            let mut st = self.inner.lock();
            if st.ended.is_some() || (st.cols == cols && st.rows == rows) {
                return;
            }
            st.cols = cols;
            st.rows = rows;
            st.version += 1;
        }
        self.inner.pty.resize(cols, rows);
        self.inner.cv.notify_all();
    }

    pub fn is_open(&self) -> bool {
        !self.inner.ended()
    }

    /// The offset after the last byte printed.
    pub fn at(&self) -> u64 {
        self.inner.lock().ring.end()
    }

    pub fn version(&self) -> u64 {
        self.inner.lock().version
    }

    /// Where the shell stands. Asks the system for the program in front,
    /// so it is for a viewer's tick, not for a hot loop.
    pub fn status(&self) -> Status {
        let (cols, rows, at, ended) = {
            let st = self.inner.lock();
            (st.cols, st.rows, st.ring.end(), st.ended)
        };
        let open = ended.is_none();
        Status {
            open,
            cols,
            rows,
            front: if open {
                self.inner.pty.front()
            } else {
                String::new()
            },
            hidden: open && self.inner.pty.hidden(),
            agent: self.inner.agent.load(Ordering::SeqCst) > 0,
            at,
            exit: ended.flatten(),
        }
    }

    /// Whether the shell itself is in front: nothing it started is running
    /// there. False once it has ended.
    pub fn at_prompt(&self) -> bool {
        self.is_open() && self.inner.pty.front().is_empty()
    }

    /// Up to `max` bytes of output from offset `since` (see [`Chunk`]).
    pub fn read_from(&self, since: Option<u64>, max: usize) -> Chunk {
        self.inner.lock().ring.read(since, max)
    }

    /// Everything kept and the offset of its first byte, for the shell
    /// that follows this one ([`Spec::scrollback`]).
    pub fn scrollback(&self) -> (u64, Vec<u8>) {
        let st = self.inner.lock();
        (st.ring.start, st.ring.buf.iter().copied().collect())
    }

    /// What was printed from offset `from` on, as text a person (or a
    /// model) reads: no colours, no cursor movement.
    pub fn text_since(&self, from: u64) -> String {
        let raw = self.inner.lock().ring.tail_from(from, TEXT_WINDOW);
        plain_text(&raw)
    }

    /// Waits up to `limit` for the version to move past `seen`.
    pub fn wait_change(&self, seen: u64, limit: Duration) -> u64 {
        let deadline = Instant::now() + limit;
        let mut st = self.inner.lock();
        while st.version == seen {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            st = self
                .inner
                .cv
                .wait_timeout(st, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        st.version
    }

    /// Marks the agent as typing until the guard is dropped.
    pub fn agent_typing(&self) -> AgentTyping {
        self.inner.agent.fetch_add(1, Ordering::SeqCst);
        self.inner.bump();
        AgentTyping(self.inner.clone())
    }

    /// Waits, at most `limit`, until a shell that has just started can be
    /// typed into: it has printed its prompt and gone still. One that has
    /// been still for a while returns at once. What is typed before the
    /// shell's line editor is up is echoed by the terminal and again by
    /// the shell, so the command would stand on the screen twice.
    pub fn ready(&self, limit: Duration, cancelled: &dyn Fn() -> bool) {
        let start = Instant::now();
        loop {
            let (ended, printed, quiet, version) = {
                let st = self.inner.lock();
                (
                    st.ended.is_some(),
                    st.printed,
                    st.last_output.elapsed(),
                    st.version,
                )
            };
            if ended || (printed && quiet >= QUIET_AT_PROMPT) {
                return;
            }
            if cancelled() || start.elapsed() >= limit {
                return;
            }
            self.wait_change(version, Duration::from_millis(100));
        }
    }

    /// Waits until the terminal has come to rest after something was
    /// typed at offset `from`, at most `limit`: back at the prompt, asking
    /// for input, or still running when the time is up. `cancelled` is
    /// looked at between waits.
    pub fn settle(&self, from: u64, limit: Duration, cancelled: &dyn Fn() -> bool) -> Settled {
        let start = Instant::now();
        let why = loop {
            let (ended, quiet, version) = {
                let st = self.inner.lock();
                (st.ended.is_some(), st.last_output.elapsed(), st.version)
            };
            if ended {
                break Why::Ended;
            }
            if cancelled() {
                break Why::Cancelled;
            }
            let waited = start.elapsed();
            // Stillness counts from when this wait began: the terminal was
            // still before the keys were typed too, and that says nothing
            // about what they did.
            let quiet = quiet.min(waited);
            let front = self.inner.pty.front();
            if self.inner.pty.hidden() && quiet >= QUIET_AT_PROMPT {
                break Why::Hidden;
            }
            if front.is_empty() && quiet >= QUIET_AT_PROMPT {
                break Why::Prompt;
            }
            if !front.is_empty() && quiet >= QUIET_ASKING && self.line_open() {
                break Why::Asks;
            }
            if waited >= limit {
                break Why::Running;
            }
            self.wait_change(version, Duration::from_millis(100));
        };
        Settled {
            why,
            text: self.text_since(from),
            front: if why == Why::Ended {
                String::new()
            } else {
                self.inner.pty.front()
            },
            at: self.at(),
        }
    }

    /// The terminal as it stands now, without waiting: what was printed
    /// since offset `from` and what is in front. For a look between
    /// calls, where nothing was just typed: [`Shell::settle`] counts
    /// stillness from when its wait began and so cannot see a prompt in
    /// no time at all.
    pub fn look(&self, from: u64) -> Settled {
        let (ended, quiet) = {
            let st = self.inner.lock();
            (st.ended.is_some(), st.last_output.elapsed())
        };
        let front = if ended {
            String::new()
        } else {
            self.inner.pty.front()
        };
        let why = if ended {
            Why::Ended
        } else if self.inner.pty.hidden() {
            Why::Hidden
        } else if front.is_empty() {
            Why::Prompt
        } else if quiet >= QUIET_ASKING && self.line_open() {
            Why::Asks
        } else {
            Why::Running
        };
        Settled {
            why,
            text: self.text_since(from),
            front,
            at: self.at(),
        }
    }

    /// Whether the last thing printed is a line without an end, the way a
    /// question at a prompt is left.
    fn line_open(&self) -> bool {
        let st = self.inner.lock();
        let tail = st.ring.tail_from(st.ring.start, 256);
        let text = plain_text(&tail);
        !text.is_empty() && !text.ends_with('\n')
    }

    /// Ends the shell and what runs in front of it: a hangup first, as a
    /// closed terminal window gives, then a kill for what ignores it.
    pub fn close(&self) {
        self.inner.closing.store(true, Ordering::SeqCst);
        if self.inner.ended() {
            return;
        }
        self.inner.pty.hangup();
        if !self.inner.wait_ended(Duration::from_millis(1500)) {
            self.inner.pty.kill();
            self.inner.wait_ended(Duration::from_secs(2));
        }
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.close();
    }
}

fn clamp(cols: u16, rows: u16) -> (u16, u16) {
    let cols = if cols == 0 { DEFAULT_COLS } else { cols };
    let rows = if rows == 0 { DEFAULT_ROWS } else { rows };
    (cols.clamp(20, MAX_COLS), rows.clamp(5, MAX_ROWS))
}

/// The reader: everything the terminal prints goes into the ring until the
/// shell has ended and the terminal has gone quiet.
fn pump(inner: &Arc<Inner>) {
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        match inner.pty.read(&mut buf, Duration::from_millis(200)) {
            sys::Read::Data(n) => {
                let mut st = inner.lock();
                st.ring.push(&buf[..n]);
                st.last_output = Instant::now();
                st.printed = true;
                st.version += 1;
                drop(st);
                inner.cv.notify_all();
                // A program the shell left behind may print for ever; once
                // the shell is being closed nobody reads it any more.
                if inner.closing.load(Ordering::SeqCst) && inner.ended() {
                    break;
                }
            }
            sys::Read::Idle => {
                if inner.ended() {
                    break;
                }
            }
            // No reader on the other side: the end once the shell has
            // ended, a moment of nothing while it has not opened it yet.
            sys::Read::Closed => {
                if inner.ended() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// The waiter: parked until the shell ends, then says so.
fn reap(inner: &Arc<Inner>) {
    let code = inner.pty.wait();
    // A shell that was ended on purpose (the owner's button, the session's
    // end) has no exit worth saying: the hangup's code reads as a failure.
    let code = if inner.closing.load(Ordering::SeqCst) {
        None
    } else {
        code
    };
    {
        let mut st = inner.lock();
        st.ended = Some(code);
        st.version += 1;
    }
    inner.pty.release();
    inner.cv.notify_all();
}

/// The owner's shell with what makes it a terminal session: `$SHELL` from
/// `env` (zsh on a Mac, sh elsewhere, when it names none that is there),
/// started as a login shell so the owner's own PATH and aliases are
/// there. In a lockdown the shell runs inside the same sandbox the
/// agent's commands do.
pub fn program_for(env: &[String], lockdown: Option<&crate::lockdown::Lockdown>) -> Vec<String> {
    let named = env
        .iter()
        .rev()
        .find_map(|kv| kv.strip_prefix("SHELL="))
        .unwrap_or_default();
    let shell = [named, "/bin/zsh", "/bin/bash", "/bin/sh"]
        .into_iter()
        .find(|p| p.starts_with('/') && std::path::Path::new(p).is_file())
        .unwrap_or("/bin/sh")
        .to_string();
    let name = shell.rsplit('/').next().unwrap_or_default();
    let flag = if matches!(name, "zsh" | "bash" | "fish" | "ksh") {
        "-l"
    } else {
        "-i"
    };
    let mut program = Vec::new();
    if let Some(l) = lockdown
        && crate::lockdown::os_enforced()
    {
        program.extend([
            crate::lockdown::SANDBOX_EXEC.to_string(),
            "-p".to_string(),
            crate::lockdown::profile(l),
        ]);
    }
    program.push(shell);
    program.push(flag.to_string());
    program
}

/// `base` as a terminal session's environment: one value per name (the
/// last wins), a `TERM` the console's terminal speaks, and without
/// `GIT_TERMINAL_PROMPT=0` - the agent's commands cannot answer git's
/// questions, but here a person can.
pub fn terminal_env(base: &[String]) -> Vec<String> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut set = |key: &str, value: &str| match out.iter_mut().find(|(k, _)| k == key) {
        Some(slot) => slot.1 = value.to_string(),
        None => out.push((key.to_string(), value.to_string())),
    };
    for kv in base {
        if let Some((k, v)) = kv.split_once('=')
            && !k.is_empty()
            && k != "GIT_TERMINAL_PROMPT"
        {
            set(k, v);
        }
    }
    set("TERM", "xterm-256color");
    set("COLORTERM", "truecolor");
    set("HIVE_SHARED_TERMINAL", "1");
    out.into_iter().map(|(k, v)| format!("{k}={v}")).collect()
}

/// The bytes a named key sends: `enter`, `tab`, `esc`, `backspace`,
/// `space`, the arrows, and `ctrl+<letter>`.
pub fn key_bytes(name: &str) -> Option<Vec<u8>> {
    let name = name.trim().to_ascii_lowercase().replace(' ', "");
    let bytes: &[u8] = match name.as_str() {
        "enter" | "return" => b"\r",
        "tab" => b"\t",
        "esc" | "escape" => b"\x1b",
        "backspace" => b"\x7f",
        "space" => b" ",
        "up" => b"\x1b[A",
        "down" => b"\x1b[B",
        "right" => b"\x1b[C",
        "left" => b"\x1b[D",
        other => {
            let letter = other
                .strip_prefix("ctrl+")
                .or_else(|| other.strip_prefix("ctrl-"))
                .or_else(|| other.strip_prefix('^'))?;
            let mut chars = letter.chars();
            let c = chars.next()?;
            if chars.next().is_some() || !c.is_ascii_lowercase() {
                return None;
            }
            return Some(vec![c as u8 & 0x1f]);
        }
    };
    Some(bytes.to_vec())
}

/// Terminal output as text: escape sequences (colours, cursor movement,
/// window titles) are left out, a carriage return starts the line over
/// (so a progress bar reads as its last state), a backspace takes a
/// character back.
pub fn plain_text(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len());
    let mut line = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                // A control sequence: parameters, then one final byte.
                Some('[') => {
                    for d in chars.by_ref() {
                        if ('\x40'..='\x7e').contains(&d) {
                            break;
                        }
                    }
                }
                // An operating-system command (a window title): up to BEL
                // or the string terminator.
                Some(']') | Some('P') | Some('^') | Some('_') => {
                    while let Some(d) = chars.next() {
                        if d == '\x07' {
                            break;
                        }
                        if d == '\x1b' {
                            if chars.peek() == Some(&'\\') {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                // A character-set choice takes one more byte.
                Some('(') | Some(')') | Some('*') | Some('+') | Some('#') | Some('%') => {
                    chars.next();
                }
                _ => {}
            },
            // A return before a line feed is a line's end (a program that
            // writes its own CR LF gives two); alone it starts the line over.
            '\r' => {
                while chars.peek() == Some(&'\r') {
                    chars.next();
                }
                if chars.peek() != Some(&'\n') {
                    line.clear();
                }
            }
            '\n' => {
                out.push_str(line.trim_end());
                out.push('\n');
                line.clear();
            }
            '\x08' => {
                line.pop();
            }
            '\t' => line.push('\t'),
            c if c.is_control() => {}
            c => line.push(c),
        }
    }
    out.push_str(&line);
    out
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod sys {
    use super::Spec;
    use nix::errno::Errno;
    use nix::fcntl::{FcntlArg, FdFlag, OFlag, fcntl};
    use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
    use nix::pty::{OpenptyResult, Winsize, openpty};
    use nix::spawn::{PosixSpawnAttr, PosixSpawnFileActions, PosixSpawnFlags, posix_spawn};
    use nix::sys::signal::{SigSet, Signal, kill, killpg};
    use nix::sys::stat::Mode;
    use nix::sys::termios::{LocalFlags, Termios, tcgetattr};
    use nix::sys::wait::{WaitStatus, waitpid};
    use nix::unistd::{Pid, tcgetpgrp, ttyname};
    use std::ffi::CString;
    use std::os::fd::{AsFd, AsRawFd, OwnedFd};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    pub(super) const AVAILABLE: bool = true;

    /// The child starts a session of its own. nix does not name the flag;
    /// the values are the systems' own (`<spawn.h>`).
    #[cfg(target_os = "macos")]
    const SETSID: nix::libc::c_int = 0x0400;
    #[cfg(target_os = "linux")]
    const SETSID: nix::libc::c_int = nix::libc::POSIX_SPAWN_SETSID as nix::libc::c_int;
    /// macOS only: the child keeps no descriptor of this process but the
    /// three the file actions give it.
    #[cfg(target_os = "macos")]
    const CLOSE_OTHERS: nix::libc::c_int = 0x4000;
    #[cfg(target_os = "linux")]
    const CLOSE_OTHERS: nix::libc::c_int = 0;

    /// The spawned `/bin/sh` is the session's leader with no terminal yet.
    /// It goes to the folder, opens the terminal by name - the first one a
    /// session leader opens becomes its controlling terminal - on its
    /// three standard descriptors, and becomes the shell. (Where `/bin/sh`
    /// is bash it drops `PS1` and `PS2` from the environment on the way,
    /// as every non-interactive bash does; the shell that follows sets its
    /// prompt from its own startup files.)
    const BECOME: &str = r#"cd "$1" || exit 126; shift; exec 0<>"$0" 1>&0 2>&0; exec "$@""#;

    pub(super) enum Read {
        Data(usize),
        Idle,
        Closed,
    }

    pub(super) struct Pty {
        master: OwnedFd,
        /// This process's own handle on the terminal's other side, kept
        /// until the shell has ended: without it the terminal reads as
        /// closed in the moment before the shell has opened it.
        slave: Mutex<Option<OwnedFd>>,
        pid: Pid,
    }

    /// How often a terminal is asked for before giving up, with a pause
    /// that doubles from 10 ms: about a third of a second in all.
    const OPEN_TRIES: u32 = 6;

    /// A new pseudo-terminal of the given size, asked for again when the
    /// answer is no error a program is meant to see.
    ///
    /// Measured on macOS 27.0.1 with this module's own tests: eight
    /// processes that each opened eight terminals at the same moment had
    /// `openpty` fail with errno -6 in 24 of 96 process runs; one process
    /// with eight threads, and eight processes with one thread each, never
    /// did (0 of 64); with this retry none of 96 did. -6 is not in
    /// `errno.h`. It looks like one of the kernel's own "do the open
    /// again" codes reaching the caller, which is why asking again is the
    /// answer here, but that reading was not confirmed: the counts are
    /// what was measured.
    fn open_pair(size: &Winsize) -> Result<OpenptyResult, String> {
        let mut tried: u32 = 0;
        loop {
            let err = match openpty(size, None::<&Termios>) {
                Ok(pair) => return Ok(pair),
                Err(e) => e,
            };
            // Read at once, before anything else can change it.
            let raw = std::io::Error::last_os_error()
                .raw_os_error()
                .unwrap_or_default();
            tried += 1;
            let again = matches!(err, Errno::UnknownErrno | Errno::EINTR | Errno::EAGAIN);
            if again && tried < OPEN_TRIES {
                std::thread::sleep(Duration::from_millis(10u64 << (tried - 1)));
                continue;
            }
            return Err(if err == Errno::UnknownErrno {
                format!(
                    "open a terminal for the shell: the system answered with error {raw}, {tried} times in a row"
                )
            } else {
                format!("open a terminal for the shell: {err}")
            });
        }
    }

    fn c_string(s: &str) -> Result<CString, String> {
        CString::new(s).map_err(|_| format!("{s:?} holds a NUL byte"))
    }

    impl Pty {
        pub(super) fn open(spec: &Spec, cols: u16, rows: u16) -> Result<Pty, String> {
            let size = Winsize {
                ws_row: rows,
                ws_col: cols,
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            let pair = open_pair(&size)?;
            for fd in [&pair.master, &pair.slave] {
                fcntl(fd, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC))
                    .map_err(|e| format!("prepare the terminal: {e}"))?;
            }
            let flags = fcntl(&pair.master, FcntlArg::F_GETFL)
                .map_err(|e| format!("prepare the terminal: {e}"))?;
            fcntl(
                &pair.master,
                FcntlArg::F_SETFL(OFlag::from_bits_retain(flags) | OFlag::O_NONBLOCK),
            )
            .map_err(|e| format!("prepare the terminal: {e}"))?;
            let name = ttyname(&pair.slave).map_err(|e| format!("name the terminal: {e}"))?;

            let mut argv = vec![
                c_string("/bin/sh")?,
                c_string("-c")?,
                c_string(BECOME)?,
                c_string(&name.to_string_lossy())?,
                c_string(&spec.cwd.to_string_lossy())?,
            ];
            for arg in &spec.program {
                argv.push(c_string(arg)?);
            }
            let envp: Vec<CString> = spec
                .env
                .iter()
                .filter_map(|kv| CString::new(kv.as_str()).ok())
                .collect();

            let mut actions =
                PosixSpawnFileActions::init().map_err(|e| format!("prepare the shell: {e}"))?;
            actions
                .add_open(0, "/dev/null", OFlag::O_RDWR, Mode::empty())
                .and_then(|()| actions.add_dup2(0, 1))
                .and_then(|()| actions.add_dup2(0, 2))
                .map_err(|e| format!("prepare the shell: {e}"))?;
            // What Rust's own spawn gives a child: no signal blocked, and
            // the ones this process ignores or handles back at their
            // defaults (an ignored SIGPIPE would be inherited, and
            // `yes | head` in the shell would never end).
            let mut defaults = SigSet::empty();
            for signal in [
                Signal::SIGPIPE,
                Signal::SIGINT,
                Signal::SIGQUIT,
                Signal::SIGTERM,
                Signal::SIGHUP,
                Signal::SIGTSTP,
                Signal::SIGTTIN,
                Signal::SIGTTOU,
                Signal::SIGCHLD,
                Signal::SIGWINCH,
            ] {
                defaults.add(signal);
            }
            let mut attr = PosixSpawnAttr::init().map_err(|e| format!("prepare the shell: {e}"))?;
            attr.set_sigdefault(&defaults)
                .and_then(|()| attr.set_sigmask(&SigSet::empty()))
                .and_then(|()| {
                    attr.set_flags(
                        PosixSpawnFlags::POSIX_SPAWN_SETSIGDEF
                            | PosixSpawnFlags::POSIX_SPAWN_SETSIGMASK
                            | PosixSpawnFlags::from_bits_retain(SETSID | CLOSE_OTHERS),
                    )
                })
                .map_err(|e| format!("prepare the shell: {e}"))?;
            let pid = posix_spawn(c"/bin/sh", &actions, &attr, &argv, &envp)
                .map_err(|e| format!("start the shell: {e}"))?;
            Ok(Pty {
                master: pair.master,
                slave: Mutex::new(Some(pair.slave)),
                pid,
            })
        }

        pub(super) fn read(&self, buf: &mut [u8], wait: Duration) -> Read {
            let mut fds = [PollFd::new(self.master.as_fd(), PollFlags::POLLIN)];
            let wait = PollTimeout::try_from(wait).unwrap_or(PollTimeout::MAX);
            match poll(&mut fds, wait) {
                Ok(0) | Err(Errno::EINTR) => return Read::Idle,
                Ok(_) => {}
                Err(_) => return Read::Closed,
            }
            match nix::unistd::read(&self.master, buf) {
                Ok(0) => Read::Closed,
                Ok(n) => Read::Data(n),
                Err(Errno::EAGAIN) | Err(Errno::EINTR) => Read::Idle,
                Err(_) => Read::Closed,
            }
        }

        pub(super) fn write(&self, mut bytes: &[u8]) -> Result<(), String> {
            let deadline = Instant::now() + Duration::from_secs(3);
            while !bytes.is_empty() {
                match nix::unistd::write(&self.master, bytes) {
                    Ok(n) => bytes = &bytes[n..],
                    Err(Errno::EINTR) => {}
                    Err(Errno::EAGAIN) => {
                        if Instant::now() >= deadline {
                            return Err(
                                "the terminal is not taking what is typed (the program in front does not read it)"
                                    .to_string(),
                            );
                        }
                        let mut fds = [PollFd::new(self.master.as_fd(), PollFlags::POLLOUT)];
                        let _ = poll(&mut fds, PollTimeout::from(100u16));
                    }
                    Err(e) => return Err(format!("type into the terminal: {e}")),
                }
            }
            Ok(())
        }

        pub(super) fn resize(&self, cols: u16, rows: u16) {
            let size = Winsize {
                ws_row: rows,
                ws_col: cols,
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            // SAFETY: the descriptor is this terminal's and stays open for
            // the call; TIOCSWINSZ reads one `winsize`, which `size` is and
            // which outlives the call.
            unsafe {
                nix::libc::ioctl(
                    self.master.as_raw_fd(),
                    nix::libc::TIOCSWINSZ as _,
                    &size as *const Winsize,
                );
            }
        }

        /// The process group in front of the terminal when it is not the
        /// shell's own.
        fn front_group(&self) -> Option<Pid> {
            tcgetpgrp(&self.master)
                .ok()
                .filter(|group| group.as_raw() > 0 && *group != self.pid)
        }

        pub(super) fn front(&self) -> String {
            match self.front_group() {
                Some(group) => {
                    let name = process_name(group.as_raw());
                    if name.is_empty() {
                        "a program".to_string()
                    } else {
                        name
                    }
                }
                None => String::new(),
            }
        }

        /// A program that reads a line without showing it has the echo off
        /// and line input on; a shell's own line editor has both off.
        pub(super) fn hidden(&self) -> bool {
            tcgetattr(&self.master).is_ok_and(|modes| {
                !modes.local_flags.contains(LocalFlags::ECHO)
                    && modes.local_flags.contains(LocalFlags::ICANON)
            })
        }

        /// Parks until the shell has ended; its exit code, 128 plus the
        /// signal for one that was killed.
        pub(super) fn wait(&self) -> Option<i32> {
            loop {
                match waitpid(self.pid, None) {
                    Ok(WaitStatus::Exited(_, code)) => return Some(code),
                    Ok(WaitStatus::Signaled(_, signal, _)) => return Some(128 + signal as i32),
                    Ok(_) | Err(Errno::EINTR) => {}
                    Err(_) => return None,
                }
            }
        }

        /// Lets go of this process's handle on the terminal, so the reader
        /// sees its end.
        pub(super) fn release(&self) {
            self.slave.lock().unwrap_or_else(|e| e.into_inner()).take();
        }

        pub(super) fn hangup(&self) {
            if let Some(group) = self.front_group() {
                let _ = killpg(group, Signal::SIGHUP);
            }
            let _ = kill(self.pid, Signal::SIGHUP);
            // A stopped shell does not act on a hangup until it goes on.
            let _ = kill(self.pid, Signal::SIGCONT);
        }

        pub(super) fn kill(&self) {
            if let Some(group) = self.front_group() {
                let _ = killpg(group, Signal::SIGKILL);
            }
            let _ = killpg(self.pid, Signal::SIGKILL);
        }
    }

    #[cfg(target_os = "macos")]
    fn process_name(pid: i32) -> String {
        let mut buf = [0u8; 256];
        // SAFETY: the buffer outlives the call and the length passed is its
        // own; proc_name writes at most that many bytes and returns how
        // many it wrote.
        let n = unsafe { nix::libc::proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        if n <= 0 {
            return String::new();
        }
        String::from_utf8_lossy(&buf[..(n as usize).min(buf.len())]).into_owned()
    }

    #[cfg(target_os = "linux")]
    fn process_name(pid: i32) -> String {
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .map(|name| name.trim().to_string())
            .unwrap_or_default()
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod sys {
    use super::Spec;
    use std::time::Duration;

    pub(super) const AVAILABLE: bool = false;

    pub(super) enum Read {
        Data(usize),
        Idle,
        Closed,
    }

    /// No pseudo-terminal here: a shell is never opened, so none of this
    /// is reached; it is what lets the rest compile.
    pub(super) struct Pty;

    impl Pty {
        pub(super) fn open(_spec: &Spec, _cols: u16, _rows: u16) -> Result<Pty, String> {
            if AVAILABLE {
                Ok(Pty)
            } else {
                Err(super::UNAVAILABLE.to_string())
            }
        }

        pub(super) fn read(&self, buf: &mut [u8], _wait: Duration) -> Read {
            match buf.len() {
                0 => Read::Idle,
                usize::MAX => Read::Data(0),
                _ => Read::Closed,
            }
        }

        pub(super) fn write(&self, _bytes: &[u8]) -> Result<(), String> {
            Err(super::UNAVAILABLE.to_string())
        }

        pub(super) fn resize(&self, _cols: u16, _rows: u16) {}

        pub(super) fn front(&self) -> String {
            String::new()
        }

        pub(super) fn hidden(&self) -> bool {
            false
        }

        pub(super) fn wait(&self) -> Option<i32> {
            None
        }

        pub(super) fn release(&self) {}

        pub(super) fn hangup(&self) {}

        pub(super) fn kill(&self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_keeps_the_last_bytes_and_counts_the_rest() {
        let mut ring = Ring::new(0, b"", 8);
        ring.push(b"abcdef");
        assert_eq!((ring.start, ring.end()), (0, 6));
        ring.push(b"ghij");
        assert_eq!((ring.start, ring.end()), (2, 10));
        // From an offset it holds: the bytes from there, no reset.
        assert_eq!(
            ring.read(Some(6), 100),
            Chunk {
                at: 6,
                data: b"ghij".to_vec(),
                reset: false
            }
        );
        // At the end: nothing new.
        assert_eq!(ring.read(Some(10), 100).data, b"");
        assert!(!ring.read(Some(10), 100).reset);
        // From one that is gone, from none, or from past the end (the hub
        // restarted and counts from zero again): what is kept, from a
        // clear screen.
        for since in [Some(0), None, Some(99)] {
            assert_eq!(
                ring.read(since, 100),
                Chunk {
                    at: 2,
                    data: b"cdefghij".to_vec(),
                    reset: true
                },
                "{since:?}"
            );
        }
        // No more than asked for at once.
        assert_eq!(ring.read(Some(2), 3).data, b"cde");
        assert_eq!(ring.tail_from(4, 3), b"hij");
        assert_eq!(ring.tail_from(0, 100), b"cdefghij");
        assert_eq!(ring.tail_from(50, 100), b"");
    }

    #[test]
    fn a_new_ring_carries_the_earlier_shells_screen_and_offsets() {
        let ring = Ring::new(100, b"0123456789", 4);
        assert_eq!((ring.start, ring.end()), (96, 100));
        assert_eq!(ring.read(Some(96), 100).data, b"6789");
        // More scrollback than offsets could account for is cut to them.
        let ring = Ring::new(2, b"abcdef", 100);
        assert_eq!((ring.start, ring.end()), (0, 2));
        assert_eq!(ring.read(None, 100).data, b"ef");
    }

    #[test]
    fn plain_text_reads_as_the_screen_did() {
        // Colours and cursor movement go; the words stay.
        assert_eq!(
            plain_text(b"\x1b[1m\x1b[32mok\x1b[0m 3 passed\x1b[K\r\n"),
            "ok 3 passed\n"
        );
        // A window title and bracketed paste are not words.
        assert_eq!(
            plain_text(b"\x1b]0;demo-lib\x07\x1b[?2004h$ ls\r\n"),
            "$ ls\n"
        );
        assert_eq!(plain_text(b"\x1b]0;title\x1b\\$ "), "$ ");
        // A progress bar reads as its last state.
        assert_eq!(plain_text(b"10%\r50%\r100%\r\ndone\r\n"), "100%\ndone\n");
        // A program's own CR LF behind the terminal's is one line end.
        assert_eq!(plain_text(b"one\r\r\ntwo\r\n"), "one\ntwo\n");
        // A backspace takes a character back; other controls are dropped.
        assert_eq!(plain_text(b"gti\x08\x08it\x07 status"), "git status");
        // zsh's mark for a line without an end, then its prompt.
        assert_eq!(
            plain_text(b"\x1b[1m\x1b[7m%\x1b[27m\x1b[1m\x1b[0m    \r \r\r\x1b[0m\x1b[Jmac% \x1b[K"),
            "mac% "
        );
        // A line that is still open stays open.
        assert_eq!(plain_text(b"Enter OTP: "), "Enter OTP: ");
        // Bytes cut in the middle of a character do not panic.
        assert_eq!(plain_text(&"é".as_bytes()[..1]), "\u{fffd}");
    }

    #[test]
    fn keys_have_their_bytes() {
        assert_eq!(key_bytes("enter"), Some(b"\r".to_vec()));
        assert_eq!(key_bytes("Ctrl+C"), Some(vec![3]));
        assert_eq!(key_bytes("ctrl-d"), Some(vec![4]));
        assert_eq!(key_bytes("^z"), Some(vec![26]));
        assert_eq!(key_bytes(" Esc "), Some(vec![27]));
        assert_eq!(key_bytes("up"), Some(b"\x1b[A".to_vec()));
        assert_eq!(key_bytes("tab"), Some(b"\t".to_vec()));
        assert_eq!(key_bytes("ctrl+cc"), None);
        assert_eq!(key_bytes("ctrl+1"), None);
        assert_eq!(key_bytes("f5"), None);
        assert_eq!(key_bytes(""), None);
    }

    #[test]
    fn a_terminals_environment_lets_a_person_answer() {
        let env = terminal_env(&[
            "PATH=/a".to_string(),
            "GIT_TERMINAL_PROMPT=0".to_string(),
            "TERM=dumb".to_string(),
            "PATH=/b".to_string(),
            "=odd".to_string(),
            "noequals".to_string(),
        ]);
        assert_eq!(
            env,
            vec![
                "PATH=/b",
                "TERM=xterm-256color",
                "COLORTERM=truecolor",
                "HIVE_SHARED_TERMINAL=1"
            ]
        );
    }

    #[test]
    fn the_shell_is_the_owners_when_it_is_there() {
        let sh = program_for(&["SHELL=/bin/sh".to_string()], None);
        assert_eq!(sh, vec!["/bin/sh", "-i"]);
        // A shell that is not on this machine falls back to one that is.
        let fallback = program_for(&["SHELL=/nonexistent/fish".to_string()], None);
        assert!(std::path::Path::new(&fallback[0]).is_file(), "{fallback:?}");
        assert_eq!(fallback.len(), 2);
        let none = program_for(&[], None);
        assert!(none[0].starts_with('/'), "{none:?}");
    }

    #[test]
    fn sizes_stay_within_what_a_terminal_can_be() {
        assert_eq!(clamp(0, 0), (DEFAULT_COLS, DEFAULT_ROWS));
        assert_eq!(clamp(5, 2), (20, 5));
        assert_eq!(clamp(9000, 9000), (MAX_COLS, MAX_ROWS));
        assert_eq!(clamp(120, 40), (120, 40));
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod live_tests {
    use super::*;
    use std::path::Path;

    /// A plain `sh` with a prompt of its own, so no test waits on the
    /// machine's shell setup. The prompt is set through `env`: one in the
    /// environment itself does not survive the way in (see `BECOME`).
    pub(crate) fn spec(dir: &Path) -> Spec {
        Spec {
            cwd: dir.to_path_buf(),
            env: vec![
                "PATH=/usr/bin:/bin".to_string(),
                "TERM=xterm-256color".to_string(),
                format!("HOME={}", dir.display()),
            ],
            program: ["/usr/bin/env", "PS1=ready> ", "/bin/sh", "-i"]
                .map(str::to_string)
                .to_vec(),
            cols: 80,
            rows: 24,
            origin: 0,
            scrollback: Vec::new(),
        }
    }

    /// The terminal's text once `done` holds, within a generous time: a
    /// loaded machine may take seconds to start a shell.
    fn text_when(shell: &Shell, what: &str, done: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let text = shell.text_since(0);
            if done(&text) {
                return text;
            }
            assert!(
                Instant::now() < deadline,
                "the terminal never showed {what}; it holds: {text:?}"
            );
            let seen = shell.version();
            shell.wait_change(seen, Duration::from_millis(100));
        }
    }

    fn when(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done() {
            assert!(Instant::now() < deadline, "never: {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn what_is_typed_runs_in_the_folder_and_what_it_prints_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("marker-file.txt"), "x").unwrap();
        let shell = Shell::open(spec(dir.path())).unwrap();
        text_when(&shell, "its prompt", |t| t.contains("ready> "));
        assert!(shell.is_open());
        assert!(shell.at_prompt());
        let before = shell.at();
        shell.write(b"ls; echo code=$?\r").unwrap();
        let text = text_when(&shell, "the listing", |t| t.contains("code=0"));
        assert!(text.contains("marker-file.txt"), "{text:?}");
        // The offsets count every byte printed, and a viewer that has the
        // first part gets the rest alone.
        assert!(shell.at() > before);
        let rest = shell.read_from(Some(before), CHUNK);
        assert_eq!(rest.at, before);
        assert!(!rest.reset);
        assert!(plain_text(&rest.data).contains("marker-file.txt"));
        // A viewer that starts now gets the screen from its top.
        let all = shell.read_from(None, CHUNK);
        assert!(all.reset);
        assert_eq!(all.at, 0);
        // Once the prompt is back and the terminal is still, the status
        // names the same end as the ring.
        let settled = shell.settle(before, Duration::from_secs(20), &|| false);
        assert_eq!(settled.why, Why::Prompt, "{settled:?}");
        let status = shell.status();
        assert!(status.open && status.front.is_empty() && !status.hidden && !status.agent);
        assert_eq!((status.cols, status.rows, status.at), (80, 24, settled.at));
    }

    /// A shell is typed into once its prompt is up: what is typed then
    /// shows once, as the shell echoes it, not twice.
    #[test]
    fn a_shell_that_just_started_is_ready_once_its_prompt_is_up() {
        let dir = tempfile::tempdir().unwrap();
        let shell = Shell::open(spec(dir.path())).unwrap();
        shell.ready(Duration::from_secs(30), &|| false);
        let text = shell.text_since(0);
        assert!(text.contains("ready> "), "the prompt is up: {text:?}");
        let from = shell.at();
        shell.write(b"echo typed-$((40+2))\r").unwrap();
        let settled = shell.settle(from, Duration::from_secs(20), &|| false);
        assert_eq!(settled.why, Why::Prompt, "{settled:?}");
        assert_eq!(
            settled.text.matches("echo typed-$((40+2))").count(),
            1,
            "{:?}",
            settled.text
        );
        assert!(
            settled.text.lines().any(|l| l == "typed-42"),
            "{:?}",
            settled.text
        );
        // A shell at rest is ready at once, and so is one that has ended
        // or a wait that was stopped.
        let began = Instant::now();
        shell.ready(Duration::from_secs(30), &|| false);
        shell.close();
        shell.ready(Duration::from_secs(30), &|| false);
        let fresh = Shell::open(spec(dir.path())).unwrap();
        fresh.ready(Duration::from_secs(30), &|| true);
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "{:?}",
            began.elapsed()
        );
    }

    #[test]
    fn a_program_in_front_is_named_and_ctrl_c_ends_it() {
        let dir = tempfile::tempdir().unwrap();
        let shell = Shell::open(spec(dir.path())).unwrap();
        text_when(&shell, "its prompt", |t| t.contains("ready> "));
        shell.write(b"sleep 600\r").unwrap();
        when("sleep in front", || shell.status().front == "sleep");
        assert!(!shell.at_prompt());
        // Ctrl+C reaches the program because the terminal is the shell's
        // controlling one.
        shell.write(&key_bytes("ctrl+c").unwrap()).unwrap();
        when("the shell in front again", || shell.at_prompt());
        shell.write(b"echo still-here\r").unwrap();
        text_when(&shell, "the shell's answer", |t| {
            t.lines().any(|l| l == "still-here")
        });
    }

    #[test]
    fn a_prompt_that_hides_what_is_typed_says_so_and_keeps_it_off_the_screen() {
        let dir = tempfile::tempdir().unwrap();
        let shell = Shell::open(spec(dir.path())).unwrap();
        text_when(&shell, "its prompt", |t| t.contains("ready> "));
        // What a password prompt does: echo off, then read a line.
        shell
            .write(b"stty -echo; printf 'Password: '; read secret; stty echo; echo; echo got=${#secret}\r")
            .unwrap();
        text_when(&shell, "the password prompt", |t| t.ends_with("Password: "));
        when("the terminal reading without echo", || {
            shell.status().hidden
        });
        let settled = shell.settle(shell.at(), Duration::from_secs(20), &|| false);
        assert_eq!(settled.why, Why::Hidden);
        shell.write(b"hunter2\r").unwrap();
        let text = text_when(&shell, "the read's result", |t| t.contains("got=7"));
        assert!(!text.contains("hunter2"), "{text:?}");
        when("echo back on", || !shell.status().hidden);
    }

    #[test]
    fn a_program_that_asks_and_one_that_ends_settle_differently() {
        let dir = tempfile::tempdir().unwrap();
        let shell = Shell::open(spec(dir.path())).unwrap();
        text_when(&shell, "its prompt", |t| t.contains("ready> "));
        // Back at the prompt: what it printed, and the shell in front.
        let from = shell.at();
        shell.write(b"echo one; echo two\r").unwrap();
        let settled = shell.settle(from, Duration::from_secs(20), &|| false);
        assert_eq!(settled.why, Why::Prompt, "{settled:?}");
        assert!(settled.text.contains("one\ntwo\n"), "{settled:?}");
        assert_eq!(settled.front, "");
        assert_eq!(settled.at, shell.at());
        // A question left open by a program that then waits. The program
        // is a child of the shell: the shell's own `read` leaves the shell
        // in front, and that reads as its prompt.
        let from = shell.at();
        shell
            .write(b"sh -c 'printf \"Enter OTP: \"; read code; echo otp=$code'\r")
            .unwrap();
        let settled = shell.settle(from, Duration::from_secs(20), &|| false);
        assert_eq!(settled.why, Why::Asks, "{settled:?}");
        assert!(settled.text.ends_with("Enter OTP: "), "{settled:?}");
        // Its name is the system's: `sh` here, `bash` where sh is bash.
        assert!(!settled.front.is_empty(), "{settled:?}");
        shell.write(b"482913\r").unwrap();
        let settled = shell.settle(settled.at, Duration::from_secs(20), &|| false);
        assert_eq!(settled.why, Why::Prompt, "{settled:?}");
        assert!(settled.text.contains("otp=482913"), "{settled:?}");
        // One that neither ends nor asks is still running when time is up;
        // a cancelled wait comes back at once.
        let from = shell.at();
        shell.write(b"sleep 600\r").unwrap();
        let settled = shell.settle(from, Duration::from_millis(900), &|| false);
        assert_eq!(settled.why, Why::Running, "{settled:?}");
        assert_eq!(settled.front, "sleep");
        let settled = shell.settle(from, Duration::from_secs(60), &|| true);
        assert_eq!(settled.why, Why::Cancelled);
        // A look takes no time and says what is in front now.
        let looked = shell.look(from);
        assert_eq!((looked.why, looked.front.as_str()), (Why::Running, "sleep"));
        shell.write(&key_bytes("ctrl+c").unwrap()).unwrap();
        when("the shell in front again", || shell.at_prompt());
        let looked = shell.look(from);
        assert_eq!((looked.why, looked.front.as_str()), (Why::Prompt, ""));
        assert_eq!(looked.at, shell.at());
        shell.write(b"exit\r").unwrap();
        when("the shell's end", || !shell.is_open());
        assert_eq!(shell.look(from).why, Why::Ended);
    }

    #[test]
    fn a_resize_reaches_the_program_and_the_agents_typing_shows() {
        let dir = tempfile::tempdir().unwrap();
        let shell = Shell::open(spec(dir.path())).unwrap();
        text_when(&shell, "its prompt", |t| t.contains("ready> "));
        let seen = shell.version();
        shell.resize(132, 43);
        assert!(shell.version() > seen);
        let status = shell.status();
        assert_eq!((status.cols, status.rows), (132, 43));
        shell.write(b"stty size\r").unwrap();
        text_when(&shell, "the new size", |t| t.lines().any(|l| l == "43 132"));
        // The same size again is no change.
        let seen = shell.version();
        shell.resize(132, 43);
        assert_eq!(shell.version(), seen);
        {
            let _typing = shell.agent_typing();
            assert!(shell.status().agent);
            assert!(shell.version() > seen);
        }
        assert!(!shell.status().agent);
    }

    #[test]
    fn exit_ends_the_shell_with_its_code_and_the_next_one_carries_on_the_offsets() {
        let dir = tempfile::tempdir().unwrap();
        let shell = Shell::open(spec(dir.path())).unwrap();
        text_when(&shell, "its prompt", |t| t.contains("ready> "));
        shell.write(b"echo last-words; exit 7\r").unwrap();
        when("the shell's end", || !shell.is_open());
        let status = shell.status();
        assert_eq!((status.open, status.exit), (false, Some(7)));
        assert!(!shell.at_prompt());
        assert_eq!(shell.write(b"ls\r"), Err("the shell has ended".to_string()));
        let settled = shell.settle(0, Duration::from_secs(5), &|| false);
        assert_eq!(settled.why, Why::Ended);
        assert!(settled.text.contains("last-words"), "{settled:?}");
        // The next shell of the session starts where this one stopped: a
        // viewer that has everything gets only what is new, and one that
        // starts fresh sees the earlier screen first.
        let (start, kept) = shell.scrollback();
        let end = shell.at();
        assert_eq!(start + kept.len() as u64, end);
        let mut next = spec(dir.path());
        next.origin = end;
        next.scrollback = kept;
        let next = Shell::open(next).unwrap();
        when("the next shell's prompt", || next.at() > end);
        let fresh = next.read_from(Some(end), CHUNK);
        assert_eq!((fresh.at, fresh.reset), (end, false));
        assert!(!plain_text(&fresh.data).contains("last-words"));
        let whole = next.read_from(None, CHUNK);
        assert_eq!((whole.at, whole.reset), (start, true));
        assert!(plain_text(&whole.data).contains("last-words"));
    }

    #[test]
    fn closing_ends_the_shell_and_the_program_in_front() {
        let dir = tempfile::tempdir().unwrap();
        let shell = Shell::open(spec(dir.path())).unwrap();
        text_when(&shell, "its prompt", |t| t.contains("ready> "));
        shell
            .write(b"sh -c 'echo pid=$$; exec sleep 600'\r")
            .unwrap();
        let text = text_when(&shell, "the program's pid", |t| {
            t.lines().any(|l| l.starts_with("pid=") && l.len() > 4)
        });
        let pid: i32 = text
            .lines()
            .find_map(|l| l.strip_prefix("pid="))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        when("sleep in front", || shell.status().front == "sleep");
        shell.close();
        assert!(!shell.is_open());
        when("the program gone", || {
            !hive_cli::procs::list_processes()
                .iter()
                .any(|p| p.pid == pid)
        });
        // Closing twice is harmless.
        shell.close();
    }

    #[test]
    fn a_shell_is_not_started_where_it_cannot_run() {
        let dir = tempfile::tempdir().unwrap();
        let mut gone = spec(dir.path());
        gone.cwd = dir.path().join("not-there");
        let err = Shell::open(gone).err().unwrap();
        assert!(err.contains("is not there to start a shell in"), "{err}");
        let mut none = spec(dir.path());
        none.program.clear();
        assert_eq!(Shell::open(none).err().unwrap(), "no shell to start");
        // A program that is not there ends at once; the shell says so
        // instead of hanging.
        let mut missing = spec(dir.path());
        missing.program = vec!["/nonexistent/hive-test-shell".to_string()];
        let shell = Shell::open(missing).unwrap();
        when("its end", || !shell.is_open());
        assert_ne!(shell.status().exit, Some(0));
    }
}
