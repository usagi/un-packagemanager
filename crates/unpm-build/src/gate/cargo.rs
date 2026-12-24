//! Cargo vulnerability audit and license notice collection.

use super::{AuditException, AuditFinding, NoticeRecord, is_audit_exempted, normalize_text, resolve_path};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn default_true() -> bool {
    true
}

fn default_cargo_lock() -> PathBuf {
    PathBuf::from("Cargo.lock")
}

fn default_cargo_manifest() -> PathBuf {
    PathBuf::from("Cargo.toml")
}

fn default_deny_warnings() -> Vec<String> {
    vec!["unsound".to_owned(), "yanked".to_owned()]
}

/// Configuration for `cargo-audit` vulnerability scanning.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CargoAuditConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_cargo_lock")]
    pub lockfile: PathBuf,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub expected_version: Option<String>,
    #[serde(default)]
    pub offline: bool,
    #[serde(default)]
    pub db: Option<PathBuf>,
    #[serde(default = "default_deny_warnings")]
    pub deny_warnings: Vec<String>,
}

/// Collector backend for Cargo license metadata and texts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CargoCollector {
    #[default]
    CargoMetadata,
    ExtrudeLicenses,
}

/// Configuration for Cargo license notice collection.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CargoNoticesConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_cargo_manifest")]
    pub manifest_path: PathBuf,
    #[serde(default)]
    pub lockfile: Option<PathBuf>,
    #[serde(default)]
    pub package: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub include_build: bool,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub no_default_features: bool,
    #[serde(default)]
    pub all_features: bool,
    #[serde(default = "default_true")]
    pub include_proc_macro: bool,
    #[serde(default)]
    pub collector: CargoCollector,
    #[serde(default)]
    pub extrude_tool: Option<String>,
    #[serde(default)]
    pub extrude_version: Option<String>,
    #[serde(default)]
    pub build_messages_json: Option<PathBuf>,
    #[serde(default = "default_true")]
    pub workspace_license_fallback: bool,
    #[serde(default)]
    pub rust_std_copyright: Option<PathBuf>,
    #[serde(default = "default_true")]
    pub offline: bool,
}

/// Result of running Cargo vulnerability audit.
#[derive(Clone, Debug)]
pub struct CargoAuditResult {
    pub findings: Vec<AuditFinding>,
    pub warnings: Vec<String>,
}

/// Parse `[[package]]` entries from a `Cargo.lock` file into `(name, version) -> {checksums/sources}`.
pub fn parse_cargo_lock_checksums(lockfile: &Path) -> Result<BTreeMap<(String, String), BTreeSet<String>>> {
    let raw = fs::read_to_string(lockfile)
        .with_context(|| format!("failed to read Cargo.lock at {}", lockfile.display()))?;
    let mut map: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    let mut in_pkg = false;
    let mut name: Option<String> = None;
    let mut version: Option<String> = None;
    let mut checksum: Option<String> = None;
    let mut source: Option<String> = None;

    let flush = |map: &mut BTreeMap<(String, String), BTreeSet<String>>,
                 name: &mut Option<String>,
                 version: &mut Option<String>,
                 checksum: &mut Option<String>,
                 source: &mut Option<String>| {
        let c = checksum.take();
        let s = source.take();
        if let (Some(n), Some(v)) = (name.take(), version.take()) {
            let entry = map.entry((n, v)).or_default();
            if let Some(c) = c {
                entry.insert(c);
            } else if let Some(s) = s {
                entry.insert(s);
            }
        } else {
            name.take();
            version.take();
        }
    };

    for line in raw.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if in_pkg {
                flush(&mut map, &mut name, &mut version, &mut checksum, &mut source);
            }
            in_pkg = t == "[[package]]";
            continue;
        }
        if !in_pkg || t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            let key = k.trim();
            let val = unquote_toml_string(v.trim());
            match key {
                "name" => name = val,
                "version" => version = val,
                "checksum" => checksum = val,
                "source" => source = val,
                _ => {}
            }
        }
    }
    if in_pkg {
        flush(&mut map, &mut name, &mut version, &mut checksum, &mut source);
    }
    Ok(map)
}

fn unquote_toml_string(raw: &str) -> Option<String> {
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        serde_json::from_str::<String>(raw).ok()
    } else if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        Some(raw[1..raw.len() - 1].to_owned())
    } else {
        None
    }
}

/// Run `cargo-audit` (or parse `override_json`) and evaluate findings against exceptions.
pub fn run_cargo_audit(
    cfg: &CargoAuditConfig,
    base_dir: &Path,
    exceptions: &[AuditException],
    override_json: Option<&Path>,
) -> Result<CargoAuditResult> {
    let lockfile = resolve_path(base_dir, &cfg.lockfile);
    let meta = fs::symlink_metadata(&lockfile)
        .with_context(|| format!("Cargo.lock not found: {}", lockfile.display()))?;
    ensure!(meta.is_file(), "Cargo.lock is not a regular file: {}", lockfile.display());

    let raw_json = if let Some(json_path) = override_json {
        fs::read_to_string(json_path)
            .with_context(|| format!("failed to read cargo-audit JSON: {}", json_path.display()))?
    } else {
        let tool = cfg.tool.as_deref().unwrap_or("cargo-audit");
        if let Some(expected) = &cfg.expected_version {
            let out = Command::new(tool)
                .arg("--version")
                .output()
                .with_context(|| format!("failed to invoke {tool} --version"))?;
            ensure!(
                out.status.success(),
                "{tool} --version failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
            let actual = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            ensure!(
                actual == *expected || actual.ends_with(&format!(" {expected}")),
                "unexpected {tool} version: got {actual:?}, expected {expected:?}"
            );
        }

        let mut cmd = Command::new(tool);
        let stem = Path::new(tool)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(tool)
            .to_ascii_lowercase();
        if stem == "cargo-audit" || stem == "cargo" {
            cmd.arg("audit");
        }
        cmd.arg("--json").arg("--file").arg(&lockfile);
        if cfg.offline {
            cmd.arg("--no-fetch");
        }
        if let Some(db) = &cfg.db {
            cmd.arg("--db").arg(resolve_path(base_dir, db));
        }

        let out = cmd
            .output()
            .with_context(|| format!("failed to invoke {tool}"))?;
        let stdout = String::from_utf8(out.stdout)
            .context("cargo-audit stdout is not valid UTF-8")?;
        if stdout.trim().is_empty() {
            bail!(
                "cargo-audit failed without JSON output (status {}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        if !out.status.success() && serde_json::from_str::<Value>(&stdout).is_err() {
            bail!(
                "cargo-audit failed (status {}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        stdout
    };

    parse_cargo_audit_json(&raw_json, &cfg.deny_warnings, exceptions)
}

pub fn parse_cargo_audit_json(
    raw_json: &str,
    deny_warnings: &[String],
    exceptions: &[AuditException],
) -> Result<CargoAuditResult> {
    let raw_json = raw_json.strip_prefix('\u{feff}').unwrap_or(raw_json);
    let val: Value = serde_json::from_str(raw_json).context("invalid cargo-audit JSON report")?;
    ensure!(val.is_object(), "cargo-audit JSON root must be an object");

    let deny_set: BTreeSet<String> = deny_warnings
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();

    let mut findings = Vec::new();
    let mut warnings = Vec::new();

    if let Some(list) = val
        .get("vulnerabilities")
        .and_then(|v| v.get("list"))
        .and_then(Value::as_array)
    {
        for item in list {
            let advisory = item.get("advisory").context("vulnerability missing advisory")?;
            let pkg = item.get("package").context("vulnerability missing package")?;
            let id = advisory
                .get("id")
                .and_then(Value::as_str)
                .context("advisory missing id")?
                .to_owned();
            let title = advisory
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let package = pkg
                .get("name")
                .and_then(Value::as_str)
                .context("package missing name")?
                .to_owned();
            let version = pkg
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let exempted = is_audit_exempted(exceptions, "cargo", &id, &package);
            findings.push(AuditFinding {
                ecosystem: "cargo".to_owned(),
                id,
                package,
                version,
                severity: "vulnerability".to_owned(),
                title,
                kind: "vulnerability".to_owned(),
                exempted,
            });
        }
    }

    if let Some(warn_obj) = val.get("warnings").and_then(Value::as_object) {
        for (kind, entries) in warn_obj {
            let Some(arr) = entries.as_array() else {
                continue;
            };
            let is_denied = deny_set.contains(&kind.to_ascii_lowercase());
            for item in arr {
                let pkg = item.get("package");
                let package = pkg
                    .and_then(|p| p.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_owned();
                let version = pkg
                    .and_then(|p| p.get("version"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let advisory = item.get("advisory");
                let id = advisory
                    .and_then(|a| a.get("id"))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("WARNING-{}-{}", kind.to_ascii_uppercase(), package));
                let title = advisory
                    .and_then(|a| a.get("title"))
                    .and_then(Value::as_str)
                    .unwrap_or(kind.as_str())
                    .to_owned();

                if is_denied {
                    let exempted = is_audit_exempted(exceptions, "cargo", &id, &package);
                    findings.push(AuditFinding {
                        ecosystem: "cargo".to_owned(),
                        id,
                        package,
                        version,
                        severity: kind.clone(),
                        title,
                        kind: kind.clone(),
                        exempted,
                    });
                } else {
                    warnings.push(format!("cargo {kind}: {id} ({package} {version}) {title}"));
                }
            }
        }
    }

    Ok(CargoAuditResult { findings, warnings })
}

/// Collect Cargo license notices and optionally cross-check built artifacts.
pub fn collect_cargo_notices(
    cfg: &CargoNoticesConfig,
    base_dir: &Path,
) -> Result<(Vec<NoticeRecord>, Option<PathBuf>)> {
    let manifest_path = resolve_path(base_dir, &cfg.manifest_path);
    ensure!(
        fs::symlink_metadata(&manifest_path)
            .with_context(|| format!("Cargo manifest not found: {}", manifest_path.display()))?
            .is_file(),
        "Cargo manifest is not a regular file: {}",
        manifest_path.display()
    );
    let manifest_dir = manifest_path
        .parent()
        .context("manifest_path has no parent directory")?;
    let lock_path = match &cfg.lockfile {
        Some(p) => resolve_path(base_dir, p),
        None => find_cargo_lock(manifest_dir)?,
    };
    let checksums = parse_cargo_lock_checksums(&lock_path)?;

    let (mut records, root_names) = match cfg.collector {
        CargoCollector::CargoMetadata => collect_via_metadata(cfg, &manifest_path, &checksums)?,
        CargoCollector::ExtrudeLicenses => collect_via_extrude(cfg, manifest_dir, &checksums)?,
    };

    if let Some(messages_path) = &cfg.build_messages_json {
        let p = resolve_path(base_dir, messages_path);
        verify_build_messages(&p, &records, &root_names)?;
    }

    let std_copyright = if let Some(p) = &cfg.rust_std_copyright {
        let resolved = resolve_path(base_dir, p);
        let meta = fs::symlink_metadata(&resolved)
            .with_context(|| format!("rust_std_copyright not found: {}", resolved.display()))?;
        ensure!(
            meta.is_file() && meta.len() > 0,
            "rust_std_copyright must be a non-empty regular file: {}",
            resolved.display()
        );
        Some(resolved)
    } else {
        None
    };

    records.sort_by(|a, b| (&a.ecosystem, &a.name, &a.version).cmp(&(&b.ecosystem, &b.name, &b.version)));
    Ok((records, std_copyright))
}

fn find_cargo_lock(start_dir: &Path) -> Result<PathBuf> {
    let mut dir = Some(start_dir);
    while let Some(d) = dir {
        let candidate = d.join("Cargo.lock");
        if candidate.is_file() {
            return Ok(candidate);
        }
        dir = d.parent();
    }
    bail!("could not locate Cargo.lock starting from {}", start_dir.display());
}

/// Parse `cargo tree --prefix none --format "{p}"` output into unique `(name, version)` pairs.
pub fn parse_cargo_tree_output(stdout: &str) -> BTreeSet<(String, String)> {
    let mut set = BTreeSet::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('[') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(name) = parts.next() else {
            continue;
        };
        let Some(raw_ver) = parts.next() else {
            continue;
        };
        let version = raw_ver.strip_prefix('v').unwrap_or(raw_ver);
        if !name.is_empty() && !version.is_empty() {
            set.insert((name.to_owned(), version.to_owned()));
        }
    }
    set
}

fn run_cargo_tree(cfg: &CargoNoticesConfig, manifest_path: &Path) -> Result<BTreeSet<(String, String)>> {
    let mut cmd = Command::new("cargo");
    cmd.args(["tree", "--locked", "--manifest-path"])
        .arg(manifest_path)
        .args(["--prefix", "none", "--format", "{p}"]);
    if cfg.offline {
        cmd.arg("--offline");
    }
    if let Some(pkg) = &cfg.package {
        cmd.args(["-p", pkg]);
    }
    if let Some(target) = &cfg.target {
        cmd.args(["--target", target]);
    }
    let edges = match (cfg.include_build, cfg.include_proc_macro) {
        (false, true) => "normal",
        (true, true) => "normal,build",
        (false, false) => "normal,no-proc-macro",
        (true, false) => "normal,build,no-proc-macro",
    };
    cmd.args(["-e", edges]);
    if cfg.no_default_features {
        cmd.arg("--no-default-features");
    }
    if cfg.all_features {
        cmd.arg("--all-features");
    }
    if !cfg.features.is_empty() {
        cmd.args(["--features", &cfg.features.join(",")]);
    }
    let out = cmd.output().context("failed to run cargo tree")?;
    ensure!(
        out.status.success(),
        "cargo tree failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let stdout = String::from_utf8(out.stdout).context("cargo tree stdout is not valid UTF-8")?;
    Ok(parse_cargo_tree_output(&stdout))
}

fn collect_via_metadata(
    cfg: &CargoNoticesConfig,
    manifest_path: &Path,
    checksums: &BTreeMap<(String, String), BTreeSet<String>>,
) -> Result<(Vec<NoticeRecord>, BTreeSet<(String, String)>)> {
    let active_pkgs = run_cargo_tree(cfg, manifest_path)?;

    let mut cmd = Command::new("cargo");
    cmd.args(["metadata", "--locked", "--format-version", "1", "--manifest-path"])
        .arg(manifest_path);
    if cfg.offline {
        cmd.arg("--offline");
    }
    if let Some(target) = &cfg.target {
        cmd.args(["--filter-platform", target]);
    }
    if cfg.no_default_features {
        cmd.arg("--no-default-features");
    }
    if cfg.all_features {
        cmd.arg("--all-features");
    }
    if !cfg.features.is_empty() {
        cmd.args(["--features", &cfg.features.join(",")]);
    }
    let out = cmd.output().context("failed to run cargo metadata")?;
    ensure!(
        out.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let meta: Value = serde_json::from_slice(&out.stdout).context("invalid cargo metadata JSON")?;
    collect_from_metadata_value(&meta, cfg, checksums, Some(&active_pkgs))
}

fn collect_from_metadata_value(
    meta: &Value,
    cfg: &CargoNoticesConfig,
    checksums: &BTreeMap<(String, String), BTreeSet<String>>,
    active_filter: Option<&BTreeSet<(String, String)>>,
) -> Result<(Vec<NoticeRecord>, BTreeSet<(String, String)>)> {
    let workspace_root = PathBuf::from(
        meta.get("workspace_root")
            .and_then(Value::as_str)
            .context("cargo metadata missing workspace_root")?,
    );
    let packages = meta
        .get("packages")
        .and_then(Value::as_array)
        .context("cargo metadata missing packages")?;
    let mut pkg_by_id: BTreeMap<&str, &Value> = BTreeMap::new();
    for p in packages {
        if let Some(id) = p.get("id").and_then(Value::as_str) {
            pkg_by_id.insert(id, p);
        }
    }

    let workspace_members: BTreeSet<&str> = meta
        .get("workspace_members")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();

    let resolve = meta
        .get("resolve")
        .context("cargo metadata missing resolve graph")?;
    let nodes = resolve
        .get("nodes")
        .and_then(Value::as_array)
        .context("cargo metadata resolve missing nodes")?;
    let mut node_by_id: BTreeMap<&str, &Value> = BTreeMap::new();
    for n in nodes {
        if let Some(id) = n.get("id").and_then(Value::as_str) {
            node_by_id.insert(id, n);
        }
    }

    let mut roots: Vec<&str> = Vec::new();
    if let Some(pkg_name) = &cfg.package {
        for &id in &workspace_members {
            if let Some(p) = pkg_by_id.get(id)
                && p.get("name").and_then(Value::as_str) == Some(pkg_name.as_str())
            {
                roots.push(id);
            }
        }
        ensure!(!roots.is_empty(), "package {pkg_name:?} not found in workspace members");
    } else if let Some(root_id) = resolve.get("root").and_then(Value::as_str) {
        roots.push(root_id);
    } else {
        roots.extend(workspace_members.iter().copied());
    }

    let root_set: BTreeSet<&str> = roots.iter().copied().collect();
    let mut root_names = BTreeSet::new();
    for &id in &root_set {
        if let Some(p) = pkg_by_id.get(id)
            && let (Some(n), Some(v)) = (
                p.get("name").and_then(Value::as_str),
                p.get("version").and_then(Value::as_str),
            )
        {
            root_names.insert((n.to_owned(), v.to_owned()));
        }
    }

    let selected_ids: Vec<&str> = if let Some(active) = active_filter {
        let mut chosen: BTreeMap<(String, String), (&str, bool)> = BTreeMap::new();
        for p in packages {
            let (Some(id), Some(name), Some(version)) = (
                p.get("id").and_then(Value::as_str),
                p.get("name").and_then(Value::as_str),
                p.get("version").and_then(Value::as_str),
            ) else {
                continue;
            };
            let key = (name.to_owned(), version.to_owned());
            if root_names.contains(&key) || !active.contains(&key) {
                continue;
            }
            let in_resolve = node_by_id.contains_key(id);
            chosen
                .entry(key)
                .and_modify(|cur| {
                    if !cur.1 && in_resolve {
                        *cur = (id, true);
                    }
                })
                .or_insert((id, in_resolve));
        }
        chosen.into_values().map(|(id, _)| id).collect()
    } else {
        let mut visited: BTreeSet<&str> = BTreeSet::new();
        let mut queue: VecDeque<&str> = roots.into_iter().collect();
        while let Some(id) = queue.pop_front() {
            if !visited.insert(id) {
                continue;
            }
            let Some(node) = node_by_id.get(id) else {
                continue;
            };
            if let Some(deps) = node.get("deps").and_then(Value::as_array) {
                for dep in deps {
                    let Some(dep_pkg) = dep.get("pkg").and_then(Value::as_str) else {
                        continue;
                    };
                    if dep_is_included(dep, cfg.include_build) {
                        queue.push_back(dep_pkg);
                    }
                }
            } else if let Some(dep_ids) = node.get("dependencies").and_then(Value::as_array) {
                for d in dep_ids {
                    if let Some(dep_pkg) = d.as_str() {
                        queue.push_back(dep_pkg);
                    }
                }
            }
        }
        visited.into_iter().filter(|id| !root_set.contains(id)).collect()
    };

    let workspace_license_text = if cfg.workspace_license_fallback {
        let p = workspace_root.join("LICENSE");
        if p.is_file() {
            fs::read_to_string(&p).ok().map(|s| normalize_text(&s))
        } else {
            None
        }
    } else {
        None
    };

    let mut records = Vec::new();
    for id in selected_ids {
        let pkg = pkg_by_id
            .get(id)
            .with_context(|| format!("missing package entry for {id}"))?;
        let name = pkg
            .get("name")
            .and_then(Value::as_str)
            .context("package missing name")?
            .to_owned();
        let version = pkg
            .get("version")
            .and_then(Value::as_str)
            .context("package missing version")?
            .to_owned();
        let license = pkg
            .get("license")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        let pkg_manifest = PathBuf::from(
            pkg.get("manifest_path")
                .and_then(Value::as_str)
                .context("package missing manifest_path")?,
        );
        let pkg_dir = pkg_manifest
            .parent()
            .context("package manifest_path has no parent")?;

        let mut text = read_package_license_text(pkg, pkg_dir)?;
        let is_local_path = pkg.get("source").is_none_or(Value::is_null);
        if text.is_empty() && cfg.workspace_license_fallback && is_local_path {
            for ancestor in pkg_dir.ancestors().skip(1).take(3) {
                if ancestor.join("Cargo.toml").is_file()
                    && ancestor.join("LICENSE").is_file()
                    && let Ok(parent_lic) = fs::read_to_string(ancestor.join("LICENSE"))
                {
                    text = normalize_text(&parent_lic);
                    break;
                }
            }
            if text.is_empty()
                && (workspace_members.contains(id) || is_local_path)
                && let Some(ws_text) = &workspace_license_text
            {
                text = ws_text.clone();
            }
        }

        let integrity = checksums
            .get(&(name.clone(), version.clone()))
            .and_then(|s| if s.len() == 1 { s.iter().next().cloned() } else { None });

        records.push(NoticeRecord {
            ecosystem: "cargo".to_owned(),
            name,
            version,
            license,
            license_text: text,
            integrity,
        });
    }

    Ok((records, root_names))
}

fn dep_is_included(dep: &Value, include_build: bool) -> bool {
    let Some(kinds) = dep.get("dep_kinds").and_then(Value::as_array) else {
        return true;
    };
    if kinds.is_empty() {
        return true;
    }
    kinds.iter().any(|k| match k.get("kind").and_then(Value::as_str) {
        None => true,
        Some("build") => include_build,
        Some("dev") => false,
        _ => false,
    })
}

fn read_package_license_text(pkg: &Value, pkg_dir: &Path) -> Result<String> {
    if let Some(rel) = pkg.get("license_file").and_then(Value::as_str) {
        let p = pkg_dir.join(rel);
        if p.is_file() {
            let content = fs::read_to_string(&p)
                .with_context(|| format!("failed to read license_file {}", p.display()))?;
            let norm = normalize_text(&content);
            if !norm.is_empty() {
                return Ok(norm);
            }
        }
    }
    collect_license_files_in_dir(pkg_dir)
}

/// Collect regular license/notice files directly inside `dir`, sorted deterministically.
pub(crate) fn collect_license_files_in_dir(dir: &Path) -> Result<String> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Ok(String::new());
    };
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for entry in rd {
        let entry = entry?;
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("license")
            || lower.starts_with("licence")
            || lower.starts_with("copying")
            || lower.starts_with("notice")
        {
            files.push((lower, path));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut chunks = Vec::new();
    for (_, path) in files {
        let bytes = fs::read(&path)
            .with_context(|| format!("failed to read license file {}", path.display()))?;
        let text = String::from_utf8_lossy(&bytes);
        let norm = normalize_text(&text);
        if !norm.is_empty() {
            chunks.push(norm);
        }
    }
    Ok(chunks.join("\n\n"))
}

fn collect_via_extrude(
    cfg: &CargoNoticesConfig,
    manifest_dir: &Path,
    checksums: &BTreeMap<(String, String), BTreeSet<String>>,
) -> Result<(Vec<NoticeRecord>, BTreeSet<(String, String)>)> {
    let tool = cfg.extrude_tool.as_deref().unwrap_or("extrude-licenses");
    if let Some(expected) = &cfg.extrude_version {
        let out = Command::new(tool)
            .arg("--version")
            .output()
            .with_context(|| format!("failed to invoke {tool} --version"))?;
        ensure!(
            out.status.success(),
            "{tool} --version failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        let actual = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        ensure!(
            actual == *expected || actual == format!("extrude-licenses {expected}"),
            "unexpected {tool} version: got {actual:?}, expected {expected:?}"
        );
    }

    let mut cmd = Command::new(tool);
    cmd.arg("-p").arg(manifest_dir).arg("--frozen").args(["-P", "json"]);
    if let Some(target) = &cfg.target {
        cmd.args(["--target", target]);
    }
    if cfg.include_build {
        cmd.arg("--include-build");
    }
    let out = cmd.output().with_context(|| format!("failed to invoke {tool}"))?;
    ensure!(
        out.status.success(),
        "{tool} failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let rows: Vec<Value> = serde_json::from_slice(&out.stdout)
        .with_context(|| format!("invalid JSON output from {tool}"))?;
    let mut records = Vec::new();
    for row in rows {
        let name = row
            .get("name")
            .and_then(Value::as_str)
            .context("extrude-licenses row missing name")?
            .to_owned();
        let version = row
            .get("version")
            .and_then(Value::as_str)
            .context("extrude-licenses row missing version")?
            .to_owned();
        let license = row
            .get("license")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        let license_text = row
            .get("license_text")
            .and_then(Value::as_str)
            .map(normalize_text)
            .unwrap_or_default();
        ensure!(
            !license_text.contains("Full license text not bundled"),
            "incomplete license text reported for {name}@{version}"
        );
        let integrity = checksums
            .get(&(name.clone(), version.clone()))
            .and_then(|s| if s.len() == 1 { s.iter().next().cloned() } else { None });
        records.push(NoticeRecord {
            ecosystem: "cargo".to_owned(),
            name,
            version,
            license,
            license_text,
            integrity,
        });
    }
    Ok((records, BTreeSet::new()))
}

/// Cross-check newline-delimited Cargo `--message-format=json` output against collected notices.
pub fn verify_build_messages(
    messages_path: &Path,
    records: &[NoticeRecord],
    root_names: &BTreeSet<(String, String)>,
) -> Result<()> {
    let raw = fs::read_to_string(messages_path)
        .with_context(|| format!("failed to read build messages {}", messages_path.display()))?;
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let found: BTreeSet<(&str, &str)> = records
        .iter()
        .map(|r| (r.name.as_str(), r.version.as_str()))
        .collect();
    let mut missing = BTreeSet::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = serde_json::from_str(trimmed)
            .context("invalid JSON line in build_messages_json")?;
        if msg.get("reason").and_then(Value::as_str) != Some("compiler-artifact") {
            continue;
        }
        let Some(pkg_id) = msg.get("package_id").and_then(Value::as_str) else {
            continue;
        };
        if let Some((name, version)) = parse_package_id(pkg_id) {
            if root_names.contains(&(name.clone(), version.clone())) {
                continue;
            }
            if !found.contains(&(name.as_str(), version.as_str())) {
                missing.insert(format!("{name}@{version}"));
            }
        }
    }
    if !missing.is_empty() {
        let list: Vec<String> = missing.into_iter().collect();
        bail!(
            "built Cargo artifacts missing from collected notices: {}",
            list.join(", ")
        );
    }
    Ok(())
}

fn parse_package_id(pkg_id: &str) -> Option<(String, String)> {
    // Handles Cargo v2 IDs (`registry+...#name@ver`, `path+file:///...#name@ver`, `path+file:///...#ver`)
    // and legacy v1 IDs (`name ver (registry+...)`).
    if let Some((_, frag)) = pkg_id.rsplit_once('#') {
        if let Some((n, v)) = frag.split_once('@') {
            return Some((n.to_owned(), v.to_owned()));
        }
        return None;
    }
    let mut parts = pkg_id.split_whitespace();
    let name = parts.next()?;
    let version = parts.next()?;
    Some((name.to_owned(), version.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::date::Date;

    #[test]
    fn parses_cargo_lock_checksums_correctly() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let lock = dir.path().join("Cargo.lock");
        fs::write(
            &lock,
            r#"
version = 4

[[package]]
name = "alpha"
version = "1.2.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "deadbeef"

[[package]]
name = "local-crate"
version = "0.1.0"
"#,
        )?;
        let map = parse_cargo_lock_checksums(&lock)?;
        assert_eq!(
            map.get(&("alpha".to_owned(), "1.2.3".to_owned()))
                .unwrap()
                .iter()
                .next()
                .unwrap(),
            "deadbeef"
        );
        assert!(map
            .get(&("local-crate".to_owned(), "0.1.0".to_owned()))
            .unwrap()
            .is_empty());
        Ok(())
    }

    #[test]
    fn parses_cargo_audit_json_with_warnings_and_exceptions() -> Result<()> {
        let json = r#"{
  "vulnerabilities": {
    "list": [
      {
        "advisory": { "id": "RUSTSEC-2026-0001", "title": "bad bug" },
        "package": { "name": "vuln-crate", "version": "0.1.0" }
      }
    ]
  },
  "warnings": {
    "unsound": [
      {
        "advisory": { "id": "RUSTSEC-2026-0002", "title": "unsound api" },
        "package": { "name": "unsound-crate", "version": "0.2.0" }
      }
    ],
    "unmaintained": [
      {
        "advisory": { "id": "RUSTSEC-2026-0003", "title": "old crate" },
        "package": { "name": "old-crate", "version": "1.0.0" }
      }
    ]
  }
}"#;
        let deny = default_deny_warnings();
        let res = parse_cargo_audit_json(json, &deny, &[])?;
        assert_eq!(res.findings.len(), 2);
        assert!(res.findings.iter().all(|f| !f.exempted));
        assert_eq!(res.warnings.len(), 1);
        assert!(res.warnings[0].contains("RUSTSEC-2026-0003"));

        let ex = vec![AuditException {
            ecosystem: "cargo".to_owned(),
            id: "RUSTSEC-2026-0001".to_owned(),
            package: Some("vuln-crate".to_owned()),
            reason: "mitigated".to_owned(),
            expires: Date::parse("2027-01-01")?.to_string(),
        }];
        let res2 = parse_cargo_audit_json(json, &deny, &ex)?;
        assert!(res2.findings.iter().find(|f| f.id == "RUSTSEC-2026-0001").unwrap().exempted);
        assert!(!res2.findings.iter().find(|f| f.id == "RUSTSEC-2026-0002").unwrap().exempted);
        Ok(())
    }

    #[test]
    fn collects_metadata_excluding_dev_and_checks_build_messages() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root_lic = dir.path().join("LICENSE");
        fs::write(&root_lic, "MIT License\nCopyright root\n")?;
        let dep_dir = dir.path().join("dep");
        fs::create_dir(&dep_dir)?;
        fs::write(dep_dir.join("LICENSE-MIT"), "MIT License\nCopyright dep\n")?;
        let member_dir = dir.path().join("sub");
        fs::create_dir(&member_dir)?;

        let meta = serde_json::json!({
            "workspace_root": dir.path().to_string_lossy(),
            "workspace_members": ["app-id", "sub-id"],
            "packages": [
                {
                    "id": "app-id",
                    "name": "app",
                    "version": "1.0.0",
                    "license": "MIT",
                    "manifest_path": dir.path().join("Cargo.toml").to_string_lossy()
                },
                {
                    "id": "dep-id",
                    "name": "dep",
                    "version": "2.0.0",
                    "license": "MIT",
                    "manifest_path": dep_dir.join("Cargo.toml").to_string_lossy()
                },
                {
                    "id": "sub-id",
                    "name": "sub",
                    "version": "0.1.0",
                    "license": "MIT",
                    "manifest_path": member_dir.join("Cargo.toml").to_string_lossy()
                },
                {
                    "id": "dev-id",
                    "name": "dev-only",
                    "version": "0.9.0",
                    "license": "GPL-3.0-only",
                    "manifest_path": dep_dir.join("Cargo.toml").to_string_lossy()
                }
            ],
            "resolve": {
                "root": "app-id",
                "nodes": [
                    {
                        "id": "app-id",
                        "deps": [
                            { "pkg": "dep-id", "dep_kinds": [{ "kind": null }] },
                            { "pkg": "sub-id", "dep_kinds": [{ "kind": null }] },
                            { "pkg": "dev-id", "dep_kinds": [{ "kind": "dev" }] }
                        ]
                    },
                    { "id": "dep-id", "deps": [] },
                    { "id": "sub-id", "deps": [] },
                    { "id": "dev-id", "deps": [] }
                ]
            }
        });
        let cfg = CargoNoticesConfig {
            enabled: true,
            manifest_path: PathBuf::from("Cargo.toml"),
            lockfile: None,
            package: None,
            target: None,
            include_build: false,
            features: vec![],
            no_default_features: false,
            all_features: false,
            include_proc_macro: true,
            collector: CargoCollector::CargoMetadata,
            extrude_tool: None,
            extrude_version: None,
            build_messages_json: None,
            workspace_license_fallback: true,
            rust_std_copyright: None,
            offline: true,
        };
        let mut checksums = BTreeMap::new();
        checksums.insert(
            ("dep".to_owned(), "2.0.0".to_owned()),
            BTreeSet::from(["abc123".to_owned()]),
        );
        let (records, roots) = collect_from_metadata_value(&meta, &cfg, &checksums, None)?;
        assert_eq!(records.len(), 2);
        let dep = records.iter().find(|r| r.name == "dep").unwrap();
        assert_eq!(dep.integrity.as_deref(), Some("abc123"));
        assert!(dep.license_text.contains("Copyright dep"));
        let sub = records.iter().find(|r| r.name == "sub").unwrap();
        assert!(sub.license_text.contains("Copyright root"));

        let msgs = dir.path().join("build.json");
        fs::write(
            &msgs,
            concat!(
                "{\"reason\":\"compiler-artifact\",\"package_id\":\"registry+https://example.com#dep@2.0.0\"}\n",
                "{\"reason\":\"compiler-artifact\",\"package_id\":\"registry+https://example.com#sub@0.1.0\"}\n",
                "{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///app#app@1.0.0\"}\n"
            ),
        )?;
        verify_build_messages(&msgs, &records, &roots)?;

        fs::write(
            &msgs,
            "{\"reason\":\"compiler-artifact\",\"package_id\":\"registry+https://example.com#missing@3.0.0\"}\n",
        )?;
        assert!(verify_build_messages(&msgs, &records, &roots).is_err());
        Ok(())
    }

    #[test]
    fn local_path_crate_falls_back_to_parent_license_but_registry_does_not() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let ws_root = dir.path().join("ws");
        fs::create_dir(&ws_root)?;
        fs::write(ws_root.join("LICENSE"), "MIT License\nCopyright ws\n")?;

        let sibling_root = dir.path().join("sibling");
        let sibling_crate = sibling_root.join("core");
        fs::create_dir_all(&sibling_crate)?;
        fs::write(sibling_root.join("Cargo.toml"), "[workspace]\n")?;
        fs::write(sibling_root.join("LICENSE"), "MIT License\nCopyright parent\n")?;

        let reg_dir = dir.path().join("reg-crate");
        fs::create_dir(&reg_dir)?;

        let meta = serde_json::json!({
            "workspace_root": ws_root.to_string_lossy(),
            "workspace_members": ["app-id"],
            "packages": [
                {
                    "id": "app-id",
                    "name": "app",
                    "version": "1.0.0",
                    "license": "MIT",
                    "source": null,
                    "manifest_path": ws_root.join("Cargo.toml").to_string_lossy()
                },
                {
                    "id": "sib-id",
                    "name": "sibling-core",
                    "version": "0.0.0",
                    "license": "MIT",
                    "source": null,
                    "manifest_path": sibling_crate.join("Cargo.toml").to_string_lossy()
                },
                {
                    "id": "reg-id",
                    "name": "ext-no-lic",
                    "version": "1.0.0",
                    "license": "MIT",
                    "source": "registry+https://github.com/rust-lang/crates.io-index",
                    "manifest_path": reg_dir.join("Cargo.toml").to_string_lossy()
                }
            ],
            "resolve": {
                "root": "app-id",
                "nodes": [
                    {
                        "id": "app-id",
                        "deps": [
                            { "pkg": "sib-id", "dep_kinds": [{ "kind": null }] },
                            { "pkg": "reg-id", "dep_kinds": [{ "kind": null }] }
                        ]
                    },
                    { "id": "sib-id", "deps": [] },
                    { "id": "reg-id", "deps": [] }
                ]
            }
        });
        let cfg = CargoNoticesConfig {
            enabled: true,
            manifest_path: PathBuf::from("Cargo.toml"),
            lockfile: None,
            package: None,
            target: None,
            include_build: false,
            features: vec![],
            no_default_features: false,
            all_features: false,
            include_proc_macro: true,
            collector: CargoCollector::CargoMetadata,
            extrude_tool: None,
            extrude_version: None,
            build_messages_json: None,
            workspace_license_fallback: true,
            rust_std_copyright: None,
            offline: true,
        };
        let (records, _) = collect_from_metadata_value(&meta, &cfg, &BTreeMap::new(), None)?;
        let sib = records.iter().find(|r| r.name == "sibling-core").unwrap();
        assert!(sib.license_text.contains("Copyright parent"));
        let ext = records.iter().find(|r| r.name == "ext-no-lic").unwrap();
        assert!(ext.license_text.is_empty());
        Ok(())
    }

    #[test]
    fn parses_cargo_tree_and_prunes_unused_workspace_deps() -> Result<()> {
        let sample = "\n\
my-app v0.1.0 (wasm-path)\n\
used-dep v1.2.3\n\
macro-dep v0.4.5 (proc-macro)\n\
used-dep v1.2.3 (*)\n\
[build-dependencies]\n\
build-dep v2.0.0\n";
        let active = parse_cargo_tree_output(sample);
        assert_eq!(
            active,
            BTreeSet::from([
                ("my-app".to_owned(), "0.1.0".to_owned()),
                ("used-dep".to_owned(), "1.2.3".to_owned()),
                ("macro-dep".to_owned(), "0.4.5".to_owned()),
                ("build-dep".to_owned(), "2.0.0".to_owned()),
            ])
        );

        let dir = tempfile::tempdir()?;
        let used_dir = dir.path().join("used");
        let naga_dir = dir.path().join("naga");
        fs::create_dir(&used_dir)?;
        fs::create_dir(&naga_dir)?;
        fs::write(used_dir.join("LICENSE"), "MIT\n")?;
        let meta = serde_json::json!({
            "workspace_root": dir.path().to_string_lossy(),
            "workspace_members": ["app-id"],
            "packages": [
                {
                    "id": "app-id",
                    "name": "my-app",
                    "version": "0.1.0",
                    "license": "MIT",
                    "source": null,
                    "manifest_path": dir.path().join("Cargo.toml").to_string_lossy()
                },
                {
                    "id": "used-id",
                    "name": "used-dep",
                    "version": "1.2.3",
                    "license": "MIT",
                    "source": "registry+https://github.com/rust-lang/crates.io-index",
                    "manifest_path": used_dir.join("Cargo.toml").to_string_lossy()
                },
                {
                    "id": "naga-id",
                    "name": "naga",
                    "version": "25.0.0",
                    "license": "MIT OR Apache-2.0",
                    "source": "registry+https://github.com/rust-lang/crates.io-index",
                    "manifest_path": naga_dir.join("Cargo.toml").to_string_lossy()
                }
            ],
            "resolve": {
                "root": "app-id",
                "nodes": [
                    {
                        "id": "app-id",
                        "deps": [
                            { "pkg": "used-id", "dep_kinds": [{ "kind": null }] },
                            { "pkg": "naga-id", "dep_kinds": [{ "kind": null }] }
                        ]
                    },
                    { "id": "used-id", "deps": [] },
                    { "id": "naga-id", "deps": [] }
                ]
            }
        });
        let cfg = CargoNoticesConfig {
            enabled: true,
            manifest_path: PathBuf::from("Cargo.toml"),
            lockfile: None,
            package: None,
            target: Some("wasm32-unknown-unknown".to_owned()),
            include_build: false,
            features: vec![],
            no_default_features: false,
            all_features: false,
            include_proc_macro: true,
            collector: CargoCollector::CargoMetadata,
            extrude_tool: None,
            extrude_version: None,
            build_messages_json: None,
            workspace_license_fallback: true,
            rust_std_copyright: None,
            offline: true,
        };
        let (records, _) = collect_from_metadata_value(&meta, &cfg, &BTreeMap::new(), Some(&active))?;
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].name, "used-dep");
        Ok(())
    }
}
