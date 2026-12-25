//! Window-independent UNVET packaging and update operations.
#[path = "channels.rs"]
pub mod channels;
#[path = "package_io.rs"]
pub mod portable;

pub mod legacy;

pub mod catalog;
pub mod first_run;
pub mod ipc;
pub mod post_process;
pub mod self_install;
pub mod self_update;
pub mod store;
pub mod uninstall;

#[cfg(windows)]
pub mod supervisor;

pub mod language;

#[path = "../linux/remote_ssh.rs"]
pub mod remote_ssh;
