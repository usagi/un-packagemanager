//! The apps page: what is installed, what has arrived, and updating it in one go.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Replaces one placement with a verified release.
pub type Updater =
    Box<dyn Fn(&Install, &Offer, &AtomicBool, &mut dyn FnMut(portable::TransferProgress)) -> Result<()> + Send>;
pub type Row = Install;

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

/// Update what is free first, then wait for the apps that are open.
fn work(update: Updater, tasks: Vec<(usize, Install, Offer)>, cancel: &AtomicBool, tell: &dyn Fn(usize, Step)) {
    let mut left = tasks;
    while !left.is_empty() {
        if cancel.load(Ordering::Relaxed) {
            left.iter().for_each(|(i, ..)| tell(*i, Step::Left));
            return;
        }
        let free = left.iter().position(|(_, r, _)| !blocks_update(r));
        let Some(at) = free else {
            left.iter().for_each(|(i, ..)| tell(*i, Step::Waiting));
            std::thread::sleep(Duration::from_millis(600));
            continue;
        };
        let (i, r, offer) = left.remove(at);
        tell(i, Step::Downloading(0, 0));
        let result = update(&r, &offer, cancel, &mut |p| {
            tell(i, match p {
                portable::TransferProgress::Downloading { done, total } => Step::Downloading(done, total),
                _ => Step::Applying,
            })
        });
        tell(i, match result {
            Ok(_) => Step::Done,
            Err(e) if was_cancelled(&e) => Step::Left,
            // Opened again while the package was being fetched: nothing has changed, so wait for it.
            Err(_) if blocks_update(&r) && validate(&r).is_ok() => {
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
                    && product_folder(p).is_some()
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
        let items = self.shelf_items();
        // A search that finds nothing leaves both the choice and the typed text alone.
        let kept = items.is_empty() && matches!(self.pick, Pick::App(id) if self.rows.iter().any(|r| r.id == id));
        if kept || items.contains(&self.pick) {
            if let Pick::App(id) = self.pick {
                self.selected = Some(id);
            }
            return;
        }
        let first = self.arrived().into_iter().map(|r| Pick::App(r.id)).find(|p| items.contains(p));
        if let Some(pick) = first.or_else(|| items.first().copied()) {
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
            | UpdateAll | UpdateOne(_) | Confirm | SelfInstall | WebLinks | Reload => true,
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
        let (update, proxy, stop) = (self.updater(), self.proxy.clone(), cancel.clone());
        self.batch_seq += 1;
        let seq = self.batch_seq;
        std::thread::Builder::new().name("unpm-batch".into()).spawn(move || {
            work(update, tasks, &stop, &|i, step| {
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
