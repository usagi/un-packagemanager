//! Windows safe `first-run` execution gate (`first-run-v1`).
//!
//! Hardened guarantees:
//! - Executes only user-consented actions declared inside SHA-256-verified release archives.
//! - Rejects elevated execution, symlink/reparse-point targets, non-MZ `.exe` executables,
//!   and lone CR / BiDi / CP932 / oversized scripts.
//! - Uses `CREATE_SUSPENDED` -> `AssignProcessToJobObject(KILL_ON_JOB_CLOSE)` -> `ResumeThread`
//!   so no grandchild can escape the Job Object before assignment.
//! - Re-verifies full managed manifest under placement lock immediately before spawn (TOCTOU).
//! - Always terminates the Job Object after parent exit (even exit 0), drains stdout/stderr
//!   to EOF keeping the trailing 16 KiB, and enforces a bounded 2 s reader join deadline.

use crate::portable::{self, Manifest};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::VecDeque,
    fs,
    io::Read,
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::Path,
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
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_SUSPENDED: u32 = 0x0000_0004;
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
    root: &Path,
    manifest: &Manifest,
    action: &FirstRunAction,
) -> Result<(Vec<u8>, InspectedScript)> {
    let expected_sha = manifest
        .files
        .get(&action.target)
        .context("first-run target missing from verified manifest")?;
    let target_path = portable::at(root, &action.target);
    ensure!(
        portable::member_file(root, &action.target)?.is_some(),
        "first-run target is missing or not a regular file: {}",
        target_path.display()
    );
    let bytes = fs::read(&target_path)
        .with_context(|| format!("failed to read first-run target {}", target_path.display()))?;
    let inspected = inspect_target_bytes(action.kind, TargetOs::Windows, &action.target, &bytes)?;
    ensure!(
        inspected.sha256.eq_ignore_ascii_case(expected_sha),
        "first-run target SHA-256 mismatch for {}",
        action.target
    );
    Ok((bytes, inspected))
}

/// Loads `FirstRunStore` safely (only promotes stale `Running` -> `Unknown` if placement lock
/// can be acquired, never clobbering a live execution), records `AwaitingConsent` for offerable
/// items, and returns full disclosures. Never auto-offers `Unknown`, `Completed`, `Declined`,
/// or `Running` records.
pub fn prepare_disclosures(
    base: &Path,
    placement_id: u32,
    root: &Path,
    manifest: &Manifest,
    is_update: bool,
) -> Result<Vec<PreparedFirstRun>> {
    if manifest.first_run.is_empty() {
        return Ok(Vec::new());
    }
    let store = FirstRunStore::new(base);
    let _ = match portable::lock(root) {
        Ok(_lock) => store.recover_stale(placement_id, root)?,
        Err(_) => store.load(placement_id, root)?,
    };
    let ver_str = manifest.version.to_string();
    let mut out = Vec::new();

    for action in &manifest.first_run {
        let (_, inspected) = read_verified_target(root, manifest, action)?;
        let consent =
            ConsentBinding::for_action(&manifest.id, &ver_str, action, &inspected.sha256);
        let decision = store.try_prepare_offer(
            placement_id,
            root,
            is_update,
            action.when,
            FirstRunRecord {
                placement_id,
                logical_root: root.to_path_buf(),
                product_id: manifest.id.clone(),
                version: ver_str.clone(),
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
    base: &Path,
    placement_id: u32,
    root: &Path,
    manifest: &Manifest,
    action: &FirstRunAction,
    consent: &ConsentBinding,
) -> Result<bool> {
    let store = FirstRunStore::new(base);
    let updated = store.record_declined_if_allowed(
        placement_id,
        root,
        FirstRunRecord {
            placement_id,
            logical_root: root.to_path_buf(),
            product_id: manifest.id.clone(),
            version: manifest.version.to_string(),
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

/// Returns attention records (`AwaitingConsent`, `Failed`, `Unknown`) strictly for the
/// current `(product_id, version)`. Only recovers stale `Running` records when the
/// placement lock can be acquired (never clobbers a live execution).
pub fn attention_status(
    base: &Path,
    placement_id: u32,
    root: &Path,
    product_id: &str,
    version: &str,
) -> Result<Vec<FirstRunRecord>> {
    let store = FirstRunStore::new(base);
    let file = match portable::lock(root) {
        Ok(_lock) => store.recover_stale(placement_id, root)?,
        Err(_) => store.load(placement_id, root)?,
    };
    Ok(filter_current_attention(&file, product_id, version))
}

/// Builds the manual review list matching `attention_status` for the current version.
pub fn review_items(
    base: &Path,
    placement_id: u32,
    root: &Path,
    manifest: &Manifest,
) -> Result<Vec<PreparedFirstRun>> {
    if manifest.first_run.is_empty() {
        return Ok(Vec::new());
    }
    let store = FirstRunStore::new(base);
    let file = match portable::lock(root) {
        Ok(_lock) => store.recover_stale(placement_id, root)?,
        Err(_) => store.load(placement_id, root)?,
    };
    let ver = manifest.version.to_string();
    let attention = filter_current_attention(&file, &manifest.id, &ver);
    let mut items = Vec::new();
    for rec in attention {
        if let Some(action) = manifest.first_run.iter().find(|a| a.id == rec.action_id) {
            let (_, inspected) = read_verified_target(root, manifest, action)?;
            let consent =
                ConsentBinding::for_action(&manifest.id, &ver, action, &inspected.sha256);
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

/// Drains stream until EOF keeping only the trailing `MAX_CAPTURE_BYTES`.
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

fn build_sanitized_command(
    root: &Path,
    manifest: &Manifest,
    action: &FirstRunAction,
) -> Result<Command> {
    let target_path = root.join(&action.target);
    let mut cmd = match action.kind {
        FirstRunKind::PowerShellScript => {
            let sys_root = std::env::var_os("SystemRoot")
                .or_else(|| std::env::var_os("WINDIR"))
                .context("missing SystemRoot")?;
            let ps = Path::new(&sys_root)
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe");
            ensure!(ps.is_file(), "Windows PowerShell not found at {}", ps.display());
            let mut c = Command::new(ps);
            c.arg("-NoProfile")
                .arg("-NonInteractive")
                .arg("-ExecutionPolicy")
                .arg("Bypass")
                .arg("-File")
                .arg(&target_path)
                .args(&action.args);
            c
        }
        FirstRunKind::Executable => {
            let mut c = Command::new(&target_path);
            c.args(&action.args);
            c
        }
        FirstRunKind::PosixScript => {
            bail!("posix-script first-run action is not supported on Windows");
        }
    };

    cmd.env_clear();
    for key in [
        "SYSTEMROOT",
        "WINDIR",
        "COMSPEC",
        "TEMP",
        "TMP",
        "USERPROFILE",
        "LOCALAPPDATA",
        "APPDATA",
        "HOMEDRIVE",
        "HOMEPATH",
        "PATH",
        "PATHEXT",
        "USERNAME",
        "COMPUTERNAME",
    ] {
        if let Some(val) = std::env::var_os(key) {
            cmd.env(key, val);
        }
    }
    cmd.env("UNPM_PRODUCT_ID", &manifest.id)
        .env("UNPM_PRODUCT_VERSION", manifest.version.to_string())
        .env("UNPM_INSTALL_ROOT", root)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    Ok(cmd)
}

fn resume_process_threads(pid: u32) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
                Thread32Next,
            },
            Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME},
        },
    };
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    ensure!(snap != INVALID_HANDLE_VALUE, "CreateToolhelp32Snapshot failed");
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
    let mut resumed = 0usize;
    let mut ok = unsafe { Thread32First(snap, &mut entry) };
    while ok != 0 {
        if entry.th32OwnerProcessID == pid {
            let th = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
            if !th.is_null() {
                let prev = unsafe { ResumeThread(th) };
                unsafe {
                    let _ = CloseHandle(th);
                }
                if prev != u32::MAX {
                    resumed += 1;
                }
            }
        }
        ok = unsafe { Thread32Next(snap, &mut entry) };
    }
    unsafe {
        let _ = CloseHandle(snap);
    }
    ensure!(resumed > 0, "failed to resume suspended child thread for pid {pid}");
    Ok(())
}

struct JobGuard(windows_sys::Win32::Foundation::HANDLE);
impl JobGuard {
    fn create_kill_on_close() -> Result<Self> {
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        ensure!(!handle.is_null(), "CreateJobObjectW failed");
        let guard = Self(handle);
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = unsafe {
            SetInformationJobObject(
                guard.0,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        ensure!(ok != 0, "SetInformationJobObject failed");
        Ok(guard)
    }

    fn assign(&self, proc_handle: windows_sys::Win32::Foundation::HANDLE) -> Result<()> {
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        let ok = unsafe { AssignProcessToJobObject(self.0, proc_handle) };
        ensure!(ok != 0, "AssignProcessToJobObject failed");
        Ok(())
    }

    fn terminate(&self, exit_code: u32) -> Result<()> {
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        let ok = unsafe { TerminateJobObject(self.0, exit_code) };
        ensure!(
            ok != 0,
            "TerminateJobObject failed: {}",
            std::io::Error::last_os_error()
        );
        Ok(())
    }
}
impl Drop for JobGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = windows_sys::Win32::Foundation::CloseHandle(self.0);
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
) -> FirstRunState {
    if status.is_none() {
        return FirstRunState::Unknown {
            started_at,
            recovered_at: finished_at,
            detail: term_err.unwrap_or_else(|| "exit status unavailable".into()),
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
                "parent exited ({:?}) but background job termination failed: {te}",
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
    base: &Path,
    placement_id: u32,
    root: &Path,
    manifest: &Manifest,
    action: &FirstRunAction,
    consent: &ConsentBinding,
) -> Result<FirstRunOutcome> {
    ensure!(
        !crate::self_update::is_elevated()?,
        "refusing to run first-run action while elevated"
    );
    // Strict lock ordering: external placement_lock -> in-dir lock -> store/journal lock.
    let _ext_lock = portable::placement_lock(base, placement_id)?;
    let _lock = portable::lock(root)?;
    // F-19 / R2-03: reload and verify live manifest, ALL managed files, and exact action declaration under lock.
    let live = Manifest::load_with_base(root, Some(base))?;
    ensure!(
        live.id == manifest.id && live.version == manifest.version,
        "installed version changed before first-run execution"
    );
    live.verify(root)?;
    let live_action = live
        .first_run
        .iter()
        .find(|a| a.id == action.id)
        .context("first-run action missing from live manifest")?;
    ensure!(
        live_action == action,
        "first-run action declaration changed before execution"
    );
    let (_, inspected) = read_verified_target(root, &live, live_action)?;
    let ver_str = live.version.to_string();
    consent
        .verify(&live.id, &ver_str, live_action, &inspected.sha256)
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    // F-18: prepare Job Object and Command BEFORE persisting Running state.
    let job = JobGuard::create_kill_on_close()?;
    let mut cmd = build_sanitized_command(root, &live, live_action)?;

    let store = FirstRunStore::new(base);
    let journal = OperationJournal::new(base);
    let started_at = now_utc_iso();
    store.upsert_record(
        placement_id,
        root,
        FirstRunRecord {
            placement_id,
            logical_root: root.to_path_buf(),
            product_id: live.id.clone(),
            version: ver_str.clone(),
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
        .start(placement_id, OperationKind::FirstRun, &live.id)
        .ok();
    if let Some(ref lease) = journal_lease {
        let _ = journal.record_step(
            lease,
            &live_action.id,
            OperationPhase::Started,
            Some(inspected.sha256.clone()),
        );
    }

    let mut child = match cmd.spawn() {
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
                root,
                FirstRunRecord {
                    placement_id,
                    logical_root: root.to_path_buf(),
                    product_id: live.id.clone(),
                    version: ver_str,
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

    let pid = child.id();
    // F-18: child starts suspended, is assigned to Job Object, then resumed.
    if let Err(e) = job
        .assign(child.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE)
        .and_then(|()| resume_process_threads(pid))
    {
        let mut term_notes = Vec::new();
        if let Err(te) = job.terminate(1) {
            term_notes.push(format!("{te:#}"));
        }
        let _ = child.kill();
        let confirmed_exit = match wait_bounded(&mut child, KILL_WAIT_DEADLINE) {
            Ok(Some(_)) => true,
            Ok(None) => {
                term_notes.push("process did not terminate within grace period".into());
                false
            }
            Err(we) => {
                term_notes.push(format!("wait failed: {we}"));
                false
            }
        };
        let state = if confirmed_exit && term_notes.is_empty() {
            FirstRunState::Failed {
                finished_at: now_utc_iso(),
                exit_code: None,
                timed_out: false,
                detail: format!("job setup/resume failed: {e}"),
            }
        } else {
            FirstRunState::Unknown {
                started_at,
                recovered_at: now_utc_iso(),
                detail: format!(
                    "job setup/resume failed: {e}; cleanup: {}",
                    term_notes.join("; ")
                ),
            }
        };
        store.upsert_record(
            placement_id,
            root,
            FirstRunRecord {
                placement_id,
                logical_root: root.to_path_buf(),
                product_id: live.id.clone(),
                version: ver_str,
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
                Some(format!("job setup/resume failed: {e}")),
            );
        }
        return Err(e);
    }

    store.upsert_record(
        placement_id,
        root,
        FirstRunRecord {
            placement_id,
            logical_root: root.to_path_buf(),
            product_id: live.id.clone(),
            version: ver_str.clone(),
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

    let out_rx = child.stdout.take().map(spawn_tail_drain);
    let err_rx = child.stderr.take().map(spawn_tail_drain);
    let deadline = Instant::now() + Duration::from_secs(live_action.timeout_secs);
    let mut timed_out = false;
    let mut term_err: Option<String> = None;
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break Some(st);
        }
        if Instant::now() >= deadline {
            timed_out = true;
            if let Err(e) = job.terminate(124) {
                term_err = Some(format!("{e:#}"));
                let _ = child.kill();
            }
            match wait_bounded(&mut child, KILL_WAIT_DEADLINE) {
                Ok(Some(st)) => break Some(st),
                Ok(None) => {
                    term_err.get_or_insert_with(|| "process did not terminate within grace period".into());
                    break None;
                }
                Err(e) => {
                    term_err.get_or_insert_with(|| format!("wait failed: {e}"));
                    break None;
                }
            }
        }
        thread::sleep(Duration::from_millis(50));
    };

    // F-01: ALWAYS terminate the Job Object after parent exit so no grandchild can hold pipes open.
    if let Err(e) = job.terminate(if timed_out { 124 } else { 0 }) {
        term_err.get_or_insert_with(|| format!("post-exit terminate failed: {e:#}"));
    }
    let drain_deadline = Instant::now() + DRAIN_DEADLINE;
    let stdout = recv_capture(out_rx, drain_deadline);
    let stderr = recv_capture(err_rx, drain_deadline);

    let finished_at = now_utc_iso();
    let state = resolve_outcome_state(
        started_at,
        finished_at,
        live_action.timeout_secs,
        status,
        timed_out,
        term_err,
    );

    let phase = if matches!(state, FirstRunState::Completed { .. }) {
        OperationPhase::Completed
    } else {
        OperationPhase::StepFailed
    };
    store.upsert_record(
        placement_id,
        root,
        FirstRunRecord {
            placement_id,
            logical_root: root.to_path_buf(),
            product_id: live.id.clone(),
            version: ver_str,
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
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;
    use unpm_engine::first_run::FirstRunWhen;

    fn write_manifest_and_files(base: &Path, root: &Path, target: &str, bytes: &[u8], action: FirstRunAction) -> Manifest {
        fs::create_dir_all(root).unwrap();
        let cat_dir = base.join("catalog-v2");
        fs::create_dir_all(&cat_dir).unwrap();
        let entry = serde_json::json!([{
            "repo": "usagi/demo",
            "repository_id": 9999,
            "product": {
                "schema": 4,
                "id": "demo",
                "name": "Demo",
                "summary": { "ja": "検証", "en": "Test" },
                "description": { "ja": "検証用", "en": "Test app" },
                "media": [],
                "platform": {
                    "windows-x86_64": {
                        "package-schema": 2,
                        "directory": "Demo",
                        "executable": "demo.exe",
                        "files": ["demo.exe", target]
                    }
                }
            }
        }]);
        fs::write(cat_dir.join("index.json"), serde_json::to_vec(&entry).unwrap()).unwrap();
        let mut files = BTreeMap::new();
        fs::write(root.join(target), bytes).unwrap();
        files.insert(target.to_owned(), hex::encode(Sha256::digest(bytes)));
        let mgr_bytes = b"MZdummy";
        fs::write(root.join(portable::MANAGER), mgr_bytes).unwrap();
        files.insert(portable::MANAGER.to_owned(), hex::encode(Sha256::digest(mgr_bytes)));
        let exe_bytes = b"MZdummyexe";
        fs::write(root.join("demo.exe"), exe_bytes).unwrap();
        files.insert("demo.exe".to_owned(), hex::encode(Sha256::digest(exe_bytes)));
        let m = Manifest {
            schema: 3,
            id: "demo".into(),
            repository: "usagi/demo".into(),
            target: portable::TARGET.into(),
            version: semver::Version::new(1, 0, 0),
            manager: semver::Version::new(2, 5, 0),
            files,
            min_unpm: None,
            executable: Some("demo.exe".into()),
            first_run: vec![action],
        };
        fs::write(root.join(portable::META), serde_json::to_vec(&m).unwrap()).unwrap();
        m
    }

    fn make_ps_action(id: &str, target: &str, timeout_secs: u64) -> FirstRunAction {
        FirstRunAction {
            id: id.into(),
            title_ja: "テスト".into(),
            title_en: "Test".into(),
            summary_ja: "検証用スクリプト".into(),
            summary_en: "Verification script".into(),
            kind: FirstRunKind::PowerShellScript,
            target: target.into(),
            args: vec![],
            when: FirstRunWhen::InstallOnly,
            timeout_secs,
            on_remove_hint_ja: None,
            on_remove_hint_en: None,
        }
    }

    #[test]
    fn tampered_target_rejected_before_spawn() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("base");
        let root = tmp.path().join("app");
        let orig = b"Write-Output 'ok'\n";
        let action = make_ps_action("setup", "setup.ps1", 10);
        let manifest = write_manifest_and_files(&base, &root, "setup.ps1", orig, action.clone());
        let prepared = prepare_disclosures(&base, 1, &root, &manifest, false).unwrap();
        assert_eq!(prepared.len(), 1);
        fs::write(root.join("setup.ps1"), b"Write-Output 'evil'\n").unwrap();
        assert!(execute_action(&base, 1, &root, &manifest, &action, &prepared[0].consent).is_err());
    }

    #[test]
    fn env_strip_removes_internal_unpm_vars_and_executes_ps1_with_bom() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("base");
        let root = tmp.path().join("app");
        let mut script = vec![0xEF, 0xBB, 0xBF];
        script.extend_from_slice(
            "Write-Output \"PROD=$env:UNPM_PRODUCT_ID\"\n\
             Write-Output \"PAUSE=$env:UNPM_PAUSE_AT\"\n\
             Write-Output \"JP=テスト\"\n"
                .as_bytes(),
        );
        let action = make_ps_action("env-check", "setup.ps1", 15);
        let manifest = write_manifest_and_files(&base, &root, "setup.ps1", &script, action.clone());
        let prepared = prepare_disclosures(&base, 2, &root, &manifest, false).unwrap();
        unsafe {
            std::env::set_var("UNPM_PAUSE_AT", "leak-should-not-happen");
        }
        let outcome =
            execute_action(&base, 2, &root, &manifest, &action, &prepared[0].consent).unwrap();
        unsafe {
            std::env::remove_var("UNPM_PAUSE_AT");
        }
        assert!(matches!(outcome.state, FirstRunState::Completed { exit_code: 0, .. }));
        assert!(outcome.stdout.tail.contains("PROD=demo"));
        assert!(outcome.stdout.tail.contains("PAUSE=\n") || outcome.stdout.tail.contains("PAUSE=\r\n"));
        assert!(!outcome.stdout.tail.contains("leak-should-not-happen"));
    }

    #[test]
    fn grandchild_holding_pipe_does_not_hang_after_parent_exits() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("base");
        let root = tmp.path().join("app");
        // Parent spawns a background PowerShell inheriting stdout/stderr and exits 0 immediately.
        let script = b"Start-Process -FilePath 'powershell.exe' -ArgumentList '-NoProfile','-Command','Start-Sleep -Seconds 60' -WindowStyle Hidden\nWrite-Output 'parent-done'\n";
        let action = make_ps_action("bg", "bg.ps1", 15);
        let manifest = write_manifest_and_files(&base, &root, "bg.ps1", script, action.clone());
        let prepared = prepare_disclosures(&base, 4, &root, &manifest, false).unwrap();
        let started = Instant::now();
        let outcome =
            execute_action(&base, 4, &root, &manifest, &action, &prepared[0].consent).unwrap();
        assert!(matches!(outcome.state, FirstRunState::Completed { exit_code: 0, .. }));
        assert!(outcome.stdout.tail.contains("parent-done"));
        assert!(started.elapsed() < Duration::from_secs(10), "hung waiting on grandchild pipe!");
    }

    #[test]
    fn large_stdout_over_16kib_succeeds_and_keeps_tail() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("base");
        let root = tmp.path().join("app");
        let script = b"for ($i = 0; $i -lt 500; $i++) { Write-Output ('LINE_' + $i + '_' + ('X' * 60)) }\nWrite-Output 'TAIL_MARKER_END'\n";
        let action = make_ps_action("big", "big.ps1", 20);
        let manifest = write_manifest_and_files(&base, &root, "big.ps1", script, action.clone());
        let prepared = prepare_disclosures(&base, 5, &root, &manifest, false).unwrap();
        let outcome =
            execute_action(&base, 5, &root, &manifest, &action, &prepared[0].consent).unwrap();
        assert!(matches!(outcome.state, FirstRunState::Completed { exit_code: 0, .. }));
        assert!(outcome.stdout.truncated);
        assert!(outcome.stdout.tail.contains("TAIL_MARKER_END"));
    }

    #[test]
    fn timeout_terminates_child_and_grandchild_via_job_object() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("base");
        let root = tmp.path().join("app");
        let pid_file = root.join("grandchild.pid");
        let script = format!(
            "$p = Start-Process -FilePath 'powershell.exe' -ArgumentList '-NoProfile','-Command','Start-Sleep -Seconds 60' -PassThru -WindowStyle Hidden\n\
             Set-Content -Path '{}' -Value $p.Id\n\
             Start-Sleep -Seconds 60\n",
            pid_file.display()
        );
        let action = make_ps_action("hang", "hang.ps1", 5);
        let manifest = write_manifest_and_files(&base, &root, "hang.ps1", script.as_bytes(), action.clone());
        let prepared = prepare_disclosures(&base, 3, &root, &manifest, false).unwrap();
        let outcome =
            execute_action(&base, 3, &root, &manifest, &action, &prepared[0].consent).unwrap();
        assert!(matches!(
            outcome.state,
            FirstRunState::Failed { timed_out: true, .. }
        ));
        if let Ok(pid_txt) = fs::read_to_string(&pid_file)
            && let Ok(gc_pid) = pid_txt.trim().parse::<u32>()
        {
            thread::sleep(Duration::from_millis(200));
            let h = unsafe {
                windows_sys::Win32::System::Threading::OpenProcess(
                    windows_sys::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION,
                    0,
                    gc_pid,
                )
            };
            if !h.is_null() {
                let mut code: u32 = 0;
                unsafe {
                    let _ = windows_sys::Win32::System::Threading::GetExitCodeProcess(h, &mut code);
                    let _ = windows_sys::Win32::Foundation::CloseHandle(h);
                }
                assert_ne!(code, 259, "grandchild process {gc_pid} is still alive!");
            }
        }
    }

    #[test]
    fn post_exit_termination_error_yields_unknown_never_completed() {
        let ok_status = Command::new("cmd").args(["/C", "exit 0"]).status().unwrap();
        let st = resolve_outcome_state(
            "s".into(),
            "f".into(),
            10,
            Some(ok_status),
            false,
            Some("post-exit terminate failed: access denied".into()),
        );
        assert!(matches!(st, FirstRunState::Unknown { .. }));
    }
}
