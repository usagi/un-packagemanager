//! Minimal console-subsystem forwarding shim for UNPM `add-to-path`.
//! Reads `<exe_stem>.unpm-target` JSON (`{"schema":1,"target":"..."}`) next to
//! this binary and transparently forwards arguments, stdio, and exit code.
use std::{env, fs, process::{Command, ExitCode}};

fn extract_target(json: &str) -> Option<String> {
    if !json.contains("\"schema\"") || !json.contains(":1") && !json.contains(": 1") {
        return None;
    }
    let key = "\"target\"";
    let start = json.find(key)? + key.len();
    let rest = json[start..].trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return (!out.is_empty()).then_some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    let code = u32::from_str_radix(&hex, 16).ok()?;
                    out.push(char::from_u32(code)?);
                }
                _ => return None,
            },
            c => out.push(c),
        }
    }
    None
}

fn main() -> ExitCode {
    let Ok(exe) = env::current_exe() else {
        eprintln!("unpm-shim: cannot resolve current executable");
        return ExitCode::from(127);
    };
    let Some(stem) = exe.file_stem().and_then(|s| s.to_str()) else {
        eprintln!("unpm-shim: invalid shim filename");
        return ExitCode::from(127);
    };
    let cfg = exe.with_file_name(format!("{stem}.unpm-target"));
    let Ok(raw) = fs::read_to_string(&cfg) else {
        eprintln!("unpm-shim: missing target record {}", cfg.display());
        return ExitCode::from(127);
    };
    let Some(target) = extract_target(&raw) else {
        eprintln!("unpm-shim: invalid target record {}", cfg.display());
        return ExitCode::from(127);
    };
    let mut cmd = Command::new(&target);
    cmd.args(env::args_os().skip(1));
    match cmd.status() {
        Ok(st) => ExitCode::from(st.code().unwrap_or(1).clamp(0, 255) as u8),
        Err(e) => {
            eprintln!("unpm-shim: failed to launch {target}: {e}");
            ExitCode::from(126)
        }
    }
}
