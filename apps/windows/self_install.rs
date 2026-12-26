//! Fixed-launcher self-installation for Windows UNPM (`%LOCALAPPDATA%\UNPackageManager\launcher`).
//! Never deletes the caller's portable/bundled binary or rewrites unrelated shortcuts automatically.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use unpm_engine::{
    backend::SelfInstall,
    error::{EngineError, ErrorCode},
};

const EXE_NAME: &str = "un-packagemanager.exe";
const NOTICE_NAME: &str = "UNPM-NOTICES.md";
const META_NAME: &str = "self-install-v1.json";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SelfInstallMeta {
    pub schema: u8,
    pub version: String,
    pub exe_sha256: String,
    pub source_origin: PathBuf,
    pub uri_registered: bool,
    pub shortcut_path: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyReference {
    pub shortcut_path: PathBuf,
    pub target_path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct SelfInstallReport {
    pub launcher_exe: PathBuf,
    pub uri_registered: bool,
    pub shortcut_path: Option<PathBuf>,
    pub legacy_references: Vec<LegacyReference>,
}

pub fn launcher_dir(base: &Path) -> PathBuf {
    base.join("launcher")
}

pub fn launcher_exe_path(base: &Path) -> PathBuf {
    launcher_dir(base).join(EXE_NAME)
}

pub fn meta_path(base: &Path) -> PathBuf {
    base.join(META_NAME)
}

pub fn uri_command_value(launcher_exe: &Path) -> String {
    format!("\"{}\" --open-uri \"%1\"", launcher_exe.display())
}

fn sha256_bytes(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelfInstallHealth {
    NotInstalled,
    Installed(PathBuf),
    Missing,
    Modified,
}

pub fn check_health(base: &Path) -> SelfInstallHealth {
    let Ok(Some(meta)) = load_meta(base) else {
        return SelfInstallHealth::NotInstalled;
    };
    let exe = launcher_exe_path(base);
    if !exe.is_file() {
        return SelfInstallHealth::Missing;
    }
    match fs::read(&exe) {
        Ok(b) if sha256_bytes(&b) == meta.exe_sha256 => SelfInstallHealth::Installed(exe),
        _ => SelfInstallHealth::Modified,
    }
}

pub fn is_healthy_installed(base: &Path) -> bool {
    matches!(check_health(base), SelfInstallHealth::Installed(_))
}

/// Where the installed launcher can be opened from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entries {
    pub menu: bool,
    pub links: bool,
}

pub fn entries(base: &Path) -> Entries {
    if !is_healthy_installed(base) {
        return Entries::default();
    }
    let dest = launcher_exe_path(base);
    Entries {
        menu: load_meta(base).ok().flatten().is_some_and(|m| own_shortcut(&m, &dest).is_some()),
        links: owns_uri_handler(&dest),
    }
}

/// The recorded shortcut, if it still opens the installed launcher.
fn own_shortcut(meta: &SelfInstallMeta, dest: &Path) -> Option<PathBuf> {
    meta.shortcut_path.clone().filter(|p| {
        p.is_file()
            && resolve_lnk_target(p)
                .is_some_and(|t| t.canonicalize().ok() == dest.canonicalize().ok() || t == dest)
    })
}

fn save_meta(base: &Path, meta: &SelfInstallMeta) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(base)?;
    serde_json::to_writer_pretty(&mut tmp, meta)?;
    tmp.as_file().sync_all()?;
    tmp.persist(meta_path(base))?;
    Ok(())
}

/// Stop opening `unpm://` links. The launcher and its shortcut stay.
pub fn remove_links(base: &Path) -> Result<()> {
    remove_hkcu_uri_handler_if_owned(&launcher_exe_path(base))?;
    if let Some(mut meta) = load_meta(base)? {
        meta.uri_registered = false;
        save_meta(base, &meta)?;
    }
    Ok(())
}

pub fn load_meta(base: &Path) -> Result<Option<SelfInstallMeta>> {
    let p = meta_path(base);
    if !p.try_exists()? {
        return Ok(None);
    }
    let bytes = fs::read(&p)?;
    let meta: SelfInstallMeta = serde_json::from_slice(&bytes)?;
    ensure!(meta.schema == 1, "unsupported self-install schema");
    Ok(Some(meta))
}

pub struct WindowsSelfInstall {
    pub base: PathBuf,
}

impl SelfInstall for WindowsSelfInstall {
    fn invocation_origin(&self) -> Result<PathBuf, EngineError> {
        crate::self_update::launcher().map_err(|e| EngineError::new(ErrorCode::Other, e.to_string()))
    }

    fn persistent_launcher(&self) -> Result<Option<PathBuf>, EngineError> {
        let Some(meta) = load_meta(&self.base)
            .map_err(|e| EngineError::new(ErrorCode::CorruptConfig, e.to_string()))?
        else {
            return Ok(None);
        };
        let exe = launcher_exe_path(&self.base);
        if !exe.is_file() {
            return Ok(None);
        }
        let bytes = fs::read(&exe)?;
        if sha256_bytes(&bytes) != meta.exe_sha256 {
            return Err(EngineError::new(
                ErrorCode::CorruptConfig,
                "installed launcher SHA-256 mismatch",
            ));
        }
        Ok(Some(exe))
    }
}

#[cfg(windows)]
fn resolve_lnk_target(lnk: &Path) -> Option<PathBuf> {
    use windows::{
        Win32::{
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize, IPersistFile, STGM_READ,
            },
            UI::Shell::{IShellLinkW, SLGP_RAWPATH, ShellLink},
        },
        core::{HSTRING, Interface},
    };
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let need_uninit = hr.is_ok();
        let target = (|| -> Option<PathBuf> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let persist: IPersistFile = link.cast().ok()?;
            persist.Load(&HSTRING::from(lnk.as_os_str()), STGM_READ).ok()?;
            let mut buf = [0u16; 1024];
            link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
                .ok()?;
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            if end == 0 {
                return None;
            }
            Some(PathBuf::from(String::from_utf16_lossy(&buf[..end])))
        })();
        if need_uninit {
            CoUninitialize();
        }
        target
    }
}

#[cfg(windows)]
pub fn scan_legacy_shortcuts(base: &Path) -> Vec<LegacyReference> {
    let mut dirs = Vec::new();
    if let Ok(d) = crate::post_process::desktop_dir() {
        dirs.push(d);
    }
    if let Ok(p) = crate::post_process::start_menu_programs_dir() {
        dirs.push(p);
    }
    let allowed_launcher = launcher_dir(base).canonicalize().ok();
    let allowed_runtime = base.join("runtime-v1").canonicalize().ok();
    let mut out = Vec::new();
    for dir in dirs {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()).map(|s| s.eq_ignore_ascii_case("lnk")) != Some(true) {
                continue;
            }
            let Some(target) = resolve_lnk_target(&path) else {
                continue;
            };
            let is_unpm = target
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(EXE_NAME));
            if !is_unpm {
                continue;
            }
            let canon = target.canonicalize().unwrap_or_else(|_| target.clone());
            let in_managed = allowed_launcher
                .as_ref()
                .is_some_and(|l| canon.starts_with(l))
                || allowed_runtime
                    .as_ref()
                    .is_some_and(|r| canon.starts_with(r));
            if !in_managed {
                out.push(LegacyReference {
                    shortcut_path: path,
                    target_path: target,
                });
            }
        }
    }
    out
}

#[cfg(windows)]
fn write_hkcu_uri_handler(launcher_exe: &Path) -> Result<()> {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW,
        RegSetValueExW,
    };
    fn wide_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
    fn set_str(hkey: windows_sys::Win32::System::Registry::HKEY, name: Option<&str>, val: &str) -> Result<()> {
        let wname = name.map(wide_z);
        let wval = wide_z(val);
        let rc = unsafe {
            RegSetValueExW(
                hkey,
                wname.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
                0,
                REG_SZ,
                wval.as_ptr().cast(),
                (wval.len() * 2) as u32,
            )
        };
        ensure!(rc == 0, "RegSetValueExW failed (err {rc})");
        Ok(())
    }

    let mut hroot = std::ptr::null_mut();
    let root_path = wide_z(r"Software\Classes\unpm");
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            root_path.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            0x20006, // KEY_WRITE
            std::ptr::null(),
            &mut hroot,
            std::ptr::null_mut(),
        )
    };
    ensure!(rc == 0, "RegCreateKeyExW unpm failed (err {rc})");
    let r1 = set_str(hroot, None, "URL:UNPackageManager Protocol")
        .and_then(|_| set_str(hroot, Some("URL Protocol"), ""));
    unsafe { RegCloseKey(hroot) };
    r1?;

    let mut hcmd = std::ptr::null_mut();
    let cmd_path = wide_z(r"Software\Classes\unpm\shell\open\command");
    let rc2 = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            cmd_path.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            0x20006,
            std::ptr::null(),
            &mut hcmd,
            std::ptr::null_mut(),
        )
    };
    ensure!(rc2 == 0, "RegCreateKeyExW unpm command failed (err {rc2})");
    let cmd_val = uri_command_value(launcher_exe);
    let r2 = set_str(hcmd, None, &cmd_val);
    unsafe { RegCloseKey(hcmd) };
    r2
}

#[cfg(windows)]
fn owns_uri_handler(launcher_exe: &Path) -> bool {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW, REG_SZ,
    };
    fn wide_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
    let cmd_key = wide_z(r"Software\Classes\unpm\shell\open\command");
    let mut hkey = std::ptr::null_mut();
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, cmd_key.as_ptr(), 0, KEY_READ, &mut hkey) } != 0 {
        return false;
    }
    let mut rtype: u32 = 0;
    let mut len: u32 = 0;
    let _ = unsafe {
        RegQueryValueExW(
            hkey,
            std::ptr::null(),
            std::ptr::null(),
            &mut rtype,
            std::ptr::null_mut(),
            &mut len,
        )
    };
    let mut owned = false;
    if rtype == REG_SZ && len >= 2 && len <= 4096 {
        let mut buf = vec![0u16; (len as usize).div_ceil(2)];
        if unsafe {
            RegQueryValueExW(
                hkey,
                std::ptr::null(),
                std::ptr::null(),
                &mut rtype,
                buf.as_mut_ptr().cast(),
                &mut len,
            )
        } == 0
        {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let cur = String::from_utf16_lossy(&buf[..end]);
            owned = cur.eq_ignore_ascii_case(&uri_command_value(launcher_exe));
        }
    }
    unsafe { RegCloseKey(hkey) };
    owned
}

#[cfg(windows)]
fn remove_hkcu_uri_handler_if_owned(launcher_exe: &Path) -> Result<bool> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteTreeW};
    if !owns_uri_handler(launcher_exe) {
        return Ok(false);
    }
    let root_key: Vec<u16> = "Software\\Classes\\unpm\0".encode_utf16().collect();
    let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, root_key.as_ptr()) };
    ensure!(rc == 0, "RegDeleteTreeW unpm failed (err {rc})");
    Ok(true)
}

#[cfg(windows)]
fn probe_exe(exe: &Path, version: &str) -> Result<()> {
    let mut child = Command::new(exe)
        .current_dir(exe.parent().unwrap_or(Path::new(".")))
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

#[cfg(windows)]
pub fn install_self(
    base: &Path,
    register_uri: bool,
    create_shortcut: bool,
) -> Result<SelfInstallReport> {
    install_self_with_force(base, register_uri, create_shortcut, false)
}

#[cfg(windows)]
pub fn install_self_with_force(
    base: &Path,
    register_uri: bool,
    create_shortcut: bool,
    force: bool,
) -> Result<SelfInstallReport> {
    ensure!(
        !crate::self_update::is_elevated()?,
        "self-install must run as a non-elevated user"
    );
    let origin = crate::self_update::launcher()?;
    let src_exe = std::env::current_exe()?;
    let bytes = fs::read(&src_exe)?;
    let digest = sha256_bytes(&bytes);
    let current_ver = crate::self_update::current();
    let version = current_ver.to_string();

    let prev_meta = load_meta(base).ok().flatten();
    if !force
        && let Some(prev) = &prev_meta
        && let Ok(prev_ver) = semver::Version::parse(&prev.version)
    {
        ensure!(
            current_ver >= prev_ver,
            "refusing to downgrade installed launcher ({prev_ver} -> {current_ver}); pass --force to override"
        );
    }

    let ldir = launcher_dir(base);
    fs::create_dir_all(&ldir)?;
    let dest = launcher_exe_path(base);
    if src_exe.canonicalize().ok() != dest.canonicalize().ok() {
        let mut tmp = tempfile::Builder::new()
            .prefix("probe-")
            .suffix(".exe")
            .tempfile_in(&ldir)?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        // Close writable handle before spawning probe executable.
        let staged = tmp.into_temp_path();
        probe_exe(&staged, &version)?;
        staged.persist(&dest).context("cannot write fixed launcher")?;
    } else {
        probe_exe(&dest, &version)?;
    }
    if let Some(src_notice) = src_exe.parent().map(|d| d.join(NOTICE_NAME))
        && src_notice.is_file()
    {
        let dest_notice = ldir.join(NOTICE_NAME);
        if src_notice.canonicalize().ok() != dest_notice.canonicalize().ok() {
            let mut tmp = tempfile::NamedTempFile::new_in(&ldir)?;
            tmp.write_all(&fs::read(&src_notice)?)?;
            tmp.as_file().sync_all()?;
            let _ = tmp.persist(&dest_notice);
        }
    }

    if register_uri {
        write_hkcu_uri_handler(&dest)?;
    }

    // What an earlier install added stays, and stays on record for its removal.
    let register_uri = register_uri || owns_uri_handler(&dest);
    let mut shortcut_path = prev_meta.as_ref().and_then(|m| own_shortcut(m, &dest));
    if create_shortcut {
        let lnk = match shortcut_path {
            Some(p) => p,
            None => {
                let programs = crate::post_process::start_menu_programs_dir()?;
                crate::post_process::collision_safe_lnk_path(&programs, "UNPackageManager", &ldir)
            }
        };
        crate::post_process::create_shortcut_lnk(&lnk, &dest, &ldir, "UNPackageManager")?;
        shortcut_path = Some(lnk);
    }

    let meta = SelfInstallMeta {
        schema: 1,
        version,
        exe_sha256: digest,
        source_origin: origin,
        uri_registered: register_uri,
        shortcut_path: shortcut_path.clone(),
    };
    save_meta(base, &meta)?;

    let legacy_references = scan_legacy_shortcuts(base);
    Ok(SelfInstallReport {
        launcher_exe: dest,
        uri_registered: register_uri,
        shortcut_path,
        legacy_references,
    })
}

#[cfg(windows)]
pub fn uninstall_self(base: &Path) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    let dest = launcher_exe_path(base);
    if remove_hkcu_uri_handler_if_owned(&dest)? {
        notes.push("removed HKCU unpm:// handler".into());
    }
    if let Some(meta) = load_meta(base)? {
        if let Some(lnk) = meta.shortcut_path
            && lnk.is_file()
            && resolve_lnk_target(&lnk).is_some_and(|t| {
                t.canonicalize().ok() == dest.canonicalize().ok() || t == dest
            })
        {
            let _ = fs::remove_file(&lnk);
            notes.push(format!("removed shortcut {}", lnk.display()));
        }
        let _ = fs::remove_file(meta_path(base));
        notes.push("removed self-install metadata".into());
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_install_metadata_and_uri_command_format() {
        let exe = PathBuf::from(r"C:\Apps\UNPM\launcher\un-packagemanager.exe");
        assert_eq!(
            uri_command_value(&exe),
            r#""C:\Apps\UNPM\launcher\un-packagemanager.exe" --open-uri "%1""#
        );
        let meta = SelfInstallMeta {
            schema: 1,
            version: "2.4.0".into(),
            exe_sha256: "a".repeat(64),
            source_origin: PathBuf::from(r"C:\Downloads\un-packagemanager.exe"),
            uri_registered: true,
            shortcut_path: None,
        };
        let encoded = serde_json::to_vec(&meta).unwrap();
        let decoded: SelfInstallMeta = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, meta);
    }
}
