#![allow(unused_variables, dead_code, unused_imports)]

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

/// Process-tree control shared with the harness: own process groups for job
/// subprocesses, bounded SIGTERM/SIGKILL termination, and the straggler sweep
/// that kills whatever still works under a job directory before it is removed.
///
/// `kill_tree_under(dir)` is what to call right before a finished job's
/// workdir or clone is deleted (`LocalExec::cleanup` and the hands `clean`
/// verb do); it never touches the calling process, its parent, or anything
/// outside `dir`, and refuses directories too broad to be a job directory.
pub use crate::procs::{
    DEFAULT_KILL_GRACE, KilledProc, ProcInfo, ProcessGroup, describe_killed, kill_tree_under,
    kill_tree_under_with_grace, kill_trees_under, kill_trees_under_with_grace, own_process_group,
    processes_under, sweepable_dir,
};

/// How long the output readers may lag once every process we know of is dead.
const OUTPUT_DRAIN: Duration = Duration::from_secs(2);

/// Reads a pipe on its own thread into a shared buffer; the receiver fires at EOF.
fn drain(
    reader: impl Read + Send + 'static,
) -> (Arc<Mutex<Vec<u8>>>, crossbeam_channel::Receiver<()>) {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let (tx, rx) = crossbeam_channel::bounded(1);
    let sink = buf.clone();
    std::thread::spawn(move || {
        let mut r = reader;
        let mut chunk = [0u8; 8192];
        loop {
            match r.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => sink.lock().unwrap().extend_from_slice(&chunk[..n]),
            }
        }
        let _ = tx.send(());
    });
    (buf, rx)
}

/// Waits for a reader until `deadline`, then takes whatever it has: a pipe
/// still held by something we could not kill must not hang the caller.
fn collect(
    buf: &Arc<Mutex<Vec<u8>>>,
    done: &crossbeam_channel::Receiver<()>,
    deadline: Instant,
) -> String {
    let _ = done.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    String::from_utf8_lossy(&std::mem::take(&mut *buf.lock().unwrap())).into_owned()
}

/// How long the wait sleeps between looks at the clock and the cancel flag
/// when neither the child, a heartbeat tick nor the cancel channel wakes it
/// first; a step of many minutes must not keep a core busy polling.
const WAIT_TICK: Duration = Duration::from_millis(250);

/// What ended the wait for a child.
enum Waited {
    /// The child exited by itself: its status, or the error `wait` gave.
    Exited(std::io::Result<std::process::ExitStatus>),
    /// The token was cancelled or the budget ran out while it was running.
    Interrupted,
}

/// A child parked in `waitpid` on a thread of its own, so the caller sleeps
/// on channels instead of polling `try_wait`. The thread reaps the child the
/// moment it exits and hands its status over.
struct Reaper {
    pid: i32,
    exit: crossbeam_channel::Receiver<std::io::Result<std::process::ExitStatus>>,
}

impl Reaper {
    fn start(mut child: Child) -> Self {
        let pid = child.id() as i32;
        let (tx, exit) = crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(child.wait());
        });
        Reaper { pid, exit }
    }

    /// Blocks until the child exits, `cancel` is done, or `budget` (when set)
    /// has passed since `started`. The observer's beat runs once at the start
    /// and again on every heartbeat tick meanwhile.
    fn await_exit<T>(
        &self,
        cancel: &crate::ctx::CancellationToken,
        started: Instant,
        budget: Duration,
        observer: Option<&ProcessObserver>,
        beats: Option<&crossbeam_channel::Receiver<T>>,
    ) -> Waited {
        let beat = observer.and_then(|o| o.beat.as_ref());
        if let Some(beat) = beat {
            beat();
        }
        let done = cancel.done();
        let never: crossbeam_channel::Receiver<T> = crossbeam_channel::never();
        let mut beats = beats;
        loop {
            let elapsed = started.elapsed();
            if cancel.is_cancelled() || (budget > Duration::ZERO && elapsed >= budget) {
                return Waited::Interrupted;
            }
            let nap = if budget > Duration::ZERO {
                WAIT_TICK.min(budget - elapsed)
            } else {
                WAIT_TICK
            };
            crossbeam_channel::select! {
                recv(self.exit) -> status => {
                    return Waited::Exited(status.unwrap_or_else(|_| {
                        Err(std::io::Error::other("the wait thread went away"))
                    }));
                }
                recv(done) -> _ => return Waited::Interrupted,
                recv(beats.unwrap_or(&never)) -> tick => match tick {
                    Ok(_) => {
                        if let Some(beat) = beat {
                            beat();
                        }
                    }
                    // The ticker is gone; nothing more to wake up for there.
                    Err(_) => beats = None,
                },
                default(nap) => {}
            }
        }
    }

    /// Ends the child's process group, so `cmd &`, nohup children and servers
    /// go with the command; the parked thread reaps the child itself. Returns
    /// the members that had to be signalled, the child excluded.
    fn end_group(&self, grace: Duration) -> Vec<KilledProc> {
        ProcessGroup::with_grace(self.pid, grace)
            .terminate()
            .into_iter()
            .filter(|k| k.pid != self.pid)
            .collect()
    }

    /// The child's status once the thread has it; bounded, since a child
    /// even SIGKILL could not end is not worth waiting for.
    fn status(&self, wait: Duration) -> Option<std::io::Result<std::process::ExitStatus>> {
        self.exit.recv_timeout(wait).ok()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Outcome {
    pub timeout: bool,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Clone, Default)]
pub struct ProcessObserver {
    pub beat: Option<Arc<dyn Fn() + Send + Sync>>,
    pub stop: Option<Arc<dyn Fn() + Send + Sync>>,
}
impl std::fmt::Debug for ProcessObserver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessObserver").finish_non_exhaustive()
    }
}

/// What [`output_within`] saw: the exit status (none when the timeout ended
/// the command and its status never came), the output so far, and whether
/// the timeout ended it.
#[derive(Debug)]
pub struct BoundedOutput {
    pub status: Option<std::process::ExitStatus>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

/// How long a command ended at its timeout gets between SIGTERM and SIGKILL.
pub const TIMEOUT_KILL_GRACE: Duration = Duration::from_secs(2);

/// The process groups [`output_within`] has running: the group, the thread
/// that waits on it, and what it runs. A shutdown that gives up on a thread
/// (a landing worker past its drain) ends what that thread is blocked on
/// through [`end_groups_of`] instead of leaving it to run on.
static BOUNDED_GROUPS: LazyLock<Mutex<Vec<(i32, std::thread::ThreadId, String)>>> =
    LazyLock::new(Default::default);

/// One entry of [`BOUNDED_GROUPS`], removed when the wait for it is over.
struct Tracked(i32);

impl Tracked {
    fn new(pgid: i32, label: String) -> Self {
        BOUNDED_GROUPS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((pgid, std::thread::current().id(), label));
        Tracked(pgid)
    }
}

impl Drop for Tracked {
    fn drop(&mut self) {
        BOUNDED_GROUPS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(pgid, _, _)| *pgid != self.0);
    }
}

/// Ends every process group `thread` is waiting on in [`output_within`]
/// (SIGTERM, `grace`, SIGKILL) and names each one ("git ... (pid N)"). The
/// waiting thread then sees its command exit and carries on.
pub fn end_groups_of(thread: std::thread::ThreadId, grace: Duration) -> Vec<String> {
    let groups: Vec<(i32, String)> = BOUNDED_GROUPS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|(_, t, _)| *t == thread)
        .map(|(pgid, _, label)| (*pgid, label.clone()))
        .collect();
    groups
        .into_iter()
        .map(|(pgid, label)| {
            ProcessGroup::with_grace(pgid, grace).terminate();
            format!("{label} (pid {pgid})")
        })
        .collect()
}

/// `Command::output` that honours a timeout (zero: none). The command leads
/// its own process group; when `timeout` passes before it exits, the whole
/// group - hooks and helpers it started included - is ended, so the caller
/// never blocks past the budget it asked for. A child the command left
/// behind that still holds the pipes delays the output by at most
/// `OUTPUT_DRAIN`. stdin is closed, as with `output`.
pub fn output_within(cmd: &mut Command, timeout: Duration) -> std::io::Result<BoundedOutput> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    own_process_group(cmd);
    let label = crate::util::trunc(
        &std::iter::once(cmd.get_program())
            .chain(cmd.get_args())
            .map(|a| a.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" "),
        200,
    );
    let mut child = cmd.spawn()?;
    let _tracked = Tracked::new(child.id() as i32, label);
    let (out_buf, out_done) = drain(child.stdout.take().expect("stdout piped"));
    let (err_buf, err_done) = drain(child.stderr.take().expect("stderr piped"));
    let started = Instant::now();
    let reaper = Reaper::start(child);
    let never = crate::ctx::CancellationToken::new();
    let (status, timed_out) = match reaper.await_exit::<()>(&never, started, timeout, None, None) {
        Waited::Exited(Ok(status)) => (Some(status), false),
        Waited::Exited(Err(e)) => return Err(e),
        Waited::Interrupted => {
            reaper.end_group(TIMEOUT_KILL_GRACE);
            (reaper.status(OUTPUT_DRAIN).and_then(Result::ok), true)
        }
    };
    let deadline = Instant::now() + OUTPUT_DRAIN;
    Ok(BoundedOutput {
        status,
        stdout: collect(&out_buf, &out_done, deadline),
        stderr: collect(&err_buf, &err_done, deadline),
        timed_out,
    })
}

/// Runs argv in its own child process group so cancellation can kill the whole tree (`killpg`).
pub fn run_group(
    cancel: &crate::ctx::CancellationToken,
    argv: &[String],
    dir: &str,
    env: &[String],
    stdin: &[u8],
    budget: Duration,
) -> Result<Outcome> {
    run_group_observed(cancel, argv, dir, env, stdin, budget, None)
}

/// Observed process execution shares the same process-group cancellation path and heartbeat callbacks.
pub fn run_group_observed(
    cancel: &crate::ctx::CancellationToken,
    argv: &[String],
    dir: &str,
    env: &[String],
    stdin: &[u8],
    budget: Duration,
    observer: Option<&ProcessObserver>,
) -> Result<Outcome> {
    if argv.is_empty() {
        return Err(anyhow::anyhow!("empty command"));
    }
    if cancel.is_cancelled() {
        return Ok(finish(None, "", "", true));
    }
    // The program is resolved here against the child's PATH so the spawn
    // stays a posix_spawn (`resolve_program` says why).
    let mut cmd = Command::new(crate::procs::resolve_program(&argv[0], env));
    cmd.args(&argv[1..]);
    if !dir.is_empty() {
        cmd.current_dir(dir);
    }
    cmd.env_clear();
    for kv in env {
        if let Some((k, v)) = kv.split_once('=') {
            cmd.env(k, v);
        }
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let input = stdin.to_vec();
    // The child leads its own process group so the whole tree
    // it spawns ends with it, at the nice level the daemon set for its jobs.
    own_process_group(&mut cmd);
    let mut child = cmd.spawn()?;
    crate::machine::nice_child(&child);
    if let Some(mut sin) = child.stdin.take() {
        let _ = std::thread::spawn(move || {
            use std::io::Write;
            let _ = sin.write_all(&input);
        });
    }
    let (out_buf, out_done) = drain(child.stdout.take().expect("stdout piped"));
    let (err_buf, err_done) = drain(child.stderr.take().expect("stderr piped"));

    let started = Instant::now();
    let (beats, stop_ticks) = observer
        .map(|_| {
            (crate::beat::HEARTBEAT_TICKS
                .read()
                .expect("heartbeat ticks lock"))(crate::beat::HEARTBEAT_INTERVAL)
        })
        .unzip();
    let reaper = Reaper::start(child);
    let waited = reaper.await_exit(cancel, started, budget, observer, beats.as_ref());
    if let Some(stop) = observer.and_then(|o| o.stop.as_ref()) {
        stop();
    }
    if let Some(stop) = stop_ticks {
        stop();
    }
    // Whatever the command left behind in its group (`cmd &`, nohup
    // children, servers) ends with the command.
    reaper.end_group(*KILL_AFTER.read().unwrap());
    let deadline = Instant::now() + OUTPUT_DRAIN;
    let (code, timed_out) = match waited {
        Waited::Exited(Err(e)) => return Err(e.into()),
        Waited::Exited(Ok(status)) => (exit_code(status), false),
        Waited::Interrupted => {
            let _ = reaper.status(deadline.saturating_duration_since(Instant::now()));
            (None, true)
        }
    };
    let stdout = collect(&out_buf, &out_done, deadline);
    let stderr = collect(&err_buf, &err_done, deadline);
    Ok(finish(code, &stdout, &stderr, timed_out))
}

/// The exit code a status stands for: the code, or 128 plus the signal.
fn exit_code(status: std::process::ExitStatus) -> Option<i32> {
    status.code().or_else(|| {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            status.signal().map(|s| 128 + s)
        }
        #[cfg(not(unix))]
        {
            None
        }
    })
}

pub fn wait_command(
    cancel: &crate::ctx::CancellationToken,
    cmd: &mut Command,
    budget: Duration,
    grace: Duration,
    observer: Option<&ProcessObserver>,
) -> (Option<anyhow::Error>, bool, bool) {
    if cancel.is_cancelled() {
        return (Some(anyhow::anyhow!("cancelled")), true, false);
    }
    let start = Instant::now();
    own_process_group(cmd);
    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return (Some(e.into()), false, false),
    };
    crate::machine::nice_child(&child);
    let (beats, stop_ticks) = observer
        .map(|_| {
            (crate::beat::HEARTBEAT_TICKS
                .read()
                .expect("heartbeat ticks lock"))(crate::beat::HEARTBEAT_INTERVAL)
        })
        .unzip();
    let reaper = Reaper::start(child);
    let waited = reaper.await_exit(cancel, start, budget, observer, beats.as_ref());
    if let Some(stop) = observer.and_then(|o| o.stop.as_ref()) {
        stop();
    }
    if let Some(stop) = stop_ticks {
        stop();
    }
    reaper.end_group(grace);
    match waited {
        Waited::Exited(Err(e)) => (Some(e.into()), false, true),
        Waited::Exited(Ok(_)) => (None, false, true),
        Waited::Interrupted => {
            let _ = reaper.status(OUTPUT_DRAIN);
            (None, true, true)
        }
    }
}
pub fn kill_group(pid: i32) {
    kill_group_after(pid, Duration::from_secs(5));
}
/// SIGTERM the group, wait up to `grace` for it to empty, then SIGKILL it.
pub fn kill_group_after(pid: i32, grace: Duration) {
    ProcessGroup::with_grace(pid, grace).terminate();
}
/// Kills what still works under a job directory and writes one log line per
/// process; for the moment right before the directory is removed.
pub fn sweep_job_dir(dir: &str, log: &mut dyn FnMut(String)) -> Vec<KilledProc> {
    sweep_job_dirs(&[dir], log)
}

/// [`sweep_job_dir`] for every folder of a run at once - its clone and its
/// own `TMPDIR` - before any of them is renamed into the trash: a dev server
/// a worker started in `$TMPDIR/before/web/hub` works under no clone, and
/// once its folder is renamed no sweep by the old path finds it any more.
/// Empty folder names are skipped; one log line names every folder swept.
pub fn sweep_job_dirs(dirs: &[&str], log: &mut dyn FnMut(String)) -> Vec<KilledProc> {
    let dirs: Vec<&str> = dirs.iter().copied().filter(|d| !d.is_empty()).collect();
    let paths: Vec<&Path> = dirs.iter().map(Path::new).collect();
    let killed = kill_trees_under(&paths);
    if !killed.is_empty() {
        log(format!(
            "killed {} straggler process(es) under {}: {}",
            killed.len(),
            dirs.join(" and "),
            describe_killed(&killed)
        ));
    }
    killed
}
pub static KILL_AFTER: LazyLock<RwLock<Duration>> =
    LazyLock::new(|| RwLock::new(Duration::from_secs(5)));
pub fn finish(err: Option<i32>, stdout: &str, stderr: &str, timed_out: bool) -> Outcome {
    Outcome {
        timeout: timed_out,
        exit_code: if timed_out { -1 } else { err.unwrap_or(0) },
        stdout: stdout.into(),
        stderr: stderr.into(),
    }
}
pub fn env_with(base: &[String], extra: &BTreeMap<String, String>) -> Vec<String> {
    if extra.is_empty() {
        return base.to_vec();
    }
    let mut out = Vec::new();
    for kv in base {
        let k = kv.split_once('=').map(|x| x.0).unwrap_or(kv);
        if !extra.contains_key(k) {
            out.push(kv.clone())
        }
    }
    for (k, v) in extra {
        out.push(format!("{k}={v}"));
    }
    out
}
pub fn index_byte(s: &str, c: u8) -> i32 {
    s.as_bytes()
        .iter()
        .position(|b| *b == c)
        .map(|i| i as i32)
        .unwrap_or(-1)
}
pub fn sorted_keys(m: &BTreeMap<String, String>) -> Vec<String> {
    m.keys().cloned().collect()
}
pub fn sort_strings(a: &mut [String]) {
    a.sort();
}
pub fn environ() -> Vec<String> {
    let mut env = crate::util::strip_hook_git_env(
        &std::env::vars()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>(),
    );
    crate::machine::build_env(&mut env);
    env
}

/// The worker environment with `HIVE_CLI`'s directory first on `PATH`, so
/// the `hive` the brain handed is the one a worker finds.
pub fn worker_env_with_cli_path(base: &[String], extra: &BTreeMap<String, String>) -> Vec<String> {
    let Some(cli) = extra.get("HIVE_CLI").filter(|s| !s.is_empty()) else {
        return env_with(base, extra);
    };
    let dir = std::path::Path::new(cli)
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let path = extra.get("PATH").cloned().unwrap_or_else(|| {
        base.iter()
            .find_map(|kv| kv.strip_prefix("PATH=").map(ToOwned::to_owned))
            .unwrap_or_default()
    });
    if std::env::split_paths(&path).any(|p| p.display().to_string() == dir) {
        return env_with(base, extra);
    }
    let mut merged = extra.clone();
    let sep = if cfg!(windows) { ";" } else { ":" };
    let old = extra.get("PATH").cloned().unwrap_or_else(|| {
        base.iter()
            .find_map(|kv| kv.strip_prefix("PATH=").map(ToOwned::to_owned))
            .unwrap_or_default()
    });
    merged.insert(
        "PATH".into(),
        if old.is_empty() {
            dir
        } else {
            format!("{dir}{sep}{old}")
        },
    );
    env_with(base, &merged)
}

// Unix-only: they drive `/bin/sh` and real process groups.
#[cfg(all(test, unix))]
mod process_tree_tests {
    use super::*;

    fn alive(pid: i32) -> bool {
        unsafe { libc::kill(pid, 0) == 0 }
    }

    fn sh(script: &str) -> Vec<String> {
        vec!["/bin/sh".into(), "-c".into(), script.into()]
    }

    fn env() -> Vec<String> {
        vec!["PATH=/usr/bin:/bin".into()]
    }

    fn bg_pid(dir: &Path) -> i32 {
        std::fs::read_to_string(dir.join("bg.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }

    #[test]
    fn run_group_ends_the_background_children_of_a_finished_command() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_group(
            &crate::ctx::CancellationToken::new(),
            &sh("sleep 300 & echo $! > bg.pid; echo done"),
            &dir.path().display().to_string(),
            &env(),
            b"",
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(out.exit_code, 0, "{out:?}");
        assert!(!out.timeout);
        assert_eq!(out.stdout, "done\n");
        let bg = bg_pid(dir.path());
        assert!(!alive(bg), "sleep 300 (pid {bg}) outlived the command");
    }

    #[test]
    fn run_group_returns_although_a_background_child_held_the_pipes() {
        let dir = tempfile::tempdir().unwrap();
        let start = Instant::now();
        let out = run_group(
            &crate::ctx::CancellationToken::new(),
            &sh("sleep 300 & echo held"),
            &dir.path().display().to_string(),
            &env(),
            b"",
            Duration::from_secs(10),
        )
        .unwrap();
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "took {:?}",
            start.elapsed()
        );
        assert_eq!(out.stdout, "held\n");
        assert_eq!(out.exit_code, 0);
    }

    #[test]
    fn run_group_on_timeout_kills_the_whole_group() {
        let dir = tempfile::tempdir().unwrap();
        let start = Instant::now();
        let out = run_group(
            &crate::ctx::CancellationToken::new(),
            &sh("sleep 300 & echo $! > bg.pid; sleep 300"),
            &dir.path().display().to_string(),
            &env(),
            b"",
            Duration::from_millis(200),
        )
        .unwrap();
        assert!(out.timeout);
        assert_eq!(out.exit_code, -1);
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "took {:?}",
            start.elapsed()
        );
        let bg = bg_pid(dir.path());
        let deadline = Instant::now() + Duration::from_secs(5);
        while alive(bg) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            !alive(bg),
            "background sleep (pid {bg}) survived the timeout"
        );
    }

    #[test]
    fn wait_command_ends_the_group_after_a_normal_exit() {
        let dir = tempfile::tempdir().unwrap();
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c")
            .arg("sleep 300 & echo $! > bg.pid")
            .current_dir(dir.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let (err, timed_out, _) = wait_command(
            &crate::ctx::CancellationToken::new(),
            &mut cmd,
            Duration::from_secs(10),
            Duration::from_millis(500),
            None,
        );
        assert!(err.is_none());
        assert!(!timed_out);
        let bg = bg_pid(dir.path());
        assert!(!alive(bg), "sleep 300 (pid {bg}) outlived wait_command");
    }

    #[test]
    fn sweep_job_dir_logs_what_it_killed_and_spares_the_rest() {
        let job = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        // `exec`, so each spawn is one process under every shell: dash keeps
        // itself as the parent of a lone command, and the sweep would then
        // report two stragglers where bash leaves one.
        let spawn = |dir: &Path| {
            let mut cmd = Command::new("/bin/sh");
            cmd.arg("-c")
                .arg("exec sleep 300")
                .current_dir(dir)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            own_process_group(&mut cmd);
            cmd.spawn().unwrap()
        };
        let mut inside = spawn(job.path());
        let mut bystander = spawn(other.path());
        let inside_pid = inside.id() as i32;
        let deadline = Instant::now() + Duration::from_secs(10);
        while !processes_under(job.path())
            .iter()
            .any(|p| p.pid == inside_pid)
        {
            assert!(
                Instant::now() < deadline,
                "process never showed under the job dir"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut lines = Vec::new();
        let killed = sweep_job_dir(&job.path().display().to_string(), &mut |l| lines.push(l));
        assert!(killed.iter().any(|k| k.pid == inside_pid), "{killed:?}");
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains("killed 1 straggler process(es) under"),
            "{lines:?}"
        );
        assert!(lines[0].contains(&format!("pid {inside_pid}")), "{lines:?}");
        assert!(!inside.wait().unwrap().success());
        std::thread::sleep(Duration::from_millis(100));
        assert!(bystander.try_wait().unwrap().is_none(), "bystander died");
        ProcessGroup::with_grace(bystander.id() as i32, Duration::from_secs(2)).terminate_reaping(
            || {
                let _ = bystander.try_wait();
            },
        );
        let _ = bystander.wait();
        let mut quiet = Vec::new();
        assert!(
            sweep_job_dir(&job.path().display().to_string(), &mut |l| quiet.push(l)).is_empty()
        );
        assert!(quiet.is_empty());
    }
}
