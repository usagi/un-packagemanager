//! Per-user discovery cache. Product bindings survive disappearance from search.
use crate::{
    catalog::{self, Entry, Media},
    portable::{self, PRODUCT, REPO},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub id: String,
    pub repo: String,
    pub executable: String,
    pub files: Vec<String>,
}
impl Policy {
    pub fn for_id(id: &str) -> Result<Self> {
        let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA")?)
            .join("UNPackageManager");
        Self::for_id_in(&base, id)
    }

    pub fn for_id_in(base: &Path, id: &str) -> Result<Self> {
        ensure!(
            id != "un-packagemanager",
            crate::language::msg(crate::language::Msg::DiagnosticUnpmHasADedicatedUpdatePath)
        );
        if id == PRODUCT {
            return Ok(Self {
                id: id.into(),
                repo: REPO.into(),
                executable: "unvet-desktop.exe".into(),
                files: portable::product_files(false)
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
            });
        }
        ensure!(
            !id.is_empty()
                && id.len() <= 64
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            crate::language::msg(crate::language::Msg::DiagnosticInvalidProduct)
        );
        ensure!(
            base.is_absolute(),
            crate::language::msg(crate::language::Msg::DiagnosticInvalidCatalogPath)
        );
        let bindings = unpm_engine::binding::BindingStore::new(&base);
        let v2_entry = base.join("catalog-v2").join("index.json");
        let v1_dir = base.join("catalog-v1");
        let e = if portable::regular(&v2_entry)? {
            let entries: Vec<Entry> = serde_json::from_slice(&read(&v2_entry, 16 << 20)?)?;
            match entries.into_iter().find(|x| x.product.id == id) {
                Some(found) => found,
                None => serde_json::from_slice(&read(
                    &v1_dir.join(format!("binding-{id}.json")),
                    1 << 20,
                )?)
                .with_context(|| format!("missing catalog entry for {id}"))?,
            }
        } else {
            serde_json::from_slice(&read(&v1_dir.join(format!("binding-{id}.json")), 1 << 20)?)?
        };
        ensure!(
            e.product.id == id,
            crate::language::msg(crate::language::Msg::StoreProductRegistrationMismatch)
        );
        if let Some(pinned) = bindings
            .load(id)
            .map_err(|err| anyhow::anyhow!("{err}"))?
        {
            ensure!(
                pinned.repository_id == e.repository_id && pinned.repo == e.repo,
                crate::language::msg(crate::language::Msg::StoreProductRegistrationChanged)
            );
        }
        policy(&e)
    }
    pub fn files(&self, web: bool) -> Vec<&str> {
        if self.id == PRODUCT && web {
            portable::product_files(true).to_vec()
        } else {
            self.files.iter().map(String::as_str).collect()
        }
    }
}
fn policy(e: &Entry) -> Result<Policy> {
    let p = &e.product;
    p.validate()?;
    p.check_origin(&e.repo)?;
    ensure!(
        e.repository_id != 0 && catalog::repo_ok(&e.repo),
        crate::language::msg(crate::language::Msg::DiagnosticInvalidRepository)
    );
    let spec = p.platform.windows.as_ref().context(crate::language::msg(
        crate::language::Msg::DiagnosticNoWindowsPackage,
    ))?;
    let mut files = spec.files.clone();
    files.sort();
    let result = Policy {
        id: p.id.clone(),
        repo: e.repo.clone(),
        executable: spec.executable.clone(),
        files,
    };
    if p.id == PRODUCT || e.repo == REPO {
        let mut fixed = Policy::for_id(PRODUCT)?;
        fixed.files.sort();
        ensure!(
            result == fixed,
            crate::language::msg(crate::language::Msg::StoreUnvetReleaseRequirementsChanged)
        );
    }
    Ok(result)
}
fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    ensure!(
        portable::regular(path)?,
        crate::language::msg(crate::language::Msg::DiagnosticMissingFile)
    );
    let mut b = vec![];
    fs::File::open(path)?.take(limit + 1).read_to_end(&mut b)?;
    ensure!(
        b.len() as u64 <= limit,
        crate::language::msg(crate::language::Msg::DiagnosticFileTooLarge)
    );
    Ok(b)
}
fn save(path: &Path, data: &[u8]) -> Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    f.write_all(data)?;
    f.as_file().sync_all()?;
    f.persist(path)?;
    Ok(())
}
pub struct Store {
    dir: PathBuf,
    legacy_dir: PathBuf,
    bindings: unpm_engine::binding::BindingStore,
    #[cfg(not(feature = "rehearsal"))]
    agent: ureq::Agent,
}
impl Store {
    pub fn open(base: &Path) -> Result<Self> {
        let dir = base.join("catalog-v2");
        let legacy_dir = base.join("catalog-v1");
        let bindings = unpm_engine::binding::BindingStore::new(base);
        fs::create_dir_all(&dir)?;
        ensure!(
            dir.is_absolute() && portable::directory(&dir)?,
            crate::language::msg(crate::language::Msg::DiagnosticInvalidCache)
        );
        Ok(Self {
            dir,
            legacy_dir,
            bindings,
            #[cfg(not(feature = "rehearsal"))]
            agent: ureq::Agent::config_builder()
                .https_only(true)
                .max_redirects(0)
                .timeout_global(Some(Duration::from_secs(15)))
                .build()
                .into(),
        })
    }
    fn get(&self, url: &str, max: u64) -> Result<Vec<u8>> {
        #[cfg(feature = "rehearsal")]
        {
            let root = self.dir.parent().unwrap().parent().unwrap();
            ensure!(
                root.join("atelier-v1.trial").is_file(),
                "isolation required"
            );
            if url.starts_with("https://api.github.com/search/") {
                return read(&root.join("catalog/search.json"), max);
            }
            let path = url
                .strip_prefix("https://raw.githubusercontent.com/usagi/")
                .context("trial url")?;
            return read(&root.join("catalog").join(path), max);
        }
        #[cfg(not(feature = "rehearsal"))]
        {
            let mut r = self
                .agent
                .get(url)
                .header("User-Agent", "UNPackageManager")
                .call()?;
            ensure!(r.status() == 200, "catalog HTTP {}", r.status());
            Ok(r.body_mut().with_config().limit(max).read_to_vec()?)
        }
    }
    fn index(&self) -> PathBuf {
        self.dir.join("index.json")
    }
    pub fn cached(&self) -> Result<Vec<Entry>> {
        let idx = if portable::regular(&self.index())? {
            self.index()
        } else {
            self.legacy_dir.join("index.json")
        };
        let entries: Vec<Entry> = serde_json::from_slice(&read(&idx, 16 << 20)?)?;
        let mut ids = std::collections::BTreeSet::new();
        let mut valid = Vec::with_capacity(entries.len());
        for e in entries {
            let Ok(p) = policy(&e) else {
                continue;
            };
            if !ids.insert(e.product.id.clone()) {
                continue;
            }
            if let Ok(Some(binding)) = self.bindings.load(&p.id)
                && (e.repository_id != binding.repository_id || e.repo != binding.repo)
            {
                eprintln!(
                    "catalog binding conflict isolated for {}: {} ({}) vs {} ({})",
                    p.id, e.repo, e.repository_id, binding.repo, binding.repository_id
                );
                continue;
            }
            valid.push(e);
        }
        Ok(valid)
    }
    pub fn fresh(&self) -> bool {
        let idx = if self.index().is_file() {
            self.index()
        } else {
            self.legacy_dir.join("index.json")
        };
        idx.metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|d| d < Duration::from_secs(86400))
    }
    pub fn refresh(&self) -> Result<Vec<Entry>> {
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join("refresh.lock"))?;
        lock.try_lock().context(crate::language::msg(
            crate::language::Msg::StoreAnotherUnpmInstanceIsUpdating,
        ))?;
        let mut entries = catalog::discover(|url, m| self.get(url, m))?;
        entries.retain(|e| e.product.platform.windows.is_some());
        let mut accepted = Vec::with_capacity(entries.len());
        for e in entries {
            let p = match policy(&e) {
                Ok(p) => p,
                Err(err) => {
                    eprintln!("catalog policy rejected {}: {err:#}", e.product.id);
                    continue;
                }
            };
            let cand = unpm_engine::binding::CatalogBinding::new(
                &p.id,
                e.repository_id,
                &e.repo,
                Some(p.executable.clone()),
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
        ensure!(
            bytes.len() <= 16 << 20,
            crate::language::msg(crate::language::Msg::DiagnosticCatalogTooLarge)
        );
        save(&self.index(), &bytes)?;
        Ok(accepted)
    }
    pub fn image(&self, e: &Entry, m: &Media) -> Result<Vec<u8>> {
        let fname = format!("{}.png", m.sha256);
        let path = self.dir.join(&fname);
        if let Ok(b) = read(&path, catalog::MAX_IMAGE)
            && m.verify(&b).is_ok()
        {
            return Ok(b);
        }
        let legacy_path = self.legacy_dir.join(&fname);
        if let Ok(b) = read(&legacy_path, catalog::MAX_IMAGE)
            && m.verify(&b).is_ok()
        {
            return Ok(b);
        }
        let b = self.get(
            &format!(
                "https://raw.githubusercontent.com/{}/HEAD/{}",
                e.repo, m.path
            ),
            catalog::MAX_IMAGE,
        )?;
        m.verify(&b)?;
        save(&path, &b)?;
        Ok(b)
    }
}
