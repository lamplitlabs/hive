//! `apps/macos/scripts/first-launch-check.sh` opens Hive.app on a Mac that
//! has no Hive and presses its one button, as the person at that Mac: it
//! installs Hive there for real, launchd services included, and removes it
//! again when it ends (docs/mac-app.md, "Building and checking"). That is
//! right on a runner nobody uses and wrong anywhere else, so the script does
//! nothing until it is told `--on-this-mac`. This test pins that gate: asked
//! without the flag, the script must refuse, say that nothing was changed
//! and end with status 2. It never passes the flag, so it installs nothing
//! on the machine the tests run on, whatever that machine has.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Output};

fn root() -> PathBuf {
    // Read when the test runs: a binary served from a shared target dir
    // carries another checkout's compiled-in path (hive_testutil::manifest_dir).
    hive_testutil::manifest_dir(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn check(args: &[&str]) -> Output {
    Command::new("sh")
        .arg(root().join("apps/macos/scripts/first-launch-check.sh"))
        .args(args)
        .current_dir(root())
        .output()
        .expect("run apps/macos/scripts/first-launch-check.sh")
}

#[test]
fn the_first_launch_check_installs_nothing_unless_told_to() {
    // The app is named and the flag is not: on a Mac this is the refusal for
    // want of the flag, elsewhere the one that says this is no Mac.
    for args in [
        &["--app", "apps/macos/build/Hive.app"][..],
        &["--dmg", "apps/macos/build/Hive.dmg"][..],
    ] {
        let out = check(args);
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            out.status.code(),
            Some(2),
            "first-launch-check.sh {args:?} did not refuse:\n{said}"
        );
        assert!(
            said.contains("Nothing was changed."),
            "first-launch-check.sh {args:?} refused without saying that nothing was changed:\n{said}"
        );
    }
}

#[test]
fn the_first_launch_check_names_its_flags_when_given_none() {
    let out = check(&[]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(2),
        "first-launch-check.sh with no argument:\n{said}"
    );
    assert!(
        said.contains("Nothing was changed.") || said.contains("--on-this-mac"),
        "first-launch-check.sh with no argument said neither what it needs nor that nothing changed:\n{said}"
    );
}
