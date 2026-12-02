//! `.hive/automations/release-current.sh` is the check that watches Hive's
//! own releases: the latest release's files, the Homebrew tap's two
//! formulae, and whether main moved past the latest release tag without a
//! release being cut. A wrong verdict there either asks the owner about a
//! release that is fine, or says nothing while `brew install` hands out an
//! old Hive, so the script's test runs here with the rest of the check. It
//! reads made-up releases and taps from folders through a stand-in for
//! curl: nothing leaves the machine.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    // Read when the test runs: a binary served from a shared target dir
    // carries another checkout's compiled-in path (hive_testutil::manifest_dir).
    hive_testutil::manifest_dir(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

#[test]
fn the_release_check_is_red_for_what_it_read_wrong_and_asks_the_owner_once() {
    let mut cmd = Command::new("sh");
    cmd.arg(root().join("scripts/tests/release-current-test.sh"))
        .current_dir(root());
    // The script reads these when a person sets them; the test's cases
    // name their own.
    for name in [
        "HIVE_RELEASE_BASE",
        "HIVE_TAP_BASE",
        "RELEASE_REPOSITORY",
        "RELEASE_REMOTE",
        "RELEASE_ANY_REMOTE",
        "RELEASE_STALE_HOURS",
        "RELEASE_GRACE_HOURS",
        "RELEASE_NOW",
        "RELEASE_RETRY_SECONDS",
    ] {
        cmd.env_remove(name);
    }
    let out = cmd
        .output()
        .expect("run scripts/tests/release-current-test.sh");
    assert!(
        out.status.success(),
        "scripts/tests/release-current-test.sh failed:\n\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
