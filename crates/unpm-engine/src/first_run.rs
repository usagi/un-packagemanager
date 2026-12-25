//! Safe `first-run` execution gate primitives (`first-run-v1`).
//!
//! Security invariants:
//! - Remote catalogs never declare `first-run` actions; declarations live only
//!   inside SHA-256-verified release archives.
//! - Every action is strictly optional (default OFF) — there is no `mode = "on"`.
//! - Scripts are validated before disclosure (size cap, strict UTF-8, PowerShell
//!   UTF-8 BOM requirement for non-ASCII, POSIX shebang & no BOM, BiDi/control rejection).
//! - Consent is cryptographically bound to product ID, version, action ID,
//!   target name, target raw SHA-256, kind, and canonical argv array.
//! - Lifecycle state is independent from `side-effects-v1` (`EffectLedger`), and
//!   an interrupted `Running` record always recovers to `Unknown` (never auto-retried).

use crate::error::{EngineError, ErrorCode};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const FIRST_RUN_MANIFEST_FILE: &str = "unpm-first-run.json";
pub const MAX_ACTIONS: usize = 8;
pub const MAX_SCRIPT_BYTES: usize = 64 * 1024;
pub const MAX_ARGS: usize = 16;
pub const MAX_ARG_LEN: usize = 256;
pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_SUMMARY_CHARS: usize = 400;
pub const MIN_TIMEOUT_SECS: u64 = 5;
pub const MAX_TIMEOUT_SECS: u64 = 300;
pub const DEFAULT_TIMEOUT_SECS: u64 = 60;
pub const FIRST_RUN_STORE_SCHEMA: u32 = 1;
pub const FIRST_RUN_BUNDLE_SCHEMA: u8 = 1;

fn default_timeout_secs() -> u64 {
    DEFAULT_TIMEOUT_SECS
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TargetOs {
    Windows,
    Linux,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FirstRunWhen {
    InstallOnly,
    InstallOrUpdate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FirstRunKind {
    Executable,
    PowerShellScript,
    PosixScript,
}

impl FirstRunKind {
    fn tag(self) -> &'static str {
        match self {
            Self::Executable => "executable",
            Self::PowerShellScript => "power-shell-script",
            Self::PosixScript => "posix-script",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FirstRunAction {
    pub id: String,
    pub title_ja: String,
    pub title_en: String,
    pub summary_ja: String,
    pub summary_en: String,
    pub kind: FirstRunKind,
    pub target: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub when: FirstRunWhen,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_remove_hint_ja: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_remove_hint_en: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FirstRunBundle {
    pub schema: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_unpm: Option<Version>,
    #[serde(default)]
    pub actions: Vec<FirstRunAction>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectedScript {
    pub sha256: String,
    pub byte_len: usize,
    pub line_count: usize,
    pub preview_text: String,
    pub has_utf8_bom: bool,
    pub is_script: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsentBinding {
    pub product_id: String,
    pub version: String,
    pub action_id: String,
    pub target: String,
    pub target_sha256: String,
    pub consent_digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum FirstRunState {
    Unproposed,
    AwaitingConsent,
    Declined {
        decided_at: String,
    },
    Running {
        started_at: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pid: Option<u32>,
    },
    Completed {
        finished_at: String,
        exit_code: i32,
    },
    Failed {
        finished_at: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
        timed_out: bool,
        detail: String,
    },
    Unknown {
        started_at: String,
        recovered_at: String,
        detail: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirstRunRecord {
    pub placement_id: u32,
    pub logical_root: PathBuf,
    pub product_id: String,
    pub version: String,
    pub action_id: String,
    pub target: String,
    pub target_sha256: String,
    pub consent_digest: String,
    pub state: FirstRunState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirstRunPlacementFile {
    pub schema: u32,
    pub placement_id: u32,
    pub logical_root: PathBuf,
    pub records: Vec<FirstRunRecord>,
}

pub fn now_utc_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let h = sod / 3600;
    let m = (sod % 3600) / 60;
    let s = sod % 60;
    // Howard Hinnant's civil_from_days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

fn is_bidi_char(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

fn is_disallowed_control_in_text(c: char, allow_newlines: bool) -> bool {
    if is_bidi_char(c) {
        return true;
    }
    let code = c as u32;
    if code < 0x20 {
        return !(allow_newlines && matches!(c, '\t' | '\n' | '\r'));
    }
    code == 0x7F || (0x80..=0x9F).contains(&code)
}

fn check_single_line(field: &str, value: &str, max_chars: usize, allow_empty: bool) -> Result<(), EngineError> {
    if !allow_empty && value.trim().is_empty() {
        return Err(EngineError::new(
            ErrorCode::UnsupportedProfile,
            format!("{field} must not be empty"),
        ));
    }
    if value.chars().count() > max_chars {
        return Err(EngineError::new(
            ErrorCode::UnsupportedProfile,
            format!("{field} exceeds {max_chars} characters"),
        ));
    }
    if value.chars().any(|c| is_disallowed_control_in_text(c, false)) {
        return Err(EngineError::new(
            ErrorCode::UnsupportedProfile,
            format!("{field} contains disallowed control or BiDi character"),
        ));
    }
    Ok(())
}

fn valid_action_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    (1..=64).contains(&bytes.len())
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
}

fn valid_target_member(target: &str) -> bool {
    !target.is_empty()
        && target.len() <= 128
        && !target.starts_with('.')
        && !target.ends_with('.')
        && !target.contains('/')
        && !target.contains('\\')
        && !target.contains("..")
        && target
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

pub fn check_min_unpm(min_unpm: Option<&Version>, current: &Version) -> Result<(), EngineError> {
    if let Some(required) = min_unpm
        && current < required
    {
        return Err(EngineError::new(
            ErrorCode::UnsupportedProfile,
            format!("requires UNPM >= {required} (current: {current})"),
        ));
    }
    Ok(())
}

pub fn validate_bundle(
    bundle: &FirstRunBundle,
    managed_files: &BTreeSet<String>,
    os: TargetOs,
    current_unpm: &Version,
) -> Result<(), EngineError> {
    if bundle.schema != FIRST_RUN_BUNDLE_SCHEMA {
        return Err(EngineError::new(
            ErrorCode::UnsupportedProfile,
            format!("unsupported first-run bundle schema {}", bundle.schema),
        ));
    }
    check_min_unpm(bundle.min_unpm.as_ref(), current_unpm)?;
    validate_actions(&bundle.actions, managed_files, os)
}

pub fn validate_actions(
    actions: &[FirstRunAction],
    managed_files: &BTreeSet<String>,
    os: TargetOs,
) -> Result<(), EngineError> {
    if actions.len() > MAX_ACTIONS {
        return Err(EngineError::new(
            ErrorCode::UnsupportedProfile,
            format!("too many first-run actions (max {MAX_ACTIONS})"),
        ));
    }
    let mut seen_ids = BTreeSet::new();
    for action in actions {
        if !valid_action_id(&action.id) {
            return Err(EngineError::new(
                ErrorCode::UnsupportedProfile,
                format!("invalid first-run action id '{}'", action.id),
            ));
        }
        if !seen_ids.insert(action.id.as_str()) {
            return Err(EngineError::new(
                ErrorCode::UnsupportedProfile,
                format!("duplicate first-run action id '{}'", action.id),
            ));
        }
        check_single_line("title_ja", &action.title_ja, MAX_TITLE_CHARS, false)?;
        check_single_line("title_en", &action.title_en, MAX_TITLE_CHARS, false)?;
        check_single_line("summary_ja", &action.summary_ja, MAX_SUMMARY_CHARS, false)?;
        check_single_line("summary_en", &action.summary_en, MAX_SUMMARY_CHARS, false)?;
        if let Some(hint) = &action.on_remove_hint_ja {
            check_single_line("on_remove_hint_ja", hint, MAX_SUMMARY_CHARS, true)?;
        }
        if let Some(hint) = &action.on_remove_hint_en {
            check_single_line("on_remove_hint_en", hint, MAX_SUMMARY_CHARS, true)?;
        }
        if !(MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&action.timeout_secs) {
            return Err(EngineError::new(
                ErrorCode::UnsupportedProfile,
                format!(
                    "first-run timeout_secs {} out of range ({MIN_TIMEOUT_SECS}..={MAX_TIMEOUT_SECS})",
                    action.timeout_secs
                ),
            ));
        }
        if !valid_target_member(&action.target) {
            return Err(EngineError::new(
                ErrorCode::UnsupportedProfile,
                format!("invalid first-run target '{}'", action.target),
            ));
        }
        let lower_target = action.target.to_ascii_lowercase();
        if matches!(
            lower_target.as_str(),
            "un-package.json" | "un-packagemanager" | "un-packagemanager.exe" | "unpm-first-run.json"
        ) {
            return Err(EngineError::new(
                ErrorCode::UnsupportedProfile,
                format!("reserved target '{}' cannot be a first-run action", action.target),
            ));
        }
        if !managed_files.contains(&action.target) {
            return Err(EngineError::new(
                ErrorCode::UnsupportedProfile,
                format!(
                    "first-run target '{}' is not listed in managed package files",
                    action.target
                ),
            ));
        }
        match (os, action.kind) {
            (TargetOs::Windows, FirstRunKind::PowerShellScript) => {
                if !lower_target.ends_with(".ps1") {
                    return Err(EngineError::new(
                        ErrorCode::UnsupportedProfile,
                        format!("PowerShell first-run target '{}' must end with .ps1", action.target),
                    ));
                }
            }
            (TargetOs::Windows, FirstRunKind::Executable) => {
                if !lower_target.ends_with(".exe") {
                    return Err(EngineError::new(
                        ErrorCode::UnsupportedProfile,
                        format!("Windows executable first-run target '{}' must end with .exe", action.target),
                    ));
                }
            }
            (TargetOs::Windows, FirstRunKind::PosixScript) => {
                return Err(EngineError::new(
                    ErrorCode::UnsupportedProfile,
                    "posix-script first-run action is not supported on Windows",
                ));
            }
            (TargetOs::Linux, FirstRunKind::PowerShellScript) => {
                return Err(EngineError::new(
                    ErrorCode::UnsupportedProfile,
                    "power-shell-script first-run action is not supported on Linux",
                ));
            }
            (TargetOs::Linux, FirstRunKind::Executable)
            | (TargetOs::Linux, FirstRunKind::PosixScript) => {}
        }
        if action.args.len() > MAX_ARGS {
            return Err(EngineError::new(
                ErrorCode::UnsupportedProfile,
                format!("too many first-run args (max {MAX_ARGS})"),
            ));
        }
        for arg in &action.args {
            check_single_line("arg", arg, MAX_ARG_LEN, true)?;
        }
    }
    Ok(())
}

pub fn inspect_target_bytes(
    kind: FirstRunKind,
    os: TargetOs,
    target_name: &str,
    bytes: &[u8],
) -> Result<InspectedScript, EngineError> {
    let sha256 = hex::encode(Sha256::digest(bytes));
    if kind == FirstRunKind::Executable {
        match os {
            TargetOs::Windows => {
                if !target_name.to_ascii_lowercase().ends_with(".exe")
                    || !bytes.starts_with(b"MZ")
                {
                    return Err(EngineError::new(
                        ErrorCode::UnsupportedProfile,
                        format!("Windows executable target '{target_name}' must be an .exe with MZ header"),
                    ));
                }
            }
            TargetOs::Linux => {
                if !bytes.starts_with(&[0x7F, b'E', b'L', b'F']) {
                    return Err(EngineError::new(
                        ErrorCode::UnsupportedProfile,
                        format!("Linux executable target '{target_name}' must be an ELF binary"),
                    ));
                }
            }
        }
        return Ok(InspectedScript {
            sha256,
            byte_len: bytes.len(),
            line_count: 0,
            preview_text: String::new(),
            has_utf8_bom: false,
            is_script: false,
        });
    }
    inspect_script_bytes(kind, bytes)
}

pub fn inspect_script_bytes(kind: FirstRunKind, bytes: &[u8]) -> Result<InspectedScript, EngineError> {
    let sha256 = hex::encode(Sha256::digest(bytes));
    if kind == FirstRunKind::Executable {
        return Err(EngineError::new(
            ErrorCode::UnsupportedProfile,
            "use inspect_target_bytes() for executable targets",
        ));
    }
    if bytes.len() > MAX_SCRIPT_BYTES {
        return Err(EngineError::new(
            ErrorCode::UnsupportedProfile,
            format!("script exceeds {MAX_SCRIPT_BYTES} byte limit"),
        ));
    }
    if bytes.contains(&0) {
        return Err(EngineError::new(
            ErrorCode::UnsupportedProfile,
            "script contains NUL byte",
        ));
    }
    let has_utf8_bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
    let has_non_ascii = bytes.iter().any(|&b| b >= 0x80);
    let body = match kind {
        FirstRunKind::PowerShellScript => {
            if has_non_ascii && !has_utf8_bom {
                return Err(EngineError::new(
                    ErrorCode::UnsupportedProfile,
                    "non-ASCII PowerShell script requires UTF-8 BOM (prevents CP932 misinterpretation)",
                ));
            }
            if has_utf8_bom { &bytes[3..] } else { bytes }
        }
        FirstRunKind::PosixScript => {
            if has_utf8_bom {
                return Err(EngineError::new(
                    ErrorCode::UnsupportedProfile,
                    "POSIX script must not start with UTF-8 BOM",
                ));
            }
            if bytes.contains(&b'\r') {
                return Err(EngineError::new(
                    ErrorCode::UnsupportedProfile,
                    "POSIX script must not contain CR characters",
                ));
            }
            bytes
        }
        FirstRunKind::Executable => unreachable!(),
    };
    let text = std::str::from_utf8(body).map_err(|_| {
        EngineError::new(
            ErrorCode::UnsupportedProfile,
            "script is not valid UTF-8",
        )
    })?;
    if kind == FirstRunKind::PowerShellScript {
        let mut iter = text.chars().peekable();
        while let Some(c) = iter.next() {
            if c == '\r' && iter.peek() != Some(&'\n') {
                return Err(EngineError::new(
                    ErrorCode::UnsupportedProfile,
                    "PowerShell script contains lone CR character",
                ));
            }
        }
    }
    if kind == FirstRunKind::PosixScript && !text.starts_with("#!") {
        return Err(EngineError::new(
            ErrorCode::UnsupportedProfile,
            "POSIX script must start with a #! shebang",
        ));
    }
    if text.chars().any(|c| is_disallowed_control_in_text(c, true)) {
        return Err(EngineError::new(
            ErrorCode::UnsupportedProfile,
            "script contains disallowed control or BiDi character",
        ));
    }
    let preview_text = text.replace("\r\n", "\n");
    let line_count = preview_text.lines().count();
    Ok(InspectedScript {
        sha256,
        byte_len: bytes.len(),
        line_count,
        preview_text,
        has_utf8_bom,
        is_script: true,
    })
}

pub fn compute_consent_digest(
    product_id: &str,
    version: &str,
    action: &FirstRunAction,
    target_sha256: &str,
) -> String {
    let mut h = Sha256::new();
    let push = |h: &mut Sha256, s: &str| {
        h.update((s.len() as u64).to_be_bytes());
        h.update(s.as_bytes());
    };
    h.update(b"unpm-first-run-consent-v1\0");
    push(&mut h, product_id);
    push(&mut h, version);
    push(&mut h, &action.id);
    push(&mut h, &action.target);
    push(&mut h, &target_sha256.to_ascii_lowercase());
    push(&mut h, action.kind.tag());
    let args_json = serde_json::to_string(&action.args).unwrap_or_else(|_| "[]".into());
    push(&mut h, &args_json);
    hex::encode(h.finalize())
}

impl ConsentBinding {
    pub fn for_action(
        product_id: &str,
        version: &str,
        action: &FirstRunAction,
        target_sha256: &str,
    ) -> Self {
        let lower_sha = target_sha256.to_ascii_lowercase();
        let consent_digest = compute_consent_digest(product_id, version, action, &lower_sha);
        Self {
            product_id: product_id.to_owned(),
            version: version.to_owned(),
            action_id: action.id.clone(),
            target: action.target.clone(),
            target_sha256: lower_sha,
            consent_digest,
        }
    }

    pub fn verify(
        &self,
        product_id: &str,
        version: &str,
        action: &FirstRunAction,
        actual_target_sha256: &str,
    ) -> Result<(), EngineError> {
        let lower_actual = actual_target_sha256.to_ascii_lowercase();
        let expected_digest = compute_consent_digest(product_id, version, action, &lower_actual);
        if self.product_id != product_id
            || self.version != version
            || self.action_id != action.id
            || self.target != action.target
            || !self.target_sha256.eq_ignore_ascii_case(&lower_actual)
            || !self.consent_digest.eq_ignore_ascii_case(&expected_digest)
        {
            return Err(EngineError::new(
                ErrorCode::IntegrityMismatch,
                "first-run consent binding does not match target or arguments",
            ));
        }
        Ok(())
    }
}

/// Crucially, `Unknown` is never treated as `Unproposed` or auto-offered again.
pub fn should_offer(
    existing_state: Option<&FirstRunState>,
    is_update: bool,
    when: FirstRunWhen,
) -> bool {
    if is_update && when == FirstRunWhen::InstallOnly {
        return false;
    }
    matches!(
        existing_state,
        None | Some(FirstRunState::Unproposed | FirstRunState::AwaitingConsent)
    )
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

/// Filters attention-requiring records strictly to the current `(product_id, version)`.
pub fn filter_current_attention(
    file: &FirstRunPlacementFile,
    product_id: &str,
    version: &str,
) -> Vec<FirstRunRecord> {
    file.records
        .iter()
        .filter(|r| {
            r.product_id == product_id
                && r.version == version
                && matches!(
                    r.state,
                    FirstRunState::AwaitingConsent
                        | FirstRunState::Failed { .. }
                        | FirstRunState::Unknown { .. }
                )
        })
        .cloned()
        .collect()
}

/// Persistent store strictly separated from `side-effects-v1` (`EffectLedger`).
#[derive(Clone, Debug)]
pub struct FirstRunStore {
    dir: PathBuf,
}

/// Decision returned atomically by [`FirstRunStore::try_prepare_offer`] while holding
/// the per-placement store lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrepareOfferDecision {
    Offer {
        previous_state: Option<FirstRunState>,
    },
    DoNotOffer,
}

impl FirstRunStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("first-run-v1"),
        }
    }

    fn file_path(&self, placement_id: u32) -> PathBuf {
        self.dir.join(format!("placement-{placement_id}.json"))
    }

    fn lock_path(&self, placement_id: u32) -> PathBuf {
        self.dir.join(format!("placement-{placement_id}.lock"))
    }

    fn acquire_store_lock(&self, placement_id: u32) -> Result<fs::File, EngineError> {
        fs::create_dir_all(&self.dir)?;
        let file = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(self.lock_path(placement_id))?;
        file.lock()?;
        Ok(file)
    }

    /// Pure read-only load (never mutates `Running` records). Corrupt files fail closed.
    pub fn load(
        &self,
        placement_id: u32,
        logical_root: &Path,
    ) -> Result<FirstRunPlacementFile, EngineError> {
        let path = self.file_path(placement_id);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Ok(FirstRunPlacementFile {
                    schema: FIRST_RUN_STORE_SCHEMA,
                    placement_id,
                    logical_root: logical_root.to_path_buf(),
                    records: Vec::new(),
                });
            }
            Err(e) => return Err(e.into()),
        };
        let file: FirstRunPlacementFile = serde_json::from_slice(&bytes).map_err(|e| {
            EngineError::new(
                ErrorCode::CorruptConfig,
                format!("corrupt first-run state {}: {e}", path.display()),
            )
        })?;
        if file.schema != FIRST_RUN_STORE_SCHEMA {
            return Err(EngineError::new(
                ErrorCode::CorruptConfig,
                format!("unsupported first-run state schema {}", file.schema),
            ));
        }
        if file.placement_id != placement_id {
            return Err(EngineError::new(
                ErrorCode::CorruptConfig,
                format!(
                    "first-run state placement_id mismatch: expected {placement_id}, got {}",
                    file.placement_id
                ),
            ));
        }
        Ok(file)
    }

    /// Promotes any interrupted `Running` record to `Unknown` and persists immediately.
    /// Callers MUST hold the placement lock (confirming no execution is currently live).
    pub fn recover_stale(
        &self,
        placement_id: u32,
        logical_root: &Path,
    ) -> Result<FirstRunPlacementFile, EngineError> {
        let _guard = self.acquire_store_lock(placement_id)?;
        let mut file = self.load(placement_id, logical_root)?;
        let mut changed = false;
        let recovered_at = now_utc_iso();
        for rec in &mut file.records {
            if let FirstRunState::Running { started_at, .. } = &rec.state {
                rec.state = FirstRunState::Unknown {
                    started_at: started_at.clone(),
                    recovered_at: recovered_at.clone(),
                    detail: "interrupted-while-running".into(),
                };
                changed = true;
            }
        }
        if changed {
            self.save(&file)?;
        }
        Ok(file)
    }

    pub fn save(&self, file: &FirstRunPlacementFile) -> Result<(), EngineError> {
        let bytes = serde_json::to_vec_pretty(file)
            .map_err(|e| EngineError::new(ErrorCode::Other, e.to_string()))?;
        atomic_write(&self.file_path(file.placement_id), &bytes)
    }

    pub fn upsert_record(
        &self,
        placement_id: u32,
        logical_root: &Path,
        record: FirstRunRecord,
    ) -> Result<(), EngineError> {
        let _guard = self.acquire_store_lock(placement_id)?;
        let mut file = self.load(placement_id, logical_root)?;
        file.logical_root = logical_root.to_path_buf();
        if let Some(existing) = file.records.iter_mut().find(|r| {
            r.product_id == record.product_id
                && r.version == record.version
                && r.action_id == record.action_id
        }) {
            *existing = record;
        } else {
            file.records.push(record);
        }
        self.save(&file)
    }

    /// Inserts an `AwaitingConsent` record under the store lock only when no record
    /// exists yet for `(product_id, version, action_id)`. Returns `Ok(true)` if inserted.
    pub fn ensure_awaiting_consent(
        &self,
        placement_id: u32,
        logical_root: &Path,
        record: FirstRunRecord,
    ) -> Result<bool, EngineError> {
        let _guard = self.acquire_store_lock(placement_id)?;
        let mut file = self.load(placement_id, logical_root)?;
        file.logical_root = logical_root.to_path_buf();
        if file.records.iter().any(|r| {
            r.product_id == record.product_id
                && r.version == record.version
                && r.action_id == record.action_id
        }) {
            return Ok(false);
        }
        file.records.push(record);
        self.save(&file)?;
        Ok(true)
    }

    /// Evaluates `should_offer` and persists an initial `AwaitingConsent` record inside a
    /// single store-locked critical section so concurrent completions or `Unknown` transitions
    /// cannot race past auto-offer gating.
    pub fn try_prepare_offer(
        &self,
        placement_id: u32,
        logical_root: &Path,
        is_update: bool,
        when: FirstRunWhen,
        record: FirstRunRecord,
    ) -> Result<PrepareOfferDecision, EngineError> {
        let _guard = self.acquire_store_lock(placement_id)?;
        let mut file = self.load(placement_id, logical_root)?;
        let existing_state = file
            .records
            .iter()
            .find(|r| {
                r.product_id == record.product_id
                    && r.version == record.version
                    && r.action_id == record.action_id
            })
            .map(|r| r.state.clone());
        if !should_offer(existing_state.as_ref(), is_update, when) {
            return Ok(PrepareOfferDecision::DoNotOffer);
        }
        if existing_state.is_none() {
            file.logical_root = logical_root.to_path_buf();
            file.records.push(record);
            self.save(&file)?;
        }
        Ok(PrepareOfferDecision::Offer {
            previous_state: existing_state,
        })
    }

    /// Persists a `Declined` record under the store lock unless the latest on-disk state
    /// is already active or terminal (`Running`, `Completed`, `Failed`, `Unknown`).
    /// Returns `Ok(true)` if persisted, `Ok(false)` if preserved.
    pub fn record_declined_if_allowed(
        &self,
        placement_id: u32,
        logical_root: &Path,
        record: FirstRunRecord,
    ) -> Result<bool, EngineError> {
        let _guard = self.acquire_store_lock(placement_id)?;
        let mut file = self.load(placement_id, logical_root)?;
        file.logical_root = logical_root.to_path_buf();
        if let Some(existing) = file.records.iter_mut().find(|r| {
            r.product_id == record.product_id
                && r.version == record.version
                && r.action_id == record.action_id
        }) {
            if matches!(
                existing.state,
                FirstRunState::Running { .. }
                    | FirstRunState::Completed { .. }
                    | FirstRunState::Failed { .. }
                    | FirstRunState::Unknown { .. }
            ) {
                return Ok(false);
            }
            *existing = record;
        } else {
            file.records.push(record);
        }
        self.save(&file)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_action(kind: FirstRunKind, target: &str) -> FirstRunAction {
        FirstRunAction {
            id: "setup-driver".into(),
            title_ja: "初期設定".into(),
            title_en: "Initial setup".into(),
            summary_ja: "設定ファイルを作成します".into(),
            summary_en: "Creates default configuration".into(),
            kind,
            target: target.into(),
            args: vec!["--init".into()],
            when: FirstRunWhen::InstallOnly,
            timeout_secs: 30,
            on_remove_hint_ja: None,
            on_remove_hint_en: None,
        }
    }

    #[test]
    fn powershell_bom_and_cp932_guard() {
        let ascii = b"Write-Host 'hello'\n";
        let ok_ascii = inspect_script_bytes(FirstRunKind::PowerShellScript, ascii).unwrap();
        assert!(!ok_ascii.has_utf8_bom);
        assert!(ok_ascii.is_script);

        let non_ascii_no_bom = "Write-Host '日本語'\n".as_bytes();
        assert!(inspect_script_bytes(FirstRunKind::PowerShellScript, non_ascii_no_bom).is_err());

        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice("Write-Host '日本語'\n".as_bytes());
        let ok_bom = inspect_script_bytes(FirstRunKind::PowerShellScript, &with_bom).unwrap();
        assert!(ok_bom.has_utf8_bom);
        assert!(ok_bom.preview_text.contains("日本語"));

        // Raw CP932 bytes for "日本語"
        let cp932 = b"Write-Host '\x93\xfa\x96\x7b\x8c\xea'\n";
        assert!(inspect_script_bytes(FirstRunKind::PowerShellScript, cp932).is_err());
    }

    #[test]
    fn bidi_control_and_size_cap_rejected() {
        let rlo = "Write-Host 'abc\u{202E}def'\n".as_bytes();
        let mut rlo_bom = vec![0xEF, 0xBB, 0xBF];
        rlo_bom.extend_from_slice(rlo);
        assert!(inspect_script_bytes(FirstRunKind::PowerShellScript, &rlo_bom).is_err());

        let lri = "Write-Host '\u{2066}x'\n".as_bytes();
        let mut lri_bom = vec![0xEF, 0xBB, 0xBF];
        lri_bom.extend_from_slice(lri);
        assert!(inspect_script_bytes(FirstRunKind::PowerShellScript, &lri_bom).is_err());

        assert!(inspect_script_bytes(FirstRunKind::PowerShellScript, b"a\x00b").is_err());
        assert!(inspect_script_bytes(FirstRunKind::PowerShellScript, b"a\x07b").is_err());

        let oversized = vec![b'a'; MAX_SCRIPT_BYTES + 1];
        assert!(inspect_script_bytes(FirstRunKind::PowerShellScript, &oversized).is_err());
    }

    #[test]
    fn posix_script_rejects_bom_and_missing_shebang() {
        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice(b"#!/bin/sh\necho hi\n");
        assert!(inspect_script_bytes(FirstRunKind::PosixScript, &with_bom).is_err());
        assert!(inspect_script_bytes(FirstRunKind::PosixScript, b"echo hi\n").is_err());
        let ok = inspect_script_bytes(FirstRunKind::PosixScript, b"#!/bin/sh\necho hi\n").unwrap();
        assert_eq!(ok.line_count, 2);
    }

    #[test]
    fn consent_digest_changes_on_any_field_mutation() {
        let a = sample_action(FirstRunKind::PowerShellScript, "setup.ps1");
        let sha = "a".repeat(64);
        let base = ConsentBinding::for_action("demo", "1.0.0", &a, &sha);
        base.verify("demo", "1.0.0", &a, &sha).unwrap();

        let mut mod_args = a.clone();
        mod_args.args.push("--extra".into());
        assert!(base.verify("demo", "1.0.0", &mod_args, &sha).is_err());

        let mut mod_id = a.clone();
        mod_id.id = "other".into();
        assert!(base.verify("demo", "1.0.0", &mod_id, &sha).is_err());

        let bad_sha = "b".repeat(64);
        assert!(base.verify("demo", "1.0.0", &a, &bad_sha).is_err());
        assert!(base.verify("demo", "1.0.1", &a, &sha).is_err());
    }

    #[test]
    fn crash_recovery_promotes_running_to_unknown_and_blocks_auto_reoffer() {
        let tmp = tempfile::tempdir().unwrap();
        let store = FirstRunStore::new(tmp.path());
        let root = tmp.path().join("app");
        let rec = FirstRunRecord {
            placement_id: 7,
            logical_root: root.clone(),
            product_id: "demo".into(),
            version: "1.0.0".into(),
            action_id: "setup".into(),
            target: "setup.sh".into(),
            target_sha256: "a".repeat(64),
            consent_digest: "c".repeat(64),
            state: FirstRunState::Running {
                started_at: "2026-12-25T00:00:00Z".into(),
                pid: Some(1234),
            },
        };
        store.upsert_record(7, &root, rec).unwrap();
        // Pure load MUST keep Running intact (never clobber a live execution).
        let live = store.load(7, &root).unwrap();
        assert!(matches!(live.records[0].state, FirstRunState::Running { .. }));
        // Updating another action via upsert_record must also preserve Running.
        let other = FirstRunRecord {
            placement_id: 7,
            logical_root: root.clone(),
            product_id: "demo".into(),
            version: "1.0.0".into(),
            action_id: "other".into(),
            target: "other.sh".into(),
            target_sha256: "b".repeat(64),
            consent_digest: "d".repeat(64),
            state: FirstRunState::AwaitingConsent,
        };
        store.upsert_record(7, &root, other).unwrap();
        let still_live = store.load(7, &root).unwrap();
        assert!(matches!(
            still_live.records.iter().find(|r| r.action_id == "setup").unwrap().state,
            FirstRunState::Running { .. }
        ));
        // Locked recover_stale promotes Running -> Unknown.
        let recovered = store.recover_stale(7, &root).unwrap();
        assert!(matches!(
            recovered.records.iter().find(|r| r.action_id == "setup").unwrap().state,
            FirstRunState::Unknown { .. }
        ));
        assert!(!should_offer(
            Some(&recovered.records.iter().find(|r| r.action_id == "setup").unwrap().state),
            false,
            FirstRunWhen::InstallOrUpdate
        ));
        assert!(should_offer(None, false, FirstRunWhen::InstallOnly));
        assert!(!should_offer(None, true, FirstRunWhen::InstallOnly));
        assert_eq!(filter_current_attention(&recovered, "demo", "1.0.0").len(), 2);
        assert_eq!(filter_current_attention(&recovered, "demo", "2.0.0").len(), 0);
    }

    #[test]
    fn lone_cr_rejected_in_powershell_and_posix() {
        assert!(inspect_script_bytes(FirstRunKind::PowerShellScript, b"# comment\rWrite-Host hi\n").is_err());
        assert!(inspect_script_bytes(FirstRunKind::PowerShellScript, b"# comment\r\nWrite-Host hi\r\n").is_ok());
        assert!(inspect_script_bytes(FirstRunKind::PosixScript, b"#!/bin/sh\r\necho hi\n").is_err());
        assert!(inspect_script_bytes(FirstRunKind::PosixScript, b"#!/bin/sh\recho hi\n").is_err());
    }

    #[test]
    fn executable_requires_mz_or_elf_magic() {
        assert!(inspect_target_bytes(FirstRunKind::Executable, TargetOs::Windows, "setup.cmd", b"MZtest").is_err());
        assert!(inspect_target_bytes(FirstRunKind::Executable, TargetOs::Windows, "setup.exe", b"echo hi").is_err());
        assert!(inspect_target_bytes(FirstRunKind::Executable, TargetOs::Windows, "setup.exe", b"MZ\x90\x00").is_ok());
        assert!(inspect_target_bytes(FirstRunKind::Executable, TargetOs::Linux, "setup.sh", b"#!/bin/sh\n").is_err());
        assert!(inspect_target_bytes(FirstRunKind::Executable, TargetOs::Linux, "setup", b"\x7FELF\x02").is_ok());
    }

    #[test]
    fn validate_actions_blocks_path_traversal_duplicates_and_wrong_os() {
        let files = BTreeSet::from(["setup.ps1".to_owned(), "setup.sh".to_owned()]);
        let win_ok = sample_action(FirstRunKind::PowerShellScript, "setup.ps1");
        validate_actions(&[win_ok.clone()], &files, TargetOs::Windows).unwrap();
        assert!(validate_actions(&[win_ok.clone(), win_ok], &files, TargetOs::Windows).is_err());

        let mut traversal = sample_action(FirstRunKind::PosixScript, "../evil.sh");
        assert!(validate_actions(&[traversal.clone()], &files, TargetOs::Linux).is_err());
        traversal.target = "setup.sh".into();
        assert!(validate_actions(&[traversal.clone()], &files, TargetOs::Windows).is_err());
        validate_actions(&[traversal], &files, TargetOs::Linux).unwrap();
    }

    #[test]
    fn conditional_transitions_preserve_active_and_terminal_states() {
        let tmp = tempfile::tempdir().unwrap();
        let store = FirstRunStore::new(tmp.path());
        let root = tmp.path().join("app");
        let mk = |id: &str, state: FirstRunState| FirstRunRecord {
            placement_id: 9,
            logical_root: root.clone(),
            product_id: "demo".into(),
            version: "1.0.0".into(),
            action_id: id.into(),
            target: "setup.sh".into(),
            target_sha256: "a".repeat(64),
            consent_digest: "b".repeat(64),
            state,
        };

        // ensure_awaiting_consent inserts once, never overwrites existing states.
        assert!(store.ensure_awaiting_consent(9, &root, mk("a", FirstRunState::AwaitingConsent)).unwrap());
        assert!(!store.ensure_awaiting_consent(9, &root, mk("a", FirstRunState::AwaitingConsent)).unwrap());

        // Declined allowed over AwaitingConsent or None.
        assert!(store.record_declined_if_allowed(9, &root, mk("a", FirstRunState::Declined { decided_at: "t".into() })).unwrap());
        assert!(!store.ensure_awaiting_consent(9, &root, mk("a", FirstRunState::AwaitingConsent)).unwrap());

        // Declined MUST NOT overwrite Running / Completed / Failed / Unknown.
        for (id, st) in [
            ("run", FirstRunState::Running { started_at: "t".into(), pid: Some(1) }),
            ("ok", FirstRunState::Completed { finished_at: "t".into(), exit_code: 0 }),
            ("fail", FirstRunState::Failed { finished_at: "t".into(), exit_code: Some(1), timed_out: false, detail: "e".into() }),
            ("unk", FirstRunState::Unknown { started_at: "t".into(), recovered_at: "t2".into(), detail: "d".into() }),
        ] {
            store.upsert_record(9, &root, mk(id, st)).unwrap();
            assert!(!store.record_declined_if_allowed(9, &root, mk(id, FirstRunState::Declined { decided_at: "t3".into() })).unwrap());
        }

        // Mismatched placement_id in state file fails closed.
        let bad = FirstRunPlacementFile {
            schema: FIRST_RUN_STORE_SCHEMA,
            placement_id: 99,
            logical_root: root.clone(),
            records: Vec::new(),
        };
        atomic_write(&store.file_path(9), &serde_json::to_vec(&bad).unwrap()).unwrap();
        assert!(store.load(9, &root).is_err());
    }

    #[test]
    fn try_prepare_offer_is_atomic_against_terminal_and_update_states() {
        let tmp = tempfile::tempdir().unwrap();
        let store = FirstRunStore::new(tmp.path());
        let root = tmp.path().join("app");
        let mk = |id: &str, state: FirstRunState| FirstRunRecord {
            placement_id: 11,
            logical_root: root.clone(),
            product_id: "demo".into(),
            version: "1.0.0".into(),
            action_id: id.into(),
            target: "setup.sh".into(),
            target_sha256: "a".repeat(64),
            consent_digest: "b".repeat(64),
            state,
        };

        // First call persists AwaitingConsent and offers.
        assert_eq!(
            store
                .try_prepare_offer(
                    11,
                    &root,
                    false,
                    FirstRunWhen::InstallOnly,
                    mk("a", FirstRunState::AwaitingConsent)
                )
                .unwrap(),
            PrepareOfferDecision::Offer {
                previous_state: None
            }
        );
        // Repeat call while AwaitingConsent still offers.
        assert_eq!(
            store
                .try_prepare_offer(
                    11,
                    &root,
                    false,
                    FirstRunWhen::InstallOnly,
                    mk("a", FirstRunState::AwaitingConsent)
                )
                .unwrap(),
            PrepareOfferDecision::Offer {
                previous_state: Some(FirstRunState::AwaitingConsent)
            }
        );
        // Update skips InstallOnly even when never recorded.
        assert_eq!(
            store
                .try_prepare_offer(
                    11,
                    &root,
                    true,
                    FirstRunWhen::InstallOnly,
                    mk("b", FirstRunState::AwaitingConsent)
                )
                .unwrap(),
            PrepareOfferDecision::DoNotOffer
        );
        // Active / terminal / declined states block auto-offer.
        for (id, st) in [
            ("run", FirstRunState::Running { started_at: "t".into(), pid: Some(1) }),
            ("ok", FirstRunState::Completed { finished_at: "t".into(), exit_code: 0 }),
            ("fail", FirstRunState::Failed { finished_at: "t".into(), exit_code: Some(1), timed_out: false, detail: "e".into() }),
            ("unk", FirstRunState::Unknown { started_at: "t".into(), recovered_at: "t2".into(), detail: "d".into() }),
            ("dec", FirstRunState::Declined { decided_at: "t".into() }),
        ] {
            store.upsert_record(11, &root, mk(id, st)).unwrap();
            assert_eq!(
                store
                    .try_prepare_offer(
                        11,
                        &root,
                        false,
                        FirstRunWhen::InstallOrUpdate,
                        mk(id, FirstRunState::AwaitingConsent)
                    )
                    .unwrap(),
                PrepareOfferDecision::DoNotOffer
            );
        }
    }
}
