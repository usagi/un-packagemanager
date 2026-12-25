//! Per-user UNPM runtime. Never rewrite a product, launcher or service unit.
use anyhow::{Context, Result, bail, ensure};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
pub const ID: &str = "un-packagemanager";
pub const REPO: &str = "usagi/un-packagemanager";
#[cfg(windows)]
const EXE: &str = "un-packagemanager.exe";
#[cfg(unix)]
const EXE: &str = ID;
const NOTICE: &str = "UNPM-NOTICES.md";
const LIMIT: u64 = 64 << 20;
const ORIGIN: &str = "UNPM_LAUNCHER_V1";
#[cfg(windows)]
const ORIGIN_PID_ENV: &str = "UNPM_ORIGIN_PID_V1";
#[cfg(windows)]
const ORIGIN_CREATED_ENV: &str = "UNPM_ORIGIN_CREATED_V1";
pub fn current() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap()
}
pub fn current_identity() -> unpm_engine::identity::AppIdentity {
    let target = if cfg!(windows) {
        "x86_64-pc-windows-msvc"
    } else {
        "x86_64-unknown-linux-gnu"
    };
    unpm_engine::identity::AppIdentity::new(current(), target, ID)
}
fn stable(v: &Version) -> bool {
    v.pre.is_empty() && v.build.is_empty()
}
fn hash(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}
fn read(path: &Path, max: u64) -> Result<Vec<u8>> {
    let m = path.symlink_metadata()?;
    ensure!(
        m.is_file() && m.len() <= max,
        "invalid file: {}",
        path.display()
    );
    let mut b = Vec::new();
    File::open(path)?.take(max + 1).read_to_end(&mut b)?;
    ensure!(
        b.len() as u64 == m.len(),
        crate::language::msg(crate::language::Msg::SelfUpdateFileChanged)
    );
    Ok(b)
}
fn base() -> Result<PathBuf> {
    let paths = unpm_engine::paths::UserPaths::from_env()?;
    Ok(paths.data_dir.join("runtime-v1"))
}
#[cfg(unix)]
pub fn record_launcher_if_unix(exe: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if cfg!(feature = "rehearsal") || elevated().unwrap_or(true) {
        return Ok(());
    }
    let paths = unpm_engine::paths::UserPaths::from_env()?;
    let real = exe.canonicalize()?;
    let bytes = read(&real, LIMIT)?;
    let digest = hash(&bytes);
    fs::create_dir_all(&paths.data_dir)?;
    let out = paths.data_dir.join("launcher.json");
    let data = serde_json::to_vec(&serde_json::json!({
        "schema": 1,
        "path": real,
        "sha256": digest,
    }))?;
    let mut tmp = tempfile::NamedTempFile::new_in(&paths.data_dir)?;
    tmp.write_all(&data)?;
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    tmp.as_file().sync_all()?;
    tmp.persist(out)?;
    Ok(())
}
fn sync(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(windows)]
    let _ = dir;
    Ok(())
}
pub fn is_elevated() -> Result<bool> {
    elevated()
}
// A per-user runtime must never be used to elevate a cached executable.
#[cfg(windows)]
fn elevated() -> Result<bool> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    let mut token = std::ptr::null_mut();
    let mut info = TOKEN_ELEVATION::default();
    let mut n = 0;
    // SAFETY: the process token is query-only. The buffer lives through the call
    // and the handle is released on both query success and failure.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&mut info as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of_val(&info) as _,
            &mut n,
        );
        let error = std::io::Error::last_os_error();
        CloseHandle(token);
        if ok == 0 {
            return Err(error.into());
        }
    }
    Ok(info.TokenIsElevated != 0)
}
#[cfg(unix)]
fn elevated() -> Result<bool> {
    let uid = rustix::process::geteuid();
    Ok(uid.is_root() || uid != rustix::process::getuid())
}
fn lock(dir: &Path) -> Result<File> {
    ensure!(
        !elevated()?,
        crate::language::msg(crate::language::Msg::SelfUpdateUnpmSelfUpdateRequiresANon)
    );
    fs::create_dir_all(dir)?;
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        crate::language::msg(crate::language::Msg::SelfUpdateInvalidRuntimeDirectory)
    );
    let f = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("lock"))?;
    f.try_lock().context(crate::language::msg(
        crate::language::Msg::SelfUpdateUnpmUpdateInProgress,
    ))?;
    Ok(f)
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Pin {
    version: Version,
    exe: String,
    notice: String,
    extra: std::collections::BTreeMap<String, String>,
}
impl Pin {
    fn path(&self, base: &Path) -> Result<PathBuf> {
        ensure!(
            stable(&self.version)
                && [&self.exe, &self.notice]
                    .iter()
                    .all(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())),
            crate::language::msg(crate::language::Msg::SelfUpdateInvalidRuntimeRecord)
        );
        Ok(base.join(format!("{}-{}-{}", self.version, self.exe, self.notice)))
    }
    fn verify(&self, base: &Path) -> Result<PathBuf> {
        let dir = self.path(base)?;
        ensure!(
            dir.symlink_metadata()?.is_dir()
                && hash(&read(&dir.join(EXE), LIMIT)?) == self.exe
                && hash(&read(&dir.join(NOTICE), LIMIT)?) == self.notice,
            crate::language::msg(crate::language::Msg::SelfUpdateUnpmRuntimeIntegrityCheckFailed)
        );
        ensure!(
            self.extra.len() == if cfg!(windows) { 0 } else { 3 },
            crate::language::msg(crate::language::Msg::SelfUpdateIncompleteRuntimeRecord)
        );
        for (n, h) in &self.extra {
            ensure!(
                matches!(
                    n.as_str(),
                    "RUST-COPYRIGHT.html"
                        | "un-packagemanager.png"
                        | "un-packagemanager.desktop.in"
                ) && hash(&read(&dir.join(n), LIMIT)?) == *h,
                crate::language::msg(crate::language::Msg::SelfUpdateInvalidRuntimeResource)
            );
        }
        Ok(dir.join(EXE))
    }
    fn save(&self, dir: &Path, key: &str) -> Result<()> {
        let mut t = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut t, self)?;
        t.as_file().sync_all()?;
        t.persist(dir.join(key))?;
        sync(dir)
    }
}
fn pin(dir: &Path, key: &str) -> Result<Option<Pin>> {
    let p = dir.join(key);
    if !p.try_exists()? {
        return Ok(None);
    }
    let r: Pin = serde_json::from_slice(&read(&p, 4096)?)?;
    r.path(dir)?;
    Ok(Some(r))
}
fn pause(_at: &str) {
    #[cfg(feature = "rehearsal")]
    if env::var("UNPM_SELF_PAUSE").as_deref() == Ok(_at) {
        fs::write(base().unwrap().join("paused"), _at).unwrap();
        std::thread::sleep(Duration::from_secs(90));
    }
}
fn stage(v: Version, exe: Vec<u8>, notice: Vec<u8>, files: Files) -> Result<()> {
    ensure!(
        stable(&v) && !exe.is_empty() && !notice.is_empty(),
        crate::language::msg(crate::language::Msg::SelfUpdateStableRuntimeRequired)
    );
    let d = base()?;
    let _lock = lock(&d)?;
    let r = Pin {
        version: v,
        exe: hash(&exe),
        notice: hash(&notice),
        extra: files.iter().map(|(n, b)| (n.clone(), hash(b))).collect(),
    };
    for key in ["active", "ready"] {
        if let Some(old) = pin(&d, key)? {
            ensure!(
                old.version <= r.version,
                crate::language::msg(crate::language::Msg::SelfUpdateNewerUnpmAlreadyAvailable)
            );
            if old.version == r.version {
                ensure!(
                    old.exe == r.exe,
                    crate::language::msg(crate::language::Msg::SelfUpdateSameVersionDifferentUnpm)
                );
                if old.verify(&d).is_ok() {
                    return Ok(());
                }
            }
        }
    }
    let target = r.path(&d)?;
    if !target.try_exists()? {
        let t = tempfile::Builder::new().prefix("staging-").tempdir_in(&d)?;
        for (n, b) in [(EXE.to_owned(), exe), (NOTICE.to_owned(), notice)]
            .into_iter()
            .chain(files)
        {
            let mut f = File::create_new(t.path().join(&n))?;
            f.write_all(&b)?;
            #[cfg(unix)]
            if n == EXE {
                use std::os::unix::fs::PermissionsExt;
                f.set_permissions(fs::Permissions::from_mode(0o700))?;
            }
            f.sync_all()?;
        }
        sync(t.path())?;
        fs::rename(t.path(), &target)?;
        sync(&d)?;
    }
    r.verify(&d)?;
    pause("staged");
    r.save(&d, "ready")
}
#[cfg(windows)]
pub fn cache_bundle(root: &Path, m: &crate::portable::Manifest) -> Result<()> {
    if !stable(&m.manager) || m.manager < current() {
        return Ok(());
    }
    let exe = read(&root.join(EXE), LIMIT)?;
    ensure!(
        m.files.get(EXE) == Some(&hash(&exe)),
        crate::language::msg(crate::language::Msg::SelfUpdateBundledManagerMismatch)
    );
    for name in [NOTICE, "THIRD_PARTY_NOTICES.md"] {
        if let Some(h) = m.files.get(name) {
            let b = read(&root.join(name), LIMIT)?;
            ensure!(
                hash(&b) == *h,
                crate::language::msg(crate::language::Msg::SelfUpdateNoticesMismatch)
            );
            return stage(m.manager.clone(), exe, b, Files::new());
        }
    }
    bail!(crate::language::msg(
        crate::language::Msg::SelfUpdateBundledNoticesUnavailable
    ))
}
pub fn ready() -> Result<Option<Version>> {
    let d = base()?;
    Ok(pin(&d, "ready")?
        .map(|r| r.version)
        .filter(|v| v > &current()))
}
fn probe(exe: &Path, v: &Version) -> Result<()> {
    let mut cmd = Command::new(exe);
    cmd.current_dir(exe.parent().unwrap())
        .arg("--self-probe")
        .arg(v.to_string())
        .env_remove(ORIGIN);
    #[cfg(windows)]
    cmd.env_remove(ORIGIN_PID_ENV)
        .env_remove(ORIGIN_CREATED_ENV);
    let mut child = cmd.spawn()?;
    for _ in 0..200 {
        if let Some(s) = child.try_wait()? {
            ensure!(
                s.code() == Some(73),
                crate::language::msg(crate::language::Msg::SelfUpdateWrongUnpmVersionOrPlatform)
            );
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = child.kill();
    child.wait()?;
    bail!(crate::language::msg(
        crate::language::Msg::SelfUpdateUnpmProbeTimedOut
    ))
}
pub fn launcher() -> Result<PathBuf> {
    let exe = env::current_exe()?;
    if let Some(p) = env::var_os(ORIGIN).map(PathBuf::from)
        && exe.canonicalize()?.starts_with(base()?.canonicalize()?)
        && p.is_absolute()
        && p.is_file()
    {
        return Ok(p);
    }
    Ok(exe)
}
#[cfg(windows)]
fn parent_origin_hint() -> Option<(u32, u64)> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{FILETIME, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    };
    let created_of = |h| -> Option<u64> {
        let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
        (unsafe { GetProcessTimes(h, &mut start, &mut end, &mut kernel, &mut user) } != 0)
            .then_some((u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime))
    };
    let ppid = unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let snapshot = OwnedHandle::from_raw_handle(snap);
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        let mut ok = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
        while ok != 0 {
            if entry.th32ProcessID == std::process::id() {
                found = Some(entry.th32ParentProcessID);
                break;
            }
            ok = Process32NextW(snapshot.as_raw_handle(), &mut entry);
        }
        found?
    };
    if ppid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, ppid);
        if h.is_null() {
            return None;
        }
        let handle = OwnedHandle::from_raw_handle(h);
        let parent_ts = created_of(handle.as_raw_handle())?;
        let self_ts = created_of(GetCurrentProcess())?;
        if parent_ts > self_ts {
            return None;
        }
        Some((ppid, parent_ts))
    }
}
#[cfg(windows)]
pub fn origin_hint() -> Option<(u32, u64)> {
    let exe = env::current_exe().ok()?;
    if !exe.canonicalize().ok()?.starts_with(base().ok()?.canonicalize().ok()?) {
        return None;
    }
    let pid: u32 = env::var(ORIGIN_PID_ENV).ok()?.parse().ok()?;
    let ts: u64 = env::var(ORIGIN_CREATED_ENV).ok()?.parse().ok()?;
    (pid > 0).then_some((pid, ts))
}
pub fn activate(v: &Version) -> Result<()> {
    let d = base()?;
    let _lock = lock(&d)?;
    let r = pin(&d, "ready")?.context(crate::language::msg(
        crate::language::Msg::SelfUpdateNoCachedUpdate,
    ))?;
    ensure!(
        &r.version == v && v > &current() && pin(&d, "active")?.is_none_or(|p| p.version < *v),
        crate::language::msg(crate::language::Msg::SelfUpdateUpdateChangedOrAlreadyActive)
    );
    let exe = r.verify(&d)?;
    probe(&exe, v)?;
    r.verify(&d)?;
    pause("prepared");
    r.save(&d, "active")?;
    pause("committed");
    Ok(())
}
fn active() -> Result<Option<PathBuf>> {
    if elevated()? {
        return Ok(None);
    }
    let d = base()?;
    if let Some(r) = pin(&d, "active")?
        && r.version > current()
    {
        let path = r.verify(&d)?;
        ensure!(
            path.canonicalize()? != env::current_exe()?.canonicalize()?,
            crate::language::msg(crate::language::Msg::SelfUpdateIncorrectRuntimeVersion)
        );
        return Ok(Some(path));
    }
    Ok(None)
}
pub fn restart(args: &[String]) -> Result<()> {
    let path = active()?.context(crate::language::msg(
        crate::language::Msg::SelfUpdateNoNewerUnpm,
    ))?;
    dispatch(path, args)
}
fn dispatch(path: PathBuf, args: &[String]) -> Result<()> {
    let mut c = Command::new(path);
    c.env(ORIGIN, launcher()?).args(args);
    #[cfg(windows)]
    {
        c.env_remove(ORIGIN_PID_ENV)
            .env_remove(ORIGIN_CREATED_ENV);
        if let Some((pid, ts)) = origin_hint().or_else(parent_origin_hint) {
            c.env(ORIGIN_PID_ENV, pid.to_string())
                .env(ORIGIN_CREATED_ENV, ts.to_string());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(c.exec().into())
    }
    #[cfg(windows)]
    {
        if args.first().is_some_and(|a| a.starts_with("self-")) {
            ensure!(
                c.status()?.success(),
                crate::language::msg(crate::language::Msg::SelfUpdateDelegatedUpdateFailed)
            )
        } else if args.first().is_some_and(|a| a.starts_with("first-run-")) {
            // R2-05: synchronous CLI delegation preserving stdio pipes and exact exit codes (0/1/2).
            let st = c.status()?;
            if !st.success() {
                std::process::exit(st.code().unwrap_or(1));
            }
        } else if args
            .first()
            .is_some_and(|a| matches!(a.as_str(), "--notify-if-available" | "--notify-popup"))
        {
            // Keep background notify calls silent (no inherited pipes) while preserving exit codes (0/1/2).
            use std::process::Stdio;
            use windows_sys::Win32::{
                Foundation::{HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation},
                Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType},
                System::Console::{
                    GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
                },
            };
            for stream in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
                // SAFETY: borrowed standard handles, no ownership transfer.
                unsafe {
                    let h = GetStdHandle(stream);
                    if !h.is_null()
                        && h != INVALID_HANDLE_VALUE
                        && GetFileType(h) == FILE_TYPE_PIPE
                        && SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0) == 0
                    {
                        return Err(std::io::Error::last_os_error().into());
                    }
                }
            }
            let st = c
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?;
            if !st.success() {
                std::process::exit(st.code().unwrap_or(1));
            }
        } else {
            // The detached GUI must not hold a caller's redirected pipes open.
            use std::process::Stdio;
            use windows_sys::Win32::{
                Foundation::{HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation},
                Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType},
                System::Console::{
                    GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
                },
            };
            // Stdio::null replaces the standard streams but Windows can still
            // inherit the original pipe handles separately. This process exits
            // after the handoff. Never close the caller's handles.
            for stream in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
                // SAFETY: borrowed standard handles, no ownership transfer.
                unsafe {
                    let h = GetStdHandle(stream);
                    if !h.is_null()
                        && h != INVALID_HANDLE_VALUE
                        && GetFileType(h) == FILE_TYPE_PIPE
                        && SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0) == 0
                    {
                        return Err(std::io::Error::last_os_error().into());
                    }
                }
            }
            c.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
        }
        Ok(())
    }
}
pub fn bootstrap(args: &[String]) -> Result<bool> {
    if args.first().map(String::as_str) == Some("--self-probe") {
        std::process::exit(if args.len() == 2 && args[1] == current().to_string() {
            73
        } else {
            1
        })
    }
    #[cfg(windows)]
    if args == ["self-share"] {
        let exe = env::current_exe()?;
        let dir = exe.parent().context(crate::language::msg(
            crate::language::Msg::SelfUpdateLauncherDirectory,
        ))?;
        let m = crate::portable::Manifest::load(dir)?;
        ensure!(
            exe.file_name() == Some(EXE.as_ref()) && m.manager == current() && stable(&m.manager),
            crate::language::msg(crate::language::Msg::SelfUpdateBundledManagerRequired)
        );
        m.verify(dir)?;
        cache_bundle(dir, &m)?;
        return Ok(true);
    }
    if args == ["self-reset"] {
        let d = base()?;
        let _l = lock(&d)?;
        for key in ["ready", "active"] {
            if d.join(key).try_exists()? {
                fs::remove_file(d.join(key))?;
                sync(&d)?;
            }
        }
        return Ok(true);
    }
    if args == ["self-recover"] {
        if let Some(p) = active()? {
            println!("{}", p.display())
        }
        return Ok(true);
    }
    let skip_auto_activate = args
        .first()
        .is_some_and(|a| a.starts_with("self-") || a.starts_with("agent-"));
    if !skip_auto_activate
        && env::var_os("UNPM_NO_AUTO_SELF_UPDATE").is_none()
        && !elevated().unwrap_or(true)
        && let Ok(Some(v)) = ready()
    {
        let _ = activate(&v);
    }
    if !skip_auto_activate {
        match active() {
            Ok(Some(path)) => {
                dispatch(path, args)?;
                return Ok(true);
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("UNPM runtime unavailable, falling back to launcher: {e:#}");
            }
        }
    }
    match args {
        [cmd] if cmd == "self-check" => {
            println!(
                "{}",
                latest()?.map_or_else(|| "up-to-date".into(), |a| a.version.to_string())
            );
        }
        [cmd, version, file, digest] if cmd == "self-stage" => {
            let v = Version::parse(version)?;
            ensure!(
                stable(&v) && v > current(),
                crate::language::msg(crate::language::Msg::SelfUpdateNotANewerStableVersion)
            );
            let file = Path::new(file);
            ensure!(
                file.file_name() == Some(filename(&v).as_ref()),
                crate::language::msg(crate::language::Msg::SelfUpdateWrongFilename)
            );
            ingest(v, read(file, LIMIT)?, digest)?;
        }
        [cmd, rest @ ..] if cmd == "self-update" || cmd == "self-activate" => {
            ensure!(
                rest.is_empty() || (cfg!(unix) && rest.len() == 5 && rest[0] == "gui"),
                crate::language::msg(crate::language::Msg::SelfUpdateUnexpectedRestartArguments)
            );
            let v = if cmd == "self-update" {
                let Some(a) = latest()? else { return Ok(true) };
                download(&a)?;
                a.version
            } else {
                ready()?.context(crate::language::msg(
                    crate::language::Msg::SelfUpdateNoCachedUpdate,
                ))?
            };
            activate(&v)?;
            #[cfg(unix)]
            if rest.is_empty() {
                restart(&["--version".into()])?;
            } else {
                restart(rest)?;
            }
            #[cfg(windows)]
            restart(&[])?;
        }
        [cmd, ..] if matches!(cmd.as_str(), "self-install" | "self-install-status" | "self-uninstall") => {
            return Ok(false);
        }
        [cmd, ..] if cmd.starts_with("self-") => bail!("invalid self-update command"),
        _ => return Ok(false),
    }
    Ok(true)
}

fn filename(v: &Version) -> String {
    let suffix = if cfg!(windows) {
        "windows-x86_64.zip"
    } else {
        "linux-x86_64.tar.gz"
    };
    format!("{ID}-{v}-{suffix}")
}
pub fn inspect_archive(v: &Version, file: &Path) -> Result<()> {
    ensure!(
        stable(v) && file.file_name() == Some(filename(v).as_ref()),
        crate::language::msg(crate::language::Msg::SelfUpdateWrongManagerFilename)
    );
    let files = unpack(&read(file, LIMIT)?, v)?;
    ensure!(
        files.values().all(|b| !b.is_empty()),
        crate::language::msg(crate::language::Msg::SelfUpdateEmptyManagerFile)
    );
    Ok(())
}
fn ingest(v: Version, bytes: Vec<u8>, digest: &str) -> Result<()> {
    ensure!(
        hash(&bytes) == digest,
        crate::language::msg(crate::language::Msg::SelfUpdateWrongArchiveSha256)
    );
    let mut files = unpack(&bytes, &v)?;
    let exe = files.remove(EXE).context(crate::language::msg(
        crate::language::Msg::SelfUpdateMissingManager,
    ))?;
    let notice = files.remove(NOTICE).context(crate::language::msg(
        crate::language::Msg::SelfUpdateMissingNotices,
    ))?;
    stage(v, exe, notice, files)
}
type Files = std::collections::BTreeMap<String, Vec<u8>>;
#[cfg(windows)]
fn unpack(bytes: &[u8], _: &Version) -> Result<Files> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    ensure!(
        z.len() == 2,
        crate::language::msg(crate::language::Msg::SelfUpdateWrongMemberCount)
    );
    let mut files = Files::new();
    for i in 0..2 {
        let mut f = z.by_index(i)?;
        ensure!(
            matches!(f.name()?.as_ref(), EXE | NOTICE) && f.is_file() && !f.is_symlink() && f.size() <= LIMIT,
            crate::language::msg(crate::language::Msg::SelfUpdateInvalidZipEntry)
        );
        let mut b = Vec::new();
        (&mut f).take(LIMIT + 1).read_to_end(&mut b)?;
        ensure!(
            b.len() as u64 == f.size() && files.insert(f.name()?.into(), b).is_none(),
            crate::language::msg(crate::language::Msg::SelfUpdateDuplicateOrTruncatedMember)
        );
    }
    Ok(files)
}
#[cfg(unix)]
fn unpack(bytes: &[u8], v: &Version) -> Result<Files> {
    let mut t = tar::Archive::new(flate2::read::GzDecoder::new(bytes).take(3 * LIMIT));
    let mut files = Files::new();
    for item in t.entries()?.raw(true) {
        let mut f = item?;
        let name = f
            .path()?
            .to_str()
            .context(crate::language::msg(
                crate::language::Msg::SelfUpdatePathEncoding,
            ))?
            .to_owned();
        let name = name
            .strip_prefix(&format!("{ID}-{v}-linux-x86_64/"))
            .context(crate::language::msg(
                crate::language::Msg::SelfUpdateWrongArchiveRoot,
            ))?;
        ensure!(
            matches!(
                name,
                EXE | NOTICE
                    | "RUST-COPYRIGHT.html"
                    | "un-packagemanager.png"
                    | "un-packagemanager.desktop.in"
            ) && f.header().entry_type().is_file()
                && f.header().mode()? == if name == EXE { 0o755 } else { 0o644 }
                && f.size() <= LIMIT,
            crate::language::msg(crate::language::Msg::SelfUpdateInvalidTarMember)
        );
        let mut b = Vec::new();
        f.read_to_end(&mut b)?;
        ensure!(
            b.len() as u64 == f.size() && files.insert(name.to_owned(), b).is_none(),
            crate::language::msg(crate::language::Msg::SelfUpdateDuplicateOrTruncatedMember)
        );
    }
    ensure!(
        files.len() == 5,
        crate::language::msg(crate::language::Msg::SelfUpdateMissingFiles)
    );
    Ok(files)
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub version: Version,
    tag: String,
    digest: String,
    size: u64,
}
#[cfg(feature = "rehearsal")]
fn get(url: &str, limit: u64, _: u32) -> Result<Vec<u8>> {
    let dir =
        PathBuf::from(env::var_os("UNPM_SELF_FIXTURE").context("isolated releases required")?);
    ensure!(dir.is_absolute(), "fixture path");
    read(&dir.join(url.rsplit('/').next().unwrap()), limit)
}
#[cfg(not(feature = "rehearsal"))]
fn get(url: &str, limit: u64, redirects: u32) -> Result<Vec<u8>> {
    let a: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(redirects)
        .timeout_global(Some(Duration::from_secs(45)))
        .build()
        .into();
    let mut r = a.get(url).header("User-Agent", "UNPackageManager").call()?;
    ensure!(r.status() == 200, "release HTTP {}", r.status());
    Ok(r.body_mut().with_config().limit(limit).read_to_vec()?)
}
fn parse(j: &serde_json::Value) -> Result<Option<Asset>> {
    ensure!(
        j["draft"] == false && j["prerelease"] == false,
        crate::language::msg(crate::language::Msg::SelfUpdateNotAnImmutableStableRelease)
    );
    let tag = j["tag_name"].as_str().context(crate::language::msg(
        crate::language::Msg::SelfUpdateInvalidTag,
    ))?;
    let version = Version::parse(tag)?;
    ensure!(
        tag == version.to_string(),
        crate::language::msg(crate::language::Msg::SelfUpdateInvalidTag)
    );
    ensure!(
        stable(&version),
        crate::language::msg(crate::language::Msg::SelfUpdateStableReleasesOnly)
    );
    let name = filename(&version);
    let mut items = j["assets"]
        .as_array()
        .context(crate::language::msg(
            crate::language::Msg::SelfUpdateMissingAssets,
        ))?
        .iter()
        .filter(|a| a["name"] == name);
    let a = items.next().context(crate::language::msg(
        crate::language::Msg::SelfUpdateNoUnpmBuildForThisPlatform,
    ))?;
    let digest = a["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .context(crate::language::msg(
            crate::language::Msg::SelfUpdateMissingDigest,
        ))?;
    let size = a["size"].as_u64().context(crate::language::msg(
        crate::language::Msg::SelfUpdateMissingSize,
    ))?;
    ensure!(
        a["state"] == "uploaded"
            && items.next().is_none()
            && (1..=LIMIT).contains(&size)
            && hex::decode(digest)?.len() == 32,
        crate::language::msg(crate::language::Msg::SelfUpdateInvalidReleaseAsset)
    );
    Ok((version > current()).then(|| Asset {
        version,
        tag: tag.into(),
        digest: digest.into(),
        size,
    }))
}
pub fn latest() -> Result<Option<Asset>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    parse(&serde_json::from_slice(&get(&url, 8 << 20, 0)?)?)
}
pub fn download(a: &Asset) -> Result<()> {
    ensure!(
        latest()?.as_ref() == Some(a),
        crate::language::msg(crate::language::Msg::SelfUpdateReleaseChanged)
    );
    let v = &a.version;
    let b = get(
        &format!(
            "https://github.com/{REPO}/releases/download/{}/{}",
            a.tag,
            filename(v)
        ),
        a.size,
        5,
    )?;
    ensure!(
        b.len() as u64 == a.size,
        crate::language::msg(crate::language::Msg::SelfUpdateInvalidSize)
    );
    ingest(v.clone(), b, &a.digest)
}
#[cfg(windows)]
pub fn auto_stage_and_activate() -> Result<Option<Version>> {
    #[cfg(feature = "rehearsal")]
    {
        return Ok(None);
    }
    #[cfg(not(feature = "rehearsal"))]
    {
        if elevated()? {
            return Ok(None);
        }
        if let Some(v) = ready()? {
            activate(&v)?;
            return Ok(Some(v));
        }
        let Some(a) = latest()? else {
            return Ok(None);
        };
        let v = a.version.clone();
        download(&a)?;
        activate(&v)?;
        Ok(Some(v))
    }
}
#[test]
fn release_contract() {
    let v = Version::new(3, 0, 0);
    let mut j = serde_json::json!({"immutable":true,"draft":false,"prerelease":false,"tag_name":"3.0.0","assets":[{"name":filename(&v),"state":"uploaded","size":123,"digest":format!("sha256:{}","ad".repeat(32))}]});
    assert_eq!(parse(&j).unwrap().unwrap().version, v);
    j["tag_name"] = "v3.0.0".into();
    assert!(parse(&j).is_err());
    j["tag_name"] = "3.0.0".into();
    j["immutable"] = false.into();
    assert_eq!(parse(&j).unwrap().unwrap().version, v);
    j["draft"] = true.into();
    assert!(parse(&j).is_err());
    j["draft"] = false.into();
    j["prerelease"] = true.into();
    assert!(parse(&j).is_err());
    j["prerelease"] = false.into();
    j["assets"][0]["name"] = "another.zip".into();
    assert!(parse(&j).is_err());
}

#[cfg(windows)]
#[test]
fn parent_origin_hint_returns_live_parent() {
    let (pid, ts) = parent_origin_hint().expect("current test process should have a parent");
    assert!(pid > 0);
    assert!(ts > 0);
}
