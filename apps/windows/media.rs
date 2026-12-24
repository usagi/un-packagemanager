use super::*;
use std::collections::HashMap;
use un_packagemanager::{catalog::Entry as Listing, store::Store};
use unuit_ui::software::Canvas;

pub struct Bitmap {
    w: usize,
    h: usize,
    data: Vec<u8>,
}
pub struct Art {
    pub icon: Option<Bitmap>,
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
    let limit = if icon { 180 } else { 1920 };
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
pub struct Shelf {
    pub entries: Vec<Listing>,
    pub art: HashMap<String, Art>,
    pub message: String,
    pub loading: bool,
}
impl Default for Shelf {
    fn default() -> Self {
        Self {
            entries: vec![],
            art: HashMap::new(),
            message: String::new(),
            loading: false,
        }
    }
}
impl Shelf {
    pub fn message(&self) -> &str {
        if !self.message.is_empty() {
            return &self.message;
        }
        match (self.entries.is_empty(), self.loading) {
            (true, true) => crate::language::msg(crate::language::Msg::MediaLoadingCatalog),
            (true, false) => {
                crate::language::msg(crate::language::Msg::MediaNoProductsAreCurrentlyListed)
            }
            (false, true) => crate::language::msg(crate::language::Msg::MediaShowingCachedData),
            (false, false) => "",
        }
    }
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
        self.art.get(id)?.icon.as_ref()
    }
    pub fn shot(&self, id: &str) -> Option<&Bitmap> {
        let art = self.art.get(id)?;
        if !language::japanese() && art.english.is_some() {
            return art.english.as_ref();
        }
        art.shot.as_ref()
    }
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
        self.focus = None;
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
    pub fn browse_step(&mut self, next: bool) {
        let len = self.shelf.entries.len();
        if len < 2 {
            return;
        }
        if let Err(e) = self.browse(self.product + if next { 1 } else { len - 1 }) {
            self.notice = e.to_string()
        }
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
    pub fn load_art(&mut self) {
        let Some(e) = self.current().cloned() else {
            return;
        };
        let id = e.product.id.clone();
        self.shelf.art.retain(|key, a| {
            a.shot = None;
            key != &id
        });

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
                icon: get("icon", false),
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
