//! Host application identity injected into the engine.
use semver::Version;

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
}
