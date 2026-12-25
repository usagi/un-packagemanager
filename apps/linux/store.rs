//! Linux catalog cache, product bindings, and release offer fetcher.
use super::*;
use crate::{
    backend::{self, LinuxSpec},
    catalog_data::{self as data, Entry, Product},
};
use semver::Version;
use serde::Deserialize;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use unpm_engine::{
    error::{EngineError, ErrorCode},
    feed::check_http_status,
    paths::UserPaths,
    sanitize::{sanitize_release_body, trim_published_at},
};

#[derive(Clone, Debug)]
pub struct LinuxOffer {
    pub spec: LinuxSpec,
    pub repo: String,
    pub version: Version,
    pub tag: String,
    pub prerelease: bool,
    pub body: Option<String>,
    pub published_at: Option<String>,
    pub digest: [u8; 32],
    pub size: u64,
    pub min_unpm: Option<Version>,
}

impl LinuxOffer {
    pub fn sha256(&self) -> String {
        hex::encode(self.digest)
    }

    pub fn megabytes(&self) -> f64 {
        self.size as f64 / 1_048_576.0
    }

    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub fn product(&self) -> &str {
        &self.spec.id
    }

    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub fn repo(&self) -> &str {
        &self.repo
    }
}

#[derive(Deserialize)]
struct ReleaseDoc {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    published_at: Option<String>,
    assets: Vec<AssetDoc>,
}

#[derive(Deserialize)]
struct AssetDoc {
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
}

fn parse_release_offer(doc: ReleaseDoc, repo: &str, spec: &LinuxSpec) -> Option<LinuxOffer> {
    if doc.draft {
        return None;
    }
    let version = Version::parse(doc.tag_name.strip_prefix('v').unwrap_or(&doc.tag_name)).ok()?;
    if !version.build.is_empty() {
        return None;
    }
    let asset_name = spec.archive_filename(&version.to_string()).ok()?;
    let mut assets = doc.assets.into_iter().filter(|a| a.name == asset_name);
    let asset = assets.next()?;
    if assets.next().is_some() || asset.state != "uploaded" || !(1..=MAX).contains(&asset.size) {
        return None;
    }
    let digest: [u8; 32] = hex::decode(asset.digest?.strip_prefix("sha256:")?)
        .ok()?
        .try_into()
        .ok()?;
    Some(LinuxOffer {
        spec: spec.clone(),
        repo: repo.to_owned(),
        prerelease: doc.prerelease || !version.pre.is_empty(),
        version,
        tag: doc.tag_name,
        body: doc.body.as_deref().and_then(sanitize_release_body),
        published_at: trim_published_at(doc.published_at),
        digest,
        size: asset.size,
        min_unpm: None,
    })
}

fn http_agent(body_timeout_secs: u64, global_timeout_secs: Option<u64>, redirects: u32) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .http_status_as_error(false)
        .max_redirects(redirects)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_body(Some(Duration::from_secs(body_timeout_secs)))
        .timeout_global(global_timeout_secs.map(Duration::from_secs))
        .build()
        .into()
}

pub fn http_get(url: &str, limit: u64, redirects: u32) -> Result<Vec<u8>> {
    let agent = http_agent(30, Some(60), redirects);
    let mut resp = agent
        .get(url)
        .header("User-Agent", "UNPackageManager")
        .call()?;
    let ra = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    check_http_status(resp.status().as_u16(), ra.as_deref())?;
    Ok(resp
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()?)
}

fn http_get_progress(
    url: &str,
    limit: u64,
    redirects: u32,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<Vec<u8>> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(EngineError::new(ErrorCode::Cancelled, "download cancelled").into());
    }
    let agent = http_agent(30, None, redirects);
    let mut resp = agent
        .get(url)
        .header("User-Agent", "UNPackageManager")
        .call()?;
    let ra = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    check_http_status(resp.status().as_u16(), ra.as_deref())?;
    let mut reader = resp.body_mut().as_reader().take(limit + 1);
    let mut out = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(EngineError::new(ErrorCode::Cancelled, "download cancelled").into());
        }
        let n = reader.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        ensure!((out.len() + n) as u64 <= limit, "response exceeds expected size");
        out.extend_from_slice(&chunk[..n]);
        on_progress(out.len() as u64, limit);
    }
    Ok(out)
}

#[derive(Clone, Debug)]
pub enum LinuxSource {
    Github,
    #[cfg(feature = "rehearsal")]
    Directory(PathBuf),
}

impl LinuxSource {
    pub fn from_env() -> Result<Self> {
        #[cfg(feature = "rehearsal")]
        {
            let paths = UserPaths::from_env()?;
            let marker = paths.data_dir.join("linux-v1.trial");
            ensure!(marker.is_file(), "isolated Linux test profile required");
            return Ok(Self::Directory(paths.data_dir.join("releases")));
        }
        #[cfg(not(feature = "rehearsal"))]
        Ok(Self::Github)
    }

    pub fn offers_for(&self, repo: &str, spec: &LinuxSpec) -> Result<Vec<LinuxOffer>> {
        let mut out = Vec::new();
        match self {
            #[cfg(feature = "rehearsal")]
            Self::Directory(dir) => {
                let entries: Vec<ReleaseDoc> =
                    serde_json::from_slice(&fs::read(dir.join("releases.json"))?)?;
                out.extend(
                    entries
                        .into_iter()
                        .filter_map(|doc| parse_release_offer(doc, repo, spec)),
                );
            }
            Self::Github => {
                for page in 1..=20 {
                    let data = http_get(
                        &format!("https://api.github.com/repos/{repo}/releases?per_page=100&page={page}"),
                        8 << 20,
                        0,
                    )?;
                    let entries: Vec<ReleaseDoc> = serde_json::from_slice(&data)?;
                    let last = entries.len() < 100;
                    out.extend(
                        entries
                            .into_iter()
                            .filter_map(|doc| parse_release_offer(doc, repo, spec)),
                    );
                    if last {
                        break;
                    }
                }
            }
        }
        out.sort_by(|a, b| b.version.cmp(&a.version));
        ensure!(!out.windows(2).any(|w| w[0].version == w[1].version), "duplicate release version");
        Ok(out)
    }

    #[allow(dead_code)]
    pub fn download_and_stage(
        &self,
        root: &Path,
        offer: &LinuxOffer,
        cancel: Option<&AtomicBool>,
        on_progress: impl FnMut(u64, u64),
    ) -> Result<()> {
        let bytes = self.download_offer_bytes(offer, cancel, on_progress)?;
        self.stage_offer_bytes(root, offer, &bytes)
    }

    pub fn download_offer_bytes(
        &self,
        offer: &LinuxOffer,
        cancel: Option<&AtomicBool>,
        mut on_progress: impl FnMut(u64, u64),
    ) -> Result<Vec<u8>> {
        let name = offer.spec.archive_filename(&offer.version.to_string())?;
        let bytes = match self {
            #[cfg(feature = "rehearsal")]
            Self::Directory(dir) => {
                let b = bounded(&dir.join(&name), offer.size)?;
                on_progress(b.len() as u64, offer.size);
                b
            }
            Self::Github => http_get_progress(
                &format!(
                    "https://github.com/{}/releases/download/{}/{name}",
                    offer.repo, offer.tag
                ),
                offer.size,
                5,
                cancel,
                &mut on_progress,
            )?,
        };
        let expected = offer.sha256();
        ensure!(
            bytes.len() as u64 == offer.size && hash(&bytes) == expected,
            crate::language::msg(crate::language::Msg::DiagnosticReleaseAssetMismatch)
        );
        Ok(bytes)
    }

    pub fn stage_offer_bytes(
        &self,
        root: &Path,
        offer: &LinuxOffer,
        bytes: &[u8],
    ) -> Result<()> {
        let name = offer.spec.archive_filename(&offer.version.to_string())?;
        let expected = offer.sha256();
        let temp = tempfile::tempdir()?;
        let archive_path = temp.path().join(&name);
        create(&archive_path, bytes, 0o600)?;
        backend::stage_spec(
            &offer.spec,
            root,
            &offer.version.to_string(),
            &archive_path,
            &expected,
            None,
        )
    }
}

pub struct LinuxCatalogStore {
    cache_dir: PathBuf,
    legacy_cache_dir: PathBuf,
    bindings: unpm_engine::binding::BindingStore,
}

impl LinuxCatalogStore {
    pub fn open(paths: &UserPaths) -> Result<Self> {
        let cache_dir = paths.cache_dir.join("catalog-v2");
        let legacy_cache_dir = paths.cache_dir.join("catalog-v1");
        let bindings = unpm_engine::binding::BindingStore::new(&paths.data_dir);
        fs::create_dir_all(&cache_dir)?;
        fs::create_dir_all(bindings.v2_dir())?;
        Ok(Self {
            cache_dir,
            legacy_cache_dir,
            bindings,
        })
    }

    pub fn cached(&self) -> Result<Vec<Entry>> {
        let p = self.cache_dir.join("index.json");
        let path = if exists(&p)? {
            p
        } else {
            let old = self.legacy_cache_dir.join("index.json");
            if !exists(&old)? {
                return Ok(Vec::new());
            }
            old
        };
        let entries: Vec<Entry> = serde_json::from_slice(&bounded(&path, 16 << 20)?)?;
        let mut valid = Vec::with_capacity(entries.len());
        for e in entries {
            // R2-10: re-validate every cached product so corrupt/invalid min-unpm cannot bypass checks.
            if let Err(err) = e.product.validate() {
                eprintln!("cached catalog entry rejected for {}: {err:#}", e.product.id);
                continue;
            }
            if let Ok(Some(pinned)) = self.bindings.load(&e.product.id)
                && (pinned.repository_id != e.repository_id || pinned.repo != e.repo)
            {
                eprintln!(
                    "catalog binding conflict isolated for {}: {} ({}) vs {} ({})",
                    e.product.id, e.repo, e.repository_id, pinned.repo, pinned.repository_id
                );
                continue;
            }
            valid.push(e);
        }
        Ok(valid)
    }

    pub fn refresh(&self) -> Result<Vec<Entry>> {
        #[cfg(feature = "rehearsal")]
        let entries = {
            let paths = UserPaths::from_env()?;
            let p = paths.data_dir.join("catalog-index.json");
            let mut items: Vec<Entry> = serde_json::from_slice(&bounded(&p, 16 << 20)?)?;
            items.retain(|e| e.product.platform.linux.is_some());
            items
        };
        #[cfg(not(feature = "rehearsal"))]
        let entries = {
            let mut items = data::discover(|url, max| http_get(url, max, 0))?;
            items.retain(|e| e.product.platform.linux.is_some());
            items
        };
        let mut accepted = Vec::with_capacity(entries.len());
        for e in entries {
            let exec = e
                .product
                .platform
                .linux
                .as_ref()
                .map(|l| l.launch.clone())
                .filter(|s| s != "managed");
            let cand = unpm_engine::binding::CatalogBinding::new(
                &e.product.id,
                e.repository_id,
                &e.repo,
                exec,
            );
            match self.bindings.verify_or_pin(&cand) {
                Ok(_) => accepted.push(e),
                Err(conflict) => {
                    eprintln!("catalog binding conflict isolated: {conflict}");
                }
            }
        }
        let previous = self.cached().unwrap_or_default();
        let mut seen_ids: std::collections::BTreeSet<String> = accepted
            .iter()
            .map(|e| e.product.id.clone())
            .collect();
        for old in previous {
            if seen_ids.contains(&old.product.id) {
                continue;
            }
            if let Ok(Some(binding)) = self.bindings.load(&old.product.id)
                && binding.repository_id == old.repository_id
                && binding.repo == old.repo
            {
                seen_ids.insert(old.product.id.clone());
                accepted.push(old);
            }
        }
        let bytes = serde_json::to_vec(&accepted)?;
        let mut f = tempfile::NamedTempFile::new_in(&self.cache_dir)?;
        f.write_all(&bytes)?;
        f.as_file().sync_all()?;
        f.persist(self.cache_dir.join("index.json"))?;
        Ok(accepted)
    }

    /// The list was fetched recently enough to skip the network.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub fn fresh(&self) -> bool {
        self.cache_dir
            .join("index.json")
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|d| d < Duration::from_secs(86_400)))
    }

    /// A listed picture, checked against its digest and kept for the next start.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub fn image(&self, e: &Entry, m: &data::Media) -> Result<Vec<u8>> {
        let path = self.cache_dir.join(format!("{}.png", m.sha256));
        if let Ok(b) = bounded(&path, data::MAX_IMAGE)
            && m.verify(&b).is_ok()
        {
            return Ok(b);
        }
        let b = http_get(
            &format!("https://raw.githubusercontent.com/{}/HEAD/{}", e.repo, m.path),
            data::MAX_IMAGE,
            0,
        )?;
        m.verify(&b)?;
        let mut f = tempfile::NamedTempFile::new_in(&self.cache_dir)?;
        f.write_all(&b)?;
        f.persist(&path)?;
        Ok(b)
    }

    pub fn spec_and_min_unpm(&self, id: &str) -> Result<(String, LinuxSpec, Option<Version>)> {
        let entries = self.cached()?;
        if let Some(e) = entries.into_iter().find(|e| e.product.id == id) {
            if let Ok(Some(pinned)) = self.bindings.load(id) {
                ensure!(
                    pinned.repository_id == e.repository_id && pinned.repo == e.repo,
                    "catalog binding conflict for {id}"
                );
            }
            let spec = if id == backend::AGENT_LINK_ID {
                LinuxSpec::agent_link()
            } else {
                LinuxSpec::from_product(&e.product)?
            };
            return Ok((e.repo, spec, e.product.min_unpm()));
        }
        if id == backend::AGENT_LINK_ID {
            // Explicit legacy fallback when un-agent-link is not present in local cache.
            return Ok(("usagi/un-agent-link".to_owned(), LinuxSpec::agent_link(), None));
        }
        anyhow::bail!("unknown Linux catalog product: {id}")
    }

    pub fn spec_for(&self, id: &str) -> Result<(String, LinuxSpec)> {
        let (repo, spec, _) = self.spec_and_min_unpm(id)?;
        Ok((repo, spec))
    }

    #[allow(dead_code)]
    pub fn entry_for(&self, id: &str) -> Result<Option<Entry>> {
        Ok(self.cached()?.into_iter().find(|e| e.product.id == id))
    }
}

pub fn candidate_index(
    offers: &[LinuxOffer],
    installed: Option<&Version>,
    channel: unpm_engine::placement::Channel,
) -> Option<usize> {
    offers
        .iter()
        .enumerate()
        .filter(|(_, o)| {
            channel.accepts(&o.version, o.prerelease)
                && installed.is_none_or(|v| o.version.cmp_precedence(v).is_gt())
        })
        .max_by(|(_, a), (_, b)| a.version.cmp_precedence(&b.version))
        .map(|(i, _)| i)
}

#[allow(dead_code)]
pub fn product_title(p: &Product) -> &str {
    &p.name
}

#[test]
fn release_offer_parses_notes_and_rejects_bad_assets() {
    let spec = LinuxSpec {
        id: "demo-app".into(),
        directory: "DemoApp".into(),
        files: vec!["demo-app".into(), "LICENSE".into()],
        executables: vec!["demo-app".into()],
        launch: "demo-app".into(),
    };
    let doc = ReleaseDoc {
        tag_name: "1.2.0".into(),
        draft: false,
        prerelease: false,
        body: Some("## Notes\r\n- item\u{202e}x".into()),
        published_at: Some("2026-12-25T05:00:00Z".into()),
        assets: vec![AssetDoc {
            name: "demo-app-1.2.0-linux-x86_64.tar.gz".into(),
            state: "uploaded".into(),
            size: 123,
            digest: Some(format!("sha256:{}", "a".repeat(64))),
        }],
    };
    let o = parse_release_offer(doc, "usagi/demo-app", &spec).unwrap();
    assert_eq!(o.version, Version::new(1, 2, 0));
    assert_eq!(o.published_at.as_deref(), Some("2026-12-25"));
    assert_eq!(o.body.as_deref(), Some("## Notes\n- item⟦U+202E⟧x"));
    assert!(!o.prerelease);
    let bad = ReleaseDoc {
        tag_name: "1.2.0".into(),
        draft: false,
        prerelease: false,
        body: None,
        published_at: None,
        assets: vec![AssetDoc {
            name: "demo-app-1.2.0-linux-x86_64.tar.gz".into(),
            state: "uploaded".into(),
            size: 123,
            digest: None,
        }],
    };
    assert!(parse_release_offer(bad, "usagi/demo-app", &spec).is_none());
}
