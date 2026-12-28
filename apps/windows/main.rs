#![windows_subsystem = "windows"]
use anyhow::{Context, Result, ensure};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use un_packagemanager::catalog::{Entry as Listing, LaunchMode, Media, PostProcess, PostProcessMode};
use un_packagemanager::first_run::PreparedFirstRun;
use un_packagemanager::post_process::PostProcessChoice;
use un_packagemanager::store::Store;
use un_packagemanager::channels::{self, Channel};
use un_packagemanager::language;
use un_packagemanager::portable::{self, Manifest, Offer, Source};
use un_packagemanager::{self_install, self_update as manager};
use unuit::{
    Bounds, area,
};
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
#[path = "center/clipboard.rs"]
mod clipboard;
#[path = "center/folder.rs"]
mod folder;
#[path = "center/origin_windows.rs"]
mod origin;
#[path = "center/users.rs"]
mod users;
mod storage;
include!("placement.rs");
include!("ui.rs");
mod home;
mod media;
mod update;
use update::*;
mod notify_shell;
mod paint;
use paint::*;
use unpm_engine::feed::{FeedState, ProductFeed as EngineProductFeed, apply_product_feed};
use unpm_engine::sanitize::https_url_ok;
fn open_https_url(url: &str) -> Result<()> {
    ensure!(https_url_ok(url), "invalid HTTPS URL");
    if cfg!(feature = "rehearsal")
        && let Some(file) = std::env::var_os("UNPM_TEST_URLS")
    {
        // A trial on a hidden desktop must not open the everyday browser.
        use std::io::Write;
        writeln!(std::fs::OpenOptions::new().create(true).append(true).open(file)?, "{url}")?;
        return Ok(());
    }
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SHOW_WINDOW_CMD};
    use windows::core::HSTRING;
    let op = HSTRING::from("open");
    let target = HSTRING::from(url);
    let ret = unsafe { ShellExecuteW(None, &op, &target, None, None, SHOW_WINDOW_CMD(1)) };
    ensure!((ret.0 as isize) > 32, "failed to open browser");
    Ok(())
}
/// What only Windows needs.
struct Os {
    /// The running app that opened this window.
    origin: Option<Arc<origin::Origin>>,
    /// A UNVET 2.1.0 folder that waits for the list of releases.
    migrate: Option<PathBuf>,
}
type FirstRunJob = Box<dyn FnOnce() -> Result<un_packagemanager::first_run::FirstRunOutcome> + Send>;
/// A folder can be chosen in a dialog.
const FOLDER_DIALOG: bool = true;
/// An open program cannot be replaced; its update waits.
const UPDATES_WHILE_OPEN: bool = false;
/// Whether Windows is set to show animations.
fn motion_allowed() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    if cfg!(feature = "rehearsal") && std::env::var_os("UNPM_TEST_STILL").is_some() {
        return false;
    }
    let mut on = windows::core::BOOL(1);
    // SAFETY: this query writes one BOOL.
    let read = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    read.is_err() || on.as_bool()
}
/// The folder name of a product that runs on this system.
fn product_folder(p: &un_packagemanager::catalog::Product) -> Option<&str> {
    p.platform.windows.as_ref().map(|w| w.directory.as_str())
}
fn start_app(r: &Install) -> Result<()> {
    validate(r)?.verify(&r.path)?;
    launch(&r.path)
}
fn open_folder(path: &Path) -> Result<()> {
    std::process::Command::new("explorer.exe").arg(path).spawn()?;
    Ok(())
}
fn clipboard_text() -> Result<String> {
    clipboard::read()
}
fn window_attributes() -> winit::window::WindowAttributes {
    use winit::platform::windows::WindowAttributesExtWindows;
    paint::branded_window().with_drag_and_drop(false)
}
fn raise(w: &Window) {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(h) = w.window_handle()
        && let RawWindowHandle::Win32(win32) = h.as_raw()
    {
        let hwnd = win32.hwnd.get() as windows_sys::Win32::Foundation::HWND;
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(
                hwnd,
                windows_sys::Win32::UI::WindowsAndMessaging::SW_RESTORE,
            );
            windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
        }
    }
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
        Ok(FontArc::try_from_vec(std::fs::read(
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
fn ui_fonts() -> Result<[Fonts; 4]> {
    Ok([
        font("segoeui.ttf", "YuGothM.ttc")?,
        font("seguisb.ttf", "YuGothB.ttc")?,
        font("georgia.ttf", "YuGothM.ttc")?,
        font("yumindb.ttf", "yumindb.ttf").or_else(|_| font("georgia.ttf", "YuGothM.ttc"))?,
    ])
}
impl App {
    fn new(
        proxy: winit::event_loop::EventLoopProxy<Completion>,
        handoff_origin: Option<(u32, u64)>,
        initial_uri: Option<unpm_engine::ipc::UnpmUri>,
        ipc_blocked: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Self> {
        let fonts = ui_fonts()?;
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
        let origin = if bundled {
                let exe_name = Manifest::load(&dir)?.executable()?;
                handoff_origin
                    .or_else(manager::origin_hint)
                    .and_then(|(pid, ts)| origin::Origin::verify_handoff(&dir, &exe_name, pid, ts))
                    .or_else(|| origin::Origin::detect(&dir, &exe_name))
                    .map(Arc::new)
            } else {
                None
            };
        let bundled_root = bundled.then(|| dir.canonicalize()).transpose()?;
        let mut h = Self::with(proxy, Setup {
            os: Os { origin, migrate: None },
            base,
            source,
            fonts,
            bundled: bundled_root,
            selected: id,
            notes: recovery_notes,
            initial_uri,
            ipc_blocked,
        });
        h.entries = h.find_entries();
        h.reload()?;
        h.sync_catalog(false)?;
        if bundled {
            h.refresh()?;
        } else {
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
    fn read_install(&self, entry: Entry) -> Install {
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
        portable::tidy(&entry.path);
        let offer = self.feeds.get(&entry.product).and_then(|f| f.offers.get(channels::candidate(&f.offers, Some(&entry.version), channel)?));
        let in_use = manifest.as_ref().is_some_and(|m| in_use(&entry.path, m, offer));
        Install {
            name: label(&entry.path),
            entry,
            manifest,
            channel,
            problem,
            update,
            in_use,
            first_run_attention,
        }
    }
    fn registrations(&self) -> Result<Vec<Entry>> {
        Ok(Index::load(&self.base)?.entries)
    }
    fn still_registered(&self, r: &Install) -> Result<bool> {
        Ok(Index::load(&self.base)?.entries.iter().any(|e| e.id == r.id
            && e.product == r.product
            && e.path == r.path
            && e.version == r.version
            && e.digest == r.digest))
    }
    fn save_channel(&self, r: &Install, channel: Channel) -> Result<()> {
        channels::save(&r.path, channel)
    }
    /// The app that opened this window is running and will be closed and started again.
    fn will_restart(&self) -> bool {
        self.os.origin.as_ref().is_some_and(|p| p.running())
    }
    fn opened_by_app(&self) -> bool {
        self.os.origin.is_some()
    }
    fn updater(&self) -> home::Updater {
        let (base, src) = (self.base.clone(), self.source.clone());
        Box::new(move |r, offer, how, cancel, tell| update_one(&base, &src, r, offer, None, how, cancel, tell).map(|u| u.later))
    }
    fn accept_bundled(&mut self, _: u32) -> Result<()> {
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
        let origin = self.os.origin.clone();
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

        self.spawn_with_progress(ActionOrigin::Update, move |cancel, on_progress| {
            let done = update_one(&base, &src, &r, &offer, origin, home::How::Plain, cancel, on_progress)?;
            let text = if LaunchMode::for_product(&r.product) == LaunchMode::AgentLink {
                    crate::language::msg(crate::language::Msg::HomeReloadText)
                } else if done.closed {
                    crate::language::msg(crate::language::Msg::ManagerUpdatedLaunchRequested)
                } else {
                    crate::language::msg(crate::language::Msg::ManagerUpdatedFilesVerified)
                };
            Ok((home::with_later(text, &done.later), Some(rid)))
        })?;
        Ok(())
    }
    fn copy_text(&self, text: &str) -> Result<()> {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let RawWindowHandle::Win32(h) = self.win.as_ref().context("window")?.window_handle()?.as_raw() {
            clipboard::write(h.hwnd.get() as _, text)?
        }
        Ok(())
    }
    fn change_folder(&mut self) -> Result<()> {
        let dir = self.current().and_then(|e| product_folder(&e.product)).unwrap_or("").to_owned();
        let initial = self
            .pending
            .as_ref()
            .and_then(|p| p.path.parent())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.default_install_root());
        if let Some(path) = folder::choose(self.win.as_ref().unwrap(), false, &dir, Some(initial.as_path()))? {
            self.choose(path, false)?
        }
        Ok(())
    }
    fn register_folder(&mut self) -> Result<()> {
        let apps = self.default_install_root();
        let initial = if apps.is_dir() { Some(apps) } else { std::env::var_os("USERPROFILE").map(PathBuf::from) };
        if let Some(path) = folder::choose(self.win.as_ref().unwrap(), true, "", initial.as_deref())? {
            self.choose(path, true)?
        }
        Ok(())
    }
    fn releases_arrived(&mut self, id: &str) {
        if id != portable::PRODUCT {
            return;
        }
        if let Some(path) = self.os.migrate.take() {
            self.notice.clear(); // no longer looking
            let result = if self.feed_state_for(id) == FeedState::Ready {
                self.choose(path, true)
            } else {
                Err(anyhow::anyhow!(crate::language::msg(crate::language::Msg::HomeOffline)))
            };
            if let Err(e) = result {
                self.record_notice(format!("{e:#}"));
            }
        }
    }
    fn find_entries(&self) -> self_install::Entries {
        self_install::entries(&self.base)
    }
    fn set_web_links(&self, on: bool) -> Result<()> {
        if on {
            self_install::install_self(&self.base, true, false).map(drop)
        } else {
            self_install::remove_links(&self.base)
        }
    }
    fn install_unpm(&self) -> Result<String> {
        let report = un_packagemanager::self_install::install_self(&self.base, false, true)?;
        let msg = crate::language::format(
            crate::language::Msg::ViewSelfInstallDone,
            &[("path", &display(&report.launcher_exe))],
        );
        Ok(if report.legacy_references.is_empty() {
            msg
        } else {
            format!("{msg} ({} legacy shortcuts preserved)", report.legacy_references.len())
        })
    }
    fn first_run_prepare(&self, r: &Install, m: &Manifest, is_update: bool) -> Result<Vec<PreparedFirstRun>> {
        un_packagemanager::first_run::prepare_disclosures(&self.base, r.id, &r.path, m, is_update)
    }
    fn first_run_review(&self, r: &Install, m: &Manifest) -> Result<Vec<PreparedFirstRun>> {
        un_packagemanager::first_run::review_items(&self.base, r.id, &r.path, m)
    }
    fn first_run_decline(&self, p: &FirstRunPrompt, item: &PreparedFirstRun) -> Result<bool> {
        un_packagemanager::first_run::record_declined(&self.base, p.placement_id, &p.root, &p.manifest, &item.action, &item.consent)
    }
    fn first_run_job(&self, p: &FirstRunPrompt, item: PreparedFirstRun) -> FirstRunJob {
        let (base, id, root, manifest) = (self.base.clone(), p.placement_id, p.root.clone(), p.manifest.clone());
        Box::new(move || {
            un_packagemanager::first_run::execute_action(&base, id, &root, &manifest, &item.action, &item.consent)
        })
    }
}
#[cfg(test)]
mod ui_gate_tests {
    use super::*;
    use unuit::layout::{RowWindow, SplitRule};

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
        installed_version: manifest.version.to_string(),
        target_version: target_ver.clone(),
        prerelease: offer.prerelease,
        megabytes: offer.megabytes(),
        published_at: offer.published_at.clone(),
        notes_body: offer.body.clone(),
    };
    let base_cb = base.to_path_buf();
    let pid_cb = manifest.id.clone();
    let ver_cb = target_ver;
    let icon = media::icon_of(base, &manifest.id);
    let decision = paint::popup::run(&spec, icon, hide_on_blur, ui_fonts()?, move || {
        record_notified(&base_cb, &pid_cb, &ver_cb)
    })?;
    if decision == notify_shell::NotifyDecision::ReviewUpdate {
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
