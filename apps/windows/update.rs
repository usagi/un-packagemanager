//! Updating a placement on Windows, and what stands in its way.
use super::*;
use home::Found;
use std::sync::atomic::AtomicBool;

/// True while a program or library of this placement is loaded by some process.
pub fn in_use(root: &Path, m: &Manifest) -> bool {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    m.files
        .keys()
        .filter(|n| {
            let n = n.to_ascii_lowercase();
            (n.ends_with(".exe") || n.ends_with(".dll")) && n != "un-packagemanager.exe"
        })
        .any(|n| {
            std::fs::OpenOptions::new()
                .write(true)
                .open(portable::at(root, n))
                .is_err_and(|e| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
        })
}

/// An open program cannot be replaced, so its update has to wait.
pub fn blocks_update(r: &Install) -> bool {
    r.manifest.as_ref().is_some_and(|m| in_use(&r.path, m))
}
pub fn was_cancelled(e: &anyhow::Error) -> bool {
    e.is::<portable::DownloadCancelled>()
}

/// App folders beside the registered ones. Nothing is changed or registered here.
pub fn discover(apps: &Path, known: &[&Path]) -> Vec<Found> {
    let Ok(dirs) = std::fs::read_dir(apps) else { return vec![] };
    let mut found: Vec<Found> = dirs
        .flatten()
        .take(200)
        .filter_map(|d| {
            let path = d.path().canonicalize().ok()?;
            if known.contains(&path.as_path()) {
                return None;
            }
            #[derive(serde::Deserialize)]
            struct Head {
                id: String,
                version: semver::Version,
            }
            let meta = path.join(portable::META);
            if meta.symlink_metadata().ok()?.len() >= unpm_build::members::MAX_META {
                return None;
            }
            let head: Head = serde_json::from_slice(&std::fs::read(meta).ok()?).ok()?;
            let listed = inspect(&path).is_ok();
            Some(Found { path, id: head.id, version: head.version.to_string(), listed })
        })
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

/// Replace one placement with `offer`. Shared by the review page and the batch.
/// Returns whether the app was closed and started again.
pub fn update_one(
    base: &Path,
    src: &Source,
    r: &Install,
    offer: &Offer,
    origin: Option<Arc<origin::Origin>>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(portable::TransferProgress),
) -> Result<bool> {
    use crate::language::{Msg, format, msg};
    // R3-03: hold external placement lock for the entire update operation.
    let _ext_lock = portable::placement_lock(base, r.id)?;
    let expected = validate(r)?;
    verify_offer(src, offer)?;
    ensure!(channels::load(&r.path)? == r.channel, msg(Msg::ManagerChannelChangedRefreshAndTryAgain));
    let mut closed = false;
    let result = portable::apply_with_shutdown_progress(&r.path, &expected, src, offer, Some(cancel), on_progress, || {
        ensure!(
            channels::load(&r.path)? == r.channel
                && Index::load(base)?.entries.iter().any(|e| e.id == r.id
                    && e.product == r.product
                    && e.path == r.path
                    && e.version == r.version
                    && e.digest == r.digest),
            msg(Msg::ManagerChannelOrRegistrationChangedDuringReview)
        );
        if let Some(p) = origin {
            closed = p.close()?
        }
        Ok(())
    });
    if let Err(e) = result {
        if closed {
            return match portable::resume_previous(&r.path, &expected, || launch(&r.path)) {
                Ok(()) => Err(e.context(msg(Msg::ManagerRestartedThePreviousVersion))),
                Err(f) => Err(e.context(format(Msg::AutoRecoveryFailed, &[("error", &format!("{f:#}"))]))),
            };
        }
        return Err(e);
    }
    let new = Manifest::load(&r.path)?;
    ensure!(new.version == offer.version, msg(Msg::ManagerInstalledVersionMismatch));
    new.verify(&r.path)?;
    let registered = Index::change(base, |data| {
        let current = data
            .entries
            .iter_mut()
            .find(|e| e.path == r.path && e.product == r.product && e.version == r.version && e.digest == r.digest)
            .context(msg(Msg::ManagerUpdatedRegisterAgain))?;
        current.version = new.version.clone();
        current.digest = new.executable_digest()?.to_owned();
        Ok(())
    });
    if closed {
        launch(&r.path).context(msg(Msg::ManagerUpdatedButStartupFailed))?;
    }
    registered.context(msg(Msg::ManagerUpdatedButLibrarySyncFailed))?;
    Ok(closed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_program_counts_as_in_use() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("demo.exe");
        std::fs::write(&exe, b"x").unwrap();
        let m = Manifest {
            schema: 2,
            id: "demo".into(),
            repository: "usagi/demo".into(),
            target: "x".into(),
            version: semver::Version::new(1, 0, 0),
            manager: semver::Version::new(1, 0, 0),
            files: [("demo.exe".to_owned(), String::new()), ("gone.dll".to_owned(), String::new())].into(),
            min_unpm: None,
            executable: None,
            first_run: vec![],
        };
        assert!(!in_use(dir.path(), &m));
        use std::os::windows::fs::OpenOptionsExt;
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&exe).unwrap();
        assert!(in_use(dir.path(), &m));
        drop(held);
        assert!(!in_use(dir.path(), &m));
    }

    #[test]
    fn folders_beside_the_library_are_found_but_not_touched() {
        let apps = tempfile::tempdir().unwrap();
        for (name, text) in [("A", r#"{"id":"not-in-any-catalog","version":"1.2.3"}"#), ("B", "broken"), ("C", r#"{"id":"c","version":"2.0.0"}"#)] {
            std::fs::create_dir(apps.path().join(name)).unwrap();
            std::fs::write(apps.path().join(name).join(portable::META), text).unwrap();
        }
        std::fs::create_dir(apps.path().join("empty")).unwrap();
        let c = apps.path().join("C").canonicalize().unwrap();
        let found = discover(apps.path(), &[&c]);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].id.as_str(), found[0].version.as_str(), found[0].listed), ("not-in-any-catalog", "1.2.3", false));
        assert!(discover(&apps.path().join("none"), &[]).is_empty());
    }
}
