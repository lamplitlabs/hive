//! A session's shared browser: one headless Chromium that the agent reads
//! and drives and that the console shows live, so the owner sees what the
//! agent sees and can use the page too.

pub mod agent;
pub mod cdp;
pub mod chrome;
pub mod guard;
pub mod keys;
pub mod outline;
pub mod page_js;
pub mod session;

pub use agent::Shot;
pub use session::{Browser, Config, Frame};

// The tests drive a real browser on this machine and are skipped where
// there is none.
#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests;
