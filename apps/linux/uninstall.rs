//! Fail-closed FreeDesktop Trash removal for GNU/Linux UNPM installations.
//! Never falls back to permanent deletion (`remove_dir_all` is intentionally absent).
#![forbid(unsafe_code)]

use anyhow::{Context, Result, bail, ensure};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::{
    fs::{self, File},
    io::Write,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use unpm_engine::{
    paths::UserPaths,
    uninstall::{TrashValidationContext, validate_trash_target},
};

fn percent_encode_path(path: &Path) -> String {
    let mut out = String::new();
    for &b in path.as_os_str().as_encoded_bytes() {
        let safe = b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~');
        if safe {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn utc_rfc3339_basic(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let h = rem / 3600;
    let m = (rem % 3600) / 60;
    let s = rem % 60;
    // Howard Hinnant's civil-from-days algorithm
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if mo <= 2 { y + 1 } else { y };
    format!("{yr:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}")
}

fn trash_root(paths: &UserPaths) -> PathBuf {
    paths
        .data_dir
        .parent()
        .map(|p| p.join("Trash"))
        .unwrap_or_else(|| paths.data_dir.join("Trash"))
}

pub fn move_dir_to_trash(paths: &UserPaths, target: &Path) -> Result<PathBuf> {
    let trash = trash_root(paths);
    let files_dir = trash.join("files");
    let info_dir = trash.join("info");
    fs::create_dir_all(&files_dir)?;
    fs::create_dir_all(&info_dir)?;
    let _ = fs::set_permissions(&trash, fs::Permissions::from_mode(0o700));
    let _ = fs::set_permissions(&files_dir, fs::Permissions::from_mode(0o700));
    let _ = fs::set_permissions(&info_dir, fs::Permissions::from_mode(0o700));

    let t_meta = target.symlink_metadata()?;
    let f_meta = files_dir.symlink_metadata()?;
    ensure!(
        t_meta.dev() == f_meta.dev(),
        "cross-filesystem trash move refused; files preserved"
    );

    let base_name = target
        .file_name()
        .context("trash target missing file name")?
        .to_string_lossy()
        .to_string();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let encoded = percent_encode_path(target);
    let info_body = format!(
        "[Trash Info]\nPath={encoded}\nDeletionDate={}\n",
        utc_rfc3339_basic(now)
    );

    for n in 1..=999 {
        let cand = if n == 1 {
            base_name.clone()
        } else {
            format!("{base_name}-{n}")
        };
        let info_path = info_dir.join(format!("{cand}.trashinfo"));
        let mut f = match File::create_new(&info_path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        };
        f.set_permissions(fs::Permissions::from_mode(0o600))?;
        f.write_all(info_body.as_bytes())?;
        f.sync_all()?;

        let dest = files_dir.join(&cand);
        match renameat_with(CWD, target, CWD, &dest, RenameFlags::NOREPLACE) {
            Ok(()) => {
                if let Ok(d) = File::open(&files_dir) {
                    let _ = d.sync_all();
                }
                return Ok(dest);
            }
            Err(e) => {
                let _ = fs::remove_file(&info_path);
                return Err(e).context("atomic Trash rename failed; files preserved");
            }
        }
    }
    bail!("could not allocate collision-free Trash entry name; files preserved")
}

pub fn validate_target_only(
    paths: &UserPaths,
    target: &Path,
    other_placements: &[PathBuf],
) -> Result<()> {
    let has_managed_marker = crate::backend::inspect_any(target, false).is_ok();
    let has_active_transaction = target
        .join(".unpm-transaction")
        .try_exists()
        .unwrap_or(true)
        || target.join(".unpm-service").try_exists().unwrap_or(true);
    let mut forbidden_roots = vec![
        paths.config_dir.clone(),
        paths.data_dir.clone(),
        paths.data_dir.join("apps"),
        paths.cache_dir.clone(),
        paths.state_dir.clone(),
    ];
    if let Some(p) = paths.data_dir.parent() {
        forbidden_roots.push(p.to_path_buf());
    }
    if let Some(h) = std::env::var_os("HOME") {
        forbidden_roots.push(PathBuf::from(h));
    }
    let self_exe_dir = std::env::current_exe()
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

pub fn validate_and_trash(
    paths: &UserPaths,
    target: &Path,
    other_placements: &[PathBuf],
) -> Result<PathBuf> {
    validate_target_only(paths, target, other_placements)?;
    move_dir_to_trash(paths, target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freedesktop_trash_move_creates_trashinfo_and_handles_collisions() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let data_home = tmp.path().join("xdg-data");
        let paths = UserPaths {
            config_dir: tmp.path().join("xdg-cfg/un-packagemanager"),
            data_dir: data_home.join("un-packagemanager"),
            cache_dir: tmp.path().join("xdg-cache/un-packagemanager"),
            state_dir: tmp.path().join("xdg-state/un-packagemanager"),
            runtime_dir: None,
            legacy_config_dir: None,
            legacy_data_dir: None,
        };
        let app1 = paths.data_dir.join("apps/DemoApp");
        fs::create_dir_all(&app1)?;
        fs::write(app1.join("marker.txt"), b"one")?;

        let moved1 = move_dir_to_trash(&paths, &app1)?;
        assert!(!app1.exists());
        assert!(moved1.join("marker.txt").is_file());
        let info1 = data_home.join("Trash/info/DemoApp.trashinfo");
        let body1 = fs::read_to_string(&info1)?;
        assert!(body1.starts_with("[Trash Info]\nPath="));
        assert!(body1.contains("DeletionDate="));

        // Second folder with same name gets collision-safe suffix
        fs::create_dir_all(&app1)?;
        fs::write(app1.join("marker.txt"), b"two")?;
        let moved2 = move_dir_to_trash(&paths, &app1)?;
        assert!(moved2.file_name().unwrap() == "DemoApp-2");
        assert!(data_home.join("Trash/info/DemoApp-2.trashinfo").is_file());
        Ok(())
    }

    #[test]
    fn refuses_nested_or_unmanaged_target() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let data_home = tmp.path().join("xdg-data");
        let paths = UserPaths {
            config_dir: tmp.path().join("xdg-cfg/un-packagemanager"),
            data_dir: data_home.join("un-packagemanager"),
            cache_dir: tmp.path().join("xdg-cache/un-packagemanager"),
            state_dir: tmp.path().join("xdg-state/un-packagemanager"),
            runtime_dir: None,
            legacy_config_dir: None,
            legacy_data_dir: None,
        };
        let app = paths.data_dir.join("apps/Unmanaged");
        fs::create_dir_all(&app)?;
        assert!(validate_target_only(&paths, &app, &[]).is_err());
        assert!(app.is_dir());
        Ok(())
    }
}
