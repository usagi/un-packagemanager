//! Authenticated same-user Named Pipe IPC for `unpm://` URI handoff on Windows.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use unpm_engine::ipc::{
    IPC_SCHEMA, IpcRequest, IpcResponse, MAX_IPC_FRAME_BYTES, UnpmUri, parse_unpm_uri, token_hex,
    validate_request,
};

const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;

pub fn pipe_name(base: &Path) -> String {
    let mut h = Sha256::new();
    h.update(base.to_string_lossy().to_ascii_lowercase().as_bytes());
    let digest = hex::encode(h.finalize());
    format!(r"\\.\pipe\UNPM-IPC-v1-{}", &digest[..32])
}

pub fn token_path(base: &Path) -> PathBuf {
    base.join("ipc-token-v1")
}

#[cfg(windows)]
fn random_token() -> Result<String> {
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    let mut buf = [0u8; 32];
    let st = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    ensure!(st == 0, "BCryptGenRandom failed (status 0x{st:x})");
    Ok(token_hex(buf))
}

#[cfg(windows)]
pub fn ensure_token(base: &Path) -> Result<String> {
    fs::create_dir_all(base)?;
    let tok = random_token()?;
    let mut tmp = tempfile::NamedTempFile::new_in(base)?;
    tmp.write_all(tok.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(token_path(base))?;
    Ok(tok)
}

#[cfg(windows)]
fn read_token(base: &Path) -> Result<String> {
    let raw = fs::read_to_string(token_path(base))
        .context("UNPM IPC token not found; primary instance may not be running")?;
    let tok = raw.trim().to_owned();
    ensure!(
        tok.len() == 64 && tok.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid IPC token"
    );
    Ok(tok)
}

#[cfg(windows)]
fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn process_user_sid(proc_handle: windows_sys::Win32::Foundation::HANDLE) -> Result<Vec<u8>> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        Security::{GetLengthSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser},
        System::Threading::OpenProcessToken,
    };
    let mut tok = std::ptr::null_mut();
    unsafe {
        ensure!(
            OpenProcessToken(proc_handle, TOKEN_QUERY, &mut tok) != 0,
            "OpenProcessToken failed"
        );
        let mut needed: u32 = 0;
        let _ = GetTokenInformation(tok, TokenUser, std::ptr::null_mut(), 0, &mut needed);
        let mut buf = vec![0u8; needed.max(64) as usize];
        let ok = GetTokenInformation(
            tok,
            TokenUser,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
            &mut needed,
        );
        CloseHandle(tok);
        ensure!(ok != 0, "GetTokenInformation(TokenUser) failed");
        let tu = &*(buf.as_ptr().cast::<TOKEN_USER>());
        let slen = GetLengthSid(tu.User.Sid) as usize;
        let mut sid = vec![0u8; slen];
        std::ptr::copy_nonoverlapping(tu.User.Sid.cast::<u8>(), sid.as_mut_ptr(), slen);
        Ok(sid)
    }
}

#[cfg(windows)]
fn verify_process_same_user(pid: u32) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        Security::EqualSid,
        System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    unsafe {
        ensure!(pid != 0, "invalid IPC peer PID");
        let my_sid = process_user_sid(GetCurrentProcess())?;
        let peer_proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        ensure!(!peer_proc.is_null(), "cannot open IPC peer process");
        let res = process_user_sid(peer_proc);
        CloseHandle(peer_proc);
        let peer_sid = res?;
        ensure!(
            EqualSid(my_sid.as_ptr().cast_mut().cast(), peer_sid.as_ptr().cast_mut().cast()) != 0,
            "IPC peer SID mismatch"
        );
    }
    Ok(())
}

#[cfg(windows)]
fn verify_pipe_client_same_user(pipe: windows_sys::Win32::Foundation::HANDLE) -> Result<()> {
    use windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId;
    let mut pid: u32 = 0;
    unsafe {
        ensure!(
            GetNamedPipeClientProcessId(pipe, &mut pid) != 0 && pid != 0,
            "GetNamedPipeClientProcessId failed"
        );
    }
    verify_process_same_user(pid)
}

#[cfg(windows)]
fn verify_pipe_server_same_user(pipe: windows_sys::Win32::Foundation::HANDLE) -> Result<()> {
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    let mut pid: u32 = 0;
    unsafe {
        ensure!(
            GetNamedPipeServerProcessId(pipe, &mut pid) != 0 && pid != 0,
            "GetNamedPipeServerProcessId failed"
        );
    }
    verify_process_same_user(pid)
}

#[cfg(windows)]
struct PipeSecurity {
    sd: *mut core::ffi::c_void,
    sa: windows_sys::Win32::Security::SECURITY_ATTRIBUTES,
}

#[cfg(windows)]
impl PipeSecurity {
    /// Protected DACL allowing only the owner (current user) full access.
    fn current_user_only() -> Result<Self> {
        use windows_sys::Win32::Security::{
            Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SECURITY_ATTRIBUTES,
        };
        let sddl = wide_z("D:P(A;;GA;;;OW)");
        let mut sd = std::ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1, // SDDL_REVISION_1
                &mut sd,
                std::ptr::null_mut(),
            )
        };
        ensure!(ok != 0 && !sd.is_null(), "failed to build IPC pipe DACL");
        Ok(Self {
            sd,
            sa: SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            },
        })
    }
}

#[cfg(windows)]
impl Drop for PipeSecurity {
    fn drop(&mut self) {
        if !self.sd.is_null() {
            unsafe {
                let _ = windows_sys::Win32::Foundation::LocalFree(self.sd);
            }
        }
    }
}

#[cfg(windows)]
pub fn send_uri(base: &Path, uri: &str) -> Result<IpcResponse> {
    parse_unpm_uri(uri)?;
    let token = read_token(base)?;
    let name = wide_z(&pipe_name(base));
    use windows_sys::Win32::{
        Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{CreateFileW, FILE_SHARE_NONE, OPEN_EXISTING, ReadFile, WriteFile},
    };
    const SECURITY_SQOS_PRESENT: u32 = 0x0010_0000;
    const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_NONE,
            std::ptr::null(),
            OPEN_EXISTING,
            SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
            std::ptr::null_mut(),
        )
    };
    ensure!(
        handle != INVALID_HANDLE_VALUE,
        "cannot connect to running UNPM IPC pipe"
    );
    if let Err(e) = verify_pipe_server_same_user(handle) {
        unsafe { CloseHandle(handle) };
        return Err(e);
    }
    let payload = serde_json::to_vec(&IpcRequest {
        schema: IPC_SCHEMA,
        token,
        uri: uri.to_owned(),
    })?;
    let mut written: u32 = 0;
    let wok = unsafe {
        WriteFile(
            handle,
            payload.as_ptr(),
            payload.len() as u32,
            &mut written,
            std::ptr::null_mut(),
        )
    };
    let mut rbuf = [0u8; MAX_IPC_FRAME_BYTES];
    let mut read: u32 = 0;
    let rok = if wok != 0 {
        unsafe {
            ReadFile(
                handle,
                rbuf.as_mut_ptr(),
                rbuf.len() as u32,
                &mut read,
                std::ptr::null_mut(),
            )
        }
    } else {
        0
    };
    unsafe { CloseHandle(handle) };
    ensure!(wok != 0 && written as usize == payload.len(), "IPC write failed");
    ensure!(rok != 0 && read > 0, "IPC read failed");
    let resp: IpcResponse = serde_json::from_slice(&rbuf[..read as usize])?;
    Ok(resp)
}

#[cfg(windows)]
pub fn spawn_server(
    base: PathBuf,
    stop: Arc<AtomicBool>,
    on_uri: impl Fn(UnpmUri) -> bool + Send + 'static,
) -> Result<std::thread::JoinHandle<()>> {
    let token = ensure_token(&base)?;
    let pname = pipe_name(&base);
    let handle = std::thread::Builder::new()
        .name("unpm-ipc".into())
        .spawn(move || {
            use windows_sys::Win32::{
                Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE},
                Storage::FileSystem::{FlushFileBuffers, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile},
                System::Pipes::{
                    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe,
                    PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_WAIT,
                },
            };
            const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;
            let wname = wide_z(&pname);
            let mut first = true;
            let sec = PipeSecurity::current_user_only();
            while !stop.load(Ordering::Relaxed) {
                let open_mode = PIPE_ACCESS_DUPLEX
                    | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
                let sa_ptr = sec.as_ref().map_or(std::ptr::null(), |s| &s.sa);
                let pipe = unsafe {
                    CreateNamedPipeW(
                        wname.as_ptr(),
                        open_mode,
                        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                        4,
                        2048,
                        2048,
                        0,
                        sa_ptr,
                    )
                };
                if pipe == INVALID_HANDLE_VALUE {
                    if first {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    continue;
                }
                first = false;
                let connected = unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) } != 0
                    || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
                if !connected {
                    unsafe { CloseHandle(pipe) };
                    continue;
                }
                if stop.load(Ordering::Relaxed) {
                    unsafe {
                        DisconnectNamedPipe(pipe);
                        CloseHandle(pipe);
                    }
                    break;
                }
                let resp = match verify_pipe_client_same_user(pipe) {
                    Ok(()) => {
                        use windows_sys::Win32::System::Pipes::PeekNamedPipe;
                        let deadline =
                            std::time::Instant::now() + std::time::Duration::from_millis(1500);
                        let mut avail: u32 = 0;
                        let mut ready = false;
                        while std::time::Instant::now() < deadline && !stop.load(Ordering::Relaxed) {
                            let pok = unsafe {
                                PeekNamedPipe(
                                    pipe,
                                    std::ptr::null_mut(),
                                    0,
                                    std::ptr::null_mut(),
                                    &mut avail,
                                    std::ptr::null_mut(),
                                )
                            };
                            if pok == 0 {
                                break;
                            }
                            if avail > 0 {
                                ready = true;
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(15));
                        }
                        let mut buf = [0u8; MAX_IPC_FRAME_BYTES];
                        let mut n: u32 = 0;
                        let ok = if ready {
                            unsafe {
                                ReadFile(
                                    pipe,
                                    buf.as_mut_ptr(),
                                    buf.len() as u32,
                                    &mut n,
                                    std::ptr::null_mut(),
                                )
                            }
                        } else {
                            0
                        };
                        if ok != 0 && n > 0 {
                            match validate_request(&buf[..n as usize], &token) {
                                Ok(uri) => {
                                    let accepted = on_uri(uri);
                                    IpcResponse {
                                        ok: true,
                                        status: if accepted { "accepted" } else { "deferred" }.into(),
                                        message: None,
                                    }
                                }
                                Err(e) => IpcResponse {
                                    ok: false,
                                    status: "rejected".into(),
                                    message: Some(e.to_string()),
                                },
                            }
                        } else {
                            IpcResponse {
                                ok: false,
                                status: "empty".into(),
                                message: None,
                            }
                        }
                    }
                    Err(e) => IpcResponse {
                        ok: false,
                        status: "unauthorized".into(),
                        message: Some(e.to_string()),
                    },
                };
                if let Ok(bytes) = serde_json::to_vec(&resp) {
                    let mut written: u32 = 0;
                    unsafe {
                        let _ = WriteFile(
                            pipe,
                            bytes.as_ptr(),
                            bytes.len() as u32,
                            &mut written,
                            std::ptr::null_mut(),
                        );
                        let _ = FlushFileBuffers(pipe);
                    }
                }
                unsafe {
                    DisconnectNamedPipe(pipe);
                    CloseHandle(pipe);
                }
            }
        })
        .context("spawn IPC server")?;
    Ok(handle)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn named_pipe_roundtrip_accepts_valid_and_rejects_bad_token() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("UNPM-IPC-Test");
        let stop = Arc::new(AtomicBool::new(false));
        let received = Arc::new(std::sync::Mutex::new(Vec::new()));
        let rec_clone = received.clone();
        let _srv = spawn_server(base.clone(), stop.clone(), move |u| {
            rec_clone.lock().unwrap().push(u);
            true
        })
        .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(80));

        let resp = send_uri(&base, "unpm://install/un-agent-link").unwrap();
        assert!(resp.ok);
        assert_eq!(resp.status, "accepted");
        assert_eq!(
            received.lock().unwrap().as_slice(),
            &[UnpmUri::Install {
                product_id: "un-agent-link".into()
            }]
        );

        // Tamper token -> rejected
        let orig = fs::read_to_string(token_path(&base)).unwrap();
        fs::write(token_path(&base), "0".repeat(64)).unwrap();
        let bad = send_uri(&base, "unpm://install/unvet").unwrap();
        assert!(!bad.ok);
        assert_eq!(bad.status, "rejected");
        fs::write(token_path(&base), orig).unwrap();

        stop.store(true, Ordering::Relaxed);
        let _ = send_uri(&base, "unpm://install/unvet");
    }
}
