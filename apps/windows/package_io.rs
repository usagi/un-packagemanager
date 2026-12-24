use crate::store::Policy;
use anyhow::{Context, Result, bail, ensure};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub const META: &str = "un-package.json";
pub const MANAGER: &str = "un-packagemanager.exe";
pub const PRODUCT: &str = "unvet";
pub const REPO: &str = "usagi/un-virtual-eye-tracker";
pub const TARGET: &str = "x86_64-pc-windows-msvc";
pub const WEB_DLL: &str = "unvet_desktop_lib.dll";
pub const FILES: [&str; 10] = [
    "unvet-desktop.exe",
    "unvet-cli.exe",
    "NPClient.dll",
    "NPClient64.dll",
    "TrackIR.exe",
    "unvet-uninstall-compatible-layers.exe",
    "LICENSE",
    "README.md",
    "THIRD_PARTY_NOTICES.md",
    WEB_DLL,
];
pub fn product_files(web: bool) -> &'static [&'static str] {
    if web {
        &FILES
    } else {
        &FILES[..FILES.len() - 1]
    }
}
const LIMIT: u64 = 128 * 1024 * 1024;
const MAX_RELEASE_BODY: usize = 64 * 1024;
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

pub fn sanitize_release_body(raw: &str) -> Option<String> {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut out = String::new();
    let mut truncated = false;
    for ch in trimmed.chars() {
        let rep = if ch == '\n' || ch == '\t' {
            None
        } else if ch.is_control()
            || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            Some(format!("⟦U+{:04X}⟧", ch as u32))
        } else {
            None
        };
        let add_len = rep.as_ref().map_or(ch.len_utf8(), String::len);
        if out.len() + add_len > MAX_RELEASE_BODY {
            truncated = true;
            break;
        }
        if let Some(r) = rep {
            out.push_str(&r);
        } else {
            out.push(ch);
        }
    }
    if truncated {
        out.push_str("\n…");
    }
    Some(out)
}

fn trim_published_at(raw: Option<String>) -> Option<String> {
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
impl Manifest {
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join(META);
        ensure!(
            regular(&path)? && path.metadata()?.len() < 65536,
            crate::language::msg(crate::language::Msg::PackageIoCheckTheManifest)
        );
        let m: Self = serde_json::from_slice(&fs::read(path)?)?;
        ensure!(
            m.schema == 2 && m.repository == Policy::for_id(&m.id)?.repo && m.target == TARGET,
            crate::language::msg(crate::language::Msg::PackageIoProductOrPlatformMismatch)
        );
        let policy = Policy::for_id(&m.id)?;
        let files = policy.files(m.files.contains_key(WEB_DLL));
        ensure!(
            m.files.len() == files.len() + 1
                && files
                    .into_iter()
                    .chain([MANAGER])
                    .all(|n| m.files.contains_key(n)),
            crate::language::msg(crate::language::Msg::PackageIoInvalidManagedFileList)
        );
        Ok(m)
    }
    pub fn executable(&self) -> Result<String> {
        Ok(Policy::for_id(&self.id)?.executable)
    }
    pub fn verify(&self, root: &Path) -> Result<()> {
        for (n, h) in &self.files {
            let p = root.join(n);
            ensure!(
                regular(&p)? && hash(&p)? == *h,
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
fn http_agent(body_timeout_secs: u64, global_timeout_secs: Option<u64>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_body(Some(Duration::from_secs(body_timeout_secs)))
        .timeout_global(global_timeout_secs.map(Duration::from_secs))
        .build()
        .into()
}
fn check_status(status: u16, retry_after: Option<&str>) -> Result<()> {
    if status == 200 {
        return Ok(());
    }
    if matches!(status, 403 | 429) {
        if let Some(ra) = retry_after.filter(|s| !s.trim().is_empty()) {
            bail!("HTTP {status} (rate limited; retry after {ra})");
        }
        bail!("HTTP {status} (rate limited)");
    }
    bail!("HTTP {status}");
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
    limit: u64,
    cancel: Option<&AtomicBool>,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<Vec<u8>> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(DownloadCancelled.into());
    }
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
    let mut reader = resp.body_mut().as_reader().take(limit + 1);
    let mut out = Vec::with_capacity(limit.min(8 << 20) as usize);
    let mut buf = [0u8; 65536];
    let mut last_reported = 0u64;
    on_progress(0, limit);
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(DownloadCancelled.into());
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if (out.len() as u64).saturating_add(n as u64) > limit {
            bail!("download exceeded expected size");
        }
        out.extend_from_slice(&buf[..n]);
        let done = out.len() as u64;
        if done.saturating_sub(last_reported) >= 65536 || done == limit {
            last_reported = done;
            on_progress(done, limit);
        }
    }
    Ok(out)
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
                for page in 1..=20 {
                    let data = fetch(
                        &format!(
                            "https://api.github.com/repos/{repo}/releases?per_page=100&page={page}"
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
    fn bytes_with_progress(
        &self,
        offer: &Offer,
        cancel: Option<&AtomicBool>,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Vec<u8>> {
        ensure!(
            offer.policy == Policy::for_id(&offer.policy.id)?,
            crate::language::msg(crate::language::Msg::PackageIoProductDefinitionChanged)
        );
        let repo = &offer.policy.repo;
        let name = format!("{}-{}-windows-x86_64.zip", offer.policy.id, offer.version);
        let limit = offer.size;
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(DownloadCancelled.into());
        }
        match self {
            Self::Directory(dir) => {
                let path = dir.join(name);
                ensure!(
                    regular(&path)? && path.metadata()?.len() <= limit,
                    crate::language::msg(crate::language::Msg::PackageIoPackageMissingOrTooLarge)
                );
                let data = fs::read(path)?;
                on_progress(data.len() as u64, limit);
                Ok(data)
            }
            Self::Github => {
                ensure!(
                    offer.tag == offer.version.to_string()
                        || offer.tag == format!("v{}", offer.version),
                    crate::language::msg(crate::language::Msg::PackageIoTagMismatch)
                );
                fetch_with_progress(
                    &format!(
                        "https://github.com/{repo}/releases/download/{}/{name}",
                        offer.tag
                    ),
                    limit,
                    cancel,
                    on_progress,
                )
            }
        }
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
            fs::write(stage.join(META), serde_json::to_vec_pretty(&next)?)?;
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
        let bytes = self.bytes_with_progress(offer, cancel, &mut |done, total| {
            on_progress(TransferProgress::Downloading { done, total });
        })?;
        on_progress(TransferProgress::Verifying);
        ensure!(
            bytes.len() as u64 == offer.size && Sha256::digest(&bytes)[..] == offer.digest,
            crate::language::msg(crate::language::Msg::PackageIoZipSizeOrSha256Mismatch)
        );
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(DownloadCancelled.into());
        }
        on_progress(TransferProgress::Extracting);
        let m = Self::extract_for(&bytes, &offer.version, stage, &offer.policy)?;
        #[cfg(windows)]
        if matches!(self, Self::Github)
            && m.manager > crate::self_update::current()
            && let Err(e) = crate::self_update::cache_bundle(stage, &m)
        {
            eprintln!("UNPM cache: {e:#}");
        }
        Ok(m)
    }
    pub fn extract(bytes: &[u8], version: &Version, stage: &Path) -> Result<Manifest> {
        Self::extract_for(bytes, version, stage, &Policy::for_id(PRODUCT)?)
    }
    fn extract_for(
        bytes: &[u8],
        version: &Version,
        stage: &Path,
        policy: &Policy,
    ) -> Result<Manifest> {
        ensure!(bytes.len() as u64 <= LIMIT, "ZIP too large");
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
        let prefix = format!("{}-{version}/", policy.id);
        let files = policy.files(zip.file_names().any(|n| n == format!("{prefix}{WEB_DLL}")));
        ensure!(
            zip.len() == files.len() + 2,
            crate::language::msg(crate::language::Msg::PackageIoIncorrectFileCount)
        );
        let mut remaining = LIMIT;
        for name in files.iter().copied().chain([MANAGER, META]) {
            let entry = zip.by_name(&format!("{prefix}{name}"))?;
            ensure!(
                entry.is_file() && !entry.is_symlink() && entry.size() <= remaining,
                crate::language::msg(crate::language::Msg::PackageIoInvalidUncompressedZipSize)
            );
            let size = entry.size();
            let mut file = File::create_new(stage.join(name))?;
            ensure!(
                std::io::copy(&mut entry.take(size + 1), &mut file)? == size,
                crate::language::msg(crate::language::Msg::PackageIoExtractionFailed)
            );
            file.sync_all()?;
            remaining -= size;
        }
        let next = Manifest::load(stage)?;
        ensure!(
            next.id == policy.id && &next.version == version && next.files.len() == files.len() + 1,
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

pub(crate) fn lock(root: &Path) -> Result<File> {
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

fn recover_locked(root: &Path) -> Result<()> {
    recovery::finish(root)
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
        expected.id == offer.policy.id && expected.repository == offer.policy.repo,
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
    let check_write = |name: &str| -> Result<()> {
        File::options()
            .write(true)
            .open(root.join(name))
            .with_context(|| {
                if clients.contains(&name) {
                    crate::language::format(
                        crate::language::Msg::GameBusy,
                        &[("name", &name.to_string())],
                    )
                } else {
                    crate::language::format(
                        crate::language::Msg::AppBusy,
                        &[("name", &name.to_string())],
                    )
                }
            })?;
        Ok(())
    };
    for name in clients.into_iter().filter(|_| vet) {
        check_write(name)?;
    }
    on_progress(TransferProgress::Applying);
    shutdown()?;
    for name in offer.policy.files(was_web).into_iter().chain([META]) {
        check_write(name)?;
    }
    recovery::run(root, expected.files.clone(), &next, staging, |_| Ok(()))
}

#[test]
fn sanitize_release_body_and_date() {
    assert_eq!(sanitize_release_body("   \r\n "), None);
    let b = sanitize_release_body("## Fix\r\n- item\t1\u{202e}evil\u{0007}").unwrap();
    assert!(b.contains("## Fix\n- item\t1⟦U+202E⟧evil⟦U+0007⟧"));
    let huge = "a".repeat(MAX_RELEASE_BODY + 100);
    let clipped = sanitize_release_body(&huge).unwrap();
    assert!(clipped.ends_with("\n…"));
    assert!(clipped.len() <= MAX_RELEASE_BODY + 8);
    assert_eq!(
        trim_published_at(Some("2026-12-25T01:02:03Z".into())),
        Some("2026-12-25".into())
    );
    assert_eq!(trim_published_at(Some("invalid".into())), None);
    assert!(check_status(200, None).is_ok());
    assert!(check_status(429, Some("60")).unwrap_err().to_string().contains("60"));
}
