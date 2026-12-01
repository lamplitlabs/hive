//! `scripts/release-check.sh` says whether a published release is whole:
//! the eight archives and `Hive.dmg` are there, each is listed once in
//! `SHA256SUMS`, and each is the file its checksum was taken of. The
//! release workflow runs it on what it is about to publish and again on
//! what it published, so a script that passes a broken release, or that no
//! longer asks for the names the workflow publishes, lets a broken release
//! out. Its test makes up releases in a folder and needs no network, so it
//! runs here with the rest: a renamed file or a check that stopped
//! checking fails the project's check, not the first release after it.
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
fn the_release_check_names_what_a_release_lacks() {
    let out = Command::new("sh")
        .arg(root().join("scripts/tests/release-check-test.sh"))
        .current_dir(root())
        .output()
        .expect("run scripts/tests/release-check-test.sh");
    assert!(
        out.status.success(),
        "scripts/tests/release-check-test.sh failed:\n\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
