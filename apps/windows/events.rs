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
                        match key {
                            Key::Character("a" | "A") => {
                                self.query.key(K::SelectAll, false);
                            }
                            Key::Character("v" | "V") => match clipboard::read() {
                                Ok(t) if t.chars().count() <= 160 && !t.contains(['\r', '\n']) => {
                                    let _ = self.query.insert(&t);
                                }
                                _ => {
                                    self.record_notice(crate::language::msg(
                                        crate::language::Msg::EventsPasteAShortSingleLineOf,
                                    ))
                                }
                            },
                            Key::Character("z" | "Z") => {
                                self.query.undo();
                            }
                            Key::Character("y" | "Y") => {
                                self.query.redo();
                            }
                            _ => {}
                        }
                    } else if key == Key::Named(N::Backspace) {
                        self.query.key(K::Backspace, false);
                    } else if key == Key::Named(N::Delete) {
                        self.query.key(K::Delete, false);
                    } else if let Some(s) = e.text.filter(|t| !t.chars().any(char::is_control)) {
                        let _ = self.query.insert(&s);
                    }
                    if self.query.value() != old {
                        self.sync();
                        self.notice.clear();
                        self.pressed = None;
                    }
                    return;
                }
            }
        }
        match key {
            Key::Named(N::Tab) if self.mods.control_key() && self.page == Page::Update && self.first_run_prompt.is_none() && self.pending.is_none() && !self.details && !self.photo => {
                let nav = if self.mods.shift_key() {
                    unuit_ui::tab_sheet::TabNav::Prev
                } else {
                    unuit_ui::tab_sheet::TabNav::Next
                };
                if let Some(next_i) = unuit_ui::tab_sheet::navigate(
                    3,
                    Some(self.update_tab.index()),
                    nav,
                    |i| self.update_tab_enabled(i),
                ) {
                    self.dispatch(el, Act::SelectUpdateTab(UpdateTab::from_index(next_i)));
                }
            }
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
            Key::Named(N::Escape) if !e.repeat => {
                if self.first_run_prompt.is_some() {
                    self.dispatch(el, Act::FirstRunDismiss)
                } else if self.pending.is_some() {
                    self.dispatch(el, Act::Cancel)
                } else if self.details {
                    self.details = false;
                    self.shrink_font_scratch();
                } else if self.photo {
                    self.dispatch(el, Act::Back)
                } else if self.page == Page::Update && self.update_tab != UpdateTab::Overview {
                    self.update_tab = UpdateTab::Overview;
                    self.shrink_font_scratch();
                } else if self.page == Page::Update {
                    self.dispatch(el, Act::Back)
                } else if self.page == Page::Library && !self.query.value().is_empty() {
                    self.dispatch(el, Act::Clear)
                } else {
                    el.exit()
                }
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
                    && !self.details
                    && !self.photo =>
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
                    && !self.details
                    && !self.photo =>
            {
                if key == Key::Named(N::ArrowUp) {
                    self.picker_scroll = self.picker_scroll.saturating_sub(1);
                } else {
                    self.picker_scroll = self.picker_scroll.saturating_add(1);
                }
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
            _ if self.first_run_prompt.is_some()
                || self.pending.is_some()
                || self.details
                || self.photo => {}
            Key::Named(N::ArrowLeft | N::ArrowRight) if self.page == Page::Update => {
                let nav = if key == Key::Named(N::ArrowLeft) {
                    unuit_ui::tab_sheet::TabNav::Prev
                } else {
                    unuit_ui::tab_sheet::TabNav::Next
                };
                if let Some(next_i) = unuit_ui::tab_sheet::navigate(
                    3,
                    Some(self.update_tab.index()),
                    nav,
                    |i| self.update_tab_enabled(i),
                ) {
                    self.dispatch(el, Act::SelectUpdateTab(UpdateTab::from_index(next_i)));
                }
            }
            Key::Named(N::ArrowLeft | N::ArrowUp | N::ArrowRight | N::ArrowDown) => {
                self.step(matches!(key, Key::Named(N::ArrowRight | N::ArrowDown)))
            }
            Key::Character("f" | "F") if self.mods.control_key() && self.page == Page::Library => {
                self.focus = Some(Act::Search)
            }
            _ => {}
        }
    }
    fn step(&mut self, next: bool) {
        if self.page == Page::Catalog {
            self.browse_step(next);
            self.focus = None;
        } else if self.page == Page::Library {
            let hits = self.hits();
            if hits.is_empty() {
                return;
            }
            let pos = hits
                .iter()
                .position(|id| Some(*id) == self.selected)
                .unwrap_or(0);
            let i = if next {
                (pos + 1).min(hits.len() - 1)
            } else {
                pos.saturating_sub(1)
            };
            self.select(hits[i]);
            let mut rw = RowWindow::new(hits.len(), 7, self.list_scroll);
            rw.reveal(i);
            self.list_scroll = rw.first();
            if self.focus != Some(Act::Search) {
                self.focus = Some(Act::Row(hits[i]))
            }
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
        buf.fill(BG);
        self.ipc_blocked.store(
            self.busy || self.pending.is_some() || self.first_run_prompt.is_some(),
            std::sync::atomic::Ordering::Relaxed,
        );
        paint::draw(self, &mut buf, size.width as usize);
        buf.present().map_err(|e| anyhow::anyhow!("{e}"))?;
        self.surface = Some(surface);
        Ok(())
    }
}
impl ApplicationHandler<Completion> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win.is_some() {
            return;
        }
        use winit::platform::windows::WindowAttributesExtWindows;
        let w = Arc::new(
            el.create_window(
                paint::branded_window()
                    .with_title("UNPackageManager")
                    .with_drag_and_drop(false)
                    .with_inner_size(winit::dpi::LogicalSize::new(W, H))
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
        let msg = match msg {
            Completion::Wake => {
                if let Some(w) = self.win.clone() {
                    w.set_minimized(false);
                    w.focus_window();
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
                    Ok(list) if self.pending.is_none() && !self.photo && !self.busy => {
                        let current = if self.page == Page::Catalog {
                            self.catalog_id().to_owned()
                        } else {
                            self.row().map(|r| r.product.clone()).unwrap_or_default()
                        };
                        self.product = list
                            .iter()
                            .position(|e| e.product.id == current)
                            .unwrap_or(0);
                        self.shelf.entries = list;
                        self.shelf.message.clear();
                        if self.page == Page::Catalog
                            && !self.catalog_id().is_empty()
                            && self.feed_state_for(self.catalog_id()) == FeedState::Unverified
                            && let Err(e) = self.refresh()
                        {
                            self.record_notice(e.to_string());
                        }
                        self.shelf.art.clear();
                        self.load_art();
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
                        if self.page == Page::Catalog {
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
            Completion::Images(seq, id, art, error) => {
                if seq == self.art_seq && id == self.catalog_id() {
                    self.shelf.art.insert(id, art);
                    if let Some(msg) = error {
                        self.shelf.message = msg
                    }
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
            Completion::Action(origin, msg) => (origin, msg),
        };
        let (origin, msg) = msg;
        self.manual = None;
        self.ack = false;
        self.busy = false;
        self.progress = None;
        self.cancel_flag = None;
        self.done = msg.is_ok() && origin == ActionOrigin::Update;
        let next_notice = match &msg {
            Ok((text, id)) => {
                if let Some(id) = id {
                    self.page = Page::Library;
                    self.query.clear();
                    self.selected = Some(*id);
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
        // F-10 / FR-03: auto-open first-run gate ONLY on successful Install or Update.
        if matches!(origin, ActionOrigin::Install | ActionOrigin::Update)
            && let Ok((_, Some(pid))) = &msg
            && self.first_run_prompt.is_none()
            && self.pending.is_none()
            && let Some(row) = self.rows.iter().find(|r| r.id == *pid).cloned()
            && let Some(ref m) = row.manifest
            && !m.first_run.is_empty()
        {
            let is_update = origin == ActionOrigin::Update;
            match un_packagemanager::first_run::prepare_disclosures(
                &self.base,
                row.id,
                &row.path,
                m,
                is_update,
            ) {
                Ok(prepared) if !prepared.is_empty() => {
                    self.first_run_prompt = Some(FirstRunPrompt {
                        placement_id: row.id,
                        root: row.path.clone(),
                        manifest: m.clone(),
                        items: prepared,
                        idx: 0,
                        consented: false,
                        scroll: std::cell::Cell::new(0),
                        max_scroll: std::cell::Cell::new(0),
                    });
                    if let Err(e) = self.reload() {
                        self.record_notice(format!("{e:#}"));
                    }
                }
                Ok(_) => {}
                Err(e) => self.record_notice(format!("{}  /  first-run warning: {e:#}", self.notice)),
            }
        }
        self.pressed = None;
        self.focus = None;
        self.regions.clear();
        self.win.as_ref().unwrap().request_redraw();
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, e: E) {
        let w = self.win.as_ref().unwrap().clone();
        match e {
            E::CloseRequested if !self.busy => el.exit(),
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
                    && !self.details
                    && !self.photo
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
                    } else if self.page == Page::Library {
                        let hits = self.hits();
                        let cap = ((self.win_h - 270.) / 42.).floor().max(1.) as usize;
                        let mut rw = RowWindow::new(hits.len(), cap, self.list_scroll);
                        rw.scroll(step);
                        self.list_scroll = rw.first();
                        self.regions.clear();
                    } else if self.page == Page::Catalog && self.pos.0 < 220. {
                        let cap = ((self.win_h - 420.) / 35.).floor().max(1.) as usize;
                        let mut rw =
                            RowWindow::new(self.shelf.entries.len(), cap, self.catalog_scroll);
                        rw.scroll(step);
                        self.catalog_scroll = rw.first();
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
                if state == ElementState::Pressed {
                    self.pressed = hit;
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
                    && !self.details
                    && !self.photo =>
            {
                let selected = self.row().map(|r| r.path.clone());
                if let Err(e) = self.reload() {
                    self.record_notice(format!("{e:#}"));
                } else if let Some(path) = selected {
                    self.selected = self.rows.iter().find(|r| r.path == path).map(|r| r.id);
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
                    self.skip_enter = true;
                }
                Ime::Disabled => self.query.blur(),
                _ => {}
            },
            _ => return,
        }
        w.set_ime_allowed(self.focus == Some(Act::Search));
        w.request_redraw()
    }
}
