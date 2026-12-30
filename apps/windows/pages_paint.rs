//! Drawing of the pages that follow from the apps page: versions, notes, confirmations and the bundled update.
use super::home_paint::{Gift, MARGIN, PEACH, Plan, megabytes};
use super::*;
use crate::language::{Msg, format, msg};
use crate::notify_shell::readable;

impl Sheet<'_> {
    pub(super) fn update(&mut self, a: &mut App) {
        match a.update_tab {
            UpdateTab::Overview => self.bundled(a),
            UpdateTab::Versions => self.versions(a),
            UpdateTab::ReleaseNotes => self.notes(a),
        }
    }

    /// The update window that comes with an app. It is about this one app only.
    fn bundled(&mut self, a: &mut App) {
        let plan = Plan::bare(self.w, self.h);
        let Some(r) = a.row().cloned() else { return };
        let offer = a.candidate().cloned();
        let guided = home_paint::guided(a);
        self.backdrop(a, guided.is_none().then_some(offer.is_some() || a.batch.is_some()), true);
        self.nav(a);
        let name = a.app_name(&r);
        let state = a.feed_state_for(&r.product);
        let (title, sub) = if a.busy {
            (Msg::HomeUpdating, msg(Msg::HomeUpdatingSub).to_owned())
        } else if a.done && r.problem.is_none()
            && let Some(home::Transition { row, from, to, reopened }) = &a.transition
            && *row == r.id && *to == r.version
        {
            let status = if *reopened { msg(Msg::UpdateReopened) } else { msg(Msg::HomeUpdatedSub) };
            (if from > to { Msg::PageReturned } else { Msg::PageUpdated }, format!("{from} → {to}  ·  {status}"))
        } else if offer.is_some() {
            (Msg::PageArrived, msg(Msg::HomeArrivedSub).to_owned())
        } else if r.problem.is_some() {
            (Msg::PageProblem, msg(Msg::HomeProblemSub).to_owned())
        } else {
            match state {
                FeedState::Failed => (Msg::HomeOffline, msg(Msg::HomeOfflineSub).to_owned()),
                FeedState::Ready => (Msg::PageLatest, format(Msg::PageUsing, &[("name", &name), ("version", &r.version.to_string())])),
                _ => (Msg::HomeLooking, msg(Msg::HomeLookingSub).to_owned()),
            }
        };
        let (title, sub) = match &a.batch {
            Some(b) => {
                let head = a.heading();
                // There is only one app here, so nothing has to be counted.
                let failed = b.jobs.iter().find(|j| matches!(j.step, home::Step::Failed(_)));
                (failed.map_or(head.title, |j| home_paint::step_text(&j.step, "").0), head.sub)
            }
            None => (msg(title).to_owned(), sub),
        };
        self.title(&title, plan.small, plan.width);
        let (sub, ink) = if a.notice.is_empty() || a.busy || a.done { (sub, 0xc9c2de) } else { (a.notice.clone(), LILAC) };
        self.txt(MARGIN + 1., if plan.small { 100. } else { 120. }, plan.width, 14.5, 0, ink, &sub);
        if let Some(product) = &guided {
            self.way_out(a, &plan, product);
        } else if a.batch.is_some() {
            self.gifts(a, &plan, &home_paint::gifts(a));
        } else if let Some(o) = &offer {
            let gift = Gift {
                row: r.id,
                product: r.product.clone(),
                name: name.clone(),
                from: r.version.to_string(),
                to: o.version.to_string(),
                step: None,
            };
            self.gifts(a, &plan, &[gift]);
        }
        let y = plan.act_y;
        let service = LaunchMode::for_product(&r.product) != LaunchMode::Application;
        // It was opened again after the update.
        let running = a.done && r.in_use && !UPDATES_WHILE_OPEN;
        let launchable = !a.opened_by_app() && !service && !running && r.problem.is_none();
        if a.busy || a.batch.is_some() {
            self.next_step(a, &plan);
        } else if let Some(o) = &offer {
            let label = accept_label(a, &r, o);
            let gw = (self.width(&label, 16., 1) + 60.).min(plan.width);
            let gate = a.gate_state(Accept(r.id));
            self.gold(Accept(r.id), area(plan.cx - gw * 0.5, y, gw, if plan.small { 44. } else { 50. }), &label, &gate);
            let note = close_note(a, &r).unwrap_or_else(|| format!("{} MB", megabytes(o.megabytes())));
            self.mid(plan.cx, y + if plan.small { 51. } else { 60. }, plan.width, 13., 0, DIM, &note);
        } else if launchable {
            let t = msg(Msg::HomeLaunch);
            let gate = a.gate_state(Launch(r.id));
            if a.done {
                self.gold(Launch(r.id), area(plan.cx - 80., y, 160., 46.), t, &gate);
            } else {
                self.gold(Launch(r.id), area(plan.cx - 60., y + 8., 120., 38.), t, &gate);
            }
        }
        let (x, w) = (plan.side_x, plan.side_w);
        if let Some(j) = a.batch.as_ref().and_then(|b| b.jobs.first()) {
            let y = self.about_head(a, &r, &home_paint::step_text(&j.step, &j.to.to_string()), x, 80., w);
            let end = self.h - 22.;
            if j.step.waits() || j.step == home::Step::Closing {
                self.waiting_side(a, j, x, y, w, end);
            } else if let home::Step::Failed(e) = &j.step {
                self.para(x, y, w, 13.5, 21., PEACH, &e.detail, ((end - y) / 21.).max(0.) as usize);
            } else if let Some(o) = &offer {
                self.changes(o, o.version > r.version, x, y, w, end);
            }
            return;
        }
        let foot = [(Back, msg(Msg::HomeClose), a.gate_state(Back)), (Reload, msg(Msg::HomeCheckAgain), a.gate_state(Reload))];
        let end = self.side_chips(x, self.h - 22., w, &foot);
        self.about(a, &r, offer.as_ref(), x, 80., w, end);
    }

    /// The app's picture and name over one line. Returns where the next text goes.
    fn about_head(&mut self, a: &App, r: &home::Row, line: &(String, u32), x: f32, y: f32, w: f32) -> f32 {
        self.tile_icon(a, &r.product, x, y, 54., 255);
        self.txt(x + 68., y + 2., w - 68., 19., 1, TEXT, &a.app_name(r));
        self.txt(x + 68., y + 30., w - 68., 13.5, 0, line.1, &line.0);
        y + 72.
    }
    /// What one version means for this app, from `y` down to `end`.
    #[allow(clippy::too_many_arguments)]
    fn about(&mut self, a: &App, r: &home::Row, offer: Option<&Offer>, x: f32, y: f32, w: f32, end: f32) {
        let line = match offer {
            Some(o) => {
                let day = o.published_at.as_deref().map(home_paint::day).unwrap_or_default();
                format!("{} → {}  {day}", r.version, o.version)
            }
            None => r.version.to_string(),
        };
        let y = self.about_head(a, r, &(line, 0xc9c2de), x, y, w);
        let Some(o) = offer else {
            let end = self.facts(x, end, w, &[(msg(Msg::HomePlace), display(&r.path))]);
            let (text, ink) = match &r.problem {
                Some(p) => (p.as_str(), PEACH),
                None => (home_paint::summary(a, &r.product), SOFT),
            };
            self.para(x, y, w, 14., 21., ink, text, ((end - y) / 21.).max(0.) as usize);
            return;
        };
        let settings = if o.version < r.version { Msg::PageSettingsMaybe } else { Msg::HomeSettingsKeptValue };
        let mut rows = vec![
            (msg(Msg::HomeSize), format!("{} MB", megabytes(o.megabytes()))),
            (msg(Msg::HomeSettingsKept), msg(settings).to_owned()),
        ];
        if end - 72. - y < 80. {
            rows.clear();
        }
        let end = self.facts(x, end, w, &rows);
        self.changes(o, o.version > r.version, x, y, w, end);
    }

    fn versions(&mut self, a: &mut App) {
        let plan = Plan::bare(self.w, self.h);
        let Some(r) = a.row().cloned() else { return };
        self.backdrop(a, None, true);
        self.nav(a);
        let name = a.app_name(&r);
        self.title(&format(Msg::PageVersions, &[("name", &name)]), plan.small, plan.width);
        let sub = if a.notice.is_empty() {
            format(Msg::PageUsing, &[("name", &name), ("version", &r.version.to_string())])
        } else {
            a.notice.clone()
        };
        let ink = if a.notice.is_empty() { 0xc9c2de } else { LILAC };
        self.txt(MARGIN + 1., if plan.small { 100. } else { 120. }, plan.width, 14.5, 0, ink, &sub);

        let w = plan.side_x - MARGIN - 40.;
        let top = if plan.small { 132. } else { 158. };
        let foot = self.h - 60.;
        let seg_y = foot - 56.;
        // Which versions this app is told about.
        self.txt(MARGIN, seg_y - 26., w, 13., 1, DIM, msg(Msg::HomeReceive));
        let seg_w = ((w - 16.) / 3.).min(150.);
        for (k, (c, t)) in [(Channel::Stable, Msg::HomeStable), (Channel::Preview, Msg::HomePreview), (Channel::Manual, Msg::HomeManual)]
            .into_iter()
            .enumerate()
        {
            let b = area(MARGIN + k as f32 * (seg_w + 8.), seg_y, seg_w, 34.);
            self.segment(SetChannel(c), b, msg(t), r.channel == c, a.gate_state(SetChannel(c)) == GateState::Ready);
        }
        let mut foot_list = vec![(Reload, msg(Msg::HomeCheckAgain), a.gate_state(Reload))];
        if a.bundled.is_none() {
            foot_list.insert(0, (Back, msg(Msg::PageBack), a.gate_state(Back)));
        }
        self.chips(MARGIN, foot, w, &foot_list);

        let offers = a.offers_for_product(&r.product).to_vec();
        let suggested = channels::candidate(&offers, Some(&r.version), r.channel);
        let chosen = a.manual.or(suggested);
        let row_h = 46.;
        let cap = ((seg_y - 38. - top) / row_h).floor().max(1.) as usize;
        a.picker_rows = cap;
        let rw = RowWindow::new(offers.len(), cap, a.picker_scroll);
        a.picker_scroll = rw.first();
        if offers.is_empty() {
            let text = match a.feed_state_for(&r.product) {
                FeedState::Failed => Msg::HomeOffline,
                FeedState::Ready => Msg::HomeNoOffer,
                _ => Msg::HomeLooking,
            };
            self.txt(MARGIN, top, w, 14.5, 0, SOFT, msg(text));
        }
        for (slot, i) in rw.visible().enumerate() {
            let o = &offers[i];
            let b = area(MARGIN, top + slot as f32 * row_h, w, row_h - 6.);
            let current = o.version == r.version;
            let on = chosen == Some(i) && !current;
            if on {
                self.shape(b, 11., 0x2b2547, 0.);
                self.shape(b, 11., TEXT, 1.5);
            } else if !current && self.hot(b) {
                self.shape(b, 11., 0x1f1b38, 0.);
            }
            let (ty, cy) = (b.y + 9., b.y + 20.);
            if !current {
                self.shape(area(b.x + 14., cy - 7., 14., 14.), 7., if on { TEXT } else { 0x7d769a }, 1.5);
                if on {
                    self.dot(b.x + 21., cy, 3.5, TEXT);
                }
            }
            self.txt(b.x + 42., ty, w * 0.3, 15., 1, if current { DIM } else { TEXT }, &o.version.to_string());
            let date = o.published_at.as_deref().and_then(|d| d.get(..10)).unwrap_or_default();
            self.txt(b.x + 42. + w * 0.32, ty + 1., 100., 13.5, 0, DIM, date);
            let tag = if current {
                Some((msg(Msg::PageCurrent), SOFT))
            } else if suggested == Some(i) {
                Some((msg(Msg::PageNew), MINT))
            } else if o.prerelease {
                Some((msg(Msg::PagePreview), LILAC))
            } else {
                None
            };
            if let Some((t, ink)) = tag {
                let tw = self.width(t, 13., 1) + 2.;
                self.txt(b.right() - 16. - tw, ty + 1., tw + 4., 13., 1, ink, t);
            }
            if !current {
                self.hit(SelectVersion(i), b);
            }
        }
        if offers.len() > cap {
            let t = format!("{}–{} / {}", rw.first() + 1, (rw.first() + cap).min(offers.len()), offers.len());
            let tw = self.width(&t, 12.5, 0) + 4.;
            self.txt(MARGIN + w - tw, seg_y - 26., tw, 12.5, 0, DIM, &t);
        }

        let (x, w) = (plan.side_x, plan.side_w);
        let mut end = self.h - 22.;
        let offer = a.candidate().cloned();
        if let Some(o) = &offer {
            end -= 48.;
            let label = accept_label(a, &r, o);
            self.gold(Accept(r.id), area(x, end, w, 48.), &label, &a.gate_state(Accept(r.id)));
            end -= 12.;
            if a.needs_ack() {
                let older = o.version < r.version;
                let t = msg(if older { Msg::PageAckOlder } else { Msg::PageAckPreview });
                end -= 34.;
                self.tick(Ack, x, end, w, t, a.ack, true, "");
                let warn = msg(if older { Msg::PageWarnOlder } else { Msg::PageWarnPreview });
                let lines = self.lines(warn, 13.5, 20., w).min(4) as f32;
                end -= lines * 20. + 6.;
                self.para(x, end, w, 13.5, 20., PEACH, warn, 4);
                end -= 12.;
            } else if let Some(note) = close_note(a, &r) {
                let lines = self.lines(&note, 13.5, 20., w).min(4) as f32;
                end -= lines * 20.;
                self.para(x, end, w, 13.5, 20., SOFT, &note, 4);
                end -= 12.;
            }
        }
        self.about(a, &r, offer.as_ref(), x, 80., w, end);
    }

    /// The publisher's text in full, scrolled by line.
    fn notes(&mut self, a: &mut App) {
        let small = self.h < 620.;
        let Some(r) = a.row().cloned() else { return };
        self.backdrop(a, None, true);
        self.nav(a);
        let offer = a.candidate().cloned();
        let version = offer.as_ref().map(|o| o.version.to_string()).unwrap_or_default();
        let w = (self.w - MARGIN * 2.).min(820.);
        self.title(&format(Msg::PageNotes, &[("name", &a.app_name(&r)), ("version", &version)]), small, self.w - MARGIN * 2.);
        self.txt(MARGIN + 1., if small { 100. } else { 120. }, w, 13.5, 0, DIM, msg(Msg::PageNotesBy));
        let top = if small { 130. } else { 158. };
        let foot = self.h - 60.;
        let body = offer.and_then(|o| o.body).unwrap_or_else(|| msg(Msg::HomeNoChanges).to_owned());
        let mut lines: Vec<(bool, bool, String)> = vec![];
        for raw in body.lines() {
            let raw: String = raw.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
            let t = raw.trim();
            if t.starts_with("```") {
                continue;
            }
            let t = if t.len() > 2 && t.bytes().all(|b| b == b'-') { "" } else { t };
            let heading = t.starts_with('#');
            let item = t.strip_prefix("- ").or_else(|| t.strip_prefix("* "));
            let text = readable(item.unwrap_or(t.trim_start_matches('#')));
            if text.is_empty() {
                if lines.last().is_some_and(|l| !l.2.is_empty()) {
                    lines.push((false, false, String::new()));
                }
                continue;
            }
            for (i, part) in self.wrap(&text, 14., 23., w - 24.).into_iter().enumerate() {
                lines.push((heading, item.is_some() && i == 0, part));
            }
        }
        let cap = ((foot - 14. - top) / 23.).floor().max(1.) as usize;
        let last = lines.len().saturating_sub(cap);
        a.notes_scroll = a.notes_scroll.min(last);
        for (i, (heading, item, t)) in lines.iter().skip(a.notes_scroll).take(cap).enumerate() {
            let y = top + i as f32 * 23.;
            if *item {
                self.dot(MARGIN + 5., y + 11., 3., 0x8d7bbd);
            }
            let x = if *heading { MARGIN } else { MARGIN + 18. };
            self.txt(x, y, w, 14., usize::from(*heading), if *heading { LILAC } else { 0xeee7f5 }, t);
        }
        if last > 0 {
            // A thin bar shows how much is left.
            let track = foot - 14. - top;
            let size = (track * cap as f32 / lines.len() as f32).max(24.);
            let at = (track - size) * a.notes_scroll as f32 / last as f32;
            self.block(MARGIN + w + 6., top, 4., track, 2., 0x211d3b);
            self.block(MARGIN + w + 6., top + at, 4., size, 2., 0x6d6492);
        }
        let list = [
            (Back, msg(Msg::PageReturn), a.gate_state(Back)),
            (OpenUrlReleases, msg(Msg::PageOpenGithub), a.gate_state(OpenUrlReleases)),
        ];
        self.chips(MARGIN, foot, w, &list);
    }

    pub(super) fn wrap(&mut self, t: &str, size: f32, step: f32, w: f32) -> Vec<String> {
        let parts = self
            .canvas(0)
            .prepare(t, size, step, Mode::Wrap(w))
            .map(|p| p.plan().lines().map(|l| l.bytes()).collect::<Vec<_>>())
            .unwrap_or_default();
        if parts.is_empty() { vec![t.to_owned()] } else { parts.into_iter().map(|r| t[r].to_owned()).collect() }
    }
    fn lines(&mut self, t: &str, size: f32, step: f32, w: f32) -> usize {
        self.wrap(t, size, step, w).len()
    }
    /// A check row. `badge` tells why a fixed one cannot be changed.
    #[allow(clippy::too_many_arguments)]
    fn tick(&mut self, act: Act, x: f32, y: f32, w: f32, t: &str, on: bool, free: bool, badge: &str) {
        let row = area(x - 6., y, w + 12., 30.);
        if free && self.hot(row) {
            self.shape(row, 9., 0x1f1b38, 0.);
        }
        let b = area(x, y + 6., 18., 18.);
        let ink = if free { TEXT } else { DIM };
        self.shape(b, 5., if on { ink } else { 0x7d769a }, if on { 0. } else { 1.5 });
        if on {
            self.center(b, 12.5, BG, "✓");
        }
        let bw = if badge.is_empty() { 0. } else { self.width(badge, 12.5, 0) + 4. };
        self.txt(x + 28., y + 5., w - 34. - bw, 14., 0, ink, t);
        if bw > 0. {
            self.txt(x + w - bw, y + 6., bw + 2., 12.5, 0, DIM, badge);
        }
        if free {
            self.hit(act, row);
        }
    }

    /// A question about one folder: add, install, migrate or remove.
    pub(super) fn confirm(&mut self, a: &App, task: &Pending) {
        let (w, h) = (self.w, self.h);
        let small = h < 620.;
        let cw = (w - MARGIN * 2.).min(680.);
        let x = (w - cw) * 0.5;
        self.brand(MARGIN, 11., false);
        let (id, version) = match &task.intent {
            Intent::New(o) | Intent::Migrate(o) => (o.product(), &o.version),
            Intent::Register(m) => (m.id.as_str(), &m.version),
            Intent::Forget(e) => (e.product.as_str(), &e.version),
        };
        let name = a.shelf.title(id).to_owned();
        let trash = task.remove_opts.move_to_trash;
        let (title, text, action) = match &task.intent {
            Intent::New(o) => {
                let text = if o.prerelease {
                    Msg::PageInstallPreview
                } else if a.install_channel == Channel::Preview {
                    Msg::PageInstallStablePreview
                } else {
                    Msg::PageInstallText
                };
                (Msg::PageInstall, msg(text), msg(if o.prerelease { Msg::GetPreview } else { Msg::HomeGet }))
            }
            Intent::Migrate(o) => (
                Msg::PageMigrate,
                msg(if o.prerelease { Msg::ViewPreviewCloseUnvetAndTheGame } else { Msg::ViewStableCloseUnvetAndTheGame }),
                msg(Msg::ViewBackUpAndMigrate),
            ),
            Intent::Register(_) => (Msg::PageAdd, msg(Msg::PageAddText), msg(Msg::PageAddAction)),
            Intent::Forget(_) if !trash && task.storage.clear => (
                Msg::PageRemove, msg(Msg::CacheHint), msg(Msg::CacheOnly),
            ),
            Intent::Forget(_) => (
                Msg::PageRemove,
                msg(if trash { Msg::PageRemoveTrashText } else { Msg::PageRemoveText }),
                msg(if trash { Msg::PageRemoveTrashAction } else { Msg::PageRemoveAction }),
            ),
        };
        let mut y = if small { 66. } else { 66. + (h - 620.).min(320.) * 0.3 };
        self.tile_icon(a, id, x, y, 64., 255);
        self.txt(x + 82., y - 2., cw - 82., if small { 24. } else { 28. }, 3, TEXT, &format(title, &[("name", &name)]));
        self.txt(x + 83., y + 42., cw - 83., 14., 0, 0xc9c2de, &version.to_string());
        y += 84.;
        y += self.para(x, y, cw, 14.5, 22., SOFT, text, 3) + 14.;

        // The full folder is always shown before anything is confirmed.
        self.line(x, y, cw, LINE);
        self.txt(x, y + 12., cw, 13., 1, DIM, msg(Msg::HomePlace));
        let new = matches!(task.intent, Intent::New(_));
        let new_folder = new && FOLDER_DIALOG;
        if new_folder {
            let t = msg(Msg::PageOtherFolder);
            let bw = self.chip_width(t);
            self.chip(ChangeFolder, x + cw - bw, y + 8., bw, t, &a.gate_state(ChangeFolder));
        }
        let room = if new_folder { cw - self.chip_width(msg(Msg::PageOtherFolder)) - 20. } else { cw };
        let path = display(&task.path);
        let parts = self
            .canvas(0)
            .prepare(&path, 14., 22., Mode::Wrap(room))
            .map(|p| p.plan().lines().map(|l| l.bytes()).collect::<Vec<_>>());
        let Ok(parts) = parts else {
            self.txt(x, y + 34., cw, 14., 1, PEACH, msg(Msg::ViewCannotDisplayThisPathChooseThe));
            self.chips(x, h - 64., cw, &[(Cancel, msg(Msg::PageCancel), GateState::Ready)]);
            return;
        };
        let per = if small { 2 } else { 4 };
        let pages = parts.len().div_ceil(per).max(1);
        let first = task.page.min(pages - 1) * per;
        let shown = parts.len().min(per).max(1);
        for (i, r) in parts.iter().skip(first).take(per).enumerate() {
            self.txt_nowrap(x, y + 34. + i as f32 * 22., room, 14., 0, TEXT, &path[r.clone()]);
        }
        y += 34. + shown as f32 * 22. + 14.;
        self.line(x, y, cw, LINE);
        y += 12.;

        let mut rows: Vec<(Act, String, bool, bool)> = vec![];
        let mut heading = None;
        if new && task.post_spec.has_visible_actions() {
            heading = Some(msg(Msg::PageAfter));
            let (s, c) = (&task.post_spec, &task.post_choice);
            for (bit, t, mode, on) in [
                (0, Msg::ViewPostDesktopShortcut, s.shortcut_desktop, c.shortcut_desktop),
                (1, Msg::ViewPostStartMenuShortcut, s.shortcut_start_menu, c.shortcut_start_menu),
                (2, Msg::ViewPostAddToPath, s.add_to_path.as_ref().map(|v| v.mode).unwrap_or_default(), c.add_to_path),
                (3, Msg::ViewPostOpenManual, s.open_manual.as_ref().map(|v| v.mode).unwrap_or_default(), c.open_manual),
                (4, Msg::ViewPostLaunchAfter, s.launch, c.launch),
            ] {
                if mode != PostProcessMode::Off {
                    rows.push((TogglePostProcess(bit), msg(t).to_owned(), on, true));
                }
            }
        } else if matches!(task.intent, Intent::Forget(_)) {
            let o = &task.remove_opts;
            let count = if task.storage.available() { 3 } else { 2 };
            let width = (cw + 8.) / count as f32;
            for (i, (bit, title, selected)) in [
                (0, Msg::PageRemoveAction, !trash && o.unregister),
                (2, Msg::Uninstall, trash),
                (4, Msg::CacheOnly, !o.unregister),
            ].into_iter().take(count).enumerate() {
                self.segment(ToggleRemoveOption(bit), area(x + i as f32 * width, y, width - 8., 34.), msg(title), selected, true);
            }
            y += 44.;
            if trash && task.storage.available() {
                rows.push((ToggleRemoveOption(3), task.storage.label(), task.storage.clear, true));
            } else if !matches!(task.storage.scan, storage::Scan::None) && (!o.unregister || !task.storage.available()) {
                self.txt(x, y, cw, 13., 0, SOFT, &task.storage.label());
                y += 30.;
            }
            if task.ledger_count > 0 && o.unregister {
                let links = format(Msg::PageRemoveLinksCount, &[("count", &task.ledger_count.to_string())]);
                rows.push((ToggleRemoveOption(1), links, o.remove_side_effects, true));
            }
        }
        if let Some(t) = heading {
            self.txt(x, y, cw, 13., 1, DIM, t);
            y += 24.;
        }
        for (act, t, on, free) in &rows {
            self.tick(*act, x, y, cw, t, *on, *free, if *free { "" } else { msg(Msg::PageRemoveBoth) });
            y += 32.;
        }

        // Close to what they decide, but always on the page.
        let extra = if a.notice.is_empty() { 0. } else { 30. } + if a.deferred_uris.peek().is_some() { 40. } else { 0. };
        let foot = (y + 26. + extra).min(h - 66.);
        if !a.notice.is_empty() {
            self.txt(x, foot - if a.deferred_uris.peek().is_some() { 66. } else { 28. }, cw, 13.5, 0, LILAC, &a.notice);
        }
        self.deferred(a, x, foot - 38., cw, false);
        let mut left = vec![(Cancel, msg(Msg::PageCancel), GateState::Ready)];
        if first > 0 {
            left.push((PathPage(task.page - 1), msg(Msg::ViewPrevious), GateState::Ready));
        }
        self.chips(x, foot + 4., cw * 0.5, &left);
        // A long folder has to be read to its end first.
        let more = task.page + 1 < pages;
        let (act, t, gate) = if more {
            (PathPage(task.page + 1), msg(Msg::ViewMoreOfPath), GateState::Ready)
        } else if matches!(task.intent, Intent::Forget(_)) && matches!(task.storage.scan, storage::Scan::Loading) {
            (Confirm, action, GateState::Disabled(msg(Msg::CacheChecking).into()))
        } else if matches!(task.intent, Intent::Forget(_)) && !task.remove_opts.any_selected() && !task.storage.clear {
            (Confirm, action, GateState::Disabled(msg(Msg::ViewRemoveNothingSelected).into()))
        } else {
            (Confirm, action, GateState::Ready)
        };
        let bw = (self.width(t, 16., 1) + 56.).max(170.);
        if more {
            self.chip(act, x + cw - bw, foot + 4., bw, t, &gate);
        } else {
            self.gold(act, area(x + cw - bw, foot, bw, 46.), t, &gate);
        }
    }

    /// A request from outside that arrived at a busy moment.
    pub(super) fn deferred(&mut self, a: &App, x: f32, y: f32, w: f32, open: bool) {
        let Some(uri) = a.deferred_uris.peek() else { return };
        let id = uri.product_id();
        let t = if a.deferred_uris.len() > 1 {
            format(Msg::ViewDeferredUriQueued, &[("count", &a.deferred_uris.len().to_string()), ("id", id)])
        } else {
            format(Msg::ViewDeferredUriBanner, &[("id", id)])
        };
        self.block(x, y, w, 32., 9., 0x211c3a);
        let mut right = x + w - 6.;
        let mut link = |s: &mut Self, act: Act, t: &str| {
            let tw = s.width(t, 13., 1) + 16.;
            right -= tw;
            let b = area(right, y + 3., tw, 26.);
            let ready = a.gate_state(act) == GateState::Ready;
            let ink = if !ready { 0x7d769a } else if s.hot(b) { TEXT } else { LILAC };
            s.center(b, 13., ink, t);
            if ready {
                s.hit(act, b);
            }
        };
        link(self, DismissDeferredUri, msg(Msg::ViewDismissDeferredUri));
        if open {
            link(self, OpenDeferredUri, msg(Msg::PageShow));
        }
        self.txt(x + 14., y + 6., right - x - 20., 13., 0, SOFT, &t);
    }

    /// Everything a declared first-run action would do, before the user allows it.
    pub(super) fn first_run(&mut self, a: &App, fr: &FirstRunPrompt, item: &PreparedFirstRun) {
        let (w, h) = (self.w, self.h);
        let cw = (w - MARGIN * 2.).min(860.);
        let cx = (w - cw) * 0.5;
        self.brand(MARGIN, 11., false);
        let name = a.shelf.title(&fr.manifest.id).to_owned();
        self.txt(cx, 58., cw, 26., 3, TEXT, &format(Msg::PageFirstRun, &[("name", &name)]));
        self.txt(cx, 98., cw, 13.5, 0, SOFT, msg(Msg::PageFirstRunText));
        let is_ja = crate::language::japanese();
        let action_title = if is_ja { &item.action.title_ja } else { &item.action.title_en };
        let action_sum = if is_ja { &item.action.summary_ja } else { &item.action.summary_en };
        self.txt(cx, 124., cw, 15., 1, LILAC, &format!("{action_title}  ({})", item.action.id));
        let mut preview_y = 152.;
        if matches!(
            item.previous_state,
            Some(unpm_engine::first_run::FirstRunState::Unknown { .. })
        ) {
            self.block(cx, preview_y, cw, 34., 8., 0x422432);
            self.txt(
                cx + 14.,
                preview_y + 8.,
                cw - 28.,
                13.,
                1,
                0xf27d9b,
                msg(Msg::ViewFirstRunUnknownWarn),
            );
            preview_y += 42.;
        }
        if !a.notice.is_empty() {
            self.block(cx, preview_y, cw, 30., 8., 0x211c3a);
            self.txt(cx + 14., preview_y + 6., cw - 28., 12.5, 0, LILAC, &a.notice);
            preview_y += 38.;
        }
        let preview_h = (h - preview_y - 128.).max(100.);
        self.block(cx, preview_y, cw, preview_h, 10., 0x161428);
        let wrap_w = (cw - 36.).max(200.);
        let mut logical_lines: Vec<String> = Vec::new();
        logical_lines.push(action_sum.to_owned());
        logical_lines.push(format!(
            "{}: {}",
            msg(Msg::ViewFirstRunTarget),
            item.action.target
        ));
        logical_lines.push(format!(
            "{}: {}s",
            msg(Msg::ViewFirstRunTimeout),
            item.action.timeout_secs
        ));
        if item.action.args.is_empty() {
            logical_lines.push(format!(
                "{}: (none)",
                msg(Msg::ViewFirstRunArgs)
            ));
        } else {
            for (idx, arg) in item.action.args.iter().enumerate() {
                logical_lines.push(format!(
                    "{} {}: {arg}",
                    msg(Msg::ViewFirstRunArgs),
                    idx + 1
                ));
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
            logical_lines.push("(binary executable — header & full SHA-256 verified)".into());
        }
        // R2-01 / R2-04 / R3-07: font-measured wrap with zero ellipsis truncation; block Run if layout fails.
        let mut layout_ok = true;
        let mut lines: Vec<String> = Vec::new();
        for raw in logical_lines {
            if raw.is_empty() {
                lines.push(String::new());
                continue;
            }
            let mut canvas = self.canvas(0);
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
        let cap = ((preview_h - 32.) / 17.).floor().max(1.) as usize;
        let max_scroll = lines.len().saturating_sub(cap);
        fr.max_scroll.set(max_scroll);
        let start = fr.scroll.get().min(max_scroll);
        fr.scroll.set(start);
        let end = (start + cap).min(lines.len());
        for (i, line) in lines[start..end].iter().enumerate() {
            if !self.txt_nowrap(cx + 14., preview_y + 10. + i as f32 * 17., wrap_w, 12., 0, SOFT, line) {
                layout_ok = false;
            }
        }
        if !layout_ok {
            self.txt(
                cx + 14.,
                preview_y + preview_h - 20.,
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
            self.txt(
                cx + 14.,
                preview_y + preview_h - 20.,
                cw - 28.,
                11.,
                0,
                DIM,
                &format!("{}–{} / {}", start + usize::from(!lines.is_empty()), end, lines.len()),
            );
        }
        self.tick(FirstRunToggleConsent, cx, h - 112., cw, msg(Msg::ViewFirstRunConsent), fr.consented, true, "");
        self.chips(cx, h - 62., cw, &[(FirstRunSkip, msg(Msg::ViewFirstRunSkip), a.gate_state(FirstRunSkip))]);
        let gate = if !layout_ok {
            GateState::Disabled("disclosure layout failed".into())
        } else if fr.consented {
            a.gate_state(FirstRunRun)
        } else {
            GateState::Disabled(msg(Msg::ViewFirstRunConsent).into())
        };
        let t = msg(Msg::ViewFirstRunRun);
        let bw = (self.width(t, 16., 1) + 56.).max(170.);
        self.gold(FirstRunRun, area(cx + cw - bw, h - 66., bw, 46.), t, &gate);
    }
}

fn accept_label(a: &App, r: &home::Row, o: &Offer) -> String {
    let restart = a.will_restart();
    let key = match (o.version < r.version, restart) {
        (false, false) => Msg::PageUpdateTo,
        (false, true) => Msg::PageUpdateRestart,
        (true, false) => Msg::PageReturnTo,
        (true, true) => Msg::PageReturnRestart,
    };
    format(key, &[("version", &o.version.to_string())])
}
/// What happens to the running app, when that matters for the next step.
fn close_note(a: &App, r: &home::Row) -> Option<String> {
    let name = a.app_name(r);
    let key = if LaunchMode::for_product(&r.product) == LaunchMode::AgentLink {
        if !r.in_use {
            return None;
        }
        return Some(msg(Msg::ViewPauseIntakeAndStopTheService).to_owned());
    } else if a.will_restart() {
        if r.product == portable::PRODUCT {
            return Some(msg(Msg::ViewCloseTheGameUnpmWillAsk).to_owned());
        }
        Msg::PageWillRestart
    } else if !r.in_use {
        return None;
    } else if UPDATES_WHILE_OPEN {
        Msg::PageReopenNote
    } else {
        Msg::CloseAskNote
    };
    Some(format(key, &[("name", &name)]))
}
