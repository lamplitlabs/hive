//! What the daemon does on its own when the work filesystem falls under
//! `daemon.min_free_mb`, before it asks the owner for space: a ladder of
//! removals, cheapest and safest first, that stops as soon as the floor
//! is clear again.
//!
//! 1. The OS temp dir: what a killed `cargo test` of a project on Hive
//!    leaves there (`tempfile` homes, the test template store), the daemon's
//!    own check scratch - any folder carrying our `TEMP_MARKER` that nothing
//!    wrote to for `TEMP_GRACE` with no process still working under it.
//! 2. The sweep in pressure mode (`SweepOpts::pressure`): finished jobs'
//!    clones at once, run logs and transcripts over a day old, build caches
//!    idle an hour, the store's free pages.
//!
//! When the ladder ends with the disk still under the floor, the largest
//! entries of the temp dirs and `HIVE_HOME` are measured once so the
//! `disk_floor_wanted` post can tell the owner what is left and whose it is.
//! `hive sweep --reclaim` runs the same ladder by hand, floor or not.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::util::Row;

/// How often the ladder runs again while the disk stays under the floor.
pub(crate) const RECLAIM_EVERY: Duration = Duration::from_secs(30 * 60);
/// A temp dir nothing wrote to for this long, with no process working under
/// it, is a leftover rather than somebody's scratch.
pub(crate) const TEMP_GRACE: Duration = Duration::from_secs(2 * 3600);
/// The file that makes a folder under the OS temp dir Hive's own: whoever
/// makes scratch there for Hive (a test home, a check's scratch) writes it
/// at the folder's top level (`mark_temp_dir`). The ladder claims a folder
/// by this mark alone, never by its name: another program's `.tmpXXXXXX`
/// or `hive-*` folder carries no mark and stays.
pub(crate) const TEMP_MARKER: &str = ".hive-temp";
/// How many entries one temp dir is walked for before its size and its
/// newest write are taken as read.
const TEMP_WALK_CAP: usize = 5_000;
/// A temp dir at least this big goes through the low-priority remover
/// (`nice rm -rf`) so the laptop stays responsive while it unlinks.
const TEMP_BIG: u64 = 32 << 20;
/// How many top-level entries of a root `largest_entries` measures.
const LARGEST_SCAN_CAP: usize = 500;
/// How many capped entries `largest_entries` measures whole before ranking.
const LARGEST_WHOLE_CAP: usize = 16;
/// How many entries `largest_entries` reports.
pub(crate) const LARGEST_REPORTED: usize = 5;
/// The `meta` key the last ladder's outcome is kept under.
pub(crate) const RECLAIM_META_KEY: &str = "reclaim";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TempSweep {
    pub freed: u64,
    pub dirs: usize,
    /// Dirs that looked like ours but were young, written to recently, or
    /// still had a process working under them.
    pub held: usize,
    pub errors: Vec<String>,
}

/// What one walk of a temp dir found: its size, its newest write, and
/// whether the walk stopped at `TEMP_WALK_CAP`.
#[derive(Debug, Clone, Copy, Default)]
struct Walked {
    bytes: u64,
    newest: Option<std::time::SystemTime>,
    entries: usize,
    capped: bool,
}

fn walk(path: &Path, w: &mut Walked) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    w.entries += 1;
    if let Ok(m) = meta.modified() {
        w.newest = Some(w.newest.map_or(m, |n| n.max(m)));
    }
    if meta.is_file() {
        w.bytes += meta.len();
        return;
    }
    if !meta.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    for e in entries.flatten() {
        if w.entries >= TEMP_WALK_CAP {
            w.capped = true;
            return;
        }
        walk(&e.path(), w);
    }
}

/// Whether the folder at `dir` is one Hive may remove from a temp dir once
/// stale: it holds `TEMP_MARKER` as a plain file (a symlink of that name
/// does not count).
pub(crate) fn temp_dir_is_ours(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir.join(TEMP_MARKER)).is_ok_and(|m| m.is_file())
}

/// Marks `dir` as Hive's own scratch, so the ladder may remove it once
/// nothing has written to it for `TEMP_GRACE` and no process works under it.
/// The test helpers mark the store homes they make, the leftovers a killed
/// `cargo test` leaves by the thousand.
#[cfg(test)]
pub(crate) fn mark_temp_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::write(
        dir.join(TEMP_MARKER),
        b"Hive scratch: removed once stale (crates/hive-runner/src/reclaim.rs)\n",
    )
}

/// Removes the leftover directories of ours directly under `root` (see the
/// module doc): a directory that holds `TEMP_MARKER`, with no file under it
/// written within `stale`, and no process of this user whose working
/// directory or executable lies under it. Never follows symlinks, never
/// touches plain files, and never goes by a name.
pub(crate) fn sweep_temp_dir(root: &Path, stale: Duration, dry_run: bool) -> TempSweep {
    let mut rep = TempSweep::default();
    let Ok(entries) = std::fs::read_dir(root) else {
        return rep;
    };
    let now = std::time::SystemTime::now();
    let mut procs: Option<Vec<hive_cli::procs::ProcInfo>> = None;
    for entry in entries.flatten() {
        // `file_type` comes from the directory listing and never follows a
        // link: a symlink to a marked folder is left where it is.
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let path = entry.path();
        if !temp_dir_is_ours(&path) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let mut walked = Walked::default();
        walk(&path, &mut walked);
        let newest = walked
            .newest
            .or_else(|| meta.modified().ok())
            .unwrap_or(now);
        let age = now.duration_since(newest).unwrap_or_default();
        if age < stale || walked.capped {
            // A capped walk never saw every write; a dir that large and that
            // young is not a leaked test home, so it keeps.
            rep.held += 1;
            continue;
        }
        // macOS reports a process's cwd under /private/var while TMPDIR
        // says /var, so both spellings are compared.
        let mut spellings = vec![path.clone()];
        if let Ok(canon) = std::fs::canonicalize(&path)
            && canon != path
        {
            spellings.push(canon);
        }
        let busy = procs
            .get_or_insert_with(hive_cli::procs::list_processes)
            .iter()
            .any(|p| {
                spellings
                    .iter()
                    .any(|d| p.cwd.starts_with(d) || p.exe.starts_with(d))
            });
        if busy {
            rep.held += 1;
            continue;
        }
        if dry_run {
            rep.freed += walked.bytes;
            rep.dirs += 1;
            continue;
        }
        let removed = if walked.bytes >= TEMP_BIG {
            crate::retention::remove_at_low_priority(&path)
        } else {
            std::fs::remove_dir_all(&path)
        };
        match removed {
            Ok(()) => {
                rep.freed += walked.bytes;
                rep.dirs += 1;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => rep
                .errors
                .push(format!("cannot remove {}: {err}", path.display())),
        }
    }
    rep
}

/// The temp roots the ladder sweeps: the process's own temp dir (what
/// `TMPDIR` names) and `/tmp` when that is a different place. In a test
/// build nothing, unless the test swapped roots of its own in
/// (`swap_temp_roots`): a daemon pass of any test that crosses the disk
/// floor climbs the ladder, and the machine's temp dirs hold the test homes
/// and check scratch of every other worker on it (TASK-161).
pub(crate) fn temp_roots() -> Vec<PathBuf> {
    #[cfg(test)]
    {
        TEMP_ROOTS
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_default()
    }
    #[cfg(not(test))]
    {
        machine_temp_roots()
    }
}

#[cfg_attr(test, allow(dead_code))]
fn machine_temp_roots() -> Vec<PathBuf> {
    let mut roots = vec![std::env::temp_dir()];
    let tmp = PathBuf::from("/tmp");
    let same = |a: &Path, b: &Path| {
        a == b
            || match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
                (Ok(a), Ok(b)) => a == b,
                _ => false,
            }
    };
    if tmp.is_dir() && !same(&roots[0], &tmp) {
        roots.push(tmp);
    }
    roots
}

/// The roots a test swapped in; `None` (the start) sweeps nothing.
#[cfg(test)]
static TEMP_ROOTS: std::sync::RwLock<Option<Vec<PathBuf>>> = std::sync::RwLock::new(None);

/// Points the ladder at `roots` until the guard drops; tests that take it
/// hold `serial()` first, since the swap is process-wide.
#[cfg(test)]
#[must_use = "the swap holds only while its guard lives"]
pub(crate) fn swap_temp_roots(roots: Vec<PathBuf>) -> TempRootsSwap {
    let was = TEMP_ROOTS
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .replace(roots);
    TempRootsSwap { was }
}

/// Whether a test swapped roots in: `once_daemon` then leaves the sweep on.
#[cfg(test)]
pub(crate) fn temp_roots_swapped() -> bool {
    TEMP_ROOTS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .is_some()
}

#[cfg(test)]
pub(crate) struct TempRootsSwap {
    was: Option<Vec<PathBuf>>,
}

#[cfg(test)]
impl Drop for TempRootsSwap {
    fn drop(&mut self) {
        *TEMP_ROOTS.write().unwrap_or_else(|e| e.into_inner()) = self.was.take();
    }
}

/// One top-level entry of a root and its size, for the owner's note.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Entry {
    pub path: String,
    pub bytes: u64,
    /// The walk stopped at `TEMP_WALK_CAP`; `bytes` is a floor.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
    /// A Cargo build cache of Hive's own (a lane, the landing cache, a
    /// project's verify target): rebuilt on demand, so Hive's to free.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cargo: bool,
    /// Hive's own work folder (`HIVE_HOME/work`, its `chat` part and the
    /// rest), measured whole: Hive's, but what is there now is running work
    /// or a session's, which the ladder keeps.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
}

impl Entry {
    /// An entry of `work_entries` as the note names it: the sessions'
    /// folder by its path, the work folder's other contents as "the rest".
    fn work_name(&self) -> String {
        let size = crate::sweep::size_text(self.bytes as i64);
        if self.path.ends_with("/chat") {
            format!("`{}` ({size}, sessions' folders)", self.path)
        } else {
            format!("the rest of `{}` ({size})", self.path)
        }
    }
}

/// Every Cargo build cache Hive owns, each measured whole: the build-cache
/// lanes (`cache/cargo-target/<slug>/<lane>`), each project folder of the
/// other `cache/cargo-target*` caches (the landing and check caches), and
/// the target a project's verify command names when it sits under the
/// project or `HIVE_HOME`. Measured in full rather than to `TEMP_WALK_CAP`:
/// a 20 GB cache of 100,000 files would otherwise read as a few hundred MB.
pub(crate) fn cargo_caches(home: &Path, projects: &[Row]) -> Vec<Entry> {
    let mut paths: Vec<PathBuf> = crate::buildcache::lanes(home)
        .into_iter()
        .map(|(_, lane)| lane)
        .collect();
    let lanes_root = crate::buildcache::cache_root(home);
    if let Ok(caches) = std::fs::read_dir(home.join("cache")) {
        for cache in caches.flatten() {
            let name = cache.file_name().to_string_lossy().to_string();
            if !name.starts_with("cargo-target")
                || cache.path() == lanes_root
                || !cache.file_type().is_ok_and(|t| t.is_dir())
            {
                continue;
            }
            for dir in std::fs::read_dir(cache.path())
                .into_iter()
                .flatten()
                .flatten()
            {
                if dir.file_type().is_ok_and(|t| t.is_dir()) {
                    paths.push(dir.path());
                }
            }
        }
    }
    for p in projects {
        let Some(target) = crate::sweep::project_cargo_target_dir(&p.str("verify_cmd")) else {
            continue;
        };
        let target = PathBuf::from(target);
        if crate::sweep::cargo_target_allowed(&target, Path::new(&p.str("path")), home)
            && target.is_dir()
        {
            paths.push(target);
        }
    }
    // One folder reached under two names - a verify command naming
    // `$HOME/.pulse/cache/...` where `~/.pulse` links to `~/.hive` - is one
    // cache: compared by where it really is, named as first found (the
    // `HIVE_HOME` walk comes first). On 2026-12-11 the landing cache was
    // listed twice that way and Hive's caches summed as 5.0 GB, not 2.5.
    let mut paths: Vec<(PathBuf, PathBuf)> = paths
        .into_iter()
        .map(|p| (std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone()), p))
        .collect();
    paths.sort_by(|a, b| a.0.cmp(&b.0));
    paths.dedup_by(|a, b| a.0 == b.0);
    // A target inside another listed one (a verify target pointing into a
    // lane) is counted once, by the outer one.
    let outer: Vec<PathBuf> = paths
        .iter()
        .filter(|(c, _)| !paths.iter().any(|(o, _)| o != c && c.starts_with(o)))
        .map(|(_, p)| p.clone())
        .collect();
    let mut out: Vec<Entry> = outer
        .into_iter()
        .filter_map(|p| {
            let bytes = crate::sweep::disk_usage(p.display().to_string()).max(0) as u64;
            (bytes > 0).then(|| Entry {
                path: p.display().to_string(),
                bytes,
                cargo: true,
                ..Default::default()
            })
        })
        .collect();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    out
}

/// Hive's own work folder, measured whole like the cargo caches rather than
/// to `TEMP_WALK_CAP`: its sessions' folders (`work/chat`) and the rest of
/// it (job clones and their scratch), each one entry. On 2026-12-11
/// `~/.hive/work` held 25.6 GB, 25 GB of it closed sessions' folders, and
/// the capped walk read it as a fraction that missed the five largest.
pub(crate) fn work_entries(home: &Path) -> Vec<Entry> {
    let work = home.join("work");
    let Ok(entries) = std::fs::read_dir(&work) else {
        return Vec::new();
    };
    let chat = work.join("chat");
    let mut chat_bytes = 0u64;
    let mut rest = 0u64;
    for e in entries.flatten() {
        let bytes = crate::sweep::disk_usage(e.path().display().to_string()).max(0) as u64;
        if e.path() == chat {
            chat_bytes += bytes;
        } else {
            rest += bytes;
        }
    }
    let mut out = Vec::new();
    for (path, bytes) in [(chat, chat_bytes), (work, rest)] {
        if bytes > 0 {
            out.push(Entry {
                path: path.display().to_string(),
                bytes,
                own: true,
                ..Default::default()
            });
        }
    }
    out
}

/// The `top` largest top-level entries across `roots`, each root scanned for
/// at most `LARGEST_SCAN_CAP` entries, ranked together with `measured` (the
/// cargo caches and Hive's work folder, measured whole). A top-level entry
/// holding one of `measured` (`HIVE_HOME/cache`, `HIVE_HOME/work`) is left
/// out: its walk stops at
/// `TEMP_WALK_CAP` and would name a fraction of what its parts hold.
/// Measured once, after a ladder that did not clear the floor, so the owner
/// is told what is left and where.
pub(crate) fn largest_entries(roots: &[PathBuf], measured: &[Entry], top: usize) -> Vec<Entry> {
    let mut found: Vec<Entry> = measured.to_vec();
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for e in entries.flatten().take(LARGEST_SCAN_CAP) {
            if e.file_type().is_ok_and(|t| t.is_symlink()) {
                continue;
            }
            let path = e.path();
            if measured
                .iter()
                .any(|m| Path::new(&m.path).starts_with(&path))
            {
                continue;
            }
            let mut w = Walked::default();
            walk(&e.path(), &mut w);
            if w.bytes == 0 {
                continue;
            }
            found.push(Entry {
                path: e.path().display().to_string(),
                bytes: w.bytes,
                partial: w.capped,
                ..Default::default()
            });
        }
    }
    // A capped walk read a floor of the entry's size, which ranked a 25 GB
    // folder below a 2 GB one. The largest capped entries are measured
    // whole before ranking, so a capped entry is never placed below a
    // smaller whole one; past `LARGEST_WHOLE_CAP` of them the floor stands,
    // marked `+`.
    found.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    for e in found
        .iter_mut()
        .filter(|e| e.partial)
        .take(LARGEST_WHOLE_CAP)
    {
        e.bytes = e
            .bytes
            .max(crate::sweep::disk_usage(e.path.clone()).max(0) as u64);
        e.partial = false;
    }
    found.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    found.truncate(top);
    found
}

/// One rung of the ladder as the log and the owner's note see it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Rung {
    pub name: String,
    pub freed: u64,
    pub items: usize,
    /// Free MB on the work filesystem once the rung was done.
    pub free_mb: i32,
}

/// The outcome of one ladder, kept under `meta.reclaim` for the hub and the
/// `disk_floor_wanted` post.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Reclaim {
    pub at: String,
    pub dry_run: bool,
    pub rungs: Vec<Rung>,
    pub freed: u64,
    /// The floor was clear when the ladder ended (or was never crossed).
    pub cleared: bool,
    pub free_mb: i32,
    pub floor_mb: i32,
    /// What is left when the ladder could not clear the floor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub largest: Vec<Entry>,
    /// What Hive's own cargo caches held when the ladder ended under the
    /// floor (`cargo_caches`), and the largest of them.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cargo_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cargo_largest: Option<Entry>,
    /// The operating system's swap files on the work filesystem when the
    /// ladder ended under the floor and they were large against it
    /// (`swapuse::SwapUse::large`): said before any folder of Hive's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swap: Option<crate::swapuse::SwapUse>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
    #[serde(skip)]
    pub lines: Vec<String>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl Reclaim {
    /// What Hive itself could still free, for the line that tells the owner
    /// why nothing starts: its cargo caches, rebuilt on demand. Empty when
    /// the ladder measured none.
    pub(crate) fn could_free(&self) -> String {
        let swap = self.swap_sentence();
        let cargo = match &self.cargo_largest {
            Some(big) if self.cargo_bytes > 0 => format!(
                "Hive's own cargo caches hold {} (the largest {} {}), rebuilt on demand; the sweep prunes what no build uses",
                crate::sweep::size_text(self.cargo_bytes as i64),
                big.path,
                crate::sweep::size_text(big.bytes as i64),
            ),
            _ => String::new(),
        };
        match (swap.is_empty(), cargo.is_empty()) {
            (false, false) => format!("{swap}; {cargo}"),
            (false, true) => swap,
            _ => cargo,
        }
    }

    /// The swap sentence when the swap was large against the floor, else
    /// empty.
    pub(crate) fn swap_sentence(&self) -> String {
        self.swap
            .as_ref()
            .filter(|w| w.large(self.floor_mb))
            .map(crate::swapuse::SwapUse::sentence)
            .unwrap_or_default()
    }

    fn verb(&self) -> &'static str {
        if self.dry_run { "would free" } else { "freed" }
    }

    /// The one line the owner's note carries: what the ladder got back and
    /// what stands in the way now.
    pub(crate) fn note(&self) -> String {
        // Swap first: when the system's swap files hold the disk, nothing of
        // Hive's or the owner's folders is the reason.
        let swap = self.swap_sentence();
        let mut text = if swap.is_empty() {
            String::new()
        } else {
            format!("{}{}. ", swap[..1].to_uppercase(), &swap[1..])
        };
        text += &format!(
            "The daemon already {} {} on its own ({}) and the disk is still under the floor.",
            self.verb(),
            crate::sweep::size_text(self.freed as i64),
            if self.rungs.is_empty() {
                "nothing of Hive's was left to remove".to_string()
            } else {
                self.rungs
                    .iter()
                    .map(|r| format!("{}: {}", r.name, crate::sweep::size_text(r.freed as i64)))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        );
        if let Some(big) = &self.cargo_largest
            && self.cargo_bytes > 0
        {
            text.push_str(&format!(
                " Hive's own cargo caches hold {} (the largest {} {}), rebuilt on demand; the sweep prunes what no build uses.",
                crate::sweep::size_text(self.cargo_bytes as i64),
                big.path,
                crate::sweep::size_text(big.bytes as i64),
            ));
        }
        let work: Vec<&Entry> = self.largest.iter().filter(|e| e.own).collect();
        if !work.is_empty() {
            text.push_str(" Hive's work folder holds ");
            text.push_str(
                &work
                    .iter()
                    .map(|e| e.work_name())
                    .collect::<Vec<_>>()
                    .join(" and "),
            );
            text.push_str(": running work and sessions, which the ladder keeps.");
        }
        let others: Vec<&Entry> = self.largest.iter().filter(|e| !e.cargo && !e.own).collect();
        if !others.is_empty() {
            text.push_str(" What remains is not Hive's to remove; the largest entries are ");
            text.push_str(
                &others
                    .iter()
                    .map(|e| {
                        format!(
                            "`{}` ({}{})",
                            e.path,
                            crate::sweep::size_text(e.bytes as i64),
                            if e.partial { "+" } else { "" }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            text.push('.');
        }
        text
    }
}

/// The free MB on the work filesystem and the floor; `(free, 0)` when no
/// floor is set, so a hand-run ladder still reports what it measured.
fn room(s: &hive_store::Store) -> (i32, i32) {
    let floor = s.setting_int("daemon.min_free_mb").max(0) as i32;
    let free = crate::executor::free_mb(&crate::executor::local_work_root(s));
    (free, floor)
}

fn under_floor(free: i32, floor: i32) -> bool {
    floor > 0 && free < floor
}

/// Runs the ladder. With `always` unset (the daemon), the ladder returns at
/// once while the floor is clear and stops after the first rung that clears
/// it; set (`hive sweep --reclaim`), every rung runs regardless.
#[allow(clippy::too_many_arguments)]
pub(crate) fn reclaim(
    s: &hive_store::Store,
    projects: Vec<Row>,
    now: String,
    actor: String,
    inflight: BTreeMap<String, bool>,
    dry_run: bool,
    always: bool,
    user_home: String,
) -> Reclaim {
    let home = Path::new(&s.home).to_path_buf();
    let (free, floor) = room(s);
    let mut out = Reclaim {
        at: now.clone(),
        dry_run,
        free_mb: free,
        floor_mb: floor,
        cleared: !under_floor(free, floor),
        ..Default::default()
    };
    if out.cleared && !always {
        return out;
    }
    let verb = out.verb();
    // Rung 1: the temp dirs. The trash is emptied first so what an earlier
    // discard renamed aside counts toward the measurement that follows.
    if !dry_run {
        crate::retention::empty_trash(&home);
    }
    let mut temp = TempSweep::default();
    let roots = temp_roots();
    for root in &roots {
        let got = sweep_temp_dir(root, TEMP_GRACE, dry_run);
        temp.freed += got.freed;
        temp.dirs += got.dirs;
        temp.held += got.held;
        temp.errors.extend(got.errors);
    }
    let (free, _) = room(s);
    out.lines.push(format!(
        "reclaim: {verb} {} from {} leftover temp dir(s){}; {free} MB free",
        crate::sweep::size_text(temp.freed as i64),
        temp.dirs,
        if temp.held > 0 {
            format!(", {} held (young or in use)", temp.held)
        } else {
            String::new()
        }
    ));
    out.errors.extend(temp.errors);
    out.rungs.push(Rung {
        name: "temp dirs".into(),
        freed: temp.freed,
        items: temp.dirs,
        free_mb: free,
    });
    out.freed += temp.freed;
    out.free_mb = free;
    out.cleared = !under_floor(free, floor);
    if out.cleared && !always {
        out.lines
            .push(format!("reclaim: disk floor cleared, {free} MB free"));
        return out;
    }
    // Rung 2: the sweep with its windows shortened.
    let projects_seen = projects.clone();
    let rep = crate::sweep::sweep(
        s,
        projects,
        now.clone(),
        crate::sweep::SweepOpts {
            dry_run,
            actor: actor.clone(),
            inflight,
            pressure: true,
            user_home: user_home.clone(),
        },
    );
    let (items, bytes) = rep
        .as_ref()
        .map(|r| {
            (
                r.removed.len(),
                r.removed.iter().map(|x| x.bytes.max(0) as u64).sum::<u64>()
                    + r.cargo_target
                        .iter()
                        .filter(|c| c.skipped.is_empty())
                        .map(|c| c.bytes.max(0) as u64)
                        .sum::<u64>(),
            )
        })
        .unwrap_or_default();
    if let Some(rep) = &rep {
        out.errors.extend(rep.errors.iter().cloned());
    }
    // A dry run must not overwrite the hub's Hygiene panel with "would".
    if !dry_run {
        crate::sweep::record_sweep(s, rep.clone(), now.clone(), actor.clone());
    }
    out.lines.extend(
        crate::sweep::sweep_lines(rep)
            .into_iter()
            .map(|l| format!("reclaim: {l}")),
    );
    if !dry_run {
        crate::retention::empty_trash(&home);
    }
    let (free, _) = room(s);
    out.lines.push(format!(
        "reclaim: {verb} {} with the sweep under pressure ({items} item(s)); {free} MB free",
        crate::sweep::size_text(bytes as i64),
    ));
    out.rungs.push(Rung {
        name: "sweep under pressure".into(),
        freed: bytes,
        items,
        free_mb: free,
    });
    out.freed += bytes;
    out.free_mb = free;
    out.cleared = !under_floor(free, floor);
    if out.cleared {
        if floor > 0 {
            out.lines
                .push(format!("reclaim: disk floor cleared, {free} MB free"));
        }
        return out;
    }
    // Still under: measure what is left so the owner's note names it - the
    // other agent programs' state directories included, since a
    // `~/.copilot/session-state` of 30 GB is as often the reason as a clone.
    let mut roots = roots;
    roots.push(home.clone());
    if !user_home.is_empty() {
        for d in crate::runners::detect(Path::new(&user_home)) {
            if d.dir_exists && !roots.contains(&d.dir) {
                roots.push(d.dir);
            }
        }
    }
    let caches = cargo_caches(&home, &projects_seen);
    out.cargo_bytes = caches.iter().map(|e| e.bytes).sum();
    out.cargo_largest = caches.first().cloned();
    let mut measured = caches;
    measured.extend(work_entries(&home));
    out.largest = largest_entries(&roots, &measured, LARGEST_REPORTED);
    out.swap = crate::swapuse::read(&crate::executor::local_work_root(s));
    let swap = out.swap_sentence();
    if !swap.is_empty() {
        out.lines.push(format!("reclaim: {swap}"));
    }
    out.lines.push(format!(
        "reclaim: still {free} MB free under daemon.min_free_mb {floor}; largest: {}",
        if out.largest.is_empty() {
            "nothing measurable".to_string()
        } else {
            out.largest
                .iter()
                .map(|e| {
                    format!(
                        "{} {}{}{}",
                        e.path,
                        crate::sweep::size_text(e.bytes as i64),
                        if e.partial { "+" } else { "" },
                        if e.cargo {
                            " (cargo cache)"
                        } else if e.own {
                            " (Hive's work)"
                        } else {
                            ""
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        }
    ));
    out
}

/// Keeps the ladder's outcome under `meta.reclaim` and writes one
/// `daemon.reclaim` event, so the hub and the `disk_floor_wanted` post can
/// say what the daemon already did.
pub(crate) fn record_reclaim(s: &hive_store::Store, out: &Reclaim, actor: &str) {
    let Ok(conn) = s.conn() else { return };
    if let Ok(text) = hive_store::gojson::to_string(out) {
        let _ = conn.execute(
            "INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [RECLAIM_META_KEY, &text],
        );
    }
    if out.rungs.is_empty() {
        return;
    }
    crate::util::event_at(
        &conn,
        &out.at,
        actor,
        "daemon.reclaim",
        crate::executor::LOCAL_EXECUTOR,
        serde_json::json!({
            "freed_mb": ((out.freed as f64) / ((1 << 20) as f64) * 10.0).round() / 10.0,
            "cleared": out.cleared,
            "free_mb": out.free_mb,
            "floor_mb": out.floor_mb,
            "dry_run": out.dry_run,
            "rungs": out.rungs,
            "largest": out.largest,
            "cargo_bytes": out.cargo_bytes,
            "swap": out.swap,
            "errors": out.errors,
        }),
    );
}

/// The last recorded ladder, when one ran since the floor was crossed at
/// `since` (ISO); an older record describes an earlier episode.
pub(crate) fn last_reclaim_since(s: &hive_store::Store, since: &str) -> Option<Reclaim> {
    let (text, found) = s.meta(RECLAIM_META_KEY).ok()?;
    if !found {
        return None;
    }
    let out: Reclaim = serde_json::from_str(&text).ok()?;
    if out.rungs.is_empty() || out.at.as_str() < since {
        return None;
    }
    Some(out)
}

/// What Hive could still free itself, from the last ladder that ended
/// under the floor; empty when the last one cleared it or measured none.
/// The disk-floor hold line carries it, so the owner reading why nothing
/// starts sees what is Hive's before freeing anything by hand.
/// The swap sentence of the last ladder that ended under the floor, when
/// the swap files on the work disk were large against it; empty otherwise.
/// `hive status` adds it to its disk line, so the owner asking why the
/// queue waits reads the reason first.
pub fn last_swap_sentence(s: &hive_store::Store) -> String {
    let Ok((text, true)) = s.meta(RECLAIM_META_KEY) else {
        return String::new();
    };
    match serde_json::from_str::<Reclaim>(&text) {
        Ok(out) if !out.cleared => out.swap_sentence(),
        _ => String::new(),
    }
}

pub(crate) fn last_could_free(s: &hive_store::Store) -> String {
    let Ok((text, true)) = s.meta(RECLAIM_META_KEY) else {
        return String::new();
    };
    match serde_json::from_str::<Reclaim>(&text) {
        Ok(out) if !out.cleared => out.could_free(),
        _ => String::new(),
    }
}

/// The daemon's hook: runs the ladder the first pass after the floor is
/// crossed and every `RECLAIM_EVERY` while it stays crossed; a clear floor
/// re-arms it so the next crossing is answered at once. Honors
/// `daemon.sweep off` like the periodic sweep.
pub(crate) fn tend_reclaim(
    s: &hive_store::Store,
    projects: Vec<Row>,
    now: String,
    actor: String,
    inflight: BTreeMap<String, bool>,
    user_home: String,
    last: &mut Option<std::time::SystemTime>,
) -> Vec<String> {
    if s.setting("daemon.sweep", "on") == "off" {
        return Vec::new();
    }
    if crate::executor::disk_floor_hold(s).is_none() {
        *last = None;
        return Vec::new();
    }
    if let Some(at) = *last
        && crate::run::wall_clock()
            .duration_since(at)
            .unwrap_or_default()
            < RECLAIM_EVERY
    {
        return Vec::new();
    }
    *last = Some(crate::run::wall_clock());
    let out = reclaim(
        s,
        projects,
        now,
        actor.clone(),
        inflight,
        false,
        false,
        user_home,
    );
    record_reclaim(s, &out, &actor);
    out.lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::*;

    fn aged(path: &Path, ago: Duration) {
        let when = std::time::SystemTime::now() - ago;
        fn set(path: &Path, when: std::time::SystemTime) {
            if let Ok(entries) = std::fs::read_dir(path) {
                for e in entries.flatten() {
                    set(&e.path(), when);
                }
            }
            if let Ok(f) = std::fs::File::open(path) {
                let _ = f.set_modified(when);
            }
        }
        set(path, when);
    }

    fn fill(dir: &Path, name: &str, bytes: usize) -> PathBuf {
        let d = dir.join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("blob"), vec![1u8; bytes]).unwrap();
        d
    }

    /// Points the ladder at a temp root of the test's own, a fresh private
    /// dir, for the guard's lifetime; tests that take it hold `serial()`
    /// first. Each test gets its own root so parallel test processes (the
    /// verify script's chunks) never share one.
    struct TestRoots {
        root: tempfile::TempDir,
        _swap: TempRootsSwap,
    }
    impl TestRoots {
        fn path(&self) -> &Path {
            self.root.path()
        }
    }
    fn use_test_roots() -> TestRoots {
        let root = tempfile::tempdir().unwrap();
        let swap = swap_temp_roots(vec![root.path().to_path_buf()]);
        TestRoots { root, _swap: swap }
    }

    /// A folder of Hive's own: `fill`, then the marker.
    fn marked(dir: &Path, name: &str, bytes: usize) -> PathBuf {
        let d = fill(dir, name, bytes);
        mark_temp_dir(&d).unwrap();
        d
    }

    #[test]
    fn temp_dirs_are_ours_by_their_marker_never_by_name() {
        let root = tempfile::tempdir().unwrap();
        for name in [".tmpAb3xY9", "hive-template-store-Qz1", "keep-me"] {
            assert!(!temp_dir_is_ours(&fill(root.path(), name, 1)), "{name}");
            assert!(temp_dir_is_ours(&marked(root.path(), name, 1)), "{name}");
        }
        // A marker that is a folder or a symlink is not one.
        let odd = fill(root.path(), "odd", 1);
        std::fs::create_dir(odd.join(TEMP_MARKER)).unwrap();
        assert!(!temp_dir_is_ours(&odd));
        #[cfg(unix)]
        {
            let linked = fill(root.path(), "linked", 1);
            let real = marked(root.path(), "real", 1);
            std::os::unix::fs::symlink(real.join(TEMP_MARKER), linked.join(TEMP_MARKER)).unwrap();
            assert!(!temp_dir_is_ours(&linked));
        }
        assert!(!temp_dir_is_ours(&root.path().join("missing")));
    }

    #[test]
    fn sweep_temp_dir_removes_stale_leftovers_of_ours_only() {
        let root = tempfile::tempdir().unwrap();
        let old_home = marked(root.path(), ".tmpAb3xY9", 2048);
        let old_store = marked(root.path(), "hive-template-store-q1", 2048);
        let old_site = marked(root.path(), "check-site-abc", 2048);
        let old_any = marked(root.path(), "any-name-at-all", 2048);
        // Other programs' folders, named the way the old matchers claimed:
        // no marker, so they stay however old they are.
        let their_tempfile = fill(root.path(), ".tmpTh31rs", 2048);
        let their_hive = fill(root.path(), "hive-someone-else", 2048);
        let other = fill(root.path(), "keep-me", 2048);
        let python = fill(root.path(), "tmpk3j2h1g0", 2048);
        let fresh = marked(root.path(), ".tmpFr3sh1", 2048);
        let fresh_file = root.path().join(".tmpF1le99");
        std::fs::write(&fresh_file, b"x").unwrap();
        for d in [
            &old_home,
            &old_store,
            &old_site,
            &old_any,
            &their_tempfile,
            &their_hive,
            &other,
            &python,
        ] {
            aged(d, TEMP_GRACE * 2);
        }
        // A recent write deep inside an old dir keeps it: somebody is using it.
        let used = marked(root.path(), ".tmpUs3d00", 2048);
        aged(&used, TEMP_GRACE * 2);
        std::fs::write(used.join("sub.txt"), b"now").unwrap();

        let dry = sweep_temp_dir(root.path(), TEMP_GRACE, true);
        assert_eq!(dry.dirs, 4, "{dry:?}");
        assert!(dry.freed >= 4 * 2048, "{dry:?}");
        assert!(old_home.exists(), "dry run removes nothing");

        let got = sweep_temp_dir(root.path(), TEMP_GRACE, false);
        assert_eq!(got.dirs, 4, "{got:?}");
        assert_eq!(got.held, 2, "{got:?}");
        assert!(got.errors.is_empty(), "{got:?}");
        for gone in [&old_home, &old_store, &old_site, &old_any] {
            assert!(!gone.exists(), "{}", gone.display());
        }
        for kept in [&their_tempfile, &their_hive, &other, &python, &fresh, &used] {
            assert!(kept.exists(), "{}", kept.display());
        }
        assert!(fresh_file.exists(), "plain files stay");
        assert_eq!(
            sweep_temp_dir(&root.path().join("missing"), TEMP_GRACE, false),
            TempSweep::default()
        );
    }

    #[test]
    fn sweep_temp_dir_holds_a_dir_a_process_works_in() {
        let root = tempfile::tempdir().unwrap();
        let busy = marked(root.path(), ".tmpBusy01", 16);
        aged(&busy, TEMP_GRACE * 2);
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .current_dir(&busy)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        aged(&busy, TEMP_GRACE * 2);
        let got = sweep_temp_dir(root.path(), TEMP_GRACE, false);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(got.dirs, 0, "{got:?}");
        assert_eq!(got.held, 1, "{got:?}");
        assert!(busy.exists());
    }

    #[test]
    fn largest_entries_ranks_by_size_across_roots() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        fill(a.path(), "small", 10);
        fill(a.path(), "big", 5000);
        fill(b.path(), "mid", 500);
        std::fs::create_dir(a.path().join("empty")).unwrap();
        let got = largest_entries(&[a.path().to_path_buf(), b.path().to_path_buf()], &[], 2);
        assert_eq!(got.len(), 2);
        assert!(
            got[0].path.ends_with("/big") && got[0].bytes >= 5000,
            "{got:?}"
        );
        assert!(got[1].path.ends_with("/mid"), "{got:?}");
        assert!(!got[0].partial);
    }

    #[test]
    fn cargo_caches_are_measured_whole_and_ranked_with_the_rest() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let lane = fill(&h.join("cache/cargo-target/proj"), "0", 30_000);
        // A lane's verify-check sub-target is part of the lane.
        fill(&lane.join("verify-check/debug"), "deps", 20_000);
        let land = fill(&h.join("cache/cargo-target-land"), "proj", 9_000);
        // A project's own verify target under HIVE_HOME counts; one inside
        // a lane already listed is counted once, by the lane.
        let own = fill(h, "targets-own", 4_000);
        let projects = vec![
            Row(BTreeMap::from([
                (
                    "path".into(),
                    serde_json::json!(h.join("p").display().to_string()),
                ),
                (
                    "verify_cmd".into(),
                    serde_json::json!(format!("env CARGO_TARGET_DIR={} sh -c x", own.display())),
                ),
            ])),
            Row(BTreeMap::from([
                (
                    "path".into(),
                    serde_json::json!(h.join("q").display().to_string()),
                ),
                (
                    "verify_cmd".into(),
                    serde_json::json!(format!(
                        "CARGO_TARGET_DIR={}/sub cargo test",
                        lane.display()
                    )),
                ),
            ])),
        ];
        std::fs::create_dir_all(lane.join("sub")).unwrap();
        let caches = cargo_caches(h, &projects);
        let paths: Vec<&str> = caches.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                lane.display().to_string().as_str(),
                land.display().to_string().as_str(),
                own.display().to_string().as_str(),
            ],
            "{caches:?}"
        );
        assert!(caches[0].bytes >= 50_000 && caches.iter().all(|e| e.cargo));
        // Ranked with the other entries of HIVE_HOME, the `cache` folder
        // itself is not named a second time, and each cache keeps its size.
        fill(h, "voice", 12_000);
        let got = largest_entries(&[h.to_path_buf()], &caches, 3);
        let named: Vec<String> = got
            .iter()
            .map(|e| e.path.rsplit('/').take(2).collect::<Vec<_>>().join("<"))
            .collect();
        assert_eq!(got[0].path, lane.display().to_string(), "{named:?}");
        assert!(got[1].path.ends_with("/voice") && !got[1].cargo, "{got:?}");
        assert!(!got.iter().any(|e| e.path.ends_with("/cache")), "{got:?}");
    }

    /// The 2026-12-11 Mac: 44 GB of swap files on the work disk because one
    /// system program held 43 GB of memory, and nothing of Hive's to free.
    /// The ladder's note and the hold line say the swap and the program
    /// before any folder (TASK-252).
    #[test]
    fn large_swap_on_the_work_disk_is_said_first_in_the_note_and_the_hold_line() {
        let _serial = crate::test_helpers::serial();
        let _roots = use_test_roots();
        let s = new_store();
        fill(
            &Path::new(&s.home).join("cache/cargo-target-land"),
            "proj",
            8192,
        );
        fill(Path::new(&s.home), "voice", 16_384);
        s.set_setting(hive_store::HUMAN_AGENT, "daemon.min_free_mb", "10240")
            .unwrap();
        let _free = crate::executor::pin_free_mb(9_900);
        let _swap = crate::swapuse::pin_swap(crate::swapuse::SwapUse {
            used: 41_774 << 20,
            top_process: "fseventsd".into(),
            top_bytes: 43 << 30,
        });
        let mut last = None;
        let lines = tend_reclaim(
            &s,
            Vec::new(),
            TEST_NOW.into(),
            "daemon".into(),
            BTreeMap::new(),
            String::new(),
            &mut last,
        );
        let said = "40.8 GB of swap files are on this disk; fseventsd holds 43.0 GB of memory; restarting it, or the ";
        let swap_line = lines
            .iter()
            .position(|l| l.contains(said))
            .unwrap_or_else(|| panic!("{lines:?}"));
        let largest_line = lines.iter().position(|l| l.contains("largest:")).unwrap();
        assert!(swap_line < largest_line, "{lines:?}");
        let rec = last_reclaim_since(&s, TEST_NOW).expect("recorded");
        let note = rec.note();
        assert!(note.starts_with("40.8 GB of swap files"), "{note}");
        let swap_at = note.find("swap files").unwrap();
        for folder in ["cargo-target-land", "voice"] {
            assert!(
                note.find(folder).is_some_and(|at| at > swap_at),
                "{folder} after the swap: {note}"
            );
        }
        let hold = crate::executor::disk_floor_note(&s).expect("under the floor");
        assert!(
            hold.starts_with("disk under floor: 9900 MB free on "),
            "{hold}"
        );
        let after_floor = &hold[hold.find("(daemon.min_free_mb 10240); ").expect("floor")..];
        assert!(
            after_floor.contains(said)
                && after_floor.find(said) < after_floor.find("cargo-target-land"),
            "the hold names the swap before any folder of Hive's: {hold}"
        );
        assert!(last_swap_sentence(&s).starts_with("40.8 GB of swap files"));
        // Swap that is small against the floor is not the story.
        drop(_swap);
        let _small = crate::swapuse::pin_swap(crate::swapuse::SwapUse {
            used: 2 << 30,
            top_process: "fseventsd".into(),
            top_bytes: 2 << 30,
        });
        let out = reclaim(
            &s,
            Vec::new(),
            TEST_NOW.into(),
            "daemon".into(),
            BTreeMap::new(),
            false,
            false,
            String::new(),
        );
        assert!(!out.note().contains("swap"), "{}", out.note());
        assert!(
            !out.lines.iter().any(|l| l.contains("swap")),
            "{:?}",
            out.lines
        );
    }

    /// `HIVE_HOME/work` with more entries than one capped walk reads: listed
    /// with its whole size, ahead of a smaller cache, as the sessions'
    /// folders and the rest (TASK-252).
    #[test]
    fn hive_work_is_measured_whole_and_ranked_ahead_of_a_smaller_cache() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        // 6,000 files of 100 bytes in closed sessions' folders: past
        // TEMP_WALK_CAP, so a capped walk would read a fraction of them.
        let chat = h.join("work/chat");
        for d in 0..60 {
            let dir = chat.join(format!("chat-{d:02}"));
            std::fs::create_dir_all(&dir).unwrap();
            for f in 0..100 {
                std::fs::write(dir.join(format!("f{f}")), [7u8; 100]).unwrap();
            }
        }
        let job = fill(&h.join("work"), "job-1", 30_000);
        let land = fill(&h.join("cache/cargo-target-land"), "proj", 500_000);
        // A smaller cache than the sessions' 600,000 bytes.
        let lane = fill(&h.join("cache/cargo-target/proj"), "0", 400_000);
        let mut capped = Walked::default();
        walk(&h.join("work"), &mut capped);
        assert!(capped.capped && capped.bytes < 600_000, "{capped:?}");
        let mut measured = cargo_caches(h, &[]);
        let work = work_entries(h);
        assert_eq!(
            work.iter()
                .map(|e| (e.path.clone(), e.bytes))
                .collect::<Vec<_>>(),
            vec![
                (chat.display().to_string(), 600_000),
                (h.join("work").display().to_string(), 30_000),
            ]
        );
        assert!(work.iter().all(|e| e.own && !e.partial && !e.cargo));
        measured.extend(work);
        let got = largest_entries(&[h.to_path_buf()], &measured, 5);
        let paths: Vec<&str> = got.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                chat.display().to_string().as_str(),
                land.display().to_string().as_str(),
                lane.display().to_string().as_str(),
                h.join("work").display().to_string().as_str(),
            ],
            "{got:?}"
        );
        assert!(job.exists());
        // A capped walk of another root is measured whole before ranking,
        // never placed below a smaller whole entry.
        let other = tempfile::tempdir().unwrap();
        let big = other.path().join("big");
        for d in 0..55 {
            let dir = big.join(format!("{d:02}"));
            std::fs::create_dir_all(&dir).unwrap();
            for f in 0..100 {
                std::fs::write(dir.join(format!("f{f}")), [7u8; 100]).unwrap();
            }
        }
        let got = largest_entries(&[other.path().to_path_buf()], &measured, 2);
        assert_eq!(got[0].path, chat.display().to_string());
        assert_eq!(got[1].path, big.display().to_string(), "{got:?}");
        assert!(got[1].bytes == 550_000 && !got[1].partial, "{got:?}");
        let rec = Reclaim {
            largest: largest_entries(&[h.to_path_buf()], &measured, 5),
            ..Default::default()
        };
        let note = rec.note();
        assert!(
            note.contains(&format!(
                "Hive's work folder holds `{}` (586 KB, sessions' folders)",
                chat.display()
            )),
            "{note}"
        );
        assert!(!note.contains("not Hive's to remove"), "{note}");
    }

    /// `~/.pulse` linking to `~/.hive`: the landing cache a verify command
    /// names under the link is the one under `HIVE_HOME`, listed and summed
    /// once (TASK-252).
    #[cfg(unix)]
    #[test]
    fn a_cache_reached_through_a_linked_home_is_listed_and_summed_once() {
        let root = tempfile::tempdir().unwrap();
        let h = root.path().join("hive");
        let land = fill(&h.join("cache/cargo-target-land"), "proj", 10_000);
        let linked = root.path().join("pulse");
        std::os::unix::fs::symlink(&h, &linked).unwrap();
        let projects = vec![Row(BTreeMap::from([
            (
                "path".into(),
                serde_json::json!(h.join("p").display().to_string()),
            ),
            (
                "verify_cmd".into(),
                serde_json::json!(format!(
                    "env CARGO_TARGET_DIR={}/cache/cargo-target-land/proj sh scripts/verify-check.sh",
                    linked.display()
                )),
            ),
        ]))];
        let caches = cargo_caches(&h, &projects);
        assert_eq!(caches.len(), 1, "{caches:?}");
        assert_eq!(caches[0].path, land.display().to_string());
        assert_eq!(caches[0].bytes, 10_000);
    }

    #[test]
    fn reclaim_is_a_no_op_while_the_floor_is_clear() {
        let _serial = crate::test_helpers::serial();
        let _roots = use_test_roots();
        let s = new_store();
        s.set_setting(hive_store::HUMAN_AGENT, "daemon.min_free_mb", "0")
            .unwrap();
        let out = reclaim(
            &s,
            Vec::new(),
            TEST_NOW.into(),
            "daemon".into(),
            BTreeMap::new(),
            false,
            false,
            String::new(),
        );
        assert!(out.cleared && out.rungs.is_empty() && out.lines.is_empty());
        let mut last = None;
        assert!(
            tend_reclaim(
                &s,
                Vec::new(),
                TEST_NOW.into(),
                "daemon".into(),
                BTreeMap::new(),
                String::new(),
                &mut last
            )
            .is_empty()
        );
        assert!(last.is_none(), "a clear floor re-arms the ladder");
        assert!(last_reclaim_since(&s, TEST_NOW).is_none());
    }

    #[test]
    fn reclaim_under_the_floor_sweeps_a_finished_clone_at_once_and_records_it() {
        let _serial = crate::test_helpers::serial();
        let roots = use_test_roots();
        let s = new_store();
        // A leftover of ours in the temp root goes on rung 1.
        let leaked = marked(roots.path(), ".tmpLeak01", 2048);
        aged(&leaked, TEMP_GRACE * 2);
        crate::test_helpers::new_bare_repo(&s);
        let id = crate::test_helpers_sweep::sweep_job(&s, "done", "");
        crate::test_helpers_sweep::sweep_run(&s, &id, "done");
        let work = Path::new(&s.home).join("work");
        let clone = fill(&work, &id, 4096);
        let scratch = fill(&work, &format!("{id}.tmp"), 4096);
        // A landing cache of Hive's own: rebuilt on demand, so the owner is
        // told it is Hive's to free rather than asked to free it by hand.
        let land = fill(
            &Path::new(&s.home).join("cache/cargo-target-land"),
            "proj",
            8192,
        );
        // An impossible floor: the ladder runs every rung and ends still under.
        s.set_setting(hive_store::HUMAN_AGENT, "daemon.min_free_mb", "999999999")
            .unwrap();
        let mut last = None;
        let lines = tend_reclaim(
            &s,
            Vec::new(),
            TEST_NOW.into(),
            "daemon".into(),
            BTreeMap::new(),
            String::new(),
            &mut last,
        );
        assert!(last.is_some());
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("reclaim: ") && l.contains("leftover temp dir(s)")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("sweep under pressure")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("still") && l.contains("largest")),
            "{lines:?}"
        );
        crate::retention::empty_trash(Path::new(&s.home));
        assert!(!leaked.exists(), "the stale temp leftover goes on rung 1");
        assert!(
            !clone.exists(),
            "a finished job's clone goes at once under pressure"
        );
        assert!(!scratch.exists(), "and so does its scratch");
        let rec = last_reclaim_since(&s, TEST_NOW).expect("recorded");
        assert_eq!(rec.rungs.len(), 2, "{rec:?}");
        assert!(!rec.cleared);
        assert_eq!(rec.rungs[0].items, 1, "{rec:?}");
        assert!(rec.rungs[1].items >= 2, "{rec:?}");
        assert!(!rec.largest.is_empty(), "{rec:?}");
        assert!(
            land.exists(),
            "the ladder measures a cache, it does not drop it"
        );
        assert!(rec.cargo_bytes >= 8192, "{rec:?}");
        assert!(
            rec.largest
                .iter()
                .any(|e| e.cargo && e.path == land.display().to_string()),
            "the largest line counts the cargo caches: {rec:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("largest") && l.contains("(cargo cache)")),
            "{lines:?}"
        );
        let note = rec.note();
        assert!(
            note.contains("already freed") && note.contains("Hive's own cargo caches hold"),
            "{note}"
        );
        // The line that tells the owner why nothing starts names it too.
        let hold = crate::executor::disk_floor_note(&s).expect("under the floor");
        assert!(
            hold.contains("Hive's own cargo caches hold")
                && hold.contains("cargo-target-land/proj"),
            "{hold}"
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'daemon.reclaim'",
                &[]
            ),
            1
        );
        // Within RECLAIM_EVERY the ladder does not run again.
        assert!(
            tend_reclaim(
                &s,
                Vec::new(),
                TEST_NOW.into(),
                "daemon".into(),
                BTreeMap::new(),
                String::new(),
                &mut last
            )
            .is_empty()
        );
        // An earlier episode's record does not speak for a later crossing.
        assert!(last_reclaim_since(&s, "2999-01-01T00:00:00Z").is_none());
    }

    #[test]
    fn reclaim_always_runs_every_rung_without_a_floor() {
        let _serial = crate::test_helpers::serial();
        let _roots = use_test_roots();
        let s = new_store();
        s.set_setting(hive_store::HUMAN_AGENT, "daemon.min_free_mb", "0")
            .unwrap();
        let out = reclaim(
            &s,
            Vec::new(),
            TEST_NOW.into(),
            "human".into(),
            BTreeMap::new(),
            true,
            true,
            String::new(),
        );
        assert!(out.cleared && out.dry_run);
        assert_eq!(out.rungs.len(), 2, "{out:?}");
        assert!(out.largest.is_empty(), "a clear disk needs no measuring");
        assert!(
            out.lines.iter().all(|l| l.starts_with("reclaim: ")),
            "{:?}",
            out.lines
        );
    }

    #[test]
    fn sweep_reclaim_flag_runs_the_ladder_and_a_dry_run_records_nothing() {
        let _serial = crate::test_helpers::serial();
        let roots = use_test_roots();
        let s = new_store();
        s.set_setting(hive_store::HUMAN_AGENT, "daemon.min_free_mb", "0")
            .unwrap();
        let leaked = marked(roots.path(), ".tmpLeak02", 2048);
        aged(&leaked, TEMP_GRACE * 2);
        let out =
            crate::test_helpers_provider::invoke_ok(&s, "sweep", "", &["--reclaim", "--dry-run"]);
        assert!(
            out.contains("reclaim: would free") && out.contains("over 2 rung(s)"),
            "{out}"
        );
        assert!(leaked.exists(), "a dry run removes nothing");
        assert!(last_reclaim_since(&s, "2000-01-01T00:00:00Z").is_none());
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM meta WHERE key = 'hygiene'",
                &[]
            ),
            0,
            "a dry run leaves the Hygiene panel alone"
        );
        let out = crate::test_helpers_provider::invoke_ok(&s, "sweep", "", &["--reclaim"]);
        assert!(
            out.contains("freed") && out.contains("over 2 rung(s)"),
            "{out}"
        );
        assert!(!leaked.exists(), "{out}");
        let rec = last_reclaim_since(&s, "2000-01-01T00:00:00Z").expect("recorded");
        assert_eq!(rec.rungs[0].items, 1, "{rec:?}");
    }
}
