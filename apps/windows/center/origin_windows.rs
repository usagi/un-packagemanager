use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::OsString,
    io,
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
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

fn parent_id() -> Option<u32> {
    // SAFETY: valid snapshot handles are owned once, entry has the required size.
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let snapshot = OwnedHandle::from_raw_handle(h);
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
        while ok != 0 {
            if entry.th32ProcessID == std::process::id() {
                return Some(entry.th32ParentProcessID);
            }
            ok = Process32NextW(snapshot.as_raw_handle(), &mut entry);
        }
        None
    }
}

fn open_and_check_exe(
    root: &Path,
    executable: &str,
    pid: u32,
    expected_created: Option<u64>,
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
        let ts = created(h)?;
        match expected_created {
            Some(expected) if ts != expected => return None,
            None if ts > created(GetCurrentProcess())? => return None,
            _ => {}
        }
        let mut buf = vec![0u16; 32768];
        let mut n = buf.len() as u32;
        if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut n) == 0 {
            return None;
        }
        let exe = PathBuf::from(OsString::from_wide(&buf[..n as usize]));
        if exe.canonicalize().ok()? != root.join(executable).canonicalize().ok()? {
            return None;
        }
        Some(handle)
    }
}

impl Origin {
    pub fn detect(root: &Path, executable: &str) -> Option<Self> {
        open_and_check_exe(root, executable, parent_id()?, None).map(Self)
    }
    pub fn identity(&self) -> Option<(u32, u64)> {
        let handle = self.0.as_raw_handle();
        let pid = unsafe { GetProcessId(handle) };
        if pid == 0 {
            return None;
        }
        Some((pid, created(handle)?))
    }
    pub fn verify_handoff(
        root: &Path,
        executable: &str,
        pid: u32,
        expected_created: u64,
    ) -> Option<Self> {
        open_and_check_exe(root, executable, pid, Some(expected_created)).map(Self)
    }
    pub fn running(&self) -> bool {
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) == WAIT_TIMEOUT }
    }
    pub fn close(&self) -> Result<bool> {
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
        let handle = self.0.as_raw_handle();
        unsafe {
            if WaitForSingleObject(handle, 0) == WAIT_OBJECT_0 {
                return Ok(false);
            }
            let mut search = Search {
                pid: GetProcessId(handle),
                windows: vec![],
            };
            ensure!(
                search.pid != 0
                    && EnumWindows(Some(visit), (&mut search as *mut Search) as isize) != 0,
                crate::language::msg(crate::language::Msg::OriginWindowsCannotVerifyTheAppWindow)
            );
            if WaitForSingleObject(handle, 0) == WAIT_OBJECT_0 {
                return Ok(false);
            }
            let [hwnd] = search.windows.as_slice() else {
                bail!(crate::language::msg(
                    crate::language::Msg::OriginWindowsCannotIdentifyTheOriginalWindowClose
                ))
            };
            ensure!(
                is_main_window(*hwnd, search.pid) && self.running(),
                crate::language::msg(
                    crate::language::Msg::OriginWindowsTheCallingAppHasChangedCheck
                )
            );
            let cancelled = cancel_event(search.pid)?;
            if PostMessageW(*hwnd, WM_CLOSE, 0, 0) == 0 {
                return Err(io::Error::last_os_error()).context(crate::language::msg(
                    crate::language::Msg::OriginWindowsCannotRequestAppShutdown,
                ));
            }
            wait_close(handle, &cancelled, 15000)
        }
    }
}

fn cancel_event(pid: u32) -> Result<OwnedHandle> {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    let name: Vec<u16> = format!("Local\\UNPM.CancelClose.v1.{pid}\0")
        .encode_utf16()
        .collect();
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

fn wait_close(process: HANDLE, event: &OwnedHandle, timeout: u32) -> Result<bool> {
    let handles = [event.as_raw_handle(), process];
    // Both handles remain owned for this synchronous wait. Cancellation wins ties.
    match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout) } {
        WAIT_OBJECT_0 => Err(Cancelled.into()),
        n if n == WAIT_OBJECT_0 + 1 => Ok(true),
        WAIT_TIMEOUT => bail!(crate::language::msg(
            crate::language::Msg::OriginWindowsNoResponseToShutdownRequestUpdate
        )),
        _ => Err(io::Error::last_os_error()).context(crate::language::msg(
            crate::language::Msg::OriginWindowsCannotConfirmAppShutdown,
        )),
    }
}

#[test]
fn distinguish_cancel_exit_and_timeout() {
    let pid = std::process::id();
    let event = cancel_event(pid).unwrap();
    assert!(cancel_event(pid).is_err());
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        assert!(!h.is_null());
        let handle = OwnedHandle::from_raw_handle(h);
        let p = handle.as_raw_handle();
        assert!(
            wait_close(p, &event, 1)
                .unwrap_err()
                .to_string()
                .contains(crate::language::msg(
                    crate::language::Msg::OriginWindowsResponse
                ))
        );
        let name: Vec<u16> = format!("Local\\UNPM.CancelClose.v1.{pid}\0")
            .encode_utf16()
            .collect();
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        assert!(!h.is_null());
        let sender = OwnedHandle::from_raw_handle(h);
        assert_ne!(SetEvent(sender.as_raw_handle()), 0);
        assert!(wait_close(p, &event, 100).unwrap_err().is::<Cancelled>());
        assert_ne!(ResetEvent(sender.as_raw_handle()), 0);
        let mut proc = std::process::Command::new("whoami.exe")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        assert!(wait_close(proc.as_raw_handle(), &event, 5000).unwrap());
        proc.wait().unwrap();
    }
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
