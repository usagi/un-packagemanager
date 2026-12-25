//! Host application identity injected into the engine.
use semver::Version;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppIdentity {
    pub app_version: Version,
    pub target: String,
    pub product_id: String,
}

impl AppIdentity {
    pub fn new(
        app_version: Version,
        target: impl Into<String>,
        product_id: impl Into<String>,
    ) -> Self {
        Self {
            app_version,
            target: target.into(),
            product_id: product_id.into(),
        }
    }
}

/// Distinct runtime location roles (R-15): prevents conflating caller path,
/// persistent OS launcher, executing runtime, and per-app bundled manager.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeRoles {
    pub invocation_origin: PathBuf,
    pub persistent_launcher: Option<PathBuf>,
    pub active_runtime: PathBuf,
    pub bundled_manager: Option<PathBuf>,
}

impl RuntimeRoles {
    pub fn new(
        invocation_origin: PathBuf,
        persistent_launcher: Option<PathBuf>,
        active_runtime: PathBuf,
        bundled_manager: Option<PathBuf>,
    ) -> Self {
        Self {
            invocation_origin,
            persistent_launcher,
            active_runtime,
            bundled_manager,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_version_is_independent_of_engine_version() {
        let id = AppIdentity::new(
            Version::parse("2.2.0").unwrap(),
            "x86_64-unknown-linux-gnu",
            "un-packagemanager",
        );
        assert_ne!(id.app_version.to_string(), crate::ENGINE_VERSION);
        assert_eq!(id.app_version, Version::new(2, 2, 0));
        assert_eq!(id.target, "x86_64-unknown-linux-gnu");
        assert_eq!(id.product_id, "un-packagemanager");
    }

    #[test]
    fn runtime_roles_remain_distinct() {
        let roles = RuntimeRoles::new(
            PathBuf::from("/tmp/origin"),
            Some(PathBuf::from("/opt/unpm/launcher")),
            PathBuf::from("/opt/unpm/runtime-2.5.0"),
            Some(PathBuf::from("/opt/apps/demo/un-packagemanager")),
        );
        assert_ne!(Some(&roles.invocation_origin), roles.persistent_launcher.as_ref());
        assert_ne!(Some(&roles.active_runtime), roles.persistent_launcher.as_ref());
        assert_ne!(roles.bundled_manager.as_ref(), roles.persistent_launcher.as_ref());
    }
}
