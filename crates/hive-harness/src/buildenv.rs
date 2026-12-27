//! The build environment a conversation's commands run with: the hygiene
//! the daemon gives its job children, for the shell a conversation runs
//! inside the hub.
//!
//! Before this a conversation that ran `cargo test` in its worktree compiled
//! the whole workspace on every core, with debug info and incremental
//! caches, into a fresh `target/` beside the worktree - 5.9 GB per
//! conversation on the owner's bulk drive - while the daemon's own runs did
//! the same for their jobs; a 16 GB laptop ran out of pages, the USB drive
//! stalled under the writes, and the kernel's watchdog panicked the machine
//! twice. Now a conversation that works in a Cargo project under
//! `HIVE_HOME/work/chat/` builds into a folder of its worktree's own,
//! `HIVE_HOME/cache/cargo-target/<slug>/chat-<id>`, `<id>` being the session
//! that owns the worktree (`<worktree>/target` is a link there, so a script
//! that spells `target/` finds the same files), with `CARGO_BUILD_JOBS` at
//! `daemon.build_jobs` (else half the CPUs) and the verify recipe's
//! `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`. A variable the owner
//! exported to the hub's environment stays as it is; a folder the owner
//! pointed a conversation at (not one Hive made) keeps its own `target/`.
//!
//! One folder per worktree, because Cargo names a workspace crate's files by
//! its path relative to the workspace root and judges them by mtime: until
//! 2026-12-27 all sessions of a project built into one `chat` folder, and one
//! session's check linked and ran what another had compiled. A session and
//! its sub-sessions work in one worktree and so share one folder.
//!
//! A new folder starts as a copy-on-write copy of a warm one of the project
//! ([`seed`]), which costs a second and next to no disk, and keeps of it only
//! what came from a registry or a git source.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

/// Where the shared directory lives under `HIVE_HOME`, the daemon's build
/// cache root (`hive_runner::buildcache::CACHE_DIR`).
pub(crate) const CACHE_DIR: &str = "cache/cargo-target";
/// The one folder all conversations of a project shared until 2026-12-27.
/// Nothing builds into it any more; it serves as a seed until the sweep
/// finds it unused.
pub const OLD_CHAT_LANE: &str = "chat";
/// What the name of a session's folder starts with, beside the daemon's
/// numbered lanes; the id of the session that owns the worktree follows.
pub const CHAT_LANE_PREFIX: &str = "chat-";
/// What follows a session folder's name while its seed is being made, before
/// the Unix time it was begun at and a random part ([`seed_begun`]).
pub const SEED_MARK: &str = ".seed-";
/// The file whose mtime says when a folder was last taken
/// (`hive_runner::buildcache::LANE_LOCK`).
const LANE_STAMP: &str = ".hive-lane";
/// How deep under a target folder a profile may sit:
/// `verify-check/not-unix/<triple>/debug` is the deepest there is.
const PROFILE_DEPTH: usize = 5;
/// The slug a conversation without a project builds under.
const NO_PROJECT_SLUG: &str = "scratch";

/// What the commands get, as `NAME=value` lines; a name already in `parent`
/// (the hub's own environment) is left out, so an owner's export wins.
pub(crate) fn lines(
    parent_has: impl Fn(&str) -> bool,
    target: Option<&Path>,
    jobs: i32,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |name: &str, value: String| {
        if !parent_has(name) {
            out.push(format!("{name}={value}"));
        }
    };
    if jobs > 0 {
        add("CARGO_BUILD_JOBS", jobs.to_string());
    }
    add("CARGO_INCREMENTAL", "0".into());
    add("CARGO_PROFILE_DEV_DEBUG", "0".into());
    if let Some(dir) = target {
        add("CARGO_TARGET_DIR", dir.display().to_string());
    }
    out
}

/// The compile parallelism: `daemon.build_jobs` when the owner set it, else
/// half the CPUs and at least one, the daemon's own default.
pub(crate) fn jobs(setting: i64) -> i32 {
    if setting > 0 {
        return setting.min(i64::from(i32::MAX)) as i32;
    }
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get() as i32)
        .unwrap_or(1);
    (cpus / 2).max(1)
}

/// `HIVE_HOME/cache/cargo-target/<slug>/chat-<id>`, where `id` is the
/// session that owns the worktree.
pub fn target_dir(home: &str, project: &str, id: &str) -> PathBuf {
    Path::new(home)
        .join(CACHE_DIR)
        .join(lane_slug(project))
        .join(format!("{CHAT_LANE_PREFIX}{id}"))
}

/// The build folder for `cwd` when it is a Cargo project in a folder Hive
/// made for a conversation (`HIVE_HOME/work/chat/<id>/...`), else None: an
/// owner's own checkout keeps building where it always did. The id is read
/// from the path, not from the session asking, so that a sub-session gets
/// the folder of the worktree it works in, its parent's.
pub(crate) fn session_target(home: &str, project: &str, cwd: &Path) -> Option<PathBuf> {
    let inside = cwd.strip_prefix(Path::new(home).join("work/chat")).ok()?;
    let std::path::Component::Normal(id) = inside.components().next()? else {
        return None;
    };
    if !cwd.join("Cargo.toml").is_file() {
        return None;
    }
    Some(target_dir(home, project, id.to_str()?))
}

/// Makes the build folder `target` of the worktree `cwd` when it is not
/// there: a copy-on-write copy of the project's folder built into last,
/// without the workspace's own crates, or an empty one when there is none to
/// copy, all are being built into, or the file system cannot clone.
pub(crate) fn seed(target: &Path, cwd: &Path) {
    seed_with(target, cwd, clone_tree);
}

fn seed_with(target: &Path, cwd: &Path, clone: impl Fn(&Path, &Path) -> io::Result<()>) {
    if target.exists() {
        return;
    }
    if let Some(keep) = std::fs::read_to_string(cwd.join("Cargo.lock"))
        .ok()
        .map(|lock| sourced_packages(&lock))
        && let (Some(lanes), Some(name)) = (target.parent(), target.file_name())
    {
        let staging = lanes.join(format!(
            "{}{SEED_MARK}{}-{}",
            name.to_string_lossy(),
            chrono::Utc::now().timestamp(),
            uuid::Uuid::new_v4().simple()
        ));
        for warm in warm_folders(lanes) {
            // A copy taken under a build could pair a finished fingerprint
            // with half a library; a folder in use is passed over.
            let Some(held) = hold_profiles(&warm) else {
                continue;
            };
            let copied = clone(&warm, &staging);
            drop(held);
            // The copy gets its name only once it is clean, in one rename,
            // so no build ever sees another tree's crates in it, whenever
            // this process dies and whoever else seeds the same folder.
            if copied
                .and_then(|()| keep_sourced(&staging, &keep))
                .and_then(|()| stamp(&staging))
                .and_then(|()| std::fs::rename(&staging, target))
                .is_ok()
            {
                return;
            }
            let _ = std::fs::remove_dir_all(&staging);
            if target.exists() {
                return;
            }
        }
    }
    if std::fs::create_dir_all(target).is_ok() {
        let _ = stamp(target);
    }
}

/// When the seed being made in the folder called `name` was begun, in Unix
/// seconds; None for any other folder. One a dead process left behind has no
/// other sign of its age: a clone keeps the times of what it copies.
pub fn seed_begun(name: &str) -> Option<i64> {
    let (_, rest) = name.split_once(SEED_MARK)?;
    Some(rest.split('-').next()?.parse().unwrap_or(0))
}

/// The name of the folder of `cache/cargo-target` a project's builds go to.
pub fn project_dir(project: &str) -> String {
    lane_slug(project)
}

/// Marks the folder as taken now: the files of a seed carry the times of the
/// builds that made them, and the sweep would call it unused.
fn stamp(dir: &Path) -> io::Result<()> {
    let file = dir.join(LANE_STAMP);
    match std::fs::remove_file(&file) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    std::fs::write(file, "")
}

/// The packages a `Cargo.lock` takes from a registry or a git source: their
/// code is the same in every worktree. A name that also belongs to a package
/// without a source (the workspace's own, a path dependency) is left out.
fn sourced_packages(lock: &str) -> HashSet<String> {
    let (mut sourced, mut local) = (HashSet::new(), HashSet::new());
    for block in lock.split("[[package]]").skip(1) {
        let field = |key: &str| {
            block
                .lines()
                .find_map(|l| l.strip_prefix(key)?.strip_prefix(" = \""))
                .map(|v| v.trim_end().trim_end_matches('"').to_string())
        };
        let Some(name) = field("name") else { continue };
        if field("source").is_some() {
            sourced.insert(name);
        } else {
            local.insert(name);
        }
    }
    sourced.retain(|n| !local.contains(n));
    sourced
}

/// The project's build folders that hold a compiled profile, the one built
/// into last first.
fn warm_folders(lanes: &Path) -> Vec<PathBuf> {
    let mut out: Vec<(std::time::SystemTime, PathBuf)> = folders(lanes)
        .into_iter()
        .filter(|p| !p.to_string_lossy().contains(SEED_MARK))
        .filter_map(|p| {
            let built = profiles(&p, PROFILE_DEPTH)
                .iter()
                .filter_map(|d| std::fs::metadata(d.join("deps")).ok()?.modified().ok())
                .max()?;
            Some((built, p))
        })
        .collect();
    out.sort();
    out.into_iter().rev().map(|(_, p)| p).collect()
}

/// The real folders in `dir`; a link may point anywhere and is not followed.
fn folders(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect()
}

/// The Cargo profile folders (`debug`, `verify-check/debug`) under `dir`.
fn profiles(dir: &Path, depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for sub in folders(dir) {
        if sub.join(".fingerprint").is_dir() {
            out.push(sub);
        } else if depth > 1 {
            out.extend(profiles(&sub, depth - 1));
        }
    }
    out
}

/// Holds Cargo's lock on every profile of `target`, shared, so that no build
/// writes there; None when a build holds one.
fn hold_profiles(target: &Path) -> Option<Vec<std::fs::File>> {
    let mut held = Vec::new();
    for profile in profiles(target, PROFILE_DEPTH) {
        match std::fs::File::open(profile.join(".cargo-lock")) {
            Ok(lock) => {
                lock.try_lock_shared().ok()?;
                held.push(lock);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    Some(held)
}

/// Leaves in the copied target `dir` only the compiled units of the packages
/// in `keep`. All else was built from another tree's sources, and can be
/// newer than this tree's, which Cargo would take for fresh. Naming what
/// stays, not what goes, errs towards a rebuild.
fn keep_sourced(dir: &Path, keep: &HashSet<String>) -> io::Result<()> {
    let kept = profiles(dir, PROFILE_DEPTH);
    fn clear(dir: &Path, kept: &[PathBuf]) -> io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name();
            if kept.contains(&path) || name == ".rustc_info.json" || name == "CACHEDIR.TAG" {
                continue;
            }
            if kept.iter().any(|k| k.starts_with(&path)) {
                clear(&path, kept)?;
            } else {
                remove(&entry)?;
            }
        }
        Ok(())
    }
    clear(dir, &kept)?;
    kept.iter().try_for_each(|p| keep_units(p, keep))
}

/// [`keep_sourced`] for one profile: `.fingerprint/<package>-<hash>` and
/// `build/<package>-<hash>` by package, `deps/` by the hashes that stay.
fn keep_units(profile: &Path, keep: &HashSet<String>) -> io::Result<()> {
    let mut hashes = HashSet::new();
    for entry in std::fs::read_dir(profile.join(".fingerprint"))? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        match name.rsplit_once('-') {
            Some((package, hash)) if keep.contains(package) => {
                hashes.insert(hash.to_string());
            }
            _ => remove(&entry)?,
        }
    }
    for entry in std::fs::read_dir(profile)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".fingerprint" || name == ".cargo-lock" {
            continue;
        }
        if name != "deps" && name != "build" {
            remove(&entry)?;
            continue;
        }
        for unit in std::fs::read_dir(entry.path())? {
            let unit = unit?;
            let file = unit.file_name().to_string_lossy().to_string();
            let stem = file.split('.').next().unwrap_or_default();
            if !stem
                .rsplit_once('-')
                .is_some_and(|(_, hash)| hashes.contains(hash))
            {
                remove(&unit)?;
            }
        }
    }
    Ok(())
}

fn remove(entry: &std::fs::DirEntry) -> io::Result<()> {
    if entry.file_type()?.is_dir() {
        std::fs::remove_dir_all(entry.path())
    } else {
        std::fs::remove_file(entry.path())
    }
}

/// Copies the folder `from` to `to`, which does not exist, sharing the file
/// system's blocks and keeping every mtime; an error where it cannot, never
/// a byte copy. The call itself, not `cp -c`, which falls back to one.
#[cfg(target_os = "macos")]
fn clone_tree(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    /// `sys/clonefile.h`; the libc crate does not name it.
    const CLONE_NOFOLLOW: u32 = 1;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes());
    let (from, to) = (c(from)?, c(to)?);
    // SAFETY: both are NUL-terminated strings that outlive the call.
    match unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), CLONE_NOFOLLOW) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// See the macOS one. One file is tried first, so that a file system without
/// reflinks says so once and not for each of 17,000 files.
#[cfg(target_os = "linux")]
fn clone_tree(from: &Path, to: &Path) -> io::Result<()> {
    let cp = |from: &Path, to: &Path| {
        let done = std::process::Command::new("cp")
            .args(["-a", "--reflink=always", "--"])
            .args([from, to])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        if done.success() {
            Ok(())
        } else {
            Err(io::Error::from(io::ErrorKind::Unsupported))
        }
    };
    let one = profiles(from, PROFILE_DEPTH)
        .iter()
        .flat_map(|p| std::fs::read_dir(p.join("deps")).into_iter().flatten())
        .flatten()
        .find(|e| e.file_type().is_ok_and(|t| t.is_file()));
    if let Some(one) = one {
        std::fs::create_dir(to)?;
        cp(&one.path(), &to.join("probe"))?;
        std::fs::remove_dir_all(to)?;
    }
    cp(from, to)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn clone_tree(_from: &Path, _to: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

/// Makes the build folder and points `<cwd>/target` at it when nothing is
/// there yet, or a link to the folder all sessions once shared; any other
/// `target/` (a real folder from before, a link elsewhere) is left alone,
/// since `CARGO_TARGET_DIR` wins over it anyway.
pub(crate) fn link_target(cwd: &Path, target: &Path) {
    if std::fs::create_dir_all(target).is_err() {
        return;
    }
    let link = cwd.join("target");
    if std::fs::symlink_metadata(&link).is_ok()
        && !(leads_to_old_lane(&link, target) && std::fs::remove_file(&link).is_ok())
    {
        return;
    }
    #[cfg(unix)]
    if std::os::unix::fs::symlink(target, &link).is_ok() {
        exclude_target(cwd);
    }
}

/// Whether `link` is a link to the `chat` folder beside `target`, there or
/// gone, however the path to it is spelled.
fn leads_to_old_lane(link: &Path, target: &Path) -> bool {
    let Ok(to) = std::fs::read_link(link) else {
        return false;
    };
    let (Some(lanes), Some(theirs)) = (target.parent(), to.parent()) else {
        return false;
    };
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    to.file_name().is_some_and(|n| n == OLD_CHAT_LANE) && real(theirs) == real(lanes)
}

/// Keeps the link out of `git status`: `/target/` in a `.gitignore` names
/// a directory, not a link, so without this the Changes tab would list
/// `target` as a new file and a commit could carry it. The exclude file
/// is asked of git, since a worktree's is not under its own `.git`.
#[cfg(unix)]
fn exclude_target(cwd: &Path) {
    let Ok(out) = std::process::Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(["rev-parse", "--git-path", "info/exclude"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
    else {
        return;
    };
    if !out.status.success() {
        return;
    }
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if path.is_empty() {
        return;
    }
    let exclude = cwd.join(path);
    if std::fs::read_to_string(&exclude)
        .map(|s| s.lines().any(|l| l.trim() == "/target"))
        .unwrap_or(false)
    {
        return;
    }
    if let Some(parent) = exclude.parent()
        && std::fs::create_dir_all(parent).is_ok()
        && let Ok(mut f) = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&exclude)
    {
        use std::io::Write;
        let _ = writeln!(f, "/target");
    }
}

/// A project slug as a folder name: anything outside `[A-Za-z0-9._-]`
/// becomes `-`, nothing starts with a dot, and no project is `scratch`.
fn lane_slug(slug: &str) -> String {
    let mut out: String = slug
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    while out.starts_with('.') {
        out.remove(0);
    }
    if out.is_empty() {
        NO_PROJECT_SLUG.into()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_carry_the_verify_recipe_and_the_shared_target() {
        let got = lines(
            |_| false,
            Some(Path::new("/h/cache/cargo-target/p/chat-1")),
            4,
        );
        assert_eq!(
            got,
            vec![
                "CARGO_BUILD_JOBS=4",
                "CARGO_INCREMENTAL=0",
                "CARGO_PROFILE_DEV_DEBUG=0",
                "CARGO_TARGET_DIR=/h/cache/cargo-target/p/chat-1",
            ]
        );
    }

    #[test]
    fn an_owner_export_wins_and_no_target_means_no_target_line() {
        let parent = ["CARGO_BUILD_JOBS", "CARGO_INCREMENTAL"];
        let got = lines(|k| parent.contains(&k), None, 6);
        assert_eq!(got, vec!["CARGO_PROFILE_DEV_DEBUG=0"]);
        assert!(
            lines(|_| false, None, 0)
                .iter()
                .all(|l| !l.starts_with("CARGO_BUILD_JOBS"))
        );
    }

    #[test]
    fn jobs_prefer_the_setting_and_fall_back_to_half_the_cpus() {
        assert_eq!(jobs(3), 3);
        let auto = jobs(0);
        assert!(auto >= 1);
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get() as i32)
            .unwrap_or(1);
        assert_eq!(auto, (cpus / 2).max(1));
    }

    #[test]
    fn the_target_is_per_worktree_under_the_cache_root() {
        assert_eq!(
            target_dir("/h", "amistio-template", "7"),
            PathBuf::from("/h/cache/cargo-target/amistio-template/chat-7")
        );
        assert_eq!(
            target_dir("/h", "", "7"),
            PathBuf::from("/h/cache/cargo-target/scratch/chat-7")
        );
        assert_eq!(
            target_dir("/h", "../x y", "7"),
            PathBuf::from("/h/cache/cargo-target/-x-y/chat-7")
        );
    }

    #[test]
    fn only_a_cargo_project_in_a_hive_folder_gets_a_target_its_owners() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let tree = home.join("work/chat/s1/proj");
        std::fs::create_dir_all(&tree).unwrap();
        let h = home.display().to_string();
        assert_eq!(session_target(&h, "proj", &tree), None, "no Cargo.toml yet");
        std::fs::write(tree.join("Cargo.toml"), "[package]\nname = \"p\"\n").unwrap();
        assert_eq!(
            session_target(&h, "proj", &tree),
            Some(home.join("cache/cargo-target/proj/chat-s1"))
        );
        let theirs = dir.path().join("owners-checkout");
        std::fs::create_dir_all(&theirs).unwrap();
        std::fs::write(theirs.join("Cargo.toml"), "[package]\nname = \"p\"\n").unwrap();
        assert_eq!(
            session_target(&h, "proj", &theirs),
            None,
            "the owner's folder keeps its own target/"
        );
    }

    #[test]
    fn only_packages_every_tree_has_alike_count_as_sourced() {
        let lock = "version = 4\n\n[[package]]\nname = \"mine\"\nversion = \"0.1.0\"\n\
             dependencies = [\n \"serde\",\n]\n\n\
             [[package]]\nname = \"serde\"\nversion = \"1.0.0\"\nsource = \"registry+x\"\n\n\
             [[package]]\nname = \"both\"\nversion = \"1.0.0\"\nsource = \"git+x\"\n\n\
             [[package]]\nname = \"both\"\nversion = \"2.0.0\"\n";
        assert_eq!(sourced_packages(lock), HashSet::from(["serde".to_string()]));
    }

    /// A byte copy that keeps mtimes: what a clone gives, on any file system.
    #[cfg(unix)]
    fn copy(from: &Path, to: &Path) -> io::Result<()> {
        let done = std::process::Command::new("cp")
            .arg("-Rp")
            .args([from, to])
            .status()?;
        assert!(done.success());
        Ok(())
    }

    /// Builds and runs `tree` into `target`; what the program prints.
    #[cfg(unix)]
    fn cargo_run(tree: &Path, target: &Path) -> String {
        let out = std::process::Command::new(std::env::var_os("CARGO").unwrap_or("cargo".into()))
            .args(["run", "-q", "--offline"])
            .current_dir(tree)
            .env("CARGO_TARGET_DIR", target)
            .env("CARGO_INCREMENTAL", "0")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[cfg(unix)]
    #[test]
    fn a_seeded_folder_builds_this_tree_over_a_newer_build_of_another() {
        let dir = tempfile::tempdir().unwrap();
        let tree = |name: &str| {
            let tree = dir.path().join(name).join("proj");
            std::fs::create_dir_all(tree.join("src")).unwrap();
            std::fs::write(
                tree.join("Cargo.toml"),
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
            )
            .unwrap();
            std::fs::write(
                tree.join("Cargo.lock"),
                "version = 4\n\n[[package]]\nname = \"demo\"\nversion = \"0.1.0\"\n",
            )
            .unwrap();
            std::fs::write(
                tree.join("src/main.rs"),
                format!("fn main() {{ println!(\"{name}\"); }}\n"),
            )
            .unwrap();
            tree
        };
        // This tree's sources are written first, so the other's build is
        // newer than they are.
        let (ours, theirs) = (tree("ours"), tree("theirs"));
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let lanes = dir.path().join("lanes");
        let warm = lanes.join("0");
        assert_eq!(cargo_run(&theirs, &warm), "theirs");

        // The trap: the copy as it is gives the other tree's program.
        let bare = dir.path().join("bare");
        copy(&warm, &bare).unwrap();
        assert_eq!(cargo_run(&ours, &bare), "theirs");

        let target = lanes.join("chat-1");
        seed_with(&target, &ours, copy);
        assert!(target.join(".rustc_info.json").is_file(), "it was seeded");
        assert_eq!(cargo_run(&ours, &target), "ours");
        assert_eq!(cargo_run(&theirs, &warm), "theirs", "the seed is as it was");
    }

    #[test]
    fn a_seed_in_the_making_says_when_it_was_begun() {
        assert_eq!(seed_begun("chat-1.seed-1798361490-ab12"), Some(1798361490));
        assert_eq!(seed_begun("chat-1.seed-x"), Some(0));
        assert_eq!(seed_begun("chat-1"), None);
    }

    /// A target folder with one registry unit and one of the workspace's.
    fn warm(target: &Path) -> PathBuf {
        let profile = target.join("verify-check/debug");
        for d in ["deps", "incremental/mine-1", "build/serde-aa/out"] {
            std::fs::create_dir_all(profile.join(d)).unwrap();
        }
        for unit in ["serde-aa", "mine-bb"] {
            std::fs::create_dir_all(profile.join(".fingerprint").join(unit)).unwrap();
        }
        for file in [
            "deps/libserde-aa.rlib",
            "deps/serde-aa.d",
            "deps/libmine-bb.rlib",
            "deps/mine-bb",
            "mine",
            ".cargo-lock",
        ] {
            std::fs::write(profile.join(file), "x").unwrap();
        }
        std::fs::create_dir_all(target.join("tmp")).unwrap();
        profile
    }

    fn tree_with_lock(dir: &Path) -> PathBuf {
        let tree = dir.join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(
            tree.join("Cargo.lock"),
            "[[package]]\nname = \"mine\"\n\n[[package]]\nname = \"serde\"\nsource = \"registry+x\"\n",
        )
        .unwrap();
        tree
    }

    #[cfg(unix)]
    #[test]
    fn a_seed_keeps_the_dependencies_and_nothing_of_the_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let tree = tree_with_lock(dir.path());
        let lanes = dir.path().join("lanes");
        warm(&lanes.join("0"));
        let target = lanes.join("chat-1");
        seed_with(&target, &tree, copy);
        let profile = target.join("verify-check/debug");
        for kept in [
            ".fingerprint/serde-aa",
            "build/serde-aa/out",
            "deps/libserde-aa.rlib",
            "deps/serde-aa.d",
            ".cargo-lock",
        ] {
            assert!(profile.join(kept).exists(), "{kept} is gone");
        }
        for gone in [
            ".fingerprint/mine-bb",
            "deps/libmine-bb.rlib",
            "deps/mine-bb",
            "mine",
            "incremental",
        ] {
            assert!(!profile.join(gone).exists(), "{gone} is still there");
        }
        assert!(!target.join("tmp").exists());
        assert!(target.join(LANE_STAMP).is_file());
        assert_eq!(folders(&lanes).len(), 2, "no staging folder stays");
        // A folder that is there is not seeded over.
        std::fs::write(target.join("own"), "").unwrap();
        seed_with(&target, &tree, |_, _| panic!("seeded twice"));
        assert!(target.join("own").is_file());
    }

    #[test]
    fn a_folder_starts_empty_without_clones_and_while_its_seed_is_built_into() {
        let dir = tempfile::tempdir().unwrap();
        let tree = tree_with_lock(dir.path());
        let lanes = dir.path().join("lanes");
        let profile = warm(&lanes.join("0"));
        let empty = |target: &Path| {
            assert_eq!(folders(target), Vec::<PathBuf>::new());
            assert!(target.join(LANE_STAMP).is_file());
            assert!(
                folders(&lanes)
                    .iter()
                    .all(|p| !p.to_string_lossy().contains(SEED_MARK))
            );
        };
        let target = lanes.join("chat-1");
        seed_with(&target, &tree, |_, to| {
            std::fs::create_dir_all(to.join("half")).unwrap();
            Err(io::Error::from(io::ErrorKind::Unsupported))
        });
        empty(&target);
        let lock = std::fs::File::open(profile.join(".cargo-lock")).unwrap();
        lock.try_lock().unwrap();
        let target = lanes.join("chat-2");
        seed_with(&target, &tree, |_, _| panic!("copied under a build"));
        empty(&target);
    }

    /// The real copy, where the file system has one (APFS does).
    #[cfg(target_os = "macos")]
    #[test]
    fn a_clone_keeps_the_files_and_their_times() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from");
        let file = warm(&from).join("deps/serde-aa.d");
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(5000);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let to = dir.path().join("to");
        if clone_tree(&from, &to).is_err() {
            assert!(!to.exists(), "a refused clone leaves nothing");
            return;
        }
        let copy = to.join(file.strip_prefix(&from).unwrap());
        assert_eq!(
            std::fs::metadata(copy).unwrap().modified().unwrap(),
            std::fs::metadata(&file).unwrap().modified().unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn link_target_points_target_at_the_shared_dir_once() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().join("tree");
        let shared = dir.path().join("cache/p/chat");
        std::fs::create_dir_all(&cwd).unwrap();
        link_target(&cwd, &shared);
        assert!(shared.is_dir());
        assert_eq!(std::fs::read_link(cwd.join("target")).unwrap(), shared);
        let other = dir.path().join("elsewhere");
        link_target(&cwd, &other);
        assert_eq!(
            std::fs::read_link(cwd.join("target")).unwrap(),
            shared,
            "an existing target/ is left alone"
        );
        let real = dir.path().join("tree2");
        std::fs::create_dir_all(real.join("target")).unwrap();
        link_target(&real, &shared);
        assert!(
            std::fs::symlink_metadata(real.join("target"))
                .unwrap()
                .is_dir()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_the_old_shared_folder_is_repointed() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().join("tree");
        std::fs::create_dir_all(&cwd).unwrap();
        let lanes = dir.path().join("home/cache/cargo-target/proj");
        let target = lanes.join("chat-1");
        // The old folder is gone and the home was spelled another way.
        std::os::unix::fs::symlink(dir.path().join("home"), dir.path().join("alias")).unwrap();
        for old in [
            lanes.join("chat"),
            dir.path().join("alias/cache/cargo-target/proj/chat"),
        ] {
            let _ = std::fs::remove_file(cwd.join("target"));
            std::os::unix::fs::symlink(&old, cwd.join("target")).unwrap();
            link_target(&cwd, &target);
            assert_eq!(std::fs::read_link(cwd.join("target")).unwrap(), target);
        }
    }
}
