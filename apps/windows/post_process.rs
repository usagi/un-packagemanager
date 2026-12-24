//! Standard declarative post-process actions and two-phase ledger execution (Windows).
use crate::catalog::{LaunchMode, PostProcess, PostProcessMode};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};
use unpm_engine::{
    ledger::{
        EffectKind, EffectPhase, LedgerStore, RemovalDecision, SideEffectRecord,
        verify_ownership_for_removal,
    },
    placement::LogicalRoot,
    sanitize::https_url_ok,
};

#[cfg(windows)]
const SHIM_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/unpm-shim.exe"));

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PostProcessChoice {
    pub shortcut_desktop: bool,
    pub shortcut_start_menu: bool,
    pub add_to_path: bool,
    pub open_manual: bool,
    pub launch: bool,
}

impl PostProcessChoice {
    /// Conservative defaults: `On` is locked true; `Optional` defaults false (opt-in).
    pub fn defaults_for(spec: &PostProcess) -> Self {
        Self {
            shortcut_desktop: spec.shortcut_desktop == PostProcessMode::On,
            shortcut_start_menu: spec.shortcut_start_menu == PostProcessMode::On,
            add_to_path: spec
                .add_to_path
                .as_ref()
                .is_some_and(|a| a.mode == PostProcessMode::On),
            open_manual: spec
                .open_manual
                .as_ref()
                .is_some_and(|m| m.mode == PostProcessMode::On),
            launch: spec.launch == PostProcessMode::On,
        }
    }

    /// Enforce `On => true` and `Off => false` regardless of caller toggles.
    pub fn clamp_to(&mut self, spec: &PostProcess) {
        self.shortcut_desktop = match spec.shortcut_desktop {
            PostProcessMode::On => true,
            PostProcessMode::Off => false,
            PostProcessMode::Optional => self.shortcut_desktop,
        };
        self.shortcut_start_menu = match spec.shortcut_start_menu {
            PostProcessMode::On => true,
            PostProcessMode::Off => false,
            PostProcessMode::Optional => self.shortcut_start_menu,
        };
        self.add_to_path = match spec.add_to_path.as_ref().map(|a| a.mode).unwrap_or_default() {
            PostProcessMode::On => true,
            PostProcessMode::Off => false,
            PostProcessMode::Optional => self.add_to_path,
        };
        self.open_manual = match spec.open_manual.as_ref().map(|m| m.mode).unwrap_or_default() {
            PostProcessMode::On => true,
            PostProcessMode::Off => false,
            PostProcessMode::Optional => self.open_manual,
        };
        self.launch = match spec.launch {
            PostProcessMode::On => true,
            PostProcessMode::Off => false,
            PostProcessMode::Optional => self.launch,
        };
    }
}

fn sha256_bytes(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn sha256_file(path: &Path) -> Result<String> {
    Ok(sha256_bytes(&fs::read(path)?))
}

fn sanitize_shortcut_stem(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = clean.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        "UN-App".to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub fn collision_safe_lnk_path(dir: &Path, product_name: &str, install_root: &Path) -> PathBuf {
    let stem = sanitize_shortcut_stem(product_name);
    let primary = dir.join(format!("{stem}.lnk"));
    if !primary.exists() {
        return primary;
    }
    let folder = install_root
        .file_name()
        .map(|n| sanitize_shortcut_stem(&n.to_string_lossy()))
        .unwrap_or_else(|| "Copy".to_owned());
    let alt = dir.join(format!("{stem} ({folder}).lnk"));
    if !alt.exists() {
        return alt;
    }
    for n in 2..=99 {
        let cand = dir.join(format!("{stem} ({folder}-{n}).lnk"));
        if !cand.exists() {
            return cand;
        }
    }
    alt
}

/// Pure testable helper: appends `bin_dir` to a `;`-separated Windows PATH value
/// if not already present (case-insensitive, trailing-backslash normalized).
/// Returns `(updated_value, preexisting)`.
pub fn append_path_entry(current: &str, bin_dir: &str) -> (String, bool) {
    let norm = |s: &str| s.trim().trim_end_matches(['\\', '/']).to_ascii_lowercase();
    let want = norm(bin_dir);
    if current.split(';').any(|seg| !seg.trim().is_empty() && norm(seg) == want) {
        return (current.to_owned(), true);
    }
    let trimmed = current.trim_end_matches(';');
    if trimmed.is_empty() {
        (bin_dir.to_owned(), false)
    } else {
        (format!("{trimmed};{bin_dir}"), false)
    }
}

/// Pure testable helper: removes `bin_dir` from a `;`-separated Windows PATH value.
pub fn remove_path_entry(current: &str, bin_dir: &str) -> String {
    let norm = |s: &str| s.trim().trim_end_matches(['\\', '/']).to_ascii_lowercase();
    let want = norm(bin_dir);
    current
        .split(';')
        .filter(|seg| {
            let t = seg.trim();
            !t.is_empty() && norm(t) != want
        })
        .collect::<Vec<_>>()
        .join(";")
}

#[cfg(windows)]
fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    };
    unsafe {
        let ptr = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = ptr.to_string().ok();
        CoTaskMemFree(Some(ptr.0.cast()));
        s.map(PathBuf::from)
    }
}

#[cfg(windows)]
pub fn desktop_dir() -> Result<PathBuf> {
    if let Some(p) = known_folder(&windows::Win32::UI::Shell::FOLDERID_Desktop) {
        return Ok(p);
    }
    let home = PathBuf::from(std::env::var_os("USERPROFILE").context("USERPROFILE")?);
    Ok(home.join("Desktop"))
}

#[cfg(windows)]
pub fn start_menu_programs_dir() -> Result<PathBuf> {
    if let Some(p) = known_folder(&windows::Win32::UI::Shell::FOLDERID_Programs) {
        return Ok(p);
    }
    let appdata = PathBuf::from(std::env::var_os("APPDATA").context("APPDATA")?);
    Ok(appdata.join(r"Microsoft\Windows\Start Menu\Programs"))
}

#[cfg(windows)]
pub fn create_shortcut_lnk(lnk_path: &Path, target_exe: &Path, work_dir: &Path, desc: &str) -> Result<()> {
    use windows::{
        Win32::{
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize, IPersistFile,
            },
            UI::Shell::{IShellLinkW, ShellLink},
        },
        core::{HSTRING, Interface},
    };
    if let Some(parent) = lnk_path.parent() {
        fs::create_dir_all(parent)?;
    }
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let need_uninit = hr.is_ok();
        let res = (|| -> Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(target_exe.as_os_str()))?;
            link.SetWorkingDirectory(&HSTRING::from(work_dir.as_os_str()))?;
            link.SetDescription(&HSTRING::from(desc))?;
            let persist: IPersistFile = link.cast()?;
            persist.Save(&HSTRING::from(lnk_path.as_os_str()), true)?;
            Ok(())
        })();
        if need_uninit {
            CoUninitialize();
        }
        res
    }
}

#[cfg(windows)]
fn update_hkcu_path(bin_dir: &Path, add: bool) -> Result<bool> {
    use windows_sys::Win32::{
        System::Registry::{
            HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_EXPAND_SZ, REG_SZ, RegCloseKey,
            RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
        },
        UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE},
    };
    fn wide_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
    let subkey = wide_z("Environment");
    let valname = wide_z("Path");
    let bin_str = bin_dir.to_string_lossy().to_string();
    let mut hkey = std::ptr::null_mut();
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ | KEY_WRITE, &mut hkey) };
    ensure!(rc == 0, "failed to open HKCU\\Environment (err {rc})");

    let mut reg_type: u32 = REG_EXPAND_SZ;
    let mut byte_len: u32 = 0;
    let qrc = unsafe {
        RegQueryValueExW(
            hkey,
            valname.as_ptr(),
            std::ptr::null(),
            &mut reg_type,
            std::ptr::null_mut(),
            &mut byte_len,
        )
    };
    let current = if qrc == 0 && byte_len >= 2 {
        let mut buf = vec![0u16; (byte_len as usize).div_ceil(2)];
        let qrc2 = unsafe {
            RegQueryValueExW(
                hkey,
                valname.as_ptr(),
                std::ptr::null(),
                &mut reg_type,
                buf.as_mut_ptr().cast(),
                &mut byte_len,
            )
        };
        if qrc2 != 0 {
            unsafe { RegCloseKey(hkey) };
            anyhow::bail!("failed to read HKCU\\Environment\\Path (err {qrc2})");
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    } else {
        reg_type = REG_EXPAND_SZ;
        String::new()
    };

    let preserve_type = if reg_type == REG_SZ { REG_SZ } else { REG_EXPAND_SZ };
    let (next, preexisting) = if add {
        append_path_entry(&current, &bin_str)
    } else {
        (remove_path_entry(&current, &bin_str), false)
    };

    if next != current {
        let encoded = wide_z(&next);
        let src = unsafe {
            RegSetValueExW(
                hkey,
                valname.as_ptr(),
                0,
                preserve_type,
                encoded.as_ptr().cast(),
                (encoded.len() * 2) as u32,
            )
        };
        if src != 0 {
            unsafe { RegCloseKey(hkey) };
            anyhow::bail!("failed to write HKCU\\Environment\\Path (err {src})");
        }
        let env_name = wide_z("Environment");
        unsafe {
            let mut result = 0usize;
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                env_name.as_ptr() as isize,
                SMTO_ABORTIFHUNG,
                1000,
                &mut result,
            );
        }
    }
    unsafe { RegCloseKey(hkey) };
    Ok(preexisting)
}

#[cfg(windows)]
fn open_https(url: &str) -> Result<()> {
    ensure!(https_url_ok(url), "invalid HTTPS URL");
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SHOW_WINDOW_CMD};
    use windows::core::HSTRING;
    let ret = unsafe {
        ShellExecuteW(
            None,
            &HSTRING::from("open"),
            &HSTRING::from(url),
            None,
            None,
            SHOW_WINDOW_CMD(1),
        )
    };
    ensure!((ret.0 as isize) > 32, "failed to open browser");
    Ok(())
}

#[allow(clippy::too_many_arguments)]
#[cfg(windows)]
pub fn apply(
    base: &Path,
    product_id: &str,
    product_name: &str,
    placement_id: u32,
    install_root: &Path,
    executable: &str,
    spec: &PostProcess,
    choice: PostProcessChoice,
) -> Result<Vec<String>> {
    let mut choice = choice;
    choice.clamp_to(spec);
    let ledger = LedgerStore::new(base);
    let logical = LogicalRoot(install_root.to_path_buf());
    let mut records = ledger.load(product_id, &logical).unwrap_or_default();
    let mut notes = Vec::new();
    let target_exe = install_root.join(executable);

    let mut apply_shortcut = |id: &str, kind: EffectKind, dir_res: Result<PathBuf>| -> Result<()> {
        let dir = dir_res?;
        let lnk = collision_safe_lnk_path(&dir, product_name, install_root);
        let mut rec = SideEffectRecord {
            id: id.into(),
            placement_id,
            logical_root: install_root.to_path_buf(),
            kind,
            target_path: lnk.clone(),
            sha256: String::new(),
            preexisting: false,
            shared: false,
            phase: EffectPhase::Planned,
        };
        records.push(rec.clone());
        ledger.save(product_id, &logical, &records)?;
        rec.phase = EffectPhase::Applying;
        *records.last_mut().unwrap() = rec.clone();
        ledger.save(product_id, &logical, &records)?;
        create_shortcut_lnk(&lnk, &target_exe, install_root, product_name)?;
        rec.sha256 = sha256_file(&lnk)?;
        rec.phase = EffectPhase::Applied;
        *records.last_mut().unwrap() = rec;
        ledger.save(product_id, &logical, &records)?;
        notes.push(format!("{id}: {}", lnk.display()));
        Ok(())
    };

    if choice.shortcut_desktop {
        apply_shortcut("shortcut-desktop", EffectKind::ShortcutDesktop, desktop_dir())?;
    }
    if choice.shortcut_start_menu {
        apply_shortcut(
            "shortcut-start-menu",
            EffectKind::ShortcutStartMenu,
            start_menu_programs_dir(),
        )?;
    }

    if choice.add_to_path
        && let Some(path_spec) = &spec.add_to_path
    {
        let bin_dir = base.join("bin");
        fs::create_dir_all(&bin_dir)?;
        let mut any_shim = false;
        for cmd in &path_spec.commands {
            let exe_name = if cmd.to_ascii_lowercase().ends_with(".exe") {
                cmd.clone()
            } else {
                format!("{cmd}.exe")
            };
            let stem = exe_name.strip_suffix(".exe").unwrap_or(&exe_name);
            let shim_path = bin_dir.join(&exe_name);
            let cfg_path = bin_dir.join(format!("{stem}.unpm-target"));
            if shim_path.exists() || cfg_path.exists() {
                notes.push(format!("add-to-path skipped (collision): {exe_name}"));
                continue;
            }
            let target_file = install_root.join(&exe_name);
            if !target_file.is_file() {
                notes.push(format!("add-to-path skipped (missing): {exe_name}"));
                continue;
            }
            let mut rec = SideEffectRecord {
                id: format!("shim-{stem}"),
                placement_id,
                logical_root: install_root.to_path_buf(),
                kind: EffectKind::PathShim,
                target_path: shim_path.clone(),
                sha256: String::new(),
                preexisting: false,
                shared: false,
                phase: EffectPhase::Planned,
            };
            records.push(rec.clone());
            ledger.save(product_id, &logical, &records)?;
            rec.phase = EffectPhase::Applying;
            *records.last_mut().unwrap() = rec.clone();
            ledger.save(product_id, &logical, &records)?;

            let cfg_bytes = serde_json::to_vec(&serde_json::json!({
                "schema": 1,
                "target": target_file,
            }))?;
            fs::File::create_new(&cfg_path)?.write_all(&cfg_bytes)?;
            fs::File::create_new(&shim_path)?.write_all(SHIM_BYTES)?;
            rec.sha256 = sha256_bytes(SHIM_BYTES);
            rec.phase = EffectPhase::Applied;
            *records.last_mut().unwrap() = rec;
            ledger.save(product_id, &logical, &records)?;
            any_shim = true;
            notes.push(format!("add-to-path: {exe_name}"));
        }
        if any_shim {
            let preexisting = update_hkcu_path(&bin_dir, true)?;
            let bin_sha = sha256_bytes(bin_dir.to_string_lossy().as_bytes());
            records.push(SideEffectRecord {
                id: "user-path".into(),
                placement_id,
                logical_root: install_root.to_path_buf(),
                kind: EffectKind::UserPathEntry,
                target_path: bin_dir,
                sha256: bin_sha,
                preexisting,
                shared: true,
                phase: EffectPhase::Applied,
            });
            ledger.save(product_id, &logical, &records)?;
        }
    }

    if choice.open_manual
        && let Some(manual) = &spec.open_manual
    {
        open_https(&manual.url)?;
        notes.push(format!("open-manual: {}", manual.url));
    }

    if choice.launch && LaunchMode::for_product(product_id) == LaunchMode::Application {
        Command::new(&target_exe)
            .current_dir(install_root)
            .spawn()?;
        notes.push(format!("launch: {executable}"));
    }

    Ok(notes)
}

#[cfg(windows)]
pub fn cleanup_placement(
    base: &Path,
    product_id: &str,
    placement_id: u32,
    install_root: &Path,
) -> Result<Vec<String>> {
    let ledger = LedgerStore::new(base);
    let logical = LogicalRoot(install_root.to_path_buf());
    let mut records = ledger.load(product_id, &logical)?;
    let bin_dir = base.join("bin");
    let mut allowed = vec![bin_dir.clone()];
    if let Ok(d) = desktop_dir() {
        allowed.push(d);
    }
    if let Ok(s) = start_menu_programs_dir() {
        allowed.push(s);
    }
    let other_shims = ledger.has_other_path_shims(placement_id)?;
    let mut notes = Vec::new();
    for rec in &mut records {
        if !matches!(rec.phase, EffectPhase::Applying | EffectPhase::Applied) {
            continue;
        }
        let current_sha = if rec.kind == EffectKind::UserPathEntry {
            Some(rec.sha256.clone())
        } else if rec.target_path.is_file() {
            sha256_file(&rec.target_path).ok()
        } else {
            None
        };
        let decision = verify_ownership_for_removal(
            rec,
            current_sha.as_deref(),
            &allowed,
            rec.kind == EffectKind::UserPathEntry && other_shims,
        );
        match decision {
            RemovalDecision::Remove => {
                rec.phase = EffectPhase::Removing;
                if rec.kind == EffectKind::UserPathEntry {
                    update_hkcu_path(&rec.target_path, false)?;
                } else {
                    if rec.kind == EffectKind::PathShim
                        && let Some(stem) = rec.target_path.file_stem()
                    {
                        let _ = fs::remove_file(
                            rec.target_path.with_file_name(format!("{}.unpm-target", stem.to_string_lossy())),
                        );
                    }
                    let _ = fs::remove_file(&rec.target_path);
                }
                rec.phase = EffectPhase::Removed;
                notes.push(format!("removed: {}", rec.id));
            }
            RemovalDecision::AlreadyGone => {
                rec.phase = EffectPhase::Removed;
            }
            other => {
                rec.phase = EffectPhase::Skipped;
                notes.push(format!("skipped ({other:?}): {}", rec.id));
            }
        }
    }
    ledger.save(product_id, &logical, &records)?;
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_entry_append_and_remove_preserves_existing() {
        let cur = r"%USERPROFILE%\bin;C:\Tools\Git\cmd";
        let (added, pre) = append_path_entry(cur, r"C:\Apps\UNPM\bin");
        assert!(!pre);
        assert_eq!(added, r"%USERPROFILE%\bin;C:\Tools\Git\cmd;C:\Apps\UNPM\bin");
        let (dup, pre2) = append_path_entry(&added, r"c:\apps\unpm\bin\");
        assert!(pre2);
        assert_eq!(dup, added);
        let removed = remove_path_entry(&added, r"C:\Apps\UNPM\bin");
        assert_eq!(removed, cur);
    }

    #[test]
    fn shortcut_collision_safe_naming() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("CopyA");
        fs::create_dir_all(&root).unwrap();
        let first = collision_safe_lnk_path(tmp.path(), "Demo:App?", &root);
        assert_eq!(first.file_name().unwrap(), "Demo_App_.lnk");
        fs::write(&first, b"existing").unwrap();
        let second = collision_safe_lnk_path(tmp.path(), "Demo:App?", &root);
        assert_eq!(second.file_name().unwrap(), "Demo_App_ (CopyA).lnk");
    }

    #[test]
    fn choice_defaults_and_clamp() {
        let spec = PostProcess {
            shortcut_desktop: PostProcessMode::On,
            shortcut_start_menu: PostProcessMode::Optional,
            launch: PostProcessMode::Off,
            open_manual: None,
            add_to_path: None,
        };
        let mut c = PostProcessChoice::defaults_for(&spec);
        assert!(c.shortcut_desktop);
        assert!(!c.shortcut_start_menu);
        assert!(!c.launch);
        c.shortcut_desktop = false;
        c.launch = true;
        c.clamp_to(&spec);
        assert!(c.shortcut_desktop);
        assert!(!c.launch);
    }
}
