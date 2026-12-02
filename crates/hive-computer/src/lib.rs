//! Computer use (ADR-048): the helper program that holds the macOS
//! permissions, the client that talks to it, and `hive computer`.
//! `docs/design/computer-use.md` is the contract.

pub mod client;
pub mod command;
pub mod desktop;
pub mod helper;
pub mod installed;
pub mod permissions;

pub use client::{Check, Hello, HelperDesktop};
pub use command::register;
pub use desktop::{
    Acted, App, Button, Consent, ConsentAsk, Desktop, FakeDesktop, FakeState, Probe, Refusal,
    Reply, Shot, Status, code,
};
pub use helper::{
    Helper, HelperState, Paths, ensure_current, inspect, paths, remove, setup, source_hash,
    supported, toolchain, verified,
};
pub use installed::{InstalledApp, app_folders, clean_name, icon_png, installed_in};
pub use permissions::{
    Caller, Cleared, Permission, Tools, caller_as_installed, clear_stale_once, open_pane,
};
