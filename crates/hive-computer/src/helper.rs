//! The helper program, Hive Computer Use.app: its sources (inside this
//! crate's binary), how it is built on the owner's machine, and what is
//! installed under `<home>/computer`.
//!
//! macOS grants Screen Recording and Accessibility to the helper's exact
//! code, so the build here is `helper/build.sh` step for step: the same
//! sources give the same program whichever of the two built it
//! (`docs/design/computer-use.md` section 3).

use anyhow::{Context as _, Result, anyhow, bail};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

include!(concat!(env!("OUT_DIR"), "/helper_sources.rs"));

/// The helper's icon, `Contents/Resources/AppIcon.icns`: Hive's own mark
/// (`helper/icon.sh`), so the owner finds the helper as Hive's in System
/// Settings.
pub const ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/AppIcon.icns"));
/// The icon's file name inside the app; the plist names it without `.icns`.
pub const ICON_NAME: &str = "AppIcon.icns";

/// The app's folder name under `<home>/computer`.
pub const APP_NAME: &str = "Hive Computer Use.app";
/// The program inside the app.
pub const BINARY_NAME: &str = "hive-computer-use";

const NEEDS_MACOS: &str = "computer use needs macOS";
const NO_TOOLCHAIN: &str = "there is no Swift compiler on this Mac: run `xcode-select --install`, then set the helper up again";
const XCODE_SELECT: &str = "/usr/bin/xcode-select";
const XCRUN: &str = "/usr/bin/xcrun";
const CODESIGN: &str = "/usr/bin/codesign";
const COMPILE_LIMIT: Duration = Duration::from_secs(600);
const SIGN_LIMIT: Duration = Duration::from_secs(120);

/// How long finding the compiler may take.
const LOOKUP_LIMIT: Duration = Duration::from_secs(20);

/// Whether this machine can have computer use at all.
pub fn supported() -> bool {
    cfg!(target_os = "macos")
}

/// SHA-256 (hex) of what the helper is built from: each source's name and
/// text, then the plist, each followed by a zero byte, then the icon.
/// `built.json` names it, so a helper built by another Hive version is told
/// apart.
pub fn source_hash() -> String {
    hash_sources(SOURCES, INFO_PLIST, ICON)
}

fn hash_sources(sources: &[(&str, &str)], plist: &str, icon: &[u8]) -> String {
    let mut hash = Sha256::new();
    for (name, text) in sources {
        hash.update(name.as_bytes());
        hash.update([0u8]);
        hash.update(text.as_bytes());
        hash.update([0u8]);
    }
    hash.update(plist.as_bytes());
    hash.update([0u8]);
    hash.update(icon);
    hex::encode(hash.finalize())
}

/// Where the helper lives under a Hive home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// `<home>/computer`
    pub root: PathBuf,
    /// `<home>/computer/Hive Computer Use.app`
    pub app: PathBuf,
    /// `<app>/Contents/MacOS/hive-computer-use`
    pub binary: PathBuf,
    /// `<home>/computer/built.json`
    pub built: PathBuf,
}

pub fn paths(home: &str) -> Paths {
    let root = Path::new(home).join("computer");
    let app = root.join(APP_NAME);
    Paths {
        binary: app.join("Contents").join("MacOS").join(BINARY_NAME),
        built: root.join("built.json"),
        app,
        root,
    }
}

fn lock_file(paths: &Paths) -> PathBuf {
    paths.root.join("setup.lock")
}

/// What is installed, as the console's card and `hive computer status` say
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperState {
    /// Never set up.
    Missing,
    /// The helper this Hive builds is installed.
    Ready,
    /// What is installed is not what this Hive builds: set up again.
    Differs,
    /// Not set up, and no Swift compiler to build it with.
    NoToolchain,
    /// `detail` says why.
    Failed,
}

impl HelperState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Ready => "ready",
            Self::Differs => "differs",
            Self::NoToolchain => "no_toolchain",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Helper {
    pub state: HelperState,
    /// Why, in words for the owner; empty when ready.
    pub detail: String,
    /// The app's path, there or not.
    pub path: String,
}

/// `built.json`: what the installed helper was built from, and what came
/// out. A staleness check, not a guard: the guard is macOS, which gives a
/// helper whose code changed no grant.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Built {
    /// [`source_hash`] of the sources it was built from.
    #[serde(default)]
    source: String,
    /// SHA-256 of the signed program.
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    built_at: String,
    /// The Swift compiler that built it.
    #[serde(default)]
    toolchain: String,
}

/// What is installed under `home`. Builds nothing and starts nothing.
///
/// It goes by the record beside the helper, which whoever can write the
/// folder can write too. Once [`verified`] has compared the app with a
/// build of its own and found another one, that is remembered for as long
/// as this process runs and the same app stays there: it reads `differs`
/// here, whatever its record says.
pub fn inspect(home: &str) -> Helper {
    let paths = paths(home);
    if !supported() {
        return Helper {
            state: HelperState::Failed,
            detail: NEEDS_MACOS.to_string(),
            path: paths.app.display().to_string(),
        };
    }
    let mut helper = inspect_with(&paths, &source_hash(), toolchain);
    if helper.state == HelperState::Ready && found_other(home, &paths) {
        helper.state = HelperState::Differs;
        helper.detail = NOT_THIS_BUILD.to_string();
    }
    helper
}

const NOT_THIS_BUILD: &str = "the installed helper is not, file for file, the one this Hive builds, though the record beside it says so: set it up again";

fn inspect_with(paths: &Paths, source: &str, toolchain: impl FnOnce() -> Option<String>) -> Helper {
    let say = |state, detail: &str| Helper {
        state,
        detail: detail.to_string(),
        path: paths.app.display().to_string(),
    };
    if !paths.binary.is_file() {
        return match toolchain() {
            Some(_) => say(HelperState::Missing, "the helper is not set up"),
            None => say(HelperState::NoToolchain, NO_TOOLCHAIN),
        };
    }
    let built = fs::read(&paths.built)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Built>(&bytes).ok());
    let Some(built) = built else {
        return say(
            HelperState::Differs,
            "there is no readable record of what the installed helper was built from: set it up again",
        );
    };
    if built.source != source {
        return say(
            HelperState::Differs,
            "the installed helper was built from other sources than this Hive carries (another Hive version): set it up again",
        );
    }
    match file_sha256(&paths.binary) {
        Ok(sha) if sha == built.sha256 => say(HelperState::Ready, ""),
        _ => say(
            HelperState::Differs,
            "the installed helper's program is not the one that was built: set it up again",
        ),
    }
}

fn file_sha256(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}

/// A developer tool with a small clean environment: what it finds must not
/// depend on the shell `hive` was started from (`SDKROOT` in particular is
/// set wrongly in some).
pub(crate) fn tool(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear().env("PATH", "/usr/bin:/bin");
    for key in ["HOME", "TMPDIR", "DEVELOPER_DIR"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.stdin(Stdio::null());
    cmd
}

/// The Swift compiler's path, None when there is none.
///
/// `/usr/bin/xcrun`, `swiftc` and the like are shims that pop macOS's
/// "install the command line developer tools" dialog when the tools are
/// missing, so they are run only after `xcode-select -p` (which never
/// prompts) named a developer folder that is there and holds a compiler.
pub fn toolchain() -> Option<String> {
    if !supported() {
        return None;
    }
    // Both lookups are bounded: `inspect` runs them, and a card or a
    // command waits on it.
    let last_line = |ran: Ran| -> Option<String> {
        ran.ok
            .then(|| {
                ran.output
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .map(|l| l.trim().to_string())
            })
            .flatten()
    };
    let mut select = tool(XCODE_SELECT);
    select.arg("-p");
    let developer = last_line(run_tool(select, "xcode-select -p", LOOKUP_LIMIT).ok()?)?;
    let developer = Path::new(&developer);
    if developer.as_os_str().is_empty() || !developer.is_dir() {
        return None;
    }
    // Xcode keeps the compiler in its default toolchain, the command line
    // tools beside their other programs.
    let has_compiler = [
        "Toolchains/XcodeDefault.xctoolchain/usr/bin/swiftc",
        "usr/bin/swiftc",
    ]
    .iter()
    .any(|rel| developer.join(rel).is_file());
    if !has_compiler {
        return None;
    }
    let mut find = tool(XCRUN);
    find.args(["--sdk", "macosx", "--find", "swiftc"]);
    let found = last_line(run_tool(find, "xcrun --find swiftc", LOOKUP_LIMIT).ok()?)?;
    Path::new(&found).is_file().then_some(found)
}

/// The compiler's own version line, for `built.json`: a new toolchain gives
/// another program, and so needs the grants again.
fn toolchain_version(compiler: &str) -> String {
    let mut cmd = tool(XCRUN);
    cmd.args(["--sdk", "macosx", "swiftc", "--version"]);
    run_tool(cmd, "swiftc --version", Duration::from_secs(60))
        .ok()
        .filter(|ran| ran.ok)
        .and_then(|ran| {
            ran.output
                .lines()
                .find(|l| l.contains("Swift version"))
                .map(|l| l.trim().to_string())
        })
        .unwrap_or_else(|| compiler.to_string())
}

pub(crate) struct Ran {
    pub(crate) ok: bool,
    /// What it wrote, both streams.
    pub(crate) output: String,
}

/// Runs a tool to its end with a bound: its output goes to an unnamed file
/// (no pipe to drain), and one that outlasts `limit` is ended with
/// everything it started.
pub(crate) fn run_tool(mut cmd: Command, what: &str, limit: Duration) -> Result<Ran> {
    let mut log = tempfile::tempfile().context("a file for the tool's output")?;
    cmd.stdout(Stdio::from(log.try_clone()?))
        .stderr(Stdio::from(log.try_clone()?));
    hive_cli::procs::own_process_group(&mut cmd);
    let mut child = cmd.spawn().with_context(|| format!("starting {what}"))?;
    let group = child.id() as i32;
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                hive_cli::procs::kill_group(group);
                let _ = child.wait();
                break None;
            }
        }
    };
    let mut bytes = Vec::new();
    log.seek(SeekFrom::Start(0))?;
    log.read_to_end(&mut bytes)?;
    let output = String::from_utf8_lossy(&bytes).to_string();
    match status {
        Some(status) => Ok(Ran {
            ok: status.success(),
            output,
        }),
        None => bail!(
            "{what} did not finish within {} seconds and was stopped\n{}",
            limit.as_secs(),
            last_lines(&output)
        ),
    }
}

/// The end of a tool's output: what a failure carries.
fn last_lines(output: &str) -> String {
    const LINES: usize = 30;
    const CHARS: usize = 4000;
    let lines: Vec<&str> = output.lines().collect();
    let tail = lines[lines.len().saturating_sub(LINES)..].join("\n");
    let skip = tail.chars().count().saturating_sub(CHARS);
    tail.chars().skip(skip).collect()
}

/// Builds the helper from the sources in this binary and assembles
/// `<into>/Hive Computer Use.app`, signed. The steps of `helper/build.sh`,
/// one for one. Returns the app's path.
pub fn build(into: &Path) -> Result<PathBuf> {
    if !supported() {
        bail!(NEEDS_MACOS);
    }
    if toolchain().is_none() {
        bail!(NO_TOOLCHAIN);
    }
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => bail!("the helper is not built for a {other} machine"),
    };

    // The sources go into an empty folder and are compiled from inside it
    // with relative names, so no path of this machine ends up in the program.
    let work = tempfile::Builder::new()
        .prefix("hive-computer-build.")
        .tempdir()
        .context("a folder to build the helper in")?;
    for (name, text) in SOURCES {
        fs::write(work.path().join(name), text)
            .with_context(|| format!("writing {name} into {}", work.path().display()))?;
    }
    let mut compile = tool(XCRUN);
    compile
        .current_dir(work.path())
        .args(["--sdk", "macosx", "swiftc", "-O", "-swift-version", "5"])
        .args(["-target", &format!("{arch}-apple-macos14.0")])
        .args(["-o", BINARY_NAME])
        .args(SOURCES.iter().map(|(name, _)| name));
    let ran = run_tool(compile, "the Swift compiler", COMPILE_LIMIT)?;
    if !ran.ok {
        bail!(
            "the Swift compiler could not build the helper\n{}",
            last_lines(&ran.output)
        );
    }

    let app = into.join(APP_NAME);
    if fs::symlink_metadata(&app).is_ok() {
        remove_path(&app)?;
    }
    let macos = app.join("Contents").join("MacOS");
    fs::create_dir_all(&macos).with_context(|| format!("creating {}", macos.display()))?;
    let resources = app.join("Contents").join("Resources");
    fs::create_dir_all(&resources).with_context(|| format!("creating {}", resources.display()))?;
    fs::write(app.join("Contents").join("Info.plist"), INFO_PLIST)
        .with_context(|| format!("writing Info.plist into {}", app.display()))?;
    fs::copy(work.path().join(BINARY_NAME), macos.join(BINARY_NAME))
        .with_context(|| format!("copying the program into {}", macos.display()))?;
    // Hive's own icon, so System Settings and the console show the helper
    // as Hive's. It is part of what is signed.
    fs::write(resources.join(ICON_NAME), ICON)
        .with_context(|| format!("writing the icon into {}", resources.display()))?;

    // Ad hoc, with the default requirement (the code's own hash) and the
    // hardened runtime: a changed helper is another program to macOS and
    // holds no permission, and no library can be injected into this one.
    let mut sign = tool(CODESIGN);
    sign.args(["--force", "--sign", "-", "--options", "runtime"])
        .args(["--identifier", crate::desktop::HELPER_BUNDLE_ID])
        .arg(&app);
    let ran = run_tool(sign, "codesign", SIGN_LIMIT)?;
    if !ran.ok {
        bail!(
            "codesign could not sign the helper\n{}",
            last_lines(&ran.output)
        );
    }
    Ok(app)
}

/// A file, a link or a folder with everything in it; a link is removed,
/// never followed.
fn remove_path(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path).with_context(|| format!("reading {}", path.display()))?;
    if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
    .with_context(|| format!("removing {}", path.display()))
}

/// One setup at a time per Hive home. The lock is the file's, so it goes
/// when the holder ends, however it ends.
fn lock(paths: &Paths) -> Result<fs::File> {
    fs::create_dir_all(&paths.root)
        .with_context(|| format!("creating {}", paths.root.display()))?;
    let path = lock_file(paths);
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    if lock.try_lock_exclusive().is_err() {
        bail!(
            "another setup of the helper holds {} (a `hive computer setup` in a terminal, or the console); wait for it",
            path.display()
        );
    }
    Ok(lock)
}

const STAGING_PREFIX: &str = ".build-";

/// A folder beside the destination to build into, so the finished app moves
/// into place with a rename. What an interrupted setup left is cleared
/// first; the caller holds the lock.
fn staging(paths: &Paths) -> Result<tempfile::TempDir> {
    if let Ok(entries) = fs::read_dir(&paths.root) {
        for entry in entries.flatten() {
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with(STAGING_PREFIX)
            {
                let _ = remove_path(&entry.path());
            }
        }
    }
    tempfile::Builder::new()
        .prefix(STAGING_PREFIX)
        .tempdir_in(&paths.root)
        .with_context(|| format!("a folder to build in under {}", paths.root.display()))
}

/// Puts the app built in `staging` where the installed one is and records
/// what it is. The installed one is moved aside first and moved back when
/// the new one cannot take its place.
fn install(paths: &Paths, new_app: &Path, staging: &Path, compiler: &str) -> Result<()> {
    let aside = staging.join("replaced");
    let had = fs::symlink_metadata(&paths.app).is_ok();
    if had {
        fs::rename(&paths.app, &aside)
            .with_context(|| format!("moving {} aside", paths.app.display()))?;
    }
    if let Err(e) = fs::rename(new_app, &paths.app) {
        if had {
            let _ = fs::rename(&aside, &paths.app);
        }
        return Err(e).with_context(|| format!("installing {}", paths.app.display()));
    }
    record(paths, compiler)
}

/// Writes `built.json` for the app that is installed now.
fn record(paths: &Paths, compiler: &str) -> Result<()> {
    let built = Built {
        source: source_hash(),
        sha256: file_sha256(&paths.binary)?,
        built_at: hive_store::now(),
        toolchain: toolchain_version(compiler),
    };
    let mut text = serde_json::to_string_pretty(&built)?;
    text.push('\n');
    let partial = paths.root.join("built.json.part");
    fs::write(&partial, text).with_context(|| format!("writing {}", partial.display()))?;
    fs::rename(&partial, &paths.built).with_context(|| format!("writing {}", paths.built.display()))
}

/// Builds the helper and installs it under `home`. A failed build leaves
/// the installed helper as it was.
pub fn setup(home: &str) -> Result<Helper> {
    if !supported() {
        bail!(NEEDS_MACOS);
    }
    let paths = paths(home);
    let _lock = lock(&paths)?;
    let compiler = toolchain().ok_or_else(|| anyhow!(NO_TOOLCHAIN))?;
    let staging = staging(&paths)?;
    let app = build(staging.path())?;
    install(&paths, &app, staging.path(), &compiler)?;
    note_installed(home, &paths);
    Ok(inspect(home))
}

/// What this process learned by building the helper itself.
struct Known {
    /// The app it built last: a hash over every file in it.
    built: Option<String>,
    /// By home: the installed app that was compared and is another one.
    other: BTreeMap<String, String>,
}

static KNOWN: Mutex<Known> = Mutex::new(Known {
    built: None,
    other: BTreeMap::new(),
});

fn known() -> std::sync::MutexGuard<'static, Known> {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner())
}

/// One comparison at a time in this process, so that two sessions that
/// start together wait for one build.
static VERIFYING: Mutex<()> = Mutex::new(());

/// The app under `home` is still the one [`verified`] found to be another.
fn found_other(home: &str, paths: &Paths) -> bool {
    let Some(other) = known().other.get(home).cloned() else {
        return false;
    };
    tree_hash(&paths.app).is_some_and(|now| now == other)
}

/// This process just built and installed the app under `home`.
fn note_installed(home: &str, paths: &Paths) {
    let hash = tree_hash(&paths.app);
    let mut known = known();
    known.other.remove(home);
    if hash.is_some() {
        known.built = hash;
    }
}

fn tree_hash(root: &Path) -> Option<String> {
    let mut hash = Sha256::new();
    for (path, bytes) in tree(root)? {
        hash.update(path.to_string_lossy().as_bytes());
        hash.update([0u8]);
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(&bytes);
    }
    Some(hex::encode(hash.finalize()))
}

/// True when the helper installed under `home` is, file for file, what
/// this Hive builds, whatever the record beside it says. It only compares:
/// nothing under `home` is written, and a helper that is another one stays
/// where it is, reads `differs` from then on ([`inspect`]) and is not
/// started. Putting Hive's own there is the owner's Set up.
///
/// The first call in a process builds the helper in a temporary folder to
/// compare with (some fifteen seconds). Later calls compare the installed
/// app with that build, and build again only when the two differ, since a
/// new compiler builds another program from the same sources. An app this
/// process already compared and found to be another one, still there as it
/// was, is answered at once: building again cannot make it Hive's own, as
/// [`inspect`] already says. Called before a session, the console or
/// `hive computer` starts the helper.
pub fn verified(home: &str) -> Result<bool> {
    if !supported() {
        bail!(NEEDS_MACOS);
    }
    let _one = VERIFYING.lock().unwrap_or_else(|e| e.into_inner());
    let paths = paths(home);
    let Some(installed) = tree_hash(&paths.app) else {
        return Ok(false);
    };
    if known().built.as_deref() == Some(installed.as_str()) {
        known().other.remove(home);
        return Ok(true);
    }
    if known().other.get(home) == Some(&installed) {
        return Ok(false);
    }
    if toolchain().is_none() {
        bail!(NO_TOOLCHAIN);
    }
    let dir = tempfile::Builder::new()
        .prefix("hive-computer-compare-")
        .tempdir()
        .context("a folder to build the helper in, to compare")?;
    let app = build(dir.path())?;
    let built = tree_hash(&app)
        .ok_or_else(|| anyhow!("the helper that was just built cannot be read back"))?;
    let same = built == installed;
    let mut known = known();
    known.built = Some(built);
    if same {
        known.other.remove(home);
    } else {
        known.other.insert(home.to_string(), installed);
    }
    Ok(same)
}

/// Builds the helper again and makes sure what is installed is that, byte
/// for byte: the program, its plist, its signature, and nothing else in the
/// app. True when the installed helper was replaced (or there was none).
///
/// Called when the owner presses the button that makes the helper ask macOS
/// for a permission, so that what asks, and what the owner then switches
/// on, is what this Hive builds and not whatever sits in the folder.
pub fn ensure_current(home: &str) -> Result<bool> {
    if !supported() {
        bail!(NEEDS_MACOS);
    }
    let paths = paths(home);
    let _lock = lock(&paths)?;
    let compiler = toolchain().ok_or_else(|| anyhow!(NO_TOOLCHAIN))?;
    let staging = staging(&paths)?;
    let app = build(staging.path())?;
    if same_tree(&app, &paths.app) {
        if inspect_with(&paths, &source_hash(), || Some(compiler.clone())).state
            != HelperState::Ready
        {
            // The same program with a lost or stale record: the grants hold.
            record(&paths, &compiler)?;
        }
        note_installed(home, &paths);
        return Ok(false);
    }
    install(&paths, &app, staging.path(), &compiler)?;
    note_installed(home, &paths);
    Ok(true)
}

/// What a folder holds: every path under it, with a file's bytes and a
/// link's target. None when it cannot be read whole.
fn tree(root: &Path) -> Option<BTreeMap<PathBuf, Vec<u8>>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) -> Option<()> {
        for entry in fs::read_dir(dir).ok()? {
            let path = entry.ok()?.path();
            let rel = path.strip_prefix(root).ok()?.to_path_buf();
            let meta = fs::symlink_metadata(&path).ok()?;
            if meta.file_type().is_symlink() {
                let target = fs::read_link(&path).ok()?;
                out.insert(rel, format!("link:{}", target.display()).into_bytes());
            } else if meta.is_dir() {
                out.insert(rel, b"dir:".to_vec());
                walk(root, &path, out)?;
            } else {
                let mut bytes = b"file:".to_vec();
                bytes.extend(fs::read(&path).ok()?);
                out.insert(rel, bytes);
            }
        }
        Some(())
    }
    if !fs::symlink_metadata(root).ok()?.is_dir() {
        return None;
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out)?;
    Some(out)
}

/// Both are folders holding the same paths with the same bytes.
fn same_tree(a: &Path, b: &Path) -> bool {
    match (tree(a), tree(b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// Removes `<home>/computer`. True when something was there. The two
/// permissions stay listed in System Settings until the owner removes them
/// there.
pub fn remove(home: &str) -> Result<bool> {
    let paths = paths(home);
    if fs::symlink_metadata(&paths.root).is_err() {
        return Ok(false);
    }
    // Not while a setup is building into it. Only an existing lock is
    // looked at: nothing is created in a folder about to go.
    if let Ok(held) = fs::File::open(lock_file(&paths)) {
        if held.try_lock_exclusive().is_err() {
            bail!(
                "a setup of the helper is running ({}); wait for it, then remove",
                lock_file(&paths).display()
            );
        }
        // Closed before the folder goes: an open file cannot be removed on
        // every system.
        drop(held);
    }
    remove_path(&paths.root)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().display().to_string();
        (dir, home)
    }

    #[test]
    fn an_app_already_found_to_be_another_is_not_built_against_again() {
        if !supported() {
            return;
        }
        let (_dir, home) = home();
        let paths = paths(&home);
        install_fake(&paths, b"#!/bin/sh\necho planted\n", &source_hash());
        let installed = tree_hash(&paths.app).unwrap();
        // What `verified` remembers after one build found this app another.
        known().other.insert(home.clone(), installed);
        let before = std::time::Instant::now();
        assert!(!verified(&home).unwrap());
        assert!(
            before.elapsed() < Duration::from_secs(3),
            "the helper was built again to compare an app already found another ({:?})",
            before.elapsed()
        );
        assert_eq!(inspect(&home).state, HelperState::Differs);
        // Once the app there changes, it is compared again: not answered
        // from what was learned about the one before.
        fs::write(&paths.binary, b"#!/bin/sh\necho changed\n").unwrap();
        assert!(!found_other(&home, &paths));
        known().other.remove(&home);
    }

    /// An app folder with `program` as its binary and a `built.json` that
    /// names `source` and the program's own hash.
    fn install_fake(paths: &Paths, program: &[u8], source: &str) {
        fs::create_dir_all(paths.binary.parent().unwrap()).unwrap();
        fs::write(&paths.binary, program).unwrap();
        let built = Built {
            source: source.to_string(),
            sha256: hex::encode(Sha256::digest(program)),
            built_at: "2026-11-30T10:00:00Z".into(),
            toolchain: "test".into(),
        };
        fs::write(&paths.built, serde_json::to_string(&built).unwrap()).unwrap();
    }

    #[test]
    fn paths_are_under_the_homes_computer_folder() {
        let p = paths("/h");
        assert_eq!(p.root, Path::new("/h/computer"));
        assert_eq!(p.app, Path::new("/h/computer/Hive Computer Use.app"));
        assert_eq!(
            p.binary,
            Path::new("/h/computer/Hive Computer Use.app/Contents/MacOS/hive-computer-use")
        );
        assert_eq!(p.built, Path::new("/h/computer/built.json"));
    }

    #[test]
    fn the_sources_are_in_the_binary_sorted_by_name() {
        assert!(!SOURCES.is_empty());
        let names: Vec<&str> = SOURCES.iter().map(|(name, _)| *name).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(names, sorted, "bytewise, as LC_ALL=C ls gives them");
        assert!(names.iter().all(|n| n.ends_with(".swift")), "{names:?}");
        assert!(names.contains(&"NeverAllowed.swift"), "{names:?}");
        assert!(SOURCES.iter().all(|(_, text)| !text.is_empty()));
        assert!(
            INFO_PLIST.contains(crate::desktop::HELPER_BUNDLE_ID),
            "the plist names the bundle id the grants go to"
        );
        assert!(INFO_PLIST.contains(BINARY_NAME));
    }

    #[test]
    fn the_helper_carries_hives_icon_under_the_name_its_plist_gives() {
        assert!(ICON.starts_with(b"icns"), "an icon file");
        // The length the file states is the length it has: it is whole.
        let stated = u32::from_be_bytes([ICON[4], ICON[5], ICON[6], ICON[7]]) as usize;
        assert_eq!(stated, ICON.len());
        let stem = ICON_NAME.strip_suffix(".icns").expect("an .icns name");
        assert!(
            INFO_PLIST.contains(&format!(
                "<key>CFBundleIconFile</key>\n\t<string>{stem}</string>"
            )),
            "the plist names the icon, so macOS shows it: {INFO_PLIST}"
        );
        // Read the way the console reads any app on this Mac: the bundle's
        // plist names an icon file that is there and holds a picture.
        let dir = tempfile::tempdir().unwrap();
        let contents = dir.path().join(APP_NAME).join("Contents");
        fs::create_dir_all(contents.join("Resources")).unwrap();
        fs::write(contents.join("Info.plist"), INFO_PLIST).unwrap();
        fs::write(contents.join("Resources").join(ICON_NAME), ICON).unwrap();
        let apps = crate::installed::installed_in(&[dir.path().to_path_buf()]);
        assert_eq!(apps.len(), 1, "{apps:?}");
        assert_eq!(apps[0].id, crate::desktop::HELPER_BUNDLE_ID);
        assert!(apps[0].has_icon(), "the icon holds no picture to show");
        let png = crate::installed::icon_png(&apps[0]).expect("the helper's picture");
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
    }

    #[test]
    fn the_source_hash_follows_every_source_and_the_plist() {
        let hash = source_hash();
        assert_eq!(hash.len(), 64);
        assert_eq!(hash, source_hash(), "the same sources, the same hash");
        assert_eq!(hash, hash_sources(SOURCES, INFO_PLIST, ICON));

        let mut changed: Vec<(&str, &str)> = SOURCES.to_vec();
        let text = format!("{}\n// one more line\n", changed[0].1);
        changed[0].1 = &text;
        assert_ne!(
            hash_sources(&changed, INFO_PLIST, ICON),
            hash,
            "a changed text"
        );

        let mut renamed: Vec<(&str, &str)> = SOURCES.to_vec();
        renamed[0].0 = "Other.swift";
        assert_ne!(
            hash_sources(&renamed, INFO_PLIST, ICON),
            hash,
            "a changed name"
        );

        let plist = INFO_PLIST.replace("14.0", "15.0");
        assert_ne!(hash_sources(SOURCES, &plist, ICON), hash, "a changed plist");

        // The icon is signed with the rest, so another icon is another helper.
        let mut icon = ICON.to_vec();
        *icon.last_mut().unwrap() ^= 1;
        assert_ne!(
            hash_sources(SOURCES, INFO_PLIST, &icon),
            hash,
            "a changed icon"
        );

        // Where one text ends and the next begins is part of the hash.
        assert_ne!(
            hash_sources(&[("a", "bc")], "", b""),
            hash_sources(&[("ab", "c")], "", b"")
        );
        assert_ne!(
            hash_sources(&[("a", "b")], "c", b""),
            hash_sources(&[("a", "b"), ("c", "")], "", b"")
        );
    }

    #[test]
    fn inspect_names_each_state() {
        let (_dir, home) = home();
        let p = paths(&home);
        let compiler = || Some("/usr/bin/swiftc".to_string());

        // Nothing there: missing, or no way to build it either.
        let h = inspect_with(&p, "abc", compiler);
        assert_eq!(h.state, HelperState::Missing);
        assert_eq!(h.path, p.app.display().to_string());
        let h = inspect_with(&p, "abc", || None);
        assert_eq!(h.state, HelperState::NoToolchain);
        assert!(h.detail.contains("xcode-select --install"), "{}", h.detail);

        // An app with a record that matches.
        install_fake(&p, b"program", "abc");
        let h = inspect_with(&p, "abc", || {
            panic!("an installed helper asks for no compiler")
        });
        assert_eq!(h.state, HelperState::Ready);
        assert_eq!(h.detail, "");

        // Built from other sources.
        let h = inspect_with(&p, "abd", compiler);
        assert_eq!(h.state, HelperState::Differs);
        assert!(h.detail.contains("other sources"), "{}", h.detail);

        // A changed program.
        fs::write(&p.binary, b"another program").unwrap();
        let h = inspect_with(&p, "abc", compiler);
        assert_eq!(h.state, HelperState::Differs);
        assert!(
            h.detail.contains("not the one that was built"),
            "{}",
            h.detail
        );

        // No record, or one that cannot be read.
        install_fake(&p, b"program", "abc");
        fs::write(&p.built, b"{not json").unwrap();
        assert_eq!(
            inspect_with(&p, "abc", compiler).state,
            HelperState::Differs
        );
        fs::remove_file(&p.built).unwrap();
        let h = inspect_with(&p, "abc", compiler);
        assert_eq!(h.state, HelperState::Differs);
        assert!(h.detail.contains("no readable record"), "{}", h.detail);
    }

    #[test]
    fn inspect_on_an_empty_home_builds_and_installs_nothing() {
        let (dir, home) = home();
        let h = inspect(&home);
        if supported() {
            assert!(
                matches!(h.state, HelperState::Missing | HelperState::NoToolchain),
                "{h:?}"
            );
        } else {
            assert_eq!(h.state, HelperState::Failed);
            assert_eq!(h.detail, "computer use needs macOS");
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_helper_is_written_as_the_console_reads_it() {
        let h = Helper {
            state: HelperState::NoToolchain,
            detail: "why".into(),
            path: "/h/computer/Hive Computer Use.app".into(),
        };
        assert_eq!(
            serde_json::to_value(&h).unwrap(),
            serde_json::json!({
                "state": "no_toolchain",
                "detail": "why",
                "path": "/h/computer/Hive Computer Use.app"
            })
        );
        for state in [
            HelperState::Missing,
            HelperState::Ready,
            HelperState::Differs,
            HelperState::NoToolchain,
            HelperState::Failed,
        ] {
            assert_eq!(
                serde_json::to_value(state).unwrap(),
                serde_json::json!(state.as_str())
            );
        }
        assert_eq!(HelperState::Missing.as_str(), "missing");
        assert_eq!(HelperState::Ready.as_str(), "ready");
        assert_eq!(HelperState::Differs.as_str(), "differs");
        assert_eq!(HelperState::Failed.as_str(), "failed");
    }

    /// The `("a", "b"),` lines of the Swift array `name`.
    fn swift_pairs(source: &str, name: &str) -> Vec<(String, String)> {
        let mut lines = source
            .lines()
            .skip_while(|l| !(l.starts_with("let ") && l.contains(name)))
            .skip(1);
        let mut out = Vec::new();
        for line in &mut lines {
            let line = line.trim();
            if line == "]" {
                return out;
            }
            let inner = line
                .strip_prefix("(\"")
                .and_then(|l| l.strip_suffix("\"),"))
                .unwrap_or_else(|| {
                    panic!("{name}: one (\"id\", \"name\"), per line, got {line:?}")
                });
            let (id, title) = inner
                .split_once("\", \"")
                .unwrap_or_else(|| panic!("{name}: a pair, got {line:?}"));
            out.push((id.to_string(), title.to_string()));
        }
        panic!("{name}: no closing ] in NeverAllowed.swift");
    }

    #[test]
    fn the_never_allowed_apps_are_the_same_in_swift_and_rust() {
        let (_, swift) = SOURCES
            .iter()
            .find(|(name, _)| *name == "NeverAllowed.swift")
            .expect("NeverAllowed.swift is one of the helper's sources");
        let own = |list: &[(&str, &str)]| -> Vec<(String, String)> {
            list.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        let apps = swift_pairs(swift, "neverAllowedApps");
        assert!(!apps.is_empty());
        assert_eq!(apps, own(hive_store::NEVER_ALLOWED_APPS));
        let prefixes = swift_pairs(swift, "neverAllowedPrefixes");
        assert!(!prefixes.is_empty());
        assert_eq!(prefixes, own(hive_store::NEVER_ALLOWED_PREFIXES));
    }

    #[test]
    fn remove_takes_the_folder_and_says_whether_it_was_there() {
        let (_dir, home) = home();
        assert!(!remove(&home).unwrap(), "nothing there");
        let p = paths(&home);
        install_fake(&p, b"program", "abc");
        assert!(remove(&home).unwrap());
        assert!(!p.root.exists());
        assert!(!remove(&home).unwrap());
    }

    #[test]
    fn remove_waits_for_a_setup_that_is_building() {
        let (_dir, home) = home();
        let p = paths(&home);
        let held = lock(&p).unwrap();
        let err = remove(&home).unwrap_err().to_string();
        assert!(err.contains("a setup of the helper is running"), "{err}");
        assert!(p.root.exists());
        // A second setup is refused the same way, before it builds.
        let err = lock(&p).unwrap_err().to_string();
        assert!(err.contains("another setup of the helper holds"), "{err}");
        drop(held);
        assert!(remove(&home).unwrap());
    }

    #[test]
    fn two_folders_are_the_same_only_file_for_file() {
        let (dir, _) = home();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        for root in [&a, &b] {
            fs::create_dir_all(root.join("Contents/MacOS")).unwrap();
            fs::write(root.join("Contents/Info.plist"), "plist").unwrap();
            fs::write(root.join("Contents/MacOS/x"), "program").unwrap();
        }
        assert!(same_tree(&a, &b));
        fs::write(b.join("Contents/MacOS/x"), "progrum").unwrap();
        assert!(!same_tree(&a, &b), "a changed byte");
        fs::write(b.join("Contents/MacOS/x"), "program").unwrap();
        fs::write(b.join("Contents/extra"), "").unwrap();
        assert!(!same_tree(&a, &b), "one file more");
        assert!(!same_tree(&a, &dir.path().join("none")), "nothing there");
        assert!(!same_tree(&dir.path().join("none"), &a));
    }

    #[test]
    fn staging_clears_what_an_interrupted_setup_left() {
        let (_dir, home) = home();
        let p = paths(&home);
        let _lock = lock(&p).unwrap();
        fs::create_dir_all(p.root.join(".build-old").join("x")).unwrap();
        install_fake(&p, b"program", "abc");
        let s = staging(&p).unwrap();
        assert!(!p.root.join(".build-old").exists());
        assert!(s.path().starts_with(&p.root));
        assert!(p.binary.is_file(), "the installed helper is left alone");

        // Installing replaces the app and moves nothing else.
        let new_app = s.path().join(APP_NAME);
        fs::create_dir_all(new_app.join("Contents/MacOS")).unwrap();
        fs::write(new_app.join("Contents/MacOS").join(BINARY_NAME), b"new").unwrap();
        let aside = s.path().join("replaced");
        fs::rename(&p.app, &aside).unwrap();
        fs::rename(&new_app, &p.app).unwrap();
        assert_eq!(fs::read(&p.binary).unwrap(), b"new");
        assert_eq!(
            fs::read(aside.join("Contents/MacOS").join(BINARY_NAME)).unwrap(),
            b"program"
        );
    }

    #[test]
    fn a_failure_carries_the_end_of_the_tools_output() {
        let many: String = (1..=100).map(|n| format!("line {n}\n")).collect();
        let tail = last_lines(&many);
        assert!(tail.ends_with("line 100"), "{tail}");
        assert!(tail.starts_with("line 71"), "{tail}");
        assert_eq!(last_lines("one\n"), "one");
        assert_eq!(last_lines(""), "");
        assert_eq!(last_lines(&"x".repeat(10_000)).chars().count(), 4000);
    }

    #[test]
    fn the_compiler_is_found_without_asking_to_install_one() {
        // xcode-select -p and xcrun --find only: neither builds anything,
        // and xcrun runs only where a developer folder with a compiler is.
        match toolchain() {
            Some(path) => {
                assert!(supported());
                assert!(Path::new(&path).is_file(), "{path}");
                assert!(path.ends_with("swiftc"), "{path}");
            }
            None => println!("no Swift compiler on this machine"),
        }
    }

    #[test]
    fn off_macos_nothing_is_built() {
        if supported() {
            return;
        }
        let (_dir, home) = home();
        for err in [
            build(Path::new(&home)).unwrap_err(),
            setup(&home).unwrap_err(),
            ensure_current(&home).unwrap_err(),
        ] {
            assert_eq!(err.to_string(), "computer use needs macOS");
        }
        assert_eq!(toolchain(), None);
    }
}
