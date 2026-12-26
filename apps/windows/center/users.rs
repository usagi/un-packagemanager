//! Which other apps are using programs of a placement.
use super::origin;
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS},
    Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
    System::RestartManager::*,
};

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

/// Processes that run or have loaded one of `files`.
fn holders(files: &[PathBuf]) -> Vec<u32> {
    let mut found = vec![];
    let mut rest = vec![];
    for file in files {
        let before = found.len();
        let real = file.canonicalize().ok();
        let name = file_name(file);
        origin::each_process(|p| {
            let len = p.szExeFile.iter().position(|c| *c == 0).unwrap_or(p.szExeFile.len());
            if String::from_utf16_lossy(&p.szExeFile[..len]).eq_ignore_ascii_case(&name)
                && origin::examine(p.th32ProcessID).is_some_and(|(exe, _)| exe.canonicalize().ok() == real)
            {
                found.push(p.th32ProcessID);
            }
            false
        });
        if found.len() == before {
            rest.push(file.clone());
        }
    }
    found.extend(loaders(rest));
    found
}
/// Processes that have loaded one of `files`, for libraries. Windows takes about a second for this,
/// so programs are looked up by their path instead.
fn loaders(files: Vec<PathBuf>) -> Vec<u32> {
    static LAST: Mutex<Option<(Instant, Vec<PathBuf>, Vec<u32>)>> = Mutex::new(None);
    if files.is_empty() {
        return vec![];
    }
    let Ok(mut last) = LAST.lock() else { return vec![] };
    if let Some((at, of, found)) = &*last
        && *of == files
        && at.elapsed() < Duration::from_secs(5)
    {
        return found.clone();
    }
    let found = ask_windows(&files);
    *last = Some((Instant::now(), files, found.clone()));
    found
}
/// Nothing is stopped or restarted.
fn ask_windows(files: &[PathBuf]) -> Vec<u32> {
    struct Session(u32);
    impl Drop for Session {
        fn drop(&mut self) {
            unsafe { RmEndSession(self.0) };
        }
    }
    // The canonical form with `\\?\` is not understood here.
    let paths: Vec<_> = files
        .iter()
        .map(|p| wide(p.to_string_lossy().strip_prefix(r"\\?\").map_or(p.as_os_str().to_owned(), |s| s.to_owned().into())))
        .collect();
    let names: Vec<_> = paths.iter().map(|p| p.as_ptr()).collect();
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    let mut id = 0;
    // SAFETY: every buffer is live, and its length is the one passed along with it.
    unsafe {
        if RmStartSession(&mut id, 0, key.as_mut_ptr()) != ERROR_SUCCESS {
            return vec![];
        }
        let session = Session(id);

        if RmRegisterResources(session.0, names.len() as u32, names.as_ptr(), 0, std::ptr::null(), 0, std::ptr::null()) != ERROR_SUCCESS {
            return vec![];
        }
        let mut list: Vec<RM_PROCESS_INFO> = vec![];
        // The number may grow between two calls.
        for _ in 0..4 {
            let (mut needed, mut count, mut reasons) = (0, list.len() as u32, 0);
            let into = if list.is_empty() { std::ptr::null_mut() } else { list.as_mut_ptr() };
            match RmGetList(session.0, &mut needed, &mut count, into, &mut reasons) {
                ERROR_SUCCESS => return list[..count as usize].iter().map(|p| p.Process.dwProcessId).collect(),
                ERROR_MORE_DATA => list = vec![std::mem::zeroed(); needed as usize + 4],
                _ => return vec![],
            }
        }
        vec![]
    }
}

/// A program that starts others on behalf of someone else, so it says little by itself.
const RELAYS: [&str; 18] = [
    "bash.exe", "bun.exe", "cmd.exe", "conhost.exe", "deno.exe", "git-bash.exe", "mintty.exe", "node.exe", "openconsole.exe",
    "powershell.exe", "pwsh.exe", "py.exe", "python.exe", "pythonw.exe", "sh.exe", "uv.exe", "windowsterminal.exe", "wscript.exe",
];
/// Windows itself. What it starts was started by the user or by nobody.
const SYSTEM: [&str; 11] = [
    "explorer.exe", "runtimebroker.exe", "services.exe", "sihost.exe", "smss.exe", "svchost.exe", "taskhostw.exe", "userinit.exe",
    "wininit.exe", "winlogon.exe", "wmiprvse.exe",
];

struct Link {
    exe: PathBuf,
    /// The user can see and close it.
    window: bool,
}
fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase()
}

/// The app the user would close, out of the programs that led to one of a placement.
/// `chain` starts with the nearest and holds only programs from elsewhere.
fn pick(chain: &[Link]) -> Option<&Path> {
    let chain = &chain[..chain.iter().position(|l| SYSTEM.contains(&file_name(&l.exe).as_str())).unwrap_or(chain.len())];
    let telling = || chain.iter().filter(|l| !RELAYS.contains(&file_name(&l.exe).as_str()));
    let link = telling().find(|l| l.window).or_else(|| telling().last()).or_else(|| chain.iter().find(|l| l.window)).or_else(|| chain.last());
    link.map(|l| l.exe.as_path())
}

/// The names of the other apps that use `files` of the placement at `root`, each once.
pub fn of(root: &Path, files: &[PathBuf]) -> Vec<String> {
    let held = holders(files);
    if held.is_empty() {
        return vec![];
    }
    let mut parents = BTreeMap::new();
    origin::each_process(|p| {
        parents.insert(p.th32ProcessID, p.th32ParentProcessID);
        false
    });
    let root = root.canonicalize().unwrap_or_else(|_| root.to_owned());
    let mut names = std::collections::BTreeSet::new();
    for mut pid in held.into_iter().filter(|p| *p != std::process::id()) {
        let mut chain = vec![];
        let mut born = u64::MAX;
        // Bounded, because process ids are used again and could form a ring.
        for _ in 0..32 {
            let Some((exe, start)) = origin::examine(pid) else { break };
            // A process that started later than its child only has the id of the real parent.
            if start > born {
                break;
            }
            born = start;
            if !exe.canonicalize().is_ok_and(|e| e.starts_with(&root)) {
                chain.push(Link { exe, window: origin::has_window(pid) });
            }
            match parents.get(&pid) {
                Some(parent) if *parent != 0 => pid = *parent,
                _ => break,
            }
        }
        names.extend(pick(&chain).map(name));
    }
    names.into_iter().collect()
}

/// What the program calls itself, or its file name.
fn name(exe: &Path) -> String {
    let stem = || exe.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let said = description(exe).unwrap_or_default();
    // It comes from someone else's file.
    let said: String = said.chars().filter(|c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect();
    let said = said.trim();
    if said.is_empty() || said.chars().count() > 40 { stem() } else { said.to_owned() }
}
fn description(exe: &Path) -> Option<String> {
    let path = wide(exe);
    // SAFETY: `data` outlives every pointer into it, and lengths are the ones Windows reports.
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let ask = |key: &str| {
            let (mut at, mut len) = (std::ptr::null_mut(), 0);
            let key = wide(key);
            (VerQueryValueW(data.as_ptr().cast(), key.as_ptr(), &mut at, &mut len) != 0 && !at.is_null() && len > 0).then_some((at, len as usize))
        };
        let (at, len) = ask(r"\VarFileInfo\Translation")?;
        if len < 4 {
            return None;
        }
        let [language, page] = std::ptr::read_unaligned(at.cast::<[u16; 2]>());
        let (at, len) = ask(&format!(r"\StringFileInfo\{language:04x}{page:04x}\FileDescription"))?;
        let text = std::slice::from_raw_parts(at.cast::<u16>(), len);
        Some(String::from_utf16_lossy(text.split(|c| *c == 0).next()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_the_user_can_close_is_named() {
        let of = |chain: &[(&str, bool)]| {
            let links: Vec<_> = chain.iter().map(|(n, window)| Link { exe: Path::new(r"C:\x").join(n), window: *window }).collect();
            pick(&links).map(file_name)
        };
        // Seen on a real PC: AI apps start the program through a helper of their own.
        assert_eq!(of(&[("claude.exe", false), ("Claude.exe", true), ("explorer.exe", true)]).unwrap(), "claude.exe");
        assert_eq!(of(&[("codex.exe", false), ("ChatGPT.exe", false), ("ChatGPT.exe", true), ("explorer.exe", true)]).unwrap(), "chatgpt.exe");
        assert_eq!(of(&[("language_server.exe", false), ("Antigravity.exe", true), ("explorer.exe", true)]).unwrap(), "antigravity.exe");
        // In a terminal the program is the app, not the terminal around it.
        assert_eq!(of(&[("codex.exe", false), ("node.exe", false), ("pwsh.exe", false), ("WindowsTerminal.exe", true), ("explorer.exe", true)]).unwrap(), "codex.exe");
        assert_eq!(of(&[("node.exe", false), ("cmd.exe", false), ("WindowsTerminal.exe", true)]).unwrap(), "windowsterminal.exe");
        // A game, not the shop it was started from.
        assert_eq!(of(&[("game.exe", true), ("shop.exe", true), ("explorer.exe", true)]).unwrap(), "game.exe");
        assert_eq!(of(&[("WmiPrvSE.exe", false), ("svchost.exe", false)]), None);
        assert_eq!(of(&[]), None);
    }

    #[test]
    fn a_program_used_by_this_test_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let exe = root.join("part.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        assert!(of(&root, std::slice::from_ref(&exe)).is_empty());
        let mut child = origin::start_role(&exe, "old");
        assert_eq!(ask_windows(std::slice::from_ref(&exe)), [child.id()]);
        let found = holders(std::slice::from_ref(&exe));
        let id = child.id();
        let names = of(&root, std::slice::from_ref(&exe));
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(found, [id]);
        assert!(ask_windows(std::slice::from_ref(&exe)).is_empty(), "it has ended");
        assert!(!names.is_empty(), "started by something outside the folder");
    }
}
