//! What the hand's tests share.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A copy of the `hive-hand` this test was built with, in `dir`, for the
/// test to start. `CARGO_BIN_EXE_hive-hand` is `target/<profile>/hive-hand`,
/// the file every `cargo build -p hive-hand` links anew even when nothing
/// changed, and hive-runner's tests run that build in each of their
/// processes while `scripts/verify-check.sh` runs this test beside them. On
/// macOS a program started while its file is being replaced is killed with
/// SIGKILL before it runs, or hangs (TASK-241); a copy of our own is never
/// replaced. The moment between the build's remove and its link, when the
/// file does not exist, is waited out.
#[allow(dead_code)]
pub fn private_hand(dir: &Path) -> PathBuf {
    let bin = Path::new(env!("CARGO_BIN_EXE_hive-hand"));
    let deadline = Instant::now() + Duration::from_secs(30);
    let bytes = loop {
        match std::fs::read(bin) {
            Ok(bytes) => break bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => panic!("no hive-hand at {}: {e}", bin.display()),
        }
    };
    let copy = dir.join(bin.file_name().expect("a file name"));
    std::fs::write(&copy, bytes).expect("copy hive-hand");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o755))
            .expect("make the copy executable");
    }
    copy
}
