//! Fail-closed Recycle Bin removal for Windows UNPM installations.
//! Never falls back to permanent deletion (`remove_dir_all` is intentionally absent).
use anyhow::{Context, Result, bail, ensure};
use std::path::{Path, PathBuf};
use unpm_engine::uninstall::{TrashValidationContext, validate_trash_target};

fn display_win_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    if let Some(net) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{net}")
    } else {
        s.strip_prefix(r"\\?\").unwrap_or(&s).to_owned()
    }
}

fn is_unc_path(clean: &str) -> bool {
    clean.starts_with(r"\\")
}

#[cfg(windows)]
fn ensure_fixed_drive(clean: &str) -> Result<()> {
    ensure!(
        !is_unc_path(clean),
        "network (UNC) paths cannot be moved to the Recycle Bin; files preserved"
    );
    let bytes = clean.as_bytes();
    ensure!(
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/'),
        "unsupported path for Recycle Bin: {clean}"
    );
    let root: Vec<u16> = format!("{}:\\", clean.chars().next().unwrap().to_ascii_uppercase())
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    const DRIVE_FIXED: u32 = 3;
    let dtype = unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) };
    ensure!(
        dtype == DRIVE_FIXED,
        "Recycle Bin is unavailable on non-fixed drive (type {dtype}); files preserved"
    );
    Ok(())
}

#[cfg(windows)]
pub fn move_dir_to_recycle_bin(path: &Path) -> Result<()> {
    use windows::{
        Win32::{
            System::Com::{
                CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
                CoInitializeEx, CoUninitialize,
            },
            UI::Shell::{
                FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOFX_RECYCLEONDELETE,
                FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName,
            },
        },
        core::HSTRING,
    };
    let clean = display_win_path(path);
    ensure_fixed_drive(&clean)?;

    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let need_uninit = hr.is_ok();
        let res = (|| -> Result<()> {
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)
                .context("cannot create IFileOperation")?;
            let flags = FOF_ALLOWUNDO
                | FOF_NOCONFIRMATION
                | FOF_NOERRORUI
                | FOF_SILENT
                | FOFX_RECYCLEONDELETE;
            op.SetOperationFlags(flags)
                .context("cannot configure Recycle Bin operation flags")?;
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(clean.as_str()), None)
                .with_context(|| format!("cannot open shell item for {clean}"))?;
            op.DeleteItem(&item, None)
                .context("cannot queue Recycle Bin deletion")?;
            op.PerformOperations()
                .context("Recycle Bin move failed (disabled or quota exceeded); files preserved")?;
            if op.GetAnyOperationsAborted()?.as_bool() {
                bail!("Recycle Bin move was aborted; files preserved");
            }
            Ok(())
        })();
        if need_uninit {
            CoUninitialize();
        }
        res?;
    }
    ensure!(
        !path.exists(),
        "directory still exists after Recycle Bin operation; library entry preserved"
    );
    Ok(())
}

pub fn validate_target_only(
    base: &Path,
    target: &Path,
    other_placements: &[PathBuf],
) -> Result<()> {
    let meta_path = target.join(crate::portable::META);
    let has_managed_marker = meta_path.is_file();
    let has_active_transaction = target.join(".unpm-transaction").try_exists().unwrap_or(true);
    let mut forbidden_roots = vec![base.to_path_buf(), base.join("Apps")];
    if let Some(p) = std::env::var_os("USERPROFILE") {
        forbidden_roots.push(PathBuf::from(p));
    }
    if let Some(p) = std::env::var_os("LOCALAPPDATA") {
        forbidden_roots.push(PathBuf::from(p));
    }
    let self_exe_dir = crate::self_update::launcher()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let ctx = TrashValidationContext {
        target,
        self_exe_dir: self_exe_dir.as_deref(),
        other_placements,
        forbidden_roots: &forbidden_roots,
        has_managed_marker,
        has_active_transaction,
    };
    validate_trash_target(&ctx).map_err(anyhow::Error::from)
}

#[cfg(windows)]
pub fn validate_and_trash(
    base: &Path,
    target: &Path,
    other_placements: &[PathBuf],
) -> Result<()> {
    validate_target_only(base, target, other_placements)?;
    move_dir_to_recycle_bin(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn rejects_unc_and_unmanaged_dir_without_deleting() {
        assert!(is_unc_path(r"\\server\share\App"));
        assert!(!is_unc_path(r"C:\Apps\Demo"));
        #[cfg(windows)]
        assert!(ensure_fixed_drive(r"\\server\share\App").is_err());

        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("UNPM");
        let app = base.join("Apps").join("Unmanaged");
        fs::create_dir_all(&app).unwrap();
        assert!(validate_target_only(&base, &app, &[]).is_err());
        assert!(app.is_dir());
    }

    #[test]
    fn validate_blocks_nested_placement() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("UNPM");
        let outer = base.join("Apps").join("Outer");
        let inner = outer.join("Inner");
        fs::create_dir_all(&inner).unwrap();
        fs::write(outer.join(crate::portable::META), b"{}").unwrap();
        fs::write(inner.join(crate::portable::META), b"{}").unwrap();

        assert!(validate_target_only(&base, &outer, std::slice::from_ref(&inner)).is_err());
        assert!(validate_target_only(&base, &inner, std::slice::from_ref(&outer)).is_err());
        assert!(outer.is_dir() && inner.is_dir());
    }
}
