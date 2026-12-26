//! A durable per-placement journal, also discoverable from standalone UNPM.
use super::*;
use std::io::Write;

fn default_id() -> String {
    PRODUCT.into()
}
const PLAN: &str = "plan-v2.json";
/// A plan lists the files of two versions.
const MAX_PLAN: u64 = 2 * MAX_META + 65536;
const BACKUP: &str = ".unpm-backup-2.1.0";
type Files = BTreeMap<String, String>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    #[serde(default = "default_id")]
    product: String,
    root: PathBuf,
    before: Files,
    after: Files,
    keep_manager: bool,
}

fn home() -> Result<PathBuf> {
    let path = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA")?);
    ensure!(
        path.is_absolute(),
        crate::language::msg(crate::language::Msg::RecoveryInvalidRecoveryRecordLocation)
    );
    Ok(path.join("UNPackageManager/recovery-v2"))
}
fn checked(root: &Path) -> Result<PathBuf> {
    ensure!(
        root.is_absolute() && root.file_name().is_some(),
        crate::language::msg(crate::language::Msg::RecoveryInvalidAppFolder)
    );
    for p in root.ancestors() {
        ensure!(
            directory(p)?,
            crate::language::msg(crate::language::Msg::RecoveryAppFolderMissing)
        );
    }
    Ok(root.canonicalize()?)
}
fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn ticket(bytes: &[u8]) -> Result<PathBuf> {
    Ok(home()?.join(format!("{}.json", digest(bytes))))
}

fn read_plan(path: &Path) -> Result<(Vec<u8>, Plan)> {
    ensure!(
        regular(path)? && path.metadata()?.len() <= MAX_PLAN,
        crate::language::msg(crate::language::Msg::RecoveryCheckTheRecoveryRecord)
    );
    let data = fs::read(path)?;
    let p: Plan = serde_json::from_slice(&data)?;
    ensure!(!p.legacy() || p.product == PRODUCT, "invalid migration");
    let digests =
        |files: &Files| files.values().all(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    // Validate directly from the durable plan, so updates that add or remove files
    // or follow a catalog change always remain recoverable.
    for (files, legacy) in [(&p.before, p.legacy()), (&p.after, false)] {
        let known = if legacy {
            *files == crate::legacy::old_files()
        } else {
            files.contains_key(META)
                && files.contains_key(MANAGER)
                && members::check_names(files.keys().map(String::as_str), true).is_ok()
        };
        ensure!(
            known && digests(files),
            crate::language::msg(crate::language::Msg::RecoveryInvalidRecoveryFileList)
        );
    }
    ensure!(
        !p.keep_manager || (!p.legacy() && p.before[MANAGER] == p.after[MANAGER]),
        crate::language::msg(crate::language::Msg::RecoveryInvalidUnpmRecoveryData)
    );
    Ok((data, p))
}

fn durable(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = File::create_new(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}

#[allow(unexpected_cfgs)]
fn pause(point: &str) {
    #[cfg(feature = "rehearsal")]
    if std::env::var("UNPM_PAUSE_AT").as_deref() == Ok(point) {
        println!("PAUSED {point}");
        std::io::stdout().flush().expect("pause");
        loop {
            std::thread::park();
        }
    }
    let _ = point;
}

fn matches_file(base: &Path, name: &str, h: &str) -> Result<bool> {
    let Some(path) = member_file(base, name)? else {
        return Ok(false);
    };
    ensure!(
        hash(&path)? == h,
        crate::language::format(
            crate::language::Msg::PreservedFile,
            &[("path", &path.display().to_string())]
        )
    );
    Ok(true)
}
fn verify_set(dir: &Path, files: &Files) -> Result<()> {
    ensure!(
        directory(dir)?,
        crate::language::msg(crate::language::Msg::RecoveryRecoveryDestinationMissing)
    );
    for (n, h) in files {
        ensure!(
            matches_file(dir, n, h)?,
            crate::language::format(
                crate::language::Msg::MissingRecovery,
                &[("name", &n.to_string())]
            )
        );
    }
    Ok(())
}
fn inspect_dir(dir: &Path, files: &Files) -> Result<()> {
    ensure!(
        directory(dir)?,
        crate::language::msg(crate::language::Msg::RecoveryBackupFolderMissing)
    );
    let unknown = || crate::language::msg(crate::language::Msg::RecoveryUnknownBackupDataPreserved);
    for name in members::list(dir).with_context(unknown)? {
        if name.ends_with('/') {
            ensure!(
                files.keys().any(|n| n.starts_with(&name)) && directory(&at(dir, name.trim_end_matches('/')))?,
                unknown()
            );
            continue;
        }
        let h = files.get(&name).with_context(unknown)?;
        ensure!(
            matches_file(dir, &name, h)?,
            crate::language::msg(crate::language::Msg::RecoveryBackupFileMissing)
        );
    }
    Ok(())
}
fn metadata(files: &mut Files, dir: &Path) -> Result<()> {
    files.insert(META.into(), hash(&dir.join(META))?);
    Ok(())
}

impl Plan {
    fn legacy(&self) -> bool {
        !self.before.contains_key(META)
    }
    fn skip(&self, n: &str) -> bool {
        self.keep_manager && n == MANAGER
    }

    // Validate the whole move set before touching a possibly interrupted placement.
    fn rollback(&self, old: &Path, new: &Path) -> Result<()> {
        let mut undo = Vec::new();
        let mut restore = Vec::new();
        let all_names: std::collections::BTreeSet<&str> = self
            .before
            .keys()
            .chain(self.after.keys())
            .map(String::as_str)
            .collect();
        for name in all_names {
            let installed = member_file(&self.root, name)?.is_some();
            let backed = member_file(old, name)?.is_some();
            let staged = member_file(new, name)?.is_some();
            if self.skip(name) {
                ensure!(
                    !backed && !staged && matches_file(&self.root, name, &self.before[name])?,
                    crate::language::msg(crate::language::Msg::RecoveryUnpmHasChanged)
                );
                continue;
            }
            if backed {
                restore.push(name);
            }
            if self.before.contains_key(name) && !backed {
                ensure!(
                    matches_file(&self.root, name, &self.before[name])?,
                    crate::language::format(
                        crate::language::Msg::MissingOriginal,
                        &[("name", &name.to_string())]
                    )
                );
            } else if installed {
                if staged {
                    // F-03: newly added file was never moved out of staging, so this is a pre-existing
                    // foreign file colliding with the update. Preserve it while restoring `before`.
                    continue;
                }
                let h = self.after.get(name).context(crate::language::msg(
                    crate::language::Msg::RecoveryUnmanagedFilePreserved,
                ))?;
                ensure!(
                    matches_file(&self.root, name, h)?,
                    crate::language::format(
                        crate::language::Msg::DestinationExists,
                        &[("name", &name.to_string())]
                    )
                );
                undo.push(name);
            }
        }
        for name in undo {
            make_parents(new, name)?;
            move_new(&at(&self.root, name), &at(new, name))?;
        }
        // A new folder may stand where an old file belongs.
        prune(&self.root, self.after.keys(), &self.before);
        for (i, name) in restore.into_iter().enumerate() {
            make_parents(&self.root, name)?;
            move_new(&at(old, name), &at(&self.root, name))?;
            pause(&format!("restore:{}", i + 1));
        }
        verify_set(&self.root, &self.before)
    }
}

pub(crate) fn run(
    root: &Path,
    mut before: Files,
    next: &Manifest,
    stage: tempfile::TempDir,
    after: impl Fn(usize) -> Result<()>,
) -> Result<()> {
    let root = checked(root)?;
    let tx = root.join(PENDING);
    let new = stage.path().join("new");
    let mut after_files = next.files.clone();
    metadata(&mut after_files, &new)?;
    if before.contains_key(MANAGER) {
        metadata(&mut before, &root)?;
    }
    let plan = Plan {
        product: next.id.clone(),
        keep_manager: before.get(MANAGER) == after_files.get(MANAGER),
        before,
        after: after_files,
        root,
    };
    let root = &plan.root;
    verify_set(root, &plan.before)?;
    File::options()
        .write(true)
        .open(new.join(META))?
        .sync_all()?;
    if plan.keep_manager {
        fs::remove_file(new.join(MANAGER))?;
    }
    fs::create_dir(stage.path().join("old"))?;
    let bytes = serde_json::to_vec(&plan)?;
    durable(&stage.path().join(PLAN), &bytes)?;
    durable(&stage.path().join("ready"), digest(&bytes).as_bytes())?;
    let dir = home()?;
    fs::create_dir_all(&dir)?;
    ensure!(
        directory(&dir)?,
        crate::language::msg(crate::language::Msg::RecoveryInvalidRecoveryRecordLocation)
    );
    let path = ticket(&bytes)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    if regular(&path)? {
        ensure!(
            fs::read(&path)? == bytes,
            crate::language::msg(crate::language::Msg::RecoveryRecoveryRecordMismatch)
        );
    } else {
        move_new(tmp.path(), &path)?;
    }
    move_new(stage.path(), &tx)?;
    let _ = stage.keep();
    let result = (|| -> Result<()> {
        pause("prepared");
        let old = tx.join("old");
        let new = tx.join("new");
        for (i, n) in plan.before.keys().filter(|n| !plan.skip(n)).enumerate() {
            make_parents(&old, n)?;
            move_new(&at(root, n), &at(&old, n)).with_context(|| {
                crate::language::format(
                    crate::language::Msg::BackupFailed,
                    &[("name", &n.to_string())],
                )
            })?;
            pause(&format!("old:{}", i + 1));
        }
        inspect_dir(&old, &plan.before)?;
        // A new file may stand where an old folder was.
        prune(root, plan.before.keys(), &plan.after);
        after(0)?;
        for (i, n) in plan
            .after
            .keys()
            .map(String::as_str)
            .filter(|n| !plan.skip(n))
            .enumerate()
        {
            make_parents(root, n)?;
            move_new(&at(&new, n), &at(root, n))?;
            pause(&format!("new:{}", i + 1));
            after(i + 1)?;
        }
        verify_set(root, &plan.after)?;
        ensure!(
            plan.product != PRODUCT
                || plan.after.contains_key(WEB_DLL)
                || !regular(&root.join(WEB_DLL))?,
            crate::language::msg(crate::language::Msg::RecoveryUnmanagedDllDetected)
        );
        pause("installed");
        move_new(&tx.join("ready"), &tx.join("committed"))?;
        pause("committed");
        Ok(())
    })();
    if let Err(e) = finish(root) {
        bail!(crate::language::format(
            crate::language::Msg::RecoveryNeeded,
            &[("error", &format!("{:#}", e))]
        ));
    }
    if plan.legacy() {
        result.context(crate::language::msg(
            crate::language::Msg::RecoveryRestored210,
        ))
    } else {
        result
    }
}

pub(super) fn finish(root: &Path) -> Result<()> {
    let tx = root.join(PENDING);
    if !directory(&tx)? {
        return Ok(());
    }
    let (bytes, p) = read_plan(&tx.join(PLAN))?;
    ensure!(
        p.root == checked(root)?,
        crate::language::msg(crate::language::Msg::RecoveryRecoveryRecordPointsToADifferent)
    );
    let path = ticket(&bytes)?;
    ensure!(
        regular(&path)? && fs::read(&path)? == bytes,
        crate::language::msg(crate::language::Msg::RecoveryRecoveryRecordDoesNotMatchThis)
    );
    let old = tx.join("old");
    let new = tx.join("new");
    let backup = root.join(BACKUP);
    let committed = regular(&tx.join("committed"))?;
    ensure!(
        committed != regular(&tx.join("ready"))?,
        crate::language::msg(crate::language::Msg::RecoveryCommitStatusUnknown)
    );
    let marker = tx.join(if committed { "committed" } else { "ready" });
    ensure!(
        fs::read(&marker)? == digest(&bytes).as_bytes(),
        crate::language::msg(crate::language::Msg::RecoveryInvalidCommitRecord)
    );
    for item in fs::read_dir(&tx)? {
        ensure!(
            matches!(
                item?.file_name().to_str(),
                Some(PLAN | "new" | "old" | "committed" | "ready")
            ),
            crate::language::msg(crate::language::Msg::RecoveryUnrecognizedRecoveryDataPreserved)
        );
    }
    inspect_dir(&new, &p.after)?;
    if committed {
        verify_set(root, &p.after)?;
        prune(root, p.before.keys(), &p.after);
        ensure!(
            p.product != PRODUCT || p.after.contains_key(WEB_DLL) || !regular(&root.join(WEB_DLL))?,
            crate::language::msg(crate::language::Msg::RecoveryUnmanagedDllDetected)
        );
        if p.legacy() {
            if directory(&old)? {
                inspect_dir(&old, &p.before)?;
                verify_set(&old, &p.before)?;
                move_new(&old, &backup)?;
                pause("backup");
            }
            verify_set(&backup, &p.before)?;
        } else {
            inspect_dir(&old, &p.before)?;
        }
    } else {
        inspect_dir(&old, &p.before)?;
        p.rollback(&old, &new)?;
    }
    pause("verified");
    // Detaching a verified transaction closes the launch barrier. Never recurse
    // into untrusted entries during cleanup, even after a successful commit.
    let trash = tempfile::Builder::new()
        .prefix(".unpm-cleanup-")
        .tempdir_in(root)?
        .keep();
    let done = trash.join("done");
    move_new(&tx, &done)?;
    let _ = fs::remove_file(path);
    p.discard(&done, &bytes, if committed { "committed" } else { "ready" });
    let _ = fs::remove_dir(trash);
    Ok(())
}

impl Plan {
    /// Delete what a finished update left. A part that another app still runs stays, together
    /// with the plan that says what it is, for `sweep_stale_cleanup`.
    fn discard(&self, done: &Path, bytes: &[u8], marker: &str) {
        let mut kept = false;
        for (dir, files) in [("new", &self.after), ("old", &self.before)] {
            let dir = done.join(dir);
            if directory(&dir).unwrap_or(false) {
                for (name, expected) in files {
                    if matches_file(&dir, name, expected).unwrap_or(false) {
                        // UNPM itself is recognized by its name alone.
                        kept |= fs::remove_file(at(&dir, name)).is_err() && name != MANAGER;
                    }
                }
                prune(&dir, files.keys(), &Files::new());
                let _ = fs::remove_dir(dir);
            }
        }
        if kept {
            return;
        }
        for (n, expected) in [(PLAN, bytes), (marker, digest(bytes).as_bytes())] {
            let f = done.join(n);
            if fs::read(&f).is_ok_and(|v| v == expected) {
                let _ = fs::remove_file(f);
            }
        }
        let _ = fs::remove_dir(done);
    }
}

/// The plan kept beside parts that were still running, when everything there is as it says.
fn leftover(root: &Path, done: &Path, names: &[std::ffi::OsString]) -> Result<(Vec<u8>, Plan, &'static str)> {
    let (bytes, p) = read_plan(&done.join(PLAN))?;
    ensure!(p.root == checked(root)?, "moved");
    let marker = if names.iter().any(|n| n == "committed") { "committed" } else { "ready" };
    ensure!(names.iter().all(|n| n == PLAN || n == marker || n == "old" || n == "new"), "unknown entry");
    ensure!(regular(&done.join(marker))? && fs::read(done.join(marker))? == digest(&bytes).as_bytes(), "marker");
    for (dir, files) in [("new", &p.after), ("old", &p.before)] {
        if directory(&done.join(dir))? {
            inspect_dir(&done.join(dir), files)?;
        }
    }
    Ok((bytes, p, marker))
}

/// Non-recursively sweeps leftover `.unpm-cleanup-*` directories: a previously running
/// `un-packagemanager.exe` moved aside during a live self-swap, or parts that other apps
/// were running, which come with the plan that lists them.
/// Validates every directory component against reparse points and verifies the entire
/// tree contains only recognized leftovers before deleting anything.
pub(super) fn sweep_stale_cleanup(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with(".unpm-cleanup-") {
            continue;
        }
        if !directory(&path).unwrap_or(false) {
            continue;
        }
        let Ok(outer_items) = fs::read_dir(&path) else {
            continue;
        };
        let outer_names: Vec<_> = match outer_items.collect::<std::io::Result<Vec<_>>>() {
            Ok(v) => v.into_iter().map(|e| e.file_name()).collect(),
            Err(_) => continue,
        };
        if outer_names.is_empty() {
            let _ = fs::remove_dir(&path);
            continue;
        }
        if outer_names.len() != 1 || outer_names[0] != "done" {
            continue;
        }
        let done = path.join("done");
        if !directory(&done).unwrap_or(false) {
            continue;
        }
        let Ok(done_items) = fs::read_dir(&done) else {
            continue;
        };
        let done_names: Vec<_> = match done_items.collect::<std::io::Result<Vec<_>>>() {
            Ok(v) => v.into_iter().map(|e| e.file_name()).collect(),
            Err(_) => continue,
        };
        if done_names.iter().any(|n| n == PLAN) {
            if let Ok((bytes, plan, marker)) = leftover(root, &done, &done_names) {
                plan.discard(&done, &bytes, marker);
                let _ = fs::remove_dir(&path);
            }
            continue;
        }
        let mut valid = true;
        let mut manager_files = Vec::new();
        let mut sub_dirs = Vec::new();
        for dn in done_names {
            if dn != "old" && dn != "new" {
                valid = false;
                break;
            }
            let sub = done.join(&dn);
            if !directory(&sub).unwrap_or(false) {
                valid = false;
                break;
            }
            let Ok(sub_items) = fs::read_dir(&sub) else {
                valid = false;
                break;
            };
            let sub_names: Vec<_> = match sub_items.collect::<std::io::Result<Vec<_>>>() {
                Ok(v) => v.into_iter().map(|e| e.file_name()).collect(),
                Err(_) => {
                    valid = false;
                    break;
                }
            };
            match sub_names.as_slice() {
                [] => {}
                [only] if only == MANAGER => {
                    let exe = sub.join(MANAGER);
                    if !regular(&exe).unwrap_or(false) {
                        valid = false;
                        break;
                    }
                    manager_files.push(exe);
                }
                _ => {
                    valid = false;
                    break;
                }
            }
            sub_dirs.push(sub);
        }
        if !valid {
            continue;
        }
        for exe in manager_files {
            let _ = fs::remove_file(exe);
        }
        for sub in sub_dirs {
            let _ = fs::remove_dir(sub);
        }
        let _ = fs::remove_dir(&done);
        let _ = fs::remove_dir(&path);
    }
}

pub(super) fn has_stale_cleanup(root: &Path) -> bool {
    let Ok(entries) = fs::read_dir(root) else {
        return false;
    };
    entries.flatten().any(|e| {
        e.file_name()
            .to_str()
            .is_some_and(|n| n.starts_with(".unpm-cleanup-"))
    })
}

pub fn discover() -> Result<Vec<(PathBuf, Result<()>)>> {
    let dir = home()?;
    let mut results = Vec::new();
    if !directory(&dir)? {
        return Ok(results);
    }
    for item in fs::read_dir(dir)? {
        let file = item?.path();
        if file.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let mut target = file.clone();
        let result = (|| -> Result<()> {
            let (bytes, p) = read_plan(&file)?;
            ensure!(
                file == ticket(&bytes)?,
                crate::language::msg(crate::language::Msg::RecoveryRecoveryRecordHashMismatch)
            );
            target = p.root.clone();
            ensure!(
                checked(&p.root)? == p.root,
                crate::language::msg(crate::language::Msg::RecoveryAppFolderChanged)
            );
            let _guard = lock(&p.root)?;
            let tx = p.root.join(PENDING);
            if !directory(&tx)? {
                // Interrupted before publication or after detaching the journal.
                if verify_set(&p.root, &p.before).is_err() {
                    verify_set(&p.root, &p.after)?;
                }
                fs::remove_file(&file)?;
                return Ok(());
            }
            ensure!(
                regular(&tx.join(PLAN))? && fs::read(tx.join(PLAN))? == bytes,
                crate::language::msg(crate::language::Msg::RecoveryTheActiveUpdatePlanDiffers)
            );
            finish(&p.root)
        })();
        results.push((target, result));
    }
    Ok(results)
}
