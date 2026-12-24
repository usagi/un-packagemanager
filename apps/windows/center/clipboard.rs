//! Transfer Unicode text only for explicit clipboard commands.
use anyhow::{Context, Result, ensure};
use windows_sys::Win32::System::{
    DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
    Memory::{GlobalLock, GlobalSize, GlobalUnlock},
};

fn decode(units: &[u16]) -> Result<String> {
    let n = units
        .iter()
        .position(|&u| u == 0)
        .context(crate::language::msg(
            crate::language::Msg::ClipboardTextTooLongOrMissingTerminator,
        ))?;
    let text = String::from_utf16(&units[..n]).context(crate::language::msg(
        crate::language::Msg::ClipboardCannotReadText,
    ))?;
    Ok(text)
}

pub fn read() -> Result<String> {
    const CF_UNICODETEXT: u32 = 13;
    // SAFETY: the clipboard remains open and its HGLOBAL locked throughout
    // decode. Bound the read by the allocation and the Windows path limit.
    unsafe {
        ensure!(
            OpenClipboard(std::ptr::null_mut()) != 0,
            crate::language::msg(crate::language::Msg::ClipboardClipboardBusy)
        );
        let result = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT);
            ensure!(
                !handle.is_null(),
                crate::language::msg(crate::language::Msg::ClipboardNoTextToPaste)
            );
            let count = (GlobalSize(handle) / 2).min(32768);
            let p = GlobalLock(handle).cast::<u16>();
            ensure!(
                !p.is_null(),
                crate::language::msg(crate::language::Msg::ClipboardCannotRetrieveText)
            );
            let result = decode(std::slice::from_raw_parts(p, count));
            GlobalUnlock(handle);
            result
        })();
        CloseClipboard();
        result
    }
}

pub fn write(owner: windows_sys::Win32::Foundation::HWND, text: &str) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{
            DataExchange::{EmptyClipboard, SetClipboardData},
            Memory::{GMEM_MOVEABLE, GlobalAlloc},
        },
    };
    let units: Vec<_> = text.encode_utf16().chain([0]).collect();
    // SAFETY: prepare a movable, terminated buffer before replacing the clipboard.
    // Windows owns the handle only after SetClipboardData succeeds.
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of_val(units.as_slice()));
        ensure!(
            !mem.is_null(),
            crate::language::msg(crate::language::Msg::ClipboardCannotAllocateClipboardMemory)
        );
        let dst = GlobalLock(mem).cast::<u16>();
        if dst.is_null() {
            GlobalFree(mem);
            anyhow::bail!(crate::language::msg(
                crate::language::Msg::ClipboardCannotAccessClipboardMemory
            ))
        }
        dst.copy_from_nonoverlapping(units.as_ptr(), units.len());
        GlobalUnlock(mem);
        let opened = OpenClipboard(owner) != 0;
        let sent = opened && EmptyClipboard() != 0 && !SetClipboardData(13, mem).is_null();
        if opened {
            CloseClipboard();
        }
        if !sent {
            GlobalFree(mem);
            anyhow::bail!(crate::language::msg(
                crate::language::Msg::ClipboardCannotWriteToClipboard
            ))
        }
    }
    Ok(())
}

#[test]
fn bounded_unicode() {
    let text = "配信スタジオ 🐇";
    assert_eq!(
        decode(&text.encode_utf16().chain([0, 1]).collect::<Vec<_>>()).unwrap(),
        text
    );
    assert!(decode(&[0xd800, 0]).is_err());
    assert!(decode(&[65]).is_err());
}
