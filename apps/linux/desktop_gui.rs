//! Full UNUIT 3.0.1 desktop GUI for GNU/Linux (Catalog, Library, Update Plan).
use crate::{
    backend::{self, LinuxSpec},
    catalog_data::{Entry, LaunchMode},
    language::{self, Msg},
    self_update,
    store::{LinuxCatalogStore, LinuxOffer, LinuxSource, candidate_index},
};
use anyhow::{Context, Result};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use unpm_engine::{
    backend::{ProcessRunner, ShellIntegration},
    feed::{FeedState, ProductFeed, apply_product_feed},
    paths::UserPaths,
    placement::{Channel, ChannelStore, LibraryStore, LogicalRoot, PlacementEntry, PlacementId},
    sanitize::https_url_ok,
};
use unuit::{Bounds, area, layout::RowWindow, widgets::Tone};
use unuit_ui::{
    Mode,
    commands::State as GateState,
    software::{Canvas, Fonts, PixelGrid},
    standard::{Prepared, Surface},
};
use winit::{
    application::ApplicationHandler,
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey},
    window::{Window, WindowId},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartMode {
    Auto,
    Catalog,
    Library,
    NotifyPlan(Option<PlacementId>),
    OpenUri(unpm_engine::ipc::UnpmUri),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Catalog,
    Library,
    Update,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum UpdateTab {
    #[default]
    Overview,
    Versions,
    ReleaseNotes,
}

impl UpdateTab {
    const fn index(self) -> usize {
        match self {
            Self::Overview => 0,
            Self::Versions => 1,
            Self::ReleaseNotes => 2,
        }
    }

    const fn from_index(i: usize) -> Self {
        match i {
            1 => Self::Versions,
            2 => Self::ReleaseNotes,
            _ => Self::Overview,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Language,
    NavCatalog,
    NavLibrary,
    SelectProduct(usize),
    RefreshCatalog,
    RefreshLibrary,
    ToggleCatalogChannel(Channel),
    TogglePostProcess(u8),
    InstallProduct,
    OpenHomepage,
    OpenGitHub,
    SelectRow(u32),
    Launch(u32),
    Review(u32),
    Pin(u32),
    Forget(u32),
    ToggleRemoveOpt(u8),
    ConfirmRemove,
    CancelRemove,
    FirstRunToggleConsent,
    FirstRunRun,
    FirstRunSkip,
    FirstRunDismiss,
    OpenFirstRunReview(u32),
    OpenDeferredUri,
    DismissDeferredUri,
    CopyPath(u32),
    OpenFolder(u32),
    SetChannel(Channel),
    OpenVersionPicker,
    CloseVersionPicker,
    SelectUpdateTab(UpdateTab),
    SelectVersion(usize),
    UseSuggested,
    OpenReleaseNotes,
    CloseReleaseNotes,
    Ack,
    Apply(u32),
    CancelTransfer,
    Back,
}

fn draw_focus(_: Act) -> bool {
    true
}

include!("../windows/sheet.rs");

#[derive(Clone, Debug)]
enum TransferStage {
    Downloading { done: u64, total: u64 },
    Applying,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ActionOrigin {
    Install,
    Update,
    FirstRun,
    Other,
}

enum Event {
    Catalog(Result<Vec<Entry>, String>),
    ProductFeed(String, u64, Result<Vec<LinuxOffer>, String>),
    Progress(TransferStage),
    ActionDone(ActionOrigin, Result<(String, Option<PlacementId>), String>),
    OpenUri(unpm_engine::ipc::UnpmUri),
}

#[derive(Clone)]
struct RowView {
    entry: PlacementEntry,
    channel: Channel,
    problem: Option<String>,
    spec: Option<LinuxSpec>,
    active_dir: Option<PathBuf>,
    first_run_attention: std::result::Result<usize, String>,
}

struct DesktopApp {
    paths: UserPaths,
    catalog: LinuxCatalogStore,
    library: LibraryStore,
    channels: ChannelStore,
    source: LinuxSource,
    proxy: EventLoopProxy<Event>,
    win: Option<Arc<Window>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    fonts: [Fonts; 1],
    win_w: f32,
    win_h: f32,
    scale: f32,
    page: Page,
    catalog_items: Vec<Entry>,
    catalog_idx: usize,
    catalog_channel: Channel,
    post_choice: crate::post_process::PostProcessChoice,
    rows: Vec<RowView>,
    selected_id: Option<u32>,
    feeds: HashMap<String, ProductFeed<LinuxOffer>>,
    manual: Option<usize>,
    ack: bool,
    busy: bool,
    progress: Option<TransferStage>,
    cancel_flag: Option<Arc<AtomicBool>>,
    update_tab: UpdateTab,
    picker_scroll: usize,
    notes_scroll: usize,
    notice: String,
    buttons: Vec<(Act, Bounds)>,
    mouse: (f32, f32),
    focus: Option<Act>,
    down: Option<Act>,
    start_mode: StartMode,
    initialized: bool,
    remove_target: Option<(u32, unpm_engine::uninstall::UninstallOptions)>,
    deferred_uris: unpm_engine::ipc::DeferredUriQueue,
    pending_open_uri: Option<unpm_engine::ipc::UnpmUri>,
    ipc_blocked: Arc<AtomicBool>,
    first_run_prompt: Option<FirstRunPrompt>,
}

struct FirstRunPrompt {
    placement_id: u32,
    logical_root: PathBuf,
    info: crate::backend::LinuxFirstRunInfo,
    items: Vec<crate::first_run::PreparedFirstRun>,
    idx: usize,
    consented: bool,
    scroll: std::cell::Cell<usize>,
    max_scroll: std::cell::Cell<usize>,
}

impl DesktopApp {
    fn new(
        start_mode: StartMode,
        proxy: EventLoopProxy<Event>,
        ipc_blocked: Arc<AtomicBool>,
    ) -> Result<Self> {
        let paths = UserPaths::from_env()?;
        let catalog = LinuxCatalogStore::open(&paths)?;
        let library = LibraryStore::new(&paths.data_dir);
        let channels = ChannelStore::new(&paths.config_dir);
        let source = LinuxSource::from_env()?;
        let mut ui_font = Fonts::system().context("system UI font")?;
        let _ = ui_font.ensure_color_emoji();
        let fonts = [ui_font];
        let mut app = Self {
            paths,
            catalog,
            library,
            channels,
            source,
            proxy,
            win: None,
            surface: None,
            fonts,
            win_w: 1040.,
            win_h: 660.,
            scale: 1.,
            page: Page::Catalog,
            catalog_items: Vec::new(),
            catalog_idx: 0,
            catalog_channel: Channel::Stable,
            post_choice: Default::default(),
            rows: Vec::new(),
            selected_id: None,
            feeds: HashMap::new(),
            manual: None,
            ack: false,
            busy: false,
            progress: None,
            cancel_flag: None,
            update_tab: UpdateTab::Overview,
            picker_scroll: 0,
            notes_scroll: 0,
            notice: String::new(),
            buttons: Vec::new(),
            mouse: (-1., -1.),
            focus: None,
            down: None,
            start_mode: start_mode.clone(),
            initialized: false,
            remove_target: None,
            deferred_uris: unpm_engine::ipc::DeferredUriQueue::default(),
            pending_open_uri: if let StartMode::OpenUri(u) = &start_mode {
                Some(u.clone())
            } else {
                None
            },
            ipc_blocked,
            first_run_prompt: None,
        };
        app.reload_library();
        app.catalog_items = app.catalog.cached().unwrap_or_default();
        if let Some(e) = app.catalog_items.first() {
            app.post_choice = crate::post_process::PostProcessChoice::defaults_for(&e.product.post_process);
        }
        app.page = match start_mode {
            StartMode::Catalog | StartMode::OpenUri(_) => Page::Catalog,
            StartMode::Library => Page::Library,
            StartMode::NotifyPlan(Some(id)) => {
                app.selected_id = Some(id.0);
                Page::Update
            }
            StartMode::NotifyPlan(None) => Page::Library,
            StartMode::Auto => {
                if app.rows.is_empty() {
                    Page::Catalog
                } else {
                    Page::Library
                }
            }
        };
        Ok(app)
    }

    fn reload_library(&mut self) {
        let entries = self.library.load().unwrap_or_default();
        let prev = self.selected_id;
        self.rows = entries
            .into_iter()
            .map(|entry| {
                let channel = self
                    .channels
                    .load(&entry.product, &LogicalRoot(entry.root.clone()))
                    .unwrap_or(Channel::Stable);
                let fr_att = crate::first_run::attention_status(
                    &self.paths,
                    entry.id,
                    &entry.root,
                    &entry.product,
                    &entry.version.to_string(),
                )
                .map(|v| v.len())
                .map_err(|e| format!("{e:#}"));
                match backend::inspect_any(&entry.root, false) {
                    Ok((spec, st)) => {
                        let fr_att = crate::first_run::attention_status(
                            &self.paths,
                            entry.id,
                            &entry.root,
                            &st.product,
                            &st.version.to_string(),
                        )
                        .map(|v| v.len())
                        .map_err(|e| format!("{e:#}"));
                        RowView {
                            entry: PlacementEntry {
                                version: st.version,
                                digest: st.digest,
                                ..entry
                            },
                            channel,
                            problem: None,
                            spec: Some(spec),
                            active_dir: Some(st.active_root.0),
                            first_run_attention: fr_att,
                        }
                    }
                    Err(e) => RowView {
                        entry,
                        channel,
                        problem: Some(format!("{e:#}")),
                        spec: None,
                        active_dir: None,
                        first_run_attention: fr_att,
                    },
                }
            })
            .collect();
        self.selected_id = prev
            .filter(|id| self.rows.iter().any(|r| r.entry.id == *id))
            .or_else(|| self.rows.first().map(|r| r.entry.id));
    }

    fn row(&self) -> Option<&RowView> {
        let id = self.selected_id?;
        self.rows.iter().find(|r| r.entry.id == id)
    }

    fn selected_catalog(&self) -> Option<&Entry> {
        self.catalog_items.get(self.catalog_idx)
    }

    fn offers_for(&self, id: &str) -> &[LinuxOffer] {
        self.feeds.get(id).map_or(&[], |f| f.offers.as_slice())
    }

    fn feed_state_for(&self, id: &str) -> FeedState {
        self.feeds.get(id).map_or(FeedState::Unverified, |f| f.state)
    }

    fn candidate_for_row(&self, r: &RowView) -> Option<&LinuxOffer> {
        let offers = self.offers_for(&r.entry.product);
        if self.selected_id == Some(r.entry.id)
            && let Some(idx) = self.manual
            && let Some(o) = offers.get(idx)
            && o.version != r.entry.version
        {
            return Some(o);
        }
        candidate_index(offers, Some(&r.entry.version), r.channel).map(|i| &offers[i])
    }

    fn refresh_catalog(&mut self) {
        let proxy = self.proxy.clone();
        let paths = self.paths.clone();
        std::thread::spawn(move || {
            let res = LinuxCatalogStore::open(&paths)
                .and_then(|s| s.refresh())
                .map_err(|e| format!("{e:#}"));
            let _ = proxy.send_event(Event::Catalog(res));
        });
    }

    fn refresh_feeds(&mut self, ids: Vec<String>, force: bool) {
        let mut queue = Vec::new();
        for id in ids {
            if id.is_empty() || id == self_update::ID {
                continue;
            }
            let st = self.feed_state_for(&id);
            if st == FeedState::Checking || (!force && st == FeedState::Ready) {
                continue;
            }
            let Ok((repo, spec, min_unpm)) = self.catalog.spec_and_min_unpm(&id) else {
                continue;
            };
            let entry = self.feeds.entry(id.clone()).or_default();
            entry.seq += 1;
            entry.state = FeedState::Checking;
            entry.error = None;
            queue.push((id, entry.seq, repo, spec, min_unpm));
        }
        if queue.is_empty() {
            return;
        }
        let workers = queue.len().min(4);
        let shared = Arc::new(std::sync::Mutex::new(queue));
        for _ in 0..workers {
            let shared = shared.clone();
            let src = self.source.clone();
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                loop {
                    let next = shared.lock().ok().and_then(|mut q| q.pop());
                    let Some((id, seq, repo, spec, min_unpm)) = next else {
                        break;
                    };
                    let res = src
                        .offers_for(&repo, &spec)
                        .map(|mut offers| {
                            for o in &mut offers {
                                o.min_unpm = min_unpm.clone();
                            }
                            offers
                        })
                        .map_err(|e| format!("{e:#}"));
                    let _ = proxy.send_event(Event::ProductFeed(id, seq, res));
                }
            });
        }
    }

    fn start_transfer(
        &mut self,
        origin: ActionOrigin,
        target_root: PathBuf,
        offer: LinuxOffer,
        register_product: bool,
        post: Option<(String, crate::catalog_data::PostProcess, crate::post_process::PostProcessChoice)>,
    ) {
        if self.busy {
            return;
        }
        if let Err(e) = unpm_engine::first_run::check_min_unpm(
            offer.min_unpm.as_ref(),
            &crate::self_update::current(),
        ) {
            self.notice = format!("{e}");
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel_flag = Some(cancel.clone());
        self.busy = true;
        self.progress = Some(TransferStage::Downloading {
            done: 0,
            total: offer.size,
        });
        let src = self.source.clone();
        let paths = self.paths.clone();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let mut effective_origin = origin;
            let res = (|| -> Result<(String, Option<PlacementId>)> {
                let bytes = src.download_offer_bytes(&offer, Some(&cancel), |done, total| {
                    let _ = proxy.send_event(Event::Progress(TransferStage::Downloading {
                        done,
                        total,
                    }));
                })?;
                let _ = proxy.send_event(Event::Progress(TransferStage::Applying));
                let plock = crate::prepare_and_lock_root(&target_root)?;
                // R2-11: determine install vs update from live placement state under lock.
                if origin == ActionOrigin::Install && backend::inspect_any(&target_root, false).is_ok() {
                    effective_origin = ActionOrigin::Update;
                }
                src.stage_offer_bytes(&target_root, &offer, &bytes)?;
                backend::activate_spec(&offer.spec, &target_root, &offer.version.to_string())?;
                let (_, st) = backend::inspect_any(&target_root, false)?;
                let pid = if register_product {
                    let lib = LibraryStore::new(&paths.data_dir);
                    Some(lib.register(
                        &st.product,
                        &LogicalRoot(target_root.clone()),
                        &st.version,
                        &st.digest,
                        Some("linux-local-1"),
                    )?)
                } else {
                    None
                };
                drop(plock);
                if let (Some(p), Some((prod_name, post_spec, post_choice))) = (pid, post)
                    && post_spec.has_visible_actions()
                    && let Err(e) = crate::post_process::apply(
                        &paths,
                        &offer.spec,
                        &prod_name,
                        p.0,
                        &target_root,
                        &post_spec,
                        post_choice,
                    )
                {
                    return Ok((format!("{} {} (post-process failed: {e:#})", offer.spec.id, offer.version), pid));
                }
                Ok((format!("{} {}", offer.spec.id, offer.version), pid))
            })()
            .map_err(|e| format!("{e:#}"));
            let _ = proxy.send_event(Event::ActionDone(effective_origin, res));
        });
    }

    fn dispatch(&mut self, act: Act) {
        match act {
            Act::Language => {
                if let Err(e) = language::cycle() {
                    self.notice = format!("{e:#}");
                }
            }
            Act::NavCatalog => {
                self.page = Page::Catalog;
                self.update_tab = UpdateTab::Overview;
                self.shrink_font_scratch();
                if let Some(e) = self.selected_catalog() {
                    let id = e.product.id.clone();
                    self.refresh_feeds(vec![id], false);
                }
            }
            Act::NavLibrary => {
                self.page = Page::Library;
                self.update_tab = UpdateTab::Overview;
                self.shrink_font_scratch();
                let ids: Vec<String> = self
                    .rows
                    .iter()
                    .filter(|r| r.problem.is_none())
                    .map(|r| r.entry.product.clone())
                    .collect();
                self.refresh_feeds(ids, false);
            }
            Act::SelectProduct(i) => {
                if i < self.catalog_items.len() {
                    self.catalog_idx = i;
                    let id = self.catalog_items[i].product.id.clone();
                    self.post_choice = crate::post_process::PostProcessChoice::defaults_for(
                        &self.catalog_items[i].product.post_process,
                    );
                    self.refresh_feeds(vec![id], false);
                }
            }
            Act::RefreshCatalog => {
                self.refresh_catalog();
                if let Some(e) = self.selected_catalog() {
                    let id = e.product.id.clone();
                    self.refresh_feeds(vec![id], true);
                }
            }
            Act::RefreshLibrary => {
                self.reload_library();
                let ids: Vec<String> = self
                    .rows
                    .iter()
                    .filter(|r| r.problem.is_none())
                    .map(|r| r.entry.product.clone())
                    .collect();
                self.refresh_feeds(ids, true);
            }
            Act::ToggleCatalogChannel(ch) => self.catalog_channel = ch,
            Act::TogglePostProcess(bit) => {
                if let Some(spec) = self.selected_catalog().map(|e| e.product.post_process.clone()) {
                    match bit {
                        0 => self.post_choice.shortcut_desktop = !self.post_choice.shortcut_desktop,
                        1 => self.post_choice.shortcut_start_menu = !self.post_choice.shortcut_start_menu,
                        2 => self.post_choice.add_to_path = !self.post_choice.add_to_path,
                        3 => self.post_choice.open_manual = !self.post_choice.open_manual,
                        4 => self.post_choice.launch = !self.post_choice.launch,
                        _ => {}
                    }
                    self.post_choice.clamp_to(&spec);
                }
            }
            Act::InstallProduct => {
                if let Some(e) = self.selected_catalog().cloned()
                    && let Ok((_, spec)) = self.catalog.spec_for(&e.product.id)
                {
                    let offers = self.offers_for(&e.product.id);
                    if let Some(i) = candidate_index(offers, None, self.catalog_channel) {
                        let offer = offers[i].clone();
                        let root = self.paths.data_dir.join("apps").join(&spec.directory);
                        let post = Some((
                            e.product.name.clone(),
                            e.product.post_process.clone(),
                            self.post_choice,
                        ));
                        self.start_transfer(ActionOrigin::Install, root, offer, true, post);
                    }
                }
            }
            Act::OpenHomepage => {
                if let Some(url) = self.selected_catalog().and_then(|e| e.product.homepage.as_deref())
                    && https_url_ok(url)
                {
                    let _ = backend::LinuxShell.open_https_url(url);
                }
            }
            Act::OpenGitHub => {
                let repo = match self.page {
                    Page::Catalog => self.selected_catalog().map(|e| e.repo.as_str()),
                    _ => self
                        .row()
                        .and_then(|r| self.catalog.entry_for(&r.entry.product).ok().flatten())
                        .map(|_| "")
                        .and(None),
                };
                let url = if let Some(r) = repo.filter(|s| !s.is_empty()) {
                    Some(format!("https://github.com/{r}/releases"))
                } else if let Some(r) = self.row()
                    && let Ok((rp, _)) = self.catalog.spec_for(&r.entry.product)
                {
                    Some(format!("https://github.com/{rp}/releases"))
                } else {
                    None
                };
                if let Some(u) = url {
                    let _ = backend::LinuxShell.open_https_url(&u);
                }
            }
            Act::SelectRow(id) => {
                self.selected_id = Some(id);
                self.manual = None;
                self.ack = false;
                if let Some(r) = self.row() {
                    let pid = r.entry.product.clone();
                    self.refresh_feeds(vec![pid], false);
                }
            }
            Act::Launch(id) => {
                if let Some(r) = self.rows.iter().find(|r| r.entry.id == id)
                    && let (Some(spec), Some(active)) = (&r.spec, &r.active_dir)
                    && LaunchMode::for_product(&r.entry.product) == LaunchMode::Application
                {
                    let res = backend::LinuxRunner
                        .spawn_app(&unpm_engine::placement::ActiveRoot(active.clone()), &spec.launch);
                    self.notice = match res {
                        Ok(()) => format!("Launched {}", r.entry.product),
                        Err(e) => format!("{e}"),
                    };
                }
            }
            Act::Review(id) => {
                self.selected_id = Some(id);
                self.manual = None;
                self.ack = false;
                self.update_tab = UpdateTab::Overview;
                self.shrink_font_scratch();
                self.page = Page::Update;
                if let Some(r) = self.row() {
                    let pid = r.entry.product.clone();
                    self.refresh_feeds(vec![pid], false);
                }
            }
            Act::Pin(id) => {
                if let Err(e) = self.library.toggle_pin(PlacementId(id)) {
                    self.notice = format!("{e}");
                }
                self.reload_library();
            }
            Act::Forget(id) => {
                if self.busy {
                    return;
                }
                self.remove_target = Some((id, unpm_engine::uninstall::UninstallOptions::default()));
            }
            Act::ToggleRemoveOpt(bit) => {
                if let Some((_, opts)) = &mut self.remove_target {
                    match bit {
                        0 => opts.unregister = !opts.unregister,
                        1 => opts.remove_side_effects = !opts.remove_side_effects,
                        2 => opts.move_to_trash = !opts.move_to_trash,
                        _ => {}
                    }
                    opts.enforce_invariants();
                }
            }
            Act::CancelRemove => {
                self.remove_target = None;
                self.shrink_font_scratch();
            }
            Act::FirstRunDismiss => {
                if !self.busy {
                    self.first_run_prompt = None;
                    self.shrink_font_scratch();
                    self.reload_library();
                }
            }
            Act::FirstRunToggleConsent => {
                if self.busy {
                    return;
                }
                if let Some(p) = &mut self.first_run_prompt {
                    p.consented = !p.consented;
                }
            }
            Act::FirstRunSkip => {
                if self.busy {
                    return;
                }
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
                            match crate::first_run::record_declined(
                                &self.paths,
                                p.placement_id,
                                &p.logical_root,
                                &p.info.product_id,
                                &p.info.version,
                                &item.action,
                                &item.consent,
                            ) {
                                Ok(true) => {
                                    self.notice = format!("Skipped first-run: {}", item.action.id);
                                }
                                Ok(false) => {
                                    self.notice = format!(
                                        "Preserved active/terminal state for: {}",
                                        item.action.id
                                    );
                                }
                                Err(e) => {
                                    self.notice = format!("{e:#}");
                                    self.first_run_prompt = Some(p);
                                    return;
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
                    self.reload_library();
                }
            }
            Act::FirstRunRun => {
                if self.busy {
                    return;
                }
                if let Some(p) = &self.first_run_prompt
                    && p.consented
                    && let Some(item) = p.items.get(p.idx).cloned()
                {
                    let paths = self.paths.clone();
                    let pid = p.placement_id;
                    let root = p.logical_root.clone();
                    let active = p.info.active_dir.clone();
                    let prod = p.info.product_id.clone();
                    let ver = p.info.version.clone();
                    let files = p.info.files.clone();
                    let proxy = self.proxy.clone();
                    self.busy = true;
                    // FR-14: wait for completion before advancing `idx` so user cannot touch item idx+1 while running.
                    std::thread::spawn(move || {
                        let res = crate::first_run::execute_action(
                            &paths,
                            pid,
                            &root,
                            &active,
                            &prod,
                            &ver,
                            &files,
                            &item.action,
                            &item.consent,
                        )
                        .map(|o| (format!("{} {:?}", o.action_id, o.state), Some(PlacementId(pid))))
                        .map_err(|e| format!("{e:#}"));
                        let _ = proxy.send_event(Event::ActionDone(ActionOrigin::FirstRun, res));
                    });
                }
            }
            Act::OpenFirstRunReview(id) => {
                if self.busy {
                    return;
                }
                if let Some(row) = self.rows.iter().find(|r| r.entry.id == id).cloned() {
                    match backend::load_first_run_info(&row.entry.root) {
                        Ok(info) => match crate::first_run::review_items(
                            &self.paths,
                            id,
                            &row.entry.root,
                            &info,
                        ) {
                            Ok(items) if !items.is_empty() => {
                                self.first_run_prompt = Some(FirstRunPrompt {
                                    placement_id: id,
                                    logical_root: row.entry.root,
                                    info,
                                    items,
                                    idx: 0,
                                    consented: false,
                                    scroll: std::cell::Cell::new(0),
                                    max_scroll: std::cell::Cell::new(0),
                                });
                            }
                            Ok(_) => self.reload_library(),
                            Err(e) => self.notice = format!("{e:#}"),
                        },
                        Err(e) => self.notice = format!("first-run load failed: {e:#}"),
                    }
                }
            }
            Act::ConfirmRemove => {
                if self.busy {
                    return;
                }
                if let Some((id, mut opts)) = self.remove_target.take() {
                    opts.enforce_invariants();
                    if opts.any_selected()
                        && let Some(row) = self.rows.iter().find(|r| r.entry.id == id).cloned()
                    {
                        let others: Vec<PathBuf> = self
                            .rows
                            .iter()
                            .filter(|r| r.entry.id != id)
                            .map(|r| r.entry.root.clone())
                            .collect();
                        let paths = self.paths.clone();
                        let proxy = self.proxy.clone();
                        self.busy = true;
                        std::thread::spawn(move || {
                            let res = (|| -> Result<(String, Option<PlacementId>)> {
                                let _dir_lock = if row.entry.root.is_dir() {
                                    Some(crate::real_dir(&row.entry.root)?)
                                } else {
                                    None
                                };
                                if let Some(f) = &_dir_lock {
                                    f.try_lock().context("placement busy")?;
                                }
                                if opts.move_to_trash {
                                    crate::uninstall::validate_target_only(&paths, &row.entry.root, &others)?;
                                }
                                let mut parts = Vec::new();
                                if opts.remove_side_effects {
                                    let notes = crate::post_process::cleanup_placement(
                                        &paths,
                                        &row.entry.product,
                                        &row.entry.root,
                                        None,
                                    )?;
                                    if !notes.is_empty() {
                                        parts.push(notes.join(", "));
                                    }
                                }
                                if opts.move_to_trash {
                                    drop(_dir_lock);
                                    crate::uninstall::move_dir_to_trash(&paths, &row.entry.root)?;
                                    parts.push("Trash".into());
                                }
                                if opts.unregister {
                                    LibraryStore::new(&paths.data_dir).forget(PlacementId(id))?;
                                    parts.push(language::msg(Msg::ViewRemoveFromLibrary).into());
                                }
                                Ok((parts.join(" / "), None))
                            })()
                            .map_err(|e| format!("{e:#}"));
                            let _ = proxy.send_event(Event::ActionDone(ActionOrigin::Other, res));
                        });
                    }
                }
            }
            Act::OpenDeferredUri => {
                if !self.busy
                    && self.remove_target.is_none()
                    && self.first_run_prompt.is_none()
                    && let Some(uri) = self.deferred_uris.pop_front()
                {
                    self.focus_uri_product(&uri);
                }
            }
            Act::DismissDeferredUri => {
                let _ = self.deferred_uris.pop_front();
            }
            Act::CopyPath(id) => {
                if let Some(r) = self.rows.iter().find(|r| r.entry.id == id) {
                    let text = r.entry.root.display().to_string();
                    self.notice = match backend::LinuxShell.copy_text(&text) {
                        Ok(()) => language::msg(Msg::ViewPathCopied).to_owned(),
                        Err(e) => format!("{e}"),
                    };
                }
            }
            Act::OpenFolder(id) => {
                if let Some(r) = self.rows.iter().find(|r| r.entry.id == id) {
                    let _ = backend::LinuxShell.open_directory(&r.entry.root);
                }
            }
            Act::SetChannel(ch) => {
                if let Some(r) = self.row() {
                    let _ = self
                        .channels
                        .save(&r.entry.product, &LogicalRoot(r.entry.root.clone()), ch);
                    self.manual = None;
                    self.ack = false;
                    self.update_tab = UpdateTab::Overview;
                    self.shrink_font_scratch();
                    self.reload_library();
                }
            }
            Act::SelectUpdateTab(tab) => {
                let prev = self.update_tab;
                self.update_tab = tab;
                match tab {
                    UpdateTab::Overview => {
                        if prev != UpdateTab::Overview {
                            self.shrink_font_scratch();
                        }
                    }
                    UpdateTab::Versions => self.picker_scroll = 0,
                    UpdateTab::ReleaseNotes => self.notes_scroll = 0,
                }
            }
            Act::OpenVersionPicker => {
                self.picker_scroll = 0;
                self.update_tab = UpdateTab::Versions;
            }
            Act::CloseVersionPicker => {
                self.update_tab = UpdateTab::Overview;
                self.shrink_font_scratch();
            }
            Act::SelectVersion(idx) => {
                self.manual = Some(idx);
                self.ack = false;
                self.update_tab = UpdateTab::Overview;
                self.shrink_font_scratch();
            }
            Act::UseSuggested => {
                self.manual = None;
                self.ack = false;
                self.update_tab = UpdateTab::Overview;
                self.shrink_font_scratch();
            }
            Act::OpenReleaseNotes => {
                self.notes_scroll = 0;
                self.update_tab = UpdateTab::ReleaseNotes;
            }
            Act::CloseReleaseNotes => {
                self.update_tab = UpdateTab::Overview;
                self.shrink_font_scratch();
            }
            Act::Ack => self.ack = !self.ack,
            Act::Apply(id) => {
                if self.ack
                    && let Some(r) = self.rows.iter().find(|r| r.entry.id == id)
                    && let Some(offer) = self.candidate_for_row(r).cloned()
                {
                    let root = r.entry.root.clone();
                    self.start_transfer(ActionOrigin::Update, root, offer, true, None);
                }
            }
            Act::CancelTransfer => {
                if let Some(flag) = &self.cancel_flag {
                    flag.store(true, Ordering::Relaxed);
                }
            }
            Act::Back => {
                if self.page == Page::Update && self.update_tab != UpdateTab::Overview {
                    self.update_tab = UpdateTab::Overview;
                    self.shrink_font_scratch();
                } else {
                    self.page = Page::Library;
                    self.update_tab = UpdateTab::Overview;
                    self.shrink_font_scratch();
                    self.ack = false;
                    self.manual = None;
                }
            }
        }
        self.request_redraw();
    }

    fn request_redraw(&self) {
        if let Some(win) = &self.win {
            win.request_redraw();
        }
    }

    fn render(&mut self) {
        let Some(mut surface) = self.surface.take() else {
            return;
        };
        let pw = (self.win_w * self.scale).round().max(1.) as u32;
        if let Ok(mut frame) = surface.buffer_mut() {
            frame.fill(BG);
            let stride = pw as usize;
            let w = self.win_w;
            let h = self.win_h;
            let mut fonts = std::mem::replace(&mut self.fonts, [Fonts::empty()]);
            let mut s = Sheet {
                data: &mut frame,
                stride,
                w,
                h,
                z: self.scale,
                off: (0., 0.),
                fonts: &mut fonts,
                buttons: Vec::new(),
                mouse: self.mouse,
                focus: self.focus,
                down: self.down,
            };

            if self.first_run_prompt.is_some() {
                self.paint_first_run_confirm(&mut s, w, h);
            } else if self.remove_target.is_some() {
                self.paint_remove_confirm(&mut s, w, h);
            } else {
                match self.page {
                    Page::Catalog => self.paint_catalog(&mut s, w, h),
                    Page::Library => self.paint_library(&mut s, w, h),
                    Page::Update => self.paint_update(&mut s, w, h),
                }
            }
            if let Some(uri) = self.deferred_uris.peek() {
                let ux = 24.;
                let uy = h - 102.;
                let uw = (w - 48.).max(320.);
                s.block(ux, uy, uw, 38., 8., CARD);
                let txt = if self.deferred_uris.len() > 1 {
                    language::format(
                        Msg::ViewDeferredUriQueued,
                        &[
                            ("count", &self.deferred_uris.len().to_string()),
                            ("id", uri.product_id()),
                        ],
                    )
                } else {
                    language::format(Msg::ViewDeferredUriBanner, &[("id", uri.product_id())])
                };
                s.txt(ux + 12., uy + 10., (uw - 220.).max(100.), 13., 0, GOLD, &txt);
                if !self.busy && self.remove_target.is_none() && self.first_run_prompt.is_none() {
                    s.button(
                        Act::OpenDeferredUri,
                        area(ux + uw - 210., uy + 6., 116., 26.),
                        language::msg(Msg::ViewOpenDeferredUri),
                        GOLD,
                    );
                }
                s.button(
                    Act::DismissDeferredUri,
                    area(ux + uw - 88., uy + 6., 78., 26.),
                    language::msg(Msg::ViewDismissDeferredUri),
                    0,
                );
            }
            self.ipc_blocked.store(
                self.busy || self.remove_target.is_some() || self.first_run_prompt.is_some(),
                Ordering::Relaxed,
            );
            let buttons = s.buttons;
            self.buttons = buttons;
            self.fonts = fonts;
            let _ = frame.present();
        }
        self.surface = Some(surface);
    }

    fn paint_sidebar(&self, s: &mut Sheet<'_>, h: f32) {
        s.block(0., 0., 216., h, 0., 0x161428);
        s.txt(24., 28., 170., 24., 1, GOLD, "UNPM");
        s.txt(24., 56., 170., 12., 0, SOFT, "Linux Desktop");
        for (i, (act, label, active)) in [
            (Act::NavCatalog, language::msg(Msg::ViewCatalog), self.page == Page::Catalog),
            (Act::NavLibrary, language::msg(Msg::NavLibrary), self.page == Page::Library),
        ]
        .into_iter()
        .enumerate()
        {
            let b = area(14., 98. + i as f32 * 52., 188., 44.);
            if active {
                s.shape(b, 10., SEL, 0.);
            }
            s.txt(b.x + 18., b.y + 11., b.w - 28., 15., 1, if active { GOLD } else { TEXT }, label);
            s.hit(act, b);
        }
        let updates = self
            .rows
            .iter()
            .filter(|r| self.candidate_for_row(r).is_some())
            .count();
        let unverified = self
            .rows
            .iter()
            .filter(|r| {
                r.problem.is_none() && self.feed_state_for(&r.entry.product) != FeedState::Ready
            })
            .count();
        s.line(22., 212., 172., LINE);
        s.txt(24., 228., 170., 13., 0, SOFT, &format!("{}: {}", language::msg(Msg::ViewInstalled), self.rows.len()));
        let upd_txt = if unverified > 0 {
            language::format(
                Msg::ViewUpdatesSummaryUnverified,
                &[
                    ("ready", &updates.to_string()),
                    ("unverified", &unverified.to_string()),
                ],
            )
        } else {
            format!("{}: {updates}", language::msg(Msg::ViewUpdates))
        };
        s.txt(24., 254., 170., 13., 0, if updates > 0 { MINT } else { SOFT }, &upd_txt);
        s.txt(24., h - 38., 170., 12., 0, DIM, &format!("UNPM {}", env!("CARGO_PKG_VERSION")));
    }

    fn paint_header(&self, s: &mut Sheet<'_>, w: f32, title: &str) {
        s.txt(244., 22., (w - 450.).max(180.), 22., 1, TEXT, title);
        s.button(
            Act::Language,
            area(w - 196., 18., 128., 32.),
            language::label(),
            0,
        );
        s.txt(w - 58., 25., 48., 12., 0, DIM, "Linux");
    }

    fn paint_catalog(&self, s: &mut Sheet<'_>, w: f32, h: f32) {
        self.paint_sidebar(s, h);
        self.paint_header(s, w, language::msg(Msg::ViewCatalog));
        s.button(
            Act::RefreshCatalog,
            area(24., 300., 168., 34.),
            language::msg(Msg::ViewRefreshCatalog),
            0,
        );
        for (i, item) in self.catalog_items.iter().take(6).enumerate() {
            let b = area(18., 352. + i as f32 * 38., 180., 34.);
            let sel = i == self.catalog_idx;
            if sel {
                s.shape(b, 8., SEL, 0.);
            }
            s.txt(
                b.x + 12.,
                b.y + 8.,
                b.w - 20.,
                13.,
                1,
                if sel { GOLD } else { SOFT },
                &item.product.name,
            );
            s.hit(Act::SelectProduct(i), b);
        }

        let Some(item) = self.selected_catalog() else {
            s.txt(244., 110., w - 280., 16., 0, SOFT, language::msg(Msg::ViewCatalog));
            return;
        };
        let cw = w - 280.;
        s.txt(244., 74., cw - 290., 13., 0, LILAC, &item.repo);
        s.txt(244., 98., cw - 290., 28., 1, TEXT, &item.product.name);
        let summary = if language::japanese() {
            &item.product.summary.ja
        } else {
            &item.product.summary.en
        };
        let desc = if language::japanese() {
            &item.product.description.ja
        } else {
            &item.product.description.en
        };
        s.txt(244., 146., cw - 300., 16., 1, GOLD, summary);
        s.txt(244., 178., cw - 300., 14., 0, SOFT, desc);

        let card = area(w - 300., 76., 272., (h - 140.).max(260.));
        s.shape(card, 14., CARD, 0.);
        s.button(
            Act::ToggleCatalogChannel(Channel::Stable),
            area(card.x + 16., card.y + 20., 114., 32.),
            language::msg(Msg::ViewStable),
            if self.catalog_channel == Channel::Stable { LILAC } else { 0 },
        );
        s.button(
            Act::ToggleCatalogChannel(Channel::Preview),
            area(card.x + 138., card.y + 20., 118., 32.),
            language::msg(Msg::ViewPreRelease),
            if self.catalog_channel == Channel::Preview { LILAC } else { 0 },
        );
        let offers = self.offers_for(&item.product.id);
        let cand = candidate_index(offers, None, self.catalog_channel).map(|i| &offers[i]);
        let st = self.feed_state_for(&item.product.id);
        let status_txt = match (st, cand) {
            (FeedState::Checking, _) => language::msg(Msg::ViewStatusChecking).to_owned(),
            (FeedState::Failed, _) => language::msg(Msg::ViewStatusFailed).to_owned(),
            (_, Some(o)) => o.version.to_string(),
            _ => language::msg(Msg::ViewStatusUnverified).to_owned(),
        };
        s.txt(card.x + 16., card.y + 68., card.w - 32., 20., 1, if cand.is_some() { MINT } else { SOFT }, &status_txt);

        if item.product.homepage.as_deref().is_some_and(https_url_ok) {
            s.button(
                Act::OpenHomepage,
                area(card.x + 16., card.y + 108., 116., 32.),
                language::msg(Msg::ViewOpenHomepage),
                0,
            );
            s.button(
                Act::OpenGitHub,
                area(card.x + 140., card.y + 108., 116., 32.),
                "GitHub",
                0,
            );
        } else {
            s.button(
                Act::OpenGitHub,
                area(card.x + 16., card.y + 108., card.w - 32., 32.),
                "GitHub",
                0,
            );
        }

        if item.product.post_process.has_visible_actions() {
            use crate::catalog_data::PostProcessMode;
            let mut items = Vec::new();
            let pp = &item.product.post_process;
            if pp.shortcut_desktop.is_active() {
                items.push((0u8, language::msg(Msg::ViewPostDesktopShortcut), pp.shortcut_desktop == PostProcessMode::On, self.post_choice.shortcut_desktop));
            }
            if pp.shortcut_start_menu.is_active() {
                items.push((1u8, language::msg(Msg::ViewPostStartMenuShortcut), pp.shortcut_start_menu == PostProcessMode::On, self.post_choice.shortcut_start_menu));
            }
            if let Some(a) = &pp.add_to_path
                && a.mode.is_active()
            {
                items.push((2u8, language::msg(Msg::ViewPostAddToPath), a.mode == PostProcessMode::On, self.post_choice.add_to_path));
            }
            if let Some(m) = &pp.open_manual
                && m.mode.is_active()
            {
                items.push((3u8, language::msg(Msg::ViewPostOpenManual), m.mode == PostProcessMode::On, self.post_choice.open_manual));
            }
            if pp.launch.is_active() {
                items.push((4u8, language::msg(Msg::ViewPostLaunchAfter), pp.launch == PostProcessMode::On, self.post_choice.launch));
            }
            s.txt(card.x + 16., card.y + 152., card.w - 32., 12., 1, LILAC, language::msg(Msg::ViewPostProcessHeading));
            for (idx, (bit, lbl, is_on, checked)) in items.iter().enumerate() {
                let ry = card.y + 174. + idx as f32 * 24.;
                let chk = area(card.x + 16., ry + 2., 15., 15.);
                s.shape(chk, 4., if *checked { if *is_on { MINT } else { GOLD } } else { LILAC }, if *checked { 0. } else { 1.2 });
                if *checked {
                    s.center(chk, 11., BG, "✓");
                }
                s.txt(card.x + 38., ry + 1., card.w - 92., 12., 0, TEXT, lbl);
                if !is_on {
                    s.hit(Act::TogglePostProcess(*bit), area(card.x + 12., ry, card.w - 24., 22.));
                }
            }
        }

        if self.busy {
            self.paint_progress(s, card.x + 16., card.bottom() - 96., card.w - 32.);
        } else {
            let install_gate = if cand.is_some() {
                GateState::Ready
            } else {
                GateState::Disabled(status_txt.into())
            };
            s.button_gated(
                Act::InstallProduct,
                area(card.x + 16., card.bottom() - 96., card.w - 32., 40.),
                language::msg(Msg::ViewInstall),
                if cand.is_some() { GOLD } else { 0 },
                &install_gate,
            );
            s.button(
                Act::NavLibrary,
                area(card.x + 16., card.bottom() - 48., card.w - 32., 34.),
                language::msg(Msg::NavLibrary),
                0,
            );
        }
        if !self.notice.is_empty() {
            s.txt(244., h - 36., w - 270., 13., 0, GOLD, &self.notice);
        }
    }

    fn paint_library(&self, s: &mut Sheet<'_>, w: f32, h: f32) {
        self.paint_sidebar(s, h);
        self.paint_header(s, w, language::msg(Msg::NavLibrary));
        s.button(
            Act::RefreshLibrary,
            area(w - 130., 66., 104., 32.),
            language::msg(Msg::ViewRetry),
            0,
        );
        let list_w = ((w - 280.) * 0.50).max(260.);
        let list_b = area(244., 112., list_w, (h - 166.).max(200.));
        let detail_b = area(list_b.right() + 16., 112., w - list_b.right() - 40., list_b.h);
        s.shape(list_b, 12., CARD, 0.);
        s.shape(detail_b, 12., CARD, 0.);

        for (i, r) in self.rows.iter().enumerate() {
            let y = list_b.y + 12. + i as f32 * 44.;
            if y + 40. > list_b.bottom() {
                break;
            }
            let rb = area(list_b.x + 8., y, list_b.w - 16., 40.);
            let sel = self.selected_id == Some(r.entry.id);
            if sel {
                s.shape(rb, 8., SEL, 0.);
            }
            let prefix = if r.entry.pinned { "★ " } else { "" };
            s.txt(rb.x + 10., rb.y + 10., rb.w * 0.44, 13., 1, TEXT, &format!("{prefix}{}", r.entry.product));
            s.txt(rb.x + rb.w * 0.48, rb.y + 10., rb.w * 0.24, 13., 0, SOFT, &r.entry.version.to_string());
            let (st_label, st_col) = if r.problem.is_some() {
                ("! Check", GOLD)
            } else {
                match (
                    self.feed_state_for(&r.entry.product),
                    self.candidate_for_row(r).is_some(),
                ) {
                    (FeedState::Checking, _) => (language::msg(Msg::ViewStatusChecking), LILAC),
                    (FeedState::Failed, _) => (language::msg(Msg::ViewStatusFailed), GOLD),
                    (FeedState::Unverified, _) => (language::msg(Msg::ViewStatusUnverified), DIM),
                    (FeedState::Ready, true) => ("↑", MINT),
                    (FeedState::Ready, false) => ("OK", SOFT),
                }
            };
            s.txt(rb.x + rb.w * 0.74, rb.y + 10., rb.w * 0.24, 13., 1, st_col, st_label);
            s.hit(Act::SelectRow(r.entry.id), rb);
        }

        if let Some(r) = self.row() {
            let dx = detail_b.x + 18.;
            let dw = detail_b.w - 36.;
            s.txt(dx, detail_b.y + 18., dw, 13., 0, LILAC, &r.entry.product);
            s.txt(dx, detail_b.y + 40., dw, 20., 1, TEXT, &r.entry.root.display().to_string());
            s.button(
                Act::CopyPath(r.entry.id),
                area(dx, detail_b.y + 74., (dw - 8.) * 0.45, 28.),
                language::msg(Msg::ViewCopyShort),
                0,
            );
            s.button(
                Act::OpenFolder(r.entry.id),
                area(dx + (dw - 8.) * 0.45 + 8., detail_b.y + 74., (dw - 8.) * 0.55, 28.),
                language::msg(Msg::ViewOpenFolder),
                0,
            );
            let cand = self.candidate_for_row(r);
            s.txt(dx, detail_b.y + 124., 92., 13., 0, DIM, language::msg(Msg::LibraryCurrent));
            s.txt(dx + 96., detail_b.y + 122., dw - 96., 16., 1, TEXT, &r.entry.version.to_string());
            s.txt(dx, detail_b.y + 154., 92., 13., 0, DIM, language::msg(Msg::ViewAvailable));
            let avail_txt = cand.map_or_else(
                || language::msg(Msg::ViewStatusUnverified).to_owned(),
                |o| o.version.to_string(),
            );
            s.txt(dx + 96., detail_b.y + 152., dw - 96., 16., 1, if cand.is_some() { MINT } else { SOFT }, &avail_txt);

            let footer_y = detail_b.bottom() - 40.;
            let sec_y = footer_y - 46.;
            let pri_y = sec_y - 48.;
            let half = (dw - 8.) * 0.5;
            let is_app = LaunchMode::for_product(&r.entry.product) == LaunchMode::Application;
            if is_app {
                s.button_gated(
                    Act::Launch(r.entry.id),
                    area(dx, pri_y, dw, 40.),
                    language::msg(Msg::ViewLaunch),
                    if cand.is_some() { 0 } else { GOLD },
                    &if r.problem.is_none() {
                        GateState::Ready
                    } else {
                        GateState::Disabled(language::msg(Msg::ViewInstallationUnavailable).into())
                    },
                );
                s.button(
                    Act::Review(r.entry.id),
                    area(dx, sec_y, half, 38.),
                    if cand.is_some() {
                        language::msg(Msg::ViewReviewUpdateShort)
                    } else {
                        language::msg(Msg::ViewVersionsShort)
                    },
                    if cand.is_some() { GOLD } else { 0 },
                );
                s.button(
                    Act::Pin(r.entry.id),
                    area(dx + half + 8., sec_y, half, 38.),
                    if r.entry.pinned {
                        language::msg(Msg::ViewUnfavorite)
                    } else {
                        language::msg(Msg::ViewFavorite)
                    },
                    0,
                );
                s.button(
                    Act::Forget(r.entry.id),
                    area(dx, footer_y, dw, 28.),
                    language::msg(Msg::ViewRemove),
                    0,
                );
            } else {
                let has_fr_note = matches!(&r.first_run_attention, Ok(n) if *n > 0)
                    || r.first_run_attention.is_err();
                let avail_bottom = detail_b.y + 176.;
                let svc_y = if has_fr_note { pri_y - 54. } else { pri_y - 24. };
                if svc_y >= avail_bottom + 4. {
                    s.txt(
                        dx,
                        svc_y,
                        dw,
                        12.,
                        0,
                        DIM,
                        language::msg(Msg::ViewServiceUseDedicatedSettings),
                    );
                }
                let rev_label = if let Some(o) = cand {
                    language::format(
                        Msg::ViewReviewUpdateVersion,
                        &[("version", &o.version.to_string())],
                    )
                } else {
                    language::msg(Msg::ViewVersionsAndChannel).to_owned()
                };
                s.button(
                    Act::Review(r.entry.id),
                    area(dx, pri_y, dw, 40.),
                    &rev_label,
                    if cand.is_some() { GOLD } else { 0 },
                );
                s.button(
                    Act::Pin(r.entry.id),
                    area(dx, sec_y, half, 38.),
                    if r.entry.pinned {
                        language::msg(Msg::ViewUnfavorite)
                    } else {
                        language::msg(Msg::ViewFavorite)
                    },
                    0,
                );
                s.button(
                    Act::Forget(r.entry.id),
                    area(dx + half + 8., sec_y, half, 38.),
                    language::msg(Msg::ViewRemove),
                    0,
                );
            }
            match &r.first_run_attention {
                Ok(n) if *n > 0 => {
                    s.button(
                        Act::OpenFirstRunReview(r.entry.id),
                        area(dx, pri_y - 34., dw, 28.),
                        &format!("First-run ({n})"),
                        0,
                    );
                }
                Err(_) => {
                    s.txt(dx, pri_y - 30., dw, 12., 1, 0xf27d9b, "first-run state error");
                }
                _ => {}
            }
        }
        if !self.notice.is_empty() {
            s.txt(244., h - 36., w - 270., 13., 0, GOLD, &self.notice);
        }
    }

    fn shrink_font_scratch(&mut self) {
        for f in &mut self.fonts {
            f.shrink_scratch();
        }
    }

    fn update_tab_enabled(&self, idx: usize) -> bool {
        if self.busy {
            return false;
        }
        match UpdateTab::from_index(idx) {
            UpdateTab::Overview => true,
            UpdateTab::Versions => self.row().is_some_and(|r| {
                self.offers_for(&r.entry.product)
                    .iter()
                    .any(|o| o.version != r.entry.version)
            }),
            UpdateTab::ReleaseNotes => self.row().and_then(|r| self.candidate_for_row(r)).is_some(),
        }
    }

    fn paint_update(&mut self, s: &mut Sheet<'_>, w: f32, h: f32) {
        let compact = h < 580.;
        let cx = 44.;
        let cw = (w - 88.).max(520.);
        s.txt(cx, if compact { 18. } else { 26. }, 280., if compact { 20. } else { 22. }, 1, GOLD, language::msg(Msg::PlanTitle));
        s.button(
            Act::Language,
            area(w - 172., if compact { 14. } else { 20. }, 128., 32.),
            language::label(),
            0,
        );
        let Some(r_snap) = self.row().cloned() else {
            s.button(Act::Back, area(cx, h - 62., 160., 40.), language::msg(Msg::PlanBack), 0);
            return;
        };
        let ch_x = cx + cw - 384.;
        let ch_y = if compact { 54. } else { 70. };
        for (ch, off, bw, lbl) in [
            (Channel::Stable, 0., 88., language::msg(Msg::ViewStable)),
            (Channel::Preview, 94., 168., language::msg(Msg::PlanIncludePreviews)),
            (Channel::Manual, 268., 116., language::msg(Msg::ViewManual)),
        ] {
            s.button(
                Act::SetChannel(ch),
                area(ch_x + off, ch_y, bw, if compact { 30. } else { 34. }),
                lbl,
                if r_snap.channel == ch { LILAC } else { 0 },
            );
        }
        s.txt(cx, if compact { 92. } else { 114. }, cw - 16., if compact { 19. } else { 22. }, 1, TEXT, &r_snap.entry.product);
        s.txt(cx, if compact { 118. } else { 144. }, cw - 16., 13., 0, LILAC, &r_snap.entry.root.display().to_string());

        let tab_top = if compact { 146. } else { 182. };
        let sheet_bottom = h - if compact { 66. } else { 78. };
        let sheet_h = (sheet_bottom - tab_top).max(180.);
        let spec = unuit_ui::tab_sheet::TabSheetSpec {
            tab_height: if compact { 32. } else { 36. },
            border_width: 1.,
            sheet_top_radius: 10.,
            sheet_bottom_radius: 12.,
            ear_radius: 8.,
            active_ear_radius: 9.,
            min_tab_width: 96.,
            ..unuit_ui::tab_sheet::TabSheetSpec::default()
        };
        let sheet_bounds = area(cx + s.off.0, tab_top + s.off.1, cw, sheet_h);
        let tabs = [
            (Act::SelectUpdateTab(UpdateTab::Overview), language::msg(Msg::ViewPlanTabOverview), self.update_tab_enabled(0)),
            (Act::SelectUpdateTab(UpdateTab::Versions), language::msg(Msg::ViewPlanTabVersions), self.update_tab_enabled(1)),
            (Act::SelectUpdateTab(UpdateTab::ReleaseNotes), language::msg(Msg::ViewReleaseNotes), self.update_tab_enabled(2)),
        ];
        let body = if let Some(layout) = unuit_ui::tab_sheet::TabSheetLayout::compute_snapped(
            sheet_bounds,
            tabs.len(),
            Some(self.update_tab.index()),
            spec,
            s.z,
        ) {
            let mut states = [unuit_ui::tab_sheet::TabState::Ready; 3];
            for ear in layout.ears() {
                let (act, _, enabled) = tabs[ear.index];
                if !ear.active && enabled {
                    let hit_b = s.unoffset(ear.hit);
                    states[ear.index] = if s.down == Some(act) {
                        unuit_ui::tab_sheet::TabState::Pressed
                    } else if s.hot(hit_b) {
                        unuit_ui::tab_sheet::TabState::Hover
                    } else {
                        unuit_ui::tab_sheet::TabState::Ready
                    };
                }
            }
            let colors = Sheet::tab_sheet_colors();
            {
                let mut c = s.canvas(0);
                unuit_ui::tab_sheet::paint_frame(&mut c, &layout, &states, &colors);
            }
            for ear in layout.ears() {
                let (act, label, enabled) = tabs[ear.index];
                let lbl_b = s.unoffset(ear.label);
                let hit_b = s.unoffset(ear.hit);
                let col = if ear.active {
                    GOLD
                } else if !enabled {
                    DIM
                } else if s.hot(hit_b) {
                    TEXT
                } else {
                    SOFT
                };
                s.center(lbl_b, if compact { 13. } else { 14. }, col, label);
                if ear.index == 1 && self.manual.is_some() {
                    let mut c = s.canvas(0);
                    unuit_ui::tab_sheet::paint_dirty_dot(&mut c, ear, GOLD);
                }
                if enabled {
                    s.hit(act, hit_b);
                }
            }
            s.unoffset(layout.sheet())
        } else {
            let fallback = area(cx, tab_top + spec.tab_height, cw, sheet_h - spec.tab_height);
            s.shape(fallback, 12., CARD, 0.);
            s.shape(fallback, 12., 0x564c78, 1.);
            fallback
        };

        let pad = if compact { 16. } else { 22. };
        let bx = body.x + pad;
        let bw = (body.w - pad * 2.).max(200.);
        let cand_opt = self.candidate_for_row(&r_snap).cloned();

        match self.update_tab {
            UpdateTab::Overview => {
                let sub_y = body.y + if compact { 12. } else { 18. };
                let sub_h = if compact { 86. } else { 104. };
                let sub_b = area(bx, sub_y, bw, sub_h);
                s.shape(sub_b, 10., 0x141226, 0.);
                s.shape(sub_b, 10., LINE, 1.);
                s.txt(bx + 20., sub_y + if compact { 12. } else { 16. }, 220., 13., 0, SOFT, language::msg(Msg::ViewInstalledVersion));
                s.txt(bx + 20., sub_y + if compact { 40. } else { 46. }, 240., if compact { 23. } else { 26. }, 1, TEXT, &r_snap.entry.version.to_string());
                let rx = bx + bw - 230.;
                s.txt(rx, sub_y + if compact { 12. } else { 16. }, 210., 13., 0, SOFT, language::msg(Msg::ViewTargetVersion));
                let target_txt = cand_opt.as_ref().map_or_else(
                    || language::msg(Msg::ViewStatusUnverified).to_owned(),
                    |o| o.version.to_string(),
                );
                s.txt(rx, sub_y + if compact { 40. } else { 46. }, 210., if compact { 23. } else { 26. }, 1, if cand_opt.is_some() { MINT } else { SOFT }, &target_txt);
                let arc_x = bx + 240.;
                let arc_w = (rx - 20. - arc_x).max(80.);
                s.update_arc(arc_x, sub_y + if compact { 58. } else { 70. }, arc_w, cand_opt.is_some());

                let act_y = body.bottom() - if compact { 54. } else { 66. };
                if self.busy {
                    self.paint_progress(s, bx, act_y, bw);
                } else if let Some(o) = &cand_opt {
                    s.txt(
                        bx,
                        sub_b.bottom() + if compact { 12. } else { 18. },
                        bw,
                        14.,
                        1,
                        GOLD,
                        &format!(
                            "{}  /  {:.1} MB",
                            if o.prerelease {
                                language::msg(Msg::ViewPreRelease)
                            } else {
                                language::msg(Msg::ViewStable)
                            },
                            o.megabytes()
                        ),
                    );
                    let ack_w = (bw - 276.).min(380.);
                    let b = area(bx, act_y + 4., ack_w, 36.);
                    s.shape(
                        area(bx, act_y + 12., 21., 21.),
                        5.,
                        if self.ack { GOLD } else { LILAC },
                        if self.ack { 0. } else { 1.5 },
                    );
                    if self.ack {
                        s.center(area(bx, act_y + 12., 21., 21.), 15., BG, "✓");
                    }
                    s.txt(
                        bx + 30.,
                        act_y + 11.,
                        (ack_w - 36.).max(120.),
                        14.,
                        1,
                        TEXT,
                        if o.prerelease {
                            language::msg(Msg::ViewUseThisPreRelease)
                        } else {
                            language::msg(Msg::ViewUseThisStableRelease)
                        },
                    );
                    s.hit(Act::Ack, b);
                    let gate = if self.ack {
                        GateState::Ready
                    } else {
                        GateState::Disabled(language::msg(Msg::ViewReviewTheChangesBeforeApplying).into())
                    };
                    s.button_gated(
                        Act::Apply(r_snap.entry.id),
                        area(bx + bw - 260., act_y, 260., if compact { 40. } else { 46. }),
                        language::msg(Msg::ViewUpdateThisCopy),
                        GOLD,
                        &gate,
                    );
                }
            }
            UpdateTab::Versions => {
                let prod = r_snap.entry.product.clone();
                let cur_ver = r_snap.entry.version.clone();
                let ch = r_snap.channel;
                let offers = self.offers_for(&prod);
                let offers_len = offers.len();
                let sug = candidate_index(offers, Some(&cur_ver), ch);
                let list_top = body.y + if compact { 10. } else { 14. };
                let footer_y = body.bottom() - if compact { 44. } else { 52. };
                let list_h = (footer_y - 10. - list_top).max(60.);
                let row_h = if compact { 34. } else { 38. };
                let cap = (list_h / row_h).floor().max(1.) as usize;
                let rw = RowWindow::new(offers_len, cap, self.picker_scroll);
                let first = rw.first();
                let visible: Vec<usize> = rw.visible().collect();
                for (slot, idx) in visible.iter().copied().enumerate() {
                    let o = &offers[idx];
                    let rb = area(bx, list_top + slot as f32 * row_h, bw, row_h - 4.);
                    let is_cur = o.version == cur_ver;
                    let is_sug = sug == Some(idx);
                    let is_sel = self.manual == Some(idx) || (self.manual.is_none() && is_sug);
                    if is_sel || (!is_cur && s.hot(rb)) {
                        s.shape(rb, 7., if is_sel { SEL } else { 0x242039 }, 0.);
                    }
                    s.txt(rb.x + 12., rb.y + 8., 160., 14., 1, if is_cur { DIM } else if is_sel { GOLD } else { TEXT }, &o.version.to_string());
                    s.txt(rb.x + 180., rb.y + 8., 120., 13., 0, SOFT, o.published_at.as_deref().unwrap_or("—"));
                    s.txt(
                        rb.x + 310.,
                        rb.y + 8.,
                        140.,
                        13.,
                        0,
                        if o.prerelease { LILAC } else { MINT },
                        if o.prerelease {
                            language::msg(Msg::ViewPreRelease)
                        } else {
                            language::msg(Msg::ViewStable)
                        },
                    );
                    if is_cur {
                        s.txt(rb.right() - 104., rb.y + 8., 96., 12., 1, DIM, language::msg(Msg::ViewCurrentBadge));
                    } else if is_sug {
                        s.txt(rb.right() - 104., rb.y + 8., 96., 12., 1, GOLD, language::msg(Msg::ViewRecommendedBadge));
                    }
                    if !is_cur {
                        s.hit(Act::SelectVersion(idx), rb);
                    }
                }
                self.picker_scroll = first;
                s.button(Act::UseSuggested, area(bx, footer_y, 200., if compact { 32. } else { 36. }), language::msg(Msg::ViewUseSuggested), 0);
                if offers_len > 0 {
                    let shown_end = (first + visible.len()).min(offers_len);
                    s.txt(bx + bw - 140., footer_y + 8., 140., 12., 0, DIM, &format!("{}–{} / {}", first + 1, shown_end, offers_len));
                }
            }
            UpdateTab::ReleaseNotes => {
                let notes_top = body.y + if compact { 10. } else { 14. };
                let footer_y = body.bottom() - if compact { 44. } else { 52. };
                s.txt(bx, notes_top, bw, 13., 1, GOLD, language::msg(Msg::ViewReleaseNotesNotice));
                let content_top = notes_top + if compact { 24. } else { 28. };
                let content_h = (footer_y - 8. - content_top).max(42.);
                let text_box = area(bx, content_top, bw, content_h);
                s.shape(text_box, 8., 0x141226, 0.);
                let raw_body = cand_opt
                    .as_ref()
                    .and_then(|o| o.body.as_deref())
                    .unwrap_or(language::msg(Msg::ViewNoReleaseNotes))
                    .to_owned();
                let wrap_w = (bw - 24.).max(200.);
                let mut lines_out: Vec<String> = Vec::new();
                for para in raw_body.split('\n') {
                    if para.is_empty() {
                        lines_out.push(String::new());
                        continue;
                    }
                    let sanitized: String = para
                        .chars()
                        .map(|ch| if ch.is_control() { ' ' } else { ch })
                        .collect();
                    let mut canvas = s.canvas(0);
                    let ranges = canvas
                        .prepare(&sanitized, 13., 21., Mode::Wrap(wrap_w))
                        .map(|prepared| prepared.plan().lines().map(|l| l.bytes()).collect::<Vec<_>>())
                        .unwrap_or_default();
                    drop(canvas);
                    if ranges.is_empty() {
                        lines_out.push(sanitized);
                    } else {
                        for range in ranges {
                            lines_out.push(sanitized[range].to_owned());
                        }
                    }
                }
                let line_step = if compact { 19. } else { 21. };
                let max_lines = ((content_h - 16.) / line_step).floor().max(2.) as usize;
                let max_scroll = lines_out.len().saturating_sub(max_lines);
                self.notes_scroll = self.notes_scroll.min(max_scroll);
                for (i, line) in lines_out.iter().skip(self.notes_scroll).take(max_lines).enumerate() {
                    let is_h = line.starts_with('#');
                    s.txt(text_box.x + 12., text_box.y + 8. + i as f32 * line_step, wrap_w + 4., 13., usize::from(is_h), if is_h { GOLD } else { TEXT }, line);
                }
                s.button(Act::OpenGitHub, area(bx, footer_y, 180., if compact { 32. } else { 36. }), language::msg(Msg::ViewOpenGitHub), 0);
                if max_scroll > 0 {
                    s.txt(
                        bx + bw - 140.,
                        footer_y + 8.,
                        140.,
                        12.,
                        0,
                        DIM,
                        &format!("{}–{} / {}", self.notes_scroll + 1, (self.notes_scroll + max_lines).min(lines_out.len()), lines_out.len()),
                    );
                }
            }
        }

        s.line(cx, h - if compact { 58. } else { 70. }, cw, LINE);
        s.button(Act::Back, area(cx, h - if compact { 50. } else { 58. }, 168., if compact { 38. } else { 40. }), language::msg(Msg::PlanBack), 0);
        if !self.notice.is_empty() {
            s.txt(cx + 190., h - if compact { 38. } else { 46. }, cw - 200., 13., 0, GOLD, &self.notice);
        }
    }

    fn paint_progress(&self, s: &mut Sheet<'_>, x: f32, y: f32, w: f32) {
        let (lbl, frac, can_cancel) = match &self.progress {
            Some(TransferStage::Downloading { done, total }) => {
                let f = if *total > 0 {
                    (*done as f32 / *total as f32).clamp(0., 1.)
                } else {
                    0.
                };
                (
                    language::format(
                        Msg::ViewDownloadingProgress,
                        &[
                            ("done", &format!("{:.1}", *done as f64 / 1_048_576.0)),
                            ("total", &format!("{:.1}", *total as f64 / 1_048_576.0)),
                        ],
                    ),
                    f,
                    true,
                )
            }
            Some(TransferStage::Applying) | None => {
                (language::msg(Msg::ViewApplyingProgress).to_owned(), 1., false)
            }
        };
        s.txt(x, y, w, 13., 1, GOLD, &lbl);
        s.block(x, y + 24., w, 10., 5., CARD);
        if frac > 0. {
            s.block(x, y + 24., (w * frac).max(8.), 10., 5., LILAC);
        }
        if can_cancel {
            s.button(
                Act::CancelTransfer,
                area(x, y + 42., w.min(200.), 32.),
                language::msg(Msg::ViewCancelDownload),
                0,
            );
        }
    }

    fn focus_uri_product(&mut self, uri: &unpm_engine::ipc::UnpmUri) {
        let id = uri.product_id();
        if let Some(pos) = self.catalog_items.iter().position(|e| e.product.id == id) {
            self.catalog_idx = pos;
            self.page = Page::Catalog;
            self.remove_target = None;
            self.update_tab = UpdateTab::Overview;
            self.shrink_font_scratch();
            self.post_choice = crate::post_process::PostProcessChoice::defaults_for(
                &self.catalog_items[pos].product.post_process,
            );
            self.refresh_feeds(vec![id.to_owned()], false);
        } else {
            self.notice = language::format(Msg::ManagerUriProductNotFound, &[("id", id)]);
        }
    }

    fn paint_first_run_confirm(&self, s: &mut Sheet<'_>, w: f32, h: f32) {
        let Some(fr) = &self.first_run_prompt else {
            return;
        };
        let Some(item) = fr.items.get(fr.idx) else {
            return;
        };
        let cw = (w - 80.).min(880.).max(560.);
        let cx = ((w - cw) * 0.5).max(24.);
        let is_ja = language::japanese();
        let title = if is_ja { &item.action.title_ja } else { &item.action.title_en };
        let sum = if is_ja { &item.action.summary_ja } else { &item.action.summary_en };
        s.txt(cx, 74., cw, 26., 1, TEXT, if is_ja { "初回実行の確認（任意）" } else { "Optional First-Run Action" });
        s.block(cx, 108., cw, 34., 10., CARD);
        s.txt(cx + 16., 116., cw - 32., 14., 1, GOLD, &format!("{title} ({})", item.action.id));
        let mut py = 152.;
        if matches!(item.previous_state, Some(unpm_engine::first_run::FirstRunState::Unknown { .. })) {
            s.block(cx, py, cw, 32., 8., 0x422432);
            s.txt(cx + 14., py + 7., cw - 28., 12., 1, 0xf27d9b, if is_ja { "前回の実行が中断され結果不明です。内容確認なしで再実行しないでください。" } else { "Previous run was interrupted — outcome is unknown." });
            py += 40.;
        }
        if !self.notice.is_empty() {
            s.block(cx, py, cw, 30., 8., 0x422432);
            s.txt(cx + 14., py + 6., cw - 28., 12., 0, GOLD, &self.notice);
            py += 38.;
        }
        let ph = (h - py - 122.).max(100.);
        s.block(cx, py, cw, ph, 10., 0x161428);
        let wrap_w = (cw - 36.).max(200.);
        let mut logical_lines: Vec<String> = Vec::new();
        logical_lines.push(format!("Summary: {sum}"));
        logical_lines.push(format!("Target: {}", item.action.target));
        logical_lines.push(format!("Timeout: {}s", item.action.timeout_secs));
        if item.action.args.is_empty() {
            logical_lines.push("Args: (none)".to_owned());
        } else {
            for (idx, arg) in item.action.args.iter().enumerate() {
                logical_lines.push(format!("Arg {}: {arg}", idx + 1));
            }
        }
        logical_lines.push(format!("SHA-256: {}", item.inspected.sha256));
        logical_lines.push(String::new());
        if item.inspected.is_script {
            logical_lines.push("--- SCRIPT ---".to_owned());
            for raw in item.inspected.preview_text.lines() {
                logical_lines.push(raw.replace('\t', "    "));
            }
            logical_lines.push("--- END SCRIPT ---".to_owned());
        } else {
            logical_lines.push("(binary executable — ELF header & full SHA-256 verified)".into());
        }
        // R2-01 / R2-04 / R3-07: font-measured wrap with zero ellipsis truncation; block Run if layout fails.
        let mut layout_ok = true;
        let mut lines: Vec<String> = Vec::new();
        for raw in logical_lines {
            if raw.is_empty() {
                lines.push(String::new());
                continue;
            }
            let mut canvas = s.canvas(0);
            let ranges = match canvas.prepare(&raw, 12., 18., Mode::Wrap(wrap_w)) {
                Ok(t) => t.plan().lines().map(|l| l.bytes()).collect::<Vec<_>>(),
                Err(_) => {
                    layout_ok = false;
                    Vec::new()
                }
            };
            drop(canvas);
            if ranges.is_empty() {
                lines.push(raw);
            } else {
                for r in ranges {
                    lines.push(raw[r].to_owned());
                }
            }
        }
        let cap = ((ph - 32.) / 17.).floor().max(1.) as usize;
        let max_scroll = lines.len().saturating_sub(cap);
        fr.max_scroll.set(max_scroll);
        let start = fr.scroll.get().min(max_scroll);
        fr.scroll.set(start);
        let end = (start + cap).min(lines.len());
        for (i, line) in lines[start..end].iter().enumerate() {
            if !s.txt_nowrap(cx + 14., py + 10. + i as f32 * 17., wrap_w, 12., 0, SOFT, line) {
                layout_ok = false;
            }
        }
        if !layout_ok {
            s.txt(
                cx + 14.,
                py + ph - 20.,
                cw - 28.,
                11.,
                1,
                0xf27d9b,
                if is_ja {
                    "開示内容のレイアウトに失敗したため実行できません"
                } else {
                    "Disclosure layout failed — execution disabled"
                },
            );
        } else {
            s.txt(cx + 14., py + ph - 20., cw - 28., 11., 0, DIM, &format!("Lines {}-{} / {}", start + usize::from(!lines.is_empty()), end, lines.len()));
        }
        let cy = h - 108.;
        let cb = area(cx + 4., cy + 3., 17., 17.);
        s.shape(cb, 4., if fr.consented { GOLD } else { LILAC }, if fr.consented { 0. } else { 1.4 });
        if fr.consented {
            s.center(cb, 12., BG, "✓");
        }
        s.txt(cx + 30., cy + 2., cw - 40., 13., 0, TEXT, if is_ja { "内容を確認し、この処理を実行することに同意する" } else { "I reviewed this content and consent to run it" });
        s.hit(Act::FirstRunToggleConsent, area(cx, cy, cw, 28.));
        s.button(Act::FirstRunSkip, area(cx, h - 66., 210., 44.), if is_ja { "スキップ" } else { "Skip" }, 0);
        let run_gate = if !layout_ok {
            GateState::Disabled("disclosure layout failed".into())
        } else if fr.consented {
            GateState::Ready
        } else {
            GateState::Disabled("consent required".into())
        };
        s.button_gated(
            Act::FirstRunRun,
            area(cx + cw - 240., h - 66., 240., 44.),
            if is_ja { "実行する" } else { "Run action" },
            if fr.consented && layout_ok { GOLD } else { 0 },
            &run_gate,
        );
    }

    fn paint_remove_confirm(&self, s: &mut Sheet<'_>, w: f32, h: f32) {
        let Some((id, opts)) = &self.remove_target else {
            return;
        };
        let cw = (w - 80.).min(820.).max(560.);
        let cx = (w - cw) * 0.5;
        s.txt(cx, 44., cw, 24., 1, TEXT, language::msg(Msg::ViewRemoveFromLibrary));
        let path_txt = self
            .rows
            .iter()
            .find(|r| r.entry.id == *id)
            .map(|r| r.entry.root.display().to_string())
            .unwrap_or_default();
        s.block(cx, 96., cw, 82., 12., CARD);
        s.txt(cx + 20., 112., cw - 40., 13., 1, LILAC, language::msg(Msg::ViewTargetFolder));
        s.txt(cx + 20., 138., cw - 40., 13., 0, TEXT, &path_txt);

        let py = 198.;
        let items: [(u8, &str, bool, bool); 3] = [
            (0, language::msg(Msg::ViewRemoveUnregister), opts.unregister, opts.move_to_trash),
            (1, language::msg(Msg::ViewRemoveSideEffects), opts.remove_side_effects, false),
            (2, language::msg(Msg::ViewRemoveMoveToTrash), opts.move_to_trash, false),
        ];
        s.block(cx, py, cw, 152., 12., CARD);
        s.txt(cx + 20., py + 12., cw - 40., 13., 1, LILAC, language::msg(Msg::ViewRemoveHeading));
        for (i, (bit, label, checked, locked)) in items.iter().enumerate() {
            let ry = py + 38. + i as f32 * 30.;
            let cb = area(cx + 20., ry + 3., 17., 17.);
            s.shape(
                cb,
                4.,
                if *checked { if *locked { MINT } else { GOLD } } else { LILAC },
                if *checked { 0. } else { 1.4 },
            );
            if *checked {
                s.center(cb, 12., BG, "✓");
            }
            s.txt(cx + 46., ry + 2., cw - 150., 13., 0, TEXT, label);
            if !*locked {
                s.hit(Act::ToggleRemoveOpt(*bit), area(cx + 16., ry, cw - 32., 28.));
            }
        }
        s.txt(cx + 20., py + 128., cw - 40., 12., 0, DIM, language::msg(Msg::ViewRemoveTrashWarning));
        s.button(Act::CancelRemove, area(cx, h - 68., 176., 42.), language::msg(Msg::ViewBackEsc), 0);
        s.button_gated(
            Act::ConfirmRemove,
            area(cx + cw - 240., h - 68., 240., 42.),
            language::msg(Msg::ViewRemove),
            GOLD,
            &if opts.any_selected() {
                GateState::Ready
            } else {
                GateState::Disabled(language::msg(Msg::ViewRemoveNothingSelected).into())
            },
        );
    }
}

impl ApplicationHandler<Event> for DesktopApp {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("UNPackageManager")
            .with_inner_size(winit::dpi::LogicalSize::new(1040.0, 660.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(760.0, 520.0));
        let Ok(win) = el.create_window(attrs).map(Arc::new) else {
            el.exit();
            return;
        };
        let Ok(ctx) = softbuffer::Context::new(win.clone()) else {
            el.exit();
            return;
        };
        let Ok(mut surface) = softbuffer::Surface::new(&ctx, win.clone()) else {
            el.exit();
            return;
        };
        self.scale = win.scale_factor() as f32;
        let size = win.inner_size();
        self.win_w = size.width as f32 / self.scale;
        self.win_h = size.height as f32 / self.scale;
        if let (Some(w), Some(h)) = (
            std::num::NonZeroU32::new(size.width),
            std::num::NonZeroU32::new(size.height),
        ) {
            let _ = surface.resize(w, h);
        }
        self.win = Some(win);
        self.surface = Some(surface);
        if !self.initialized {
            self.initialized = true;
            if self.catalog_items.is_empty() {
                self.refresh_catalog();
            } else if let Some(e) = self.selected_catalog() {
                let id = e.product.id.clone();
                self.refresh_feeds(vec![id], false);
            }
            let ids: Vec<String> = self
                .rows
                .iter()
                .filter(|r| r.problem.is_none())
                .map(|r| r.entry.product.clone())
                .collect();
            self.refresh_feeds(ids, false);
        }
        self.request_redraw();
    }

    fn user_event(&mut self, _: &ActiveEventLoop, ev: Event) {
        match ev {
            Event::Catalog(Ok(items)) => {
                self.catalog_items = items;
                self.catalog_idx = 0;
                if let Some(e) = self.catalog_items.first() {
                    self.post_choice = crate::post_process::PostProcessChoice::defaults_for(
                        &e.product.post_process,
                    );
                }
                if let Some(uri) = self.pending_open_uri.take() {
                    self.focus_uri_product(&uri);
                } else if let Some(e) = self.selected_catalog() {
                    let id = e.product.id.clone();
                    self.refresh_feeds(vec![id], false);
                }
            }
            Event::OpenUri(uri) => {
                if self.busy || self.remove_target.is_some() || self.first_run_prompt.is_some() {
                    let _ = self.deferred_uris.enqueue_or_dispatch(uri, true);
                } else {
                    self.focus_uri_product(&uri);
                }
            }
            Event::Catalog(Err(e)) => self.notice = e,
            Event::ProductFeed(id, seq, res) => {
                let _ = apply_product_feed(&mut self.feeds, &id, seq, res);
            }
            Event::Progress(st) => self.progress = Some(st),
            Event::ActionDone(origin, res) => {
                self.busy = false;
                self.progress = None;
                self.cancel_flag = None;
                self.ack = false;
                if origin == ActionOrigin::FirstRun
                    && let Some(mut p) = self.first_run_prompt.take()
                {
                    p.idx += 1;
                    p.consented = false;
                    p.scroll.set(0);
                    if p.idx < p.items.len() {
                        self.first_run_prompt = Some(p);
                    }
                }
                match res {
                    Ok((msg, pid)) => {
                        self.notice = msg;
                        self.reload_library();
                        if let Some(p) = pid {
                            self.selected_id = Some(p.0);
                            if matches!(origin, ActionOrigin::Install | ActionOrigin::Update)
                                && let Some(row) = self.rows.iter().find(|r| r.entry.id == p.0).cloned()
                            {
                                match backend::load_first_run_info(&row.entry.root) {
                                    Ok(info) if !info.actions.is_empty() => {
                                        let is_update = origin == ActionOrigin::Update;
                                        match crate::first_run::prepare_disclosures(
                                            &self.paths,
                                            p.0,
                                            &row.entry.root,
                                            &info.active_dir,
                                            &info.product_id,
                                            &info.version,
                                            &info.files,
                                            &info.actions,
                                            is_update,
                                        ) {
                                            Ok(items) if !items.is_empty() => {
                                                self.first_run_prompt = Some(FirstRunPrompt {
                                                    placement_id: p.0,
                                                    logical_root: row.entry.root,
                                                    info,
                                                    items,
                                                    idx: 0,
                                                    consented: false,
                                                    scroll: std::cell::Cell::new(0),
                                                    max_scroll: std::cell::Cell::new(0),
                                                });
                                            }
                                            Ok(_) => {}
                                            Err(e) => {
                                                self.notice = format!(
                                                    "{} (first-run warning: {e:#})",
                                                    self.notice
                                                );
                                            }
                                        }
                                        self.reload_library();
                                    }
                                    Ok(_) => {}
                                    Err(e) => {
                                        self.notice = format!("{} (first-run load failed: {e:#})", self.notice);
                                    }
                                }
                            }
                        }
                        if matches!(self.start_mode, StartMode::NotifyPlan(_)) {
                            self.page = Page::Library;
                        }
                    }
                    Err(e) => self.notice = e,
                }
            }
        }
        self.request_redraw();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => {
                if !self.busy {
                    el.exit();
                }
            }
            WindowEvent::Resized(size) => {
                self.win_w = (size.width as f32 / self.scale).max(1.);
                self.win_h = (size.height as f32 / self.scale).max(1.);
                if let (Some(surface), Some(w), Some(h)) = (
                    self.surface.as_mut(),
                    std::num::NonZeroU32::new(size.width),
                    std::num::NonZeroU32::new(size.height),
                ) {
                    let _ = surface.resize(w, h);
                }
                self.shrink_font_scratch();
                self.request_redraw();
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale = scale_factor as f32;
                self.shrink_font_scratch();
                self.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = (position.x as f32 / self.scale, position.y as f32 / self.scale);
                self.request_redraw();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let hit = self
                    .buttons
                    .iter()
                    .rev()
                    .find(|(_, b)| {
                        self.mouse.0 >= b.x
                            && self.mouse.0 < b.x + b.w
                            && self.mouse.1 >= b.y
                            && self.mouse.1 < b.y + b.h
                    })
                    .map(|(a, _)| *a);
                if state == ElementState::Pressed {
                    self.down = hit;
                } else {
                    if let Some(a) = hit
                        && self.down == Some(a)
                    {
                        self.dispatch(a);
                    }
                    self.down = None;
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let step = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y.round() as isize * 3,
                    MouseScrollDelta::PixelDelta(p) => -(p.y / 24.).round() as isize,
                };
                if let Some(fr) = &mut self.first_run_prompt {
                    let next = fr
                        .scroll
                        .get()
                        .saturating_add_signed(step)
                        .min(fr.max_scroll.get());
                    fr.scroll.set(next);
                } else if self.page == Page::Update && self.update_tab == UpdateTab::ReleaseNotes {
                    self.notes_scroll = self.notes_scroll.saturating_add_signed(step);
                } else if self.page == Page::Update && self.update_tab == UpdateTab::Versions {
                    self.picker_scroll = self.picker_scroll.saturating_add_signed(step);
                }
                self.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
                    if self.first_run_prompt.is_some() {
                        self.dispatch(Act::FirstRunDismiss);
                    } else {
                        self.dispatch(Act::Back);
                    }
                } else if let Some(fr) = &mut self.first_run_prompt {
                    let cur = fr.scroll.get();
                    let max_s = fr.max_scroll.get();
                    let next = match event.logical_key {
                        Key::Named(NamedKey::ArrowDown) => cur.saturating_add(1).min(max_s),
                        Key::Named(NamedKey::ArrowUp) => cur.saturating_sub(1),
                        Key::Named(NamedKey::PageDown) => cur.saturating_add(10).min(max_s),
                        Key::Named(NamedKey::PageUp) => cur.saturating_sub(10),
                        _ => cur,
                    };
                    fr.scroll.set(next);
                    self.request_redraw();
                } else if self.page == Page::Update && self.remove_target.is_none() {
                    match event.logical_key {
                        Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) => {
                            let nav = if matches!(event.logical_key, Key::Named(NamedKey::ArrowLeft)) {
                                unuit_ui::tab_sheet::TabNav::Prev
                            } else {
                                unuit_ui::tab_sheet::TabNav::Next
                            };
                            if let Some(next_i) = unuit_ui::tab_sheet::navigate(
                                3,
                                Some(self.update_tab.index()),
                                nav,
                                |i| self.update_tab_enabled(i),
                            ) {
                                self.dispatch(Act::SelectUpdateTab(UpdateTab::from_index(next_i)));
                            }
                        }
                        Key::Named(NamedKey::ArrowDown) if self.update_tab == UpdateTab::ReleaseNotes => {
                            self.notes_scroll += 1;
                            self.request_redraw();
                        }
                        Key::Named(NamedKey::ArrowUp) if self.update_tab == UpdateTab::ReleaseNotes => {
                            self.notes_scroll = self.notes_scroll.saturating_sub(1);
                            self.request_redraw();
                        }
                        Key::Named(NamedKey::PageDown) if self.update_tab == UpdateTab::ReleaseNotes => {
                            self.notes_scroll += 10;
                            self.request_redraw();
                        }
                        Key::Named(NamedKey::PageUp) if self.update_tab == UpdateTab::ReleaseNotes => {
                            self.notes_scroll = self.notes_scroll.saturating_sub(10);
                            self.request_redraw();
                        }
                        Key::Named(NamedKey::ArrowDown) if self.update_tab == UpdateTab::Versions => {
                            self.picker_scroll += 1;
                            self.request_redraw();
                        }
                        Key::Named(NamedKey::ArrowUp) if self.update_tab == UpdateTab::Versions => {
                            self.picker_scroll = self.picker_scroll.saturating_sub(1);
                            self.request_redraw();
                        }
                        _ => {}
                    }
                }
            }
            WindowEvent::RedrawRequested => self.render(),
            _ => {}
        }
    }
}

pub fn run(start_mode: StartMode) -> Result<()> {
    let el = EventLoop::<Event>::with_user_event().build()?;
    let proxy = el.create_proxy();
    let ipc_stop = Arc::new(AtomicBool::new(false));
    let ipc_blocked = Arc::new(AtomicBool::new(false));
    let mut ipc_warn = None;
    if let Ok(paths) = UserPaths::from_env() {
        let stop_c = ipc_stop.clone();
        let blocked_c = ipc_blocked.clone();
        let proxy_c = proxy.clone();
        if let Err(e) = crate::ipc::spawn_server(paths, stop_c, move |uri| {
            let blocked = blocked_c.load(Ordering::Relaxed);
            let _ = proxy_c.send_event(Event::OpenUri(uri));
            !blocked
        }) {
            ipc_warn = Some(format!("IPC unavailable: {e:#}"));
        }
    }
    let mut app = DesktopApp::new(start_mode, proxy, ipc_blocked)?;
    if let Some(w) = ipc_warn {
        app.notice = w;
    }
    el.run_app(&mut app)?;
    ipc_stop.store(true, Ordering::Relaxed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use unuit_ui::tab_sheet::{TabNav, TabSheetLayout, TabSheetSpec, navigate};

    #[test]
    fn tab_sheet_snaps_across_fractional_scales() {
        let b = area(44., 182., 912., 400.);
        let spec = TabSheetSpec {
            tab_height: 36.,
            border_width: 1.,
            sheet_top_radius: 10.,
            sheet_bottom_radius: 12.,
            ear_radius: 8.,
            active_ear_radius: 9.,
            min_tab_width: 96.,
            ..TabSheetSpec::default()
        };
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let layout = TabSheetLayout::compute_snapped(b, 3, Some(1), spec, scale)
                .expect("layout");
            let ears = layout.ears();
            for pair in ears.windows(2) {
                assert_eq!(pair[0].hit.right(), pair[1].hit.x, "scale={scale}");
            }
            assert_eq!(ears[0].hit.x, layout.sheet().x);
            assert_eq!(ears[2].hit.right(), layout.sheet().right());
        }
        assert_eq!(navigate(3, Some(0), TabNav::Next, |i| i != 2), Some(1));
        assert_eq!(navigate(3, Some(1), TabNav::Next, |i| i != 2), Some(0));
        assert_eq!(navigate(3, Some(0), TabNav::Prev, |i| i != 2), Some(1));
    }
}
