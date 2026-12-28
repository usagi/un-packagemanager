// Everything the window knows and does on both systems. The including file supplies the
// parts that touch the operating system: placements, packages, processes and dialogs.
type ProductFeed = EngineProductFeed<Offer>;
const HISTORY_CAP: usize = 32;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Home,
    Log,
    Settings,
    Update,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum UpdateTab {
    /// The first page of the bundled window.
    Overview,
    Versions,
    ReleaseNotes,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Act {
    Language,
    Home,
    Log,
    Settings,
    Shelf(home::Pick),
    Gift(u32),
    MoreShelf,
    UpdateAll,
    UpdateOne(u32),
    StopBatch,
    CloseBatch,
    /// Close the apps an update waits for, all or one.
    CloseApps,
    CloseApp(u32),
    CloseGuide,
    OpenAgain(u32),
    Adopt(usize),
    Search,
    Clear,
    Launch(u32),
    Review(u32),
    Accept(u32),
    Ack,
    Back,
    Reload,
    SetChannel(Channel),
    Copy,
    Register,
    ChangeFolder,
    Forget(u32),
    PathPage(usize),
    Confirm,
    Cancel,
    OpenFolder(u32),
    OpenReleaseNotes,
    OpenVersionPicker,
    SelectVersion(usize),
    OpenUrlReleases,
    OpenUrlHomepage,
    OpenUrlDownload,
    CancelTransfer,
    TogglePostProcess(u8),
    ToggleRemoveOption(u8),
    FirstRunToggleConsent,
    FirstRunRun,
    FirstRunSkip,
    FirstRunDismiss,
    OpenFirstRunReview(u32),
    OpenDeferredUri,
    DismissDeferredUri,
    SelfInstall,
    WebLinks,
    Install,
    Photo(usize),
    PhotoStep(bool),
    ManagerUpdate,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ActionOrigin {
    Install,
    Update,
    FirstRun,
    Other,
}
#[cfg_attr(not(windows), allow(dead_code))]
enum Completion {
    Storage(std::sync::Arc<()>, storage::Scan),
    #[cfg(windows)]
    UpdateIssue(home::Job),
    Wake,
    OpenUri(unpm_engine::ipc::UnpmUri),
    SelfUpdated(semver::Version),
    Manager(u64, Result<Option<manager::Asset>, String>),
    Switched(Result<(), String>),
    Catalog(Result<Vec<Listing>, String>, bool),
    /// One picture for the choice with this number.
    Image(u64, usize, Result<media::Bitmap, String>),
    Large(u64, usize, media::Bitmap),
    Icon(String, String, media::Bitmap),
    Job(u64, usize, home::Step),
    BatchEnd(u64),
    Action(ActionOrigin, std::result::Result<(String, Option<u32>), String>),
    Progress(portable::TransferProgress),
    ProductFeed(String, u64, std::result::Result<Vec<Offer>, String>),
}
struct App {
    /// What only this system needs.
    os: Os,
    win: Option<Arc<Window>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    fonts: Option<[Fonts; 4]>,
    page: Page,
    base: PathBuf,
    pending: Option<Pending>,
    install_channel: Channel,
    manual: Option<usize>,
    source: Source,
    rows: Vec<Install>,
    selected: Option<u32>,
    feeds: std::collections::HashMap<String, ProductFeed>,
    shelf: media::Shelf,
    feed_id: String,
    runtime: Option<manager::Asset>,
    cached_runtime: Option<semver::Version>,
    manager_seq: u64,
    manager_fetching: bool,
    manager_error: Option<String>,
    art_seq: u64,
    product: usize,
    query: Field,
    /// The text caret as drawn: left, top and height.
    caret: Option<(f32, f32, f32)>,
    ime: unuit_ui::ImeAnchor,
    ack: bool,
    busy: bool,
    done: bool,
    transition: Option<home::Transition>,
    notice: String,
    history: std::collections::VecDeque<String>,
    bundled: Option<PathBuf>,
    update_tab: UpdateTab,
    notes_scroll: usize,
    picker_scroll: usize,
    picker_rows: usize,
    /// Where the full notes were opened from.
    notes_from: (Page, UpdateTab),
    progress: Option<portable::TransferProgress>,
    cancel_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// The picture that is shown large.
    photo: Option<usize>,
    /// Where the picture grows from, and since when.
    photo_from: Option<(Bounds, std::time::Instant)>,
    /// The page behind the picture while it grows, with its row length.
    photo_under: Option<(usize, Vec<u32>)>,
    /// The card around the picture. A click outside of it closes the picture.
    photo_at: Option<Bounds>,
    pressed_outside: bool,
    pick: home::Pick,
    /// The user chose something, so new arrivals no longer move the choice.
    picked: bool,
    found: Vec<home::Found>,
    batch: Option<home::Batch>,
    batch_seq: u64,
    /// The user wants to see how to close an app.
    guide: bool,
    guide_from: std::time::Instant,
    guide_next: std::time::Instant,
    guide_frame: Option<guide::Frame>,
    guide_still: Option<guide::Still>,
    checked_at: Option<std::time::Instant>,
    shelf_first: usize,
    backdrop: Option<Backdrop>,
    win_w: f32,
    win_h: f32,
    pos: (f32, f32),
    scale: f32,
    offset: (f32, f32),
    regions: Vec<(Act, Bounds)>,
    pressed: Option<Act>,
    focus: Option<Act>,
    mods: ModifiersState,
    proxy: winit::event_loop::EventLoopProxy<Completion>,
    skip_enter: bool,
    deferred_uris: unpm_engine::ipc::DeferredUriQueue,
    pending_open_uri: Option<unpm_engine::ipc::UnpmUri>,
    ipc_blocked: Arc<std::sync::atomic::AtomicBool>,
    entries: self_install::Entries,
    first_run_prompt: Option<FirstRunPrompt>,
}
/// The still part of a page: size, row length and whether the box is open.
type Backdrop = ((usize, usize, Option<bool>, bool), Vec<u32>);
struct FirstRunPrompt {
    placement_id: u32,
    root: PathBuf,
    manifest: Manifest,
    items: Vec<PreparedFirstRun>,
    idx: usize,
    consented: bool,
    scroll: std::cell::Cell<usize>,
    max_scroll: std::cell::Cell<usize>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    #[serde(default = "default_product")]
    product: String,
    #[serde(default)]
    id: u32,
    #[serde(rename = "root")]
    path: PathBuf,
    pinned: bool,
    version: semver::Version,
    digest: String,
}
#[derive(Clone)]
struct Install {
    entry: Entry,
    manifest: Option<Manifest>,
    channel: Channel,
    name: String,
    update: bool,
    /// The app was open when the library was last read.
    in_use: bool,
    problem: Option<String>,
    first_run_attention: std::result::Result<usize, String>,
}
impl std::ops::Deref for Install {
    type Target = Entry;
    fn deref(&self) -> &Entry {
        &self.entry
    }
}
#[cfg_attr(not(windows), allow(dead_code))]
enum Intent {
    New(Offer),
    Migrate(Offer),
    Register(Manifest),
    Forget(Entry),
}
struct Pending {
    path: PathBuf,
    intent: Intent,
    page: usize,
    post_spec: PostProcess,
    post_choice: PostProcessChoice,
    remove_opts: unpm_engine::uninstall::UninstallOptions,
    ledger_count: usize,
    storage: storage::Choice,
}
fn default_product() -> String {
    portable::PRODUCT.into()
}
/// What the system side finds before the window opens.
struct Setup {
    os: Os,
    base: PathBuf,
    source: Source,
    fonts: [Fonts; 4],
    /// The one app this window is about, when it was opened for one.
    bundled: Option<PathBuf>,
    selected: Option<u32>,
    notes: Vec<String>,
    initial_uri: Option<unpm_engine::ipc::UnpmUri>,
    ipc_blocked: Arc<std::sync::atomic::AtomicBool>,
}
impl App {
    fn with(proxy: winit::event_loop::EventLoopProxy<Completion>, setup: Setup) -> Self {
        let Setup { os, base, source, fonts, bundled, selected, notes, initial_uri, ipc_blocked } = setup;
        Self {
            os,
            win: None,
            surface: None,
            fonts: Some(fonts),
            page: if bundled.is_some() { Page::Update } else { Page::Home },
            base,
            pending: None,
            install_channel: Channel::Stable,
            manual: None,
            source,
            rows: vec![],
            selected,
            feeds: std::collections::HashMap::new(),
            product: 0,
            shelf: Default::default(),
            feed_id: String::new(),
            runtime: None,
            cached_runtime: manager::ready().unwrap_or_default(),
            manager_seq: 0,
            manager_fetching: false,
            manager_error: None,
            art_seq: 0,
            query: Field::new(unuit_ui::Editor::default(), 64), // steps to undo
            caret: None,
            ime: Default::default(),
            ack: false,
            busy: false,
            done: false,
            transition: None,
            notice: notes.join(" / "),
            history: notes.into_iter().filter(|s| !s.is_empty()).collect(),
            bundled,
            update_tab: UpdateTab::Overview,
            notes_scroll: 0,
            picker_scroll: 0,
            picker_rows: 1,
            notes_from: (Page::Home, UpdateTab::Overview),
            progress: None,
            cancel_flag: None,
            photo: None,
            photo_from: None,
            photo_under: None,
            photo_at: None,
            pressed_outside: false,
            pick: home::Pick::App(0),
            picked: false,
            found: vec![],
            batch: None,
            batch_seq: 0,
            guide: false,
            guide_from: std::time::Instant::now(),
            guide_next: std::time::Instant::now(),
            guide_frame: None,
            guide_still: None,
            checked_at: None,
            shelf_first: 0,
            backdrop: None,
            win_w: W,
            win_h: H,
            pos: (-1., -1.),
            scale: 1.,
            offset: (0., 0.),
            regions: vec![],
            pressed: None,
            focus: None,
            mods: ModifiersState::empty(),
            proxy,
            skip_enter: false,
            deferred_uris: unpm_engine::ipc::DeferredUriQueue::default(),
            pending_open_uri: initial_uri,
            ipc_blocked,
            entries: Default::default(),
            first_run_prompt: None,
        }
    }
    fn shrink_font_scratch(&mut self) {
        if let Some(fonts) = &mut self.fonts {
            for f in fonts.iter_mut() {
                f.shrink_scratch();
            }
        }
    }
    fn focus_uri_product(&mut self, uri: &unpm_engine::ipc::UnpmUri) {
        let id = uri.product_id();
        self.close_photo();
        if id == manager::ID {
            self.page = Page::Settings;
        } else if let Some(pos) = self.shelf.entries.iter().position(|e| e.product.id == id) {
            self.page = Page::Home;
            self.update_tab = UpdateTab::Overview;
            self.query.clear();
            self.picked = true;
            let row = self.rows.iter().find(|r| r.product == id).map(|r| r.id);
            let pick = row.map_or(home::Pick::New(pos), home::Pick::App);
            if let Err(e) = self.choose_pick(pick) {
                self.record_notice(format!("{e:#}"));
            }
        } else {
            self.record_notice(crate::language::format(
                crate::language::Msg::ManagerUriProductNotFound,
                &[("id", id)],
            ));
        }
    }
    fn offers_for_product(&self, id: &str) -> &[Offer] {
        self.feeds.get(id).map_or(&[], |f| f.offers.as_slice())
    }
    fn recompute_row_updates(&mut self, pid: &str) {
        let (state, offers) = match self.feeds.get(pid) {
            Some(f) => (f.state, f.offers.as_slice()),
            None => (FeedState::Unverified, &[][..]),
        };
        for r in &mut self.rows {
            if r.product == pid {
                r.update = state == FeedState::Ready
                    && r.problem.is_none()
                    && channels::candidate(offers, Some(&r.version), r.channel).is_some();
            }
        }
    }
    fn refresh(&mut self) -> Result<()> {
        let id = if self.on_new() {
            self.catalog_id().to_owned()
        } else {
            self.row()
                .map(|r| r.product.clone())
                .unwrap_or_else(|| portable::PRODUCT.to_owned())
        };
        self.feed_for(id)
    }
    fn refresh_all_library_feeds(&mut self, force: bool) -> Result<()> {
        let mut queue = Vec::new();
        let mut queued_ids = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for r in &self.rows {
            if r.problem.is_some() || !seen.insert(r.product.clone()) {
                continue;
            }
            if !force
                && matches!(
                    self.feed_state_for(&r.product),
                    FeedState::Ready | FeedState::Checking
                )
            {
                continue;
            }
            if self.feed_state_for(&r.product) == FeedState::Checking {
                continue;
            }
            let entry = self.feeds.entry(r.product.clone()).or_default();
            entry.seq += 1;
            entry.state = FeedState::Checking;
            entry.error = None;
            queue.push((r.product.clone(), entry.seq));
            queued_ids.push(r.product.clone());
            if self.row().is_some_and(|sel| sel.product == r.product) {
                self.manual = None;
                self.ack = false;
            }
        }
        for pid in queued_ids {
            self.recompute_row_updates(&pid);
        }
        if queue.is_empty() {
            return Ok(());
        }
        let workers = queue.len().min(4);
        let shared = Arc::new(std::sync::Mutex::new(queue));
        for _ in 0..workers {
            let shared = shared.clone();
            let src = self.source.clone();
            let proxy = self.proxy.clone();
            std::thread::Builder::new().spawn(move || {
                loop {
                    let next = shared.lock().ok().and_then(|mut q| q.pop());
                    let Some((pid, seq)) = next else { break };
                    let res = src.offers_for(&pid).map_err(|e| format!("{e:#}"));
                    let _ = proxy.send_event(Completion::ProductFeed(pid, seq, res));
                }
            })?;
        }
        Ok(())
    }
    fn feed_for(&mut self, id: String) -> Result<()> {
        if id.is_empty() {
            return Ok(());
        }
        self.feed_id = id.clone();
        let src = self.source.clone();
        let proxy = self.proxy.clone();
        if id == manager::ID {
            self.runtime = None;
            self.cached_runtime = manager::ready()?;
            self.manager_seq += 1;
            let seq = self.manager_seq;
            self.manager_fetching = true;
            self.manager_error = None;
            let offline = self.cached_runtime.is_some();
            std::thread::Builder::new().spawn(move || {
                let result = if offline { Ok(None) } else { manager::latest() };
                let _ = proxy.send_event(Completion::Manager(
                    seq,
                    result.map_err(|e| format!("{e:#}")),
                ));
            })?;
            return Ok(());
        }
        let entry = self.feeds.entry(id.clone()).or_default();
        entry.seq += 1;
        entry.state = FeedState::Checking;
        entry.error = None;
        let seq = entry.seq;
        self.manual = None;
        self.ack = false;
        self.recompute_row_updates(&id);
        std::thread::Builder::new().spawn(move || {
            let res = src.offers_for(&id).map_err(|e| format!("{e:#}"));
            let _ = proxy.send_event(Completion::ProductFeed(id, seq, res));
        })?;
        Ok(())
    }
    fn preview_only(&self, id: &str) -> bool {
        let offers = self.offers_for_product(id);
        self.feed_state_for(id) == FeedState::Ready
            && !offers.is_empty()
            && offers.iter().all(|o| o.prerelease)
    }
    fn install_offer(&self) -> Option<&Offer> {
        let id = self.catalog_id();
        let offers = self.offers_for_product(id);
        if self.feed_state_for(id) != FeedState::Ready {
            return None;
        }
        // Only new installs have a dedicated preview-only action. Never change
        // the default for other products or the channel of an existing copy.
        let channel = if self.on_new() && self.preview_only(id) {
            Channel::Preview
        } else {
            self.install_channel
        };
        offers.get(channels::candidate(offers, None, channel)?)
    }
    fn push_history(&mut self, msg: &str) {
        let trimmed = msg.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.history.back().is_some_and(|last| last == trimmed) {
            return;
        }
        if self.history.len() >= HISTORY_CAP {
            self.history.pop_front();
        }
        self.history.push_back(trimmed.to_owned());
    }
    fn record_notice(&mut self, msg: impl Into<String>) {
        let s = msg.into();
        self.push_history(&s);
        self.notice = s;
    }
    fn details_text(&self) -> String {
        let mut sections = Vec::new();
        if !self.notice.is_empty() {
            sections.push(self.notice.clone());
        }
        if !self.history.is_empty() {
            sections.push(format!(
                "── {} ──",
                crate::language::msg(crate::language::Msg::ViewRecentHistory)
            ));
            for item in self.history.iter().rev() {
                sections.push(format!("• {item}"));
            }
        }
        if sections.is_empty() {
            crate::language::msg(crate::language::Msg::ViewNoHistoryYet).into()
        } else {
            sections.join("\n")
        }
    }
    fn feed_state_for(&self, product_id: &str) -> FeedState {
        if product_id == manager::ID {
            if self.manager_fetching {
                FeedState::Checking
            } else if self.manager_error.is_some() {
                FeedState::Failed
            } else if self.manager_seq > 0 || self.cached_runtime.is_some() {
                FeedState::Ready
            } else {
                FeedState::Unverified
            }
        } else {
            self.feeds
                .get(product_id)
                .map_or(FeedState::Unverified, |f| f.state)
        }
    }
    fn status_for(&self, product_id: &str) -> &'static str {
        match self.feed_state_for(product_id) {
            FeedState::Unverified => crate::language::msg(crate::language::Msg::ManagerUnverified),
            FeedState::Checking => crate::language::msg(crate::language::Msg::ManagerChecking),
            FeedState::Failed => crate::language::msg(crate::language::Msg::ManagerFetchFailed),
            FeedState::Ready if self.offers_for_product(product_id).is_empty() => {
                crate::language::msg(crate::language::Msg::ManagerNoRelease)
            }
            FeedState::Ready => crate::language::msg(crate::language::Msg::ManagerNone),
        }
    }
    fn gate_state(&self, act: Act) -> GateState {
        use Act::*;
        if act == CancelTransfer {
            return if matches!(
                self.progress,
                Some(portable::TransferProgress::Downloading { .. })
            ) {
                GateState::Ready
            } else {
                GateState::Disabled(
                    crate::language::msg(crate::language::Msg::ViewApplyingProgress).into(),
                )
            };
        }
        if self.busy {
            return GateState::Running(
                crate::language::msg(crate::language::Msg::ViewWorkingWait).into(),
            );
        }
        if self.batch_blocks(act) {
            return GateState::Running(
                crate::language::msg(crate::language::Msg::HomeUpdating).into(),
            );
        }
        match act {
            Reload => {
                let any_checking =
                    self.shelf.loading || self.feeds.values().any(|f| f.state == FeedState::Checking);
                if any_checking {
                    GateState::Running(
                        crate::language::msg(crate::language::Msg::ManagerChecking).into(),
                    )
                } else {
                    GateState::Ready
                }
            }
            ManagerUpdate => {
                let has_offer = self.cached_runtime.is_some() || self.runtime.is_some();
                if self.manager_fetching {
                    GateState::Running(
                        crate::language::msg(crate::language::Msg::ManagerChecking).into(),
                    )
                } else if self.page == Page::Settings && has_offer {
                    GateState::Ready
                } else {
                    GateState::Disabled(
                        crate::language::msg(crate::language::Msg::ManagerNoNewerVersion).into(),
                    )
                }
            }
            Install => {
                if self.feed_state_for(self.catalog_id()) == FeedState::Checking {
                    GateState::Running(
                        crate::language::msg(crate::language::Msg::ManagerChecking).into(),
                    )
                } else if self.install_offer().is_some() {
                    GateState::Ready
                } else {
                    GateState::Disabled(self.status_for(self.catalog_id()).into())
                }
            }
            Accept(id) => {
                if self.page != Page::Update || self.selected != Some(id) {
                    GateState::Disabled(
                        crate::language::msg(crate::language::Msg::ManagerNoInstallation).into(),
                    )
                } else if self.candidate().is_none() {
                    let prod = self.row().map_or("", |r| r.product.as_str());
                    GateState::Disabled(self.status_for(prod).into())
                } else if self.needs_ack() && !self.ack {
                    GateState::Disabled(
                        crate::language::msg(crate::language::Msg::ViewConfirmToEnable).into(),
                    )
                } else {
                    GateState::Ready
                }
            }
            Launch(id) => match self.rows.iter().find(|r| r.id == id) {
                Some(r)
                    if r.problem.is_none()
                        && LaunchMode::for_product(&r.product) == LaunchMode::Application =>
                {
                    GateState::Ready
                }
                Some(r) if r.problem.is_some() => GateState::Disabled(
                    crate::language::msg(crate::language::Msg::ViewInstallationUnavailable)
                        .into(),
                ),
                Some(_) => GateState::Disabled(
                    crate::language::msg(crate::language::Msg::ViewServiceUseDedicatedSettings)
                        .into(),
                ),
                None => GateState::Disabled(
                    crate::language::msg(crate::language::Msg::ManagerNoInstallation).into(),
                ),
            },
            Review(id) | OpenFolder(id) => match self.rows.iter().find(|r| r.id == id) {
                Some(r) if r.problem.is_none() => GateState::Ready,
                Some(_) => GateState::Disabled(
                    crate::language::msg(crate::language::Msg::ViewInstallationUnavailable)
                        .into(),
                ),
                None => GateState::Disabled(
                    crate::language::msg(crate::language::Msg::ManagerNoInstallation).into(),
                ),
            },
            OpenReleaseNotes => {
                if self.candidate().is_some() {
                    GateState::Ready
                } else {
                    GateState::Disabled(
                        crate::language::msg(crate::language::Msg::ManagerNoOtherVersionAvailable)
                            .into(),
                    )
                }
            }
            OpenVersionPicker => {
                let prod = self.row().map_or("", |r| r.product.as_str());
                let offers = self.offers_for_product(prod);
                let has_other = self
                    .row()
                    .is_some_and(|r| offers.iter().any(|o| o.version != r.version));
                if self.feed_state_for(prod) == FeedState::Checking {
                    GateState::Running(
                        crate::language::msg(crate::language::Msg::ManagerChecking).into(),
                    )
                } else if has_other {
                    GateState::Ready
                } else {
                    GateState::Disabled(
                        crate::language::msg(crate::language::Msg::ManagerNoOtherVersionAvailable)
                            .into(),
                    )
                }
            }
            OpenUrlHomepage | OpenUrlDownload if self.link(act).is_none() => GateState::Disabled("".into()),
            _ => GateState::Ready,
        }
    }
    #[allow(dead_code)]
    fn command_catalog(&self) -> CommandCatalog<Act, ()> {
        let mut entries = vec![
            CommandEntry::new(Act::Reload, "reload", ()),
            CommandEntry::new(Act::ManagerUpdate, "manager-update", ()),
            CommandEntry::new(Act::Install, "install", ()),
            CommandEntry::new(Act::Back, "back", ()),
        ];
        if let Some(id) = self.selected {
            entries.push(CommandEntry::new(Act::Accept(id), "accept", ()));
            entries.push(CommandEntry::new(Act::Launch(id), "launch", ()));
            entries.push(CommandEntry::new(Act::Review(id), "review", ()));
        }
        let mut cat = CommandCatalog::new(entries).expect("unique command ids");
        cat.apply_gate(|id, _| self.gate_state(id));
        cat
    }
    fn hits(&self) -> Vec<u32> {
        let q = self.query.value().trim().to_lowercase();
        self.rows
            .iter()
            .filter(|r| {
                format!(
                    "{} {} {} {} {} {}",
                    display(&r.path),
                    r.product,
                    self.shelf.title(&r.product),
                    r.name,
                    r.version,
                    if r.pinned {
                        "お気に入り favorite"
                    } else {
                        ""
                    }
                )
                .to_lowercase()
                .contains(&q)
            })
            .map(|r| r.id)
            .collect()
    }
    fn sync(&mut self) {
        let ids = self.hits();
        if !self.selected.is_some_and(|id| ids.contains(&id)) {
            self.selected = ids.first().copied()
        }
    }
    fn row(&self) -> Option<&Install> {
        self.rows.iter().find(|r| Some(r.id) == self.selected)
    }
    fn candidate(&self) -> Option<&Offer> {
        let r = self.row()?;
        if r.problem.is_some() {
            return None;
        }
        let feed = self.feeds.get(&r.product)?;
        if feed.state != FeedState::Ready {
            return None;
        }
        let index = self
            .manual
            .or_else(|| channels::candidate(&feed.offers, Some(&r.version), r.channel))?;
        feed.offers.get(index).filter(|o| o.version != r.version)
    }
    fn target(&self) -> Option<Act> {
        self.regions.iter().rev().find_map(|(a, b)| {
            (self.pos.0 >= b.x
                && self.pos.0 < b.x + b.w
                && self.pos.1 >= b.y
                && self.pos.1 < b.y + b.h)
                .then_some(*a)
        })
    }
    fn select(&mut self, id: u32) {
        let Some(product) = self.rows.iter().find(|r| r.id == id).map(|r| r.product.clone()) else {
            return;
        };
        if !self.hits().contains(&id) {
            self.query.clear();
            self.record_notice(crate::language::msg(
                crate::language::Msg::ManagerSearchClearedToShowSelection,
            ));
        }
        self.selected = Some(id);
        self.feed_id = product.clone();
        if self.page == Page::Home
            && !self.busy
            && self.feed_state_for(&product) == FeedState::Unverified
        {
            let _ = self.feed_for(product);
        }
    }
    fn activate(&mut self, el: &ActiveEventLoop, a: Act) -> Result<()> {
        use Act::*;
        if a == CancelTransfer {
            if let Some(flag) = &self.cancel_flag {
                flag.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            return Ok(());
        }
        if self.busy || self.query.composing() {
            return Ok(());
        }
        if a == Language {
            return Ok(language::cycle()?);
        }
        match self.gate_state(a) {
            GateState::Ready => {}
            GateState::Disabled(reason) | GateState::Running(reason) => {
                self.record_notice(reason.into_owned());
                return Ok(());
            }
        }
        if a != Copy {
            self.notice.clear()
        }
        if a != Search {
            self.query.blur();
        }
        self.focus = None;
        if matches!(a, Launch(_) | Review(_) | Accept(_) | SetChannel(_) if !self.on_new())
        {
            let r = self.row().context(crate::language::msg(
                crate::language::Msg::ManagerNoInstallation,
            ))?;
            ensure!(
                self.still_registered(r)?,
                crate::language::msg(
                    crate::language::Msg::ManagerRegistrationChangedRefreshAndTryAgain
                )
            );
        }
        match a {
            Language => unreachable!(),
            Home if self.bundled.is_some() => {
                self.page = Page::Update;
                self.update_tab = UpdateTab::Overview;
                self.manual = None;
            }
            Home => {
                self.page = Page::Home;
                self.sync_pick();
            }
            Log => self.page = Page::Log,
            Settings => {
                self.page = Page::Settings;
                if self.feed_state_for(manager::ID) == FeedState::Unverified {
                    self.feed_for(manager::ID.to_owned())?;
                }
            }
            Shelf(pick) => {
                self.picked = true;
                self.choose_pick(pick)?;
            }
            Gift(id) => {
                self.picked = true;
                self.choose_pick(home::Pick::App(id))?;
            }
            MoreShelf => self.shelf_first += 3,
            UpdateAll => {
                let ids: Vec<u32> = self.arrived().iter().map(|r| r.id).collect();
                self.start_batch(&ids, None)?;
            }
            UpdateOne(id) => self.start_batch(&[id], None)?,
            StopBatch => {
                if let Some(b) = &self.batch {
                    b.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            CloseApps | CloseApp(_) => {
                self.guide = false;
                if let Some(b) = &self.batch {
                    b.ask(|j| match a {
                        CloseApp(id) => j.row == id,
                        _ => j.step == home::Step::Waiting && j.app(),
                    });
                }
            }
            CloseGuide => {
                self.guide = !self.guide;
                self.guide_from = std::time::Instant::now();
            }
            OpenAgain(id) => {
                self.choose_pick(home::Pick::App(id))?;
                start_app(self.row().context(crate::language::msg(crate::language::Msg::ManagerNoInstallation))?)?;
            }
            CloseBatch => {
                self.batch = None;
                self.reload()?;
            }
            Adopt(i) => {
                let path = self.found.get(i).map(|f| f.path.clone());
                self.choose(path.context(crate::language::msg(crate::language::Msg::PlacementSelectAgain))?, true)?;
            }
            Clear => {
                self.query.clear();
                self.sync();
                self.sync_pick();
                self.focus = Some(Search)
            }
            Search => self.focus = Some(Search),
            Reload => {
                if self.page == Page::Home {
                    self.sync_catalog(true)?;
                    self.refresh_all_library_feeds(true)?;
                    if self.on_new() {
                        self.refresh()?;
                    }
                } else {
                    self.refresh()?;
                }
                self.reload()?;
                self.done = false;
            }
            SetChannel(c) => {
                if self.on_new() {
                    self.install_channel = c
                } else {
                    let r = self.row().context(crate::language::msg(
                        crate::language::Msg::ManagerNoInstallation,
                    ))?;
                    validate(r)?;
                    self.save_channel(r, c)?;
                    self.reload()?;
                }
                self.manual = None;
                self.ack = false;
                self.done = false;
            }
            OpenReleaseNotes => {
                self.notes_scroll = 0;
                self.notes_from = (self.page, self.update_tab);
                self.page = Page::Update;
                self.update_tab = UpdateTab::ReleaseNotes;
            }
            OpenVersionPicker => {
                self.page = Page::Update;
                self.picker_scroll = 0;
                self.update_tab = UpdateTab::Versions;
            }
            SelectVersion(idx) => {
                let prod = self
                    .row()
                    .map(|r| (r.product.clone(), r.version.clone()));
                if let Some((pid, cur_ver)) = prod
                    && let Some(o) = self.offers_for_product(&pid).get(idx)
                    && o.version != cur_ver
                {
                    self.manual = Some(idx);
                    self.ack = false;
                    self.done = false;
                }
            }
            OpenUrlReleases => {
                let url = if self.on_new() {
                    self.current().map(|e| format!("https://github.com/{}/releases", e.repo))
                } else if let Some(r) = self.row() {
                    let repo = self
                        .candidate()
                        .map(|o| o.repo().to_owned())
                        .or_else(|| {
                            self.shelf
                                .entries
                                .iter()
                                .find(|e| e.product.id == r.product)
                                .map(|e| e.repo.clone())
                        });
                    repo.map(|repo| {
                        if let Some(o) = self.candidate() {
                            format!("https://github.com/{repo}/releases/tag/{}", o.tag)
                        } else {
                            format!("https://github.com/{repo}/releases")
                        }
                    })
                } else {
                    None
                };
                if let Some(url) = url {
                    open_https_url(&url)?;
                }
            }
            OpenUrlHomepage | OpenUrlDownload => {
                if let Some(url) = self.link(a) {
                    open_https_url(&url)?;
                }
            }
            Launch(id) if self.selected == Some(id) => {
                let r = self.row().context(crate::language::msg(
                    crate::language::Msg::ManagerNoInstallation,
                ))?;
                start_app(r)?;
                self.record_notice(crate::language::format(
                    crate::language::Msg::LaunchRequested,
                    &[("name", &r.name.to_string())],
                ))
            }
            Review(id) if self.selected == Some(id) => {
                let r = self.row().context(crate::language::msg(
                    crate::language::Msg::ManagerNoInstallation,
                ))?;
                validate(r)?;
                let pid = r.product.clone();
                self.manual = None;
                self.page = Page::Update;
                self.update_tab = UpdateTab::Versions;
                self.picker_scroll = 0;
                self.shrink_font_scratch();
                if self.feed_state_for(&pid) == FeedState::Unverified {
                    self.feed_for(pid)?;
                }
                self.ack = false;
                self.done = false;
            }
            Back => {
                if self.photo.is_some() {
                    self.close_photo();
                } else if self.page == Page::Update && self.update_tab == UpdateTab::ReleaseNotes {
                    (self.page, self.update_tab) = self.notes_from;
                    self.shrink_font_scratch();
                } else if self.bundled.is_some() {
                    self.leave(el)
                } else {
                    self.manual = None;
                    self.page = Page::Home;
                    self.update_tab = UpdateTab::Overview;
                    self.shrink_font_scratch();
                    self.sync();
                    self.ack = false;
                    self.done = false
                }
            }
            Photo(_) if self.photo.is_some() => self.close_photo(),
            Photo(i) => self.open_photo(i),
            PhotoStep(next) => self.step_photo(next),
            Copy => {
                let text = if self.page == Page::Log {
                    self.details_text()
                } else {
                    self.notice.clone()
                };
                self.copy_text(&text)?
            }
            Ack => self.ack = !self.ack,
            ManagerUpdate => {
                ensure!(
                    self.page == Page::Settings && !self.manager_fetching,
                    crate::language::msg(crate::language::Msg::ManagerRefreshAndTryAgain)
                );
                let remote = self.runtime.clone();
                let v = self
                    .cached_runtime
                    .clone()
                    .or_else(|| remote.as_ref().map(|a| a.version.clone()))
                    .context(crate::language::msg(
                        crate::language::Msg::ManagerNoNewerVersion,
                    ))?;
                let proxy = self.proxy.clone();
                std::thread::Builder::new().spawn(move || {
                    let result = (|| -> Result<()> {
                        if let Some(a) = remote {
                            manager::download(&a)?;
                        }
                        manager::activate(&v)?;
                        manager::restart(&[])
                    })();
                    let _ = proxy
                        .send_event(Completion::Switched(result.map_err(|e| format!("{e:#}"))));
                })?;
                self.busy = true;
                self.notice =
                    crate::language::msg(crate::language::Msg::ManagerVerifyingAndRestartingUnpm)
                        .into();
            }
            Install => {
                let dir = self.current().and_then(|e| product_folder(&e.product)).unwrap_or("").to_owned();
                let path = self.default_install_path(&dir)?;
                self.choose(path, false)?
            }
            ChangeFolder
                if matches!(self.pending.as_ref().map(|p| &p.intent), Some(Intent::New(_))) =>
            {
                self.change_folder()?
            }
            Register => self.register_folder()?,
            Forget(id) if self.selected == Some(id) => {
                let r = self.row().context(crate::language::msg(
                    crate::language::Msg::ManagerNoInstallation,
                ))?;
                let ledger_count = unpm_engine::ledger::LedgerStore::new(&self.base)
                    .load(
                        &r.product,
                        &unpm_engine::placement::LogicalRoot(r.path.clone()),
                    )
                    .map(|recs| {
                        recs.iter()
                            .filter(|rec| {
                                matches!(
                                    rec.phase,
                                    unpm_engine::ledger::EffectPhase::Applying
                                        | unpm_engine::ledger::EffectPhase::Applied
                                )
                            })
                            .count()
                    })
                    .unwrap_or(0);
                let storage = storage::Choice::start(self, r)?;
                self.pending = Some(Pending {
                    storage,
                    path: r.path.clone(),
                    page: 0,
                    intent: Intent::Forget(r.entry.clone()),
                    post_spec: Default::default(),
                    post_choice: Default::default(),
                    remove_opts: unpm_engine::uninstall::UninstallOptions::default(),
                    ledger_count,
                })
            }
            OpenFolder(id) if self.selected == Some(id) => {
                let r = self.row().context(crate::language::msg(
                    crate::language::Msg::ManagerNoInstallation,
                ))?;
                ensure!(
                    r.path.is_dir(),
                    crate::language::msg(crate::language::Msg::PlacementDestinationMissing)
                );
                open_folder(&r.path)?;
            }
            PathPage(n) => {
                if let Some(task) = &mut self.pending {
                    task.page = n
                }
            }
            TogglePostProcess(bit) => {
                if let Some(task) = &mut self.pending {
                    match bit {
                        0 => task.post_choice.shortcut_desktop = !task.post_choice.shortcut_desktop,
                        1 => task.post_choice.shortcut_start_menu = !task.post_choice.shortcut_start_menu,
                        2 => task.post_choice.add_to_path = !task.post_choice.add_to_path,
                        3 => task.post_choice.open_manual = !task.post_choice.open_manual,
                        4 => task.post_choice.launch = !task.post_choice.launch,
                        _ => {}
                    }
                    task.post_choice.clamp_to(&task.post_spec);
                }
            }
            ToggleRemoveOption(bit) => {
                if let Some(task) = &mut self.pending {
                    match bit {
                        0 | 2 | 4 if bit != 4 || task.storage.available() => {
                            task.remove_opts.unregister = bit != 4;
                            task.remove_opts.move_to_trash = bit == 2;
                            task.remove_opts.remove_side_effects = bit == 2 && task.ledger_count > 0;
                            task.storage.clear = bit == 4 || (bit == 2 && task.storage.default_clear());
                        }
                        1 if task.remove_opts.unregister => task.remove_opts.remove_side_effects = !task.remove_opts.remove_side_effects,
                        3 if task.remove_opts.move_to_trash && task.storage.available() => task.storage.clear = !task.storage.clear,
                        _ => {}
                    }
                    task.remove_opts.enforce_invariants();
                }
            }
            FirstRunToggleConsent => {
                if let Some(p) = &mut self.first_run_prompt {
                    p.consented = !p.consented;
                }
            }
            FirstRunDismiss => {
                self.first_run_prompt = None;
                self.shrink_font_scratch();
                let _ = self.reload();
            }
            FirstRunSkip => {
                if let Some(mut p) = self.first_run_prompt.take() {
                    if let Some(item) = p.items.get(p.idx) {
                        let is_terminal = matches!(
                            item.previous_state,
                            Some(
                                unpm_engine::first_run::FirstRunState::Unknown { .. }
                                    | unpm_engine::first_run::FirstRunState::Completed { .. }
                                    | unpm_engine::first_run::FirstRunState::Failed { .. }
                            )
                        );
                        if !is_terminal {
                            match self.first_run_decline(&p, item) {
                                Ok(true) => {
                                    self.record_notice(crate::language::format(
                                        crate::language::Msg::ViewFirstRunSkipped,
                                        &[("id", &item.action.id)],
                                    ));
                                }
                                Ok(false) => {
                                    self.record_notice(format!(
                                        "Preserved active/terminal state for: {}",
                                        item.action.id
                                    ));
                                }
                                Err(e) => {
                                    // F-16 / FR-05: keep prompt open and surface save failure.
                                    self.record_notice(format!("{e:#}"));
                                    self.first_run_prompt = Some(p);
                                    return Ok(());
                                }
                            }
                        }
                    }
                    p.idx += 1;
                    p.consented = false;
                    p.scroll.set(0);
                    if p.idx < p.items.len() {
                        self.first_run_prompt = Some(p);
                    } else {
                        self.shrink_font_scratch();
                    }
                    let _ = self.reload();
                }
            }
            FirstRunRun => {
                if self.busy {
                    return Ok(());
                }
                if let Some(mut p) = self.first_run_prompt.take()
                    && p.consented
                    && let Some(item) = p.items.get(p.idx).cloned()
                {
                    let pid = p.placement_id;
                    let run = self.first_run_job(&p, item);
                    p.idx += 1;
                    p.consented = false;
                    p.scroll.set(0);
                    if p.idx < p.items.len() {
                        self.first_run_prompt = Some(p);
                    }
                    self.spawn(ActionOrigin::FirstRun, move || {
                        let outcome = run()?;
                        let msg = match outcome.state {
                            unpm_engine::first_run::FirstRunState::Completed { .. } => {
                                crate::language::format(
                                    crate::language::Msg::ViewFirstRunCompleted,
                                    &[("id", &outcome.action_id)],
                                )
                            }
                            _ => crate::language::format(
                                crate::language::Msg::ViewFirstRunFailed,
                                &[("id", &outcome.action_id)],
                            ),
                        };
                        Ok((msg, Some(pid)))
                    })?;
                }
            }
            OpenFirstRunReview(id) => {
                if let Some(row) = self.rows.iter().find(|r| r.id == id).cloned()
                    && let Some(ref m) = row.manifest
                {
                    match self.first_run_review(&row, m) {
                        Ok(items) if !items.is_empty() => {
                            self.first_run_prompt = Some(FirstRunPrompt {
                                placement_id: row.id,
                                root: row.path.clone(),
                                manifest: m.clone(),
                                items,
                                idx: 0,
                                consented: false,
                                scroll: std::cell::Cell::new(0),
                                max_scroll: std::cell::Cell::new(0),
                            });
                        }
                        Ok(_) => {
                            let _ = self.reload();
                        }
                        Err(e) => self.record_notice(format!("{e:#}")),
                    }
                }
            }
            OpenDeferredUri => {
                if !self.busy
                    && self.pending.is_none()
                    && let Some(uri) = self.deferred_uris.pop_front()
                {
                    self.focus_uri_product(&uri);
                }
            }
            DismissDeferredUri => {
                let _ = self.deferred_uris.pop_front();
            }
            SelfInstall => {
                let msg = self.install_unpm()?;
                self.entries = self.find_entries();
                self.record_notice(msg);
            }
            WebLinks => {
                let result = self.set_web_links(!self.entries.links);
                self.entries = self.find_entries();
                result?;
                self.notice.clear();
            }
            Confirm => self.confirm()?,
            Cancel => {
                self.pending = None;
                self.shrink_font_scratch();
            }
            Accept(id) if self.bundled.is_none() => {
                // The apps page shows the progress and waits while the app is open.
                let offer = self.candidate().cloned().context(crate::language::msg(
                    crate::language::Msg::ManagerNoVersionToSelect,
                ))?;
                self.start_batch(&[id], Some(offer))?;
                self.manual = None;
                self.ack = false;
                self.page = Page::Home;
                self.pick = home::Pick::App(id);
                self.picked = true;
            }
            Accept(id) if self.page == Page::Update && self.selected == Some(id) => {
                if self.asks_to_close() {
                    let offer = self.candidate().cloned().context(crate::language::msg(
                        crate::language::Msg::ManagerNoVersionToSelect,
                    ))?;
                    self.start_batch(&[id], Some(offer))?;
                    self.manual = None;
                    self.done = false;
                    self.notice.clear();
                    self.pick = home::Pick::App(id);
                } else {
                    self.accept_bundled(id)?;
                }
                self.ack = false;
                self.update_tab = UpdateTab::Overview;
            }
            _ => {}
        }
        Ok(())
    }
    /// In the window that comes with an app: whether the update asks before it closes the app.
    /// An app that opened this window has agreed to that already.
    fn asks_to_close(&self) -> bool {
        !UPDATES_WHILE_OPEN
            && !self.will_restart()
            && self.row().is_some_and(|r| {
                LaunchMode::for_product(&r.product) == LaunchMode::Application && (r.in_use || !self.opened_by_app())
            })
    }
    /// Close the window, unless files are being fetched or replaced.
    fn leave(&mut self, el: &ActiveEventLoop) {
        if let Some(b) = &self.batch {
            if b.busy() {
                return self.record_notice(crate::language::msg(crate::language::Msg::HomeUpdatingSub));
            }
            b.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        el.exit()
    }
    /// Open the first-run review after an install or update that declares actions.
    fn offer_first_run(&mut self, id: u32, is_update: bool) {
        if self.first_run_prompt.is_some() || self.pending.is_some() {
            return;
        }
        let Some(row) = self.rows.iter().find(|r| r.id == id).cloned() else { return };
        let Some(m) = row.manifest.as_ref().filter(|m| !m.first_run.is_empty()) else { return };
        match self.first_run_prepare(&row, m, is_update) {
            Ok(prepared) if !prepared.is_empty() => {
                self.first_run_prompt = Some(FirstRunPrompt {
                    placement_id: row.id,
                    root: row.path.clone(),
                    manifest: m.clone(),
                    items: prepared,
                    idx: 0,
                    consented: false,
                    scroll: std::cell::Cell::new(0),
                    max_scroll: std::cell::Cell::new(0),
                });
                if let Err(e) = self.reload() {
                    self.record_notice(format!("{e:#}"));
                }
            }
            Ok(_) => {}
            Err(e) => self.record_notice(format!("{}  /  first-run warning: {e:#}", self.notice)),
        }
    }
    fn spawn(
        &mut self,
        origin: ActionOrigin,
        op: impl FnOnce() -> Result<(String, Option<u32>)> + Send + 'static,
    ) -> Result<()> {
        let proxy = self.proxy.clone();
        std::thread::Builder::new().spawn(move || {
            let _ = proxy.send_event(Completion::Action(origin, op().map_err(|e| format!("{e:#}"))));
        })?;
        self.busy = true;
        self.progress = None;
        self.cancel_flag = None;
        self.record_notice(crate::language::msg(
            crate::language::Msg::ManagerVerifyingAndApplyingThePackageKeep,
        ));
        Ok(())
    }
    fn spawn_with_progress(
        &mut self,
        origin: ActionOrigin,
        op: impl FnOnce(
                &std::sync::atomic::AtomicBool,
                &mut dyn FnMut(portable::TransferProgress),
            ) -> Result<(String, Option<u32>)>
            + Send
            + 'static,
    ) -> Result<()> {
        let proxy = self.proxy.clone();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel_worker = cancel.clone();
        let progress_proxy = proxy.clone();
        let target = if origin == ActionOrigin::Update {
            self.row().zip(self.candidate()).map(|(r, o)| home::Transition {
                row: r.id, from: r.version.clone(), to: o.version.clone(), reopened: false,
            })
        } else { None };
        #[cfg(windows)]
        let job = target.as_ref().zip(self.row()).map(|(t, r)| home::Job {
            row: t.row, name: self.app_name(r), product: r.product.clone(),
            from: t.from.clone(), to: t.to.clone(), step: home::Step::Queued,
        });
        std::thread::Builder::new().spawn(move || {
            let mut emit = |p: portable::TransferProgress| {
                let _ = progress_proxy.send_event(Completion::Progress(p));
            };
            let result = op(&cancel_worker, &mut emit);
            #[cfg(windows)]
            if let (Some(mut job), Err(e)) = (job, &result) && e.is::<home::Issue>() {
                job.step = home::Step::Failed(home::Failure::from_error(e));
                let _ = proxy.send_event(Completion::UpdateIssue(job));
                return;
            }
            let _ = proxy.send_event(Completion::Action(origin, result.map_err(|e| format!("{e:#}"))));
        })?;
        self.busy = true;
        self.progress = Some(portable::TransferProgress::Downloading { done: 0, total: 0 });
        self.transition = target;
        self.cancel_flag = Some(cancel);
        self.record_notice(crate::language::msg(
            crate::language::Msg::ManagerVerifyingAndApplyingThePackageKeep,
        ));
        Ok(())
    }
    fn reload(&mut self) -> Result<()> {
        // Folders change under a running batch; it reports each finished app itself.
        if self.batch_running() {
            return Ok(());
        }
        let mut rows = vec![];
        for entry in self.registrations()? {
            if self
                .bundled
                .as_ref()
                .is_some_and(|root| root != &entry.path)
            {
                continue;
            }
            rows.push(self.read_install(entry));
        }
        if self.bundled.is_some() {
            ensure!(
                rows.len() == 1,
                crate::language::msg(
                    crate::language::Msg::ManagerThisInstallationWasRemovedFromThe
                )
            )
        }
        // A filtered result may disappear after the version changes. Never slide a
        // confirmation to the next hit or to a reused numeric ID.
        if self.page == Page::Update {
            let fixed = self
                .bundled
                .as_ref()
                .or_else(|| self.row().map(|r| &r.path))
                .context(crate::language::msg(
                    crate::language::Msg::ManagerSelectAnInstallationAgain,
                ))?;
            let row = rows
                .iter()
                .find(|r| &r.path == fixed)
                .context(crate::language::msg(
                    crate::language::Msg::ManagerRegistrationRemovedSelectAnotherInstallation,
                ))?;
            self.selected = Some(row.id);
            self.rows = rows;
        } else {
            self.rows = rows;
            let known: Vec<_> = self.rows.iter().map(|r| r.path.as_path()).collect();
            if self.bundled.is_none() {
                self.found = discover(&self.default_install_root(), &known);
            }
            self.sync();
            self.sync_pick();
        }
        Ok(())
    }
}
