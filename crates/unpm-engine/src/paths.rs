//! Platform user directory resolution with XDG compliance and safe legacy fallback.
use crate::error::{EngineError, ErrorCode};
use std::{
    env,
    ffi::OsString,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

const WIN_APP_DIR: &str = "UNPackageManager";
const UNIX_APP_DIR: &str = "un-packagemanager";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub state_dir: PathBuf,
    pub runtime_dir: Option<PathBuf>,
    pub legacy_config_dir: Option<PathBuf>,
    pub legacy_data_dir: Option<PathBuf>,
}

fn abs_env(is_windows: bool, get: &impl Fn(&str) -> Option<OsString>, key: &str) -> Option<PathBuf> {
    get(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| {
            if is_windows {
                p.is_absolute()
            } else {
                p.as_os_str().as_encoded_bytes().starts_with(b"/")
            }
        })
}

impl UserPaths {
    pub fn from_env() -> Result<Self, EngineError> {
        Self::from_env_vars(cfg!(windows), |key| env::var_os(key))
    }

    pub fn from_env_vars(
        is_windows: bool,
        get: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self, EngineError> {
        if is_windows {
            let base = abs_env(true, &get, "LOCALAPPDATA")
                .ok_or_else(|| EngineError::new(ErrorCode::InvalidPath, "missing absolute LOCALAPPDATA"))?
                .join(WIN_APP_DIR);
            return Ok(Self {
                config_dir: base.clone(),
                data_dir: base.clone(),
                cache_dir: base.clone(),
                state_dir: base,
                runtime_dir: None,
                legacy_config_dir: None,
                legacy_data_dir: None,
            });
        }

        let home = abs_env(false, &get, "HOME");
        let xdg = |var: &str, fallback: &[&str]| -> Result<PathBuf, EngineError> {
            if let Some(p) = abs_env(false, &get, var) {
                return Ok(p);
            }
            let mut base = home.clone().ok_or_else(|| {
                EngineError::new(ErrorCode::InvalidPath, format!("missing absolute {var} and HOME"))
            })?;
            for seg in fallback {
                base.push(seg);
            }
            Ok(base)
        };

        let config_base = xdg("XDG_CONFIG_HOME", &[".config"])?;
        let data_base = xdg("XDG_DATA_HOME", &[".local", "share"])?;
        let cache_base = xdg("XDG_CACHE_HOME", &[".cache"])?;
        let state_base = xdg("XDG_STATE_HOME", &[".local", "state"])?;
        let runtime_dir = abs_env(false, &get, "XDG_RUNTIME_DIR");

        Ok(Self {
            config_dir: config_base.join(UNIX_APP_DIR),
            data_dir: data_base.join(UNIX_APP_DIR),
            cache_dir: cache_base.join(UNIX_APP_DIR),
            state_dir: state_base.join(UNIX_APP_DIR),
            runtime_dir,
            legacy_config_dir: Some(config_base.join(WIN_APP_DIR)),
            legacy_data_dir: Some(data_base.join(WIN_APP_DIR)),
        })
    }
}

/// Read `primary`; only fall back to `legacy` when `primary` does not exist.
/// Permission errors, non-file errors, and other I/O failures fail closed.
/// Never deletes or mutates `legacy`.
pub fn read_with_legacy_fallback(
    primary: &Path,
    legacy: Option<&Path>,
) -> Result<Option<Vec<u8>>, EngineError> {
    match fs::read(primary) {
        Ok(bytes) => return Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let Some(old) = legacy else {
        return Ok(None);
    };
    match fs::read(old) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn map_env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let map: HashMap<String, OsString> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), OsString::from(v)))
            .collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn unix_xdg_defaults_and_overrides() {
        let u = PathBuf::from("/tmp/u");
        let p = UserPaths::from_env_vars(false, map_env(&[("HOME", "/tmp/u")])).unwrap();
        assert_eq!(p.config_dir, u.join(".config").join("un-packagemanager"));
        assert_eq!(p.data_dir, u.join(".local").join("share").join("un-packagemanager"));
        assert_eq!(p.cache_dir, u.join(".cache").join("un-packagemanager"));
        assert_eq!(p.state_dir, u.join(".local").join("state").join("un-packagemanager"));
        assert_eq!(p.runtime_dir, None);
        assert_eq!(p.legacy_config_dir, Some(u.join(".config").join("UNPackageManager")));

        let custom = UserPaths::from_env_vars(
            false,
            map_env(&[
                ("HOME", "/tmp/u"),
                ("XDG_CONFIG_HOME", "/tmp/cfg"),
                ("XDG_DATA_HOME", "relative/ignored"),
                ("XDG_CACHE_HOME", "/tmp/cache"),
                ("XDG_STATE_HOME", ""),
                ("XDG_RUNTIME_DIR", "/tmp/run"),
            ]),
        )
        .unwrap();
        assert_eq!(custom.config_dir, PathBuf::from("/tmp/cfg").join("un-packagemanager"));
        assert_eq!(custom.data_dir, u.join(".local").join("share").join("un-packagemanager"));
        assert_eq!(custom.cache_dir, PathBuf::from("/tmp/cache").join("un-packagemanager"));
        assert_eq!(custom.state_dir, u.join(".local").join("state").join("un-packagemanager"));
        assert_eq!(custom.runtime_dir, Some(PathBuf::from("/tmp/run")));
    }

    #[test]
    fn windows_uses_localappdata_unchanged() {
        let root = std::env::temp_dir().join("unpm-win-test");
        let root_str = root.to_string_lossy().to_string();
        let p = UserPaths::from_env_vars(true, map_env(&[("LOCALAPPDATA", &root_str)])).unwrap();
        let expected = root.join("UNPackageManager");
        assert_eq!(p.config_dir, expected);
        assert_eq!(p.data_dir, expected);
        assert_eq!(p.cache_dir, expected);
        assert_eq!(p.state_dir, expected);
        assert_eq!(p.runtime_dir, None);
        assert_eq!(p.legacy_config_dir, None);
    }

    #[test]
    fn legacy_fallback_respects_primary_and_fails_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let primary = tmp.path().join("new-lang");
        let legacy = tmp.path().join("old-lang");

        assert_eq!(read_with_legacy_fallback(&primary, Some(&legacy)).unwrap(), None);

        fs::write(&legacy, b"ja").unwrap();
        assert_eq!(
            read_with_legacy_fallback(&primary, Some(&legacy)).unwrap(),
            Some(b"ja".to_vec())
        );
        // Legacy file is never removed.
        assert!(legacy.is_file());

        // Primary wins over legacy.
        fs::write(&primary, b"en").unwrap();
        assert_eq!(
            read_with_legacy_fallback(&primary, Some(&legacy)).unwrap(),
            Some(b"en".to_vec())
        );

        // If primary exists as a directory (unreadable as file), fail closed instead of falling back.
        fs::remove_file(&primary).unwrap();
        fs::create_dir(&primary).unwrap();
        assert!(read_with_legacy_fallback(&primary, Some(&legacy)).is_err());
    }
}
