//! The apps page: what is installed, what has arrived, and updating it in one go.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// What the side panel describes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pick {
    App(u32),
    /// Position in the catalog.
    New(usize),
    Found(usize),
}

/// An app folder under `Apps` that the library does not know yet.
#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    pub path: PathBuf,
    pub id: String,
    pub version: String,
    /// False when the catalog does not list the product, so UNPM cannot verify it.
    pub listed: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Step {
    Queued,
    /// The app is open. The update starts after it closes.
    Waiting,
    Downloading(u64, u64),
    Applying,
    Done,
    /// Stopped by the user before anything changed.
    Left,
    Failed(String),
}

pub struct Job {
    pub row: u32,
    pub product: String,
    pub name: String,
    pub from: semver::Version,
    pub to: semver::Version,
    pub step: Step,
}

pub struct Batch {
    pub jobs: Vec<Job>,
    pub cancel: Arc<AtomicBool>,
    pub running: bool,
}
impl Batch {
    pub fn count(&self, f: impl Fn(&Step) -> bool) -> usize {
        self.jobs.iter().filter(|j| f(&j.step)).count()
    }
    /// Files are being fetched or replaced, so the window must stay.
    pub fn busy(&self) -> bool {
        self.running && self.count(|s| matches!(s, Step::Downloading(..) | Step::Applying)) > 0
    }
    pub fn only_waiting(&self) -> bool {
        self.running && !self.busy() && self.count(|s| *s == Step::Waiting) > 0
    }
}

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
                .open(root.join(n))
                .is_err_and(|e| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
        })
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
            if meta.symlink_metadata().ok()?.len() >= 65536 {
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

/// Update what is free first, then wait for the apps that are open.
fn work(base: &Path, src: &Source, tasks: Vec<(usize, Install, Offer)>, cancel: &AtomicBool, tell: &dyn Fn(usize, Step)) {
    let mut left = tasks;
    while !left.is_empty() {
        if cancel.load(Ordering::Relaxed) {
            left.iter().for_each(|(i, ..)| tell(*i, Step::Left));
            return;
        }
        let free = left.iter().position(|(_, r, _)| !r.manifest.as_ref().is_some_and(|m| in_use(&r.path, m)));
        let Some(at) = free else {
            left.iter().for_each(|(i, ..)| tell(*i, Step::Waiting));
            std::thread::sleep(Duration::from_millis(600));
            continue;
        };
        let (i, r, offer) = left.remove(at);
        tell(i, Step::Downloading(0, 0));
        let result = update_one(base, src, &r, &offer, None, cancel, &mut |p| {
            tell(i, match p {
                portable::TransferProgress::Downloading { done, total } => Step::Downloading(done, total),
                _ => Step::Applying,
            })
        });
        tell(i, match result {
            Ok(_) => Step::Done,
            Err(e) if e.is::<portable::DownloadCancelled>() => Step::Left,
            // Opened again while the package was being fetched: nothing has changed, so wait for it.
            Err(_) if r.manifest.as_ref().is_some_and(|m| in_use(&r.path, m)) && validate(&r).is_ok() => {
                left.push((i, r, offer));
                Step::Waiting
            }
            Err(e) => Step::Failed(format!("{e:#}")),
        });
    }
}

/// One line that answers "how are my apps?", and one that says what follows from it.
#[derive(PartialEq, Debug)]
pub struct Heading {
    pub title: String,
    pub sub: String,
}

impl App {
    /// A step the user did not already choose through the channel needs a second look.
    pub fn needs_ack(&self) -> bool {
        self.row().zip(self.candidate()).is_some_and(|(r, o)| {
            o.version < r.version || (o.prerelease && r.channel != Channel::Preview)
        })
    }
    pub fn on_new(&self) -> bool {
        self.page == Page::Home && matches!(self.pick, Pick::New(_))
    }
    pub fn batch_running(&self) -> bool {
        self.batch.as_ref().is_some_and(|b| b.running)
    }
    /// Placements with something newer, in shelf order.
    pub fn arrived(&self) -> Vec<&Install> {
        self.rows.iter().filter(|r| r.update).collect()
    }
    pub fn offer_for(&self, r: &Install) -> Option<&Offer> {
        let offers = self.offers_for_product(&r.product);
        offers.get(channels::candidate(offers, Some(&r.version), r.channel)?)
    }
    /// The product name, with the folder name when one product is installed twice.
    pub fn app_name(&self, r: &Install) -> String {
        let title = self.shelf.title(&r.product).to_owned();
        if self.rows.iter().filter(|o| o.product == r.product).count() > 1 {
            format!("{title} ({})", r.name)
        } else {
            title
        }
    }
    /// Catalog entries that can be added here.
    pub fn not_installed(&self) -> Vec<usize> {
        (0..self.shelf.entries.len())
            .filter(|i| {
                let p = &self.shelf.entries[*i].product;
                p.id != manager::ID
                    && p.platform.windows.is_some()
                    && !self.rows.iter().any(|r| r.product == p.id)
                    && !self.found.iter().any(|f| f.listed && f.id == p.id)
            })
            .collect()
    }
    /// Everything on the shelf, left to right.
    pub fn shelf_items(&self) -> Vec<Pick> {
        let q = self.query.value().trim().to_lowercase();
        let hit = |id: &str| format!("{id} {}", self.shelf.title(id)).to_lowercase().contains(&q);
        let hits = self.hits();
        let apps = self.rows.iter().map(|r| r.id).filter(|id| hits.contains(id)).map(Pick::App);
        let found = (0..self.found.len()).filter(|i| hit(&self.found[*i].id)).map(Pick::Found);
        let new = self.not_installed().into_iter().filter(|i| hit(&self.shelf.entries[*i].product.id));
        apps.chain(found).chain(new.map(Pick::New)).collect()
    }
    pub fn choose_pick(&mut self, pick: Pick) -> Result<()> {
        self.pick = pick;
        self.manual = None;
        self.photo = false;
        match pick {
            Pick::App(id) => self.select(id),
            Pick::New(i) => self.browse(i)?,
            Pick::Found(_) => {}
        }
        Ok(())
    }
    /// Keep the pick on something that still exists.
    pub fn sync_pick(&mut self) {
        // The bundled update page has a fixed target; nothing here may move it.
        if self.page != Page::Home {
            return;
        }
        if self.shelf_items().contains(&self.pick) {
            if let Pick::App(id) = self.pick {
                self.selected = Some(id);
            }
            return;
        }
        let first = self.arrived().first().map(|r| Pick::App(r.id));
        if let Some(pick) = first.or_else(|| self.shelf_items().first().copied()) {
            let _ = self.choose_pick(pick);
        }
    }
    /// Why an action has to wait for the batch, if it does.
    pub fn batch_blocks(&self, act: Act) -> bool {
        use Act::*;
        let Some(b) = self.batch.as_ref().filter(|b| b.running) else { return false };
        match act {
            Launch(id) => b.jobs.iter().any(|j| j.row == id && !matches!(j.step, Step::Done | Step::Failed(_))),
            Accept(_) | Install | Register | Adopt(_) | Forget(_) | SetChannel(_) | ManagerUpdate | Review(_)
            | UpdateAll | UpdateOne(_) | Confirm | SelfInstall | Reload => true,
            _ => false,
        }
    }
    /// Update `ids` to what has arrived, or one of them to a chosen version.
    pub fn start_batch(&mut self, ids: &[u32], chosen: Option<Offer>) -> Result<()> {
        ensure!(!self.busy && !self.batch_running(), crate::language::msg(crate::language::Msg::ViewWorkingWait));
        self.reload()?;
        let mut jobs = vec![];
        let mut tasks = vec![];
        for id in ids {
            let Some(r) = self.rows.iter().find(|r| r.id == *id && r.problem.is_none()) else { continue };
            let Some(offer) = chosen.clone().or_else(|| self.offer_for(r).cloned()) else { continue };
            let listing = self.shelf.entries.iter().find(|e| e.product.id == r.product);
            let supported = listing.map_or(Ok(()), |e| {
                unpm_engine::first_run::check_min_unpm(e.product.min_unpm().as_ref(), &manager::current())
            });
            let step = match supported {
                Ok(()) => {
                    tasks.push((jobs.len(), r.clone(), offer.clone()));
                    Step::Queued
                }
                Err(e) => Step::Failed(e.to_string()),
            };
            jobs.push(Job {
                row: r.id,
                product: r.product.clone(),
                name: self.app_name(r),
                from: r.version.clone(),
                to: offer.version.clone(),
                step,
            });
        }
        ensure!(!jobs.is_empty(), crate::language::msg(crate::language::Msg::ManagerNoVersionToSelect));
        let cancel = Arc::new(AtomicBool::new(false));
        let (base, src, proxy, stop) = (self.base.clone(), self.source.clone(), self.proxy.clone(), cancel.clone());
        self.batch_seq += 1;
        let seq = self.batch_seq;
        std::thread::Builder::new().name("unpm-batch".into()).spawn(move || {
            work(&base, &src, tasks, &stop, &|i, step| {
                let _ = proxy.send_event(Completion::Job(seq, i, step));
            });
            let _ = proxy.send_event(Completion::BatchEnd(seq));
        })?;
        self.batch = Some(Batch { jobs, cancel, running: true });
        Ok(())
    }
    pub fn end_batch(&mut self) {
        let Some(b) = &mut self.batch else { return };
        b.running = false;
        let results: Vec<_> = b
            .jobs
            .iter()
            .filter_map(|j| {
                use crate::language::{Msg, format};
                match &j.step {
                    Step::Done => Some(format(if j.to < j.from { Msg::PageLogReturned } else { Msg::HomeLogDone }, &[("name", &j.name), ("version", &j.to.to_string())])),
                    Step::Failed(e) => Some(format(Msg::HomeLogFailed, &[("name", &j.name), ("error", e)])),
                    _ => None,
                }
            })
            .collect();
        let done: Vec<u32> = b.jobs.iter().filter(|j| j.step == Step::Done).map(|j| j.row).collect();
        if b.jobs.iter().all(|j| j.step == Step::Left) {
            self.batch = None;
        }
        results.iter().for_each(|line| self.push_history(line));
        if let Err(e) = self.reload() {
            self.record_notice(format!("{e:#}"));
        }
        done.into_iter().for_each(|id| self.offer_first_run(id, true));
    }
    pub fn heading(&self) -> Heading {
        use crate::language::{Msg, format, msg};
        let count = |key, n: usize| {
            match key {
                Msg::HomeArrived if n == 1 => msg(Msg::HomeArrivedOne).to_owned(),
                Msg::HomeUpdated if n == 1 => msg(Msg::HomeUpdatedOne).to_owned(),
                Msg::HomeRemain if n == 1 => msg(Msg::HomeRemainOne).to_owned(),
                key => format(key, &[("count", &n.to_string())]),
            }
        };
        let say = |title: String, sub: String| Heading { title, sub };
        if let Some(b) = &self.batch {
            let done = b.count(|s| *s == Step::Done);
            if b.only_waiting() {
                let names: Vec<_> = b.jobs.iter().filter(|j| j.step == Step::Waiting).map(|j| j.name.as_str()).collect();
                return say(msg(Msg::HomeWaiting).into(), format(Msg::HomeWaitingSub, &[("name", &names.join(", "))]));
            }
            let back = b.jobs.iter().all(|j| j.to < j.from);
            if back && b.running {
                return say(msg(Msg::PageReturning).into(), msg(Msg::HomeUpdatingSub).into());
            }
            if back && done == b.jobs.len() {
                return say(msg(Msg::PageReturned).into(), msg(Msg::PageReturnedSub).into());
            }
            if b.running {
                return say(msg(Msg::HomeUpdating).into(), msg(Msg::HomeUpdatingSub).into());
            }
            let rest = b.jobs.len() - done;
            return match (done, rest) {
                (_, 0) => say(count(Msg::HomeUpdated, done), msg(Msg::HomeUpdatedSub).into()),
                (0, _) => say(count(Msg::HomeRemain, rest), msg(Msg::HomeRemainSub).into()),
                _ => say(count(Msg::HomeUpdated, done), format!("{} {}", count(Msg::HomeRemain, rest), msg(Msg::HomeRemainSub))),
            };
        }
        if self.rows.is_empty() {
            return if self.shelf.entries.is_empty() && self.shelf.loading {
                say(msg(Msg::HomeLooking).into(), msg(Msg::HomeLookingSub).into())
            } else if self.shelf.entries.is_empty() {
                say(msg(Msg::HomeOffline).into(), msg(Msg::HomeOfflineSub).into())
            } else {
                say(msg(Msg::HomeEmpty).into(), msg(Msg::HomeEmptySub).into())
            };
        }
        let arrived = self.arrived().len();
        if arrived > 0 {
            return say(count(Msg::HomeArrived, arrived), msg(Msg::HomeArrivedSub).into());
        }
        if let Some(r) = self.rows.iter().find(|r| r.problem.is_some()) {
            return say(format(Msg::HomeProblem, &[("name", &self.app_name(r))]), msg(Msg::HomeProblemSub).into());
        }
        let state = |s| self.rows.iter().filter(|r| self.feed_state_for(&r.product) == s).count();
        let failed = state(FeedState::Failed);
        if state(FeedState::Checking) + state(FeedState::Unverified) > 0 {
            return say(msg(Msg::HomeLooking).into(), msg(Msg::HomeLookingSub).into());
        }
        if failed > 0 {
            return say(msg(Msg::HomeOffline).into(), msg(Msg::HomeOfflineSub).into());
        }
        let ago = self.checked_at.map_or(0, |t: Instant| t.elapsed().as_secs() / 60);
        let when = if ago == 0 { msg(Msg::HomeJustNow).into() } else { format(Msg::HomeMinutesAgo, &[("count", &ago.to_string())]) };
        say(msg(Msg::HomeLatest).into(), format(Msg::HomeLatestSub, &[("count", &self.rows.len().to_string()), ("when", &when)]))
    }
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

    #[test]
    fn the_window_stays_only_while_files_move() {
        let job = |step| Job { row: 1, product: "a".into(), name: "A".into(), from: semver::Version::new(1, 0, 0), to: semver::Version::new(2, 0, 0), step };
        let mut b = Batch { jobs: vec![job(Step::Done), job(Step::Waiting)], cancel: Default::default(), running: true };
        assert!(b.only_waiting() && !b.busy());
        b.jobs[1].step = Step::Applying;
        assert!(b.busy() && !b.only_waiting());
        b.running = false;
        assert!(!b.busy());
    }
}
