//! `apps/macos/scripts/notarize.sh` has Apple check the Mac app's disk image
//! and tells three endings apart: Apple accepted it, turned it down, or had
//! not answered when the wait ended. Only the last is cured by building the
//! same tag again later, and a release's job says which it was
//! (`.github/workflows/release.yml`, the step Build Hive.dmg). A script
//! that calls a slow answer a broken app, or a refused image a slow answer,
//! sends whoever reads a failed release looking in the wrong place. Its
//! test puts a stand-in for Apple's tools on the PATH and needs neither a
//! Mac nor Apple, so it runs here with the rest: a change that blurs the
//! three fails the project's check, not the next release Apple is slow for.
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
fn notarizing_says_whether_apple_refused_or_has_not_answered() {
    let out = Command::new("sh")
        .arg(root().join("scripts/tests/mac-notarize-test.sh"))
        .current_dir(root())
        .output()
        .expect("run scripts/tests/mac-notarize-test.sh");
    assert!(
        out.status.success(),
        "scripts/tests/mac-notarize-test.sh failed:\n\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
