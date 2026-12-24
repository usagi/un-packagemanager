//! Minimal pure-std forwarding shim for Windows `add-to-path`.
//! Reads `<exe_stem>.unpm-target` JSON (`{"schema":1,"root":"...","target":"..."}`),
//! verifies `target` is a regular file within `root`, and forwards args, stdio, and
//! full 32-bit exit code.
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, exit},
};

fn extract_field(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let pos = json.find(&needle)?;
    let rest = json[pos + needle.len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let mut hex = String::with_capacity(4);
                    for _ in 0..4 {
                        hex.push(chars.next()?);
                    }
                    let code = u16::from_str_radix(&hex, 16).ok()?;
                    if (0xD800..=0xDBFF).contains(&code) {
                        if chars.next()? != '\\' || chars.next()? != 'u' {
                            return None;
                        }
                        let mut low_hex = String::with_capacity(4);
                        for _ in 0..4 {
                            low_hex.push(chars.next()?);
                        }
                        let low = u16::from_str_radix(&low_hex, 16).ok()?;
                        if !(0xDC00..=0xDFFF).contains(&low) {
                            return None;
                        }
                        let scalar = 0x10000
                            + (((code - 0xD800) as u32) << 10)
                            + ((low - 0xDC00) as u32);
                        out.push(char::from_u32(scalar)?);
                    } else if (0xDC00..=0xDFFF).contains(&code) {
                        return None;
                    } else {
                        out.push(char::from_u32(code as u32)?);
                    }
                }
                _ => return None,
            },
            c if c.is_control() => return None,
            c => out.push(c),
        }
    }
    None
}

fn validate_target(root_raw: &str, target_raw: &str) -> Option<PathBuf> {
    let root = Path::new(root_raw);
    let target = Path::new(target_raw);
    if !root.is_absolute() || !target.is_absolute() {
        return None;
    }
    let root_canon = root.canonicalize().ok()?;
    let target_canon = target.canonicalize().ok()?;
    if !target_canon.starts_with(&root_canon) {
        return None;
    }
    let meta = fs::symlink_metadata(&target_canon).ok()?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return None;
    }
    Some(target_canon)
}

fn main() {
    let Ok(exe) = env::current_exe() else {
        eprintln!("unpm-shim: cannot locate executable");
        exit(127);
    };
    let Some(stem) = exe.file_stem().and_then(|s| s.to_str()) else {
        eprintln!("unpm-shim: invalid executable name");
        exit(127);
    };
    let cfg = exe.with_file_name(format!("{stem}.unpm-target"));
    let Ok(raw) = fs::read_to_string(&cfg) else {
        eprintln!("unpm-shim: missing target record {}", cfg.display());
        exit(127);
    };
    let (Some(root), Some(target)) = (extract_field(&raw, "root"), extract_field(&raw, "target"))
    else {
        eprintln!("unpm-shim: invalid target record {}", cfg.display());
        exit(127);
    };
    let Some(verified_target) = validate_target(&root, &target) else {
        eprintln!("unpm-shim: target outside managed root or invalid: {target}");
        exit(126);
    };
    let mut cmd = Command::new(&verified_target);
    cmd.args(env::args_os().skip(1));
    match cmd.status() {
        Ok(st) => exit(st.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("unpm-shim: failed to launch {target}: {e}");
            exit(126);
        }
    }
}
