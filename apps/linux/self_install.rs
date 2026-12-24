//! Fixed-launcher self-installation for GNU/Linux UNPM (`$XDG_DATA_HOME/un-packagemanager/launcher`).
//! Never deletes the caller's binary or rewrites existing systemd units automatically.
#![forbid(unsafe_code)]

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use unpm_engine::paths::UserPaths;

const BIN_NAME: &str = "un-packagemanager";
const META_NAME: &str = "self-install-v1.json";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SelfInstallMeta {
    pub schema: u8,
    pub version: String,
    pub exe_sha256: String,
    pub source_origin: PathBuf,
    pub uri_registered: bool,
    pub desktop_entry: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct SelfInstallReport {
    pub launcher_exe: PathBuf,
    pub uri_registered: bool,
    pub desktop_entry: Option<PathBuf>,
    pub legacy_systemd_units: Vec<(PathBuf, String)>,
}

pub fn launcher_dir(paths: &UserPaths) -> PathBuf {
    paths.data_dir.join("launcher")
}

pub fn launcher_exe_path(paths: &UserPaths) -> PathBuf {
    launcher_dir(paths).join(BIN_NAME)
}

pub fn meta_path(paths: &UserPaths) -> PathBuf {
    paths.data_dir.join(META_NAME)
}

fn sha256_bytes(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

pub fn load_meta(paths: &UserPaths) -> Result<Option<SelfInstallMeta>> {
    let p = meta_path(paths);
    if !p.try_exists()? {
        return Ok(None);
    }
    let meta: SelfInstallMeta = serde_json::from_slice(&fs::read(&p)?)?;
    ensure!(meta.schema == 1, "unsupported self-install schema");
    Ok(Some(meta))
}

pub fn scan_legacy_systemd_units(paths: &UserPaths) -> Vec<(PathBuf, String)> {
    let mut dirs = Vec::new();
    if let Some(cfg_root) = paths.config_dir.parent() {
        dirs.push(cfg_root.join("systemd").join("user"));
    }
    let managed_launcher = launcher_dir(paths).canonicalize().ok();
    let managed_runtime = paths.data_dir.join("runtime-v1").canonicalize().ok();
    let mut found = Vec::new();
    for dir in dirs {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("service") {
                continue;
            }
            let Ok(text) = fs::read_to_string(&p) else {
                continue;
            };
            for line in text.lines() {
                let t = line.trim();
                if let Some(cmd) = t.strip_prefix("ExecStart=")
                    && cmd.contains(BIN_NAME)
                {
                    let exe_tok = cmd.split_whitespace().next().unwrap_or(cmd).trim_matches('"');
                    let exe_p = PathBuf::from(exe_tok);
                    let canon = exe_p.canonicalize().unwrap_or(exe_p);
                    let in_managed = managed_launcher
                        .as_ref()
                        .is_some_and(|l| canon.starts_with(l))
                        || managed_runtime
                            .as_ref()
                            .is_some_and(|r| canon.starts_with(r));
                    if !in_managed {
                        found.push((p.clone(), cmd.to_owned()));
                    }
                }
            }
        }
    }
    found
}

fn probe_exe(exe: &Path, version: &str) -> Result<()> {
    let mut child = Command::new(exe)
        .arg("--self-probe")
        .arg(version)
        .env_remove("UNPM_LAUNCHER_V1")
        .spawn()?;
    for _ in 0..200 {
        if let Some(st) = child.try_wait()? {
            ensure!(st.code() == Some(73), "installed launcher probe failed");
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = child.kill();
    let _ = child.wait();
    anyhow::bail!("installed launcher probe timed out")
}

fn applications_dir(paths: &UserPaths) -> Option<PathBuf> {
    paths.data_dir.parent().map(|d| d.join("applications"))
}

pub fn install_self(
    paths: &UserPaths,
    register_uri: bool,
    desktop_entry: bool,
) -> Result<SelfInstallReport> {
    let uid = rustix::process::geteuid();
    ensure!(
        !uid.is_root() && uid == rustix::process::getuid(),
        "self-install must run as a non-root user"
    );
    let src_exe = std::env::current_exe()?;
    let bytes = fs::read(&src_exe)?;
    let digest = sha256_bytes(&bytes);
    let version = env!("CARGO_PKG_VERSION").to_owned();

    let ldir = launcher_dir(paths);
    fs::create_dir_all(&ldir)?;
    let _ = fs::set_permissions(&ldir, fs::Permissions::from_mode(0o700));
    let dest = launcher_exe_path(paths);
    if src_exe.canonicalize().ok() != dest.canonicalize().ok() {
        let mut tmp = tempfile::NamedTempFile::new_in(&ldir)?;
        tmp.write_all(&bytes)?;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o700))?;
        tmp.as_file().sync_all()?;
        tmp.persist(&dest)?;
    }
    for extra in ["UNPM-NOTICES.md", "un-packagemanager.png", "un-packagemanager.desktop.in"] {
        if let Some(s) = src_exe.parent().map(|d| d.join(extra))
            && s.is_file()
        {
            let d = ldir.join(extra);
            if s.canonicalize().ok() != d.canonicalize().ok() {
                let mut tmp = tempfile::NamedTempFile::new_in(&ldir)?;
                tmp.write_all(&fs::read(&s)?)?;
                tmp.as_file()
                    .set_permissions(fs::Permissions::from_mode(0o644))?;
                tmp.as_file().sync_all()?;
                let _ = tmp.persist(&d);
            }
        }
    }
    probe_exe(&dest, &version)?;

    let mut written_desktop = None;
    if (desktop_entry || register_uri)
        && let Some(apps) = applications_dir(paths)
    {
        fs::create_dir_all(&apps)?;
        let dp = apps.join("un-packagemanager.desktop");
        let icon_line = if ldir.join("un-packagemanager.png").is_file() {
            format!("Icon={}\n", ldir.join("un-packagemanager.png").display())
        } else {
            String::new()
        };
        let body = format!(
            "[Desktop Entry]\nType=Application\nName=UNPackageManager\nExec={} --open-uri %u\n{icon_line}Terminal=false\nCategories=Utility;\nMimeType=x-scheme-handler/unpm;\n",
            dest.display()
        );
        let mut tmp = tempfile::NamedTempFile::new_in(&apps)?;
        tmp.write_all(body.as_bytes())?;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o644))?;
        tmp.as_file().sync_all()?;
        tmp.persist(&dp)?;
        written_desktop = Some(dp);
        if register_uri {
            let _ = Command::new("xdg-mime")
                .args(["default", "un-packagemanager.desktop", "x-scheme-handler/unpm"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }

    let _ = crate::self_update::record_launcher_if_unix(&dest);
    let meta = SelfInstallMeta {
        schema: 1,
        version,
        exe_sha256: digest,
        source_origin: src_exe,
        uri_registered: register_uri,
        desktop_entry: written_desktop.clone(),
    };
    fs::create_dir_all(&paths.data_dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&paths.data_dir)?;
    serde_json::to_writer_pretty(&mut tmp, &meta)?;
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    tmp.as_file().sync_all()?;
    tmp.persist(meta_path(paths))?;

    let legacy_systemd_units = scan_legacy_systemd_units(paths);
    Ok(SelfInstallReport {
        launcher_exe: dest,
        uri_registered: register_uri,
        desktop_entry: written_desktop,
        legacy_systemd_units,
    })
}

pub fn uninstall_self(paths: &UserPaths) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    let dest = launcher_exe_path(paths);
    if let Some(meta) = load_meta(paths)? {
        if let Some(dp) = meta.desktop_entry
            && dp.is_file()
            && fs::read_to_string(&dp)
                .ok()
                .is_some_and(|t| t.contains(&dest.display().to_string()))
        {
            let _ = fs::remove_file(&dp);
            notes.push(format!("removed desktop entry {}", dp.display()));
        }
        let _ = fs::remove_file(meta_path(paths));
        notes.push("removed self-install metadata".into());
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_legacy_systemd_unit_and_preserves_origin() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let cfg_home = tmp.path().join("cfg");
        let data_home = tmp.path().join("data");
        let paths = UserPaths {
            config_dir: cfg_home.join("un-packagemanager"),
            data_dir: data_home.join("un-packagemanager"),
            cache_dir: tmp.path().join("cache/un-packagemanager"),
            state_dir: tmp.path().join("state/un-packagemanager"),
            runtime_dir: None,
            legacy_config_dir: None,
            legacy_data_dir: None,
        };
        let unit_dir = cfg_home.join("systemd/user");
        fs::create_dir_all(&unit_dir)?;
        let unit_path = unit_dir.join("old-agent.service");
        fs::write(
            &unit_path,
            "[Service]\nExecStart=/opt/old/un-packagemanager agent-run\n",
        )?;
        let found = scan_legacy_systemd_units(&paths);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, unit_path);
        assert!(found[0].1.contains("/opt/old/un-packagemanager"));
        Ok(())
    }
}
