//! Best-effort signal between the hub and the daemon sharing a Hive home.
//! An empty file, never audio, text or a stream id. No database write per chunk.

use std::fs::{File, TryLockError};
use std::path::Path;
use std::time::{Duration, SystemTime};

const MARK: &str = ".voice-activity.lock";
// The browser normally sends a part every 750 ms. Bridge a few missed beats,
// not the lifetime of the loaded model (or of a disconnected browser).
const GRACE: Duration = Duration::from_secs(3);

/// A shared lock for one transcription, including a slow first model load.
/// Overlapping requests can all hold it. The OS releases it on process exit.
pub struct Transcribing(File);

pub fn begin(home: &Path) -> Option<Transcribing> {
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.join(MARK))
        .ok()?;
    // Never stall recognition on a daemon probe or an unsupported lock.
    if file.try_lock_shared().is_err() {
        // A simultaneous daemon probe can hold the lock very briefly.
        let _ = file.set_modified(SystemTime::now());
        let _ = file.try_lock_shared();
    }
    Some(Transcribing(file))
}

impl Drop for Transcribing {
    fn drop(&mut self) {
        // Refresh before unlocking: no gap between the lock and its grace.
        let _ = self.0.set_modified(SystemTime::now());
    }
}

/// A missing or inaccessible marker must not hold the machine. A future
/// timestamp (wall clock jumped backwards) must not keep it held either.
pub fn active(home: &Path) -> bool {
    let Ok(file) = File::open(home.join(MARK)) else {
        return false;
    };
    if matches!(file.try_lock(), Err(TryLockError::WouldBlock)) {
        return true;
    }
    file.metadata()
        .and_then(|m| m.modified())
        .is_ok_and(|at| at.elapsed().is_ok_and(|age| age < GRACE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_activity_covers_overlapping_requests_then_expires_without_a_final_chunk() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        assert!(!active(home));
        assert!(!home.join(MARK).exists());
        let first = begin(home).unwrap();
        let second = begin(home).unwrap();
        drop(first);
        // A slow call is active even if the last timestamp is long expired.
        second.0.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        assert!(active(home));
        drop(second);
        assert!(active(home));
        let file = File::options().write(true).open(home.join(MARK)).unwrap();
        assert_eq!(file.metadata().unwrap().len(), 0);
        file.set_modified(SystemTime::now() - GRACE - Duration::from_secs(1))
            .unwrap();
        assert!(!active(home));
        file.set_modified(SystemTime::now() + Duration::from_secs(3600))
            .unwrap();
        assert!(!active(home));
    }

    #[test]
    fn voice_activity_fails_open_when_the_home_is_unavailable() {
        let home = tempfile::tempdir().unwrap();
        let missing = home.path().join("missing");
        assert!(begin(&missing).is_none());
        assert!(!active(&missing));
    }
}
