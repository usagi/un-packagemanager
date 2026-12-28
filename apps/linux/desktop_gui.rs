//! The desktop window on GNU/Linux. The pages and what they do are shared with Windows;
//! this file holds placements, packages and processes on this system.
use crate::{
    backend::{self, LinuxSpec},
    catalog_data::{Entry as Listing, LaunchMode, Media, PostProcess, PostProcessMode, Product},
    first_run::PreparedFirstRun,
    language,
    post_process::PostProcessChoice,
    self_install, self_update as manager,
    store::{LinuxCatalogStore, LinuxOffer as Offer, LinuxSource},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};
use unpm_engine::{
    backend::{ProcessRunner, ShellIntegration},
    feed::{FeedState, ProductFeed as EngineProductFeed, apply_product_feed},
    paths::UserPaths,
    placement::{ActiveRoot, Channel, ChannelStore, LibraryStore, LogicalRoot, PlacementId},
    sanitize::https_url_ok,
};
use unuit::{Bounds, area};
use unuit_ui::{
    Field, Mode,
    commands::{Catalog as CommandCatalog, Entry as CommandEntry, State as GateState},
    controls,
    software::{FontArc, Fonts, PixelGrid},
    standard::{Prepared, Surface},
};
use winit::{
    application::ApplicationHandler,
    event::{ElementState, Ime, MouseButton, WindowEvent as E},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{Key, ModifiersState, NamedKey as N},
    window::{CursorIcon, Window, WindowId},
};

#[path = "../windows/storage.rs"]
mod storage;
include!("../windows/ui.rs");
#[path = "../windows/home.rs"]
mod home;
#[path = "../windows/media.rs"]
mod media;
#[path = "../windows/paint.rs"]
mod paint;
use paint::*;
include!("../windows/events.rs");

/// Names the shared pages use for package progress.
mod portable {
    #[derive(Clone, Debug)]
    pub enum TransferProgress {
        Downloading { done: u64, total: u64 },
        Applying,
    }
    pub const PRODUCT: &str = "unvet";
}
mod channels {
    pub use crate::store::candidate_index as candidate;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartMode {
    Auto,
    Catalog,
    Library,
    NotifyPlan(Option<PlacementId>),
    OpenUri(unpm_engine::ipc::UnpmUri),
}

/// What only this system needs.
struct Os {
    paths: UserPaths,
    /// Opened for one app, from its notification.
    review: bool,
}
type FirstRunJob = Box<dyn FnOnce() -> Result<crate::first_run::FirstRunOutcome> + Send>;
/// There is no folder dialog without a desktop toolkit; apps beside the others are found instead.
const FOLDER_DIALOG: bool = false;
/// A new version is placed beside the running one, so nothing has to be closed.
const UPDATES_WHILE_OPEN: bool = true;

/// The active version of a placement.
#[derive(Clone, PartialEq)]
struct Manifest {
    id: String,
    version: semver::Version,
    digest: String,
    active: PathBuf,
    spec: LinuxSpec,
    first_run: Vec<unpm_engine::first_run::FirstRunAction>,
    files: std::collections::BTreeMap<String, String>,
}
impl Manifest {
    fn first_run_info(&self) -> backend::LinuxFirstRunInfo {
        backend::LinuxFirstRunInfo {
            product_id: self.id.clone(),
            version: self.version.to_string(),
            active_dir: self.active.clone(),
            files: self.files.clone(),
            actions: self.first_run.clone(),
        }
    }
}
fn inspect(root: &Path) -> Result<Manifest> {
    let (spec, st) = backend::inspect_any(root, false)?;
    let info = backend::load_first_run_info(root)?;
    Ok(Manifest {
        id: st.product,
        version: st.version,
        digest: st.digest,
        active: st.active_root.0,
        spec,
        first_run: info.actions,
        files: info.files,
    })
}
fn validate(r: &Install) -> Result<Manifest> {
    let current = inspect(&r.path)?;
    ensure!(
        Some(&current) == r.manifest.as_ref(),
        language::msg(language::Msg::PlacementInstallationChangedRegisterItAgain)
    );
    Ok(current)
}
fn display(path: &Path) -> String {
    path.display().to_string()
}
fn label(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}
/// A program of this placement is running.
fn in_use(root: &Path) -> bool {
    let Ok(all) = std::fs::read_dir("/proc") else { return false };
    all.flatten()
        .filter(|d| d.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()))
        .any(|d| std::fs::read_link(d.path().join("exe")).is_ok_and(|exe| exe.starts_with(root)))
}
fn blocks_update(_: &Install, _: &Offer) -> bool {
    false
}
/// Never needed: a new version goes beside the running one.
fn hold(_: &Install, _: &Offer) -> home::Hold {
    home::Hold::Ask
}
fn stays(_: &Install, _: &Offer, _: &anyhow::Error) -> Option<home::Step> {
    None
}
fn motion_allowed() -> bool {
    false
}
fn was_cancelled(e: &anyhow::Error) -> bool {
    e.downcast_ref::<unpm_engine::error::EngineError>()
        .is_some_and(|e| e.code == unpm_engine::error::ErrorCode::Cancelled)
}
/// App folders beside the registered ones. Nothing is changed or registered here.
fn discover(apps: &Path, known: &[&Path]) -> Vec<home::Found> {
    let Ok(dirs) = std::fs::read_dir(apps) else { return vec![] };
    let catalog = UserPaths::from_env().ok().and_then(|p| LinuxCatalogStore::open(&p).ok());
    let mut found: Vec<_> = dirs
        .flatten()
        .take(200)
        .map(|d| d.path())
        .filter(|p| !known.contains(&p.as_path()))
        .filter_map(|path| {
            let m = inspect(&path).ok()?;
            let listed = catalog.as_ref().is_some_and(|c| c.spec_for(&m.id).is_ok());
            Some(home::Found { path, id: m.id, version: m.version.to_string(), listed })
        })
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}
/// The folder name of a product that runs on this system.
fn product_folder(p: &Product) -> Option<&str> {
    p.platform.linux.as_ref().map(|l| l.directory.as_str())
}
fn start_app(r: &Install) -> Result<()> {
    let m = validate(r)?;
    ensure!(
        LaunchMode::for_product(&m.id) == LaunchMode::Application,
        language::msg(language::Msg::ManagerStartTheServiceWithItsDedicated)
    );
    backend::LinuxRunner.spawn_app(&ActiveRoot(m.active), &m.spec.launch)?;
    Ok(())
}
fn open_folder(path: &Path) -> Result<()> {
    Ok(backend::LinuxShell.open_directory(path)?)
}
fn open_https_url(url: &str) -> Result<()> {
    Ok(backend::LinuxShell.open_https_url(url)?)
}
fn clipboard_text() -> Result<String> {
    for (bin, args) in [
        ("wl-paste", &["--no-newline"][..]),
        ("xclip", &["-selection", "clipboard", "-o"]),
        ("xsel", &["--clipboard", "--output"]),
    ] {
        if let Ok(out) = std::process::Command::new(bin).args(args).output()
            && out.status.success()
        {
            return Ok(String::from_utf8(out.stdout)?);
        }
    }
    anyhow::bail!(language::msg(language::Msg::ViewNotifyClipboardFailed))
}
fn window_attributes() -> winit::window::WindowAttributes {
    paint::branded_window()
}
fn raise(_: &Window) {}

/// The installed face that fits `pattern` best, at `weight` when the file holds several.
fn face(pattern: &str, weight: f32) -> Result<FontArc> {
    let style = if weight > 500. { "bold" } else { "regular" };
    let out = std::process::Command::new("fc-match")
        .args(["-f", "%{index}:%{file}", &format!("{pattern}:{style}")])
        .output()?;
    let text = String::from_utf8(out.stdout)?;
    let (index, file) = text.split_once(':').context("fc-match")?;
    // The upper half names a preset of a variable font; the weight is set below instead.
    let index = index.parse::<u32>()? & 0xffff;
    let font = FontArc::try_from_vec_and_index(std::fs::read(file)?, index)?;
    Ok(font.with_variations(&[("wght", weight)]))
}
fn ui_fonts() -> Result<[Fonts; 4]> {
    const SAMPLE: &str = "あカ日本語";
    const JAPANESE: &str = "lang=ja:charset=65e5";
    let sans = |weight| -> Result<Fonts> {
        let mut f = Fonts::new(face("sans-serif:lang=en", weight).context("system UI font")?);
        if let Ok(jp) = face(&format!("Noto Sans CJK JP,Noto Sans JP,sans-serif:{JAPANESE}"), weight) {
            f.add_fallback(jp);
        }
        let _ = f.ensure_symbol('✓');
        let _ = f.ensure_color_emoji();
        Ok(f)
    };
    let plain = sans(400.)?;
    // Without a Japanese font the window is shown in English.
    if plain.missing(SAMPLE).is_some() {
        language::set_fonts(false);
    }
    let heading = || {
        face(&format!("Noto Serif CJK JP,Noto Serif JP,serif:{JAPANESE}"), 600.)
            .map(Fonts::new)
            .ok()
            .filter(|f| f.missing(SAMPLE).is_none() && f.missing("Az09").is_none())
            .map_or_else(|| sans(600.), Ok)
    };
    Ok([plain, sans(600.)?, heading()?, heading()?])
}

/// Releases by product name.
#[derive(Clone)]
struct Source {
    inner: LinuxSource,
    paths: UserPaths,
}
impl Source {
    fn offers_for(&self, id: &str) -> Result<Vec<Offer>> {
        let (repo, spec, min_unpm) = LinuxCatalogStore::open(&self.paths)?.spec_and_min_unpm(id)?;
        let mut offers = self.inner.offers_for(&repo, &spec)?;
        offers.iter_mut().for_each(|o| o.min_unpm = min_unpm.clone());
        Ok(offers)
    }
}
struct Store(LinuxCatalogStore);
impl Store {
    fn open(_: &Path) -> Result<Self> {
        Ok(Self(LinuxCatalogStore::open(&UserPaths::from_env()?)?))
    }
    fn cached(&self) -> Result<Vec<Listing>> {
        self.0.cached()
    }
    fn fresh(&self) -> bool {
        self.0.fresh()
    }
    fn refresh(&self) -> Result<Vec<Listing>> {
        self.0.refresh()
    }
    fn image(&self, e: &Listing, m: &crate::catalog_data::Media) -> Result<Vec<u8>> {
        self.0.image(e, m)
    }
}

/// Fetch, verify and activate one release under the placement lock, then record it.
fn place(
    data_dir: &Path,
    source: &LinuxSource,
    root: &Path,
    offer: &Offer,
    expected: Option<&Install>,
    cancel: &AtomicBool,
    tell: &mut dyn FnMut(portable::TransferProgress),
) -> Result<u32> {
    unpm_engine::first_run::check_min_unpm(offer.min_unpm.as_ref(), &manager::current())
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let package = source.download_offer(offer, Some(cancel), |done, total| {
        tell(portable::TransferProgress::Downloading { done, total })
    })?;
    tell(portable::TransferProgress::Applying);
    let _lock = crate::prepare_and_lock_root(root)?;
    if let Some(r) = expected {
        validate(r)?;
    }
    source.stage_offer(root, offer, package)?;
    backend::activate_spec(&offer.spec, root, &offer.version.to_string())?;
    let (_, st) = backend::inspect_any(root, false)?;
    ensure!(st.version == offer.version, language::msg(language::Msg::ManagerInstalledVersionMismatch));
    let id = LibraryStore::new(data_dir).register(
        &st.product,
        &LogicalRoot(root.to_path_buf()),
        &st.version,
        &st.digest,
        Some("linux-local-1"),
    )?;
    Ok(id.0)
}

impl App {
    fn new(
        start: StartMode,
        proxy: winit::event_loop::EventLoopProxy<Completion>,
        ipc_blocked: Arc<AtomicBool>,
    ) -> Result<Self> {
        let paths = UserPaths::from_env()?;
        let inner = LinuxSource::from_env()?;
        let review = match start {
            StartMode::NotifyPlan(Some(id)) => {
                LibraryStore::new(&paths.data_dir).load()?.into_iter().find(|e| e.id == id.0)
            }
            _ => None,
        };
        let mut notes = vec![];
        if !language::diagnostic().is_empty() {
            notes.push(language::diagnostic());
        }
        let mut h = Self::with(proxy, Setup {
            base: paths.data_dir.clone(),
            source: Source { inner, paths: paths.clone() },
            fonts: ui_fonts()?,
            selected: review.as_ref().map(|e| e.id),
            os: Os { paths, review: review.is_some() },
            bundled: review.map(|e| e.root),
            notes,
            initial_uri: match start {
                StartMode::OpenUri(uri) => Some(uri),
                _ => None,
            },
            ipc_blocked,
        });
        h.entries = h.find_entries();
        h.reload()?;
        h.sync_catalog(false)?;
        if h.os.review {
            h.refresh()?;
        } else {
            h.refresh_all_library_feeds(false)?;
        }
        Ok(h)
    }
    fn registrations(&self) -> Result<Vec<Entry>> {
        Ok(LibraryStore::new(&self.base)
            .load()?
            .into_iter()
            .map(|e| Entry {
                product: e.product,
                id: e.id,
                path: e.root,
                pinned: e.pinned,
                version: e.version,
                digest: e.digest,
            })
            .collect())
    }
    fn still_registered(&self, r: &Install) -> Result<bool> {
        // The active version may have been changed from the terminal; `validate` compares that.
        Ok(self.registrations()?.iter().any(|e| e.id == r.id && e.product == r.product && e.path == r.path))
    }
    fn read_install(&self, mut entry: Entry) -> Install {
        let check = inspect(&entry.path).and_then(|m| {
            ensure!(
                m.id == entry.product,
                language::msg(language::Msg::PlacementProductDiffersFromRegisteredProduct)
            );
            Ok(m)
        });
        let (manifest, problem) = match check {
            Ok(m) => {
                entry.version = m.version.clone();
                entry.digest = m.digest.clone();
                (Some(m), None)
            }
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        let channel = ChannelStore::new(&self.os.paths.config_dir)
            .load(&entry.product, &LogicalRoot(entry.path.clone()))
            .unwrap_or(Channel::Stable);
        let update = self.feeds.get(&entry.product).is_some_and(|f| {
            f.state == FeedState::Ready
                && problem.is_none()
                && channels::candidate(&f.offers, Some(&entry.version), channel).is_some()
        });
        let first_run_attention = crate::first_run::attention_status(
            &self.os.paths,
            entry.id,
            &entry.path,
            &entry.product,
            &entry.version.to_string(),
        )
        .map(|v| v.len())
        .map_err(|e| format!("{e:#}"));
        Install {
            name: label(&entry.path),
            in_use: in_use(&entry.path),
            entry,
            manifest,
            channel,
            problem,
            update,
            first_run_attention,
        }
    }
    fn save_channel(&self, r: &Install, channel: Channel) -> Result<()> {
        ChannelStore::new(&self.os.paths.config_dir).save(&r.product, &LogicalRoot(r.path.clone()), channel)?;
        Ok(())
    }
    fn will_restart(&self) -> bool {
        false
    }
    fn opened_by_app(&self) -> bool {
        self.os.review
    }
    fn updater(&self) -> home::Updater {
        let (base, src) = (self.base.clone(), self.source.inner.clone());
        Box::new(move |r, offer, _, cancel, tell| place(&base, &src, &r.path, offer, Some(r), cancel, tell).map(|_| vec![]))
    }
    fn accept_bundled(&mut self, id: u32) -> Result<()> {
        let r = self.row().context(language::msg(language::Msg::ManagerNoInstallation))?.clone();
        let offer = self.candidate().context(language::msg(language::Msg::ManagerNoVersionToSelect))?.clone();
        let update = self.updater();
        self.spawn_with_progress(ActionOrigin::Update, move |cancel, tell| {
            update(&r, &offer, home::How::Plain, cancel, tell)?;
            Ok((language::msg(language::Msg::ManagerUpdatedFilesVerified).into(), Some(id)))
        })
    }
    fn copy_text(&self, text: &str) -> Result<()> {
        Ok(backend::LinuxShell.copy_text(text)?)
    }
    fn change_folder(&mut self) -> Result<()> {
        Ok(())
    }
    fn register_folder(&mut self) -> Result<()> {
        Ok(())
    }
    fn releases_arrived(&mut self, _: &str) {}
    fn find_entries(&self) -> self_install::Entries {
        self_install::entries(&self.os.paths)
    }
    fn set_web_links(&self, on: bool) -> Result<()> {
        if on && !self_install::install_self(&self.os.paths, true, false)?.uri_registered {
            self_install::remove_links(&self.os.paths)?;
            anyhow::bail!(language::msg(language::Msg::HomeSetLinksFailed));
        }
        if on { Ok(()) } else { self_install::remove_links(&self.os.paths) }
    }
    fn install_unpm(&self) -> Result<String> {
        let report = crate::self_install::install_self(&self.os.paths, false, true)?;
        Ok(language::format(
            language::Msg::ViewSelfInstallDone,
            &[("path", &display(&report.launcher_exe))],
        ))
    }
    fn default_install_root(&self) -> PathBuf {
        self.base.join("apps")
    }
    fn default_install_path(&self, directory: &str) -> Result<PathBuf> {
        let parent = self.default_install_root();
        std::iter::once(directory.to_owned())
            .chain((2..=99).map(|n| format!("{directory}-{n}")))
            .map(|n| parent.join(n))
            .find(|p| p.symlink_metadata().is_err())
            .context(language::msg(language::Msg::PlacementDestinationExistsRegisterItInThe))
    }
    fn choose(&mut self, path: PathBuf, existing: bool) -> Result<()> {
        let intent = if existing {
            Intent::Register(inspect(&path)?)
        } else {
            Intent::New(
                self.install_offer()
                    .context(language::msg(language::Msg::PlacementNoInstallableVersionsOnThisChannel))?
                    .clone(),
            )
        };
        let post_spec = match (&intent, self.current()) {
            (Intent::New(_), Some(e)) => e.product.post_process.clone(),
            _ => PostProcess::default(),
        };
        self.pending = Some(Pending {
            path,
            page: 0,
            post_choice: PostProcessChoice::defaults_for(&post_spec),
            post_spec,
            intent,
            remove_opts: Default::default(),
            ledger_count: 0,
            storage: Default::default(),
        });
        Ok(())
    }
    fn confirm(&mut self) -> Result<()> {
        let Pending { path, intent, post_spec, post_choice, storage: choice, mut remove_opts, .. } =
            self.pending.take().context(language::msg(language::Msg::PlacementSelectAgain))?;
        let base = self.base.clone();
        let paths = self.os.paths.clone();
        match intent {
            Intent::New(offer) => {
                let profile = storage::Profile::from_listing(self.shelf.entries.iter().find(|e| e.product.id == offer.product()));
                let src = self.source.inner.clone();
                let channel = if offer.prerelease { Channel::Preview } else { self.install_channel };
                let name = self.shelf.title(offer.product()).to_owned();
                self.spawn_with_progress(ActionOrigin::Install, move |cancel, tell| {
                    ensure!(
                        path.symlink_metadata().is_err(),
                        language::msg(language::Msg::PlacementDestinationChanged)
                    );
                    let id = place(&base, &src, &path, &offer, None, cancel, tell)?;
                    profile.save(&base, id, &path)?;
                    ChannelStore::new(&paths.config_dir)
                        .save(offer.product(), &LogicalRoot(path.clone()), channel)
                        .context(language::msg(language::Msg::PlacementInstalledCouldNotSaveTheChannel))?;
                    let mut text =
                        language::format(language::Msg::InstallationComplete, &[("name", &label(&path))]);
                    if post_spec.has_visible_actions() {
                        match crate::post_process::apply(&paths, &offer.spec, &name, id, &path, &post_spec, post_choice) {
                            Ok(notes) if !notes.is_empty() => text = format!("{text} ({})", notes.join(", ")),
                            Ok(_) => {}
                            Err(e) => text = format!("{text} (post-process: {e:#})"),
                        }
                    }
                    Ok((text, Some(id)))
                })
            }
            Intent::Register(m) => self.spawn(ActionOrigin::Other, move || {
                let _lock = crate::prepare_and_lock_root(&path)?;
                ensure!(
                    inspect(&path)? == m,
                    language::msg(language::Msg::PlacementInstallationChangedDuringVerification)
                );
                let id = LibraryStore::new(&base).register(
                    &m.id,
                    &LogicalRoot(path.clone()),
                    &m.version,
                    &m.digest,
                    Some("linux-local-1"),
                )?;
                Ok((
                    language::format(language::Msg::RegistrationComplete, &[("name", &label(&path))]),
                    Some(id.0),
                ))
            }),
            Intent::Migrate(_) => anyhow::bail!(language::msg(language::Msg::PlacementSelectAgain)),
            Intent::Forget(entry) => {
                remove_opts.enforce_invariants();
                let plan = choice.plan()?;
                ensure!(
                    remove_opts.any_selected() || plan.is_some(),
                    language::msg(language::Msg::ViewRemoveNothingSelected)
                );
                let others: Vec<PathBuf> =
                    self.rows.iter().filter(|r| r.id != entry.id).map(|r| r.path.clone()).collect();
                self.spawn(ActionOrigin::Other, move || {
                    let lock = if entry.path.is_dir() {
                        Some(crate::lock_exclusive(crate::real_dir(&entry.path)?, "placement busy")?)
                    } else {
                        None
                    };
                    if remove_opts.move_to_trash {
                        storage::check_placement(&base, &entry, false)?;
                    }
                    if remove_opts.move_to_trash {
                        crate::uninstall::validate_target_only(&paths, &entry.path, &others)?;
                    }
                    let mut parts = vec![];
                    if let Some(p) = &plan { p.verify(&base, &entry)?; }
                    if remove_opts.remove_side_effects {
                        parts.extend(crate::post_process::cleanup_placement(&paths, &entry.product, &entry.path, None)?);
                    }
                    if remove_opts.move_to_trash {
                        drop(lock);
                        crate::uninstall::move_dir_to_trash(&paths, &entry.path)?;
                    }
                    if remove_opts.unregister {
                        LibraryStore::new(&base).forget(PlacementId(entry.id))?;
                    }
                    if remove_opts.unregister {
                        storage::Profile::forget(&base, entry.id)?;
                    }
                    if let Some(p) = plan {
                        let result = if remove_opts.move_to_trash { p.after_uninstall(&base, &entry) } else { p.erase() };
                        match result {
                            Ok(()) => parts.push(crate::language::msg(crate::language::Msg::CacheDone).to_owned()),
                            Err(err) => parts.push(format!("{} ({err:#})", crate::language::msg(crate::language::Msg::CachePartial))),
                        }
                    }
                    let done = match (remove_opts.move_to_trash, remove_opts.unregister) {
                        (true, true) => Some(language::Msg::PlacementTrashedAndRemoved),
                        (true, false) => Some(language::Msg::PlacementTrashedOnly),
                        (false, true) => Some(language::Msg::PlacementRemovedFromLibraryAppAndSettings),
                        (false, false) => None,
                    };
                    parts.extend(done.map(|m| language::msg(m).to_owned()));
                    Ok((parts.join(" / "), None))
                })
            }
        }
    }
    fn first_run_prepare(&self, r: &Install, m: &Manifest, is_update: bool) -> Result<Vec<PreparedFirstRun>> {
        crate::first_run::prepare_disclosures(
            &self.os.paths,
            r.id,
            &r.path,
            &m.active,
            &m.id,
            &m.version.to_string(),
            &m.files,
            &m.first_run,
            is_update,
        )
    }
    fn first_run_review(&self, r: &Install, m: &Manifest) -> Result<Vec<PreparedFirstRun>> {
        crate::first_run::review_items(&self.os.paths, r.id, &r.path, &m.first_run_info())
    }
    fn first_run_decline(&self, p: &FirstRunPrompt, item: &PreparedFirstRun) -> Result<bool> {
        crate::first_run::record_declined(
            &self.os.paths,
            p.placement_id,
            &p.root,
            &p.manifest.id,
            &p.manifest.version.to_string(),
            &item.action,
            &item.consent,
        )
    }
    fn first_run_job(&self, p: &FirstRunPrompt, item: PreparedFirstRun) -> FirstRunJob {
        let (paths, id, root, m) = (self.os.paths.clone(), p.placement_id, p.root.clone(), p.manifest.clone());
        Box::new(move || {
            crate::first_run::execute_action(
                &paths,
                id,
                &root,
                &m.active,
                &m.id,
                &m.version.to_string(),
                &m.files,
                &item.action,
                &item.consent,
            )
        })
    }
}

/// Tell about a new version in a small window. `shown` runs once it is visible.
pub fn notify(
    spec: &crate::notify_shell::NotifySpec,
    data_dir: &Path,
    hide_on_blur: bool,
    shown: impl FnOnce(),
) -> Result<crate::notify_shell::NotifyDecision> {
    let icon = media::icon_of(data_dir, &spec.product_id);
    paint::popup::run(spec, icon, hide_on_blur, ui_fonts()?, shown)
}

pub fn run(start: StartMode) -> Result<()> {
    let events = EventLoop::<Completion>::with_user_event().build()?;
    let proxy = events.create_proxy();
    let stop = Arc::new(AtomicBool::new(false));
    let blocked = Arc::new(AtomicBool::new(false));
    let (flag, to_window) = (blocked.clone(), proxy.clone());
    let server = crate::ipc::spawn_server(UserPaths::from_env()?, stop.clone(), move |uri| {
        let blocked = flag.load(std::sync::atomic::Ordering::Relaxed);
        let _ = to_window.send_event(Completion::OpenUri(uri));
        !blocked
    });
    let mut app = App::new(start, proxy, blocked)?;
    if let Err(e) = server {
        app.record_notice(format!("IPC unavailable: {e:#}"));
    }
    events.run_app(&mut app)?;
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}
