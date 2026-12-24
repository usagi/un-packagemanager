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
mod paint;
use paint::*;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FeedState {
    Unverified,
    Checking,
    Failed,
    Ready,
}
impl FeedState {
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
const HISTORY_CAP: usize = 32;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Catalog,
    Library,
    Update,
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
    PickVersion(bool),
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
    Install,
    Photo,
    ManagerUpdate,
}
enum Completion {
    Wake,
    SelfUpdated(semver::Version),
    Manager(u64, Result<Option<manager::Asset>, String>),
    Switched(Result<(), String>),
    Catalog(Result<Vec<un_packagemanager::catalog::Entry>, String>, bool),
    Images(u64, String, media::Art, Option<String>),
    Action(std::result::Result<(String, Option<u32>), String>),
    Feed(u64, std::result::Result<Vec<Offer>, String>),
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
    fetching: bool,
    feed_error: Option<String>,
    install_channel: Channel,
    manual: Option<usize>,
    source: Source,
    rows: Vec<Install>,
    offers: Vec<Offer>,
    selected: Option<u32>,
    shelf: media::Shelf,
    feed_id: String,
    runtime: Option<manager::Asset>,
    cached_runtime: Option<semver::Version>,
    feed_seq: u64,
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
    Ok(f)
}
impl App {
    fn new(
        proxy: winit::event_loop::EventLoopProxy<Completion>,
        prefetched: Option<(String, Vec<Offer>)>,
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
            fetching: false,
            feed_error: None,
            install_channel: Channel::Stable,
            manual: None,
            source,
            rows: vec![],
            offers: vec![],
            selected: id,
            product: 0,
            shelf: Default::default(),
            feed_id: String::new(),
            runtime: None,
            cached_runtime: manager::ready().unwrap_or_default(),
            feed_seq: 0,
            art_seq: 0,
            query: Field::default(),
            ack: false,
            busy: false,
            done: false,
            notice: recovery_notes.join(" / "),
            history: recovery_notes.into_iter().filter(|s| !s.is_empty()).collect(),
            origin: if bundled {
                origin::Origin::detect(&dir, &Manifest::load(&dir)?.executable()?).map(Arc::new)
            } else {
                None
            },
            bundled: bundled.then(|| dir.canonicalize()).transpose()?,
            details: false,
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
        };
        h.reload()?;
        let arg1 = std::env::args_os().nth(1);
        if !bundled {
            if arg1.as_deref() == Some(std::ffi::OsStr::new("--library")) {
                h.page = Page::Library;
            } else if arg1.as_deref() == Some(std::ffi::OsStr::new("--catalog")) {
                h.page = Page::Catalog;
            } else {
                h.page = if !h.rows.is_empty() {
                    Page::Library
                } else {
                    Page::Catalog
                };
            }
        }
        h.sync_catalog(false)?;
        if let Some((pid, offers)) = prefetched {
            h.feed_id = pid;
            h.offers = offers;
            h.fetching = false;
            for row in &mut h.rows {
                row.update = row.product == h.feed_id
                    && row.problem.is_none()
                    && channels::candidate(&h.offers, Some(&row.version), row.channel).is_some();
            }
        } else if bundled || h.page == Page::Library {
            h.refresh()?;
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
    fn feed_for(&mut self, id: String) -> Result<()> {
        if id.is_empty() {
            return Ok(());
        }
        self.feed_id = id.clone();
        self.feed_seq += 1;
        let seq = self.feed_seq;
        let src = self.source.clone();
        let proxy = self.proxy.clone();
        self.runtime = None;
        if id == manager::ID {
            self.cached_runtime = manager::ready()?;
        } else {
            self.cached_runtime = None;
        }
        let offline = self.cached_runtime.is_some();
        std::thread::Builder::new().spawn(move || {
            if id == manager::ID {
                let result = if offline { Ok(None) } else { manager::latest() };
                let _ = proxy.send_event(Completion::Manager(
                    seq,
                    result.map_err(|e| format!("{e:#}")),
                ));
                return;
            }
            let _ = proxy.send_event(Completion::Feed(
                seq,
                src.offers_for(&id).map_err(|e| format!("{e:#}")),
            ));
        })?;
        self.fetching = true;
        self.offers.clear();
        self.manual = None;
        self.ack = false;
        self.feed_error = None;
        for r in &mut self.rows {
            r.update = false
        }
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
                        && m.files[&m.executable()?] == entry.digest,
                    crate::language::msg(crate::language::Msg::ManagerVersionChangedRegisterAgain)
                );
                Ok((m, channels::load(&entry.path)?))
            })();
            let (manifest, channel, problem) = match check {
                Ok((m, c)) => (Some(m), c, None),
                Err(e) => (None, Channel::Stable, Some(format!("{e:#}"))),
            };
            let update = entry.product == self.feed_id
                && problem.is_none()
                && channels::candidate(&self.offers, Some(&entry.version), channel).is_some();
            rows.push(Install {
                name: label(&entry.path),
                entry,
                manifest,
                channel,
                problem,
                update,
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
        if self.page == Page::Catalog && self.catalog_id() != self.feed_id {
            return None;
        }
        self.offers.get(channels::candidate(
            &self.offers,
            None,
            self.install_channel,
        )?)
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
        if self.fetching && self.feed_id == product_id {
            FeedState::Checking
        } else if self.feed_id != product_id {
            FeedState::Unverified
        } else if self.feed_error.is_some() {
            FeedState::Failed
        } else {
            FeedState::Ready
        }
    }
    fn status_for(&self, product_id: &str) -> &'static str {
        match self.feed_state_for(product_id) {
            FeedState::Unverified => crate::language::msg(crate::language::Msg::ManagerUnverified),
            FeedState::Checking => crate::language::msg(crate::language::Msg::ManagerChecking),
            FeedState::Failed => crate::language::msg(crate::language::Msg::ManagerFetchFailed),
            FeedState::Ready if self.offers.is_empty() => {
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
        if self.busy {
            return GateState::Running(
                crate::language::msg(crate::language::Msg::ViewWorkingWait).into(),
            );
        }
        match act {
            Reload => {
                if self.fetching || (self.page == Page::Catalog && self.shelf.loading) {
                    GateState::Running(
                        crate::language::msg(crate::language::Msg::ManagerChecking).into(),
                    )
                } else {
                    GateState::Ready
                }
            }
            ManagerUpdate => {
                let has_offer = self.cached_runtime.is_some() || self.runtime.is_some();
                if self.fetching {
                    GateState::Running(
                        crate::language::msg(crate::language::Msg::ManagerChecking).into(),
                    )
                } else if self.page == Page::Catalog
                    && has_offer
                    && (self.feed_id == manager::ID || self.current().is_none())
                {
                    GateState::Ready
                } else {
                    GateState::Disabled(
                        crate::language::msg(crate::language::Msg::ManagerNoNewerVersion).into(),
                    )
                }
            }
            Install => {
                if self.fetching {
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
            PickVersion(_) | Recommended => {
                let has_other = self
                    .row()
                    .is_some_and(|r| self.offers.iter().any(|o| o.version != r.version));
                if self.fetching {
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
        if r.product != self.feed_id || r.problem.is_some() {
            return None;
        }
        let index = self
            .manual
            .or_else(|| channels::candidate(&self.offers, Some(&r.version), r.channel))?;
        self.offers.get(index).filter(|o| o.version != r.version)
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
        if self.page == Page::Library && !self.busy && self.feed_id != product {
            let _ = self.feed_for(product);
        }
    }
    fn activate(&mut self, el: &ActiveEventLoop, a: Act) -> Result<()> {
        use Act::*;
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
                let want = self
                    .row()
                    .map_or(portable::PRODUCT, |r| r.product.as_str());
                if self.feed_id != want {
                    self.refresh()?;
                }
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
                }
                self.refresh()?;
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
            }
            Recommended => {
                self.manual = None;
                self.ack = false;
                self.done = false;
            }
            PickVersion(forward) => {
                let r = self.row().context(crate::language::msg(
                    crate::language::Msg::ManagerNoInstallation,
                ))?;
                let ids: Vec<_> = self
                    .offers
                    .iter()
                    .enumerate()
                    .filter_map(|(i, o)| (o.version != r.version).then_some(i))
                    .collect();
                ensure!(
                    !ids.is_empty(),
                    crate::language::msg(crate::language::Msg::ManagerNoOtherVersionAvailable)
                );
                let pos = self.candidate().and_then(|current| {
                    ids.iter()
                        .position(|&i| self.offers[i].version == current.version)
                });
                let i = match pos {
                    Some(k) if forward => (k + 1) % ids.len(),
                    Some(k) => (k + ids.len() - 1) % ids.len(),
                    None => 0,
                };
                self.manual = Some(ids[i]);
                self.ack = false;
                self.done = false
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
                self.manual = None;
                self.page = Page::Update;
                if self.row().is_some_and(|r| r.product != self.feed_id) {
                    self.refresh()?;
                }
                self.ack = false;
                self.done = false;
            }
            Back => {
                if self.photo {
                    self.photo = false
                } else if self.bundled.is_some() {
                    el.exit()
                } else {
                    self.manual = None;
                    self.page = Page::Library;
                    self.sync();
                    self.ack = false;
                    self.done = false
                }
            }
            Photo => self.photo = !self.photo,
            Details => self.details = !self.details,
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
                        && ((self.catalog_id() == manager::ID
                            && self.feed_id == manager::ID
                            && !self.fetching)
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
                self.pending = Some(Pending {
                    path: r.path.clone(),
                    page: 0,
                    intent: Intent::Forget(r.entry.clone()),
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
            Confirm => self.confirm()?,
            Cancel => self.pending = None,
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
                let base = self.base.clone();

                self.ack = false;
                self.spawn(move || {
                    let expected = validate(&r)?;
                    verify_offer(&src, &offer)?;
                    ensure!(
                        channels::load(&r.path)? == r.channel,
                        crate::language::msg(crate::language::Msg::ManagerChannelChangedRefreshAndTryAgain)
                    );
                    let mut closed = false;
                    let result =
                        portable::apply_with_shutdown(&r.path, &expected, &src, &offer, || {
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
                        });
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
                        current.digest = new.files[&new.executable()?].clone();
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
                        None,
                    ))
                })?;
            }
            _ => {}
        }
        Ok(())
    }
    fn spawn(
        &mut self,
        op: impl FnOnce() -> Result<(String, Option<u32>)> + Send + 'static,
    ) -> Result<()> {
        let proxy = self.proxy.clone();
        std::thread::Builder::new().spawn(move || {
            let _ = proxy.send_event(Completion::Action(op().map_err(|e| format!("{e:#}"))));
        })?;
        self.busy = true;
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
        assert!(matches!(
            single_instance::SingleInstance::acquire(&unique).unwrap(),
            single_instance::AcquireResult::AlreadyRunning
        ));
        let wait_res = unsafe {
            windows_sys::Win32::System::Threading::WaitForSingleObject(primary.event, 50)
        };
        assert_eq!(wait_res, windows_sys::Win32::Foundation::WAIT_OBJECT_0);
        drop(primary);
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
            CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, OpenEventW, SetEvent,
            WaitForSingleObject,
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
    let binding = base.join("catalog-v1").join(format!("binding-{id}.json"));
    if !binding.is_file() {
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

fn check_notify_offers() -> Option<(String, Vec<Offer>)> {
    let dir = manager::launcher().ok()?.parent()?.to_owned();
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("UNPackageManager");
    if !dir.join(portable::META).try_exists().ok()? {
        return None;
    }
    ensure_binding(&base, &dir);
    let manifest = inspect(&dir).ok()?;
    let channel = channels::load(&dir).ok()?;
    if channel == Channel::Manual {
        return None;
    }
    let offers = source().ok()?.offers_for(&manifest.id).ok()?;
    let best = channels::candidate(&offers, Some(&manifest.version), channel)
        .and_then(|i| offers.get(i))?;
    let ver = best.version.to_string();
    if !notify_due(&base, &manifest.id, &ver) {
        return None;
    }
    record_notified(&base, &manifest.id, &ver);
    Some((manifest.id, offers))
}

fn run(prefetched: Option<(String, Vec<Offer>)>) -> Result<()> {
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
        single_instance::AcquireResult::AlreadyRunning => return Ok(()),
    };
    let events = EventLoop::<Completion>::with_user_event().build()?;
    instance.spawn_wake_listener(events.create_proxy())?;
    let mut app = App::new(events.create_proxy(), prefetched)?;
    events.run_app(&mut app)?;
    Ok(())
}
#[path = "../linux/gui.rs"]
mod service_gui;
fn entry() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if manager::bootstrap(&args)? {
        return Ok(());
    }
    if args.first().map(String::as_str) == Some("--notify-if-available") {
        if let Some(prefetched) = check_notify_offers() {
            return run(Some(prefetched));
        }
        return Ok(());
    }
    if let Some(flag) = std::env::args().nth(1)
        && matches!(flag.as_str(), "--agent-gui" | "--agent-login")
    {
        let args: Vec<_> = std::env::args().skip(1).collect();
        un_packagemanager::supervisor::status::init(&args)?;
        return service_gui::run(args);
    }
    run(None)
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
            .is_some_and(|a| a == "--notify-if-available")
        {
            return;
        }
        if std::env::args()
            .nth(1)
            .is_some_and(|a| a.starts_with("self-"))
        {
            eprintln!("{e:#}");
            std::process::exit(1)
        }
        let msg: Vec<_> = format!("{e:#}\0").encode_utf16().collect();
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                std::ptr::null_mut(),
                msg.as_ptr(),
                std::ptr::null(),
                16,
            );
        }
    }
}
