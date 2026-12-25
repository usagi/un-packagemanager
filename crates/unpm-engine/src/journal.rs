//! Persistent per-placement operation journal (`operations-v1`).
//! Records step progress across install, update, uninstall, and first-run
//! operations so partial failures remain diagnosable after restarts.

use crate::{
    error::{EngineError, ErrorCode},
    first_run::now_utc_iso,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub const JOURNAL_SCHEMA: u32 = 1;
static NEXT_OP_SEQ: AtomicU64 = AtomicU64::new(1);

fn make_operation_id(placement_id: u32) -> String {
    let seq = NEXT_OP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{placement_id}-{pid}-{nanos}-{seq}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationLease {
    pub placement_id: u32,
    pub operation_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OperationKind {
    Install,
    Update,
    Uninstall,
    FirstRun,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OperationPhase {
    Started,
    StepDone,
    StepFailed,
    Completed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationStep {
    pub name: String,
    pub phase: OperationPhase,
    pub timestamp: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationRecord {
    pub schema: u32,
    pub placement_id: u32,
    #[serde(default)]
    pub operation_id: String,
    pub kind: OperationKind,
    pub product_id: String,
    pub started_at: String,
    pub updated_at: String,
    pub phase: OperationPhase,
    pub steps: Vec<OperationStep>,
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
    #[cfg(unix)]
    {
        fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct OperationJournal {
    dir: PathBuf,
}

impl OperationJournal {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("operations-v1"),
        }
    }

    fn file_path(&self, placement_id: u32) -> PathBuf {
        self.dir.join(format!("placement-{placement_id}.json"))
    }

    fn lock_path(&self, placement_id: u32) -> PathBuf {
        self.dir.join(format!("placement-{placement_id}.lock"))
    }

    fn acquire_lock(&self, placement_id: u32) -> Result<fs::File, EngineError> {
        fs::create_dir_all(&self.dir)?;
        let file = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(self.lock_path(placement_id))?;
        file.lock()?;
        Ok(file)
    }

    pub fn load(&self, placement_id: u32) -> Result<Option<OperationRecord>, EngineError> {
        let path = self.file_path(placement_id);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let rec: OperationRecord = serde_json::from_slice(&bytes).map_err(|e| {
            EngineError::new(
                ErrorCode::CorruptConfig,
                format!("corrupt operation journal {}: {e}", path.display()),
            )
        })?;
        if rec.schema != JOURNAL_SCHEMA {
            return Err(EngineError::new(
                ErrorCode::CorruptConfig,
                format!("unsupported operation journal schema {}", rec.schema),
            ));
        }
        Ok(Some(rec))
    }

    pub fn start(
        &self,
        placement_id: u32,
        kind: OperationKind,
        product_id: &str,
    ) -> Result<OperationLease, EngineError> {
        let _guard = self.acquire_lock(placement_id)?;
        if let Some(existing) = self.load(placement_id)?
            && existing.phase != OperationPhase::Completed
        {
            return Err(EngineError::new(
                ErrorCode::AlreadyLocked,
                format!(
                    "uncompleted operation journal exists for placement {placement_id} ({:?}/{:?})",
                    existing.kind, existing.phase
                ),
            ));
        }
        let now = now_utc_iso();
        let operation_id = make_operation_id(placement_id);
        let rec = OperationRecord {
            schema: JOURNAL_SCHEMA,
            placement_id,
            operation_id: operation_id.clone(),
            kind,
            product_id: product_id.to_owned(),
            started_at: now.clone(),
            updated_at: now,
            phase: OperationPhase::Started,
            steps: Vec::new(),
        };
        self.save(&rec)?;
        Ok(OperationLease {
            placement_id,
            operation_id,
        })
    }

    pub fn record_step(
        &self,
        lease: &OperationLease,
        step_name: &str,
        phase: OperationPhase,
        detail: Option<String>,
    ) -> Result<OperationRecord, EngineError> {
        let _guard = self.acquire_lock(lease.placement_id)?;
        let mut rec = self.load(lease.placement_id)?.ok_or_else(|| {
            EngineError::new(
                ErrorCode::NotFound,
                format!("no active operation journal for placement {}", lease.placement_id),
            )
        })?;
        if rec.operation_id != lease.operation_id {
            return Err(EngineError::new(
                ErrorCode::AlreadyLocked,
                format!(
                    "operation lease mismatch for placement {}: refusing to modify another operation's journal",
                    lease.placement_id
                ),
            ));
        }
        let now = now_utc_iso();
        rec.updated_at = now.clone();
        rec.phase = phase;
        rec.steps.push(OperationStep {
            name: step_name.to_owned(),
            phase,
            timestamp: now,
            detail,
        });
        self.save(&rec)?;
        Ok(rec)
    }

    pub fn save(&self, rec: &OperationRecord) -> Result<(), EngineError> {
        let bytes = serde_json::to_vec_pretty(rec)
            .map_err(|e| EngineError::new(ErrorCode::Other, e.to_string()))?;
        atomic_write(&self.file_path(rec.placement_id), &bytes)
    }

    pub fn clear_if_completed(&self, lease: &OperationLease) -> Result<bool, EngineError> {
        let _guard = self.acquire_lock(lease.placement_id)?;
        if let Some(rec) = self.load(lease.placement_id)?
            && rec.operation_id == lease.operation_id
            && rec.phase == OperationPhase::Completed
        {
            match fs::remove_file(self.file_path(lease.placement_id)) {
                Ok(()) => {
                    #[cfg(unix)]
                    {
                        fs::File::open(&self.dir)?.sync_all()?;
                    }
                    return Ok(true);
                }
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operation_journal_roundtrip_and_partial_failure_preservation() {
        let tmp = tempfile::tempdir().unwrap();
        let j = OperationJournal::new(tmp.path());
        assert!(j.load(42).unwrap().is_none());

        let lease = j.start(42, OperationKind::Uninstall, "demo").unwrap();
        j.record_step(&lease, "cleanup-side-effects", OperationPhase::StepDone, None)
            .unwrap();
        j.record_step(
            &lease,
            "move-to-trash",
            OperationPhase::StepFailed,
            Some("recycle bin disabled".into()),
        )
        .unwrap();

        assert!(!j.clear_if_completed(&lease).unwrap());
        // Must refuse to overwrite an uncompleted/failed journal record.
        assert!(j.start(42, OperationKind::FirstRun, "demo").is_err());
        // A foreign lease MUST NOT append to or clear this record.
        let foreign = OperationLease {
            placement_id: 42,
            operation_id: "foreign-op".into(),
        };
        assert!(
            j.record_step(&foreign, "evil", OperationPhase::Completed, None)
                .is_err()
        );
        assert!(!j.clear_if_completed(&foreign).unwrap());

        let loaded = j.load(42).unwrap().unwrap();
        assert_eq!(loaded.phase, OperationPhase::StepFailed);
        assert_eq!(loaded.steps.len(), 2);

        j.record_step(&lease, "done", OperationPhase::Completed, None)
            .unwrap();
        assert!(!j.clear_if_completed(&foreign).unwrap());
        assert!(j.clear_if_completed(&lease).unwrap());
        assert!(j.load(42).unwrap().is_none());
    }
}
