//! Only reviewed cache formats and verified placements authorize cleanup.
//! A live catalog or a folder name alone never grants delete permission.
use super::{
    App, Completion, Entry, Install, Listing, inspect,
    language::{Msg, msg},
};
#[cfg(not(windows))]
use crate::catalog_data::StorageKind;
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};
#[cfg(windows)]
use un_packagemanager::catalog::StorageKind;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Profile {
    textures: bool,
    pipelines: bool,
}
impl Profile {
    pub fn from_listing(listing: Option<&Listing>) -> Self {
        let mut profile = Self::default();
        let Some(e) = listing else { return profile };
        if !cfg!(windows)
            || e.product.id != "un-avatar"
            || e.repo != "usagi/un-avatar"
            || e.repository_id != 1245208195
            || e.product.validate().is_err()
        {
            return profile;
        }
        for item in e.product.storage_declarations().unwrap_or_default().iter() {
            if item.kind == StorageKind::Cache {
                match item.path.as_str() {
                    "texture-cache/v1" => profile.textures = true,
                    "pipeline-cache/v1" => profile.pipelines = true,
                    _ => {}
                }
            }
        }
        profile
    }
    fn receipt(base: &Path, id: u32) -> PathBuf {
        base.join("storage-v1").join(format!("{id}.json"))
    }
    pub fn save(self, base: &Path, id: u32, root: &Path) -> Result<()> {
        if self == Self::default() {
            return Ok(());
        }
        let file = Self::receipt(base, id);
        let dir = file.parent().unwrap();
        fs::create_dir_all(dir)?;
        ensure!(directory(dir)?, "unsafe receipt directory");
        let tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(tmp.as_file(), &(root.canonicalize()?, self))?;
        tmp.as_file().sync_all()?;
        tmp.persist(file)?;
        Ok(())
    }
    pub fn forget(base: &Path, id: u32) -> Result<()> {
        let f = Self::receipt(base, id);
        if f.try_exists()? {
            ensure!(directory(f.parent().unwrap())?, "unsafe receipt directory");
            fs::remove_file(f)?;
        }
        Ok(())
    }
    fn load(base: &Path, e: &Entry) -> Result<Self> {
        if e.product != "un-avatar" {
            return Ok(Self::default());
        }
        let file = Self::receipt(base, e.id);
        if !file.try_exists()? {
            return Ok(Self::default());
        }
        ensure!(
            directory(file.parent().unwrap())? && !linked(&file.symlink_metadata()?),
            "unsafe receipt"
        );
        let (root, profile): (PathBuf, Self) = serde_json::from_slice(&fs::read(file)?)?;
        ensure!(root == e.path.canonicalize()?, "storage placement changed");
        Ok(profile)
    }
}
#[derive(Default)]
pub(super) struct Choice {
    pub token: Arc<()>,
    pub scan: Scan,
    pub clear: bool,
}
#[derive(Default)]
pub(super) enum Scan {
    #[default]
    None,
    Loading,
    Shared,
    Blocked,
    Ready(Plan),
}
impl Choice {
    pub fn start(app: &App, r: &Install) -> Result<Self> {
        let mut choice = Self::default();
        if !cfg!(windows) || r.product != "un-avatar" {
            return Ok(choice);
        }
        if app.rows.iter().filter(|o| o.product == r.product).count() != 1 {
            choice.scan = Scan::Shared;
            return Ok(choice);
        }
        let token = choice.token.clone();
        let base = app.base.clone();
        let e = r.entry.clone();
        let proxy = app.proxy.clone();
        choice.scan = Scan::Loading;
        std::thread::Builder::new().spawn(move || {
            let scan = match Plan::read(&base, &e) {
                Ok(Some(p)) => Scan::Ready(p),
                Ok(None) => Scan::None,
                Err(err) => {
                    eprintln!("cache: {err:#}");
                    Scan::Blocked
                }
            };
            let _ = proxy.send_event(Completion::Storage(token, scan));
        })?;
        Ok(choice)
    }
    pub fn default_clear(&self) -> bool {
        matches!(&self.scan, Scan::Ready(p) if p.installed && !p.files.is_empty())
    }
    pub fn available(&self) -> bool {
        matches!(&self.scan,Scan::Ready(p) if !p.files.is_empty())
    }
    pub fn label(&self) -> String {
        match &self.scan {
            Scan::None => String::new(),
            Scan::Loading => msg(Msg::CacheChecking).into(),
            Scan::Shared => msg(Msg::CacheShared).into(),
            Scan::Blocked => msg(Msg::CacheBlocked).into(),
            Scan::Ready(p) if p.files.is_empty() => msg(Msg::CacheEmpty).into(),
            Scan::Ready(p) => {
                let n = p.files.iter().map(|f| f.size).sum::<u64>();
                let size = if n >= 1 << 30 {
                    format!("{:.2} GiB", n as f64 / 1073741824.)
                } else if n >= 1 << 20 {
                    format!("{:.1} MiB", n as f64 / 1048576.)
                } else {
                    format!("{} KiB", n.div_ceil(1024))
                };
                format!("{} · {size}", msg(Msg::CacheClear))
            }
        }
    }
    pub fn plan(self) -> Result<Option<Plan>> {
        if !self.clear {
            return Ok(None);
        }
        ensure!(self.available(), "{}", msg(Msg::CacheChanged));
        match self.scan {
            Scan::Ready(p) => Ok(Some(p)),
            _ => unreachable!(),
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
struct Item {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Plan {
    installed: bool,
    profile: Profile,
    files: Vec<Item>,
}

fn linked(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        m.is_symlink()
    }
}
fn directory(dir: &Path) -> Result<bool> {
    ensure!(dir.is_absolute(), "relative cache root");
    for p in dir.ancestors().collect::<Vec<_>>().into_iter().rev() {
        match p.symlink_metadata() {
            Ok(m) => ensure!(!linked(&m) && m.is_dir(), "unsafe cache path"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(true)
}
fn recognized(path: &Path, texture: bool) -> Result<bool> {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return Ok(false);
    };
    if !texture {
        let matches = name
            .strip_prefix("wgpu_pipeline_cache_vulkan_")
            .and_then(|s| s.strip_suffix("-wgpu29-v1.upc"))
            .and_then(|s| s.split_once('_'))
            .is_some_and(|(a, b)| {
                [a, b]
                    .iter()
                    .all(|s| s.parse::<u32>().is_ok_and(|n| n.to_string() == *s))
            });
        if !matches {
            return Ok(false);
        }
        let mut bytes = [0; 8];
        fs::File::open(path)?.read_exact(&mut bytes)?;
        return Ok(&bytes == b"WGPUPLCH");
    }
    let Some((key, suffix)) = name.split_once('.') else {
        return Ok(false);
    };
    if key.len() != 16
        || !key
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Ok(false);
    }
    let magic = match suffix {
        "utxc" => b"UNATXC1\0",
        "ucube" => b"UNACUB1\0",
        "0.utbc" | "1.utbc" | "2.utbc" | "3.utbc" | "4.utbc" => b"UNATBC2\0",
        _ => return Ok(false),
    };
    let mut bytes = [0; 8];
    fs::File::open(path)?.read_exact(&mut bytes)?;
    Ok(&bytes == magic)
}
fn scan(root: &Path, profile: Profile) -> Result<Plan> {
    let mut files = Vec::new();
    for (suffix, enabled, texture) in [
        ("texture-cache/v1", profile.textures, true),
        ("pipeline-cache/v1", profile.pipelines, false),
    ] {
        if !enabled {
            continue;
        }
        let dir = root.join(suffix);
        if !directory(&dir)? {
            continue;
        }
        for item in fs::read_dir(&dir)? {
            let path = item?.path();
            let m = path.symlink_metadata()?;
            ensure!(!linked(&m), "cache link");
            if m.is_file() && m.len() >= 8 && recognized(&path, texture)? {
                files.push(Item {
                    path,
                    size: m.len(),
                    modified: m.modified()?,
                })
            }
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Plan {
        profile,
        files,
        installed: false,
    })
}
impl Plan {
    fn read(base: &Path, e: &Entry) -> Result<Option<Self>> {
        let mut profile = Profile::load(base, e)?;
        let installed = profile != Profile::default();
        #[cfg(windows)]
        if !installed {
            // No implicit opt-in for placements predating storage receipts.
            let cached = super::Store::open(base)?.cached()?;
            profile = Profile::from_listing(
                cached
                    .iter()
                    .find(|listing| listing.product.id == e.product),
            );
        }
        if std::env::var_os("UN_AVATAR_TEXTURE_CACHE_DIR").is_some() {
            profile.textures = false;
        }
        if profile == Profile::default() {
            return Ok(None);
        }
        check_placement(base, e, true)?;
        #[cfg(windows)]
        let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("missing cache base")?)
            .join("UN Avatar");
        #[cfg(not(windows))]
        let root = unpm_engine::paths::UserPaths::from_env()?
            .cache_dir
            .parent()
            .context("missing cache base")?
            .join("un-avatar");
        ensure!(
            !root.starts_with(&e.path) && !e.path.starts_with(&root),
            "overlapping storage"
        );
        let mut plan = scan(&root, profile)?;
        plan.installed = installed;
        Ok(Some(plan))
    }
    pub fn verify(&self, base: &Path, e: &Entry) -> Result<()> {
        ensure!(
            Self::read(base, e)?.as_ref() == Some(self),
            "{}",
            msg(Msg::CacheChanged)
        );
        Ok(())
    }
    pub fn after_uninstall(self, base: &Path, e: &Entry) -> Result<()> {
        #[cfg(windows)]
        let entries = super::Index::load(base)?.entries;
        #[cfg(not(windows))]
        let entries = super::LibraryStore::new(base).load()?;
        ensure!(
            !entries.iter().any(|r| r.product == e.product),
            "{}",
            msg(Msg::CacheChanged)
        );
        #[cfg(windows)]
        cache_idle()?;
        self.erase()
    }
    pub fn erase(self) -> Result<()> {
        for f in self.files {
            ensure!(
                directory(f.path.parent().unwrap())?,
                "{}",
                msg(Msg::CacheChanged)
            );
            let m = f.path.symlink_metadata()?;
            ensure!(
                m.is_file()
                    && !linked(&m)
                    && m.len() == f.size
                    && m.modified()? == f.modified
                    && recognized(&f.path, f.path.extension().is_none_or(|s| s != "upc"))?,
                "{}",
                msg(Msg::CacheChanged)
            );
            fs::remove_file(&f.path).context(msg(Msg::CachePartial))?;
        }
        Ok(())
    }
}
pub(super) fn check_placement(base: &Path, e: &Entry, exclusive: bool) -> Result<()> {
    #[cfg(windows)]
    let entries = super::Index::load(base)?.entries;
    #[cfg(not(windows))]
    let entries = super::LibraryStore::new(base).load()?;
    let mut count = 0;
    let mut found = false;
    for r in entries {
        if r.product != e.product {
            continue;
        }
        count += 1;
        #[cfg(windows)]
        if r == *e {
            found = true;
        }
        #[cfg(not(windows))]
        if r.id == e.id && r.root == e.path {
            found = true;
        }
    }
    ensure!(
        found && (!exclusive || count == 1),
        "{}",
        msg(Msg::CacheChanged)
    );
    let m = inspect(&e.path)?;
    ensure!(
        m.id == e.product && m.version == e.version,
        "{}",
        msg(Msg::CacheChanged)
    );
    #[cfg(windows)]
    {
        ensure!(
            m.executable_digest()? == e.digest && (!exclusive || m.repository == "usagi/un-avatar"),
            "{}",
            msg(Msg::CacheChanged)
        );
        ensure!(
            !super::update::in_use(&e.path, &m, None),
            "{}",
            msg(Msg::CacheBusy)
        );
        if exclusive {
            cache_idle()?;
            ensure!(
                m.executable()? == "un-avatar.exe",
                "{}",
                msg(Msg::CacheChanged)
            );
            for member in [
                "un-avatar.exe",
                "un-avatar-cli.exe",
                "un-avatar-renderer.exe",
            ] {
                let file = e.path.join(member);
                ensure!(
                    file.symlink_metadata()
                        .is_ok_and(|m| m.is_file() && !linked(&m)),
                    "{}",
                    msg(Msg::CacheChanged)
                );
                ensure!(
                    m.files.get(member) == Some(&super::portable::hash(&file)?),
                    "{}",
                    msg(Msg::CacheChanged)
                );
            }
        }
    }
    #[cfg(not(windows))]
    {
        ensure!(m.digest == e.digest, "{}", msg(Msg::CacheChanged));
        ensure!(!super::in_use(&e.path), "{}", msg(Msg::CacheBusy));
    }
    Ok(())
}

#[cfg(windows)]
fn cache_idle() -> Result<()> {
    let mut busy = false;
    super::origin::try_each_process(|entry| {
        let n = &entry.szExeFile;
        let name =
            String::from_utf16_lossy(&n[..n.iter().position(|c| *c == 0).unwrap_or(n.len())]);
        busy = [
            "un-avatar.exe",
            "un-avatar-cli.exe",
            "un-avatar-renderer.exe",
        ]
        .iter()
        .any(|a| a.eq_ignore_ascii_case(&name));
        busy
    })?;
    ensure!(!busy, "{}", msg(Msg::CacheBusy));

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const ALL: Profile = Profile {
        textures: true,
        pipelines: true,
    };

    #[test]
    fn only_known_cache_formats_are_removed() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let tex = root.join("texture-cache/v1");
        let pipe = root.join("pipeline-cache/v1");
        fs::create_dir_all(&tex)?;
        fs::create_dir_all(&pipe)?;
        let key = "0123456789abcdef";
        let keep = [
            root.join("settings.json"),
            tex.join("note"),
            tex.join(format!("{key}.utxc")),
            pipe.join("wgpu_pipeline_cache_vulkan_123_456-wgpu29-v1.upc"),
        ];
        for path in &keep {
            fs::write(path, b"not cache")?;
        }
        fs::write(tex.join(format!("{key}.ucube")), b"UNACUB1\0")?;
        fs::write(tex.join(format!("{key}.0.utbc")), b"UNATBC2\0")?;
        fs::write(
            pipe.join("wgpu_pipeline_cache_vulkan_1_2-wgpu29-v1.upc"),
            b"WGPUPLCH",
        )?;
        let plan = scan(&root, ALL)?;
        assert_eq!(plan.files.len(), 3);
        plan.erase()?;
        assert!(scan(&root, ALL)?.files.is_empty());
        for path in keep {
            assert_eq!(fs::read(path)?, b"not cache");
        }
        Ok(())
    }

    #[test]
    fn replaced_files_and_redirects_are_never_removed() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let tex = root.join("texture-cache/v1");
        fs::create_dir_all(&tex)?;
        let item = tex.join("0123456789abcdef.utxc");
        fs::write(&item, b"UNATXC1\0")?;
        let plan = scan(&root, ALL)?;
        fs::write(&item, b"user file")?;
        assert!(plan.erase().is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&root, root.join("pipeline-cache"))?;
            assert!(scan(&root, ALL).is_err());
        }
        assert_eq!(fs::read(item)?, b"user file");
        Ok(())
    }
}
