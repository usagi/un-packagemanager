//! npm vulnerability audit and license notice collection.

use super::cargo::collect_license_files_in_dir;
use super::{AuditException, AuditFinding, NoticeRecord, is_audit_exempted, resolve_path};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn default_true() -> bool {
    true
}

fn default_dot() -> PathBuf {
    PathBuf::from(".")
}

/// Severity threshold for npm audit failures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info = 0,
    #[default]
    Low = 1,
    Moderate = 2,
    High = 3,
    Critical = 4,
}

impl Severity {
    fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "critical" => Self::Critical,
            "high" => Self::High,
            "moderate" => Self::Moderate,
            "low" => Self::Low,
            _ => Self::Info,
        }
    }
}

/// Configuration for `npm audit` vulnerability scanning.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NpmAuditConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_dot")]
    pub dir: PathBuf,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub include_dev: bool,
    #[serde(default)]
    pub fail_on_severity: Severity,
    #[serde(default)]
    pub offline: bool,
}

/// Configuration for npm license notice collection.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NpmNoticesConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_dot")]
    pub dir: PathBuf,
    #[serde(default)]
    pub include_dev: bool,
    #[serde(default)]
    pub target_os: Option<String>,
    #[serde(default)]
    pub target_cpu: Option<String>,
}

/// Result of running npm vulnerability audit.
#[derive(Clone, Debug)]
pub struct NpmAuditResult {
    pub findings: Vec<AuditFinding>,
    pub warnings: Vec<String>,
}

/// Run `npm audit` (or parse `override_json`) and evaluate findings against threshold & exceptions.
pub fn run_npm_audit(
    cfg: &NpmAuditConfig,
    base_dir: &Path,
    exceptions: &[AuditException],
    override_json: Option<&Path>,
) -> Result<NpmAuditResult> {
    let dir = resolve_path(base_dir, &cfg.dir);
    let lock = dir.join("package-lock.json");
    ensure!(
        fs::symlink_metadata(&lock)
            .with_context(|| format!("package-lock.json not found: {}", lock.display()))?
            .is_file(),
        "package-lock.json is not a regular file: {}",
        lock.display()
    );

    let raw_json = if let Some(json_path) = override_json {
        fs::read_to_string(json_path)
            .with_context(|| format!("failed to read npm audit JSON: {}", json_path.display()))?
    } else {
        if cfg.offline {
            bail!(
                "npm audit requires network access or an explicit --npm-audit-json report when offline = true"
            );
        }
        let default_tool = if cfg!(windows) { "npm.cmd" } else { "npm" };
        let tool = cfg.tool.as_deref().unwrap_or(default_tool);
        let mut cmd = Command::new(tool);
        cmd.current_dir(&dir)
            .args(["audit", "--json", "--package-lock-only"]);
        if !cfg.include_dev {
            cmd.arg("--omit=dev");
        }
        let out = cmd
            .output()
            .with_context(|| format!("failed to invoke {tool}"))?;
        let stdout =
            String::from_utf8(out.stdout).context("npm audit stdout is not valid UTF-8")?;
        if stdout.trim().is_empty() {
            bail!(
                "npm audit failed without JSON output (status {}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        if !out.status.success() && serde_json::from_str::<Value>(&stdout).is_err() {
            bail!(
                "npm audit failed (status {}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        stdout
    };

    parse_npm_audit_json(&raw_json, cfg.fail_on_severity, exceptions)
}

pub fn parse_npm_audit_json(
    raw_json: &str,
    threshold: Severity,
    exceptions: &[AuditException],
) -> Result<NpmAuditResult> {
    let raw_json = raw_json.strip_prefix('\u{feff}').unwrap_or(raw_json);
    let val: Value = serde_json::from_str(raw_json).context("invalid npm audit JSON report")?;
    ensure!(val.is_object(), "npm audit JSON root must be an object");
    if let Some(err) = val.get("error") {
        bail!("npm audit reported an error: {err}");
    }

    let mut findings = Vec::new();
    let mut warnings = Vec::new();
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();

    // npm v7+ format
    if let Some(vulns) = val.get("vulnerabilities").and_then(Value::as_object) {
        for (pkg_key, entry) in vulns {
            let Some(via) = entry.get("via").and_then(Value::as_array) else {
                continue;
            };
            let range = entry
                .get("range")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            for item in via {
                let Some(obj) = item.as_object() else {
                    continue;
                };
                let name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(pkg_key.as_str())
                    .to_owned();
                let url = obj.get("url").and_then(Value::as_str).unwrap_or("");
                let id = extract_ghsa(url).unwrap_or_else(|| {
                    if let Some(src) = obj.get("source").and_then(Value::as_u64) {
                        format!("NPM-{src}")
                    } else if let Some(src) = obj.get("source").and_then(Value::as_str) {
                        format!("NPM-{src}")
                    } else {
                        format!("NPM-{name}")
                    }
                });
                if !seen.insert((id.clone(), name.clone())) {
                    continue;
                }
                let sev_str = obj
                    .get("severity")
                    .and_then(Value::as_str)
                    .or_else(|| entry.get("severity").and_then(Value::as_str))
                    .unwrap_or("info");
                let sev = Severity::parse(sev_str);
                let title = obj
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let version = obj
                    .get("range")
                    .and_then(Value::as_str)
                    .unwrap_or(range.as_str())
                    .to_owned();

                if sev >= threshold {
                    let exempted = is_audit_exempted(exceptions, "npm", &id, &name);
                    findings.push(AuditFinding {
                        ecosystem: "npm".to_owned(),
                        id,
                        package: name,
                        version,
                        severity: sev_str.to_ascii_lowercase(),
                        title,
                        kind: "vulnerability".to_owned(),
                        exempted,
                    });
                } else {
                    warnings.push(format!("npm below threshold ({sev_str}): {id} ({name}) {title}"));
                }
            }
        }
    }

    // Legacy npm v6 format
    if let Some(advisories) = val.get("advisories").and_then(Value::as_object) {
        for (adv_key, obj) in advisories {
            let name = obj
                .get("module_name")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_owned();
            let id = obj
                .get("github_advisory_id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| obj.get("url").and_then(Value::as_str).and_then(extract_ghsa))
                .unwrap_or_else(|| format!("NPM-{adv_key}"));
            if !seen.insert((id.clone(), name.clone())) {
                continue;
            }
            let sev_str = obj
                .get("severity")
                .and_then(Value::as_str)
                .unwrap_or("info");
            let sev = Severity::parse(sev_str);
            let title = obj
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let version = obj
                .get("vulnerable_versions")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if sev >= threshold {
                let exempted = is_audit_exempted(exceptions, "npm", &id, &name);
                findings.push(AuditFinding {
                    ecosystem: "npm".to_owned(),
                    id,
                    package: name,
                    version,
                    severity: sev_str.to_ascii_lowercase(),
                    title,
                    kind: "vulnerability".to_owned(),
                    exempted,
                });
            } else {
                warnings.push(format!("npm below threshold ({sev_str}): {id} ({name}) {title}"));
            }
        }
    }

    Ok(NpmAuditResult { findings, warnings })
}

fn extract_ghsa(url: &str) -> Option<String> {
    let idx = url.find("GHSA-")?;
    let rest = &url[idx..];
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or(rest.len());
    let candidate = &rest[..end];
    if candidate.len() > 5 {
        Some(candidate.to_owned())
    } else {
        None
    }
}

fn matches_npm_platform(filters: &[Value], target: &str) -> bool {
    if filters.is_empty() {
        return true;
    }
    let mut has_positive = false;
    let mut matched_positive = false;
    for f in filters {
        let Some(s) = f.as_str() else {
            continue;
        };
        if let Some(neg) = s.strip_prefix('!') {
            if neg == target {
                return false;
            }
        } else {
            has_positive = true;
            if s == target {
                matched_positive = true;
            }
        }
    }
    !has_positive || matched_positive
}

fn pkg_name_from_lock_key(key: &str) -> &str {
    key.rsplit_once("node_modules/")
        .map(|(_, tail)| tail)
        .unwrap_or(key)
}

fn extract_license_string(val: Option<&Value>) -> String {
    match val {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Object(map)) => map
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned(),
        _ => String::new(),
    }
}

fn extract_legacy_licenses_array(val: Option<&Value>) -> String {
    let Some(Value::Array(items)) = val else {
        return String::new();
    };
    let mut parts = Vec::new();
    for item in items {
        let s = extract_license_string(Some(item));
        if !s.is_empty() {
            parts.push(s);
        }
    }
    parts.join(" AND ")
}

/// Collect npm license notices from `package-lock.json` and installed `node_modules`.
pub fn collect_npm_notices(cfg: &NpmNoticesConfig, base_dir: &Path) -> Result<Vec<NoticeRecord>> {
    let dir = resolve_path(base_dir, &cfg.dir);
    let lock_path = dir.join("package-lock.json");
    let raw = fs::read_to_string(&lock_path)
        .with_context(|| format!("failed to read package-lock.json: {}", lock_path.display()))?;
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let lock: Value =
        serde_json::from_str(raw).context("package-lock.json is not valid JSON")?;
    let lock_ver = lock
        .get("lockfileVersion")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    ensure!(
        lock_ver == 2 || lock_ver == 3,
        "unsupported package-lock.json lockfileVersion {lock_ver}; expected 2 or 3"
    );
    let packages = lock
        .get("packages")
        .and_then(Value::as_object)
        .context("package-lock.json missing \"packages\" object")?;

    let mut dedup: BTreeMap<(String, String), NoticeRecord> = BTreeMap::new();
    for (key, entry) in packages {
        if key.is_empty() {
            continue;
        }
        if entry.get("link").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let is_dev = entry.get("dev").and_then(Value::as_bool) == Some(true);
        if !cfg.include_dev && is_dev {
            continue;
        }
        if let Some(target_os) = &cfg.target_os
            && let Some(os_arr) = entry.get("os").and_then(Value::as_array)
            && !matches_npm_platform(os_arr, target_os)
        {
            continue;
        }
        if let Some(target_cpu) = &cfg.target_cpu
            && let Some(cpu_arr) = entry.get("cpu").and_then(Value::as_array)
            && !matches_npm_platform(cpu_arr, target_cpu)
        {
            continue;
        }

        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_else(|| pkg_name_from_lock_key(key))
            .to_owned();
        let expected_version = entry
            .get("version")
            .and_then(Value::as_str)
            .with_context(|| format!("lockfile entry {key:?} missing version"))?
            .to_owned();
        let integrity = entry
            .get("integrity")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let is_optional = entry.get("optional").and_then(Value::as_bool) == Some(true);

        let pkg_dir = dir.join(key);
        let pkg_json_path = pkg_dir.join("package.json");
        if !pkg_json_path.is_file() {
            if is_optional && !pkg_dir.exists() {
                continue;
            }
            bail!(
                "missing installed package {name}@{expected_version} at {}; run npm ci before running gate",
                pkg_dir.display()
            );
        }

        let pkg_raw = fs::read_to_string(&pkg_json_path)
            .with_context(|| format!("failed to read {}", pkg_json_path.display()))?;
        let pkg_raw = pkg_raw.strip_prefix('\u{feff}').unwrap_or(&pkg_raw);
        let pkg_json: Value = serde_json::from_str(pkg_raw)
            .with_context(|| format!("invalid JSON in {}", pkg_json_path.display()))?;
        let actual_version = pkg_json
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("");
        ensure!(
            actual_version == expected_version,
            "stale node_modules for {name}: lockfile has {expected_version}, installed has {actual_version}; run npm ci"
        );

        let mut license = extract_license_string(entry.get("license"));
        if license.is_empty() {
            license = extract_license_string(pkg_json.get("license"));
        }
        if license.is_empty() {
            license = extract_legacy_licenses_array(pkg_json.get("licenses"));
        }
        let license_text = collect_license_files_in_dir(&pkg_dir)?;

        let rec_key = (name.clone(), expected_version.clone());
        if let Some(existing) = dedup.get(&rec_key) {
            ensure!(
                existing.license == license,
                "inconsistent license for duplicate npm package {name}@{expected_version}: {:?} vs {:?}",
                existing.license,
                license
            );
            ensure!(
                existing.integrity == integrity,
                "inconsistent integrity for duplicate npm package {name}@{expected_version}"
            );
        } else {
            dedup.insert(
                rec_key,
                NoticeRecord {
                    ecosystem: "npm".to_owned(),
                    name,
                    version: expected_version,
                    license,
                    license_text,
                    integrity,
                },
            );
        }
    }

    Ok(dedup.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::date::Date;

    #[test]
    fn parses_npm_v7_and_v6_audit_json() -> Result<()> {
        let v7 = r#"{
  "vulnerabilities": {
    "wrapper": {
      "severity": "high",
      "via": ["bad-pkg"]
    },
    "bad-pkg": {
      "severity": "high",
      "range": "<1.2.3",
      "via": [
        {
          "source": 12345,
          "name": "bad-pkg",
          "title": "RCE",
          "url": "https://github.com/advisories/GHSA-aaaa-bbbb-cccc",
          "severity": "high",
          "range": "<1.2.3"
        },
        {
          "source": 67890,
          "name": "low-pkg",
          "title": "minor",
          "severity": "low",
          "range": "<2.0.0"
        }
      ]
    }
  }
}"#;
        let res = parse_npm_audit_json(v7, Severity::Moderate, &[])?;
        assert_eq!(res.findings.len(), 1);
        assert_eq!(res.findings[0].id, "GHSA-aaaa-bbbb-cccc");
        assert!(!res.findings[0].exempted);
        assert_eq!(res.warnings.len(), 1);

        let ex = vec![AuditException {
            ecosystem: "npm".to_owned(),
            id: "GHSA-aaaa-bbbb-cccc".to_owned(),
            package: Some("bad-pkg".to_owned()),
            reason: "not reachable".to_owned(),
            expires: Date::parse("2027-01-01")?.to_string(),
        }];
        let res2 = parse_npm_audit_json(v7, Severity::Low, &ex)?;
        assert_eq!(res2.findings.len(), 2);
        assert!(res2.findings.iter().find(|f| f.id == "GHSA-aaaa-bbbb-cccc").unwrap().exempted);
        assert!(!res2.findings.iter().find(|f| f.id == "NPM-67890").unwrap().exempted);

        let v6 = r#"{
  "advisories": {
    "42": {
      "module_name": "legacy-pkg",
      "github_advisory_id": "GHSA-1111-2222-3333",
      "severity": "critical",
      "title": "critical flaw",
      "vulnerable_versions": "<=0.5.0"
    }
  }
}"#;
        let res6 = parse_npm_audit_json(v6, Severity::High, &[])?;
        assert_eq!(res6.findings.len(), 1);
        assert_eq!(res6.findings[0].id, "GHSA-1111-2222-3333");
        Ok(())
    }

    #[test]
    fn collects_npm_notices_filters_dev_and_platform_and_detects_stale() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let ok_dir = dir.path().join("node_modules/good-pkg");
        fs::create_dir_all(&ok_dir)?;
        fs::write(
            ok_dir.join("package.json"),
            r#"{"name":"good-pkg","version":"1.0.0","license":"MIT"}"#,
        )?;
        fs::write(ok_dir.join("LICENSE"), "MIT License\nCopyright good\n")?;

        let scoped_dir = dir.path().join("node_modules/@scope/ui");
        fs::create_dir_all(&scoped_dir)?;
        fs::write(
            scoped_dir.join("package.json"),
            r#"{"name":"@scope/ui","version":"2.1.0","license":{"type":"ISC"}}"#,
        )?;
        fs::write(scoped_dir.join("LICENSE.md"), "ISC License\nCopyright scope\n")?;

        let lock = serde_json::json!({
            "name": "web-app",
            "version": "1.0.0",
            "lockfileVersion": 3,
            "packages": {
                "": { "name": "web-app", "version": "1.0.0" },
                "node_modules/good-pkg": {
                    "version": "1.0.0",
                    "integrity": "sha512-good",
                    "license": "MIT"
                },
                "node_modules/@scope/ui": {
                    "version": "2.1.0",
                    "integrity": "sha512-scope"
                },
                "node_modules/dev-pkg": {
                    "version": "0.1.0",
                    "dev": true,
                    "license": "MIT"
                },
                "node_modules/mac-only": {
                    "version": "1.0.0",
                    "os": ["darwin"],
                    "optional": true,
                    "license": "MIT"
                }
            }
        });
        fs::write(dir.path().join("package-lock.json"), serde_json::to_vec_pretty(&lock)?)?;

        let cfg = NpmNoticesConfig {
            enabled: true,
            dir: PathBuf::from("."),
            include_dev: false,
            target_os: Some("win32".to_owned()),
            target_cpu: Some("x64".to_owned()),
        };
        let recs = collect_npm_notices(&cfg, dir.path())?;
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0].name, "@scope/ui");
        assert_eq!(recs[0].license, "ISC");
        assert_eq!(recs[1].name, "good-pkg");
        assert_eq!(recs[1].integrity.as_deref(), Some("sha512-good"));

        // Stale installed version fails closed.
        fs::write(
            ok_dir.join("package.json"),
            r#"{"name":"good-pkg","version":"0.9.9","license":"MIT"}"#,
        )?;
        assert!(collect_npm_notices(&cfg, dir.path()).is_err());

        // Missing non-optional package fails closed.
        fs::remove_dir_all(&ok_dir)?;
        assert!(collect_npm_notices(&cfg, dir.path()).is_err());
        Ok(())
    }

    #[test]
    fn handles_bom_and_legacy_licenses_array() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let pkg_dir = dir.path().join("node_modules/old-pkg");
        fs::create_dir_all(&pkg_dir)?;
        fs::write(
            pkg_dir.join("package.json"),
            "\u{feff}{\"name\":\"old-pkg\",\"version\":\"0.5.0\",\"licenses\":[{\"type\":\"MIT\"},{\"type\":\"Apache-2.0\"}]}",
        )?;
        fs::write(pkg_dir.join("LICENSE"), "MIT and Apache-2.0\n")?;
        let lock = format!(
            "\u{feff}{}",
            serde_json::json!({
                "name": "app",
                "version": "1.0.0",
                "lockfileVersion": 3,
                "packages": {
                    "": { "name": "app", "version": "1.0.0" },
                    "node_modules/old-pkg": {
                        "version": "0.5.0",
                        "integrity": "sha512-old"
                    }
                }
            })
        );
        fs::write(dir.path().join("package-lock.json"), lock)?;
        let cfg = NpmNoticesConfig {
            enabled: true,
            dir: PathBuf::from("."),
            include_dev: false,
            target_os: None,
            target_cpu: None,
        };
        let recs = collect_npm_notices(&cfg, dir.path())?;
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].license, "MIT AND Apache-2.0");
        assert_eq!(recs[0].integrity.as_deref(), Some("sha512-old"));

        let audit = parse_npm_audit_json("\u{feff}{\"vulnerabilities\":{}}", Severity::Low, &[])?;
        assert!(audit.findings.is_empty());
        Ok(())
    }
}
