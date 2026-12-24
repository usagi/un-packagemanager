//! Two-phase ownership side-effect ledger (`side-effects-v1`).
//! Tracks shortcuts, PATH shims/symlinks, and shared user PATH entries with
//! mandatory SHA-256 digests and allowed-root checks so cleanup never deletes
//! user-modified, preexisting, or shared-in-use artifacts.
use crate::{
    error::{EngineError, ErrorCode},
    placement::LogicalRoot,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EffectPhase {
    Planned,
    Applying,
    Applied,
    Removing,
    Removed,
    Skipped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EffectKind {
    ShortcutDesktop,
    ShortcutStartMenu,
    PathShim,
    UserPathEntry,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SideEffectRecord {
    pub id: String,
    pub placement_id: u32,
    pub logical_root: PathBuf,
    pub kind: EffectKind,
    pub target_path: PathBuf,
    pub sha256: String,
    pub preexisting: bool,
    pub shared: bool,
    pub phase: EffectPhase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemovalDecision {
    Remove,
    SkipPreexisting,
    SkipSharedInUse,
    SkipModifiedByUser,
    SkipOutsideAllowedRoot,
    AlreadyGone,
}

fn atomic_write(path: &Path, data: &[u8]) -> Result<(), EngineError> {
    let parent = path
        .parent()
        .ok_or_else(|| EngineError::new(ErrorCode::InvalidPath, "missing parent directory"))?;
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn canonical_key(product: &str, logical_root: &LogicalRoot) -> Result<String, EngineError> {
    let canonical = match logical_root.0.canonicalize() {
        Ok(p) => p,
        Err(e) if e.kind() == ErrorKind::NotFound => logical_root.0.clone(),
        Err(e) => return Err(e.into()),
    };
    let digest = hex::encode(Sha256::digest(canonical.as_os_str().as_encoded_bytes()));
    Ok(format!("{product}-{digest}.json"))
}

pub fn path_within_allowed_roots(target: &Path, allowed_roots: &[PathBuf]) -> bool {
    if !target.is_absolute() {
        return false;
    }
    let Some(parent) = target.parent() else {
        return false;
    };
    let Some(name) = target.file_name() else {
        return false;
    };
    let canon_parent = parent.canonicalize().unwrap_or_else(|_| parent.to_path_buf());
    let candidate = canon_parent.join(name);
    allowed_roots.iter().any(|root| {
        let canon_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        candidate.starts_with(&canon_root)
    })
}

pub fn verify_ownership_for_removal(
    record: &SideEffectRecord,
    current_sha256: Option<&str>,
    allowed_roots: &[PathBuf],
    shared_still_in_use: bool,
) -> RemovalDecision {
    if record.preexisting {
        return RemovalDecision::SkipPreexisting;
    }
    if record.shared && shared_still_in_use {
        return RemovalDecision::SkipSharedInUse;
    }
    if record.kind != EffectKind::UserPathEntry
        && !path_within_allowed_roots(&record.target_path, allowed_roots)
    {
        return RemovalDecision::SkipOutsideAllowedRoot;
    }
    let Some(actual) = current_sha256 else {
        return RemovalDecision::AlreadyGone;
    };
    if record.sha256.len() != 64 || !actual.eq_ignore_ascii_case(&record.sha256) {
        return RemovalDecision::SkipModifiedByUser;
    }
    RemovalDecision::Remove
}

pub struct LedgerStore {
    dir: PathBuf,
}

impl LedgerStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("side-effects-v1"),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path_for(&self, product: &str, logical_root: &LogicalRoot) -> Result<PathBuf, EngineError> {
        Ok(self.dir.join(canonical_key(product, logical_root)?))
    }

    pub fn load(
        &self,
        product: &str,
        logical_root: &LogicalRoot,
    ) -> Result<Vec<SideEffectRecord>, EngineError> {
        let p = self.path_for(product, logical_root)?;
        match fs::read(&p) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| EngineError::new(ErrorCode::CorruptConfig, e.to_string())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(
        &self,
        product: &str,
        logical_root: &LogicalRoot,
        records: &[SideEffectRecord],
    ) -> Result<(), EngineError> {
        let p = self.path_for(product, logical_root)?;
        let data = serde_json::to_vec_pretty(records)
            .map_err(|e| EngineError::new(ErrorCode::Other, e.to_string()))?;
        atomic_write(&p, &data)
    }

    pub fn all_records(&self) -> Result<Vec<SideEffectRecord>, EngineError> {
        let mut out = Vec::new();
        let entries = match fs::read_dir(&self.dir) {
            Ok(e) => e,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let bytes = fs::read(&path)?;
            let mut recs: Vec<SideEffectRecord> = serde_json::from_slice(&bytes)
                .map_err(|e| EngineError::new(ErrorCode::CorruptConfig, e.to_string()))?;
            out.append(&mut recs);
        }
        Ok(out)
    }

    pub fn has_other_path_shims(&self, exclude_placement_id: u32) -> Result<bool, EngineError> {
        Ok(self.all_records()?.iter().any(|r| {
            r.placement_id != exclude_placement_id
                && r.kind == EffectKind::PathShim
                && matches!(r.phase, EffectPhase::Applying | EffectPhase::Applied)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_phase_ledger_and_ownership_checks() {
        let tmp = tempfile::tempdir().unwrap();
        let store = LedgerStore::new(tmp.path());
        let allowed = tmp.path().join("desktop");
        fs::create_dir_all(&allowed).unwrap();
        let root_a = LogicalRoot(tmp.path().join("apps/a"));
        let root_b = LogicalRoot(tmp.path().join("apps/b"));
        fs::create_dir_all(&root_a.0).unwrap();
        fs::create_dir_all(&root_b.0).unwrap();

        let target = allowed.join("app.lnk");
        let digest = "a".repeat(64);
        let mut rec = SideEffectRecord {
            id: "shortcut-desktop".into(),
            placement_id: 1,
            logical_root: root_a.0.clone(),
            kind: EffectKind::ShortcutDesktop,
            target_path: target.clone(),
            sha256: digest.clone(),
            preexisting: false,
            shared: false,
            phase: EffectPhase::Planned,
        };
        store.save("demo", &root_a, std::slice::from_ref(&rec)).unwrap();
        rec.phase = EffectPhase::Applying;
        store.save("demo", &root_a, std::slice::from_ref(&rec)).unwrap();
        let loaded = store.load("demo", &root_a).unwrap();
        assert_eq!(loaded[0].phase, EffectPhase::Applying);
        rec.phase = EffectPhase::Applied;
        store.save("demo", &root_a, std::slice::from_ref(&rec)).unwrap();

        assert_eq!(
            verify_ownership_for_removal(&rec, Some(&digest), std::slice::from_ref(&allowed), false),
            RemovalDecision::Remove
        );
        assert_eq!(
            verify_ownership_for_removal(&rec, Some(&"b".repeat(64)), std::slice::from_ref(&allowed), false),
            RemovalDecision::SkipModifiedByUser
        );
        assert_eq!(
            verify_ownership_for_removal(&rec, None, std::slice::from_ref(&allowed), false),
            RemovalDecision::AlreadyGone
        );

        let mut pre = rec.clone();
        pre.preexisting = true;
        assert_eq!(
            verify_ownership_for_removal(&pre, Some(&digest), std::slice::from_ref(&allowed), false),
            RemovalDecision::SkipPreexisting
        );

        let mut outside = rec.clone();
        outside.target_path = tmp.path().join("other/evil.lnk");
        assert_eq!(
            verify_ownership_for_removal(&outside, Some(&digest), std::slice::from_ref(&allowed), false),
            RemovalDecision::SkipOutsideAllowedRoot
        );

        // Multi-placement shared PATH ref-counting.
        let shim_a = SideEffectRecord {
            id: "shim-a".into(),
            placement_id: 1,
            logical_root: root_a.0.clone(),
            kind: EffectKind::PathShim,
            target_path: allowed.join("a.exe"),
            sha256: digest.clone(),
            preexisting: false,
            shared: false,
            phase: EffectPhase::Applied,
        };
        let shim_b = SideEffectRecord {
            id: "shim-b".into(),
            placement_id: 2,
            logical_root: root_b.0.clone(),
            kind: EffectKind::PathShim,
            target_path: allowed.join("b.exe"),
            sha256: digest.clone(),
            preexisting: false,
            shared: false,
            phase: EffectPhase::Applied,
        };
        store.save("demo", &root_a, &[rec, shim_a]).unwrap();
        store.save("demo", &root_b, &[shim_b]).unwrap();
        assert!(store.has_other_path_shims(1).unwrap());
        let mut path_rec = SideEffectRecord {
            id: "user-path".into(),
            placement_id: 1,
            logical_root: root_a.0.clone(),
            kind: EffectKind::UserPathEntry,
            target_path: allowed.clone(),
            sha256: digest,
            preexisting: false,
            shared: true,
            phase: EffectPhase::Applied,
        };
        assert_eq!(
            verify_ownership_for_removal(&path_rec, Some(&path_rec.sha256), &[], true),
            RemovalDecision::SkipSharedInUse
        );
        path_rec.phase = EffectPhase::Removed;
        assert_eq!(
            verify_ownership_for_removal(&path_rec, Some(&path_rec.sha256), &[], false),
            RemovalDecision::Remove
        );
    }
}
