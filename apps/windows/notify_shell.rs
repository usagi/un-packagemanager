//! What a notification says: the new version of one app and its changes in short lines.
#![forbid(unsafe_code)]

#[derive(Clone, Debug)]
pub struct NotifySpec {
    pub product_id: String,
    pub product_name: String,
    pub installed_version: String,
    pub target_version: String,
    pub prerelease: bool,
    pub megabytes: f64,
    pub published_at: Option<String>,
    pub notes_body: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyDecision {
    ReviewUpdate,
    Later,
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
