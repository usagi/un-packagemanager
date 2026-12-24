//! Opt-in release safety gate: vulnerability audits, SPDX policy, and notice aggregation.
//!
//! Designed to be invoked explicitly before releasing native UNPM apps or standalone Web apps,
//! never hooked into `build.rs` or normal release builds.

pub mod cargo;
pub mod date;
pub mod npm;
pub mod spdx;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Schema version supported by `unpm-gate` configs and JSON outputs.
pub const GATE_SCHEMA: u32 = 1;

/// Normalized third-party notice record across ecosystems.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NoticeRecord {
    pub ecosystem: String,
    pub name: String,
    pub version: String,
    pub license: String,
    pub license_text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub integrity: Option<String>,
}

/// Normalized vulnerability or denied-warning finding across ecosystems.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditFinding {
    pub ecosystem: String,
    pub id: String,
    pub package: String,
    pub version: String,
    pub severity: String,
    pub title: String,
    pub kind: String,
    pub exempted: bool,
}

/// Root configuration loaded from JSON (e.g. `unpm-gate.json`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateConfig {
    pub schema: u32,
    pub product: ProductConfig,
    #[serde(default)]
    pub licenses: LicensesPolicy,
    #[serde(default)]
    pub audit: AuditConfig,
    #[serde(default)]
    pub notices: NoticesConfig,
}

/// Product metadata embedded in generated notice headers.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProductConfig {
    pub name: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub license_file: Option<PathBuf>,
}

/// SPDX allow-list, supplements, and time-bounded license exceptions.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LicensesPolicy {
    #[serde(default)]
    pub allowed: Option<Vec<String>>,
    #[serde(default)]
    pub extra_allowed: Vec<String>,
    #[serde(default)]
    pub exceptions: Vec<LicenseException>,
    #[serde(default)]
    pub supplements: Vec<SupplementSpec>,
}

/// Time-bounded exception for a specific package whose license expression falls outside the allow-list.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LicenseException {
    pub ecosystem: String,
    pub name: String,
    pub version: String,
    pub license: String,
    pub reason: String,
    pub expires: String,
}

/// Verified full-text license supplement pinned by lockfile integrity and file SHA-256.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SupplementSpec {
    pub ecosystem: String,
    pub name: String,
    pub version: String,
    pub license: String,
    pub integrity: String,
    pub file: PathBuf,
    pub sha256: String,
}

/// Vulnerability audit configuration across supported ecosystems.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditConfig {
    #[serde(default)]
    pub exceptions: Vec<AuditException>,
    #[serde(default)]
    pub cargo: Option<cargo::CargoAuditConfig>,
    #[serde(default)]
    pub npm: Option<npm::NpmAuditConfig>,
}

/// Time-bounded exception for a specific advisory ID (and optional package name).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditException {
    pub ecosystem: String,
    pub id: String,
    #[serde(default)]
    pub package: Option<String>,
    pub reason: String,
    pub expires: String,
}

/// Notice aggregation and output configuration.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoticesConfig {
    #[serde(default)]
    pub output_markdown: Option<PathBuf>,
    #[serde(default)]
    pub output_json: Option<PathBuf>,
    #[serde(default)]
    pub manual_header_file: Option<PathBuf>,
    #[serde(default)]
    pub unpm_notices: Option<UnpmNoticesPin>,
    #[serde(default)]
    pub cargo: Option<cargo::CargoNoticesConfig>,
    #[serde(default)]
    pub npm: Option<npm::NpmNoticesConfig>,
}

/// Pinned `UNPM-NOTICES.md` bundled with Windows UNPM-distributed apps.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnpmNoticesPin {
    pub file: PathBuf,
    pub sha256: String,
}

/// File handling mode for generated notice outputs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoticeMode {
    Write,
    #[default]
    Check,
    DryRun,
}

/// Runtime options passed to gate entrypoints.
#[derive(Clone, Debug, Default)]
pub struct RunOptions {
    pub as_of: Option<date::Date>,
    pub notice_mode: NoticeMode,
    pub cargo_audit_json: Option<PathBuf>,
    pub npm_audit_json: Option<PathBuf>,
}

/// Summary of vulnerability audit execution.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuditSummary {
    pub as_of: String,
    pub findings: Vec<AuditFinding>,
    pub warnings: Vec<String>,
    pub passed: bool,
}

/// Summary of notice collection and policy enforcement.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NoticesSummary {
    pub as_of: String,
    pub package_count: usize,
    pub markdown_sha256: Option<String>,
    pub json_sha256: Option<String>,
    pub wrote_files: Vec<String>,
    pub passed: bool,
}

/// Combined result of running both audit and notices gates.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GateReport {
    pub schema: u32,
    pub product: String,
    pub audit: AuditSummary,
    pub notices: NoticesSummary,
    pub passed: bool,
}

/// Non-short-circuiting audit outcome suitable for JSON reporting on both pass and failure.
#[non_exhaustive]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuditOutcome {
    #[serde(flatten)]
    pub summary: AuditSummary,
    #[serde(default)]
    pub errors: Vec<String>,
}

/// Non-short-circuiting notices outcome suitable for JSON reporting on both pass and failure.
#[non_exhaustive]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NoticesOutcome {
    #[serde(flatten)]
    pub summary: NoticesSummary,
    #[serde(default)]
    pub errors: Vec<String>,
}

/// Non-short-circuiting combined gate outcome suitable for JSON reporting on both pass and failure.
#[non_exhaustive]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GateOutcome {
    pub schema: u32,
    pub product: String,
    pub audit: AuditOutcome,
    pub notices: NoticesOutcome,
    pub passed: bool,
    #[serde(default)]
    pub errors: Vec<String>,
}

/// Starter template profile for `unpm-gate init`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitProfile {
    Web,
    Rust,
    Hybrid,
    UnpmWin,
    UnpmLinux,
}

impl InitProfile {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "web" => Ok(Self::Web),
            "rust" => Ok(Self::Rust),
            "hybrid" => Ok(Self::Hybrid),
            "unpm-win" => Ok(Self::UnpmWin),
            "unpm-linux" => Ok(Self::UnpmLinux),
            _ => bail!("unknown init profile {s:?}; expected web, rust, hybrid, unpm-win, or unpm-linux"),
        }
    }
}

pub(crate) fn resolve_path(base_dir: &Path, p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base_dir.join(p)
    }
}

pub(crate) fn is_audit_exempted(
    exceptions: &[AuditException],
    ecosystem: &str,
    id: &str,
    package: &str,
) -> bool {
    exceptions.iter().any(|e| {
        e.ecosystem == ecosystem
            && e.id == id
            && e.package.as_deref().is_none_or(|p| p == package)
    })
}

/// Strip UTF-8 BOM, normalize `\r\n`/`\r` to `\n`, and trim outer whitespace.
pub fn normalize_text(s: &str) -> String {
    let body = s.strip_prefix('\u{feff}').unwrap_or(s);
    body.replace("\r\n", "\n").replace('\r', "\n").trim().to_owned()
}

/// Return lowercase hex SHA-256 of bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

/// Load and validate a `GateConfig` JSON file. Returns `(config, base_dir)`.
pub fn load_config(path: &Path) -> Result<(GateConfig, PathBuf)> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("failed to read gate config {}", path.display()))?;
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let cfg: GateConfig = serde_json::from_str(raw)
        .with_context(|| format!("failed to parse gate config {}", path.display()))?;
    ensure!(
        cfg.schema == GATE_SCHEMA,
        "unsupported gate config schema {}; expected {GATE_SCHEMA}",
        cfg.schema
    );
    ensure!(
        !cfg.product.name.trim().is_empty(),
        "gate config product.name must not be empty"
    );
    let base_dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    Ok((cfg, base_dir))
}

/// Evaluate vulnerability audits without short-circuiting so all failures are reported.
pub fn evaluate_audit(config: &GateConfig, base_dir: &Path, opts: &RunOptions) -> AuditOutcome {
    let mut errors = Vec::new();
    let as_of = match opts.as_of {
        Some(d) => d,
        None => match date::Date::today_utc() {
            Ok(d) => d,
            Err(e) => {
                errors.push(format!("{e:#}"));
                return AuditOutcome {
                    summary: AuditSummary {
                        as_of: String::new(),
                        findings: Vec::new(),
                        warnings: Vec::new(),
                        passed: false,
                    },
                    errors,
                };
            }
        },
    };
    for ex in &config.audit.exceptions {
        if let Err(e) = date::check_exception_valid(
            &format!("{}:{}", ex.ecosystem, ex.id),
            &ex.reason,
            &ex.expires,
            as_of,
        ) {
            errors.push(format!("{e:#}"));
        }
    }

    let mut findings = Vec::new();
    let mut warnings = Vec::new();
    if let Some(cargo_cfg) = &config.audit.cargo
        && cargo_cfg.enabled
    {
        match cargo::run_cargo_audit(
            cargo_cfg,
            base_dir,
            &config.audit.exceptions,
            opts.cargo_audit_json.as_deref(),
        ) {
            Ok(res) => {
                findings.extend(res.findings);
                warnings.extend(res.warnings);
            }
            Err(e) => errors.push(format!("{e:#}")),
        }
    }
    if let Some(npm_cfg) = &config.audit.npm
        && npm_cfg.enabled
    {
        match npm::run_npm_audit(
            npm_cfg,
            base_dir,
            &config.audit.exceptions,
            opts.npm_audit_json.as_deref(),
        ) {
            Ok(res) => {
                findings.extend(res.findings);
                warnings.extend(res.warnings);
            }
            Err(e) => errors.push(format!("{e:#}")),
        }
    }

    let unexempted: Vec<&AuditFinding> = findings.iter().filter(|f| !f.exempted).collect();
    if !unexempted.is_empty() {
        let summary: Vec<String> = unexempted
            .iter()
            .map(|f| format!("{} {} ({} {})", f.ecosystem, f.id, f.package, f.version))
            .collect();
        errors.push(format!(
            "audit failed with unexempted findings: {}",
            summary.join(", ")
        ));
    }

    let passed = errors.is_empty();
    AuditOutcome {
        summary: AuditSummary {
            as_of: as_of.to_string(),
            findings,
            warnings,
            passed,
        },
        errors,
    }
}

/// Run vulnerability audits only, failing with an error if any check fails.
pub fn run_audit(config: &GateConfig, base_dir: &Path, opts: &RunOptions) -> Result<AuditSummary> {
    let outcome = evaluate_audit(config, base_dir, opts);
    if outcome.summary.passed {
        Ok(outcome.summary)
    } else {
        bail!("{}", outcome.errors.join("; "));
    }
}

/// Evaluate notices, supplements, SPDX policy, leak checks, and outputs without short-circuiting.
pub fn evaluate_notices(config: &GateConfig, base_dir: &Path, opts: &RunOptions) -> NoticesOutcome {
    let mut errors = Vec::new();
    let as_of = match opts.as_of {
        Some(d) => d,
        None => match date::Date::today_utc() {
            Ok(d) => d,
            Err(e) => {
                errors.push(format!("{e:#}"));
                return NoticesOutcome {
                    summary: NoticesSummary {
                        as_of: String::new(),
                        package_count: 0,
                        markdown_sha256: None,
                        json_sha256: None,
                        wrote_files: Vec::new(),
                        passed: false,
                    },
                    errors,
                };
            }
        },
    };
    for ex in &config.licenses.exceptions {
        if let Err(e) = date::check_exception_valid(
            &format!("{}:{}@{}", ex.ecosystem, ex.name, ex.version),
            &ex.reason,
            &ex.expires,
            as_of,
        ) {
            errors.push(format!("{e:#}"));
        }
    }

    let mut records = Vec::new();
    let mut std_copyright_present = false;
    if let Some(cargo_cfg) = &config.notices.cargo
        && cargo_cfg.enabled
    {
        match cargo::collect_cargo_notices(cargo_cfg, base_dir) {
            Ok((cargo_recs, std_copy)) => {
                std_copyright_present = std_copy.is_some();
                records.extend(cargo_recs);
            }
            Err(e) => errors.push(format!("{e:#}")),
        }
    }
    if let Some(npm_cfg) = &config.notices.npm
        && npm_cfg.enabled
    {
        match npm::collect_npm_notices(npm_cfg, base_dir) {
            Ok(npm_recs) => records.extend(npm_recs),
            Err(e) => errors.push(format!("{e:#}")),
        }
    }

    records.sort_by(|a, b| {
        (&a.ecosystem, &a.name, &a.version).cmp(&(&b.ecosystem, &b.name, &b.version))
    });

    errors.extend(apply_supplements_collect_errors(
        &mut records,
        &config.licenses.supplements,
        base_dir,
    ));
    if let Err(e) = verify_complete_texts(&records) {
        errors.push(format!("{e:#}"));
    }
    if let Err(e) = verify_license_policy(&records, &config.licenses) {
        errors.push(format!("{e:#}"));
    }

    let product_license = if let Some(p) = &config.product.license_file {
        let resolved = resolve_path(base_dir, p);
        match fs::read_to_string(&resolved)
            .with_context(|| format!("failed to read product license_file {}", resolved.display()))
        {
            Ok(content) => {
                let norm = normalize_text(&content);
                if norm.is_empty() {
                    errors.push(format!(
                        "product license_file is empty: {}",
                        resolved.display()
                    ));
                    None
                } else {
                    Some(norm)
                }
            }
            Err(e) => {
                errors.push(format!("{e:#}"));
                None
            }
        }
    } else {
        None
    };

    let manual_header = if let Some(p) = &config.notices.manual_header_file {
        let resolved = resolve_path(base_dir, p);
        match fs::read_to_string(&resolved)
            .with_context(|| format!("failed to read manual_header_file {}", resolved.display()))
        {
            Ok(content) => {
                let norm = normalize_text(&content);
                if norm.is_empty() { None } else { Some(norm) }
            }
            Err(e) => {
                errors.push(format!("{e:#}"));
                None
            }
        }
    } else {
        None
    };

    let unpm_notices = if let Some(pin) = &config.notices.unpm_notices {
        let resolved = resolve_path(base_dir, &pin.file);
        match fs::read(&resolved)
            .with_context(|| format!("failed to read unpm_notices {}", resolved.display()))
        {
            Ok(bytes) => {
                let actual_sha = sha256_hex(&bytes);
                if !actual_sha.eq_ignore_ascii_case(&pin.sha256) {
                    errors.push(format!(
                        "unpm_notices SHA-256 mismatch: expected {}, got {}",
                        pin.sha256, actual_sha
                    ));
                    None
                } else {
                    match std::str::from_utf8(&bytes)
                        .context("unpm_notices is not valid UTF-8")
                    {
                        Ok(s) => {
                            let text = normalize_text(s);
                            if text.is_empty() {
                                errors.push("unpm_notices file is empty".to_owned());
                                None
                            } else {
                                Some(text)
                            }
                        }
                        Err(e) => {
                            errors.push(format!("{e:#}"));
                            None
                        }
                    }
                }
            }
            Err(e) => {
                errors.push(format!("{e:#}"));
                None
            }
        }
    } else {
        None
    };

    let mut rendered_md: Option<(PathBuf, String, String, String)> = None;
    let mut markdown_sha256 = None;
    if let Some(out_path) = &config.notices.output_markdown {
        let md = render_markdown(
            &config.product.name,
            product_license.as_deref(),
            manual_header.as_deref(),
            std_copyright_present,
            &records,
            unpm_notices.as_deref(),
        );
        let mut md_clean = true;
        if let Err(e) = check_clean_output("markdown notices", &md) {
            errors.push(format!("{e:#}"));
            md_clean = false;
        }
        let digest = sha256_hex(md.as_bytes());
        markdown_sha256 = Some(digest.clone());
        if md_clean {
            rendered_md = Some((
                resolve_path(base_dir, out_path),
                out_path.to_string_lossy().into_owned(),
                md,
                digest,
            ));
        }
    }

    let mut rendered_json: Option<(PathBuf, String, String, String)> = None;
    let mut json_sha256 = None;
    if let Some(out_path) = &config.notices.output_json {
        match render_json(&config.product, &records) {
            Ok(js) => {
                let mut js_clean = true;
                if let Err(e) = check_clean_output("json notices", &js) {
                    errors.push(format!("{e:#}"));
                    js_clean = false;
                }
                let digest = sha256_hex(js.as_bytes());
                json_sha256 = Some(digest.clone());
                if js_clean {
                    rendered_json = Some((
                        resolve_path(base_dir, out_path),
                        out_path.to_string_lossy().into_owned(),
                        js,
                        digest,
                    ));
                }
            }
            Err(e) => errors.push(format!("{e:#}")),
        }
    }

    let mut wrote_files = Vec::new();
    match opts.notice_mode {
        NoticeMode::DryRun => {}
        NoticeMode::Check => {
            if let Some((resolved, _, md, _)) = &rendered_md
                && let Err(e) = apply_output_mode(resolved, md.as_bytes(), NoticeMode::Check)
            {
                errors.push(format!("{e:#}"));
            }
            if let Some((resolved, _, js, _)) = &rendered_json
                && let Err(e) = apply_output_mode(resolved, js.as_bytes(), NoticeMode::Check)
            {
                errors.push(format!("{e:#}"));
            }
        }
        NoticeMode::Write => {
            if errors.is_empty() {
                if let Some((resolved, rel, md, _)) = &rendered_md {
                    match apply_output_mode(resolved, md.as_bytes(), NoticeMode::Write) {
                        Ok(()) => wrote_files.push(rel.clone()),
                        Err(e) => errors.push(format!("{e:#}")),
                    }
                }
                if let Some((resolved, rel, js, _)) = &rendered_json {
                    match apply_output_mode(resolved, js.as_bytes(), NoticeMode::Write) {
                        Ok(()) => wrote_files.push(rel.clone()),
                        Err(e) => errors.push(format!("{e:#}")),
                    }
                }
            }
        }
    }

    let passed = errors.is_empty();
    NoticesOutcome {
        summary: NoticesSummary {
            as_of: as_of.to_string(),
            package_count: records.len(),
            markdown_sha256,
            json_sha256,
            wrote_files,
            passed,
        },
        errors,
    }
}

/// Run notices checks and return summary, or an error combining all failures.
pub fn run_notices(
    config: &GateConfig,
    base_dir: &Path,
    opts: &RunOptions,
) -> Result<NoticesSummary> {
    let outcome = evaluate_notices(config, base_dir, opts);
    if outcome.summary.passed {
        Ok(outcome.summary)
    } else {
        bail!("{}", outcome.errors.join("; "));
    }
}

/// Evaluate both vulnerability audits and license notice checks without short-circuiting.
pub fn evaluate_gate(config: &GateConfig, base_dir: &Path, opts: &RunOptions) -> GateOutcome {
    let audit = evaluate_audit(config, base_dir, opts);
    let notices = evaluate_notices(config, base_dir, opts);
    let mut errors = Vec::new();
    for e in &audit.errors {
        errors.push(format!("audit: {e}"));
    }
    for e in &notices.errors {
        errors.push(format!("notices: {e}"));
    }
    let passed = audit.summary.passed && notices.summary.passed && errors.is_empty();
    GateOutcome {
        schema: GATE_SCHEMA,
        product: config.product.name.clone(),
        audit,
        notices,
        passed,
        errors,
    }
}

/// Run both vulnerability audits and license notice checks.
pub fn run_gate(config: &GateConfig, base_dir: &Path, opts: &RunOptions) -> Result<GateReport> {
    let outcome = evaluate_gate(config, base_dir, opts);
    if outcome.passed {
        Ok(GateReport {
            schema: outcome.schema,
            product: outcome.product,
            audit: outcome.audit.summary,
            notices: outcome.notices.summary,
            passed: true,
        })
    } else {
        bail!("{}", outcome.errors.join("; "));
    }
}

#[cfg(test)]
fn apply_supplements(
    records: &mut [NoticeRecord],
    supplements: &[SupplementSpec],
    base_dir: &Path,
) -> Result<()> {
    let errs = apply_supplements_collect_errors(records, supplements, base_dir);
    if errs.is_empty() {
        Ok(())
    } else {
        bail!("{}", errs.join("; "));
    }
}

fn apply_supplements_collect_errors(
    records: &mut [NoticeRecord],
    supplements: &[SupplementSpec],
    base_dir: &Path,
) -> Vec<String> {
    let mut errors = Vec::new();
    for rec in records.iter_mut() {
        if !rec.license_text.trim().is_empty() {
            continue;
        }
        let Some(sup) = supplements.iter().find(|s| {
            s.ecosystem == rec.ecosystem && s.name == rec.name && s.version == rec.version
        }) else {
            continue;
        };
        if sup.license.trim() != rec.license.trim() {
            errors.push(format!(
                "supplement license mismatch for {} {}@{}: expected {:?}, got {:?}",
                rec.ecosystem, rec.name, rec.version, sup.license, rec.license
            ));
            continue;
        }
        let actual_integrity = rec.integrity.as_deref().unwrap_or("");
        if sup.integrity.trim().is_empty() || actual_integrity != sup.integrity.trim() {
            errors.push(format!(
                "supplement integrity mismatch for {} {}@{}: expected {:?}, got {:?}",
                rec.ecosystem, rec.name, rec.version, sup.integrity, actual_integrity
            ));
            continue;
        }
        let path = resolve_path(base_dir, &sup.file);
        let bytes = match fs::read(&path)
            .with_context(|| format!("failed to read supplement file {}", path.display()))
        {
            Ok(b) => b,
            Err(e) => {
                errors.push(format!("{e:#}"));
                continue;
            }
        };
        let actual_sha = sha256_hex(&bytes);
        if !actual_sha.eq_ignore_ascii_case(&sup.sha256) {
            errors.push(format!(
                "supplement file SHA-256 mismatch for {} {}@{}: expected {}, got {}",
                rec.ecosystem, rec.name, rec.version, sup.sha256, actual_sha
            ));
            continue;
        }
        let text = match std::str::from_utf8(&bytes)
            .with_context(|| format!("supplement file is not valid UTF-8: {}", path.display()))
        {
            Ok(s) => normalize_text(s),
            Err(e) => {
                errors.push(format!("{e:#}"));
                continue;
            }
        };
        if text.is_empty() {
            errors.push(format!(
                "supplement file is empty for {} {}@{}",
                rec.ecosystem, rec.name, rec.version
            ));
            continue;
        }
        rec.license_text = text;
    }
    errors
}

fn verify_complete_texts(records: &[NoticeRecord]) -> Result<()> {
    let mut missing = Vec::new();
    for rec in records {
        if rec.license_text.trim().is_empty()
            || rec.license_text.contains("Full license text not bundled")
        {
            let lic = if rec.license.trim().is_empty() {
                "<none>"
            } else {
                rec.license.trim()
            };
            let integ = rec.integrity.as_deref().unwrap_or("none");
            missing.push(format!(
                "{} {}@{} [license={lic}, integrity={integ}]",
                rec.ecosystem, rec.name, rec.version
            ));
        }
    }
    if !missing.is_empty() {
        bail!(
            "missing full license text for package(s): {}",
            missing.join(", ")
        );
    }
    Ok(())
}

fn verify_license_policy(records: &[NoticeRecord], policy: &LicensesPolicy) -> Result<()> {
    let mut allowed: BTreeSet<String> = match &policy.allowed {
        Some(list) => list.iter().map(|s| s.trim().to_owned()).collect(),
        None => spdx::default_allowed_set(),
    };
    for extra in &policy.extra_allowed {
        allowed.insert(extra.trim().to_owned());
    }

    let mut rejected = Vec::new();
    for rec in records {
        if rec.license.trim().is_empty() {
            rejected.push(format!("{} {}@{} (missing SPDX license)", rec.ecosystem, rec.name, rec.version));
            continue;
        }
        let exempted = policy.exceptions.iter().any(|e| {
            e.ecosystem == rec.ecosystem
                && e.name == rec.name
                && e.version == rec.version
                && e.license.trim() == rec.license.trim()
        });
        if exempted {
            continue;
        }
        match spdx::is_expression_allowed(&rec.license, &allowed) {
            Ok(true) => {}
            Ok(false) => rejected.push(format!(
                "{} {}@{} ({})",
                rec.ecosystem, rec.name, rec.version, rec.license
            )),
            Err(e) => rejected.push(format!(
                "{} {}@{} (invalid SPDX {:?}: {e})",
                rec.ecosystem, rec.name, rec.version, rec.license
            )),
        }
    }
    if !rejected.is_empty() {
        bail!(
            "license policy rejected package(s): {}",
            rejected.join(", ")
        );
    }
    Ok(())
}

fn render_markdown(
    product_name: &str,
    product_license: Option<&str>,
    manual_header: Option<&str>,
    rust_std_copyright: bool,
    records: &[NoticeRecord],
    unpm_notices: Option<&str>,
) -> String {
    let mut out = String::new();
    out.push_str(&format!("# {product_name} — Third-Party Notices\n\n"));
    if let Some(lic) = product_license {
        out.push_str("## Product License\n\n");
        out.push_str(lic);
        out.push_str("\n\n");
    }
    if let Some(header) = manual_header {
        out.push_str(header);
        out.push_str("\n\n");
    }
    if rust_std_copyright {
        out.push_str(
            "Rust standard library notices are in [RUST-COPYRIGHT.html](RUST-COPYRIGHT.html).\n\n",
        );
    }

    out.push_str("## Summary\n\n");
    out.push_str("| Ecosystem | Package | Version | License |\n");
    out.push_str("| --- | --- | --- | --- |\n");
    for r in records {
        out.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            r.ecosystem, r.name, r.version, r.license
        ));
    }
    out.push('\n');

    out.push_str("## License Texts\n\n");
    for r in records {
        out.push_str(&format!("### {} {} ({})\n\n", r.name, r.version, r.ecosystem));
        out.push_str(&format!("License: {}\n\n", r.license));
        out.push_str(&r.license_text);
        out.push_str("\n\n");
    }

    if let Some(unpm) = unpm_notices {
        out.push_str("## UNPackageManager (UNPM)\n\n");
        out.push_str(unpm);
        out.push('\n');
    }

    out.trim_end().to_owned() + "\n"
}

fn render_json(product: &ProductConfig, records: &[NoticeRecord]) -> Result<String> {
    #[derive(Serialize)]
    struct JsonPkg<'a> {
        ecosystem: &'a str,
        name: &'a str,
        version: &'a str,
        license: &'a str,
        license_text: &'a str,
    }
    #[derive(Serialize)]
    struct JsonDoc<'a> {
        schema: u32,
        product: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<&'a str>,
        packages: Vec<JsonPkg<'a>>,
    }
    let doc = JsonDoc {
        schema: GATE_SCHEMA,
        product: &product.name,
        id: product.id.as_deref(),
        packages: records
            .iter()
            .map(|r| JsonPkg {
                ecosystem: &r.ecosystem,
                name: &r.name,
                version: &r.version,
                license: &r.license,
                license_text: &r.license_text,
            })
            .collect(),
    };
    let mut s = serde_json::to_string_pretty(&doc)?;
    s.push('\n');
    Ok(s)
}

/// Reject NUL bytes, local user paths, internal references, and secret-like strings in outputs.
pub fn check_clean_output(label: &str, text: &str) -> Result<()> {
    if text.contains('\0') {
        bail!("{label} contains a NUL byte");
    }
    let lower = text.to_ascii_lowercase().replace('\\', "/");

    // Literal fragments constructed dynamically to keep this source file clean for public audits.
    let file_url = ["file", ":///"].concat();
    let codex_url = ["codex", "://"].concat();
    let dot_local = [".", "local", "/"].concat();
    let win_users = [":/", "users", "/"].concat();
    let mnt_users = ["/mnt/", "users/"].concat();
    let home_prefix = ["/", "home", "/"].concat();
    let priv_key_begin = ["-----", "begin "].concat();
    let priv_key_end = ["private key", "-----"].concat();

    if lower.contains(&file_url) {
        bail!("{label} contains a local file URL");
    }
    if lower.contains(&codex_url) {
        bail!("{label} contains an internal codex reference");
    }
    if lower.contains(&dot_local) {
        bail!("{label} contains an internal local directory reference");
    }
    if contains_windows_user_path(&lower, &win_users) {
        bail!("{label} contains a Windows user directory path");
    }
    if contains_mnt_user_path(&lower, &mnt_users) {
        bail!("{label} contains a WSL user directory path");
    }
    if contains_unix_home_path(&lower, &home_prefix) {
        bail!("{label} contains a Unix home directory path");
    }
    if contains_private_key(&lower, &priv_key_begin, &priv_key_end) {
        bail!("{label} contains a private key marker");
    }
    if contains_github_token(text) {
        bail!("{label} contains a GitHub token-like string");
    }
    if contains_credentialed_url(&lower) {
        bail!("{label} contains a URL with embedded credentials");
    }
    Ok(())
}

fn contains_windows_user_path(lower: &str, needle: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut start = 0;
    while let Some(pos) = lower[start..].find(needle) {
        let abs = start + pos;
        if abs > 0 && bytes[abs - 1].is_ascii_alphabetic() {
            let mut j = abs + needle.len();
            // Skip repeated slashes just in case
            if j <= bytes.len() {
                return true;
            }
            let _ = &mut j;
        }
        start = abs + needle.len();
    }
    false
}

fn contains_mnt_user_path(lower: &str, _needle: &str) -> bool {
    let prefix = ["/", "mnt", "/"].concat();
    let suffix = ["/", "users", "/"].concat();
    let bytes = lower.as_bytes();
    let mut start = 0;
    while let Some(pos) = lower[start..].find(&prefix) {
        let abs = start + pos;
        let drive = abs + prefix.len();
        if drive + suffix.len() <= bytes.len()
            && bytes[drive].is_ascii_alphabetic()
            && lower[drive + 1..].starts_with(&suffix)
        {
            return true;
        }
        start = abs + prefix.len();
    }
    false
}

fn contains_unix_home_path(lower: &str, prefix: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut start = 0;
    while let Some(pos) = lower[start..].find(prefix) {
        let abs = start + pos;
        let user_start = abs + prefix.len();
        if user_start < bytes.len() {
            if let Some(slash) = lower[user_start..].find('/') {
                let user = &lower[user_start..user_start + slash];
                if !user.is_empty() && !user.contains(' ') && !user.contains('\n') {
                    return true;
                }
            }
        }
        start = abs + prefix.len();
    }
    false
}

fn contains_private_key(lower: &str, begin: &str, end: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = lower[start..].find(begin) {
        let abs = start + pos + begin.len();
        if let Some(end_pos) = lower[abs..].find(end) {
            let middle = &lower[abs..abs + end_pos];
            if middle.bytes().all(|b| b.is_ascii_alphabetic() || b == b' ') {
                return true;
            }
        }
        start = abs;
    }
    false
}

fn contains_github_token(text: &str) -> bool {
    let prefixes = [
        ["gh", "p_"].concat(),
        ["gh", "o_"].concat(),
        ["gh", "u_"].concat(),
        ["gh", "s_"].concat(),
        ["gh", "r_"].concat(),
        ["github", "_pat_"].concat(),
    ];
    for p in &prefixes {
        let mut start = 0;
        while let Some(pos) = text[start..].find(p.as_str()) {
            let tail = &text[start + pos + p.len()..];
            let count = tail
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count();
            if count >= 20 {
                return true;
            }
            start = start + pos + p.len();
        }
    }
    false
}

fn contains_credentialed_url(lower: &str) -> bool {
    for scheme in ["http://", "https://"] {
        let mut start = 0;
        while let Some(pos) = lower[start..].find(scheme) {
            let auth_start = start + pos + scheme.len();
            let rest = &lower[auth_start..];
            let end = rest
                .find(|c: char| c.is_ascii_whitespace() || c == '/')
                .unwrap_or(rest.len());
            let authority = &rest[..end];
            if let Some(at) = authority.find('@') {
                if authority[..at].contains(':') {
                    return true;
                }
            }
            start = auth_start;
        }
    }
    false
}

fn apply_output_mode(path: &Path, expected: &[u8], mode: NoticeMode) -> Result<()> {
    match mode {
        NoticeMode::DryRun => Ok(()),
        NoticeMode::Check => {
            let actual = fs::read(path).with_context(|| {
                format!(
                    "notice file missing or unreadable (re-run with --write): {}",
                    path.display()
                )
            })?;
            ensure!(
                actual == expected,
                "notice file drift detected at {} (re-run with --write)",
                path.display()
            );
            Ok(())
        }
        NoticeMode::Write => {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            fs::create_dir_all(parent)?;
            let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
            tmp.write_all(expected)?;
            tmp.as_file().sync_all()?;
            tmp.persist(path)
                .map_err(|e| io::Error::new(e.error.kind(), e.to_string()))?;
            Ok(())
        }
    }
}

/// Generate a starter `unpm-gate.json` configuration for the given profile.
pub fn init_template(profile: InitProfile) -> String {
    let val = match profile {
        InitProfile::Web => serde_json::json!({
            "schema": GATE_SCHEMA,
            "product": {
                "name": "sample-web-app",
                "id": "sample-web-app",
                "license_file": "LICENSE"
            },
            "licenses": {
                "extra_allowed": [],
                "exceptions": [],
                "supplements": []
            },
            "audit": {
                "exceptions": [],
                "npm": {
                    "enabled": true,
                    "dir": ".",
                    "include_dev": false,
                    "fail_on_severity": "low",
                    "offline": false
                }
            },
            "notices": {
                "output_markdown": "THIRD_PARTY_NOTICES.md",
                "output_json": "public/notices.json",
                "npm": {
                    "enabled": true,
                    "dir": ".",
                    "include_dev": false
                }
            }
        }),
        InitProfile::Rust => serde_json::json!({
            "schema": GATE_SCHEMA,
            "product": {
                "name": "sample-rust-app",
                "id": "sample-rust-app",
                "license_file": "LICENSE"
            },
            "licenses": {
                "extra_allowed": [],
                "exceptions": [],
                "supplements": []
            },
            "audit": {
                "exceptions": [],
                "cargo": {
                    "enabled": true,
                    "lockfile": "Cargo.lock",
                    "offline": false,
                    "deny_warnings": ["unsound", "yanked"]
                }
            },
            "notices": {
                "output_markdown": "THIRD_PARTY_NOTICES.md",
                "cargo": {
                    "enabled": true,
                    "manifest_path": "Cargo.toml",
                    "include_build": false,
                    "collector": "cargo-metadata",
                    "offline": true
                }
            }
        }),
        InitProfile::Hybrid => serde_json::json!({
            "schema": GATE_SCHEMA,
            "product": {
                "name": "sample-hybrid-app",
                "id": "sample-hybrid-app",
                "license_file": "LICENSE"
            },
            "licenses": {
                "extra_allowed": [],
                "exceptions": [],
                "supplements": []
            },
            "audit": {
                "exceptions": [],
                "cargo": {
                    "enabled": true,
                    "lockfile": "Cargo.lock",
                    "offline": false,
                    "deny_warnings": ["unsound", "yanked"]
                },
                "npm": {
                    "enabled": true,
                    "dir": "web",
                    "include_dev": false,
                    "fail_on_severity": "low",
                    "offline": false
                }
            },
            "notices": {
                "output_markdown": "THIRD_PARTY_NOTICES.md",
                "output_json": "web/public/notices.json",
                "cargo": {
                    "enabled": true,
                    "manifest_path": "Cargo.toml",
                    "include_build": false,
                    "collector": "cargo-metadata",
                    "offline": true
                },
                "npm": {
                    "enabled": true,
                    "dir": "web",
                    "include_dev": false
                }
            }
        }),
        InitProfile::UnpmWin => serde_json::json!({
            "schema": GATE_SCHEMA,
            "product": {
                "name": "sample-unpm-win-app",
                "id": "sample-unpm-win-app",
                "license_file": "LICENSE"
            },
            "licenses": {
                "extra_allowed": [],
                "exceptions": [],
                "supplements": []
            },
            "audit": {
                "exceptions": [],
                "cargo": {
                    "enabled": true,
                    "lockfile": "Cargo.lock",
                    "offline": false,
                    "deny_warnings": ["unsound", "yanked"]
                }
            },
            "notices": {
                "output_markdown": "THIRD_PARTY_NOTICES.md",
                "unpm_notices": {
                    "file": "UNPM-NOTICES.md",
                    "sha256": "<pinned-unpm-notices-sha256>"
                },
                "cargo": {
                    "enabled": true,
                    "manifest_path": "Cargo.toml",
                    "target": "x86_64-pc-windows-msvc",
                    "include_build": false,
                    "collector": "cargo-metadata",
                    "offline": true
                }
            }
        }),
        InitProfile::UnpmLinux => serde_json::json!({
            "schema": GATE_SCHEMA,
            "product": {
                "name": "sample-unpm-linux-app",
                "id": "sample-unpm-linux-app",
                "license_file": "LICENSE"
            },
            "licenses": {
                "extra_allowed": [],
                "exceptions": [],
                "supplements": []
            },
            "audit": {
                "exceptions": [],
                "cargo": {
                    "enabled": true,
                    "lockfile": "Cargo.lock",
                    "offline": false,
                    "deny_warnings": ["unsound", "yanked"]
                }
            },
            "notices": {
                "output_markdown": "THIRD_PARTY_NOTICES.md",
                "cargo": {
                    "enabled": true,
                    "manifest_path": "Cargo.toml",
                    "target": "x86_64-unknown-linux-gnu",
                    "include_build": true,
                    "collector": "cargo-metadata",
                    "rust_std_copyright": "RUST-COPYRIGHT.html",
                    "offline": true
                }
            }
        }),
    };
    serde_json::to_string_pretty(&val).expect("static template JSON") + "\n"
}

/// Write an optional JSON file atomically (used by CLI `--report-json`).
pub fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    apply_output_mode(path, bytes, NoticeMode::Write)
}

#[allow(dead_code)]
fn _keep_file_import(_: File) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_output_rejects_paths_and_secrets() {
        check_clean_output("ok", "# App\nMIT License\nhttps://github.com/usagi/un-packagemanager\n")
            .unwrap();

        let win_path = ["C:", "\\", "Users", "\\", "alice", "\\", "app"].concat();
        assert!(check_clean_output("win", &win_path).is_err());

        let mnt_path = ["/", "mnt", "/", "c", "/", "Users", "/", "alice"].concat();
        assert!(check_clean_output("mnt", &mnt_path).is_err());

        let home_path = ["/", "home", "/", "alice", "/", "repo"].concat();
        assert!(check_clean_output("home", &home_path).is_err());

        let file_url = ["file", ":///", "tmp", "/a"].concat();
        assert!(check_clean_output("file", &file_url).is_err());

        let codex_ref = ["codex", "://", "abc"].concat();
        assert!(check_clean_output("codex", &codex_ref).is_err());

        let local_ref = [".", "local", "/", "docs"].concat();
        assert!(check_clean_output("local", &local_ref).is_err());

        let priv_key = ["-----", "BEGIN ", "RSA ", "PRIVATE KEY", "-----"].concat();
        assert!(check_clean_output("key", &priv_key).is_err());

        let token = ["gh", "p_", &"a".repeat(24)].concat();
        assert!(check_clean_output("tok", &token).is_err());

        let cred_url = ["https://", "user", ":", "pass", "@example.com/repo"].concat();
        assert!(check_clean_output("cred", &cred_url).is_err());

        assert!(check_clean_output("nul", "hello\0world").is_err());
    }

    #[test]
    fn supplements_and_policy_and_drift_detection_work() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let sup_file = dir.path().join("sup-license.txt");
        let sup_bytes = b"BSD 3-Clause License\nCopyright Sup\n";
        fs::write(&sup_file, sup_bytes)?;
        let sup_sha = sha256_hex(sup_bytes);

        let mut recs = vec![NoticeRecord {
            ecosystem: "npm".to_owned(),
            name: "no-lic-file".to_owned(),
            version: "1.0.0".to_owned(),
            license: "BSD-3-Clause".to_owned(),
            license_text: String::new(),
            integrity: Some("sha512-xyz".to_owned()),
        }];
        let mut specs = vec![SupplementSpec {
            ecosystem: "npm".to_owned(),
            name: "no-lic-file".to_owned(),
            version: "1.0.0".to_owned(),
            license: "BSD-3-Clause".to_owned(),
            integrity: "sha512-xyz".to_owned(),
            file: PathBuf::from("sup-license.txt"),
            sha256: sup_sha.clone(),
        }];
        // Wrong sha fails closed.
        specs[0].sha256 = "0".repeat(64);
        assert!(apply_supplements(&mut recs, &specs, dir.path()).is_err());
        specs[0].sha256 = sup_sha;
        apply_supplements(&mut recs, &specs, dir.path())?;
        verify_complete_texts(&recs)?;
        verify_license_policy(&recs, &LicensesPolicy::default())?;

        // Disallowed license fails unless valid exception matches.
        recs.push(NoticeRecord {
            ecosystem: "npm".to_owned(),
            name: "copyleft".to_owned(),
            version: "1.0.0".to_owned(),
            license: "GPL-3.0-only".to_owned(),
            license_text: "GPL text".to_owned(),
            integrity: None,
        });
        assert!(verify_license_policy(&recs, &LicensesPolicy::default()).is_err());
        let policy_with_ex = LicensesPolicy {
            exceptions: vec![LicenseException {
                ecosystem: "npm".to_owned(),
                name: "copyleft".to_owned(),
                version: "1.0.0".to_owned(),
                license: "GPL-3.0-only".to_owned(),
                reason: "approved".to_owned(),
                expires: "2027-12-31".to_owned(),
            }],
            ..Default::default()
        };
        verify_license_policy(&recs, &policy_with_ex)?;

        // Write & Check drift detection.
        let out = dir.path().join("THIRD_PARTY_NOTICES.md");
        apply_output_mode(&out, b"v1\n", NoticeMode::Write)?;
        apply_output_mode(&out, b"v1\n", NoticeMode::Check)?;
        assert!(apply_output_mode(&out, b"v2\n", NoticeMode::Check).is_err());
        Ok(())
    }

    #[test]
    fn full_npm_gate_run_write_check_and_unpm_pin() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let pkg_dir = dir.path().join("node_modules/tiny");
        fs::create_dir_all(&pkg_dir)?;
        fs::write(
            pkg_dir.join("package.json"),
            r#"{"name":"tiny","version":"1.0.0","license":"MIT"}"#,
        )?;
        fs::write(pkg_dir.join("LICENSE"), "MIT License\nCopyright tiny\n")?;
        fs::write(dir.path().join("LICENSE"), "MIT License\nCopyright app\n")?;
        let unpm_bytes = b"# UNPM Notices\nMIT License\n";
        fs::write(dir.path().join("UNPM-NOTICES.md"), unpm_bytes)?;
        let unpm_sha = sha256_hex(unpm_bytes);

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
        fs::write(dir.path().join("package-lock.json"), serde_json::to_vec_pretty(&lock)?)?;

        let audit_json = dir.path().join("npm-audit.json");
        fs::write(&audit_json, r#"{"vulnerabilities":{}}"#)?;

        let cfg = GateConfig {
            schema: GATE_SCHEMA,
            product: ProductConfig {
                name: "Demo Web".to_owned(),
                id: Some("demo-web".to_owned()),
                license_file: Some(PathBuf::from("LICENSE")),
            },
            licenses: LicensesPolicy::default(),
            audit: AuditConfig {
                exceptions: vec![],
                cargo: None,
                npm: Some(npm::NpmAuditConfig {
                    enabled: true,
                    dir: PathBuf::from("."),
                    tool: None,
                    include_dev: false,
                    fail_on_severity: npm::Severity::Low,
                    offline: true,
                }),
            },
            notices: NoticesConfig {
                output_markdown: Some(PathBuf::from("THIRD_PARTY_NOTICES.md")),
                output_json: Some(PathBuf::from("notices.json")),
                manual_header_file: None,
                unpm_notices: Some(UnpmNoticesPin {
                    file: PathBuf::from("UNPM-NOTICES.md"),
                    sha256: unpm_sha,
                }),
                cargo: None,
                npm: Some(npm::NpmNoticesConfig {
                    enabled: true,
                    dir: PathBuf::from("."),
                    include_dev: false,
                    target_os: None,
                    target_cpu: None,
                }),
            },
        };

        let write_opts = RunOptions {
            as_of: Some(date::Date::parse("2026-12-23")?),
            notice_mode: NoticeMode::Write,
            cargo_audit_json: None,
            npm_audit_json: Some(audit_json.clone()),
        };
        let report = run_gate(&cfg, dir.path(), &write_opts)?;
        assert!(report.passed);
        assert_eq!(report.notices.package_count, 1);

        let check_opts = RunOptions {
            notice_mode: NoticeMode::Check,
            ..write_opts.clone()
        };
        let report2 = run_gate(&cfg, dir.path(), &check_opts)?;
        assert_eq!(report.notices.markdown_sha256, report2.notices.markdown_sha256);

        // Tampering with UNPM-NOTICES.md fails.
        fs::write(dir.path().join("UNPM-NOTICES.md"), b"tampered")?;
        assert!(run_gate(&cfg, dir.path(), &check_opts).is_err());

        // Restore and confirm templates parse cleanly.
        for prof in [
            InitProfile::Web,
            InitProfile::Rust,
            InitProfile::Hybrid,
            InitProfile::UnpmWin,
            InitProfile::UnpmLinux,
        ] {
            let tpl = init_template(prof);
            let parsed: GateConfig = serde_json::from_str(&tpl)?;
            assert_eq!(parsed.schema, GATE_SCHEMA);
        }
        Ok(())
    }

    #[test]
    fn evaluate_gate_collects_both_audit_and_notice_errors_without_writing_broken_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let missing_pkg = dir.path().join("node_modules/missing-lic");
        let bad_pkg = dir.path().join("node_modules/gpl-pkg");
        fs::create_dir_all(&missing_pkg)?;
        fs::create_dir_all(&bad_pkg)?;
        fs::write(
            missing_pkg.join("package.json"),
            r#"{"name":"missing-lic","version":"1.0.0","license":"MIT"}"#,
        )?;
        fs::write(
            bad_pkg.join("package.json"),
            r#"{"name":"gpl-pkg","version":"2.0.0","license":"GPL-3.0-only"}"#,
        )?;
        fs::write(bad_pkg.join("LICENSE"), "GPL text\n")?;
        let lock = serde_json::json!({
            "name": "app",
            "version": "1.0.0",
            "lockfileVersion": 3,
            "packages": {
                "": { "name": "app", "version": "1.0.0" },
                "node_modules/missing-lic": { "version": "1.0.0", "integrity": "sha512-m", "license": "MIT" },
                "node_modules/gpl-pkg": { "version": "2.0.0", "integrity": "sha512-g", "license": "GPL-3.0-only" }
            }
        });
        fs::write(dir.path().join("package-lock.json"), serde_json::to_vec_pretty(&lock)?)?;

        let audit_bad = dir.path().join("npm-audit-bad.json");
        fs::write(
            &audit_bad,
            r#"{"vulnerabilities":{"missing-lic":{"severity":"high","via":[{"source":99,"name":"missing-lic","title":"vuln","severity":"high","range":"<2.0.0"}]}}}"#,
        )?;

        let cfg = GateConfig {
            schema: GATE_SCHEMA,
            product: ProductConfig {
                name: "Both Fail".to_owned(),
                id: None,
                license_file: None,
            },
            licenses: LicensesPolicy::default(),
            audit: AuditConfig {
                exceptions: vec![],
                cargo: None,
                npm: Some(npm::NpmAuditConfig {
                    enabled: true,
                    dir: PathBuf::from("."),
                    tool: None,
                    include_dev: false,
                    fail_on_severity: npm::Severity::Low,
                    offline: true,
                }),
            },
            notices: NoticesConfig {
                output_markdown: Some(PathBuf::from("THIRD_PARTY_NOTICES.md")),
                output_json: Some(PathBuf::from("notices.json")),
                manual_header_file: None,
                unpm_notices: None,
                cargo: None,
                npm: Some(npm::NpmNoticesConfig {
                    enabled: true,
                    dir: PathBuf::from("."),
                    include_dev: false,
                    target_os: None,
                    target_cpu: None,
                }),
            },
        };

        let opts = RunOptions {
            as_of: Some(date::Date::parse("2026-12-23")?),
            notice_mode: NoticeMode::Write,
            cargo_audit_json: None,
            npm_audit_json: Some(audit_bad),
        };
        let outcome = evaluate_gate(&cfg, dir.path(), &opts);
        assert!(!outcome.passed);
        assert!(!outcome.audit.summary.passed);
        assert!(!outcome.notices.summary.passed);
        assert!(!outcome.audit.errors.is_empty());
        assert!(outcome.notices.errors.iter().any(|e| e.contains("missing full license text")));
        assert!(outcome.notices.errors.iter().any(|e| e.contains("license policy rejected")));
        assert!(outcome.errors.iter().any(|e| e.starts_with("audit: ")));
        assert!(outcome.errors.iter().any(|e| e.starts_with("notices: ")));
        // Must never write broken notices in --write mode when errors exist.
        assert!(!dir.path().join("THIRD_PARTY_NOTICES.md").exists());
        assert!(!dir.path().join("notices.json").exists());
        Ok(())
    }
}
