//! Hive: the HTTP API and SSE the console uses, with the embedded console.
//!
//! `web/hub/out`, the console's static export that build.rs builds from
//! `web/hub/src`, is embedded via rust-embed in server.rs.

#![allow(unused_imports)]

#[cfg(test)]
use std::alloc::{GlobalAlloc, Layout, System};
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(test)]
struct CountingAllocator;

#[cfg(test)]
static ALLOCATED_BYTES: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATED_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[cfg(test)]
#[global_allocator]
static GLOBAL_ALLOCATOR: CountingAllocator = CountingAllocator;

#[cfg(test)]
pub(crate) fn allocated_bytes() -> usize {
    ALLOCATED_BYTES.load(Ordering::Relaxed)
}

pub mod additions;
mod artifact_reports;
mod artifacts;
pub mod ask;
pub mod automations;
pub mod board;
pub mod board_list;
/// The console export's stamp, shared with build.rs; the server reads only
/// its name.
#[allow(dead_code)]
#[path = "../build_stamp.rs"]
pub(crate) mod build_stamp;
pub mod chat;
pub mod chat_background;
pub mod chat_browser;
pub mod chat_tasks;
pub mod chat_terminal;
pub mod clouds;
pub mod code_deliveries;
pub(crate) mod compute_list;
pub mod computer;
mod connect;
pub mod cred;
pub mod decisions;
pub mod doc;
pub mod evolution;
pub mod folders;
pub mod funnel;
pub mod git_app;
pub mod hands;
pub mod harness;
pub mod heldout;
pub mod httpx;
pub mod hygiene;
pub mod job_repair;
pub mod job_stop;
pub mod kpis;
pub mod leads_api;
pub mod lifecycle;
pub mod machines;
pub mod mcp;
pub mod mcp_registry;
pub mod measures;
pub mod memory_api;
pub mod new_project;
pub mod phases;
pub mod privacy;
pub mod project_goal;
pub mod pull_requests;
pub mod read;
pub mod references;
pub mod register;
pub mod remote;
pub mod reports;
pub mod running;
pub mod secrets_api;
pub mod server;
pub mod service;
pub(crate) mod session_tasks;
pub mod store_views;
pub mod suggestions_api;
pub mod task_list;
pub mod toolkit_api;
pub mod trackers;
pub mod view_cache;
pub mod voice;
pub mod work;

pub use additions::*;
pub use board::*;
pub use code_deliveries::*;
pub use cred::*;
pub use decisions::*;
pub use doc::*;
pub use evolution::*;
pub use folders::*;
pub use harness::*;
pub use heldout::*;
pub use job_repair::*;
pub use lifecycle::*;
pub use privacy::*;
pub use project_goal::*;
pub use read::*;
pub use register::*;
pub use running::*;
pub use server::*;
pub use service::*;
pub use store_views::*;

#[cfg(test)]
pub(crate) mod test_helpers;
#[cfg(test)]
pub(crate) mod test_helpers_http;
