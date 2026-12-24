//! Standard declarative post-process actions and two-phase ledger execution (GNU/Linux).
use crate::{
    backend::{self, LinuxSpec},
    catalog_data::{LaunchMode, PostProcess, PostProcessMode},
};
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
};
use unpm_engine::{
    backend::{ProcessRunner, ShellIntegration},
    ledger::{
        CurrentArtifactState, EffectKind, EffectPhase, LedgerStore, RemovalDecision,
        SideEffectRecord, verify_artifact_removal,
    },
    paths::UserPaths,
    placement::{ActiveRoot, LogicalRoot},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PostProcessChoice {
    pub shortcut_desktop: bool,
    pub shortcut_start_menu: bool,
    pub add_to_path: bool,
    pub open_manual: bool,
    pub launch: bool,
}

impl PostProcessChoice {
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

fn sha256_bytes(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

fn desktop_file_body(name: &str, exec_path: &Path) -> String {
    let escaped_name = name.replace(['\r', '\n'], " ");
    let escaped_exec = crate::self_install::escape_desktop_exec_arg(&exec_path.display().to_string());
    format!(
        "[Desktop Entry]\nType=Application\nName={escaped_name}\nExec={escaped_exec}\nTerminal=false\n"
    )
}

fn desktop_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|s| !s.is_empty())
        .map(|h| PathBuf::from(h).join("Desktop"))
}

fn applications_dir(paths: &UserPaths) -> Option<PathBuf> {
    paths.data_dir.parent().map(|d| d.join("applications"))
}

fn local_bin_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|s| !s.is_empty())
        .map(|h| PathBuf::from(h).join(".local").join("bin"))
}

#[allow(clippy::too_many_arguments)]
pub fn apply(
    paths: &UserPaths,
    spec: &LinuxSpec,
    product_name: &str,
    placement_id: u32,
    logical_root: &Path,
    post: &PostProcess,
    choice: PostProcessChoice,
) -> Result<Vec<String>> {
    let mut choice = choice;
    choice.clamp_to(post);
    let ledger = LedgerStore::new(&paths.data_dir);
    let logical = LogicalRoot(logical_root.to_path_buf());
    let mut records = ledger.load(&spec.id, &logical)?;
    let mut notes = Vec::new();
    let current_exec = logical_root.join("current").join(&spec.launch);

    let mut write_desktop = |id: &str, kind: EffectKind, dir_opt: Option<PathBuf>, mode: u32| -> Result<()> {
        let Some(dir) = dir_opt else {
            return Ok(());
        };
        fs::create_dir_all(&dir)?;
        let path = dir.join(format!("unpm-{}-{placement_id}.desktop", spec.id));
        if path.symlink_metadata().is_ok() {
            notes.push(format!("{id} skipped (collision): {}", path.display()));
            return Ok(());
        }
        let content = desktop_file_body(product_name, &current_exec);
        let mut rec = SideEffectRecord {
            id: id.into(),
            placement_id,
            logical_root: logical_root.to_path_buf(),
            kind,
            target_path: path.clone(),
            sha256: sha256_bytes(content.as_bytes()),
            preexisting: false,
            shared: false,
            phase: EffectPhase::Planned,
        };
        records.push(rec.clone());
        ledger.save(&spec.id, &logical, &records)?;
        rec.phase = EffectPhase::Applying;
        *records.last_mut().unwrap() = rec.clone();
        ledger.save(&spec.id, &logical, &records)?;
        let mut f = fs::File::create_new(&path)?;
        f.write_all(content.as_bytes())?;
        f.set_permissions(fs::Permissions::from_mode(mode))?;
        f.sync_all()?;
        rec.phase = EffectPhase::Applied;
        *records.last_mut().unwrap() = rec;
        ledger.save(&spec.id, &logical, &records)?;
        notes.push(format!("{id}: {}", path.display()));
        Ok(())
    };

    if choice.shortcut_desktop {
        write_desktop("shortcut-desktop", EffectKind::ShortcutDesktop, desktop_dir(), 0o755)?;
    }
    if choice.shortcut_start_menu {
        write_desktop(
            "shortcut-start-menu",
            EffectKind::ShortcutStartMenu,
            applications_dir(paths),
            0o644,
        )?;
    }
    if choice.add_to_path
        && let Some(path_spec) = &post.add_to_path
        && let Some(bin_dir) = local_bin_dir()
    {
        fs::create_dir_all(&bin_dir)?;
        for cmd in &path_spec.commands {
            let link_path = bin_dir.join(cmd);
            if link_path.symlink_metadata().is_ok() {
                notes.push(format!("add-to-path skipped (collision): {cmd}"));
                continue;
            }
            // Symlink MUST target logical_root/current/<cmd>, never a versioned dir.
            let target = logical_root.join("current").join(cmd);
            let target_sha = sha256_bytes(target.as_os_str().as_encoded_bytes());
            let mut rec = SideEffectRecord {
                id: format!("shim-{cmd}"),
                placement_id,
                logical_root: logical_root.to_path_buf(),
                kind: EffectKind::PathShim,
                target_path: link_path.clone(),
                sha256: target_sha,
                preexisting: false,
                shared: false,
                phase: EffectPhase::Planned,
            };
            records.push(rec.clone());
            ledger.save(&spec.id, &logical, &records)?;
            rec.phase = EffectPhase::Applying;
            *records.last_mut().unwrap() = rec.clone();
            ledger.save(&spec.id, &logical, &records)?;
            symlink(&target, &link_path)?;
            rec.phase = EffectPhase::Applied;
            *records.last_mut().unwrap() = rec;
            ledger.save(&spec.id, &logical, &records)?;
            notes.push(format!("add-to-path: {}", link_path.display()));
        }
    }
    if choice.open_manual
        && let Some(manual) = &post.open_manual
    {
        let _ = backend::LinuxShell.open_https_url(&manual.url);
        notes.push(format!("open-manual: {}", manual.url));
    }
    if choice.launch && LaunchMode::for_product(&spec.id) == LaunchMode::Application {
        let active = ActiveRoot(logical_root.join("current"));
        let _ = backend::LinuxRunner.spawn_app(&active, &spec.launch);
        notes.push(format!("launch: {}", spec.launch));
    }
    Ok(notes)
}

pub fn cleanup_placement(
    paths: &UserPaths,
    product_id: &str,
    logical_root: &Path,
    allowed_override: Option<Vec<PathBuf>>,
) -> Result<Vec<String>> {
    let ledger = LedgerStore::new(&paths.data_dir);
    let logical = LogicalRoot(logical_root.to_path_buf());
    let mut records = ledger.load(product_id, &logical)?;
    let allowed = allowed_override.unwrap_or_else(|| {
        let mut roots = Vec::new();
        if let Some(d) = desktop_dir() {
            roots.push(d);
        }
        if let Some(a) = applications_dir(paths) {
            roots.push(a);
        }
        if let Some(b) = local_bin_dir() {
            roots.push(b);
        }
        roots
    });
    let mut notes = Vec::new();
    let len = records.len();
    for idx in 0..len {
        if !matches!(
            records[idx].phase,
            EffectPhase::Applying | EffectPhase::Applied | EffectPhase::Failed
        ) {
            continue;
        }
        let current = match records[idx].target_path.symlink_metadata() {
            Ok(m) if m.file_type().is_symlink() => fs::read_link(&records[idx].target_path)
                .map(|t| CurrentArtifactState::Present(sha256_bytes(t.as_os_str().as_encoded_bytes())))
                .unwrap_or(CurrentArtifactState::Unreadable),
            Ok(m) if m.is_file() => fs::read(&records[idx].target_path)
                .map(|b| CurrentArtifactState::Present(sha256_bytes(&b)))
                .unwrap_or(CurrentArtifactState::Unreadable),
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
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entry_and_symlink_ledger_roundtrip() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let data_dir = tmp.path().join("data");
        let apps_dir = tmp.path().join("apps");
        let bin_dir = tmp.path().join("bin");
        let logical = tmp.path().join("Demo");
        fs::create_dir_all(&data_dir)?;
        fs::create_dir_all(&apps_dir)?;
        fs::create_dir_all(&bin_dir)?;
        fs::create_dir_all(&logical)?;

        let paths = UserPaths {
            config_dir: tmp.path().join("cfg"),
            data_dir: data_dir.clone(),
            cache_dir: tmp.path().join("cache"),
            state_dir: tmp.path().join("state"),
            runtime_dir: None,
            legacy_config_dir: None,
            legacy_data_dir: None,
        };
        let desktop_path = apps_dir.join("unpm-demo-1.desktop");
        let content = desktop_file_body("Demo", &logical.join("current/demo"));
        fs::write(&desktop_path, &content)?;
        let link_path = bin_dir.join("demo");
        let target = logical.join("current/demo");
        symlink(&target, &link_path)?;

        let ledger = LedgerStore::new(&data_dir);
        let records = vec![
            SideEffectRecord {
                id: "shortcut-start-menu".into(),
                placement_id: 1,
                logical_root: logical.clone(),
                kind: EffectKind::ShortcutStartMenu,
                target_path: desktop_path.clone(),
                sha256: sha256_bytes(content.as_bytes()),
                preexisting: false,
                shared: false,
                phase: EffectPhase::Applied,
            },
            SideEffectRecord {
                id: "shim-demo".into(),
                placement_id: 1,
                logical_root: logical.clone(),
                kind: EffectKind::PathShim,
                target_path: link_path.clone(),
                sha256: sha256_bytes(target.as_os_str().as_encoded_bytes()),
                preexisting: false,
                shared: false,
                phase: EffectPhase::Applied,
            },
        ];
        ledger.save("demo", &LogicalRoot(logical.clone()), &records)?;

        // Modify symlink target -> cleanup must skip it while removing unmodified .desktop.
        fs::remove_file(&link_path)?;
        symlink(tmp.path().join("other/bin"), &link_path)?;
        let notes = cleanup_placement(&paths, "demo", &logical, Some(vec![apps_dir, bin_dir]))?;
        assert!(!desktop_path.exists());
        assert!(link_path.symlink_metadata().is_ok());
        assert!(notes.iter().any(|n| n.contains("SkipModifiedByUser")));
        Ok(())
    }
}
