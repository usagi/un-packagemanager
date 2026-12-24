//! Native Windows filesystem picker. Keep the dialog and its result inside one STA.
use anyhow::{Result, ensure};
use std::{os::windows::ffi::OsStringExt, path::PathBuf};
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::*,
        UI::Shell::*,
    },
    core::{HRESULT, HSTRING},
};
use winit::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // Balanced with the successful CoInitializeEx on this thread.
        unsafe { CoUninitialize() }
    }
}
pub fn choose(
    w: &Window,
    existing: bool,
    directory: &str,
    initial: Option<&std::path::Path>,
) -> Result<Option<PathBuf>> {
    let RawWindowHandle::Win32(handle) = w.window_handle()?.as_raw() else {
        anyhow::bail!(crate::language::msg(
            crate::language::Msg::FolderAWindowsWindowIsRequired
        ))
    };
    let title = if existing {
        String::from(crate::language::msg(
            crate::language::Msg::FolderSelectTheExistingAppFolder,
        ))
    } else {
        crate::language::format(
            crate::language::Msg::CreateDirectory,
            &[("directory", &directory.to_string())],
        )
    };
    // The owner window remains alive across Show. Copy the shell-owned path before freeing it.
    let base = unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
        let _apartment = Apartment;
        let picker: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        picker.SetTitle(&HSTRING::from(title))?;
        picker.SetOptions(
            picker.GetOptions()?
                | FOS_PICKFOLDERS
                | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_DONTADDTORECENT,
        )?;
        if let Some(dir) = initial.filter(|p| p.is_dir())
            && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
                &HSTRING::from(dir.as_os_str()),
                None,
            )
        {
            let _ = picker.SetDefaultFolder(&item);
            let _ = picker.SetFolder(&item);
        }
        if let Err(e) = picker.Show(Some(HWND(handle.hwnd.get() as _))) {
            if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                return Ok(None);
            }
            return Err(e.into());
        }
        let raw = picker.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let dir = PathBuf::from(std::ffi::OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0.cast()));
        dir
    };
    ensure!(
        base.is_absolute() && base.is_dir(),
        crate::language::msg(crate::language::Msg::FolderInvalidAppLocation)
    );
    Ok(Some(if existing { base } else { base.join(directory) }))
}
