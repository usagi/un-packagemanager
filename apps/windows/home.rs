//! The apps page: what is installed, what has arrived, and updating it in one go.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Replaces one placement with a verified release. Returns the other apps that go on with the
/// part they had until they are opened again.
pub type Updater =
    Box<dyn Fn(&Install, &Offer, How<'_>, &AtomicBool, &mut dyn FnMut(portable::TransferProgress)) -> Result<Vec<String>> + Send>;
type Asks = std::sync::Mutex<std::collections::BTreeSet<usize>>;

/// What to do about the app itself.
#[cfg_attr(not(windows), allow(dead_code))]
pub enum How<'a> {
    /// It is not running.
    Plain,
    /// Ask it to close, and open it again afterwards.
    Close(&'a Talk<'a>),
    /// It has ended since it was asked. Open it again afterwards.
    Reopen,
}
/// The line to the page while an app is being closed.
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Talk<'a> {
    pub tell: &'a dyn Fn(Step),
    /// The user wants it asked once more.
    pub again: &'a dyn Fn() -> bool,
    /// Another update can go on in the meantime.
    pub leave: &'a dyn Fn() -> bool,
}
/// Why an update waits.
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Hold {
    /// The app is open and can be asked to close.
    Ask,
    /// The app is open, and only the user can end it.
    Stuck,
    /// The app has ended, but something that belongs to it has not.
    Parts(Parts),
}
/// Programs of an app that run without it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Parts {
    /// The other apps that use them. Empty when that cannot be told.
    pub by: Vec<String>,
    pub files: Vec<String>,
    pub what: Option<String>,
}
pub fn list(names: &[String]) -> String {
    names.join(if language::japanese() { "、" } else { ", " })
}
/// Says who goes on with the part of the version before.
pub fn with_later(text: &str, later: &[String]) -> String {
    use crate::language::{Msg, format};
    if later.is_empty() {
        return text.to_owned();
    }
    format!("{text} {}", format(Msg::CloseLater, &[("by", &list(later))]))
}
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
    /// The app was asked to close.
    Closing,
    /// The app may be asking about unsaved work.
    Asking,
    /// The app is open without a window. True when it could be asked again.
    Still(bool),
    /// Only a helper of the app is running.
    Parts(Parts),
    Downloading(u64, u64),
    Applying,
    /// With the other apps that still run a part of the version before.
    Done(Vec<String>),
    /// Stopped by the user before anything changed.
    Left,
    Failed(Failure),
}

/// A verified installation and a successful process launch are separate outcomes.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Issue {
    Unchanged, Restored, Recovery, Start, Registration, Unknown,
}

impl Issue {
    pub fn installed(self) -> bool {
        matches!(self, Self::Start | Self::Registration)
    }
    pub fn title(self) -> &'static str {
        use crate::language::{Msg, msg};
        msg(match self {
            Self::Unchanged => Msg::HomeStepFailed,
            Self::Restored => Msg::UpdateRestored,
            Self::Recovery => Msg::UpdateRecovery,
            Self::Start => Msg::UpdateLaunchError,
            Self::Registration => Msg::UpdateSyncError,
            Self::Unknown => Msg::UpdateCheck,
        })
    }
    pub fn note(self) -> &'static str {
        use crate::language::{Msg, msg};
        msg(match self {
            Self::Unchanged | Self::Restored => Msg::UpdateKept,
            Self::Recovery => Msg::UpdateRecoveryNote,
            Self::Start => Msg::UpdateLaunchNote,
            Self::Registration => Msg::UpdateSyncNote,
            Self::Unknown => Msg::UpdateCheckNote,
        })
    }
}
impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.title())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub kind: Issue,
    pub detail: String,
}
impl Failure {
    pub fn from_error(e: &anyhow::Error) -> Self {
        let kind = e.downcast_ref::<Issue>().copied().unwrap_or(Issue::Unknown);
        let detail = if e.is::<Issue>() {
            e.chain().skip(1).map(ToString::to_string).collect::<Vec<_>>().join(": ")
        } else {
            format!("{e:#}")
        };
        Self { kind, detail }
    }
}

#[test]
fn launch_failure_keeps_the_install_outcome() {
    let e = anyhow::anyhow!("launch denied").context(Issue::Start);
    let failure = Failure::from_error(&e);
    assert_eq!(failure.kind, Issue::Start);
    assert_eq!(failure.detail, "launch denied");
    assert!(failure.kind.installed());
    assert!(!Step::Failed(failure).done());
    for kind in [Issue::Recovery, Issue::Unchanged, Issue::Restored, Issue::Unknown] {
        assert!(!kind.installed());
    }
}

impl Step {
    pub fn done(&self) -> bool {
        matches!(self, Self::Done(_))
    }
    /// Nothing moves until an app has been closed.
    pub fn waits(&self) -> bool {
        matches!(self, Self::Waiting | Self::Asking | Self::Still(_) | Self::Parts(_))
    }
}

/// Bound to the placement and the exact version that was requested.
pub struct Transition {
    pub row: u32,
    pub from: semver::Version,
    pub to: semver::Version,
    pub reopened: bool,
}

pub struct Job {
    pub row: u32,
    pub product: String,
    pub name: String,
    pub from: semver::Version,
    pub to: semver::Version,
    pub step: Step,
}

impl Job {
    /// An app with a window, as opposed to a service with its own way to stop.
    pub fn app(&self) -> bool {
        LaunchMode::for_product(&self.product) == LaunchMode::Application
    }
}

pub struct Batch {
    pub jobs: Vec<Job>,
    pub cancel: Arc<AtomicBool>,
    asks: Arc<Asks>,
    pub running: bool,
}
impl Batch {
    #[cfg(windows)]
    pub fn finished(job: Job) -> Self {
        Self { jobs: vec![job], cancel: Default::default(), asks: Default::default(), running: false }
    }
    pub fn count(&self, f: impl Fn(&Step) -> bool) -> usize {
        self.jobs.iter().filter(|j| f(&j.step)).count()
    }
    /// Files are being fetched or replaced, so the window must stay.
    pub fn busy(&self) -> bool {
        self.running && self.count(|s| matches!(s, Step::Closing | Step::Downloading(..) | Step::Applying)) > 0
    }
    pub fn only_waiting(&self) -> bool {
        self.running && !self.busy() && self.count(Step::waits) > 0
    }
    /// The waiting job the page is about: the chosen one, or the first that UNPM can help with.
    pub fn focus(&self, pick: Pick) -> Option<&Job> {
        let waits = || self.jobs.iter().filter(|j| self.running && j.step.waits());
        waits().find(|j| pick == Pick::App(j.row)).or_else(|| waits().find(|j| j.app())).or_else(|| waits().next())
    }
    /// Jobs that one press can close and update.
    pub fn closable(&self) -> impl Iterator<Item = &Job> {
        self.jobs.iter().filter(|j| self.running && j.step == Step::Waiting && j.app())
    }
    pub fn ask(&self, wanted: impl Fn(&Job) -> bool) {
        if let Ok(mut asks) = self.asks.lock() {
            asks.extend((0..self.jobs.len()).filter(|i| self.jobs[*i].step.waits() && wanted(&self.jobs[*i])));
        }
    }
}

struct Task {
    at: usize,
    row: Install,
    offer: Offer,
    /// The user let UNPM close it, so it is opened again after the update.
    asked: bool,
    step: Step,
}

/// Update what is free first, then wait for the apps that are open.
/// `asks` holds the jobs whose app the user wants closed now.
fn work(update: Updater, mut left: Vec<Task>, asks: &Asks, cancel: &AtomicBool, tell: &dyn Fn(usize, Step)) {
    let wanted = |at: usize| asks.lock().is_ok_and(|a| a.contains(&at));
    let take = |at: usize| asks.lock().is_ok_and(|mut a| a.remove(&at));
    while !left.is_empty() {
        if cancel.load(Ordering::Relaxed) {
            left.iter().for_each(|t| tell(t.at, Step::Left));
            return;
        }
        let free = left.iter().position(|t| !blocks_update(&t.row, &t.offer));
        let Some(i) = free.or_else(|| left.iter().position(|t| wanted(t.at))) else {
            for t in &left {
                tell(t.at, match hold(&t.row, &t.offer) {
                    Hold::Parts(p) => Step::Parts(p),
                    _ if t.step != Step::Waiting => t.step.clone(),
                    Hold::Stuck => Step::Still(false),
                    Hold::Ask => Step::Waiting,
                });
            }
            // A press should be answered at once; the rest may take its time.
            for _ in 0..6 {
                if cancel.load(Ordering::Relaxed) || left.iter().any(|t| wanted(t.at)) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            continue;
        };
        let mut t = left.remove(i);
        take(t.at);
        t.asked |= free.is_none();
        tell(t.at, Step::Downloading(0, 0));
        let talk = Talk {
            tell: &|step| tell(t.at, step),
            again: &|| take(t.at),
            leave: &|| left.iter().any(|o| wanted(o.at) || !blocks_update(&o.row, &o.offer)),
        };
        let how = match (free, t.asked) {
            (None, _) => How::Close(&talk),
            (_, true) => How::Reopen,
            _ => How::Plain,
        };
        let result = update(&t.row, &t.offer, how, cancel, &mut |p| {
            tell(t.at, match p {
                portable::TransferProgress::Downloading { done, total } => Step::Downloading(done, total),
                _ => Step::Applying,
            })
        });
        let step = match result {
            Ok(later) => Step::Done(later),
            Err(e) if was_cancelled(&e) => Step::Left,
            Err(e) => match stays(&t.row, &t.offer, &e) {
                Some(step) => {
                    tell(t.at, step.clone());
                    t.step = step;
                    left.push(t);
                    continue;
                }
                None => Step::Failed(Failure::from_error(&e)),
            },
        };
        tell(t.at, step);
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
        self.close_photo();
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
            Launch(id) if b.jobs.iter().any(|j| j.row == id && matches!(j.step, Step::Parts(_))) => false,
            Launch(id) => b.jobs.iter().any(|j| j.row == id && !matches!(j.step, Step::Done(_) | Step::Failed(_))),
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
                    tasks.push(Task { at: jobs.len(), row: r.clone(), offer: offer.clone(), asked: false, step: Step::Waiting });
                    Step::Queued
                }
                Err(e) => Step::Failed(Failure { kind: Issue::Unknown, detail: e.to_string() }),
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
        let asks = Arc::new(Asks::default());
        let (update, proxy, stop, wanted) = (self.updater(), self.proxy.clone(), cancel.clone(), asks.clone());
        self.batch_seq += 1;
        let seq = self.batch_seq;
        std::thread::Builder::new().name("unpm-batch".into()).spawn(move || {
            work(update, tasks, &wanted, &stop, &|i, step| {
                let _ = proxy.send_event(Completion::Job(seq, i, step));
            });
            let _ = proxy.send_event(Completion::BatchEnd(seq));
        })?;
        self.guide = false;
        self.batch = Some(Batch { jobs, cancel, asks, running: true });
        Ok(())
    }
    /// The app whose way out is being shown.
    pub fn guided(&self) -> Option<&Job> {
        let shown = self.page == Page::Home || self.bundled.is_some() && self.page == Page::Update && self.update_tab == UpdateTab::Overview;
        let b = self.batch.as_ref().filter(|b| shown && b.only_waiting())?;
        b.focus(self.pick).filter(|j| match j.step {
            Step::Still(_) => true,
            Step::Waiting => self.guide && j.app(),
            _ => false,
        })
    }
    /// A step of the batch arrived. Returns whether anything is different now.
    pub fn job_step(&mut self, i: usize, step: Step) -> bool {
        let Some(b) = &mut self.batch else { return false };
        let Some(j) = b.jobs.get_mut(i).filter(|j| j.step != step) else { return false };
        j.step = step;
        if j.step.waits() {
            self.guide_from = Instant::now();
        }
        // While everything waits, the page is about an app that needs the user.
        let row = b.only_waiting().then(|| b.focus(self.pick).map(|j| j.row)).flatten();
        if let Some(id) = row.filter(|id| self.pick != Pick::App(*id)) {
            let _ = self.choose_pick(Pick::App(id));
        }
        true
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
                    Step::Done(_) => Some(format(if j.to < j.from { Msg::PageLogReturned } else { Msg::HomeLogDone }, &[("name", &j.name), ("version", &j.to.to_string())])),
                    Step::Failed(e) => Some(format(Msg::UpdateLogIssue, &[("name", &j.name), ("result", &e.kind.title()), ("error", &e.detail)])),
                    _ => None,
                }
            })
            .collect();
        let done: Vec<u32> = b.jobs.iter().filter(|j| j.step.done()).map(|j| j.row).collect();
        // The window of one app has its own page for this.
        self.done = self.bundled.is_some() && done.len() == b.jobs.len();
        self.transition = self.done.then(|| {
            let j = &b.jobs[0];
            Transition { row: j.row, from: j.from.clone(), to: j.to.clone(), reopened: false }
        });
        let told = self.done && b.jobs.iter().all(|j| j.step == Step::Done(vec![]));
        if told || b.jobs.iter().all(|j| j.step == Step::Left) {
            self.batch = None;
        }
        results.iter().for_each(|line| self.push_history(line));
        if let Err(e) = self.reload() {
            self.record_notice(format!("{e:#}"));
        }
        self.confirm_reopen();
        done.into_iter().for_each(|id| self.offer_first_run(id, true));
    }
    pub fn confirm_reopen(&mut self) {
        #[cfg(windows)]
        if self.done && let Some(t) = self.transition.as_mut()
            && let Some(r) = self.rows.iter().find(|r| r.id == t.row && r.version == t.to && r.problem.is_none())
            && let Some(exe) = r.manifest.as_ref().and_then(|m| m.executable().ok())
        {
            t.reopened = origin::Running::find(&r.path, &exe).confirmed_running();
        }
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
            let done = b.count(Step::done);
            if let Some(j) = b.jobs.iter().find(|j| b.running && j.step == Step::Closing) {
                return say(format(Msg::CloseClosing, &[("name", &j.name)]), msg(Msg::CloseClosingSub).into());
            }
            if let Some(j) = b.focus(self.pick).filter(|j| b.only_waiting() && j.app()) {
                let name = [("name", j.name.as_str())];
                let n = b.closable().count();
                return match &j.step {
                    Step::Asking => say(format(Msg::CloseAsking, &name), format(Msg::CloseAskingSub, &name)),
                    Step::Still(_) => say(format(Msg::CloseStill, &name), msg(Msg::CloseStillSub).into()),
                    Step::Parts(p) if !p.by.is_empty() => {
                        let by = list(&p.by);
                        say(format(Msg::CloseUsed, &[("by", &by)]), format(Msg::CloseUsedSub, &[("name", &j.name), ("by", &by)]))
                    }
                    Step::Parts(_) => say(format(Msg::CloseParts, &name), msg(Msg::ClosePartsSub).into()),
                    _ if n > 1 => say(format(Msg::CloseOpenMany, &[("count", &n.to_string())]), msg(Msg::CloseOpenSub).into()),
                    _ => say(format(Msg::CloseOpen, &name), msg(Msg::CloseOpenSub).into()),
                };
            }
            if b.only_waiting() {
                let names: Vec<_> = b.jobs.iter().filter(|j| j.step.waits()).map(|j| j.name.as_str()).collect();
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
            let issues = b.count(|s| matches!(s, Step::Failed(_)));
            if issues > 0 {
                if let [Job { step: Step::Failed(f), .. }] = b.jobs.as_slice() {
                    return say(f.kind.title().into(), f.kind.note().into());
                }
                let installed = done + b.count(|s| matches!(s, Step::Failed(f) if f.kind.installed()));
                return say(msg(Msg::UpdateAttention).into(), format(Msg::UpdateSummary, &[
                    ("installed", &installed.to_string()), ("check", &issues.to_string()),
                ]));
            }
            let rest = b.jobs.len() - done;
            return match (done, rest) {
                (_, 0) => {
                    let mut later: Vec<_> = b.jobs.iter().filter_map(|j| if let Step::Done(l) = &j.step { Some(l.clone()) } else { None }).flatten().collect();
                    later.sort();
                    later.dedup();
                    let sub = if later.is_empty() { msg(Msg::HomeUpdatedSub).into() } else { format(Msg::CloseLater, &[("by", &list(&later))]) };
                    say(count(Msg::HomeUpdated, done), sub)
                }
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
    fn one_press_closes_apps_that_can_be_asked_and_no_others() {
        let job = |row, product: &str, step| Job { row, product: product.into(), name: "A".into(), from: semver::Version::new(1, 0, 0), to: semver::Version::new(2, 0, 0), step };
        let jobs = vec![
            job(1, "un-agent-link", Step::Waiting),
            job(2, "a", Step::Still(false)),
            job(3, "b", Step::Waiting),
            job(4, "c", Step::Waiting),
            job(5, "d", Step::Done(vec![])),
        ];
        let b = Batch { jobs, cancel: Default::default(), asks: Default::default(), running: true };
        assert_eq!(b.closable().map(|j| j.row).collect::<Vec<_>>(), [3, 4]);
        assert_eq!(b.focus(Pick::App(4)).unwrap().row, 4);
        assert_eq!(b.focus(Pick::App(5)).unwrap().row, 2, "a service is not the first choice");
        b.ask(|j| j.row >= 4);
        assert_eq!(b.asks.lock().unwrap().iter().copied().collect::<Vec<_>>(), [3], "only what waits is asked");
    }

    #[test]
    fn the_window_stays_only_while_files_move() {
        let job = |step| Job { row: 1, product: "a".into(), name: "A".into(), from: semver::Version::new(1, 0, 0), to: semver::Version::new(2, 0, 0), step };
        let mut b = Batch { jobs: vec![job(Step::Done(vec![])), job(Step::Waiting)], cancel: Default::default(), asks: Default::default(), running: true };
        assert!(b.only_waiting() && !b.busy());
        b.jobs[1].step = Step::Applying;
        assert!(b.busy() && !b.only_waiting());
        b.jobs[1].step = Step::Closing;
        assert!(b.busy(), "a request cannot be taken back");
        b.running = false;
        assert!(!b.busy());
    }
}
