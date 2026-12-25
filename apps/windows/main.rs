#![windows_subsystem = "windows"]
use anyhow::{Context, Result, ensure};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use un_packagemanager::catalog::LaunchMode;
use un_packagemanager::channels::{self, Channel};
use un_packagemanager::language;
use un_packagemanager::portable::{self, Manifest, Offer, Source};
use un_packagemanager::self_update as manager;
use unuit::{
    Bounds, area,
    layout::{RowWindow, SplitRule},
    widgets::Tone,
};
use unuit_ui::{
    Field, Mode,
    commands::{Catalog as CommandCatalog, Entry as CommandEntry, State as GateState},
    software::{Fonts, PixelGrid},
    standard::{Prepared, Surface},
};
use winit::{
    application::ApplicationHandler,
    event::{ElementState, Ime, MouseButton, WindowEvent as E},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{Key, ModifiersState, NamedKey as N},
    window::{CursorIcon, Window, WindowId},
};
#[path = "center/clipboard.rs"]
mod clipboard;
#[path = "center/folder.rs"]
mod folder;
#[path = "center/origin_windows.rs"]
mod origin;
include!("placement.rs");
mod media;
mod notify_shell;
mod paint;
use paint::*;
use unpm_engine::feed::{FeedState, ProductFeed as EngineProductFeed, apply_product_feed};
use unpm_engine::sanitize::https_url_ok;
type ProductFeed = EngineProductFeed<Offer>;
trait FeedStateExt {
    fn tone(self, has_candidate: bool) -> Tone;
}
impl FeedStateExt for FeedState {
    fn tone(self, has_candidate: bool) -> Tone {
        match self {
            Self::Unverified => Tone::Unverified,
            Self::Checking => Tone::Working,
            Self::Failed => Tone::Warning,
            Self::Ready if has_candidate => Tone::Good,
            Self::Ready => Tone::Neutral,
        }
    }
}
fn open_https_url(url: &str) -> Result<()> {
    ensure!(https_url_ok(url), "invalid HTTPS URL");
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SHOW_WINDOW_CMD};
    use windows::core::HSTRING;
    let op = HSTRING::from("open");
    let target = HSTRING::from(url);
    let ret = unsafe { ShellExecuteW(None, &op, &target, None, None, SHOW_WINDOW_CMD(1)) };
    ensure!((ret.0 as isize) > 32, "failed to open browser");
    Ok(())
}
const HISTORY_CAP: usize = 32;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Catalog,
    Library,
    Update,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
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
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Act {
    Language,
    Catalog,
    Library,
    Product(usize),
    Prev,
    Next,
    Open,
    Search,
    Clear,
    Row(u32),
    Star(u32),
    Pin(u32),
    Launch(u32),
    Review(u32),
    Accept(u32),
    Ack,
    Back,
    Reload,
    SetChannel(Channel),
    Recommended,
    Details,
    Copy,
    Register,
    ChangeFolder,
    Forget(u32),
    PathPage(usize),
    Confirm,
    Cancel,
    Turn(bool),
    PathInfo(u32),
    CopyPath(u32),
    OpenFolder(u32),
    OpenReleaseNotes,
    OpenVersionPicker,
    SelectUpdateTab(UpdateTab),
    SelectVersion(usize),
    OpenUrlReleases,
    OpenUrlHomepage,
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
    Install,
    Photo,
    ManagerUpdate,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ActionOrigin {
    Install,
    Update,
    FirstRun,
    Other,
}
enum Completion {
    Wake,
    OpenUri(unpm_engine::ipc::UnpmUri),
    SelfUpdated(semver::Version),
    Manager(u64, Result<Option<manager::Asset>, String>),
    Switched(Result<(), String>),
    Catalog(Result<Vec<un_packagemanager::catalog::Entry>, String>, bool),
    Images(u64, String, media::Art, Option<String>),
    Action(ActionOrigin, std::result::Result<(String, Option<u32>), String>),
    Progress(portable::TransferProgress),
    ProductFeed(String, u64, std::result::Result<Vec<Offer>, String>),
}
fn verify_offer(src: &Source, expected: &Offer) -> Result<()> {
    ensure!(
        src.offers_for(&expected.policy.id)?
            .iter()
            .any(|o| o.policy == expected.policy
                && o.version == expected.version
                && o.tag == expected.tag
                && o.prerelease == expected.prerelease
                && o.sha256() == expected.sha256()),
        crate::language::msg(crate::language::Msg::ManagerReleaseChangedRefreshAndTryAgain)
    );
    Ok(())
}
fn source() -> Result<Source> {
    #[cfg(feature = "rehearsal")]
    {
        let profile = PathBuf::from(std::env::var_os("LOCALAPPDATA").context(
            crate::language::msg(crate::language::Msg::ManagerMissingTestProfile),
        )?);
        ensure!(
            profile.is_absolute() && profile.join("atelier-v1.trial").is_file(),
            crate::language::msg(crate::language::Msg::ManagerAnIsolatedTestProfileIsRequired)
        );
        Ok(Source::Directory(profile.join("releases")))
    }
    #[cfg(not(feature = "rehearsal"))]
    Ok(Source::Github)
}
struct App {
    win: Option<Arc<Window>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    fonts: Option<[Fonts; 3]>,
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
    ack: bool,
    busy: bool,
    done: bool,
    notice: String,
    history: std::collections::VecDeque<String>,
    origin: Option<Arc<origin::Origin>>,
    bundled: Option<PathBuf>,
    details: bool,
    update_tab: UpdateTab,
    notes_scroll: usize,
    picker_scroll: usize,
    progress: Option<portable::TransferProgress>,
    cancel_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
    photo: bool,
    show_full_path: bool,
    win_w: f32,
    win_h: f32,
    list_scroll: usize,
    catalog_scroll: usize,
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
    self_installed: bool,
    first_run_prompt: Option<FirstRunPrompt>,
}
struct FirstRunPrompt {
    placement_id: u32,
    root: PathBuf,
    manifest: Manifest,
    items: Vec<un_packagemanager::first_run::PreparedFirstRun>,
    idx: usize,
    consented: bool,
    scroll: std::cell::Cell<usize>,
    max_scroll: std::cell::Cell<usize>,
}
#[cfg(feature = "rehearsal")]
fn trial_config(root: &Path) -> Result<()> {
    let port = std::net::UdpSocket::bind("127.0.0.1:0")?
        .local_addr()?
        .port();
    let config = root.join("config");
    std::fs::create_dir(&config)?;
    use std::io::Write;
    std::fs::File::create_new(config.join("unvet.toml"))?.write_all(
        std::fs::read_to_string(
            PathBuf::from(std::env::var_os("LOCALAPPDATA").context("profile")?).join("trial.toml"),
        )?
        .replace("PORT", &port.to_string())
        .as_bytes(),
    )?;
    Ok(())
}
fn launch(root: &Path) -> Result<()> {
    let manifest = Manifest::load(root)?;
    ensure!(
        LaunchMode::for_product(&manifest.id) == LaunchMode::Application,
        crate::language::msg(crate::language::Msg::ManagerStartTheServiceWithItsDedicated)
    );
    std::process::Command::new(root.join(manifest.executable()?))
        .current_dir(root)
        .env_remove("UNPM_LAUNCHER_V1")
        .env_remove("UNPM_ORIGIN_PID_V1")
        .env_remove("UNPM_ORIGIN_CREATED_V1")
        .spawn()?;
    Ok(())
}
fn font(latin: &str, jp: &str) -> Result<Fonts> {
    let dir = PathBuf::from(std::env::var_os("WINDIR").context("Windows fonts")?).join("Fonts");
    let face = |s: &str| -> Result<_> {
        Ok(ab_glyph::FontArc::try_from_vec(std::fs::read(
            dir.join(s),
        )?)?)
    };
    let mut f = Fonts::new(face(latin)?);
    match face(jp) {
        Ok(font) => {
            f.add_fallback(font);
            if f.missing("日本語あア").is_some() {
                language::set_fonts(false);
            }
        }
        Err(_) => language::set_fonts(false),
    }
    f.add_fallback(face("seguisym.ttf")?);
    let _ = f.ensure_color_emoji();
    Ok(f)
}
impl App {
    fn new(
        proxy: winit::event_loop::EventLoopProxy<Completion>,
        handoff_origin: Option<(u32, u64)>,
        initial_uri: Option<unpm_engine::ipc::UnpmUri>,
        ipc_blocked: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Self> {
        let fonts = [
            font("segoeui.ttf", "meiryo.ttc")?,
            font("seguisb.ttf", "meiryob.ttc")?,
            font("georgia.ttf", "meiryo.ttc")?,
        ];
        let dir = manager::launcher()?.parent().unwrap().to_owned();

        let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA")?)
            .join("UNPackageManager");
        ensure!(
            base.is_absolute(),
            crate::language::msg(crate::language::Msg::ManagerInvalidLibraryPath)
        );
        let source = source()?;
        let mut recovery_notes = Vec::new();
        if !language::diagnostic().is_empty() {
            recovery_notes.push(language::diagnostic());
        }
        for (path, result) in portable::recover_all()? {
            let result = result.and_then(|_| {
                if path.join(portable::META).try_exists()? {
                    let m = inspect(&path)?;
                    Index::register(&base, &path, &m)?;
                }
                Ok(())
            });
            recovery_notes.push(match result {
                Ok(()) => crate::language::format(
                    crate::language::Msg::RecoveryConfirmed,
                    &[("path", &display(&path).to_string())],
                ),
                Err(e) => crate::language::format(
                    crate::language::Msg::RecoveryPending,
                    &[
                        ("path", &display(&path).to_string()),
                        ("error", &format!("{:#}", e)),
                    ],
                ),
            });
        }
        if dir.join(".unpm-transaction").try_exists()? {
            portable::recover(&dir)?;
        }
        let bundled = dir.join(portable::META).try_exists()?;
        if bundled {
            ensure_binding(&base, &dir);
        }
        let id = if bundled {
            checked(&dir)?;
            portable::recover(&dir)?;
            let manifest = inspect(&dir)?;
            Some(Index::register(&base, &dir, &manifest)?)
        } else {
            None
        };
        let mut h = Self {
            win: None,
            surface: None,
            fonts: Some(fonts),
            page: if bundled {
                Page::Update
            } else if std::env::args_os().nth(1).is_some_and(|v| v == "--library") {
                Page::Library
            } else {
                Page::Catalog
            },
            base,
            pending: None,
            install_channel: Channel::Stable,
            manual: None,
            source,
            rows: vec![],
            selected: id,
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
            query: Field::default(),
            ack: false,
            busy: false,
            done: false,
            notice: recovery_notes.join(" / "),
            history: recovery_notes.into_iter().filter(|s| !s.is_empty()).collect(),
            origin: if bundled {
                let exe_name = Manifest::load(&dir)?.executable()?;
                handoff_origin
                    .or_else(manager::origin_hint)
                    .and_then(|(pid, ts)| origin::Origin::verify_handoff(&dir, &exe_name, pid, ts))
                    .or_else(|| origin::Origin::detect(&dir, &exe_name))
                    .map(Arc::new)
            } else {
                None
            },
            bundled: bundled.then(|| dir.canonicalize()).transpose()?,
            details: false,
            update_tab: UpdateTab::Overview,
            notes_scroll: 0,
            picker_scroll: 0,
            progress: None,
            cancel_flag: None,
            photo: false,
            show_full_path: false,
            win_w: W,
            win_h: H,
            list_scroll: 0,
            catalog_scroll: 0,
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
            self_installed: false,
            first_run_prompt: None,
        };
        h.self_installed = un_packagemanager::self_install::is_healthy_installed(&h.base);
        h.reload()?;
        let arg1 = std::env::args_os().nth(1);
        if !bundled {
            if h.pending_open_uri.is_some() || arg1.as_deref() == Some(std::ffi::OsStr::new("--catalog")) {
                h.page = Page::Catalog;
            } else if arg1.as_deref() == Some(std::ffi::OsStr::new("--library")) {
                h.page = Page::Library;
            } else {
                h.page = if !h.rows.is_empty() {
                    Page::Library
                } else {
                    Page::Catalog
                };
            }
        }
        h.sync_catalog(false)?;
        if bundled {
            h.refresh()?;
        } else if h.page == Page::Library {
            h.refresh_all_library_feeds(false)?;
        }
        if !cfg!(feature = "rehearsal") && std::env::var_os("UNPM_NO_AUTO_SELF_UPDATE").is_none() {
            let proxy = h.proxy.clone();
            let _ = std::thread::Builder::new().spawn(move || {
                if let Ok(Some(v)) = manager::auto_stage_and_activate() {
                    let _ = proxy.send_event(Completion::SelfUpdated(v));
                }
            });
        }
        Ok(h)
    }
    fn shrink_font_scratch(&mut self) {
        if let Some(fonts) = &mut self.fonts {
            for f in fonts.iter_mut() {
                f.shrink_scratch();
            }
        }
    }
    fn update_tab_enabled(&self, idx: usize) -> bool {
        if self.busy {
            return false;
        }
        match UpdateTab::from_index(idx) {
            UpdateTab::Overview => true,
            UpdateTab::Versions => self.gate_state(Act::OpenVersionPicker) == GateState::Ready,
            UpdateTab::ReleaseNotes => self.gate_state(Act::OpenReleaseNotes) == GateState::Ready,
        }
    }
    fn focus_uri_product(&mut self, uri: &unpm_engine::ipc::UnpmUri) {
        let id = uri.product_id();
        if let Some(pos) = self.shelf.entries.iter().position(|e| e.product.id == id) {
            self.page = Page::Catalog;
            self.product = pos;
            self.photo = false;
            self.details = false;
            self.update_tab = UpdateTab::Overview;
            self.shrink_font_scratch();
            self.load_art();
            if self.feed_state_for(id) == FeedState::Unverified {
                let _ = self.feed_for(id.to_owned());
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
        let id = if self.page == Page::Catalog {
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
    fn reload(&mut self) -> Result<()> {
        let mut rows = vec![];
        for entry in Index::load(&self.base)?.entries {
            if self
                .bundled
                .as_ref()
                .is_some_and(|root| root != &entry.path)
            {
                continue;
            }
            let check = (|| -> Result<_> {
                let m = inspect(&entry.path)?;
                ensure!(
                    m.id == entry.product
                        && m.version == entry.version
                        && m.executable_digest()? == entry.digest,
                    crate::language::msg(crate::language::Msg::ManagerVersionChangedRegisterAgain)
                );
                Ok((m, channels::load(&entry.path)?))
            })();
            let (manifest, channel, problem) = match check {
                Ok((m, c)) => (Some(m), c, None),
                Err(e) => (None, Channel::Stable, Some(format!("{e:#}"))),
            };
            let update = self
                .feeds
                .get(&entry.product)
                .is_some_and(|f| {
                    f.state == FeedState::Ready
                        && problem.is_none()
                        && channels::candidate(&f.offers, Some(&entry.version), channel).is_some()
                });
            let first_run_attention = un_packagemanager::first_run::attention_status(
                &self.base,
                entry.id,
                &entry.path,
                &entry.product,
                &entry.version.to_string(),
            )
            .map(|v| v.len())
            .map_err(|e| format!("{e:#}"));
            rows.push(Install {
                name: label(&entry.path),
                entry,
                manifest,
                channel,
                problem,
                update,
                first_run_attention,
            });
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
            self.sync();
        }
        Ok(())
    }
    fn install_offer(&self) -> Option<&Offer> {
        let id = self.catalog_id();
        let offers = self.offers_for_product(id);
        offers.get(channels::candidate(offers, None, self.install_channel)?)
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
    fn active_feed_error(&self) -> Option<&str> {
        let id = if self.page == Page::Catalog {
            self.catalog_id()
        } else {
            self.row().map_or(self.feed_id.as_str(), |r| r.product.as_str())
        };
        if id == manager::ID {
            self.manager_error.as_deref()
        } else {
            self.feeds.get(id).and_then(|f| f.error.as_deref())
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
    #[allow(dead_code)]
    fn status(&self) -> &'static str {
        let id = if self.page == Page::Catalog {
            self.catalog_id()
        } else {
            self.row().map_or(self.feed_id.as_str(), |r| r.product.as_str())
        };
        self.status_for(id)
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
        match act {
            Reload => {
                let any_checking = if self.page == Page::Catalog {
                    self.feed_state_for(self.catalog_id()) == FeedState::Checking
                        || self.shelf.loading
                } else {
                    self.feeds.values().any(|f| f.state == FeedState::Checking)
                };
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
                } else if self.page == Page::Catalog
                    && has_offer
                    && (self.catalog_id() == manager::ID || self.current().is_none())
                {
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
                } else if !self.ack {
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
            Review(id) | Pin(id) | OpenFolder(id) => match self.rows.iter().find(|r| r.id == id) {
                Some(r) if r.problem.is_none() => GateState::Ready,
                Some(_) => GateState::Disabled(
                    crate::language::msg(crate::language::Msg::ViewInstallationUnavailable)
                        .into(),
                ),
                None => GateState::Disabled(
                    crate::language::msg(crate::language::Msg::ManagerNoInstallation).into(),
                ),
            },
            SelectUpdateTab(tab) => match tab {
                UpdateTab::Overview => GateState::Ready,
                UpdateTab::Versions => self.gate_state(OpenVersionPicker),
                UpdateTab::ReleaseNotes => self.gate_state(OpenReleaseNotes),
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
            OpenVersionPicker | Recommended => {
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
            OpenUrlHomepage => {
                if self
                    .current()
                    .and_then(|e| e.product.homepage.as_deref())
                    .is_some_and(https_url_ok)
                {
                    GateState::Ready
                } else {
                    GateState::Disabled("".into())
                }
            }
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
            entries.push(CommandEntry::new(Act::Pin(id), "pin", ()));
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
        if self.selected != Some(id) {
            self.show_full_path = false;
        }
        self.selected = Some(id);
        self.feed_id = product.clone();
        if self.page == Page::Library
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
        if !matches!(a, Details | Copy) {
            self.notice.clear()
        }
        if a != Search {
            self.query.blur();
        }
        self.focus = None;
        if matches!(a, Launch(_) | Review(_) | Accept(_) | SetChannel(_) if self.page!=Page::Catalog)
        {
            let r = self.row().context(crate::language::msg(
                crate::language::Msg::ManagerNoInstallation,
            ))?;
            ensure!(
                Index::load(&self.base)?.entries.iter().any(|e| e.id == r.id
                    && e.product == r.product
                    && e.path == r.path
                    && e.version == r.version
                    && e.digest == r.digest),
                crate::language::msg(
                    crate::language::Msg::ManagerRegistrationChangedRefreshAndTryAgain
                )
            );
        }
        match a {
            Language => unreachable!(),
            Catalog => {
                self.page = Page::Catalog;
                self.browse(self.product)?;
            }
            Product(i) => self.browse(i)?,
            Prev => self.browse_step(false),
            Next => self.browse_step(true),
            Open | Library => {
                if a == Open {
                    let target = self.catalog_id().to_owned();
                    if let Some(id) = self.rows.iter().find(|r| r.product == target).map(|r| r.id) {
                        if !self.hits().contains(&id) {
                            self.query.clear();
                            self.sync();
                        }
                        self.selected = Some(id);
                    }
                }
                self.page = Page::Library;
                self.refresh_all_library_feeds(false)?;
            }
            Row(id) | Star(id) => self.select(id),
            Clear => {
                self.query.clear();
                self.sync();
                self.focus = Some(Search)
            }
            Search => self.focus = Some(Search),
            Reload => {
                if self.page == Page::Catalog {
                    self.sync_catalog(true)?;
                    self.refresh()?;
                } else if self.page == Page::Library {
                    self.refresh_all_library_feeds(true)?;
                } else {
                    self.refresh()?;
                }
                self.reload()?;
                self.done = false;
            }
            SetChannel(c) => {
                if self.page == Page::Catalog {
                    self.install_channel = c
                } else {
                    let r = self.row().context(crate::language::msg(
                        crate::language::Msg::ManagerNoInstallation,
                    ))?;
                    validate(r)?;
                    channels::save(&r.path, c)?;
                    self.reload()?;
                }
                self.manual = None;
                self.ack = false;
                self.done = false;
                self.update_tab = UpdateTab::Overview;
                self.shrink_font_scratch();
            }
            Recommended => {
                self.manual = None;
                self.ack = false;
                self.done = false;
            }
            SelectUpdateTab(tab) => {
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
            OpenReleaseNotes => {
                self.notes_scroll = 0;
                self.update_tab = UpdateTab::ReleaseNotes;
            }
            OpenVersionPicker => {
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
                    self.update_tab = UpdateTab::Overview;
                    self.shrink_font_scratch();
                }
            }
            OpenUrlReleases => {
                let url = if self.page == Page::Catalog {
                    self.current().map(|e| format!("https://github.com/{}/releases", e.repo))
                } else if let Some(r) = self.row() {
                    let repo = self
                        .candidate()
                        .map(|o| o.policy.repo.clone())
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
            OpenUrlHomepage => {
                if let Some(url) = self
                    .current()
                    .and_then(|e| e.product.homepage.as_deref())
                {
                    open_https_url(url)?;
                }
            }
            Pin(id) if self.selected == Some(id) => {
                let r = self.row().context(crate::language::msg(
                    crate::language::Msg::ManagerNoInstallation,
                ))?;
                validate(r)?;
                Index::edit(&self.base, &r.entry, false)?;
                self.reload()?
            }
            Launch(id) if self.selected == Some(id) => {
                let r = self.row().context(crate::language::msg(
                    crate::language::Msg::ManagerNoInstallation,
                ))?;
                validate(r)?.verify(&r.path)?;
                launch(&r.path)?;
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
                self.update_tab = UpdateTab::Overview;
                self.shrink_font_scratch();
                if self.feed_state_for(&pid) == FeedState::Unverified {
                    self.feed_for(pid)?;
                }
                self.ack = false;
                self.done = false;
            }
            Back => {
                if self.photo {
                    self.photo = false;
                    self.shrink_font_scratch();
                } else if self.bundled.is_some() {
                    el.exit()
                } else {
                    self.manual = None;
                    self.page = Page::Library;
                    self.update_tab = UpdateTab::Overview;
                    self.shrink_font_scratch();
                    self.sync();
                    self.ack = false;
                    self.done = false
                }
            }
            Photo => {
                self.photo = !self.photo;
                if !self.photo {
                    self.shrink_font_scratch();
                }
            }
            Details => {
                self.details = !self.details;
                if !self.details {
                    self.shrink_font_scratch();
                }
            }
            Copy => {
                use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
                if let RawWindowHandle::Win32(h) =
                    self.win.as_ref().unwrap().window_handle()?.as_raw()
                {
                    let text = if self.details {
                        self.details_text()
                    } else {
                        self.notice.clone()
                    };
                    clipboard::write(h.hwnd.get() as _, &text)?
                }
            }
            Ack => self.ack = !self.ack,
            ManagerUpdate => {
                ensure!(
                    self.page == Page::Catalog
                        && ((self.catalog_id() == manager::ID && !self.manager_fetching)
                            || (self.current().is_none() && self.cached_runtime.is_some())),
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
                let dir = self
                    .current()
                    .and_then(|e| e.product.platform.windows.as_ref())
                    .map(|p| p.directory.as_str())
                    .unwrap_or("");
                let path = self.default_install_path(dir)?;
                self.choose(path, false)?
            }
            ChangeFolder
                if matches!(self.pending.as_ref().map(|p| &p.intent), Some(Intent::New(_))) =>
            {
                let dir = self
                    .current()
                    .and_then(|e| e.product.platform.windows.as_ref())
                    .map(|p| p.directory.as_str())
                    .unwrap_or("");
                let initial = self
                    .pending
                    .as_ref()
                    .and_then(|p| p.path.parent())
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| self.default_install_root());
                if let Some(path) =
                    folder::choose(self.win.as_ref().unwrap(), false, dir, Some(initial.as_path()))?
                {
                    self.choose(path, false)?
                }
            }
            Register => {
                let apps = self.default_install_root();
                let initial = if apps.is_dir() {
                    Some(apps)
                } else {
                    std::env::var_os("USERPROFILE").map(PathBuf::from)
                };
                if let Some(path) =
                    folder::choose(self.win.as_ref().unwrap(), true, "", initial.as_deref())?
                {
                    self.choose(path, true)?
                }
            }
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
                self.pending = Some(Pending {
                    path: r.path.clone(),
                    page: 0,
                    intent: Intent::Forget(r.entry.clone()),
                    post_spec: Default::default(),
                    post_choice: Default::default(),
                    remove_opts: unpm_engine::uninstall::UninstallOptions::default(),
                    ledger_count,
                })
            }
            PathInfo(id) if self.selected == Some(id) => {
                self.show_full_path = !self.show_full_path;
            }
            CopyPath(id) if self.selected == Some(id) => {
                let r = self.row().context(crate::language::msg(
                    crate::language::Msg::ManagerNoInstallation,
                ))?;
                use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
                if let RawWindowHandle::Win32(h) =
                    self.win.as_ref().unwrap().window_handle()?.as_raw()
                {
                    clipboard::write(h.hwnd.get() as _, &display(&r.path))?;
                    self.record_notice(crate::language::msg(crate::language::Msg::ViewPathCopied));
                }
            }
            OpenFolder(id) if self.selected == Some(id) => {
                let r = self.row().context(crate::language::msg(
                    crate::language::Msg::ManagerNoInstallation,
                ))?;
                ensure!(
                    r.path.is_dir(),
                    crate::language::msg(crate::language::Msg::PlacementDestinationMissing)
                );
                std::process::Command::new("explorer.exe")
                    .arg(&r.path)
                    .spawn()?;
            }
            Turn(next) => {
                let hits = self.hits();
                let page = hits
                    .iter()
                    .position(|i| Some(*i) == self.selected)
                    .unwrap_or(0)
                    / 7;
                let index = if next {
                    page + 1
                } else {
                    page.saturating_sub(1)
                } * 7;
                if let Some(&id) = hits.get(index) {
                    self.select(id)
                }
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
                        0 => task.remove_opts.unregister = !task.remove_opts.unregister,
                        1 => task.remove_opts.remove_side_effects = !task.remove_opts.remove_side_effects,
                        2 => task.remove_opts.move_to_trash = !task.remove_opts.move_to_trash,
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
                            match un_packagemanager::first_run::record_declined(
                                &self.base,
                                p.placement_id,
                                &p.root,
                                &p.manifest,
                                &item.action,
                                &item.consent,
                            ) {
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
                    let base = self.base.clone();
                    let pid = p.placement_id;
                    let root = p.root.clone();
                    let manifest = p.manifest.clone();
                    p.idx += 1;
                    p.consented = false;
                    p.scroll.set(0);
                    if p.idx < p.items.len() {
                        self.first_run_prompt = Some(p);
                    }
                    self.spawn(ActionOrigin::FirstRun, move || {
                        let outcome = un_packagemanager::first_run::execute_action(
                            &base,
                            pid,
                            &root,
                            &manifest,
                            &item.action,
                            &item.consent,
                        )?;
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
                    match un_packagemanager::first_run::review_items(
                        &self.base,
                        row.id,
                        &row.path,
                        m,
                    ) {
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
                let report = un_packagemanager::self_install::install_self(&self.base, true, true)?;
                self.self_installed = true;
                let mut msg = crate::language::format(
                    crate::language::Msg::ViewSelfInstallDone,
                    &[("path", &display(&report.launcher_exe))],
                );
                if !report.legacy_references.is_empty() {
                    msg = format!("{msg} ({} legacy shortcuts preserved)", report.legacy_references.len());
                }
                self.record_notice(msg);
            }
            Confirm => self.confirm()?,
            Cancel => {
                self.pending = None;
                self.shrink_font_scratch();
            }
            Accept(id) if self.page == Page::Update && self.selected == Some(id) && self.ack => {
                let r = self
                    .row()
                    .context(crate::language::msg(
                        crate::language::Msg::ManagerNoInstallation,
                    ))?
                    .clone();
                let offer = self
                    .candidate()
                    .context(crate::language::msg(
                        crate::language::Msg::ManagerNoVersionToSelect,
                    ))?
                    .clone();
                let src = self.source.clone();
                let origin = self.origin.clone();
                ensure!(
                    origin.is_none()
                        || LaunchMode::for_product(&r.product) == LaunchMode::Application,
                    crate::language::msg(crate::language::Msg::ManagerStopTheServiceAndUpdateFrom)
                );
                if let Some(entry) = self.shelf.entries.iter().find(|e| e.product.id == r.product) {
                    unpm_engine::first_run::check_min_unpm(
                        entry.product.min_unpm().as_ref(),
                        &manager::current(),
                    )
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                }
                let base = self.base.clone();
                let rid = r.id;

                self.ack = false;
                self.spawn_with_progress(ActionOrigin::Update, move |cancel, on_progress| {
                    // R3-03: hold external placement lock for the entire update operation.
                    let _ext_lock = portable::placement_lock(&base, rid)?;
                    let expected = validate(&r)?;
                    verify_offer(&src, &offer)?;
                    ensure!(
                        channels::load(&r.path)? == r.channel,
                        crate::language::msg(crate::language::Msg::ManagerChannelChangedRefreshAndTryAgain)
                    );
                    let mut closed = false;
                    let result = portable::apply_with_shutdown_progress(
                        &r.path,
                        &expected,
                        &src,
                        &offer,
                        Some(cancel),
                        on_progress,
                        || {
                            ensure!(
                                channels::load(&r.path)? == r.channel
                                    && Index::load(&base)?.entries.iter().any(|e| e.id == r.id
                                        && e.product == r.product
                                        && e.path == r.path
                                        && e.version == r.version
                                        && e.digest == r.digest),
                                crate::language::msg(crate::language::Msg::ManagerChannelOrRegistrationChangedDuringReview)
                            );
                            if let Some(p) = origin {
                                closed = p.close()?
                            }
                            Ok(())
                        },
                    );
                    if let Err(e) = result {
                        if closed {
                            return match portable::resume_previous(&r.path, &expected, || {
                                launch(&r.path)
                            }) {
                                Ok(()) => Err(e.context(crate::language::msg(crate::language::Msg::ManagerRestartedThePreviousVersion))),
                                Err(f) => Err(e.context(crate::language::format(crate::language::Msg::AutoRecoveryFailed, &[("error", &format!("{:#}", f))]))),
                            };
                        }
                        return Err(e);
                    }
                    let new = Manifest::load(&r.path)?;
                    ensure!(new.version == offer.version, crate::language::msg(crate::language::Msg::ManagerInstalledVersionMismatch));
                    new.verify(&r.path)?;
                    let registered = Index::change(&base, |data| {
                        let current = data
                            .entries
                            .iter_mut()
                            .find(|e| {
                                e.path == r.path
                                    && e.product == r.product
                                    && e.version == r.version
                                    && e.digest == r.digest
                            })
                            .context(crate::language::msg(crate::language::Msg::ManagerUpdatedRegisterAgain))?;
                        current.version = new.version.clone();
                        current.digest = new.executable_digest()?.to_owned();
                        Ok(())
                    });
                    if closed {
                        launch(&r.path).context(crate::language::msg(crate::language::Msg::ManagerUpdatedButStartupFailed))?;
                    }
                    registered.context(crate::language::msg(crate::language::Msg::ManagerUpdatedButLibrarySyncFailed))?;
                    Ok((
                        if closed {
                            crate::language::msg(crate::language::Msg::ManagerUpdatedLaunchRequested)
                        } else {
                            crate::language::msg(crate::language::Msg::ManagerUpdatedFilesVerified)
                        }
                        .into(),
                        Some(rid),
                    ))
                })?;
            }
            _ => {}
        }
        Ok(())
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
        std::thread::Builder::new().spawn(move || {
            let mut emit = |p: portable::TransferProgress| {
                let _ = progress_proxy.send_event(Completion::Progress(p));
            };
            let _ = proxy.send_event(Completion::Action(
                origin,
                op(&cancel_worker, &mut emit).map_err(|e| format!("{e:#}")),
            ));
        })?;
        self.busy = true;
        self.progress = Some(portable::TransferProgress::Downloading { done: 0, total: 0 });
        self.cancel_flag = Some(cancel);
        self.record_notice(crate::language::msg(
            crate::language::Msg::ManagerVerifyingAndApplyingThePackageKeep,
        ));
        Ok(())
    }
}
#[cfg(test)]
mod ui_gate_tests {
    use super::*;
    use winit::event_loop::EventLoop;

    #[test]
    fn feed_state_distinguishes_unverified_checking_failed_and_ready() {
        assert_eq!(FeedState::Unverified.tone(false), Tone::Unverified);
        assert_eq!(FeedState::Checking.tone(false), Tone::Working);
        assert_eq!(FeedState::Failed.tone(false), Tone::Warning);
        assert_eq!(FeedState::Ready.tone(true), Tone::Good);
        assert_eq!(FeedState::Ready.tone(false), Tone::Neutral);
        let _ = std::mem::size_of::<EventLoop<Completion>>();
    }

    #[test]
    fn layout_primitives_snap_and_stack_cleanly() {
        let g = PixelGrid::new(1.5).unwrap();
        let a = g.snap(area(0., 0., 333.3, 100.));
        let b = g.snap(area(333.3, 0., 333.3, 100.));
        assert_eq!(a.right(), b.x);
        assert!(SplitRule::Stack(660).stacked(600.));
        assert!(!SplitRule::Stack(660).stacked(800.));
        let mut rw = RowWindow::new(12, 5, 0);
        rw.reveal(9);
        assert_eq!(rw.visible(), 5..10);
    }

    #[test]
    fn single_instance_detects_second_caller_and_signals_wake() {
        let unique = format!(
            "Local\\UNPM-Test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let primary = match single_instance::SingleInstance::acquire(&unique).unwrap() {
            single_instance::AcquireResult::Primary(p) => p,
            single_instance::AcquireResult::AlreadyRunning => panic!("expected primary"),
        };
        assert!(single_instance::is_running(&unique));
        assert!(matches!(
            single_instance::SingleInstance::acquire(&unique).unwrap(),
            single_instance::AcquireResult::AlreadyRunning
        ));
        let wait_res = unsafe {
            windows_sys::Win32::System::Threading::WaitForSingleObject(primary.event, 50)
        };
        assert_eq!(wait_res, windows_sys::Win32::Foundation::WAIT_OBJECT_0);
        drop(primary);
        assert!(!single_instance::is_running(&unique));
    }

    #[test]
    fn command_catalog_applies_gate_for_accept_and_history_bounds() {
        let mut history = std::collections::VecDeque::new();
        for i in 0..40 {
            let msg = format!("event-{i}");
            if history.len() >= HISTORY_CAP {
                history.pop_front();
            }
            history.push_back(msg);
        }
        assert_eq!(history.len(), HISTORY_CAP);
        assert_eq!(history.front().map(String::as_str), Some("event-8"));
        assert_eq!(history.back().map(String::as_str), Some("event-39"));

        let mut cat = CommandCatalog::new([
            CommandEntry::new(Act::Accept(1), "accept", ()),
            CommandEntry::new(Act::Reload, "reload", ()),
        ])
        .unwrap();
        let ack = false;
        let busy = false;
        cat.apply_gate(|id, _| {
            if busy {
                GateState::Running("working".into())
            } else if id == Act::Accept(1) && !ack {
                GateState::Disabled(
                    crate::language::msg(crate::language::Msg::ViewConfirmToEnable).into(),
                )
            } else {
                GateState::Ready
            }
        });
        assert!(!cat.is_ready(Act::Accept(1)));
        assert_eq!(
            cat.get(Act::Accept(1)).unwrap().state.reason(),
            Some(crate::language::msg(crate::language::Msg::ViewConfirmToEnable))
        );
        assert!(cat.is_ready(Act::Reload));
    }

    #[test]
    fn notify_cooldown_behavior() {
        let mut recs = std::collections::BTreeMap::new();
        assert!(notify_due_at(&recs, "un-agent-link", "1.0.1", 10_000));
        recs.insert(
            "un-agent-link".into(),
            NotifyRecord {
                version: "1.0.1".into(),
                notified_at: 10_000,
            },
        );
        assert!(!notify_due_at(
            &recs,
            "un-agent-link",
            "1.0.1",
            10_000 + NOTIFY_COOLDOWN_SECS - 1
        ));
        assert!(notify_due_at(
            &recs,
            "un-agent-link",
            "1.0.1",
            10_000 + NOTIFY_COOLDOWN_SECS
        ));
        assert!(notify_due_at(&recs, "un-agent-link", "1.0.2", 10_001));
        assert!(notify_due_at(&recs, "unvet", "1.0.1", 10_001));
    }

    #[test]
    fn per_product_feed_ignores_stale_generations() {
        let mut feeds = std::collections::HashMap::new();
        feeds.insert(
            "un-agent-link".into(),
            ProductFeed {
                seq: 2,
                state: FeedState::Checking,
                offers: vec![],
                error: None,
            },
        );
        feeds.insert(
            "unvet".into(),
            ProductFeed {
                seq: 1,
                state: FeedState::Checking,
                offers: vec![],
                error: None,
            },
        );
        assert!(!apply_product_feed(&mut feeds, "un-agent-link", 1, Ok(vec![])));
        assert_eq!(feeds["un-agent-link"].state, FeedState::Checking);
        assert!(apply_product_feed(&mut feeds, "un-agent-link", 2, Ok(vec![])));
        assert_eq!(feeds["un-agent-link"].state, FeedState::Ready);
        assert_eq!(feeds["unvet"].state, FeedState::Checking);
    }

    #[test]
    fn https_url_validation_strict() {
        assert!(https_url_ok("https://github.com/usagi/un-packagemanager/releases"));
        assert!(!https_url_ok("http://github.com/usagi/un-packagemanager"));
        assert!(!https_url_ok("file:///C:/Windows/System32/calc.exe"));
        assert!(!https_url_ok("javascript:alert(1)"));
        assert!(!https_url_ok("https://userinfo@github.com/"));
        let with_creds = ["https://", "u", ":", "p", "@github.com/"].concat();
        assert!(!https_url_ok(&with_creds));
        assert!(!https_url_ok("https://github.com/\nfoo"));
    }

    #[test]
    fn color_emoji_and_shrink_scratch_smoke() {
        let mut f = font("segoeui.ttf", "meiryo.ttc").expect("system UI font");
        let status = f.color_emoji_status();
        let _ = status.available();
        f.shrink_scratch();
    }

    #[test]
    fn update_tab_navigation_skips_disabled_tabs() {
        use unuit_ui::tab_sheet::{TabNav, navigate};
        assert_eq!(navigate(3, Some(0), TabNav::Next, |i| i != 2), Some(1));
        assert_eq!(navigate(3, Some(1), TabNav::Next, |i| i != 2), Some(0));
        assert_eq!(navigate(3, Some(0), TabNav::Prev, |i| i != 2), Some(1));
        assert_eq!(navigate(3, Some(2), TabNav::First, |i| i != 2), Some(0));
        assert_eq!(navigate(3, Some(0), TabNav::Last, |i| i != 2), Some(1));
    }
}
include!("events.rs");
mod single_instance {
    use anyhow::{Context, Result};
    use sha2::{Digest, Sha256};
    use std::path::Path;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0},
        System::Threading::{
            CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, OpenEventW, OpenMutexW,
            SetEvent, WaitForSingleObject,
        },
        UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow},
    };
    use winit::event_loop::EventLoopProxy;

    pub struct SingleInstance {
        mutex: HANDLE,
        pub event: HANDLE,
        stop: Arc<AtomicBool>,
    }
    unsafe impl Send for SingleInstance {}

    pub enum AcquireResult {
        Primary(SingleInstance),
        AlreadyRunning,
    }

    pub fn scope_name(kind: &str, path: &Path) -> String {
        let mut h = Sha256::new();
        h.update(path.to_string_lossy().to_ascii_lowercase().as_bytes());
        format!("Local\\UNPM-{kind}-{}", hex::encode(h.finalize()))
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn is_running(scope: &str) -> bool {
        const SYNCHRONIZE: u32 = 0x0010_0000;
        let mname = wide(&format!("{scope}-Mutex"));
        let h = unsafe { OpenMutexW(SYNCHRONIZE, 0, mname.as_ptr()) };
        if h.is_null() {
            false
        } else {
            unsafe { CloseHandle(h) };
            true
        }
    }

    impl SingleInstance {
        pub fn acquire(scope: &str) -> Result<AcquireResult> {
            let mname = wide(&format!("{scope}-Mutex"));
            let ename = wide(&format!("{scope}-Wake"));
            let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, mname.as_ptr()) };
            if mutex.is_null() {
                anyhow::bail!("CreateMutexW failed");
            }
            let err = unsafe { GetLastError() };
            if err == ERROR_ALREADY_EXISTS {
                unsafe {
                    AllowSetForegroundWindow(ASFW_ANY);
                    let ev = OpenEventW(EVENT_MODIFY_STATE, 0, ename.as_ptr());
                    if !ev.is_null() {
                        SetEvent(ev);
                        CloseHandle(ev);
                    }
                    CloseHandle(mutex);
                }
                return Ok(AcquireResult::AlreadyRunning);
            }
            let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, ename.as_ptr()) };
            if event.is_null() {
                unsafe { CloseHandle(mutex) };
                anyhow::bail!("CreateEventW failed");
            }
            Ok(AcquireResult::Primary(Self {
                mutex,
                event,
                stop: Arc::new(AtomicBool::new(false)),
            }))
        }

        pub fn spawn_wake_listener(&self, proxy: EventLoopProxy<super::Completion>) -> Result<()> {
            let handle = self.event as usize;
            let stop = self.stop.clone();
            std::thread::Builder::new()
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let res = unsafe { WaitForSingleObject(handle as HANDLE, 200) };
                        if res == WAIT_OBJECT_0 && !stop.load(Ordering::Relaxed) {
                            let _ = proxy.send_event(super::Completion::Wake);
                        }
                    }
                })
                .context("spawn wake listener")?;
            Ok(())
        }
    }

    impl Drop for SingleInstance {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            unsafe {
                CloseHandle(self.event);
                CloseHandle(self.mutex);
            }
        }
    }
}
const NOTIFY_COOLDOWN_SECS: u64 = 86_400;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
struct NotifyRecord {
    version: String,
    notified_at: u64,
}

fn ensure_binding(base: &Path, dir: &Path) {
    let meta_path = dir.join(portable::META);
    let Ok(meta) = std::fs::symlink_metadata(&meta_path) else {
        return;
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() >= 65_536 {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return;
        }
    }
    let Ok(bytes) = std::fs::read(&meta_path) else {
        return;
    };
    let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return;
    };
    let Some(id) = doc["id"].as_str() else {
        return;
    };
    if id == portable::PRODUCT || id.is_empty() {
        return;
    }
    let binding_v2 = base.join("catalog-v2").join(format!("binding-{id}.json"));
    let binding_v1 = base.join("catalog-v1").join(format!("binding-{id}.json"));
    if !binding_v2.is_file() && !binding_v1.is_file() {
        let _ = un_packagemanager::store::Store::open(base).and_then(|s| s.refresh());
    }
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn notify_due_at(
    records: &std::collections::BTreeMap<String, NotifyRecord>,
    product: &str,
    version: &str,
    now_secs: u64,
) -> bool {
    match records.get(product) {
        None => true,
        Some(r) if r.version != version => true,
        Some(r) => now_secs.saturating_sub(r.notified_at) >= NOTIFY_COOLDOWN_SECS,
    }
}

fn load_notify_records(base: &Path) -> std::collections::BTreeMap<String, NotifyRecord> {
    let path = base.join("notify-v1.json");
    let Ok(bytes) = std::fs::read(path) else {
        return Default::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn notify_due(base: &Path, product: &str, version: &str) -> bool {
    if std::env::var_os("UNPM_NOTIFY_FORCE").is_some() {
        return true;
    }
    let records = load_notify_records(base);
    notify_due_at(&records, product, version, now_unix_secs())
}

fn record_notified(base: &Path, product: &str, version: &str) {
    let mut records = load_notify_records(base);
    records.insert(
        product.to_owned(),
        NotifyRecord {
            version: version.to_owned(),
            notified_at: now_unix_secs(),
        },
    );
    if std::fs::create_dir_all(base).is_err() {
        return;
    }
    let Ok(data) = serde_json::to_vec_pretty(&records) else {
        return;
    };
    let Ok(mut tmp) = tempfile::NamedTempFile::new_in(base) else {
        return;
    };
    use std::io::Write;
    if tmp.write_all(&data).is_ok() && tmp.as_file().sync_all().is_ok() {
        let _ = tmp.persist(base.join("notify-v1.json"));
    }
}

fn peek_notify_offer(base: &Path) -> Result<Option<(Manifest, Vec<Offer>, usize)>> {
    let dir = manager::launcher()?.parent().context("missing launcher directory")?.to_owned();
    if !dir.join(portable::META).try_exists()? {
        return Ok(None);
    }
    ensure_binding(base, &dir);
    let manifest = inspect(&dir)?;
    let channel = channels::load(&dir)?;
    if channel == Channel::Manual {
        return Ok(None);
    }
    let offers = source()?.offers_for(&manifest.id)?;
    let Some(idx) = channels::candidate(&offers, Some(&manifest.version), channel) else {
        return Ok(None);
    };
    let Some(best) = offers.get(idx) else {
        return Ok(None);
    };
    let ver = best.version.to_string();
    if !notify_due(base, &manifest.id, &ver) {
        return Ok(None);
    }
    Ok(Some((manifest, offers, idx)))
}

fn verify_bundled_launcher(dir: &Path, exe: &Path) -> Result<()> {
    ensure!(
        exe.file_name() == Some(std::ffi::OsStr::new(portable::MANAGER)),
        "unexpected launcher filename: {}",
        exe.display()
    );
    let manifest = Manifest::load(dir)?;
    let expected = manifest
        .files
        .get(portable::MANAGER)
        .context("bundled manifest missing manager digest")?;
    let actual = portable::hash(exe)?;
    ensure!(
        actual.eq_ignore_ascii_case(expected),
        "bundled launcher digest mismatch"
    );
    Ok(())
}

fn show_error_dialog(err: &anyhow::Error) {
    let msg: Vec<_> = format!("{err:#}\0").encode_utf16().collect();
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
            std::ptr::null_mut(),
            msg.as_ptr(),
            std::ptr::null(),
            16,
        );
    }
}

fn validate_review_or_notify_args(args: &[String]) -> Option<Option<(u32, u64)>> {
    let flag = args.first().map(String::as_str)?;
    if matches!(flag, "--notify-if-available" | "--notify-popup") {
        if args.len() != 1 {
            eprintln!("usage: un-packagemanager {flag}");
            std::process::exit(2);
        }
        return Some(None);
    }
    if flag == "--review-update" {
        let handoff = match args {
            [f] if f == "--review-update" => None,
            [f, k1, v1, k2, v2]
                if f == "--review-update"
                    && k1 == "--origin-pid"
                    && k2 == "--origin-created" =>
            {
                let (Ok(pid), Ok(ts)) = (v1.parse::<u32>(), v2.parse::<u64>()) else {
                    eprintln!("usage: un-packagemanager --review-update [--origin-pid <pid> --origin-created <filetime>]");
                    std::process::exit(2);
                };
                if pid == 0 {
                    eprintln!("usage: un-packagemanager --review-update [--origin-pid <pid> --origin-created <filetime>]");
                    std::process::exit(2);
                }
                Some((pid, ts))
            }
            _ => {
                eprintln!("usage: un-packagemanager --review-update [--origin-pid <pid> --origin-created <filetime>]");
                std::process::exit(2);
            }
        };
        return Some(handoff);
    }
    None
}

fn run_notify_host(base: &Path, hide_on_blur: bool) -> Result<()> {
    let dir = manager::launcher()?.parent().unwrap().to_owned();
    if !dir.join(portable::META).try_exists()? {
        return Ok(());
    }
    let Some((manifest, offers, idx)) = peek_notify_offer(base)? else {
        return Ok(());
    };
    let canon = dir.canonicalize().unwrap_or_else(|_| dir.clone());
    let main_scope = single_instance::scope_name("Bundled", &canon);
    if single_instance::is_running(&main_scope) {
        return Ok(());
    }
    let notify_scope = single_instance::scope_name("BundledNotify", &canon);
    let instance = match single_instance::SingleInstance::acquire(&notify_scope)? {
        single_instance::AcquireResult::Primary(p) => p,
        single_instance::AcquireResult::AlreadyRunning => return Ok(()),
    };
    let target_ver = offers[idx].version.to_string();
    if !notify_due(base, &manifest.id, &target_ver) || single_instance::is_running(&main_scope) {
        return Ok(());
    }
    let origin_guard = manifest.executable().ok().and_then(|exe_name| {
        manager::origin_hint()
            .and_then(|(pid, ts)| origin::Origin::verify_handoff(&dir, &exe_name, pid, ts))
            .or_else(|| origin::Origin::detect(&dir, &exe_name))
    });
    let origin_id = origin_guard.as_ref().and_then(origin::Origin::identity);
    let offer = &offers[idx];
    let product_name = un_packagemanager::store::Store::open(base)
        .ok()
        .and_then(|s| s.cached().ok())
        .and_then(|entries| {
            entries
                .into_iter()
                .find(|e| e.product.id == manifest.id)
                .map(|e| e.product.name)
        })
        .unwrap_or_else(|| manifest.id.clone());
    let spec = notify_shell::NotifySpec {
        product_id: manifest.id.clone(),
        product_name,
        repo: Some(offer.policy.repo.clone()),
        installed_version: manifest.version.to_string(),
        target_version: target_ver.clone(),
        prerelease: offer.prerelease,
        megabytes: offer.megabytes(),
        published_at: offer.published_at.clone(),
        notes_body: offer.body.clone(),
    };
    let mut ui_font = font("segoeui.ttf", "meiryo.ttc")?;
    let base_cb = base.to_path_buf();
    let pid_cb = manifest.id.clone();
    let ver_cb = target_ver;
    let outcome = notify_shell::run_notify_popup(
        &spec,
        notify_shell::NotifyHostConfig {
            hide_on_blur,
            width: 480,
        },
        &mut ui_font,
        paint::branded_window(),
        None,
        move || record_notified(&base_cb, &pid_cb, &ver_cb),
    )?;
    if outcome.decision == notify_shell::NotifyDecision::ReviewUpdate {
        let launch_res = (|| -> Result<()> {
            let launcher_exe = manager::launcher()?;
            verify_bundled_launcher(&dir, &launcher_exe)?;
            drop(instance);
            let mut cmd = std::process::Command::new(launcher_exe);
            cmd.env_remove("UNPM_LAUNCHER_V1")
                .env_remove("UNPM_ORIGIN_PID_V1")
                .env_remove("UNPM_ORIGIN_CREATED_V1")
                .arg("--review-update");
            if let Some((pid, ts)) = origin_id {
                cmd.arg("--origin-pid")
                    .arg(pid.to_string())
                    .arg("--origin-created")
                    .arg(ts.to_string());
            }
            cmd.spawn()
                .context("failed to launch update review window")?;
            Ok(())
        })();
        if let Err(e) = launch_res {
            show_error_dialog(&e);
            drop(origin_guard);
            return Err(e);
        }
    }
    drop(origin_guard);
    Ok(())
}

fn run(
    handoff_origin: Option<(u32, u64)>,
    initial_uri: Option<(String, unpm_engine::ipc::UnpmUri)>,
) -> Result<()> {
    let dir = manager::launcher()?.parent().unwrap().to_owned();
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA")?)
        .join("UNPackageManager");
    let bundled = dir.join(portable::META).try_exists()?;
    let scope = if bundled {
        let canon = dir.canonicalize().unwrap_or(dir);
        single_instance::scope_name("Bundled", &canon)
    } else {
        single_instance::scope_name("Standalone", &base)
    };
    let instance = match single_instance::SingleInstance::acquire(&scope)? {
        single_instance::AcquireResult::Primary(p) => p,
        single_instance::AcquireResult::AlreadyRunning => {
            if let Some((raw, _)) = initial_uri {
                let _ = un_packagemanager::ipc::send_uri(&base, &raw)?;
            }
            return Ok(());
        }
    };
    let events = EventLoop::<Completion>::with_user_event().build()?;
    let proxy = events.create_proxy();
    instance.spawn_wake_listener(proxy.clone())?;
    let ipc_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ipc_blocked = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut ipc_warn = None;
    if !bundled {
        let blocked_flag = ipc_blocked.clone();
        let ipc_proxy = proxy.clone();
        if let Err(e) = un_packagemanager::ipc::spawn_server(base.clone(), ipc_stop.clone(), move |uri| {
            let blocked = blocked_flag.load(std::sync::atomic::Ordering::Relaxed);
            let _ = ipc_proxy.send_event(Completion::OpenUri(uri));
            !blocked
        }) {
            ipc_warn = Some(format!("IPC unavailable: {e:#}"));
        }
    }
    let mut app = App::new(
        proxy,
        handoff_origin,
        initial_uri.map(|(_, u)| u),
        ipc_blocked,
    )?;
    if let Some(w) = ipc_warn {
        app.record_notice(w);
    }
    events.run_app(&mut app)?;
    ipc_stop.store(true, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}
#[path = "../linux/gui.rs"]
mod service_gui;
fn entry() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let review_handoff = validate_review_or_notify_args(&args);
    if manager::bootstrap(&args)? {
        return Ok(());
    }
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA")?)
        .join("UNPackageManager");
    if args.first().map(String::as_str) == Some("self-install") {
        let _ = unsafe { windows_sys::Win32::System::Console::AttachConsole(u32::MAX) };
        let reg_uri = args.iter().any(|a| a == "--register-uri");
        let shortcut = args.iter().any(|a| a == "--shortcut");
        let force = args.iter().any(|a| a == "--force");
        let report = un_packagemanager::self_install::install_self_with_force(&base, reg_uri, shortcut, force)?;
        println!("INSTALLED {}", report.launcher_exe.display());
        for legacy in report.legacy_references {
            println!("LEGACY_SHORTCUT {} -> {}", legacy.shortcut_path.display(), legacy.target_path.display());
        }
        return Ok(());
    }
    if args == ["self-install-status"] {
        let _ = unsafe { windows_sys::Win32::System::Console::AttachConsole(u32::MAX) };
        match un_packagemanager::self_install::check_health(&base) {
            un_packagemanager::self_install::SelfInstallHealth::Installed(exe) => {
                let m = un_packagemanager::self_install::load_meta(&base)?.unwrap();
                println!("INSTALLED {} {} uri={}", m.version, exe.display(), m.uri_registered);
            }
            un_packagemanager::self_install::SelfInstallHealth::Missing => println!("MISSING"),
            un_packagemanager::self_install::SelfInstallHealth::Modified => println!("MODIFIED"),
            un_packagemanager::self_install::SelfInstallHealth::NotInstalled => println!("NOT_INSTALLED"),
        }
        return Ok(());
    }
    if args == ["self-uninstall"] {
        let _ = unsafe { windows_sys::Win32::System::Console::AttachConsole(u32::MAX) };
        for n in un_packagemanager::self_install::uninstall_self(&base)? {
            println!("{n}");
        }
        return Ok(());
    }
    if args.first().is_some_and(|a| a.starts_with("first-run-")) {
        let _ = unsafe { windows_sys::Win32::System::Console::AttachConsole(u32::MAX) };
        let usage = || -> ! {
            eprintln!("usage: first-run-status <id> | first-run-exec <id> <action-id> [--confirm-sha256 <sha256>]");
            std::process::exit(2);
        };
        let state_kebab = |s: &unpm_engine::first_run::FirstRunState| -> String {
            serde_json::to_value(s)
                .ok()
                .and_then(|v| v["state"].as_str().map(str::to_owned))
                .unwrap_or_else(|| "unknown".into())
        };
        match args[0].as_str() {
            "first-run-status" => {
                if args.len() != 2 {
                    usage();
                }
                let Ok(id) = args[1].parse::<u32>() else {
                    usage();
                };
                let idx = Index::load(&base)?;
                let entry = idx.entries.iter().find(|e| e.id == id).context("placement not found")?;
                let store = unpm_engine::first_run::FirstRunStore::new(&base);
                let file = match portable::lock(&entry.path) {
                    Ok(_lock) => store.recover_stale(entry.id, &entry.path)?,
                    Err(_) => store.load(entry.id, &entry.path)?,
                };
                for r in file.records {
                    println!("{} {} {} {}", r.action_id, r.target, state_kebab(&r.state), r.target_sha256);
                }
                return Ok(());
            }
            "first-run-exec" => {
                if args.len() < 3 {
                    usage();
                }
                let Ok(id) = args[1].parse::<u32>() else {
                    usage();
                };
                let action_id = &args[2];
                let valid_action_id = !action_id.is_empty()
                    && action_id.len() <= 64
                    && !action_id.starts_with('-')
                    && action_id
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
                if !valid_action_id {
                    usage();
                }
                let mut confirm_sha: Option<&str> = None;
                let mut i = 3usize;
                while i < args.len() {
                    if args[i] == "--confirm-sha256" {
                        if confirm_sha.is_some()
                            || i + 1 >= args.len()
                            || args[i + 1].starts_with('-')
                        {
                            usage();
                        }
                        confirm_sha = Some(args[i + 1].as_str());
                        i += 2;
                    } else {
                        usage();
                    }
                }
                let idx = Index::load(&base)?;
                let entry = idx.entries.iter().find(|e| e.id == id).context("placement not found")?;
                let manifest = Manifest::load(&entry.path)?;
                let action = manifest
                    .first_run
                    .iter()
                    .find(|a| a.id == *action_id)
                    .context("first-run action not found")?;
                let bytes = std::fs::read(entry.path.join(&action.target))?;
                let inspected = unpm_engine::first_run::inspect_target_bytes(
                    action.kind,
                    unpm_engine::first_run::TargetOs::Windows,
                    &action.target,
                    &bytes,
                )?;
                println!("ACTION {} target={} sha256={}", action.id, action.target, inspected.sha256);
                println!("ARGS {:?}", action.args);
                if inspected.is_script {
                    println!("--- SCRIPT ---\n{}\n--- END SCRIPT ---", inspected.preview_text);
                }
                let Some(given) = confirm_sha else {
                    anyhow::bail!("refusing to execute without --confirm-sha256 {}", inspected.sha256);
                };
                ensure!(
                    inspected.sha256.eq_ignore_ascii_case(given),
                    "SHA-256 confirmation mismatch (expected {})",
                    inspected.sha256
                );
                let consent = unpm_engine::first_run::ConsentBinding::for_action(
                    &manifest.id,
                    &manifest.version.to_string(),
                    action,
                    &inspected.sha256,
                );
                let outcome = un_packagemanager::first_run::execute_action(
                    &base,
                    entry.id,
                    &entry.path,
                    &manifest,
                    action,
                    &consent,
                )?;
                println!("{} {}", outcome.action_id, state_kebab(&outcome.state));
                if !matches!(outcome.state, unpm_engine::first_run::FirstRunState::Completed { .. }) {
                    std::process::exit(1);
                }
                return Ok(());
            }
            _ => usage(),
        }
    }
    if args.first().map(String::as_str) == Some("--open-uri") {
        let raw = args.get(1).context("missing URI after --open-uri")?.clone();
        let parsed = unpm_engine::ipc::parse_unpm_uri(&raw)?;
        return run(None, Some((raw, parsed)));
    }
    if let Some(flag) = args.first().map(String::as_str)
        && matches!(flag, "--notify-if-available" | "--notify-popup")
    {
        return run_notify_host(&base, flag == "--notify-popup");
    }
    if let Some(handoff) = review_handoff {
        return run(handoff, None);
    }
    if let Some(flag) = std::env::args().nth(1)
        && matches!(flag.as_str(), "--agent-gui" | "--agent-login")
    {
        let args: Vec<_> = std::env::args().skip(1).collect();
        un_packagemanager::supervisor::status::init(&args)?;
        return service_gui::run(args);
    }
    run(None, None)
}
fn main() {
    if std::env::args().nth(1).as_deref() == Some("ssh") {
        let args: Vec<_> = std::env::args().skip(2).collect();
        if let Err(e) = un_packagemanager::remote_ssh::run(&args) {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
        return;
    }
    language::init();
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--supervise")
    {
        if let Err(e) =
            un_packagemanager::supervisor::run(&std::env::args().skip(2).collect::<Vec<_>>())
        {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(e) = entry() {
        if std::env::args()
            .nth(1)
            .is_some_and(|a| matches!(a.as_str(), "--notify-if-available" | "--notify-popup"))
        {
            std::process::exit(1);
        }
        if std::env::args()
            .nth(1)
            .is_some_and(|a| a.starts_with("self-") || a.starts_with("first-run-"))
        {
            eprintln!("{e:#}");
            std::process::exit(1)
        }
        show_error_dialog(&e);
    }
}
