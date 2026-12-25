//! Local GNU/Linux x86_64 package engine. Only the AgentLink v3 data profile is supported.
#![forbid(unsafe_code)]
use anyhow::{Context, Result, bail, ensure};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
};

const FILES: [&str; 5] = [
    "un-agent-link",
    "ual-ops",
    "LICENSE",
    "README.md",
    "THIRD_PARTY_NOTICES.md",
];
const META: &str = "un-package.json";
const MARK: &str = ".unpm-transaction";
const NEXT: &str = ".unpm-next";
const MAX: u64 = 128 << 20;

fn folder(v: &str) -> Result<String> {
    let ver = semver::Version::parse(v)?;
    ensure!(
        ver.build.is_empty() && v.len() <= 80,
        crate::language::msg(crate::language::Msg::ManagerInvalidVersion)
    );
    Ok(format!("un-agent-link-{ver}"))
}
fn real_dir(p: &Path) -> Result<File> {
    let m = p.symlink_metadata()?;
    ensure!(
        m.is_dir() && m.uid() == rustix::process::geteuid().as_raw() && m.mode() & 0o077 == 0,
        "{}: {}",
        crate::language::msg(crate::language::Msg::ManagerExpectedAPrivateDirectory),
        p.display()
    );
    Ok(File::open(p)?)
}
/// Releases an `flock` deterministically on drop across any duplicated descriptors
/// created concurrently by `fork()` before `execve()`.
pub(crate) struct FlockGuard(File);

impl Drop for FlockGuard {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub(crate) fn lock_exclusive(file: File, ctx: &'static str) -> Result<FlockGuard> {
    file.try_lock().context(ctx)?;
    Ok(FlockGuard(file))
}

pub(crate) fn lock_shared(file: File, ctx: &'static str) -> Result<FlockGuard> {
    file.try_lock_shared().context(ctx)?;
    Ok(FlockGuard(file))
}

/// Prepares a placement directory with mode `0700` safely under any process umask
/// (`022`/`002`/`077`), then verifies it via `real_dir` and acquires an exclusive flock.
pub(crate) fn prepare_and_lock_root(root: &Path) -> Result<FlockGuard> {
    use std::os::unix::fs::DirBuilderExt;
    ensure!(root.is_absolute(), "absolute root required");
    match root.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = root.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut b = fs::DirBuilder::new();
            b.mode(0o700);
            b.create(root)?;
            fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
        }
        Ok(meta) => {
            ensure!(
                meta.is_dir() && !meta.file_type().is_symlink(),
                "invalid target directory: {}",
                root.display()
            );
            ensure!(
                meta.uid() == rustix::process::geteuid().as_raw(),
                "target directory not owned by current user: {}",
                root.display()
            );
            if meta.mode() & 0o077 != 0 && fs::read_dir(root)?.next().is_none() {
                fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
            }
        }
        Err(e) => return Err(e.into()),
    }
    let f = real_dir(root)?;
    lock_exclusive(f, "placement is busy")
}
fn exists(p: &Path) -> Result<bool> {
    match p.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}
fn bounded(p: &Path, max: u64) -> Result<Vec<u8>> {
    let m = p.symlink_metadata()?;
    ensure!(
        m.is_file() && m.len() <= max && m.nlink() == 1,
        "{}: {}",
        crate::language::msg(crate::language::Msg::ManagerInvalidFile),
        p.display()
    );
    let mut b = Vec::new();
    File::open(p)?.take(max + 1).read_to_end(&mut b)?;
    ensure!(
        b.len() as u64 == m.len(),
        crate::language::msg(crate::language::Msg::SelfUpdateFileChanged)
    );
    Ok(b)
}
fn hash(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}
fn mode(n: &str) -> u32 {
    if FILES[..2].contains(&n) {
        0o755
    } else {
        0o644
    }
}
fn record(dir: &Path, v: &str, digest: &str) -> Result<Value> {
    ensure!(
        digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()),
        crate::language::msg(crate::language::Msg::ManagerInvalidDigest)
    );
    let mut files = json!({});
    for n in FILES {
        let p = dir.join(n);
        if n == "ual-ops" && !exists(&p)? {
            continue;
        }
        ensure!(
            p.symlink_metadata()?.mode() & 0o7777 == mode(n),
            "{} {n}",
            crate::language::msg(crate::language::Msg::ManagerWrongPermissions)
        );
        files[n] = json!(hash(&bounded(&p, MAX)?));
    }
    Ok(
        json!({"format":"unpm-linux-local-1","product":"un-agent-link","target":"x86_64-unknown-linux-gnu","version":v,"archive":digest,"files":files}),
    )
}
const ARCHIVE: &str = ".unpm-source.tar.gz";
const MAX_RECORD: u64 = 64 << 10;
fn check(root: &Path, v: &str) -> Result<String> {
    inspect_record(root, v, true)
}
fn inspect_record(root: &Path, v: &str, verify_archive: bool) -> Result<String> {
    let dir = root.join(folder(v)?);
    real_dir(&dir)?;
    let b = bounded(&dir.join(META), MAX_RECORD)?;
    let mut m: Value = serde_json::from_slice(&b)?;
    // Leave existing installations and their transaction hashes intact.
    m.as_object_mut()
        .context(crate::language::msg(
            crate::language::Msg::ManagerInvalidRecord,
        ))?
        .remove("proof");
    if verify_archive {
        let bytes = bounded(&dir.join(ARCHIVE), MAX)?;
        ensure!(
            m["archive"] == hash(&bytes),
            crate::language::msg(crate::language::Msg::ManagerStoredArchiveMismatch)
        );
        let mut files = json!({});
        members(&bytes, &folder(v)?, |n, data| {
            ensure!(
                files.get(n).is_none(),
                crate::language::msg(crate::language::Msg::ManagerDuplicateMember)
            );
            files[n] = json!(hash(data));
            Ok(())
        })?;
        ensure!(
            files == m["files"],
            crate::language::msg(
                crate::language::Msg::ManagerInstalledRecordDiffersFromStoredArchive
            )
        );
    }
    ensure!(
        m == record(
            &dir,
            v,
            m["archive"]
                .as_str()
                .context(crate::language::msg(crate::language::Msg::ManagerNoArchive))?
        )?,
        "{}: {v}",
        crate::language::msg(crate::language::Msg::ManagerInstalledFilesDiffer)
    );
    for e in fs::read_dir(&dir)? {
        let e = e?;
        let n = e.file_name();
        ensure!(
            n == MARK || n == META || n == ARCHIVE || FILES.iter().any(|s| n == *s),
            "{} {n:?}",
            crate::language::msg(crate::language::Msg::ManagerUnexpectedEntry)
        );
    }
    Ok(hash(&b))
}
fn create(p: &Path, b: &[u8], mode: u32) -> Result<()> {
    let mut f = File::create_new(p)?;
    f.write_all(b)?;
    f.set_permissions(fs::Permissions::from_mode(mode))?;
    f.sync_all()?;
    Ok(())
}
fn members(
    bytes: &[u8],
    name: &str,
    mut consume: impl FnMut(&str, &[u8]) -> Result<()>,
) -> Result<()> {
    let mut tar = tar::Archive::new(flate2::bufread::GzDecoder::new(bytes).take(MAX + 1));
    let mut left = MAX;
    for e in tar.entries()?.raw(true) {
        let mut e = e?;
        let n = FILES
            .iter()
            .find(|n| e.path_bytes().as_ref() == format!("{name}/{n}").as_bytes())
            .context(crate::language::msg(
                crate::language::Msg::ManagerUnexpectedArchiveEntry,
            ))?;
        ensure!(
            e.header().entry_type().is_file() && e.header().mode()? == mode(n) && e.size() <= left,
            "{} {n}",
            crate::language::msg(crate::language::Msg::ManagerInvalidEntry)
        );
        left -= e.size();
        let mut b = Vec::new();
        e.read_to_end(&mut b)?;
        ensure!(
            b.len() as u64 == e.size(),
            crate::language::msg(crate::language::Msg::ManagerShortMember)
        );
        consume(n, &b)?;
    }
    let mut tail = tar.into_inner();
    let mut buf = [0; 8192];
    loop {
        let n = tail.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ensure!(
            buf[..n].iter().all(|b| *b == 0),
            crate::language::msg(crate::language::Msg::ManagerTrailingData)
        );
    }
    ensure!(
        tail.limit() > 0 && tail.into_inner().into_inner().is_empty(),
        crate::language::msg(crate::language::Msg::ManagerArchiveTooLargeOrTrailingStream)
    );
    Ok(())
}
fn stage(root: &Path, v: &str, path: &Path, digest: &str, compat: Option<bool>) -> Result<()> {
    let name = folder(v)?;
    let bytes = bounded(path, MAX)?;
    ensure!(
        hash(&bytes) == digest,
        crate::language::msg(crate::language::Msg::ManagerArchiveSha256Mismatch)
    );
    ensure!(
        path.file_name() == Some(format!("{name}-linux-x86_64.tar.gz").as_ref()),
        crate::language::msg(crate::language::Msg::ManagerWrongFilename)
    );
    let temp = tempfile::Builder::new()
        .prefix(".stage-")
        .tempdir_in(root)?;
    let dir = temp.path();
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    members(&bytes, &name, |n, data| create(&dir.join(n), data, mode(n)))?;
    create(&dir.join(ARCHIVE), &bytes, 0o600)?;
    if let Some(expected) = compat {
        ensure!(
            exists(&dir.join("ual-ops"))? == expected,
            crate::language::msg(crate::language::Msg::ManagerArchiveDiffersFromCatalog)
        );
    }
    let m = record(dir, v, digest)?;
    create(&dir.join(META), &serde_json::to_vec(&m)?, 0o600)?;
    real_dir(dir)?.sync_all()?;
    renameat_with(CWD, dir, CWD, root.join(name), RenameFlags::NOREPLACE)?;
    root_sync(root)
}
fn root_sync(root: &Path) -> Result<()> {
    real_dir(root)?.sync_all()?;
    Ok(())
}
fn current(root: &Path) -> Result<String> {
    let p = root.join("current");
    if !exists(&p)? {
        return Ok(String::new());
    }
    let link = fs::read_link(p)?;
    let v = link
        .to_str()
        .and_then(|n| n.strip_prefix("un-agent-link-"))
        .context(crate::language::msg(
            crate::language::Msg::ManagerInvalidCurrent,
        ))?;
    ensure!(
        link.as_os_str() == folder(v)?.as_str(),
        crate::language::msg(crate::language::Msg::ManagerNoncanonicalLink)
    );
    Ok(v.into())
}
fn stop_at(point: &str) {
    #[cfg(feature = "rehearsal")]
    if env::var("UNPM_PAUSE_AT").as_deref() == Ok(point) {
        println!("PAUSED {point}");
        std::io::stdout().flush().unwrap();
        loop {
            std::thread::park()
        }
    }
    let _ = point;
}
fn publish(dir: &Path, name: &str, data: &[u8]) -> Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    f.write_all(data)?;
    f.as_file().sync_all()?;
    renameat_with(CWD, f.path(), CWD, dir.join(name), RenameFlags::NOREPLACE)?;
    root_sync(dir)
}
fn marker(root: &Path, v: &str) -> Result<PathBuf> {
    Ok(root.join(folder(v)?).join(MARK))
}
fn ensure_ready(root: &Path, v: &str) -> Result<()> {
    check(root, v)?;
    ensure!(
        !exists(&marker(root, v)?)?,
        crate::language::msg(crate::language::Msg::ManagerOrphanedMarker)
    );
    Ok(())
}
// The durable current link is the commit record. Never infer a winner from directory order.
fn recover(root: &Path) -> Result<()> {
    let journal = root.join(MARK);
    if !exists(&journal)? {
        return Ok(());
    }
    let bytes = bounded(&journal, 4096)?;
    let (old, new, old_hash, new_hash): (String, String, String, String) =
        serde_json::from_slice(&bytes)?;
    let active = current(root)?;
    ensure!(
        old != new && (active == old || active == new),
        crate::language::msg(crate::language::Msg::ManagerForeignCurrentLink)
    );
    let token = hash(&bytes);
    let mut remove = Vec::new();
    for (v, h) in [(&new, &new_hash), (&old, &old_hash)] {
        if v.is_empty() {
            ensure!(
                h.is_empty(),
                crate::language::msg(crate::language::Msg::ManagerInvalidEmptyVersion)
            );
            continue;
        }
        ensure!(
            inspect_record(root, v, false)? == *h,
            crate::language::msg(crate::language::Msg::ManagerReleaseMismatch)
        );
        let p = marker(root, v)?;
        if exists(&p)? {
            ensure!(
                bounded(&p, 128)? == token.as_bytes(),
                crate::language::msg(crate::language::Msg::ManagerUnknownMarker)
            );
            remove.push(p);
        }
    }
    let next = root.join(NEXT);
    if exists(&next)? {
        ensure!(
            active == old && fs::read_link(&next)?.as_os_str() == folder(&new)?.as_str(),
            crate::language::msg(crate::language::Msg::ManagerForeignStagingLink)
        );
        fs::remove_file(next)?;
        root_sync(root)?;
    }
    for p in remove {
        fs::remove_file(&p)?;
        root_sync(p.parent().unwrap())?;
        stop_at("recovering");
    }
    fs::remove_file(journal)?;
    root_sync(root)
}
fn activate(root: &Path, new: &str) -> Result<()> {
    let old = current(root)?;
    ensure_ready(root, new)?;
    if old == new {
        return Ok(());
    }
    let old_hash = if old.is_empty() {
        String::new()
    } else {
        ensure_ready(root, &old)?;
        check(root, &old)?
    };
    let bytes = serde_json::to_vec(&(&old, new, old_hash, check(root, new)?))?;
    let next = root.join(NEXT);
    ensure!(
        !exists(&next)?,
        crate::language::msg(crate::language::Msg::ManagerForeignStagingLink)
    );
    publish(root, MARK, &bytes)?;
    stop_at("prepared");
    for v in [old.as_str(), new].into_iter().filter(|v| !v.is_empty()) {
        publish(&root.join(folder(v)?), MARK, hash(&bytes).as_bytes())?;
    }
    symlink(folder(new)?, &next)?;
    root_sync(root)?;
    stop_at("before");
    ensure!(
        current(root)? == old,
        crate::language::msg(crate::language::Msg::ManagerChangedCurrent)
    );
    fs::rename(next, root.join("current"))?;
    root_sync(root)?;
    stop_at("committed");
    recover(root)
}
mod backend;
mod catalog;
#[path = "../windows/catalog_data.rs"]
mod catalog_data;
#[cfg(feature = "gui")]
mod desktop_gui;
mod first_run;
#[cfg(feature = "gui")]
mod gui;
mod ipc;
#[path = "../windows/language.rs"]
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
mod language;
#[cfg(feature = "gui")]
#[path = "../windows/notify_shell.rs"]
mod notify_shell;
mod post_process;
mod self_install;
#[path = "../windows/self_update.rs"]
mod self_update;
mod service;
mod store;
mod terminal;
mod uninstall;
mod remote_ssh;

fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn parse_notify_args(args: &[String]) -> std::result::Result<(Option<String>, Option<PathBuf>), &'static str> {
    let mut want_product: Option<String> = None;
    let mut want_root: Option<PathBuf> = None;
    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--product" => {
                if want_product.is_some() || i + 1 >= args.len() {
                    return Err("invalid --product argument");
                }
                let val = &args[i + 1];
                if val.is_empty() || val.starts_with('-') {
                    return Err("invalid --product value");
                }
                want_product = Some(val.clone());
                i += 2;
            }
            "--root" => {
                if want_root.is_some() || i + 1 >= args.len() {
                    return Err("invalid --root argument");
                }
                let val = &args[i + 1];
                if val.is_empty() || val.starts_with('-') {
                    return Err("invalid --root value");
                }
                want_root = Some(PathBuf::from(val));
                i += 2;
            }
            _ => return Err("unknown argument"),
        }
    }
    Ok((want_product, want_root))
}

fn ensure_state_dir(state_dir: &Path) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    match state_dir.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = state_dir.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut b = fs::DirBuilder::new();
            b.mode(0o700);
            match b.create(state_dir) {
                Ok(()) => {
                    fs::set_permissions(state_dir, fs::Permissions::from_mode(0o700))?;
                    return Ok(());
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(_) => {}
        Err(e) => return Err(e.into()),
    }
    let meta = state_dir.symlink_metadata()?;
    ensure!(
        meta.is_dir() && !meta.file_type().is_symlink(),
        "invalid state directory: {}",
        state_dir.display()
    );
    ensure!(
        meta.uid() == rustix::process::geteuid().as_raw(),
        "state directory not owned by current user: {}",
        state_dir.display()
    );
    if meta.mode() & 0o077 != 0 {
        fs::set_permissions(state_dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn open_state_lock_file(state_dir: &Path, name: &str) -> Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    ensure_state_dir(state_dir)?;
    let lock_path = state_dir.join(name);
    Ok(fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(&lock_path)?)
}

fn acquire_product_notify_lock(state_dir: &Path, product_id: &str) -> Result<Option<FlockGuard>> {
    let key = &hash(product_id.as_bytes())[..32];
    let file = open_state_lock_file(state_dir, &format!("notify-v1-product-{key}.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(FlockGuard(file))),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

fn load_notify_cooldown_locked(
    state_dir: &Path,
    notify: &unpm_engine::placement::NotifyCooldownStore,
) -> Result<std::collections::BTreeMap<String, unpm_engine::placement::NotifyRecord>> {
    let file = open_state_lock_file(state_dir, "notify-v1-store.lock")?;
    file.lock_shared()?;
    let _guard = FlockGuard(file);
    notify.load().map_err(|e| anyhow::anyhow!("{e}"))
}

fn record_notify_cooldown_locked(
    state_dir: &Path,
    notify: &unpm_engine::placement::NotifyCooldownStore,
    product_id: &str,
    version: &str,
    now_secs: u64,
) -> Result<()> {
    let file = open_state_lock_file(state_dir, "notify-v1-store.lock")?;
    file.lock()?;
    let _guard = FlockGuard(file);
    notify
        .record_at(product_id, version, now_secs)
        .map_err(|e| anyhow::anyhow!("{e}"))
}

fn resolve_review_launcher(paths: &unpm_engine::paths::UserPaths) -> Result<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && !exe.to_string_lossy().ends_with(" (deleted)")
        && exe.is_file()
    {
        return Ok(exe);
    }
    if let self_install::SelfInstallHealth::Installed(exe) = self_install::check_health(paths) {
        return Ok(exe);
    }
    let lp = paths.data_dir.join("launcher.json");
    if let Ok(bytes) = fs::read(&lp)
        && let Ok(v) = serde_json::from_slice::<Value>(&bytes)
        && let (Some(p), Some(expected)) = (v["path"].as_str(), v["sha256"].as_str())
    {
        let cand = PathBuf::from(p);
        if cand.is_absolute()
            && let Ok(data) = bounded(&cand, 64 << 20)
            && hash(&data).eq_ignore_ascii_case(expected)
        {
            return Ok(cand);
        }
    }
    bail!("cannot locate a verified un-packagemanager executable for update review")
}

#[allow(clippy::too_many_arguments)]
fn present_notify_candidate(
    paths: &unpm_engine::paths::UserPaths,
    notify: &unpm_engine::placement::NotifyCooldownStore,
    catalog: &store::LinuxCatalogStore,
    library: &unpm_engine::placement::LibraryStore,
    product_id: &str,
    installed_ver: &semver::Version,
    installed_digest: &str,
    root: &Path,
    existing_placement_id: Option<u32>,
    offer: &store::LinuxOffer,
    hide_on_blur: bool,
) -> Result<()> {
    let Some(nlock) = acquire_product_notify_lock(&paths.state_dir, product_id)? else {
        return Ok(());
    };
    let target_ver = offer.version.to_string();
    let now = unix_now_secs();
    let recs = load_notify_cooldown_locked(&paths.state_dir, notify)
        .context("failed to load notification cooldown state")?;
    if !unpm_engine::placement::NotifyCooldownStore::due_at(&recs, product_id, &target_ver, now) {
        return Ok(());
    }
    #[cfg(feature = "gui")]
    if terminal::display_requested() {
        let product_name = catalog
            .entry_for(product_id)
            .ok()
            .flatten()
            .map(|e| e.product.name)
            .unwrap_or_else(|| product_id.to_owned());
        let spec = notify_shell::NotifySpec {
            product_id: product_id.to_owned(),
            product_name,
            repo: Some(offer.repo.clone()),
            installed_version: installed_ver.to_string(),
            target_version: target_ver.clone(),
            prerelease: offer.prerelease,
            megabytes: offer.megabytes(),
            published_at: offer.published_at.clone(),
            notes_body: offer.body.clone(),
        };
        if let Ok(mut fonts) = unuit_ui::software::Fonts::system() {
            let _ = fonts.ensure_color_emoji();
            let notify_cb = unpm_engine::placement::NotifyCooldownStore::new(&paths.state_dir);
            let state_cb = paths.state_dir.clone();
            let pid_cb = product_id.to_owned();
            let ver_cb = target_ver.clone();
            let copy_fn: Box<dyn Fn(&str) -> std::result::Result<(), ()>> = Box::new(|s: &str| {
                use unpm_engine::backend::ShellIntegration;
                backend::LinuxShell.copy_text(s).map_err(|_| ())
            });
            let popup = notify_shell::run_notify_popup(
                &spec,
                notify_shell::NotifyHostConfig {
                    hide_on_blur,
                    width: 480,
                },
                &mut fonts,
                desktop_gui::branded_window_attrs(),
                Some(copy_fn),
                || {
                    if let Err(e) = record_notify_cooldown_locked(
                        &state_cb,
                        &notify_cb,
                        &pid_cb,
                        &ver_cb,
                        unix_now_secs(),
                    ) {
                        eprintln!("notify cooldown write failed: {e:#}");
                    }
                },
            );
            match popup {
                Ok(outcome) => {
                    if outcome.decision == notify_shell::NotifyDecision::ReviewUpdate {
                        let pid = match existing_placement_id {
                            Some(id) => id,
                            None => library
                                .register(
                                    product_id,
                                    &unpm_engine::placement::LogicalRoot(root.to_path_buf()),
                                    installed_ver,
                                    installed_digest,
                                    Some("linux-local-1"),
                                )
                                .context("failed to register placement for update review")?
                                .0,
                        };
                        let launcher = resolve_review_launcher(paths)?;
                        drop(nlock);
                        std::process::Command::new(launcher)
                            .arg("--review-update")
                            .arg(pid.to_string())
                            .spawn()
                            .context("failed to launch update review window")?;
                    }
                    return Ok(());
                }
                Err(_) => {
                    // Fall through to headless stdout notification on display/init failure.
                }
            }
        }
    }
    {
        use std::io::Write;
        writeln!(
            std::io::stdout(),
            "UPDATE {product_id} {installed_ver} -> {target_ver}"
        )
        .context("failed to write update notification to stdout")?;
    }
    record_notify_cooldown_locked(&paths.state_dir, notify, product_id, &target_ver, now)
        .context("failed to record notification cooldown")?;
    Ok(())
}

fn handle_notify(args: &[String], hide_on_blur: bool) -> Result<()> {
    let (want_product, want_root) = match parse_notify_args(args) {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("usage: un-packagemanager {} [--product <id>] [--root <path>] ({msg})", args[0]);
            std::process::exit(2);
        }
    };
    let paths = unpm_engine::paths::UserPaths::from_env()?;
    let library = unpm_engine::placement::LibraryStore::new(&paths.data_dir);
    let channels = unpm_engine::placement::ChannelStore::new(&paths.config_dir);
    let notify = unpm_engine::placement::NotifyCooldownStore::new(&paths.state_dir);
    let catalog = store::LinuxCatalogStore::open(&paths)?;
    let source = store::LinuxSource::from_env()?;
    let rows = library.load()?;
    let target = rows.into_iter().find(|r| {
        want_product.as_deref().is_none_or(|p| r.product == p)
            && want_root.as_ref().is_none_or(|p| &r.root == p)
    });
    let Some(row) = target else {
        if let (Some(pid), Some(root)) = (want_product, want_root) {
            let (repo, spec) = catalog.spec_for(&pid)?;
            let offers = source.offers_for(&repo, &spec)?;
            let (_, installed) = backend::inspect_any(&root, false)?;
            if let Some(idx) = store::candidate_index(
                &offers,
                Some(&installed.version),
                unpm_engine::placement::Channel::Stable,
            ) {
                return present_notify_candidate(
                    &paths,
                    &notify,
                    &catalog,
                    &library,
                    &pid,
                    &installed.version,
                    &installed.digest,
                    &root,
                    None,
                    &offers[idx],
                    hide_on_blur,
                );
            }
        }
        return Ok(());
    };
    let (repo, spec) = catalog.spec_for(&row.product)?;
    let offers = source.offers_for(&repo, &spec)?;
    let ch = channels
        .load(&row.product, &unpm_engine::placement::LogicalRoot(row.root.clone()))
        .unwrap_or(unpm_engine::placement::Channel::Stable);
    let Some(idx) = store::candidate_index(&offers, Some(&row.version), ch) else {
        return Ok(());
    };
    present_notify_candidate(
        &paths,
        &notify,
        &catalog,
        &library,
        &row.product,
        &row.version,
        &row.digest,
        &row.root,
        Some(row.id),
        &offers[idx],
        hide_on_blur,
    )
}

fn dispatch_desktop_cli(a: &[String]) -> Result<bool> {
    let paths = unpm_engine::paths::UserPaths::from_env()?;
    let library = unpm_engine::placement::LibraryStore::new(&paths.data_dir);
    let channels = unpm_engine::placement::ChannelStore::new(&paths.config_dir);
    match a[0].as_str() {
        "library" => {
            for r in library.load()? {
                let pin = if r.pinned { "*" } else { " " };
                println!(
                    "#{:<3} {pin} {:<20} {:<12} {}",
                    r.id,
                    r.product,
                    r.version,
                    r.root.display()
                );
            }
            Ok(true)
        }
        "register" if a.len() == 2 => {
            let root = Path::new(&a[1]);
            ensure!(root.is_absolute(), "absolute root required");
            let (_, state) = backend::inspect_any(root, true)?;
            let id = library.register(
                &state.product,
                &unpm_engine::placement::LogicalRoot(root.to_path_buf()),
                &state.version,
                &state.digest,
                Some("linux-local-1"),
            )?;
            println!("REGISTERED #{} {} {}", id.0, state.product, state.version);
            Ok(true)
        }
        "forget" if a.len() == 2 => {
            let id: u32 = a[1].parse()?;
            if let Some(removed) = library.forget(unpm_engine::placement::PlacementId(id))? {
                println!("FORGOT #{} {}", removed.id, removed.product);
            }
            Ok(true)
        }
        "cleanup" if a.len() == 2 => {
            let id: u32 = a[1].parse()?;
            let row = library
                .load()?
                .into_iter()
                .find(|r| r.id == id)
                .context("placement not found")?;
            let _plock = if row.root.exists() {
                Some(lock_exclusive(real_dir(&row.root)?, "placement is busy")?)
            } else {
                None
            };
            let notes = post_process::cleanup_placement(&paths, &row.product, &row.root, None)?;
            for n in notes {
                println!("{n}");
            }
            Ok(true)
        }
        "uninstall" if a.len() >= 2 => {
            let id: u32 = a[1].parse()?;
            let mut do_cleanup = false;
            let mut do_trash = false;
            for flag in &a[2..] {
                match flag.as_str() {
                    "--cleanup" if !do_cleanup => do_cleanup = true,
                    "--trash" if !do_trash => do_trash = true,
                    other => {
                        eprintln!("unknown or duplicate flag for uninstall: {other}");
                        std::process::exit(2);
                    }
                }
            }
            let rows = library.load()?;
            let row = rows
                .iter()
                .find(|r| r.id == id)
                .cloned()
                .context("placement not found")?;
            let _plock = if row.root.exists() {
                Some(lock_exclusive(real_dir(&row.root)?, "placement is busy")?)
            } else {
                None
            };
            let others: Vec<PathBuf> = rows
                .iter()
                .filter(|r| r.id != id)
                .map(|r| r.root.clone())
                .collect();
            if do_trash {
                uninstall::validate_target_only(&paths, &row.root, &others)?;
            }
            if do_cleanup {
                for n in post_process::cleanup_placement(&paths, &row.product, &row.root, None)? {
                    println!("CLEANUP {n}");
                }
            }
            if do_trash {
                let dest = uninstall::move_dir_to_trash(&paths, &row.root)?;
                println!("TRASHED {}", dest.display());
            }
            if let Some(removed) = library.forget(unpm_engine::placement::PlacementId(id))? {
                println!("FORGOT #{} {}", removed.id, removed.product);
            }
            Ok(true)
        }
        "self-install" => {
            let reg_uri = a.iter().any(|x| x == "--register-uri");
            let desktop = a.iter().any(|x| x == "--desktop-entry");
            let force = a.iter().any(|x| x == "--force");
            let report = self_install::install_self_with_force(&paths, reg_uri, desktop, force)?;
            println!("INSTALLED {}", report.launcher_exe.display());
            if let Some(dp) = report.desktop_entry {
                println!("DESKTOP {}", dp.display());
            }
            if let Some(up) = report.uri_desktop_entry {
                println!("URI_DESKTOP {} registered={}", up.display(), report.uri_registered);
            }
            for (u, cmd) in report.legacy_systemd_units {
                println!("LEGACY_UNIT {} {}", u.display(), cmd);
            }
            Ok(true)
        }
        "self-install-status" => {
            match self_install::check_health(&paths) {
                self_install::SelfInstallHealth::Installed(exe) => {
                    let m = self_install::load_meta(&paths)?.unwrap();
                    println!("INSTALLED {} {} uri={}", m.version, exe.display(), m.uri_registered);
                }
                self_install::SelfInstallHealth::Missing => println!("MISSING"),
                self_install::SelfInstallHealth::Modified => println!("MODIFIED"),
                self_install::SelfInstallHealth::NotInstalled => println!("NOT_INSTALLED"),
            }
            Ok(true)
        }
        "self-uninstall" => {
            for n in self_install::uninstall_self(&paths)? {
                println!("{n}");
            }
            Ok(true)
        }
        _ if a.first().is_some_and(|s| s.starts_with("first-run-")) => {
            let usage = || -> ! {
                eprintln!(
                    "usage: first-run-status <id> | first-run-exec <id> <action-id> [--confirm-sha256 <sha256>]"
                );
                std::process::exit(2);
            };
            let state_kebab = |s: &unpm_engine::first_run::FirstRunState| -> String {
                serde_json::to_value(s)
                    .ok()
                    .and_then(|v| v["state"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| "unknown".into())
            };
            match a[0].as_str() {
                "first-run-status" => {
                    if a.len() != 2 {
                        usage();
                    }
                    let Ok(id) = a[1].parse::<u32>() else {
                        usage();
                    };
                    let row = library
                        .load()?
                        .into_iter()
                        .find(|r| r.id == id)
                        .context("placement not found")?;
                    let store = unpm_engine::first_run::FirstRunStore::new(&paths.data_dir);
                    let file = match real_dir(&row.root)
                        .and_then(|f| lock_exclusive(f, "placement is busy"))
                    {
                        Ok(_lock) => store.recover_stale(row.id, &row.root)?,
                        Err(_) => store.load(row.id, &row.root)?,
                    };
                    for r in file.records {
                        println!(
                            "{} {} {} {}",
                            r.action_id,
                            r.target,
                            state_kebab(&r.state),
                            r.target_sha256
                        );
                    }
                    Ok(true)
                }
                "first-run-exec" => {
                    if a.len() < 3 {
                        usage();
                    }
                    let Ok(id) = a[1].parse::<u32>() else {
                        usage();
                    };
                    let action_id = &a[2];
                    let valid_action_id = !action_id.is_empty()
                        && action_id.len() <= 64
                        && !action_id.starts_with('-')
                        && action_id
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
                    if !valid_action_id {
                        usage();
                    }
                    let mut confirm_sha: Option<&str> = None;
                    let mut i = 3usize;
                    while i < a.len() {
                        if a[i] == "--confirm-sha256" {
                            if confirm_sha.is_some()
                                || i + 1 >= a.len()
                                || a[i + 1].starts_with('-')
                            {
                                usage();
                            }
                            confirm_sha = Some(a[i + 1].as_str());
                            i += 2;
                        } else {
                            usage();
                        }
                    }
                    let row = library
                        .load()?
                        .into_iter()
                        .find(|r| r.id == id)
                        .context("placement not found")?;
                    let info = backend::load_first_run_info(&row.root)?;
                    let action = info
                        .actions
                        .iter()
                        .find(|x| x.id == *action_id)
                        .context("first-run action not found")?;
                    let bytes = fs::read(info.active_dir.join(&action.target))?;
                    let inspected = unpm_engine::first_run::inspect_target_bytes(
                        action.kind,
                        unpm_engine::first_run::TargetOs::Linux,
                        &action.target,
                        &bytes,
                    )
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                    println!(
                        "ACTION {} target={} sha256={}",
                        action.id, action.target, inspected.sha256
                    );
                    println!("ARGS {:?}", action.args);
                    if inspected.is_script {
                        println!(
                            "--- SCRIPT ---\n{}\n--- END SCRIPT ---",
                            inspected.preview_text
                        );
                    }
                    let Some(given) = confirm_sha else {
                        bail!("refusing to execute without --confirm-sha256 {}", inspected.sha256);
                    };
                    ensure!(
                        inspected.sha256.eq_ignore_ascii_case(given),
                        "SHA-256 confirmation mismatch (expected {})",
                        inspected.sha256
                    );
                    let consent = unpm_engine::first_run::ConsentBinding::for_action(
                        &info.product_id,
                        &info.version,
                        action,
                        &inspected.sha256,
                    );
                    let outcome = first_run::execute_action(
                        &paths,
                        row.id,
                        &row.root,
                        &info.active_dir,
                        &info.product_id,
                        &info.version,
                        &info.files,
                        action,
                        &consent,
                    )?;
                    println!("{} {}", outcome.action_id, state_kebab(&outcome.state));
                    if !matches!(
                        outcome.state,
                        unpm_engine::first_run::FirstRunState::Completed { .. }
                    ) {
                        std::process::exit(1);
                    }
                    Ok(true)
                }
                _ => usage(),
            }
        }
        "install" if a.len() >= 2 && a.len() <= 4 => {
            let no_post = a.iter().any(|x| x == "--no-post-process");
            let pos: Vec<&str> = a[1..].iter().map(String::as_str).filter(|x| *x != "--no-post-process").collect();
            ensure!(pos.len() == 1 || pos.len() == 2, "install ID [ROOT] [--no-post-process]");
            let catalog = store::LinuxCatalogStore::open(&paths)?;
            let (repo, spec, min_unpm) = catalog.spec_and_min_unpm(pos[0])?;
            let current = crate::self_update::current();
            unpm_engine::first_run::check_min_unpm(min_unpm.as_ref(), &current)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            let root = if let Some(custom) = pos.get(1) {
                PathBuf::from(custom)
            } else {
                paths.data_dir.join("apps").join(&spec.directory)
            };
            ensure!(root.is_absolute(), "absolute root required");
            if root.exists() {
                let is_empty = fs::read_dir(&root)?.next().is_none();
                let is_managed = backend::inspect_any(&root, false).is_ok();
                ensure!(
                    is_empty || is_managed,
                    "refusing to install into non-empty unmanaged directory: {}",
                    root.display()
                );
            }
            let src = store::LinuxSource::from_env()?;
            let offers = src.offers_for(&repo, &spec)?;
            let idx = store::candidate_index(
                &offers,
                None,
                unpm_engine::placement::Channel::Stable,
            )
            .context("no stable Linux release available")?;
            let offer = &offers[idx];
            let bytes = src.download_offer_bytes(offer, None, |_, _| {})?;
            let plock = prepare_and_lock_root(&root)?;
            let was_installed = backend::inspect_any(&root, false).is_ok();
            src.stage_offer_bytes(&root, offer, &bytes)?;
            backend::activate_spec(&spec, &root, &offer.version.to_string())?;
            let (_, state) = backend::inspect_any(&root, false)?;
            let pid = library.register(
                &state.product,
                &unpm_engine::placement::LogicalRoot(root.clone()),
                &state.version,
                &state.digest,
                Some("linux-local-1"),
            )?;
            println!("INSTALLED #{} {} {} {}", pid.0, state.product, state.version, root.display());
            drop(plock);
            match backend::load_first_run_info(&root) {
                Ok(info) if !info.actions.is_empty() => {
                    match first_run::prepare_disclosures(
                        &paths,
                        pid.0,
                        &root,
                        &info.active_dir,
                        &info.product_id,
                        &info.version,
                        &info.files,
                        &info.actions,
                        was_installed,
                    ) {
                        Ok(prepared) => {
                            for p in prepared {
                                println!(
                                    "FIRST_RUN_PENDING {} {} {}",
                                    pid.0, p.action.id, p.inspected.sha256
                                );
                            }
                        }
                        Err(e) => eprintln!("FIRST_RUN_WARNING {e:#}"),
                    }
                }
                Ok(_) => {}
                Err(e) => eprintln!("FIRST_RUN_WARNING {e:#}"),
            }
            if !no_post
                && let Ok(Some(entry)) = catalog.entry_for(&state.product)
                && entry.product.post_process.has_visible_actions()
            {
                let choice = post_process::PostProcessChoice::defaults_for(&entry.product.post_process);
                match post_process::apply(
                    &paths,
                    &spec,
                    &entry.product.name,
                    pid.0,
                    &root,
                    &entry.product.post_process,
                    choice,
                ) {
                    Ok(notes) => {
                        for n in notes {
                            println!("POST {n}");
                        }
                    }
                    Err(e) => {
                        eprintln!("POST_PROCESS_WARNING {e:#}");
                    }
                }
            }
            Ok(true)
        }
        "check-updates" => {
            let catalog = store::LinuxCatalogStore::open(&paths)?;
            let src = store::LinuxSource::from_env()?;
            let rows = library.load()?;
            for r in rows {
                let ch = channels
                    .load(&r.product, &unpm_engine::placement::LogicalRoot(r.root.clone()))
                    .unwrap_or(unpm_engine::placement::Channel::Stable);
                match catalog.spec_for(&r.product).and_then(|(repo, spec)| src.offers_for(&repo, &spec)) {
                    Ok(offers) => {
                        if let Some(i) = store::candidate_index(&offers, Some(&r.version), ch) {
                            println!("#{:<3} {} {} -> {}", r.id, r.product, r.version, offers[i].version);
                        } else {
                            println!("#{:<3} {} {} (up-to-date)", r.id, r.product, r.version);
                        }
                    }
                    Err(e) => println!("#{:<3} {} {} (failed: {e:#})", r.id, r.product, r.version),
                }
            }
            Ok(true)
        }
        "update" if a.len() == 2 || a.len() == 3 => {
            let id: u32 = a[1].parse()?;
            let row = library
                .load()?
                .into_iter()
                .find(|r| r.id == id)
                .context("placement not found")?;
            let catalog = store::LinuxCatalogStore::open(&paths)?;
            let (repo, spec, min_unpm) = catalog.spec_and_min_unpm(&row.product)?;
            let current = crate::self_update::current();
            unpm_engine::first_run::check_min_unpm(min_unpm.as_ref(), &current)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            let src = store::LinuxSource::from_env()?;
            let offers = src.offers_for(&repo, &spec)?;
            let offer = if let Some(ver) = a.get(2) {
                let parsed: semver::Version = ver.parse()?;
                offers
                    .iter()
                    .find(|o| o.version == parsed)
                    .context("requested version not found")?
            } else {
                let ch = channels
                    .load(&row.product, &unpm_engine::placement::LogicalRoot(row.root.clone()))
                    .unwrap_or(unpm_engine::placement::Channel::Stable);
                let idx = store::candidate_index(&offers, Some(&row.version), ch)
                    .context("no update available")?;
                &offers[idx]
            };
            let bytes = src.download_offer_bytes(offer, None, |_, _| {})?;
            let plock = lock_exclusive(real_dir(&row.root)?, "placement is busy")?;
            src.stage_offer_bytes(&row.root, offer, &bytes)?;
            backend::activate_spec(&spec, &row.root, &offer.version.to_string())?;
            let (_, state) = backend::inspect_any(&row.root, false)?;
            library.register(
                &state.product,
                &unpm_engine::placement::LogicalRoot(row.root.clone()),
                &state.version,
                &state.digest,
                Some("linux-local-1"),
            )?;
            println!("UPDATED #{} {} -> {}", row.id, row.product, state.version);
            drop(plock);
            match backend::load_first_run_info(&row.root) {
                Ok(info) if !info.actions.is_empty() => {
                    match first_run::prepare_disclosures(
                        &paths,
                        row.id,
                        &row.root,
                        &info.active_dir,
                        &info.product_id,
                        &info.version,
                        &info.files,
                        &info.actions,
                        true,
                    ) {
                        Ok(prepared) => {
                            for p in prepared {
                                println!(
                                    "FIRST_RUN_PENDING {} {} {}",
                                    row.id, p.action.id, p.inspected.sha256
                                );
                            }
                        }
                        Err(e) => eprintln!("FIRST_RUN_WARNING {e:#}"),
                    }
                }
                Ok(_) => {}
                Err(e) => eprintln!("FIRST_RUN_WARNING {e:#}"),
            }
            Ok(true)
        }
        "launch" if a.len() == 2 => {
            let id: u32 = a[1].parse()?;
            let row = library
                .load()?
                .into_iter()
                .find(|r| r.id == id)
                .context("placement not found")?;
            let (spec, state) = backend::inspect_any(&row.root, true)?;
            use unpm_engine::backend::ProcessRunner;
            backend::LinuxRunner
                .spawn_app(&state.active_root, &spec.launch)
                .map_err(anyhow::Error::from)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn main() -> Result<()> {
    language::init();
    let a: Vec<_> = env::args().skip(1).collect();
    if a.first().is_some_and(|s| s == "ssh") {
        return remote_ssh::run(&a[1..]);
    }
    if a.first().is_some_and(|s| s == "--self-probe") {
        if a.get(1).is_some_and(|v| v == env!("CARGO_PKG_VERSION")) {
            std::process::exit(73);
        }
        std::process::exit(1);
    }
    if self_update::bootstrap(&a)? {
        return Ok(());
    }
    if let Ok(exe) = env::current_exe()
        && let Ok(paths) = unpm_engine::paths::UserPaths::from_env()
        && !self_install::is_healthy_installed(&paths)
    {
        let lp = paths.data_dir.join("launcher.json");
        let need_record = match fs::read(&lp) {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|v| v["path"].as_str().map(PathBuf::from))
                .is_none_or(|p| !p.is_file()),
            Err(_) => true,
        };
        if need_record {
            let _ = self_update::record_launcher_if_unix(&exe);
        }
    }
    if a == ["--version"] {
        println!("un-packagemanager {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if let Some(flag) = a.first().map(String::as_str)
        && matches!(flag, "--notify-if-available" | "--notify-popup")
    {
        return handle_notify(&a, flag == "--notify-popup");
    }
    if a.first().is_some_and(|s| s == "--review-update") {
        if a.len() != 2 {
            eprintln!("usage: un-packagemanager --review-update <id>");
            std::process::exit(2);
        }
        let Ok(id) = a[1].parse::<u32>() else {
            eprintln!("usage: un-packagemanager --review-update <id>");
            std::process::exit(2);
        };
        let paths = unpm_engine::paths::UserPaths::from_env()?;
        let library = unpm_engine::placement::LibraryStore::new(&paths.data_dir);
        ensure!(
            library.load()?.iter().any(|r| r.id == id),
            "placement id {id} not found"
        );
        #[cfg(feature = "gui")]
        if terminal::display_requested() {
            return desktop_gui::run(desktop_gui::StartMode::NotifyPlan(Some(
                unpm_engine::placement::PlacementId(id),
            )));
        }
        println!("REVIEW_UPDATE {id}");
        return Ok(());
    }
    if a.first().is_some_and(|s| s == "--open-uri") {
        let Some(raw) = a.get(1) else {
            #[cfg(feature = "gui")]
            if terminal::display_requested() {
                return desktop_gui::run(desktop_gui::StartMode::Auto);
            }
            return Ok(());
        };
        let uri = unpm_engine::ipc::parse_unpm_uri(raw)?;
        let paths = unpm_engine::paths::UserPaths::from_env()?;
        match ipc::send_uri(&paths, raw) {
            Ok(resp) if resp.ok => {
                println!("IPC {}", resp.status);
                return Ok(());
            }
            Ok(resp) => {
                bail!(
                    "IPC rejected ({}): {}",
                    resp.status,
                    resp.message.unwrap_or_default()
                );
            }
            Err(_) => {}
        }
        #[cfg(feature = "gui")]
        if terminal::display_requested() {
            return desktop_gui::run(desktop_gui::StartMode::OpenUri(uri));
        }
        println!("OPEN_URI {}", uri.product_id());
        return Ok(());
    }
    let usage = format!(
        "{}: un-packagemanager [--catalog | --library | --notify-if-available | --notify-popup | --review-update ID | --open-uri URI] | install ID [ROOT] | library | register ROOT | forget ID | uninstall ID [--cleanup] [--trash] | cleanup ID | check-updates | update ID [VERSION] | launch ID | self-install [--register-uri] [--desktop-entry] | self-install-status | self-uninstall | self-check | self-update | self-stage VERSION ARCHIVE SHA256 | self-activate | self-recover | self-reset | gui|tui ROOT STATE ACTOR OPERATOR | ssh HOST deploy ARCHIVE REMOTE_DIR | stage ROOT VERSION ARCHIVE SHA256 | activate ROOT VERSION | recover ROOT | verify ROOT [VERSION] | catalog-discover | catalog-check | catalog-build | catalog-stage | catalog-fetch | agent-unit | agent-unit-name | agent-start | agent-stop | agent-update | agent-recover | agent-resume",
        crate::language::msg(crate::language::Msg::ManagerUsage)
    );
    if a == ["--help"] {
        println!("{usage}");
        return Ok(());
    }
    if a.is_empty() || matches!(a[0].as_str(), "--catalog" | "--library") {
        #[cfg(feature = "gui")]
        if terminal::display_requested() {
            let mode = match a.first().map(String::as_str) {
                Some("--catalog") => desktop_gui::StartMode::Catalog,
                Some("--library") => desktop_gui::StartMode::Library,
                _ => desktop_gui::StartMode::Auto,
            };
            return desktop_gui::run(mode);
        }
        let paths = unpm_engine::paths::UserPaths::from_env()?;
        let rows = unpm_engine::placement::LibraryStore::new(&paths.data_dir).load()?;
        if rows.is_empty() {
            println!("{usage}");
        } else {
            for r in rows {
                println!("#{:<3} {} {} {}", r.id, r.product, r.version, r.root.display());
            }
        }
        return Ok(());
    }
    if dispatch_desktop_cli(&a)? {
        return Ok(());
    }
    if a[0].starts_with("catalog-") {
        return catalog::dispatch(&a);
    }
    ensure!(
        a.len() >= 2,
        crate::language::msg(crate::language::Msg::ManagerMissingRoot)
    );
    let root = Path::new(&a[1]);
    ensure!(
        root.is_absolute(),
        crate::language::msg(crate::language::Msg::ManagerAbsoluteRootRequired)
    );
    if matches!(a[0].as_str(), "gui" | "tui") {
        ensure!(a.len() == 5, "gui|tui ROOT STATE ACTOR OPERATOR");
        #[cfg(feature = "gui")]
        if a[0] == "gui" && terminal::display_requested() {
            match gui::run(a.clone()) {
                Ok(()) => return Ok(()),
                Err(e) => terminal::message(&format!("GUI unavailable / 画面を開けません: {e:#}")),
            }
        }
        return terminal::service(&a);
    }
    if a[0].starts_with("agent-") {
        return service::dispatch(&a);
    }
    let _lock = match (a[0].as_str(), a.len()) {
        ("stage", 5) | ("verify", 2 | 3) => lock_shared(real_dir(root)?, "placement is busy")?,
        ("activate", 3) | ("recover", 2) => {
            let guard = lock_exclusive(
                real_dir(root)?,
                crate::language::msg(crate::language::Msg::ManagerInstallationBusy),
            )?;
            ensure!(
                !exists(&root.join(service::INTENT))?,
                crate::language::msg(crate::language::Msg::ManagerAgentRecoverRequired)
            );
            recover(root)?;
            guard
        }
        _ => bail!(crate::language::msg(
            crate::language::Msg::ManagerInvalidCommand
        )),
    };
    ensure!(
        !exists(&root.join(MARK))?,
        crate::language::msg(crate::language::Msg::ManagerRecoveryRequired)
    );
    match a[0].as_str() {
        "stage" if a.len() == 5 => stage(root, &a[2], Path::new(&a[3]), &a[4], None)?,
        "activate" if a.len() == 3 => activate(root, &a[2])?,
        "verify" => {
            let v = if let Some(v) = a.get(2) {
                v.clone()
            } else {
                current(root)?
            };
            ensure_ready(root, &v)?;
            println!("{v}");
        }
        "recover" if a.len() == 2 => {}
        _ => bail!(crate::language::msg(
            crate::language::Msg::ManagerInvalidCommand
        )),
    }
    Ok(())
}

#[test]
fn managed_files_are_pinned_per_installation() -> Result<()> {
    let root = tempfile::tempdir()?;
    let v = "1.2.3";
    let dir = root.path().join(folder(v)?);
    fs::create_dir(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    let save = || -> Result<()> {
        let m = record(&dir, v, &"a".repeat(64))?;
        fs::write(dir.join(META), serde_json::to_vec(&m)?)?;
        Ok(())
    };
    for n in FILES {
        if n != "ual-ops" {
            create(&dir.join(n), b"test", mode(n))?;
        }
    }
    save()?;
    assert!(check(root.path(), v).is_err());
    inspect_record(root.path(), v, false)?;
    let compat = dir.join("ual-ops");
    create(&compat, b"test", mode("ual-ops"))?;
    assert!(inspect_record(root.path(), v, false).is_err());
    save()?;
    inspect_record(root.path(), v, false)?;
    fs::remove_file(compat)?;
    assert!(inspect_record(root.path(), v, false).is_err());
    fs::remove_file(dir.join("LICENSE"))?;
    assert!(save().is_err());
    Ok(())
}

#[test]
fn prepare_and_lock_root_handles_permissive_dirs_safely() -> Result<()> {
    let tmp = tempfile::tempdir()?;

    // (a) Non-existent target directory created with 0700 and locked.
    let fresh = tmp.path().join("nested").join("app");
    {
        let _lock = prepare_and_lock_root(&fresh)?;
        assert_eq!(fresh.symlink_metadata()?.mode() & 0o777, 0o700);
    }

    // (b) Pre-existing empty 0755 directory tightened to 0700 and locked.
    let empty_loose = tmp.path().join("empty_loose");
    fs::create_dir(&empty_loose)?;
    fs::set_permissions(&empty_loose, fs::Permissions::from_mode(0o755))?;
    {
        let _lock = prepare_and_lock_root(&empty_loose)?;
        assert_eq!(empty_loose.symlink_metadata()?.mode() & 0o777, 0o700);
    }

    // (c) Pre-existing non-empty 0755 directory rejected fail-closed.
    let nonempty_loose = tmp.path().join("nonempty_loose");
    fs::create_dir(&nonempty_loose)?;
    fs::set_permissions(&nonempty_loose, fs::Permissions::from_mode(0o755))?;
    fs::write(nonempty_loose.join("keep.txt"), b"x")?;
    assert!(prepare_and_lock_root(&nonempty_loose).is_err());

    // (d) Symlink rejected fail-closed.
    let link = tmp.path().join("link_to_fresh");
    std::os::unix::fs::symlink(&fresh, &link)?;
    assert!(prepare_and_lock_root(&link).is_err());
    Ok(())
}

#[test]
fn product_notify_locks_are_independent_and_store_writes_do_not_clobber() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let state = tmp.path().join("state");

    // Two distinct products can hold popup locks simultaneously; same product blocks.
    let lock_a1 = acquire_product_notify_lock(&state, "prod-a")?;
    assert!(lock_a1.is_some());
    assert!(acquire_product_notify_lock(&state, "prod-a")?.is_none());
    let lock_b1 = acquire_product_notify_lock(&state, "prod-b")?;
    assert!(lock_b1.is_some());
    drop(lock_a1);
    assert!(acquire_product_notify_lock(&state, "prod-a")?.is_some());
    drop(lock_b1);

    // Concurrent cooldown store updates preserve both products' records.
    let store = unpm_engine::placement::NotifyCooldownStore::new(&state);
    let s1 = state.clone();
    let s2 = state.clone();
    let t1 = std::thread::spawn(move || {
        let st = unpm_engine::placement::NotifyCooldownStore::new(&s1);
        for i in 0..10u64 {
            record_notify_cooldown_locked(&s1, &st, "prod-a", &format!("1.0.{i}"), 100 + i).unwrap();
        }
    });
    let t2 = std::thread::spawn(move || {
        let st = unpm_engine::placement::NotifyCooldownStore::new(&s2);
        for i in 0..10u64 {
            record_notify_cooldown_locked(&s2, &st, "prod-b", &format!("2.0.{i}"), 200 + i).unwrap();
        }
    });
    t1.join().unwrap();
    t2.join().unwrap();
    let recs = load_notify_cooldown_locked(&state, &store)?;
    assert_eq!(recs.get("prod-a").map(|r| r.version.as_str()), Some("1.0.9"));
    assert_eq!(recs.get("prod-b").map(|r| r.version.as_str()), Some("2.0.9"));
    Ok(())
}
