use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::OsString,
    io,
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{FILETIME, HANDLE, HWND, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{Diagnostics::ToolHelp::*, Threading::*},
    UI::WindowsAndMessaging::*,
};

pub struct Origin(OwnedHandle);

fn main_style(style: u32) -> bool {
    // Exclude Tao's event target and the native non-activating overlay.
    style & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) == 0
}

unsafe fn is_main_window(hwnd: HWND, expected: u32) -> bool {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid) != 0
            && pid == expected
            && IsWindowVisible(hwnd) != 0
            && GetWindow(hwnd, GW_OWNER).is_null()
            && main_style(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32)
    }
}

#[test]
fn skip_helpers_only() {
    assert!(main_style(0));
    assert!(main_style(WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP));
    assert!(!main_style(WS_EX_TOOLWINDOW));
    assert!(!main_style(0x0820_0008));
}

fn created(handle: HANDLE) -> Option<u64> {
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    (unsafe { GetProcessTimes(handle, &mut start, &mut end, &mut kernel, &mut user) } != 0)
        .then_some((u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime))
}

/// Visits running processes until `visit` returns true.
pub(crate) fn each_process(visit: impl FnMut(&PROCESSENTRY32W) -> bool) {
    let _ = try_each_process(visit);
}

pub(crate) fn try_each_process(mut visit: impl FnMut(&PROCESSENTRY32W) -> bool) -> io::Result<()> {
    // SAFETY: valid snapshot handles are owned once, entry has the required size.
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let snapshot = OwnedHandle::from_raw_handle(h);
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
        while ok != 0 && !visit(&entry) {
            ok = Process32NextW(snapshot.as_raw_handle(), &mut entry);
        }
        if ok == 0 && windows_sys::Win32::Foundation::GetLastError() != windows_sys::Win32::Foundation::ERROR_NO_MORE_FILES {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

fn parent_id() -> Option<u32> {
    let mut parent = None;
    each_process(|entry| {
        let me = entry.th32ProcessID == std::process::id();
        if me {
            parent = Some(entry.th32ParentProcessID);
        }
        me
    });
    parent
}

/// The program file of a process and when it started.
pub(crate) fn examine(pid: u32) -> Option<(PathBuf, u64)> {
    // SAFETY: a valid handle is owned once.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let handle = OwnedHandle::from_raw_handle(h);
        Some((image(&handle)?, created(h)?))
    }
}
fn image(process: &OwnedHandle) -> Option<PathBuf> {
    let mut buf = vec![0u16; 32768];
    let mut n = buf.len() as u32;
    // SAFETY: the buffer is live and `n` is its length.
    let ok = unsafe { QueryFullProcessImageNameW(process.as_raw_handle(), PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut n) };
    (ok != 0).then(|| OsString::from_wide(&buf[..n as usize]).into())
}
pub(crate) fn has_window(pid: u32) -> bool {
    !windows_of(pid).is_empty()
}

fn open_and_check_exe(
    root: &Path,
    executable: &str,
    pid: u32,
    fits: impl FnOnce(u64) -> bool,
) -> Option<OwnedHandle> {
    if pid == 0 {
        return None;
    }
    // Keep the process handle through confirmation. A recycled PID is not a parent.
    unsafe {
        let h = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        );
        if h.is_null() {
            return None;
        }
        let handle = OwnedHandle::from_raw_handle(h);
        if !fits(created(h)?) {
            return None;
        }
        let exe = image(&handle)?;
        if exe.canonicalize().ok()? != root.join(executable).canonicalize().ok()? {
            return None;
        }
        Some(handle)
    }
}

fn windows_of(pid: u32) -> Vec<HWND> {
    struct Search {
        pid: u32,
        windows: Vec<HWND>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, param: isize) -> i32 {
        // EnumWindows calls synchronously with the live Search below.
        unsafe {
            let search = &mut *(param as *mut Search);
            if is_main_window(hwnd, search.pid) {
                search.windows.push(hwnd);
            }
        }
        1
    }
    let mut search = Search { pid, windows: vec![] };
    unsafe { EnumWindows(Some(visit), (&mut search as *mut Search) as isize) };
    search.windows
}

impl Origin {
    pub fn detect(root: &Path, executable: &str) -> Option<Self> {
        // A process that started later than this one is not its parent.
        let mine = created(unsafe { GetCurrentProcess() })?;
        open_and_check_exe(root, executable, parent_id()?, |ts| ts <= mine).map(Self)
    }
    pub fn identity(&self) -> Option<(u32, u64)> {
        Some((self.pid()?, created(self.0.as_raw_handle())?))
    }
    pub fn verify_handoff(
        root: &Path,
        executable: &str,
        pid: u32,
        expected_created: u64,
    ) -> Option<Self> {
        open_and_check_exe(root, executable, pid, |ts| ts == expected_created).map(Self)
    }
    pub fn running(&self) -> bool {
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) == WAIT_TIMEOUT }
    }
    fn pid(&self) -> Option<u32> {
        let pid = unsafe { GetProcessId(self.0.as_raw_handle()) };
        (pid != 0).then_some(pid)
    }
    /// The event an app waits on when it can close for an update.
    fn bell(&self) -> Option<OwnedHandle> {
        let name = wide(&format!("Local\\UNPM.CloseToUpdate.v1.{}", self.pid()?));
        // SAFETY: the name is NUL-terminated and live; a valid handle is owned once.
        unsafe {
            let h = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
            (!h.is_null()).then(|| OwnedHandle::from_raw_handle(h))
        }
    }
    /// Its only main window that can be seen.
    fn window(&self) -> Option<HWND> {
        match self.windows().as_slice() {
            [one] => Some(*one),
            _ => None,
        }
    }
    fn windows(&self) -> Vec<HWND> {
        self.pid().map(windows_of).unwrap_or_default()
    }
    fn reachable(&self) -> bool {
        self.bell().is_some() || self.window().is_some()
    }
    /// Close the app that opened this window. False when it had already ended.
    pub fn close(&self, gone: &dyn Fn() -> bool) -> Result<bool> {
        use crate::language::{Msg, msg};
        if !self.running() {
            return Ok(false);
        }
        match ask(&[self], gone)? {
            Reply::Closed => Ok(true),
            Reply::Declined => Err(Cancelled.into()),
            Reply::Silent { .. } => bail!(msg(Msg::OriginWindowsNoResponseToShutdownRequestUpdate)),
            Reply::Unreachable => bail!(msg(Msg::OriginWindowsCannotIdentifyTheOriginalWindowClose)),
        }
    }
}

/// The main programs of one placement that are running now.
pub struct Running {
    apps: Vec<Origin>,
    /// One has the right name but may not be examined, for example when it runs as administrator.
    hidden: bool,
}
impl Running {
    pub fn find(root: &Path, executable: &str) -> Self {
        let mut found = Self { apps: vec![], hidden: false };
        each_process(|entry| {
            let name = &entry.szExeFile;
            let name = String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(name.len())]);
            if name.eq_ignore_ascii_case(executable) {
                match open_and_check_exe(root, executable, entry.th32ProcessID, |_| true) {
                    Some(app) => found.apps.push(Origin(app)),
                    None => found.hidden |= !examinable(entry.th32ProcessID),
                }
            }
            false
        });
        found
    }
    /// A process at the exact executable path, even before its window is ready.
    pub fn confirmed_running(&self) -> bool {
        self.apps.iter().any(Origin::running)
    }
    pub fn none(&self) -> bool {
        self.apps.is_empty() && !self.hidden
    }
    pub fn reachable(&self) -> bool {
        !self.hidden && !self.apps.is_empty() && self.apps.iter().all(Origin::reachable)
    }
    /// Ask all of them to close. `gone` tells whether their files are free.
    pub fn close(&self, gone: &dyn Fn() -> bool) -> Result<Reply> {
        if self.hidden {
            return Ok(Reply::Unreachable);
        }
        ask(&self.apps.iter().collect::<Vec<_>>(), gone)
    }
}

fn examinable(pid: u32) -> bool {
    // SAFETY: a valid handle is owned once and closed at the end of the statement.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid);
        !h.is_null() && {
            drop(OwnedHandle::from_raw_handle(h));
            true
        }
    }
}

/// What came of asking an app to close.
#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    /// It ended and its files are free.
    Closed,
    /// It said no, usually to ask about unsaved work first.
    Declined,
    /// It is still there. With a window, that window may hold a question.
    Silent { window: bool },
    /// It offers neither the event nor a single window.
    Unreachable,
}

const PATIENCE: Duration = Duration::from_secs(15);
/// How long an app may still work after its window went away.
const HIDDEN: Duration = Duration::from_secs(7);
/// How long its helpers may take after the app itself has ended.
const LEFTOVER: Duration = Duration::from_secs(4);

/// Nothing is asked unless every one of them can be asked, and nothing is ever ended by force.
fn ask(apps: &[&Origin], gone: &dyn Fn() -> bool) -> Result<Reply> {
    use crate::language::{Msg, msg};
    enum Way {
        Bell(OwnedHandle),
        Window(HWND),
    }
    let mut ways = vec![];
    for app in apps.iter().filter(|a| a.running()) {
        let way = app.bell().map(Way::Bell).or_else(|| app.window().map(Way::Window));
        match way {
            Some(way) => ways.push((*app, way)),
            None if app.running() => return Ok(Reply::Unreachable),
            None => {}
        }
    }
    let mut refusals = vec![];
    for (app, _) in &ways {
        refusals.push(cancel_event(app.pid().context(msg(Msg::OriginWindowsCannotVerifyTheAppWindow))?)?);
    }
    let mut windowed = false;
    for (app, way) in &ways {
        let pid = app.pid().unwrap_or(0);
        // SAFETY: the process handle keeps the id from being used again.
        let sent = unsafe {
            // Its question, if any, may come to the front.
            AllowSetForegroundWindow(pid);
            match way {
                Way::Bell(bell) => SetEvent(bell.as_raw_handle()) != 0,
                Way::Window(hwnd) => {
                    windowed = true;
                    ensure!(is_main_window(*hwnd, pid), msg(Msg::OriginWindowsTheCallingAppHasChangedCheck));
                    PostMessageW(*hwnd, WM_CLOSE, 0, 0) != 0
                }
            }
        };
        if !sent && app.running() {
            return Err(io::Error::last_os_error()).context(msg(Msg::OriginWindowsCannotRequestAppShutdown));
        }
    }
    let start = Instant::now();
    let seen = || apps.iter().any(|a| !a.windows().is_empty());
    let mut vanished = None;
    let mut ended = None;
    loop {
        // A refusal wins over an end at the same moment.
        if refusals.iter().any(|e| unsafe { WaitForSingleObject(e.as_raw_handle(), 0) } == WAIT_OBJECT_0) {
            return Ok(Reply::Declined);
        }
        if apps.iter().all(|a| !a.running()) {
            if gone() {
                return Ok(Reply::Closed);
            }
            // Something else holds the files. The page then says what.
            if ended.get_or_insert_with(Instant::now).elapsed() >= LEFTOVER {
                return Ok(Reply::Silent { window: false });
            }
        }
        if windowed {
            // Some apps only hide their window. That will not change by waiting.
            vanished = if seen() { None } else { vanished.or_else(|| Some(Instant::now())) };
        }
        if start.elapsed() >= PATIENCE || vanished.is_some_and(|t: Instant| t.elapsed() >= HIDDEN) {
            return Ok(Reply::Silent { window: seen() });
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn cancel_event(pid: u32) -> Result<OwnedHandle> {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    let name = wide(&format!("Local\\UNPM.CancelClose.v1.{pid}"));
    // Only a cancellation notification. It never authorizes a close or update.
    unsafe {
        let h = CreateEventW(std::ptr::null(), 1, 0, name.as_ptr());
        if h.is_null() {
            return Err(io::Error::last_os_error()).context(crate::language::msg(
                crate::language::Msg::OriginWindowsCannotPrepareCancellationSignal,
            ));
        }
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        let event = OwnedHandle::from_raw_handle(h);
        ensure!(
            !exists,
            crate::language::msg(
                crate::language::Msg::OriginWindowsAlreadyWaitingForShutdownCheckAgain
            )
        );
        Ok(event)
    }
}

#[derive(Debug)]
pub struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(crate::language::msg(
            crate::language::Msg::OriginWindowsUpdateCanceledYouCanContinueEditing,
        ))
    }
}
impl std::error::Error for Cancelled {}

/// Plays an app in another process: `close_app_role` below, run through the test program.
#[cfg(test)]
fn play(role: &str) -> (std::process::Child, Origin) {
    let me = std::env::current_exe().unwrap();
    let child = start_role(&me, role);
    let app = open_and_check_exe(me.parent().unwrap(), me.file_name().unwrap().to_str().unwrap(), child.id(), |_| true);
    (child, Origin(app.unwrap()))
}
/// `exe` is this test program or a copy of it.
#[cfg(test)]
pub(crate) fn start_role(exe: &Path, role: &str) -> std::process::Child {
    use std::io::{BufRead, BufReader};
    let mut child = std::process::Command::new(exe)
        .args(["--exact", "origin::close_app_role", "--ignored", "--nocapture"])
        .env("UNPM_TEST_ROLE", role)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while !line.contains("role ready") {
        line.clear();
        assert_ne!(out.read_line(&mut line).unwrap(), 0, "the role did not start");
    }
    // Its test program still reports at the end.
    child.stdout = Some(out.into_inner());
    child
}

#[test]
#[ignore = "helper process of the tests below"]
fn close_app_role() {
    let Ok(role) = std::env::var("UNPM_TEST_ROLE") else { return };
    let pid = std::process::id();
    unsafe {
        let bell = (role != "old").then(|| {
            let h = CreateEventW(std::ptr::null(), 0, 0, wide(&format!("Local\\UNPM.CloseToUpdate.v1.{pid}")).as_ptr());
            OwnedHandle::from_raw_handle(h)
        });
        println!("role ready");
        let Some(bell) = bell else { return std::thread::sleep(Duration::from_secs(30)) };
        assert_eq!(WaitForSingleObject(bell.as_raw_handle(), 30000), WAIT_OBJECT_0);
        if role == "unsaved" {
            let h = OpenEventW(EVENT_MODIFY_STATE, 0, wide(&format!("Local\\UNPM.CancelClose.v1.{pid}")).as_ptr());
            SetEvent(OwnedHandle::from_raw_handle(h).as_raw_handle());
            assert_eq!(WaitForSingleObject(bell.as_raw_handle(), 30000), WAIT_OBJECT_0);
        }
    }
}

#[test]
fn an_app_without_a_window_closes_declines_or_cannot_be_asked() {
    let (mut child, app) = play("ready");
    assert!(app.reachable());
    assert_eq!(ask(&[&app], &|| true).unwrap(), Reply::Closed);
    assert!(!app.close(&|| true).unwrap(), "an app that has ended is not started again");
    child.wait().unwrap();

    let (mut child, app) = play("unsaved");
    assert_eq!(ask(&[&app], &|| true).unwrap(), Reply::Declined);
    assert!(app.running());
    assert_eq!(ask(&[&app], &|| true).unwrap(), Reply::Closed);
    child.wait().unwrap();

    // One that cannot be asked keeps the others from being closed in vain.
    let (mut old, deaf) = play("old");
    let (mut child, app) = play("ready");
    assert!(!deaf.reachable());
    assert_eq!(ask(&[&app, &deaf], &|| true).unwrap(), Reply::Unreachable);
    assert!(app.running() && deaf.running());
    old.kill().unwrap();
    child.kill().unwrap();
    old.wait().unwrap();
    child.wait().unwrap();
}

#[test]
fn only_one_request_at_a_time() {
    let pid = std::process::id();
    let _held = cancel_event(pid).unwrap();
    assert!(cancel_event(pid).is_err());
}

#[test]
fn verify_handoff_validates_pid_creation_time_and_executable() {
    let me = std::env::current_exe().unwrap();
    let root = me.parent().unwrap();
    let exe_name = me.file_name().unwrap().to_str().unwrap();
    let pid = std::process::id();
    let self_created = unsafe { created(GetCurrentProcess()) }.unwrap();

    let verified = Origin::verify_handoff(root, exe_name, pid, self_created)
        .expect("matching pid, creation time, and exe should verify");
    assert_eq!(verified.identity(), Some((pid, self_created)));

    assert!(Origin::verify_handoff(root, exe_name, 0, self_created).is_none());
    assert!(
        Origin::verify_handoff(root, exe_name, pid, self_created.wrapping_add(1)).is_none(),
        "mismatched creation time must fail"
    );
    assert!(
        Origin::verify_handoff(root, "nonexistent-app.exe", pid, self_created).is_none(),
        "mismatched executable must fail"
    );
}
