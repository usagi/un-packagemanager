//! Drawing of the apps page, the history and the settings.
use super::*;
use super::home::{Pick, Step};
use crate::language::{Msg, format, msg};
use crate::notify_shell::changes;
use std::sync::OnceLock;

pub(super) const MARGIN: f32 = 28.;
const NAV_H: f32 = 60.;
const SERIF: usize = 3;
pub(super) const PEACH: u32 = 0xffb98a;
const ROSE: u32 = 0xf5a3b1;
const EDGE: u32 = 0x4a4468;
const CHIP: u32 = 0x1b1932;
/// Icon corners as a share of the icon size.
pub(super) const ROUND: f32 = 0.24;

type Picture = (usize, usize, Vec<u8>);
fn picture(cache: &'static OnceLock<Picture>, bytes: &[u8]) -> &'static Picture {
    cache.get_or_init(|| {
        let mut r = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().unwrap();
        let mut data = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut data).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba);
        (info.width as usize, info.height as usize, data)
    })
}

/// Places that depend only on the window size.
pub(super) struct Plan {
    pub(super) side_x: f32,
    pub(super) side_w: f32,
    pub(super) cx: f32,
    pub(super) width: f32,
    pub(super) top: f32,
    pub(super) act_y: f32,
    pub(super) shelf_y: f32,
    pub(super) small: bool,
}
impl Plan {
    fn new(w: f32, h: f32) -> Self {
        Self::with(w, h, if h < 620. { 118. } else { 148. })
    }
    /// The same page without the shelf.
    pub(super) fn bare(w: f32, h: f32) -> Self {
        Self::with(w, h, 26.)
    }
    fn with(w: f32, h: f32, shelf: f32) -> Self {
        let small = h < 620.;
        let side_w = (w * 0.27).clamp(250., 344.);
        let side_x = w - MARGIN - side_w;
        let shelf_y = h - shelf;
        Self {
            side_x,
            side_w,
            cx: (side_x - 8.) * 0.5,
            width: side_x - 24.,
            top: if small { 130. } else { 156. },
            act_y: shelf_y - if small { 78. } else { 94. },
            shelf_y,
            small,
        }
    }
    fn hero_h(&self) -> f32 {
        self.act_y - 8. - self.top
    }
    fn box_size(&self, open: bool) -> f32 {
        if open {
            (self.hero_h() * 0.48).min((self.hero_h() - 98.) / 1.15).max(48.).min(self.width * 0.23).min(210.)
        } else {
            (self.hero_h() * 0.72).min(self.width * 0.4).min(280.)
        }
    }
}

pub(super) struct Gift {
    pub(super) row: u32,
    pub(super) product: String,
    pub(super) name: String,
    pub(super) from: String,
    pub(super) to: String,
    pub(super) step: Option<Step>,
}

impl Sheet<'_> {
    pub(super) fn width(&mut self, t: &str, size: f32, font: usize) -> f32 {
        self.canvas(font).text_size(t, size, 4000.).map_or(0., |s| s.0)
    }
    pub(super) fn mid(&mut self, cx: f32, y: f32, w: f32, size: f32, font: usize, color: u32, t: &str) {
        let tw = (self.width(t, size, font) + 2.).min(w);
        self.txt(cx - tw * 0.5, y, tw, size, font, color, t);
    }
    /// Wrapped text. Returns the height used.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn para(&mut self, x: f32, y: f32, w: f32, size: f32, step: f32, color: u32, t: &str, max: usize) -> f32 {
        let t: String = t.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let ranges = self
            .canvas(0)
            .prepare(&t, size, step, Mode::Wrap(w))
            .map(|p| p.plan().lines().map(|l| l.bytes()).collect::<Vec<_>>())
            .unwrap_or_default();
        let cut = ranges.len() > max;
        let n = ranges.len().min(max);
        for (i, r) in ranges.into_iter().take(max).enumerate() {
            let line = if cut && i + 1 == n { format!("{}…", t[r].trim_end()) } else { t[r].trim_end().to_owned() };
            self.txt(x, y + i as f32 * step, w + 8., size, 0, color, &line);
        }
        n as f32 * step
    }
    pub(super) fn chip_width(&mut self, t: &str) -> f32 {
        self.width(t, 14., 1) + 32.
    }
    pub(super) fn chip(&mut self, act: Act, x: f32, y: f32, w: f32, t: &str, state: &GateState) {
        let b = area(x, y, w, 38.);
        let ready = *state == GateState::Ready;
        let on = ready && self.hot(b);
        self.shape(b, 11., if on { SEL } else { CHIP }, 0.);
        self.shape(b, 11., if on { LILAC } else if ready { EDGE } else { LINE }, 1.);
        self.center(b, 14., if ready { TEXT } else { 0x7d769a }, t);
        if ready {
            self.hit(act, b);
        }
    }
    pub(super) fn chips(&mut self, x: f32, y: f32, w: f32, list: &[(Act, &str, GateState)]) {
        let (mut cx, mut cy) = (x, y);
        for (act, t, state) in list {
            let cw = self.chip_width(t).min(w);
            if cx > x && cx + cw > x + w + 0.5 {
                cx = x;
                cy += 46.;
            }
            if matches!(act, Act::Launch(_)) && *state == GateState::Ready {
                self.gold(*act, area(cx, cy, cw, 38.), t, state);
            } else {
                self.chip(*act, cx, cy, cw, t, state);
            }
            cx += cw + 8.;
        }
    }
    fn chip_rows(&mut self, w: f32, list: &[(Act, &str, GateState)]) -> usize {
        let (mut cx, mut rows) = (0., 1);
        for (_, t, _) in list {
            let cw = self.chip_width(t).min(w);
            if cx > 0. && cx + cw > w + 0.5 {
                cx = 0.;
                rows += 1;
            }
            cx += cw + 8.;
        }
        rows
    }
    /// The one next step. At most one of these on a page.
    pub(super) fn gold(&mut self, act: Act, b: Bounds, t: &str, state: &GateState) {
        let ready = *state == GateState::Ready;
        let on = ready && self.hot(b);
        let a = self.area(b.x, b.y, b.w, b.h);
        let mut c = self.canvas(0);
        if ready {
            c.glow(a, 14., if on { 26. } else { 18. }, 0xffc566, if on { 0.34 } else { 0.24 });
            let (s, e) = if on { (0xffebb8, 0xffd080) } else { (0xffe19b, 0xffc566) };
            c.rect_gradient(a, 14., s, e, 90., 1.);
        } else {
            c.rect(a, 14., 0x2b2640, 0.);
        }
        let ink = if ready { 0x2a1a08 } else { DIM };
        let size = if b.h < 44. { 14. } else { 16. };
        // Keep the original hit box and wrapping. The symbol needs no font fallback.
        let launch = ready && matches!(act, Act::Launch(_));
        let width = if launch { self.width(t, size, 1) } else { 0. };
        if launch && width + 30. <= b.w
        {
            let x = a.x + (a.w - width - 14.) * 0.5;
            let y = a.y + a.h * 0.5;
            self.canvas(0).polygon_alpha(&[[x, y - 5.], [x + 8., y], [x, y + 5.]], ink, 1.);
            self.center(area(b.x + 14., b.y, b.w - 14., b.h), size, ink, t);
        } else {
            self.center(b, size, ink, t);
        }
        if ready {
            self.hit(act, b);
        }
    }
    pub(super) fn tile_icon(&mut self, a: &App, id: &str, x: f32, y: f32, size: f32, opacity: u8) {
        let b = self.area(x, y, size, size);
        let px = (b.w * self.z).round().max(1.) as u32;
        if let Some(m) = a.shelf.fitted(id, px, ROUND) {
            let _ = self.canvas(0).blit_rgba(&m, px as usize, px as usize, b, opacity);
            return;
        }
        let dim = opacity as f32 / 255.;
        self.canvas(0).rect_gradient(b, size * ROUND, 0x4b3f7c, 0x2a2350, 90., dim);
        let title = a.shelf.title(id);
        let short = title.trim_start_matches("U.N. ").trim_start_matches("UN-").trim_start_matches("un-");
        let letter = short.chars().next().unwrap_or('?').to_uppercase().to_string();
        self.center(area(x, y, size, size), size * 0.44, mix(BG, TEXT, dim), &letter);
    }

    pub(super) fn backdrop(&mut self, a: &mut App, open: Option<bool>, bare: bool) {
        let key = (self.data.len(), self.stride, open, bare);
        if let Some((k, pixels)) = &a.backdrop
            && *k == key
        {
            self.data.copy_from_slice(pixels);
            return;
        }
        let (w, h) = (self.w, self.h);
        let plan = if bare { Plan::bare(w, h) } else { Plan::new(w, h) };
        {
            let mut c = self.canvas(0);
            c.radial_gradient(plan.cx, plan.top + plan.hero_h() * 0.8, w * 0.46, h * 0.5, 0x3b2c66, 0.36, 0x3b2c66, 0.);
            c.radial_gradient(plan.cx, h, w * 0.66, h * 0.36, 0x4a2f6e, 0.4, 0x4a2f6e, 0.);
        }
        if let Some(open) = open {
            static OPEN: OnceLock<Picture> = OnceLock::new();
            static CLOSED: OnceLock<Picture> = OnceLock::new();
            let s = plan.box_size(open);
            let u = s / 100.;
            let bottom = plan.act_y - 8.;
            // The pictures use the same units: the box spans 0..100 in both directions.
            let (p, x, y, pw, ph) = if open {
                (picture(&OPEN, include_bytes!("gift-open.png")), plan.cx - 145. * u, bottom - 180. * u, 290. * u, 180. * u)
            } else {
                (picture(&CLOSED, include_bytes!("gift-closed.png")), plan.cx - 55. * u, bottom - 110. * u, 110. * u, 110. * u)
            };
            let b = area(x + self.off.0, y + self.off.1, pw, ph);
            let _ = self.canvas(0).blit_rgba(&p.2, p.0, p.1, b, 255);
        }
        a.backdrop = Some((key, self.data.to_vec()));
    }

    pub(super) fn nav(&mut self, a: &mut App) {
        self.brand(MARGIN, 11., false);
        // The running version, on the same baseline as the name beside it.
        let (w, version) = (self.w, env!("CARGO_PKG_VERSION"));
        let vw = self.width(version, 12., 0);
        self.txt(MARGIN + 147., 26., vw + 4., 12., 0, DIM, version);
        let mut x = MARGIN + 173. + vw;
        let tab = |s: &mut Self, act: Act, x: f32, t: &str, on: bool| {
            let tw = s.width(t, 15., 1);
            let b = area(x - 10., 12., tw + 20., 36.);
            let ink = if on || s.hot(b) { TEXT } else { DIM };
            s.txt(x, 18., tw + 4., 15., 1, ink, t);
            if on {
                s.block(x, 44., tw, 2., 1., TEXT);
            }
            s.hit(act, b);
            tw
        };
        let versions = a.page == Page::Update && a.update_tab != UpdateTab::Overview;
        if a.bundled.is_some() {
            let front = a.page == Page::Update && !versions;
            x += tab(self, Act::Home, x, msg(Msg::PageNavUpdate), front) + 30.;
            if a.gate_state(Act::OpenVersionPicker) == GateState::Ready || versions {
                x += tab(self, Act::OpenVersionPicker, x, msg(Msg::HomeVersions), versions) + 30.;
            }
            tab(self, Act::Log, x, msg(Msg::HomeNavLog), a.page == Page::Log);
            let t = language::label();
            let cw = self.chip_width(t);
            self.chip(Act::Language, w - MARGIN - cw, 11., cw, t, &a.gate_state(Act::Language));
            return;
        }
        let apps = matches!(a.page, Page::Home | Page::Update);
        let back = if a.page == Page::Update { Act::Back } else { Act::Home };
        x += tab(self, back, x, msg(Msg::HomeNavApps), apps) + 30.;
        tab(self, Act::Log, x, msg(Msg::HomeNavLog), a.page == Page::Log);
        let t = msg(Msg::HomeNavSettings);
        let sx = w - MARGIN - self.width(t, 15., 1);
        tab(self, Act::Settings, sx, t, a.page == Page::Settings);
        if a.page == Page::Home {
            let fw = (w * 0.2).clamp(170., 236.);
            a.caret = self.search(&mut a.query, sx - fw - 26., 11., fw);
        }
    }

    pub(super) fn title(&mut self, t: &str, small: bool, w: f32) {
        let mut size = if small { 26. } else { 33. };
        while size > 20. && self.width(t, size, SERIF) > w {
            size -= 1.;
        }
        self.txt(MARGIN, if small { 62. } else { 70. }, w, size, SERIF, TEXT, t);
    }

    pub(super) fn home(&mut self, a: &mut App) {
        let plan = Plan::new(self.w, self.h);
        let gifts = gifts(a);
        let guided = guided(a);
        let items = a.shelf_items();
        let first = !items.is_empty() && a.rows.is_empty() && a.found.is_empty() && a.batch.is_none() && a.bundled.is_none();
        self.backdrop(a, guided.is_none().then_some(!gifts.is_empty() || first), false);
        self.nav(a);
        let mut head = a.heading();
        if first {
            head.title = msg(Msg::HomeChooseFirst).into();
            head.sub = msg(Msg::HomeChooseFirstSub).into();
        }
        self.title(&head.title, plan.small, plan.width);
        let (sub, ink) = if a.notice.is_empty() { (head.sub, 0xc9c2de) } else { (a.notice.clone(), LILAC) };
        self.txt(MARGIN + 1., if plan.small { 100. } else { 120. }, plan.width, 14.5, 0, ink, &sub);
        match &guided {
            Some(product) => self.way_out(a, &plan, product),
            None if first => self.showcase(a, &plan, &items),
            None => self.gifts(a, &plan, &gifts),
        }
        self.next_step(a, &plan);
        self.shelf_row(a, &plan, &items);
        self.side(a, &plan);
    }

    fn showcase(&mut self, a: &App, plan: &Plan, items: &[Pick]) {
        const PAGE: usize = 3;
        let at = items.iter().position(|p| *p == a.pick).unwrap_or(0);
        let start = at / PAGE * PAGE;
        let count = (items.len() - start).min(PAGE);
        let gap = ((plan.width - 44.) / count as f32).min(220.);
        let above_ears = plan.hero_h() - plan.box_size(true) * 1.15 - 46.;
        let size = above_ears.clamp(36., 122.).min(gap * 0.68);
        self.orbit(plan, gap * (count - 1) as f32 * 0.5 + size, size);
        for (i, &pick) in items[start..start + count].iter().enumerate() {
            let Pick::New(index) = pick else { continue };
            let product = &a.shelf.entries[index].product;
            let t = i as f32 - (count - 1) as f32 * 0.5;
            let x = plan.cx + t * gap;
            let y = plan.top + 8. + t.abs() * size * 0.25;
            let b = area(x - gap * 0.5 + 3., y - 5., gap - 6., size + 40.);
            let icon = area(x - size * 0.5, y, size, size);
            let selected = a.pick == pick;
            let color = if selected { GOLD } else { LILAC };
            let bounds = self.area(icon.x, icon.y, size, size);
            self.canvas(0).glow(bounds, size * ROUND, size * 0.26, color, if selected { 0.42 } else { 0.16 });
            self.tile_icon(a, &product.id, icon.x, y, size, 255);
            if selected || self.hot(b) {
                self.shape(area(icon.x - 5., y - 5., size + 10., size + 10.), size * ROUND + 5., color, 2.);
            }
            self.mid(x, y + size + 11., gap - 10., 15., 1, if selected { GOLD } else { TEXT }, &product.name);
            self.hit(Act::Gift(pick), b);
        }
    }

    fn orbit(&mut self, plan: &Plan, span: f32, size: f32) {
        let radius = span.max(plan.width * 0.32).min(plan.width * 0.5 - 12.);
        let top = plan.top + size * 0.42;
        let box_size = plan.box_size(true);
        let bottom = plan.act_y - 8. - box_size * 0.43;
        let (cx, cy) = (plan.cx + self.off.0, (top + bottom) * 0.5 + self.off.1);
        let mut c = self.canvas(0);
        for tilt in [-1., 1.] {
            let point = |i: usize| {
                let (sin, cos) = (i as f32 * std::f32::consts::TAU / 128.).sin_cos();
                (cx + radius * cos, cy + (bottom - top) * (sin * 0.5 + tilt * cos * 0.14))
            };
            let mut last = point(0);
            for i in 1..=128 {
                let (x, y) = point(i);
                if (x - cx).abs() > box_size * 0.48 || y < cy {
                    if tilt < 0. {
                        c.line(last.0, last.1, x, y, 1., GOLD, 0.32);
                    } else {
                        c.line(last.0, last.1, (x + last.0) * 0.5, (y + last.1) * 0.5, 1., LILAC, 0.40);
                    }
                }
                last = (x, y);
            }
        }
    }

    fn update_badge(&mut self, x: f32, y: f32, step: &Step) {
        let ink = match step {
            Step::Done(_) => MINT,
            Step::Failed(_) => ROSE,
            Step::Downloading(..) | Step::Applying | Step::Closing => GOLD,
            Step::Queued | Step::Left => return,
            _ => PEACH,
        };
        self.dot(x, y, 14., BG);
        self.dot(x, y, 11.5, ink);
        match step {
            Step::Done(_) => {
                let (x, y) = (x + self.off.0, y + self.off.1);
                let mut c = self.canvas(0);
                c.line(x - 6., y, x - 2., y + 4., 2.6, BG, 1.);
                c.line(x - 2., y + 4., x + 6., y - 5., 2.6, BG, 1.);
            }
            Step::Failed(_) => {
                self.block(x - 1.5, y - 7., 3., 9., 1.5, BG);
                self.dot(x, y + 5.5, 1.7, BG);
            }
            Step::Downloading(done, total) if *total > 0 => {
                self.dot(x, y, 12., EDGE);
                self.dot(x, y, 8., BG);
                let fraction = (*done as f32 / *total as f32).min(1.);
                let (x, y) = (x + self.off.0, y + self.off.1);
                let mut c = self.canvas(0);
                let mut last = (x, y - 10.);
                for i in 1..=32 {
                    let (sin, cos) = (fraction * std::f32::consts::TAU * i as f32 / 32.).sin_cos();
                    let end = (x + 10. * sin, y - 10. * cos);
                    c.line(last.0, last.1, end.0, end.1, 3.5, GOLD, 1.);
                    last = end;
                }
            }
            Step::Applying | Step::Closing | Step::Downloading(..) => self.star(x, y, 8., BG),
            _ => {
                for dx in [-5., 2.] {
                    self.block(x + dx, y - 5., 3., 10., 1., BG);
                }
            }
        }
    }

    pub(super) fn gifts(&mut self, a: &App, plan: &Plan, gifts: &[Gift]) {
        let shown = gifts.len().min(5);
        if shown == 0 {
            return;
        }
        let hero = plan.hero_h();
        // The ears reach a little above the box.
        let size = (hero - plan.box_size(true) * 1.1 - 58.).clamp(40., 116.);
        let gap = if shown > 1 { ((plan.width - 120.) / (shown - 1) as f32).min((size * 2.1).max(150.)) } else { 0. };
        let size = if shown > 1 { size.min(gap - 24.) } else { size };
        let tw = if shown > 1 { gap - 6. } else { 300. };
        if a.batch.is_some() {
            self.orbit(plan, gap * (shown - 1) as f32 * 0.5 + size, size);
        }
        let selected = matches!(a.pick, Pick::App(_)).then_some(a.pick);
        for (i, g) in gifts.iter().take(shown).enumerate() {
            let t = i as f32 - (shown - 1) as f32 * 0.5;
            let s = if t.abs() < 0.1 || shown == 2 { size } else { size * 0.88 };
            let x = plan.cx + t * gap;
            let y = plan.top + t.abs() * hero * if shown == 2 { 0.08 } else { 0.15 };
            let b = self.area(x - s * 0.5, y, s, s);
            self.canvas(0).glow(b, s * ROUND, s * 0.24, 0xffd277, 0.26);
            self.tile_icon(a, &g.product, x - s * 0.5, y, s, 255);
            if selected == Some(Pick::App(g.row)) {
                self.shape(area(x - s * 0.5 - 5., y - 5., s + 10., s + 10.), s * ROUND + 5., TEXT, 2.);
            }
            let ty = y + s + 8.;
            self.mid(x, ty, tw, 15., 1, TEXT, &g.name);
            let ly = ty + 21.;
            match &g.step {
                None => {
                    let from = format!("{} → ", g.from);
                    let (fw, vw) = (self.width(&from, 13.5, 0), self.width(&g.to, 13.5, 0) + 2.);
                    if fw + vw <= tw {
                        let sx = x - (fw + vw) * 0.5;
                        self.txt(sx, ly, fw + 6., 13.5, 0, 0xc9c2de, &from);
                        self.txt(sx + fw, ly, vw + 4., 13.5, 0, GOLD, &g.to);
                    } else {
                        self.mid(x, ly, tw, 13.5, 0, GOLD, &g.to);
                    }
                }
                Some(step) => {
                    let (text, ink) = step_text(step, &g.to);
                    self.mid(x, ly, tw, 13.5, 0, ink, &text);
                    self.update_badge(x + s * 0.5 - 4., y + 5., step);
                }
            }
            if a.page == Page::Home {
                self.hit(Act::Gift(Pick::App(g.row)), area(x - tw.max(s) * 0.5, y, tw.max(s), s + 50.));
            }
        }
        if gifts.len() > shown {
            let more = format(Msg::HomeMore, &[("count", &(gifts.len() - shown).to_string())]);
            self.txt(plan.width - 60., plan.top - 4., 90., 13.5, 0, SOFT, &more);
        }
    }

    /// How to end an app that stays in the corner of the taskbar.
    pub(super) fn way_out(&mut self, a: &mut App, plan: &Plan, product: &str) {
        let (w, h) = (plan.width - 32., plan.act_y - plan.top - 14.);
        let Some(f) = a.guide_frame else {
            let [_, _, vw, vh] = guide::STILLS[0].1;
            let gap = 12.;
            let pw = ((w - gap * 2.) / 3.).min((h - 48.) * vw / vh);
            let x = plan.cx - (pw * 3. + gap * 2.) * 0.5;
            let y = plan.top + (h - 48. - pw * vh / vw).max(0.) * 0.4;
            for (i, (t, view)) in guide::STILLS.into_iter().enumerate() {
                let px = x + i as f32 * (pw + gap);
                self.guide(a, product, area(px, y, pw, pw * vh / vw), view, &guide::frame(t));
                self.number(px + 12., y + pw * vh / vw + 18., i, true);
                self.para(px + 32., y + pw * vh / vw + 8., pw - 36., 13.5, 19., TEXT, &if i == 1 { msg(Msg::CloseGuideIconShort).to_owned() } else { guide_line(i, "") }, 2);
            }
            return;
        };
        let [_, _, vw, vh] = guide::WHOLE;
        let pw = w.min(h * vw / vh);
        let b = area(plan.cx - pw * 0.5, plan.top + (h - pw * vh / vw) * 0.5, pw, pw * vh / vw);
        self.guide_desk(b, guide::WHOLE);
        // The moving parts come last, over a copy of the finished page.
        a.guide_still = Some(guide::Still { product: product.into(), at: b, phase: f.phase, stride: self.stride, pixels: vec![] });
    }
    fn number(&mut self, cx: f32, cy: f32, i: usize, on: bool) {
        self.dot(cx, cy, 11.5, if on { GOLD } else { 0x2b2547 });
        self.center(area(cx - 12., cy - 11., 24., 22.), 13., if on { 0x2a1a08 } else { LILAC }, &(i + 1).to_string());
    }
    /// Numbered lines, one of them lit. Returns where the next text goes.
    fn steps(&mut self, x: f32, y: f32, w: f32, lines: &[String; 3], now: Option<usize>) -> f32 {
        let mut y = y;
        for (i, t) in lines.iter().enumerate() {
            let on = now == Some(i);
            self.number(x + 12., y + 11., i, on);
            y += self.para(x + 34., y, w - 34., 14., 21., if on { TEXT } else { 0xc9c2de }, t, 2).max(21.) + 11.;
        }
        y
    }
    /// The panel of an app that keeps its update waiting.
    pub(super) fn waiting_side(&mut self, a: &App, j: &home::Job, x: f32, y: f32, w: f32, bottom: f32) {
        let guided = a.guided().is_some_and(|g| g.row == j.row);
        let mut acts = vec![];
        if j.step == Step::Waiting {
            acts.push((Act::CloseGuide, msg(if guided { Msg::CloseHowBack } else { Msg::CloseHow }), GateState::Ready));
            if a.batch.as_ref().is_some_and(|b| b.closable().count() > 1) {
                acts.push((Act::CloseApp(j.row), msg(Msg::CloseNowThis), GateState::Ready));
            }
        }
        let end = if acts.is_empty() { bottom } else { self.side_chips(x, bottom, w, &acts) };
        let name = [("name", j.name.as_str())];
        let (y, text) = match &j.step {
            Step::Asking => (y, msg(Msg::CloseAskingText).to_owned()),
            Step::Parts(p) if !p.by.is_empty() => {
                let file = home::list(&p.files);
                let part = match &p.what {
                    Some(what) => format(Msg::CloseUsedPart, &[("what", what), ("file", &file)]),
                    None => file,
                };
                (y, format(Msg::CloseUsedText, &[("by", &home::list(&p.by)), ("part", &part)]))
            }
            Step::Parts(_) if j.product == portable::PRODUCT => (y, format!("{} {}", msg(Msg::ClosePartsText), msg(Msg::ClosePartsGame))),
            Step::Parts(p) => (y, format(Msg::ClosePartsFiles, &[("text", msg(Msg::ClosePartsText)), ("file", &home::list(&p.files))])),
            _ if guided => {
                let lines = [0, 1, 2].map(|i| guide_line(i, &j.name));
                (self.steps(x, y, w, &lines, a.guide_frame.map(|f| f.phase)), msg(Msg::CloseGuideText).to_owned())
            }
            _ => {
                let lines = [msg(Msg::ClosePlanGet).to_owned(), format(Msg::ClosePlanClose, &name), msg(Msg::ClosePlanSwap).to_owned()];
                let now = (j.step == Step::Closing).then_some(1);
                (self.steps(x, y, w, &lines, now), msg(Msg::ClosePlanText).to_owned())
            }
        };
        self.para(x, y, w, 13.5, 21., SOFT, &text, ((end - y) / 21.).floor().max(0.) as usize);
    }
    /// What the user can do about the apps an update waits for.
    fn close_step(&mut self, a: &App, plan: &Plan, b: &home::Batch) {
        let y = plan.act_y;
        let Some(j) = b.focus(a.pick).filter(|j| j.app()) else {
            let cw = self.chip_width(msg(Msg::HomeStopWaiting)) + 14.;
            return self.chip(Act::StopBatch, plan.cx - cw * 0.5, y + 8., cw, msg(Msg::HomeStopWaiting), &GateState::Ready);
        };
        let names: Vec<_> = b.closable().map(|j| j.name.as_str()).collect();
        let (act, label) = match &j.step {
            Step::Waiting if names.len() > 1 => (Some(Act::CloseApps), format(Msg::CloseNowMany, &[("count", &names.len().to_string())])),
            Step::Waiting => (Some(Act::CloseApps), msg(Msg::CloseNow).to_owned()),
            // Opening the app would not end what another one started.
            Step::Parts(p) if !p.by.is_empty() => (None, String::new()),
            Step::Parts(_) => (Some(Act::OpenAgain(j.row)), msg(Msg::CloseReopen).to_owned()),
            // One that cannot be asked would only stay silent again.
            Step::Still(false) => (None, String::new()),
            _ => (Some(Act::CloseApp(j.row)), msg(Msg::CloseAgain).to_owned()),
        };
        let stop = msg(if j.step == Step::Waiting && a.bundled.is_some() { Msg::CloseLaterButton } else { Msg::HomeStopWaiting });
        let sw = self.chip_width(stop);
        let gold = act.is_some() && matches!(j.step, Step::Waiting | Step::Parts(_));
        let gh = if plan.small { 44. } else { 50. };
        let mw = match act {
            None => 0.,
            Some(_) if gold => self.width(&label, 16., 1) + 60. + 10.,
            Some(_) => self.chip_width(&label) + 10.,
        };
        let x = plan.cx - (mw + sw) * 0.5;
        if let Some(act) = act {
            if gold {
                self.gold(act, area(x, y, mw - 10., gh), &label, &GateState::Ready);
            } else {
                self.chip(act, x, y + 8., mw - 10., &label, &GateState::Ready);
            }
        }
        self.chip(Act::StopBatch, x + mw, if gold { y + (gh - 38.) * 0.5 } else { y + 8. }, sw, stop, &GateState::Ready);
        if j.step == Step::Waiting {
            let note = format(Msg::CloseWarn, &[("name", &names.join(if language::japanese() { "、" } else { ", " }))]);
            self.mid(plan.cx, y + gh + 8., plan.width, 13., 0, 0xc9c2de, &note);
        }
    }

    pub(super) fn next_step(&mut self, a: &App, plan: &Plan) {
        let y = plan.act_y;
        let note_y = y + if plan.small { 51. } else { 60. };
        if a.busy {
            let (label, share) = match a.progress {
                Some(portable::TransferProgress::Downloading { done, total }) => {
                    let p = if total == 0 { 0. } else { done as f32 / total as f32 };
                    (format(Msg::HomeStepDownloading, &[("percent", &format!("{:.0}", p * 100.))]), p)
                }
                _ => (msg(Msg::HomeStepApplying).into(), 1.),
            };
            self.mid(plan.cx, y, plan.width, 14., 1, TEXT, &label);
            let bw = (plan.width * 0.5).min(320.);
            self.block(plan.cx - bw * 0.5, y + 26., bw, 5., 2.5, LINE);
            self.block(plan.cx - bw * 0.5, y + 26., (bw * share.clamp(0., 1.)).max(5.), 5., 2.5, LILAC);
            if a.cancel_flag.is_some() && a.gate_state(Act::CancelTransfer) == GateState::Ready {
                let t = msg(Msg::HomeStop);
                let cw = self.chip_width(t);
                self.chip(Act::CancelTransfer, plan.cx - cw * 0.5, y + 38., cw, t, &GateState::Ready);
            }
            return;
        }
        let plain = |s: &mut Self, act: Act, t: &str| {
            let cw = s.chip_width(t) + 14.;
            s.chip(act, plan.cx - cw * 0.5, y + 8., cw, t, &a.gate_state(act));
        };
        if let Some(b) = &a.batch {
            return if b.only_waiting() {
                self.close_step(a, plan, b)
            } else if b.running && b.count(|s| *s == Step::Closing) > 0 {
                // The request cannot be taken back; it is answered within seconds.
            } else if b.running {
                plain(self, Act::StopBatch, msg(Msg::HomeStop))
            } else {
                plain(self, Act::CloseBatch, msg(Msg::HomeClose))
            };
        }
        let arrived = a.arrived();
        if arrived.is_empty() {
            if a.bundled.is_none() || !a.rows.is_empty() || a.shelf.entries.is_empty() {
                plain(self, Act::Reload, msg(if a.bundled.is_none() { Msg::CheckCatalog } else { Msg::HomeCheckAgain }));
                if !a.rows.is_empty() {
                    self.mid(plan.cx, note_y - 6., plan.width, 13., 0, DIM, msg(Msg::HomeBoxNote));
                }
            }
            return;
        }
        let label = match arrived.as_slice() {
            [one] => format(Msg::HomeUpdateName, &[("name", &a.app_name(one))]),
            many => format(Msg::HomeUpdateAll, &[("count", &many.len().to_string())]),
        };
        let gw = (self.width(&label, 16., 1) + 60.).min(plan.width);
        self.gold(Act::UpdateAll, area(plan.cx - gw * 0.5, y, gw, if plan.small { 44. } else { 50. }), &label, &a.gate_state(Act::UpdateAll));
        let size: f64 = arrived.iter().filter_map(|r| a.offer_for(r)).map(Offer::megabytes).sum();
        let mut note = match arrived.len() {
            1 => format!("{} MB   ", megabytes(size)),
            _ => format(Msg::HomeTotal, &[("size", &megabytes(size))]),
        };
        let open: Vec<_> = arrived.iter().filter(|r| r.in_use).map(|r| a.app_name(r)).collect();
        if !open.is_empty() {
            note.push_str(if language::japanese() { "" } else { " " });
            let agent = arrived.iter().any(|r| r.in_use && LaunchMode::for_product(&r.product) == LaunchMode::AgentLink);
            let key = match (UPDATES_WHILE_OPEN, agent) {
                (true, _) => Msg::PageReopenNote,
                (_, true) => Msg::HomeInUseNote,
                _ => Msg::CloseAskNote,
            };
            note.push_str(&format(key, &[("name", &open.join(", "))]));
        }
        self.mid(plan.cx, note_y, plan.width, 13., 0, DIM, &note);
    }

    fn shelf_row(&mut self, a: &mut App, plan: &Plan, items: &[Pick]) {
        let y = plan.shelf_y;
        self.line(MARGIN, y, self.w - MARGIN * 2., LINE);
        let (tw, icon, th) = if plan.small { (96., 34., 80.) } else { (108., 50., 102.) };
        let room = ((self.w - MARGIN * 2. - 24.) / tw).floor().max(1.) as usize;
        let max_first = items.len().saturating_sub(room);
        a.shelf_first = a.shelf_first.min(max_first);
        let mut x = MARGIN;
        let mut group = None;
        for pick in items.iter().skip(a.shelf_first).take(room) {
            let new = matches!(pick, Pick::New(_));
            if group != Some(new) {
                if group.is_some() {
                    self.block(x + 11., y + 14., 1., th + 14., 0., LINE);
                    x += 24.;
                }
                let t = msg(if new { Msg::HomeShelfNew } else { Msg::HomeShelfMine });
                self.txt(x + 8., y + 9., (self.w - x - 16.).clamp(20., 220.), 13., 1, DIM, t);
                group = Some(new);
            }
            let ty = y + 33.;
            let b = area(x, ty, tw - 4., th);
            if *pick == a.pick {
                self.shape(b, 13., 0x2b2547, 0.);
                self.shape(b, 13., TEXT, 1.5);
            } else if self.hot(b) {
                self.shape(b, 13., 0x1f1b38, 0.);
            }
            let (id, name, note, ink) = match *pick {
                Pick::App(row) => {
                    let Some(r) = a.rows.iter().find(|r| r.id == row) else { continue };
                    let (note, ink) = if r.problem.is_some() {
                        (msg(Msg::HomeTileCheck).to_owned(), PEACH)
                    } else if r.in_use {
                        (msg(Msg::HomeTileUse).to_owned(), PEACH)
                    } else {
                        (r.version.to_string(), 0x9d96ba)
                    };
                    (r.product.clone(), a.app_name(r), note, ink)
                }
                Pick::New(i) => {
                    let p = &a.shelf.entries[i].product;
                    let (label, color) = if a.preview_only(&p.id) { (Msg::PreviewOnly, LILAC) } else { (Msg::HomeTileAdd, 0x9d96ba) };
                    (p.id.clone(), p.name.clone(), msg(label).to_owned(), color)
                }
                Pick::Found(i) => {
                    let f = &a.found[i];
                    (f.id.clone(), a.shelf.title(&f.id).to_owned(), msg(Msg::HomeTileFound).to_owned(), LILAC)
                }
            };
            let cx = x + (tw - 4.) * 0.5;
            let lift = if plan.small { 5. } else { 8. };
            self.tile_icon(a, &id, cx - icon * 0.5, ty + lift, icon, if new { 120 } else { 255 });
            self.mid(cx, ty + lift + icon + 4., tw - 12., 12.5, 0, SOFT, &name);
            self.mid(cx, ty + lift + icon + 21., tw - 12., 11.5, 0, ink, &note);
            self.hit(Act::Shelf(*pick), b);
            x += tw;
        }
        let hidden = max_first - a.shelf_first;
        if hidden > 0 {
            let t = format(Msg::HomeMore, &[("count", &hidden.to_string())]);
            let w = self.width(&t, 13., 1);
            let b = area(self.w - MARGIN - w - 12., y + 6., w + 12., 24.);
            let ink = if self.hot(b) { TEXT } else { LILAC };
            self.txt(b.x + 6., b.y + 3., w + 4., 13., 1, ink, &t);
            self.hit(Act::MoreShelf, b);
        }
    }

    fn side(&mut self, a: &App, plan: &Plan) {
        let (x, w) = (plan.side_x, plan.side_w);
        let y = NAV_H + 20.;
        let bottom = plan.shelf_y - 14.;
        let head = |s: &mut Self, id: &str, name: &str, line: &str, ink: u32| {
            s.tile_icon(a, id, x, y, 54., 255);
            s.txt(x + 68., y + 2., w - 68., 19., 1, TEXT, name);
            s.txt(x + 68., y + 30., w - 68., 13.5, 0, ink, line);
            s.links(a, x + 68., y + 53., w - 68.);
        };
        let y0 = y + if a.shown().is_some() { 88. } else { 72. };
        match a.pick {
            Pick::App(id) => {
                let Some(r) = a.rows.iter().find(|r| r.id == id) else { return };
                let job = a.batch.as_ref().and_then(|b| b.jobs.iter().find(|j| j.row == id));
                // Right after a change the panel is about the version that is now in place.
                let settled = job.is_some_and(|j| j.step.done());
                let offer = (r.update && !settled).then(|| a.offer_for(r)).flatten();
                let (line, ink) = if let Some(j) = job {
                    step_text(&j.step, &j.to.to_string())
                } else if let Some(o) = offer {
                    let day = o.published_at.as_deref().map(day).unwrap_or_default();
                    (format!("{} → {}  {day}", r.version, o.version), 0xc9c2de)
                } else if a.feed_state_for(&r.product) == FeedState::Ready && r.problem.is_none() {
                    (format!("{}  {}", r.version, msg(Msg::HomeLatestShort)), 0xc9c2de)
                } else {
                    (r.version.to_string(), 0xc9c2de)
                };
                head(self, &r.product, &a.app_name(r), &line, ink);
                if let Some(j) = job.filter(|j| j.app() && (j.step.waits() || j.step == Step::Closing)) {
                    return self.waiting_side(a, j, x, y0, w, bottom);
                }
                let several = a.arrived().len() > 1;
                let mut acts = vec![];
                if offer.is_some() && several && a.batch.is_none() {
                    acts.push((Act::UpdateOne(id), msg(Msg::HomeUpdateThis), a.gate_state(Act::UpdateOne(id))));
                }
                let service = LaunchMode::for_product(&r.product) != LaunchMode::Application;
                // Programs that were already connected keep running the version they started with.
                let agent = LaunchMode::for_product(&r.product) == LaunchMode::AgentLink;
                let reload = agent && settled;
                let waiting = cfg!(windows) && agent && job.is_some_and(|j| j.step == Step::Waiting);
                if !service {
                    acts.push((Act::Launch(id), msg(Msg::HomeLaunch), a.gate_state(Act::Launch(id))));
                }
                let review = match &r.first_run_attention {
                    Ok(0) | Err(_) => None,
                    Ok(n) => Some(format(Msg::ViewFirstRunReview, &[("count", &n.to_string())])),
                };
                if let Some(t) = &review {
                    acts.push((Act::OpenFirstRunReview(id), t, a.gate_state(Act::OpenFirstRunReview(id))));
                }
                acts.push((Act::Review(id), msg(Msg::HomeVersions), a.gate_state(Act::Review(id))));
                acts.push((Act::OpenFolder(id), msg(Msg::HomeFolder), a.gate_state(Act::OpenFolder(id))));
                acts.push((Act::Forget(id), msg(Msg::HomeRemove), a.gate_state(Act::Forget(id))));
                let failed = match job.map(|j| &j.step) {
                    Some(Step::Failed(e)) => Some(e),
                    _ => None,
                };
                let trouble = failed.map(|f| f.detail.as_str()).or(r.problem.as_deref());
                let end = self.side_chips(x, bottom, w, &acts);
                let mut rows = vec![];
                if let (Some(o), None) = (offer, trouble) {
                    rows.push((msg(Msg::HomeSize), format!("{} MB", megabytes(o.megabytes()))));
                    rows.push((msg(Msg::HomeSettingsKept), msg(Msg::HomeSettingsKeptValue).to_owned()));
                } else {
                    rows.push((msg(Msg::HomePlace), display(&r.path)));
                    rows.push((
                        msg(Msg::HomeReceive),
                        msg(match r.channel {
                            Channel::Stable => Msg::HomeStable,
                            Channel::Preview => Msg::HomePreview,
                            Channel::Manual => Msg::HomeManual,
                        })
                        .to_owned(),
                    ));
                }
                // In a low window the changes and the advice matter more than the facts.
                let need = if reload || waiting || failed.is_some() { 168. } else { 80. };
                if (offer.is_some() || reload || waiting || failed.is_some()) && end - rows.len() as f32 * 36. - y0 < need {
                    rows.clear();
                }
                let end = self.facts(x, end, w, &rows);
                let lines = |from: f32| ((end - from) / 21.).floor().max(0.) as usize;
                if let Some(t) = trouble {
                    let mut ty = y0;
                    if let Some(f) = failed {
                        ty += self.para(x, ty, w, 14., 21., SOFT, f.kind.note(), 3) + 8.;
                    }
                    self.para(x, ty, w, 13.5, 21., PEACH, t, lines(ty));
                } else if waiting {
                    self.para(x, y0, w, 14., 21., PEACH, msg(Msg::AgentWaiting), lines(y0));
                } else if let Some(Step::Done(later)) = job.map(|j| &j.step).filter(|_| !agent && later_of(job)) {
                    self.para(x, y0, w, 14., 21., PEACH, &format(Msg::CloseLaterText, &[("by", &home::list(later))]), lines(y0));
                } else if let Some(o) = offer {
                    self.changes(o, true, x, y0, w, end);
                } else {
                    let text = match (reload, service) {
                        (true, _) => msg(Msg::HomeReloadText),
                        (_, true) => msg(Msg::HomeServiceText),
                        _ => summary(a, &r.product),
                    };
                    let used = self.para(x, y0, w, 14., 21., SOFT, text, lines(y0));
                    if !reload {
                        self.pictures(a, x, y0 + used + 12., w, end - y0 - used - 22.);
                    }
                }
            }
            Pick::New(i) => {
                let Some(e) = a.shelf.entries.get(i) else { return };
                let p = &e.product;
                let only = a.preview_only(&p.id);
                let get = msg(if only { Msg::GetPreview } else { Msg::HomeGet });
                let offer = a.install_offer();
                let line = match offer {
                    Some(o) if only => format!("{} · {}", msg(Msg::PreviewOnly), o.version),
                    Some(o) => o.version.to_string(),
                    None if a.feed_state_for(&p.id) == FeedState::Ready => msg(Msg::HomeNoOffer).to_owned(),
                    None => a.status_for(&p.id).to_owned(),
                };
                head(self, &p.id, &p.name, &line, 0xc9c2de);
                let main = a.arrived().is_empty() && a.batch.is_none();
                let mut acts = vec![];
                if !main {
                    acts.push((Act::Install, get, a.gate_state(Act::Install)));
                }
                let mut end = bottom;
                if !acts.is_empty() {
                    end = self.side_chips(x, bottom, w, &acts);
                }
                if main {
                    end -= 54.;
                    self.gold(Act::Install, area(x, end, w, 46.), get, &a.gate_state(Act::Install));
                    end -= 14.;
                }
                if only {
                    end -= 50.;
                    self.para(x, end, w, 13., 19., SOFT, msg(Msg::PreviewSubscription), 2);
                } else {
                    // Which versions to receive is chosen before installing.
                    let half = (w - 8.) * 0.5;
                    end -= 42.;
                    for (k, (c, t)) in [(Channel::Stable, Msg::HomeStable), (Channel::Preview, Msg::HomePreview)].into_iter().enumerate() {
                        let b = area(x + k as f32 * (half + 8.), end, half, 34.);
                        self.segment(Act::SetChannel(c), b, msg(t), a.install_channel == c, a.gate_state(Act::SetChannel(c)) == GateState::Ready);
                    }
                    end -= 28.;
                    self.txt(x, end, w, 13., 1, DIM, msg(Msg::HomeReceive));
                }
                end -= 8.;
                let used = self.para(x, y0, w, 14., 21., SOFT, summary(a, &p.id), 4);
                // In a low window the pictures take the place of the size, which the next page shows.
                let room = end - y0 - used - 22.;
                let pictures = a.shelf.art.as_ref().is_some_and(|a| !a.shots.is_empty());
                if let Some(o) = offer
                    && (!pictures || room >= 100.)
                {
                    end = self.facts(x, end, w, &[(msg(Msg::HomeSize), format!("{} MB", megabytes(o.megabytes())))]);
                }
                self.pictures(a, x, y0 + used + 12., w, end - y0 - used - 22.);
            }
            Pick::Found(i) => {
                let Some(f) = a.found.get(i) else { return };
                head(self, &f.id, a.shelf.title(&f.id), &f.version, 0xc9c2de);
                let mut end = bottom;
                if f.listed {
                    end = self.side_chips(x, bottom, w, &[(Act::Adopt(i), msg(Msg::HomeAdopt), a.gate_state(Act::Adopt(i)))]);
                }
                let end = self.facts(x, end, w, &[(msg(Msg::HomePlace), display(&f.path))]);
                let text = msg(if f.listed { Msg::HomeFoundText } else { Msg::HomeUnlistedText });
                self.para(x, y0, w, 14., 21., SOFT, text, ((end - y0) / 21.).max(0.) as usize);
            }
        }
    }
    /// The changes of one version in a few lines, with a way to the full text.
    pub(super) fn changes(&mut self, o: &Offer, newer: bool, x: f32, y: f32, w: f32, end: f32) {
        self.txt(x, y, w, 13.5, 1, LILAC, msg(if newer { Msg::HomeChanges } else { Msg::PageContents }));
        if o.body.is_some() {
            let t = msg(Msg::PageFullText);
            let tw = self.width(t, 13., 0) + 4.;
            let b = area(x + w - tw - 6., y - 3., tw + 12., 26.);
            let ink = if self.hot(b) { TEXT } else { DIM };
            self.txt(b.x + 6., y, tw, 13., 0, ink, t);
            self.block(b.x + 6., y + 19., tw - 4., 1., 0., mix(BG, ink, 0.5));
            self.hit(Act::OpenReleaseNotes, b);
        }
        let list = changes(o.body.as_deref().unwrap_or_default(), language::japanese(), 12);
        let mut ly = y + 27.;
        if list.is_empty() {
            self.para(x, ly, w, 14., 21., DIM, msg(Msg::HomeNoChanges), 1);
        }
        for t in list {
            let left = ((end - ly) / 21.).floor().max(0.) as usize;
            if left == 0 {
                break;
            }
            self.dot(x + 4., ly + 10.5, 3., 0x8d7bbd);
            ly += self.para(x + 18., ly, w - 18., 14., 21., 0xeee7f5, &t, left.min(3)) + 5.;
        }
    }
    /// The pages of the product, as quiet links.
    fn links(&mut self, a: &App, x: f32, y: f32, w: f32) {
        let mut lx = x;
        for act in [Act::OpenUrlHomepage, Act::OpenUrlDownload] {
            let Some(url) = a.link(act) else { continue };
            // A repository is not called a website.
            let t = match act {
                Act::OpenUrlDownload => msg(Msg::HomeDownload),
                _ if url.starts_with("https://github.com/") => "GitHub",
                _ => msg(Msg::HomeWebsite),
            };
            let tw = self.width(t, 13., 0) + 2.;
            if lx + tw > x + w {
                return;
            }
            let b = area(lx - 5., y - 3., tw + 10., 26.);
            let ink = if self.hot(b) { TEXT } else { LILAC };
            self.txt(lx, y, tw + 4., 13., 0, ink, t);
            self.block(lx, y + 19., tw - 2., 1., 0., mix(BG, ink, 0.5));
            self.hit(act, b);
            lx += tw + 18.;
        }
    }
    /// The pictures of the product: the first one large, the others below it.
    fn pictures(&mut self, a: &App, x: f32, y: f32, w: f32, room: f32) {
        let n = a.shelf.art.as_ref().map_or(0, |a| a.shots.len());
        let cell = (w - 3. * 8.) / 4.;
        if n == 0 || room < cell * 0.62 {
            return;
        }
        let strip = if n > 1 { cell * 0.62 + 8. } else { 0. };
        // In a low window a row of small ones says more than one that is hardly larger.
        let first = room - strip >= 96.;
        let mut sy = y;
        if first {
            let h = (room - strip).min(w * 0.62);
            let used = self.picture(a, 0, area(x, y, w, h));
            sy += used + 8.;
        }
        let from = usize::from(first);
        for k in 0..(n - from).min(4) {
            self.picture(a, from + k, area(x + k as f32 * (cell + 8.), sy, cell, cell * 0.62));
        }
        if n - from > 4 {
            // The rest can be reached from any picture that is shown large.
            let t = format!("+{}", n - from - 4);
            let tw = self.width(&t, 12., 1) + 12.;
            let b = area(x + w - tw, sy + cell * 0.62 - 20., tw, 20.);
            self.shape(b, 5., BG, 0.);
            self.center(b, 12., TEXT, &t);
        }
    }
    /// One picture at the top of `b`. Returns the height used.
    fn picture(&mut self, a: &App, i: usize, b: Bounds) -> f32 {
        let Some(shot) = a.shelf.art.as_ref().and_then(|a| a.shots.get(i)) else { return 0. };
        let media::Shot::Ready(m) = shot else {
            self.shape(b, 6., CHIP, 0.);
            self.shape(b, 6., LINE, 1.);
            if matches!(shot, media::Shot::Failed(_)) {
                self.center(area(b.x + 4., b.y, b.w - 8., b.h), 11., DIM, msg(Msg::HomeNoPicture));
                self.hit(Act::Photo(i), b);
            }
            return b.h;
        };
        let size = m.size();
        let h = b.h.min(b.w * size.1 / size.0);
        let on = area(b.x, b.y, h * size.0 / size.1, h);
        let to = self.area(on.x, on.y, on.w, on.h);
        media::image(&mut self.canvas(0), to, m);
        self.shape(on, 3., if self.hot(on) { LILAC } else { EDGE }, 1.);
        self.hit(Act::Photo(i), on);
        h
    }
    /// The page as it was, dark, behind a picture that is shown large.
    fn behind(&mut self, a: &mut App, grown: f32) {
        let kept = a.photo_under.take().filter(|(stride, page)| *stride == self.stride && page.len() == self.data.len());
        if let Some((_, page)) = &kept {
            self.data.copy_from_slice(page);
        } else {
            // Nothing there answers to the pointer or to keys.
            let was = (self.mouse, self.focus.take(), self.down.take());
            self.mouse = (-1., -1.);
            self.home(a);
            (self.mouse, self.focus, self.down) = was;
            self.buttons.clear();
            (a.caret, a.guide_still, a.guide_frame) = (None, None, None);
        }
        if grown < 1. {
            // Drawing the page takes longer than a step, so the movement starts after it.
            if let (None, Some((_, since))) = (&kept, &mut a.photo_from) {
                *since = std::time::Instant::now();
            }
            a.photo_under = kept.or_else(|| Some((self.stride, self.data.to_vec())));
        }
        let keep = 256 - (150. * grown) as u32;
        for p in self.data.iter_mut() {
            *p = ((*p & 0xff00ff) * keep >> 8 & 0xff00ff) | ((*p & 0xff00) * keep >> 8 & 0xff00);
        }
    }
    /// One picture large, over the page it belongs to.
    pub(super) fn photo(&mut self, a: &mut App, i: usize) {
        let grown = a.photo_from.map_or(1., |(_, since)| media::growth(since));
        self.behind(a, grown);
        let Some(art) = &a.shelf.art else { return };
        let ready = art.ready();
        let sizes = ready.iter().filter_map(|k| match &art.shots[*k] {
            media::Shot::Ready(m) => Some(m.size()),
            _ => None,
        });
        let (card, view) = media::card(self.w, self.h, sizes);
        a.photo_at = Some(card);
        if let (Some((from, _)), true) = (a.photo_from, grown < 1.) {
            let at = |a: f32, b: f32| a + (b - a) * grown;
            let b = area(at(from.x, view.x), at(from.y, view.y), at(from.w, view.w), at(from.h, view.h));
            // The small picture is enough while it moves.
            if let Some(media::Shot::Ready(m)) = art.shots.get(i) {
                let to = self.area(b.x, b.y, b.w, b.h);
                media::moving_image(self.data, self.stride, self.z, to, m);
            }
            return;
        }
        let edge = self.area(card.x, card.y, card.w, card.h);
        self.canvas(0).glow(edge, 14., 28., 0, 0.7);
        self.shape(card, 14., CARD, 0.);
        self.shape(card, 14., 0x63587e, 1.);
        if let Some(m) = art.largest(i) {
            let to = self.area(view.x, view.y, view.w, view.h);
            let on = media::image(&mut self.canvas(0), to, m);
            let (ox, oy) = self.off;
            self.hit(Act::Photo(i), area(on.x - ox, on.y - oy, on.w, on.h));
        }
        let (mut x, y) = (view.right(), view.bottom() + 11.);
        let mut put = |s: &mut Self, act: Act, bw: f32, t: &str| {
            x -= bw;
            s.button(act, area(x, y, bw, 42.), t, 0);
            x -= 8.;
        };
        put(self, Act::Back, 124., msg(Msg::ViewCloseEsc));
        let mut name = a.shown().map_or(String::new(), |e| e.product.name.clone());
        if ready.len() > 1 {
            put(self, Act::PhotoStep(true), 80., msg(Msg::PhotoNext));
            put(self, Act::PhotoStep(false), 80., msg(Msg::PhotoPrevious));
            let at = ready.iter().position(|k| *k == i).map_or(1, |k| k + 1);
            name = format!("{name}    {at} / {}", ready.len());
        }
        let alt = art.alt(i);
        let (left, tw) = (view.x + 4., x - view.x - 8.);
        self.txt(left, y + if alt.is_empty() { 9. } else { 0. }, tw, 15.5, 1, TEXT, &name);
        self.txt(left, y + 24., tw, 13., 0, SOFT, alt);
    }
    pub(super) fn segment(&mut self, act: Act, b: Bounds, t: &str, on: bool, ready: bool) {
        self.shape(b, 10., if on { 0x2b2547 } else { CHIP }, 0.);
        self.shape(b, 10., if on { TEXT } else { EDGE }, if on { 1.5 } else { 1. });
        self.center(b, 13.5, if !ready { 0x7d769a } else if on { TEXT } else { SOFT }, t);
        if ready {
            self.hit(act, b);
        }
    }
    pub(super) fn side_chips(&mut self, x: f32, bottom: f32, w: f32, acts: &[(Act, &str, GateState)]) -> f32 {
        let y = bottom - self.chip_rows(w, acts) as f32 * 46. + 8.;
        self.chips(x, y, w, acts);
        y - 12.
    }
    /// Rows of name and value, ending at `bottom`. Returns where they start.
    pub(super) fn facts(&mut self, x: f32, bottom: f32, w: f32, rows: &[(&str, String)]) -> f32 {
        let y = bottom - rows.len() as f32 * 36.;
        for (i, (name, value)) in rows.iter().enumerate() {
            let ry = y + i as f32 * 36.;
            self.line(x, ry, w, 0x2c2844);
            let nw = self.width(name, 13.5, 0) + 4.;
            self.txt(x, ry + 8., nw, 13.5, 0, DIM, name);
            let vw = (self.width(value, 13.5, 0) + 4.).min(w - nw - 14.);
            self.txt(x + w - vw, ry + 8., vw, 13.5, 0, TEXT, value);
        }
        y - 10.
    }

    pub(super) fn log(&mut self, a: &mut App) {
        self.backdrop(a, None, true);
        self.nav(a);
        let small = self.h < 620.;
        self.title(msg(Msg::HomeNavLog), small, 400.);
        let (w, h) = (self.w, self.h);
        let mut y = if small { 118. } else { 138. };
        let tw = (w - MARGIN * 2. - 20.).min(900.);
        if a.history.is_empty() {
            self.txt(MARGIN, y, tw, 14.5, 0, SOFT, msg(Msg::ViewNoHistoryYet));
            return;
        }
        for t in a.history.iter().rev() {
            let left = ((h - 84. - y) / 21.).floor();
            if left < 1. {
                break;
            }
            self.dot(MARGIN + 4., y + 10.5, 3., 0x8d7bbd);
            y += self.para(MARGIN + 20., y, tw, 14., 21., TEXT, t, left as usize) + 9.;
        }
        let t = msg(Msg::ViewCopyAll);
        let cw = self.chip_width(t);
        self.chip(Act::Copy, MARGIN, h - 60., cw, t, &GateState::Ready);
    }

    pub(super) fn settings(&mut self, a: &mut App) {
        self.backdrop(a, None, true);
        self.nav(a);
        let small = self.h < 620.;
        self.title(msg(Msg::HomeNavSettings), small, 400.);
        let w = (self.w - MARGIN * 2.).min(860.);
        let step = if small { 74. } else { 92. };
        let mut y = if small { 116. } else { 140. };
        if !a.notice.is_empty() {
            self.txt(MARGIN + 1., y - 14., w, 13.5, 0, LILAC, &a.notice);
            y += 14.;
        }
        let now = manager::current();
        let next = a.cached_runtime.clone().or_else(|| a.runtime.as_ref().map(|r| r.version.clone())).filter(|v| *v > now);
        let version = match &next {
            Some(v) => format(Msg::HomeSetUnpmNew, &[("version", &now.to_string()), ("next", &v.to_string())]),
            None if a.feed_state_for(manager::ID) == FeedState::Ready => {
                format(Msg::HomeSetUnpmLatest, &[("version", &now.to_string())])
            }
            None if a.feed_state_for(manager::ID) == FeedState::Failed => format!("{now}  {}", msg(Msg::HomeOffline)),
            None => format!("{now}  {}", a.status_for(manager::ID)),
        };
        let menu = if cfg!(target_os = "linux") {
            (Msg::PageMenuText, Msg::PageMenuDone)
        } else {
            (Msg::HomeSetStartText, Msg::HomeSetStartDone)
        };
        let rows: [(&str, String, Option<(Act, &str)>); 5] = [
            (msg(Msg::HomeSetLanguage), String::new(), Some((Act::Language, language::label()))),
            (msg(Msg::HomeSetUnpm), version, next.is_some().then(|| (Act::ManagerUpdate, msg(Msg::HomeSetUnpmUpdate)))),
            (
                msg(if cfg!(target_os = "linux") { Msg::PageMenu } else { Msg::HomeSetStart }),
                msg(if a.entries.menu { menu.1 } else { menu.0 }).into(),
                (!a.entries.menu).then(|| (Act::SelfInstall, msg(Msg::HomeSetStartButton))),
            ),
            (
                msg(Msg::HomeSetLinks),
                msg(if a.entries.links { Msg::HomeSetLinksDone } else { Msg::HomeSetLinksText }).into(),
                Some((Act::WebLinks, msg(if a.entries.links { Msg::HomeSetLinksOff } else { Msg::HomeSetLinksButton }))),
            ),
            (msg(Msg::HomeSetFolder), msg(Msg::HomeSetFolderText).into(), Some((Act::Register, msg(Msg::HomeSetFolderButton)))),
        ];
        for (name, text, act) in rows {
            if !FOLDER_DIALOG && act.is_some_and(|(act, _)| act == Act::Register) {
                continue;
            }
            self.line(MARGIN, y, w, LINE);
            let mut room = w;
            if let Some((act, t)) = act {
                let cw = self.chip_width(t).max(96.);
                room -= cw + 24.;
                self.chip(act, MARGIN + w - cw, y + (step - 38.) * 0.5, cw, t, &a.gate_state(act));
            }
            let mid = if text.is_empty() { (step - 24.) * 0.5 } else { step * 0.5 - 24. };
            self.txt(MARGIN, y + mid, room, 16., 1, TEXT, name);
            self.txt(MARGIN, y + mid + 26., room, 13.5, 0, SOFT, &text);
            y += step;
        }
        self.line(MARGIN, y, w, LINE);
    }
}

/// The app whose way out is on the page, with the moment of the moving picture.
pub(super) fn guided(a: &mut App) -> Option<String> {
    let product = a.guided().map(|j| j.product.clone());
    a.guide_frame = (product.is_some() && motion_allowed()).then(|| guide::frame(a.guide_from.elapsed().as_secs_f32()));
    product
}
pub(super) fn gifts(a: &App) -> Vec<Gift> {
    if let Some(b) = &a.batch {
        return b
            .jobs
            .iter()
            .map(|j| Gift {
                row: j.row,
                product: j.product.clone(),
                name: j.name.clone(),
                from: j.from.to_string(),
                to: j.to.to_string(),
                step: Some(j.step.clone()),
            })
            .collect();
    }
    a.arrived()
        .iter()
        .filter_map(|r| {
            Some(Gift {
                row: r.id,
                product: r.product.clone(),
                name: a.app_name(r),
                from: r.version.to_string(),
                to: a.offer_for(r)?.version.to_string(),
                step: None,
            })
        })
        .collect()
}
fn guide_line(i: usize, name: &str) -> String {
    match i {
        0 => msg(Msg::CloseGuideCorner).to_owned(),
        1 => format(Msg::CloseGuideIcon, &[("name", name)]),
        _ => msg(Msg::CloseGuideQuit).to_owned(),
    }
}
fn later_of(job: Option<&home::Job>) -> bool {
    job.is_some_and(|j| matches!(&j.step, Step::Done(l) if !l.is_empty()))
}
pub(super) fn step_text(step: &Step, to: &str) -> (String, u32) {
    match step {
        Step::Queued => (msg(Msg::HomeStepQueued).into(), DIM),
        Step::Waiting => (msg(Msg::HomeStepWaiting).into(), PEACH),
        Step::Closing => (msg(Msg::CloseStepClosing).into(), PEACH),
        Step::Asking => (msg(Msg::CloseStepAsking).into(), PEACH),
        Step::Parts(p) if !p.by.is_empty() => (msg(Msg::CloseStepUsed).into(), PEACH),
        Step::Still(_) | Step::Parts(_) => (msg(Msg::CloseStepStill).into(), PEACH),
        Step::Downloading(done, total) => {
            let p = if *total == 0 { 0 } else { (done * 100 / total).min(100) };
            (format(Msg::HomeStepDownloading, &[("percent", &p.to_string())]), LILAC)
        }
        Step::Applying => (msg(Msg::HomeStepApplying).into(), LILAC),
        Step::Done(_) => (format(Msg::HomeStepDone, &[("version", to)]), MINT),
        Step::Left => (msg(Msg::HomeStepLeft).into(), DIM),
        Step::Failed(f) => (f.kind.title().into(), ROSE),
    }
}
pub(super) fn summary<'a>(a: &'a App, id: &str) -> &'a str {
    a.shelf.entries.iter().find(|e| e.product.id == id).map_or("", |e| {
        if language::japanese() { &e.product.summary.ja } else { &e.product.summary.en }
    })
}
pub(super) fn megabytes(size: f64) -> String {
    if size < 10. { format!("{:.1}", size.max(0.1)) } else { format!("{size:.0}") }
}
/// "2026-12-25" as people say it.
pub(super) fn day(date: &str) -> String {
    let mut parts = date.get(..10).unwrap_or_default().split('-').skip(1).map(str::parse::<u8>);
    match (language::japanese(), parts.next(), parts.next()) {
        (true, Some(Ok(m)), Some(Ok(d))) => format!("{m}月{d}日"),
        _ => date.get(..10).unwrap_or(date).to_owned(),
    }
}
