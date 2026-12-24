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
        CurrentArtifactState, EffectKind, EffectPhase, LedgerStore, RemovalDecision,
        SideEffectRecord, verify_artifact_removal,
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

    /// Enforce `Off => false`. `On` defaults to true in `defaults_for` but remains user-toggleable.
    pub fn clamp_to(&mut self, spec: &PostProcess) {
        if spec.shortcut_desktop == PostProcessMode::Off {
            self.shortcut_desktop = false;
        }
        if spec.shortcut_start_menu == PostProcessMode::Off {
            self.shortcut_start_menu = false;
        }
        if spec.add_to_path.as_ref().map(|a| a.mode).unwrap_or_default() == PostProcessMode::Off {
            self.add_to_path = false;
        }
        if spec.open_manual.as_ref().map(|m| m.mode).unwrap_or_default() == PostProcessMode::Off {
            self.open_manual = false;
        }
        if spec.launch == PostProcessMode::Off {
            self.launch = false;
        }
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

fn norm_u16_path(seg: &[u16]) -> Vec<u16> {
    let mut start = 0;
    let mut end = seg.len();
    while start < end && (seg[start] == b' ' as u16 || seg[start] == b'\t' as u16) {
        start += 1;
    }
    while end > start
        && matches!(
            seg[end - 1],
            x if x == b' ' as u16 || x == b'\t' as u16 || x == b'\\' as u16 || x == b'/' as u16
        )
    {
        end -= 1;
    }
    seg[start..end]
        .iter()
        .map(|&c| {
            if (b'A' as u16..=b'Z' as u16).contains(&c) {
                c + 32
            } else {
                c
            }
        })
        .collect()
}

/// Lossless UTF-16 PATH append preserving existing order, empty segments, and unpaired surrogates.
/// Returns `(next_utf16_no_nul, preexisting)`.
pub fn append_path_u16(current: &[u16], bin_dir: &[u16]) -> (Vec<u16>, bool) {
    let want = norm_u16_path(bin_dir);
    let semi = b';' as u16;
    if current
        .split(|&c| c == semi)
        .any(|seg| !seg.is_empty() && norm_u16_path(seg) == want)
    {
        return (current.to_vec(), true);
    }
    let mut out = current.to_vec();
    if !out.is_empty() && *out.last().unwrap() != semi {
        out.push(semi);
    }
    out.extend_from_slice(bin_dir);
    (out, false)
}

/// Lossless UTF-16 PATH removal targeting ONLY matching `bin_dir` segments.
pub fn remove_path_u16(current: &[u16], bin_dir: &[u16]) -> Vec<u16> {
    let want = norm_u16_path(bin_dir);
    let semi = b';' as u16;
    let mut out = Vec::with_capacity(current.len());
    let mut first = true;
    for seg in current.split(|&c| c == semi) {
        if !seg.is_empty() && norm_u16_path(seg) == want {
            continue;
        }
        if !first {
            out.push(semi);
        }
        first = false;
        out.extend_from_slice(seg);
    }
    out
}

/// Pure testable helper: appends `bin_dir` to a `;`-separated Windows PATH value
/// if not already present (case-insensitive, trailing-backslash normalized).
/// Returns `(updated_value, preexisting)`.
pub fn append_path_entry(current: &str, bin_dir: &str) -> (String, bool) {
    let c: Vec<u16> = current.encode_utf16().collect();
    let b: Vec<u16> = bin_dir.encode_utf16().collect();
    let (next, pre) = append_path_u16(&c, &b);
    (String::from_utf16_lossy(&next), pre)
}

/// Pure testable helper: removes `bin_dir` from a `;`-separated Windows PATH value.
pub fn remove_path_entry(current: &str, bin_dir: &str) -> String {
    let c: Vec<u16> = current.encode_utf16().collect();
    let b: Vec<u16> = bin_dir.encode_utf16().collect();
    String::from_utf16_lossy(&remove_path_u16(&c, &b))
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
fn read_hkcu_path_raw(
    hkey: windows_sys::Win32::System::Registry::HKEY,
    valname: &[u16],
) -> Result<(Vec<u16>, u32)> {
    use windows_sys::Win32::System::Registry::{REG_EXPAND_SZ, REG_SZ, RegQueryValueExW};
    const ERROR_FILE_NOT_FOUND: u32 = 2;
    let mut reg_type: u32 = 0;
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
    if qrc == ERROR_FILE_NOT_FOUND {
        return Ok((Vec::new(), REG_EXPAND_SZ));
    }
    ensure!(
        qrc == 0,
        "failed to query HKCU\\Environment\\Path (err {qrc}); leaving PATH unchanged"
    );
    ensure!(
        reg_type == REG_SZ || reg_type == REG_EXPAND_SZ,
        "unsupported HKCU\\Environment\\Path registry type {reg_type}; leaving PATH unchanged"
    );
    if byte_len == 0 {
        return Ok((Vec::new(), reg_type));
    }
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
    ensure!(
        qrc2 == 0,
        "failed to read HKCU\\Environment\\Path (err {qrc2}); leaving PATH unchanged"
    );
    ensure!(
        reg_type == REG_SZ || reg_type == REG_EXPAND_SZ,
        "unsupported HKCU\\Environment\\Path registry type {reg_type}; leaving PATH unchanged"
    );
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    buf.truncate(end);
    Ok((buf, reg_type))
}

#[cfg(windows)]
fn update_hkcu_path(bin_dir: &Path, add: bool) -> Result<bool> {
    use windows_sys::Win32::{
        System::Registry::{
            HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, RegCloseKey, RegOpenKeyExW, RegSetValueExW,
        },
        UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE},
    };
    fn wide_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
    let subkey = wide_z("Environment");
    let valname = wide_z("Path");
    let bin_u16: Vec<u16> = bin_dir.to_string_lossy().encode_utf16().collect();
    let mut hkey = std::ptr::null_mut();
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ | KEY_WRITE, &mut hkey) };
    ensure!(rc == 0, "failed to open HKCU\\Environment (err {rc})");

    let res = (|| -> Result<bool> {
        for _attempt in 0..3 {
            let (current, preserve_type) = read_hkcu_path_raw(hkey, &valname)?;
            let (next, preexisting) = if add {
                append_path_u16(&current, &bin_u16)
            } else {
                (remove_path_u16(&current, &bin_u16), false)
            };
            if next == current {
                return Ok(preexisting);
            }
            // Re-read right before writing to avoid clobbering concurrent changes.
            let (verify, verify_type) = read_hkcu_path_raw(hkey, &valname)?;
            if verify != current || verify_type != preserve_type {
                continue;
            }
            let mut encoded = next;
            encoded.push(0);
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
            ensure!(src == 0, "failed to write HKCU\\Environment\\Path (err {src})");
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
            return Ok(preexisting);
        }
        anyhow::bail!("HKCU\\Environment\\Path changed concurrently; aborted to preserve user settings")
    })();
    unsafe { RegCloseKey(hkey) };
    res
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
    let mut records = ledger
        .load(product_id, &logical)
        .context("cannot read side-effects ledger; aborting to preserve existing records")?;
    let mut notes = Vec::new();
    let target_exe = install_root.join(executable);

    let mut apply_shortcut = |id: &str, kind: EffectKind, dir_res: Result<PathBuf>| -> Result<()> {
        let dir = dir_res?;
        fs::create_dir_all(&dir)?;
        let lnk = collision_safe_lnk_path(&dir, product_name, install_root);
        let tmp_dir = tempfile::tempdir_in(&dir)?;
        let tmp_lnk = tmp_dir.path().join("staged.lnk");
        create_shortcut_lnk(&tmp_lnk, &target_exe, install_root, product_name)?;
        let lnk_sha = sha256_file(&tmp_lnk)?;
        let mut rec = SideEffectRecord {
            id: id.into(),
            placement_id,
            logical_root: install_root.to_path_buf(),
            kind,
            target_path: lnk.clone(),
            sha256: lnk_sha,
            preexisting: false,
            shared: false,
            phase: EffectPhase::Applying,
        };
        records.push(rec.clone());
        ledger.save(product_id, &logical, &records)?;
        fs::rename(&tmp_lnk, &lnk).map_err(|e| {
            rec.phase = EffectPhase::Failed;
            *records.last_mut().unwrap() = rec.clone();
            let _ = ledger.save(product_id, &logical, &records);
            e
        })?;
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
            let cfg_bytes = serde_json::to_vec(&serde_json::json!({
                "schema": 1,
                "root": install_root,
                "target": target_file,
            }))?;
            let cfg_sha = sha256_bytes(&cfg_bytes);
            let shim_sha = sha256_bytes(SHIM_BYTES);

            let mut cfg_rec = SideEffectRecord {
                id: format!("shim-cfg-{stem}"),
                placement_id,
                logical_root: install_root.to_path_buf(),
                kind: EffectKind::PathShimConfig,
                target_path: cfg_path.clone(),
                sha256: cfg_sha,
                preexisting: false,
                shared: false,
                phase: EffectPhase::Applying,
            };
            let mut shim_rec = SideEffectRecord {
                id: format!("shim-{stem}"),
                placement_id,
                logical_root: install_root.to_path_buf(),
                kind: EffectKind::PathShim,
                target_path: shim_path.clone(),
                sha256: shim_sha,
                preexisting: false,
                shared: false,
                phase: EffectPhase::Applying,
            };
            records.push(cfg_rec.clone());
            records.push(shim_rec.clone());
            ledger.save(product_id, &logical, &records)?;

            let cfg_idx = records.len() - 2;
            let shim_idx = records.len() - 1;
            fs::File::create_new(&cfg_path)?.write_all(&cfg_bytes)?;
            cfg_rec.phase = EffectPhase::Applied;
            records[cfg_idx] = cfg_rec;
            ledger.save(product_id, &logical, &records)?;

            if let Err(e) = fs::File::create_new(&shim_path).and_then(|mut f| f.write_all(SHIM_BYTES)) {
                let _ = fs::remove_file(&cfg_path);
                shim_rec.phase = EffectPhase::Failed;
                records[shim_idx] = shim_rec;
                let _ = ledger.save(product_id, &logical, &records);
                return Err(e.into());
            }
            shim_rec.phase = EffectPhase::Applied;
            records[shim_idx] = shim_rec;
            ledger.save(product_id, &logical, &records)?;
            any_shim = true;
            notes.push(format!("add-to-path: {exe_name}"));
        }
        if any_shim {
            let preexisting = update_hkcu_path(&bin_dir, true)?;
            ledger.record_shared_path_holder(&bin_dir, placement_id, !preexisting)?;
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
    let other_shims = ledger.has_other_path_shims(placement_id, install_root)?;
    let mut notes = Vec::new();
    let len = records.len();
    for idx in 0..len {
        if !matches!(
            records[idx].phase,
            EffectPhase::Applying | EffectPhase::Applied | EffectPhase::Failed
        ) {
            continue;
        }
        if records[idx].kind == EffectKind::UserPathEntry {
            // Legacy 2.3.0/2.4.0 per-placement UserPathEntry records are now superseded by shared-path.json.
            records[idx].phase = EffectPhase::Removed;
            continue;
        }
        let current = match records[idx].target_path.symlink_metadata() {
            Ok(m) if m.is_file() && !m.file_type().is_symlink() => match fs::read(&records[idx].target_path) {
                Ok(b) => CurrentArtifactState::Present(sha256_bytes(&b)),
                Err(_) => CurrentArtifactState::Unreadable,
            },
            Ok(_) => CurrentArtifactState::Unreadable,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => CurrentArtifactState::Missing,
            Err(_) => CurrentArtifactState::Unreadable,
        };
        let decision = verify_artifact_removal(&records[idx], &current, &allowed, false);
        match decision {
            RemovalDecision::Remove => {
                records[idx].phase = EffectPhase::Removing;
                let id_copy = records[idx].id.clone();
                let target_copy = records[idx].target_path.clone();
                ledger.save(product_id, &logical, &records)?;
                match fs::remove_file(&target_copy) {
                    Ok(()) => {
                        records[idx].phase = EffectPhase::Removed;
                        notes.push(format!("removed: {id_copy}"));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        records[idx].phase = EffectPhase::Removed;
                    }
                    Err(e) => {
                        records[idx].phase = EffectPhase::Failed;
                        notes.push(format!("failed ({e}): {id_copy}"));
                    }
                }
            }
            RemovalDecision::AlreadyGone => {
                records[idx].phase = EffectPhase::Removed;
            }
            other => {
                records[idx].phase = EffectPhase::Skipped;
                notes.push(format!("skipped ({other:?}): {}", records[idx].id));
            }
        }
    }
    ledger.save(product_id, &logical, &records)?;
    if let Some(rm_bin) = ledger.release_shared_path_holder(placement_id)? {
        if !other_shims {
            update_hkcu_path(&rm_bin, false)?;
            notes.push("removed: user-path".into());
        }
    }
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
        // On remains user-toggleable; Off is strictly clamped to false.
        c.shortcut_desktop = false;
        c.launch = true;
        c.clamp_to(&spec);
        assert!(!c.shortcut_desktop);
        assert!(!c.launch);
    }

    #[test]
    fn path_u16_preserves_empty_segments_and_order() {
        let cur: Vec<u16> = r"C:\A;;C:\B;".encode_utf16().collect();
        let bin: Vec<u16> = r"C:\UNPM\bin".encode_utf16().collect();
        let (added, pre) = append_path_u16(&cur, &bin);
        assert!(!pre);
        assert_eq!(String::from_utf16_lossy(&added), r"C:\A;;C:\B;C:\UNPM\bin");
        let removed = remove_path_u16(&added, &bin);
        assert_eq!(String::from_utf16_lossy(&removed), r"C:\A;;C:\B");
    }
}
