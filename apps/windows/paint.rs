use super::*;
use Act::*;
use unuit::{layout::RowWindow, widgets::Tone};
use unuit_ui::software::Canvas;

fn draw_focus(a: Act) -> bool {
    a != Search
}

include!("sheet.rs");
#[path = "home_paint.rs"]
mod home_paint;
#[path = "pages_paint.rs"]
mod pages_paint;
#[path = "popup.rs"]
pub mod popup;

impl Sheet<'_> {
    /// Returns the text caret, where input candidates belong.
    fn search(&mut self, q: &mut Field, x: f32, y: f32, w: f32) -> Option<(f32, f32, f32)> {
        let h = 38.;
        let b = area(x, y, w, h);
        self.shape(b, 9., CARD, 0.);
        self.shape(
            b,
            9.,
            if self.focus == Some(Search) {
                LILAC
            } else {
                0x524966
            },
            1.,
        );
        self.shape(area(x + 15., y + 11., 12., 12.), 6., SOFT, 1.5);
        for i in 0..5 {
            self.dot(x + 26. + i as f32, y + 22. + i as f32, 1., SOFT)
        }
        self.hit(Search, b);
        let t = q.display().text.into_owned();
        if t.is_empty() && self.focus != Some(Search) {
            self.txt(
                x + 40.,
                y + 9.,
                (w - 50.).max(80.),
                14.,
                0,
                DIM,
                crate::language::msg(crate::language::Msg::ViewSearchNameOrVersionCtrlF),
            );
            return None;
        }
        let inner_w = (w - 82.).max(60.);
        let tb = self.area(x + 40., y + 2., inner_w, h - 4.);
        let active = self.focus == Some(Search);
        let mut caret = None;
        let mut c = self.canvas(0);
        if let Ok(p) = c.prepare(&t, 14., h - 4., Mode::Natural)
            && let Ok(g) = q.layout(p.plan(), inner_w)
        {
            if let Some(r) = g.selection {
                c.rect(tb.local(r.start, 6., r.end - r.start, 22.), 0., SEL, 0.)
            }
            c.text(tb, &p, TEXT, g.scroll);
            if let Some(r) = g.underline {
                c.rect(tb.local(r.start, 27., r.end - r.start, 1.), 0., GOLD, 0.)
            }
            if active && let Some(cx) = g.caret {
                let b = tb.local(cx, 6., 1., 22.);
                c.rect(b, 0., GOLD, 0.);
                caret = Some((b.x, b.y, b.h));
            }
        }
        if !t.is_empty() {
            let cb = area(x + w - 34., y + 2., 30., h - 4.);
            self.center(cb, 18., LILAC, "×");
            self.hit(Clear, cb)
        }
        caret
    }
}

pub fn draw(app: &mut App, buf: &mut [u32], stride: usize) {
    let mut fonts = app.fonts.take().unwrap();
    app.caret = None;
    let (w, h) = (app.win_w, app.win_h);
    let mut p = Sheet {
        data: buf,
        stride,
        w,
        h,
        z: app.scale,
        off: app.offset,
        fonts: &mut fonts,
        buttons: vec![],
        mouse: app.pos,
        focus: app.focus,
        down: app.pressed,
    };

    if app.first_run_prompt.is_some() {
        p.backdrop(app, None, true);
        if let Some(fr) = &app.first_run_prompt
            && let Some(item) = fr.items.get(fr.idx)
        {
            p.first_run(app, fr, item);
        }
    } else if app.pending.is_some() {
        p.backdrop(app, None, true);
        if let Some(task) = &app.pending {
            p.confirm(app, task);
        }
    } else if app.photo {
        let b = p.area(28., 20., w - 56., h - 98.);
        if let Some(m) = app.shelf.shot(app.catalog_id()) {
            media::image(&mut p.canvas(0), b, m, app.scale);
        }
        p.txt(32., h - 60., w - 250., 19., 1, TEXT, app.shelf.title(app.catalog_id()));
        p.button(Photo, area(w - 208., h - 68., 180., 44.), crate::language::msg(crate::language::Msg::ViewCloseEsc), 0);
    } else {
        match app.page {
            Page::Home => p.home(app),
            Page::Log => p.log(app),
            Page::Settings => p.settings(app),
            Page::Update => p.update(app),
        }
        p.deferred(app, (w - 640.) * 0.5, 58., 640., true);
    }

    if app.busy {
        p.buttons.retain(|(a, _)| *a == CancelTransfer);
    }
    app.regions = p.buttons;
    app.fonts = Some(fonts);
}
