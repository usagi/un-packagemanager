use super::*;
use Act::*;
use unuit_ui::software::Canvas;

fn draw_focus(a: Act) -> bool {
    a != Search
}

include!("sheet.rs");

impl Sheet<'_> {
    fn icon(&mut self, x: f32, y: f32, r: f32, m: Option<&media::Bitmap>) {
        if let Some(m) = m {
            let b = self.area(x, y, r, r);
            let z = self.z;
            media::image(&mut self.canvas(0), b, m, z)
        }
    }

    fn menu(&mut self, app: &mut App) {
        let (page, product, h) = (app.page, app.product, self.h);
        let side_w = 218.;
        self.block(0., 0., side_w, h, 0., 0x151329);
        self.brand(21., 23., true);
        self.txt(86., 56., 126., 12., 0, SOFT, "Package Manager");

        for (i, (a, name, on)) in [
            (
                Catalog,
                crate::language::msg(crate::language::Msg::NavCatalog),
                page == Page::Catalog,
            ),
            (
                Library,
                crate::language::msg(crate::language::Msg::NavLibrary),
                page == Page::Library,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 107. + i as f32 * 51.;
            let b = area(14., y, 190., 44.);
            if on || self.hot(b) {
                self.shape(b, 9., if on { SEL } else { CARD }, 0.);
            }
            if on {
                self.block(14., y + 10., 3., 24., 1., LILAC);
            }
            let color = if on { TEXT } else { SOFT };
            for k in 0..4 {
                let r = if i == 0 {
                    area(
                        30. + (k % 2) as f32 * 10.,
                        y + 13. + (k / 2) as f32 * 10.,
                        7.,
                        7.,
                    )
                } else {
                    area(30. + k as f32 * 5., y + 13., 3., 17.)
                };
                self.shape(r, 1.5, color, 1.);
            }
            self.txt(64., y + 9., 138., 17., 1, color, name);
            self.hit(a, b);
        }

        self.line(25., 218., 166., LINE);
        let sky_h = (h - 376.).clamp(0., 264.);
        let sky_y = h - sky_h;
        if page == Page::Catalog {
            let entries = &app.shelf.entries;
            self.txt(
                26.,
                231.,
                170.,
                12.,
                1,
                GOLD,
                &crate::language::format(
                    crate::language::Msg::CatalogCount,
                    &[("count", &format!("{:02}", entries.len()))],
                ),
            );
            let avail_h = (sky_y - 258. - 48.).max(35.);
            let cap = (avail_h / 35.).floor().max(1.) as usize;
            let mut rw = RowWindow::new(entries.len(), cap, app.catalog_scroll);
            if product < entries.len() {
                rw.reveal(product);
            }
            app.catalog_scroll = rw.first();
            let vis = rw.visible();
            let count = vis.len();
            for (slot, i) in vis.enumerate() {
                let e = &entries[i];
                let t = e.product.name.trim_start_matches("U.N. ");
                let y = 258. + slot as f32 * 35.;
                let b = area(13., y, 191., 33.);
                if product == i || self.hot(b) {
                    self.shape(b, 6., if product == i { 0x332a49 } else { 0x242039 }, 0.)
                }
                self.txt(
                    25.,
                    y + 6.,
                    30.,
                    13.,
                    2,
                    if product == i { GOLD } else { DIM },
                    &format!("{:02}", i + 1),
                );
                self.txt(
                    53.,
                    y + 5.,
                    148.,
                    14.,
                    1,
                    if product == i { GOLD } else { SOFT },
                    t,
                );
                self.hit(Product(i), b)
            }
            let btn_y = (258. + count.max(1) as f32 * 35. + 8.).min(sky_y - 40.);
            self.button_gated(
                Reload,
                area(23., btn_y, 167., 32.),
                if app.shelf.loading {
                    crate::language::msg(crate::language::Msg::ViewRefreshingCatalog)
                } else {
                    crate::language::msg(crate::language::Msg::ViewRefreshCatalog)
                },
                0,
                &app.gate_state(Reload),
            );
        } else {
            let unverified = app
                .rows
                .iter()
                .filter(|r| {
                    r.problem.is_none()
                        && app.feed_state_for(&r.product) != FeedState::Ready
                })
                .count();
            let updates_label = if unverified > 0 {
                crate::language::format(
                    crate::language::Msg::ViewUpdatesSummaryUnverified,
                    &[("unverified", &unverified.to_string())],
                )
            } else {
                crate::language::msg(crate::language::Msg::ViewUpdates).into()
            };
            for (i, (s, n)) in [
                (
                    crate::language::msg(crate::language::Msg::ViewInstalled).to_owned(),
                    app.rows.len(),
                ),
                (updates_label, app.rows.iter().filter(|r| r.update).count()),
                (
                    crate::language::msg(crate::language::Msg::ViewFavorites).to_owned(),
                    app.rows.iter().filter(|r| r.pinned).count(),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                self.txt(26., 242. + i as f32 * 38., 140., 14., 0, SOFT, &s);
                self.txt(
                    168.,
                    238. + i as f32 * 38.,
                    40.,
                    20.,
                    2,
                    GOLD,
                    &n.to_string(),
                );
            }
        }
        if sky_h >= 40. {
            self.sky(0., sky_y, side_w, sky_h, true);
        }
        self.block(side_w - 1., 0., 1., h, 0., LINE);
    }

    fn header(&mut self, t: &str) {
        let w = self.w;
        let main_x = 244.;
        let compact = w < 860.;
        let ver_w = if compact { 136. } else { 156. };
        let lang_w = if compact { 108. } else { 128. };
        let ver_x = w - 24. - ver_w;
        let lang_x = ver_x - 10. - lang_w;
        let title_w = (lang_x - main_x - 12.).max(120.);
        self.txt(main_x, 22., title_w, 14., 1, GOLD, t);
        self.button(Language, area(lang_x, 15., lang_w, 32.), language::label(), 0);
        self.txt(
            ver_x,
            22.,
            ver_w,
            13.,
            0,
            DIM,
            if cfg!(feature = "rehearsal") {
                crate::language::msg(crate::language::Msg::ViewWindowsX64Test)
            } else {
                concat!("Windows x64  /  ", env!("CARGO_PKG_VERSION"))
            },
        );
    }

    fn catalog(&mut self, app: &App) {
        let (w, h) = (self.w, self.h);
        let main_x = 244.;
        let main_w = (w - main_x - 24.).max(400.);
        let content_top = 64.;
        let pager_y = h - 90.;
        let content_bottom = pager_y - 10.;

        self.header(crate::language::msg(
            crate::language::Msg::ViewUsagiNetworkWorkshop,
        ));
        let Some(e) = app.current() else {
            self.txt(
                main_x,
                140.,
                main_w,
                32.,
                2,
                TEXT,
                crate::language::msg(crate::language::Msg::NavCatalog),
            );
            self.txt(main_x, 200., main_w, 16., 0, LILAC, app.shelf.message());
            if let Some(v) = &app.cached_runtime {
                self.button_gated(
                    ManagerUpdate,
                    area(main_x, 340., main_w.min(360.), 46.),
                    &crate::language::format(
                        crate::language::Msg::ManagerRestart,
                        &[("version", &v.to_string())],
                    ),
                    GOLD,
                    &app.gate_state(ManagerUpdate),
                );
            }
            self.button_gated(
                Library,
                area(main_x, 272., main_w.min(230.), 46.),
                crate::language::msg(crate::language::Msg::ViewOpenLibrary),
                if app.cached_runtime.is_some() { 0 } else { GOLD },
                &app.gate_state(Library),
            );
            return;
        };

        let item = &e.product;
        let n = app.rows.iter().filter(|r| r.product == item.id).count();
        let icon = app.shelf.icon(&item.id);
        let icon_sz = 68.;
        self.icon(main_x, content_top, icon_sz, icon);
        let left = if icon.is_some() {
            main_x + icon_sz + 16.
        } else {
            main_x
        };
        self.txt(left, content_top, main_w - (left - main_x), 14., 1, LILAC, &e.repo);
        self.txt(left, content_top + 22., main_w - (left - main_x), 30., 2, TEXT, &item.name);

        let body_top = content_top + 82.;
        let body_h = (content_bottom - body_top).max(180.);
        let stacked = SplitRule::Stack(660).stacked(main_w);
        let (left_b, right_b) = if stacked {
            let lh = (body_h * 0.48).max(120.);
            (
                area(main_x, body_top, main_w, lh),
                area(main_x, body_top + lh + 12., main_w, (body_h - lh - 12.).max(120.)),
            )
        } else {
            let rw = 248.;
            let lw = (main_w - rw - 20.).max(280.);
            (
                area(main_x, body_top, lw, body_h),
                area(main_x + lw + 20., body_top, rw, body_h),
            )
        };

        // Left pane: summary, description, and screenshot.
        self.txt(
            left_b.x,
            left_b.y,
            left_b.w,
            19.,
            1,
            TEXT,
            if language::japanese() {
                &item.summary.ja
            } else {
                &item.summary.en
            },
        );
        let image = app.shelf.shot(&item.id);
        let body = if language::japanese() {
            &item.description.ja
        } else {
            &item.description.en
        };
        let max_lines = if image.is_some() {
            if stacked { 1 } else { 2 }
        } else {
            ((left_b.h - 40.) / 22.).floor().max(2.) as usize
        };
        let wrapped = self
            .canvas(0)
            .prepare(body, 14., 21., Mode::Wrap(left_b.w))
            .map(|t| t.plan().lines().map(|l| l.bytes()).collect::<Vec<_>>());
        let mut text_end_y = left_b.y + 34.;
        if let Ok(lines) = wrapped {
            for (i, range) in lines.iter().take(max_lines).enumerate() {
                let line = if i + 1 == max_lines {
                    &body[range.start..]
                } else {
                    &body[range.clone()]
                };
                self.txt(
                    left_b.x,
                    left_b.y + 32. + i as f32 * 21.,
                    left_b.w,
                    14.,
                    0,
                    SOFT,
                    line,
                );
                text_end_y = left_b.y + 32. + (i + 1) as f32 * 21.;
            }
        }
        if let Some(m) = image {
            let fy = text_end_y + 10.;
            let fh = (left_b.bottom() - fy).max(80.);
            let fw = left_b.w.min(fh * 1.65);
            let frame = area(left_b.x, fy, fw, fh);
            self.shape(frame, 12., CARD, 0.);
            let b = self.area(frame.x + 8., frame.y + 8., (fw - 16.).max(20.), (fh - 16.).max(20.));
            let z = self.z;
            media::image(&mut self.canvas(0), b, m, z);
            self.shape(frame, 12., if self.hot(frame) { GOLD } else { 0x695373 }, 1.);
            self.hit(Photo, frame);
            self.block(frame.right() - 36., frame.bottom() - 36., 28., 28., 7., BG);
            self.center(area(frame.right() - 36., frame.bottom() - 36., 28., 28.), 16., GOLD, "＋");
        }

        // Right pane: release / channel / action card.
        self.shape(right_b, 12., CARD, 0.);
        let rx = right_b.x + 14.;
        let rw = (right_b.w - 28.).max(160.);
        let mut ry = right_b.y + 14.;
        let compact_card = right_b.h < 220.;
        if item.id == manager::ID {
            let offer = app
                .cached_runtime
                .as_ref()
                .or_else(|| app.runtime.as_ref().map(|a| &a.version));
            let fs_state = app.feed_state_for(&item.id);
            let label = if let Some(v) = offer {
                crate::language::format(
                    crate::language::Msg::AvailableVersion,
                    &[("version", &v.to_string())],
                )
            } else if fs_state == FeedState::Ready {
                crate::language::msg(crate::language::Msg::ViewUpToDate).into()
            } else {
                app.status_for(&item.id).into()
            };
            let source_label = if app.cached_runtime.is_some() {
                crate::language::msg(crate::language::Msg::ViewCachedOfflineReady)
            } else {
                "GitHub Releases  ·  x64"
            };
            if compact_card {
                let btn_w = (rw * 0.40).clamp(150., 200.);
                let info_w = (rw - btn_w - 14.).max(120.);
                self.txt(rx, ry, info_w, 13., 1, GOLD, crate::language::msg(crate::language::Msg::ViewUnpmStable));
                self.txt(
                    rx,
                    ry + 24.,
                    info_w,
                    15.,
                    1,
                    TEXT,
                    &crate::language::format(
                        crate::language::Msg::InstalledVersion,
                        &[("version", &manager::current().to_string())],
                    ),
                );
                self.txt(rx, ry + 50., info_w, 15., 1, tone_color(fs_state.tone(offer.is_some())), &label);
                self.txt(rx, ry + 78., info_w, 12., 0, DIM, source_label);
                let bx = rx + rw - btn_w;
                let by1 = right_b.y + (right_b.h - 78.) * 0.5;
                self.button_gated(
                    ManagerUpdate,
                    area(bx, by1, btn_w, 34.),
                    crate::language::msg(crate::language::Msg::PlanUpdateRestart),
                    GOLD,
                    &app.gate_state(ManagerUpdate),
                );
                self.button_gated(
                    Reload,
                    area(bx, by1 + 42., btn_w, 34.),
                    crate::language::msg(crate::language::Msg::LibraryRefresh),
                    0,
                    &app.gate_state(Reload),
                );
            } else {
                self.txt(rx, ry, rw, 14., 1, GOLD, crate::language::msg(crate::language::Msg::ViewUnpmStable));
                ry += 28.;
                self.line(rx, ry, rw, LINE);
                ry += 14.;
                self.txt(
                    rx,
                    ry,
                    rw,
                    16.,
                    1,
                    TEXT,
                    &crate::language::format(
                        crate::language::Msg::InstalledVersion,
                        &[("version", &manager::current().to_string())],
                    ),
                );
                ry += 32.;
                self.txt(rx, ry, rw, 16., 1, tone_color(fs_state.tone(offer.is_some())), &label);
                ry += 32.;
                self.txt(rx, ry, rw, 13., 0, DIM, source_label);
                let btn2_y = right_b.bottom() - 52.;
                let btn1_y = btn2_y - 48.;
                let si_y = btn1_y - 42.;
                if app.bundled.is_none() {
                    let installed = app.self_installed;
                    self.button_gated(
                        SelfInstall,
                        area(rx, si_y, rw, 32.),
                        if installed {
                            crate::language::msg(crate::language::Msg::ViewSelfInstalled)
                        } else {
                            crate::language::msg(crate::language::Msg::ViewSelfInstall)
                        },
                        0,
                        &app.gate_state(SelfInstall),
                    );
                }
                self.button_gated(
                    ManagerUpdate,
                    area(rx, btn1_y, rw, 40.),
                    crate::language::msg(crate::language::Msg::PlanUpdateRestart),
                    GOLD,
                    &app.gate_state(ManagerUpdate),
                );
                self.button_gated(
                    Reload,
                    area(rx, btn2_y, rw, 40.),
                    crate::language::msg(crate::language::Msg::LibraryRefresh),
                    0,
                    &app.gate_state(Reload),
                );
            }
        } else if compact_card {
            let btn_w = (rw * 0.40).clamp(150., 200.);
            let info_w = (rw - btn_w - 14.).max(120.);
            self.txt(rx, ry, info_w, 13., 1, GOLD, crate::language::msg(crate::language::Msg::ViewProductDetails));
            let ch_w1 = (info_w * 0.40).floor();
            let ch_w2 = (info_w - ch_w1 - 6.).max(60.);
            self.button_gated(
                SetChannel(Channel::Stable),
                area(rx, ry + 22., ch_w1, 28.),
                crate::language::msg(crate::language::Msg::ViewStable),
                if app.install_channel == Channel::Stable { LILAC } else { 0 },
                &app.gate_state(SetChannel(Channel::Stable)),
            );
            self.button_gated(
                SetChannel(Channel::Preview),
                area(rx + ch_w1 + 6., ry + 22., ch_w2, 28.),
                crate::language::msg(crate::language::Msg::ViewIncludePreviews),
                if app.install_channel == Channel::Preview { LILAC } else { 0 },
                &app.gate_state(SetChannel(Channel::Preview)),
            );
            let ioff = app.install_offer();
            let fs_state = app.feed_state_for(&item.id);
            self.txt(
                rx,
                ry + 60.,
                info_w,
                16.,
                1,
                tone_color(fs_state.tone(ioff.is_some())),
                &ioff.map_or_else(|| app.status_for(&item.id).into(), |o| o.version.to_string()),
            );
            self.txt(
                rx,
                ry + 86.,
                info_w,
                12.,
                0,
                DIM,
                if !cfg!(feature = "rehearsal") {
                    "GitHub Releases  ·  x64"
                } else {
                    crate::language::msg(crate::language::Msg::ViewTestX64)
                },
            );
            let bx = rx + rw - btn_w;
            let by1 = right_b.y + (right_b.h - 78.) * 0.5;
            if n > 0 {
                self.button_gated(
                    Open,
                    area(bx, by1, btn_w, 34.),
                    &crate::language::format(
                        crate::language::Msg::LibraryLink,
                        &[("count", &n.to_string())],
                    ),
                    GOLD,
                    &app.gate_state(Open),
                );
                if ioff.is_some() || fs_state == FeedState::Checking {
                    self.button_gated(
                        Install,
                        area(bx, by1 + 42., btn_w, 34.),
                        crate::language::msg(crate::language::Msg::ViewInstallAnother),
                        0,
                        &app.gate_state(Install),
                    );
                } else {
                    self.button_gated(
                        Reload,
                        area(bx, by1 + 42., btn_w, 34.),
                        crate::language::msg(crate::language::Msg::ViewRefreshReleases),
                        0,
                        &app.gate_state(Reload),
                    );
                }
            } else {
                if ioff.is_some() || fs_state == FeedState::Checking {
                    self.button_gated(
                        Install,
                        area(bx, by1, btn_w, 34.),
                        crate::language::msg(crate::language::Msg::ViewInstall),
                        GOLD,
                        &app.gate_state(Install),
                    );
                } else {
                    self.button_gated(
                        Reload,
                        area(bx, by1, btn_w, 34.),
                        crate::language::msg(crate::language::Msg::ViewRefreshReleases),
                        0,
                        &app.gate_state(Reload),
                    );
                }
                self.button_gated(
                    Library,
                    area(bx, by1 + 42., btn_w, 34.),
                    crate::language::msg(crate::language::Msg::ViewGoToLibrary),
                    0,
                    &app.gate_state(Library),
                );
            }
        } else {
            self.txt(rx, ry, rw, 14., 1, GOLD, crate::language::msg(crate::language::Msg::ViewProductDetails));
            ry += 28.;
            self.line(rx, ry, rw, LINE);
            ry += 12.;
            let ch_w1 = (rw * 0.37).floor();
            let ch_w2 = rw - ch_w1 - 6.;
            self.button_gated(
                SetChannel(Channel::Stable),
                area(rx, ry, ch_w1, 34.),
                crate::language::msg(crate::language::Msg::ViewStable),
                if app.install_channel == Channel::Stable { LILAC } else { 0 },
                &app.gate_state(SetChannel(Channel::Stable)),
            );
            self.button_gated(
                SetChannel(Channel::Preview),
                area(rx + ch_w1 + 6., ry, ch_w2, 34.),
                crate::language::msg(crate::language::Msg::ViewIncludePreviews),
                if app.install_channel == Channel::Preview { LILAC } else { 0 },
                &app.gate_state(SetChannel(Channel::Preview)),
            );
            ry += 44.;
            self.txt(
                rx,
                ry,
                rw,
                13.,
                0,
                DIM,
                if !cfg!(feature = "rehearsal") {
                    "GitHub Releases  ·  x64"
                } else {
                    crate::language::msg(crate::language::Msg::ViewTestX64)
                },
            );
            ry += 24.;
            let ioff = app.install_offer();
            let fs_state = app.feed_state_for(&item.id);
            self.txt(
                rx,
                ry,
                rw,
                18.,
                1,
                tone_color(fs_state.tone(ioff.is_some())),
                &ioff.map_or_else(|| app.status_for(&item.id).into(), |o| o.version.to_string()),
            );
            ry += 28.;
            if item.homepage.as_deref().is_some_and(https_url_ok) {
                let hw = (rw - 6.) * 0.5;
                self.button_gated(
                    OpenUrlHomepage,
                    area(rx, ry, hw, 28.),
                    crate::language::msg(crate::language::Msg::ViewOpenHomepage),
                    0,
                    &app.gate_state(OpenUrlHomepage),
                );
                self.button_gated(
                    OpenUrlReleases,
                    area(rx + hw + 6., ry, hw, 28.),
                    "GitHub",
                    0,
                    &app.gate_state(OpenUrlReleases),
                );
            } else {
                self.button_gated(
                    OpenUrlReleases,
                    area(rx, ry, rw, 28.),
                    crate::language::msg(crate::language::Msg::ViewOpenGitHub),
                    0,
                    &app.gate_state(OpenUrlReleases),
                );
            }
            let btn2_y = right_b.bottom() - 50.;
            let btn1_y = btn2_y - 46.;
            if n > 0 {
                self.button_gated(
                    Open,
                    area(rx, btn1_y, rw, 38.),
                    &crate::language::format(
                        crate::language::Msg::LibraryLink,
                        &[("count", &n.to_string())],
                    ),
                    GOLD,
                    &app.gate_state(Open),
                );
                if ioff.is_some() || fs_state == FeedState::Checking {
                    self.button_gated(
                        Install,
                        area(rx, btn2_y, rw, 38.),
                        crate::language::msg(crate::language::Msg::ViewInstallAnother),
                        0,
                        &app.gate_state(Install),
                    );
                } else {
                    self.button_gated(
                        Reload,
                        area(rx, btn2_y, rw, 38.),
                        crate::language::msg(crate::language::Msg::ViewRefreshReleases),
                        0,
                        &app.gate_state(Reload),
                    );
                }
            } else {
                if ioff.is_some() || fs_state == FeedState::Checking {
                    self.button_gated(
                        Install,
                        area(rx, btn1_y, rw, 38.),
                        crate::language::msg(crate::language::Msg::ViewInstall),
                        GOLD,
                        &app.gate_state(Install),
                    );
                } else {
                    self.button_gated(
                        Reload,
                        area(rx, btn1_y, rw, 38.),
                        crate::language::msg(crate::language::Msg::ViewRefreshReleases),
                        0,
                        &app.gate_state(Reload),
                    );
                }
                self.button_gated(
                    Library,
                    area(rx, btn2_y, rw, 38.),
                    crate::language::msg(crate::language::Msg::ViewGoToLibrary),
                    0,
                    &app.gate_state(Library),
                );
            }
        }

        // Pager cleanly above the fixed feedback strip.
        if app.shelf.entries.len() > 1 {
            self.button_gated(Prev, area(main_x, pager_y, 44., 28.), "←", 0, &app.gate_state(Prev));
            self.center(
                area(main_x + 48., pager_y, 76., 28.),
                13.,
                GOLD,
                &format!("{:02} / {:02}", app.product + 1, app.shelf.entries.len()),
            );
            self.button_gated(Next, area(main_x + 128., pager_y, 44., 28.), "→", 0, &app.gate_state(Next));
        } else if image.is_some() && app.active_feed_error().is_none() {
            self.txt(
                main_x,
                pager_y + 4.,
                main_w,
                13.,
                0,
                DIM,
                crate::language::msg(crate::language::Msg::ViewSelectImageToEnlargeEscTo),
            );
        }
    }

    fn search(&mut self, q: &mut Field, x: f32, y: f32, w: f32) {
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
            return;
        }
        let inner_w = (w - 82.).max(60.);
        let tb = self.area(x + 40., y + 2., inner_w, h - 4.);
        let active = self.focus == Some(Search);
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
                c.rect(tb.local(cx, 6., 1., 22.), 0., GOLD, 0.)
            }
        }
        if !t.is_empty() {
            let cb = area(x + w - 34., y + 2., 30., h - 4.);
            self.center(cb, 18., LILAC, "×");
            self.hit(Clear, cb)
        }
    }

    fn orbit(&mut self, x: f32, y: f32, w: f32, rows: &[super::Install], id: Option<u32>) {
        if rows.is_empty() {
            return;
        }
        let curve = |t: f32| y + 36. * (t - 0.5).powi(2);
        let (ox, oy) = self.off;
        let main_pts: Vec<unuit_ui::software::PolyPoint> = (0..=24)
            .map(|i| {
                let t = i as f32 / 24.;
                let fade = 1. - (2. * t - 1.).abs();
                unuit_ui::software::PolyPoint {
                    x: x + ox + t * w,
                    y: oy + curve(t),
                    color: 0x8b75b2,
                    alpha: 0.25 + 0.65 * fade,
                }
            })
            .collect();
        let sub_pts: Vec<unuit_ui::software::PolyPoint> = (0..=24)
            .map(|i| {
                let t = i as f32 / 24.;
                let fade = 1. - (2. * t - 1.).abs();
                unuit_ui::software::PolyPoint {
                    x: x + ox + t * w,
                    y: oy + curve(t) + 5.,
                    color: 0x5c4f78,
                    alpha: 0.15 + 0.40 * fade,
                }
            })
            .collect();
        {
            let mut c = self.canvas(0);
            c.polyline_additive(&main_pts, 4.5, 0.18, false);
            c.polyline_alpha(&main_pts, 1.5, false);
            c.polyline_alpha(&sub_pts, 1.0, false);
        }
        for (i, row) in rows.iter().enumerate() {
            let t = (i as f32 + 0.5) / rows.len() as f32;
            let (a, b) = (x + t * w, curve(t));
            let on = id == Some(row.id);
            let hit = area(a - 18., b - 18., 36., 48.);
            if on || self.hot(hit) {
                let mut c = self.canvas(0);
                c.glow_disc_additive(
                    a + ox,
                    b + oy,
                    18.,
                    if on { GOLD } else { LILAC },
                    if on { 0.32 } else { 0.16 },
                );
                drop(c);
                self.dot(a, b, 13., SEL);
                self.shape(
                    area(a - 13., b - 13., 26., 26.),
                    13.,
                    if on { GOLD } else { LILAC },
                    1.5,
                )
            }
            if row.pinned {
                self.center(area(a - 11., b - 11., 22., 22.), 15., GOLD, "★")
            } else {
                self.star(a, b, if on { 9. } else { 6. }, if on { GOLD } else { TEXT })
            }
            if row.update {
                self.dot(a + 8., b - 10., 2.8, MINT)
            }
            self.center(
                area(a - 15., b + 14., 30., 18.),
                11.,
                if on { GOLD } else { SOFT },
                &row.id.to_string(),
            );
            self.hit(Star(row.id), hit)
        }
    }

    fn library(&mut self, app: &mut App) {
        let (w, h) = (self.w, self.h);
        let main_x = 244.;
        let main_w = (w - main_x - 24.).max(400.);
        let stacked = SplitRule::Stack(660).stacked(main_w);
        self.header(crate::language::msg(
            crate::language::Msg::ViewUnpmMyLibrary,
        ));
        let (reg_w, rel_w, gap) = if stacked {
            (168., 86., 8.)
        } else {
            (188., 104., 10.)
        };
        let title_w = (main_w - reg_w - rel_w - gap - 12.).max(110.);
        self.txt(
            main_x,
            56.,
            title_w,
            if stacked { 22. } else { 26. },
            1,
            TEXT,
            crate::language::msg(crate::language::Msg::NavLibrary),
        );
        self.button_gated(
            Register,
            area(w - 24. - rel_w - gap - reg_w, 56., reg_w, 34.),
            crate::language::msg(crate::language::Msg::ViewAddExistingMigrate210),
            0,
            &app.gate_state(Register),
        );
        self.button_gated(
            Reload,
            area(w - 24. - rel_w, 56., rel_w, 34.),
            crate::language::msg(crate::language::Msg::LibraryRefresh),
            0,
            &app.gate_state(Reload),
        );

        let search_w = if stacked {
            (main_w - 110.).max(260.)
        } else {
            (main_w * 0.48).clamp(260., 400.)
        };
        self.search(&mut app.query, main_x, 102., search_w);
        let hits = app.hits();
        self.txt(
            main_x + search_w + 14.,
            111.,
            (main_w - search_w - 14.).max(80.),
            13.,
            1,
            DIM,
            &crate::language::format(
                crate::language::Msg::LibraryCount,
                &[("n", &hits.len().to_string())],
            ),
        );

        let split_top = 152.;
        let split_bottom = h - 66.;
        let split_h = (split_bottom - split_top).max(260.);
        let (list_b, detail_b) = if stacked {
            let lh = (split_h * 0.37).clamp(108., 136.);
            (
                area(main_x, split_top, main_w, lh),
                area(main_x, split_top + lh + 10., main_w, (split_h - lh - 10.).max(168.)),
            )
        } else {
            let lw = (main_w * 0.50).clamp(340., 540.);
            (
                area(main_x, split_top, lw, split_h),
                area(main_x + lw + 16., split_top, (main_w - lw - 16.).max(260.), split_h),
            )
        };

        // Equal-height aligned table inside list_b.
        let col_id_w = 34.;
        let col_ver_w = 88.;
        let col_stat_w = 78.;
        let col_name_w = (list_b.w - col_id_w - col_ver_w - col_stat_w - 16.).max(90.);
        let col_id_x = list_b.x + 6.;
        let col_name_x = col_id_x + col_id_w;
        let col_ver_x = col_name_x + col_name_w + 4.;
        let col_stat_x = col_ver_x + col_ver_w + 4.;

        self.txt(col_id_x, list_b.y, col_id_w, 12., 1, DIM, "#");
        self.txt(col_name_x, list_b.y, col_name_w, 12., 1, DIM, crate::language::msg(crate::language::Msg::ViewColumnName));
        self.txt(col_ver_x, list_b.y, col_ver_w, 12., 1, DIM, crate::language::msg(crate::language::Msg::ViewColumnVersion));
        self.txt(col_stat_x, list_b.y, col_stat_w, 12., 1, DIM, crate::language::msg(crate::language::Msg::ViewStatus));
        self.line(list_b.x, list_b.y + 20., list_b.w, LINE);

        let rows_top = list_b.y + 24.;
        let row_h = if stacked { 32. } else { 42. };
        let rows_h = (list_b.bottom() - rows_top - 22.).max(row_h);
        let cap = (rows_h / row_h).floor().max(1.) as usize;
        let mut rw = RowWindow::new(hits.len(), cap, app.list_scroll);
        if let Some(pos) = hits.iter().position(|i| Some(*i) == app.selected) {
            rw.reveal(pos);
        }
        app.list_scroll = rw.first();
        let vis = rw.visible();

        for (slot, idx) in vis.clone().enumerate() {
            let id = hits[idx];
            let r = app.rows.iter().find(|r| r.id == id).unwrap();
            let y = rows_top + slot as f32 * row_h;
            let b = area(list_b.x, y, list_b.w, row_h - 3.);
            if app.selected == Some(id) || self.hot(b) {
                self.shape(b, 7., if app.selected == Some(id) { SEL } else { CARD }, 0.);
            }
            if app.selected == Some(id) {
                self.block(list_b.x, y + 6., 3., (row_h - 15.).max(14.), 1., LILAC);
            }
            let ty = if stacked { y + 5. } else { y + 10. };
            self.txt(col_id_x, ty, col_id_w - 4., 13., 0, DIM, &r.id.to_string());
            let name_txt = if r.pinned {
                format!("★ {}", r.name)
            } else {
                r.name.clone()
            };
            self.txt(col_name_x, ty - 1., col_name_w, 14., 1, TEXT, &name_txt);
            self.txt(col_ver_x, ty, col_ver_w, 13., 0, SOFT, &r.version.to_string());
            let (st_label, st_col) = if r.problem.is_some() {
                (crate::language::msg(crate::language::Msg::ViewStatusError), GOLD)
            } else if r.update {
                (crate::language::msg(crate::language::Msg::ViewStatusUpdate), MINT)
            } else {
                match app.feed_state_for(&r.product) {
                    FeedState::Checking => (
                        crate::language::msg(crate::language::Msg::ViewStatusChecking),
                        LILAC,
                    ),
                    FeedState::Failed => (
                        crate::language::msg(crate::language::Msg::ViewStatusFailed),
                        GOLD,
                    ),
                    FeedState::Unverified => (
                        crate::language::msg(crate::language::Msg::ViewStatusUnverified),
                        DIM,
                    ),
                    FeedState::Ready => (
                        crate::language::msg(crate::language::Msg::ViewStatusOk),
                        DIM,
                    ),
                }
            };
            self.txt(col_stat_x, ty, col_stat_w, 12., 1, st_col, st_label);
            self.hit(Row(id), b);
        }

        if app.rows.is_empty() {
            self.txt(list_b.x + 6., rows_top + 12., list_b.w - 12., 16., 1, TEXT, crate::language::msg(crate::language::Msg::ViewYourLibraryIsEmpty));
            self.txt(list_b.x + 6., rows_top + 44., list_b.w - 12., 13., 0, SOFT, crate::language::msg(crate::language::Msg::ViewAddAnExistingAppFolderOr));
            self.txt(list_b.x + 6., rows_top + 68., list_b.w - 12., 13., 0, SOFT, crate::language::msg(crate::language::Msg::ViewInstallAnAppFromTheCatalog));
            self.button_gated(
                Catalog,
                area(list_b.x + 6., rows_top + 104., 180., 38.),
                crate::language::msg(crate::language::Msg::ViewCatalog),
                0,
                &app.gate_state(Catalog),
            );
        } else if hits.is_empty() {
            self.txt(list_b.x + 6., rows_top + 12., list_b.w - 12., 15., 1, TEXT, crate::language::msg(crate::language::Msg::ViewNoMatches));
            self.button_gated(
                Clear,
                area(list_b.x + 6., rows_top + 50., 180., 36.),
                crate::language::msg(crate::language::Msg::ViewClearSearch),
                0,
                &app.gate_state(Clear),
            );
        }

        if !hits.is_empty() {
            let fy = list_b.bottom() - 20.;
            if hits.len() > cap {
                self.button(Turn(false), area(list_b.x, fy - 2., 28., 22.), "‹", 0);
                self.button(Turn(true), area(list_b.x + 32., fy - 2., 28., 22.), "›", 0);
                self.txt(
                    list_b.x + 68.,
                    fy + 1.,
                    160.,
                    12.,
                    0,
                    LILAC,
                    &format!("{}–{} / {}", vis.start + 1, vis.end, hits.len()),
                );
            } else {
                self.dot(list_b.x + 8., fy + 8., 3.2, MINT);
                self.txt(
                    list_b.x + 18.,
                    fy + 1.,
                    (list_b.w - 22.).max(80.),
                    12.,
                    0,
                    DIM,
                    crate::language::msg(crate::language::Msg::ViewUpdateAvailableFavorite),
                );
            }
        }

        // Right/bottom detail card.
        self.shape(detail_b, 14., CARD, 0.);
        let dx = detail_b.x + 18.;
        let dw = (detail_b.w - 36.).max(200.);
        let Some(r) = app.row() else {
            self.txt(dx, detail_b.y + 24., dw, 19., 1, TEXT, crate::language::msg(crate::language::Msg::ViewSelectAnInstallation));
            if detail_b.h >= 240. {
                self.orbit(dx, detail_b.y + 108., dw, &app.rows[..app.rows.len().min(7)], None);
            }
            self.txt(
                dx,
                detail_b.y + if detail_b.h >= 240. { 184. } else { 64. },
                dw,
                14.,
                0,
                DIM,
                if app.rows.is_empty() {
                    crate::language::msg(crate::language::Msg::ViewAddAnAppToSeeIts)
                } else {
                    crate::language::msg(crate::language::Msg::ViewSelectAStarToSwitchInstallations)
                },
            );
            return;
        };

        // Compact horizontal layout when stacked vertically at narrow viewport sizes.
        if detail_b.h < 280. {
            let mut dy = detail_b.y + 12.;
            let has_fr_note = matches!(&r.first_run_attention, Ok(n) if *n > 0)
                || r.first_run_attention.is_err();
            let pbtn_w = 108.;
            let btn_y = detail_b.bottom() - 46.;
            let header_fr_w = 112.;
            let path_lines_cap = if has_fr_note && detail_b.h < 210. { 1 } else { 2 };
            let est_path_h = if app.show_full_path {
                if path_lines_cap == 1 { 18. } else { 34. }
            } else {
                22.
            };
            let est_avail_bottom = dy + 42. + est_path_h + 8. + 22.;
            let put_fr_in_header = has_fr_note && (btn_y - est_avail_bottom < 26.);
            let right_reserve = if put_fr_in_header {
                pbtn_w * 2. + header_fr_w + 20.
            } else {
                pbtn_w * 2. + 14.
            };
            let head_w = (dw - right_reserve).max(90.);
            self.txt(dx, dy, head_w, 12., 0, LILAC, app.shelf.title(&r.product));
            self.txt(dx, dy + 15., head_w, 17., 1, TEXT, &r.name);
            let px = dx + dw - pbtn_w * 2. - 6.;
            if put_fr_in_header {
                let fx = px - header_fr_w - 6.;
                match &r.first_run_attention {
                    Ok(n) if *n > 0 => {
                        let fr_label = crate::language::format(
                            crate::language::Msg::ViewFirstRunReview,
                            &[("count", &n.to_string())],
                        );
                        self.button(OpenFirstRunReview(r.id), area(fx, dy + 8., header_fr_w, 26.), &fr_label, 0);
                    }
                    Err(_) => {
                        self.txt(fx, dy + 12., header_fr_w, 11., 1, 0xf27d9b, "first-run error");
                    }
                    _ => {}
                }
            }
            self.button_gated(
                PathInfo(r.id),
                area(px, dy + 8., pbtn_w, 26.),
                if app.show_full_path {
                    crate::language::msg(crate::language::Msg::ViewHidePath)
                } else {
                    crate::language::msg(crate::language::Msg::ViewShowPath)
                },
                0,
                &app.gate_state(PathInfo(r.id)),
            );
            self.button_gated(
                CopyPath(r.id),
                area(px + pbtn_w + 6., dy + 8., pbtn_w, 26.),
                crate::language::msg(crate::language::Msg::ViewCopyPath),
                0,
                &app.gate_state(CopyPath(r.id)),
            );
            dy += 42.;

            let full_path = display(&r.path);
            if app.show_full_path {
                let mut canvas = self.canvas(0);
                let lines: Vec<_> = canvas
                    .prepare(&full_path, 12., 16., Mode::Wrap(dw))
                    .map(|t| t.plan().lines().take(path_lines_cap).map(|l| l.bytes()).collect())
                    .unwrap_or_default();
                drop(canvas);
                if lines.is_empty() {
                    self.txt(dx, dy, dw, 12., 0, SOFT, &full_path);
                    dy += 18.;
                } else {
                    for range in lines {
                        self.txt(dx, dy, dw, 12., 0, SOFT, &full_path[range]);
                        dy += 16.;
                    }
                    dy += 2.;
                }
            } else {
                self.txt(dx, dy, dw, 12., 0, SOFT, &full_path);
                dy += 22.;
            }
            self.line(dx, dy, dw, LINE);
            dy += 8.;

            if let Some(problem) = &r.problem {
                self.txt(dx, dy, dw, 13., 1, GOLD, crate::language::msg(crate::language::Msg::ViewInstallationUnavailable));
                self.txt(dx, dy + 18., dw, 12., 0, SOFT, problem);
                let bw = (dw - 8.) * 0.5;
                self.button_gated(
                    Register,
                    area(dx, btn_y, bw, 34.),
                    crate::language::msg(crate::language::Msg::ViewLocateFolder),
                    0,
                    &app.gate_state(Register),
                );
                self.button_gated(
                    Forget(r.id),
                    area(dx + bw + 8., btn_y, bw, 34.),
                    crate::language::msg(crate::language::Msg::ViewRemove),
                    0,
                    &app.gate_state(Forget(r.id)),
                );
                return;
            }
            let half = dw * 0.5;
            self.txt(dx, dy, 66., 12., 0, DIM, crate::language::msg(crate::language::Msg::LibraryCurrent));
            self.txt(dx + 68., dy - 1., (half - 74.).max(60.), 14., 1, TEXT, &r.version.to_string());
            let fs_state = app.feed_state_for(&r.product);
            let cand = app.candidate();
            self.txt(dx + half, dy, 66., 12., 0, DIM, crate::language::msg(crate::language::Msg::ViewAvailable));
            self.txt(
                dx + half + 68.,
                dy - 1.,
                (half - 70.).max(60.),
                14.,
                1,
                tone_color(fs_state.tone(cand.is_some())),
                &cand.map_or_else(|| app.status_for(&r.product).into(), |o| o.version.to_string()),
            );
            // R2-02 / R3-04: place first-run review strictly between Available and bottom buttons.
            if has_fr_note && !put_fr_in_header {
                let fy = dy + 24.;
                match &r.first_run_attention {
                    Ok(n) if *n > 0 => {
                        let fr_label = crate::language::format(
                            crate::language::Msg::ViewFirstRunReview,
                            &[("count", &n.to_string())],
                        );
                        self.button(OpenFirstRunReview(r.id), area(dx, fy, dw, 24.), &fr_label, 0);
                    }
                    Err(_) => {
                        self.txt(dx, fy + 3., dw, 12., 1, 0xf27d9b, "first-run state error");
                    }
                    _ => {}
                }
            }

            let is_app = LaunchMode::for_product(&r.product) == LaunchMode::Application;
            let gap = 6.;
            if is_app {
                let w_launch = (dw * 0.17).floor();
                let w_check = (dw * 0.27).floor();
                let w_pin = (dw * 0.33).floor();
                let w_rem = dw - w_launch - w_check - w_pin - gap * 3.;
                let mut bx = dx;
                self.button_gated(
                    Launch(r.id),
                    area(bx, btn_y, w_launch, 34.),
                    crate::language::msg(crate::language::Msg::ViewLaunch),
                    if cand.is_some() { 0 } else { GOLD },
                    &app.gate_state(Launch(r.id)),
                );
                bx += w_launch + gap;
                self.button_gated(
                    Review(r.id),
                    area(bx, btn_y, w_check, 34.),
                    if cand.is_some() {
                        crate::language::msg(crate::language::Msg::ViewReviewUpdateShort)
                    } else {
                        crate::language::msg(crate::language::Msg::ViewVersionsShort)
                    },
                    if cand.is_some() { GOLD } else { 0 },
                    &app.gate_state(Review(r.id)),
                );
                bx += w_check + gap;
                self.button_gated(
                    Pin(r.id),
                    area(bx, btn_y, w_pin, 34.),
                    if r.pinned {
                        crate::language::msg(crate::language::Msg::ViewUnfavorite)
                    } else {
                        crate::language::msg(crate::language::Msg::ViewFavorite)
                    },
                    0,
                    &app.gate_state(Pin(r.id)),
                );
                bx += w_pin + gap;
                self.button_gated(
                    Forget(r.id),
                    area(bx, btn_y, w_rem, 34.),
                    crate::language::msg(crate::language::Msg::ViewRemove),
                    0,
                    &app.gate_state(Forget(r.id)),
                );
            } else {
                let w_rev = (dw * 0.44).floor();
                let w_pin = (dw * 0.30).floor();
                let w_rem = dw - w_rev - w_pin - gap * 2.;
                let rev_label = if let Some(o) = cand {
                    crate::language::format(
                        crate::language::Msg::ViewReviewUpdateVersion,
                        &[("version", &o.version.to_string())],
                    )
                } else if fs_state == FeedState::Ready {
                    crate::language::msg(crate::language::Msg::ViewVersionsAndChannel).into()
                } else {
                    crate::language::msg(crate::language::Msg::LibraryCheck).into()
                };
                self.button_gated(
                    Review(r.id),
                    area(dx, btn_y, w_rev, 34.),
                    &rev_label,
                    if cand.is_some() { GOLD } else { 0 },
                    &app.gate_state(Review(r.id)),
                );
                self.button_gated(
                    Pin(r.id),
                    area(dx + w_rev + gap, btn_y, w_pin, 34.),
                    if r.pinned {
                        crate::language::msg(crate::language::Msg::ViewUnfavorite)
                    } else {
                        crate::language::msg(crate::language::Msg::ViewFavorite)
                    },
                    0,
                    &app.gate_state(Pin(r.id)),
                );
                self.button_gated(
                    Forget(r.id),
                    area(dx + w_rev + w_pin + gap * 2., btn_y, w_rem, 34.),
                    crate::language::msg(crate::language::Msg::ViewRemove),
                    0,
                    &app.gate_state(Forget(r.id)),
                );
            }
            return;
        }

        let mut dy = detail_b.y + 16.;
        let d_icon = app.shelf.icon(&r.product);
        self.icon(dx, dy, 40., d_icon);
        let title_x = if d_icon.is_some() { dx + 52. } else { dx };
        self.txt(title_x, dy, dw - (title_x - dx), 13., 0, LILAC, app.shelf.title(&r.product));
        self.txt(title_x, dy + 20., dw - (title_x - dx), 19., 1, TEXT, &r.name);
        dy += 52.;

        let full_path = display(&r.path);
        if app.show_full_path {
            let mut canvas = self.canvas(0);
            let lines: Vec<_> = canvas
                .prepare(&full_path, 13., 19., Mode::Wrap(dw))
                .map(|t| t.plan().lines().take(4).map(|l| l.bytes()).collect())
                .unwrap_or_default();
            drop(canvas);
            if lines.is_empty() {
                self.txt(dx, dy, dw, 13., 0, SOFT, &full_path);
                dy += 22.;
            } else {
                for range in lines {
                    self.txt(dx, dy, dw, 13., 0, SOFT, &full_path[range]);
                    dy += 19.;
                }
                dy += 4.;
            }
        } else {
            self.txt(dx, dy, dw, 13., 0, SOFT, &full_path);
            dy += 24.;
        }

        // Inline path toggle + copy + open folder (replaces pseudo-modal PathInfo view).
        let avail_w = dw - 12.;
        let w_show = (avail_w * 0.32).floor();
        let w_copy = (avail_w * 0.24).floor();
        let w_open = avail_w - w_show - w_copy;
        self.button_gated(
            PathInfo(r.id),
            area(dx, dy, w_show, 26.),
            if app.show_full_path {
                crate::language::msg(crate::language::Msg::ViewHidePath)
            } else {
                crate::language::msg(crate::language::Msg::ViewShowPath)
            },
            0,
            &app.gate_state(PathInfo(r.id)),
        );
        self.button_gated(
            CopyPath(r.id),
            area(dx + w_show + 6., dy, w_copy, 26.),
            crate::language::msg(crate::language::Msg::ViewCopyShort),
            0,
            &app.gate_state(CopyPath(r.id)),
        );
        self.button_gated(
            OpenFolder(r.id),
            area(dx + w_show + w_copy + 12., dy, w_open, 26.),
            crate::language::msg(crate::language::Msg::ViewOpenFolder),
            0,
            &app.gate_state(OpenFolder(r.id)),
        );
        dy += 38.;

        let footer_y = detail_b.bottom() - 40.;
        let has_fr_note = matches!(&r.first_run_attention, Ok(n) if *n > 0)
            || r.first_run_attention.is_err();
        let sec_y = footer_y - 46.;
        let pri_y = sec_y - 48.;
        // R3-04: compare exact post-orbit Available-row bottom against the upper bound of
        // the first-run button / service hint so overlap can never occur at 1000x640/644/645.
        let lower_top = if has_fr_note { pri_y - 38. } else { pri_y - 26. };
        let post_orbit_avail_bottom = dy + 74. + 12. + 28. + 26.;
        if !app.show_full_path && detail_b.h >= 370. && post_orbit_avail_bottom <= lower_top {
            let first = app.rows.iter().position(|v| v.id == r.id).unwrap_or(0) / 7 * 7;
            self.orbit(
                dx,
                dy + 12.,
                dw,
                &app.rows[first..(first + 7).min(app.rows.len())],
                app.selected,
            );
            dy += 74.;
        }

        if let Some(problem) = &r.problem {
            self.line(dx, dy, dw, LINE);
            dy += 12.;
            self.txt(dx, dy, dw, 15., 1, GOLD, crate::language::msg(crate::language::Msg::ViewInstallationUnavailable));
            self.txt(dx, dy + 28., dw, 13., 0, SOFT, problem);
            self.button_gated(
                Register,
                area(dx, footer_y - 50., dw, 38.),
                crate::language::msg(crate::language::Msg::ViewLocateFolder),
                0,
                &app.gate_state(Register),
            );
            self.button_gated(
                Forget(r.id),
                area(dx, footer_y, dw, 28.),
                crate::language::msg(crate::language::Msg::ViewRemove),
                0,
                &app.gate_state(Forget(r.id)),
            );
            return;
        }

        self.line(dx, dy, dw, LINE);
        dy += 12.;
        self.txt(dx, dy, 92., 13., 0, DIM, crate::language::msg(crate::language::Msg::LibraryCurrent));
        self.txt(dx + 96., dy - 2., (dw - 96.).max(80.), 16., 1, TEXT, &r.version.to_string());
        dy += 28.;
        let fs_state = app.feed_state_for(&r.product);
        let cand = app.candidate();
        self.txt(dx, dy, 92., 13., 0, DIM, crate::language::msg(crate::language::Msg::ViewAvailable));
        self.txt(
            dx + 96.,
            dy - 2.,
            (dw - 96.).max(80.),
            16.,
            1,
            tone_color(fs_state.tone(cand.is_some())),
            &cand.map_or_else(|| app.status_for(&r.product).into(), |o| o.version.to_string()),
        );

        let is_app = LaunchMode::for_product(&r.product) == LaunchMode::Application;
        let sec_y = footer_y - 46.;
        let pri_y = sec_y - 48.;
        let half = (dw - 8.) * 0.5;
        if is_app {
            self.button_gated(
                Launch(r.id),
                area(dx, pri_y, dw, 40.),
                crate::language::msg(crate::language::Msg::ViewLaunch),
                if cand.is_some() { 0 } else { GOLD },
                &app.gate_state(Launch(r.id)),
            );
            self.button_gated(
                Review(r.id),
                area(dx, sec_y, half, 38.),
                if cand.is_some() {
                    crate::language::msg(crate::language::Msg::ViewReviewUpdateShort)
                } else {
                    crate::language::msg(crate::language::Msg::ViewVersionsShort)
                },
                if cand.is_some() { GOLD } else { 0 },
                &app.gate_state(Review(r.id)),
            );
            self.button_gated(
                Pin(r.id),
                area(dx + half + 8., sec_y, half, 38.),
                if r.pinned {
                    crate::language::msg(crate::language::Msg::ViewUnfavorite)
                } else {
                    crate::language::msg(crate::language::Msg::ViewFavorite)
                },
                0,
                &app.gate_state(Pin(r.id)),
            );
            self.button_gated(
                Forget(r.id),
                area(dx, footer_y, dw, 28.),
                crate::language::msg(crate::language::Msg::ViewRemove),
                0,
                &app.gate_state(Forget(r.id)),
            );
            match &r.first_run_attention {
                Ok(n) if *n > 0 => {
                    let fr_label = crate::language::format(
                        crate::language::Msg::ViewFirstRunReview,
                        &[("count", &n.to_string())],
                    );
                    self.button(
                        OpenFirstRunReview(r.id),
                        area(dx, pri_y - 34., dw, 28.),
                        &fr_label,
                        0,
                    );
                }
                Err(_) => {
                    self.txt(dx, pri_y - 30., dw, 12., 1, 0xf27d9b, "first-run state error");
                }
                _ => {}
            }
        } else {
            self.txt(
                dx,
                pri_y - 26.,
                dw,
                12.,
                0,
                DIM,
                crate::language::msg(crate::language::Msg::ViewServiceUseDedicatedSettings),
            );
            let rev_label = if let Some(o) = cand {
                crate::language::format(
                    crate::language::Msg::ViewReviewUpdateVersion,
                    &[("version", &o.version.to_string())],
                )
            } else if fs_state == FeedState::Ready {
                crate::language::msg(crate::language::Msg::ViewVersionsAndChannel).into()
            } else {
                crate::language::msg(crate::language::Msg::LibraryCheck).into()
            };
            self.button_gated(
                Review(r.id),
                area(dx, pri_y, dw, 40.),
                &rev_label,
                if cand.is_some() { GOLD } else { 0 },
                &app.gate_state(Review(r.id)),
            );
            self.button_gated(
                Pin(r.id),
                area(dx, sec_y, half, 38.),
                if r.pinned {
                    crate::language::msg(crate::language::Msg::ViewUnfavorite)
                } else {
                    crate::language::msg(crate::language::Msg::ViewFavorite)
                },
                0,
                &app.gate_state(Pin(r.id)),
            );
            self.button_gated(
                Forget(r.id),
                area(dx + half + 8., sec_y, half, 38.),
                crate::language::msg(crate::language::Msg::ViewRemove),
                0,
                &app.gate_state(Forget(r.id)),
            );
            match &r.first_run_attention {
                Ok(n) if *n > 0 => {
                    let fr_label = crate::language::format(
                        crate::language::Msg::ViewFirstRunReview,
                        &[("count", &n.to_string())],
                    );
                    self.button(
                        OpenFirstRunReview(r.id),
                        area(dx, sec_y + 44., dw, 28.),
                        &fr_label,
                        0,
                    );
                }
                Err(_) => {
                    self.txt(dx, sec_y + 46., dw, 12., 1, 0xf27d9b, "first-run state error");
                }
                _ => {}
            }
        }
    }

    fn plan(&mut self, a: &mut App) {
        let (w, h) = (self.w, self.h);
        let cw = (w - 80.).min(940.).max(660.);
        let cx = ((w - cw) * 0.5).max(24.);
        let compact = h < 580.;

        self.brand(cx, if compact { 12. } else { 24. }, false);
        self.txt(
            cx + 158.,
            if compact { 18. } else { 30. },
            cw - 490.,
            15.,
            1,
            SOFT,
            if a.bundled.is_some() {
                crate::language::msg(crate::language::Msg::ViewCurrentInstallation)
            } else {
                crate::language::msg(crate::language::Msg::NavLibrary)
            },
        );
        self.button(
            Language,
            area(cx + cw - 332., if compact { 12. } else { 22. }, 128., 32.),
            language::label(),
            0,
        );
        self.txt(
            cx + cw - 190.,
            if compact { 20. } else { 30. },
            190.,
            13.,
            1,
            GOLD,
            if !cfg!(feature = "rehearsal") {
                "GitHub Releases  ·  x64"
            } else {
                crate::language::msg(crate::language::Msg::ViewTestWindows)
            },
        );
        let rule_y = if compact { 52. } else { 74. };
        self.line(cx, rule_y, cw, LINE);

        let title_y = if compact { 60. } else { 88. };
        self.txt(
            cx,
            title_y,
            (cw - 460.).max(180.),
            if compact { 21. } else { 25. },
            1,
            TEXT,
            if a.done {
                crate::language::msg(crate::language::Msg::ViewUpdateComplete)
            } else if a.busy {
                crate::language::msg(crate::language::Msg::ViewUpdating)
            } else {
                crate::language::msg(crate::language::Msg::PlanTitle)
            },
        );
        let id = a.row().map_or("", |r| r.product.as_str()).to_owned();
        let icon = a.shelf.icon(&id);
        let left = if icon.is_some() { cx + if compact { 58. } else { 72. } } else { cx };
        let prod_y = if compact { 100. } else { 134. };
        self.icon(cx, prod_y + 2., if compact { 44. } else { 52. }, icon);
        self.txt(
            left,
            prod_y,
            cw - (left - cx) - 16.,
            if compact { 20. } else { 24. },
            2,
            TEXT,
            a.shelf.title(&id),
        );

        if let Some(r_ref) = a.row() {
            let r_id = r_ref.id;
            let r_product = r_ref.product.clone();
            let r_path = r_ref.path.clone();
            let r_version = r_ref.version.clone();
            let r_channel = r_ref.channel;
            let r_problem = r_ref.problem.clone();

            let path_y = if compact { 128. } else { 168. };
            let ch_y = if compact { 58. } else { 86. };
            self.txt(left, path_y, (cw - (left - cx) - 16.).max(80.), 13., 0, LILAC, &display(&r_path));

            let ch_x = cx + cw - 456.;
            for (c, off_x, bw, t) in [
                (Channel::Stable, 0., 88., crate::language::msg(crate::language::Msg::ViewStable)),
                (Channel::Preview, 94., 170., crate::language::msg(crate::language::Msg::PlanIncludePreviews)),
                (Channel::Manual, 270., 112., crate::language::msg(crate::language::Msg::ViewManual)),
            ] {
                self.button_gated(
                    SetChannel(c),
                    area(ch_x + off_x, ch_y, bw, if compact { 32. } else { 36. }),
                    t,
                    if r_channel == c { LILAC } else { 0 },
                    &a.gate_state(SetChannel(c)),
                );
            }
            self.button_gated(
                Reload,
                area(cx + cw - 68., ch_y, 68., if compact { 32. } else { 36. }),
                crate::language::msg(crate::language::Msg::ViewRetry),
                0,
                &a.gate_state(Reload),
            );

            let tab_top = if compact { 156. } else { 202. };
            let sheet_bottom = h - if compact { 62. } else { 74. };
            let sheet_h = (sheet_bottom - tab_top).max(200.);
            let spec = unuit_ui::tab_sheet::TabSheetSpec {
                tab_height: if compact { 32. } else { 36. },
                border_width: 1.,
                sheet_top_radius: 10.,
                sheet_bottom_radius: 12.,
                ear_radius: 8.,
                active_ear_radius: 9.,
                min_tab_width: 96.,
                ..unuit_ui::tab_sheet::TabSheetSpec::default()
            };
            let sheet_bounds = area(cx + self.off.0, tab_top + self.off.1, cw, sheet_h);
            let tabs = [
                (SelectUpdateTab(UpdateTab::Overview), crate::language::msg(crate::language::Msg::ViewPlanTabOverview), a.update_tab_enabled(0)),
                (SelectUpdateTab(UpdateTab::Versions), crate::language::msg(crate::language::Msg::ViewPlanTabVersions), a.update_tab_enabled(1)),
                (SelectUpdateTab(UpdateTab::ReleaseNotes), crate::language::msg(crate::language::Msg::ViewReleaseNotes), a.update_tab_enabled(2)),
            ];
            let body = if let Some(layout) = unuit_ui::tab_sheet::TabSheetLayout::compute_snapped(
                sheet_bounds,
                tabs.len(),
                Some(a.update_tab.index()),
                spec,
                self.z,
            ) {
                let mut states = [unuit_ui::tab_sheet::TabState::Ready; 3];
                for ear in layout.ears() {
                    let (act, _, enabled) = tabs[ear.index];
                    if !ear.active && enabled {
                        let hit_b = self.unoffset(ear.hit);
                        states[ear.index] = if self.down == Some(act) {
                            unuit_ui::tab_sheet::TabState::Pressed
                        } else if self.hot(hit_b) {
                            unuit_ui::tab_sheet::TabState::Hover
                        } else {
                            unuit_ui::tab_sheet::TabState::Ready
                        };
                    }
                }
                let colors = Self::tab_sheet_colors();
                {
                    let mut c = self.canvas(0);
                    unuit_ui::tab_sheet::paint_frame(&mut c, &layout, &states, &colors);
                }
                for ear in layout.ears() {
                    let (act, label, enabled) = tabs[ear.index];
                    let lbl_b = self.unoffset(ear.label);
                    let hit_b = self.unoffset(ear.hit);
                    let col = if ear.active {
                        GOLD
                    } else if !enabled {
                        DIM
                    } else if self.hot(hit_b) {
                        TEXT
                    } else {
                        SOFT
                    };
                    self.center(lbl_b, if compact { 13. } else { 14. }, col, label);
                    if ear.index == 1 && a.manual.is_some() {
                        let mut c = self.canvas(0);
                        unuit_ui::tab_sheet::paint_dirty_dot(&mut c, ear, GOLD);
                    }
                    if enabled {
                        self.hit(act, hit_b);
                    }
                }
                self.unoffset(layout.sheet())
            } else {
                let fallback = area(cx, tab_top + spec.tab_height, cw, sheet_h - spec.tab_height);
                self.shape(fallback, 12., CARD, 0.);
                self.shape(fallback, 12., 0x564c78, 1.);
                fallback
            };

            let pad = if compact { 16. } else { 22. };
            let bx = body.x + pad;
            let bw = (body.w - pad * 2.).max(200.);

            match a.update_tab {
                UpdateTab::Overview => {
                    let sub_y = body.y + if compact { 12. } else { 18. };
                    let sub_h = if compact { 84. } else { 104. };
                    let sub_b = area(bx, sub_y, bw, sub_h);
                    self.shape(sub_b, 10., 0x141226, 0.);
                    self.shape(sub_b, 10., LINE, 1.);

                    let next = a.candidate();
                    let label_y = sub_y + if compact { 12. } else { 16. };
                    let ver_y = sub_y + if compact { 40. } else { 46. };
                    let arc_y = sub_y + if compact { 58. } else { 70. };
                    self.txt(bx + 20., label_y, 220., 13., 0, SOFT, crate::language::msg(crate::language::Msg::ViewInstalledVersion));
                    self.txt(bx + 20., ver_y, 240., if compact { 23. } else { 26. }, 1, TEXT, &r_version.to_string());
                    let rx = bx + bw - 250.;
                    self.txt(
                        rx,
                        label_y,
                        230.,
                        13.,
                        0,
                        SOFT,
                        if next.is_some() {
                            crate::language::msg(crate::language::Msg::ViewTargetVersion)
                        } else {
                            crate::language::msg(crate::language::Msg::ViewReleaseStatus)
                        },
                    );
                    self.txt(
                        rx,
                        ver_y,
                        230.,
                        if compact { 23. } else { 26. },
                        1,
                        tone_color(a.feed_state_for(&r_product).tone(next.is_some())),
                        &next.map_or_else(|| a.status_for(&r_product).into(), |o| o.version.to_string()),
                    );

                    let arc_x = bx + 250.;
                    let arc_w = (rx - 20. - arc_x).max(80.);
                    self.update_arc(arc_x, arc_y, arc_w, next.is_some());

                    let info_y = sub_b.bottom() + if compact { 12. } else { 18. };
                    let note_y = info_y + if compact { 24. } else { 30. };
                    let act_y = body.bottom() - if compact { 56. } else { 72. };
                    let btn_h = if compact { 40. } else { 48. };

                    if let Some(o) = next {
                        let older = o.version < r_version;
                        self.txt(
                            bx,
                            info_y,
                            bw,
                            if compact { 13.5 } else { 15. },
                            1,
                            GOLD,
                            &format!(
                                "{}   /   {:.1} MB   ·   {}",
                                if o.prerelease {
                                    crate::language::msg(crate::language::Msg::ViewPreRelease)
                                } else {
                                    crate::language::msg(crate::language::Msg::ViewStable)
                                },
                                o.megabytes(),
                                if older {
                                    crate::language::msg(crate::language::Msg::ViewDowngradeSettingsMayBeIncompatible)
                                } else if a.manual.is_some() {
                                    crate::language::msg(crate::language::Msg::ViewThisChoiceAppliesOnlyOnce)
                                } else {
                                    crate::language::msg(crate::language::Msg::ViewReviewTheChangesBeforeApplying)
                                }
                            ),
                        );
                        let managed = LaunchMode::for_product(&id) == LaunchMode::AgentLink;
                        let restart = !managed && a.origin.as_ref().is_some_and(|p| p.running());
                        self.txt(
                            bx,
                            note_y,
                            bw,
                            if compact { 12.5 } else { 14. },
                            0,
                            SOFT,
                            if managed {
                                crate::language::msg(crate::language::Msg::ViewPauseIntakeAndStopTheService)
                            } else if restart {
                                if id == portable::PRODUCT {
                                    crate::language::msg(crate::language::Msg::ViewCloseTheGameUnpmWillAsk)
                                } else {
                                    crate::language::msg(crate::language::Msg::ViewUnpmWillAskTheAppTo)
                                }
                            } else if id == portable::PRODUCT {
                                crate::language::msg(crate::language::Msg::ViewCloseTheGameAndThisCopy)
                            } else {
                                crate::language::msg(crate::language::Msg::ViewCloseTheAppOnlyTheSelected)
                            },
                        );

                        let accept_gate = a.gate_state(Accept(r_id));
                        let action = area(bx + bw - 260., act_y, 260., btn_h);
                        let text = if older && restart {
                            crate::language::msg(crate::language::Msg::ViewDowngradeAndRestart)
                        } else if older {
                            crate::language::msg(crate::language::Msg::ViewDowngrade)
                        } else if restart {
                            crate::language::msg(crate::language::Msg::PlanUpdateRestart)
                        } else {
                            crate::language::msg(crate::language::Msg::ViewUpdateThisCopy)
                        };
                        if a.busy {
                            let (label, frac, cancellable) = match &a.progress {
                                Some(portable::TransferProgress::Downloading { done, total }) => {
                                    let f = if *total > 0 {
                                        (*done as f32 / *total as f32).clamp(0., 1.)
                                    } else {
                                        0.
                                    };
                                    (
                                        crate::language::format(
                                            crate::language::Msg::ViewDownloadingProgress,
                                            &[
                                                ("done", &format!("{:.1}", *done as f64 / 1_048_576.0)),
                                                ("total", &format!("{:.1}", *total as f64 / 1_048_576.0)),
                                            ],
                                        ),
                                        f,
                                        true,
                                    )
                                }
                                Some(portable::TransferProgress::Verifying) => (
                                    crate::language::msg(crate::language::Msg::ViewVerifyingProgress).into(),
                                    1.,
                                    false,
                                ),
                                Some(portable::TransferProgress::Extracting) => (
                                    crate::language::msg(crate::language::Msg::ViewExtractingProgress).into(),
                                    1.,
                                    false,
                                ),
                                Some(portable::TransferProgress::Applying) | None => (
                                    crate::language::msg(crate::language::Msg::ViewApplyingProgress).into(),
                                    1.,
                                    false,
                                ),
                            };
                            self.txt(bx, act_y, bw - 276., 14., 1, GOLD, &label);
                            let bar_w = (bw - 276.).max(160.);
                            self.block(bx, act_y + 24., bar_w, 12., 6., 0x141226);
                            if frac > 0. {
                                self.block(bx, act_y + 24., (bar_w * frac).max(8.), 12., 6., LILAC);
                            }
                            if cancellable {
                                self.button_gated(
                                    CancelTransfer,
                                    action,
                                    crate::language::msg(crate::language::Msg::ViewCancelDownload),
                                    0,
                                    &a.gate_state(CancelTransfer),
                                );
                            } else {
                                self.button_gated(Accept(r_id), action, text, 0, &accept_gate);
                            }
                        } else {
                            let ack_w = (bw - 276.).min(385.);
                            let b = area(bx, act_y + 4., ack_w, 36.);
                            let chk_y = act_y + if compact { 10. } else { 12. };
                            self.shape(
                                area(bx + 1., chk_y, 21., 21.),
                                5.,
                                if a.ack { GOLD } else { LILAC },
                                if a.ack { 0. } else { 1.5 },
                            );
                            if a.ack {
                                self.center(area(bx + 1., chk_y, 21., 21.), 15., BG, "✓")
                            }
                            self.txt(
                                bx + 32.,
                                chk_y - 1.,
                                (ack_w - 36.).max(120.),
                                if compact { 13.5 } else { 15. },
                                1,
                                if self.hot(b) { GOLD } else { TEXT },
                                if older {
                                    crate::language::msg(crate::language::Msg::ViewIUnderstandTheDowngrade)
                                } else if o.prerelease {
                                    crate::language::msg(crate::language::Msg::ViewUseThisPreRelease)
                                } else {
                                    crate::language::msg(crate::language::Msg::ViewUseThisStableRelease)
                                },
                            );
                            self.hit(Ack, b);
                            self.button_gated(Accept(r_id), action, text, GOLD, &accept_gate);
                            if !compact && let Some(reason) = accept_gate.reason() {
                                self.txt(bx, act_y + 44., ack_w, 12.5, 0, DIM, reason);
                            }
                        }
                    } else {
                        self.txt(
                            bx,
                            info_y + 4.,
                            bw - 276.,
                            if compact { 14. } else { 15. },
                            0,
                            SOFT,
                            if let Some(error) = &r_problem {
                                error.as_str()
                            } else if a.feed_state_for(&r_product) == FeedState::Checking {
                                crate::language::msg(crate::language::Msg::ViewCheckingReleases)
                            } else if a.feed_state_for(&r_product) == FeedState::Failed {
                                crate::language::msg(crate::language::Msg::ViewCouldNotRetrieveReleases)
                            } else if a.feed_state_for(&r_product) == FeedState::Unverified {
                                crate::language::msg(crate::language::Msg::ManagerUnverified)
                            } else if a.offers_for_product(&r_product).is_empty() {
                                crate::language::msg(crate::language::Msg::ViewNoUnpmPackageIsAvailableYet)
                            } else if r_channel == Channel::Manual {
                                crate::language::msg(crate::language::Msg::ViewManualModeUseTheArrowsTo)
                            } else {
                                crate::language::msg(crate::language::Msg::ViewNoNewerReleaseOnThisChannel)
                            },
                        );
                        if !a.done
                            && a.origin.is_none()
                            && r_problem.is_none()
                            && LaunchMode::for_product(&r_product) == LaunchMode::Application
                        {
                            self.button_gated(
                                Launch(r_id),
                                area(bx + bw - 260., act_y, 260., btn_h),
                                crate::language::msg(crate::language::Msg::PlanLaunch),
                                GOLD,
                                &a.gate_state(Launch(r_id)),
                            );
                        }
                    }
                }
                UpdateTab::Versions => {
                    let offers = a.offers_for_product(&r_product);
                    let suggested_idx = channels::candidate(offers, Some(&r_version), r_channel);
                    let list_top = body.y + if compact { 10. } else { 14. };
                    let footer_y = body.bottom() - if compact { 44. } else { 52. };
                    let list_h = (footer_y - 10. - list_top).max(60.);
                    let row_h = if compact { 34. } else { 38. };
                    let cap = (list_h / row_h).floor().max(1.) as usize;
                    let rw = RowWindow::new(offers.len(), cap, a.picker_scroll);
                    let picker_first = rw.first();
                    let visible: Vec<usize> = rw.visible().collect();
                    for (slot, idx) in visible.iter().copied().enumerate() {
                        let o = &offers[idx];
                        let y = list_top + slot as f32 * row_h;
                        let rb = area(bx, y, bw, row_h - 4.);
                        let is_cur = r_version == o.version;
                        let is_sug = suggested_idx == Some(idx);
                        let is_sel = a.manual == Some(idx) || (a.manual.is_none() && is_sug);
                        if is_sel || (!is_cur && self.hot(rb)) {
                            self.shape(rb, 7., if is_sel { SEL } else { 0x242039 }, 0.);
                        }
                        self.txt(
                            rb.x + 12.,
                            rb.y + 7.,
                            160.,
                            if compact { 13.5 } else { 14.5 },
                            1,
                            if is_cur { DIM } else if is_sel { GOLD } else { TEXT },
                            &o.version.to_string(),
                        );
                        let date_txt = o.published_at.as_deref().unwrap_or("—");
                        self.txt(rb.x + 180., rb.y + 8., 130., 13., 0, SOFT, date_txt);
                        let ch_txt = if o.prerelease {
                            crate::language::msg(crate::language::Msg::ViewPreRelease)
                        } else {
                            crate::language::msg(crate::language::Msg::ViewStable)
                        };
                        self.txt(
                            rb.x + 320.,
                            rb.y + 8.,
                            140.,
                            13.,
                            0,
                            if o.prerelease { LILAC } else { MINT },
                            ch_txt,
                        );
                        if is_cur {
                            self.txt(
                                rb.right() - 108.,
                                rb.y + 8.,
                                96.,
                                12.,
                                1,
                                DIM,
                                crate::language::msg(crate::language::Msg::ViewCurrentBadge),
                            );
                        } else if is_sug {
                            self.txt(
                                rb.right() - 108.,
                                rb.y + 8.,
                                96.,
                                12.,
                                1,
                                GOLD,
                                crate::language::msg(crate::language::Msg::ViewRecommendedBadge),
                            );
                        }
                        if !is_cur {
                            self.hit(SelectVersion(idx), rb);
                        }
                    }
                    let offers_len = offers.len();
                    a.picker_scroll = picker_first;
                    self.button_gated(
                        Recommended,
                        area(bx, footer_y, 200., if compact { 32. } else { 36. }),
                        crate::language::msg(crate::language::Msg::ViewUseSuggested),
                        0,
                        &a.gate_state(Recommended),
                    );
                    if offers_len > 0 {
                        let shown_end = (picker_first + visible.len()).min(offers_len);
                        self.txt(
                            bx + bw - 140.,
                            footer_y + 8.,
                            140.,
                            12.,
                            0,
                            DIM,
                            &format!("{}–{} / {}", picker_first + 1, shown_end, offers_len),
                        );
                    }
                }
                UpdateTab::ReleaseNotes => {
                    let notes_top = body.y + if compact { 10. } else { 14. };
                    let footer_y = body.bottom() - if compact { 44. } else { 52. };
                    self.txt(
                        bx,
                        notes_top,
                        bw,
                        if compact { 12. } else { 13. },
                        1,
                        GOLD,
                        crate::language::msg(crate::language::Msg::ViewReleaseNotesNotice),
                    );
                    let content_top = notes_top + if compact { 24. } else { 28. };
                    let content_h = (footer_y - 8. - content_top).max(42.);
                    let text_box = area(bx, content_top, bw, content_h);
                    self.shape(text_box, 8., 0x141226, 0.);
                    let wrap_w = (bw - 24.).max(200.);
                    let raw_body = a
                        .candidate()
                        .and_then(|o| o.body.as_deref())
                        .unwrap_or_else(|| crate::language::msg(crate::language::Msg::ViewNoReleaseNotes))
                        .to_owned();
                    let mut lines_out: Vec<String> = Vec::new();
                    for para in raw_body.split('\n') {
                        if para.is_empty() {
                            lines_out.push(String::new());
                            continue;
                        }
                        let sanitized: String = para
                            .chars()
                            .map(|ch| if ch.is_control() { ' ' } else { ch })
                            .collect();
                        let mut canvas = self.canvas(0);
                        let ranges = canvas
                            .prepare(&sanitized, 13., 21., Mode::Wrap(wrap_w))
                            .map(|prepared| {
                                prepared
                                    .plan()
                                    .lines()
                                    .map(|l| l.bytes())
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        drop(canvas);
                        if ranges.is_empty() {
                            lines_out.push(sanitized);
                        } else {
                            for range in ranges {
                                lines_out.push(sanitized[range].to_owned());
                            }
                        }
                    }
                    let line_step = if compact { 19. } else { 21. };
                    let max_lines = ((content_h - 16.) / line_step).floor().max(2.) as usize;
                    let max_scroll = lines_out.len().saturating_sub(max_lines);
                    a.notes_scroll = a.notes_scroll.min(max_scroll);
                    for (i, line) in lines_out
                        .iter()
                        .skip(a.notes_scroll)
                        .take(max_lines)
                        .enumerate()
                    {
                        let is_h = line.starts_with('#');
                        self.txt(
                            text_box.x + 12.,
                            text_box.y + 8. + i as f32 * line_step,
                            wrap_w + 4.,
                            13.,
                            usize::from(is_h),
                            if is_h { GOLD } else { TEXT },
                            line,
                        );
                    }
                    self.button(
                        OpenUrlReleases,
                        area(bx, footer_y, 200., if compact { 32. } else { 36. }),
                        crate::language::msg(crate::language::Msg::ViewOpenGitHub),
                        0,
                    );
                    if max_scroll > 0 {
                        self.txt(
                            bx + bw - 140.,
                            footer_y + 8.,
                            140.,
                            12.,
                            0,
                            DIM,
                            &format!(
                                "{}–{} / {}",
                                a.notes_scroll + 1,
                                (a.notes_scroll + max_lines).min(lines_out.len()),
                                lines_out.len()
                            ),
                        );
                    }
                }
            }
        }

        self.line(cx, h - if compact { 58. } else { 66. }, cw, LINE);
        self.button_gated(
            Back,
            area(cx, h - if compact { 50. } else { 54. }, 168., if compact { 38. } else { 44. }),
            if a.bundled.is_some() {
                crate::language::msg(crate::language::Msg::ViewClose)
            } else {
                crate::language::msg(crate::language::Msg::PlanBack)
            },
            0,
            &a.gate_state(Back),
        );
    }
}

pub fn draw(app: &mut App, buf: &mut [u32], stride: usize) {
    let mut fonts = app.fonts.take().unwrap();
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

    if let Some(fr) = &app.first_run_prompt
        && let Some(item) = fr.items.get(fr.idx)
    {
        let cw = (w - 80.).min(940.).max(640.);
        let cx = ((w - cw) * 0.5).max(24.);
        p.txt(
            cx,
            82.,
            cw,
            26.,
            1,
            TEXT,
            crate::language::msg(crate::language::Msg::ViewFirstRunHeading),
        );
        p.txt(
            cx,
            112.,
            cw,
            13.,
            0,
            SOFT,
            crate::language::msg(crate::language::Msg::ViewFirstRunSubtitle),
        );
        let is_ja = crate::language::japanese();
        let action_title = if is_ja { &item.action.title_ja } else { &item.action.title_en };
        let action_sum = if is_ja { &item.action.summary_ja } else { &item.action.summary_en };
        p.block(cx, 134., cw, 36., 10., CARD);
        p.txt(cx + 16., 143., cw - 32., 14., 1, GOLD, &format!("{action_title}  ({})", item.action.id));
        let mut preview_y = 180.;
        if matches!(
            item.previous_state,
            Some(unpm_engine::first_run::FirstRunState::Unknown { .. })
        ) {
            p.block(cx, preview_y, cw, 34., 8., 0x422432);
            p.txt(
                cx + 14.,
                preview_y + 8.,
                cw - 28.,
                13.,
                1,
                0xf27d9b,
                crate::language::msg(crate::language::Msg::ViewFirstRunUnknownWarn),
            );
            preview_y += 42.;
        }
        if !app.notice.is_empty() {
            p.block(cx, preview_y, cw, 30., 8., 0x422432);
            p.txt(cx + 14., preview_y + 6., cw - 28., 12., 0, GOLD, &app.notice);
            preview_y += 38.;
        }
        let preview_h = (h - preview_y - 128.).max(100.);
        p.block(cx, preview_y, cw, preview_h, 10., 0x161428);
        let wrap_w = (cw - 36.).max(200.);
        let mut logical_lines: Vec<String> = Vec::new();
        logical_lines.push(action_sum.to_owned());
        logical_lines.push(format!(
            "{}: {}",
            crate::language::msg(crate::language::Msg::ViewFirstRunTarget),
            item.action.target
        ));
        logical_lines.push(format!(
            "{}: {}s",
            crate::language::msg(crate::language::Msg::ViewFirstRunTimeout),
            item.action.timeout_secs
        ));
        if item.action.args.is_empty() {
            logical_lines.push(format!(
                "{}: (none)",
                crate::language::msg(crate::language::Msg::ViewFirstRunArgs)
            ));
        } else {
            for (idx, arg) in item.action.args.iter().enumerate() {
                logical_lines.push(format!(
                    "{} {}: {arg}",
                    crate::language::msg(crate::language::Msg::ViewFirstRunArgs),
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
            logical_lines.push("(binary executable — MZ header & full SHA-256 verified)".into());
        }
        // R2-01 / R2-04 / R3-07: font-measured wrap with zero ellipsis truncation; block Run if layout fails.
        let mut layout_ok = true;
        let mut lines: Vec<String> = Vec::new();
        for raw in logical_lines {
            if raw.is_empty() {
                lines.push(String::new());
                continue;
            }
            let mut canvas = p.canvas(0);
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
            if !p.txt_nowrap(cx + 14., preview_y + 10. + i as f32 * 17., wrap_w, 12., 0, SOFT, line) {
                layout_ok = false;
            }
        }
        if !layout_ok {
            p.txt(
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
            p.txt(
                cx + 14.,
                preview_y + preview_h - 20.,
                cw - 28.,
                11.,
                0,
                DIM,
                &format!("Lines {}-{} / {}", start + usize::from(!lines.is_empty()), end, lines.len()),
            );
        }
        let chk_y = h - 112.;
        let chk_b = area(cx + 4., chk_y + 3., 17., 17.);
        p.shape(chk_b, 4., if fr.consented { GOLD } else { LILAC }, if fr.consented { 0. } else { 1.4 });
        if fr.consented {
            p.center(chk_b, 12., BG, "✓");
        }
        p.txt(
            cx + 30.,
            chk_y + 2.,
            cw - 40.,
            13.,
            0,
            TEXT,
            crate::language::msg(crate::language::Msg::ViewFirstRunConsent),
        );
        p.hit(FirstRunToggleConsent, area(cx, chk_y, cw, 28.));
        p.button(
            FirstRunSkip,
            area(cx, h - 68., 220., 46.),
            crate::language::msg(crate::language::Msg::ViewFirstRunSkip),
            0,
        );
        let gate = if !layout_ok {
            GateState::Disabled("disclosure layout failed".into())
        } else if fr.consented {
            GateState::Ready
        } else {
            GateState::Disabled(
                crate::language::msg(crate::language::Msg::ViewFirstRunConsent).into(),
            )
        };
        p.button_gated(
            FirstRunRun,
            area(cx + cw - 260., h - 68., 260., 46.),
            crate::language::msg(crate::language::Msg::ViewFirstRunRun),
            if fr.consented && layout_ok { GOLD } else { 0 },
            &gate,
        );
    } else if let Some(task) = &app.pending {
        let cw = (w - 80.).min(940.).max(640.);
        let cx = ((w - cw) * 0.5).max(24.);
        let (title, action, help, v) = match &task.intent {
            Intent::New(o) => (
                crate::language::msg(crate::language::Msg::ViewConfirmInstallLocation),
                crate::language::msg(crate::language::Msg::ViewInstall),
                if o.prerelease {
                    crate::language::msg(crate::language::Msg::ViewInstallThisPreviewAndIncludeFuture)
                } else if app.install_channel == Channel::Preview {
                    crate::language::msg(crate::language::Msg::ViewInstallStableAndIncludeFuturePre)
                } else {
                    crate::language::msg(crate::language::Msg::ViewInstallStableInANewFolder)
                },
                &o.version,
            ),
            Intent::Migrate(o) => (
                crate::language::msg(crate::language::Msg::ViewUpdateUnvet210In),
                crate::language::msg(crate::language::Msg::ViewBackUpAndMigrate),
                if o.prerelease {
                    crate::language::msg(crate::language::Msg::ViewPreviewCloseUnvetAndTheGame)
                } else {
                    crate::language::msg(crate::language::Msg::ViewStableCloseUnvetAndTheGame)
                },
                &o.version,
            ),
            Intent::Register(m) => (
                crate::language::msg(crate::language::Msg::ViewAddPortableInstallation),
                crate::language::msg(crate::language::Msg::ViewVerifyAndAdd),
                crate::language::msg(crate::language::Msg::ViewChooseATrustedFolderUnpmChecks),
                &m.version,
            ),
            Intent::Forget(e) => (
                crate::language::msg(crate::language::Msg::ViewRemoveFromLibrary),
                crate::language::msg(crate::language::Msg::ViewRemove),
                crate::language::msg(crate::language::Msg::ViewOnlyTheLibraryEntryWillBe),
                &e.version,
            ),
        };
        p.brand(cx, 24., false);
        p.txt(cx + 160., 31., cw - 180., 15., 1, LILAC, crate::language::msg(crate::language::Msg::ViewWorkshopWindowsX64));
        p.line(cx, 74., cw, LINE);
        let id = match &task.intent {
            Intent::New(o) | Intent::Migrate(o) => &o.policy.id,
            Intent::Register(m) => &m.id,
            Intent::Forget(e) => &e.product,
        };
        p.icon(cx + 12., 104., 56., app.shelf.icon(id));
        p.txt(cx + 88., 98., cw - 100., 26., 1, TEXT, title);
        p.txt(cx + 88., 138., cw - 100., 16., 1, GOLD, &format!("{}   /   {v}", app.shelf.title(id)));
        let is_new = matches!(task.intent, Intent::New(_));
        let is_forget = matches!(task.intent, Intent::Forget(_));
        let has_post = is_new && task.post_spec.has_visible_actions();
        let card_h = if has_post || is_forget {
            (h - 420.).clamp(96., 138.)
        } else {
            (h - 290.).clamp(180., 260.)
        };
        p.block(cx, 188., cw, card_h, 14., CARD);
        p.txt(
            cx + 24.,
            206.,
            if is_new { cw - 230. } else { cw - 48. },
            14.,
            1,
            LILAC,
            crate::language::msg(crate::language::Msg::ViewTargetFolder),
        );
        if is_new {
            p.button(
                ChangeFolder,
                area(cx + cw - 196., 198., 172., 30.),
                crate::language::msg(crate::language::Msg::ViewChangeFolder),
                0,
            );
        }
        let path = display(&task.path);
        let mut canvas = p.canvas(0);
        let lines = canvas
            .prepare(&path, 14., 23., Mode::Wrap(cw - 48.))
            .map(|text| text.plan().lines().map(|line| line.bytes()).collect::<Vec<_>>());
        drop(canvas);
        let Ok(lines) = lines else {
            p.txt(cx + 24., 236., cw - 48., 15., 1, GOLD, crate::language::msg(crate::language::Msg::ViewCannotDisplayThisPathChooseThe));
            p.button(Cancel, area(cx, h - 68., 184., 46.), crate::language::msg(crate::language::Msg::ViewBackEsc), 0);
            app.regions = p.buttons;
            app.fonts = Some(fonts);
            return;
        };
        let per_page = ((card_h - 54.) / 23.).floor().max(2.) as usize;
        for (i, line) in lines.iter().skip(task.page * per_page).take(per_page).enumerate() {
            p.txt(cx + 24., 236. + i as f32 * 23., cw - 48., 14., 0, TEXT, &path[line.clone()]);
        }
        if has_post {
            let py = 188. + card_h + 16.;
            let mut items: Vec<(u8, &str, un_packagemanager::catalog::PostProcessMode, bool)> = Vec::new();
            use un_packagemanager::catalog::PostProcessMode;
            if task.post_spec.shortcut_desktop.is_active() {
                items.push((0, crate::language::msg(crate::language::Msg::ViewPostDesktopShortcut), task.post_spec.shortcut_desktop, task.post_choice.shortcut_desktop));
            }
            if task.post_spec.shortcut_start_menu.is_active() {
                items.push((1, crate::language::msg(crate::language::Msg::ViewPostStartMenuShortcut), task.post_spec.shortcut_start_menu, task.post_choice.shortcut_start_menu));
            }
            if let Some(a) = &task.post_spec.add_to_path
                && a.mode.is_active()
            {
                items.push((2, crate::language::msg(crate::language::Msg::ViewPostAddToPath), a.mode, task.post_choice.add_to_path));
            }
            if let Some(m) = &task.post_spec.open_manual
                && m.mode.is_active()
            {
                items.push((3, crate::language::msg(crate::language::Msg::ViewPostOpenManual), m.mode, task.post_choice.open_manual));
            }
            if task.post_spec.launch.is_active() {
                items.push((4, crate::language::msg(crate::language::Msg::ViewPostLaunchAfter), task.post_spec.launch, task.post_choice.launch));
            }
            let row_h = 26.;
            let post_h = 40. + items.len() as f32 * row_h;
            p.block(cx, py, cw, post_h, 12., CARD);
            p.txt(cx + 20., py + 12., cw - 40., 13., 1, LILAC, crate::language::msg(crate::language::Msg::ViewPostProcessHeading));
            for (idx, (bit, label, mode, checked)) in items.iter().enumerate() {
                let ry = py + 36. + idx as f32 * row_h;
                let is_on = *mode == PostProcessMode::On;
                let chk_b = area(cx + 20., ry + 2., 17., 17.);
                p.shape(
                    chk_b,
                    4.,
                    if *checked { if is_on { MINT } else { GOLD } } else { LILAC },
                    if *checked { 0. } else { 1.4 },
                );
                if *checked {
                    p.center(chk_b, 12., BG, "✓");
                }
                p.txt(cx + 46., ry + 1., cw - 150., 13., 0, TEXT, label);
                let badge = if is_on {
                    crate::language::msg(crate::language::Msg::ViewPostProcessAuto)
                } else {
                    crate::language::msg(crate::language::Msg::ViewPostProcessOptional)
                };
                p.txt(cx + cw - 92., ry + 2., 76., 12., 1, if is_on { MINT } else { SOFT }, badge);
                p.hit(TogglePostProcess(*bit), area(cx + 16., ry, cw - 32., row_h));
            }
        } else if is_forget {
            let py = 188. + card_h + 16.;
            let se_label = if task.ledger_count > 0 {
                crate::language::format(
                    crate::language::Msg::ViewRemoveSideEffectsCount,
                    &[("count", &task.ledger_count.to_string())],
                )
            } else {
                crate::language::msg(crate::language::Msg::ViewRemoveSideEffects).into()
            };
            let locked_unreg = task.remove_opts.move_to_trash;
            let items: [(u8, String, bool, bool); 3] = [
                (
                    0,
                    crate::language::msg(crate::language::Msg::ViewRemoveUnregister).into(),
                    task.remove_opts.unregister,
                    locked_unreg,
                ),
                (1, se_label, task.remove_opts.remove_side_effects, false),
                (
                    2,
                    crate::language::msg(crate::language::Msg::ViewRemoveMoveToTrash).into(),
                    task.remove_opts.move_to_trash,
                    false,
                ),
            ];
            let row_h = 28.;
            let panel_h = 66. + items.len() as f32 * row_h;
            p.block(cx, py, cw, panel_h, 12., CARD);
            p.txt(cx + 20., py + 12., cw - 40., 13., 1, LILAC, crate::language::msg(crate::language::Msg::ViewRemoveHeading));
            for (idx, (bit, label, checked, locked)) in items.iter().enumerate() {
                let ry = py + 36. + idx as f32 * row_h;
                let chk_b = area(cx + 20., ry + 3., 17., 17.);
                p.shape(
                    chk_b,
                    4.,
                    if *checked { if *locked { MINT } else { GOLD } } else { LILAC },
                    if *checked { 0. } else { 1.4 },
                );
                if *checked {
                    p.center(chk_b, 12., BG, "✓");
                }
                p.txt(cx + 46., ry + 2., cw - 150., 13., 0, TEXT, label);
                let badge = if *locked {
                    crate::language::msg(crate::language::Msg::ViewRemoveRequired)
                } else {
                    crate::language::msg(crate::language::Msg::ViewRemoveOptional)
                };
                p.txt(cx + cw - 92., ry + 3., 76., 12., 1, if *locked { MINT } else { SOFT }, badge);
                if !*locked {
                    p.hit(ToggleRemoveOption(*bit), area(cx + 16., ry, cw - 32., row_h));
                }
            }
            p.txt(
                cx + 20.,
                py + 40. + items.len() as f32 * row_h,
                cw - 40.,
                12.,
                0,
                DIM,
                crate::language::msg(crate::language::Msg::ViewRemoveTrashWarning),
            );
        } else {
            p.txt(cx + 4., 188. + card_h + 18., cw - 8., 15., 0, SOFT, help);
        }
        if let Some(uri) = app.deferred_uris.peek() {
            let banner_y = h - 116.;
            p.block(cx, banner_y, cw, 36., 8., CARD);
            let banner_txt = if app.deferred_uris.len() > 1 {
                crate::language::format(
                    crate::language::Msg::ViewDeferredUriQueued,
                    &[
                        ("count", &app.deferred_uris.len().to_string()),
                        ("id", uri.product_id()),
                    ],
                )
            } else {
                crate::language::format(
                    crate::language::Msg::ViewDeferredUriBanner,
                    &[("id", uri.product_id())],
                )
            };
            p.txt(
                cx + 14.,
                banner_y + 9.,
                cw - 240.,
                13.,
                0,
                GOLD,
                &banner_txt,
            );
            p.button(
                DismissDeferredUri,
                area(cx + cw - 102., banner_y + 5., 90., 26.),
                crate::language::msg(crate::language::Msg::ViewDismissDeferredUri),
                0,
            );
        }
        p.button(Cancel, area(cx, h - 68., 184., 46.), crate::language::msg(crate::language::Msg::ViewBackEsc), 0);
        let pages = lines.len().div_ceil(per_page);
        if pages > 1 {
            p.txt(cx + 210., h - 56., 100., 15., 1, SOFT, &format!("{} / {}", task.page + 1, pages));
            if task.page > 0 {
                p.button(PathPage(task.page - 1), area(cx + cw - 480., h - 68., 160., 46.), crate::language::msg(crate::language::Msg::ViewPrevious), 0);
            }
        }
        if task.page + 1 < pages {
            p.button(PathPage(task.page + 1), area(cx + cw - 294., h - 68., 294., 46.), crate::language::msg(crate::language::Msg::ViewMoreOfPath), LILAC);
        } else if is_forget && !task.remove_opts.any_selected() {
            p.button_gated(
                Confirm,
                area(cx + cw - 294., h - 68., 294., 46.),
                action,
                0,
                &GateState::Disabled(
                    crate::language::msg(crate::language::Msg::ViewRemoveNothingSelected).into(),
                ),
            );
        } else {
            p.button(Confirm, area(cx + cw - 294., h - 68., 294., 46.), action, GOLD);
        }
    } else if app.photo {
        let b = p.area(28., 20., w - 56., h - 98.);
        if let Some(m) = app.shelf.shot(app.catalog_id()) {
            media::image(&mut p.canvas(0), b, m, app.scale);
        }
        p.txt(32., h - 60., w - 250., 19., 1, TEXT, app.shelf.title(app.catalog_id()));
        p.button(Photo, area(w - 208., h - 68., 180., 44.), crate::language::msg(crate::language::Msg::ViewCloseEsc), 0);
    } else if app.details {
        p.txt(44., 40., w - 88., 26., 1, GOLD, crate::language::msg(crate::language::Msg::ViewDetails));
        let full = app.details_text();
        let wrap_w = (w - 88.).max(320.);
        let max_lines = ((h - 178.) / 23.).floor().max(6.) as usize;
        let mut row_i = 0usize;
        for para in full.split('\n') {
            if row_i >= max_lines {
                break;
            }
            if para.is_empty() {
                row_i += 1;
                continue;
            }
            let sanitized: String = para
                .chars()
                .map(|ch| if ch.is_control() { ' ' } else { ch })
                .collect();
            let mut canvas = p.canvas(0);
            let ranges = canvas
                .prepare(&sanitized, 14., 23., Mode::Wrap(wrap_w))
                .map(|prepared| {
                    prepared
                        .plan()
                        .lines()
                        .take(max_lines - row_i)
                        .map(|l| l.bytes())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            drop(canvas);
            if ranges.is_empty() {
                p.txt(44., 88. + row_i as f32 * 23., wrap_w + 8., 14., 0, TEXT, &sanitized);
                row_i += 1;
            } else {
                for range in ranges {
                    p.txt(44., 88. + row_i as f32 * 23., wrap_w + 8., 14., 0, TEXT, &sanitized[range]);
                    row_i += 1;
                }
            }
        }
        p.button(Copy, area(44., h - 68., 218., 44.), crate::language::msg(crate::language::Msg::ViewCopyAll), LILAC);
        p.button(Details, area(w - 228., h - 68., 184., 44.), crate::language::msg(crate::language::Msg::ViewBackEsc), 0);
    } else {
        if app.page != Page::Update {
            p.menu(app);
        }
        match app.page {
            Page::Catalog => p.catalog(app),
            Page::Library => p.library(app),
            Page::Update => p.plan(app),
        }
        if let Some(uri) = app.deferred_uris.peek() {
            let (ux, uy, uw) = if app.page == Page::Update {
                let cw = (w - 80.).min(940.).max(660.);
                let cx = ((w - cw) * 0.5).max(24.);
                (cx, h - 102., cw)
            } else {
                (244., h - 100., (w - 244. - 24.).max(400.))
            };
            p.block(ux, uy, uw, 38., 8., CARD);
            let banner_txt = if app.deferred_uris.len() > 1 {
                crate::language::format(
                    crate::language::Msg::ViewDeferredUriQueued,
                    &[
                        ("count", &app.deferred_uris.len().to_string()),
                        ("id", uri.product_id()),
                    ],
                )
            } else {
                crate::language::format(
                    crate::language::Msg::ViewDeferredUriBanner,
                    &[("id", uri.product_id())],
                )
            };
            p.txt(
                ux + 14.,
                uy + 10.,
                (uw - 240.).max(100.),
                13.,
                0,
                GOLD,
                &banner_txt,
            );
            p.button_gated(
                OpenDeferredUri,
                area(ux + uw - 220., uy + 6., 126., 26.),
                crate::language::msg(crate::language::Msg::ViewOpenDeferredUri),
                GOLD,
                &app.gate_state(OpenDeferredUri),
            );
            p.button(
                DismissDeferredUri,
                area(ux + uw - 88., uy + 6., 78., 26.),
                crate::language::msg(crate::language::Msg::ViewDismissDeferredUri),
                0,
            );
        }
        let (bar_text, bar_is_warn) = if !app.notice.is_empty() {
            (app.notice.clone(), false)
        } else if let Some(error) = app.active_feed_error() {
            (
                crate::language::format(
                    crate::language::Msg::ReleaseFetchError,
                    &[("error", &error.to_string())],
                ),
                true,
            )
        } else if app.page == Page::Catalog && !app.shelf.message().is_empty() {
            (app.shelf.message().to_owned(), true)
        } else {
            (String::new(), false)
        };
        let (bx, by, bw, bh) = if app.page == Page::Update {
            let cw = (w - 80.).min(940.).max(660.);
            let cx = ((w - cw) * 0.5).max(24.);
            (cx + 184., h - 54., cw - 184., 44.)
        } else {
            (244., h - 54., (w - 244. - 24.).max(400.), 44.)
        };
        if !bar_text.is_empty() || !app.history.is_empty() {
            p.block(bx, by, bw, bh, 8., CARD);
            if !bar_text.is_empty() {
                p.txt(
                    bx + 12.,
                    by + 12.,
                    (bw - 122.).max(80.),
                    14.,
                    0,
                    if bar_is_warn { GOLD } else { SOFT },
                    &bar_text,
                );
            }
            p.button_gated(
                Details,
                area(bx + bw - 98., by + 6., 88., bh - 12.),
                if app.notice.is_empty() {
                    crate::language::msg(crate::language::Msg::ViewHistoryButton)
                } else {
                    crate::language::msg(crate::language::Msg::ViewMoreDetails)
                },
                0,
                &app.gate_state(Details),
            );
        }
    }

    if app.busy {
        p.buttons.retain(|(a, _)| *a == CancelTransfer);
    }
    app.regions = p.buttons;
    app.fonts = Some(fonts);
}
