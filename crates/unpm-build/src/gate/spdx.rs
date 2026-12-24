//! Strict SPDX license expression evaluator with legacy Cargo `/` support as `OR`.

use anyhow::{Result, bail};
use std::collections::BTreeSet;

/// Default permissive SPDX identifiers allowed by the UN release gate.
pub const DEFAULT_ALLOWED_LICENSES: &[&str] = &[
    "MIT",
    "MIT-0",
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Zlib",
    "0BSD",
    "CC0-1.0",
    "BSL-1.0",
    "Unicode-3.0",
    "Unicode-DFS-2016",
    "Unlicense",
    "BlueOak-1.0.0",
    "CDLA-Permissive-2.0",
];

/// Return the default allowed set.
pub fn default_allowed_set() -> BTreeSet<String> {
    DEFAULT_ALLOWED_LICENSES
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    LParen,
    RParen,
    And,
    Or,
    With,
    Ident(String),
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'+' | b':')
}

fn tokenize(expr: &str) -> Result<Vec<Token>> {
    let bytes = expr.as_bytes();
    let mut i = 0;
    let mut tokens = Vec::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        match b {
            b'(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            b')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            // Legacy Cargo expressions such as "MIT/Apache-2.0" mean OR.
            b'/' => {
                tokens.push(Token::Or);
                i += 1;
            }
            c if is_ident_char(c) => {
                let start = i;
                while i < bytes.len() && is_ident_char(bytes[i]) {
                    i += 1;
                }
                let word = &expr[start..i];
                if word == "AND" {
                    tokens.push(Token::And);
                } else if word == "OR" {
                    tokens.push(Token::Or);
                } else if word == "WITH" {
                    tokens.push(Token::With);
                } else if word.eq_ignore_ascii_case("and")
                    || word.eq_ignore_ascii_case("or")
                    || word.eq_ignore_ascii_case("with")
                {
                    bail!("lowercase SPDX operator {word:?} in {expr:?}");
                } else {
                    tokens.push(Token::Ident(word.to_owned()));
                }
            }
            _ => bail!("unexpected character {:?} in SPDX expression {expr:?}", expr[i..].chars().next()),
        }
    }
    Ok(tokens)
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    allowed: &'a BTreeSet<String>,
    raw: &'a str,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<&'a Token> {
        let t = self.tokens.get(self.pos);
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn parse_or(&mut self) -> Result<bool> {
        let mut left = self.parse_and()?;
        while matches!(self.peek(), Some(Token::Or)) {
            self.next();
            let right = self.parse_and()?;
            left = left || right;
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<bool> {
        let mut left = self.parse_primary()?;
        while matches!(self.peek(), Some(Token::And)) {
            self.next();
            let right = self.parse_primary()?;
            left = left && right;
        }
        Ok(left)
    }

    fn parse_primary(&mut self) -> Result<bool> {
        match self.next() {
            Some(Token::LParen) => {
                let val = self.parse_or()?;
                match self.next() {
                    Some(Token::RParen) => Ok(val),
                    _ => bail!("unmatched '(' in SPDX expression {:?}", self.raw),
                }
            }
            Some(Token::Ident(id)) => {
                if matches!(id.as_str(), "NONE" | "NOASSERTION") {
                    bail!("unspecified SPDX license {id:?} in {:?}", self.raw);
                }
                if matches!(self.peek(), Some(Token::With)) {
                    self.next();
                    let exc = match self.next() {
                        Some(Token::Ident(e)) => e,
                        _ => bail!("expected exception after WITH in SPDX expression {:?}", self.raw),
                    };
                    if matches!(exc.as_str(), "NONE" | "NOASSERTION") {
                        bail!("unspecified SPDX exception {exc:?} in {:?}", self.raw);
                    }
                    let combined = format!("{id} WITH {exc}");
                    Ok(self.allowed.contains(&combined))
                } else {
                    Ok(self.allowed.contains(id))
                }
            }
            Some(other) => bail!("unexpected token {other:?} in SPDX expression {:?}", self.raw),
            None => bail!("unexpected end of SPDX expression {:?}", self.raw),
        }
    }
}

/// Evaluate whether an SPDX license expression satisfies the allowed identifier set.
pub fn is_expression_allowed(expr: &str, allowed: &BTreeSet<String>) -> Result<bool> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        bail!("empty SPDX license expression");
    }
    let tokens = tokenize(trimmed)?;
    if tokens.is_empty() {
        bail!("empty SPDX license expression");
    }
    let mut parser = Parser {
        tokens: &tokens,
        pos: 0,
        allowed,
        raw: trimmed,
    };
    let ok = parser.parse_or()?;
    if parser.pos != tokens.len() {
        bail!("unexpected trailing token {:?} in SPDX expression {:?}", tokens[parser.pos], trimmed);
    }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_spdx_expressions() {
        let allowed = default_allowed_set();
        assert!(is_expression_allowed("MIT", &allowed).unwrap());
        assert!(is_expression_allowed("MIT OR GPL-3.0-only", &allowed).unwrap());
        assert!(!is_expression_allowed("MIT AND GPL-3.0-only", &allowed).unwrap());
        assert!(is_expression_allowed("MIT/Apache-2.0", &allowed).unwrap());
        assert!(is_expression_allowed("(Apache-2.0 OR MIT) AND BSD-3-Clause", &allowed).unwrap());
        assert!(!is_expression_allowed("(Apache-2.0 OR MIT) AND MPL-2.0", &allowed).unwrap());
        assert!(is_expression_allowed("Apache-2.0 WITH LLVM-exception", &allowed).unwrap());
        assert!(!is_expression_allowed("GPL-2.0-only WITH Classpath-exception-2.0", &allowed).unwrap());
        assert!(is_expression_allowed("Apache-2.0 WITH unknown-exc OR MIT", &allowed).unwrap());
        assert!(!is_expression_allowed("Apache-2.0 WITH unknown-exc", &allowed).unwrap());
    }

    #[test]
    fn rejects_invalid_spdx_expressions() {
        let allowed = default_allowed_set();
        assert!(is_expression_allowed("", &allowed).is_err());
        assert!(is_expression_allowed("   ", &allowed).is_err());
        assert!(is_expression_allowed("NOASSERTION", &allowed).is_err());
        assert!(is_expression_allowed("NONE", &allowed).is_err());
        assert!(is_expression_allowed("(MIT OR Apache-2.0", &allowed).is_err());
        assert!(is_expression_allowed("MIT OR", &allowed).is_err());
        assert!(is_expression_allowed("MIT or Apache-2.0", &allowed).is_err());
        assert!(is_expression_allowed("MIT Apache-2.0", &allowed).is_err());
        assert!(is_expression_allowed("Apache-2.0 WITH", &allowed).is_err());
        assert!(is_expression_allowed("MIT & Apache-2.0", &allowed).is_err());
    }
}
