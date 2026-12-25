//! Version planning and offline UNPM packaging for xtasks and release examples.
pub mod members;
pub mod versioning;
pub use semver::Version;
#[cfg(feature = "package")]
mod package;
#[cfg(feature = "package")]
pub use package::{Manager, Package};

#[cfg(feature = "linux")]
mod linux;
#[cfg(feature = "linux")]
pub use linux::LinuxPackage;
#[cfg(feature = "gate")]
pub mod gate;
#[cfg(any(feature = "package", feature = "linux"))]
#[derive(Debug)]
pub struct Artifact {
    pub path: std::path::PathBuf,
    pub sha256: String,
    pub tag: String,
    pub prerelease: bool,
}
