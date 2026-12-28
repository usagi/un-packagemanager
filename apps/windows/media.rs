use super::*;
use std::collections::HashMap;
use unuit_ui::software::{Canvas, shrink_rgba};

pub struct Bitmap {
    w: usize,
    h: usize,
    data: Vec<u8>,
    /// The size drawn last, so that redrawing does not shrink again.
    scaled: std::cell::RefCell<Option<([usize; 2], Vec<u8>)>>,
}
pub enum Shot {
    Loading,
    Ready(Bitmap),
    Failed(String),
}
/// The pictures of the chosen product, small enough to stay in memory.
pub struct Art {
    id: String,
    list: Vec<Media>,
    pub shots: Vec<Shot>,
    /// The picture that is shown large, in its own size.
    large: Option<(usize, Bitmap)>,
}
impl Art {
    fn is_for(&self, e: &Listing, list: &[&Media]) -> bool {
        self.id == e.product.id && self.list.iter().map(|m| &m.sha256).eq(list.iter().map(|m| &m.sha256))
    }
    /// The best picture there is at the moment.
    pub fn largest(&self, i: usize) -> Option<&Bitmap> {
        match (&self.large, self.shots.get(i)) {
            (Some((at, b)), _) if *at == i => Some(b),
            (_, Some(Shot::Ready(b))) => Some(b),
            _ => None,
        }
    }
    pub fn alt(&self, i: usize) -> &str {
        let text = self.list.get(i).and_then(|m| m.alt.as_ref());
        text.map_or("", |t| if language::japanese() { &t.ja } else { &t.en })
    }
    /// The pictures that can be shown large.
    pub fn ready(&self) -> Vec<usize> {
        (0..self.shots.len()).filter(|i| matches!(self.shots[*i], Shot::Ready(_))).collect()
    }
}
/// The pictures to show in one language, in catalog order. An English picture stands in for the one
/// with the same name, or for the one right before it.
fn gallery(all: &[Media], japanese: bool) -> Vec<&Media> {
    let role = |r: &str| all.iter().filter(|m| m.role == r).collect::<Vec<_>>();
    let mut list = role("screenshot");
    if list.is_empty() {
        list = role("cover");
    }
    let english = |m: &Media| m.path.ends_with("-en.png");
    let named = |m: &Media| {
        let stem = m.path.trim_end_matches(".png");
        format!("{}-en.png", stem.strip_suffix("-ja").unwrap_or(stem))
    };
    let base: Vec<usize> = (0..list.len()).filter(|i| !english(list[*i])).collect();
    if base.is_empty() {
        return list;
    }
    let pick = |i: usize| {
        let by_name = list.iter().find(|m| m.path == named(list[i]));
        let next = list.get(i + 1).filter(|m| english(m) && !base.iter().any(|b| named(list[*b]) == m.path));
        *by_name.or(next).unwrap_or(&list[i])
    };
    base.iter().map(|i| if japanese { list[*i] } else { pick(*i) }).collect()
}
/// Icons are drawn small, pictures beside the text, and one picture at a time large.
const ICON: usize = 360;
const SMALL: usize = 760;
const LARGE: usize = 1920;
fn decode(bytes: &[u8], limit: usize) -> Result<Bitmap> {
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
    if w.max(h) > limit {
        let to = [w, h].map(|n| (n * limit / w.max(h)).max(1));
        data = shrink_rgba(&data, [w, h], to).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        [w, h] = to;
    }
    data.truncate(w * h * 4);
    data.shrink_to_fit();
    Ok(Bitmap { w, h, data, scaled: Default::default() })
}
impl Bitmap {
    pub fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }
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
    pub art: Option<Art>,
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
            art: None,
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
}
/// The icon of one product, for a window without the catalog.
pub fn icon_of(base: &Path, id: &str) -> Option<Bitmap> {
    let store = Store::open(base).ok()?;
    let entry = store.cached().ok()?.into_iter().find(|e| e.product.id == id)?;
    let media = entry.product.media.iter().find(|m| m.role == "icon")?;
    decode(&store.image(&entry, media).ok()?, ICON).ok()
}
impl App {
    pub fn current(&self) -> Option<&Listing> {
        self.shelf.entries.get(self.product)
    }
    /// The catalog entry the side panel is about.
    pub fn shown(&self) -> Option<&Listing> {
        use home::Pick;
        let id = match self.pick {
            Pick::New(i) => return self.shelf.entries.get(i),
            Pick::App(id) => &self.rows.iter().find(|r| r.id == id)?.product,
            Pick::Found(i) => &self.found.get(i)?.id,
        };
        self.shelf.entries.iter().find(|e| e.product.id == *id)
    }
    /// The page of the product that a link opens.
    pub fn link(&self, act: Act) -> Option<String> {
        let e = self.shown()?;
        let github = format!("https://github.com/{}", e.repo);
        let url = match act {
            Act::OpenUrlHomepage => e.product.homepage.clone().unwrap_or(github),
            Act::OpenUrlDownload => e.product.download_page().ok()?.unwrap_or(github + "/releases"),
            _ => return None,
        };
        https_url_ok(&url).then_some(url)
    }
    pub fn catalog_id(&self) -> &str {
        self.current().map_or("", |e| e.product.id.as_str())
    }
    pub fn browse(&mut self, i: usize) -> Result<()> {
        if self.shelf.entries.is_empty() {
            return Ok(());
        }
        if self.product != i % self.shelf.entries.len() {
            self.install_channel = Channel::Stable;
        }
        self.product = i % self.shelf.entries.len();
        self.close_photo();
        // Typing in the search moves the choice too, and must go on.
        if self.focus != Some(Act::Search) {
            self.focus = None;
        }
        self.pressed = None;
        self.regions.clear();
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
                if let Ok(b) = store.image(&e, &m).and_then(|b| decode(&b, ICON)) {
                    let _ = proxy.send_event(Completion::Icon(e.product.id.clone(), m.sha256.clone(), b));
                }
            }
        });
    }
    /// Get the pictures of the chosen product, once for each choice and language.
    pub fn load_art(&mut self) {
        if self.page != Page::Home || self.bundled.is_some() {
            return;
        }
        let Some(e) = self.shown() else { return };
        let list = gallery(&e.product.media, language::japanese());
        if self.shelf.art.as_ref().is_some_and(|a| a.is_for(e, &list)) {
            return;
        }
        let (e, list) = (e.clone(), list.into_iter().cloned().collect::<Vec<_>>());
        self.art_seq += 1;
        self.close_photo();
        let shots = list.iter().map(|_| Shot::Loading).collect();
        self.shelf.art = Some(Art { id: e.product.id.clone(), list: list.clone(), shots, large: None });
        if list.is_empty() {
            return;
        }
        let (base, proxy, seq) = (self.base.clone(), self.proxy.clone(), self.art_seq);
        std::thread::spawn(move || {
            for (i, m) in list.iter().enumerate() {
                let shot = Store::open(&base).and_then(|s| s.image(&e, m)).and_then(|b| decode(&b, SMALL));
                if proxy.send_event(Completion::Image(seq, i, shot.map_err(|e| format!("{e:#}")))).is_err() {
                    return;
                }
            }
        });
    }
    /// Show one picture large. The small one stands in until the whole one is read.
    pub fn open_photo(&mut self, i: usize) {
        let Some(e) = self.shown().cloned() else { return };
        let Some(art) = &mut self.shelf.art else { return };
        match art.shots.get(i) {
            Some(Shot::Ready(_)) => {}
            Some(Shot::Failed(error)) => {
                let text = language::format(language::Msg::ImageLoadError, &[("error", error)]);
                return self.record_notice(text);
            }
            _ => return,
        }
        art.large = None;
        if self.photo.replace(i).is_none() {
            // What is behind the picture takes no more keys.
            self.focus = self.focus.filter(|f| *f != Act::Search);
            let from = self.regions.iter().find(|(a, _)| *a == Act::Photo(i)).map(|r| r.1);
            self.photo_from = from.filter(|_| motion_allowed()).map(|b| (b, std::time::Instant::now()));
        }
        let m = art.list[i].clone();
        let (base, proxy, seq) = (self.base.clone(), self.proxy.clone(), self.art_seq);
        std::thread::spawn(move || {
            // The small picture stays when the file is gone in the meantime.
            if let Ok(b) = Store::open(&base).and_then(|s| s.image(&e, &m)).and_then(|b| decode(&b, LARGE)) {
                let _ = proxy.send_event(Completion::Large(seq, i, b));
            }
        });
    }
    pub fn step_photo(&mut self, next: bool) {
        let (Some(at), Some(art)) = (self.photo, &self.shelf.art) else { return };
        let ready = art.ready();
        let Some(k) = ready.iter().position(|i| *i == at) else { return };
        let n = ready.len();
        if n > 1 {
            self.open_photo(ready[(k + if next { 1 } else { n - 1 }) % n]);
        }
    }
    pub fn close_photo(&mut self) {
        self.photo = None;
        self.photo_from = None;
        self.photo_under = None;
        self.photo_at = None;
        if let Some(art) = &mut self.shelf.art {
            art.large = None;
        }
        self.shrink_font_scratch();
    }
    pub fn add_shot(&mut self, seq: u64, i: usize, shot: Result<Bitmap, String>) {
        if let Err(error) = &shot {
            let text = language::format(language::Msg::ImageLoadError, &[("error", error)]);
            // Every choice of the app tries again; once in the log is enough.
            if !self.history.contains(&text) {
                self.push_history(&text);
            }
        }
        if let Some(slot) = self.shelf.art.as_mut().filter(|_| seq == self.art_seq).and_then(|a| a.shots.get_mut(i)) {
            *slot = shot.map_or_else(Shot::Failed, Shot::Ready);
        }
    }
    pub fn add_large(&mut self, seq: u64, i: usize, large: Bitmap) {
        if let Some(art) = self.shelf.art.as_mut().filter(|_| seq == self.art_seq && self.photo == Some(i)) {
            art.large = Some((i, large));
        }
    }
    /// Pictures that could not be read are asked for again.
    pub fn retry_art(&mut self) {
        if self.shelf.art.as_ref().is_some_and(|a| a.shots.iter().any(|s| matches!(s, Shot::Failed(_)))) {
            self.shelf.art = None;
        }
    }
}
/// How long a picture takes to reach its full size.
const GROWTH: f32 = 0.18;
/// How far the picture has grown, from 0 to 1.
pub fn growth(since: std::time::Instant) -> f32 {
    let t = (since.elapsed().as_secs_f32() / GROWTH).min(1.);
    1. - (1. - t).powi(3)
}
/// The card for pictures of these sizes in a window, and the part of it for the picture. All pictures
/// of an app share it, so that the buttons stay in place from one to the next.
pub fn card(w: f32, h: f32, sizes: impl Iterator<Item = (f32, f32)>) -> (Bounds, Bounds) {
    const PAD: f32 = 10.;
    const BAR: f32 = 64.;
    // A low or narrow window has no room to spare.
    let room = if w < 900. || h < 620. { (w - 32. - 2. * PAD, h - 28. - PAD - BAR) } else { (w * 0.68, h * 0.69) };
    let (mut pw, mut ph) = (0f32, 0f32);
    for (iw, ih) in sizes {
        let s = (room.0 / iw).min(room.1 / ih);
        (pw, ph) = (pw.max(iw * s), ph.max(ih * s));
    }
    // The name and the buttons need some width under a tall picture.
    let cw = (pw + 2. * PAD).max(560.).min(w - 32.);
    let ch = PAD + ph + BAR;
    let (x, y) = ((w - cw) * 0.5, (h - ch) * 0.5);
    (Bounds { x, y, w: cw, h: ch }, Bounds { x: x + PAD, y: y + PAD, w: cw - 2. * PAD, h: ph })
}
/// Where a picture goes when it is drawn whole and centred in `b`.
fn place(b: Bounds, m: &Bitmap, dpi: f32) -> (Bounds, [usize; 2]) {
    let factor = (b.w / m.w as f32).min(b.h / m.h as f32) * dpi;
    let [w, h] = [m.w, m.h].map(|n| (n as f32 * factor).round().max(1.) as usize);
    let at = |mid: f32, n: usize| (mid * dpi - n as f32 / 2.).round() / dpi;
    (Bounds { x: at(b.center().0, w), y: at(b.center().1, h), w: w as f32 / dpi, h: h as f32 / dpi }, [w, h])
}
/// The same place as `image`, from the nearest pixels. Quick enough for every frame of a movement.
pub fn moving_image(page: &mut [u32], stride: usize, dpi: f32, b: Bounds, m: &Bitmap) {
    let (dst, [w, h]) = place(b, m, dpi);
    let (left, top) = ((dst.x * dpi).round() as isize, (dst.y * dpi).round() as isize);
    let columns: Vec<_> = (0..w)
        .filter_map(|x| {
            let to = left.checked_add_unsigned(x)?.try_into().ok().filter(|x: &usize| *x < stride)?;
            Some((to, x * m.w / w * 4))
        })
        .collect();
    for y in 0..h {
        let Ok(to) = usize::try_from(top + y as isize) else { continue };
        let Some(row) = page.get_mut(to * stride..(to + 1) * stride) else { break };
        let from = &m.data[y * m.h / h * m.w * 4..][..m.w * 4];
        for (x, k) in &columns {
            let p = &from[*k..*k + 4];
            let ink = u32::from_be_bytes([0, p[0], p[1], p[2]]);
            row[*x] = if p[3] == 255 { ink } else { paint::mix(row[*x], ink, p[3] as f32 / 255.) };
        }
    }
}
/// Draw a picture whole and centred in `b`. Returns where it is.
pub fn image(c: &mut Canvas, b: Bounds, m: &Bitmap) -> Bounds {
    let (dst, [w, h]) = place(b, m, c.scale());
    if w >= m.w || h >= m.h {
        let _ = c.blit_rgba(&m.data, m.w, m.h, dst, 255);
        return dst;
    }
    let mut scaled = m.scaled.borrow_mut();
    if scaled.as_ref().is_none_or(|(size, _)| *size != [w, h]) {
        *scaled = shrink_rgba(&m.data, [m.w, m.h], [w, h]).ok().map(|d| ([w, h], d));
    }
    if let Some((_, data)) = &*scaled {
        let _ = c.blit_rgba(data, w, h, dst, 255);
    }
    dst
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_image_lands_where_the_still_one_does() {
        let data = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [9, 9, 9, 0]].concat();
        let m = Bitmap { w: 2, h: 2, data, scaled: Default::default() };
        let mut page = vec![1u32; 12 * 10];
        moving_image(&mut page, 12, 2., Bounds { x: 1., y: 1., w: 4., h: 3. }, &m);
        // Six pixels square, centred in the eight by six pixels from (2, 2).
        let at = |x: usize, y: usize| page[y * 12 + x];
        assert_eq!([at(3, 2), at(8, 2), at(3, 7), at(8, 7)], [0xff0000, 0xff00, 0xff, 1]);
        assert_eq!([at(2, 2), at(9, 2), at(3, 1), at(3, 8)], [1; 4]);
        // Parts outside of the page are left out.
        for (x, y) in [(-3., -2.), (4., 3.), (90., 90.), (-90., -90.)] {
            moving_image(&mut page, 12, 2., Bounds { x, y, w: 4., h: 3. }, &m);
        }
    }
    #[test]
    fn card_fits_every_window() {
        let sizes = [(1600., 1000.), (558., 950.), (4096., 1.), (1., 4096.), (1200., 630.)];
        for (w, h) in [(760., 520.), (899., 700.), (1180., 760.), (1500., 619.), (2560., 1400.)] {
            for n in 1..=sizes.len() {
                for list in [&sizes[..n], &sizes[n - 1..n]] {
                    let (c, p) = card(w, h, list.iter().copied());
                    assert!(c.x >= 14. && c.y >= 12. && c.right() <= w - 14. && c.bottom() <= h - 12., "{w} {h} {c:?}");
                    assert!(p.x > c.x && p.y > c.y && p.right() < c.right() && p.bottom() < c.bottom() - 50.);
                }
            }
        }
    }
    #[test]
    fn pictures_follow_the_language() {
        let list = |names: &[&str]| -> Vec<Media> {
            let one = |n: &&str| {
                let (role, path) = n.split_once(':').unwrap_or(("screenshot", n));
                serde_json::json!({ "role": role, "path": path, "sha256": "", "credit": "", "license": "", "usage": [] })
            };
            serde_json::from_value(names.iter().map(one).collect()).unwrap()
        };
        let check = |names: &[&str], ja: &[&str], en: &[&str]| {
            let all = list(names);
            for (japanese, want) in [(true, ja), (false, en)] {
                let got: Vec<_> = gallery(&all, japanese).into_iter().map(|m| m.path.as_str()).collect();
                assert_eq!(got, want, "{names:?} {japanese}");
            }
        };
        check(&["icon:i.png"], &[], &[]);
        check(&["a.png", "b.png", "a-en.png", "b-en.png"], &["a.png", "b.png"], &["a-en.png", "b-en.png"]);
        check(&["a-ja.png", "a-en.png", "b.png"], &["a-ja.png", "b.png"], &["a-en.png", "b.png"]);
        // Only a picture right before an English one of another name is replaced by it.
        check(&["a.png", "view-en.png", "b.png"], &["a.png", "b.png"], &["view-en.png", "b.png"]);
        check(&["a.png", "b.png", "a-en.png"], &["a.png", "b.png"], &["a-en.png", "b.png"]);
        check(&["a-en.png"], &["a-en.png"], &["a-en.png"]);
        // A cover stands in where there are no screenshots.
        check(&["cover:c.png", "a.png"], &["a.png"], &["a.png"]);
        check(&["cover:c.png", "cover:c-en.png"], &["c.png"], &["c-en.png"]);
    }
}
