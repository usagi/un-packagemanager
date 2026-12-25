//! Platform-neutral, UI-free package engine primitives for UNPM.
#![forbid(unsafe_code)]

pub mod backend;
pub mod binding;
pub mod error;
pub mod feed;
pub mod first_run;
pub mod identity;
pub mod ipc;
pub mod journal;
pub mod ledger;
pub mod paths;
pub mod placement;
pub mod sanitize;
pub mod uninstall;

/// Engine crate version, intentionally independent from host application version.
pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
