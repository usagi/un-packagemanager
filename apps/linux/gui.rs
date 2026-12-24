use crate::language;
#[cfg(not(windows))]
use crate::service::status::{self, Mode as State, Snapshot};
use anyhow::Result;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
#[cfg(windows)]
use un_packagemanager::supervisor::status::{self, Mode as State, Snapshot};
use unuit::{Bounds, area, widgets::Tone};
use unuit_ui::{
    Mode,
    commands::State as GateState,
    software::{Canvas, Fonts, PixelGrid},
    standard::{Prepared, Surface},
};
use winit::{
    application::ApplicationHandler,
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey},
    window::{Window, WindowId},
};
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    #[cfg(windows)]
    Login,
    Refresh,
    Language,
    Start,
    Stop,
    Resume,
    Prev,
    Next,
    Update,
    Recover,
    Cancel,
    Confirm,
}
use Act::*;
fn draw_focus(_: Act) -> bool {
    true
}
include!("../windows/sheet.rs");

struct Done {
    state: Result<Snapshot, String>,
    notice: Option<String>,
    stopped: bool,
}
struct App {
    display_error: Option<String>,
    args: Vec<String>,
    proxy: EventLoopProxy<Done>,
    win: Option<Arc<Window>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    fonts: [Fonts; 1],
    state: Option<Snapshot>,
    notice: String,
    stopped_here: bool,
    selected: Option<status::Choice>,
    modal: Option<Act>,
    busy: bool,
    applying: bool,
    deadline: Instant,
    buttons: Vec<(Act, Bounds)>,
    mouse: (f32, f32),
    focus: Option<Act>,
    down: Option<Act>,
    shift: bool,
}
fn service_gate(
    state: Option<&Snapshot>,
    target_present: bool,
    busy: bool,
    stopped_here: bool,
    act: Act,
) -> GateState {
    if busy {
        return GateState::Running(
            crate::language::msg(crate::language::Msg::ServiceWorkingDisabled).into(),
        );
    }
    let Some(s) = state else {
        return if matches!(act, Language | Refresh) {
            GateState::Ready
        } else {
            GateState::Disabled(
                crate::language::msg(crate::language::Msg::ServiceCheckingStatus).into(),
            )
        };
    };
    let live = s.pid != 0;
    match act {
        Language | Refresh | Cancel | Confirm => GateState::Ready,
        #[cfg(windows)]
        Login => GateState::Ready,
        Start => {
            if s.mode == State::Stopped {
                GateState::Ready
            } else {
                GateState::Disabled("".into())
            }
        }
        Recover => {
            if s.mode == State::Recovery {
                GateState::Ready
            } else {
                GateState::Disabled("".into())
            }
        }
        Stop | Resume => {
            if !live || s.mode == State::Stopped || s.mode == State::Recovery {
                GateState::Disabled("".into())
            } else if !s.clear {
                GateState::Disabled(
                    crate::language::msg(crate::language::Msg::ServiceClearPendingFirst).into(),
                )
            } else {
                GateState::Ready
            }
        }
        Prev | Next => {
            if s.choices.len() > 1 {
                GateState::Ready
            } else {
                GateState::Disabled("".into())
            }
        }
        Update => {
            if !target_present {
                GateState::Disabled(
                    crate::language::msg(crate::language::Msg::ServiceNoneAvailable).into(),
                )
            } else if live && !s.clear {
                GateState::Disabled(
                    crate::language::msg(crate::language::Msg::ServiceClearPendingFirst).into(),
                )
            } else if (live && s.clear) || (s.mode == State::Stopped && stopped_here) {
                GateState::Ready
            } else {
                GateState::Disabled(
                    crate::language::msg(
                        crate::language::Msg::ServiceStartTheServiceToUseAutomatic,
                    )
                    .into(),
                )
            }
        }
    }
}
impl Sheet<'_> {
    #[allow(clippy::too_many_arguments)]
    fn panel(
        &mut self,
        args: &[String],
        state: Option<&Snapshot>,
        selected: Option<&status::Choice>,
        busy: bool,
        applying: bool,
        modal: Option<Act>,
        notice: &str,
        stopped_here: bool,
    ) {
        self.block(0., 0., 244., 640., 0., 0x151329);
        self.sky(0., 294., 244., 346., true);
        self.brand(29., 30., false);
        self.txt(
            31.,
            101.,
            200.,
            13.,
            0,
            DIM,
            if cfg!(windows) {
                crate::language::msg(crate::language::Msg::ServiceLibraryWindows)
            } else {
                crate::language::msg(crate::language::Msg::ServiceLibraryGnuLinux)
            },
        );
        self.block(17., 143., 210., 52., 11., SEL);
        self.star(41., 169., 7., GOLD);
        self.txt(
            60.,
            156.,
            156.,
            17.,
            0,
            TEXT,
            crate::language::msg(crate::language::Msg::ServiceAgentService),
        );
        self.txt(
            31.,
            220.,
            190.,
            13.,
            0,
            DIM,
            crate::language::msg(crate::language::Msg::ServiceManagedProfile),
        );
        self.txt(31., 246., 190., 17., 0, LILAC, &args[3]);
        self.txt(285., 31., 490., 30., 1, TEXT, "UN-AgentLink");
        self.txt(286., 83., 670., 14., 0, DIM, &args[1]);
        self.line(285., 119., 670., LINE);
        if modal.is_none() {
            self.button_gated(
                Language,
                area(638., 34., 158., 39.),
                language::label(),
                0,
                &service_gate(state, selected.is_some(), busy, stopped_here, Language),
            );
            self.button_gated(
                Refresh,
                area(817., 34., 138., 39.),
                crate::language::msg(crate::language::Msg::ServiceRefreshF5),
                0,
                &service_gate(state, selected.is_some(), busy, stopped_here, Refresh),
            );
        }
        if let Some(s) = state {
            let live = s.pid != 0;
            let (label, col, detail) = match s.mode {
                State::Stopped => (
                    crate::language::msg(crate::language::Msg::ServiceStopped),
                    DIM,
                    crate::language::msg(
                        crate::language::Msg::ServiceCheckIntakeAfterStartingTheService,
                    ),
                ),
                State::Open => (
                    crate::language::msg(crate::language::Msg::ServiceRunningOpen),
                    MINT,
                    crate::language::msg(crate::language::Msg::ServiceAcceptingNewRequests),
                ),
                State::Draining => (
                    crate::language::msg(crate::language::Msg::ServiceRunningPaused),
                    GOLD,
                    crate::language::msg(
                        crate::language::Msg::ServiceChooseResumeIntakeToAcceptNew,
                    ),
                ),
                State::Frozen => (
                    crate::language::msg(crate::language::Msg::ServiceRunningFrozen),
                    GOLD,
                    crate::language::msg(crate::language::Msg::ServiceStopAndStartTheServiceTo),
                ),
                State::Recovery => (
                    crate::language::msg(crate::language::Msg::ServiceRecoveryRequired),
                    GOLD,
                    crate::language::msg(
                        crate::language::Msg::ServiceCheckTheInterruptedOperationAndStart,
                    ),
                ),
            };
            let target = selected.map(|c| &c.0);
            let back = target.is_some_and(|v| {
                s.version
                    .parse::<semver::Version>()
                    .is_ok_and(|cur| v < &cur)
            });
            let verb = if !live {
                crate::language::msg(crate::language::Msg::ServiceSwitchWhileStopped)
            } else if back {
                crate::language::msg(crate::language::Msg::ServiceRollBackAndRestart)
            } else {
                crate::language::msg(crate::language::Msg::PlanUpdateRestart)
            };
            let version = target.map(ToString::to_string).unwrap_or_else(|| {
                crate::language::msg(crate::language::Msg::ServiceNoneAvailable).into()
            });
            if let Some(act) = modal {
                let update = act == Update;
                let title = match act {
                    Update => verb,
                    Stop => crate::language::msg(crate::language::Msg::ServiceStopService),
                    _ => crate::language::msg(crate::language::Msg::ServiceRecoverOperation),
                };
                self.txt(286., 147., 655., 26., 1, GOLD, title);
                self.txt(
                    286.,
                    212.,
                    640.,
                    18.,
                    0,
                    TEXT,
                    &format!("{}    /    PID {}    /    {}", args[3], s.pid, s.version),
                );
                self.txt(286., 255., 650., 16., 0, SOFT, &args[2]);
                if update {
                    self.txt(
                        286.,
                        307.,
                        650.,
                        20.,
                        0,
                        LILAC,
                        &format!(
                            "{}    {}    {}",
                            crate::language::msg(crate::language::Msg::ServiceTarget),
                            version,
                            if target.is_some_and(|t| !t.pre.is_empty()) {
                                crate::language::msg(crate::language::Msg::ViewPreRelease)
                            } else {
                                ""
                            }
                        ),
                    );
                }
                self.txt(
                    286.,
                    367.,
                    650.,
                    16.,
                    0,
                    TEXT,
                    if act == Recover {
                        detail
                    } else if !live {
                        crate::language::msg(
                            crate::language::Msg::ServiceVerifyShutdownAndTheDatabaseThen,
                        )
                    } else {
                        crate::language::msg(
                            crate::language::Msg::ServicePauseIntakeAndCancelTheSwitch,
                        )
                    },
                );
                self.txt(
                    286.,
                    404.,
                    650.,
                    16.,
                    0,
                    SOFT,
                    if act == Stop || !live {
                        crate::language::msg(
                            crate::language::Msg::ServiceResumeIntakeManuallyAfterStartingThe,
                        )
                    } else {
                        crate::language::msg(
                            crate::language::Msg::ServiceResumeIntakeManuallyAfterRestarting,
                        )
                    },
                );
                self.button(
                    Cancel,
                    area(525., 475., 166., 46.),
                    crate::language::msg(crate::language::Msg::ServiceCancelEsc),
                    0,
                );
                self.button(Confirm, area(708., 475., 246., 46.), title, GOLD);
                return;
            }
            self.block(284., 144., 671., 175., 18., CARD);
            self.dot(317., 182., 6., col);
            self.txt(338., 163., 295., 23., 1, col, label);
            #[cfg(windows)]
            if modal.is_none() {
                self.txt(
                    30.,
                    313.,
                    186.,
                    14.,
                    0,
                    DIM,
                    crate::language::msg(crate::language::Msg::ServiceStartAtSignIn),
                );
                self.button_gated(
                    Login,
                    area(27., 345., 188., 42.),
                    if s.persistent {
                        crate::language::msg(crate::language::Msg::ServiceDisable)
                    } else {
                        crate::language::msg(crate::language::Msg::ServiceEnable)
                    },
                    0,
                    &service_gate(state, target.is_some(), busy, stopped_here, Login),
                );
            }
            let kind = if cfg!(windows) {
                crate::language::msg(crate::language::Msg::ServiceSupervised)
            } else if s.persistent {
                crate::language::msg(crate::language::Msg::ServicePersistent)
            } else {
                crate::language::msg(crate::language::Msg::ServiceTemporary)
            };
            self.txt(
                640.,
                170.,
                295.,
                14.,
                0,
                DIM,
                &format!(
                    "{}   {kind}    ·    PID {}",
                    if cfg!(windows) { "" } else { "systemd   /" },
                    if live {
                        s.pid.to_string()
                    } else {
                        "—".into()
                    }
                ),
            );
            self.txt(
                310.,
                211.,
                622.,
                16.,
                0,
                SOFT,
                if live && !s.clear {
                    crate::language::msg(
                        crate::language::Msg::ServiceResolvePendingOrUnconfirmedItemsThen,
                    )
                } else {
                    detail
                },
            );
            match s.mode {
                State::Stopped => self.button_gated(
                    Start,
                    area(790., 258., 140., 40.),
                    crate::language::msg(crate::language::Msg::ServiceStart),
                    MINT,
                    &service_gate(state, target.is_some(), busy, stopped_here, Start),
                ),
                State::Recovery => self.button_gated(
                    Recover,
                    area(790., 258., 140., 40.),
                    crate::language::msg(crate::language::Msg::ServiceRecover),
                    GOLD,
                    &service_gate(state, target.is_some(), busy, stopped_here, Recover),
                ),
                _ => {
                    self.button_gated(
                        Stop,
                        area(790., 258., 140., 40.),
                        crate::language::msg(crate::language::Msg::ServiceStop),
                        0,
                        &service_gate(state, target.is_some(), busy, stopped_here, Stop),
                    );
                    if s.mode == State::Draining {
                        self.button_gated(
                            Resume,
                            area(624., 258., 150., 40.),
                            crate::language::msg(crate::language::Msg::ServiceResumeIntake),
                            MINT,
                            &service_gate(state, target.is_some(), busy, stopped_here, Resume),
                        );
                    }
                }
            }
            self.txt(
                286.,
                351.,
                261.,
                15.,
                0,
                DIM,
                crate::language::msg(crate::language::Msg::ServiceCurrentVersion),
            );
            self.txt(
                606.,
                351.,
                330.,
                15.,
                0,
                DIM,
                if cfg!(windows) {
                    crate::language::msg(crate::language::Msg::ServiceAvailableVersion)
                } else {
                    crate::language::msg(crate::language::Msg::ServiceDownloadedVersion)
                },
            );
            self.txt(286., 383., 265., 22., 0, TEXT, &s.version);
            self.txt(556., 383., 40., 21., 0, DIM, "→");
            self.txt(606., 383., 342., 22., 0, LILAC, &version);
            if s.choices.len() > 1 {
                self.button_gated(
                    Prev,
                    area(285., 465., 82., 44.),
                    crate::language::msg(crate::language::Msg::ServicePrev),
                    0,
                    &service_gate(state, target.is_some(), busy, stopped_here, Prev),
                );
                self.button_gated(
                    Next,
                    area(378., 465., 82., 44.),
                    crate::language::msg(crate::language::Msg::ServiceNext),
                    0,
                    &service_gate(state, target.is_some(), busy, stopped_here, Next),
                );
            }
            let upd_gate = service_gate(state, target.is_some(), busy, stopped_here, Update);
            self.button_gated(Update, area(713., 462., 242., 49.), verb, GOLD, &upd_gate);
            if let Some(reason) = upd_gate.reason()
                && !reason.is_empty()
            {
                self.txt(475., 518., 480., 13., 0, DIM, reason);
            }
        }
        self.line(285., 545., 670., LINE);
        let text = if applying {
            crate::language::msg(crate::language::Msg::ServiceWorkingPleaseWait)
        } else if busy && state.is_none() {
            crate::language::msg(crate::language::Msg::ServiceCheckingStatus)
        } else {
            notice
        };
        self.txt(
            286.,
            568.,
            670.,
            15.,
            0,
            if text.starts_with(crate::language::msg(
                crate::language::Msg::ServiceCannotCheck,
            )) || text.starts_with(crate::language::msg(crate::language::Msg::ServiceCancel))
            {
                GOLD
            } else {
                SOFT
            },
            text,
        );
    }
}
impl App {
    fn redraw(&self) {
        if let Some(w) = &self.win {
            w.request_redraw()
        }
    }
    fn work(&mut self, op: Option<Act>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.applying = op.is_some();
        self.down = None;
        self.buttons.clear();
        let args = self.args.clone();
        let state = self.state.clone();
        let selected = self.selected.clone();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let mut stopped = false;
            #[cfg(windows)]
            if op == Some(Refresh) {
                status::refresh();
            }
            let notice = op.filter(|a| *a != Refresh).map(|act| {
                let (cmd, msg) = match act {
                    #[cfg(windows)]
                    Login => (
                        "login",
                        crate::language::msg(crate::language::Msg::ServiceSignInPreferenceUpdated),
                    ),
                    Start => (
                        "agent-start",
                        crate::language::msg(crate::language::Msg::ServiceServiceStarted),
                    ),
                    Stop => (
                        "agent-stop",
                        crate::language::msg(crate::language::Msg::ServiceServiceStopped),
                    ),
                    Update if state.as_ref().is_some_and(|s| s.mode == State::Stopped) => (
                        "switch-stopped",
                        crate::language::msg(
                            crate::language::Msg::ServiceSwitchedVersionsServiceRemainsStopped,
                        ),
                    ),
                    Update => (
                        "agent-update",
                        crate::language::msg(
                            crate::language::Msg::ServiceSwitchedVersionsIntakeRemainsPaused,
                        ),
                    ),
                    Recover => (
                        "agent-recover",
                        crate::language::msg(
                            crate::language::Msg::ServiceRecoveryCompleteCheckIntakeStatus,
                        ),
                    ),
                    Resume => (
                        "agent-resume",
                        crate::language::msg(crate::language::Msg::ServiceIntakeResumed),
                    ),
                    _ => unreachable!(),
                };
                match status::apply(&args, state.as_ref().unwrap(), cmd, selected.as_ref()) {
                    Ok(()) => {
                        stopped = !cfg!(windows) && act == Stop;
                        msg.into()
                    }
                    Err(e) => crate::language::format(
                        crate::language::Msg::ServiceCanceled,
                        &[("error", &format!("{e:#}"))],
                    ),
                }
            });
            let state = status::read(&args).map_err(|e| {
                crate::language::format(
                    crate::language::Msg::ServiceStatusError,
                    &[("error", &format!("{e:#}"))],
                )
            });
            let _ = proxy.send_event(Done {
                state,
                notice,
                stopped,
            });
        });
        if self.applying || self.state.is_none() {
            self.redraw()
        }
    }
    fn invoke(&mut self, a: Act) {
        if self.busy || !self.buttons.iter().any(|b| b.0 == a) {
            return;
        }
        self.buttons.clear();
        self.down = None;
        self.focus = None;
        match a {
            Language => {
                self.focus = Some(Language);
                self.notice = match language::cycle() {
                    Ok(()) => {
                        crate::language::msg(crate::language::Msg::ServiceLanguageChanged).into()
                    }
                    Err(e) => crate::language::format(
                        crate::language::Msg::ServiceCanceled,
                        &[("error", &e.to_string())],
                    ),
                };
            }
            Cancel => self.modal = None,
            Confirm => {
                let act = self.modal.take();
                self.work(act)
            }
            Stop | Update | Recover => {
                self.modal = Some(a);
                self.focus = Some(Cancel)
            }
            Start | Resume => self.work(Some(a)),
            #[cfg(windows)]
            Login => self.work(Some(Login)),
            Refresh => self.work(Some(Refresh)),
            Prev | Next => {
                let choices = &self.state.as_ref().unwrap().choices;
                let len = choices.len();
                let Some(i) = choices
                    .iter()
                    .position(|v| Some(v) == self.selected.as_ref())
                else {
                    return;
                };
                self.selected = choices
                    .get((i + if a == Prev { len - 1 } else { 1 }) % len)
                    .cloned();
                self.focus = Some(a)
            }
        }
        self.redraw()
    }
    fn hit(&self) -> Option<Act> {
        let (x, y) = self.mouse;
        self.buttons
            .iter()
            .find(|(_, b)| x >= b.x && y >= b.y && x < b.x + b.w && y < b.y + b.h)
            .map(|b| b.0)
    }
    fn draw(&mut self) {
        let size = self.win.as_ref().unwrap().inner_size();
        let (Some(w), Some(h)) = (size.width.try_into().ok(), size.height.try_into().ok()) else {
            return;
        };
        let mut surface = self.surface.take().unwrap();
        surface.resize(w, h).unwrap();
        let mut buf = surface.buffer_mut().unwrap();
        buf.fill(BG);
        let (z, off) = viewport(size.width, size.height);
        let mut p = Sheet {
            data: &mut buf,
            stride: size.width as usize,
            w: W,
            h: H,
            z,
            off,
            fonts: &mut self.fonts,
            buttons: vec![],
            mouse: self.mouse,
            focus: self.focus,
            down: self.down,
        };
        p.panel(
            &self.args,
            self.state.as_ref(),
            self.selected.as_ref(),
            self.applying || self.state.is_none() && self.busy,
            self.applying,
            self.modal,
            &self.notice,
            self.stopped_here,
        );
        self.buttons = p.buttons;
        buf.present().unwrap();
        self.surface = Some(surface)
    }
}
impl ApplicationHandler<Done> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win.is_some() {
            return;
        }
        let opened = (|| -> std::result::Result<_, String> {
            let w = Arc::new(
                el.create_window(
                    branded_window()
                        .with_title("UNPM  ·  UN-AgentLink")
                        .with_inner_size(winit::dpi::LogicalSize::new(W, H))
                        .with_min_inner_size(winit::dpi::LogicalSize::new(750., 480.)),
                )
                .map_err(|e| e.to_string())?,
            );
            let ctx = softbuffer::Context::new(w.clone()).map_err(|e| e.to_string())?;
            let surface = softbuffer::Surface::new(&ctx, w.clone()).map_err(|e| e.to_string())?;
            Ok((w, surface))
        })();
        let (w, surface) = match opened {
            Ok(x) => x,
            Err(e) => {
                self.display_error = Some(e);
                el.exit();
                return;
            }
        };
        self.surface = Some(surface);
        self.win = Some(w);
        #[cfg(windows)]
        if self.args[0] == "--agent-login" && self.state.is_none() && !self.busy {
            self.args[0] = "--agent-gui".into();
            self.busy = true;
            self.applying = true;
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                let notice = status::login().err().map(|e| {
                    crate::language::format(
                        crate::language::Msg::ServiceCanceled,
                        &[("error", &format!("{e:#}"))],
                    )
                });
                let state = status::read(&[]).map_err(|e| {
                    crate::language::format(
                        crate::language::Msg::ServiceStatusError,
                        &[("error", &format!("{e:#}"))],
                    )
                });
                let _ = proxy.send_event(Done {
                    state,
                    notice,
                    stopped: false,
                });
            });
            return;
        }
        self.work(None)
    }
    fn user_event(&mut self, _: &ActiveEventLoop, d: Done) {
        self.buttons.clear();
        self.down = None;
        self.busy = false;
        self.applying = false;
        self.deadline = Instant::now() + Duration::from_secs(5);
        match d.state {
            Ok(s) => {
                if self.state.as_ref() != Some(&s) {
                    self.stopped_here = d.stopped && s.mode == State::Stopped;
                    if !self
                        .selected
                        .as_ref()
                        .is_some_and(|v| s.choices.contains(v))
                    {
                        self.selected = s.choices.first().cloned();
                    }
                    self.focus = None;
                    self.notice =
                        crate::language::msg(crate::language::Msg::ServiceStatusChecked).into();
                }
                #[cfg(windows)]
                if !s.warning.is_empty() {
                    self.notice = s.warning.clone();
                }
                self.state = Some(s);
                if let Some(n) = d.notice {
                    self.notice = n
                }
            }
            Err(err) => {
                self.state = None;
                self.notice = err
            }
        }
        self.redraw()
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if !self.busy && self.modal.is_none() && self.down.is_none() {
            if Instant::now() >= self.deadline {
                self.work(None)
            }
            el.set_control_flow(ControlFlow::WaitUntil(self.deadline))
        } else {
            el.set_control_flow(ControlFlow::Wait)
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        match ev {
            #[cfg(windows)]
            WindowEvent::CloseRequested if self.busy || status::running() => {
                self.notice =
                    crate::language::msg(crate::language::Msg::ServiceWaitForTheOperationToFinish)
                        .into();
                self.redraw()
            }
            WindowEvent::CloseRequested if !self.applying => el.exit(),
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::Resized(_)
            | WindowEvent::Focused(false)
            | WindowEvent::CursorLeft { .. } => {
                self.mouse = (-1., -1.);
                self.down = None;
                self.redraw()
            }
            WindowEvent::CursorMoved { position, .. } => {
                let size = self.win.as_ref().unwrap().inner_size();
                let (z, o) = viewport(size.width, size.height);
                let old = self.hit();
                self.mouse = (position.x as f32 / z - o.0, position.y as f32 / z - o.1);
                if old != self.hit() {
                    self.redraw()
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let hit = self.hit();
                if state == ElementState::Pressed {
                    self.down = hit;
                    self.focus = hit
                } else if let Some(a) = self.down.take()
                    && Some(a) == hit
                {
                    self.invoke(a)
                }
                self.redraw()
            }
            WindowEvent::ModifiersChanged(m) => self.shift = m.state().shift_key(),
            WindowEvent::KeyboardInput { event, .. }
                if event.state.is_pressed() && !event.repeat =>
            {
                match event.logical_key {
                    Key::Named(NamedKey::F5) => self.invoke(Refresh),
                    Key::Named(NamedKey::Escape) => self.invoke(Cancel),
                    Key::Named(NamedKey::Tab) if !self.buttons.is_empty() => {
                        let n = self.buttons.len();
                        let i = self.buttons.iter().position(|b| Some(b.0) == self.focus);
                        let j = if self.shift {
                            i.unwrap_or(0) + n - 1
                        } else {
                            i.map_or(0, |v| v + 1)
                        };
                        self.focus = Some(self.buttons[j % n].0);
                        self.redraw()
                    }
                    Key::Named(NamedKey::Enter | NamedKey::Space) => {
                        if let Some(a) = self.focus {
                            self.invoke(a)
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}
pub fn run(args: Vec<String>) -> Result<()> {
    let el = EventLoop::<Done>::with_user_event().build()?;
    #[cfg(windows)]
    let fonts = super::font("segoeui.ttf", "meiryo.ttc")?;
    #[cfg(not(windows))]
    let mut fonts = Fonts::system_latin()?;
    #[cfg(not(windows))]
    let _ = fonts.ensure_japanese();
    language::set_fonts(fonts.missing("あカ日本語").is_none());
    let mut app = App {
        display_error: None,
        args,
        proxy: el.create_proxy(),
        win: None,
        surface: None,
        fonts: [fonts],
        state: None,
        notice: language::diagnostic(),
        stopped_here: false,
        selected: None,
        modal: None,
        busy: false,
        applying: false,
        deadline: Instant::now(),
        buttons: vec![],
        mouse: (-1., -1.),
        focus: None,
        down: None,
        shift: false,
    };
    el.run_app(&mut app)?;
    if let Some(error) = app.display_error {
        anyhow::bail!("{error}")
    }
    Ok(())
}
