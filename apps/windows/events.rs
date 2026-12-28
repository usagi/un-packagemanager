/// The standard keys of the UN apps, as far as this window uses them.
const CONTROLS: controls::Controls = {
    use controls::{Act::*, Edit::*};
    controls::STANDARD.pick(&[
        Find,
        Commands,
        Refresh,
        Close,
        Edit(SelectAll),
        Edit(Copy),
        Edit(Cut),
        Edit(Paste),
        Edit(Undo),
        Edit(Redo),
    ])
};
impl App {
    fn dispatch(&mut self, el: &ActiveEventLoop, a: Act) {
        if let Err(e) = self.activate(el, a) {
            self.record_notice(format!("{e:#}"))
        }
        self.pressed = None;
        self.regions.clear();
    }
    fn keyboard(&mut self, el: &ActiveEventLoop, e: winit::event::KeyEvent) {
        use unuit_ui::{Key as K, Motion};
        if self.busy || e.state != ElementState::Pressed {
            return;
        }
        let key = e.logical_key.as_ref();
        if self.skip_enter {
            self.skip_enter = false;
            if key == Key::Named(N::Enter) {
                return;
            }
        }
        if self.query.composing() {
            return;
        }
        let typing = if self.focus == Some(Act::Search) { controls::Typing::Field } else { controls::Typing::No };
        let target = controls::key(&e.logical_key, e.physical_key, self.mods).and_then(|i| CONTROLS.key(i, e.repeat, typing));
        match target {
            Some(controls::Target::App(act)) => return self.standard(el, act),
            Some(controls::Target::Field(edit)) => return self.edit_query(edit),
            None => {}
        }
        if self.focus == Some(Act::Search) {
            let movement = match key {
                Key::Named(N::ArrowLeft) => Some(Motion::Left),
                Key::Named(N::ArrowRight) => Some(Motion::Right),
                Key::Named(N::Home) => Some(Motion::Home),
                Key::Named(N::End) => Some(Motion::End),
                _ => None,
            };
            match key {
                Key::Named(N::Tab) => {}
                Key::Named(N::Enter | N::Escape) => {
                    self.focus = None;
                    return;
                }
                Key::Named(N::ArrowUp | N::ArrowDown) => {
                    self.step(key == Key::Named(N::ArrowDown));
                    return;
                }
                _ => {
                    let old = self.query.value().to_string();
                    if let Some(m) = movement {
                        self.query.key(K::Move(m), self.mods.shift_key());
                    } else if self.mods.control_key() {
                        // No other shortcut is text.
                    } else if key == Key::Named(N::Backspace) {
                        self.query.key(K::Backspace, false);
                    } else if key == Key::Named(N::Delete) {
                        self.query.key(K::Delete, false);
                    } else if let Some(s) = e.text.filter(|t| !t.chars().any(char::is_control)) {
                        let _ = self.query.insert(&s);
                    }
                    self.query_changed(&old);
                    return;
                }
            }
        }
        match key {
            Key::Named(N::Tab) if !self.regions.is_empty() => {
                let n = self.regions.len();
                let prev = self
                    .regions
                    .iter()
                    .position(|(a, _)| Some(*a) == self.focus);
                let i = if self.mods.shift_key() {
                    (prev.unwrap_or(0) + n - 1) % n
                } else {
                    prev.map_or(0, |i| (i + 1) % n)
                };
                self.focus = Some(self.regions[i].0);
            }
            Key::Named(N::Enter | N::Space) if !e.repeat => {
                if let Some(a) = self
                    .focus
                    .filter(|a| self.regions.iter().any(|(id, _)| id == a))
                {
                    self.dispatch(el, a);
                }
            }
            Key::Named(N::ArrowUp | N::ArrowDown | N::PageUp | N::PageDown)
                if self.page == Page::Update && self.update_tab == UpdateTab::ReleaseNotes
                    && self.first_run_prompt.is_none()
                    && self.pending.is_none()
                    && self.photo.is_none() =>
            {
                let step: isize = match key {
                    Key::Named(N::ArrowUp) => -1,
                    Key::Named(N::ArrowDown) => 1,
                    Key::Named(N::PageUp) => -10,
                    _ => 10,
                };
                self.notes_scroll = (self.notes_scroll as isize + step).max(0) as usize;
            }
            Key::Named(N::ArrowUp | N::ArrowDown)
                if self.page == Page::Update && self.update_tab == UpdateTab::Versions
                    && self.first_run_prompt.is_none()
                    && self.pending.is_none()
                    && self.photo.is_none() =>
            {
                self.step_version(key == Key::Named(N::ArrowDown));
            }
            Key::Named(N::ArrowUp | N::ArrowDown | N::PageUp | N::PageDown)
                if self.first_run_prompt.is_some() =>
            {
                let step: isize = match key {
                    Key::Named(N::ArrowUp) => -1,
                    Key::Named(N::ArrowDown) => 1,
                    Key::Named(N::PageUp) => -10,
                    _ => 10,
                };
                if let Some(p) = &mut self.first_run_prompt {
                    let cur = p.scroll.get();
                    let next = (cur as isize + step).clamp(0, p.max_scroll.get() as isize) as usize;
                    p.scroll.set(next);
                }
            }
            Key::Named(N::ArrowLeft | N::ArrowRight)
                if self.photo.is_some() && self.first_run_prompt.is_none() && self.pending.is_none() =>
            {
                self.step_photo(key == Key::Named(N::ArrowRight))
            }
            _ if self.first_run_prompt.is_some()
                || self.pending.is_some()
                || self.photo.is_some() => {}
            Key::Named(N::ArrowLeft | N::ArrowUp | N::ArrowRight | N::ArrowDown) => {
                self.step(matches!(key, Key::Named(N::ArrowRight | N::ArrowDown)))
            }
            _ => {}
        }
    }
    /// What the standard keys do here.
    fn standard(&mut self, el: &ActiveEventLoop, act: controls::Act) {
        use controls::Act as A;
        let front = self.first_run_prompt.is_some() || self.pending.is_some() || self.photo.is_some();
        match act {
            A::Close => self.close_front(el),
            // There is only the list of apps to search, so both keys lead to it.
            A::Find | A::Commands if !front && self.page == Page::Home => self.focus = Some(Act::Search),
            // Only where the page has the same button, or shows what has arrived.
            A::Refresh if !front && (self.page == Page::Home || self.regions.iter().any(|(a, _)| *a == Act::Reload)) => {
                self.dispatch(el, Act::Reload)
            }
            _ => {}
        }
    }
    fn close_front(&mut self, el: &ActiveEventLoop) {
        if self.first_run_prompt.is_some() {
            self.dispatch(el, Act::FirstRunDismiss)
        } else if self.pending.is_some() {
            self.dispatch(el, Act::Cancel)
        } else if self.photo.is_some() {
            self.dispatch(el, Act::Back)
        } else if self.bundled.is_some()
            && (self.page == Page::Log || self.update_tab == UpdateTab::Versions)
        {
            self.dispatch(el, Act::Home)
        } else if self.page == Page::Update {
            self.dispatch(el, Act::Back)
        } else if self.page != Page::Home {
            self.dispatch(el, Act::Home)
        } else if !self.query.value().is_empty() {
            self.dispatch(el, Act::Clear)
        }
    }
    fn edit_query(&mut self, edit: controls::Edit) {
        use controls::Edit;
        use unuit_ui::Key as K;
        let old = self.query.value().to_string();
        match edit {
            Edit::SelectAll => {
                self.query.key(K::SelectAll, false);
            }
            Edit::Copy | Edit::Cut => {
                let text = self.query.selected().to_owned();
                if text.is_empty() {
                    return;
                }
                if let Err(e) = self.copy_text(&text) {
                    return self.record_notice(format!("{e:#}"));
                }
                if edit == Edit::Cut {
                    self.query.key(K::Delete, false);
                }
            }
            Edit::Paste => match clipboard_text() {
                Ok(t) if t.chars().count() <= 160 && !t.contains(['\r', '\n']) => {
                    let _ = self.query.insert(&t);
                }
                _ => self.record_notice(crate::language::msg(crate::language::Msg::EventsPasteAShortSingleLineOf)),
            },
            Edit::Undo => {
                self.query.undo();
            }
            Edit::Redo => {
                self.query.redo();
            }
        }
        self.query_changed(&old);
    }
    fn query_changed(&mut self, old: &str) {
        if self.query.value() != old {
            self.sync();
            self.sync_pick();
            self.notice.clear();
            self.pressed = None;
        }
    }
    /// Move the choice in the version list, over the installed one.
    fn step_version(&mut self, next: bool) {
        let Some(r) = self.row() else { return };
        let offers = self.offers_for_product(&r.product);
        let free: Vec<usize> = (0..offers.len()).filter(|i| offers[*i].version != r.version).collect();
        let at = self.manual.or_else(|| channels::candidate(offers, Some(&r.version), r.channel));
        let at = at.and_then(|i| free.iter().position(|f| *f == i));
        let to = at.map_or(0, |i| if next { (i + 1).min(free.len().saturating_sub(1)) } else { i.saturating_sub(1) });
        let Some(&i) = free.get(to) else { return };
        let mut rw = unuit::layout::RowWindow::new(offers.len(), self.picker_rows, self.picker_scroll);
        rw.reveal(i);
        self.picker_scroll = rw.first();
        self.manual = Some(i);
        self.ack = false;
        self.done = false;
    }
    fn step(&mut self, next: bool) {
        if self.page != Page::Home {
            return;
        }
        let items = self.shelf_items();
        let Some(last) = items.len().checked_sub(1) else { return };
        let at = items.iter().position(|p| *p == self.pick);
        let i = at.map_or(0, |i| if next { (i + 1).min(last) } else { i.saturating_sub(1) });
        self.picked = true;
        if let Err(e) = self.choose_pick(items[i]) {
            self.record_notice(format!("{e:#}"));
        }
        // Drawing limits this to the end of the row.
        self.shelf_first = if i < self.shelf_first { i } else { self.shelf_first.max(i.saturating_sub(5)) };
        if self.focus != Some(Act::Search) {
            self.focus = Some(Act::Shelf(items[i]));
        }
        self.pressed = None;
    }
    fn redraw(&mut self) -> Result<()> {
        let w = self.win.as_ref().unwrap().clone();
        let size = w.inner_size();
        let (Some(bw), Some(bh)) = (
            std::num::NonZeroU32::new(size.width),
            std::num::NonZeroU32::new(size.height),
        ) else {
            return Ok(());
        };
        let sf = w.scale_factor() as f32;
        self.scale = if sf.is_finite() && sf > 0. { sf } else { 1. };
        self.offset = (0., 0.);
        self.win_w = (size.width as f32 / self.scale).max(760.);
        self.win_h = (size.height as f32 / self.scale).max(520.);
        let mut surface = self.surface.take().unwrap();
        surface.resize(bw, bh).map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut buf = surface.buffer_mut().map_err(|e| anyhow::anyhow!("{e}"))?;
        self.ipc_blocked.store(
            self.busy || self.pending.is_some() || self.first_run_prompt.is_some(),
            std::sync::atomic::Ordering::Relaxed,
        );
        self.load_art();
        let same = buf.age() == 1;
        let part = paint::draw(self, &mut buf, size.width as usize, same).and_then(|[x, y, w, h]| {
            let [w, h] = [w, h].map(|n| std::num::NonZeroU32::new(n as u32));
            Some(softbuffer::Rect { x: x as u32, y: y as u32, width: w?, height: h? })
        });
        match part {
            Some(part) => buf.present_with_damage(&[part]),
            None => buf.present(),
        }
        .map_err(|e| anyhow::anyhow!("{e}"))?;
        if let Some((x, y, h)) = self.caret {
            self.ime.place(&w, x, y, h);
        }
        self.surface = Some(surface);
        Ok(())
    }
}
impl ApplicationHandler<Completion> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win.is_some() {
            return;
        }
        // The bundled window shows one app; the apps page needs more room, within the screen.
        let (mut ww, mut wh) = if self.bundled.is_some() { (W, H) } else { (1180., 760.) };
        if let Some(m) = el.primary_monitor() {
            let s = m.size().to_logical::<f32>(m.scale_factor());
            if s.width > 0. && s.height > 0. {
                ww = ww.min(s.width - 40.).max(760.);
                wh = wh.min(s.height - 110.).max(520.);
            }
        }
        let w = Arc::new(
            el.create_window(
                window_attributes()
                    .with_title("UNPackageManager")
                    .with_inner_size(winit::dpi::LogicalSize::new(ww, wh))
                    .with_min_inner_size(winit::dpi::LogicalSize::new(760., 520.)),
            )
            .unwrap(),
        );
        let ctx = softbuffer::Context::new(w.clone()).unwrap();
        self.surface = Some(softbuffer::Surface::new(&ctx, w.clone()).unwrap());
        self.win = Some(w.clone());
        w.request_redraw()
    }
    fn user_event(&mut self, el: &ActiveEventLoop, msg: Completion) {
        if !matches!(msg, Completion::Job(..)) {
            self.guide_still = None;
        }
        let msg = match msg {
            Completion::Storage(token, scan) => {
                if let Some(task) = self.pending.as_mut()
                    && std::sync::Arc::ptr_eq(&task.storage.token, &token)
                {
                    task.storage.scan = scan;
                    task.storage.clear = task.remove_opts.move_to_trash && task.storage.default_clear();
                    self.pressed = None;
                    self.regions.clear();
                    if let Some(w) = &self.win { w.request_redraw(); }
                }
                return;
            }
            Completion::Wake => {
                if let Some(w) = self.win.clone() {
                    w.set_minimized(false);
                    w.focus_window();
                    raise(&w);
                    if !self.busy {
                        if let Err(e) = self.reload() {
                            self.record_notice(format!("{e:#}"));
                        }
                    }
                    w.request_redraw();
                }
                return;
            }
            Completion::OpenUri(uri) => {
                if self.busy || self.pending.is_some() || self.first_run_prompt.is_some() {
                    let _ = self.deferred_uris.enqueue_or_dispatch(uri, true);
                } else {
                    if let Some(w) = self.win.clone() {
                        w.set_minimized(false);
                        w.focus_window();
                        raise(&w);
                    }
                    self.focus_uri_product(&uri);
                }
                if let Some(w) = &self.win {
                    w.request_redraw();
                }
                return;
            }
            Completion::SelfUpdated(v) => {
                self.cached_runtime = Some(v.clone());
                self.record_notice(language::format(
                    language::Msg::ManagerReadyNextLaunch,
                    &[("version", &v.to_string())],
                ));
                if let Some(w) = &self.win {
                    w.request_redraw();
                }
                return;
            }
            Completion::Catalog(result, done) => {
                self.shelf.loading = !done;
                match result {
                    Ok(list) if self.pending.is_none() && self.photo.is_none() && !self.busy => {
                        let current = self.catalog_id().to_owned();
                        self.product = list.iter().position(|e| e.product.id == current).unwrap_or(0);
                        self.shelf.entries = list;
                        self.shelf.message.clear();
                        // Positions may have moved: keep the same product, not the same number.
                        if let home::Pick::New(_) = self.pick {
                            self.pick = home::Pick::New(self.product);
                        }
                        // An app is only recognised once its product is known.
                        if let Err(e) = self.reload() {
                            self.record_notice(format!("{e:#}"));
                        }
                        if self.bundled.is_none()
                            && let Err(e) = self.refresh_all_library_feeds(false)
                        {
                            self.record_notice(format!("{e:#}"));
                        }
                        self.sync_pick();
                        self.load_icons();
                        self.retry_art();
                        if let Some(uri) = self.pending_open_uri.clone() {
                            let found = self
                                .shelf
                                .entries
                                .iter()
                                .any(|e| e.product.id == uri.product_id());
                            if found || done {
                                self.pending_open_uri = None;
                                self.focus_uri_product(&uri);
                            }
                        }
                        if self.page != Page::Update {
                            self.pressed = None;
                            self.focus = None;
                            self.regions.clear();
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        let msg = crate::language::format(
                            crate::language::Msg::CatalogFetchError,
                            &[("error", &e.to_string())],
                        );
                        self.push_history(&msg);
                        self.shelf.message = msg;
                    }
                }
                if let Some(w) = &self.win {
                    w.request_redraw()
                }
                return;
            }
            Completion::Image(seq, i, shot) => {
                self.add_shot(seq, i, shot);
                if let Some(w) = &self.win {
                    w.request_redraw()
                }
                return;
            }
            Completion::Large(seq, i, large) => {
                self.add_large(seq, i, large);
                if let Some(w) = &self.win {
                    w.request_redraw()
                }
                return;
            }
            Completion::Icon(id, digest, icon) => {
                self.shelf.add_icon(id, digest, icon);
                if let Some(w) = &self.win {
                    w.request_redraw()
                }
                return;
            }
            Completion::Job(seq, i, step) => {
                if seq == self.batch_seq {
                    let done = step.done();
                    if !self.job_step(i, step) {
                        return; // the same report while waiting
                    }
                    self.guide_still = None;
                    let done = self.batch.as_ref().filter(|_| done).map(|b| b.jobs[i].row);
                    if let Some(id) = done
                        && let Ok(entries) = self.registrations()
                        && let Some(entry) = entries.into_iter().find(|e| e.id == id)
                        && let Some(at) = self.rows.iter().position(|r| r.id == id)
                    {
                        self.rows[at] = self.read_install(entry);
                    }
                    self.regions.clear();
                    if let Some(w) = &self.win {
                        w.request_redraw()
                    }
                }
                return;
            }
            Completion::BatchEnd(seq) => {
                if seq == self.batch_seq {
                    self.end_batch();
                    self.pressed = None;
                    self.regions.clear();
                    if let Some(w) = &self.win {
                        w.request_redraw()
                    }
                }
                return;
            }
            Completion::Progress(prog) => {
                self.progress = Some(prog);
                if let Some(w) = &self.win {
                    w.request_redraw();
                }
                return;
            }
            Completion::ProductFeed(pid, seq, result) => {
                let err_msg = result.as_ref().err().cloned();
                if !apply_product_feed(&mut self.feeds, &pid, seq, result) {
                    return;
                }
                if let Some(e) = err_msg {
                    let msg = crate::language::format(
                        crate::language::Msg::ReleaseFetchError,
                        &[("error", &e)],
                    );
                    self.push_history(&msg);
                }
                self.recompute_row_updates(&pid);
                if self.feed_state_for(&pid) == FeedState::Ready {
                    self.checked_at = Some(std::time::Instant::now());
                }
                if !self.picked
                    && self.query.value().is_empty()
                    && self.page == Page::Home
                    && let Some(id) = self.arrived().first().map(|r| r.id)
                {
                    let _ = self.choose_pick(home::Pick::App(id));
                }
                self.releases_arrived(&pid);
                self.pressed = None;
                self.regions.clear();
                if let Some(w) = &self.win {
                    w.request_redraw();
                }
                return;
            }
            Completion::Manager(seq, result) => {
                if seq != self.manager_seq {
                    return;
                }
                self.manager_fetching = false;
                match result {
                    Ok(offer) => {
                        self.runtime = offer;
                        self.manager_error = None;
                    }
                    Err(e) => {
                        let msg = crate::language::format(
                            crate::language::Msg::ReleaseFetchError,
                            &[("error", &e)],
                        );
                        self.push_history(&msg);
                        self.manager_error = Some(e);
                    }
                }
                self.pressed = None;
                self.regions.clear();
                if let Some(w) = &self.win {
                    w.request_redraw();
                }
                return;
            }
            Completion::Switched(result) => {
                self.busy = false;
                self.progress = None;
                self.cancel_flag = None;
                match result {
                    Ok(()) => el.exit(),
                    Err(e) => {
                        self.record_notice(e);
                        self.win.as_ref().unwrap().request_redraw();
                    }
                }
                return;
            }
            #[cfg(windows)]
            Completion::UpdateIssue(job) => {
                self.busy = false;
                self.progress = None;
                self.cancel_flag = None;
                self.manual = None;
                self.ack = false;
                self.notice.clear();
                self.batch = Some(home::Batch::finished(job));
                self.end_batch();
                self.pressed = None;
                self.focus = None;
                self.regions.clear();
                if let Some(w) = &self.win { w.request_redraw(); }
                return;
            }
            Completion::Action(origin, msg) => (origin, msg),
        };
        let (origin, msg) = msg;
        self.manual = None;
        self.ack = false;
        self.busy = false;
        self.progress = None;
        self.cancel_flag = None;
        self.done = msg.is_ok() && origin == ActionOrigin::Update;
        if !self.done { self.transition = None; }
        let next_notice = match &msg {
            Ok((text, id)) => {
                if let Some(id) = id {
                    // The bundled window shows its own app only, so it stays where it is.
                    if self.bundled.is_none() {
                        self.page = Page::Home;
                    }
                    self.selected = Some(*id);
                    self.query.clear();
                    self.picked = true;
                    self.pick = home::Pick::App(*id);
                }
                text.clone()
            }
            Err(e) => e.clone(),
        };
        self.record_notice(next_notice);
        if origin == ActionOrigin::FirstRun {
            self.shrink_font_scratch();
        }
        if let Err(e) = self.reload() {
            self.record_notice(format!("{}  /  {e:#}", self.notice));
            self.rows.clear();
            self.selected = None;
        }
        self.confirm_reopen();
        // A placement that has just been added has not been checked yet.
        if self.bundled.is_none()
            && let Err(e) = self.refresh_all_library_feeds(false)
        {
            self.record_notice(format!("{e:#}"));
        }
        // F-10 / FR-03: auto-open first-run gate ONLY on successful Install or Update.
        if matches!(origin, ActionOrigin::Install | ActionOrigin::Update)
            && let Ok((_, Some(id))) = &msg
        {
            self.offer_first_run(*id, origin == ActionOrigin::Update);
        }
        self.pressed = None;
        self.focus = None;
        self.regions.clear();
        self.win.as_ref().unwrap().request_redraw();
    }
    /// Keeps the moving picture going, and nothing else.
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        use winit::event_loop::ControlFlow;
        if let (Some((_, since)), Some(w)) = (self.photo_from, &self.win) {
            let now = std::time::Instant::now();
            if media::growth(since) >= 1. {
                self.photo_from = None;
                w.request_redraw();
            } else if now >= self.guide_next {
                self.guide_next = now + std::time::Duration::from_millis(15);
                w.request_redraw();
            }
            let wait = ControlFlow::WaitUntil(self.guide_next);
            return el.set_control_flow(if self.photo_from.is_some() { wait } else { ControlFlow::Wait });
        }
        let Some(w) = self.win.as_ref().filter(|w| self.guided().is_some() && self.photo.is_none() && w.is_minimized() != Some(true)) else {
            return el.set_control_flow(ControlFlow::Wait);
        };
        if !motion_allowed() {
            return el.set_control_flow(ControlFlow::Wait);
        }
        // Drawing wakes this up again, so the pace is kept here and not by the wait alone.
        let now = std::time::Instant::now();
        if now >= self.guide_next {
            self.guide_next = now + std::time::Duration::from_millis(33);
            if self.guide_frame != Some(guide::frame(self.guide_from.elapsed().as_secs_f32())) {
                w.request_redraw();
            }
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.guide_next));
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, e: E) {
        let w = self.win.as_ref().unwrap().clone();
        match e {
            E::CloseRequested if !self.busy => self.leave(el),
            E::Resized(_) | E::ScaleFactorChanged { .. } => {
                self.pressed = None;
                self.regions.clear();
                self.pos = (-1., -1.);
                self.shrink_font_scratch();
            }
            E::RedrawRequested => {
                if self.redraw().is_err() {
                    el.exit()
                }
                return;
            }
            E::CursorMoved { position, .. } => {
                let old = self.target();
                self.pos = (
                    position.x as f32 / self.scale - self.offset.0,
                    position.y as f32 / self.scale - self.offset.1,
                );
                let new = self.target();
                w.set_cursor(match new {
                    Some(Act::Search) => CursorIcon::Text,
                    Some(_) => CursorIcon::Pointer,
                    None => CursorIcon::Default,
                });
                if old == new {
                    return;
                }
            }
            E::CursorLeft { .. } => {
                self.pos = (-1., -1.);
                self.pressed = None
            }
            E::MouseWheel { delta, .. }
                if !self.busy
                    && self.pending.is_none()
                    && self.photo.is_none()
                    && !self.query.composing() =>
            {
                let dy = match delta {
                    winit::event::MouseScrollDelta::LineDelta(_, v) => v,
                    winit::event::MouseScrollDelta::PixelDelta(v) => v.y as f32,
                };
                if dy != 0. {
                    let step = if dy < 0. { 1 } else { -1 };
                    if let Some(p) = &mut self.first_run_prompt {
                        let cur = p.scroll.get();
                        let next =
                            (cur as isize + step * 3).clamp(0, p.max_scroll.get() as isize) as usize;
                        p.scroll.set(next);
                    } else if self.page == Page::Update && self.update_tab == UpdateTab::ReleaseNotes {
                        self.notes_scroll =
                            (self.notes_scroll as isize + step * 3).max(0) as usize;
                    } else if self.page == Page::Update && self.update_tab == UpdateTab::Versions {
                        self.picker_scroll =
                            (self.picker_scroll as isize + step).max(0) as usize;
                    } else if self.page == Page::Home {
                        self.shelf_first = self.shelf_first.saturating_add_signed(step);
                        self.regions.clear();
                    }
                }
            }
            E::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let hit = self.target();
                let (x, y) = self.pos;
                let front = self.pending.is_none() && self.first_run_prompt.is_none();
                let outside = front && self.photo_at.is_some_and(|b| x < b.x || y < b.y || x >= b.right() || y >= b.bottom());
                let was_outside = std::mem::replace(&mut self.pressed_outside, state == ElementState::Pressed && outside);
                if state == ElementState::Pressed {
                    self.pressed = hit;
                } else if was_outside && outside {
                    self.dispatch(el, Act::Back)
                } else if self.pressed.take() == hit
                    && let Some(a) = hit
                {
                    self.dispatch(el, a)
                }
            }
            E::Focused(true)
                if self.page != Page::Update
                    && !self.busy
                    && self.pending.is_none()
                    && self.photo.is_none() =>
            {
                if let Err(e) = self.reload() {
                    self.record_notice(format!("{e:#}"));
                }
                self.regions.clear();
                self.pressed = None;
                if self.focus != Some(Act::Search) {
                    self.focus = None
                }
            }
            E::Focused(false) => {
                self.pressed = None;
                self.query.blur();
                self.mods = ModifiersState::empty();
            }
            E::ModifiersChanged(m) => {
                self.mods = m.state();
                return;
            }
            E::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => self.keyboard(el, event),
            E::Ime(i) if self.focus == Some(Act::Search) && w.has_focus() => match i {
                Ime::Preedit(t, range) => {
                    let _ = self.query.preedit(
                        &t,
                        range.map(|(anchor, caret)| unuit_ui::Selection { anchor, caret }),
                    );
                }
                Ime::Commit(t) => {
                    let _ = self.query.commit(&t);
                    self.sync();
                    self.sync_pick();
                    self.skip_enter = true;
                }
                Ime::Disabled => self.query.blur(),
                _ => {}
            },
            _ => return,
        }
        let typing = self.focus == Some(Act::Search);
        if !typing || !w.has_focus() {
            // The system may forget the place once the field or the window is left.
            self.ime.reset();
        }
        w.set_ime_allowed(typing);
        self.guide_still = None;
        w.request_redraw()
    }
}
