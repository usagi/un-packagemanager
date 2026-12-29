//! Minimal catalog identity bindings (`catalog-v2`).
//! Only `(id, repository_id, repo)` are pinned across catalog refreshes;
//! file lists and schema versions live in per-release manifests so products
//! can evolve from schema 1/2 to schema 4 without stalling catalog updates.
use crate::error::{EngineError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

pub const BINDING_SCHEMA: u8 = 2;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogBinding {
    pub schema: u8,
    pub id: String,
    pub repository_id: u64,
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable: Option<String>,
}

pub const CONNECT_REPOSITORY: u64 = 698916230;
const OLD: &str = "usagi/un-virtual-avatar-connect";
const NEW: &str = "usagi/un-connect";

pub fn allowed_repository(number: u64, repo: &str) -> bool {
    number != 0 && (number == CONNECT_REPOSITORY) == matches!(repo, OLD | NEW)
}

/// Reserve both names and both identifiers, including on first discovery.
pub fn allowed_origin(id: &str, number: u64, repo: &str) -> bool {
    allowed_repository(number, repo) && (id == "un-connect") == (number == CONNECT_REPOSITORY)
}

pub fn same_origin(id: &str, number: u64, a: &str, b: &str) -> bool {
    allowed_origin(id, number, a) && allowed_origin(id, number, b)
        && (a == b || number == CONNECT_REPOSITORY)
}

impl CatalogBinding {
    pub fn matches_origin(&self, number: u64, repo: &str) -> bool {
        self.repository_id == number && same_origin(&self.id, number, &self.repo, repo)
    }

    pub fn new(
        id: impl Into<String>,
        repository_id: u64,
        repo: impl Into<String>,
        executable: Option<String>,
    ) -> Self {
        Self {
            schema: BINDING_SCHEMA,
            id: id.into(),
            repository_id,
            repo: repo.into(),
            executable,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogConflict {
    pub id: String,
    pub reason: String,
}

impl std::fmt::Display for CatalogConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.id, self.reason)
    }
}

impl std::error::Error for CatalogConflict {}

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

fn parse_binding_bytes(expected_id: &str, bytes: &[u8]) -> Result<CatalogBinding, EngineError> {
    let v: Value = serde_json::from_slice(bytes)
        .map_err(|e| EngineError::new(ErrorCode::CorruptConfig, e.to_string()))?;
    if v.get("schema").and_then(Value::as_u64) == Some(BINDING_SCHEMA as u64) {
        let b: CatalogBinding = serde_json::from_value(v)
            .map_err(|e| EngineError::new(ErrorCode::CorruptConfig, e.to_string()))?;
        if b.id != expected_id || b.repository_id == 0 || b.repo.is_empty() {
            return Err(EngineError::new(
                ErrorCode::CorruptConfig,
                format!("binding mismatch for {expected_id}"),
            ));
        }
        return Ok(b);
    }
    // Legacy catalog-v1 binding stored a full `Entry` JSON object.
    // Extract only minimal identity fields; ignore `files` and `schema`.
    let id = v
        .get("product")
        .and_then(|p| p.get("id"))
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::new(ErrorCode::CorruptConfig, "missing legacy product.id"))?;
    if id != expected_id {
        return Err(EngineError::new(
            ErrorCode::CorruptConfig,
            format!("legacy binding product mismatch for {expected_id}"),
        ));
    }
    let repository_id = v
        .get("repository_id")
        .and_then(Value::as_u64)
        .filter(|n| *n != 0)
        .ok_or_else(|| EngineError::new(ErrorCode::CorruptConfig, "missing legacy repository_id"))?;
    let repo = v
        .get("repo")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| EngineError::new(ErrorCode::CorruptConfig, "missing legacy repo"))?;
    let executable = v
        .get("product")
        .and_then(|p| p.get("platform"))
        .and_then(|pl| {
            pl.get("windows-x86_64")
                .and_then(|w| w.get("executable"))
                .and_then(Value::as_str)
                .or_else(|| {
                    pl.get("linux-x86_64")
                        .and_then(|l| l.get("launch"))
                        .and_then(Value::as_str)
                        .filter(|s| *s != "managed")
                })
        })
        .map(str::to_owned);
    Ok(CatalogBinding::new(id, repository_id, repo, executable))
}

pub struct BindingStore {
    v2_dir: PathBuf,
    v1_dir: PathBuf,
}

impl BindingStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            v2_dir: data_dir.join("catalog-v2"),
            v1_dir: data_dir.join("catalog-v1"),
        }
    }

    pub fn v2_dir(&self) -> &Path {
        &self.v2_dir
    }

    fn v2_path(&self, id: &str) -> PathBuf {
        self.v2_dir.join(format!("binding-{id}.json"))
    }

    fn v1_path(&self, id: &str) -> PathBuf {
        self.v1_dir.join(format!("binding-{id}.json"))
    }

    /// Load a product binding from `catalog-v2`, falling back read-only to
    /// `catalog-v1` only when the v2 file does not exist.
    pub fn load(&self, id: &str) -> Result<Option<CatalogBinding>, EngineError> {
        let p2 = self.v2_path(id);
        match fs::read(&p2) {
            Ok(bytes) => return Ok(Some(parse_binding_bytes(id, &bytes)?)),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let p1 = self.v1_path(id);
        match fs::read(&p1) {
            Ok(bytes) => Ok(Some(parse_binding_bytes(id, &bytes)?)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Verify `candidate` against any pinned binding and persist a v2 binding
    /// if absent (or backfill `executable` when absent). Returns `Ok(true)` if
    /// a new/updated v2 binding was written, `Ok(false)` if already matched, or
    /// `Err(CatalogConflict)` for this single product only.
    pub fn verify_or_pin(&self, candidate: &CatalogBinding) -> Result<bool, CatalogConflict> {
        let conflict = |reason: String| CatalogConflict {
            id: candidate.id.clone(),
            reason,
        };
        if candidate.id.is_empty() || !allowed_origin(&candidate.id, candidate.repository_id, &candidate.repo) || candidate.repo.is_empty() {
            return Err(conflict("invalid candidate binding".into()));
        }
        let existing = self
            .load(&candidate.id)
            .map_err(|e| conflict(e.to_string()))?;
        let Some(prev) = existing else {
            let data = serde_json::to_vec(candidate).map_err(|e| conflict(e.to_string()))?;
            atomic_write(&self.v2_path(&candidate.id), &data)
                .map_err(|e| conflict(e.to_string()))?;
            return Ok(true);
        };
        if prev.repository_id != candidate.repository_id {
            return Err(conflict(format!(
                "repository_id changed ({} != {})",
                prev.repository_id, candidate.repository_id
            )));
        }
        if !prev.matches_origin(candidate.repository_id, &candidate.repo) {
            return Err(conflict(format!(
                "repository changed ({} != {})",
                prev.repo, candidate.repo
            )));
        }
        let mut updated = prev.clone();
        let mut need_write = !self.v2_path(&candidate.id).exists();
        if prev.repo == OLD && candidate.repo == NEW {
            updated.repo = candidate.repo.clone();
            need_write = true;
        }
        if updated.executable.is_none() && candidate.executable.is_some() {
            updated.executable = candidate.executable.clone();
            need_write = true;
        }
        if need_write {
            let data = serde_json::to_vec(&updated).map_err(|e| conflict(e.to_string()))?;
            atomic_write(&self.v2_path(&candidate.id), &data)
                .map_err(|e| conflict(e.to_string()))?;
            return Ok(true);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_rename_keeps_the_numeric_pin() {
        let tmp = tempfile::tempdir().unwrap();
        let pins = BindingStore::new(tmp.path());
        let pin = |id: &str, n, repo: &str| {
            pins.verify_or_pin(&CatalogBinding::new(id, n, repo, None))
        };
        for (id, n, repo) in [
            ("un-connect", 1, OLD),
            ("un-connect", 1, NEW),
            ("un-connect", CONNECT_REPOSITORY, "other/un-connect"),
            ("un-connect", CONNECT_REPOSITORY, "usagi/un-other"),
            ("other", CONNECT_REPOSITORY, NEW),
            ("other", 1, OLD),
        ] {
            assert!(pin(id, n, repo).is_err());
        }
        assert!(pin("un-connect", CONNECT_REPOSITORY, OLD).unwrap());
        assert!(pin("un-connect", CONNECT_REPOSITORY, NEW).unwrap());
        assert!(!pin("un-connect", CONNECT_REPOSITORY, OLD).unwrap());
        assert_eq!(pins.load("un-connect").unwrap().unwrap().repo, NEW);
        assert!(pin("un-connect", 1, OLD).is_err());
        assert!(!same_origin("demo", 1, "usagi/a", "usagi/b"));
    }

    #[test]
    fn legacy_v1_binding_migrates_without_deleting_v1_and_ignores_files() {
        let tmp = tempfile::tempdir().unwrap();
        let v1_dir = tmp.path().join("catalog-v1");
        fs::create_dir_all(&v1_dir).unwrap();
        let v1_file = v1_dir.join("binding-demo.json");
        let legacy = serde_json::json!({
            "repo": "usagi/demo",
            "repository_id": 42,
            "product": {
                "schema": 1,
                "id": "demo",
                "name": "Demo",
                "platform": {
                    "windows-x86_64": {
                        "package-schema": 2,
                        "directory": "Demo",
                        "executable": "demo.exe",
                        "files": ["demo.exe", "old-helper.dll"]
                    }
                }
            }
        });
        fs::write(&v1_file, serde_json::to_vec(&legacy).unwrap()).unwrap();

        let store = BindingStore::new(tmp.path());
        // Candidate evolved to schema 4 with different file list — same identity must succeed!
        let cand = CatalogBinding::new("demo", 42, "usagi/demo", Some("demo.exe".into()));
        assert!(store.verify_or_pin(&cand).unwrap());
        assert!(v1_file.is_file(), "catalog-v1 binding must never be deleted");
        assert!(store.v2_dir().join("binding-demo.json").is_file());
        // Re-verifying identical binding is a no-op.
        assert!(!store.verify_or_pin(&cand).unwrap());
    }

    #[test]
    fn conflicting_repository_id_is_isolated_per_product() {
        let tmp = tempfile::tempdir().unwrap();
        let store = BindingStore::new(tmp.path());
        let a = CatalogBinding::new("alpha", 100, "usagi/alpha", None);
        let b = CatalogBinding::new("beta", 200, "usagi/beta", None);
        assert!(store.verify_or_pin(&a).unwrap());
        assert!(store.verify_or_pin(&b).unwrap());

        let a_spoof = CatalogBinding::new("alpha", 999, "usagi/alpha", None);
        let err = store.verify_or_pin(&a_spoof).unwrap_err();
        assert_eq!(err.id, "alpha");
        // Beta remains unaffected.
        assert!(!store.verify_or_pin(&b).unwrap());
    }
}
