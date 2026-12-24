//! Generalized GNU/Linux x86_64 deployment backend supporting both legacy
//! `un-agent-link` installations and arbitrary catalog Linux packages.
use super::*;
use crate::catalog_data::{LaunchMode, Product};
use std::process::{Command, Stdio};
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
    ensure!(
        digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()),
        crate::language::msg(crate::language::Msg::ManagerInvalidDigest)
    );
    if spec.is_legacy_agent_link() {
        return record(dir, v, digest);
    }
    let mut files = json!({});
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
        files[n] = json!(hash(&bounded(&p, MAX)?));
    }
    Ok(json!({
        "format": FORMAT_V1,
        "product": spec.id,
        "target": TARGET_LINUX,
        "version": v,
        "archive": digest,
        "files": files,
        "executables": spec.executables,
        "launch": spec.launch,
    }))
}

pub fn members_spec(
    spec: &LinuxSpec,
    bytes: &[u8],
    name: &str,
    mut consume: impl FnMut(&str, &[u8]) -> Result<()>,
) -> Result<()> {
    if spec.is_legacy_agent_link() {
        return members(bytes, name, consume);
    }
    let mut tar = tar::Archive::new(flate2::bufread::GzDecoder::new(bytes).take(MAX + 1));
    let mut left = MAX;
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

pub fn stage_spec(
    spec: &LinuxSpec,
    root: &Path,
    v: &str,
    path: &Path,
    digest: &str,
    compat: Option<bool>,
) -> Result<()> {
    if spec.is_legacy_agent_link() {
        return stage(root, v, path, digest, compat);
    }
    fs::create_dir_all(root)?;
    fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
    let name = spec.folder(v)?;
    let bytes = bounded(path, MAX)?;
    ensure!(
        hash(&bytes) == digest,
        crate::language::msg(crate::language::Msg::ManagerArchiveSha256Mismatch)
    );
    ensure!(
        path.file_name() == Some(format!("{name}-linux-x86_64.tar.gz").as_ref()),
        crate::language::msg(crate::language::Msg::ManagerWrongFilename)
    );
    let target_dir = root.join(&name);
    if exists(&target_dir)? {
        inspect_spec(spec, root, v, true)?;
        return Ok(());
    }
    let temp = tempfile::Builder::new()
        .prefix(".stage-")
        .tempdir_in(root)?;
    let dir = temp.path();
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    members_spec(spec, &bytes, &name, |n, data| {
        create(&dir.join(n), data, spec.file_mode(n))
    })?;
    create(&dir.join(ARCHIVE), &bytes, 0o600)?;
    let m = record_spec(spec, dir, v, digest)?;
    create(&dir.join(META), &serde_json::to_vec(&m)?, 0o600)?;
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
        let bytes = bounded(&dir.join(ARCHIVE), MAX)?;
        ensure!(
            m["archive"] == hash(&bytes),
            crate::language::msg(crate::language::Msg::ManagerStoredArchiveMismatch)
        );
        let mut files = json!({});
        members_spec(spec, &bytes, &name, |n, data| {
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
        m == record_spec(
            spec,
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
            n == MARK || n == META || n == ARCHIVE || spec.files.iter().any(|s| n == s.as_str()),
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
            inspect_spec(spec, root, v, false)? == *h,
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
    }
    fs::remove_file(journal)?;
    root_sync(root)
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
        ensure_ready_spec(spec, root, &old)?;
        inspect_spec(spec, root, &old, true)?
    };
    let bytes = serde_json::to_vec(&(&old, new, old_hash, inspect_spec(spec, root, new, true)?))?;
    let next = root.join(NEXT);
    ensure!(
        !exists(&next)?,
        crate::language::msg(crate::language::Msg::ManagerForeignStagingLink)
    );
    publish(root, MARK, &bytes)?;
    for v in [old.as_str(), new].into_iter().filter(|v| !v.is_empty()) {
        publish(&root.join(spec.folder(v)?), MARK, hash(&bytes).as_bytes())?;
    }
    symlink(spec.folder(new)?, &next)?;
    root_sync(root)?;
    ensure!(
        current_for(spec, root)? == old,
        crate::language::msg(crate::language::Msg::ManagerChangedCurrent)
    );
    fs::rename(next, root.join("current"))?;
    root_sync(root)?;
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
    backend.recover(&logical)?;
    assert!(!exists(&root.join(MARK))?);
    assert!(!exists(&root.join(NEXT))?);
    assert_eq!(current_for(&spec, &root)?, "1.1.0");
    Ok(())
}
