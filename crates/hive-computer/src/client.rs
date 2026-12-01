//! The running helper: `hive-computer-use serve`, one JSON object per line
//! each way (`docs/design/computer-use.md` section 3.1), as a [`Desktop`].
//!
//! The helper is a child of this process and never outlives the value that
//! started it: `stop`, `Drop` and every broken exchange end it by its pid.
//! Nothing here writes a log line, and no error names what was typed or
//! what a screenshot held.

use crate::desktop::{
    Acted, App, Button, CONSENT_TIMEOUT_S, Consent, ConsentAsk, DEFAULT_MAX_SIDE, Desktop,
    MAX_TYPE_CHARS, PROTOCOL, Probe, Refusal, Reply, Shot, Status, code,
};
use crate::helper::{HelperState, inspect, paths};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

/// The longest line the helper may answer with. A screenshot is under half
/// a MiB of base64.
const MAX_LINE: usize = 2 * 1024 * 1024;

/// How many of the helper's lines may wait unread: it answers one request
/// at a time, so more than a few is a helper that talks unasked, and it
/// waits at its pipe instead of filling this process's memory.
const UNREAD_LINES: usize = 8;

/// The longest line sent to the helper: under the 16 KiB a pipe holds at
/// least. A `type` at its limit is 12 KiB at most.
const MAX_REQUEST: usize = 15 * 1024;

/// What the helper says about itself when it starts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    #[serde(default)]
    pub protocol: u32,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub pid: i64,
    /// macOS holds the helper responsible for itself, so the permissions it
    /// uses are its own.
    #[serde(default)]
    pub self_responsible: bool,
    #[serde(default)]
    pub macos: String,
    /// The path of the program that started it.
    #[serde(default)]
    pub parent: String,
}

/// The closed-loop test on the helper's own window: what worked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    #[serde(default)]
    pub capture: bool,
    #[serde(default)]
    pub click: bool,
    #[serde(default)]
    pub r#type: bool,
    #[serde(default)]
    pub key: bool,
    #[serde(default)]
    pub detail: String,
}

/// How long each kind of request may take. The tests shorten them.
#[derive(Debug, Clone, Copy)]
struct Limits {
    /// `hello`, `status`, `apps`, `probe`, `focus`.
    quick: Duration,
    screenshot: Duration,
    /// `click`, `scroll`, `key`.
    act: Duration,
    typing: Duration,
    /// On top of the consent window's own time.
    consent_slack: Duration,
    request: Duration,
    check: Duration,
    /// How often a waiting `consent` asks whether the turn was cancelled.
    poll: Duration,
    /// How long a helper told to stop has before it is killed.
    stop: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            quick: Duration::from_secs(10),
            screenshot: Duration::from_secs(30),
            act: Duration::from_secs(20),
            typing: Duration::from_secs(120),
            consent_slack: Duration::from_secs(15),
            request: Duration::from_secs(150),
            check: Duration::from_secs(90),
            poll: Duration::from_millis(100),
            stop: Duration::from_secs(1),
        }
    }
}

enum Line {
    Text(Vec<u8>),
    TooLong,
}

/// The helper, started and answering.
pub struct HelperDesktop {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    lines: Receiver<Line>,
    hello: Hello,
    next_id: u64,
    limits: Limits,
}

fn gone(message: impl Into<String>) -> Refusal {
    Refusal::new(code::HELPER_GONE, message)
}

/// Why a helper in this state is not started, in words for the model and
/// the owner.
fn not_ready(state: HelperState, detail: &str) -> String {
    match state {
        HelperState::Missing | HelperState::Ready => "the helper is not set up: open Settings, Computer use, Set up - or run `hive computer setup`".to_string(),
        HelperState::Differs => "the helper that is installed is not the one this Hive builds: open Settings, Computer use, Set up again - or run `hive computer setup`".to_string(),
        HelperState::NoToolchain => "the helper is not set up and this Mac has no Swift compiler to build it with: run `xcode-select --install`, then `hive computer setup`".to_string(),
        HelperState::Failed if detail.trim().is_empty() => "the helper cannot be used".to_string(),
        HelperState::Failed => format!("the helper cannot be used: {}", detail.trim()),
    }
}

/// `program`, to be run in `dir` with a clean environment and its stdin and
/// stdout as pipes.
fn command(program: &Path, dir: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear();
    for name in ["HOME", "USER", "LOGNAME", "TMPDIR", "LANG"] {
        if let Some(value) = std::env::var_os(name) {
            cmd.env(name, value);
        }
    }
    cmd.env("PATH", "/usr/bin:/bin")
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    cmd
}

/// Reads the helper's lines into `tx` until its output ends, a line is
/// over [`MAX_LINE`], or nobody listens.
fn read_lines(out: impl Read, tx: SyncSender<Line>) {
    let mut reader = BufReader::with_capacity(64 * 1024, out);
    loop {
        let mut line = Vec::new();
        let limit = MAX_LINE as u64 + 1;
        match (&mut reader).take(limit).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if line.last() != Some(&b'\n') {
            // Cut by the cap, or the output ended inside a line.
            if line.len() > MAX_LINE {
                let _ = tx.send(Line::TooLong);
            }
            return;
        }
        line.pop();
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if tx.send(Line::Text(line)).is_err() {
            return;
        }
    }
}

impl HelperDesktop {
    /// [`HelperDesktop::start`], after making sure that what is installed
    /// is what this Hive builds ([`crate::helper::verified`]) and not
    /// whatever sits in the folder with a record that says so. A helper
    /// that is not set up is not built here: that is `setup`'s.
    pub fn start_verified(home: &str) -> Reply<HelperDesktop> {
        let helper = inspect(home);
        if helper.state != HelperState::Ready {
            return Err(Refusal::new(
                code::NO_HELPER,
                not_ready(helper.state, &helper.detail),
            ));
        }
        let same = crate::helper::verified(home).map_err(|e| {
            Refusal::new(
                code::NO_HELPER,
                format!("the helper could not be compared with the one this Hive builds: {e:#}"),
            )
        })?;
        if !same {
            // Left where it is, for the owner to see and to set up again.
            return Err(Refusal::new(
                code::NO_HELPER,
                not_ready(HelperState::Differs, ""),
            ));
        }
        Self::start(home)
    }

    /// Starts the helper installed under `home` and checks that it is the
    /// program this crate speaks to, acting with its own permissions.
    pub fn start(home: &str) -> Reply<HelperDesktop> {
        let helper = inspect(home);
        if helper.state != HelperState::Ready {
            return Err(Refusal::new(
                code::NO_HELPER,
                not_ready(helper.state, &helper.detail),
            ));
        }
        let paths = paths(home);
        let mut cmd = command(&paths.binary, &paths.root);
        cmd.arg("serve");
        Self::launch(cmd, Limits::default())
    }

    /// Starts `cmd` as the helper and greets it.
    fn launch(mut cmd: Command, limits: Limits) -> Reply<HelperDesktop> {
        let mut child = cmd.spawn().map_err(|e| {
            Refusal::new(
                code::FAILED,
                format!("the helper could not be started: {e}"),
            )
        })?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let (tx, lines) = mpsc::sync_channel(UNREAD_LINES);
        let mut helper = HelperDesktop {
            child: Some(child),
            stdin,
            lines,
            hello: Hello::default(),
            next_id: 1,
            limits,
        };
        let reader = stdout.and_then(|out| {
            thread::Builder::new()
                .name("hive-computer-helper".to_string())
                .spawn(move || read_lines(out, tx))
                .ok()
        });
        if reader.is_none() || helper.stdin.is_none() {
            helper.end(false);
            return Err(Refusal::new(
                code::FAILED,
                "the helper could not be started: no pipe to it",
            ));
        }
        let hello: Hello = match helper.ask("hello", Map::new(), limits.quick) {
            Ok(hello) => hello,
            Err(refusal) => {
                helper.end(false);
                return Err(refusal);
            }
        };
        if hello.protocol != PROTOCOL {
            helper.end(false);
            return Err(Refusal::new(
                code::FAILED,
                format!(
                    "the helper speaks protocol {} and this Hive speaks {PROTOCOL}: set the helper up again (`hive computer setup`)",
                    hello.protocol
                ),
            ));
        }
        if !hello.self_responsible {
            helper.end(false);
            return Err(Refusal::new(
                code::FAILED,
                "macOS does not hold the helper responsible for itself, so it would act with another program's permissions; it was stopped",
            ));
        }
        helper.hello = hello;
        Ok(helper)
    }

    /// What the helper said when it started.
    pub fn hello(&self) -> &Hello {
        &self.hello
    }

    /// Ends the helper: asked first when `polite`, killed by its pid and
    /// reaped either way. Safe to call twice.
    fn end(&mut self, polite: bool) {
        let Some(mut child) = self.child.take() else {
            self.stdin = None;
            return;
        };
        if polite && let Some(stdin) = self.stdin.as_mut() {
            let line = format!("{{\"id\":{},\"op\":\"stop\"}}\n", self.next_id);
            let _ = stdin.write_all(line.as_bytes());
            let _ = stdin.flush();
        }
        // Closing its input ends a helper that listens.
        self.stdin = None;
        if polite {
            let until = Instant::now() + self.limits.stop;
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(10)),
                    _ => break,
                }
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    }

    /// One request and its reply, as the type the op answers with.
    fn ask<T: DeserializeOwned>(
        &mut self,
        op: &str,
        args: Map<String, Value>,
        limit: Duration,
    ) -> Reply<T> {
        let reply = self.call(op, args, limit, None)?;
        self.read(op, reply)
    }

    fn read<T: DeserializeOwned>(&mut self, op: &str, reply: Value) -> Reply<T> {
        // The parse error is not quoted: it can carry a piece of the reply.
        serde_json::from_value(reply).map_err(|_| {
            self.end(false);
            gone(format!(
                "the helper's answer to `{op}` was not understood; it was stopped"
            ))
        })
    }

    /// Sends one request and waits for its reply: the reply's object when
    /// `ok`, the helper's refusal when not. Anything else ends the helper.
    fn call(
        &mut self,
        op: &str,
        mut args: Map<String, Value>,
        limit: Duration,
        cancelled: Option<&dyn Fn() -> bool>,
    ) -> Reply<Value> {
        if self.child.is_none() {
            return Err(gone("the helper has ended"));
        }
        let id = self.next_id;
        self.next_id += 1;
        args.insert("id".to_string(), json!(id));
        args.insert("op".to_string(), json!(op));
        let mut line = Value::Object(args).to_string();
        line.push('\n');
        // The pipe takes a line of this size whole, so the write below never
        // waits on a helper that stopped reading. The words name the size,
        // never what the line held.
        if line.len() > MAX_REQUEST {
            return Err(Refusal::new(
                code::BAD_REQUEST,
                format!(
                    "`{op}` carries {} bytes, and a request is at most {MAX_REQUEST}",
                    line.len()
                ),
            ));
        }
        let sent = match self.stdin.as_mut() {
            Some(stdin) => stdin
                .write_all(line.as_bytes())
                .and_then(|()| stdin.flush())
                .is_ok(),
            None => false,
        };
        drop(line);
        if !sent {
            self.end(false);
            return Err(gone(format!("the helper ended before `{op}` reached it")));
        }
        let deadline = Instant::now() + limit;
        let bytes = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left.min(self.limits.poll)) {
                Ok(Line::Text(bytes)) => break bytes,
                Ok(Line::TooLong) => {
                    self.end(false);
                    return Err(gone(format!(
                        "the helper's answer to `{op}` was too long; it was stopped"
                    )));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.end(false);
                    return Err(gone(format!("the helper ended while it worked on `{op}`")));
                }
                Err(RecvTimeoutError::Timeout) => {
                    if cancelled.is_some_and(|cancelled| cancelled()) {
                        self.end(false);
                        return Err(Refusal::new(code::CANCELLED, "cancelled"));
                    }
                    if Instant::now() >= deadline {
                        self.end(false);
                        return Err(gone(format!(
                            "the helper did not answer `{op}` in time; it was stopped"
                        )));
                    }
                }
            }
        };
        let reply = serde_json::from_slice::<Value>(&bytes).ok();
        let answered = reply
            .as_ref()
            .and_then(|r| r.get("id"))
            .and_then(Value::as_u64);
        let ok = reply
            .as_ref()
            .and_then(|r| r.get("ok"))
            .and_then(Value::as_bool);
        let (Some(reply), Some(ok)) = (reply, ok) else {
            self.end(false);
            return Err(gone(format!(
                "the helper's answer to `{op}` was not understood; it was stopped"
            )));
        };
        if answered != Some(id) {
            self.end(false);
            return Err(gone(format!(
                "the helper answered another request than `{op}`; it was stopped"
            )));
        }
        if ok {
            return Ok(reply);
        }
        // The helper's refusal as it gave it; words only where it gave none.
        let text = |name: &str, or: &'static str| match reply.get(name).and_then(Value::as_str) {
            Some(text) if !text.trim().is_empty() => text.to_string(),
            _ => or.to_string(),
        };
        Err(Refusal {
            code: text("code", code::FAILED),
            message: text("message", "the helper refused"),
        })
    }
}

impl Drop for HelperDesktop {
    fn drop(&mut self) {
        self.end(true);
    }
}

impl std::fmt::Debug for HelperDesktop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HelperDesktop")
            .field("pid", &self.child.as_ref().map(Child::id))
            .field("hello", &self.hello)
            .finish_non_exhaustive()
    }
}

fn args<const N: usize>(pairs: [(&str, Value); N]) -> Map<String, Value> {
    pairs
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect()
}

/// `args` with the app the caller expects at the point, when it names one.
fn expecting(mut args: Map<String, Value>, app: &str) -> Map<String, Value> {
    if !app.is_empty() {
        args.insert("app".to_string(), json!(app));
    }
    args
}

#[derive(Deserialize)]
struct AppsReply {
    #[serde(default)]
    apps: Vec<App>,
}

#[derive(Deserialize)]
struct ConsentReply {
    #[serde(default)]
    granted: bool,
    #[serde(default)]
    project: String,
    #[serde(default)]
    apps: Vec<String>,
    #[serde(default)]
    until: String,
}

impl HelperDesktop {
    /// Has the helper ask macOS for a permission (`screen` or
    /// `accessibility`): the system's prompt and the pane of System
    /// Settings. Only ever on the owner's click. Answers with the status
    /// afterwards.
    pub fn request(&mut self, what: &str) -> Reply<Status> {
        if what != "screen" && what != "accessibility" {
            return Err(Refusal::new(
                code::BAD_REQUEST,
                "a permission to ask for is `screen` or `accessibility`",
            ));
        }
        let limit = self.limits.request;
        self.call("request", args([("what", json!(what))]), limit, None)?;
        self.status()
    }

    /// The closed-loop test on the helper's own window (section 3.3).
    pub fn check(&mut self) -> Reply<Check> {
        let limit = self.limits.check;
        self.ask("check", Map::new(), limit)
    }
}

impl Desktop for HelperDesktop {
    fn status(&mut self) -> Reply<Status> {
        let limit = self.limits.quick;
        self.ask("status", Map::new(), limit)
    }

    fn apps(&mut self) -> Reply<Vec<App>> {
        let limit = self.limits.quick;
        let reply: AppsReply = self.ask("apps", Map::new(), limit)?;
        Ok(reply.apps)
    }

    fn consent(&mut self, ask: &ConsentAsk, cancelled: &dyn Fn() -> bool) -> Reply<Consent> {
        // Nothing is on the screen yet: the helper stays.
        if cancelled() {
            return Err(Refusal::new(code::CANCELLED, "cancelled"));
        }
        let limit = Duration::from_secs(CONSENT_TIMEOUT_S) + self.limits.consent_slack;
        let sent = args([
            ("project", json!(ask.project)),
            ("session", json!(ask.session)),
            ("apps", json!(ask.apps)),
            ("timeout_s", json!(CONSENT_TIMEOUT_S)),
        ]);
        let reply = self.call("consent", sent, limit, Some(cancelled))?;
        let reply: ConsentReply = self.read("consent", reply)?;
        if !reply.granted {
            return Err(Refusal::new(
                code::CONSENT_DENIED,
                "the owner did not allow this session to use the screen",
            ));
        }
        Ok(Consent {
            project: if reply.project.is_empty() {
                ask.project.clone()
            } else {
                reply.project
            },
            apps: reply.apps,
            until: reply.until,
        })
    }

    fn screenshot(&mut self, max_side: u32) -> Reply<Shot> {
        let side = if max_side == 0 {
            DEFAULT_MAX_SIDE
        } else {
            max_side
        };
        let limit = self.limits.screenshot;
        self.ask("screenshot", args([("max_side", json!(side))]), limit)
    }

    fn probe(&mut self, x: i64, y: i64) -> Reply<Probe> {
        let limit = self.limits.quick;
        self.ask("probe", args([("x", json!(x)), ("y", json!(y))]), limit)
    }

    fn click(&mut self, x: i64, y: i64, button: Button, app: &str) -> Reply<Acted> {
        let sent = args([
            ("x", json!(x)),
            ("y", json!(y)),
            ("button", json!(button.as_str())),
        ]);
        let limit = self.limits.act;
        self.ask("click", expecting(sent, app), limit)
    }

    fn scroll(&mut self, x: i64, y: i64, dy: i64, app: &str) -> Reply<Acted> {
        let sent = args([("x", json!(x)), ("y", json!(y)), ("dy", json!(dy))]);
        let limit = self.limits.act;
        self.ask("scroll", expecting(sent, app), limit)
    }

    fn type_text(&mut self, app: &str, text: &str, cancelled: &dyn Fn() -> bool) -> Reply<Acted> {
        // The helper's own limit, kept here too: a request stays a line
        // the pipe takes whole, also when the helper is not reading.
        let count = text.chars().count();
        if count > MAX_TYPE_CHARS {
            return Err(Refusal::new(
                code::BAD_REQUEST,
                format!("type carries at most {MAX_TYPE_CHARS} characters, this has {count}"),
            ));
        }
        let limit = self.limits.typing;
        // A stopped turn ends the helper, and the typing with it.
        let sent = args([("app", json!(app)), ("text", json!(text))]);
        let reply = self.call("type", sent, limit, Some(cancelled))?;
        self.read("type", reply)
    }

    fn key(&mut self, app: &str, key: &str) -> Reply<Acted> {
        let limit = self.limits.act;
        self.ask(
            "key",
            args([("app", json!(app)), ("key", json!(key))]),
            limit,
        )
    }

    fn focus(&mut self, app: &str) -> Reply<Acted> {
        let limit = self.limits.quick;
        self.ask("focus", args([("app", json!(app))]), limit)
    }

    fn stop(&mut self) {
        self.end(true);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// A helper in `/bin/sh`: answers each op of section 3.1 with a fixed
    /// line, misbehaves as `$1` says, and writes its pid, its environment
    /// and every line it was sent into its working directory.
    const FAKE: &str = r##"mode=$1
echo $$ > pid
/usr/bin/env > env.txt
pwd > cwd.txt
ok() { printf '{"id":%s,"ok":true%s}\n' "$id" "$1"; }
while IFS= read -r line; do
  printf '%s\n' "$line" >> requests.log
  id=${line#*\"id\":}; id=${id%%[,\}]*}
  op=${line#*\"op\":\"}; op=${op%%\"*}
  case "$op" in
    hello)
      protocol=1; own=true
      [ "$mode" = protocol ] && protocol=7
      [ "$mode" = disowned ] && own=false
      ok ",\"protocol\":$protocol,\"version\":\"0.0.1\",\"pid\":$$,\"self_responsible\":$own,\"macos\":\"15.5\",\"parent\":\"/usr/local/bin/hive\"" ;;
    status) ok ',"screen":true,"accessibility":false,"gui":true,"locked":false,"secure_input":false,"display":{"width":1512,"height":982,"scale":2},"consent":null' ;;
    apps) ok ',"apps":[{"id":"com.apple.Notes","name":"Notes","running":true,"refused":""},{"id":"com.apple.Terminal","name":"Terminal","running":true,"refused":"Terminal"}]' ;;
    request) ok ',"screen":true,"accessibility":false' ;;
    check) ok ',"capture":true,"click":true,"type":false,"key":true,"detail":"the field stayed empty"' ;;
    screenshot) ok ',"media_type":"image/jpeg","data":"aGl2ZQ==","width":1280,"height":831,"sha256":"abc","apps":["com.apple.Notes"],"front":"com.apple.Notes"' ;;
    probe)
      case "$mode" in
        garbage) echo 'this is not json' ;;
        wrong-id) printf '{"id":%s,"ok":true}\n' "$((id + 1))" ;;
        no-ok) printf '{"id":%s}\n' "$id" ;;
        exit) exit 0 ;;
        half) printf '{"id":%s,"ok":tr' "$id"; exit 0 ;;
        long) printf '{"id":%s,"ok":true,"name":"%02097200d"}\n' "$id" 0 ;;
        *) ok ',"app":"com.apple.Notes","name":"Notes","allowed":true,"code":""' ;;
      esac ;;
    click)
      case "$mode" in
        once) ok ',"app":"com.apple.Notes","name":"Notes","front":"com.apple.Notes","clicks":1' ;;
        *) printf '{"id":%s,"ok":false,"code":"covered","message":"Notes is covered by Mail"}\n' "$id" ;;
      esac ;;
    scroll) ok ',"app":"com.apple.Notes"' ;;
    type)
      case "$mode" in
        garbage) echo '{"id":' ;;
        shape) ok ',"typed":"five"' ;;
        *) ok ',"app":"com.apple.Notes","typed":5' ;;
      esac ;;
    key) [ "$mode" = silent ] || ok ',"app":"com.apple.Notes"' ;;
    focus) ok ',"app":"com.apple.Notes"' ;;
    consent)
      case "$mode" in
        wait) ;;
        denied) printf '{"id":%s,"ok":false,"code":"consent_denied","message":"the owner said no"}\n' "$id" ;;
        *) ok ',"granted":true,"project":"demo","apps":["com.apple.Notes"],"until":"2099-01-01T00:00:00Z"' ;;
      esac ;;
    stop) [ "$mode" = stubborn ] || exit 0 ;;
    *) printf '{"id":%s,"ok":false,"code":"bad_request","message":"no such op"}\n' "$id" ;;
  esac
done
if [ "$mode" = stubborn ]; then while :; do :; done; fi
"##;

    fn fake_with(mode: &str, limits: Limits) -> (TempDir, Reply<HelperDesktop>) {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("helper.sh");
        fs::write(&script, FAKE).unwrap();
        let mut cmd = command(Path::new("/bin/sh"), dir.path());
        cmd.arg(&script).arg(mode);
        let helper = HelperDesktop::launch(cmd, limits);
        (dir, helper)
    }

    fn fake(mode: &str) -> (TempDir, HelperDesktop) {
        let (dir, helper) = fake_with(mode, Limits::default());
        (dir, helper.unwrap())
    }

    fn pid_of(dir: &TempDir) -> i32 {
        let text = fs::read_to_string(dir.path().join("pid")).unwrap();
        text.trim().parse().unwrap()
    }

    /// The process is there, also as one that ended and was not reaped.
    fn alive(pid: i32) -> bool {
        // SAFETY: signal 0 sends nothing; it only asks whether the pid is.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    fn sent(dir: &TempDir) -> Vec<String> {
        let text = fs::read_to_string(dir.path().join("requests.log")).unwrap_or_default();
        text.lines().map(str::to_string).collect()
    }

    fn sent_op<'a>(lines: &'a [String], op: &str) -> Vec<&'a String> {
        let needle = format!("\"op\":\"{op}\"");
        lines.iter().filter(|l| l.contains(&needle)).collect()
    }

    #[test]
    fn a_helper_of_another_protocol_or_not_its_own_master_is_refused_and_ended() {
        for (mode, words) in [("protocol", "protocol 7"), ("disowned", "responsible")] {
            let (dir, helper) = fake_with(mode, Limits::default());
            let refusal = helper.unwrap_err();
            assert_eq!(refusal.code, code::FAILED, "{mode}");
            assert!(refusal.message.contains(words), "{mode}: {refusal}");
            assert!(!alive(pid_of(&dir)), "{mode}: the helper is still there");
        }
    }

    #[test]
    fn a_program_that_cannot_be_started_is_a_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let cmd = command(&dir.path().join("no-such-helper"), dir.path());
        let refusal = HelperDesktop::launch(cmd, Limits::default()).unwrap_err();
        assert_eq!(refusal.code, code::FAILED);
        let home = dir.path().join("home");
        let refusal = HelperDesktop::start(&home.display().to_string()).unwrap_err();
        assert_eq!(refusal.code, code::NO_HELPER);
        // Off macOS the words say that it needs macOS instead.
        if crate::helper::supported() {
            assert!(refusal.message.contains("hive computer setup"), "{refusal}");
        }
        assert!(!home.exists(), "start wrote under the home");
    }

    #[test]
    fn each_call_is_one_request_and_its_reply_is_read() {
        let (dir, mut helper) = fake("");
        let hello = helper.hello().clone();
        assert_eq!(hello.protocol, PROTOCOL);
        assert_eq!(hello.pid, i64::from(pid_of(&dir)));
        assert!(hello.self_responsible);
        assert_eq!(
            (
                hello.version.as_str(),
                hello.macos.as_str(),
                hello.parent.as_str()
            ),
            ("0.0.1", "15.5", "/usr/local/bin/hive")
        );

        let status = helper.status().unwrap();
        assert!(status.screen && status.gui && !status.accessibility && !status.locked);
        assert_eq!(status.consent, None);
        let apps = helper.apps().unwrap();
        assert_eq!(apps.len(), 2);
        assert_eq!(
            (apps[0].id.as_str(), apps[0].refused.as_str()),
            ("com.apple.Notes", "")
        );
        assert_eq!(apps[1].refused, "Terminal");
        let shot = helper.screenshot(0).unwrap();
        assert_eq!(
            (shot.width, shot.height, shot.data.as_str()),
            (1280, 831, "aGl2ZQ==")
        );
        assert_eq!(shot.apps, ["com.apple.Notes"]);
        helper.screenshot(640).unwrap();
        let probe = helper.probe(10, 20).unwrap();
        assert!(probe.allowed);
        assert_eq!(probe.name, "Notes");
        assert_eq!(helper.scroll(1, 2, -3, "").unwrap().app, "com.apple.Notes");
        helper.scroll(1, 2, 3, "com.apple.Notes").unwrap();
        assert_eq!(
            helper
                .type_text("com.apple.Notes", "hello", &|| false)
                .unwrap()
                .typed,
            5
        );
        let long = "x".repeat(MAX_TYPE_CHARS + 1);
        let refusal = helper
            .type_text("com.apple.Notes", &long, &|| false)
            .unwrap_err();
        assert_eq!(
            refusal.code,
            code::BAD_REQUEST,
            "over the limit is not sent"
        );
        helper.key("com.apple.Notes", "cmd+l").unwrap();
        helper.focus("com.apple.Notes").unwrap();
        let after = helper.request("screen").unwrap();
        assert!(after.screen && after.gui, "the status after the request");
        assert_eq!(
            helper.request("camera").unwrap_err().code,
            code::BAD_REQUEST
        );
        let check = helper.check().unwrap();
        assert!(check.capture && check.click && check.key && !check.r#type);
        assert_eq!(check.detail, "the field stayed empty");

        let lines = sent(&dir);
        let values: Vec<Value> = lines
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let ids: Vec<u64> = values.iter().map(|v| v["id"].as_u64().unwrap()).collect();
        assert_eq!(
            ids,
            (1..=ids.len() as u64).collect::<Vec<_>>(),
            "ids count up"
        );
        let ops: Vec<&str> = values.iter().map(|v| v["op"].as_str().unwrap()).collect();
        assert_eq!(
            ops,
            [
                "hello",
                "status",
                "apps",
                "screenshot",
                "screenshot",
                "probe",
                "scroll",
                "scroll",
                "type",
                "key",
                "focus",
                "request",
                "status",
                "check"
            ]
        );
        assert_eq!(values[3]["max_side"], json!(DEFAULT_MAX_SIDE));
        assert_eq!(values[4]["max_side"], json!(640));
        assert_eq!(values[5], json!({"id": 6, "op": "probe", "x": 10, "y": 20}));
        assert_eq!(
            values[6],
            json!({"id": 7, "op": "scroll", "x": 1, "y": 2, "dy": -3})
        );
        assert_eq!(values[7]["app"], json!("com.apple.Notes"));
        assert_eq!(
            values[8],
            json!({"id": 9, "op": "type", "app": "com.apple.Notes", "text": "hello"})
        );
        assert_eq!(values[9]["key"], json!("cmd+l"));
        assert_eq!(values[11]["what"], json!("screen"));
    }

    #[test]
    fn a_click_says_how_many_clicks_were_made() {
        let (_dir, mut helper) = fake("once");
        let acted = helper
            .click(5, 6, Button::Double, "com.apple.Notes")
            .unwrap();
        assert_eq!(
            acted.clicks, 1,
            "the second click of the double was not made"
        );
        assert_eq!(acted.app, "com.apple.Notes");
        assert_eq!(acted.front, "com.apple.Notes");
    }

    #[test]
    fn a_refusal_passes_through_and_the_helper_stays() {
        let (dir, mut helper) = fake("");
        let refusal = helper
            .click(5, 6, Button::Double, "com.apple.Notes")
            .unwrap_err();
        assert_eq!(
            refusal,
            Refusal::new(code::COVERED, "Notes is covered by Mail")
        );
        helper.click(5, 6, Button::Left, "").unwrap_err();
        assert!(helper.status().is_ok(), "a refusal does not end the helper");
        assert!(alive(pid_of(&dir)));
        let lines = sent(&dir);
        let clicks = sent_op(&lines, "click");
        let first: Value = serde_json::from_str(clicks[0]).unwrap();
        assert_eq!(
            first,
            json!({"id": 2, "op": "click", "x": 5, "y": 6, "button": "double", "app": "com.apple.Notes"})
        );
        let second: Value = serde_json::from_str(clicks[1]).unwrap();
        assert_eq!(
            second,
            json!({"id": 3, "op": "click", "x": 5, "y": 6, "button": "left"})
        );
    }

    #[test]
    fn a_helper_that_breaks_the_protocol_is_ended() {
        for mode in ["garbage", "wrong-id", "no-ok", "exit", "half", "long"] {
            let (dir, mut helper) = fake(mode);
            let pid = pid_of(&dir);
            let refusal = helper.probe(1, 1).unwrap_err();
            assert_eq!(refusal.code, code::HELPER_GONE, "{mode}: {refusal}");
            assert!(!alive(pid), "{mode}: the helper is still there");
            let again = helper.status().unwrap_err();
            assert_eq!(again.code, code::HELPER_GONE, "{mode}");
            assert_eq!(again.message, "the helper has ended");
        }
    }

    #[test]
    fn a_helper_that_does_not_answer_in_time_is_ended() {
        let limits = Limits {
            act: Duration::from_millis(200),
            ..Limits::default()
        };
        let (dir, helper) = fake_with("silent", limits);
        let mut helper = helper.unwrap();
        let begun = Instant::now();
        let refusal = helper.key("com.apple.Notes", "tab").unwrap_err();
        let took = begun.elapsed();
        assert_eq!(refusal.code, code::HELPER_GONE);
        assert!(refusal.message.contains("in time"), "{refusal}");
        assert!(took >= Duration::from_millis(200), "gave up after {took:?}");
        assert!(took < Duration::from_secs(5), "took {took:?}");
        assert!(!alive(pid_of(&dir)));
    }

    #[test]
    fn nothing_typed_reaches_a_refusal_or_the_debug_words() {
        for mode in ["garbage", "shape"] {
            let (dir, mut helper) = fake(mode);
            let refusal = helper
                .type_text("com.apple.Notes", "hunter2-secret", &|| false)
                .unwrap_err();
            assert_eq!(refusal.code, code::HELPER_GONE, "{mode}");
            assert!(!refusal.message.contains("hunter2"), "{mode}: {refusal}");
            assert!(!refusal.message.contains("five"), "{mode}: {refusal}");
            assert!(!format!("{helper:?}").contains("hunter2"));
            assert!(!alive(pid_of(&dir)), "{mode}");
        }
    }

    #[test]
    fn consent_is_asked_once_with_the_window_s_time_and_follows_the_turn() {
        let ask = ConsentAsk {
            project: "demo".into(),
            session: "Fix the notes".into(),
            apps: vec!["com.apple.Notes".into()],
        };
        let (dir, mut helper) = fake("");
        let consent = helper.consent(&ask, &|| false).unwrap();
        assert_eq!(consent.project, "demo");
        assert_eq!(consent.apps, ["com.apple.Notes"]);
        assert_eq!(consent.until, "2099-01-01T00:00:00Z");
        // A request too long for the pipe is not sent, and says no word of it.
        let long = ConsentAsk {
            session: "s3cret ".repeat(4000),
            ..ask.clone()
        };
        let refusal = helper.consent(&long, &|| false).unwrap_err();
        assert_eq!(refusal.code, code::BAD_REQUEST);
        assert!(!refusal.message.contains("s3cret"), "{refusal}");
        // A turn that was cancelled before it asked shows no window.
        assert_eq!(
            helper.consent(&ask, &|| true).unwrap_err().code,
            code::CANCELLED
        );
        assert!(alive(pid_of(&dir)));
        let lines = sent(&dir);
        let asked = sent_op(&lines, "consent");
        assert_eq!(asked.len(), 1);
        let asked: Value = serde_json::from_str(asked[0]).unwrap();
        assert_eq!(
            asked,
            json!({"id": 2, "op": "consent", "project": "demo", "session": "Fix the notes",
                   "apps": ["com.apple.Notes"], "timeout_s": CONSENT_TIMEOUT_S})
        );

        let (_dir, mut helper) = fake("denied");
        let refusal = helper.consent(&ask, &|| false).unwrap_err();
        assert_eq!(
            refusal,
            Refusal::new(code::CONSENT_DENIED, "the owner said no")
        );

        let (dir, mut helper) = fake("wait");
        let begun = Instant::now();
        let cancelled = || begun.elapsed() >= Duration::from_millis(100);
        let refusal = helper.consent(&ask, &cancelled).unwrap_err();
        let took = begun.elapsed();
        assert_eq!(refusal.code, code::CANCELLED);
        assert!(took < Duration::from_secs(1), "cancelled after {took:?}");
        assert!(!alive(pid_of(&dir)), "the helper and its window are gone");
    }

    #[test]
    fn stop_and_drop_leave_no_process() {
        let (dir, mut helper) = fake("");
        let pid = pid_of(&dir);
        assert!(alive(pid));
        helper.stop();
        assert!(!alive(pid), "after stop");
        helper.stop();
        assert_eq!(helper.status().unwrap_err().code, code::HELPER_GONE);
        assert_eq!(sent_op(&sent(&dir), "stop").len(), 1, "stop is sent once");
        drop(helper);

        let (dir, helper) = fake("");
        let pid = pid_of(&dir);
        drop(helper);
        assert!(!alive(pid), "after drop");
        assert_eq!(sent_op(&sent(&dir), "stop").len(), 1);

        // One that ignores `stop` and the end of its input is killed.
        let limits = Limits {
            stop: Duration::from_millis(150),
            ..Limits::default()
        };
        let (dir, helper) = fake_with("stubborn", limits);
        let pid = pid_of(&dir);
        drop(helper.unwrap());
        assert!(!alive(pid), "a helper that would not stop");

        // Also when the caller panics with the helper in hand.
        let (dir, helper) = fake("");
        let pid = pid_of(&dir);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _held = helper;
            std::panic::resume_unwind(Box::new("the caller gave up"));
        }));
        assert!(caught.is_err());
        assert!(!alive(pid), "after a panic");
    }

    #[test]
    fn the_helper_starts_in_its_folder_with_a_small_environment() {
        let _env = hive_testutil::env_lock();
        let _secret = hive_testutil::setenv("HIVE_COMPUTER_TEST_TOKEN", "do-not-pass");
        let _lang = hive_testutil::setenv("LANG", "en_GB.UTF-8");
        let (dir, helper) = fake("");
        drop(helper);
        let env = fs::read_to_string(dir.path().join("env.txt")).unwrap();
        let names: Vec<&str> = env.lines().filter_map(|l| l.split('=').next()).collect();
        // The last three are the shell's own.
        let known = [
            "HOME", "USER", "LOGNAME", "TMPDIR", "LANG", "PATH", "PWD", "SHLVL", "_",
        ];
        for name in &names {
            assert!(known.contains(name), "{name} was passed to the helper");
        }
        assert!(env.lines().any(|l| l == "PATH=/usr/bin:/bin"), "{env}");
        assert!(env.lines().any(|l| l == "LANG=en_GB.UTF-8"), "{env}");
        let cwd = fs::read_to_string(dir.path().join("cwd.txt")).unwrap();
        assert_eq!(
            fs::canonicalize(cwd.trim()).unwrap(),
            fs::canonicalize(dir.path()).unwrap()
        );
    }
}
