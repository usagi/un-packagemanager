//! App-side bridge. Never searches PATH, starts an update silently, or changes cwd.
#![deny(unsafe_code)]
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Error, ErrorKind, Read},
    path::{Path, PathBuf},
    process::Command,
};
const MANAGER: &str = if cfg!(windows) {
    "un-packagemanager.exe"
} else {
    "un-packagemanager"
};
const MAX_META: u64 = 1 << 20;

#[derive(Debug, PartialEq, Eq)]
enum Discovery {
    Bundled(PathBuf),
    #[cfg(unix)]
    External {
        launcher: PathBuf,
        logical_root: PathBuf,
    },
}

/// Probe the package next to this executable. If requested, open its interactive
/// manager directly so it can identify its parent for update and restart.
/// On GNU/Linux, also discovers `unpm-linux-local-1` placements backed by a
/// verified per-user UNPM launcher without searching `PATH`.
/// Returns false for an unpackaged app. Invalid package data is an error.
pub fn bundled(product: &str, launch: bool) -> io::Result<bool> {
    let exe = std::env::current_exe()?;
    let dir = exe
        .parent()
        .ok_or_else(|| invalid("missing application directory"))?;
    let Some(found) = discover(dir, product, launch)? else {
        return Ok(false);
    };
    if launch {
        match found {
            Discovery::Bundled(manager) => spawn_manager(dir, &manager, &[])?,
            #[cfg(unix)]
            Discovery::External {
                launcher,
                logical_root,
            } => spawn_manager(
                &logical_root,
                &launcher,
                &[
                    "--library",
                    "--product",
                    product,
                    "--root",
                    logical_root
                        .to_str()
                        .ok_or_else(|| invalid("non-UTF-8 logical root"))?,
                ],
            )?,
        }
    }
    Ok(true)
}

/// Ask UNPM to check for updates in the background and open its unified update
/// window only when a newer release is available.
/// Returns `Ok(false)` for an unpackaged app. Never blocks on the network.
pub fn notify_update(product: &str) -> io::Result<bool> {
    let exe = std::env::current_exe()?;
    let dir = exe
        .parent()
        .ok_or_else(|| invalid("missing application directory"))?;
    let Some(found) = discover(dir, product, true)? else {
        return Ok(false);
    };
    match found {
        Discovery::Bundled(manager) => spawn_manager(dir, &manager, &["--notify-if-available"])?,
        #[cfg(unix)]
        Discovery::External {
            launcher,
            logical_root,
        } => spawn_manager(
            &logical_root,
            &launcher,
            &[
                "--notify-if-available",
                "--product",
                product,
                "--root",
                logical_root
                    .to_str()
                    .ok_or_else(|| invalid("non-UTF-8 logical root"))?,
            ],
        )?,
    }
    Ok(true)
}

/// Let UNPM close this app for an update the user has just agreed to, even while
/// it has no visible window. Call it once at startup and keep the app running.
///
/// `quit` runs on its own thread, once per request, and should only pass the request
/// on, for example to the event loop. Take the same path as the app's own Quit
/// command, not the one of the window's close button, and end helper processes too.
/// UNPM then replaces the files and starts the app again. It never ends the app by
/// force. When the app asks about unsaved work or cannot quit, call [`decline_close`].
///
/// Does nothing on other systems, where an app is updated while it runs.
/// Available since 2.3.0.
pub fn on_close_request(quit: impl FnMut() + Send + 'static) -> io::Result<()> {
    #[cfg(windows)]
    return close::listen(quit);
    #[cfg(not(windows))]
    {
        drop(quit);
        Ok(())
    }
}

/// Tell UNPM that this app stays open for now. Harmless when UNPM is not waiting,
/// so it can be called whenever closing leads to a question. Available since 2.3.0.
pub fn decline_close() -> io::Result<()> {
    #[cfg(windows)]
    close::decline()?;
    Ok(())
}

/// Two named events, both limited to the session and to this process ID. Neither
/// approves an update: the first is a request, the second only stops one.
#[cfg(windows)]
#[allow(unsafe_code)]
mod close {
    use std::{
        ffi::c_void,
        io::{self, Error},
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        ptr::null,
    };
    type Handle = *mut c_void;
    const INFINITE: u32 = u32::MAX;
    const EVENT_MODIFY_STATE: u32 = 2;
    const FILE_NOT_FOUND: i32 = 2;
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateEventW(security: *const c_void, manual: i32, set: i32, name: *const u16) -> Handle;
        fn OpenEventW(access: u32, inherit: i32, name: *const u16) -> Handle;
        fn SetEvent(event: Handle) -> i32;
        fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
    }

    fn name(kind: &str) -> Vec<u16> {
        let name = format!(r"Local\UNPM.{kind}.v1.{}", std::process::id());
        name.encode_utf16().chain([0]).collect()
    }

    pub fn listen(mut quit: impl FnMut() + Send + 'static) -> io::Result<()> {
        // SAFETY: the name is NUL-terminated and live; a valid handle is owned once.
        let event = unsafe {
            let h = CreateEventW(null(), 0, 0, name("CloseToUpdate").as_ptr());
            if h.is_null() {
                return Err(Error::last_os_error());
            }
            OwnedHandle::from_raw_handle(h)
        };
        std::thread::Builder::new().name("unpm-close".into()).spawn(move || {
            // SAFETY: the thread owns the event for as long as it waits.
            while unsafe { WaitForSingleObject(event.as_raw_handle(), INFINITE) } == 0 {
                quit();
            }
        })?;
        Ok(())
    }

    pub fn decline() -> io::Result<()> {
        // SAFETY: as above.
        unsafe {
            let h = OpenEventW(EVENT_MODIFY_STATE, 0, name("CancelClose").as_ptr());
            if h.is_null() {
                let e = Error::last_os_error();
                return if e.raw_os_error() == Some(FILE_NOT_FOUND) { Ok(()) } else { Err(e) };
            }
            let event = OwnedHandle::from_raw_handle(h);
            if SetEvent(event.as_raw_handle()) == 0 {
                return Err(Error::last_os_error());
            }
        }
        Ok(())
    }

    #[test]
    fn a_request_arrives_each_time_and_a_refusal_needs_a_waiting_manager() {
        use std::{sync::mpsc, time::Duration};
        decline().unwrap();
        let (tx, rx) = mpsc::channel();
        listen(move || tx.send(()).unwrap()).unwrap();
        // SAFETY: as above.
        unsafe {
            let ask = OwnedHandle::from_raw_handle(OpenEventW(EVENT_MODIFY_STATE, 0, name("CloseToUpdate").as_ptr()));
            for _ in 0..2 {
                assert_ne!(SetEvent(ask.as_raw_handle()), 0);
                rx.recv_timeout(Duration::from_secs(5)).unwrap();
            }
            let no = OwnedHandle::from_raw_handle(CreateEventW(null(), 1, 0, name("CancelClose").as_ptr()));
            assert_ne!(WaitForSingleObject(no.as_raw_handle(), 0), 0);
            decline().unwrap();
            assert_eq!(WaitForSingleObject(no.as_raw_handle(), 0), 0);
        }
    }
}

fn spawn_manager(dir: &Path, manager: &Path, args: &[&str]) -> io::Result<()> {
    let child = Command::new(manager).current_dir(dir).args(args).spawn()?;
    #[cfg(unix)]
    {
        let mut child = child;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    #[cfg(not(unix))]
    drop(child);
    Ok(())
}

fn invalid(msg: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, msg)
}

fn valid_hex_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn sha256_file(path: &Path) -> io::Result<String> {
    let mut h = Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut h)?;
    Ok(format!("{:x}", h.finalize()))
}

fn discover(dir: &Path, product: &str, verify: bool) -> io::Result<Option<Discovery>> {
    let meta = dir.join("un-package.json");
    match meta.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
        Ok(m) if !m.is_file() || m.len() > MAX_META => {
            return Err(invalid("expected regular UNPM package metadata"));
        }
        Ok(_) => {}
    }
    let mut data = Vec::new();
    fs::File::open(&meta)?
        .take(MAX_META + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > MAX_META {
        return Err(invalid("UNPM package metadata too large"));
    }
    let manifest: serde_json::Value = serde_json::from_slice(&data)
        .map_err(|_| invalid("unexpected UNPM product or schema"))?;

    if manifest["schema"] == 2 || manifest["schema"] == 3 {
        let manager = dir.join(MANAGER);
        match manager.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
            Ok(m) if !m.is_file() => return Err(invalid("expected regular UNPM package files")),
            Ok(_) => {}
        }
        if product.is_empty() || manifest["id"] != product {
            return Err(invalid("unexpected UNPM product or schema"));
        }
        let sha = manifest["files"][MANAGER]
            .as_str()
            .filter(|s| valid_hex_sha256(s))
            .ok_or_else(|| invalid("missing manager digest"))?;
        if verify && !sha.eq_ignore_ascii_case(&sha256_file(&manager)?) {
            return Err(invalid("UNPM digest mismatch"));
        }
        return Ok(Some(Discovery::Bundled(manager)));
    }

    #[cfg(unix)]
    if manifest["format"] == "unpm-linux-local-1" {
        return discover_unix_local(dir, &meta, &manifest, product, verify);
    }

    Err(invalid("unexpected UNPM product or schema"))
}

#[cfg(unix)]
fn current_euid() -> io::Result<u32> {
    let status = fs::read_to_string("/proc/self/status")?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            let euid = rest
                .split_whitespace()
                .nth(1)
                .ok_or_else(|| invalid("missing effective uid"))?;
            return euid
                .parse::<u32>()
                .map_err(|_| invalid("invalid effective uid"));
        }
    }
    Err(invalid("effective uid not found"))
}

#[cfg(unix)]
fn verify_owned_regular(path: &Path, euid: u32, must_exec: bool) -> io::Result<fs::Metadata> {
    use std::os::unix::fs::MetadataExt;
    let m = path.symlink_metadata()?;
    if !m.is_file() || m.uid() != euid || m.mode() & 0o022 != 0 {
        return Err(invalid("untrusted launcher or record permissions"));
    }
    if must_exec && m.mode() & 0o100 == 0 {
        return Err(invalid("launcher is not executable"));
    }
    Ok(m)
}

#[cfg(unix)]
fn unix_data_dir() -> Option<PathBuf> {
    let abs_var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let base = abs_var("XDG_DATA_HOME").or_else(|| abs_var("HOME").map(|h| h.join(".local").join("share")))?;
    Some(base.join("un-packagemanager"))
}

#[cfg(unix)]
fn verify_launcher_from_data_dir(
    data_dir: &Path,
    euid: u32,
    verify_hash: bool,
) -> io::Result<Option<PathBuf>> {
    // 1. Check runtime-v1/active (shared self-updated UNPM runtime).
    let active_path = data_dir.join("runtime-v1").join("active");
    match active_path.symlink_metadata() {
        Ok(_) => {
            verify_owned_regular(&active_path, euid, false)?;
            let raw = fs::read(&active_path)?;
            let v: serde_json::Value =
                serde_json::from_slice(&raw).map_err(|_| invalid("invalid runtime active record"))?;
            let ver = v["version"]
                .as_str()
                .filter(|s| !s.is_empty() && !s.contains('/') && !s.contains(".."))
                .ok_or_else(|| invalid("invalid runtime version"))?;
            let exe_sha = v["exe"]
                .as_str()
                .filter(|s| valid_hex_sha256(s))
                .ok_or_else(|| invalid("invalid runtime exe digest"))?;
            let notice_sha = v["notice"]
                .as_str()
                .filter(|s| valid_hex_sha256(s))
                .ok_or_else(|| invalid("invalid runtime notice digest"))?;
            let launcher = data_dir
                .join("runtime-v1")
                .join(format!("{ver}-{exe_sha}-{notice_sha}"))
                .join(MANAGER);
            verify_owned_regular(&launcher, euid, true)?;
            if verify_hash && !exe_sha.eq_ignore_ascii_case(&sha256_file(&launcher)?) {
                return Err(invalid("runtime launcher digest mismatch"));
            }
            return Ok(Some(launcher));
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }

    // 2. Fallback to launcher.json written by the installed UNPM binary.
    let launcher_meta = data_dir.join("launcher.json");
    match launcher_meta.symlink_metadata() {
        Ok(_) => {
            verify_owned_regular(&launcher_meta, euid, false)?;
            let raw = fs::read(&launcher_meta)?;
            let v: serde_json::Value =
                serde_json::from_slice(&raw).map_err(|_| invalid("invalid launcher record"))?;
            if v["schema"] != 1 {
                return Err(invalid("invalid launcher record schema"));
            }
            let launcher = PathBuf::from(
                v["path"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| invalid("missing launcher path"))?,
            );
            if !launcher.is_absolute() {
                return Err(invalid("launcher path must be absolute"));
            }
            let sha = v["sha256"]
                .as_str()
                .filter(|s| valid_hex_sha256(s))
                .ok_or_else(|| invalid("invalid launcher digest"))?;
            verify_owned_regular(&launcher, euid, true)?;
            if verify_hash && !sha.eq_ignore_ascii_case(&sha256_file(&launcher)?) {
                return Err(invalid("launcher digest mismatch"));
            }
            Ok(Some(launcher))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(unix)]
fn discover_unix_local(
    dir: &Path,
    meta: &Path,
    manifest: &serde_json::Value,
    product: &str,
    verify: bool,
) -> io::Result<Option<Discovery>> {
    use std::os::unix::fs::MetadataExt;
    if product.is_empty() || manifest["product"] != product {
        return Err(invalid("unexpected UNPM product or schema"));
    }
    let meta_stat = meta.symlink_metadata()?;
    if meta_stat.nlink() != 1 {
        return Err(invalid("hardlinked UNPM package metadata"));
    }
    let logical_root = dir
        .parent()
        .ok_or_else(|| invalid("missing parent logical root"))?;
    let current_link = logical_root.join("current");
    let link_target = match fs::read_link(&current_link) {
        Ok(t) => t,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let dir_name = dir
        .file_name()
        .ok_or_else(|| invalid("missing active directory name"))?;
    if link_target.as_os_str() != dir_name {
        return Err(invalid("current symlink does not match active directory"));
    }
    let Some(data_dir) = unix_data_dir() else {
        return Ok(None);
    };
    let euid = current_euid()?;
    let Some(launcher) = verify_launcher_from_data_dir(&data_dir, euid, verify)? else {
        return Ok(None);
    };
    Ok(Some(Discovery::External {
        launcher,
        logical_root: logical_root.to_path_buf(),
    }))
}

#[test]
fn local_only() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    assert!(discover(dir, "unvet", false)?.is_none());
    let exe = dir.join(MANAGER);
    fs::write(&exe, b"test")?;
    assert!(discover(dir, "unvet", true)?.is_none());
    let meta = dir.join("un-package.json");
    fs::write(
        &meta,
        serde_json::json!({"schema":2,"id":"unvet","files":{(MANAGER):format!("{:x}",Sha256::digest(b"test"))}}).to_string(),
    )?;
    assert!(discover(dir, "another", true).is_err());
    assert_eq!(discover(dir, "unvet", true)?, Some(Discovery::Bundled(exe.clone())));
    let text = fs::read_to_string(&meta)?;
    fs::write(&meta, text.replace("\"schema\":2", "\"schema\":3"))?;
    assert_eq!(discover(dir, "unvet", true)?, Some(Discovery::Bundled(exe.clone())));
    fs::write(&meta, text.replace("\"schema\":2", "\"schema\":4"))?;
    assert!(discover(dir, "unvet", true).is_err());
    fs::write(&meta, text)?;
    fs::write(exe, b"changed")?;
    assert!(discover(dir, "unvet", true).is_err());
    fs::write(meta, "{}")?;
    assert!(discover(dir, "unvet", false).is_err());
    Ok(())
}

#[cfg(all(test, unix))]
mod unix_tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn unix_launcher_discovery_and_security_checks() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let data_dir = tmp.path().join("data");
        fs::create_dir_all(&data_dir)?;
        let euid = current_euid()?;

        // Unpackaged / no records -> Ok(None).
        assert_eq!(verify_launcher_from_data_dir(&data_dir, euid, true)?, None);

        // Valid launcher.json.
        let bin = tmp.path().join("un-packagemanager");
        fs::write(&bin, b"launcher-v1")?;
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755))?;
        let bin_sha = format!("{:x}", Sha256::digest(b"launcher-v1"));
        let lmeta = data_dir.join("launcher.json");
        fs::write(
            &lmeta,
            serde_json::json!({"schema": 1, "path": bin, "sha256": bin_sha}).to_string(),
        )?;
        fs::set_permissions(&lmeta, fs::Permissions::from_mode(0o600))?;
        assert_eq!(
            verify_launcher_from_data_dir(&data_dir, euid, true)?,
            Some(bin.clone())
        );

        // Group/world-writable launcher is rejected.
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o777))?;
        assert!(verify_launcher_from_data_dir(&data_dir, euid, true).is_err());
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755))?;

        // Tampered binary fails digest check.
        fs::write(&bin, b"tampered")?;
        assert!(verify_launcher_from_data_dir(&data_dir, euid, true).is_err());

        // runtime-v1/active takes precedence over launcher.json.
        let exe_sha = format!("{:x}", Sha256::digest(b"runtime-v2"));
        let notice_sha = "b".repeat(64);
        let rt_root = data_dir.join("runtime-v1");
        let rt_dir = rt_root.join(format!("2.2.0-{exe_sha}-{notice_sha}"));
        fs::create_dir_all(&rt_dir)?;
        let rt_bin = rt_dir.join(MANAGER);
        fs::write(&rt_bin, b"runtime-v2")?;
        fs::set_permissions(&rt_bin, fs::Permissions::from_mode(0o755))?;
        let active = rt_root.join("active");
        fs::write(
            &active,
            serde_json::json!({"version": "2.2.0", "exe": exe_sha, "notice": notice_sha, "extra": {}}).to_string(),
        )?;
        fs::set_permissions(&active, fs::Permissions::from_mode(0o600))?;
        assert_eq!(
            verify_launcher_from_data_dir(&data_dir, euid, true)?,
            Some(rt_bin)
        );

        // End-to-end unpm-linux-local-1 discovery verifies `current` symlink.
        let logical = tmp.path().join("demo");
        let active_dir = logical.join("demo-1.0.0");
        fs::create_dir_all(&active_dir)?;
        symlink("demo-1.0.0", logical.join("current"))?;
        let meta = active_dir.join("un-package.json");
        fs::write(
            &meta,
            serde_json::json!({"format":"unpm-linux-local-1","product":"demo","version":"1.0.0"}).to_string(),
        )?;
        // Wrong product rejected.
        assert!(discover_unix_local(&active_dir, &meta, &serde_json::from_slice(&fs::read(&meta)?)?, "other", true).is_err());
        Ok(())
    }
}
