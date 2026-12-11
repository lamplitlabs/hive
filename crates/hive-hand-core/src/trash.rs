//! The trash a job's clone goes into: removing a clone is one rename, the
//! same instant for a 1.6 GB `node_modules` as for an empty folder, and a
//! background remover deletes it at low priority. A run's own cleanup uses
//! `discard_dir` so the slow unlinking of a dependency tree never happens on
//! the thread that ends the run; the hand clears its clones the same way.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Where discarded folders wait for the background remover, under
/// `HIVE_HOME/work` so a rename from a clone is one directory operation on
/// the same file system.
pub const TRASH_DIR: &str = "work/.trash";

static TRASH_WORKER: AtomicBool = AtomicBool::new(false);

/// Homes whose trash has a discard waiting; the single remover thread drains
/// every one of them, so a discard that lands while a pass runs (or under a
/// different `HIVE_HOME`, as the tests do) is never left behind.
static TRASH_PENDING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn trash_pending() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
    TRASH_PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn take_pending_home() -> Option<PathBuf> {
    let mut pending = trash_pending();
    (!pending.is_empty()).then(|| pending.remove(0))
}

pub fn trash_dir(home: &Path) -> PathBuf {
    home.join(TRASH_DIR)
}

/// What `discard_dir` did with a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Discarded {
    /// Renamed into the trash; the background remover deletes it.
    Trashed(PathBuf),
    /// Removed in place (the rename failed, so the trash is not on the same
    /// file system or cannot be created).
    Removed,
    /// Nothing was there.
    Missing,
}

/// Moves `path` into `HIVE_HOME/work/.trash` with one rename, which takes
/// the same instant for a 1.6 GB `node_modules` as for an empty folder, and
/// wakes the background remover. Files and symlinks are removed directly.
/// When the rename cannot work the folder is removed in place, so the
/// caller's folder is gone either way when this returns `Ok`.
pub fn discard_dir(home: &Path, path: &Path) -> std::io::Result<Discarded> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Discarded::Missing),
        Err(err) => return Err(err),
    };
    if !meta.is_dir() {
        std::fs::remove_file(path)?;
        return Ok(Discarded::Removed);
    }
    let trash = trash_dir(home);
    if !path_is_under(path, &trash) && std::fs::create_dir_all(&trash).is_ok() {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "dir".into());
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() % 1_000_000_000)
            .unwrap_or(0);
        let dest = trash.join(format!("{name}-{:x}-{nonce:x}", std::process::id()));
        if std::fs::rename(path, &dest).is_ok() {
            empty_trash_later(home);
            return Ok(Discarded::Trashed(dest));
        }
    }
    std::fs::remove_dir_all(path)?;
    Ok(Discarded::Removed)
}

/// Starts one background thread (never two) that deletes everything in the
/// trash at low priority, then exits. Cheap to call after every discard. A
/// home queued while the thread runs is taken by that thread; a home queued
/// as it exits starts a new one, so no discard waits for the next call.
pub fn empty_trash_later(home: &Path) {
    if !trash_dir(home).is_dir() {
        return;
    }
    {
        let mut pending = trash_pending();
        if !pending.iter().any(|h| h == home) {
            pending.push(home.to_path_buf());
        }
    }
    spawn_trash_worker();
}

fn spawn_trash_worker() {
    if TRASH_WORKER.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("trash-remover".into())
        .spawn(move || {
            while let Some(home) = take_pending_home() {
                // A discard that lands while a pass runs is taken by the next pass.
                loop {
                    let report = empty_trash(&home);
                    if report.entries == 0 || !report.errors.is_empty() {
                        break;
                    }
                }
            }
            TRASH_WORKER.store(false, Ordering::SeqCst);
            // A home queued between the last take and the store would wait
            // for the next discard; start another thread for it instead.
            if !trash_pending().is_empty() {
                spawn_trash_worker();
            }
        });
    if spawned.is_err() {
        TRASH_WORKER.store(false, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrashReport {
    pub entries: usize,
    pub errors: Vec<String>,
    /// The processes ended first because they still worked in the trash.
    pub killed: Vec<crate::procs::KilledProc>,
}

/// Deletes every entry of the trash, one at a time, each through
/// `nice -n 15 rm -rf` (on macOS under `taskpolicy -b`, which also throttles
/// its I/O) so the laptop stays responsive while gigabytes unlink; a child
/// that cannot start or fails is finished in-process. Blocks until done.
pub fn empty_trash(home: &Path) -> TrashReport {
    let trash = trash_dir(home);
    let mut report = TrashReport::default();
    let Ok(entries) = std::fs::read_dir(&trash) else {
        return report;
    };
    // Whatever still works in a discarded folder (a server its run left in
    // the run's TMPDIR) ends before the folder goes: once deleted, its
    // working folder still reads the trash path and nothing else finds it.
    report.killed = crate::procs::kill_tree_under(&trash);
    for entry in entries.flatten() {
        let path = entry.path();
        if !path_is_under(&path, &trash) || path == trash {
            continue;
        }
        report.entries += 1;
        if let Err(err) = remover_for(home)(&path) {
            report
                .errors
                .push(format!("cannot empty {}: {err}", path.display()));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    report
}

/// The remover `empty_trash` uses for `home`: always the low-priority one,
/// except for the homes a test registered with `tests::remove_in_process_for`.
fn remover_for(home: &Path) -> fn(&Path) -> std::io::Result<()> {
    #[cfg(test)]
    if tests::removes_in_process(home) {
        return remove_in_process;
    }
    let _ = home;
    remove_at_low_priority
}

/// Removes in this process at normal priority: the seam a test uses when it
/// proves the queue and the worker, not how fast a throttled `rm` runs.
#[cfg(test)]
fn remove_in_process(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    let removed = if meta.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    match removed {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

pub fn remove_at_low_priority(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_dir() {
        return std::fs::remove_file(path);
    }
    let mut argv: Vec<String> = Vec::new();
    if cfg!(target_os = "macos") && Path::new("/usr/sbin/taskpolicy").exists() {
        argv.extend(["/usr/sbin/taskpolicy".into(), "-b".into()]);
    }
    argv.extend([
        "nice".into(),
        "-n".into(),
        "15".into(),
        "rm".into(),
        "-rf".into(),
        "--".into(),
        path.display().to_string(),
    ]);
    let status = std::process::Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    if matches!(status, Ok(st) if st.success()) && !path.exists() {
        return Ok(());
    }
    match std::fs::remove_dir_all(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// Bytes the trash still holds, counted the cheap way (entries only; their
/// trees are being removed).
pub fn trash_entries(home: &Path) -> usize {
    std::fs::read_dir(trash_dir(home))
        .map(|d| d.flatten().count())
        .unwrap_or(0)
}
fn path_is_under(path: &Path, base: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (path, base) = (canon(path), canon(base));
    path.starts_with(&base)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Homes whose trash `empty_trash` removes in-process instead of through
    /// `taskpolicy -b nice -n 15 rm -rf`. Keyed by home, not a flag for the
    /// process: the one remover thread is shared by every test, and the other
    /// tests keep the low-priority path.
    static IN_PROCESS_HOMES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    fn in_process_homes() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
        IN_PROCESS_HOMES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(super) fn removes_in_process(home: &Path) -> bool {
        in_process_homes().iter().any(|h| h == home)
    }

    /// Registers `home` for in-process removal until the guard drops.
    struct InProcess(PathBuf);

    fn remove_in_process_for(home: &Path) -> InProcess {
        in_process_homes().push(home.to_path_buf());
        InProcess(home.to_path_buf())
    }

    impl Drop for InProcess {
        fn drop(&mut self) {
            in_process_homes().retain(|h| h != &self.0);
        }
    }

    fn mkfile(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// How long a test waits for the background remover. Each entry is one
    /// `taskpolicy -b nice -n 15 rm -rf` (background QoS, throttled I/O) and
    /// a 20 ms pause, and the one remover thread is shared by every test of
    /// the process: on a loaded machine (the scheduled check runs a pool of
    /// test processes beside other jobs' builds) an entry took over 0.3 s, so
    /// a fixed 10 s per home ran out before the remover reached the later
    /// homes. The tests prove that every home is drained, not how fast.
    const DRAIN_DEADLINE: Duration = Duration::from_secs(180);

    fn wait_for_empty_trash(home: &Path, deadline: std::time::Instant) {
        while trash_entries(home) != 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn empty_trash_later_drains_every_home_queued_while_a_pass_runs() {
        // Two homes discarded back to back (the test suite does this across
        // tempdirs) must both be emptied without a further call. Five
        // entries a home keep each pass at least 100 ms (a 20 ms pause after
        // each), far longer than queueing the other homes takes.
        let homes: Vec<_> = (0..4).map(|_| tempfile::tempdir().unwrap()).collect();
        // What this test is for is the queue and the worker, not how fast a
        // background-priority `rm` runs: under verify load a throttled `rm`
        // made no progress for over a minute. Remove these homes in-process;
        // `remove_at_low_priority_removes_a_tree` keeps the low-priority path.
        let _in_process: Vec<_> = homes
            .iter()
            .map(|h| remove_in_process_for(h.path()))
            .collect();
        for home in &homes {
            for n in 0..5 {
                mkfile(&trash_dir(home.path()).join(format!("c{n}/deep/file")), "x");
            }
        }
        for home in &homes {
            empty_trash_later(home.path());
        }
        // The one remover thread may still be busy with another test's homes
        // at low priority, so a clock per home is wrong: wait on progress and
        // fail only when no entry of any home goes away for STALL, which is a
        // remover that stopped, the defect this test is for.
        const STALL: Duration = Duration::from_secs(60);
        let left = || -> usize { homes.iter().map(|h| trash_entries(h.path())).sum() };
        let mut last = left();
        let mut progressed = std::time::Instant::now();
        while last > 0 && progressed.elapsed() < STALL {
            std::thread::sleep(Duration::from_millis(25));
            let now = left();
            if now < last {
                last = now;
                progressed = std::time::Instant::now();
            }
        }
        for home in &homes {
            assert_eq!(
                trash_entries(home.path()),
                0,
                "trash left in {home:?}: no entry removed for {STALL:?}"
            );
        }
    }

    #[test]
    fn discard_renames_into_trash_and_empties_it() {
        let home = tempfile::tempdir().unwrap();
        let clone = home.path().join("work/job-20260101T000000Z-abcdef");
        mkfile(&clone.join("node_modules/a/index.js"), "x");
        mkfile(&clone.join("src/main.rs"), "fn main() {}");
        let got = discard_dir(home.path(), &clone).unwrap();
        let Discarded::Trashed(dest) = got else {
            panic!("expected a trashed folder, got {got:?}");
        };
        assert!(!clone.exists(), "clone still there");
        assert!(dest.starts_with(trash_dir(home.path())));
        // The background thread may have taken it already; emptying by hand is idempotent.
        let report = empty_trash(home.path());
        assert!(report.errors.is_empty(), "{report:?}");
        wait_for_empty_trash(home.path(), std::time::Instant::now() + DRAIN_DEADLINE);
        assert_eq!(trash_entries(home.path()), 0, "trash not emptied");
        assert!(!dest.exists());
        assert_eq!(
            discard_dir(home.path(), &clone).unwrap(),
            Discarded::Missing
        );
        let key = home.path().join("work/job.key");
        mkfile(&key, "k");
        assert_eq!(discard_dir(home.path(), &key).unwrap(), Discarded::Removed);
        assert!(!key.exists());
    }

    #[test]
    fn remove_at_low_priority_removes_a_tree() {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path().join("clone");
        mkfile(&tree.join("node_modules/a/index.js"), "x");
        mkfile(&tree.join("src/main.rs"), "fn main() {}");
        remove_at_low_priority(&tree).unwrap();
        assert!(!tree.exists(), "tree still there");
        let file = dir.path().join("job.key");
        mkfile(&file, "k");
        remove_at_low_priority(&file).unwrap();
        assert!(!file.exists(), "file still there");
        assert!(
            remove_at_low_priority(&tree).is_err(),
            "a missing path is an error"
        );
    }

    #[test]
    fn a_registered_home_is_removed_in_process_and_others_at_low_priority() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let guard = remove_in_process_for(a.path());
        assert!(removes_in_process(a.path()));
        assert!(!removes_in_process(b.path()));
        let low: fn(&Path) -> std::io::Result<()> = remove_at_low_priority;
        assert!(!std::ptr::fn_addr_eq(remover_for(a.path()), low));
        assert!(std::ptr::fn_addr_eq(remover_for(b.path()), low));
        drop(guard);
        assert!(!removes_in_process(a.path()));
    }
}
