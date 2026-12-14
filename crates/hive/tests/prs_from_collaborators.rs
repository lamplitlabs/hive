//! `.hive/automations/prs-from-collaborators.sh` is the daily check that
//! keeps the owner's GitHub repositories taking pull requests from
//! collaborators only: it sets `pull_request_creation_policy` where a
//! repository that is not archived is still `all`. It changes settings on
//! GitHub by itself, so a wrong step there either touches a repository it
//! should leave alone or leaves a new one open to anyone; the script's
//! test runs here with the rest of the check. It talks to a stand-in for
//! gh: nothing leaves the machine.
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
fn the_check_sets_an_open_repository_and_leaves_an_archived_one_alone() {
    let out = Command::new("sh")
        .arg(root().join("scripts/tests/prs-from-collaborators-test.sh"))
        .current_dir(root())
        // The script reads these when a person sets them; the test's cases
        // name their own.
        .env_remove("PRS_ACCOUNTS")
        .env_remove("PRS_GH")
        .output()
        .expect("run scripts/tests/prs-from-collaborators-test.sh");
    assert!(
        out.status.success(),
        "scripts/tests/prs-from-collaborators-test.sh failed:\n\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
