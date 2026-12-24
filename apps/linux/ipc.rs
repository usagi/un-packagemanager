//! Authenticated same-UID Unix domain socket IPC for `unpm://` URI handoff on GNU/Linux.
#![forbid(unsafe_code)]

use anyhow::{Context, Result, ensure};
use rustix::net::sockopt;
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use unpm_engine::{
    ipc::{
        IPC_SCHEMA, IpcRequest, IpcResponse, MAX_IPC_FRAME_BYTES, UnpmUri, parse_unpm_uri,
        token_hex, validate_request,
    },
    paths::UserPaths,
};

pub fn ipc_dir(paths: &UserPaths) -> PathBuf {
    if let Some(rt) = &paths.runtime_dir
        && rt.is_dir()
    {
        return rt.join("un-packagemanager");
    }
    paths.state_dir.join("ipc")
}

pub fn socket_path(paths: &UserPaths) -> PathBuf {
    ipc_dir(paths).join("ipc.sock")
}

pub fn token_path(paths: &UserPaths) -> PathBuf {
    ipc_dir(paths).join("ipc-token")
}

fn ensure_private_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    fs::create_dir_all(dir)?;
    let meta = dir.symlink_metadata()?;
    ensure!(
        meta.is_dir()
            && !meta.file_type().is_symlink()
            && meta.uid() == rustix::process::geteuid().as_raw(),
        "IPC directory is not a user-owned regular directory: {}",
        dir.display()
    );
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

fn random_token() -> Result<String> {
    let mut buf = [0u8; 32];
    File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(token_hex(buf))
}

pub fn ensure_token(paths: &UserPaths) -> Result<String> {
    let dir = ipc_dir(paths);
    ensure_private_dir(&dir)?;
    let tok = random_token()?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    tmp.write_all(tok.as_bytes())?;
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    tmp.as_file().sync_all()?;
    tmp.persist(token_path(paths))?;
    Ok(tok)
}

fn read_token(paths: &UserPaths) -> Result<String> {
    let raw = fs::read_to_string(token_path(paths))
        .context("UNPM IPC token not found; primary instance may not be running")?;
    let tok = raw.trim().to_owned();
    ensure!(
        tok.len() == 64 && tok.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid IPC token"
    );
    Ok(tok)
}

pub fn send_uri(paths: &UserPaths, uri: &str) -> Result<IpcResponse> {
    parse_unpm_uri(uri)?;
    let token = read_token(paths)?;
    let sock = socket_path(paths);
    let mut stream = UnixStream::connect(&sock).context("cannot connect to UNPM IPC socket")?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let payload = serde_json::to_vec(&IpcRequest {
        schema: IPC_SCHEMA,
        token,
        uri: uri.to_owned(),
    })?;
    stream.write_all(&payload)?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut buf = Vec::new();
    stream
        .take(MAX_IPC_FRAME_BYTES as u64 + 1)
        .read_to_end(&mut buf)?;
    let resp: IpcResponse = serde_json::from_slice(&buf)?;
    Ok(resp)
}

pub fn spawn_server(
    paths: UserPaths,
    stop: Arc<AtomicBool>,
    on_uri: impl Fn(UnpmUri) -> bool + Send + 'static,
) -> Result<std::thread::JoinHandle<()>> {
    use std::os::unix::fs::MetadataExt;
    let dir = ipc_dir(&paths);
    ensure_private_dir(&dir)?;
    let lock_file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("ipc.lock"))?;
    lock_file
        .try_lock()
        .context("another UNPM IPC server is already active")?;
    let token = ensure_token(&paths)?;
    let sock = socket_path(&paths);
    let _ = fs::remove_file(&sock);
    let listener = UnixListener::bind(&sock)?;
    fs::set_permissions(&sock, fs::Permissions::from_mode(0o600))?;
    let bound_ino = sock.symlink_metadata().ok().map(|m| m.ino());
    listener.set_nonblocking(true)?;
    let my_uid = rustix::process::geteuid().as_raw();

    let handle = std::thread::Builder::new()
        .name("unpm-ipc".into())
        .spawn(move || {
            let _lock_guard = lock_file;
            while !stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let resp = match sockopt::socket_peercred(&stream) {
                            Ok(cred) if cred.uid.as_raw() == my_uid => {
                                let mut buf = Vec::new();
                                let _ = (&mut stream)
                                    .take(MAX_IPC_FRAME_BYTES as u64 + 1)
                                    .read_to_end(&mut buf);
                                match validate_request(&buf, &token) {
                                    Ok(uri) => {
                                        let accepted = on_uri(uri);
                                        IpcResponse {
                                            ok: true,
                                            status: if accepted { "accepted" } else { "deferred" }
                                                .into(),
                                            message: None,
                                        }
                                    }
                                    Err(e) => IpcResponse {
                                        ok: false,
                                        status: "rejected".into(),
                                        message: Some(e.to_string()),
                                    },
                                }
                            }
                            _ => IpcResponse {
                                ok: false,
                                status: "unauthorized".into(),
                                message: Some("peer UID mismatch".into()),
                            },
                        };
                        if let Ok(bytes) = serde_json::to_vec(&resp) {
                            let _ = stream.write_all(&bytes);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    Err(_) => {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }
            if sock.symlink_metadata().ok().map(|m| m.ino()) == bound_ino {
                let _ = fs::remove_file(&sock);
            }
        })
        .context("spawn IPC server")?;
    Ok(handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_socket_ipc_verifies_peercred_and_token() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let paths = UserPaths {
            config_dir: tmp.path().join("cfg"),
            data_dir: tmp.path().join("data"),
            cache_dir: tmp.path().join("cache"),
            state_dir: tmp.path().join("state"),
            runtime_dir: None,
            legacy_config_dir: None,
            legacy_data_dir: None,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let received = Arc::new(std::sync::Mutex::new(Vec::new()));
        let rec_clone = received.clone();
        let srv = spawn_server(paths.clone(), stop.clone(), move |u| {
            rec_clone.lock().unwrap().push(u);
            true
        })?;
        std::thread::sleep(Duration::from_millis(60));

        let resp = send_uri(&paths, "unpm://install/un-agent-link")?;
        assert!(resp.ok);
        assert_eq!(resp.status, "accepted");
        assert_eq!(
            received.lock().unwrap().as_slice(),
            &[UnpmUri::Install {
                product_id: "un-agent-link".into()
            }]
        );

        let orig = fs::read_to_string(token_path(&paths))?;
        fs::write(token_path(&paths), "0".repeat(64))?;
        let bad = send_uri(&paths, "unpm://install/unvet")?;
        assert!(!bad.ok);
        assert_eq!(bad.status, "rejected");
        fs::write(token_path(&paths), orig)?;

        stop.store(true, Ordering::Relaxed);
        let _ = srv.join();
        Ok(())
    }
}
