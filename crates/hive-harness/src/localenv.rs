use crate::background::{OUTPUT_BUFFER_LIMIT, Process};
use crate::harness::{Environment, Observation};
use hive_provider::CancelToken;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub use hive_cli::procs::{
    DEFAULT_KILL_GRACE, KilledProc, ProcessGroup, kill_tree_under, kill_tree_under_sparing,
    kill_tree_under_with_grace, processes_under,
};
use hive_cli::procs::{ProcInfo, kill_tree_under_sparing_in};

/// How long the output readers may lag behind once every writer we know of
/// is dead; a pipe held by something we could not kill must not hang a step.
const OUTPUT_DRAIN: Duration = Duration::from_secs(2);

/// How long the wait sleeps between looks at the cancel flag when the child
/// has not exited; a step of many minutes must not keep a core busy polling.
const WAIT_TICK: Duration = Duration::from_millis(250);

/// The environment variable the runner sets on a job worker naming the
/// throwaway clone the job works in; only that directory is ever swept.
pub const CLONE_ENV: &str = "HIVE_CLONE";

#[derive(Clone, Debug)]
pub struct LocalEnv {
    cwd: String,
    env: Vec<String>,
    kill_grace: Duration,
    sweep_dir: Option<PathBuf>,
    /// Process groups of the background processes started through
    /// [`Environment::spawn`] and still alive: the sweep after each command
    /// leaves them be. Shared with the forks a subagent gets, whose sweeps
    /// must not take the parent's processes either.
    spared: Arc<Mutex<HashSet<i32>>>,
    /// The processes in groups of their own seen descending from a spared
    /// group, by pid: a worker whose parent has since exited is reparented
    /// and its ancestry no longer leads back, yet it is still the managed
    /// process's work. Shared with the forks like `spared`.
    lineage: Arc<Mutex<HashMap<i32, Descent>>>,
    /// The sandbox every command runs under in a lockdown session
    /// ([`crate::lockdown`]); None runs them as they are.
    lockdown: Option<crate::lockdown::Lockdown>,
}

pub fn new_local_env(cwd: impl Into<String>, env: Option<Vec<String>>) -> LocalEnv {
    let env = env.unwrap_or_else(|| std::env::vars().map(|(k, v)| format!("{k}={v}")).collect());
    let cwd = cwd.into();
    let sweep_dir = job_clone_dir(&cwd, &env);
    LocalEnv {
        cwd,
        env,
        kill_grace: DEFAULT_KILL_GRACE,
        sweep_dir,
        spared: Arc::new(Mutex::new(HashSet::new())),
        lineage: Arc::new(Mutex::new(HashMap::new())),
        lockdown: None,
    }
}

/// How many parents the sweep climbs from a process looking for a managed
/// one; a deeper chain (or a loop in a listing taken mid-change) is not
/// followed further and the process counts as a straggler.
const ANCESTRY_LIMIT: usize = 64;

/// What the sweep remembers of a process seen descending from a managed
/// background process: its own group then, and the managed group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Descent {
    pgid: i32,
    root: i32,
}

/// The spared group `p` works for: its own group, a remembered descent that
/// still matches (same pid in the same group, the managed process still
/// running), or the first such ancestor within [`ANCESTRY_LIMIT`] parents.
/// `parents` maps pid to (ppid, pgid) from the same listing as `p`.
fn managed_root(
    p: &ProcInfo,
    parents: &HashMap<i32, (i32, i32)>,
    spared: &HashSet<i32>,
    lineage: &HashMap<i32, Descent>,
) -> Option<i32> {
    let known = |pid: i32, pgid: i32| {
        if spared.contains(&pgid) {
            return Some(pgid);
        }
        lineage
            .get(&pid)
            .filter(|d| d.pgid == pgid && spared.contains(&d.root))
            .map(|d| d.root)
    };
    if let Some(root) = known(p.pid, p.pgid) {
        return Some(root);
    }
    let mut pid = p.ppid;
    for _ in 0..ANCESTRY_LIMIT {
        let &(ppid, pgid) = parents.get(&pid)?;
        if let Some(root) = known(pid, pgid) {
            return Some(root);
        }
        if ppid <= 1 || ppid == pid {
            return None;
        }
        pid = ppid;
    }
    None
}

/// Updates `lineage` from one listing and says which processes of it the
/// sweep spares: entries whose process is gone, changed group or whose
/// managed process ended are dropped, and every process now descending from
/// a spared group is recorded, so it stays spared after its parent exits.
fn spared_pids(
    listing: &[ProcInfo],
    spared: &HashSet<i32>,
    lineage: &mut HashMap<i32, Descent>,
) -> HashSet<i32> {
    let parents: HashMap<i32, (i32, i32)> =
        listing.iter().map(|p| (p.pid, (p.ppid, p.pgid))).collect();
    lineage.retain(|pid, d| {
        spared.contains(&d.root) && parents.get(pid).is_some_and(|&(_, pgid)| pgid == d.pgid)
    });
    if spared.is_empty() {
        return HashSet::new();
    }
    let seen: Vec<(i32, Descent)> = listing
        .iter()
        .filter_map(|p| {
            managed_root(p, &parents, spared, lineage)
                .map(|root| (p.pid, Descent { pgid: p.pgid, root }))
        })
        .collect();
    let pids = seen.iter().map(|(pid, _)| *pid).collect();
    lineage.extend(seen.into_iter().filter(|(_, d)| !spared.contains(&d.pgid)));
    pids
}

/// The job clone to sweep for stragglers: `HIVE_CLONE` from the worker's
/// environment, and only when the harness works inside it. A human running
/// `hive harness run` in their own checkout has no clone and gets no sweep;
/// their editor, shells and watchers in that tree are not ours to kill.
fn job_clone_dir(cwd: &str, env: &[String]) -> Option<PathBuf> {
    let clone = env
        .iter()
        .find_map(|kv| kv.strip_prefix(&format!("{CLONE_ENV}=")))
        .map(Path::new)
        .filter(|p| !p.as_os_str().is_empty() && p.is_absolute())?;
    let clone_variants = [
        clone.to_path_buf(),
        std::fs::canonicalize(clone).unwrap_or_else(|_| clone.to_path_buf()),
    ];
    let cwd_variants = [
        PathBuf::from(cwd),
        std::fs::canonicalize(cwd).unwrap_or_else(|_| PathBuf::from(cwd)),
    ];
    let inside = cwd_variants
        .iter()
        .any(|c| clone_variants.iter().any(|d| c.starts_with(d)));
    (inside && hive_cli::procs::sweepable_dir(clone)).then(|| clone.to_path_buf())
}

pub use new_local_env as NewLocalEnv;

impl LocalEnv {
    pub fn new(cwd: impl Into<String>, env: Option<Vec<String>>) -> Self {
        new_local_env(cwd, env)
    }

    /// How long a command's leftover processes get on SIGTERM before SIGKILL.
    pub fn with_kill_grace(mut self, grace: Duration) -> Self {
        self.kill_grace = grace;
        self
    }

    /// The directory swept for stragglers after each command and when the
    /// run ends (`None` turns the sweep off; the command's own process group
    /// is always ended).
    pub fn with_sweep_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.sweep_dir = dir.filter(|d| hive_cli::procs::sweepable_dir(d));
        self
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    /// Runs every command (foreground, background and hook lines alike)
    /// under the lockdown sandbox, and marks the environment with
    /// [`crate::lockdown::env_lines`].
    pub fn with_lockdown(mut self, lockdown: Option<crate::lockdown::Lockdown>) -> Self {
        if lockdown.is_some() {
            for line in crate::lockdown::env_lines() {
                let key = line.split_once('=').map(|(k, _)| k).unwrap_or(&line);
                self.env
                    .retain(|kv| kv.split_once('=').map(|(k, _)| k) != Some(key));
                self.env.push(line);
            }
        }
        self.lockdown = lockdown;
        self
    }

    /// The lockdown the commands run under, if any.
    pub fn lockdown(&self) -> Option<&crate::lockdown::Lockdown> {
        self.lockdown.as_ref()
    }

    pub fn sweep_dir(&self) -> Option<&Path> {
        self.sweep_dir.as_deref()
    }

    fn sweep(&self) -> Vec<KilledProc> {
        match &self.sweep_dir {
            Some(dir) => {
                let spared = self
                    .spared
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                // A managed background process's children may lead groups
                // of their own (`next build` starts its type-check worker
                // detached): they are still its work, not a command's
                // stragglers, so anything descending from a spared group is
                // spared too. Killing that worker failed the console's build
                // under a check run in the background, and with it the check.
                // The ancestry comes from the very listing the sweep kills
                // from: a worker born after a separate parent listing found
                // no parent there and was taken for a straggler.
                let listing = hive_cli::procs::list_processes();
                let keep = spared_pids(
                    &listing,
                    &spared,
                    &mut self.lineage.lock().unwrap_or_else(|e| e.into_inner()),
                );
                kill_tree_under_sparing_in(dir, self.kill_grace, &listing, |p| {
                    keep.contains(&p.pid)
                })
            }
            None => Vec::new(),
        }
    }

    /// The command as a child process: a fresh `/bin/sh -c` in the working
    /// directory with the environment's variables, leading its own process
    /// group, stdin closed, stdout and stderr piped.
    fn command(&self, command: &str) -> Command {
        let mut cmd = Command::new("/bin/sh");
        let command = match &self.lockdown {
            Some(l) => crate::lockdown::wrap_command(l, command),
            None => command.to_string(),
        };
        cmd.arg("-c")
            .arg(command)
            .current_dir(&self.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env_clear();
        for kv in &self.env {
            if let Some((k, v)) = kv.split_once('=') {
                cmd.env(k, v);
            }
        }
        hive_cli::procs::own_process_group(&mut cmd);
        cmd
    }
}

/// A background process of a [`LocalEnv`]: its own process group, both
/// pipes drained into one bounded buffer by their threads, the exit
/// collected by a parked waiter.
pub struct LocalProcess {
    pid: i32,
    group: ProcessGroup,
    buf: Arc<Mutex<OutputBuffer>>,
    exit_rx: Receiver<std::io::Result<ExitStatus>>,
    /// One message per pipe pump when it reaches EOF; `pumps` counts those
    /// still to report.
    eof_rx: Receiver<()>,
    pumps: usize,
    exit: Option<i32>,
    /// True once the child has ended, set by the waiter thread: the exit
    /// itself is only read when someone asks for it, and the list of
    /// running commands is shown by someone who cannot ask.
    ended: Arc<AtomicBool>,
    spared: Arc<Mutex<HashSet<i32>>>,
}

/// The output of a background process, bounded: once over the limit the
/// oldest bytes go and are counted, so a chatty server cannot take the
/// memory of the run.
#[derive(Default)]
struct OutputBuffer {
    data: Vec<u8>,
    dropped: usize,
}

impl OutputBuffer {
    fn push(&mut self, chunk: &[u8]) {
        self.data.extend_from_slice(chunk);
        if self.data.len() > OUTPUT_BUFFER_LIMIT {
            let excess = self.data.len() - OUTPUT_BUFFER_LIMIT;
            self.data.drain(..excess);
            self.dropped += excess;
        }
    }

    fn take(&mut self) -> (Vec<u8>, usize) {
        (
            std::mem::take(&mut self.data),
            std::mem::take(&mut self.dropped),
        )
    }
}

fn pump(
    reader: Option<impl Read + Send + 'static>,
    buf: Arc<Mutex<OutputBuffer>>,
    eof: std::sync::mpsc::Sender<()>,
) {
    thread::spawn(move || {
        if let Some(mut r) = reader {
            let mut chunk = [0u8; 8192];
            loop {
                match r.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(&chunk[..n]),
                }
            }
        }
        let _ = eof.send(());
    });
}

impl LocalProcess {
    fn forget(&self) {
        self.spared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.pid);
    }

    fn note_exit(&mut self, status: std::io::Result<ExitStatus>) {
        self.exit = Some(match status {
            Ok(s) => exit_code(s),
            Err(_) => 127,
        });
        self.forget();
        self.drain_pumps();
    }

    /// The exit can land before the last bytes are read off the pipes; wait
    /// for the pumps to see EOF, briefly, since a grandchild that kept the
    /// pipe may never close it.
    fn drain_pumps(&mut self) {
        let deadline = Instant::now() + OUTPUT_DRAIN;
        while self.pumps > 0 {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            match self.eof_rx.recv_timeout(deadline - now) {
                Ok(()) => self.pumps -= 1,
                Err(_) => break,
            }
        }
    }
}

impl Process for LocalProcess {
    fn pid(&self) -> i32 {
        self.pid
    }

    fn exit_code(&mut self) -> Option<i32> {
        if self.exit.is_none()
            && let Ok(status) = self.exit_rx.try_recv()
        {
            self.note_exit(status);
        }
        self.exit
    }

    fn take_output(&mut self) -> (String, usize) {
        let (data, dropped) = self.buf.lock().unwrap_or_else(|e| e.into_inner()).take();
        (String::from_utf8_lossy(&data).to_string(), dropped)
    }

    fn peek_output(&self) -> String {
        String::from_utf8_lossy(&self.buf.lock().unwrap_or_else(|e| e.into_inner()).data)
            .to_string()
    }

    fn wait(&mut self, cancel: &CancelToken, timeout: Duration) -> bool {
        if self.exit_code().is_some() {
            return true;
        }
        let deadline = Instant::now() + timeout;
        loop {
            if cancel.is_cancelled() {
                return false;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            match self.exit_rx.recv_timeout(WAIT_TICK.min(deadline - now)) {
                Ok(status) => {
                    self.note_exit(status);
                    return true;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return false,
            }
        }
    }

    fn stop(&mut self) -> bool {
        if self.exit_code().is_some() {
            return false;
        }
        self.group.terminate();
        // The waiter reaps the child; give it a moment to report.
        if let Ok(status) = self.exit_rx.recv_timeout(OUTPUT_DRAIN) {
            self.note_exit(status);
        } else {
            self.exit = Some(137);
            // Taken as ended from here on, whatever the waiter still does.
            self.ended.store(true, Ordering::SeqCst);
            self.forget();
        }
        true
    }

    fn ended_flag(&self) -> Arc<AtomicBool> {
        self.ended.clone()
    }
}

impl Drop for LocalProcess {
    fn drop(&mut self) {
        // An armed group ends on drop; the spared entry must not outlive it.
        self.forget();
    }
}

/// Reads a pipe on its own thread into a shared buffer; `done` fires at EOF.
fn drain(
    reader: Option<impl Read + Send + 'static>,
) -> (Arc<Mutex<Vec<u8>>>, std::sync::mpsc::Receiver<()>) {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let (tx, rx) = std::sync::mpsc::channel();
    let sink = buf.clone();
    thread::spawn(move || {
        if let Some(mut r) = reader {
            let mut chunk = [0u8; 8192];
            loop {
                match r.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => sink.lock().unwrap().extend_from_slice(&chunk[..n]),
                }
            }
        }
        let _ = tx.send(());
    });
    (buf, rx)
}

fn collect(
    buf: &Arc<Mutex<Vec<u8>>>,
    done: &std::sync::mpsc::Receiver<()>,
    deadline: Instant,
) -> Vec<u8> {
    let _ = done.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    std::mem::take(&mut *buf.lock().unwrap())
}

/// The note appended to a command's output when processes it left behind had
/// to be killed; the model learns that background work does not survive.
pub fn stragglers_note(killed: &[KilledProc]) -> String {
    let names: Vec<String> = killed
        .iter()
        .map(|k| {
            format!(
                "{} (pid {}{})",
                if k.name.is_empty() { "?" } else { &k.name },
                k.pid,
                if k.forced { ", SIGKILL" } else { "" }
            )
        })
        .collect();
    format!(
        "[harness] killed {} background process(es) this command left running: {}. Background processes do not outlive a command; to keep one running, call bash with background:true and manage it with the process tool.",
        killed.len(),
        names.join(", ")
    )
}

impl Environment for LocalEnv {
    fn execute(&mut self, cancel: &CancelToken, command: &str, timeout: Duration) -> Observation {
        let start = Instant::now();
        let mut cmd = self.command(command);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                return Observation {
                    output: e.to_string(),
                    exit_code: 127,
                    duration: start.elapsed(),
                    timed_out: false,
                    ..Observation::default()
                };
            }
        };
        let pid = child.id() as i32;
        let mut group = ProcessGroup::with_grace(pid, self.kill_grace);
        let (out_buf, out_done) = drain(child.stdout.take());
        let (err_buf, err_done) = drain(child.stderr.take());
        // A thread parked in waitpid reaps the child the moment it exits;
        // this thread only wakes for that, or every WAIT_TICK to look at the
        // cancel flag and the clock.
        let (exit_tx, exit_rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let _ = exit_tx.send(child.wait());
        });
        let status = loop {
            let elapsed = start.elapsed();
            if cancel.is_cancelled() || (!timeout.is_zero() && elapsed >= timeout) {
                break None;
            }
            let nap = if timeout.is_zero() {
                WAIT_TICK
            } else {
                WAIT_TICK.min(timeout - elapsed)
            };
            match exit_rx.recv_timeout(nap) {
                Ok(Ok(status)) => break Some(status),
                Ok(Err(e)) => {
                    group.terminate();
                    return Observation {
                        output: e.to_string(),
                        exit_code: 127,
                        timed_out: false,
                        duration: start.elapsed(),
                        ..Observation::default()
                    };
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break None,
            }
        };
        let timed_out = status.is_none();
        // The command's process group ends with the command: `cmd &`, nohup
        // children and servers go too, and so do processes that left the
        // group but still work under the directory. The parked thread reaps
        // the child itself.
        let mut killed: Vec<KilledProc> = group
            .terminate()
            .into_iter()
            .filter(|k| k.pid != pid)
            .collect();
        let code = match status {
            Some(s) => exit_code(s),
            None => {
                let _ = exit_rx.recv_timeout(OUTPUT_DRAIN);
                -1
            }
        };
        killed.extend(self.sweep());
        let deadline = Instant::now() + OUTPUT_DRAIN;
        let mut data = collect(&out_buf, &out_done, deadline);
        data.extend(collect(&err_buf, &err_done, deadline));
        let mut output = String::from_utf8_lossy(&data).to_string();
        if !killed.is_empty() {
            if !output.is_empty() && !output.ends_with('\n') {
                output.push('\n');
            }
            output.push_str(&stragglers_note(&killed));
        }
        Observation {
            output,
            exit_code: if timed_out { -1 } else { code },
            timed_out,
            duration: start.elapsed(),
            ..Observation::default()
        }
    }

    fn close(&mut self) -> Vec<KilledProc> {
        self.sweep()
    }

    fn fork(&self) -> Option<Box<dyn Environment>> {
        Some(Box::new(self.clone()))
    }

    fn offers_background(&self) -> bool {
        true
    }

    fn spawn(&mut self, command: &str) -> Result<Box<dyn Process>, String> {
        let mut cmd = self.command(command);
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        let pid = child.id() as i32;
        self.spared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(pid);
        let buf = Arc::new(Mutex::new(OutputBuffer::default()));
        let (eof_tx, eof_rx) = std::sync::mpsc::channel();
        pump(child.stdout.take(), buf.clone(), eof_tx.clone());
        pump(child.stderr.take(), buf.clone(), eof_tx);
        let (exit_tx, exit_rx) = std::sync::mpsc::channel();
        let ended = Arc::new(AtomicBool::new(false));
        let flag = ended.clone();
        thread::spawn(move || {
            let status = child.wait();
            // Before the send: once the exit can be read, the flag says so.
            flag.store(true, Ordering::SeqCst);
            let _ = exit_tx.send(status);
        });
        Ok(Box::new(LocalProcess {
            pid,
            group: ProcessGroup::with_grace(pid, self.kill_grace),
            buf,
            exit_rx,
            eof_rx,
            pumps: 2,
            exit: None,
            ended,
            spared: self.spared.clone(),
        }))
    }

    fn info(&self) -> BTreeMap<String, String> {
        let mut info = BTreeMap::from([
            ("cwd".to_string(), self.cwd.clone()),
            ("os".to_string(), hive_gitenv::GOOS.to_string()),
            ("shell".to_string(), "/bin/sh".to_string()),
        ]);
        if let Some(l) = &self.lockdown {
            info.insert("lockdown".to_string(), l.describe());
        }
        info
    }
}

pub fn exit_code(status: std::process::ExitStatus) -> i32 {
    status.code().unwrap_or_else(|| {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            if let Some(sig) = status.signal() {
                return 128 + sig;
            }
        }
        127
    })
}

/// SIGTERM the group, give it `DEFAULT_KILL_GRACE`, then SIGKILL it.
pub fn kill_process_group(pid: i32) {
    ProcessGroup::new(pid).terminate();
}

// The tests drive sh, background children and real process groups: unix
// only until the Windows port gives them Job Object counterparts.
#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn alive(pid: i32) -> bool {
        unsafe { libc::kill(pid, 0) == 0 }
    }

    fn wait_until(mut cond: impl FnMut() -> bool, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !cond() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn env_in(dir: &Path) -> LocalEnv {
        LocalEnv::new(
            dir.display().to_string(),
            Some(vec!["PATH=/usr/bin:/bin".into()]),
        )
        .with_kill_grace(Duration::from_millis(300))
        .with_sweep_dir(None)
    }

    #[test]
    fn background_children_do_not_outlive_the_command() {
        let dir = tempfile::tempdir().unwrap();
        let mut env = env_in(dir.path());
        let obs = env.execute(
            &CancelToken::new(),
            "sleep 300 & echo $! > bg.pid; echo started",
            Duration::from_secs(10),
        );
        assert_eq!(obs.exit_code, 0, "{}", obs.output);
        assert!(!obs.timed_out);
        assert!(obs.output.starts_with("started\n"), "{}", obs.output);
        let bg: i32 = std::fs::read_to_string(dir.path().join("bg.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(!alive(bg), "sleep 300 (pid {bg}) survived the command");
        assert!(
            obs.output
                .contains("[harness] killed 1 background process(es)"),
            "{}",
            obs.output
        );
        assert!(
            obs.output.contains(&format!("(pid {bg})"))
                || obs.output.contains(&format!("(pid {bg}, SIGKILL)")),
            "{}",
            obs.output
        );
    }

    #[test]
    fn a_command_without_leftovers_reports_nothing_extra() {
        let dir = tempfile::tempdir().unwrap();
        let mut env = env_in(dir.path());
        let obs = env.execute(&CancelToken::new(), "echo clean", Duration::from_secs(10));
        assert_eq!(obs.output, "clean\n");
        assert_eq!(obs.exit_code, 0);
    }

    #[test]
    fn a_command_holding_the_pipe_from_the_background_still_returns() {
        // The background child inherits stdout; the command must not hang on
        // the reader once the child is dead.
        let dir = tempfile::tempdir().unwrap();
        let mut env = env_in(dir.path());
        let start = Instant::now();
        let obs = env.execute(
            &CancelToken::new(),
            "sleep 300 & echo holding",
            Duration::from_secs(10),
        );
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "took {:?}",
            start.elapsed()
        );
        assert!(obs.output.starts_with("holding\n"), "{}", obs.output);
        assert_eq!(obs.exit_code, 0);
    }

    #[test]
    fn the_sweep_takes_processes_under_the_clone_and_leaves_bystanders() {
        let clone = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let spawn = |dir: &Path| {
            let mut cmd = Command::new("/bin/sh");
            cmd.arg("-c")
                .arg("sleep 300")
                .current_dir(dir)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            hive_cli::procs::own_process_group(&mut cmd);
            cmd.spawn().unwrap()
        };
        let mut escaped = spawn(clone.path());
        let mut bystander = spawn(elsewhere.path());
        let escaped_pid = escaped.id() as i32;
        let bystander_pid = bystander.id() as i32;
        wait_until(
            || {
                processes_under(clone.path())
                    .iter()
                    .any(|p| p.pid == escaped_pid)
            },
            "the escaped process to show up under the clone",
        );
        let mut env = env_in(clone.path()).with_sweep_dir(Some(clone.path().to_path_buf()));
        assert_eq!(env.sweep_dir(), Some(clone.path()));
        let obs = env.execute(&CancelToken::new(), "echo swept", Duration::from_secs(10));
        assert_eq!(obs.exit_code, 0);
        assert!(obs.output.starts_with("swept\n"), "{}", obs.output);
        assert!(
            obs.output.contains(&format!("pid {escaped_pid}")),
            "{}",
            obs.output
        );
        assert!(!escaped.wait().unwrap().success());
        thread::sleep(Duration::from_millis(100));
        assert!(
            bystander.try_wait().unwrap().is_none(),
            "bystander outside the clone was killed"
        );
        assert!(alive(bystander_pid));
        ProcessGroup::with_grace(bystander_pid, Duration::from_secs(2)).terminate_reaping(|| {
            let _ = bystander.try_wait();
        });
        let _ = bystander.wait();
        assert!(env.close().is_empty());
    }

    #[test]
    fn the_sweep_is_limited_to_the_job_clone_named_by_the_runner() {
        let clone = tempfile::tempdir().unwrap();
        let clone_s = clone.path().display().to_string();
        let inside = clone.path().join("src");
        std::fs::create_dir_all(&inside).unwrap();
        let inside_s = inside.display().to_string();
        let other = tempfile::tempdir().unwrap();
        let other_s = other.path().display().to_string();

        // A human's own checkout: no clone named, nothing is swept.
        assert_eq!(job_clone_dir(&inside_s, &["PATH=/bin".to_string()]), None);
        assert_eq!(
            LocalEnv::new(inside_s.clone(), Some(vec![])).sweep_dir(),
            None
        );

        // The worker's clone, the harness working inside it.
        let env = [format!("{CLONE_ENV}={clone_s}")];
        assert_eq!(
            job_clone_dir(&clone_s, &env),
            Some(clone.path().to_path_buf())
        );
        assert_eq!(
            job_clone_dir(&inside_s, &env),
            Some(clone.path().to_path_buf())
        );
        assert_eq!(
            LocalEnv::new(inside_s.clone(), Some(env.to_vec())).sweep_dir(),
            Some(clone.path())
        );

        // The clone named but the harness working elsewhere: not ours to sweep.
        assert_eq!(job_clone_dir(&other_s, &env), None);
        // Relative, empty, or too broad a clone is never swept.
        assert_eq!(
            job_clone_dir(&clone_s, &[format!("{CLONE_ENV}=rel/clone")]),
            None
        );
        assert_eq!(job_clone_dir(&clone_s, &[format!("{CLONE_ENV}=")]), None);
        let home = std::env::var("HOME").unwrap();
        assert_eq!(job_clone_dir(&home, &[format!("{CLONE_ENV}={home}")]), None);
        assert_eq!(
            LocalEnv::new(inside_s, Some(vec![]))
                .with_sweep_dir(Some(PathBuf::from("/")))
                .sweep_dir(),
            None
        );
    }

    #[test]
    fn a_spawned_process_outlives_commands_and_the_sweep_until_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let mut env = env_in(dir.path()).with_sweep_dir(Some(dir.path().to_path_buf()));
        assert!(env.offers_background());
        let mut p = env
            .spawn("echo started; i=0; while [ $i -lt 300 ]; do sleep 1; i=$((i+1)); echo tick $i; done")
            .unwrap();
        let pid = p.pid();
        assert!(alive(pid));
        assert!(!p.wait(&CancelToken::new(), Duration::from_millis(1200)));
        let (out, dropped) = p.take_output();
        assert!(out.starts_with("started\n"), "{out}");
        assert_eq!(dropped, 0);
        assert!(p.exit_code().is_none());
        // Another command runs and sweeps the directory: the managed
        // process is spared, a stray one is not.
        let obs = env.execute(
            &CancelToken::new(),
            "sleep 300 & echo $! > stray.pid; echo ran",
            Duration::from_secs(10),
        );
        assert_eq!(obs.exit_code, 0, "{}", obs.output);
        assert!(
            obs.output.contains("killed 1 background process"),
            "{}",
            obs.output
        );
        assert!(obs.output.contains("background:true"), "{}", obs.output);
        assert!(alive(pid), "the managed process was swept");
        // Output keeps coming; peek leaves it, take consumes it.
        wait_until(|| !p.peek_output().is_empty(), "a tick to arrive");
        let peeked = p.peek_output();
        let (taken, _) = p.take_output();
        assert!(taken.starts_with(&peeked), "{taken:?} vs {peeked:?}");
        assert!(taken.contains("tick"), "{taken}");
        assert!(p.peek_output().is_empty());
        assert!(p.stop());
        assert!(!p.stop());
        assert_eq!(p.exit_code(), Some(143), "SIGTERM ends the shell");
        wait_until(|| !alive(pid), "the stopped process to go");
        assert!(env.spared.lock().unwrap().is_empty());
        // The run's close sweeps what is left under the directory.
        assert!(env.close().is_empty());
    }

    #[test]
    fn the_sweep_spares_a_managed_process_child_in_a_group_of_its_own() {
        // `next build` under a check run in the background starts its
        // type-check worker in a process group of its own; the sweep after
        // the next command took it for a straggler and failed the build.
        let dir = tempfile::tempdir().unwrap();
        let mut env = env_in(dir.path()).with_sweep_dir(Some(dir.path().to_path_buf()));
        let mut p = env
            .spawn("perl -e 'setpgrp(0, 0); exec @ARGV' sleep 300 & echo $! > worker.pid; wait")
            .unwrap();
        let pid_file = dir.path().join("worker.pid");
        wait_until(
            || {
                std::fs::read_to_string(&pid_file)
                    .ok()
                    .and_then(|t| t.trim().parse::<i32>().ok())
                    .is_some_and(|w| {
                        hive_cli::procs::list_processes()
                            .iter()
                            .any(|i| i.pid == w && i.pgid == w && i.name == "sleep")
                    })
            },
            "the worker to lead its own group",
        );
        let worker: i32 = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let obs = env.execute(
            &CancelToken::new(),
            "sleep 300 & echo $! > stray.pid; echo ran",
            Duration::from_secs(10),
        );
        assert_eq!(obs.exit_code, 0, "{}", obs.output);
        assert!(
            obs.output.contains("killed 1 background process"),
            "the stray goes: {}",
            obs.output
        );
        assert!(alive(worker), "the managed process's worker was swept");
        assert!(alive(p.pid()));
        assert!(p.stop());
        // The run's close takes what the managed process left behind.
        let left = env.close();
        assert!(left.iter().any(|k| k.pid == worker), "{left:?}");
        wait_until(|| !alive(worker), "the worker to go at close");
    }

    #[test]
    fn a_managed_worker_stays_spared_after_its_parent_exits() {
        // The worker leads its own group under an intermediate shell of the
        // managed process; once that shell exits the worker is reparented
        // and its ancestry no longer leads back. The sweep that saw it
        // descend remembers it.
        let dir = tempfile::tempdir().unwrap();
        let mut env = env_in(dir.path()).with_sweep_dir(Some(dir.path().to_path_buf()));
        let mut p = env
            .spawn(
                "sh -c 'perl -e \"setpgrp(0, 0); exec @ARGV\" sleep 300 & echo $! > worker.pid; \
                 echo $$ > middle.pid; while [ ! -e go ]; do sleep 0.1; done'; sleep 300",
            )
            .unwrap();
        let read_pid = |name: &str| {
            std::fs::read_to_string(dir.path().join(name))
                .ok()
                .and_then(|t| t.trim().parse::<i32>().ok())
        };
        wait_until(
            || {
                read_pid("middle.pid").is_some()
                    && read_pid("worker.pid").is_some_and(|w| {
                        hive_cli::procs::list_processes()
                            .iter()
                            .any(|i| i.pid == w && i.pgid == w && i.name == "sleep")
                    })
            },
            "the worker to lead its own group",
        );
        let worker = read_pid("worker.pid").unwrap();
        let middle = read_pid("middle.pid").unwrap();
        let obs = env.execute(&CancelToken::new(), "echo first", Duration::from_secs(10));
        assert_eq!(
            obs.output, "first\n",
            "nothing swept while the parent lives"
        );
        std::fs::write(dir.path().join("go"), "").unwrap();
        wait_until(
            || {
                hive_cli::procs::list_processes()
                    .iter()
                    .any(|i| i.pid == worker && i.ppid != middle)
            },
            "the worker's parent to exit",
        );
        let obs = env.execute(
            &CancelToken::new(),
            "sleep 300 & echo $! > stray.pid; echo ran",
            Duration::from_secs(10),
        );
        assert!(
            obs.output.contains("killed 1 background process"),
            "the stray goes: {}",
            obs.output
        );
        assert!(alive(worker), "the orphaned worker was swept");
        assert!(p.stop());
        // With the managed process gone its remembered worker is a straggler.
        let left = env.close();
        assert!(left.iter().any(|k| k.pid == worker), "{left:?}");
        wait_until(|| !alive(worker), "the worker to go at close");
        assert!(env.lineage.lock().unwrap().is_empty());
    }

    fn proc_info(pid: i32, ppid: i32, pgid: i32) -> ProcInfo {
        ProcInfo {
            pid,
            ppid,
            pgid,
            name: "p".into(),
            cwd: PathBuf::new(),
            exe: PathBuf::new(),
        }
    }

    #[test]
    fn the_ancestry_walk_stops_at_its_limit() {
        // A chain of processes, each in a group of its own, under the
        // managed group 100: process 100 + n sits n parents below it.
        let chain = |len: i32| -> Vec<ProcInfo> {
            (0..=len)
                .map(|n| {
                    let pid = 100 + n;
                    proc_info(pid, if n == 0 { 1 } else { pid - 1 }, pid)
                })
                .collect()
        };
        let spared = HashSet::from([100]);
        let limit = ANCESTRY_LIMIT as i32;
        let listing = chain(limit + 1);
        let keep = spared_pids(&listing, &spared, &mut HashMap::new());
        assert!(keep.contains(&100), "the managed process itself");
        assert!(keep.contains(&(100 + limit)), "{limit} parents up: spared");
        assert!(
            !keep.contains(&(100 + limit + 1)),
            "{} parents up: past the limit, a straggler",
            limit + 1
        );
        // A loop in the listing ends at the limit as well.
        let looped = vec![proc_info(7, 8, 7), proc_info(8, 7, 8)];
        assert!(spared_pids(&looped, &spared, &mut HashMap::new()).is_empty());
    }

    #[test]
    fn the_remembered_lineage_follows_the_process_not_the_pid() {
        let spared = HashSet::from([100]);
        let mut lineage = HashMap::new();
        let first = vec![
            proc_info(100, 1, 100),
            proc_info(101, 100, 100),
            proc_info(102, 101, 102),
        ];
        let keep = spared_pids(&first, &spared, &mut lineage);
        assert_eq!(keep, HashSet::from([100, 101, 102]));
        assert_eq!(
            lineage,
            HashMap::from([(
                102,
                Descent {
                    pgid: 102,
                    root: 100
                }
            )]),
            "only the worker in a group of its own is remembered"
        );
        // Its parent exited: reparented to init, still spared.
        let orphaned = vec![proc_info(100, 1, 100), proc_info(102, 1, 102)];
        assert!(spared_pids(&orphaned, &spared, &mut lineage).contains(&102));
        // The pid reused by a process in another group: not the worker.
        let reused = vec![proc_info(100, 1, 100), proc_info(102, 1, 555)];
        assert!(!spared_pids(&reused, &spared, &mut lineage).contains(&102));
        assert!(lineage.is_empty());
        // Never seen descending: an orphan cannot be told from a straggler.
        assert!(!spared_pids(&orphaned, &spared, &mut lineage).contains(&102));
        // The managed process ended: what it left is forgotten.
        spared_pids(&first, &spared, &mut lineage);
        assert!(spared_pids(&orphaned, &HashSet::new(), &mut lineage).is_empty());
        assert!(lineage.is_empty());
    }

    #[test]
    fn a_spawned_process_that_ends_reports_its_exit_and_output() {
        let dir = tempfile::tempdir().unwrap();
        let mut env = env_in(dir.path());
        let mut p = env.spawn("echo out; echo err >&2; exit 3").unwrap();
        assert!(p.wait(&CancelToken::new(), Duration::from_secs(10)));
        assert_eq!(p.exit_code(), Some(3));
        let (out, dropped) = p.take_output();
        assert_eq!(dropped, 0);
        assert!(out.contains("out\n") && out.contains("err\n"), "{out}");
        assert!(!p.stop());
        let mut failed = env.spawn("exec nonexistent-binary-xyz").unwrap();
        assert!(failed.wait(&CancelToken::new(), Duration::from_secs(10)));
        assert_eq!(failed.exit_code(), Some(127));
    }

    #[test]
    fn the_output_buffer_drops_the_oldest_bytes_and_counts_them() {
        let mut buf = OutputBuffer::default();
        buf.push(&vec![b'a'; OUTPUT_BUFFER_LIMIT]);
        assert_eq!(buf.dropped, 0);
        buf.push(b"bcd");
        assert_eq!(buf.dropped, 3);
        assert_eq!(buf.data.len(), OUTPUT_BUFFER_LIMIT);
        assert!(buf.data.ends_with(b"bcd"));
        let (data, dropped) = buf.take();
        assert_eq!((data.len(), dropped), (OUTPUT_BUFFER_LIMIT, 3));
        assert_eq!(buf.take(), (Vec::new(), 0));
    }

    #[test]
    fn dropping_a_running_process_ends_its_group() {
        let dir = tempfile::tempdir().unwrap();
        let mut env = env_in(dir.path());
        let p = env.spawn("sleep 300").unwrap();
        let pid = p.pid();
        assert!(alive(pid));
        drop(p);
        wait_until(|| !alive(pid), "the dropped process to die");
        assert!(env.spared.lock().unwrap().is_empty());
    }

    #[test]
    fn a_timed_out_command_is_killed_with_its_children() {
        let dir = tempfile::tempdir().unwrap();
        let mut env = env_in(dir.path());
        let start = Instant::now();
        // The timeout must leave the shell time to fork and write bg.pid:
        // a shell killed first never writes it, so no wait after the fact
        // helps. Under a loaded verify 200ms and 500ms lost that race
        // (10-20% of runs with 36-48 CPU hogs); 1s and 2s never did.
        let obs = env.execute(
            &CancelToken::new(),
            "sleep 300 & echo $! > bg.pid; sleep 300",
            Duration::from_secs(2),
        );
        assert!(obs.timed_out);
        assert_eq!(obs.exit_code, -1);
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "took {:?}",
            start.elapsed()
        );
        let bg: i32 = std::fs::read_to_string(dir.path().join("bg.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        wait_until(|| !alive(bg), "the background sleep to die");
    }
}
