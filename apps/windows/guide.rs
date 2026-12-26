//! A moving picture of ending an app from the corner of the taskbar.
use super::*;
use crate::language::{Msg, msg};
use unuit_ui::software::mix_rgb;

/// One moment of the picture. The page is drawn again only when this changes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Frame {
    at: (f32, f32),
    /// Where a press spreads, and how far it has.
    ring: Option<(f32, f32, f32)>,
    /// How far the list of icons, the menu and the mark at the end have appeared.
    list: f32,
    menu: f32,
    gone: f32,
    /// The pointer is on the last item.
    chosen: bool,
    right: bool,
    /// The instruction this moment belongs to.
    pub phase: usize,
}

const CORNER: (f32, f32) = (446., 300.);
const ICON: (f32, f32) = (381., 196.);
const QUIT: (f32, f32) = (450., 157.);
const LENGTH: f32 = 8.2;
/// Moments that show the three instructions as still pictures, and the part to show.
pub(super) const STILLS: [(f32, [f32; 4]); 3] =
    [(2., [286., 98., 270., 230.]), (3.95, [286., 60., 270., 230.]), (5.35, [286., 60., 270., 230.])];
pub(super) const WHOLE: [f32; 4] = [60., 56., 574., 270.];

fn ease(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

pub fn frame(seconds: f32) -> Frame {
    let t = seconds.rem_euclid(LENGTH);
    let path = [(0.3, (120., 70.)), (1.5, CORNER), (2.3, CORNER), (3.4, ICON), (4.3, ICON), (5.3, QUIT)];
    let i = path.iter().rposition(|(from, _)| t >= *from).unwrap_or(0);
    let (from, a) = path[i];
    let (to, b) = path.get(i + 1).copied().unwrap_or((LENGTH, a));
    let e = ease((t - from) / (to - from));
    let ring = [(1.55, CORNER), (3.5, ICON), (5.4, QUIT)]
        .into_iter()
        .map(|(from, p)| (p.0, p.1, (t - from) / 0.5))
        .find(|r| (0. ..=1.).contains(&r.2));
    Frame {
        at: (a.0 + (b.0 - a.0) * e, a.1 + (b.1 - a.1) * e),
        ring,
        list: ease((t - 1.75) / 0.2),
        menu: ease((t - 3.7) / 0.15),
        gone: ease((t - 5.9) / 0.3),
        chosen: t > 4.9,
        right: t > 3.2 && t < 4.2,
        phase: if t < 2.3 { 0 } else if t < 4.3 { 1 } else { 2 },
    }
}

/// The page around the moving parts, kept so that a tick does not draw all of it again.
pub struct Still {
    pub product: String,
    pub at: Bounds,
    pub phase: usize,
    pub stride: usize,
    /// Filled once the page is complete.
    pub pixels: Vec<u32>,
}

impl Sheet<'_> {
    /// Draws the part `view` of the picture into `b`. What does not fit into the part is left out.
    pub(super) fn guide(&mut self, a: &App, product: &str, b: Bounds, view: [f32; 4], f: &Frame) {
        self.guide_desk(b, view);
        self.guide_moves(a, product, b, view, f);
    }
    /// The parts that never change.
    pub(super) fn guide_desk(&mut self, b: Bounds, view: [f32; 4]) {
        let [vx, vy, vw, vh] = view;
        let k = b.w / vw;
        let at = |x: f32, y: f32| (b.x + (x - vx) * k, b.y + (y - vy) * k);
        let part = |x: f32, y: f32, w: f32, h: f32| {
            let (px, py) = at(x, y);
            area(px, py, w * k, h * k)
        };
        let shown = |x: f32, y: f32, w: f32, h: f32| x >= vx && y >= vy && x + w <= vx + vw && y + h <= vy + vh;
        let off = self.off;
        let to = move |p: Bounds| area(p.x + off.0, p.y + off.1, p.w, p.h);
        {
            let mut c = self.canvas(0);
            c.rect_gradient(to(b), 14., 0x2a2450, 0x4b3978, 35., 1.);
            let bar = part(vx, 276., vw, vy + vh - 276.);
            c.rect_radii_alpha(to(bar), [0., 0., 14., 14.], 0x1a1730, 1., 0.);
            c.rect_alpha(to(area(bar.x, bar.y, bar.w, 1.)), 0., 0x5a5478, 1., 0.);
            for i in 0..4 {
                let x = 84. + i as f32 * 46.;
                if shown(x, 287., 30., 30.) {
                    c.rect_alpha(to(part(x, 287., 30., 30.)), 8. * k, if i == 0 { 0x6b63a0 } else { 0x393456 }, 1., 0.);
                }
            }
            let mut line = |pts: &[(f32, f32)], w: f32, ink: u32| {
                for p in pts.windows(2) {
                    let ((x0, y0), (x1, y1)) = (at(p[0].0, p[0].1), at(p[1].0, p[1].1));
                    c.line(x0 + off.0, y0 + off.1, x1 + off.0, y1 + off.1, w * k, ink, 1.);
                }
            };
            if shown(485., 290., 60., 24.) {
                let arc = |r: f32| -> Vec<(f32, f32)> {
                    (0..=8).map(|i| (i as f32 / 8. - 0.5) * 1.6).map(|t| (494.5 + r * t.sin(), 308. - r * t.cos())).collect()
                };
                line(&arc(11.), 2., 0xcfc9e6);
                line(&arc(6.), 2., 0xcfc9e6);
                line(&[(494.5, 307.), (494.5, 307.1)], 3., 0xcfc9e6);
                line(&[(534., 298.), (536., 302.), (534., 306.)], 1.6, 0xcfc9e6);
            }
        }
        if shown(485., 290., 60., 24.) {
            let horn = [(520., 299.), (524., 299.), (530., 294.), (530., 310.), (524., 305.), (520., 305.)];
            let horn = horn.map(|p| at(p.0, p.1)).map(|p| [p.0 + off.0, p.1 + off.1]);
            self.canvas(0).polygon_alpha(&horn, 0xcfc9e6, 1.);
        }
        if shown(566., 284., 60., 34.) {
            let (x, y) = at(566., 286.);
            self.txt(x, y, 66. * k, 12. * k, 0, 0xcfc9e6, "12:00");
            self.txt(x, y + 15. * k, 66. * k, 12. * k, 0, 0xcfc9e6, "2027/01/01");
        }
    }
    /// Everything that comes, goes or moves.
    pub(super) fn guide_moves(&mut self, a: &App, product: &str, b: Bounds, view: [f32; 4], f: &Frame) {
        let [vx, vy, vw, vh] = view;
        let k = b.w / vw;
        let at = |x: f32, y: f32| (b.x + (x - vx) * k, b.y + (y - vy) * k);
        let part = |x: f32, y: f32, w: f32, h: f32| {
            let (px, py) = at(x, y);
            area(px, py, w * k, h * k)
        };
        let shown = |x: f32, y: f32, w: f32, h: f32| x >= vx && y >= vy && x + w <= vx + vw && y + h <= vy + vh;
        let off = self.off;
        let to = move |p: Bounds| area(p.x + off.0, p.y + off.1, p.w, p.h);
        let poly = |s: &mut Self, pts: &[(f32, f32)], ink: u32| {
            let pts: Vec<_> = pts.iter().map(|p| at(p.0, p.1)).map(|p| [p.0 + off.0, p.1 + off.1]).collect();
            s.canvas(0).polygon_alpha(&pts, ink, 1.);
        };
        if shown(430., 286., 32., 32.) {
            let lit = f.list > 0. && f.gone < 1. || f.at == CORNER;
            self.canvas(0).rect_alpha(to(part(430., 286., 32., 32.)), 8. * k, if lit { 0x3b3560 } else { 0x26223f }, 1., 0.);
            let p = [at(439., 305.), at(446., 298.), at(453., 305.)].map(|p| (p.0 + off.0, p.1 + off.1));
            let mut c = self.canvas(0);
            c.line(p[0].0, p[0].1, p[1].0, p[1].1, 2.4 * k, 0xffffff, 1.);
            c.line(p[1].0, p[1].1, p[2].0, p[2].1, 2.4 * k, 0xffffff, 1.);
        }
        if f.list > 0. {
            let panel = part(293., 166. + 8. * (1. - f.list), 176., 106.);
            let mut c = self.canvas(0);
            c.glow(to(panel), 14. * k, 12. * k, 0, 0.4 * f.list);
            c.rect_alpha(to(panel), 14. * k, 0x2b2647, f.list, 0.);
            c.rect_alpha(to(panel), 14. * k, 0x5a5478, f.list, 1.);
            for i in [0usize, 2, 3, 4, 5] {
                let (x, y) = (325. + (i % 3) as f32 * 56., 196. + (i / 3) as f32 * 46.);
                c.rect_alpha(to(part(x - 11., y - 11., 22., 22.)), 6. * k, 0x5a5478, f.list, 0.);
            }
            let left = f.list * (1. - f.gone);
            let cell = to(part(ICON.0 - 19., ICON.1 - 19., 38., 38.));
            c.rect_alpha(cell, 9. * k, 0xffd277, 0.14 * left, 0.);
            c.rect_alpha(cell, 9. * k, 0xffd277, left, 2. * k);
            if left > 0. {
                let icon = part(ICON.0 - 13., ICON.1 - 13., 26., 26.);
                self.tile_icon(a, product, icon.x, icon.y, icon.w, (left * 255.) as u8);
            }
        }
        if f.gone > 0. {
            let (x, y) = at(ICON.0, ICON.1);
            let mut c = self.canvas(0);
            c.circle(x + off.0, y + off.1, 15. * k, MINT, f.gone, 0.);
            let p = [at(374., 196.), at(379., 201.), at(388., 191.)].map(|p| (p.0 + off.0, p.1 + off.1));
            c.line(p[0].0, p[0].1, p[1].0, p[1].1, 3. * k, 0x14372c, f.gone);
            c.line(p[1].0, p[1].1, p[2].0, p[2].1, 3. * k, 0x14372c, f.gone);
        }
        let menu = f.menu * (1. - f.gone);
        if menu > 0. {
            let paper = part(386., 68., 150., 112.);
            let last = part(391., 140., 140., 34.);
            {
                let mut c = self.canvas(0);
                c.glow(to(paper), 10. * k, 12. * k, 0, 0.4 * menu);
                c.rect_alpha(to(paper), 10. * k, 0xf6f3fb, menu, 0.);
                c.rect_alpha(to(last), 7. * k, if f.chosen { 0x6b4fc4 } else { 0xe9e2fa }, menu, 0.);
            }
            // Text has no opacity of its own; it comes in once the paper is there.
            if menu > 0.6 {
                for (i, key) in [Msg::CloseMenuOpen, Msg::CloseMenuSettings, Msg::CloseMenuQuit].into_iter().enumerate() {
                    let quit = i == 2;
                    let (x, y) = at(406., 79. + i as f32 * 33. + if quit { 1. } else { 0. });
                    let ink = if !quit { 0x7d7694 } else if f.chosen { 0xffffff } else { 0x2a1f52 };
                    self.txt(x, y, 116. * k, 14.5 * k, usize::from(quit), mix_rgb(0xf6f3fb, ink, menu), msg(key));
                }
            }
        }
        if let Some((x, y, e)) = f.ring
            && shown(x, y, 0., 0.)
        {
            let p = at(x, y);
            self.canvas(0).circle(p.0 + off.0, p.1 + off.1, (5. + 22. * e) * k, GOLD, 1. - e, 3. * k);
        }
        let (x, y) = f.at;
        let arrow = [(0., 0.), (0., 25.), (6., 19.5), (10., 28.5), (15., 26.3), (11., 17.3), (19.5, 17.3)];
        let grown = arrow.map(|(px, py)| (x + 7. + (px - 7.) * 1.17, y + 14. + (py - 14.) * 1.13));
        poly(self, &grown, 0x1a1730);
        poly(self, &arrow.map(|(px, py)| (x + px, y + py)), 0xffffff);
        if f.right {
            // A mouse with its right button lit.
            let (mx, my) = (x + 24., y + 8.);
            let mouse = to(part(mx, my, 18., 25.));
            let mut c = self.canvas(0);
            c.rect_alpha(mouse, 9. * k, 0xffffff, 1., 0.);
            c.rect_radii_alpha(to(part(mx + 9., my, 9., 11.)), [0., 9. * k, 0., 0.], 0xffb648, 1., 0.);
            c.rect_alpha(mouse, 9. * k, 0x1a1730, 1., 1.4 * k);
            c.rect_alpha(to(part(mx + 8.4, my, 1.3, 11.)), 0., 0x1a1730, 1., 0.);
            c.rect_alpha(to(part(mx, my + 10.5, 18., 1.3)), 0., 0x1a1730, 1., 0.);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_still_picture_shows_its_own_instruction() {
        assert_eq!(STILLS.map(|(t, _)| frame(t).phase), [0, 1, 2]);
        let [corner, icon, quit] = STILLS.map(|(t, _)| frame(t));
        assert!(corner.at == CORNER && corner.list == 1. && corner.menu == 0.);
        assert!(icon.at == ICON && icon.right && icon.menu == 1. && !icon.chosen);
        assert!(quit.at.0 > 445. && quit.chosen && quit.gone == 0.);
        for (t, [x, y, w, h]) in STILLS {
            let at = frame(t).at;
            assert!(at.0 > x && at.0 + 45. < x + w && at.1 > y && at.1 < y + h, "the pointer is in the picture");
        }
        assert_eq!(frame(0.), frame(LENGTH));
    }
}
