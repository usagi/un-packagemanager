//! Updating a placement on Windows, and what stands in its way.
use super::*;
use home::{Found, Hold, How, Parts, Step, Talk};
use std::sync::atomic::AtomicBool;

/// Programs and libraries of this placement that some process has loaded, so that they stop
/// the update to `offer`.
fn held(root: &Path, m: &Manifest, offer: Option<&Offer>) -> Vec<PathBuf> {
    loaded(root, m, |n| !offer.is_some_and(|o| o.may_keep(m, n) && portable::movable(&portable::at(root, n)).is_ok())).collect()
}
fn loaded(root: &Path, m: &Manifest, wanted: impl Fn(&str) -> bool) -> impl Iterator<Item = PathBuf> {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    m.files
        .keys()
        .filter(move |n| {
            let l = n.to_ascii_lowercase();
            (l.ends_with(".exe") || l.ends_with(".dll")) && l != "un-packagemanager.exe" && wanted(n)
        })
        .map(|n| portable::at(root, n))
        .filter(|p| {
            std::fs::OpenOptions::new().write(true).open(p).is_err_and(|e| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
        })
}
/// True while something keeps this placement from being updated to `offer`.
pub fn in_use(root: &Path, m: &Manifest, offer: Option<&Offer>) -> bool {
    !held(root, m, offer).is_empty()
}
/// What is left of an app that has ended itself.
fn parts(r: &Install, m: &Manifest, offer: &Offer) -> Parts {
    let files = held(&r.path, m, Some(offer));
    let by = users::of(&r.path, &files);
    let names: Vec<_> = files.iter().filter_map(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
    let what = offer.policy.shared.iter().filter(|s| names.contains(&s.file.rsplit('/').next().unwrap_or_default().to_owned())).find_map(|s| s.what.clone());
    let what = what.map(|t| if language::japanese() { t.ja } else { t.en });
    Parts { by, files: names, what }
}

/// An open program cannot be replaced, so its update has to wait.
pub fn blocks_update(r: &Install, offer: &Offer) -> bool {
    r.manifest.as_ref().is_some_and(|m| in_use(&r.path, m, Some(offer)))
}
pub fn was_cancelled(e: &anyhow::Error) -> bool {
    e.is::<portable::DownloadCancelled>()
}

/// What an update that has to wait is waiting for.
pub fn hold(r: &Install, offer: &Offer) -> Hold {
    if LaunchMode::for_product(&r.product) != LaunchMode::Application {
        return Hold::Ask; // it has its own way to stop, and is never asked
    }
    let Some(m) = &r.manifest else { return Hold::Stuck };
    let Ok(exe) = m.executable() else { return Hold::Stuck };
    let running = origin::Running::find(&r.path, &exe);
    if running.none() {
        Hold::Parts(parts(r, m, offer))
    } else if running.reachable() {
        Hold::Ask
    } else {
        Hold::Stuck
    }
}

/// The app is still open, and other updates should not wait for it.
#[derive(Debug)]
struct Stays(Step);
impl std::fmt::Display for Stays {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(language::msg(language::Msg::HomeWaiting))
    }
}
impl std::error::Error for Stays {}
/// The update failed after the app was closed, and the version before was opened again.
#[derive(Debug)]
struct Restarted;
impl std::fmt::Display for Restarted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(language::msg(language::Msg::ManagerRestartedThePreviousVersion))
    }
}
/// The step to go on waiting with, when nothing has changed yet.
pub fn stays(r: &Install, offer: &Offer, e: &anyhow::Error) -> Option<Step> {
    if let Some(Stays(step)) = e.downcast_ref() {
        return Some(step.clone());
    }
    // Only a new file lock can mean the app reopened during transfer.
    // A running app must not hide a download or package verification error.
    (could_be_reopened(e) && blocks_update(r, offer) && validate(r).is_ok()).then_some(Step::Waiting)
}

fn could_be_reopened(e: &anyhow::Error) -> bool {
    !e.is::<Restarted>() && !e.is::<home::Issue>()
        && matches!(e.downcast_ref::<std::io::Error>().and_then(std::io::Error::raw_os_error), Some(32 | 1224))
}

#[test]
fn waiting_requires_a_file_lock_error() {
    assert!(!could_be_reopened(&anyhow::anyhow!("package mismatch")));
    let failure = |code| anyhow::Error::new(std::io::Error::from_raw_os_error(code)).context("opening file");
    assert!(!could_be_reopened(&failure(5)));
    for code in [32, 1224] {
        assert!(could_be_reopened(&failure(code)));
        assert!(!could_be_reopened(&failure(code).context(Restarted)));
    }
}

/// Close the app at the user's word. The package is ready, so it stays here until the app ends.
fn close(r: &Install, m: &Manifest, offer: &Offer, talk: &Talk<'_>, cancel: &AtomicBool) -> Result<()> {
    let exe = m.executable()?;
    let gone = || !in_use(&r.path, m, Some(offer));
    'ask: while !gone() {
        (talk.tell)(Step::Closing);
        let running = origin::Running::find(&r.path, &exe);
        let mut step = if running.none() {
            Step::Parts(parts(r, m, offer))
        } else {
            match running.close(&gone)? {
                origin::Reply::Closed => break,
                origin::Reply::Declined | origin::Reply::Silent { window: true } => Step::Asking,
                origin::Reply::Silent { window: false } => Step::Still(true),
                origin::Reply::Unreachable => Step::Still(false),
            }
        };
        loop {
            step = match hold(r, offer) {
                Hold::Parts(p) => Step::Parts(p),
                Hold::Ask if matches!(step, Step::Parts(_)) => Step::Waiting,
                Hold::Stuck if matches!(step, Step::Parts(_)) => Step::Still(false),
                _ => step,
            };
            (talk.tell)(step.clone());
            std::thread::sleep(std::time::Duration::from_millis(200));
            if gone() {
                break 'ask;
            }
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(portable::DownloadCancelled.into());
            }
            if (talk.again)() {
                continue 'ask;
            }
            if (talk.leave)() {
                return Err(Stays(step).into());
            }
        }
    }
    (talk.tell)(Step::Applying);
    Ok(())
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

pub struct Updated {
    /// The app was closed and started again.
    pub closed: bool,
    /// Other apps that go on with the part they had, until they are opened again.
    pub later: Vec<String>,
}
/// Replace one placement with `offer`. Shared by the review page and the batch.
pub fn update_one(
    base: &Path,
    src: &Source,
    r: &Install,
    offer: &Offer,
    origin: Option<Arc<origin::Origin>>,
    how: How<'_>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(portable::TransferProgress),
) -> Result<Updated> {
    use crate::language::{Msg, format, msg};
    // R3-03: hold external placement lock for the entire update operation.
    let _ext_lock = portable::placement_lock(base, r.id)?;
    let expected = validate(r)?;
    verify_offer(src, offer)?;
    ensure!(channels::load(&r.path)? == r.channel, msg(Msg::ManagerChannelChangedRefreshAndTryAgain));
    let mut closed = false;
    let mut later = vec![];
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
            closed = p.close(&|| !in_use(&r.path, &expected, Some(offer)))?
        } else if let How::Close(talk) = &how {
            close(r, &expected, offer, talk, cancel)?;
            closed = true
        }
        let kept: Vec<_> = loaded(&r.path, &expected, |n| offer.may_keep(&expected, n)).collect();
        later = users::of(&r.path, &kept);
        Ok(())
    });
    // It was closed at the user's word, by itself or a moment after being asked.
    let reopen = matches!(how, How::Reopen);
    if let Err(e) = result {
        if closed || reopen && !in_use(&r.path, &expected, Some(offer)) {
            return match portable::resume_previous(&r.path, &expected, || launch(&r.path)) {
                Ok(()) => Err(e.context(Restarted).context(home::Issue::Restored)),
                Err(f) => Err(e.context(format(Msg::AutoRecoveryFailed, &[("error", &format!("{f:#}"))])).context(home::Issue::Recovery)),
            };
        }
        if e.is::<Stays>() || was_cancelled(&e) || could_be_reopened(&e) {
            return Err(e);
        }
        let kind = if validate(r).and_then(|m| m.verify(&r.path)).is_ok() {
            home::Issue::Unchanged
        } else {
            home::Issue::Recovery
        };
        return Err(e.context(kind));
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
    if closed || reopen {
        launch(&r.path).map_err(|e| {
            if let Some(code @ (193 | 216)) = e.downcast_ref::<std::io::Error>().and_then(std::io::Error::raw_os_error) {
                anyhow::anyhow!("{} (Windows {code})", msg(Msg::InvalidAppImage))
            } else {
                e
            }
        }).context(home::Issue::Start)?;
    }
    registered.context(msg(Msg::ManagerUpdatedButLibrarySyncFailed)).context(home::Issue::Registration)?;
    Ok(Updated { closed, later })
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
        assert!(!in_use(dir.path(), &m, None));
        use std::os::windows::fs::OpenOptionsExt;
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&exe).unwrap();
        assert!(in_use(dir.path(), &m, None));
        drop(held);
        assert!(!in_use(dir.path(), &m, None));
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
