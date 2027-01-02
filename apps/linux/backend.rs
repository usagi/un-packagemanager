//! Generalized GNU/Linux x86_64 deployment backend supporting both legacy
//! `un-agent-link` installations and arbitrary catalog Linux packages.
use super::*;
use crate::catalog_data::{LaunchMode, Product};
use std::process::{Command, Stdio};
use unpm_build::members::{self, MAX_BYTES};
use unpm_engine::{
    backend::{DeploymentBackend, ProcessRunner, SelfInstall, ShellIntegration},
    error::{EngineError, ErrorCode},
    placement::{ActiveRoot, InstalledState, LogicalRoot},
    sanitize::https_url_ok,
};

pub const FORMAT_V1: &str = "unpm-linux-local-1";
pub const TARGET_LINUX: &str = "x86_64-unknown-linux-gnu";
pub const AGENT_LINK_ID: &str = "un-agent-link";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinuxSpec {
    pub id: String,
    pub directory: String,
    pub files: Vec<String>,
    pub executables: Vec<String>,
    pub launch: String,
}

impl LinuxSpec {
    pub fn agent_link() -> Self {
        Self {
            id: AGENT_LINK_ID.to_owned(),
            directory: "UN-AgentLink".to_owned(),
            files: FILES.iter().map(|s| (*s).to_owned()).collect(),
            executables: vec!["un-agent-link".to_owned(), "ual-ops".to_owned()],
            launch: "un-agent-link".to_owned(),
        }
    }

    pub fn from_product(p: &Product) -> Result<Self> {
        ensure!(
            p.id != crate::self_update::ID,
            crate::language::msg(crate::language::Msg::DiagnosticUseSelfUpdateForUnpm)
        );
        if p.id == AGENT_LINK_ID {
            let pkg = p.platform.linux.as_ref().context(crate::language::msg(
                crate::language::Msg::DiagnosticNoLinuxPackage,
            ))?;
            ensure!(
                FILES
                    .iter()
                    .filter(|n| **n != "ual-ops")
                    .all(|n| pkg.files.iter().any(|s| s == n))
                    && pkg.files.iter().all(|s| FILES.contains(&s.as_str()))
                    && pkg.executables.len()
                        == 1 + usize::from(pkg.files.iter().any(|n| n == "ual-ops"))
                    && pkg.executables.iter().all(|s| mode(s) == 0o755),
                crate::language::msg(crate::language::Msg::DiagnosticUnsupportedServiceProfile)
            );
            return Ok(Self::agent_link());
        }
        let pkg = p.platform.linux.as_ref().context(crate::language::msg(
            crate::language::Msg::DiagnosticNoLinuxPackage,
        ))?;
        ensure!(
            !pkg.files.is_empty() && pkg.files.contains(&pkg.launch),
            "invalid Linux package definition for {}",
            p.id
        );
        Ok(Self {
            id: p.id.clone(),
            directory: pkg.directory.clone(),
            files: pkg.files.clone(),
            executables: pkg.executables.clone(),
            launch: pkg.launch.clone(),
        })
    }

    pub fn is_legacy_agent_link(&self) -> bool {
        self.id == AGENT_LINK_ID
    }

    pub fn file_mode(&self, name: &str) -> u32 {
        if self.executables.iter().any(|e| e == name) {
            0o755
        } else {
            0o644
        }
    }

    pub fn folder(&self, v: &str) -> Result<String> {
        let ver = semver::Version::parse(v)?;
        ensure!(
            ver.build.is_empty() && v.len() <= 80,
            crate::language::msg(crate::language::Msg::ManagerInvalidVersion)
        );
        Ok(format!("{}-{ver}", self.id))
    }

    pub fn archive_filename(&self, v: &str) -> Result<String> {
        Ok(format!("{}-linux-x86_64.tar.gz", self.folder(v)?))
    }
}

pub fn record_spec(spec: &LinuxSpec, dir: &Path, v: &str, digest: &str) -> Result<Value> {
    record_spec_inner(spec, dir, v, digest, true)
}

fn record_spec_inner(
    spec: &LinuxSpec,
    dir: &Path,
    v: &str,
    digest: &str,
    include_first_run: bool,
) -> Result<Value> {
    ensure!(
        digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()),
        crate::language::msg(crate::language::Msg::ManagerInvalidDigest)
    );
    if spec.is_legacy_agent_link() {
        return record(dir, v, digest);
    }
    let mut files = json!({});
    let mut file_names = std::collections::BTreeSet::new();
    for n in &spec.files {
        let p = dir.join(n);
        ensure!(
            exists(&p)?,
            "missing package file {n}"
        );
        ensure!(
            p.symlink_metadata()?.mode() & 0o7777 == spec.file_mode(n),
            "{} {n}",
            crate::language::msg(crate::language::Msg::ManagerWrongPermissions)
        );
        for parent in members::parents(n) {
            real_dir(&dir.join(parent))?;
        }
        files[n] = json!(hash_file(open_regular(&p)?)?);
        file_names.insert(n.clone());
    }
    let mut out = json!({
        "format": FORMAT_V1,
        "product": spec.id,
        "target": TARGET_LINUX,
        "version": v,
        "archive": digest,
        "files": files,
        "executables": spec.executables,
        "launch": spec.launch,
    });
    if include_first_run && file_names.contains(unpm_engine::first_run::FIRST_RUN_MANIFEST_FILE) {
        let raw = bounded(
            &dir.join(unpm_engine::first_run::FIRST_RUN_MANIFEST_FILE),
            65536,
        )?;
        let bundle: unpm_engine::first_run::FirstRunBundle = serde_json::from_slice(&raw)?;
        let current = crate::self_update::current();
        unpm_engine::first_run::validate_bundle(
            &bundle,
            &file_names,
            unpm_engine::first_run::TargetOs::Linux,
            &current,
        )
        .map_err(|e| anyhow::anyhow!("{e}"))?;
        if !bundle.actions.is_empty() {
            out["first_run"] = serde_json::to_value(&bundle.actions)?;
        }
    }
    Ok(out)
}

pub struct LinuxFirstRunInfo {
    pub product_id: String,
    pub version: String,
    pub active_dir: PathBuf,
    pub files: std::collections::BTreeMap<String, String>,
    pub actions: Vec<unpm_engine::first_run::FirstRunAction>,
}

pub fn load_first_run_info(root: &Path) -> Result<LinuxFirstRunInfo> {
    real_dir(root)?;
    let link = fs::read_link(root.join("current")).context("missing current symlink")?;
    let active_name = link
        .to_str()
        .context(crate::language::msg(crate::language::Msg::ManagerInvalidCurrent))?;
    ensure!(
        !active_name.contains('/') && active_name != "." && active_name != "..",
        crate::language::msg(crate::language::Msg::ManagerNoncanonicalLink)
    );
    let active_dir = root.join(active_name);
    real_dir(&active_dir)?;
    let raw = bounded(&active_dir.join(META), MAX_RECORD)?;
    let m: Value = serde_json::from_slice(&raw)?;
    let product_id = m["product"].as_str().context("missing product")?.to_owned();
    let version = m["version"].as_str().context("missing version")?.to_owned();
    let mut files = std::collections::BTreeMap::new();
    if let Some(obj) = m["files"].as_object() {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                files.insert(k.clone(), s.to_owned());
            }
        }
    }
    let actions: Vec<unpm_engine::first_run::FirstRunAction> = match m.get("first_run") {
        Some(v) => serde_json::from_value(v.clone())?,
        None if files.contains_key(unpm_engine::first_run::FIRST_RUN_MANIFEST_FILE) => {
            // F-05: load verified bundle directly for packages originally installed by 2.4.1.
            let raw_fr = bounded(
                &active_dir.join(unpm_engine::first_run::FIRST_RUN_MANIFEST_FILE),
                65536,
            )?;
            let bundle: unpm_engine::first_run::FirstRunBundle = serde_json::from_slice(&raw_fr)?;
            let file_names: std::collections::BTreeSet<String> = files.keys().cloned().collect();
            unpm_engine::first_run::validate_bundle(
                &bundle,
                &file_names,
                unpm_engine::first_run::TargetOs::Linux,
                &crate::self_update::current(),
            )
            .map_err(|e| anyhow::anyhow!("{e}"))?;
            bundle.actions
        }
        None => Vec::new(),
    };
    Ok(LinuxFirstRunInfo {
        product_id,
        version,
        active_dir,
        files,
        actions,
    })
}

/// Hash everything from `r` while writing it to `w`.
fn copy_hashed(r: &mut dyn Read, w: &mut dyn Write) -> Result<String> {
    let mut digest = Sha256::new();
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            return Ok(hex::encode(digest.finalize()));
        }
        digest.update(&buf[..n]);
        w.write_all(&buf[..n])?;
    }
}
fn hash_file(mut f: File) -> Result<String> {
    copy_hashed(&mut f, &mut std::io::sink())
}
/// [`bounded`] for files too large to keep in memory.
fn open_regular(p: &Path) -> Result<File> {
    let m = p.symlink_metadata()?;
    ensure!(
        m.is_file() && m.len() <= MAX_BYTES && m.nlink() == 1,
        "{}: {}",
        crate::language::msg(crate::language::Msg::ManagerInvalidFile),
        p.display()
    );
    Ok(File::open(p)?)
}
/// Counts what is still missing from a member.
struct CountDown<'a>(&'a mut dyn Read, &'a mut u64);
impl Read for CountDown<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(buf)?;
        *self.1 = self.1.saturating_sub(n as u64);
        Ok(n)
    }
}
fn create_from(p: &Path, r: &mut dyn Read, mode: u32) -> Result<String> {
    let mut f = File::create_new(p)?;
    let digest = copy_hashed(r, &mut f)?;
    f.set_permissions(fs::Permissions::from_mode(mode))?;
    f.sync_all()?;
    Ok(digest)
}
fn make_parents(dir: &Path, name: &str) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    for parent in members::parents(name) {
        let p = dir.join(parent);
        if !exists(&p)? {
            fs::DirBuilder::new().mode(0o700).create(&p)?;
        }
        real_dir(&p)?;
    }
    Ok(())
}

pub fn members_spec(
    spec: &LinuxSpec,
    archive: File,
    name: &str,
    mut consume: impl FnMut(&str, &mut dyn Read) -> Result<()>,
) -> Result<()> {
    let archive = std::io::BufReader::new(archive);
    let mut tar = tar::Archive::new(flate2::bufread::GzDecoder::new(archive).take(MAX_BYTES + 1));
    let mut left = MAX_BYTES;
    for e in tar.entries()?.raw(true) {
        let mut e = e?;
        let n = spec
            .files
            .iter()
            .find(|n| e.path_bytes().as_ref() == format!("{name}/{n}").as_bytes())
            .context(crate::language::msg(
                crate::language::Msg::ManagerUnexpectedArchiveEntry,
            ))?;
        ensure!(
            e.header().entry_type().is_file()
                && e.header().mode()? == spec.file_mode(n)
                && e.size() <= left,
            "{} {n}",
            crate::language::msg(crate::language::Msg::ManagerInvalidEntry)
        );
        left -= e.size();
        let mut short = e.size();
        consume(n, &mut CountDown(&mut e, &mut short))?;
        ensure!(
            short == 0,
            crate::language::msg(crate::language::Msg::ManagerShortMember)
        );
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
        tail.limit() > 0 && tail.into_inner().into_inner().read(&mut buf)? == 0,
        crate::language::msg(crate::language::Msg::ManagerArchiveTooLargeOrTrailingStream)
    );
    Ok(())
}

/// Earlier versions stay in place. One that is still complete and came from the same
/// archive is used again; anything else in its place is an error.
fn already_staged(spec: &LinuxSpec, root: &Path, v: &str, digest: &str) -> Result<bool> {
    let dir = root.join(spec.folder(v)?);
    if !exists(&dir)? {
        return Ok(false);
    }
    inspect_spec(spec, root, v, true)?;
    let m: Value = serde_json::from_slice(&bounded(&dir.join(META), MAX_RECORD)?)?;
    ensure!(
        m["archive"] == digest,
        crate::language::msg(crate::language::Msg::ManagerStoredArchiveMismatch)
    );
    Ok(true)
}

pub fn stage_spec(
    spec: &LinuxSpec,
    root: &Path,
    v: &str,
    path: &Path,
    digest: &str,
    compat: Option<bool>,
) -> Result<()> {
    ensure!(
        path.file_name() == Some(spec.archive_filename(v)?.as_ref()),
        crate::language::msg(crate::language::Msg::ManagerWrongFilename)
    );
    stage_file(spec, root, v, open_regular(path)?, digest, compat)
}

/// Unpack an archive whose release name was checked by the caller.
pub fn stage_file(
    spec: &LinuxSpec,
    root: &Path,
    v: &str,
    mut archive: File,
    digest: &str,
    compat: Option<bool>,
) -> Result<()> {
    if spec.is_legacy_agent_link() {
        if already_staged(spec, root, v, digest)? {
            return Ok(());
        }
        let temp = tempfile::tempdir()?;
        let path = temp.path().join(spec.archive_filename(v)?);
        create_from(&path, &mut archive, 0o600)?;
        return stage(root, v, &path, digest, compat);
    }
    fs::create_dir_all(root)?;
    fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
    let name = spec.folder(v)?;
    let target_dir = root.join(&name);
    if already_staged(spec, root, v, digest)? {
        return Ok(());
    }
    let temp = tempfile::Builder::new()
        .prefix(".stage-")
        .tempdir_in(root)?;
    let dir = temp.path();
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    // Unpack only the private copy whose digest was checked.
    let copy = dir.join(ARCHIVE);
    ensure!(
        create_from(&copy, &mut archive, 0o600)? == digest,
        crate::language::msg(crate::language::Msg::ManagerArchiveSha256Mismatch)
    );
    members_spec(spec, open_regular(&copy)?, &name, |n, data| {
        make_parents(dir, n)?;
        create_from(&dir.join(n), data, spec.file_mode(n)).map(|_| ())
    })?;
    let folders: std::collections::BTreeSet<_> = spec.files.iter().flat_map(|n| members::parents(n)).collect();
    for folder in folders {
        real_dir(&dir.join(folder))?.sync_all()?;
    }
    let m = record_spec(spec, dir, v, digest)?;
    let m_bytes = serde_json::to_vec(&m)?;
    // FR-13: reject oversized combined local manifest before finalizing stage.
    ensure!(
        m_bytes.len() as u64 <= MAX_RECORD,
        "local manifest exceeds MAX_RECORD ({} > {MAX_RECORD})",
        m_bytes.len()
    );
    create(&dir.join(META), &m_bytes, 0o600)?;
    real_dir(dir)?.sync_all()?;
    renameat_with(CWD, dir, CWD, target_dir, RenameFlags::NOREPLACE)?;
    root_sync(root)
}

pub fn inspect_spec(spec: &LinuxSpec, root: &Path, v: &str, verify_archive: bool) -> Result<String> {
    if spec.is_legacy_agent_link() {
        return inspect_record(root, v, verify_archive);
    }
    let name = spec.folder(v)?;
    let dir = root.join(&name);
    real_dir(&dir)?;
    let b = bounded(&dir.join(META), MAX_RECORD)?;
    let m: Value = serde_json::from_slice(&b)?;
    ensure!(
        m["format"] == FORMAT_V1 && m["product"] == spec.id && m["target"] == TARGET_LINUX,
        crate::language::msg(crate::language::Msg::ManagerInvalidRecord)
    );
    if verify_archive {
        let archive = dir.join(ARCHIVE);
        ensure!(
            m["archive"] == hash_file(open_regular(&archive)?)?,
            crate::language::msg(crate::language::Msg::ManagerStoredArchiveMismatch)
        );
        let mut files = json!({});
        members_spec(spec, open_regular(&archive)?, &name, |n, data| {
            ensure!(
                files.get(n).is_none(),
                crate::language::msg(crate::language::Msg::ManagerDuplicateMember)
            );
            files[n] = json!(copy_hashed(data, &mut std::io::sink())?);
            Ok(())
        })?;
        ensure!(
            files == m["files"],
            crate::language::msg(
                crate::language::Msg::ManagerInstalledRecordDiffersFromStoredArchive
            )
        );
    }
    // F-05 / R2-12: 2.4.1-installed packages lack `first_run` in un-package.json;
    // verify physical file hashes without failing on future/unsupported bundle schemas.
    let include_first_run = m.get("first_run").is_some();
    let expected_rec = record_spec_inner(
        spec,
        &dir,
        v,
        m["archive"]
            .as_str()
            .context(crate::language::msg(crate::language::Msg::ManagerNoArchive))?,
        include_first_run,
    )?;
    ensure!(
        m == expected_rec,
        "{}: {v}",
        crate::language::msg(crate::language::Msg::ManagerInstalledFilesDiffer)
    );
    let known = members::expected_list(spec.files.iter().map(String::as_str));
    for n in members::list(&dir)? {
        ensure!(
            [MARK, META, ARCHIVE].contains(&n.as_str()) || known.contains(&n),
            "{} {n:?}",
            crate::language::msg(crate::language::Msg::ManagerUnexpectedEntry)
        );
    }
    Ok(hash(&b))
}

pub fn spec_from_manifest(m: &Value, directory: &str) -> Result<LinuxSpec> {
    ensure!(
        m["format"] == FORMAT_V1 && m["target"] == TARGET_LINUX,
        crate::language::msg(crate::language::Msg::ManagerInvalidRecord)
    );
    let id = m["product"]
        .as_str()
        .context(crate::language::msg(crate::language::Msg::ManagerInvalidRecord))?;
    if id == AGENT_LINK_ID {
        return Ok(LinuxSpec::agent_link());
    }
    let files_obj = m["files"]
        .as_object()
        .context(crate::language::msg(crate::language::Msg::ManagerInvalidRecord))?;
    let files: Vec<String> = files_obj.keys().cloned().collect();
    members::check_names(files.iter().map(String::as_str), false).map_err(anyhow::Error::msg)?;
    let executables: Vec<String> = m["executables"]
        .as_array()
        .context(crate::language::msg(crate::language::Msg::ManagerInvalidRecord))?
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let launch = m["launch"]
        .as_str()
        .context(crate::language::msg(crate::language::Msg::ManagerInvalidRecord))?
        .to_owned();
    ensure!(
        !files.is_empty() && files.contains(&launch),
        crate::language::msg(crate::language::Msg::ManagerInvalidRecord)
    );
    Ok(LinuxSpec {
        id: id.to_owned(),
        directory: directory.to_owned(),
        files,
        executables,
        launch,
    })
}

pub fn inspect_any(root: &Path, verify_archive: bool) -> Result<(LinuxSpec, InstalledState)> {
    real_dir(root)?;
    let link = fs::read_link(root.join("current")).context("missing current symlink")?;
    let active_name = link
        .to_str()
        .context(crate::language::msg(crate::language::Msg::ManagerInvalidCurrent))?;
    ensure!(
        !active_name.contains('/') && active_name != "." && active_name != "..",
        crate::language::msg(crate::language::Msg::ManagerNoncanonicalLink)
    );
    let active_dir = root.join(active_name);
    real_dir(&active_dir)?;
    let raw = bounded(&active_dir.join(META), MAX_RECORD)?;
    let m: Value = serde_json::from_slice(&raw)?;
    let dir_name = root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_owned();
    let spec = spec_from_manifest(&m, &dir_name)?;
    let ver_str = m["version"]
        .as_str()
        .context(crate::language::msg(crate::language::Msg::ManagerInvalidVersion))?;
    let version = semver::Version::parse(ver_str)?;
    ensure!(
        active_name == spec.folder(ver_str)?,
        crate::language::msg(crate::language::Msg::ManagerNoncanonicalLink)
    );
    let digest = inspect_spec(&spec, root, ver_str, verify_archive)?;
    Ok((
        spec,
        InstalledState {
            product: m["product"].as_str().unwrap_or_default().to_owned(),
            version,
            active_root: ActiveRoot(active_dir),
            digest,
        },
    ))
}

pub fn current_for(spec: &LinuxSpec, root: &Path) -> Result<String> {
    if spec.is_legacy_agent_link() {
        return current(root);
    }
    let p = root.join("current");
    if !exists(&p)? {
        return Ok(String::new());
    }
    let link = fs::read_link(p)?;
    let prefix = format!("{}-", spec.id);
    let v = link
        .to_str()
        .and_then(|n| n.strip_prefix(&prefix))
        .context(crate::language::msg(
            crate::language::Msg::ManagerInvalidCurrent,
        ))?;
    ensure!(
        link.as_os_str() == spec.folder(v)?.as_str(),
        crate::language::msg(crate::language::Msg::ManagerNoncanonicalLink)
    );
    Ok(v.into())
}

pub fn ensure_ready_spec(spec: &LinuxSpec, root: &Path, v: &str) -> Result<()> {
    inspect_spec(spec, root, v, true)?;
    ensure!(
        !exists(&root.join(spec.folder(v)?).join(MARK))?,
        crate::language::msg(crate::language::Msg::ManagerOrphanedMarker)
    );
    Ok(())
}

/// Resolve the interrupted placement without a catalog or a library registration.
/// The caller holds the placement lock and has excluded service transactions.
pub fn recover_any(root: &Path) -> Result<()> {
    let journal = root.join(MARK);
    if !exists(&journal)? {
        return Ok(());
    }
    let spec = if exists(&root.join("current"))? {
        inspect_any(root, false)?.0
    } else {
        // First activation may stop before even the staging link exists. The
        // journal identifies the prepared manifest by digest, not by directory.
        let (old, new, old_hash, digest): (String, String, String, String) =
            serde_json::from_slice(&bounded(&journal, 4096)?)?;
        let invalid = crate::language::msg(crate::language::Msg::ManagerInvalidRecord);
        ensure!(old.is_empty() && old_hash.is_empty() && !new.is_empty(), invalid);
        let suffix = format!("-{new}");
        let mut found = None;
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|n| n.ends_with(&suffix)) else { continue };
            if !entry.file_type()?.is_dir() || !exists(&entry.path().join(META))? {
                continue;
            }
            real_dir(&entry.path())?;
            let raw = bounded(&entry.path().join(META), MAX_RECORD)?;
            if hash(&raw) != digest {
                continue;
            }
            let spec = spec_from_manifest(&serde_json::from_slice(&raw)?, "")?;
            ensure!(spec.folder(&new)? == name && found.is_none(), invalid);
            found = Some(spec);
        }
        found.context(invalid)?
    };
    ensure!(spec.id != crate::self_update::ID, crate::language::msg(crate::language::Msg::DiagnosticUseSelfUpdateForUnpm));
    recover_spec(&spec, root)
}

pub fn recover_spec(spec: &LinuxSpec, root: &Path) -> Result<()> {
    if spec.is_legacy_agent_link() {
        return recover(root);
    }
    let journal = root.join(MARK);
    if !exists(&journal)? {
        return Ok(());
    }
    let bytes = bounded(&journal, 4096)?;
    let (old, new, old_hash, new_hash): (String, String, String, String) =
        serde_json::from_slice(&bytes)?;
    let active = current_for(spec, root)?;
    ensure!(
        !new.is_empty() && old != new && (active == old || active == new),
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
            inspect_spec(&spec_for_version(spec, root, v)?, root, v, false)? == *h,
            crate::language::msg(crate::language::Msg::ManagerReleaseMismatch)
        );
        let p = root.join(spec.folder(v)?).join(MARK);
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
            active == old && fs::read_link(&next)?.as_os_str() == spec.folder(&new)?.as_str(),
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

/// F-04: resolves the installed version's own `LinuxSpec` from its saved manifest so
/// adding or removing files (like `unpm-first-run.json`) never breaks upgrading old versions.
fn spec_for_version(fallback: &LinuxSpec, root: &Path, v: &str) -> Result<LinuxSpec> {
    let dir = root.join(fallback.folder(v)?);
    real_dir(&dir)?;
    let meta_path = dir.join(META);
    if !exists(&meta_path)? {
        return Ok(fallback.clone());
    }
    let raw = bounded(&meta_path, MAX_RECORD)?;
    let m: Value = serde_json::from_slice(&raw)?;
    let dir_name = root.file_name().and_then(|n| n.to_str()).unwrap_or(&fallback.directory);
    let saved = spec_from_manifest(&m, dir_name)?;
    ensure!(saved.id == fallback.id, crate::language::msg(crate::language::Msg::ManagerInvalidRecord));
    Ok(saved)
}

pub fn activate_spec(spec: &LinuxSpec, root: &Path, new: &str) -> Result<()> {
    if spec.is_legacy_agent_link() {
        return activate(root, new);
    }
    let old = current_for(spec, root)?;
    ensure_ready_spec(spec, root, new)?;
    if old == new {
        return Ok(());
    }
    let old_hash = if old.is_empty() {
        String::new()
    } else {
        let old_spec = spec_for_version(spec, root, &old)?;
        ensure_ready_spec(&old_spec, root, &old)?;
        inspect_spec(&old_spec, root, &old, true)?
    };
    let bytes = serde_json::to_vec(&(&old, new, old_hash, inspect_spec(spec, root, new, true)?))?;
    let next = root.join(NEXT);
    ensure!(
        !exists(&next)?,
        crate::language::msg(crate::language::Msg::ManagerForeignStagingLink)
    );
    publish(root, MARK, &bytes)?;
    stop_at("prepared");
    for v in [old.as_str(), new].into_iter().filter(|v| !v.is_empty()) {
        publish(&root.join(spec.folder(v)?), MARK, hash(&bytes).as_bytes())?;
    }
    symlink(spec.folder(new)?, &next)?;
    root_sync(root)?;
    stop_at("before");
    ensure!(
        current_for(spec, root)? == old,
        crate::language::msg(crate::language::Msg::ManagerChangedCurrent)
    );
    fs::rename(next, root.join("current"))?;
    root_sync(root)?;
    stop_at("committed");
    recover_spec(spec, root)
}

pub struct LinuxBackend {
    pub spec: LinuxSpec,
}

impl DeploymentBackend for LinuxBackend {
    fn inspect(&self, root: &LogicalRoot) -> Result<InstalledState, EngineError> {
        let v = current_for(&self.spec, &root.0)
            .map_err(|e| EngineError::new(ErrorCode::InvalidPath, e.to_string()))?;
        if v.is_empty() {
            return Err(EngineError::new(ErrorCode::NotFound, "no active version"));
        }
        let digest = inspect_spec(&self.spec, &root.0, &v, true)
            .map_err(|e| EngineError::new(ErrorCode::IntegrityMismatch, e.to_string()))?;
        let folder = self
            .spec
            .folder(&v)
            .map_err(|e| EngineError::new(ErrorCode::InvalidPath, e.to_string()))?;
        let version = semver::Version::parse(&v)
            .map_err(|e| EngineError::new(ErrorCode::CorruptConfig, e.to_string()))?;
        Ok(InstalledState {
            product: self.spec.id.clone(),
            version,
            active_root: ActiveRoot(root.0.join(folder)),
            digest,
        })
    }

    fn stage_archive(
        &self,
        root: &LogicalRoot,
        version: &semver::Version,
        archive_path: &Path,
        sha256: &str,
    ) -> Result<(), EngineError> {
        stage_spec(&self.spec, &root.0, &version.to_string(), archive_path, sha256, None)
            .map_err(|e| EngineError::new(ErrorCode::IntegrityMismatch, e.to_string()))
    }

    fn activate(&self, root: &LogicalRoot, version: &semver::Version) -> Result<(), EngineError> {
        activate_spec(&self.spec, &root.0, &version.to_string())
            .map_err(|e| EngineError::new(ErrorCode::Io, e.to_string()))
    }

    fn recover(&self, root: &LogicalRoot) -> Result<(), EngineError> {
        recover_spec(&self.spec, &root.0)
            .map_err(|e| EngineError::new(ErrorCode::Io, e.to_string()))
    }
}

pub struct LinuxShell;

impl ShellIntegration for LinuxShell {
    fn open_https_url(&self, url: &str) -> Result<(), EngineError> {
        if !https_url_ok(url) {
            return Err(EngineError::new(ErrorCode::InvalidUrl, "invalid HTTPS URL"));
        }
        Command::new("xdg-open")
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(())
    }

    fn open_directory(&self, path: &Path) -> Result<(), EngineError> {
        if !path.is_dir() {
            return Err(EngineError::new(ErrorCode::NotFound, "directory not found"));
        }
        Command::new("xdg-open")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(())
    }

    fn copy_text(&self, text: &str) -> Result<(), EngineError> {
        let candidates: &[(&str, &[&str])] = &[
            ("wl-copy", &[]),
            ("xclip", &["-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--input"]),
        ];
        for (bin, args) in candidates {
            if let Ok(mut child) = Command::new(bin)
                .args(*args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes());
                }
                if child.wait().is_ok_and(|s| s.success()) {
                    return Ok(());
                }
            }
        }
        Err(EngineError::new(
            ErrorCode::Other,
            "no clipboard helper found (wl-copy / xclip / xsel)",
        ))
    }
}

pub struct LinuxRunner;

impl ProcessRunner for LinuxRunner {
    fn spawn_app(&self, active_root: &ActiveRoot, executable: &str) -> Result<(), EngineError> {
        let meta = bounded(&active_root.0.join(META), MAX_RECORD)
            .map_err(|e| EngineError::new(ErrorCode::InvalidPath, e.to_string()))?;
        let m: Value = serde_json::from_slice(&meta)
            .map_err(|e| EngineError::new(ErrorCode::CorruptConfig, e.to_string()))?;
        let id = m["product"].as_str().unwrap_or("");
        if LaunchMode::for_product(id) != LaunchMode::Application {
            return Err(EngineError::new(
                ErrorCode::UnsupportedProfile,
                "service must be started via its dedicated configuration",
            ));
        }
        let target = active_root.0.join(executable);
        Command::new(target)
            .current_dir(&active_root.0)
            .spawn()?;
        Ok(())
    }
}

pub struct LinuxSelfInstall;

impl SelfInstall for LinuxSelfInstall {
    fn invocation_origin(&self) -> Result<PathBuf, EngineError> {
        Ok(env::current_exe()?)
    }

    fn persistent_launcher(&self) -> Result<Option<PathBuf>, EngineError> {
        let paths = unpm_engine::paths::UserPaths::from_env()?;
        let p = paths.data_dir.join("launcher.json");
        match fs::read(&p) {
            Ok(bytes) => {
                let v: Value = serde_json::from_slice(&bytes)
                    .map_err(|e| EngineError::new(ErrorCode::CorruptConfig, e.to_string()))?;
                Ok(v["path"].as_str().map(PathBuf::from))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(test)]
fn build_test_tar_gz(spec: &LinuxSpec, version: &str, content: &[u8]) -> Result<(Vec<u8>, String)> {
    let prefix = spec.folder(version)?;
    let mut tar_buf = Vec::new();
    {
        let mut builder = tar::Builder::new(&mut tar_buf);
        for n in &spec.files {
            let mut h = tar::Header::new_ustar();
            h.set_path(format!("{prefix}/{n}"))?;
            h.set_mode(spec.file_mode(n));
            h.set_size(content.len() as u64);
            h.set_cksum();
            builder.append(&h, content)?;
        }
        builder.finish()?;
    }
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(&tar_buf)?;
    let gz = enc.finish()?;
    let sha = hash(&gz);
    Ok((gz, sha))
}

#[test]
fn generic_linux_app_stage_activate_update_and_recover() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("demo-app");
    fs::create_dir(&root)?;
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
    let spec = LinuxSpec {
        id: "demo-app".into(),
        directory: "DemoApp".into(),
        files: vec!["demo-app".into(), "LICENSE".into()],
        executables: vec!["demo-app".into()],
        launch: "demo-app".into(),
    };
    let backend = LinuxBackend { spec: spec.clone() };
    let logical = LogicalRoot(root.clone());

    let (gz1, sha1) = build_test_tar_gz(&spec, "1.0.0", b"v1")?;
    let a1 = tmp.path().join(spec.archive_filename("1.0.0")?);
    create(&a1, &gz1, 0o600)?;
    backend.stage_archive(&logical, &semver::Version::new(1, 0, 0), &a1, &sha1)?;
    let digest = inspect_spec(&spec, &root, "1.0.0", true)?;
    publish(&root, MARK, &serde_json::to_vec(&("", "1.0.0", "", digest))?)?;
    recover_any(&root)?;
    assert!(!exists(&root.join("current"))? && !exists(&root.join(MARK))?);
    backend.activate(&logical, &semver::Version::new(1, 0, 0))?;
    let st1 = backend.inspect(&logical)?;
    assert_eq!(st1.product, "demo-app");
    assert_eq!(st1.version, semver::Version::new(1, 0, 0));
    assert_eq!(st1.active_root.0, root.join("demo-app-1.0.0"));

    let (inspected_spec, inspected_state) = inspect_any(&root, true)?;
    assert_eq!(inspected_spec.launch, "demo-app");
    assert_eq!(inspected_state.version, semver::Version::new(1, 0, 0));

    let (gz2, sha2) = build_test_tar_gz(&spec, "1.1.0", b"v2")?;
    let a2 = tmp.path().join(spec.archive_filename("1.1.0")?);
    create(&a2, &gz2, 0o600)?;
    backend.stage_archive(&logical, &semver::Version::new(1, 1, 0), &a2, &sha2)?;
    backend.activate(&logical, &semver::Version::new(1, 1, 0))?;
    assert_eq!(backend.inspect(&logical)?.version, semver::Version::new(1, 1, 0));

    // Simulate an interrupted staging link and verify recovery cleans it up cleanly.
    let old_h = inspect_spec(&spec, &root, "1.1.0", false)?;
    let new_h = inspect_spec(&spec, &root, "1.0.0", false)?;
    let journal = serde_json::to_vec(&("1.1.0", "1.0.0", old_h, new_h))?;
    publish(&root, MARK, &journal)?;
    symlink(spec.folder("1.0.0")?, root.join(NEXT))?;
    let marker = root.join(spec.folder("1.0.0")?).join(MARK);
    publish(marker.parent().unwrap(), MARK, b"foreign")?;
    assert!(recover_any(&root).is_err());
    assert!(exists(&root.join(MARK))? && exists(&root.join(NEXT))?);
    assert_eq!(fs::read(&marker)?, b"foreign");
    fs::remove_file(marker)?;
    recover_any(&root)?;
    backend.recover(&logical)?;
    assert!(!exists(&root.join(MARK))?);
    assert!(!exists(&root.join(NEXT))?);
    assert_eq!(current_for(&spec, &root)?, "1.1.0");
    Ok(())
}

#[test]
fn linux_first_run_bundle_validated_and_stored() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("demo-1.0.0");
    fs::create_dir(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    create(&dir.join("demo"), b"#!/bin/sh\necho app\n", 0o755)?;
    create(&dir.join("setup.sh"), b"#!/bin/sh\necho setup\n", 0o755)?;
    let bundle = json!({
        "schema": 1,
        "min_unpm": "2.5.0",
        "actions": [{
            "id": "init",
            "title_ja": "初期設定",
            "title_en": "Init",
            "summary_ja": "設定を作成",
            "summary_en": "Create config",
            "kind": "posix-script",
            "target": "setup.sh",
            "args": ["--ok"],
            "when": "install-only",
            "timeout_secs": 30
        }]
    });
    create(
        &dir.join(unpm_engine::first_run::FIRST_RUN_MANIFEST_FILE),
        serde_json::to_vec(&bundle)?.as_slice(),
        0o644,
    )?;
    let spec = LinuxSpec {
        id: "demo".into(),
        directory: "Demo".into(),
        files: vec![
            "demo".into(),
            "setup.sh".into(),
            unpm_engine::first_run::FIRST_RUN_MANIFEST_FILE.into(),
        ],
        executables: vec!["demo".into(), "setup.sh".into()],
        launch: "demo".into(),
    };
    let rec = record_spec(&spec, &dir, "1.0.0", &"a".repeat(64))?;
    assert_eq!(rec["first_run"].as_array().unwrap().len(), 1);
    Ok(())
}

#[test]
fn linux_compat_241_manifest_and_update_adding_first_run() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("Demo");
    fs::create_dir(&root)?;
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
    // Simulate 1.0.0 without unpm-first-run.json
    let v1_spec = LinuxSpec {
        id: "demo".into(),
        directory: "Demo".into(),
        files: vec!["demo".into()],
        executables: vec!["demo".into()],
        launch: "demo".into(),
    };
    let (gz1, sha1) = build_test_tar_gz(&v1_spec, "1.0.0", b"v1")?;
    let a1 = tmp.path().join(v1_spec.archive_filename("1.0.0")?);
    create(&a1, &gz1, 0o600)?;
    stage_spec(&v1_spec, &root, "1.0.0", &a1, &sha1, None)?;
    activate_spec(&v1_spec, &root, "1.0.0")?;

    // Upgrade to 1.1.0 whose spec adds `setup.sh` + `unpm-first-run.json` (F-04)
    let v2_spec = LinuxSpec {
        id: "demo".into(),
        directory: "Demo".into(),
        files: vec![
            "demo".into(),
            "setup.sh".into(),
            unpm_engine::first_run::FIRST_RUN_MANIFEST_FILE.into(),
        ],
        executables: vec!["demo".into(), "setup.sh".into()],
        launch: "demo".into(),
    };
    let mut buf = Vec::new();
    {
        let gz = flate2::write::GzEncoder::new(&mut buf, flate2::Compression::default());
        let mut tar = tar::Builder::new(gz);
        let bundle = serde_json::to_vec(&json!({
            "schema": 1,
            "min_unpm": "2.5.0",
            "actions": [{
                "id": "init", "title_ja": "初期化", "title_en": "Init",
                "summary_ja": "説明", "summary_en": "Desc",
                "kind": "posix-script", "target": "setup.sh",
                "args": [], "when": "install-or-update", "timeout_secs": 15
            }]
        }))?;
        for (name, data, mode) in [
            ("demo", b"#!/bin/sh\necho v2\n".as_slice(), 0o755u32),
            ("setup.sh", b"#!/bin/sh\necho ok\n".as_slice(), 0o755u32),
            (unpm_engine::first_run::FIRST_RUN_MANIFEST_FILE, bundle.as_slice(), 0o644u32),
        ] {
            let mut h = tar::Header::new_ustar();
            h.set_path(format!("demo-1.1.0/{name}"))?;
            h.set_size(data.len() as u64);
            h.set_mode(mode);
            h.set_cksum();
            tar.append(&h, data)?;
        }
        tar.into_inner()?.finish()?;
    }
    let sha2 = hash(&buf);
    let a2 = tmp.path().join(v2_spec.archive_filename("1.1.0")?);
    create(&a2, &buf, 0o600)?;
    stage_spec(&v2_spec, &root, "1.1.0", &a2, &sha2, None)?;
    activate_spec(&v2_spec, &root, "1.1.0")?;
    assert_eq!(current_for(&v2_spec, &root)?, "1.1.0");

    // Simulate 2.4.1-installed manifest lacking `first_run` field (F-05)
    let mpath = root.join("demo-1.1.0").join(META);
    let mut m: Value = serde_json::from_slice(&fs::read(&mpath)?)?;
    m.as_object_mut().unwrap().remove("first_run");
    fs::write(&mpath, serde_json::to_vec(&m)?)?;
    inspect_spec(&v2_spec, &root, "1.1.0", true)?;
    let info = load_first_run_info(&root)?;
    assert_eq!(info.actions.len(), 1);

    // R2-12: 2.4.1-installed package with unsupported future schema in unpm-first-run.json
    // still passes physical inspect_spec, while load_first_run_info returns an explicit error.
    let bad_bundle = serde_json::to_vec(&json!({ "schema": 99, "actions": [] }))?;
    let bpath = root
        .join("demo-1.1.0")
        .join(unpm_engine::first_run::FIRST_RUN_MANIFEST_FILE);
    fs::write(&bpath, &bad_bundle)?;
    m["files"][unpm_engine::first_run::FIRST_RUN_MANIFEST_FILE] = json!(hash(&bad_bundle));
    fs::write(&mpath, serde_json::to_vec(&m)?)?;
    inspect_spec(&v2_spec, &root, "1.1.0", false)?;
    assert!(load_first_run_info(&root).is_err());
    Ok(())
}

#[test]
fn a_version_that_is_still_in_place_can_be_used_again() -> Result<()> {
    let demo = LinuxSpec {
        id: "demo".into(),
        directory: "Demo".into(),
        files: vec!["demo".into()],
        executables: vec!["demo".into()],
        launch: "demo".into(),
    };
    for spec in [demo, LinuxSpec::agent_link()] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("App");
        fs::create_dir(&root)?;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
        let archive = |v: &str, body: &[u8]| -> Result<(PathBuf, String)> {
            let (gz, digest) = build_test_tar_gz(&spec, v, body)?;
            let dir = tempfile::tempdir_in(tmp.path())?.keep();
            let path = dir.join(spec.archive_filename(v)?);
            create(&path, &gz, 0o600)?;
            Ok((path, digest))
        };
        let (new, new_sha) = archive("1.0.3", b"new")?;
        let (old, old_sha) = archive("1.0.2", b"old")?;
        // Update, return to the earlier version, and update again.
        for (v, path, sha) in [("1.0.3", &new, &new_sha), ("1.0.2", &old, &old_sha), ("1.0.3", &new, &new_sha)] {
            stage_spec(&spec, &root, v, path, sha, None)?;
            activate_spec(&spec, &root, v)?;
            assert_eq!(current_for(&spec, &root)?, v);
        }
        // The same version number with other contents is refused.
        let (other, other_sha) = archive("1.0.3", b"other")?;
        assert!(stage_spec(&spec, &root, "1.0.3", &other, &other_sha, None).is_err());
        inspect_spec(&spec, &root, "1.0.3", true)?;
    }
    Ok(())
}

#[test]
fn folders_are_unpacked_checked_and_kept_apart() -> Result<()> {
    let spec = LinuxSpec {
        id: "demo".into(),
        directory: "Demo".into(),
        files: vec!["demo".into(), "libstdc++.so.6".into(), "models/ja/voice.onnx".into()],
        executables: vec!["demo".into()],
        launch: "demo".into(),
    };
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("Demo");
    for v in ["1.0.0", "1.1.0"] {
        let (gz, digest) = build_test_tar_gz(&spec, v, v.as_bytes())?;
        let path = tmp.path().join(spec.archive_filename(v)?);
        create(&path, &gz, 0o600)?;
        stage_spec(&spec, &root, v, &path, &digest, None)?;
        activate_spec(&spec, &root, v)?;
    }
    inspect_spec(&spec, &root, "1.0.0", true)?;
    let models = root.join("demo-1.1.0/models");
    assert_eq!(models.metadata()?.mode() & 0o777, 0o700);
    assert_eq!(inspect_any(&root, true)?.0.files.len(), 3);
    // Nothing unlisted, linked, or missing passes, however deep it is.
    let extra = models.join("ja/extra");
    fs::write(&extra, b"x")?;
    assert!(inspect_spec(&spec, &root, "1.1.0", false).is_err());
    fs::remove_file(&extra)?;
    fs::create_dir(models.join("empty"))?;
    assert!(inspect_spec(&spec, &root, "1.1.0", false).is_err());
    fs::remove_dir(models.join("empty"))?;
    inspect_spec(&spec, &root, "1.1.0", false)?;
    fs::rename(&models, tmp.path().join("moved"))?;
    symlink(tmp.path().join("moved"), &models)?;
    assert!(inspect_spec(&spec, &root, "1.1.0", false).is_err());
    Ok(())
}
