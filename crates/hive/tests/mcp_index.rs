//! `scripts/mcp-index.sh` is the nightly job that builds Hive's index of
//! the MCP registry and publishes it as two files of one prerelease
//! (`.github/workflows/mcp-index.yml`). Every Hive reads that release, so a
//! script that uploads a manifest before its data, deletes the data a Hive
//! still holds the manifest of, or publishes an index hive refused leaves
//! every search without a copy. Its test stands in for `gh` and `hive` and
//! needs no network, so it runs here with the rest: the order of the
//! uploads, the address Hive reads by default, and the two reasons the
//! release is never taken for a version of Hive are checked by the
//! project's check, not by the first night after a change.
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
fn the_nightly_index_job_publishes_data_before_its_manifest_and_nothing_hive_refused() {
    let out = Command::new("sh")
        .arg(root().join("scripts/tests/mcp-index-test.sh"))
        .current_dir(root())
        .output()
        .expect("run scripts/tests/mcp-index-test.sh");
    assert!(
        out.status.success(),
        "scripts/tests/mcp-index-test.sh failed:\n\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
