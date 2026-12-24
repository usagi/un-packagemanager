//! Text, timestamp, and URL validation helpers shared across platforms.
pub const MAX_RELEASE_BODY: usize = 64 * 1024;

fn is_bidi_override(ch: char) -> bool {
    matches!(
        ch,
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{061c}' | '\u{200e}' | '\u{200f}'
    )
}

/// Sanitize untrusted release notes: normalize CRLF, cap at 64 KiB, and render
/// control or BiDi override characters as visible `⟦U+XXXX⟧` markers.
pub fn sanitize_release_body(raw: &str) -> Option<String> {
    if raw.trim().is_empty() {
        return None;
    }
    let mut out = String::with_capacity(raw.len().min(MAX_RELEASE_BODY));
    let mut truncated = false;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        let piece = if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            "\n".to_owned()
        } else if ch == '\n' || ch == '\t' {
            ch.to_string()
        } else if ch.is_control() || is_bidi_override(ch) {
            format!("⟦U+{:04X}⟧", ch as u32)
        } else {
            ch.to_string()
        };
        if out.len() + piece.len() > MAX_RELEASE_BODY {
            truncated = true;
            break;
        }
        out.push_str(&piece);
    }
    if truncated {
        out.push_str("\n…");
    }
    Some(out)
}

/// Trim an ISO-8601 timestamp string to `YYYY-MM-DD`.
pub fn trim_published_at(raw: Option<String>) -> Option<String> {
    let s = raw?;
    let t = s.trim();
    if t.len() >= 10
        && t.as_bytes()[4] == b'-'
        && t.as_bytes()[7] == b'-'
        && t[..4].bytes().all(|b| b.is_ascii_digit())
        && t[5..7].bytes().all(|b| b.is_ascii_digit())
        && t[8..10].bytes().all(|b| b.is_ascii_digit())
    {
        Some(t[..10].to_owned())
    } else {
        None
    }
}

/// Strict pure HTTPS URL validator with zero HTTP crate dependency.
pub fn https_url_ok(url: &str) -> bool {
    if url.is_empty()
        || url.trim() != url
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
        || url.contains('@')
        || url.contains('\\')
    {
        return false;
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return false;
    }
    let host = if let Some(after_bracket) = authority.strip_prefix('[') {
        let Some((ipv6, tail)) = after_bracket.split_once(']') else {
            return false;
        };
        if ipv6.is_empty() || !ipv6.bytes().all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.') {
            return false;
        }
        if !tail.is_empty() {
            let Some(port) = tail.strip_prefix(':') else {
                return false;
            };
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) || port.parse::<u16>().is_err() {
                return false;
            }
        }
        ipv6
    } else {
        let (h, port_opt) = match authority.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        };
        if let Some(port) = port_opt
            && (port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) || port.parse::<u16>().is_err())
        {
            return false;
        }
        h
    };
    !host.is_empty()
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_body_and_date() {
        assert_eq!(sanitize_release_body("   \r\n "), None);
        let b = sanitize_release_body("## Fix\r\n- item\t1\u{202e}evil\u{0007}").unwrap();
        assert_eq!(b, "## Fix\n- item\t1⟦U+202E⟧evil⟦U+0007⟧");
        let huge = "a".repeat(MAX_RELEASE_BODY + 100);
        let clipped = sanitize_release_body(&huge).unwrap();
        assert!(clipped.ends_with("\n…"));
        assert!(clipped.len() <= MAX_RELEASE_BODY + 8);
        assert_eq!(
            trim_published_at(Some("2026-12-25T01:02:03Z".into())),
            Some("2026-12-25".into())
        );
        assert_eq!(trim_published_at(Some("invalid".into())), None);
    }

    #[test]
    fn https_url_validation_strict() {
        assert!(https_url_ok("https://github.com/usagi/un-packagemanager/releases"));
        assert!(https_url_ok("https://github.com:443/usagi"));
        assert!(https_url_ok("https://[::1]:8443/test"));
        assert!(!https_url_ok("http://github.com/usagi/un-packagemanager"));
        assert!(!https_url_ok("file:///etc/passwd"));
        assert!(!https_url_ok("javascript:alert(1)"));
        assert!(!https_url_ok("https://"));
        assert!(!https_url_ok("https:///path"));
        assert!(!https_url_ok("https://userinfo@github.com/"));
        let with_creds = ["https://", "u", ":", "p", "@github.com/"].concat();
        assert!(!https_url_ok(&with_creds));
        assert!(!https_url_ok("https://github.com/\nfoo"));
        assert!(!https_url_ok("https://github.com/ bad"));
        assert!(!https_url_ok("https://github.com\\evil"));
        assert!(!https_url_ok("https://github.com:99999/"));
    }
}
