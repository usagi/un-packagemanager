//! Standalone CLI for the UN-common release safety gate (`unpm-build` `gate` feature).

use serde::Serialize;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use unpm_build::gate::{
    GATE_SCHEMA, GateConfig, InitProfile, NoticeMode, RunOptions, date::Date, evaluate_audit,
    evaluate_gate, evaluate_notices, init_template, load_config, write_file_atomic,
};

const USAGE: &str = "\
unpm-gate — UN release safety gate (vulnerability audit + SPDX policy + notice aggregation)

USAGE:
  unpm-gate run --config <path> [--write | --check | --dry-run] [--as-of YYYY-MM-DD]
                [--cargo-audit-json <path>] [--npm-audit-json <path>] [--report-json <path>]
  unpm-gate audit --config <path> [--as-of YYYY-MM-DD]
                  [--cargo-audit-json <path>] [--npm-audit-json <path>] [--report-json <path>]
  unpm-gate notices --config <path> [--write | --check | --dry-run] [--as-of YYYY-MM-DD]
                    [--report-json <path>]
  unpm-gate init --profile <web|rust|hybrid|unpm-win|unpm-linux> [--output <path>] [--force]
  unpm-gate --version | --help

Default notice mode is --check (read-only). Use --write to regenerate notice files or --dry-run to validate without touching outputs.
`run` evaluates both audit and notices without short-circuiting. `--report-json` is written on both pass and failure.
Exit codes: 0 pass, 1 gate failure, 2 usage error.
";

#[derive(Debug)]
enum CliError {
    Usage(String),
    Gate(anyhow::Error),
}

enum ParsedRun {
    Help,
    Args {
        config: PathBuf,
        opts: RunOptions,
        report_json: Option<PathBuf>,
    },
}

fn next_value(args: &mut impl Iterator<Item = OsString>, flag: &str) -> Result<OsString, CliError> {
    args.next()
        .ok_or_else(|| CliError::Usage(format!("missing value for {flag}")))
}

fn write_report_json<T: Serialize>(
    path: Option<&PathBuf>,
    value: &T,
) -> Result<(), CliError> {
    let Some(rp) = path else {
        return Ok(());
    };
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|e| CliError::Gate(e.into()))?;
    bytes.push(b'\n');
    write_file_atomic(rp, &bytes).map_err(CliError::Gate)
}

fn load_config_with_report(
    cfg_path: &PathBuf,
    report_json: Option<&PathBuf>,
) -> Result<(GateConfig, PathBuf), CliError> {
    match load_config(cfg_path) {
        Ok(ok) => Ok(ok),
        Err(err) => {
            let payload = serde_json::json!({
                "schema": GATE_SCHEMA,
                "passed": false,
                "errors": [format!("{err:#}")],
            });
            let _ = write_report_json(report_json, &payload);
            Err(CliError::Gate(err))
        }
    }
}

fn parse_run_args(
    args: impl Iterator<Item = OsString>,
    allow_mode: bool,
    allow_audit_json: bool,
) -> Result<ParsedRun, CliError> {
    let mut config: Option<PathBuf> = None;
    let mut report_json: Option<PathBuf> = None;
    let mut mode: Option<NoticeMode> = None;
    let mut opts = RunOptions {
        notice_mode: NoticeMode::Check,
        ..Default::default()
    };

    let mut it = args;
    while let Some(arg) = it.next() {
        let s = arg.to_string_lossy();
        match s.as_ref() {
            "--config" => config = Some(PathBuf::from(next_value(&mut it, "--config")?)),
            "--write" if allow_mode => {
                if mode.replace(NoticeMode::Write).is_some() {
                    return Err(CliError::Usage(
                        "specify at most one of --write, --check, or --dry-run".to_owned(),
                    ));
                }
            }
            "--check" if allow_mode => {
                if mode.replace(NoticeMode::Check).is_some() {
                    return Err(CliError::Usage(
                        "specify at most one of --write, --check, or --dry-run".to_owned(),
                    ));
                }
            }
            "--dry-run" if allow_mode => {
                if mode.replace(NoticeMode::DryRun).is_some() {
                    return Err(CliError::Usage(
                        "specify at most one of --write, --check, or --dry-run".to_owned(),
                    ));
                }
            }
            "--as-of" => {
                let raw = next_value(&mut it, "--as-of")?;
                let d = Date::parse(&raw.to_string_lossy())
                    .map_err(|e| CliError::Usage(format!("invalid --as-of: {e}")))?;
                opts.as_of = Some(d);
            }
            "--cargo-audit-json" if allow_audit_json => {
                opts.cargo_audit_json = Some(PathBuf::from(next_value(&mut it, "--cargo-audit-json")?));
            }
            "--npm-audit-json" if allow_audit_json => {
                opts.npm_audit_json = Some(PathBuf::from(next_value(&mut it, "--npm-audit-json")?));
            }
            "--report-json" => {
                report_json = Some(PathBuf::from(next_value(&mut it, "--report-json")?));
            }
            "--help" | "-h" => {
                print!("{USAGE}");
                return Ok(ParsedRun::Help);
            }
            other => return Err(CliError::Usage(format!("unknown flag: {other}"))),
        }
    }

    if let Some(m) = mode {
        opts.notice_mode = m;
    }
    let config = config.ok_or_else(|| CliError::Usage("missing required --config <path>".to_owned()))?;
    Ok(ParsedRun::Args {
        config,
        opts,
        report_json,
    })
}

fn dispatch_from(args: impl IntoIterator<Item = OsString>) -> Result<(), CliError> {
    let mut args = args.into_iter();
    let Some(sub) = args.next() else {
        return Err(CliError::Usage(USAGE.to_owned()));
    };
    match sub.to_string_lossy().as_ref() {
        "--help" | "-h" => {
            print!("{USAGE}");
            Ok(())
        }
        "--version" | "-V" => {
            println!("unpm-gate {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "run" => {
            let ParsedRun::Args {
                config: cfg_path,
                opts,
                report_json,
            } = parse_run_args(args, true, true)?
            else {
                return Ok(());
            };
            let (cfg, base_dir) = load_config_with_report(&cfg_path, report_json.as_ref())?;
            let outcome = evaluate_gate(&cfg, &base_dir, &opts);
            write_report_json(report_json.as_ref(), &outcome)?;
            for w in &outcome.audit.summary.warnings {
                eprintln!("warning: {w}");
            }
            if !outcome.passed {
                return Err(CliError::Gate(anyhow::anyhow!(outcome.errors.join("\n  "))));
            }
            let exempted = outcome
                .audit
                .summary
                .findings
                .iter()
                .filter(|f| f.exempted)
                .count();
            println!(
                "PASS: {} ({} packages, {} exempted findings, {} warnings)",
                outcome.product,
                outcome.notices.summary.package_count,
                exempted,
                outcome.audit.summary.warnings.len()
            );
            if let Some(sha) = &outcome.notices.summary.markdown_sha256 {
                println!("markdown sha256: {sha}");
            }
            if let Some(sha) = &outcome.notices.summary.json_sha256 {
                println!("json sha256: {sha}");
            }
            Ok(())
        }
        "audit" => {
            let ParsedRun::Args {
                config: cfg_path,
                opts,
                report_json,
            } = parse_run_args(args, false, true)?
            else {
                return Ok(());
            };
            let (cfg, base_dir) = load_config_with_report(&cfg_path, report_json.as_ref())?;
            let outcome = evaluate_audit(&cfg, &base_dir, &opts);
            write_report_json(report_json.as_ref(), &outcome)?;
            for w in &outcome.summary.warnings {
                eprintln!("warning: {w}");
            }
            if !outcome.summary.passed {
                return Err(CliError::Gate(anyhow::anyhow!(outcome.errors.join("\n  "))));
            }
            let exempted = outcome.summary.findings.iter().filter(|f| f.exempted).count();
            println!(
                "PASS audit: {} ({} exempted findings, {} warnings)",
                cfg.product.name,
                exempted,
                outcome.summary.warnings.len()
            );
            Ok(())
        }
        "notices" => {
            let ParsedRun::Args {
                config: cfg_path,
                opts,
                report_json,
            } = parse_run_args(args, true, false)?
            else {
                return Ok(());
            };
            let (cfg, base_dir) = load_config_with_report(&cfg_path, report_json.as_ref())?;
            let outcome = evaluate_notices(&cfg, &base_dir, &opts);
            write_report_json(report_json.as_ref(), &outcome)?;
            if !outcome.summary.passed {
                return Err(CliError::Gate(anyhow::anyhow!(outcome.errors.join("\n  "))));
            }
            println!(
                "PASS notices: {} ({} packages)",
                cfg.product.name, outcome.summary.package_count
            );
            if let Some(sha) = &outcome.summary.markdown_sha256 {
                println!("markdown sha256: {sha}");
            }
            if let Some(sha) = &outcome.summary.json_sha256 {
                println!("json sha256: {sha}");
            }
            Ok(())
        }
        "init" => {
            let mut profile: Option<InitProfile> = None;
            let mut output: Option<PathBuf> = None;
            let mut force = false;
            while let Some(arg) = args.next() {
                let s = arg.to_string_lossy();
                match s.as_ref() {
                    "--profile" => {
                        let raw = next_value(&mut args, "--profile")?;
                        profile = Some(
                            InitProfile::parse(&raw.to_string_lossy())
                                .map_err(|e| CliError::Usage(e.to_string()))?,
                        );
                    }
                    "--output" => {
                        output = Some(PathBuf::from(next_value(&mut args, "--output")?));
                    }
                    "--force" => force = true,
                    "--help" | "-h" => {
                        print!("{USAGE}");
                        return Ok(());
                    }
                    other => return Err(CliError::Usage(format!("unknown flag: {other}"))),
                }
            }
            let profile = profile.ok_or_else(|| {
                CliError::Usage("missing required --profile <web|rust|hybrid|unpm-win|unpm-linux>".to_owned())
            })?;
            let tpl = init_template(profile);
            match output {
                Some(out) => {
                    if out.exists() && !force {
                        return Err(CliError::Gate(anyhow::anyhow!(
                            "output already exists (use --force to overwrite): {}",
                            out.display()
                        )));
                    }
                    write_file_atomic(&out, tpl.as_bytes()).map_err(CliError::Gate)?;
                    println!("wrote {}", out.display());
                    let _ = fs::metadata(&out);
                }
                None => print!("{tpl}"),
            }
            Ok(())
        }
        other => Err(CliError::Usage(format!("unknown subcommand: {other}\n\n{USAGE}"))),
    }
}

fn main() -> ExitCode {
    match dispatch_from(env::args_os().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(CliError::Usage(msg)) => {
            if !msg.is_empty() {
                eprintln!("{msg}");
            }
            ExitCode::from(2)
        }
        Err(CliError::Gate(err)) => {
            eprintln!("FAIL: {err:#}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Result<(), CliError> {
        dispatch_from(args.iter().map(OsString::from))
    }

    #[test]
    fn help_and_version_succeed_and_bad_usage_returns_usage_error() {
        assert!(run(&["--version"]).is_ok());
        assert!(run(&["--help"]).is_ok());
        assert!(run(&["run", "--help"]).is_ok());
        assert!(run(&["audit", "--help"]).is_ok());
        assert!(run(&["notices", "--help"]).is_ok());
        assert!(run(&["init", "--help"]).is_ok());

        assert!(matches!(run(&[]), Err(CliError::Usage(_))));
        assert!(matches!(run(&["bogus"]), Err(CliError::Usage(_))));
        assert!(matches!(run(&["run"]), Err(CliError::Usage(_))));
        assert!(matches!(
            run(&["run", "--config", "a.json", "--bogus"]),
            Err(CliError::Usage(_))
        ));
        assert!(matches!(
            run(&["run", "--config", "a.json", "--write", "--check"]),
            Err(CliError::Usage(_))
        ));
        assert!(matches!(
            run(&["run", "--config", "a.json", "--write", "--dry-run"]),
            Err(CliError::Usage(_))
        ));
        assert!(matches!(
            run(&["notices", "--config", "a.json", "--check", "--dry-run"]),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn init_respects_force_and_writes_valid_config() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("gate.json");
        let out_s = out.to_str().unwrap();

        run(&["init", "--profile", "web", "--output", out_s]).unwrap();
        assert!(out.is_file());
        assert!(matches!(
            run(&["init", "--profile", "web", "--output", out_s]),
            Err(CliError::Gate(_))
        ));
        run(&["init", "--profile", "rust", "--output", out_s, "--force"]).unwrap();
        let (cfg, _) = load_config(&out).unwrap();
        assert!(cfg.audit.cargo.is_some());
    }

    #[test]
    fn end_to_end_cli_dry_run_write_check_drift_and_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let pkg_dir = dir.path().join("node_modules/tiny");
        fs::create_dir_all(&pkg_dir).unwrap();
        fs::write(dir.path().join("LICENSE"), "MIT License\nCopyright App\n").unwrap();
        fs::write(
            pkg_dir.join("package.json"),
            r#"{"name":"tiny","version":"1.0.0","license":"MIT"}"#,
        )
        .unwrap();
        fs::write(pkg_dir.join("LICENSE"), "MIT License\nCopyright Tiny\n").unwrap();
        let lock = serde_json::json!({
            "name": "app",
            "version": "1.0.0",
            "lockfileVersion": 3,
            "packages": {
                "": { "name": "app", "version": "1.0.0" },
                "node_modules/tiny": {
                    "version": "1.0.0",
                    "integrity": "sha512-tiny",
                    "license": "MIT"
                }
            }
        });
        fs::write(
            dir.path().join("package-lock.json"),
            serde_json::to_vec_pretty(&lock).unwrap(),
        )
        .unwrap();

        let audit_ok = dir.path().join("audit-ok.json");
        fs::write(&audit_ok, r#"{"vulnerabilities":{}}"#).unwrap();
        let audit_bad = dir.path().join("audit-bad.json");
        fs::write(
            &audit_bad,
            r#"{"vulnerabilities":{"tiny":{"severity":"high","via":[{"source":77,"name":"tiny","title":"boom","severity":"high","range":"<2.0.0"}]}}}"#,
        )
        .unwrap();

        let cfg = serde_json::json!({
            "schema": 1,
            "product": { "name": "CLI Demo", "license_file": "LICENSE" },
            "audit": {
                "exceptions": [
                    {
                        "ecosystem": "npm",
                        "id": "GHSA-0000-0000-0001",
                        "package": "tiny",
                        "reason": "temp",
                        "expires": "2026-12-31"
                    }
                ],
                "npm": {
                    "enabled": true,
                    "dir": ".",
                    "include_dev": false,
                    "fail_on_severity": "low",
                    "offline": true
                }
            },
            "notices": {
                "output_markdown": "THIRD_PARTY_NOTICES.md",
                "output_json": "notices.json",
                "npm": { "enabled": true, "dir": ".", "include_dev": false }
            }
        });
        let cfg_path = dir.path().join("unpm-gate.json");
        fs::write(&cfg_path, serde_json::to_vec_pretty(&cfg).unwrap()).unwrap();
        let report_path = dir.path().join("report.json");

        let cfg_s = cfg_path.to_str().unwrap();
        let audit_s = audit_ok.to_str().unwrap();
        let audit_bad_s = audit_bad.to_str().unwrap();
        let report_s = report_path.to_str().unwrap();

        // --dry-run validates without writing outputs.
        run(&[
            "run",
            "--config",
            cfg_s,
            "--dry-run",
            "--as-of",
            "2026-12-23",
            "--npm-audit-json",
            audit_s,
        ])
        .unwrap();
        assert!(!dir.path().join("THIRD_PARTY_NOTICES.md").exists());
        assert!(!dir.path().join("notices.json").exists());

        // --write writes outputs and report JSON.
        run(&[
            "run",
            "--config",
            cfg_s,
            "--write",
            "--as-of",
            "2026-12-23",
            "--npm-audit-json",
            audit_s,
            "--report-json",
            report_s,
        ])
        .unwrap();
        assert!(dir.path().join("THIRD_PARTY_NOTICES.md").is_file());
        assert!(dir.path().join("notices.json").is_file());
        assert!(report_path.is_file());

        // --check passes on clean outputs and audit passes standalone.
        run(&[
            "run",
            "--config",
            cfg_s,
            "--check",
            "--as-of",
            "2026-12-23",
            "--npm-audit-json",
            audit_s,
        ])
        .unwrap();
        run(&[
            "audit",
            "--config",
            cfg_s,
            "--as-of",
            "2026-12-23",
            "--npm-audit-json",
            audit_s,
        ])
        .unwrap();

        // Expired exception fails closed AND still writes --report-json.
        let audit_rep = dir.path().join("audit-fail.json");
        let audit_rep_s = audit_rep.to_str().unwrap();
        assert!(matches!(
            run(&[
                "audit",
                "--config",
                cfg_s,
                "--as-of",
                "2027-01-01",
                "--npm-audit-json",
                audit_s,
                "--report-json",
                audit_rep_s,
            ]),
            Err(CliError::Gate(_))
        ));
        let audit_val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&audit_rep).unwrap()).unwrap();
        assert_eq!(audit_val["passed"], false);
        assert!(!audit_val["errors"].as_array().unwrap().is_empty());

        // Drift fails closed on notices --check AND still writes --report-json.
        fs::write(dir.path().join("THIRD_PARTY_NOTICES.md"), "drift\n").unwrap();
        let notices_rep = dir.path().join("notices-fail.json");
        let notices_rep_s = notices_rep.to_str().unwrap();
        assert!(matches!(
            run(&[
                "notices",
                "--config",
                cfg_s,
                "--check",
                "--as-of",
                "2026-12-23",
                "--report-json",
                notices_rep_s,
            ]),
            Err(CliError::Gate(_))
        ));
        let notices_val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&notices_rep).unwrap()).unwrap();
        assert_eq!(notices_val["passed"], false);
        assert!(!notices_val["errors"].as_array().unwrap().is_empty());

        // run failing in BOTH audit and notices writes --report-json with BOTH errors.
        let both_rep = dir.path().join("both-fail.json");
        let both_rep_s = both_rep.to_str().unwrap();
        assert!(matches!(
            run(&[
                "run",
                "--config",
                cfg_s,
                "--check",
                "--as-of",
                "2026-12-23",
                "--npm-audit-json",
                audit_bad_s,
                "--report-json",
                both_rep_s,
            ]),
            Err(CliError::Gate(_))
        ));
        let both_val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&both_rep).unwrap()).unwrap();
        assert_eq!(both_val["passed"], false);
        assert_eq!(both_val["audit"]["passed"], false);
        assert_eq!(both_val["notices"]["passed"], false);
        assert!(!both_val["audit"]["errors"].as_array().unwrap().is_empty());
        assert!(!both_val["notices"]["errors"].as_array().unwrap().is_empty());

        // Bad config path still writes --report-json.
        let cfg_rep = dir.path().join("cfg-fail.json");
        let cfg_rep_s = cfg_rep.to_str().unwrap();
        let missing_cfg = dir.path().join("no-such.json");
        assert!(matches!(
            run(&[
                "run",
                "--config",
                missing_cfg.to_str().unwrap(),
                "--report-json",
                cfg_rep_s,
            ]),
            Err(CliError::Gate(_))
        ));
        let cfg_val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&cfg_rep).unwrap()).unwrap();
        assert_eq!(cfg_val["passed"], false);
        assert!(!cfg_val["errors"].as_array().unwrap().is_empty());
    }
}
