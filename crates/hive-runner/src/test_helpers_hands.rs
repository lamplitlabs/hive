use base64::Engine;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[allow(dead_code)]
pub(crate) fn base64_std(s: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}

#[derive(Clone, Default)]
pub(crate) struct CaptureWriter {
    buf: Arc<Mutex<Vec<u8>>>,
}

impl CaptureWriter {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn boxed(&self) -> Box<dyn Write + Send> {
        Box::new(self.clone())
    }

    pub(crate) fn take(&self) -> String {
        let mut buf = self.buf.lock().unwrap();
        let out = String::from_utf8_lossy(&buf).to_string();
        buf.clear();
        out
    }
}

impl Write for CaptureWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn hands_exit_code(err: anyhow::Error) -> i32 {
    err.downcast_ref::<crate::hands::HandsExit>()
        .map(|e| e.code)
        .unwrap_or(1)
}

pub(crate) fn hands_helper_process() {
    if std::env::var("HIVE_TEST_HANDS").as_deref() != Ok("1") {
        return;
    }
    // The harness runs this entry like any other test (and a test that set HIVE_TEST_HANDS in-process may
    // have run before it); the bridge is only for a child the parent spawned the way sshd would, with the
    // hands command line in SSH_ORIGINAL_COMMAND.
    if std::env::var("SSH_ORIGINAL_COMMAND")
        .unwrap_or_default()
        .is_empty()
    {
        return;
    }
    crate::daemon_load::install_test_hardware();
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let mut h = crate::hands::new_hands(
        Box::new(std::io::stdin()),
        Box::new(std::io::stdout()),
        Box::new(std::io::stderr()),
    );
    // The same mapping as `cmd_hands`, read off the error the way
    // crates/hive/src/lib.rs::report does, so this process exits with what
    // the installed binary exits with.
    let res = h.hands_main(&args);
    let code = match crate::hands::hands_outcome(res, &mut h.stderr) {
        Ok(()) => 0,
        Err(e) => e
            .downcast_ref::<hive_cli::Error>()
            .map(|ce| ce.exit_code())
            .unwrap_or(1),
    };
    std::process::exit(code);
}

pub(crate) struct RunSshGuard {
    old: Option<crate::executor::SshRunner>,
}

impl RunSshGuard {
    /// Restores `old` (from [`crate::executor::set_run_ssh`]) when dropped.
    pub(crate) fn new(old: crate::executor::SshRunner) -> Self {
        Self { old: Some(old) }
    }
}

impl Drop for RunSshGuard {
    fn drop(&mut self) {
        if let Some(old) = self.old.take() {
            crate::executor::restore_run_ssh(old);
        }
    }
}

pub(crate) fn install_run_ssh<F>(f: F) -> RunSshGuard
where
    F: Fn(
            &hive_bus::CancellationToken,
            &[String],
            &[u8],
            Duration,
        ) -> anyhow::Result<(i32, String, String)>
        + Send
        + Sync
        + 'static,
{
    RunSshGuard {
        old: Some(crate::executor::set_run_ssh(f)),
    }
}

pub(crate) const TEST_EXECUTOR_TOKEN: &str = "github_pat_11ATESTTOKEN0000000000_TESTTESTTESTTESTTESTTESTTESTTESTTESTTESTTESTTESTTESTTESTTEST";

pub(crate) fn write_executor_token(s: &hive_store::Store) -> String {
    let path = crate::token::executor_token_path(s);
    std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
    std::fs::write(&path, format!("{TEST_EXECUTOR_TOKEN}\n")).unwrap();
    path
}

pub(crate) const TEST_CONSTITUTION: &str = "# Constitution\n\n## Hard stops\n\nNever cross a hard stop.\n\n## Vote rules\n\n| Rule | Value |\n| --- | --- |\n| Votes per identity per suggestion | 1 (the latest wins) |\n| Amendment quorum | 1 distinct voter |\n| Amendment supermajority | 2/3 of counted votes |\n| Not amendable by vote | Hard stops, Kill switch, Amendments, frontmatter |\n\n## Amendments\n\nPer docs/workflows/amend.md.\n";

pub(crate) const TEST_AMENDMENT: &str = "## Current text\n\n```\n| Votes per identity per suggestion | 1 (the latest wins) |\n```\n\n## Proposed text\n\n```\n| Votes per identity per suggestion | 1 (the latest wins; a fleet is one voter) |\n```\n\n## Why\n\nFleets voted twice.\n";

pub(crate) fn passed_amendment(s: &hive_store::Store) -> String {
    let am = open_amendment(s, "2026-09-02T08:00:00Z");
    let hash = crate::board::post_row(&s.conn().unwrap(), am.clone()).str("text_hash");
    crate::board::create_post(
        s,
        "2026-09-03T08:00:00Z".into(),
        crate::board::PostOpts {
            kind: "vote".into(),
            project: "proj".into(),
            area: "governance".into(),
            thread: "fleet-votes".into(),
            summary: "up".into(),
            body: "up\n\nRead: a fleet counts once; quorum untouched.".into(),
            agent: crate::board::actor_agent(s, "voter".into()),
            session: "s-voter".into(),
            on: am.clone(),
            vote: "up".into(),
            text_hash: hash,
            ..Default::default()
        },
    )
    .unwrap();
    am
}

/// A constitution record for `proj` (amendment quorum 1), two worker agents
/// `prop` and `voter`, and an open amendment by `prop` posted at `date` with
/// no vote yet: `needs votes` until `voter` casts an informed one.
pub(crate) fn open_amendment(s: &hive_store::Store, date: &str) -> String {
    let rec = hive_store::Record {
        id: "EVO-constitution-proj".into(),
        project: "proj".into(),
        kind: "evolution".into(),
        slug: "constitution".into(),
        title: "Constitution".into(),
        status: "active".into(),
        date: "2026-09-01".into(),
        path: "docs/evolution/constitution.md".into(),
        ..Default::default()
    };
    let front = std::collections::BTreeMap::from([
        ("loop".to_string(), serde_json::json!("off")),
        ("limits".to_string(), serde_json::json!("none")),
    ]);
    s.put_record(
        rec,
        front,
        TEST_CONSTITUTION,
        crate::util::HUMAN_AGENT,
        "proj",
    )
    .unwrap();
    for a in ["prop", "voter"] {
        crate::board::join_agent(
            s,
            a.into(),
            "r".into(),
            "m".into(),
            format!("s-{a}"),
            String::new(),
            "worker".into(),
            String::new(),
        )
        .unwrap();
    }
    let am = crate::board::create_post(
        s,
        date.into(),
        crate::board::PostOpts {
            kind: "amendment".into(),
            project: "proj".into(),
            area: "governance".into(),
            thread: "fleet-votes".into(),
            summary: "Count a fleet as one voter".into(),
            body: TEST_AMENDMENT.into(),
            agent: crate::board::actor_agent(s, "prop".into()),
            session: "s-prop".into(),
            ..Default::default()
        },
    )
    .unwrap();
    am.str("id")
}

#[cfg(test)]
#[test]
fn hands_helper_process_entry() {
    let _serial = crate::test_helpers::serial();
    hands_helper_process();
}

/// The `hive-hand` binary of this build (ADR-070), next to the test binary
/// under the target directory: `cargo test --workspace` builds it with its
/// own crate's tests. A `cargo test -p hive-runner` alone does not, so the
/// helper builds it then, into the same target directory.
///
/// What it returns is a private copy ([`unreplaced_copy`]), never
/// `target/<profile>/hive-hand` itself: every test process runs that
/// `cargo build` once, and even a build with nothing to do links the
/// uplifted file anew (remove, then link from `deps/`). On macOS a program
/// started while its file is being replaced is killed by the kernel with
/// SIGKILL before it runs a line, or hangs; under `scripts/verify-check.sh`
/// the hive-runner chunks start in parallel, so one chunk's build replaced
/// the file while another chunk's hand ran its key check, which then ended
/// with exit 137 and no output (TASK-241).
pub(crate) fn hive_hand_binary() -> std::path::PathBuf {
    let exe = std::env::current_exe().expect("current exe");
    // target/<profile>/deps/<test binary> -> target/<profile>/hive-hand
    let profile_dir = exe
        .parent()
        .and_then(std::path::Path::parent)
        .expect("test binary under target/<profile>/deps")
        .to_path_buf();
    let hand = profile_dir.join(format!("hive-hand{}", std::env::consts::EXE_SUFFIX));
    // Built once per test process, never taken as found: a target dir shared
    // between trees (the verify's) can hold a hive-hand from another tree
    // that lacks this one's verbs. A fresh binary makes it a no-op.
    static BUILT: std::sync::Once = std::sync::Once::new();
    BUILT.call_once(|| {
        let target_dir = profile_dir
            .parent()
            .expect("target directory")
            .to_path_buf();
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let status = std::process::Command::new(cargo)
            .args(["build", "-q", "-p", "hive-hand"])
            .env("CARGO_TARGET_DIR", &target_dir)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .status()
            .expect("cargo build -p hive-hand");
        assert!(status.success(), "cargo build -p hive-hand failed");
    });
    static COPY: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    COPY.get_or_init(|| unreplaced_copy(&hand)).clone()
}

/// A copy of the program at `bin` that no build ever replaces, beside it in
/// `hive-hand-copies/` and named by its content, so an unchanged build
/// shares one copy and a changed one gets a new name. The copy is written
/// under a temporary name and put in place with a hard link, which fails
/// rather than replaces when another process put the same bytes there
/// first: a path once handed out is never unlinked under a running program.
/// The source is read once from one open file, so a build re-linking `bin`
/// meanwhile cannot mix two versions; the moment between its remove and its
/// link, when `bin` does not exist, is waited out.
pub(crate) fn unreplaced_copy(bin: &std::path::Path) -> std::path::PathBuf {
    use std::hash::{Hash, Hasher};
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let bytes = loop {
        match std::fs::read(bin) {
            Ok(bytes) => break bytes,
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => panic!("no program at {}: {e}", bin.display()),
        }
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    let name = bin
        .file_name()
        .expect("a program file name")
        .to_string_lossy()
        .into_owned();
    let dir = bin
        .parent()
        .expect("a program directory")
        .join("hive-hand-copies")
        .join(format!("{:016x}-{}", hasher.finish(), bytes.len()));
    let copy = dir.join(&name);
    if copy.is_file() {
        // In use today: the pruning below leaves it alone.
        let _ =
            std::fs::File::open(&copy).and_then(|f| f.set_modified(std::time::SystemTime::now()));
        return copy;
    }
    prune_copies(dir.parent().expect("the copies directory"), &name);
    std::fs::create_dir_all(&dir).expect("create the copies directory");
    let temp = dir.join(format!(".{name}.{}", std::process::id()));
    std::fs::write(&temp, &bytes).expect("write the program's copy");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755))
            .expect("make the copy executable");
    }
    let linked = std::fs::hard_link(&temp, &copy);
    let _ = std::fs::remove_file(&temp);
    match linked {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => panic!("put the copy at {}: {e}", copy.display()),
    }
    copy
}

/// Removes the copies no test has asked for in a day, so a target shared by
/// many trees does not gather one per build for ever. Only a copy idle that
/// long goes: removing a file a program runs from is harmless, starting one
/// from a path just removed is not.
fn prune_copies(copies: &std::path::Path, name: &str) {
    let Ok(entries) = std::fs::read_dir(copies) else {
        return;
    };
    let day = Duration::from_secs(24 * 60 * 60);
    for entry in entries.flatten() {
        let idle = std::fs::metadata(entry.path().join(name))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|idle| idle > day);
        if idle {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// TASK-241: the hand a test drives is not the file the next
/// `cargo build -p hive-hand` of a parallel test process links anew. Before
/// the fix the helper handed out `target/<profile>/hive-hand`, and the build
/// below gave that path a new file, the moment macOS kills a program being
/// started from it.
#[cfg(all(test, unix))]
#[test]
fn the_hand_a_test_drives_is_not_replaced_by_a_build_beside_it() {
    use std::os::unix::fs::MetadataExt;
    let hand = hive_hand_binary();
    let before = std::fs::metadata(&hand).expect("the hand").ino();
    let exe = std::env::current_exe().expect("current exe");
    let profile_dir = exe.parent().and_then(std::path::Path::parent).unwrap();
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    // What another test process does when it starts.
    let status = std::process::Command::new(cargo)
        .args(["build", "-q", "-p", "hive-hand"])
        .env("CARGO_TARGET_DIR", profile_dir.parent().unwrap())
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .status()
        .expect("cargo build -p hive-hand");
    assert!(status.success(), "cargo build -p hive-hand failed");
    let after = std::fs::metadata(&hand)
        .expect("the hand after the build")
        .ino();
    assert_eq!(
        before,
        after,
        "{} was replaced by a build while tests may be starting it",
        hand.display()
    );
    let out = std::process::Command::new(&hand)
        .arg("--version")
        .output()
        .expect("run the hand");
    assert!(out.status.success(), "{out:?}");
}
