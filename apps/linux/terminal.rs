//! Line-oriented frontend. Leave the controlling TTY in canonical mode for child tools.
use super::*;
use service::status::{self, Mode};
use std::io::{IsTerminal, stderr, stdin};

pub fn display_requested() -> bool {
    // Bound the initial handshake for stale SSH forwarding. These probes are optional.
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        let has = |key| env::var_os(key).is_some_and(|v| !v.is_empty());
        if has("WAYLAND_SOCKET") {
            return true;
        }
        let usable = |probe: &str| {
            use std::process::{Command, Stdio};
            let timeout = "/usr/bin/timeout";
            if !Path::new(probe).is_file() || !Path::new(timeout).is_file() {
                return true;
            }
            Command::new(timeout)
                .args(["-k", "1", "2", probe])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        (has("WAYLAND_DISPLAY") && usable("/usr/bin/wayland-info"))
            || (has("DISPLAY") && usable("/usr/bin/xdpyinfo"))
    })
}
pub fn require() -> Result<()> {
    ensure!(
        stdin().is_terminal() && stderr().is_terminal(),
        "Interactive terminal required / 端末が必要です (ssh -t)"
    );
    Ok(())
}
fn text(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c != '\n'
                && (c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
            {
                '�'
            } else {
                c
            }
        })
        .collect()
}
fn prompt(s: &str) -> Result<Option<String>> {
    require()?;
    eprint!("{s} > ");
    stderr().flush()?;
    let mut input = String::new();
    if stdin().read_line(&mut input)? == 0 {
        return Ok(None);
    }
    let value = input.trim_end_matches(['\r', '\n']);
    ensure!(
        value.len() <= 4096 && !value.chars().any(char::is_control),
        "invalid terminal input"
    );
    Ok(Some(value.to_owned()))
}
pub fn message(s: &str) {
    eprintln!("{}", text(s))
}
pub fn confirm(s: &str) -> Result<bool> {
    message(s);
    Ok(prompt(tr("確認 [yes/N]", "Confirm [yes/N]"))?.as_deref() == Some("yes"))
}
pub fn menu(s: &str, items: &[(&str, &str)]) -> Result<Option<String>> {
    message(s);
    for (i, (_, label)) in items.iter().enumerate() {
        eprintln!("  {}. {}", i + 1, text(label));
    }
    loop {
        let Some(input) = prompt(tr("選択 [q: 戻る]", "Select [q: back]"))? else {
            return Ok(None);
        };
        let key = input.trim();
        if key == "q" || key.is_empty() {
            return Ok(None);
        }
        if let Some((key, _)) = items.iter().find(|(k, _)| *k == key).or_else(|| {
            key.parse::<usize>()
                .ok()?
                .checked_sub(1)
                .and_then(|i| items.get(i))
        }) {
            return Ok(Some(key.to_string()));
        }
        message(tr("番号を入力してください", "Invalid selection"));
    }
}
pub fn pick() -> Result<Option<String>> {
    let mut dir = env::current_dir()?;
    loop {
        message(&format!(
            "{}   {}",
            tr("試用ファイル", "Local packages"),
            dir.display()
        ));
        let mut files = Vec::new();
        for entry in fs::read_dir(&dir)?.flatten() {
            let p = entry.path();
            if p.extension().is_some_and(|s| s == "unpm")
                && entry.file_type().is_ok_and(|m| m.is_file())
                && p.to_str().is_some_and(|s| !s.chars().any(char::is_control))
            {
                files.push(p);
            }
        }
        files.sort();
        for (i, p) in files.iter().enumerate() {
            message(&format!(
                "  {}. {}",
                i + 1,
                p.file_name().unwrap().to_string_lossy()
            ));
        }
        let Some(line) = prompt(tr(
            "パス・フォルダー・番号 [q: 取消]",
            "Path, folder or number [q: cancel]",
        ))?
        else {
            return Ok(None);
        };
        if line.is_empty() || line == "q" {
            return Ok(None);
        }
        let p = line
            .parse::<usize>()
            .ok()
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| files.get(i))
            .cloned()
            .unwrap_or_else(|| dir.join(line));
        if p.is_dir() && fs::read_dir(&p).is_ok() {
            dir = p.canonicalize()?;
            continue;
        }
        if p.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Ok(Some(p.to_str().context("UTF-8 path required")?.into()));
        }
        message(tr("ファイルを開けません", "Cannot open"));
    }
}
pub fn service(a: &[String]) -> Result<()> {
    require()?;
    loop {
        let view = status::read(a)?;
        let title = format!(
            "UNPM • UN-AgentLink  {}  {:?}  PID {}\n{}\n{}",
            view.version, view.mode, view.pid, a[1], a[2]
        );
        let mut items = vec![("status", "Refresh / 再確認")];
        match view.mode {
            Mode::Stopped => items.push(("start", "Start / 起動")),
            Mode::Recovery => items.push(("recover", "Recover and start / 復旧して起動")),
            _ if view.clear => {
                items.push(("stop", "Stop / 停止"));
                if view.mode == Mode::Draining {
                    items.push(("resume", "Resume intake / 受付再開"));
                }
            }
            _ => eprintln!("Check pending work / 未処理の依頼を確認してください"),
        }
        if !view.choices.is_empty()
            && (view.mode == Mode::Stopped || (view.mode != Mode::Recovery && view.clear))
        {
            items.push(("update", "Switch version / 版を変更"));
        }
        let Some(cmd) = menu(&title, &items)? else {
            return Ok(());
        };
        if cmd == "status" {
            continue;
        }
        let mut selected = None;
        let mut summary = format!("{title}\n{cmd}");
        if cmd == "update" {
            let versions = view
                .choices
                .iter()
                .map(|(v, _)| v.to_string())
                .collect::<Vec<_>>();
            let choices = versions
                .iter()
                .map(|v| (v.as_str(), "Version / 版"))
                .collect::<Vec<_>>();
            let Some(v) = menu("Version / 切替先", &choices)? else {
                continue;
            };
            selected = view.choices.iter().find(|item| item.0.to_string() == v);
            summary.push_str(&format!(" → {v}"));
        }
        if !confirm(&summary)? {
            continue;
        }
        let action = if cmd == "update" && view.mode == Mode::Stopped {
            "switch-stopped".into()
        } else {
            format!("agent-{cmd}")
        };
        if let Err(e) = status::apply(a, &view, &action, selected) {
            message(&format!("{e:#}"));
        }
    }
}
#[test]
fn strip_control() {
    assert_eq!(text("a\x1b[2J\n\u{202e}"), "a�[2J\n�");
}

fn tr<'a>(ja: &'a str, en: &'a str) -> &'a str {
    if crate::language::japanese() { ja } else { en }
}
