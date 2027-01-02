use anyhow::{Result, anyhow};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, RwLock};
use std::time::Duration;

/// Nice level of every process a measurement starts (harness, scorer and
/// what they build), the level the daemon gives the runs it dispatches: a
/// measurement must never crowd out the person using the machine.
#[cfg(unix)]
pub(crate) const MEASUREMENT_NICE: i32 = 10;

/// How many fixtures the current measurement runs at once; `isolated_env`
/// sizes each fixture's build jobs from it so N cold Cargo builds share the
/// cores instead of each taking them all.
static MEASURE_PARALLEL: AtomicUsize = AtomicUsize::new(1);

pub(crate) fn set_measure_parallel(n: usize) {
    MEASURE_PARALLEL.store(n.max(1), Ordering::SeqCst);
}

/// The daemon's cap on one build's jobs (`daemon.build_jobs`), 0 for none.
/// This crate has no store, so the runner hands the cap over before a
/// measurement; without it a measurement built on every core while the
/// daemon's own runs were held to half of them.
static BUILD_JOBS: AtomicUsize = AtomicUsize::new(0);

pub fn set_build_jobs(n: usize) {
    BUILD_JOBS.store(n, Ordering::SeqCst);
}

pub fn build_jobs() -> usize {
    BUILD_JOBS.load(Ordering::SeqCst)
}

/// Build jobs one fixture may use: the cores split between the fixtures
/// measured in parallel, under the daemon's cap when one is set, never
/// below one. An owner's own `CARGO_BUILD_JOBS` wins over both
/// (`isolated_env` leaves it alone).
pub(crate) fn fixture_build_jobs() -> usize {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let split = (cores / MEASURE_PARALLEL.load(Ordering::SeqCst).max(1)).max(1);
    match build_jobs() {
        0 => split,
        cap => split.min(cap),
    }
}

pub(crate) fn command_words(text: &str) -> Result<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut active = false;
    for r in text.chars() {
        if escaped {
            word.push(r);
            escaped = false;
            active = true;
            continue;
        }
        if r == '\\' && quote != Some('\'') {
            escaped = true;
            active = true;
            continue;
        }
        if let Some(q) = quote {
            if r == q {
                quote = None;
            } else {
                word.push(r);
            }
            continue;
        }
        match r {
            '\'' | '"' => {
                quote = Some(r);
                active = true;
            }
            ' ' | '\t' | '\n' => {
                if active {
                    words.push(std::mem::take(&mut word));
                    active = false;
                }
            }
            '\0' => return Err(anyhow!("NUL in command")),
            _ => {
                word.push(r);
                active = true;
            }
        }
    }
    if quote.is_some() || escaped {
        return Err(anyhow!("unclosed quote or escape in command"));
    }
    if active {
        words.push(word);
    }
    if words.is_empty() || words[0].is_empty() {
        return Err(anyhow!("empty command"));
    }
    Ok(words)
}
/// Tests swap the measurement harness for a script per store home: a command
/// line whose `{prompt}` (or trailing `-p`) takes the request.
pub(crate) static MEASUREMENT_HARNESS: LazyLock<RwLock<BTreeMap<String, String>>> =
    LazyLock::new(|| RwLock::new(BTreeMap::new()));

#[cfg(test)]
pub(crate) fn set_measurement_harness(home: &str, command: Option<String>) {
    let mut map = MEASUREMENT_HARNESS
        .write()
        .expect("measurement harness poisoned");
    match command {
        Some(command) => {
            map.insert(home.to_string(), command);
        }
        None => {
            map.remove(home);
        }
    }
}

pub(crate) fn harness_args(command: &str, request: &str) -> Result<Vec<String>> {
    let mut args = command_words(command).map_err(|_| {
        crate::fixtures::input_error(
            "Cannot start measurement harness",
            "the measurement harness is not a quoted executable and arguments",
            "hive evolve fixture list",
        )
    })?;
    let mut replaced = false;
    for arg in args.iter_mut().skip(1) {
        if arg == "<request>" || arg == "{prompt}" {
            *arg = request.to_string();
            replaced = true;
        }
    }
    if !replaced {
        for i in 0..args.len() {
            if args[i] == "-p" || args[i] == "--prompt" {
                if i != args.len() - 1 {
                    return Err(crate::fixtures::input_error(
                        "Cannot start measurement harness",
                        "use {prompt} for an existing prompt argument in the measurement harness",
                        "hive evolve fixture list",
                    ));
                }
                args.push(request.to_string());
                replaced = true;
                break;
            }
        }
    }
    if !replaced {
        args.push("-p".to_string());
        args.push(request.to_string());
    }
    Ok(args)
}
/// The measurement harness for one fixture request: `hive harness run` from
/// `exe` with the Settings limits - the same non-interactive runtime the
/// workers get, so a fixture can never wait at a permission prompt.
pub(crate) fn measurement_argv(
    s: &hive_store::Store,
    exe: &str,
    request: &str,
) -> Result<Vec<String>> {
    if let Some(command) = MEASUREMENT_HARNESS
        .read()
        .expect("measurement harness poisoned")
        .get(&s.home)
    {
        return harness_args(command, request);
    }
    if exe.is_empty() {
        return Err(crate::fixtures::input_error(
            "Cannot start measurement harness",
            "the hive executable is unknown",
            "run the measurement from an installed hive",
        ));
    }
    let model = s.measure_model();
    let mut argv = vec![
        exe.to_string(),
        "harness".to_string(),
        "run".to_string(),
        "-p".to_string(),
        request.to_string(),
        "--quiet".to_string(),
    ];
    for (flag, key) in [
        ("--max-steps", "harness.max_steps"),
        ("--step-timeout", "harness.step_timeout"),
        ("--commit-timeout", "harness.commit_timeout"),
        ("--output-limit", "harness.output_limit"),
        ("--max-cost", "harness.max_cost"),
        ("--keep-observations", "harness.keep_observations"),
    ] {
        let value = s.setting(key, "");
        if !value.trim().is_empty() {
            argv.extend([flag.to_string(), value.trim().to_string()]);
        }
    }
    let context_window = s.setting_int("harness.context_window");
    if context_window > 0 {
        argv.extend(["--context-window".to_string(), context_window.to_string()]);
    }
    let minutes = s.setting_int("minutes_per_job");
    if minutes > 1 {
        argv.extend(["--minutes".to_string(), (minutes - 1).to_string()]);
    }
    if !model.is_empty() {
        argv.extend(["--model".to_string(), model]);
    }
    let reasoning = s.measure_reasoning();
    if !reasoning.is_empty() && reasoning != "default" {
        argv.extend(["--reasoning".to_string(), reasoning]);
    }
    Ok(argv)
}
/// The isolated home carries the runner's provider logins and nothing else, so
/// the measured agent signs in like a worker without seeing the store.
pub(crate) fn seed_provider_logins(from_home: &str, to_home: &str) -> std::io::Result<()> {
    let src = std::path::Path::new(from_home)
        .join("private")
        .join("providers");
    let Ok(entries) = std::fs::read_dir(&src) else {
        return Ok(());
    };
    let dst = std::path::Path::new(to_home)
        .join("private")
        .join("providers");
    std::fs::create_dir_all(&dst)?;
    #[cfg(unix)]
    std::fs::set_permissions(&dst, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "json") || !path.is_file() {
            continue;
        }
        let target = dst.join(entry.file_name());
        std::fs::copy(&path, &target)?;
        #[cfg(unix)]
        std::fs::set_permissions(&target, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    }
    Ok(())
}
pub(crate) fn isolated_env(home: &str) -> Vec<String> {
    let mut env = Vec::new();
    for (key, value) in std::env::vars() {
        // The legacy prefix too: an outer run's PULSE_HOME or
        // PULSE_MEASURE_* would reach a scorer that reads the old names.
        if key.starts_with("HIVE_") || key.starts_with("PULSE_") || key.starts_with("GIT_") {
            continue;
        }
        if MEASUREMENT_CACHE_KEYS.contains(&key.as_str()) {
            continue;
        }
        env.push(format!("{key}={value}"));
    }
    env.extend([
        format!("HIVE_HOME={home}"),
        "HIVE_JOB=measurement".to_string(),
        "GIT_CONFIG_NOSYSTEM=1".to_string(),
        format!("GIT_CONFIG_GLOBAL={}", std::env::consts::EXE_SUFFIX).replace('\0', ""),
        "GIT_TERMINAL_PROMPT=0".to_string(),
        "GIT_OPTIONAL_LOCKS=0".to_string(),
    ]);
    if let Some(item) = env.iter_mut().find(|v| v.starts_with("GIT_CONFIG_GLOBAL=")) {
        *item = format!(
            "GIT_CONFIG_GLOBAL={}",
            std::path::Path::new("/dev/null").display()
        );
    }
    env.extend(measurement_cache_env(home));
    if !env.iter().any(|v| v.starts_with("CARGO_BUILD_JOBS=")) {
        env.push(format!("CARGO_BUILD_JOBS={}", fixture_build_jobs()));
    }
    // A measurement builds lean, like the daemon's jobs and the console's
    // sessions. Every run has a clone at a path of its own, so its incremental
    // cache is never read again; it only fills the shared target until the
    // disk floor empties it. The daemon's own value wins over both.
    for (key, value) in LEAN_BUILD_ENV {
        if std::env::var_os(key).is_none() {
            env.push(format!("{key}={value}"));
        }
    }
    env
}

const LEAN_BUILD_ENV: [(&str, &str); 2] =
    [("CARGO_INCREMENTAL", "0"), ("CARGO_PROFILE_DEV_DEBUG", "0")];

/// The recipe's CARGO_TARGET_DIR when the daemon runs with one that already
/// exists; `None` keeps the per-home cache so a bare environment stays isolated.
pub(crate) fn inherited_cargo_target_dir() -> Option<String> {
    let dir = std::env::var("CARGO_TARGET_DIR").ok()?;
    let path = Path::new(&dir);
    (path.is_absolute() && path.is_dir()).then_some(dir)
}

const MEASUREMENT_CACHE_KEYS: &[&str] = &[
    "CARGO_TARGET_DIR",
    "npm_config_cache",
    "GOCACHE",
    "GOMODCACHE",
    "PIP_CACHE_DIR",
    "UV_CACHE_DIR",
    "YARN_CACHE_FOLDER",
];

/// `<hive_home>/cache/cargo-target-measure/<project>`: the Cargo target the
/// measurements of one project share when the daemon has no
/// `CARGO_TARGET_DIR` of its own. A daemon started by launchd or systemd
/// carries no recipe variables, and a cold per-home target rebuilt every
/// dependency for each fixture run until the measurement passed its budget
/// ("context deadline exceeded"). The daemon's sweep keeps it in bounds
/// (`sweep_side_caches` in the runner): pruned like a shared Cargo target
/// every pass, removed whole once nothing was built into it for
/// `daemon.build_cache_keep_days` (an hour under the disk floor), and never
/// removed while a measurement root links to it
/// (`clones::measurement_cargo_targets`).
pub(crate) fn measurement_cargo_target(hive_home: &str, project: &str) -> std::path::PathBuf {
    let mut slug: String = project
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    while slug.starts_with('.') {
        slug.remove(0);
    }
    if slug.is_empty() {
        slug.push_str("project");
    }
    Path::new(hive_home)
        .join("cache")
        .join("cargo-target-measure")
        .join(slug)
}

/// Makes the measurement home's build caches. Its `build/cargo-target` links
/// to the daemon's own `CARGO_TARGET_DIR` when it has one, else to
/// `shared_target` (see [`measurement_cargo_target`]) when given; without
/// either it is a directory of its own.
pub(crate) fn prepare_measurement_caches(
    home: &str,
    shared_target: Option<&Path>,
) -> std::io::Result<()> {
    for (key, dir) in measurement_cache_dirs(home) {
        // Reuse the recipe's already-built dependencies: an empty per-home
        // cargo target rebuilt the whole workspace for every fixture clone,
        // and those rebuilds queued behind the single verify lock until the
        // job timed out. The per-home path stays the one the scorer sees;
        // it just points at the shared target so only the clone's own
        // crates (whose source paths differ) recompile.
        if key == "CARGO_TARGET_DIR"
            && let Some(shared) = inherited_cargo_target_dir().or_else(|| {
                let shared = shared_target?;
                std::fs::create_dir_all(shared).ok()?;
                Some(shared.display().to_string())
            })
            && std::fs::symlink_metadata(&dir).is_err()
        {
            if let Some(parent) = dir.parent() {
                std::fs::create_dir_all(parent)?;
            }
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&shared, &dir)?;
                continue;
            }
            // No link off unix yet (symlinks need privileges on Windows):
            // the per-home directory is made below as in a bare environment.
            #[cfg(not(unix))]
            let _ = shared;
        }
        std::fs::create_dir_all(dir)?;
    }
    Ok(())
}

/// Where a measurement home keeps its Cargo target: `build/cargo-target`, a
/// link to the shared target when `prepare_measurement_caches` made one.
pub(crate) fn measurement_cargo_link(home: &Path) -> std::path::PathBuf {
    measurement_cache_dirs(&home.display().to_string())
        .into_iter()
        .find(|(key, _)| *key == "CARGO_TARGET_DIR")
        .map(|(_, dir)| dir)
        .unwrap_or_else(|| home.join("build").join("cargo-target"))
}

fn measurement_cache_env(home: &str) -> Vec<String> {
    measurement_cache_dirs(home)
        .into_iter()
        .map(|(key, dir)| format!("{key}={}", dir.display()))
        .collect()
}

fn measurement_cache_dirs(home: &str) -> Vec<(&'static str, std::path::PathBuf)> {
    let build = Path::new(home).join("build");
    MEASUREMENT_CACHE_KEYS
        .iter()
        .zip([
            "cargo-target",
            "npm-cache",
            "go-cache",
            "go-mod",
            "pip-cache",
            "uv-cache",
            "yarn-cache",
        ])
        .map(|(key, dir)| (*key, build.join(dir)))
        .collect()
}
#[derive(Debug, Default)]
pub(crate) struct BoundedOutput {
    pub(crate) buf: Vec<u8>,
    pub(crate) limit: usize,
    pub(crate) overflow: bool,
}
impl Write for BoundedOutput {
    fn write(&mut self, p: &[u8]) -> std::io::Result<usize> {
        let n = p.len();
        let remaining = self.limit.saturating_sub(self.buf.len());
        if n > remaining {
            self.overflow = true;
        }
        self.buf.extend_from_slice(&p[..p.len().min(remaining)]);
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
pub(crate) fn run_process(
    cancel: &hive_bus::CancellationToken,
    cwd: &str,
    env: &[String],
    argv: &[String],
    stdout: &mut dyn Write,
) -> Result<()> {
    run_process_to(cancel, cwd, env, argv, stdout, &mut std::io::sink())
}
pub(crate) fn run_process_to(
    cancel: &hive_bus::CancellationToken,
    cwd: &str,
    env: &[String],
    argv: &[String],
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> Result<()> {
    if let Some(err) = cancel.err() {
        return Err(err.into());
    }
    if argv.is_empty() {
        return Err(anyhow!("empty command"));
    }
    // Resolved against the child's PATH here so the spawn stays a
    // posix_spawn (hive_cli::procs::resolve_program says why).
    let mut cmd = Command::new(hive_cli::procs::resolve_program(&argv[0], env));
    cmd.args(&argv[1..]);
    if !cwd.is_empty() {
        cmd.current_dir(cwd);
    }
    cmd.env_clear();
    for entry in env {
        if let Some((k, v)) = entry.split_once('=') {
            cmd.env(k, v);
        }
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    contain_process(&mut cmd);
    let mut child = cmd.spawn()?;
    lower_priority(&child);
    let out_rx = drain(child.stdout.take());
    let err_rx = drain(child.stderr.take());
    let done = cancel.done();
    let status = loop {
        if let Some(err) = cancel.err() {
            kill_group(&mut child);
            let _ = child.kill();
            let _ = child.wait();
            return Err(err.into());
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        // Wakes at once on cancel, otherwise looks at the child ten times a
        // second instead of a hundred.
        let _ = done.recv_timeout(Duration::from_millis(100));
    };
    // Whatever the command left running in its process group (a server
    // started with `&`) would hold the pipes open and keep the measurement
    // from ending; it goes with the group.
    kill_group(&mut child);
    stdout.write_all(&out_rx.recv_timeout(OUTPUT_DRAIN).unwrap_or_default())?;
    stderr.write_all(&err_rx.recv_timeout(OUTPUT_DRAIN).unwrap_or_default())?;
    if status.success() {
        Ok(())
    } else {
        Err(anyhow!("{status}"))
    }
}

/// How long the output readers may lag once the command and its group are
/// gone; a pipe a process outside the group still holds is given up on.
const OUTPUT_DRAIN: Duration = Duration::from_secs(2);

/// Reads a child's pipe to its end on a thread, so a chatty build or test
/// run never fills the pipe and stalls behind a parent that only reads at
/// exit; the bytes arrive on the receiver once the pipe closes.
fn drain<R: std::io::Read + Send + 'static>(pipe: Option<R>) -> std::sync::mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    match pipe {
        Some(mut pipe) => {
            // A failed spawn drops `tx`, and the receiver reads as empty.
            let _ = std::thread::Builder::new()
                .name("measure-drain".into())
                .spawn(move || {
                    let mut buf = Vec::new();
                    let _ = std::io::Read::read_to_end(&mut pipe, &mut buf);
                    let _ = tx.send(buf);
                });
        }
        None => {
            let _ = tx.send(Vec::new());
        }
    }
    rx
}

/// SIGKILL for the child's process group (`contain_process` made the child
/// its leader), through `hive_cli::procs` so it builds off unix too.
fn kill_group(child: &mut std::process::Child) {
    hive_cli::procs::kill_group(child.id() as i32);
}

pub(crate) fn git_output(
    cancel: &hive_bus::CancellationToken,
    repo: &str,
    args: &[String],
) -> Result<String> {
    Ok(git_raw(cancel, repo, args)?.trim().to_string())
}
pub(crate) fn git_raw(
    cancel: &hive_bus::CancellationToken,
    repo: &str,
    args: &[String],
) -> Result<String> {
    let mut out = BoundedOutput {
        limit: 8 << 20,
        ..BoundedOutput::default()
    };
    let mut argv = vec![
        "git".to_string(),
        "-c".to_string(),
        format!(
            "core.hooksPath={}",
            std::path::Path::new("/dev/null").display()
        ),
    ];
    argv.extend(args.iter().cloned());
    run_process(cancel, repo, &hive_gitenv::env(), &argv, &mut out)?;
    if out.overflow {
        return Err(anyhow!("git output exceeds the diagnostic limit"));
    }
    Ok(String::from_utf8_lossy(&out.buf).to_string())
}
/// The measured command leads its own process group, so the whole tree it
/// starts ends with it (`kill_group`). Set as a spawn attribute, never a
/// `pre_exec` hook: a hook turns the spawn into a fork of the whole daemon.
pub(crate) fn contain_process(cmd: &mut std::process::Command) {
    hive_cli::procs::own_process_group(cmd);
}

/// Puts the just-spawned measurement at [`MEASUREMENT_NICE`] from the
/// parent. A refusal (the parent already runs at a higher nice, or the
/// child is gone) leaves it at the parent's priority, which is the point.
#[cfg(unix)]
fn lower_priority(child: &std::process::Child) {
    // SAFETY: one setpriority system call on the child's own process id.
    unsafe {
        libc::setpriority(
            libc::PRIO_PROCESS,
            child.id() as libc::id_t,
            MEASUREMENT_NICE,
        );
    }
}
#[cfg(not(unix))]
fn lower_priority(_child: &std::process::Child) {}
#[cfg(unix)]
pub(crate) fn multiple_links(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    metadata.is_file() && metadata.nlink() > 1
}
#[cfg(not(unix))]
pub(crate) fn multiple_links(metadata: &std::fs::Metadata) -> bool {
    let _ = metadata;
    false
}

#[cfg(unix)]
pub(crate) fn stop_signals() -> Vec<i32> {
    vec![signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM]
}

#[cfg(not(unix))]
pub(crate) fn stop_signals() -> Vec<i32> {
    vec![signal_hook::consts::SIGINT]
}

/// Turns the first SIGINT/SIGTERM into a cancel of the token while the guard lives; dropping it
/// unregisters the handlers, restoring the default (terminating) disposition. The cancel runs on
/// an ordinary thread fed by the signal, never inside the handler itself.
#[cfg(unix)]
pub(crate) struct SignalStop {
    handle: signal_hook::iterator::Handle,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(unix)]
impl SignalStop {
    pub(crate) fn notify(cancel: &hive_bus::CancellationToken) -> Result<Self> {
        let mut signals = signal_hook::iterator::Signals::new(stop_signals())?;
        let handle = signals.handle();
        let cancel = cancel.clone();
        let thread = std::thread::Builder::new()
            .name("evolve-signals".into())
            .spawn(move || {
                if signals.forever().next().is_some() {
                    cancel.cancel();
                }
            })?;
        Ok(Self {
            handle,
            thread: Some(thread),
        })
    }
}

#[cfg(unix)]
impl Drop for SignalStop {
    fn drop(&mut self) {
        self.handle.close();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// signal-hook has no signal iterator off unix. There the first Ctrl+C sets
/// a flag (signal_hook::flag) and a watcher thread turns it into the cancel;
/// dropping the guard unregisters the handler and stops the watcher.
#[cfg(not(unix))]
pub(crate) struct SignalStop {
    ids: Vec<signal_hook::SigId>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(not(unix))]
impl SignalStop {
    pub(crate) fn notify(cancel: &hive_bus::CancellationToken) -> Result<Self> {
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;
        let hit = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (cancel, watch_hit, watch_stop) = (cancel.clone(), hit.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("evolve-signals".into())
            .spawn(move || {
                while !watch_stop.load(Ordering::Relaxed) {
                    if watch_hit.load(Ordering::Relaxed) {
                        cancel.cancel();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            })?;
        // Built before the handlers so a failed registration drops (and
        // undoes) the ones already made, and stops the watcher.
        let mut guard = Self {
            ids: Vec::new(),
            stop,
            thread: Some(thread),
        };
        for sig in stop_signals() {
            guard
                .ids
                .push(signal_hook::flag::register(sig, hit.clone())?);
        }
        Ok(guard)
    }
}

#[cfg(not(unix))]
impl Drop for SignalStop {
    fn drop(&mut self) {
        for id in self.ids.drain(..) {
            signal_hook::low_level::unregister(id);
        }
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::sync::mpsc;
    #[cfg(unix)]
    use std::time::{Duration, Instant};

    #[test]
    fn isolated_env_points_build_caches_under_home() {
        let _serial = crate::test_helpers::serial();
        let home = crate::test_helpers::temp_path();
        prepare_measurement_caches(&home.display().to_string(), None).unwrap();
        let env = isolated_env(&home.display().to_string());
        for (key, suffix) in [
            ("CARGO_TARGET_DIR", "build/cargo-target"),
            ("npm_config_cache", "build/npm-cache"),
            ("GOCACHE", "build/go-cache"),
            ("GOMODCACHE", "build/go-mod"),
            ("PIP_CACHE_DIR", "build/pip-cache"),
            ("UV_CACHE_DIR", "build/uv-cache"),
            ("YARN_CACHE_FOLDER", "build/yarn-cache"),
        ] {
            let value = env
                .iter()
                .find_map(|entry| entry.strip_prefix(&format!("{key}=")))
                .unwrap_or_else(|| panic!("missing {key}"));
            assert!(value.ends_with(suffix), "{key}={value}");
            assert!(std::path::Path::new(value).is_dir(), "{key}={value}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn isolated_env_builds_lean_unless_the_daemon_says_otherwise() {
        let _serial = crate::test_helpers::serial();
        let _guard = crate::test_helpers_e2::e2_guard();
        let names = ["CARGO_INCREMENTAL", "CARGO_PROFILE_DEV_DEBUG"];
        let saved = names.map(|name| std::env::var(name).ok());
        let values = |name: &str| -> Vec<String> {
            isolated_env("/h")
                .iter()
                .filter_map(|v| v.strip_prefix(&format!("{name}=")).map(str::to_string))
                .collect()
        };
        for name in names {
            crate::test_helpers_e2::unset_env(name);
        }
        let bare = names.map(values);
        for name in names {
            crate::test_helpers_e2::set_env(name, "1");
        }
        let owned = names.map(values);
        for (name, value) in names.iter().zip(saved) {
            match value {
                Some(value) => crate::test_helpers_e2::set_env(name, &value),
                None => crate::test_helpers_e2::unset_env(name),
            }
        }
        assert_eq!(bare, [["0"], ["0"]]);
        assert_eq!(owned, [["1"], ["1"]], "the daemon's own value wins");
    }

    #[cfg(unix)]
    #[test]
    fn measurement_cargo_target_reuses_the_recipe_target_dir() {
        let _guard = crate::test_helpers_e2::e2_guard();
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared-target");
        std::fs::create_dir_all(&shared).unwrap();
        let home = dir.path().join("home");
        crate::test_helpers_e2::set_env("CARGO_TARGET_DIR", &shared.display().to_string());
        let result = prepare_measurement_caches(&home.display().to_string(), None);
        crate::test_helpers_e2::unset_env("CARGO_TARGET_DIR");
        result.unwrap();
        let link = home.join("build").join("cargo-target");
        let meta = std::fs::symlink_metadata(&link).unwrap();
        assert!(
            meta.file_type().is_symlink(),
            "per-home target links to the recipe's"
        );
        assert_eq!(std::fs::read_link(&link).unwrap(), shared);
        assert!(home.join("build").join("npm-cache").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn measurement_cargo_target_falls_back_to_the_shared_project_target() {
        // A daemon started by launchd has no CARGO_TARGET_DIR: the home
        // links to the project's shared measurement target instead of
        // building every dependency cold in an empty directory of its own.
        let _guard = crate::test_helpers_e2::e2_guard();
        let saved = std::env::var("CARGO_TARGET_DIR").ok();
        crate::test_helpers_e2::unset_env("CARGO_TARGET_DIR");
        let dir = tempfile::tempdir().unwrap();
        let shared = measurement_cargo_target(&dir.path().display().to_string(), "my app");
        assert!(
            shared.ends_with("cache/cargo-target-measure/my-app"),
            "{}",
            shared.display()
        );
        let first = dir.path().join("homes").join("1");
        let second = dir.path().join("homes").join("2");
        let a = prepare_measurement_caches(&first.display().to_string(), Some(&shared));
        let b = prepare_measurement_caches(&second.display().to_string(), Some(&shared));
        let bare = dir.path().join("bare");
        let c = prepare_measurement_caches(&bare.display().to_string(), None);
        if let Some(saved) = saved {
            crate::test_helpers_e2::set_env("CARGO_TARGET_DIR", &saved);
        }
        a.unwrap();
        b.unwrap();
        c.unwrap();
        assert!(shared.is_dir(), "the shared target is made on first use");
        for home in [&first, &second] {
            let link = home.join("build").join("cargo-target");
            assert_eq!(std::fs::read_link(&link).unwrap(), shared);
        }
        let own = bare.join("build").join("cargo-target");
        let meta = std::fs::symlink_metadata(&own).unwrap();
        assert!(meta.is_dir() && !meta.file_type().is_symlink());
        assert_eq!(
            measurement_cargo_target("/h", "..").file_name().unwrap(),
            "project"
        );
    }

    #[test]
    fn fixture_build_jobs_split_the_cores_between_parallel_fixtures() {
        let _serial = crate::test_helpers::serial();
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        set_measure_parallel(1);
        assert_eq!(fixture_build_jobs(), cores);
        set_measure_parallel(2);
        assert_eq!(fixture_build_jobs(), (cores / 2).max(1));
        set_measure_parallel(cores * 4);
        assert_eq!(fixture_build_jobs(), 1, "never below one job");
        set_measure_parallel(0);
        assert_eq!(fixture_build_jobs(), cores, "0 reads as sequential");
        // The daemon's cap bounds the split; it never raises it.
        set_build_jobs(1);
        assert_eq!(fixture_build_jobs(), 1);
        set_measure_parallel(2);
        assert_eq!(fixture_build_jobs(), 1);
        set_build_jobs(cores * 4);
        assert_eq!(fixture_build_jobs(), (cores / 2).max(1));
        set_build_jobs(0);
        set_measure_parallel(1);
        let home = crate::test_helpers::temp_path();
        prepare_measurement_caches(&home.display().to_string(), None).unwrap();
        let env = isolated_env(&home.display().to_string());
        // An owner's export or the daemon's cap (daemon.build_jobs) wins over
        // the fixture split; only without one does the split apply.
        let want = std::env::var("CARGO_BUILD_JOBS").unwrap_or_else(|_| cores.to_string());
        assert!(
            env.iter().any(|v| v == &format!("CARGO_BUILD_JOBS={want}")),
            "{env:?}"
        );
        set_measure_parallel(1);
    }

    #[test]
    #[cfg(unix)]
    fn run_process_drains_a_chatty_child_and_its_stragglers() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let cancel = hive_bus::CancellationToken::with_timeout(
            &hive_bus::CancellationToken::new(),
            Duration::from_secs(20),
        );
        // 1 MB on stdout is far past a pipe's buffer: the old reader, which
        // only read at exit, deadlocked here. The `sleep` keeps the group's
        // pipes open after the shell exits; it must not hold the run.
        let argv = vec![
            "sh".to_string(),
            "-c".to_string(),
            "sleep 30 & yes | head -c 1048576; echo err >&2".to_string(),
        ];
        let mut out = Vec::new();
        let mut err = Vec::new();
        let started = Instant::now();
        run_process_to(
            &cancel,
            dir.path().to_str().unwrap(),
            &isolated_env(dir.path().to_str().unwrap()),
            &argv,
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(out.len(), 1_048_576, "stdout drained in full");
        assert_eq!(err, b"err\n");
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "a straggler held the run for {:?}",
            started.elapsed()
        );
    }

    #[test]
    #[cfg(unix)]
    fn process_cancellation_stops_descendant_work() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let cancel = hive_bus::CancellationToken::new();
        let (tx, rx) = mpsc::channel();
        let cwd = dir.path().display().to_string();
        let env = isolated_env(&dir.path().join("empty").display().to_string());
        let argv = vec![
            "sh".to_string(),
            "-c".to_string(),
            "(sleep 1; printf escaped > descendant-survived) & printf ready > started; wait"
                .to_string(),
        ];
        let c2 = cancel.clone();
        std::thread::spawn(move || {
            let mut sink = std::io::sink();
            let err = run_process(&c2, &cwd, &env, &argv, &mut sink)
                .expect_err("process unexpectedly succeeded");
            tx.send(err).unwrap();
        });
        let deadline = Instant::now() + Duration::from_secs(4);
        while !dir.path().join("started").exists() {
            assert!(Instant::now() < deadline, "temporary process did not start");
            assert!(
                rx.try_recv().is_err(),
                "temporary process exited before cancellation"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        cancel.cancel();
        let err = rx.recv_timeout(Duration::from_secs(8)).unwrap();
        assert!(err.to_string().contains("context canceled"));
        std::thread::sleep(Duration::from_millis(1100));
        assert!(!dir.path().join("descendant-survived").exists());
    }
}
