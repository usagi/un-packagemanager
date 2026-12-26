use super::*;
use std::collections::HashMap;
use unuit_ui::software::Canvas;

pub struct Bitmap {
    w: usize,
    h: usize,
    data: Vec<u8>,
}
pub struct Art {
    pub shot: Option<Bitmap>,
    english: Option<Bitmap>,
}
fn decode(bytes: &[u8], icon: bool) -> Result<Bitmap> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info()?;
    let len = reader.output_buffer_size().context("PNG too large")?;
    ensure!(len <= 64 << 20, "PNG too large");
    let mut data = vec![0; len];
    let info = reader.next_frame(&mut data)?;
    ensure!(info.bit_depth == png::BitDepth::Eight, "8 bit PNG required");
    if info.color_type == png::ColorType::GrayscaleAlpha {
        data = data[..info.buffer_size()]
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect();
    } else {
        ensure!(info.color_type == png::ColorType::Rgba, "RGBA PNG required");
    }
    let (mut w, mut h) = (info.width as usize, info.height as usize);
    // Reduce the retained image once on the worker, before rasterizing small icons.
    let limit = if icon { 360 } else { 1920 };
    while w.max(h) > limit && w >= 2 && h >= 2 {
        let mut dst = 0;
        for y in 0..h / 2 {
            for x in 0..w / 2 {
                let p = (2 * y * w + 2 * x) * 4;
                for channel in 0..4 {
                    let k = p + channel;
                    data[dst] = ((data[k] as u16
                        + data[k + 4] as u16
                        + data[k + w * 4] as u16
                        + data[k + w * 4 + 4] as u16
                        + 2)
                        / 4) as u8;
                    dst += 1;
                }
            }
        }
        w /= 2;
        h /= 2;
    }
    data.truncate(w * h * 4);
    data.shrink_to_fit();
    Ok(Bitmap { w, h, data })
}
/// Average the covered source pixels, so that small icons stay clean.
pub fn fit(m: &Bitmap, px: usize, round: f32) -> Vec<u8> {
    let mut out = vec![0; px * px * 4];
    let solid = |x: usize, y: usize| m.data[(y * m.w + x) * 4 + 3] > 127;
    let columns = (0..m.w).filter(|x| (0..m.h).any(|y| solid(*x, y)));
    let rows = (0..m.h).filter(|y| (0..m.w).any(|x| solid(x, *y)));
    // Transparent margins are left out, so that a glow or outline meets the picture.
    let (l, r) = columns.fold((m.w, 0), |(a, b), v| (a.min(v), b.max(v + 1)));
    let (t, b) = rows.fold((m.h, 0), |(a, b), v| (a.min(v), b.max(v + 1)));
    if l >= r {
        return out;
    }
    let step = (r - l).max(b - t) as f32 / px as f32;
    let (ox, oy) = (((l + r) as f32 - step * px as f32) / 2., ((t + b) as f32 - step * px as f32) / 2.);
    let r = px as f32 * round;
    for y in 0..px {
        for x in 0..px {
            let mut sum = [0f32; 4];
            let mut n = 0f32;
            let taps = step.ceil().max(1.) as usize * 2;
            for j in 0..taps {
                for i in 0..taps {
                    let at = |k: usize, t: usize, o: f32| o + (k as f32 + (t as f32 + 0.5) / taps as f32) * step;
                    let (sx, sy) = (at(x, i, ox), at(y, j, oy));
                    n += 1.;
                    if sx < 0. || sy < 0. || sx >= m.w as f32 || sy >= m.h as f32 {
                        continue;
                    }
                    let k = (sy as usize * m.w + sx as usize) * 4;
                    let a = m.data[k + 3] as f32;
                    for c in 0..3 {
                        sum[c] += m.data[k + c] as f32 * a;
                    }
                    sum[3] += a;
                }
            }
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            let edge = |v: f32| (r - v).max(v - (px as f32 - r)).max(0.);
            let cover = (r + 0.5 - edge(cx).hypot(edge(cy))).clamp(0., 1.);
            let k = (y * px + x) * 4;
            if sum[3] > 0. {
                for c in 0..3 {
                    out[k + c] = (sum[c] / sum[3]).round() as u8;
                }
                out[k + 3] = (sum[3] / n * cover).round() as u8;
            }
        }
    }
    out
}
pub struct Shelf {
    pub entries: Vec<Listing>,
    pub art: HashMap<String, Art>,
    pub message: String,
    pub loading: bool,
    /// Icons of every listed product, with the digest they were loaded for.
    pub icons: HashMap<String, (String, Bitmap)>,
    fitted: std::cell::RefCell<Fitted>,
}
type Fitted = HashMap<(String, u32), std::rc::Rc<Vec<u8>>>;
impl Default for Shelf {
    fn default() -> Self {
        Self {
            entries: vec![],
            art: HashMap::new(),
            message: String::new(),
            loading: false,
            icons: HashMap::new(),
            fitted: Default::default(),
        }
    }
}
impl Shelf {
    pub fn title<'a>(&'a self, id: &'a str) -> &'a str {
        self.entries
            .iter()
            .find(|e| e.product.id == id)
            .map(|e| e.product.name.as_str())
            .unwrap_or(if id == portable::PRODUCT {
                "U.N. Virtual Eye Tracker"
            } else {
                id
            })
    }
    pub fn icon(&self, id: &str) -> Option<&Bitmap> {
        self.icons.get(id).map(|(_, b)| b)
    }
    pub fn add_icon(&mut self, id: String, digest: String, icon: Bitmap) {
        self.fitted.borrow_mut().clear();
        self.icons.insert(id, (digest, icon));
    }
    /// The icon at an exact pixel size with rounded corners.
    pub fn fitted(&self, id: &str, px: u32, round: f32) -> Option<std::rc::Rc<Vec<u8>>> {
        let icon = self.icon(id)?;
        let mut cache = self.fitted.borrow_mut();
        if cache.len() > 160 {
            cache.clear();
        }
        Some(cache.entry((id.to_owned(), px)).or_insert_with(|| fit(icon, px as usize, round).into()).clone())
    }
    pub fn shot(&self, id: &str) -> Option<&Bitmap> {
        let art = self.art.get(id)?;
        if !language::japanese() && art.english.is_some() {
            return art.english.as_ref();
        }
        art.shot.as_ref()
    }
}
/// The icon of one product, for a window without the catalog.
pub fn icon_of(base: &Path, id: &str) -> Option<Bitmap> {
    let store = Store::open(base).ok()?;
    let entry = store.cached().ok()?.into_iter().find(|e| e.product.id == id)?;
    let media = entry.product.media.iter().find(|m| m.role == "icon")?;
    decode(&store.image(&entry, media).ok()?, true).ok()
}
impl App {
    pub fn current(&self) -> Option<&Listing> {
        self.shelf.entries.get(self.product)
    }
    pub fn catalog_id(&self) -> &str {
        self.current().map_or("", |e| e.product.id.as_str())
    }
    pub fn browse(&mut self, i: usize) -> Result<()> {
        if self.shelf.entries.is_empty() {
            return Ok(());
        }
        self.product = i % self.shelf.entries.len();
        self.photo = false;
        // Typing in the search moves the choice too, and must go on.
        if self.focus != Some(Act::Search) {
            self.focus = None;
        }
        self.pressed = None;
        self.regions.clear();
        if self.shelf.shot(self.catalog_id()).is_none() {
            self.load_art();
        }
        if self.feed_state_for(self.catalog_id()) == FeedState::Ready {
            self.feed_id = self.catalog_id().to_owned();
            return Ok(());
        }
        self.feed_for(self.catalog_id().to_owned())
    }
    pub fn sync_catalog(&mut self, force: bool) -> Result<()> {
        if self.shelf.loading {
            return Ok(());
        }
        let base = self.base.clone();
        let proxy = self.proxy.clone();
        let network = self.bundled.is_none();
        std::thread::Builder::new().spawn(move || {
            let result = (|| -> Result<_> {
                let store = Store::open(&base)?;
                let cached = store.cached();
                if !network {
                    return cached;
                }
                if let Ok(c) = cached {
                    if !force && store.fresh() {
                        return Ok(c);
                    }
                    let _ = proxy.send_event(Completion::Catalog(Ok(c), false));
                }
                store.refresh()
            })();
            let _ = proxy.send_event(Completion::Catalog(
                result.map_err(|e| format!("{e:#}")),
                true,
            ));
        })?;
        self.shelf.loading = true;
        Ok(())
    }
    /// Load the icons that are missing or have changed.
    pub fn load_icons(&self) {
        let bundled = self.bundled.is_some();
        let wanted: Vec<_> = self
            .shelf
            .entries
            .iter()
            .filter(|e| !bundled || self.rows.iter().any(|r| r.product == e.product.id))
            .filter_map(|e| {
                let m = e.product.media.iter().find(|m| m.role == "icon")?;
                let known = self.shelf.icons.get(&e.product.id).is_some_and(|(d, _)| *d == m.sha256);
                (!known).then(|| (e.clone(), m.clone()))
            })
            .collect();
        if wanted.is_empty() {
            return;
        }
        let (base, proxy) = (self.base.clone(), self.proxy.clone());
        std::thread::spawn(move || {
            let Ok(store) = Store::open(&base) else { return };
            for (e, m) in wanted {
                // A missing icon is drawn as a letter; the app itself is unaffected.
                if let Ok(b) = store.image(&e, &m).and_then(|b| decode(&b, true)) {
                    let _ = proxy.send_event(Completion::Icon(e.product.id.clone(), m.sha256.clone(), b));
                }
            }
        });
    }
    pub fn load_art(&mut self) {
        let Some(e) = self.current().cloned() else {
            return;
        };
        let id = e.product.id.clone();
        self.shelf.art.retain(|key, _| key == &id);

        let proxy = self.proxy.clone();
        let base = self.base.clone();
        self.art_seq += 1;
        let seq = self.art_seq;
        std::thread::spawn(move || {
            let Ok(store) = Store::open(&base) else {
                return;
            };
            let mut error = None;
            let mut get = |role: &str, english: bool| {
                let m = e
                    .product
                    .media
                    .iter()
                    .find(|m| m.role == role && (!english || m.path.ends_with("-en.png")))?;
                match store.image(&e, m).and_then(|b| decode(&b, role == "icon")) {
                    Ok(b) => Some(b),
                    Err(e) => {
                        error = Some(crate::language::format(
                            crate::language::Msg::ImageLoadError,
                            &[("error", &e.to_string())],
                        ));
                        None
                    }
                }
            };
            let art = Art {
                shot: get("screenshot", false).or_else(|| get("cover", false)),
                english: get("screenshot", true).or_else(|| get("cover", true)),
            };
            let _ = proxy.send_event(Completion::Images(seq, id, art, error));
        });
    }
}
const PANEL: u32 = 0x19172e;
pub fn image(c: &mut Canvas, b: Bounds, m: &Bitmap, dpi: f32) {
    let factor = (b.w / m.w as f32).min(b.h / m.h as f32) * dpi;
    let w = (m.w as f32 * factor).round() as usize;
    let h = (m.h as f32 * factor).round() as usize;
    let x = (b.center().0 * dpi - w as f32 / 2.).round();
    let y = (b.center().1 * dpi - h as f32 / 2.).round();
    for j in 0..h {
        let base = ((2 * j + 1) * m.h / (2 * h)) * m.w;
        let pixel = |k: usize| {
            let p = 4 * (base + (2 * k + 1) * m.w / (2 * w));
            let a = m.data[p + 3] as u32;
            let channel = |n: usize, shift: usize| {
                ((m.data[p + n] as u32 * a + ((PANEL >> shift) & 255) * (255 - a)) / 255) << shift
            };
            channel(0, 16) | channel(1, 8) | channel(2, 0)
        };
        let mut k = 0;
        while k < w {
            let color = pixel(k);
            let first = k;
            k += 1;
            while k < w && pixel(k) == color {
                k += 1
            }
            c.rect(
                Bounds {
                    x: (x + first as f32) / dpi,
                    y: (y + j as f32) / dpi,
                    w: (k - first) as f32 / dpi,
                    h: 1. / dpi,
                },
                0.,
                color,
                0.,
            );
        }
    }
}
