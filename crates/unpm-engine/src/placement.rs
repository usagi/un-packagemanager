//! Strongly typed placement identity, library index, channel settings, and notify cooldown.
use crate::error::{EngineError, ErrorCode};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};
pub use unpm_plan::versioning::Channel;

pub const NOTIFY_COOLDOWN_SECS: u64 = 24 * 60 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PlacementId(pub u32);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LogicalRoot(pub PathBuf);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ActiveRoot(pub PathBuf);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledState {
    pub product: String,
    pub version: Version,
    pub active_root: ActiveRoot,
    pub digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacementEntry {
    pub product: String,
    pub id: u32,
    pub root: PathBuf,
    #[serde(default)]
    pub pinned: bool,
    pub version: Version,
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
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

fn canonical_logical(root: &Path) -> Result<PathBuf, EngineError> {
    if !root.is_absolute() {
        return Err(EngineError::new(
            ErrorCode::InvalidPath,
            "placement path must be absolute",
        ));
    }
    match root.canonicalize() {
        Ok(p) => Ok(p),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let parent = root.parent().ok_or_else(|| {
                EngineError::new(ErrorCode::InvalidPath, "unknown destination parent")
            })?;
            let name = root.file_name().ok_or_else(|| {
                EngineError::new(ErrorCode::InvalidPath, "unknown destination name")
            })?;
            Ok(parent.canonicalize()?.join(name))
        }
        Err(e) => Err(e.into()),
    }
}

pub struct LibraryStore {
    index_path: PathBuf,
    counter_path: PathBuf,
    lock_path: PathBuf,
}

impl LibraryStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            index_path: data_dir.join("library-v1.json"),
            counter_path: data_dir.join("library-counter-v1"),
            lock_path: data_dir.join("library.lock"),
        }
    }

    fn read_counter(&self) -> Result<u32, EngineError> {
        match fs::read_to_string(&self.counter_path) {
            Ok(s) => s
                .trim()
                .parse::<u32>()
                .map_err(|e| EngineError::new(ErrorCode::CorruptConfig, format!("invalid library counter: {e}"))),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(0),
            Err(e) => Err(e.into()),
        }
    }

    pub fn load(&self) -> Result<Vec<PlacementEntry>, EngineError> {
        match fs::read(&self.index_path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| EngineError::new(ErrorCode::CorruptConfig, e.to_string())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.into()),
        }
    }

    fn with_lock<T>(
        &self,
        f: impl FnOnce(&mut Vec<PlacementEntry>) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        let parent = self
            .lock_path
            .parent()
            .ok_or_else(|| EngineError::new(ErrorCode::InvalidPath, "missing library dir"))?;
        fs::create_dir_all(parent)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&self.lock_path)?;
        lock.lock()?;
        let mut entries = self.load()?;
        let out = f(&mut entries)?;
        let json = serde_json::to_vec(&entries)
            .map_err(|e| EngineError::new(ErrorCode::Other, e.to_string()))?;
        atomic_write(&self.index_path, &json)?;
        Ok(out)
    }

    pub fn register(
        &self,
        product: &str,
        logical_root: &LogicalRoot,
        version: &Version,
        digest: &str,
        backend: Option<&str>,
    ) -> Result<PlacementId, EngineError> {
        let root = canonical_logical(&logical_root.0)?;
        self.with_lock(|entries| {
            if let Some(existing) = entries
                .iter_mut()
                .find(|e| e.product == product && e.root == root)
            {
                existing.version = version.clone();
                existing.digest = digest.to_owned();
                if backend.is_some() {
                    existing.backend = backend.map(str::to_owned);
                }
                return Ok(PlacementId(existing.id));
            }
            let stored = self.read_counter()?;
            let max_existing = entries.iter().map(|e| e.id).max().unwrap_or(0);
            let next_id = stored.max(max_existing).checked_add(1).ok_or_else(|| {
                EngineError::new(ErrorCode::Other, "placement ID counter exhausted")
            })?;
            atomic_write(&self.counter_path, next_id.to_string().as_bytes())?;
            entries.push(PlacementEntry {
                product: product.to_owned(),
                id: next_id,
                root,
                pinned: false,
                version: version.clone(),
                digest: digest.to_owned(),
                backend: backend.map(str::to_owned),
            });
            Ok(PlacementId(next_id))
        })
    }

    pub fn forget(&self, id: PlacementId) -> Result<Option<PlacementEntry>, EngineError> {
        self.with_lock(|entries| {
            let Some(pos) = entries.iter().position(|e| e.id == id.0) else {
                return Ok(None);
            };
            Ok(Some(entries.remove(pos)))
        })
    }

    pub fn toggle_pin(&self, id: PlacementId) -> Result<bool, EngineError> {
        self.with_lock(|entries| {
            let entry = entries
                .iter_mut()
                .find(|e| e.id == id.0)
                .ok_or_else(|| EngineError::new(ErrorCode::NotFound, "placement not found"))?;
            entry.pinned = !entry.pinned;
            Ok(entry.pinned)
        })
    }
}

pub struct ChannelStore {
    dir: PathBuf,
}

impl ChannelStore {
    pub fn new(config_dir: &Path) -> Self {
        Self {
            dir: config_dir.join("channels-v1"),
        }
    }

    fn key_path(&self, product: &str, logical_root: &LogicalRoot) -> Result<PathBuf, EngineError> {
        let canonical = canonical_logical(&logical_root.0)?;
        let digest = hex::encode(Sha256::digest(canonical.as_os_str().as_encoded_bytes()));
        Ok(self.dir.join(format!("{product}-{digest}.json")))
    }

    pub fn load(&self, product: &str, logical_root: &LogicalRoot) -> Result<Channel, EngineError> {
        let p = self.key_path(product, logical_root)?;
        match fs::read(&p) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| EngineError::new(ErrorCode::CorruptConfig, e.to_string())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Channel::Stable),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(
        &self,
        product: &str,
        logical_root: &LogicalRoot,
        channel: Channel,
    ) -> Result<(), EngineError> {
        let p = self.key_path(product, logical_root)?;
        let data = serde_json::to_vec(&channel)
            .map_err(|e| EngineError::new(ErrorCode::Other, e.to_string()))?;
        atomic_write(&p, &data)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyRecord {
    pub version: String,
    pub unix_secs: u64,
}

pub struct NotifyCooldownStore {
    path: PathBuf,
}

impl NotifyCooldownStore {
    pub fn new(state_dir: &Path) -> Self {
        Self {
            path: state_dir.join("notify-v1.json"),
        }
    }

    pub fn load(&self) -> Result<BTreeMap<String, NotifyRecord>, EngineError> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| EngineError::new(ErrorCode::CorruptConfig, e.to_string())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn due_at(
        records: &BTreeMap<String, NotifyRecord>,
        product: &str,
        version: &str,
        now_secs: u64,
    ) -> bool {
        match records.get(product) {
            Some(rec) if rec.version == version => {
                now_secs.saturating_sub(rec.unix_secs) >= NOTIFY_COOLDOWN_SECS
            }
            _ => true,
        }
    }

    pub fn record_at(
        &self,
        product: &str,
        version: &str,
        now_secs: u64,
    ) -> Result<(), EngineError> {
        let mut records = self.load().unwrap_or_default();
        records.insert(
            product.to_owned(),
            NotifyRecord {
                version: version.to_owned(),
                unix_secs: now_secs,
            },
        );
        let data = serde_json::to_vec(&records)
            .map_err(|e| EngineError::new(ErrorCode::Other, e.to_string()))?;
        atomic_write(&self.path, &data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_channel_and_notify_stores_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let cfg = tmp.path().join("cfg");
        let state = tmp.path().join("state");
        let app_dir = tmp.path().join("apps/demo");
        fs::create_dir_all(&app_dir).unwrap();
        let logical = LogicalRoot(app_dir.clone());
        let active = ActiveRoot(app_dir.join("demo-1.0.0"));
        let installed = InstalledState {
            product: "demo".into(),
            version: Version::new(1, 0, 0),
            active_root: active.clone(),
            digest: "a".repeat(64),
        };
        assert_ne!(logical.0, installed.active_root.0);

        let lib = LibraryStore::new(&data);
        let id = lib
            .register("demo", &logical, &Version::new(1, 0, 0), &"a".repeat(64), Some("linux-local-1"))
            .unwrap();
        assert_eq!(id, PlacementId(1));
        assert!(lib.toggle_pin(id).unwrap());
        let rows = lib.load().unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].pinned);
        assert_eq!(rows[0].backend.as_deref(), Some("linux-local-1"));

        // Re-registering same logical root updates version in place.
        let id2 = lib
            .register("demo", &logical, &Version::new(1, 1, 0), &"b".repeat(64), None)
            .unwrap();
        assert_eq!(id2, id);
        let rows = lib.load().unwrap();
        assert_eq!(rows[0].version, Version::new(1, 1, 0));
        assert_eq!(rows[0].backend.as_deref(), Some("linux-local-1"));

        let removed = lib.forget(id).unwrap().unwrap();
        assert_eq!(removed.id, 1);
        assert!(lib.load().unwrap().is_empty());

        // Re-registering after forget must NOT reuse ID 1 (monotonic counter).
        let id3 = lib
            .register("demo", &logical, &Version::new(1, 2, 0), &"c".repeat(64), None)
            .unwrap();
        assert_eq!(id3.0, 2);

        let channels = ChannelStore::new(&cfg);
        assert_eq!(channels.load("demo", &logical).unwrap(), Channel::Stable);
        channels.save("demo", &logical, Channel::Preview).unwrap();
        assert_eq!(channels.load("demo", &logical).unwrap(), Channel::Preview);

        let notify = NotifyCooldownStore::new(&state);
        assert!(NotifyCooldownStore::due_at(&notify.load().unwrap(), "demo", "1.1.0", 1_000));
        notify.record_at("demo", "1.1.0", 1_000).unwrap();
        let recs = notify.load().unwrap();
        assert!(!NotifyCooldownStore::due_at(&recs, "demo", "1.1.0", 1_000 + 60));
        assert!(NotifyCooldownStore::due_at(
            &recs,
            "demo",
            "1.1.0",
            1_000 + NOTIFY_COOLDOWN_SECS
        ));
        assert!(NotifyCooldownStore::due_at(&recs, "demo", "1.2.0", 1_000 + 1));
    }
}
