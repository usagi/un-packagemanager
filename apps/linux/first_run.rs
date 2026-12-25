//! GNU/Linux safe `first-run` execution gate (`first-run-v1`, `#![forbid(unsafe_code)]`).
//!
//! Hardened guarantees:
//! - Uses writable per-product `UNPM_APP_DATA_DIR` as `current_dir`, keeping `active_dir`
//!   (`UNPM_INSTALL_ROOT`) immutable, and re-verifies `active_dir` after execution.
//! - Rejects root execution, symlink targets, non-ELF executables, lone CR / BOM-in-POSIX /
//!   missing-shebang / BiDi / oversized scripts.
//! - Re-verifies full managed installation under `flock` immediately before spawn (TOCTOU).
//! - Always kills the process group after parent exit (even exit 0), drains stdout/stderr
//!   to EOF keeping the trailing 16 KiB, and enforces a bounded 2 s reader deadline.

use anyhow::{Context, Result, bail, ensure};
use rustix::process::{Pid, Signal, geteuid, kill_process_group};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::Read,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use unpm_engine::{
    first_run::{
        ConsentBinding, FirstRunAction, FirstRunKind, FirstRunRecord, FirstRunState, FirstRunStore,
        InspectedScript, PrepareOfferDecision, TargetOs, filter_current_attention,
        inspect_target_bytes, now_utc_iso,
    },
    journal::{OperationJournal, OperationKind, OperationLease, OperationPhase},
    paths::UserPaths,
};

const MAX_CAPTURE_BYTES: usize = 16 * 1024;
const DRAIN_DEADLINE: Duration = Duration::from_secs(2);
const KILL_WAIT_DEADLINE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
pub struct PreparedFirstRun {
    pub action: FirstRunAction,
    pub inspected: InspectedScript,
    pub consent: ConsentBinding,
    pub previous_state: Option<FirstRunState>,
}

#[derive(Clone, Debug, Default)]
pub struct StreamCapture {
    pub tail: String,
    pub truncated: bool,
    pub io_error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct FirstRunOutcome {
    pub action_id: String,
    pub state: FirstRunState,
    pub stdout: StreamCapture,
    pub stderr: StreamCapture,
}

fn read_verified_target(
    active_dir: &Path,
    files: &BTreeMap<String, String>,
    action: &FirstRunAction,
) -> Result<(Vec<u8>, InspectedScript)> {
    let expected_sha = files
        .get(&action.target)
        .context("first-run target missing from verified manifest")?;
    let target_path = active_dir.join(&action.target);
    let meta = target_path
        .symlink_metadata()
        .with_context(|| format!("missing first-run target {}", target_path.display()))?;
    ensure!(
        meta.is_file() && !meta.file_type().is_symlink(),
        "first-run target is not a regular file: {}",
        target_path.display()
    );
    ensure!(
        meta.permissions().mode() & 0o111 != 0,
        "first-run target is not executable (mode 0755 expected): {}",
        action.target
    );
    let bytes = fs::read(&target_path)?;
    let inspected = inspect_target_bytes(action.kind, TargetOs::Linux, &action.target, &bytes)?;
    ensure!(
        inspected.sha256.eq_ignore_ascii_case(expected_sha),
        "first-run target SHA-256 mismatch for {}",
        action.target
    );
    ensure!(
        hex::encode(Sha256::digest(&bytes)).eq_ignore_ascii_case(expected_sha),
        "raw SHA-256 mismatch for {}",
        action.target
    );
    Ok((bytes, inspected))
}

fn ensure_app_data_dir(paths: &UserPaths, product_id: &str) -> Result<PathBuf> {
    let dir = paths.data_dir.join("app-data").join(product_id);
    fs::create_dir_all(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    Ok(dir)
}

fn load_safely(store: &FirstRunStore, placement_id: u32, logical_root: &Path) -> Result<unpm_engine::first_run::FirstRunPlacementFile> {
    match crate::real_dir(logical_root).and_then(|f| {
        f.try_lock()?;
        Ok(f)
    }) {
        Ok(_lock) => store.recover_stale(placement_id, logical_root).map_err(|e| anyhow::anyhow!("{e}")),
        Err(_) => store.load(placement_id, logical_root).map_err(|e| anyhow::anyhow!("{e}")),
    }
}

pub fn prepare_disclosures(
    paths: &UserPaths,
    placement_id: u32,
    logical_root: &Path,
    active_dir: &Path,
    product_id: &str,
    version: &str,
    files: &BTreeMap<String, String>,
    actions: &[FirstRunAction],
    is_update: bool,
) -> Result<Vec<PreparedFirstRun>> {
    if actions.is_empty() {
        return Ok(Vec::new());
    }
    let store = FirstRunStore::new(&paths.data_dir);
    let _ = load_safely(&store, placement_id, logical_root)?;
    let mut out = Vec::new();

    for action in actions {
        let (_, inspected) = read_verified_target(active_dir, files, action)?;
        let consent = ConsentBinding::for_action(product_id, version, action, &inspected.sha256);
        let decision = store.try_prepare_offer(
            placement_id,
            logical_root,
            is_update,
            action.when,
            FirstRunRecord {
                placement_id,
                logical_root: logical_root.to_path_buf(),
                product_id: product_id.to_owned(),
                version: version.to_owned(),
                action_id: action.id.clone(),
                target: action.target.clone(),
                target_sha256: inspected.sha256.clone(),
                consent_digest: consent.consent_digest.clone(),
                state: FirstRunState::AwaitingConsent,
            },
        )?;
        if let PrepareOfferDecision::Offer { previous_state } = decision {
            out.push(PreparedFirstRun {
                action: action.clone(),
                inspected,
                consent,
                previous_state,
            });
        }
    }
    Ok(out)
}

pub fn record_declined(
    paths: &UserPaths,
    placement_id: u32,
    logical_root: &Path,
    product_id: &str,
    version: &str,
    action: &FirstRunAction,
    consent: &ConsentBinding,
) -> Result<bool> {
    let store = FirstRunStore::new(&paths.data_dir);
    let updated = store.record_declined_if_allowed(
        placement_id,
        logical_root,
        FirstRunRecord {
            placement_id,
            logical_root: logical_root.to_path_buf(),
            product_id: product_id.to_owned(),
            version: version.to_owned(),
            action_id: action.id.clone(),
            target: action.target.clone(),
            target_sha256: consent.target_sha256.clone(),
            consent_digest: consent.consent_digest.clone(),
            state: FirstRunState::Declined {
                decided_at: now_utc_iso(),
            },
        },
    )?;
    Ok(updated)
}

/// Strictly filters attention records to the current `(product_id, version)` without
/// clobbering any live `Running` execution.
pub fn attention_status(
    paths: &UserPaths,
    placement_id: u32,
    logical_root: &Path,
    product_id: &str,
    version: &str,
) -> Result<Vec<FirstRunRecord>> {
    let store = FirstRunStore::new(&paths.data_dir);
    let file = load_safely(&store, placement_id, logical_root)?;
    Ok(filter_current_attention(&file, product_id, version))
}

pub fn review_items(
    paths: &UserPaths,
    placement_id: u32,
    logical_root: &Path,
    info: &crate::backend::LinuxFirstRunInfo,
) -> Result<Vec<PreparedFirstRun>> {
    if info.actions.is_empty() {
        return Ok(Vec::new());
    }
    let store = FirstRunStore::new(&paths.data_dir);
    let file = load_safely(&store, placement_id, logical_root)?;
    let attention = filter_current_attention(&file, &info.product_id, &info.version);
    let mut items = Vec::new();
    for rec in attention {
        if let Some(action) = info.actions.iter().find(|a| a.id == rec.action_id) {
            let (_, inspected) = read_verified_target(&info.active_dir, &info.files, action)?;
            let consent = ConsentBinding::for_action(
                &info.product_id,
                &info.version,
                action,
                &inspected.sha256,
            );
            items.push(PreparedFirstRun {
                action: action.clone(),
                inspected,
                consent,
                previous_state: Some(rec.state),
            });
        }
    }
    Ok(items)
}

#[derive(Default)]
struct SharedTail {
    ring: VecDeque<u8>,
    truncated: bool,
    io_error: Option<String>,
}

fn spawn_tail_drain<R: Read + Send + 'static>(
    mut reader: R,
) -> (Arc<Mutex<SharedTail>>, mpsc::Receiver<()>) {
    let shared = Arc::new(Mutex::new(SharedTail::default()));
    let worker_shared = Arc::clone(&shared);
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if let Ok(mut st) = worker_shared.lock() {
                        if n >= MAX_CAPTURE_BYTES {
                            st.ring.clear();
                            st.ring.extend(&buf[n - MAX_CAPTURE_BYTES..n]);
                            st.truncated = true;
                        } else {
                            let overflow = (st.ring.len() + n).saturating_sub(MAX_CAPTURE_BYTES);
                            if overflow > 0 {
                                st.ring.drain(..overflow);
                                st.truncated = true;
                            }
                            st.ring.extend(&buf[..n]);
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    if let Ok(mut st) = worker_shared.lock() {
                        st.io_error = Some(e.to_string());
                    }
                    break;
                }
            }
        }
        let _ = tx.send(());
    });
    (shared, rx)
}

fn recv_capture(
    handle: Option<(Arc<Mutex<SharedTail>>, mpsc::Receiver<()>)>,
    deadline: Instant,
) -> StreamCapture {
    let Some((shared, rx)) = handle else {
        return StreamCapture::default();
    };
    let rem = deadline.saturating_duration_since(Instant::now());
    let wait_res = rx.recv_timeout(rem);
    let mut cap = if let Ok(st) = shared.lock() {
        let tail_bytes: Vec<u8> = st.ring.iter().copied().collect();
        StreamCapture {
            tail: String::from_utf8_lossy(&tail_bytes).into_owned(),
            truncated: st.truncated,
            io_error: st.io_error.clone(),
        }
    } else {
        StreamCapture::default()
    };
    match wait_res {
        Ok(()) => cap,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            cap.truncated = true;
            cap.io_error = Some("stream drain timed out".into());
            cap
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            if cap.io_error.is_none() {
                cap.io_error = Some("stream reader disconnected".into());
            }
            cap
        }
    }
}

fn wait_bounded(child: &mut Child, timeout: Duration) -> Result<Option<ExitStatus>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(st) = child.try_wait()? {
            return Ok(Some(st));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(25));
    }
}

/// RAII guard owning a spawned child and its process group. Any early return
/// (e.g. PID persistence failure or `try_wait` error) terminates and reaps the group.
struct ProcessGroupGuard {
    child: Option<Child>,
    pgid: Option<Pid>,
}

impl ProcessGroupGuard {
    fn new(child: Child) -> Self {
        let pgid = Pid::from_raw(child.id() as i32);
        Self {
            child: Some(child),
            pgid,
        }
    }

    fn pid(&self) -> u32 {
        self.child.as_ref().map_or(0, Child::id)
    }

    fn child_mut(&mut self) -> &mut Child {
        self.child.as_mut().expect("child already taken")
    }

    fn kill_group(&self) -> std::result::Result<(), rustix::io::Errno> {
        if let Some(pgid) = self.pgid {
            match kill_process_group(pgid, Signal::KILL) {
                Ok(()) | Err(rustix::io::Errno::SRCH) => Ok(()),
                Err(e) => Err(e),
            }
        } else {
            Ok(())
        }
    }

    fn terminate_and_wait(&mut self, timeout: Duration) -> (Option<ExitStatus>, Option<String>) {
        let mut errs = Vec::new();
        if let Err(e) = self.kill_group() {
            errs.push(format!("kill_process_group: {e}"));
        }
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            match wait_bounded(child, timeout) {
                Ok(Some(st)) => {
                    self.child = None;
                    return (
                        Some(st),
                        if errs.is_empty() {
                            None
                        } else {
                            Some(errs.join("; "))
                        },
                    );
                }
                Ok(None) => {
                    errs.push("process did not terminate within grace period".into());
                }
                Err(e) => {
                    errs.push(format!("wait failed: {e}"));
                }
            }
        }
        (None, Some(errs.join("; ")))
    }

    fn disarm(&mut self) {
        self.child = None;
    }
}

impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        if self.child.is_some() {
            let _ = self.terminate_and_wait(KILL_WAIT_DEADLINE);
        }
    }
}

fn resolve_outcome_state(
    started_at: String,
    finished_at: String,
    timeout_secs: u64,
    status: Option<ExitStatus>,
    timed_out: bool,
    term_err: Option<String>,
    integrity_err: Option<String>,
) -> FirstRunState {
    if status.is_none() {
        return FirstRunState::Unknown {
            started_at,
            recovered_at: finished_at,
            detail: term_err.unwrap_or_else(|| "exit status unavailable".into()),
        };
    }
    if let Some(err) = integrity_err {
        let mut parts = Vec::new();
        if timed_out {
            parts.push(format!("timed out after {timeout_secs}s"));
        }
        parts.push(err);
        if let Some(te) = term_err {
            parts.push(te);
        }
        return FirstRunState::Failed {
            finished_at,
            exit_code: status.and_then(|s| s.code()),
            timed_out,
            detail: parts.join("; "),
        };
    }
    if timed_out {
        let detail = match term_err {
            Some(te) => format!("timed out after {timeout_secs}s ({te})"),
            None => format!("timed out after {timeout_secs}s"),
        };
        return FirstRunState::Failed {
            finished_at,
            exit_code: status.and_then(|s| s.code()),
            timed_out: true,
            detail,
        };
    }
    if let Some(te) = term_err {
        return FirstRunState::Unknown {
            started_at,
            recovered_at: finished_at,
            detail: format!(
                "parent exited ({:?}) but background process group termination failed: {te}",
                status.and_then(|s| s.code())
            ),
        };
    }
    let st = status.expect("checked Some");
    if st.success() {
        FirstRunState::Completed {
            finished_at,
            exit_code: st.code().unwrap_or(0),
        }
    } else {
        let code = st.code().unwrap_or(-1);
        FirstRunState::Failed {
            finished_at,
            exit_code: Some(code),
            timed_out: false,
            detail: format!("exited with code {code}"),
        }
    }
}

pub fn execute_action(
    paths: &UserPaths,
    placement_id: u32,
    logical_root: &Path,
    active_dir: &Path,
    product_id: &str,
    version: &str,
    _files: &BTreeMap<String, String>,
    action: &FirstRunAction,
    consent: &ConsentBinding,
) -> Result<FirstRunOutcome> {
    ensure!(
        !geteuid().is_root(),
        "refusing to run first-run action as root"
    );
    if action.kind == FirstRunKind::PowerShellScript {
        bail!("power-shell-script first-run action is not supported on Linux");
    }
    let dir_lock = crate::real_dir(logical_root)?;
    dir_lock.try_lock().context("placement is busy")?;

    // R2-02 / R2-03: unconditionally verify live installation, manifest, and exact action under lock.
    let (_, live_state) = crate::backend::inspect_any(logical_root, false)?;
    let live_info = crate::backend::load_first_run_info(logical_root)?;
    ensure!(
        live_state.product == product_id
            && live_state.version.to_string() == version
            && live_state.active_root.0 == active_dir
            && live_info.product_id == product_id
            && live_info.version == version
            && live_info.active_dir == active_dir,
        "installed version or active directory changed before first-run execution"
    );
    let live_action = live_info
        .actions
        .iter()
        .find(|a| a.id == action.id)
        .context("first-run action missing from live manifest")?;
    ensure!(
        live_action == action,
        "first-run action declaration changed before execution"
    );

    let (_, inspected) = read_verified_target(&live_info.active_dir, &live_info.files, live_action)?;
    consent
        .verify(&live_info.product_id, &live_info.version, live_action, &inspected.sha256)
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    // F-02: execute with writable per-product app data directory as current_dir.
    let app_data_dir = ensure_app_data_dir(paths, &live_info.product_id)?;

    let store = FirstRunStore::new(&paths.data_dir);
    let journal = OperationJournal::new(&paths.data_dir);
    let started_at = now_utc_iso();
    store.upsert_record(
        placement_id,
        logical_root,
        FirstRunRecord {
            placement_id,
            logical_root: logical_root.to_path_buf(),
            product_id: live_info.product_id.clone(),
            version: live_info.version.clone(),
            action_id: live_action.id.clone(),
            target: live_action.target.clone(),
            target_sha256: inspected.sha256.clone(),
            consent_digest: consent.consent_digest.clone(),
            state: FirstRunState::Running {
                started_at: started_at.clone(),
                pid: None,
            },
        },
    )?;
    let journal_lease: Option<OperationLease> = journal
        .start(placement_id, OperationKind::FirstRun, &live_info.product_id)
        .ok();
    if let Some(ref lease) = journal_lease {
        let _ = journal.record_step(
            lease,
            &live_action.id,
            OperationPhase::Started,
            Some(inspected.sha256.clone()),
        );
    }

    let target_path = live_info.active_dir.join(&live_action.target);
    let mut cmd = Command::new(&target_path);
    cmd.args(&live_action.args)
        .current_dir(&app_data_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .env_clear();

    for key in [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "TMPDIR",
        "LANG",
        "LC_ALL",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
    ] {
        if let Some(val) = std::env::var_os(key) {
            cmd.env(key, val);
        }
    }
    cmd.env("UNPM_PRODUCT_ID", &live_info.product_id)
        .env("UNPM_PRODUCT_VERSION", &live_info.version)
        .env("UNPM_INSTALL_ROOT", &live_info.active_dir)
        .env("UNPM_APP_DATA_DIR", &app_data_dir);

    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let state = FirstRunState::Failed {
                finished_at: now_utc_iso(),
                exit_code: None,
                timed_out: false,
                detail: format!("spawn failed: {e}"),
            };
            store.upsert_record(
                placement_id,
                logical_root,
                FirstRunRecord {
                    placement_id,
                    logical_root: logical_root.to_path_buf(),
                    product_id: live_info.product_id.clone(),
                    version: live_info.version.clone(),
                    action_id: live_action.id.clone(),
                    target: live_action.target.clone(),
                    target_sha256: inspected.sha256,
                    consent_digest: consent.consent_digest.clone(),
                    state,
                },
            )?;
            if let Some(ref lease) = journal_lease {
                let _ = journal.record_step(
                    lease,
                    &live_action.id,
                    OperationPhase::StepFailed,
                    Some(format!("spawn failed: {e}")),
                );
            }
            return Err(e.into());
        }
    };

    // R2-01: immediately wrap spawned child in RAII guard so ANY early return kills & reaps group.
    let mut guard = ProcessGroupGuard::new(child);
    let pid = guard.pid();
    store.upsert_record(
        placement_id,
        logical_root,
        FirstRunRecord {
            placement_id,
            logical_root: logical_root.to_path_buf(),
            product_id: live_info.product_id.clone(),
            version: live_info.version.clone(),
            action_id: live_action.id.clone(),
            target: live_action.target.clone(),
            target_sha256: inspected.sha256.clone(),
            consent_digest: consent.consent_digest.clone(),
            state: FirstRunState::Running {
                started_at: started_at.clone(),
                pid: Some(pid),
            },
        },
    )?;

    let out_rx = guard.child_mut().stdout.take().map(spawn_tail_drain);
    let err_rx = guard.child_mut().stderr.take().map(spawn_tail_drain);
    let deadline = Instant::now() + Duration::from_secs(live_action.timeout_secs);
    let mut timed_out = false;
    let mut term_err: Option<String> = None;
    let status = loop {
        if let Some(st) = guard.child_mut().try_wait()? {
            guard.disarm();
            // F-01: ALWAYS kill process group after parent exits so grandchildren cannot hold pipes open.
            if let Err(e) = guard.kill_group() {
                term_err = Some(format!("post-exit kill_process_group: {e}"));
            }
            break Some(st);
        }
        if Instant::now() >= deadline {
            timed_out = true;
            let (st, err) = guard.terminate_and_wait(KILL_WAIT_DEADLINE);
            term_err = err;
            break st;
        }
        thread::sleep(Duration::from_millis(50));
    };

    let drain_deadline = Instant::now() + DRAIN_DEADLINE;
    let stdout = recv_capture(out_rx, drain_deadline);
    let stderr = recv_capture(err_rx, drain_deadline);

    // F-02 / R2-02: verify immutable active_dir and installed identity were not altered.
    let integrity_err = match crate::backend::inspect_any(logical_root, false) {
        Ok((_, post_state)) => {
            if post_state.product != live_state.product
                || post_state.version != live_state.version
                || post_state.active_root != live_state.active_root
                || post_state.digest != live_state.digest
            {
                Some("active directory identity or digest changed during first-run".to_owned())
            } else {
                None
            }
        }
        Err(e) => Some(format!("active directory modified during first-run: {e:#}")),
    };

    let finished_at = now_utc_iso();
    let state = resolve_outcome_state(
        started_at,
        finished_at,
        live_action.timeout_secs,
        status,
        timed_out,
        term_err,
        integrity_err,
    );
    let phase = if matches!(state, FirstRunState::Completed { .. }) {
        OperationPhase::Completed
    } else {
        OperationPhase::StepFailed
    };
    store.upsert_record(
        placement_id,
        logical_root,
        FirstRunRecord {
            placement_id,
            logical_root: logical_root.to_path_buf(),
            product_id: live_info.product_id,
            version: live_info.version,
            action_id: live_action.id.clone(),
            target: live_action.target.clone(),
            target_sha256: inspected.sha256,
            consent_digest: consent.consent_digest.clone(),
            state: state.clone(),
        },
    )?;
    if let Some(ref lease) = journal_lease {
        let _ = journal.record_step(lease, &live_action.id, phase, None);
        let _ = journal.clear_if_completed(lease);
    }
    Ok(FirstRunOutcome {
        action_id: live_action.id.clone(),
        state,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use unpm_engine::first_run::FirstRunWhen;

    fn test_paths(base: &Path) -> UserPaths {
        UserPaths {
            config_dir: base.join("cfg"),
            data_dir: base.join("data"),
            cache_dir: base.join("cache"),
            state_dir: base.join("state"),
            runtime_dir: None,
            legacy_config_dir: None,
            legacy_data_dir: None,
        }
    }

    fn make_posix_action(id: &str, target: &str, timeout_secs: u64) -> FirstRunAction {
        FirstRunAction {
            id: id.into(),
            title_ja: "テスト".into(),
            title_en: "Test".into(),
            summary_ja: "検証用".into(),
            summary_en: "Verify".into(),
            kind: FirstRunKind::PosixScript,
            target: target.into(),
            args: vec![],
            when: FirstRunWhen::InstallOnly,
            timeout_secs,
            on_remove_hint_ja: None,
            on_remove_hint_en: None,
        }
    }

    fn setup_installed_fixture(
        root: &Path,
        script_name: &str,
        body: &[u8],
        action: &FirstRunAction,
    ) -> (PathBuf, BTreeMap<String, String>) {
        let active = root.join("demo-1.0.0");
        fs::create_dir_all(&active).unwrap();
        fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&active, fs::Permissions::from_mode(0o700)).unwrap();
        let bin = active.join("demo");
        fs::write(&bin, b"#!/bin/sh\necho app\n").unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        let sp = active.join(script_name);
        fs::write(&sp, body).unwrap();
        fs::set_permissions(&sp, fs::Permissions::from_mode(0o755)).unwrap();
        let bundle_bytes = serde_json::to_vec(&serde_json::json!({
            "schema": 1,
            "min_unpm": "2.5.0",
            "actions": [action],
        }))
        .unwrap();
        let bp = active.join(unpm_engine::first_run::FIRST_RUN_MANIFEST_FILE);
        fs::write(&bp, &bundle_bytes).unwrap();
        fs::set_permissions(&bp, fs::Permissions::from_mode(0o644)).unwrap();

        let mut files = BTreeMap::new();
        files.insert("demo".into(), hex::encode(Sha256::digest(b"#!/bin/sh\necho app\n")));
        files.insert(script_name.into(), hex::encode(Sha256::digest(body)));
        files.insert(
            unpm_engine::first_run::FIRST_RUN_MANIFEST_FILE.into(),
            hex::encode(Sha256::digest(&bundle_bytes)),
        );
        let manifest = serde_json::json!({
            "format": crate::backend::FORMAT_V1,
            "product": "demo",
            "target": crate::backend::TARGET_LINUX,
            "version": "1.0.0",
            "archive": "0".repeat(64),
            "files": files,
            "executables": ["demo", script_name],
            "launch": "demo",
            "first_run": [action],
        });
        let mp = active.join("un-package.json");
        fs::write(&mp, serde_json::to_vec(&manifest).unwrap()).unwrap();
        fs::set_permissions(&mp, fs::Permissions::from_mode(0o600)).unwrap();
        let link = root.join("current");
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink("demo-1.0.0", &link).unwrap();
        (active, files)
    }

    #[test]
    fn process_group_guard_kills_child_on_drop() {
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c").arg("sleep 60").process_group(0);
        let child = cmd.spawn().unwrap();
        let pid = child.id();
        {
            let _guard = ProcessGroupGuard::new(child);
            assert!(Path::new(&format!("/proc/{pid}")).exists());
        }
        thread::sleep(Duration::from_millis(100));
        assert!(
            !Path::new(&format!("/proc/{pid}")).exists(),
            "ProcessGroupGuard::drop left child {pid} alive"
        );
    }

    #[test]
    fn post_exit_termination_error_yields_unknown_never_completed() {
        let ok_status = Command::new("/bin/true").status().unwrap();
        let st = resolve_outcome_state(
            "s".into(),
            "f".into(),
            10,
            Some(ok_status),
            false,
            Some("post-exit kill_process_group: EPERM".into()),
            None,
        );
        assert!(matches!(st, FirstRunState::Unknown { .. }));
    }

    #[test]
    fn tampered_script_rejected_before_spawn() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = test_paths(tmp.path());
        let root = tmp.path().join("app");
        let action = make_posix_action("setup", "setup.sh", 10);
        let (active, files) =
            setup_installed_fixture(&root, "setup.sh", b"#!/bin/sh\necho ok\n", &action);
        let sp = active.join("setup.sh");
        let prepared =
            prepare_disclosures(&paths, 1, &root, &active, "demo", "1.0.0", &files, &[action.clone()], false)
                .unwrap();
        fs::write(&sp, b"#!/bin/sh\necho tampered\n").unwrap();
        assert!(
            execute_action(&paths, 1, &root, &active, "demo", "1.0.0", &files, &action, &prepared[0].consent)
                .is_err()
        );
    }

    #[test]
    fn env_strip_and_writable_app_data_dir_work() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = test_paths(tmp.path());
        let root = tmp.path().join("app");
        let action = make_posix_action("env-check", "setup.sh", 10);
        let body = b"#!/bin/sh\necho PROD=$UNPM_PRODUCT_ID\necho LD=$LD_PRELOAD\necho PAUSE=$UNPM_PAUSE_AT\necho ok > config.json\n";
        let (active, files) = setup_installed_fixture(&root, "setup.sh", body, &action);
        let prepared =
            prepare_disclosures(&paths, 2, &root, &active, "demo", "1.0.0", &files, &[action.clone()], false)
                .unwrap();
        let outcome =
            execute_action(&paths, 2, &root, &active, "demo", "1.0.0", &files, &action, &prepared[0].consent)
                .unwrap();
        assert!(matches!(outcome.state, FirstRunState::Completed { exit_code: 0, .. }));
        assert!(outcome.stdout.tail.contains("PROD=demo"));
        assert!(outcome.stdout.tail.contains("LD=\n"));
        assert!(outcome.stdout.tail.contains("PAUSE=\n"));
        // File written via relative path lands in writable app-data dir, NOT immutable active_dir!
        assert!(!active.join("config.json").exists());
        assert!(paths.data_dir.join("app-data").join("demo").join("config.json").is_file());
    }

    #[test]
    fn grandchild_holding_pipe_does_not_hang_after_parent_exits() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = test_paths(tmp.path());
        let root = tmp.path().join("app");
        let action = make_posix_action("bg", "bg.sh", 15);
        let body = b"#!/bin/sh\nsleep 60 &\necho parent-done\nexit 0\n";
        let (active, files) = setup_installed_fixture(&root, "bg.sh", body, &action);
        let prepared =
            prepare_disclosures(&paths, 4, &root, &active, "demo", "1.0.0", &files, &[action.clone()], false)
                .unwrap();
        let started = Instant::now();
        let outcome =
            execute_action(&paths, 4, &root, &active, "demo", "1.0.0", &files, &action, &prepared[0].consent)
                .unwrap();
        assert!(matches!(outcome.state, FirstRunState::Completed { exit_code: 0, .. }));
        assert!(outcome.stdout.tail.contains("parent-done"));
        assert!(started.elapsed() < Duration::from_secs(5), "hung waiting on grandchild pipe!");
    }

    #[test]
    fn large_stdout_over_16kib_succeeds_and_keeps_tail() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = test_paths(tmp.path());
        let root = tmp.path().join("app");
        let action = make_posix_action("big", "big.sh", 15);
        let body = b"#!/bin/sh\ni=0\nwhile [ $i -lt 500 ]; do echo \"LINE_${i}_XXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX\"; i=$((i+1)); done\necho TAIL_MARKER_END\n";
        let (active, files) = setup_installed_fixture(&root, "big.sh", body, &action);
        let prepared =
            prepare_disclosures(&paths, 5, &root, &active, "demo", "1.0.0", &files, &[action.clone()], false)
                .unwrap();
        let outcome =
            execute_action(&paths, 5, &root, &active, "demo", "1.0.0", &files, &action, &prepared[0].consent)
                .unwrap();
        assert!(matches!(outcome.state, FirstRunState::Completed { exit_code: 0, .. }));
        assert!(outcome.stdout.truncated);
        assert!(outcome.stdout.tail.contains("TAIL_MARKER_END"));
    }

    #[test]
    fn timeout_kills_process_group_including_grandchild() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = test_paths(tmp.path());
        let root = tmp.path().join("app");
        let pid_file = tmp.path().join("gc.pid");
        let body = format!(
            "#!/bin/sh\nsleep 60 &\necho $! > '{}'\nwait\n",
            pid_file.display()
        );
        let action = make_posix_action("hang", "hang.sh", 5);
        let (active, files) = setup_installed_fixture(&root, "hang.sh", body.as_bytes(), &action);
        let prepared =
            prepare_disclosures(&paths, 3, &root, &active, "demo", "1.0.0", &files, &[action.clone()], false)
                .unwrap();
        let outcome =
            execute_action(&paths, 3, &root, &active, "demo", "1.0.0", &files, &action, &prepared[0].consent)
                .unwrap();
        assert!(matches!(
            outcome.state,
            FirstRunState::Failed { timed_out: true, .. }
        ));
        if let Ok(txt) = fs::read_to_string(&pid_file)
            && let Ok(gc_pid) = txt.trim().parse::<i32>()
        {
            thread::sleep(Duration::from_millis(200));
            assert!(
                !Path::new(&format!("/proc/{gc_pid}")).exists(),
                "grandchild process {gc_pid} is still alive!"
            );
        }
    }
}
