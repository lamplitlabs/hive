#![allow(dead_code)]

use anyhow::Result;
use std::time::{Duration, Instant};

pub(crate) use crate::util::Querier;

pub(crate) struct ConnQ(pub(crate) hive_store::PooledConn);
impl crate::util::Querier for ConnQ {
    fn conn(&self) -> &rusqlite::Connection {
        &self.0
    }
}

impl ConnQ {
    pub(crate) fn execute(
        &self,
        query: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> rusqlite::Result<usize> {
        self.conn().execute(query, args)
    }
}

/// How long [`immediate`] keeps asking for the store's write lock (on top
/// of the connection's own busy timeout, `hive_store::BUSY_TIMEOUT_MS`)
/// before it gives the caller "database is locked" to defer on.
pub(crate) const IMMEDIATE_WAIT: Duration = Duration::from_secs(30);

#[cfg(test)]
thread_local! {
    static PINNED_WAIT: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
}

fn immediate_wait() -> Duration {
    #[cfg(test)]
    if let Some(wait) = PINNED_WAIT.with(|w| w.get()) {
        return wait;
    }
    IMMEDIATE_WAIT
}

/// Test pin: [`immediate`] on this thread waits `wait` in all (the busy
/// timeout included) instead of [`IMMEDIATE_WAIT`] plus the busy timeout,
/// so a test can hold the write lock past the wait without sitting through
/// 40 seconds. The guard restores the real wait.
#[cfg(test)]
pub(crate) fn pin_immediate_wait(wait: Duration) -> impl Drop {
    struct Restore(Option<Duration>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PINNED_WAIT.with(|w| w.set(self.0));
        }
    }
    Restore(PINNED_WAIT.with(|w| w.replace(Some(wait))))
}

pub(crate) fn immediate<F>(s: &hive_store::Store, fn_: F) -> Result<()>
where
    F: FnOnce(&ConnQ) -> Result<()>,
{
    let conn = s.conn()?;
    let q = ConnQ(conn);
    let wait = immediate_wait();
    #[cfg(test)]
    if wait != IMMEDIATE_WAIT {
        q.conn().busy_timeout(wait)?;
    }
    let deadline = Instant::now() + wait;
    let begun = loop {
        match q.conn().execute_batch("BEGIN IMMEDIATE") {
            Ok(()) => break Ok(()),
            Err(e) if is_busy(&e) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(e) => break Err(e),
        }
    };
    #[cfg(test)]
    if wait != IMMEDIATE_WAIT {
        q.conn()
            .busy_timeout(Duration::from_millis(hive_store::BUSY_TIMEOUT_MS))?;
    }
    begun?;
    match fn_(&q) {
        Ok(()) => {
            q.conn().execute_batch("COMMIT")?;
            Ok(())
        }
        Err(e) => {
            let _ = q.conn().execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

pub(crate) fn is_busy(err: &dyn std::error::Error) -> bool {
    let m = err.to_string();
    m.contains("SQLITE_BUSY")
        || m.contains("database is locked")
        || m.contains("(5)")
        || m.contains("(6)")
}
