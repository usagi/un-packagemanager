//! Cross-platform update notification popup hosted on `unuit-shell 3.1.0`.
#![forbid(unsafe_code)]

use crate::language::{self, Msg};
use anyhow::{Context, Result};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use unuit_shell::{self as native, ClipboardError, Event, Options, Response, Wake, WindowPlacement};
use unuit_ui::{
    Action, Choice, Clipboard, Control, Failure, Form, ListSize, Outcome, PanelStyle,
    SystemClipboard,
    software::Fonts,
    standard::{Colors, Style},
};
use winit::keyboard::{Key as WKey, NamedKey};

#[derive(Clone, Debug)]
pub struct NotifySpec {
    pub product_id: String,
    pub product_name: String,
    pub repo: Option<String>,
    pub installed_version: String,
    pub target_version: String,
    pub prerelease: bool,
    pub megabytes: f64,
    pub published_at: Option<String>,
    pub notes_body: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct NotifyHostConfig {
    pub hide_on_blur: bool,
    pub width: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyDecision {
    ReviewUpdate,
    Later,
}

#[derive(Clone, Copy, Debug)]
pub struct NotifyOutcome {
    pub decision: NotifyDecision,
    #[allow(dead_code)]
    pub frames: u64,
    #[allow(dead_code)]
    pub placement: Option<WindowPlacement>,
}

fn is_bidi_separator(ch: char) -> bool {
    matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn is_hidden_format(ch: char) -> bool {
    matches!(
        ch,
        '\u{00ad}'
            | '\u{061c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2060}'
            | '\u{feff}'
            | '\u{e0000}'..='\u{e007f}'
    )
}

/// Strip control/bidi/hidden characters, collapse whitespace, and bound length.
pub fn sanitize_line(raw: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut pending_space = false;
    let mut count = 0usize;
    let mut truncated = false;
    for ch in raw.chars() {
        if is_hidden_format(ch) {
            continue;
        }
        if ch.is_control() || is_bidi_separator(ch) {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if ch.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            if count + 1 >= max_chars {
                truncated = true;
                break;
            }
            out.push(' ');
            count += 1;
            pending_space = false;
        }
        if count >= max_chars {
            truncated = true;
            break;
        }
        out.push(ch);
        count += 1;
    }
    if truncated {
        if out.chars().count() >= max_chars {
            out.pop();
        }
        out.push('…');
    }
    out
}

fn valid_repo_slug(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let ok = |s: &str| {
        !s.is_empty()
            && s.len() <= 100
            && s != "."
            && s != ".."
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    ok(owner) && ok(name)
}

/// The part of the release notes a reader needs: short sentences without markup.
pub fn changes(body: &str, japanese: bool, max: usize) -> Vec<String> {
    let mark = |line: &str| {
        let l = line.trim_start_matches('#').trim().to_lowercase();
        (line.starts_with('#')).then(|| {
            if l.contains("日本語") || l.contains("japanese") {
                Some(true)
            } else if l.contains("english") || l.contains("英語") {
                Some(false)
            } else {
                None
            }
        })
    };
    let lines: Vec<&str> = body.lines().map(str::trim).collect();
    let split = lines.iter().any(|l| mark(l) == Some(Some(japanese)));
    let mut here = !split;
    let mut bullets = vec![];
    let mut plain = vec![];
    let mut fenced = false;
    // Level of a section about files or checksums, which is left out.
    let mut aside = None;
    for line in lines {
        if line.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if let Some(language) = mark(line) {
            let level = line.bytes().take_while(|b| *b == b'#').count();
            if aside.is_none_or(|l| level <= l) {
                aside = about_files(line).then_some(level);
            }
            if split && let Some(l) = language {
                here = l == japanese;
            }
            continue;
        }
        if !here || fenced || aside.is_some() || line.is_empty() || line.bytes().all(|b| b == b'-') || line.starts_with(['|', '>', '<']) {
            continue;
        }
        let item = line.strip_prefix("- ").or_else(|| line.strip_prefix("* "));
        let text = readable(item.map_or(line, lead));
        if text.is_empty() {
            continue;
        }
        if item.is_some() { &mut bullets } else { &mut plain }.push(text);
    }
    let mut out = if bullets.is_empty() { plain } else { bullets };
    out.truncate(max);
    out
}
fn about_files(heading: &str) -> bool {
    let t = heading.trim_start_matches('#').trim().to_lowercase();
    ["配布物", "配布ファイル", "ダウンロード", "検証", "ライセンス"].iter().any(|w| t.starts_with(w))
        || ["download", "asset", "file", "artifact", "verif", "checksum", "license"].iter().any(|w| t.starts_with(w))
}
/// "**Summary**: long explanation" is told by its summary. The full text keeps the rest.
fn lead(item: &str) -> &str {
    let Some((head, rest)) = item.strip_prefix("**").and_then(|t| t.split_once("**")) else { return item };
    let rest = rest.trim_start();
    if rest.is_empty() || head.ends_with([':', '：']) || rest.starts_with([':', '：', '—', '–']) {
        head.trim_end_matches([':', '：'])
    } else {
        item
    }
}
/// One line without Markdown marks.
pub fn readable(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find('[') {
        out.push_str(&rest[..i]);
        let link = &rest[i..];
        let Some((label, tail)) = link[1..].split_once("](").and_then(|(l, t)| Some((l, t.split_once(')')?.1))) else {
            out.push('[');
            rest = &link[1..];
            continue;
        };
        out.push_str(label);
        rest = tail;
    }
    out.push_str(rest);
    out.replace("**", "").replace(['`', '\u{fe0f}'], "").split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn build_summary_rows(spec: &NotifySpec) -> Vec<String> {
    let name = sanitize_line(&spec.product_name, 80);
    let name = if name.is_empty() { sanitize_line(&spec.product_id, 64) } else { name };
    let size = if spec.megabytes.is_finite() { spec.megabytes.max(0.) } else { 0. };
    let mut versions = format!(
        "{} → {}   {size:.1} MB",
        sanitize_line(&spec.installed_version, 40),
        sanitize_line(&spec.target_version, 40)
    );
    let date = sanitize_line(spec.published_at.as_deref().unwrap_or_default(), 32);
    if !date.is_empty() {
        versions.push_str("   ");
        versions.push_str(&date);
    }
    if spec.prerelease {
        versions.push_str("   ");
        versions.push_str(language::msg(Msg::PagePreview));
    }
    let mut rows = vec![language::format(Msg::PageNotifyTitle, &[("name", &name)]), versions];
    let body = spec.notes_body.as_deref().unwrap_or_default();
    let list = changes(body, language::japanese(), 3);
    rows.extend(list.iter().map(|t| format!("・{}", sanitize_line(t, 120))));
    rows
}

pub fn clipboard_summary(spec: &NotifySpec) -> String {
    let name = sanitize_line(&spec.product_name, 80);
    let installed = sanitize_line(&spec.installed_version, 40);
    let target = sanitize_line(&spec.target_version, 40);
    let ch = if spec.prerelease {
        language::msg(Msg::ViewPreRelease)
    } else {
        language::msg(Msg::ViewStable)
    };
    let mut text = format!(
        "{} ({installed} -> {target}, {ch})",
        if name.is_empty() {
            sanitize_line(&spec.product_id, 64)
        } else {
            name
        }
    );
    if let Some(repo) = spec.repo.as_deref().filter(|r| valid_repo_slug(r)) {
        text.push_str(&format!("\nhttps://github.com/{repo}/releases"));
    }
    text
}

pub fn format_clipboard_error(_err: &ClipboardError) -> String {
    language::msg(Msg::ViewNotifyClipboardFailed).to_owned()
}

fn build_notify_form(spec: &NotifySpec) -> Result<Form<u32>> {
    const ID_SUMMARY: u32 = 1;
    const ID_REVIEW: u32 = 2;
    const ID_COPY: u32 = 3;
    const ID_LATER: u32 = 4;

    let rows = build_summary_rows(spec);
    let items = rows
        .into_iter()
        .enumerate()
        .map(|(i, line)| Choice::new(100 + i as u32, line).disabled());
    let [copy_btn, later_btn] = Control::compound(
        Action::new(ID_COPY, language::msg(Msg::ViewNotifyCopySummary)).height(34.),
        Action::new(ID_LATER, language::msg(Msg::ViewNotifyLater)).height(34.),
    );
    let mut form = Form::new([
        Control::variable_list(
            ID_SUMMARY,
            items,
            None,
            ListSize::new(220., 34., 180.).map_err(|e| anyhow::anyhow!("{e:?}"))?,
        )
        .map_err(|e| anyhow::anyhow!("{e:?}"))?
        .middle_ellipsis(),
        Action::new(ID_REVIEW, language::msg(Msg::PageNotifyOpen))
            .primary()
            .height(40.)
            .build(),
        copy_btn,
        later_btn,
    ])
    .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    form.focus_on(ID_REVIEW);
    Ok(form)
}

pub fn run_notify_popup(
    spec: &NotifySpec,
    cfg: NotifyHostConfig,
    fonts: &mut Fonts,
    window_attrs: winit::window::WindowAttributes,
    copy_override: Option<Box<dyn Fn(&str) -> std::result::Result<(), ()>>>,
    on_presented: impl FnOnce(),
) -> Result<NotifyOutcome> {
    const ID_REVIEW: u32 = 2;
    const ID_COPY: u32 = 3;
    const ID_LATER: u32 = 4;

    let mut form = build_notify_form(spec)?;
    let summary_clip = clipboard_summary(spec);
    let wake_slot: Arc<Mutex<Option<Wake>>> = Arc::new(Mutex::new(None));
    let dismiss_on_hide = Arc::new(AtomicBool::new(false));
    let wake_for_vis = wake_slot.clone();
    let dismiss_for_vis = dismiss_on_hide.clone();

    let mut options = Options::new("UNPackageManager", cfg.width.clamp(380, 640))
        .hide_on_blur(cfg.hide_on_blur)
        .on_visibility_changed(move |visible| {
            if cfg.hide_on_blur && !visible {
                dismiss_for_vis.store(true, Ordering::Release);
                if let Some(w) = wake_for_vis
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                {
                    w.wake();
                }
            }
        });
    #[cfg(windows)]
    let window_attrs = {
        use winit::platform::windows::WindowAttributesExtWindows;
        window_attrs.with_drag_and_drop(false)
    };
    options.attributes = window_attrs.with_title("UNPackageManager");
    options.background = 0x100f20;
    options.margin = 20;
    options.style = PanelStyle {
        field: Style {
            colors: Colors {
                fill: 0x19172e,
                border: 0x63587e,
                text: 0xfff6e7,
                muted: 0xd4cfe7,
                focus: 0xcbb7ff,
                selection: 0x392d59,
                error: 0xf27d9b,
                alert: 0x422432,
            },
            radius: 9.,
            ..Style::default()
        },
        primary: 0xffd277,
        on_primary: 0x100f20,
        hot: None,
        pressed: None,
    };

    let mut clip = SystemClipboard::default();
    let finished = native::run(options, &mut form, fonts, |form, event| {
        if dismiss_on_hide.load(Ordering::Acquire) {
            return Response::Exit(NotifyDecision::Later);
        }
        match event {
            Event::Ready(wake) => {
                *wake_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(wake.clone());
                Response::Keep
            }
            Event::Input(Outcome::Activate(ID_REVIEW)) => {
                Response::Exit(NotifyDecision::ReviewUpdate)
            }
            Event::Input(Outcome::Activate(ID_LATER)) | Event::CloseRequested => {
                Response::Exit(NotifyDecision::Later)
            }
            Event::Shortcut(key, _) if key.logical_key == WKey::Named(NamedKey::Escape) => {
                Response::Exit(NotifyDecision::Later)
            }
            Event::Input(Outcome::Activate(ID_COPY)) => {
                let label = if let Some(copy_fn) = copy_override.as_ref() {
                    match copy_fn(&summary_clip) {
                        Ok(()) => language::msg(Msg::ViewNotifySummaryCopied).to_owned(),
                        Err(()) => language::msg(Msg::ViewNotifyClipboardFailed).to_owned(),
                    }
                } else {
                    match clip.write(&summary_clip) {
                        Ok(()) => language::msg(Msg::ViewNotifySummaryCopied).to_owned(),
                        Err(err) => format_clipboard_error(&err),
                    }
                };
                form.set_action_label(ID_COPY, label);
                Response::Redraw
            }
            Event::Rejected(Failure::Clipboard(err)) => {
                form.set_action_label(ID_COPY, format_clipboard_error(&err));
                Response::Redraw
            }
            _ => Response::Keep,
        }
    })
    .map_err(|e| anyhow::anyhow!("{e}"))
    .context("notification popup failed")?;

    if finished.frames > 0 {
        on_presented();
    }
    fonts.shrink_scratch();
    Ok(NotifyOutcome {
        decision: finished.value.unwrap_or(NotifyDecision::Later),
        frames: finished.frames,
        placement: finished.placement,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_spec() -> NotifySpec {
        NotifySpec {
            product_id: "unvet".into(),
            product_name: "U.N. Virtual Eye Tracker\u{202e}evil\u{0007}".into(),
            repo: Some("usagi/un-virtual-eye-tracker".into()),
            installed_version: "2.1.0".into(),
            target_version: "2.2.0".into(),
            prerelease: false,
            megabytes: 19.8,
            published_at: Some("2026-12-24".into()),
            notes_body: Some(
                "## Release\n\n- Line 1 ✨\n- Line 2 🛡️\n- Line 3\n- Line 4\n- Line 5".into(),
            ),
        }
    }

    #[test]
    fn notes_become_short_readable_lines() {
        let body = "# App 2.0\n\nIntro text.\n\n## What's changed\n### 日本語\n- **着替え**を追加（[説明](https://a.b/c)）\n- `F8` で切り替え\n### English\n- Added **outfits** ([guide](https://a.b/c))\n\n## Files\n| a | b |\n";
        assert_eq!(changes(body, true, 4), ["着替えを追加（説明）", "F8 で切り替え"]);
        assert_eq!(changes(body, false, 4), ["Added outfits (guide)"]);
        assert_eq!(changes("Fixed a crash.\n\n```\ncode\n```\nThanks!", true, 1), ["Fixed a crash."]);
        assert_eq!(changes("- [broken\n- ok", false, 9), ["[broken", "ok"]);
        assert!(changes("", true, 4).is_empty());
        // The shape of a published release: a summary in bold, then files and checks.
        let real = "## 日本語\n前置き。\n### 主な変更点\n- **更新の輪を解消**: 長い説明。\n- **設定を守る（`a <= 30`）**：長い説明。\n### 配布物\n- `x.zip` — Windows\n#### 一覧\n- y\n### 検証\n- z\n### 補足\n- **注意:** 本文\n---\n## English\n### Changes\n- **Fixed a loop**: details\n### Verification\n- sums\n";
        assert_eq!(changes(real, true, 9), ["更新の輪を解消", "設定を守る（a <= 30）", "注意"]);
        assert_eq!(changes(real, false, 9), ["Fixed a loop"]);
    }

    #[test]
    fn sanitize_strips_control_and_bidi_and_truncates() {
        let s = sanitize_line("ab\u{202e}cd\u{0007}   ef\u{2066}gh", 20);
        assert!(!s.contains('\u{202e}'));
        assert!(!s.contains('\u{0007}'));
        assert!(!s.contains('\u{2066}'));
        assert_eq!(s, "ab cd ef gh");
        let hidden = sanitize_line("a\u{00ad}b\u{2060}c\u{200b}d\u{200d}e\u{feff}f\u{061c}g\u{e0001}h", 20);
        assert_eq!(hidden, "abcdefgh");
        let capped = sanitize_line("0123456789abcdef", 6);
        assert_eq!(capped.chars().count(), 6);
        assert!(capped.ends_with('…'));
    }

    #[test]
    fn summary_rows_and_clipboard_text_are_bounded_and_safe() {
        let spec = sample_spec();
        let rows = build_summary_rows(&spec);
        assert!(rows.len() <= 6);
        assert!(!rows[0].contains('\u{202e}'));
        assert!(!rows[0].contains('\u{0007}'));
        assert!(rows[1].contains("2.1.0"));
        assert!(rows[1].contains("2.2.0"));
        let clip = clipboard_summary(&spec);
        assert!(clip.contains("https://github.com/usagi/un-virtual-eye-tracker/releases"));
        let mut bad_repo = spec.clone();
        bad_repo.repo = Some("https://evil.example/a/b".into());
        assert!(!clipboard_summary(&bad_repo).contains("evil.example"));
    }

    #[test]
    fn notify_form_builds_and_focuses_primary_review_action() {
        let form = build_notify_form(&sample_spec()).expect("form builds");
        assert!(form.enabled(2));
        assert!(form.enabled(3));
        assert!(form.enabled(4));
        assert_eq!(form.focus(), Some(2));
    }

    #[test]
    fn clipboard_error_formatting_is_localized_and_opaque() {
        let msg = language::msg(Msg::ViewNotifyClipboardFailed);
        assert!(!msg.is_empty());
        assert!(!msg.contains("%{error}"));
    }
}
