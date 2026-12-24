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
mod catalog;
#[path = "../windows/catalog_data.rs"]
mod catalog_data;
#[cfg(feature = "gui")]
mod gui;
#[path = "../windows/language.rs"]
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
mod language;
#[path = "../windows/self_update.rs"]
mod self_update;
mod service;
mod terminal;
mod remote_ssh;
fn main() -> Result<()> {
    language::init();
    let a: Vec<_> = env::args().skip(1).collect();
    if a.first().is_some_and(|s| s == "ssh") {
        return remote_ssh::run(&a[1..]);
    }
    if self_update::bootstrap(&a)? {
        return Ok(());
    }
    if a == ["--version"] {
        println!("un-packagemanager {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let usage = format!(
        "{}: un-packagemanager self-check | self-update | self-stage VERSION ARCHIVE SHA256 | self-activate | self-recover | self-reset | gui|tui ROOT STATE ACTOR OPERATOR | ssh HOST deploy ARCHIVE REMOTE_DIR | stage ROOT VERSION ARCHIVE SHA256 | activate ROOT VERSION | recover ROOT | verify ROOT [VERSION] | catalog-discover | catalog-check | catalog-build | catalog-stage | catalog-fetch | agent-unit | agent-unit-name | agent-start | agent-stop | agent-update | agent-recover | agent-resume",
        crate::language::msg(crate::language::Msg::ManagerUsage)
    );
    if a == ["--help"] {
        println!("{usage}");
        return Ok(());
    }
    ensure!(!a.is_empty(), "{usage}");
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
    let lock = real_dir(root)?;
    match (a[0].as_str(), a.len()) {
        ("stage", 5) | ("verify", 2 | 3) => lock.try_lock_shared()?,
        ("activate", 3) | ("recover", 2) => {
            lock.try_lock().context(crate::language::msg(
                crate::language::Msg::ManagerInstallationBusy,
            ))?;
            ensure!(
                !exists(&root.join(service::INTENT))?,
                crate::language::msg(crate::language::Msg::ManagerAgentRecoverRequired)
            );
            recover(root)?;
        }
        _ => bail!(crate::language::msg(
            crate::language::Msg::ManagerInvalidCommand
        )),
    }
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
