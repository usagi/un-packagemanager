pub const W: f32 = 1000.;
pub const H: f32 = 640.;
pub const BG: u32 = 0x100f20;
pub const GOLD: u32 = 0xffd277;
pub const LILAC: u32 = 0xcbb7ff;
const TEXT: u32 = 0xfff6e7;
const SOFT: u32 = 0xd4cfe7;
const DIM: u32 = 0xaca6c8;
const LINE: u32 = 0x38334f;
const CARD: u32 = 0x19172e;
const SEL: u32 = 0x392d59;
const MINT: u32 = 0x82e3cc;
#[allow(dead_code)]
pub fn viewport(w: u32, h: u32) -> (f32, (f32, f32)) {
    let z = (w as f32 / W).min(h as f32 / H);
    (z, ((w as f32 / z - W) * 0.5, (h as f32 / z - H) * 0.5))
}
#[allow(dead_code)]
fn tone_color(t: Tone) -> u32 {
    match t {
        Tone::Good => MINT,
        Tone::Warning => GOLD,
        Tone::Working => LILAC,
        Tone::Unverified => DIM,
        Tone::Neutral => SOFT,
    }
}
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let mut s = 0;
    for i in [0, 8, 16] {
        let x = ((a >> i) & 255) as f32;
        let y = ((b >> i) & 255) as f32;
        s |= ((x + (y - x) * t.clamp(0., 1.)) as u32) << i;
    }
    s
}
struct Sheet<'a> {
    data: &'a mut [u32],
    stride: usize,
    #[allow(dead_code)]
    w: f32,
    #[allow(dead_code)]
    h: f32,
    z: f32,
    off: (f32, f32),
    fonts: &'a mut [Fonts],
    buttons: Vec<(Act, Bounds)>,
    mouse: (f32, f32),
    focus: Option<Act>,
    down: Option<Act>,
}
impl Sheet<'_> {
    fn area(&self, x: f32, y: f32, w: f32, h: f32) -> Bounds {
        let b = area(x + self.off.0, y + self.off.1, w, h);
        PixelGrid::new(self.z).map_or(b, |g| g.snap(b))
    }
    fn canvas(&mut self, i: usize) -> Canvas<'_> {
        let i = i.min(self.fonts.len() - 1);
        Canvas::new(self.data, self.stride, self.z, &mut self.fonts[i]).unwrap()
    }
    fn shape(&mut self, b: Bounds, r: f32, ink: u32, s: f32) {
        let a = self.area(b.x, b.y, b.w, b.h);
        self.canvas(0).rect(a, r, ink, s)
    }
    fn block(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, ink: u32) {
        self.shape(area(x, y, w, h), r, ink, 0.)
    }
    fn line(&mut self, x: f32, y: f32, w: f32, ink: u32) {
        self.block(x, y, w, 1., 0., ink)
    }
    fn dot(&mut self, x: f32, y: f32, r: f32, ink: u32) {
        self.block(x - r, y - r, 2. * r, 2. * r, r, ink)
    }
    fn star(&mut self, x: f32, y: f32, r: f32, ink: u32) {
        for j in 0..12 {
            let t = j as f32 / 12.;
            let a = r * (1. - t).powi(3);
            self.block(x - a, y - r * t, 2. * a, 2. * t * r + 0.8, 0.5, ink)
        }
    }
    #[allow(dead_code)]
    fn tab_sheet_colors() -> unuit_ui::tab_sheet::TabSheetColors {
        unuit_ui::tab_sheet::TabSheetColors {
            sheet_bg: CARD,
            sheet_edge: 0x564c78,
            inactive_bg: 0x131126,
            inactive_hover_bg: 0x221d3b,
            inactive_pressed_bg: 0x2c244a,
            inactive_edge: LINE,
            inactive_hover_edge: LILAC,
            accent: Some(GOLD),
        }
    }
    #[allow(dead_code)]
    fn unoffset(&self, b: Bounds) -> Bounds {
        area(b.x - self.off.0, b.y - self.off.1, b.w, b.h)
    }
    #[allow(dead_code)]
    fn update_arc(&mut self, x: f32, y: f32, w: f32, has_target: bool) {
        if w <= 0. {
            return;
        }
        let (ox, oy) = self.off;
        let end_color = if has_target { GOLD } else { LILAC };
        let pts: Vec<unuit_ui::software::PolyPoint> = (0..=24)
            .map(|i| {
                let t = i as f32 / 24.;
                unuit_ui::software::PolyPoint {
                    x: x + ox + t * w,
                    y: y + oy - 24. * (t * std::f32::consts::PI).sin(),
                    color: mix(0x705a8f, end_color, t),
                    alpha: 0.35 + 0.65 * t,
                }
            })
            .collect();
        {
            let mut c = self.canvas(0);
            c.polyline_additive(&pts, 5.5, if has_target { 0.28 } else { 0.14 }, false);
            c.polyline_alpha(&pts, 1.8, false);
            c.glow_disc_additive(x + ox, y + oy, 10., LILAC, 0.24);
            if has_target {
                c.glow_disc_additive(x + w + ox, y + oy, 16., GOLD, 0.36);
            }
        }
        self.dot(x, y, 4.5, LILAC);
        self.star(x + w, y, 9., if has_target { GOLD } else { SOFT });
    }
    #[allow(clippy::too_many_arguments)]
    fn txt(&mut self, x: f32, y: f32, w: f32, size: f32, font: usize, color: u32, t: &str) {
        let h = size * 1.5;
        let b = self.area(x, y, w, h);
        let mut c = self.canvas(font);
        if let Ok(p) = c.prepare(
            t,
            size,
            h,
            if t.contains('\\') || t.starts_with('/') {
                Mode::Middle(w)
            } else {
                Mode::End(w)
            },
        ) {
            c.text(b, &p, color, 0.)
        }
    }
    /// Draws a single line without ellipsis truncation (for full-disclosure consent text).
    /// Returns `true` if text layout succeeded and drew cleanly.
    #[allow(clippy::too_many_arguments, dead_code)]
    fn txt_nowrap(&mut self, x: f32, y: f32, w: f32, size: f32, font: usize, color: u32, t: &str) -> bool {
        let h = size * 1.5;
        let b = self.area(x, y, w + 8., h);
        let mut c = self.canvas(font);
        if let Ok(p) = c.prepare(t, size, h, Mode::Wrap(w + 8.)) {
            c.text(b, &p, color, 0.);
            true
        } else {
            false
        }
    }
    fn center(&mut self, b: Bounds, size: f32, col: u32, t: &str) {
        let mut a = self.area(b.x, b.y, b.w, b.h);
        let mut c = self.canvas(1);
        if let Ok(p) = c.prepare(t, size, b.h, Mode::End(b.w)) {
            let w = p.plan().lines().next().map_or(0., |l| l.width());
            a.x += (a.w - w) * 0.5;
            c.text(a, &p, col, 0.)
        }
    }
    fn hot(&self, b: Bounds) -> bool {
        self.mouse.0 >= b.x
            && self.mouse.0 < b.x + b.w
            && self.mouse.1 >= b.y
            && self.mouse.1 < b.y + b.h
    }
    fn hit(&mut self, a: Act, b: Bounds) {
        self.buttons.push((a, b));
        if self.focus == Some(a) && draw_focus(a) {
            self.shape(area(b.x - 3., b.y - 3., b.w + 6., b.h + 6.), 10., MINT, 1.5)
        }
    }
    fn button(&mut self, a: Act, b: Bounds, t: &str, fill: u32) {
        let on = self.hot(b);
        let ink = if fill == 0 {
            if on { SEL } else { CARD }
        } else if on {
            mix(fill, 0xffffff, 0.18)
        } else {
            fill
        };
        self.shape(
            b,
            9.,
            if self.down == Some(a) {
                mix(ink, 0, 0.18)
            } else {
                ink
            },
            0.,
        );
        if fill == 0 {
            self.shape(b, 9., if on { LILAC } else { 0x63587e }, 1.)
        }
        self.center(b, 15., if fill == 0 { TEXT } else { BG }, t);
        self.hit(a, b)
    }
    #[allow(dead_code)]
    fn button_gated(&mut self, a: Act, b: Bounds, t: &str, fill: u32, state: &GateState) {
        if *state == GateState::Ready {
            self.button(a, b, t, fill);
        } else {
            self.shape(b, 9., 0x242038, 0.);
            self.shape(b, 9., 0x443d5e, 1.);
            self.center(b, 15., DIM, t);
        }
    }
    #[allow(dead_code)]
    fn sky(&mut self, x: f32, y: f32, w: f32, h: f32, small: bool) {
        // A section through a night sky. Use one physical scanline per gradient band.
        let top = if small { 0x151329 } else { 0x19172e };
        for j in 0..h as i32 {
            let t = j as f32 / h;
            self.block(x, y + j as f32, w, 1.1, 0., mix(top, 0x59407b, t * t))
        }
        let mut seed = 173u32;
        for j in 0..(w * h / 430.) as usize {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let a = x + 6. + (seed >> 16) as f32 / 65536. * (w - 12.);
            let b = y + 5. + (seed & 65535) as f32 / 65536. * h * 0.73;
            if j % 13 == 7 {
                self.star(a, b, 3.8, if j % 2 == 0 { GOLD } else { 0xddd9ff })
            } else {
                self.dot(a, b, if j % 4 == 0 { 1. } else { 0.65 }, 0xa295c9)
            }
        }
        let cx = x + w * 0.74;
        let cy = y + h * 0.34;
        let r = h * 0.135;
        self.dot(cx, cy, r, GOLD);
        self.dot(
            cx - r * 0.27,
            cy - r * 0.2,
            r * 0.88,
            mix(top, 0x59407b, 0.1),
        );
        self.star(cx - r * 0.42, cy, 5., TEXT);
        for (layer, ink) in [0x786196, 0x493965, 0x251f40, 0x100f20]
            .into_iter()
            .enumerate()
        {
            let n = (w * self.z).ceil() as usize;
            for k in 0..n {
                let t = k as f32 / n as f32;
                let p = layer as f32;
                let d = h
                    * (0.38 - p * 0.086
                        + (t * 11. + p * 3.).sin() * 0.052
                        + (t * 19. + p * 2.).sin() * 0.031
                        + (t * 49.).sin() * 0.017 / (p + 1.));
                self.block(x + t * w, y + h - d, w / n as f32 + 0.35, d + 0.5, 0., ink)
            }
        }
        for j in 0..(w / 11.) as usize {
            let a = x + 8. + j as f32 * 10.5;
            let b = y + h * 0.919;
            if (a - x - w * 0.37).abs() < w * 0.12 {
                continue;
            }
            let s = (0.055 + 0.16 * ((j * 17 + 5) % 23) as f32 / 23.) * h;
            self.block(a - 0.6, b - s, 1.2, s, 0., BG);
            for n in 0..3 {
                for k in 0..9 {
                    let d = (k + 1) as f32 / 9. * s * 0.15;
                    self.block(
                        a - d,
                        b - s + n as f32 * s * 0.22 + k as f32 * s * 0.047,
                        2. * d,
                        s * 0.05 + 0.5,
                        0.,
                        BG,
                    );
                }
            }
        }
        let a = x + w * 0.36;
        let b = y + h * 0.91;
        self.dot(a, b - 8., 12., BG);
        self.dot(a + 2., b - 21., 9., BG);
        self.block(a - 5., b - 42., 5.5, 20., 2.75, BG);
        self.block(a + 3., b - 44., 5., 20., 2.5, BG);
        self.dot(a + 6., b - 22., 1.2, GOLD);
        self.dot(a - 10., b - 5., 3.2, 0xe2caed);
    }
    fn stamp(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        bytes: &[u8],
        cache: &'static std::sync::OnceLock<(usize, usize, Vec<u8>)>,
    ) {
        let (sw, sh, rgba) = cache.get_or_init(|| {
            let mut r = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .unwrap();
            let mut data = vec![0; r.output_buffer_size().unwrap()];
            let info = r.next_frame(&mut data).unwrap();
            assert_eq!(info.color_type, png::ColorType::Rgba);
            (info.width as usize, info.height as usize, data)
        });
        let (sw, sh) = (*sw, *sh);
        let ox = ((x + self.off.0) * self.z).round() as usize;
        let oy = ((y + self.off.1) * self.z).round() as usize;
        let dw = (w * self.z).round().max(1.) as usize;
        let dh = (w * self.z * sh as f32 / sw as f32).round().max(1.) as usize;
        for j in 0..dh {
            for i in 0..dw {
                let mut a = 0;
                let mut c = [0u32; 3];
                for u in 0..3 {
                    for v in 0..3 {
                        let k = 4
                            * ((6 * j + 2 * v + 1) * sh / (6 * dh) * sw
                                + (6 * i + 2 * u + 1) * sw / (6 * dw));
                        let alpha = rgba[k + 3] as u32;
                        for q in 0..3 {
                            c[q] += alpha * rgba[k + q] as u32;
                        }
                        a += alpha;
                    }
                }
                if a == 0 {
                    continue;
                }
                if ox + i < self.stride
                    && let Some(dst) = self.data.get_mut((oy + j) * self.stride + ox + i)
                {
                    let channel =
                        |k: usize| (c[k] + ((*dst >> (16 - 8 * k)) & 255) * (2295 - a)) / 2295;
                    *dst = (channel(0) << 16) | (channel(1) << 8) | channel(2);
                }
            }
        }
    }
    fn brand(&mut self, x: f32, y: f32, large: bool) {
        static MARK: std::sync::OnceLock<(usize, usize, Vec<u8>)> = std::sync::OnceLock::new();
        static WORD: std::sync::OnceLock<(usize, usize, Vec<u8>)> = std::sync::OnceLock::new();

        self.stamp(
            x,
            y,
            if large { 54. } else { 39. },
            include_bytes!("box.png"),
            &MARK,
        );
        self.stamp(
            x + if large { 64. } else { 48. },
            y + if large { 3. } else { 7. },
            if large { 109. } else { 92. },
            include_bytes!("word.png"),
            &WORD,
        );
    }
}

pub(super) fn branded_window() -> winit::window::WindowAttributes {
    let window = winit::window::Window::default_attributes();
    #[cfg(windows)]
    {
        use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
        let icon = |size| {
            winit::window::Icon::from_resource(1, Some(winit::dpi::PhysicalSize::new(size, size)))
                .ok()
        };
        window
            .with_window_icon(icon(24))
            .with_taskbar_icon(icon(48))
    }
    #[cfg(target_os = "linux")]
    {
        use winit::platform::{wayland::WindowAttributesExtWayland, x11::WindowAttributesExtX11};
        let mut reader = png::Decoder::new(std::io::Cursor::new(include_bytes!(
            "un-packagemanager.png"
        )))
        .read_info()
        .unwrap();
        let mut data = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut data).unwrap();
        let icon = winit::window::Icon::from_rgba(data, info.width, info.height).unwrap();
        let app = "un-packagemanager";
        let window = WindowAttributesExtWayland::with_name(window, app, app);
        WindowAttributesExtX11::with_name(window, app, app).with_window_icon(Some(icon))
    }
}
