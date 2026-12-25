//! The small window that tells the user of a running app about a new version.
use super::home_paint::{ROUND, day, megabytes};
use super::*;
use crate::language::{Msg, format, msg};
use crate::notify_shell::{NotifyDecision, NotifySpec, changes, sanitize_line};

const WIDTH: f32 = 470.;
const PAD: f32 = 24.;

struct Words {
    title: Vec<String>,
    versions: String,
    changes: Vec<Vec<String>>,
}
struct Popup<F: FnOnce()> {
    words: Words,
    icon: Option<media::Bitmap>,
    letter: String,
    height: f32,
    hide_on_blur: bool,
    /// Some systems report a loss before the window ever had the focus.
    focused: bool,
    fonts: [Fonts; 4],
    win: Option<Arc<Window>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    regions: Vec<(Act, Bounds)>,
    pos: (f32, f32),
    pressed: Option<Act>,
    focus: Act,
    /// The outline appears once the keyboard is used.
    keys: bool,
    shown: Option<F>,
    decision: NotifyDecision,
    error: Option<anyhow::Error>,
}

/// Show the window and wait for the answer. `shown` runs once, after the first frame.
pub fn run(spec: &NotifySpec, icon: Option<media::Bitmap>, hide_on_blur: bool, fonts: [Fonts; 4], shown: impl FnOnce()) -> Result<NotifyDecision> {
    let mut fonts = fonts;
    let name = sanitize_line(&spec.product_name, 80);
    let name = if name.is_empty() { sanitize_line(&spec.product_id, 64) } else { name };
    let mut versions = format!("{} → {}", sanitize_line(&spec.installed_version, 40), sanitize_line(&spec.target_version, 40));
    if let Some(d) = &spec.published_at {
        versions += &format!("   {}", day(&sanitize_line(d, 32)));
    }
    versions += &format!("   {} MB", megabytes(spec.megabytes));
    if spec.prerelease {
        versions += &format!("   {}", msg(Msg::PagePreview));
    }
    let list = changes(spec.notes_body.as_deref().unwrap_or_default(), language::japanese(), 3);
    let words = {
        let mut dot = [0; 1];
        let mut p = sheet(&mut dot, 1, 1., WIDTH, 1., &mut fonts, (-1., -1.), None, None);
        let mut title = p.wrap(&format(Msg::PageNotifyTitle, &[("name", &name)]), 18., 28., WIDTH - PAD * 2. - 78.);
        title.truncate(2);
        let wrap = |t: &String| {
            let mut l = p.wrap(&sanitize_line(t, 160), 14., 21., WIDTH - PAD * 2. - 18.);
            l.truncate(2);
            l
        };
        Words { title, versions, changes: list.iter().map(wrap).collect() }
    };
    let rows: usize = words.changes.iter().map(Vec::len).sum();
    let body = if rows == 0 { 0. } else { 18. + rows as f32 * 21. + words.changes.len() as f32 * 5. };
    let events = EventLoop::new()?;
    let short = name.trim_start_matches("U.N. ").trim_start_matches("UN-");
    let mut popup = Popup {
        height: PAD + (words.title.len() as f32 * 28. + 26.).max(60.) + body + 22. + 46. + PAD,
        words,
        icon,
        letter: short.chars().next().unwrap_or('?').to_uppercase().to_string(),
        hide_on_blur,
        focused: false,
        fonts,
        win: None,
        surface: None,
        regions: vec![],
        pos: (-1., -1.),
        pressed: None,
        focus: Act::OpenReleaseNotes,
        keys: false,
        shown: Some(shown),
        decision: NotifyDecision::Later,
        error: None,
    };
    events.run_app(&mut popup)?;
    match popup.error {
        Some(e) => Err(e.context("notification popup failed")),
        None => Ok(popup.decision),
    }
}

#[allow(clippy::too_many_arguments)]
fn sheet<'a>(data: &'a mut [u32], stride: usize, z: f32, w: f32, h: f32, fonts: &'a mut [Fonts], mouse: (f32, f32), focus: Option<Act>, down: Option<Act>) -> Sheet<'a> {
    Sheet { data, stride, w, h, z, off: (0., 0.), fonts, buttons: vec![], mouse, focus, down }
}

impl<F: FnOnce()> Popup<F> {
    fn finish(&mut self, el: &ActiveEventLoop, act: Act) {
        if act == Act::OpenReleaseNotes {
            self.decision = NotifyDecision::ReviewUpdate;
        }
        el.exit();
    }
    fn redraw(&mut self) -> Result<()> {
        let w = self.win.clone().context("window")?;
        let size = w.inner_size();
        let (Some(bw), Some(bh)) = (std::num::NonZeroU32::new(size.width), std::num::NonZeroU32::new(size.height)) else {
            return Ok(());
        };
        let z = w.scale_factor() as f32;
        let surface = self.surface.as_mut().context("surface")?;
        surface.resize(bw, bh).map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut buf = surface.buffer_mut().map_err(|e| anyhow::anyhow!("{e}"))?;
        buf.fill(BG);
        let (lw, lh) = (size.width as f32 / z, size.height as f32 / z);
        let mut p = sheet(&mut buf, size.width as usize, z, lw, lh, &mut self.fonts, self.pos, self.keys.then_some(self.focus), self.pressed);
        p.canvas(0).radial_gradient(PAD + 30., PAD + 30., 220., 170., 0xffd277, 0.13, 0xffd277, 0.);
        p.canvas(0).radial_gradient(lw * 0.5, lh, lw * 0.8, lh * 0.7, 0x4a2f6e, 0.4, 0x4a2f6e, 0.);

        let b = p.area(PAD, PAD, 60., 60.);
        p.canvas(0).glow(b, 60. * ROUND, 14., 0xffd277, 0.26);
        if let Some(icon) = &self.icon {
            let px = (b.w * z).round().max(1.) as usize;
            let _ = p.canvas(0).blit_rgba(&media::fit(icon, px, ROUND), px, px, b, 255);
        } else {
            p.canvas(0).rect_gradient(b, 60. * ROUND, 0x4b3f7c, 0x2a2350, 90., 1.);
            p.center(area(PAD, PAD, 60., 60.), 26., TEXT, &self.letter);
        }
        let mut y = PAD - 2.;
        for t in &self.words.title {
            p.txt(PAD + 78., y, lw - PAD * 2. - 70., 18., 3, TEXT, t);
            y += 28.;
        }
        p.txt(PAD + 79., y + 5., lw - PAD * 2. - 79., 13.5, 0, 0xc9c2de, &self.words.versions);
        y = (y + 28.).max(PAD + 60.) + 18.;
        for item in &self.words.changes {
            p.dot(PAD + 4., y + 10.5, 3., 0x8d7bbd);
            for t in item {
                p.txt(PAD + 18., y, lw - PAD * 2. - 14., 14., 0, 0xeee7f5, t);
                y += 21.;
            }
            y += 5.;
        }
        let y = lh - PAD - 46.;
        let later = msg(Msg::ViewNotifyLater);
        let cw = p.chip_width(later);
        p.gold(Act::OpenReleaseNotes, area(PAD, y, lw - PAD * 2. - cw - 12., 46.), msg(Msg::PageNotifyOpen), &GateState::Ready);
        p.chip(Act::Back, lw - PAD - cw, y + 4., cw, later, &GateState::Ready);
        self.regions = p.buttons;
        buf.present().map_err(|e| anyhow::anyhow!("{e}"))?;
        if let Some(f) = self.shown.take() {
            f();
        }
        Ok(())
    }
    fn target(&self) -> Option<Act> {
        let (x, y) = self.pos;
        self.regions.iter().find(|(_, b)| x >= b.x && x < b.right() && y >= b.y && y < b.bottom()).map(|r| r.0)
    }
}

impl<F: FnOnce()> ApplicationHandler for Popup<F> {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win.is_some() {
            return;
        }
        let made = (|| -> Result<()> {
            let mut attrs = window_attributes()
                .with_title("UNPackageManager")
                .with_resizable(false)
                .with_inner_size(winit::dpi::LogicalSize::new(WIDTH, self.height));
            // Near the clock, where other notices appear.
            if let Some(m) = el.primary_monitor() {
                let (z, size, at) = (m.scale_factor(), m.size(), m.position());
                let x = at.x + size.width as i32 - ((WIDTH as f64 + 32.) * z) as i32;
                let y = at.y + size.height as i32 - ((self.height as f64 + 104.) * z) as i32;
                attrs = attrs.with_position(winit::dpi::PhysicalPosition::new(x.max(at.x), y.max(at.y)));
            }
            let w = Arc::new(el.create_window(attrs)?);
            let ctx = softbuffer::Context::new(w.clone()).map_err(|e| anyhow::anyhow!("{e}"))?;
            self.surface = Some(softbuffer::Surface::new(&ctx, w.clone()).map_err(|e| anyhow::anyhow!("{e}"))?);
            w.request_redraw();
            self.win = Some(w);
            Ok(())
        })();
        if let Err(e) = made {
            self.error = Some(e);
            el.exit();
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, e: E) {
        let Some(w) = self.win.clone() else { return };
        match e {
            E::CloseRequested => return self.finish(el, Act::Back),
            E::Focused(true) => self.focused = true,
            E::Focused(false) if self.hide_on_blur && self.focused => return self.finish(el, Act::Back),
            E::RedrawRequested => {
                if let Err(e) = self.redraw() {
                    self.error = Some(e);
                    el.exit();
                }
                return;
            }
            E::CursorMoved { position, .. } => {
                let z = w.scale_factor() as f32;
                self.pos = (position.x as f32 / z, position.y as f32 / z);
                w.set_cursor(if self.target().is_some() { CursorIcon::Pointer } else { CursorIcon::Default });
            }
            E::CursorLeft { .. } => {
                self.pos = (-1., -1.);
                self.pressed = None;
            }
            E::MouseInput { state, button: MouseButton::Left, .. } => {
                let hit = self.target();
                if state == ElementState::Pressed {
                    self.pressed = hit;
                } else if let Some(act) = hit
                    && self.pressed.take() == hit
                {
                    return self.finish(el, act);
                }
            }
            E::KeyboardInput { event, is_synthetic: false, .. } if event.state == ElementState::Pressed && !event.repeat => {
                match event.logical_key.as_ref() {
                    Key::Named(N::Escape) => return self.finish(el, Act::Back),
                    Key::Named(N::Enter | N::Space) => return self.finish(el, self.focus),
                    Key::Named(N::Tab | N::ArrowLeft | N::ArrowRight) => {
                        self.keys = true;
                        self.focus = if self.focus == Act::Back { Act::OpenReleaseNotes } else { Act::Back };
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        w.request_redraw();
    }
}
