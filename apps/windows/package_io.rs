use crate::store::Policy;
use anyhow::{Context, Result, bail, ensure};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{BufReader, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use unpm_build::members::{self, MAX_BYTES as LIMIT, MAX_META};

pub const META: &str = "un-package.json";
pub const MANAGER: &str = "un-packagemanager.exe";
pub const PRODUCT: &str = "unvet";
pub const REPO: &str = "usagi/un-virtual-eye-tracker";
pub const TARGET: &str = "x86_64-pc-windows-msvc";
pub const WEB_DLL: &str = "unvet_desktop_lib.dll";
/// What `unpm-pack` puts into the UNVET package.
pub const FILES: [&str; 9] = [
    "unvet.exe",
    "unvet-cli.exe",
    "NPClient.dll",
    "NPClient64.dll",
    "TrackIR.exe",
    "unvet-uninstall-compatible-layers.exe",
    "LICENSE",
    "README.md",
    "THIRD_PARTY_NOTICES.md",
];
const PENDING: &str = ".unpm-transaction";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferProgress {
    Downloading { done: u64, total: u64 },
    Verifying,
    Extracting,
    Applying,
}

#[derive(Debug)]
pub struct DownloadCancelled;
impl std::fmt::Display for DownloadCancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(crate::language::msg(
            crate::language::Msg::ViewDownloadCancelled,
        ))
    }
}
impl std::error::Error for DownloadCancelled {}

pub use unpm_engine::sanitize::{sanitize_release_body, trim_published_at};
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u8,
    pub id: String,
    pub repository: String,
    pub target: String,
    pub version: Version,
    pub manager: Version,
    pub files: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_unpm: Option<Version>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub first_run: Vec<unpm_engine::first_run::FirstRunAction>,
}
pub fn hash(path: &Path) -> Result<String> {
    let mut h = Sha256::new();
    std::io::copy(&mut File::open(path)?, &mut h)?;
    Ok(hex::encode(h.finalize()))
}
pub(crate) fn regular(p: &Path) -> Result<bool> {
    let m = match fs::symlink_metadata(p) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        m.is_file() && !m.file_type().is_symlink(),
        crate::language::format(
            crate::language::Msg::NotRegularFile,
            &[("path", &p.display().to_string())]
        )
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            m.file_attributes() & 0x400 == 0,
            crate::language::msg(crate::language::Msg::PackageIoReparsePointRejected)
        );
    }
    Ok(true)
}
/// Where `name` from a file list belongs below `base`.
pub fn at(base: &Path, name: &str) -> PathBuf {
    name.split('/').fold(base.to_owned(), |p, part| p.join(part))
}
/// The regular file `name` below `base`, if there is one. A link or junction on the way is an error.
pub(crate) fn member_file(base: &Path, name: &str) -> Result<Option<PathBuf>> {
    let real_folder = |p: &Path| -> Result<bool> {
        match fs::symlink_metadata(p) {
            Ok(m) if m.is_file() => Ok(false),
            _ => directory(p),
        }
    };
    for dir in members::parents(name) {
        if !real_folder(&at(base, dir))? {
            return Ok(None);
        }
    }
    let path = at(base, name);
    if fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
        directory(&path)?;
        return Ok(None);
    }
    Ok(regular(&path)?.then_some(path))
}
/// Create the folders that `name` needs below `base`.
pub(crate) fn make_parents(base: &Path, name: &str) -> Result<()> {
    for dir in members::parents(name) {
        let dir = at(base, dir);
        if !directory(&dir)? {
            fs::create_dir(dir)?;
        }
    }
    Ok(())
}
/// Remove the folders of `gone` that are empty now and that `kept` does not need.
pub(crate) fn prune<'a>(
    base: &Path,
    gone: impl Iterator<Item = &'a String>,
    kept: &BTreeMap<String, String>,
) {
    let kept: std::collections::BTreeSet<_> = kept.keys().flat_map(|n| members::parents(n)).collect();
    let dirs: std::collections::BTreeSet<_> =
        gone.flat_map(|n| members::parents(n)).filter(|d| !kept.contains(d)).collect();
    for dir in dirs.into_iter().rev() {
        let real = members::parents(dir)
            .chain([dir])
            .all(|d| directory(&at(base, d)).unwrap_or(false));
        if real {
            let _ = fs::remove_dir(at(base, dir));
        }
    }
}
/// A file outside `old` that a newly added `name` would replace or need to move.
fn blocked_by(root: &Path, name: &str, old: &BTreeMap<String, String>) -> Result<Option<String>> {
    for dir in members::parents(name) {
        if !old.contains_key(dir) && member_file(root, dir)?.is_some() {
            return Ok(Some(dir.into()));
        }
    }
    if member_file(root, name)?.is_some() {
        return Ok(Some(name.into()));
    }
    let path = at(root, name);
    if path.is_dir() {
        let inside = members::list(&path)?.into_iter().map(|n| format!("{name}/{n}"));
        return Ok(inside.filter(|n| !n.ends_with('/')).find(|n| !old.contains_key(n)));
    }
    Ok(None)
}

fn validate_manifest_fields(m: &Manifest, policy: &Policy) -> Result<()> {
    ensure!(
        matches!(m.schema, 2 | 3) && m.id == policy.id
            && unpm_engine::binding::same_origin(&m.id, policy.repository_id, &m.repository, &policy.repo) && m.target == TARGET,
        crate::language::msg(crate::language::Msg::PackageIoProductOrPlatformMismatch)
    );
    if m.schema == 2 {
        ensure!(
            m.min_unpm.is_none() && m.executable.is_none() && m.first_run.is_empty(),
            crate::language::msg(crate::language::Msg::PackageIoInvalidManagedFileList)
        );
    } else {
        let current = crate::self_update::current();
        unpm_engine::first_run::check_min_unpm(m.min_unpm.as_ref(), &current)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
    }
    let req_exec = m.executable.as_deref().unwrap_or(&policy.executable);
    ensure!(
        req_exec.to_ascii_lowercase().ends_with(".exe")
            && !req_exec.contains('/')
            && !req_exec.eq_ignore_ascii_case(MANAGER)
            && m.files.contains_key(req_exec),
        crate::language::msg(crate::language::Msg::PackageIoInvalidManagedFileList)
    );
    let names = m.files.keys().map(String::as_str);
    members::check_names(names.clone().chain([META]), true)
        .map_err(anyhow::Error::msg)
        .context(crate::language::msg(crate::language::Msg::PackageIoInvalidManagedFileList))?;
    // Schema 2 promises that every UNPM can read the package.
    let extended = names.clone().any(|n| n.contains(['/', '+']));
    ensure!(
        m.files.contains_key(MANAGER) && !(extended && m.schema == 2),
        crate::language::msg(crate::language::Msg::PackageIoInvalidManagedFileList)
    );
    if m.schema == 3 && !m.first_run.is_empty() {
        let managed: std::collections::BTreeSet<String> = m.files.keys().cloned().collect();
        unpm_engine::first_run::validate_actions(
            &m.first_run,
            &managed,
            unpm_engine::first_run::TargetOs::Windows,
        )
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    }
    Ok(())
}

impl Manifest {
    pub fn load(root: &Path) -> Result<Self> {
        Self::load_with_base(root, None)
    }
    pub fn load_with_base(root: &Path, base: Option<&Path>) -> Result<Self> {
        let path = root.join(META);
        ensure!(
            regular(&path)? && path.metadata()?.len() < MAX_META,
            crate::language::msg(crate::language::Msg::PackageIoCheckTheManifest)
        );
        let m: Self = serde_json::from_slice(&fs::read(path)?)?;
        let policy = match base {
            Some(b) => Policy::for_id_in(b, &m.id)?,
            None => Policy::for_id(&m.id)?,
        };
        validate_manifest_fields(&m, &policy)?;
        Ok(m)
    }
    pub fn executable(&self) -> Result<String> {
        if let Some(ex) = &self.executable {
            return Ok(ex.clone());
        }
        Ok(Policy::for_id(&self.id)?.executable)
    }
    pub fn executable_digest(&self) -> Result<&str> {
        let ex = self.executable()?;
        self.files
            .get(&ex)
            .map(String::as_str)
            .with_context(|| format!("executable '{ex}' missing from manifest files"))
    }
    pub fn verify(&self, root: &Path) -> Result<()> {
        for (n, h) in &self.files {
            let p = member_file(root, n)?;
            ensure!(
                p.map(|p| hash(&p)).transpose()?.as_ref() == Some(h),
                crate::language::format(
                    crate::language::Msg::FileChanged,
                    &[("name", &n.to_string())]
                )
            );
        }
        Ok(())
    }
}
pub fn filename(v: &Version) -> String {
    format!("{PRODUCT}-{v}-windows-x86_64.zip")
}
#[derive(Debug, Clone)]
pub enum Source {
    Directory(PathBuf),
    Github,
}
#[derive(Clone, Debug)]
pub struct Offer {
    pub policy: Policy,
    pub version: Version,
    pub tag: String,
    pub prerelease: bool,
    pub body: Option<String>,
    pub published_at: Option<String>,
    digest: [u8; 32],
    size: u64,
}
impl Offer {
    pub fn product(&self) -> &str {
        &self.policy.id
    }
    pub fn repo(&self) -> &str {
        &self.policy.repo
    }
    /// Whether `name` may be moved aside while another app runs it. The app promises this for
    /// a newer version beside a running older part, and never the other way round.
    pub fn may_keep(&self, current: &Manifest, name: &str) -> bool {
        self.version > current.version
            && current.executable().is_ok_and(|exe| exe != name)
            && self.policy.shared.iter().any(|s| s.keep_running && s.file == name)
    }
    pub fn megabytes(&self) -> f64 {
        self.size as f64 / 1048576.0
    }
    pub fn sha256(&self) -> String {
        hex::encode(self.digest)
    }
}
#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
}
impl Release {
    fn offer(self, policy: &Policy) -> Option<Offer> {
        if self.draft {
            return None;
        }
        let version =
            Version::parse(self.tag_name.strip_prefix('v').unwrap_or(&self.tag_name)).ok()?;
        if !version.build.is_empty() {
            return None;
        }
        let name = format!("{}-{version}-windows-x86_64.zip", policy.id);
        let mut assets = self.assets.into_iter().filter(|a| a.name == name);
        let asset = assets.next()?;
        if assets.next().is_some()
            || asset.state != "uploaded"
            || !(1..=LIMIT).contains(&asset.size)
        {
            return None;
        }
        let digest = hex::decode(asset.digest?.strip_prefix("sha256:")?)
            .ok()?
            .try_into()
            .ok()?;
        Some(Offer {
            policy: policy.clone(),
            prerelease: self.prerelease || !version.pre.is_empty(),
            version,
            tag: self.tag_name,
            body: self.body.as_deref().and_then(sanitize_release_body),
            published_at: trim_published_at(self.published_at),
            digest,
            size: asset.size,
        })
    }
}
/// `stall_secs` limits each wait for more data, not the whole download.
fn http_agent(stall_secs: u64, global_timeout_secs: Option<u64>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_per_read(Some(Duration::from_secs(stall_secs)))
        .timeout_global(global_timeout_secs.map(Duration::from_secs))
        .build()
        .into()
}
fn check_status(status: u16, retry_after: Option<&str>) -> Result<()> {
    unpm_engine::feed::check_http_status(status, retry_after).map_err(anyhow::Error::from)
}
fn fetch(url: &str, limit: u64) -> Result<Vec<u8>> {
    let agent = http_agent(30, Some(60));
    let mut resp = agent
        .get(url)
        .header("User-Agent", "UNPackageManager")
        .call()?;
    let ra = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    check_status(resp.status().as_u16(), ra.as_deref())?;
    Ok(resp
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()?)
}
fn fetch_with_progress(
    url: &str,
    offer: &Offer,
    out: &mut File,
    cancel: Option<&AtomicBool>,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let agent = http_agent(30, None);
    let mut resp = agent
        .get(url)
        .header("User-Agent", "UNPackageManager")
        .call()?;
    let ra = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    check_status(resp.status().as_u16(), ra.as_deref())?;
    receive(resp.body_mut().as_reader(), offer, out, cancel, on_progress)
}
/// Write the package to `out` and check its size and SHA-256 on the way.
fn receive(
    reader: impl Read,
    offer: &Offer,
    out: &mut File,
    cancel: Option<&AtomicBool>,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let mut reader = reader.take(offer.size + 1);
    let mut buf = vec![0u8; 1 << 16];
    let mut digest = Sha256::new();
    let mut done = 0u64;
    on_progress(0, offer.size);
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(DownloadCancelled.into());
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > offer.size {
            bail!("download exceeded expected size");
        }
        digest.update(&buf[..n]);
        out.write_all(&buf[..n])?;
        on_progress(done, offer.size);
    }
    ensure!(
        done == offer.size && digest.finalize()[..] == offer.digest,
        crate::language::msg(crate::language::Msg::PackageIoZipSizeOrSha256Mismatch)
    );
    Ok(())
}
impl Source {
    pub fn offers(&self) -> Result<Vec<Offer>> {
        self.offers_for(PRODUCT)
    }
    pub fn offers_for(&self, id: &str) -> Result<Vec<Offer>> {
        let policy = Policy::for_id(id)?;
        let repo = &policy.repo;
        let mut out = vec![];
        match self {
            Self::Directory(dir) => {
                // Explicit local rehearsal uses the same eligibility checks as GitHub.
                let entries: Vec<Release> =
                    serde_json::from_slice(&fs::read(dir.join("releases.json"))?)?;
                out.extend(entries.into_iter().filter_map(|r| r.offer(&policy)));
            }
            Self::Github => {
                let endpoint = if policy.repository_id == unpm_engine::binding::CONNECT_REPOSITORY {
                    format!("repositories/{}", policy.repository_id)
                } else {
                    format!("repos/{repo}")
                };
                for page in 1..=20 {
                    let data = fetch(
                        &format!(
                            "https://api.github.com/{endpoint}/releases?per_page=100&page={page}"
                        ),
                        8 << 20,
                    )?;
                    let entries: Vec<Release> = serde_json::from_slice(&data)?;
                    let last = entries.len() < 100;
                    out.extend(entries.into_iter().filter_map(|r| r.offer(&policy)));
                    if last {
                        break;
                    }
                }
            }
        }
        out.sort_by(|a, b| b.version.cmp(&a.version));
        ensure!(
            !out.windows(2).any(|w| w[0].version == w[1].version),
            crate::language::msg(crate::language::Msg::PackageIoDuplicateVersion)
        );
        Ok(out)
    }
    /// Fetch the checked package into a file in `dir` that disappears when it is closed.
    fn fetch_package(
        &self,
        offer: &Offer,
        dir: &Path,
        cancel: Option<&AtomicBool>,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<File> {
        ensure!(
            offer.policy == Policy::for_id(&offer.policy.id)?,
            crate::language::msg(crate::language::Msg::PackageIoProductDefinitionChanged)
        );
        let repo = &offer.policy.repo;
        let name = format!("{}-{}-windows-x86_64.zip", offer.policy.id, offer.version);
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(DownloadCancelled.into());
        }
        let mut out = tempfile::tempfile_in(dir)?;
        match self {
            Self::Directory(dir) => {
                let path = dir.join(name);
                ensure!(
                    regular(&path)? && path.metadata()?.len() <= offer.size,
                    crate::language::msg(crate::language::Msg::PackageIoPackageMissingOrTooLarge)
                );
                receive(File::open(path)?, offer, &mut out, cancel, on_progress)?;
            }
            Self::Github => {
                ensure!(
                    offer.tag == offer.version.to_string()
                        || offer.tag == format!("v{}", offer.version),
                    crate::language::msg(crate::language::Msg::PackageIoTagMismatch)
                );
                // Never download from a recycled old name, even with a stale index.
                let repo = if offer.policy.repository_id == unpm_engine::binding::CONNECT_REPOSITORY {
                    let info: serde_json::Value = serde_json::from_slice(&fetch(
                        &format!("https://api.github.com/repositories/{}", offer.policy.repository_id),
                        1 << 20,
                    )?)?;
                    let current = info["full_name"].as_str().unwrap_or_default();
                    ensure!(
                        info["id"] == offer.policy.repository_id && info["owner"]["id"] == 115972
                            && info["owner"]["login"] == "usagi"
                            && unpm_engine::binding::same_origin(&offer.policy.id, offer.policy.repository_id, repo, current),
                        crate::language::msg(crate::language::Msg::StoreProductRegistrationChanged)
                    );
                    current.to_owned()
                } else {
                    repo.clone()
                };
                fetch_with_progress(
                    &format!(
                        "https://github.com/{repo}/releases/download/{}/{name}",
                        offer.tag
                    ),
                    offer,
                    &mut out,
                    cancel,
                    on_progress,
                )?;
            }
        }
        out.rewind()?;
        Ok(out)
    }
    fn unpack_with_progress(
        &self,
        offer: &Offer,
        old: &Manifest,
        stage: &Path,
        cancel: Option<&AtomicBool>,
        on_progress: &mut dyn FnMut(TransferProgress),
    ) -> Result<Manifest> {
        let mut next = self.verify_package_with_progress(offer, stage, cancel, on_progress)?;
        if next.manager <= old.manager {
            if next.manager == old.manager {
                ensure!(
                    next.files[MANAGER] == old.files[MANAGER],
                    crate::language::msg(
                        crate::language::Msg::PackageIoDifferentContentsForTheSameUnpm
                    )
                );
            }
            next.manager = old.manager.clone();
            next.files
                .insert(MANAGER.into(), old.files[MANAGER].clone());
            // R2-17: serialize compactly and enforce the same limit as Manifest::load().
            let bytes = serialize_manifest_bounded(&next)?;
            fs::write(stage.join(META), bytes)?;
        }
        Ok(next)
    }
    pub fn verify_package(&self, offer: &Offer, stage: &Path) -> Result<Manifest> {
        self.verify_package_with_progress(offer, stage, None, &mut |_| {})
    }
    pub fn verify_package_with_progress(
        &self,
        offer: &Offer,
        stage: &Path,
        cancel: Option<&AtomicBool>,
        on_progress: &mut dyn FnMut(TransferProgress),
    ) -> Result<Manifest> {
        // Beside the new files, so that one drive has to hold both.
        let beside = stage.parent().unwrap_or(stage);
        let package = self.fetch_package(offer, beside, cancel, &mut |done, total| {
            on_progress(TransferProgress::Downloading { done, total });
        })?;
        on_progress(TransferProgress::Verifying);
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(DownloadCancelled.into());
        }
        on_progress(TransferProgress::Extracting);
        let m = Self::extract_for(BufReader::new(package), &offer.version, stage, &offer.policy, cancel)?;
        #[cfg(windows)]
        if matches!(self, Self::Github)
            && m.manager > crate::self_update::current()
            && let Err(e) = crate::self_update::cache_bundle(stage, &m)
        {
            eprintln!("UNPM cache: {e:#}");
        }
        Ok(m)
    }
    fn extract_for(
        package: impl Read + Seek,
        version: &Version,
        stage: &Path,
        policy: &Policy,
        cancel: Option<&AtomicBool>,
    ) -> Result<Manifest> {
        let mut zip = zip::ZipArchive::new(package)?;
        let prefix = format!("{}-{version}/", policy.id);
        let extract_names: Vec<String> = {
            // M-22: read and validate the release's own manifest first
            // so legitimate version-to-version file set changes and executables work seamlessly.
            let meta_bytes = {
                let entry = zip.by_name(&format!("{prefix}{META}"))?;
                ensure!(
                    entry.is_file() && !entry.is_symlink() && entry.size() < MAX_META,
                    crate::language::msg(crate::language::Msg::PackageIoCheckTheManifest)
                );
                let mut buf = Vec::new();
                entry.take(MAX_META).read_to_end(&mut buf)?;
                buf
            };
            let parsed: Manifest = serde_json::from_slice(&meta_bytes)?;
            ensure!(
                parsed.id == policy.id && &parsed.version == version,
                crate::language::msg(
                    crate::language::Msg::PackageIoZipVersionDiffersFromRequestedVersion
                )
            );
            validate_manifest_fields(&parsed, policy)?;
            ensure!(
                zip.len() == parsed.files.len() + 1,
                crate::language::msg(crate::language::Msg::PackageIoIncorrectFileCount)
            );
            parsed
                .files
                .keys()
                .cloned()
                .chain(std::iter::once(META.to_owned()))
                .collect()
        };
        let mut remaining = LIMIT;
        for name in &extract_names {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(DownloadCancelled.into());
            }
            let entry = zip.by_name(&format!("{prefix}{name}"))?;
            ensure!(
                entry.is_file() && !entry.is_symlink() && entry.size() <= remaining,
                crate::language::msg(crate::language::Msg::PackageIoInvalidUncompressedZipSize)
            );
            let size = entry.size();
            make_parents(stage, name)?;
            let mut file = File::create_new(at(stage, name))?;
            ensure!(
                std::io::copy(&mut entry.take(size + 1), &mut file)? == size,
                crate::language::msg(crate::language::Msg::PackageIoExtractionFailed)
            );
            file.sync_all()?;
            remaining -= size;
        }
        let next = Manifest::load(stage)?;
        ensure!(
            next.id == policy.id
                && &next.version == version
                && next.files.len() + 1 == extract_names.len(),
            crate::language::msg(
                crate::language::Msg::PackageIoZipVersionDiffersFromRequestedVersion
            )
        );
        next.verify(stage)?;
        Ok(next)
    }
}

/// Publish a fully verified sibling directory. MoveFileExW without REPLACE_EXISTING never replaces an existing target.
#[cfg(all(windows, target_arch = "x86_64"))]
pub fn install_new(root: &Path, source: &Source, offer: &Offer) -> Result<Manifest> {
    install_new_with_progress(root, source, offer, None, &mut |_| {})
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub fn install_new_with_progress(
    root: &Path,
    source: &Source,
    offer: &Offer,
    cancel: Option<&AtomicBool>,
    on_progress: &mut dyn FnMut(TransferProgress),
) -> Result<Manifest> {
    ensure!(
        root.is_absolute() && root.file_name().is_some(),
        crate::language::msg(crate::language::Msg::PackageIoEnterAnAbsolutePathToA)
    );
    let parent = root.parent().context(crate::language::msg(
        crate::language::Msg::PlacementParentFolderMissing,
    ))?;
    ensure!(
        directory(parent)?,
        crate::language::msg(crate::language::Msg::PlacementParentFolderMissing)
    );
    ensure!(
        !directory(root)?,
        crate::language::msg(crate::language::Msg::PackageIoDestinationAlreadyExists)
    );
    let stage = tempfile::Builder::new()
        .prefix(".unpm-")
        .tempdir_in(parent)?;
    let next = source.verify_package_with_progress(offer, stage.path(), cancel, on_progress)?;
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(DownloadCancelled.into());
    }
    on_progress(TransferProgress::Applying);
    move_new(stage.path(), root)?;
    let _ = stage.keep();
    Ok(next)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn move_new(src: &Path, dst: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    let wide = |p: &Path| -> Result<Vec<u16>> {
        let mut v: Vec<_> = p.as_os_str().encode_wide().collect();
        ensure!(
            !v.contains(&0),
            crate::language::msg(crate::language::Msg::PackageIoInvalidPath)
        );
        v.push(0);
        Ok(v)
    };
    let from = wide(src)?;
    let to = wide(dst)?;
    // Both UTF-16 paths are NUL-terminated and live until the call returns.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(std::io::Error::last_os_error()).context(crate::language::msg(
            crate::language::Msg::PackageIoCannotMoveToDestination,
        ));
    }
    Ok(())
}

/// External per-placement lock stored under `{base}/locks/` so uninstall, update,
/// and first-run remain mutually exclusive even while moving the placement directory
/// to the Recycle Bin (when the in-directory `.unpm.lock` handle must be closed).
pub fn placement_lock(base: &Path, placement_id: u32) -> Result<File> {
    let dir = base.join("locks");
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("placement-{placement_id}.lock"));
    let guard = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    guard.try_lock().context(crate::language::msg(
        crate::language::Msg::PackageIoAnotherUpdateIsRunning,
    ))?;
    Ok(guard)
}

pub fn lock(root: &Path) -> Result<File> {
    let path = root.join(".unpm.lock");
    regular(&path)?;
    let guard = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    guard.try_lock().context(crate::language::msg(
        crate::language::Msg::PackageIoAnotherUpdateIsRunning,
    ))?;
    Ok(guard)
}
pub fn directory(p: &Path) -> Result<bool> {
    let meta = match fs::symlink_metadata(p) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        meta.is_dir() && !meta.is_symlink(),
        crate::language::msg(crate::language::Msg::PackageIoInvalidUpdateFolder)
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            crate::language::msg(crate::language::Msg::PackageIoReparsePointRejected)
        );
    }
    Ok(true)
}
#[cfg(not(all(windows, target_arch = "x86_64")))]
pub(crate) fn move_new(_src: &Path, _dst: &Path) -> Result<()> {
    bail!("Windows x64 only")
}

#[path = "recovery.rs"]
pub(crate) mod recovery;
pub use recovery::discover as recover_all;

/// Whether a file can be renamed now. Windows allows it for a program that is running.
pub fn movable(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const DELETE: u32 = 0x0001_0000;
        return File::options().access_mode(DELETE).open(path).map(drop);
    }
    #[cfg(not(windows))]
    File::options().write(true).open(path).map(drop)
}

/// Remove parts of earlier versions that nothing runs any more.
pub fn tidy(root: &Path) {
    if recovery::has_stale_cleanup(root)
        && !root.join(PENDING).exists()
        && let Ok(_guard) = lock(root)
    {
        recovery::sweep_stale_cleanup(root);
    }
}

fn recover_locked(root: &Path) -> Result<()> {
    recovery::finish(root)?;
    recovery::sweep_stale_cleanup(root);
    Ok(())
}
pub fn recover(root: &Path) -> Result<()> {
    if !cfg!(all(windows, target_arch = "x86_64")) {
        ensure!(
            !root.join(META).try_exists()? && !root.join(PENDING).try_exists()?,
            crate::language::msg(crate::language::Msg::PackageIoUnvetUpdatesRequireWindowsX64)
        );
        return Ok(());
    }
    if !directory(&root.join(PENDING))? {
        if recovery::has_stale_cleanup(root)
            && let Ok(_guard) = lock(root)
        {
            recovery::sweep_stale_cleanup(root);
        }
        return Ok(());
    }
    let _guard = lock(root)?;
    recover_locked(root)
}
pub fn apply(root: &Path, expected: &Manifest, source: &Source, offer: &Offer) -> Result<()> {
    apply_with_shutdown(root, expected, source, offer, || Ok(()))
}

/// Reacquire the placement lock after a failed update. Never launch an
/// unverified, partially restored or concurrently replaced installation.
pub fn resume_previous(
    root: &Path,
    old: &Manifest,
    launch: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let _guard = lock(root)?;
    recover_locked(root)?;
    ensure!(
        Manifest::load(root)? == *old,
        crate::language::msg(crate::language::Msg::PackageIoInstallationChanged)
    );
    old.verify(root)?;
    launch()
}

pub fn apply_with_shutdown(
    root: &Path,
    expected: &Manifest,
    source: &Source,
    offer: &Offer,
    shutdown: impl FnOnce() -> Result<()>,
) -> Result<()> {
    apply_with_shutdown_progress(root, expected, source, offer, None, &mut |_| {}, shutdown)
}

pub fn apply_with_shutdown_progress(
    root: &Path,
    expected: &Manifest,
    source: &Source,
    offer: &Offer,
    cancel: Option<&AtomicBool>,
    on_progress: &mut dyn FnMut(TransferProgress),
    shutdown: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let _guard = lock(root)?;
    recover_locked(root)?;
    ensure!(
        Manifest::load(root)? == *expected,
        crate::language::msg(crate::language::Msg::PackageIoPlanExpiredOpenItAgain)
    );
    let staging = tempfile::tempdir_in(root)?;
    let fresh = staging.path().join("new");
    fs::create_dir(&fresh)?;
    ensure!(
        expected.id == offer.policy.id && unpm_engine::binding::same_origin(
            &expected.id, offer.policy.repository_id, &expected.repository, &offer.policy.repo,
        ),
        crate::language::msg(crate::language::Msg::PackageIoCannotSwitchProductsDuringAnUpdate)
    );
    let next = source.unpack_with_progress(offer, expected, &fresh, cancel, on_progress)?;
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(DownloadCancelled.into());
    }
    expected.verify(root)?;
    ensure!(
        Manifest::load(root)? == *expected,
        crate::language::msg(crate::language::Msg::PackageIoInstallationChangedDuringDownload)
    );
    let vet = expected.id == PRODUCT;
    let was_web = expected.files.contains_key(WEB_DLL);
    ensure!(
        !vet || was_web || !regular(&root.join(WEB_DLL))?,
        crate::language::msg(crate::language::Msg::PackageIoUnmanagedDllPresent)
    );
    // A game may hold either NPClient DLL independently of the app.
    let clients = ["NPClient.dll", "NPClient64.dll"];
    let check = |name: &str, last: bool| -> Result<()> {
        let Some(target) = member_file(root, name)? else {
            // Newly added file in incoming release: verify parent directory is writable.
            ensure!(
                directory(root)?,
                crate::language::msg(crate::language::Msg::PackageIoInvalidUpdateFolder)
            );
            return Ok(());
        };
        // A part that others keep running is moved aside, which needs less than writing to it.
        let opened = if last && offer.may_keep(expected, name) { movable(&target) } else { File::options().write(true).open(&target).map(drop) };
        opened.map_err(|err| {
                let message = if clients.contains(&name) {
                    crate::language::format(
                        crate::language::Msg::GameBusy,
                        &[("name", &name.to_string())],
                    )
                } else {
                    crate::language::format(
                        busy_message(&expected.id, &err),
                        &[("name", &name.to_string())],
                    )
                };
                anyhow::Error::new(err).context(message)
            })?;
        Ok(())
    };
    for name in clients.into_iter().filter(|_| vet) {
        check(name, false)?;
    }
    // F-03: fail closed BEFORE shutdown/backup if any newly added file collides with an existing file.
    for name in next.files.keys() {
        if !expected.files.contains_key(name)
            && let Some(found) = blocked_by(root, name, &expected.files)?
        {
            anyhow::bail!(crate::language::format(
                crate::language::Msg::DestinationExists,
                &[("name", &found)]
            ));
        }
    }
    on_progress(TransferProgress::Applying);
    shutdown()?;
    let keep_manager = expected.files.get(MANAGER) == next.files.get(MANAGER);
    let is_self_manager = std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok())
        .zip(root.join(MANAGER).canonicalize().ok())
        .is_some_and(|(a, b)| a == b);
    let mut check_names: std::collections::BTreeSet<&str> = expected
        .files
        .keys()
        .chain(next.files.keys())
        .map(String::as_str)
        .collect();
    check_names.insert(META);
    if keep_manager || is_self_manager {
        // When keeping the identical manager, recovery never touches MANAGER.
        // When replacing the currently running bundled manager itself, Windows allows
        // renaming the live image via MoveFileExW while open-for-write fails with sharing violation.
        check_names.remove(MANAGER);
    }
    for name in check_names {
        check(name, true)?;
    }
    recovery::run(root, expected.files.clone(), &next, staging, |_| Ok(()))
}

fn busy_message(product: &str, error: &std::io::Error) -> crate::language::Msg {
    use crate::{catalog::LaunchMode, language::Msg};
    // Sharing violation or a file held by a mapped image.
    if LaunchMode::for_product(product) == LaunchMode::AgentLink
        && matches!(error.raw_os_error(), Some(32 | 1224))
    {
        Msg::AgentBusy
    } else {
        Msg::AppBusy
    }
}

#[test]
fn busy_advice_is_placement_specific() {
    use crate::language::Msg;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("item.exe");
    fs::write(&path, b"test").unwrap();
    use std::os::windows::fs::OpenOptionsExt;
    let _held = File::options().read(true).share_mode(0).open(&path).unwrap();
    let error = File::options().write(true).open(&path).unwrap_err();
    assert_eq!(busy_message("un-agent-link", &error), Msg::AgentBusy);
    assert_eq!(busy_message("unvet", &error), Msg::AppBusy);
    assert_eq!(busy_message("un-agent-link", &std::io::Error::from_raw_os_error(5)), Msg::AppBusy);
}

#[test]
fn sanitize_release_body_and_date() {
    assert_eq!(sanitize_release_body("   \r\n "), None);
    let b = sanitize_release_body("## Fix\r\n- item\t1\u{202e}evil\u{0007}").unwrap();
    assert!(b.contains("## Fix\n- item\t1⟦U+202E⟧evil⟦U+0007⟧"));
    let huge = "a".repeat(unpm_engine::sanitize::MAX_RELEASE_BODY + 100);
    let clipped = sanitize_release_body(&huge).unwrap();
    assert!(clipped.ends_with("\n…"));
    assert!(clipped.len() <= unpm_engine::sanitize::MAX_RELEASE_BODY + 8);
    assert_eq!(
        trim_published_at(Some("2026-12-25T01:02:03Z".into())),
        Some("2026-12-25".into())
    );
    assert_eq!(trim_published_at(Some("invalid".into())), None);
    assert!(check_status(200, None).is_ok());
    assert!(check_status(429, Some("60")).unwrap_err().to_string().contains("60"));
}

pub(crate) fn serialize_manifest_bounded(manifest: &Manifest) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(manifest)?;
    ensure!(
        (bytes.len() as u64) < MAX_META,
        "serialized manifest exceeds {MAX_META}-byte limit ({} bytes)",
        bytes.len()
    );
    let reparsed: Manifest = serde_json::from_slice(&bytes)?;
    ensure!(
        reparsed.id == manifest.id && reparsed.version == manifest.version,
        "serialized manifest roundtrip mismatch"
    );
    Ok(bytes)
}

#[test]
fn schema3_manifest_supports_min_unpm_executable_and_first_run() {
    use unpm_engine::first_run::{FirstRunAction, FirstRunKind, FirstRunWhen};
    let policy = Policy {
        id: "demo".into(),
        repo: "usagi/demo".into(),
        repository_id: 42,
        executable: "old-demo.exe".into(),
        files: vec!["old-demo.exe".into()],
        shared: vec![],
    };
    let mut files = BTreeMap::new();
    files.insert("new-demo.exe".into(), "1".repeat(64));
    files.insert("setup.ps1".into(), "2".repeat(64));
    files.insert(MANAGER.into(), "3".repeat(64));
    let mut m = Manifest {
        schema: 3,
        id: "demo".into(),
        repository: "usagi/demo".into(),
        target: TARGET.into(),
        version: Version::new(2, 0, 0),
        manager: Version::new(2, 5, 0),
        files,
        min_unpm: Some(Version::new(2, 5, 0)),
        executable: Some("new-demo.exe".into()),
        first_run: vec![FirstRunAction {
            id: "init".into(),
            title_ja: "初期設定".into(),
            title_en: "Init".into(),
            summary_ja: "構成します".into(),
            summary_en: "Configures app".into(),
            kind: FirstRunKind::PowerShellScript,
            target: "setup.ps1".into(),
            args: vec![],
            when: FirstRunWhen::InstallOnly,
            timeout_secs: 30,
            on_remove_hint_ja: None,
            on_remove_hint_en: None,
        }],
    };
    validate_manifest_fields(&m, &policy).unwrap();
    assert_eq!(m.executable().unwrap(), "new-demo.exe");
    m.min_unpm = Some(Version::new(9, 0, 0));
    assert!(validate_manifest_fields(&m, &policy).is_err());
    m.min_unpm = None;
    m.schema = 2;
    assert!(validate_manifest_fields(&m, &policy).is_err());

    // R2-17: compact bounded serialization succeeds when small, rejects the limit.
    m.schema = 3;
    let ok_bytes = serialize_manifest_bounded(&m).unwrap();
    assert!(ok_bytes.len() < 65536);
    m.first_run[0].summary_en = "x".repeat(MAX_META as usize);
    assert!(serialize_manifest_bounded(&m).is_err());
}

#[test]
fn sweep_stale_cleanup_removes_only_expected_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cleanup = root.join(".unpm-cleanup-abc123");
    let old_dir = cleanup.join("done").join("old");
    let new_dir = cleanup.join("done").join("new");
    fs::create_dir_all(&old_dir).unwrap();
    fs::create_dir_all(&new_dir).unwrap();
    fs::write(old_dir.join(MANAGER), b"old-exe").unwrap();

    // Unrelated file & directory must remain untouched.
    let keep_file = root.join("keep.txt");
    let keep_dir = root.join("other-dir");
    fs::write(&keep_file, b"keep").unwrap();
    fs::create_dir(&keep_dir).unwrap();
    fs::write(keep_dir.join("inner.txt"), b"keep").unwrap();

    // Cleanup dir containing mixed expected + unexpected files must be preserved entirely.
    let mixed = root.join(".unpm-cleanup-mixed");
    fs::create_dir_all(mixed.join("done").join("old")).unwrap();
    fs::write(mixed.join("done").join("old").join(MANAGER), b"keep-exe").unwrap();
    fs::write(mixed.join("done").join("old").join("unknown.txt"), b"keep").unwrap();

    // Cleanup dir with stranded manager inside done/new must be swept cleanly.
    let new_stranded = root.join(".unpm-cleanup-newonly");
    fs::create_dir_all(new_stranded.join("done").join("new")).unwrap();
    fs::write(new_stranded.join("done").join("new").join(MANAGER), b"new-exe").unwrap();

    recovery::sweep_stale_cleanup(root);

    assert!(!cleanup.exists(), "expected clean .unpm-cleanup-* (old) to be swept");
    assert!(!new_stranded.exists(), "expected clean .unpm-cleanup-* (new) to be swept");
    assert!(keep_file.is_file());
    assert!(keep_dir.join("inner.txt").is_file());
    assert!(mixed.join("done").join("old").join(MANAGER).is_file());
    assert!(mixed.join("done").join("old").join("unknown.txt").is_file());
}
