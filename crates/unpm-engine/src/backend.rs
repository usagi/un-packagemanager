//! Platform abstraction traits keeping engine logic decoupled from OS/UI specifics.
use crate::{
    error::EngineError,
    placement::{ActiveRoot, InstalledState, LogicalRoot},
};
use semver::Version;
use std::path::{Path, PathBuf};

pub trait DeploymentBackend {
    fn inspect(&self, root: &LogicalRoot) -> Result<InstalledState, EngineError>;
    fn stage_archive(
        &self,
        root: &LogicalRoot,
        version: &Version,
        archive_path: &Path,
        sha256: &str,
    ) -> Result<(), EngineError>;
    fn activate(&self, root: &LogicalRoot, version: &Version) -> Result<(), EngineError>;
    fn recover(&self, root: &LogicalRoot) -> Result<(), EngineError>;
}

pub trait ShellIntegration {
    fn open_https_url(&self, url: &str) -> Result<(), EngineError>;
    fn open_directory(&self, path: &Path) -> Result<(), EngineError>;
    fn copy_text(&self, text: &str) -> Result<(), EngineError>;
}

pub trait ProcessRunner {
    fn spawn_app(&self, active_root: &ActiveRoot, executable: &str) -> Result<(), EngineError>;
}

pub trait SelfInstall {
    fn invocation_origin(&self) -> Result<PathBuf, EngineError>;
    fn persistent_launcher(&self) -> Result<Option<PathBuf>, EngineError>;
}
