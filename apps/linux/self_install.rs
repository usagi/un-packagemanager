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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelfInstallHealth {
    NotInstalled,
    Installed(PathBuf),
    Missing,
    Modified,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SelfInstallMeta {
    pub schema: u8,
    pub version: String,
    pub exe_sha256: String,
    pub source_origin: PathBuf,
    pub uri_registered: bool,
    pub desktop_entry: Option<PathBuf>,
    #[serde(default)]
    pub desktop_sha256: Option<String>,
    #[serde(default)]
    pub uri_desktop_entry: Option<PathBuf>,
    #[serde(default)]
    pub uri_desktop_sha256: Option<String>,
}

#[derive(Clone, Debug)]
pub struct SelfInstallReport {
    pub launcher_exe: PathBuf,
    pub uri_registered: bool,
    pub desktop_entry: Option<PathBuf>,
    pub uri_desktop_entry: Option<PathBuf>,
    pub legacy_systemd_units: Vec<(PathBuf, String)>,
}

/// Escape an argument for the `Exec=` key per the FreeDesktop Desktop Entry Specification.
pub fn escape_desktop_exec_arg(arg: &str) -> String {
    let mut escaped = String::with_capacity(arg.len() + 2);
    escaped.push('"');
    for ch in arg.chars() {
        match ch {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '`' => escaped.push_str("\\`"),
            '$' => escaped.push_str("\\$"),
            '%' => escaped.push_str("%%"),
            '\r' | '\n' => escaped.push(' '),
            c => escaped.push(c),
        }
    }
    escaped.push('"');
    escaped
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

pub fn check_health(paths: &UserPaths) -> SelfInstallHealth {
    let Ok(Some(meta)) = load_meta(paths) else {
        return SelfInstallHealth::NotInstalled;
    };
    let exe = launcher_exe_path(paths);
    if !exe.is_file() {
        return SelfInstallHealth::Missing;
    }
    match fs::read(&exe) {
        Ok(b) if sha256_bytes(&b) == meta.exe_sha256 => SelfInstallHealth::Installed(exe),
        _ => SelfInstallHealth::Modified,
    }
}

pub fn is_healthy_installed(paths: &UserPaths) -> bool {
    matches!(check_health(paths), SelfInstallHealth::Installed(_))
}

/// Where the installed launcher can be opened from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entries {
    pub menu: bool,
    pub links: bool,
}

pub fn entries(paths: &UserPaths) -> Entries {
    match load_meta(paths) {
        Ok(Some(m)) if is_healthy_installed(paths) => Entries {
            menu: own_entry(&m.desktop_entry, &m.desktop_sha256),
            links: m.uri_registered && own_entry(&m.uri_desktop_entry, &m.uri_desktop_sha256),
        },
        _ => Entries::default(),
    }
}

/// Whether a recorded desktop entry is still the one UNPM wrote.
fn own_entry(path: &Option<PathBuf>, sha256: &Option<String>) -> bool {
    path.as_ref()
        .and_then(|p| fs::read(p).ok())
        .is_some_and(|b| sha256.as_deref() == Some(sha256_bytes(&b).as_str()))
}

fn save_meta(paths: &UserPaths, meta: &SelfInstallMeta) -> Result<()> {
    fs::create_dir_all(&paths.data_dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&paths.data_dir)?;
    serde_json::to_writer_pretty(&mut tmp, meta)?;
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    tmp.as_file().sync_all()?;
    tmp.persist(meta_path(paths))?;
    Ok(())
}

/// Stop opening `unpm://` links. The launcher and its menu entry stay.
pub fn remove_links(paths: &UserPaths) -> Result<()> {
    if let Some(mut meta) = load_meta(paths)? {
        if own_entry(&meta.uri_desktop_entry, &meta.uri_desktop_sha256)
            && let Some(p) = &meta.uri_desktop_entry
        {
            fs::remove_file(p)?;
        }
        meta.uri_registered = false;
        meta.uri_desktop_entry = None;
        meta.uri_desktop_sha256 = None;
        save_meta(paths, &meta)?;
    }
    Ok(())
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

fn write_desktop_checked(path: &Path, body: &str, expected_prev_sha: Option<&str>) -> Result<String> {
    if path.try_exists()? {
        let cur_sha = sha256_bytes(&fs::read(path)?);
        if expected_prev_sha != Some(cur_sha.as_str()) {
            anyhow::bail!("existing desktop entry is not owned by UNPM: {}", path.display());
        }
    }
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(body.as_bytes())?;
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o644))?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(sha256_bytes(body.as_bytes()))
}

pub fn desktop_entries_for(launcher: &Path, icon_path: Option<&Path>) -> (String, String) {
    let exec_escaped = escape_desktop_exec_arg(&launcher.display().to_string());
    let icon_line = icon_path
        .map(|p| format!("Icon={}\n", p.display().to_string().replace(['\r', '\n'], " ")))
        .unwrap_or_default();
    let main_entry = format!(
        "[Desktop Entry]\nType=Application\nName=UNPackageManager\nExec={exec_escaped}\n{icon_line}Terminal=false\nCategories=Utility;\n"
    );
    let uri_entry = format!(
        "[Desktop Entry]\nType=Application\nName=UNPackageManager URI Handler\nExec={exec_escaped} --open-uri %u\n{icon_line}Terminal=false\nNoDisplay=true\nMimeType=x-scheme-handler/unpm;\n"
    );
    (main_entry, uri_entry)
}

pub fn install_self(
    paths: &UserPaths,
    register_uri: bool,
    desktop_entry: bool,
) -> Result<SelfInstallReport> {
    install_self_with_force(paths, register_uri, desktop_entry, false)
}

pub fn install_self_with_force(
    paths: &UserPaths,
    register_uri: bool,
    desktop_entry: bool,
    force: bool,
) -> Result<SelfInstallReport> {
    let uid = rustix::process::geteuid();
    ensure!(
        !uid.is_root() && uid == rustix::process::getuid(),
        "self-install must run as a non-root user"
    );
    let src_exe = std::env::current_exe()?;
    let bytes = fs::read(&src_exe)?;
    let digest = sha256_bytes(&bytes);
    let current_ver = semver::Version::parse(env!("CARGO_PKG_VERSION"))?;
    let version = current_ver.to_string();

    let prev_meta = load_meta(paths).ok().flatten();
    if !force
        && let Some(prev) = &prev_meta
        && let Ok(prev_ver) = semver::Version::parse(&prev.version)
    {
        ensure!(
            current_ver >= prev_ver,
            "refusing to downgrade installed launcher ({prev_ver} -> {current_ver}); pass --force to override"
        );
    }

    let ldir = launcher_dir(paths);
    fs::create_dir_all(&ldir)?;
    let _ = fs::set_permissions(&ldir, fs::Permissions::from_mode(0o700));
    let dest = launcher_exe_path(paths);
    if src_exe.canonicalize().ok() != dest.canonicalize().ok() {
        let mut tmp = tempfile::Builder::new()
            .prefix(".probe-")
            .tempfile_in(&ldir)?;
        tmp.write_all(&bytes)?;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o700))?;
        tmp.as_file().sync_all()?;
        // Close writable descriptor before execve (avoids ETXTBSY on Linux).
        let staged = tmp.into_temp_path();
        probe_exe(&staged, &version)?;
        staged.persist(&dest)?;
    } else {
        probe_exe(&dest, &version)?;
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

    let icon_path = {
        let p = ldir.join("un-packagemanager.png");
        p.is_file().then_some(p)
    };
    let (main_body, uri_body) = desktop_entries_for(&dest, icon_path.as_deref());
    let mut written_desktop = None;
    let mut desktop_sha256 = None;
    let mut written_uri_desktop = None;
    let mut uri_desktop_sha256 = None;
    let mut actual_uri_registered = false;
    // What an earlier install added stays, and stays on record for its removal.
    if let Some(m) = &prev_meta {
        if own_entry(&m.desktop_entry, &m.desktop_sha256) {
            (written_desktop, desktop_sha256) = (m.desktop_entry.clone(), m.desktop_sha256.clone());
        }
        if own_entry(&m.uri_desktop_entry, &m.uri_desktop_sha256) {
            (written_uri_desktop, uri_desktop_sha256) = (m.uri_desktop_entry.clone(), m.uri_desktop_sha256.clone());
            actual_uri_registered = m.uri_registered;
        }
    }

    if let Some(apps) = applications_dir(paths) {
        if desktop_entry {
            let dp = apps.join("un-packagemanager.desktop");
            let prev_sha = prev_meta.as_ref().and_then(|m| m.desktop_sha256.as_deref());
            desktop_sha256 = Some(write_desktop_checked(&dp, &main_body, prev_sha)?);
            written_desktop = Some(dp);
        }
        if register_uri {
            let up = apps.join("un-packagemanager-uri.desktop");
            let prev_sha = prev_meta
                .as_ref()
                .and_then(|m| m.uri_desktop_sha256.as_deref());
            uri_desktop_sha256 = Some(write_desktop_checked(&up, &uri_body, prev_sha)?);
            written_uri_desktop = Some(up);
            actual_uri_registered = Command::new("xdg-mime")
                .args(["default", "un-packagemanager-uri.desktop", "x-scheme-handler/unpm"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
        }
    }

    let _ = crate::self_update::record_launcher_if_unix(&dest);
    let meta = SelfInstallMeta {
        schema: 1,
        version,
        exe_sha256: digest,
        source_origin: src_exe,
        uri_registered: actual_uri_registered,
        desktop_entry: written_desktop.clone(),
        desktop_sha256,
        uri_desktop_entry: written_uri_desktop.clone(),
        uri_desktop_sha256,
    };
    save_meta(paths, &meta)?;

    let legacy_systemd_units = scan_legacy_systemd_units(paths);
    Ok(SelfInstallReport {
        launcher_exe: dest,
        uri_registered: actual_uri_registered,
        desktop_entry: written_desktop,
        uri_desktop_entry: written_uri_desktop,
        legacy_systemd_units,
    })
}

pub fn uninstall_self(paths: &UserPaths) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    if let Some(meta) = load_meta(paths)? {
        for (dp_opt, sha_opt) in [
            (meta.desktop_entry, meta.desktop_sha256),
            (meta.uri_desktop_entry, meta.uri_desktop_sha256),
        ] {
            if let Some(dp) = dp_opt
                && dp.is_file()
            {
                let cur_sha = sha256_bytes(&fs::read(&dp)?);
                if sha_opt.as_deref() == Some(cur_sha.as_str()) {
                    fs::remove_file(&dp)?;
                    notes.push(format!("removed desktop entry {}", dp.display()));
                } else {
                    notes.push(format!("skipped modified desktop entry {}", dp.display()));
                }
            }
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
    fn desktop_exec_escape_and_separate_entries() {
        assert_eq!(
            escape_desktop_exec_arg("/opt/My App/bin$1%foo\"bar"),
            "\"/opt/My App/bin\\$1%%foo\\\"bar\""
        );
        let (main_e, uri_e) = desktop_entries_for(Path::new("/opt/My App/un-packagemanager"), None);
        assert!(main_e.contains("Exec=\"/opt/My App/un-packagemanager\"\n"));
        assert!(!main_e.contains("--open-uri"));
        assert!(uri_e.contains("NoDisplay=true"));
        assert!(uri_e.contains("Exec=\"/opt/My App/un-packagemanager\" --open-uri %u\n"));
        assert!(uri_e.contains("MimeType=x-scheme-handler/unpm;"));
    }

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
