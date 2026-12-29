//! Read-only catalog boundary. Never installs or executes catalog contents.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// Bound repeat searches on quick restarts. Explicit refresh bypasses this.
pub fn recent_catalog(age: std::time::Duration) -> bool {
    age < std::time::Duration::from_secs(10 * 60)
}

#[test]
fn catalog_refresh_boundary() {
    assert!(recent_catalog(std::time::Duration::from_secs(599)));
    assert!(!recent_catalog(std::time::Duration::from_secs(600)));
}

pub const FILE: &str = "unpm-catalog.toml";
pub const MAX_DOC: u64 = 64 * 1024;
pub const MAX_IMAGE: u64 = 8 << 20;
/// Newest catalog schema. Schema 6 adds optional storage declarations.
pub const SCHEMA: u32 = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PostProcessMode {
    #[default]
    Off,
    Optional,
    On,
}
impl PostProcessMode {
    pub fn is_active(self) -> bool {
        self != Self::Off
    }
    pub fn is_off(&self) -> bool {
        *self == Self::Off
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OpenManualSpec {
    pub mode: PostProcessMode,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AddToPathSpec {
    pub mode: PostProcessMode,
    pub commands: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct PostProcess {
    #[serde(default, skip_serializing_if = "PostProcessMode::is_off")]
    pub shortcut_desktop: PostProcessMode,
    #[serde(default, skip_serializing_if = "PostProcessMode::is_off")]
    pub shortcut_start_menu: PostProcessMode,
    #[serde(default, skip_serializing_if = "PostProcessMode::is_off")]
    pub launch: PostProcessMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_manual: Option<OpenManualSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_to_path: Option<AddToPathSpec>,
}
impl PostProcess {
    pub fn is_empty(&self) -> bool {
        self.shortcut_desktop.is_off()
            && self.shortcut_start_menu.is_off()
            && self.launch.is_off()
            && self.open_manual.is_none()
            && self.add_to_path.is_none()
    }
    pub fn has_visible_actions(&self) -> bool {
        self.shortcut_desktop.is_active()
            || self.shortcut_start_menu.is_active()
            || self.launch.is_active()
            || self.open_manual.as_ref().is_some_and(|m| m.mode.is_active())
            || self.add_to_path.as_ref().is_some_and(|a| a.mode.is_active())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProductLegacy {
    schema: u32,
    id: String,
    name: String,
    homepage: Option<String>,
    summary: Text,
    description: Text,
    #[serde(default)]
    media: Vec<Media>,
    platform: Platforms,
    #[serde(default, rename = "extensions")]
    extensions: std::collections::BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Deserialize, Serialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Product {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub storage: Vec<Storage>,
    pub schema: u32,
    pub id: String,
    pub name: String,
    pub homepage: Option<String>,
    pub summary: Text,
    pub description: Text,
    #[serde(default)]
    pub media: Vec<Media>,
    pub platform: Platforms,
    #[serde(default, skip_serializing_if = "PostProcess::is_empty", rename = "post-process")]
    pub post_process: PostProcess,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty", rename = "extensions")]
    pub extensions: std::collections::BTreeMap<String, serde_json::Value>,
}
/// Product-wide data. A declaration is not permission to delete arbitrary paths.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Storage {
    pub kind: StorageKind,
    pub path: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StorageKind {
    Cache,
    Settings,
    UserData,
    Logs,
    Credentials,
}
/// A program or library that other apps start or load by themselves.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize, Debug)]
#[serde(rename_all = "kebab-case")]
pub struct Shared {
    #[serde(skip_deserializing, default)]
    pub file: String,
    /// The copy that is running may go on beside a newer version of the app.
    #[serde(default)]
    pub keep_running: bool,
    /// What it is to the user, such as "MCP server".
    #[serde(default)]
    pub what: Option<Text>,
}
const SHARED: &str = "used-by-others";
/// Pages for people. UNPM itself never downloads from them.
#[derive(Clone, Default, Deserialize)]
struct Links {
    #[serde(default)]
    download: Option<String>,
}
const LINKS: &str = "links";

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Text {
    pub ja: String,
    pub en: String,
}
#[derive(Clone, Deserialize, Serialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Media {
    pub role: String,
    pub path: String,
    pub sha256: String,
    credit: String,
    license: String,
    usage: Vec<String>,
    pub alt: Option<Text>,
}
#[derive(Clone, Deserialize, Serialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Platforms {
    #[serde(rename = "windows-x86_64", skip_serializing_if = "Option::is_none")]
    pub windows: Option<Package>,
    #[serde(rename = "linux-x86_64", skip_serializing_if = "Option::is_none")]
    pub linux: Option<LinuxPackage>,
}
#[derive(Clone, Deserialize, Serialize, Debug)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct LinuxPackage {
    package_schema: u32,
    pub directory: String,
    pub files: Vec<String>,
    pub executables: Vec<String>,
    pub launch: String,
}
#[derive(Clone, Deserialize, Serialize, Debug)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Package {
    package_schema: u32,
    pub directory: String,
    pub executable: String,
    pub files: Vec<String>,
}

fn text(s: &str, max: usize) -> bool {
    !s.trim().is_empty()
        && s.chars().count() <= max
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn component(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('.')
        && !s.ends_with('.')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
        && !matches!(
            s.split('.').next().unwrap().to_ascii_uppercase().as_str(),
            "CON"
                | "AUX"
                | "PRN"
                | "NUL"
                | "COM0"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT0"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
}
/// A remote catalog cannot grant permission to launch or supervise a service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchMode {
    Application,
    AgentLink,
}
impl LaunchMode {
    pub fn for_product(id: &str) -> Self {
        match id {
            "un-agent-link" => Self::AgentLink,
            _ => Self::Application,
        }
    }
}

#[test]
fn service_launch_is_product_scoped() {
    assert_eq!(
        LaunchMode::for_product("un-agent-link"),
        LaunchMode::AgentLink
    );
    assert_eq!(LaunchMode::for_product("unvet"), LaunchMode::Application);
}

#[test]
fn files_used_by_others_are_declared_in_an_extension() {
    let doc = |more: &str| {
        format!(
            r#"schema = 4
id = "a-demo"
name = "Demo"
summary = {{ ja = "あ", en = "a" }}
description = {{ ja = "あ", en = "a" }}
[platform.windows-x86_64]
package-schema = 2
directory = "Demo"
executable = "demo.exe"
files = ["demo.exe", "demo-cli.exe", "LICENSE"]
{more}"#
        )
    };
    let parse = |more: &str| Product::parse(doc(more).as_bytes());
    assert!(parse("").unwrap().shared().unwrap().is_empty());
    let one = parse("[extensions.used-by-others.\"demo-cli.exe\"]\nkeep-running = true\nwhat = { ja = \"部品\", en = \"part\" }\n").unwrap();
    let [s] = &one.shared().unwrap()[..] else { panic!() };
    assert!(s.file == "demo-cli.exe" && s.keep_running && s.what.as_ref().unwrap().en == "part");
    // Nothing is replaced under a running program unless the app says so.
    assert!(!parse("[extensions.used-by-others.\"demo-cli.exe\"]\n").unwrap().shared().unwrap()[0].keep_running);
    for bad in ["demo.exe", "LICENSE", "other.exe", "un-packagemanager.exe"] {
        assert!(parse(&format!("[extensions.used-by-others.\"{bad}\"]\nkeep-running = true\n")).is_err(), "{bad}");
    }
    assert!(parse("[extensions.used-by-others.\"demo-cli.exe\"]\nkeep-running = \"yes\"\n").is_err());

    assert_eq!(parse("").unwrap().download_page().unwrap(), None);
    let page = |url: &str| parse(&format!("[extensions.links]\ndownload = {url}\n"));
    assert_eq!(page("\"https://example.org/get\"").unwrap().download_page().unwrap().unwrap(), "https://example.org/get");
    for bad in ["\"http://example.org/\"", "\"https://me@example.org/\"", "\"file:///c:/x\"", "\"\"", "1"] {
        assert!(page(bad).is_err(), "{bad}");
    }
}

#[test]
fn extensions_min_unpm_validation() {
    let base = r#"
schema = 4
id = "demo"
name = "Demo"
summary = { ja = "説明", en = "Summary" }
description = { ja = "詳細", en = "Description" }
[platform.windows-x86_64]
package-schema = 2
directory = "Demo"
executable = "demo.exe"
files = ["demo.exe"]
"#;
    let ok = format!("{base}[extensions]\nmin-unpm = \"2.5.0\"\n");
    assert_eq!(
        Product::parse(ok.as_bytes()).unwrap().min_unpm(),
        Some(semver::Version::new(2, 5, 0))
    );
    let bad_ver = format!("{base}[extensions]\nmin-unpm = \"2.5\"\n");
    assert!(Product::parse(bad_ver.as_bytes()).is_err());
    let bad_type = format!("{base}[extensions]\nmin-unpm = 250\n");
    assert!(Product::parse(bad_type.as_bytes()).is_err());
}

pub fn repo_ok(repo: &str) -> bool {
    repo.strip_prefix("usagi/").is_some_and(component)
}
impl Text {
    fn valid(&self, max: usize) -> bool {
        text(&self.ja, max) && text(&self.en, max)
    }
}
#[derive(Deserialize)]
struct Header {
    schema: u32,
}
fn version(bytes: &[u8]) -> Result<u32> {
    ensure!(
        bytes.len() <= MAX_DOC as usize,
        crate::language::msg(crate::language::Msg::DiagnosticOversizeCatalog)
    );
    Ok(toml::from_str::<Header>(std::str::from_utf8(bytes)?)?.schema)
}
impl Product {
    pub fn check_origin(&self, repo: &str) -> Result<()> {
        ensure!(
            (self.schema == 3) == (repo == "usagi/un-packagemanager"),
            crate::language::msg(crate::language::Msg::DiagnosticReservedManagerRepository)
        );
        Ok(())
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let schema = version(bytes)?;
        ensure!(
            matches!(schema, 1..=SCHEMA),
            "unsupported catalog schema {schema}"
        );
        Self::decode(bytes)
    }
    fn decode(bytes: &[u8]) -> Result<Self> {
        let schema = version(bytes)?;
        let s = std::str::from_utf8(bytes)?;
        let p = if schema <= 3 {
            let legacy: ProductLegacy = toml::from_str(s)?;
            Product {
                schema: legacy.schema,
                storage: Vec::new(),
                id: legacy.id,
                name: legacy.name,
                homepage: legacy.homepage,
                summary: legacy.summary,
                description: legacy.description,
                media: legacy.media,
                platform: legacy.platform,
                post_process: PostProcess::default(),
                extensions: legacy.extensions,
            }
        } else {
            toml::from_str(s)?
        };
        p.validate()?;
        Ok(p)
    }
    pub fn min_unpm(&self) -> Option<semver::Version> {
        self.extensions
            .get("min-unpm")
            .and_then(serde_json::Value::as_str)
            .and_then(|s| semver::Version::parse(s).ok())
            .filter(|v| v.build.is_empty())
    }
    /// The files the app says others use. Older versions of UNPM ignore this.
    /// Older readers ignore this optional extension and still see the app.
    pub fn storage_declarations(&self) -> Result<std::borrow::Cow<'_, [Storage]>> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Extension {
            storage: Vec<Storage>,
        }
        if let Some(value) = self.extensions.get("unpm-v6") {
            ensure!(matches!(self.schema, 1 | 2 | 4 | 5) && self.storage.is_empty(),
                "use only one storage declaration format");
            let ext: Extension = serde_json::from_value(value.clone())
                .context("invalid extensions.unpm-v6")?;
            ensure!(!ext.storage.is_empty(), "empty storage extension");
            return Ok(std::borrow::Cow::Owned(ext.storage));
        }
        ensure!(self.storage.is_empty() || self.schema == 6, "storage requires schema 6");
        Ok(std::borrow::Cow::Borrowed(&self.storage))
    }

    pub fn shared(&self) -> Result<Vec<Shared>> {
        let Some(table) = self.extensions.get(SHARED) else { return Ok(vec![]) };
        let table: std::collections::BTreeMap<String, Shared> =
            serde_json::from_value(table.clone()).with_context(|| format!("invalid extensions.{SHARED}"))?;
        Ok(table.into_iter().map(|(file, s)| Shared { file, ..s }).collect())
    }
    /// The page where people can download the app. Older versions of UNPM ignore this.
    pub fn download_page(&self) -> Result<Option<String>> {
        let Some(table) = self.extensions.get(LINKS) else { return Ok(None) };
        let links: Links = serde_json::from_value(table.clone()).with_context(|| format!("invalid extensions.{LINKS}"))?;
        Ok(links.download)
    }
    pub fn validate(&self) -> Result<()> {
        let p = self;
        for s in p.shared()? {
            let known = p.platform.windows.as_ref().is_some_and(|w| w.files.contains(&s.file) && w.executable != s.file);
            ensure!(
                known && (s.file.ends_with(".exe") || s.file.ends_with(".dll")),
                "extensions.{SHARED}: '{}' must be an .exe or .dll in the Windows files, and not the app itself",
                s.file
            );
            ensure!(s.what.is_none_or(|t| t.valid(40)), "extensions.{SHARED}: invalid 'what' for '{}'", s.file);
        }
        if let Some(url) = p.download_page()? {
            ensure!(unpm_engine::sanitize::https_url_ok(&url), "extensions.{LINKS}: invalid 'download'");
        }
        if let Some(val) = p.extensions.get("min-unpm") {
            let s = val
                .as_str()
                .context("extensions.min-unpm must be a SemVer string")?;
            let parsed = semver::Version::parse(s)
                .with_context(|| format!("invalid extensions.min-unpm '{s}'"))?;
            ensure!(
                parsed.build.is_empty(),
                "extensions.min-unpm must not include build metadata"
            );
        }
        ensure!(
            matches!(p.schema, 1..=SCHEMA)
                && p.id.len() <= 64
                && p.id.starts_with(|c: char| c.is_ascii_lowercase())
                && p.id
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'),
            crate::language::msg(crate::language::Msg::DiagnosticInvalidSchemaOrId)
        );
        let declarations = p.storage_declarations()?;
        ensure!(declarations.len() <= 32, "at most 32 storage entries");
        let mut paths = BTreeSet::new();
        for item in declarations.iter() {
            let path = &item.path;
            ensure!(path.len() <= 160 && path.split('/').all(|s| {
                !s.is_empty() && !s.starts_with('.') && !s.ends_with('.')
                    && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            }), "invalid product-relative storage path");
            let name = path.to_ascii_lowercase();
            ensure!(paths.insert(name.clone()), "duplicate storage path");
            for other in &paths {
                ensure!(!name.starts_with(&format!("{other}/")) && !other.starts_with(&format!("{name}/")),
                    "overlapping storage paths");
            }
        }
        ensure!(
            text(&p.name, 100) && p.summary.valid(140) && p.description.valid(2048),
            crate::language::msg(crate::language::Msg::DiagnosticInvalidProductText)
        );
        if let Some(url) = &p.homepage {
            let uri = url.parse::<ureq::http::Uri>()?;
            ensure!(
                uri.scheme_str() == Some("https") && uri.host().is_some() && !url.contains('@'),
                crate::language::msg(crate::language::Msg::DiagnosticInvalidHomepage)
            );
        }
        ensure!(
            (p.schema == 3) == (p.id == "un-packagemanager"),
            crate::language::msg(crate::language::Msg::DiagnosticReservedManagerId)
        );
        if p.schema == 3 {
            let win = p.platform.windows.as_ref().context(crate::language::msg(
                crate::language::Msg::DiagnosticWindowsManagerRequired,
            ))?;
            let linux = p.platform.linux.as_ref().context(crate::language::msg(
                crate::language::Msg::DiagnosticLinuxManagerRequired,
            ))?;
            ensure!(
                win.package_schema == 1
                    && win.executable == "un-packagemanager.exe"
                    && win.directory == "UNPackageManager"
                    && win.files == ["un-packagemanager.exe", "UNPM-NOTICES.md"]
                    && linux.package_schema == 1
                    && linux.launch == "manager"
                    && linux.directory == win.directory
                    && linux.executables == ["un-packagemanager"]
                    && linux.files
                        == [
                            "un-packagemanager",
                            "UNPM-NOTICES.md",
                            "RUST-COPYRIGHT.html",
                            "un-packagemanager.desktop.in",
                            "un-packagemanager.png"
                        ],
                crate::language::msg(crate::language::Msg::DiagnosticInvalidManagerContract)
            );
        } else {
            ensure!(
                matches!(
                    (
                        p.schema,
                        p.platform.windows.is_some(),
                        p.platform.linux.is_some()
                    ),
                    (1, true, false) | (2, _, true) | (4..=SCHEMA, true, _) | (4..=SCHEMA, false, true)
                ),
                "catalog/platform mismatch"
            );
            if p.schema < 4 {
                ensure!(p.post_process.is_empty(), "post-process requires schema 4");
            }
            // An older UNPM skips an unknown schema, but one bad file in a schema it knows
            // stops its whole list. So the new names must never appear below schema 5.
            if p.schema < 5 {
                let windows = p.platform.windows.iter().map(|w| &w.files);
                for files in windows.chain(p.platform.linux.iter().map(|l| &l.files)) {
                    ensure!(
                        files.len() <= unpm_build::members::OLD_MAX_FILES
                            && !files.iter().any(|f| f.contains(['/', '+'])),
                        "folders, '+' and more than 128 files require schema 5"
                    );
                }
            }
            if let Some(pkg) = &p.platform.windows {
                ensure!(
                    pkg.package_schema == 2
                        && component(&pkg.directory)
                        && !pkg.executable.contains('/')
                        && pkg.files.contains(&pkg.executable)
                        && pkg.executable.ends_with(".exe"),
                    crate::language::msg(
                        crate::language::Msg::DiagnosticInvalidPackageOrEntryPoint
                    )
                );
                let files = pkg.files.iter().map(String::as_str);
                unpm_build::members::check_names(files.chain(["un-packagemanager.exe", "un-package.json"]), true)
                    .map_err(anyhow::Error::msg)?;
            }
            if let Some(pkg) = &p.platform.linux {
                let launch_ok = if p.schema >= 4 {
                    pkg.launch == "managed" || pkg.executables.contains(&pkg.launch)
                } else {
                    pkg.launch == "managed"
                };
                ensure!(
                    pkg.package_schema == 1
                        && launch_ok
                        && component(&pkg.directory)
                        && (1..=unpm_build::members::MAX_FILES).contains(&pkg.files.len())
                        && !pkg.launch.contains('/')
                        && !pkg.executables.is_empty(),
                    crate::language::msg(crate::language::Msg::DiagnosticInvalidLinuxPackage)
                );
                unpm_build::members::check_names(pkg.files.iter().map(String::as_str), false)
                    .map_err(anyhow::Error::msg)?;
                let mut names = BTreeSet::new();
                for n in &pkg.files {
                    ensure!(
                        n.split('/').all(|part| part.len() <= 100)
                            && !matches!(n.as_str(), "un-package.json" | "un-packagemanager")
                            && names.insert(n),
                        crate::language::msg(crate::language::Msg::DiagnosticInvalidLinuxFile)
                    );
                }
                for n in &pkg.executables {
                    ensure!(
                        names.remove(n),
                        crate::language::msg(
                            crate::language::Msg::DiagnosticUnknownOrRepeatedExecutable
                        )
                    );
                }
            }
            if p.schema >= 4 {
                if p.post_process.launch.is_active() {
                    ensure!(
                        LaunchMode::for_product(&p.id) != LaunchMode::AgentLink,
                        "post-process.launch is not allowed for background services"
                    );
                }
                if let Some(manual) = &p.post_process.open_manual {
                    ensure!(
                        unpm_engine::sanitize::https_url_ok(&manual.url),
                        "post-process.open-manual requires a valid HTTPS URL"
                    );
                }
                if let Some(path_spec) = &p.post_process.add_to_path {
                    ensure!(
                        (1..=8).contains(&path_spec.commands.len()),
                        "post-process.add-to-path requires 1..=8 commands"
                    );
                    let mut seen = BTreeSet::new();
                    for cmd in &path_spec.commands {
                        let lower = cmd.to_ascii_lowercase();
                        ensure!(
                            component(cmd)
                                && seen.insert(lower.clone())
                                && !matches!(
                                    lower.as_str(),
                                    "un-packagemanager" | "un-packagemanager.exe"
                                ),
                            "invalid or reserved command {cmd}"
                        );
                        let win_match = p.platform.windows.as_ref().is_some_and(|w| {
                            w.files
                                .iter()
                                .any(|f| f.eq_ignore_ascii_case(cmd) || f.eq_ignore_ascii_case(&format!("{cmd}.exe")))
                        });
                        let linux_match = p
                            .platform
                            .linux
                            .as_ref()
                            .is_some_and(|l| l.executables.iter().any(|e| e == cmd));
                        ensure!(
                            win_match || linux_match,
                            "post-process.add-to-path command {cmd} does not match declared files"
                        );
                    }
                }
            }
        }
        ensure!(
            p.media.len() <= 12 && p.media.iter().filter(|m| m.role == "icon").count() <= 1,
            crate::language::msg(crate::language::Msg::DiagnosticInvalidMediaCount)
        );
        for m in &p.media {
            ensure!(
                matches!(m.role.as_str(), "icon" | "screenshot" | "cover")
                    && m.path.len() <= 256
                    && m.path.ends_with(".png")
                    && m.path.split('/').all(component),
                crate::language::msg(crate::language::Msg::DiagnosticInvalidMediaPathOrRole)
            );
            ensure!(
                hex::decode(&m.sha256)?.len() == 32 && m.sha256 == m.sha256.to_ascii_lowercase(),
                crate::language::msg(crate::language::Msg::DiagnosticInvalidImageDigest)
            );
            ensure!(
                text(&m.credit, 512)
                    && text(&m.license, 2048)
                    && m.alt.as_ref().is_none_or(|t| t.valid(256)),
                crate::language::msg(crate::language::Msg::DiagnosticInvalidMediaDescription)
            );
            ensure!(
                m.usage.iter().any(|s| s == "unpm-cache-display-resize")
                    && m.usage.iter().all(|s| matches!(
                        s.as_str(),
                        "unpm-cache-display-resize" | "official-web-republish-resize"
                    )),
                crate::language::msg(
                    crate::language::Msg::DiagnosticMissingOrUnknownMediaPermission
                )
            );
        }
        Ok(())
    }
}
impl Media {
    pub fn verify(&self, b: &[u8]) -> Result<()> {
        ensure!(
            b.len() <= MAX_IMAGE as usize
                && b.len() >= 24
                && b.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
                && hex::encode(Sha256::digest(b)) == self.sha256,
            "invalid image {}",
            self.path
        );
        for &chunk in b[16..24].as_chunks::<4>().0 {
            ensure!(
                (1..=4096).contains(&u32::from_be_bytes(chunk)),
                crate::language::msg(crate::language::Msg::DiagnosticImageDimensions)
            );
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Page {
    total_count: usize,
    incomplete_results: bool,
    items: Vec<Repo>,
}
#[derive(Deserialize)]
struct Repo {
    id: u64,
    owner: Owner,
    full_name: String,
    fork: bool,
    archived: bool,
    private: bool,
    topics: Vec<String>,
}
#[derive(Deserialize)]
struct Owner {
    id: u64,
    login: String,
}
#[derive(Clone, Deserialize, Serialize, Debug)]
pub struct Entry {
    pub repo: String,
    pub repository_id: u64,
    pub product: Product,
}
pub fn discover(mut get: impl FnMut(&str, u64) -> Result<Vec<u8>>) -> Result<Vec<Entry>> {
    let mut repos = Vec::new();
    let mut ids = BTreeSet::new();
    let mut count = None;
    for page in 1..=10 {
        let url = format!(
            "https://api.github.com/search/repositories?q=user%3Ausagi%20topic%3Aunpm%20fork%3Afalse%20archived%3Afalse&per_page=100&page={page}"
        );
        let result: Page = serde_json::from_slice(&get(&url, 4 << 20)?)?;
        ensure!(
            !result.incomplete_results
                && result.total_count <= 1000
                && *count.get_or_insert(result.total_count) == result.total_count,
            crate::language::msg(crate::language::Msg::DiagnosticIncompleteOrChangingSearch)
        );
        for r in result.items {
            ensure!(
                r.owner.id == 115972
                    && r.owner.login == "usagi"
                    && repo_ok(&r.full_name)
                    && !r.fork
                    && !r.archived
                    && !r.private
                    && r.topics.iter().any(|t| t == "unpm")
                    && ids.insert(r.id),
                crate::language::msg(crate::language::Msg::DiagnosticInvalidOrDuplicateRepository)
            );
            repos.push(r);
        }
        if repos.len() == result.total_count {
            break;
        }
    }
    ensure!(
        Some(repos.len()) == count,
        crate::language::msg(crate::language::Msg::DiagnosticIncompleteResults)
    );
    let mut products = BTreeSet::new();
    let mut entries = Vec::new();
    for r in repos {
        let repo = r.full_name;
        // A recycled name may no longer even contain a catalog.
        if !unpm_engine::binding::allowed_repository(r.id, &repo) {
            eprintln!("catalog repository mismatch: {repo}");
            continue;
        }
        let url = format!("https://raw.githubusercontent.com/{repo}/HEAD/{FILE}");
        let bytes = get(&url, MAX_DOC).with_context(|| repo.clone())?;
        let schema = version(&bytes).with_context(|| repo.clone())?;
        if schema > SCHEMA {
            eprintln!("{repo}: unsupported catalog schema {schema}");
            continue;
        }
        let product = Product::decode(&bytes).with_context(|| repo.clone())?;
        if !unpm_engine::binding::allowed_origin(&product.id, r.id, &repo) {
            eprintln!("catalog identity mismatch: {repo}");
            continue;
        }
        product.check_origin(&repo)?;
        ensure!(
            products.insert(product.id.clone()),
            "duplicate product ID {}",
            product.id
        );
        entries.push(Entry {
            repo,
            repository_id: r.id,
            product,
        });
    }
    entries.sort_by(|a, b| a.product.id.cmp(&b.product.id));
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const DOC: &str = r#"schema=1
id="demo"
name="Demo"
summary={ja="短文",en="Short"}
description={ja="説明",en="Long"}
[platform.windows-x86_64]
package-schema=2
directory="Demo"
executable="demo.exe"
files=["demo.exe","LICENSE"]
"#;
    #[test]
    fn storage_extension_keeps_the_original_schema() {
        let ext = "\n[[extensions.unpm-v6.storage]]\nkind='cache'\npath='texture-cache/v1'\n";
        let text = format!("{DOC}{ext}");
        let product = Product::parse(text.as_bytes()).unwrap();
        assert_eq!(product.schema, 1);
        let roundtrip: Product = serde_json::from_slice(&serde_json::to_vec(&product).unwrap()).unwrap();
        assert_eq!(roundtrip.storage_declarations().unwrap()[0].path, "texture-cache/v1");
        for invalid in [
            text.replace("schema=1", "schema=6"),
            text.replace("texture-cache", "../cache"),
            text.replace("cache'", "unknown'"),
            format!("{text}{ext}"),
            format!("{text}command='erase'"),
        ] {
            assert!(Product::parse(invalid.as_bytes()).is_err(), "{invalid}");
        }
    }

    #[test]
    fn storage_schema() {
        let six = DOC.replacen("schema=1", "schema=6", 1);
        let item = "\n[[storage]]\nkind='cache'\npath='texture-cache/v1'\n";
        assert!(Product::parse(format!("{DOC}{item}").as_bytes()).is_err());
        let ok = format!("{six}{item}");
        assert_eq!(Product::parse(ok.as_bytes()).unwrap().storage.len(), 1);
        for path in ["..", "../secret", "/abs", "C:/x", "x//y", "a.", "x:y"] {
            assert!(Product::parse(ok.replace("texture-cache/v1", path).as_bytes()).is_err());
        }
        for path in ["texture-cache", "texture-cache/V1", "texture-cache/v1/settings"] {
            assert!(Product::parse(format!("{ok}{}",item.replace("texture-cache/v1",path)).as_bytes()).is_err());
        }
    }
    #[test]
    fn linux_catalog() {
        let text = DOC.replace("schema=1", "schema=2");
        let (base, _) = text.split_once("[platform.").unwrap();
        let linux = r#"[platform.linux-x86_64]
package-schema=1
directory="Demo"
launch="managed"
files=["daemon","LICENSE"]
executables=["daemon"]
"#;
        let one = format!("{base}{linux}");
        let dual = format!("{text}{linux}");
        assert!(Product::parse(dual.as_bytes()).is_ok());
        assert!(
            Product::parse(one.as_bytes())
                .unwrap()
                .platform
                .windows
                .is_none()
        );
        for bad in [
            one.replace("managed", "shell"),
            one.replace("daemon", "../app"),
            one.replace("schema=2", "schema=1"),
            one.replace("LICENSE", "daemon"),
            one.replace("executables=[", "executables=[\"daemon\","),
        ] {
            assert!(Product::parse(bad.as_bytes()).is_err());
        }
        let entries = discover(|url, _| {
            Ok(if url.contains("/search/") {
                serde_json::to_vec(&page(2))?
            } else if url.contains("demo1/") {
                DOC.as_bytes().to_vec()
            } else {
                one.replace("id=\"demo\"", "id=\"other\"").into_bytes()
            })
        })
        .unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(
            entries
                .iter()
                .filter(|e| e.product.platform.windows.is_some())
                .count(),
            1
        );
    }
    fn page(n: u64) -> serde_json::Value {
        let items:Vec<_>=(1..=n).map(|i|json!({"owner":{"id":115972,"login":"usagi"},"id":i,"full_name":format!("usagi/demo{i}"),"fork":false,"archived":false,"private":false,"topics":["unpm"]})).collect();
        json!({"total_count":n,"incomplete_results":false,"items":items})
    }
    #[test]
    fn versions() {
        assert!(Product::parse(DOC.as_bytes()).is_ok());
        assert!(
            Product::parse(format!("{DOC}\n[extensions.web]\ncategory='tool'").as_bytes()).is_ok()
        );
        for s in [
            "",
            "schema=0",
            "schema=2",
            "schema='1'",
            "schema=1\nrepo='usagi/elsewhere'",
            "schema=1\nversion='1.0.0'",
        ] {
            assert!(
                Product::parse(DOC.replacen("schema=1", s, 1).as_bytes()).is_err(),
                "{s}"
            );
        }
        assert!(Product::parse(&vec![0; MAX_DOC as usize + 1]).is_err());
    }
    #[test]
    fn boundaries() {
        for change in [
            "../secret",
            "dir/../file",
            "demo.exe/file",
            "dir\\\\file",
            "A:demo",
            "aux.exe",
            "DEMO.EXE",
            "un-package.json",
            "un-packagemanager.exe",
        ] {
            assert!(
                Product::parse(DOC.replace("LICENSE", change).as_bytes()).is_err()
                    && Product::parse(DOC.replacen("schema=1", "schema=5", 1).replace("LICENSE", change).as_bytes()).is_err(),
                "{change}"
            );
        }
        let five = DOC.replacen("schema=1", "schema=5", 1);
        for change in ["dir/file", "libstdc++-6.dll"] {
            assert!(Product::parse(five.replace("LICENSE", change).as_bytes()).is_ok(), "{change}");
            assert!(Product::parse(DOC.replace("LICENSE", change).as_bytes()).is_err(), "{change}");
        }
        // The program that starts the app sits beside UNPM, never in a folder.
        assert!(Product::parse(five.replace("demo.exe", "bin/demo.exe").as_bytes()).is_err());
        for change in [
            "package-schema=1",
            "package-schema=3",
            "package-schema=2\ncommand='cmd'",
        ] {
            assert!(Product::parse(DOC.replace("package-schema=2", change).as_bytes()).is_err());
        }
        assert!(
            Product::parse(
                DOC.replace("executable=\"demo.exe\"", "executable=\"other.exe\"")
                    .as_bytes()
            )
            .is_err()
        );
        assert!(!repo_ok("usagi/../other"));
    }
    #[test]
    fn manager_origin_and_reserved_names() {
        let doc = include_str!("../../unpm-catalog.toml");
        let p = Product::parse(doc.as_bytes()).unwrap();
        assert!(p.check_origin("usagi/un-packagemanager").is_ok());
        assert!(p.check_origin("usagi/other").is_err());
        assert!(Product::parse(doc.replace("schema = 3", "schema = 2").as_bytes()).is_err());
        assert!(Product::parse(doc.replace("UNPM-NOTICES.md", "other").as_bytes()).is_err());
        assert!(
            Product::parse(DOC.as_bytes())
                .unwrap()
                .check_origin("usagi/un-packagemanager")
                .is_err()
        );
    }
    #[test]
    fn recycled_connect_name_is_not_fetched() {
        let mut search = page(2);
        search["items"][0]["full_name"] = json!("usagi/un-virtual-avatar-connect");
        search["items"][1]["full_name"] = json!("usagi/un-connect");
        search["items"][1]["id"] = json!(698916230);
        let found = discover(|url, _| {
            if url.contains("/search/") {
                return Ok(serde_json::to_vec(&search)?);
            }
            assert!(url.contains("/usagi/un-connect/"));
            Ok(DOC.replace("id=\"demo\"", "id=\"un-connect\"").into_bytes())
        }).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].repo, "usagi/un-connect");
    }

    #[test]
    fn discovery() {
        let mut requests = 0;
        let found = discover(|url, _| {
            requests += 1;
            if url.contains("/search/") {
                return Ok(serde_json::to_vec(&page(3))?);
            }
            ensure!(
                url.starts_with("https://raw.githubusercontent.com/usagi/")
                    && url.ends_with("/HEAD/unpm-catalog.toml"),
                "wrong origin"
            );
            Ok(if url.contains("demo1/") {
                b"schema=7\nother=10".to_vec()
            } else if url.contains("demo2/") {
                DOC.as_bytes().to_vec()
            } else {
                DOC.replace("id=\"demo\"", "id=\"another\"").into_bytes()
            })
        })
        .unwrap();
        assert_eq!(requests, 4);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].repo, "usagi/demo3");
        assert_eq!(found[1].product.id, "demo");
    }
    #[test]
    fn conflicts() {
        for (key, val) in [
            ("archived", json!(true)),
            ("fork", json!(true)),
            ("private", json!(true)),
            ("owner", json!({"id":1,"login":"usagi"})),
            ("full_name", json!("other/repo")),
            ("topics", json!([])),
        ] {
            let mut data = page(1);
            data["items"][0][key] = val;
            assert!(
                discover(|url, _| {
                    assert!(url.contains("/search/"));
                    Ok(serde_json::to_vec(&data)?)
                })
                .is_err()
            );
        }
        let mut partial = page(0);
        partial["incomplete_results"] = json!(true);
        assert!(discover(|_, _| Ok(serde_json::to_vec(&partial)?)).is_err());
        assert!(
            discover(|url, _| if url.contains("/search/") {
                Ok(serde_json::to_vec(&page(2))?)
            } else {
                Ok(DOC.as_bytes().to_vec())
            })
            .is_err()
        );
    }
    #[test]
    fn schema4_post_process_validation() {
        let valid = r#"
schema = 4
id = "demo-app"
name = "Demo App"
summary = { ja = "短文", en = "Short" }
description = { ja = "説明", en = "Long" }

[platform.windows-x86_64]
package-schema = 2
directory = "DemoApp"
executable = "demo-app.exe"
files = ["demo-app.exe", "LICENSE"]

[platform.linux-x86_64]
package-schema = 1
directory = "DemoApp"
launch = "demo-app"
files = ["demo-app", "LICENSE"]
executables = ["demo-app"]

[post-process]
shortcut-desktop = "on"
shortcut-start-menu = "optional"
launch = "optional"

[post-process.open-manual]
mode = "optional"
url = "https://github.com/usagi/demo-app"

[post-process.add-to-path]
mode = "optional"
commands = ["demo-app"]
"#;
        let p = Product::parse(valid.as_bytes()).unwrap();
        assert_eq!(p.schema, 4);
        assert!(p.post_process.has_visible_actions());
        assert_eq!(p.post_process.shortcut_desktop, PostProcessMode::On);

        // schema 1 rejects [post-process].
        let legacy_bad = format!(
            "{DOC}\n[post-process]\nshortcut-desktop = \"on\"\n"
        );
        assert!(Product::parse(legacy_bad.as_bytes()).is_err());

        // Non-HTTPS manual URL rejected.
        let bad_url = valid.replace("https://github.com/usagi/demo-app", "http://example.com/");
        assert!(Product::parse(bad_url.as_bytes()).is_err());

        // Reserved manager command or undeclared command rejected.
        let bad_cmd = valid.replace("[\"demo-app\"]", "[\"un-packagemanager\"]");
        assert!(Product::parse(bad_cmd.as_bytes()).is_err());
        let undeclared_cmd = valid.replace("[\"demo-app\"]", "[\"other-tool\"]");
        assert!(Product::parse(undeclared_cmd.as_bytes()).is_err());

        // launch rejected on background service.
        let svc = valid.replace("id = \"demo-app\"", "id = \"un-agent-link\"");
        assert!(Product::parse(svc.as_bytes()).is_err());
    }
}
