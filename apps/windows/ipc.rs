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
fn verify_pipe_client_same_user(pipe: windows_sys::Win32::Foundation::HANDLE) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        Security::EqualSid,
        System::{
            Pipes::GetNamedPipeClientProcessId,
            Threading::{GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };
    let mut pid: u32 = 0;
    unsafe {
        ensure!(
            GetNamedPipeClientProcessId(pipe, &mut pid) != 0 && pid != 0,
            "GetNamedPipeClientProcessId failed"
        );
        let my_sid = process_user_sid(GetCurrentProcess())?;
        let client_proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        ensure!(!client_proc.is_null(), "cannot open IPC client process");
        let res = process_user_sid(client_proc);
        CloseHandle(client_proc);
        let client_sid = res?;
        ensure!(
            EqualSid(my_sid.as_ptr().cast_mut().cast(), client_sid.as_ptr().cast_mut().cast()) != 0,
            "IPC client SID mismatch"
        );
    }
    Ok(())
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
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_NONE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    ensure!(
        handle != INVALID_HANDLE_VALUE,
        "cannot connect to running UNPM IPC pipe"
    );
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
            let wname = wide_z(&pname);
            while !stop.load(Ordering::Relaxed) {
                let pipe = unsafe {
                    CreateNamedPipeW(
                        wname.as_ptr(),
                        PIPE_ACCESS_DUPLEX,
                        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                        4,
                        2048,
                        2048,
                        0,
                        std::ptr::null(),
                    )
                };
                if pipe == INVALID_HANDLE_VALUE {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    continue;
                }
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
                        let mut buf = [0u8; MAX_IPC_FRAME_BYTES];
                        let mut n: u32 = 0;
                        let ok = unsafe {
                            ReadFile(
                                pipe,
                                buf.as_mut_ptr(),
                                buf.len() as u32,
                                &mut n,
                                std::ptr::null_mut(),
                            )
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
