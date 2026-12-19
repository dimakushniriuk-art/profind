//! Previews for the side panel and Quick Look: Windows Shell thumbnails
//! (the same images Explorer shows, for photos, PDFs, videos, Office files…),
//! the start of text files, and file details. Work happens on a background
//! thread; the UI asks again on the next frame until the preview is ready.

use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

/// What the preview panel shows: pictures (a photo, a thumbnail or the
/// pages of a PDF, top to bottom) or text, both scrollable and zoomable.
/// Shrinks an image that is larger than the graphics card accepts. egui
/// stops the whole program on such a texture (a very tall PDF page, a huge
/// thumbnail), so every texture goes through here first.
pub fn fit_texture(img: egui::ColorImage, max: usize) -> egui::ColorImage {
    let [w, h] = img.resolution();
    if w == 0 || h == 0 {
        return egui::ColorImage::new([1, 1], vec![egui::Color32::TRANSPARENT]);
    }
    let max = max.max(1);
    if w <= max && h <= max {
        return img;
    }
    let k = max as f64 / w.max(h) as f64;
    let nw = ((w as f64 * k) as usize).clamp(1, max);
    let nh = ((h as f64 * k) as usize).clamp(1, max);
    let mut px = Vec::with_capacity(nw * nh);
    for y in 0..nh {
        let sy = (y * h / nh).min(h - 1);
        for x in 0..nw {
            let sx = (x * w / nw).min(w - 1);
            px.push(img.pixels()[sy * w + sx]);
        }
    }
    egui::ColorImage::new([nw, nh], px)
}

/// `ctx.load_texture`, made safe for any image size.
pub fn load_texture(ctx: &egui::Context, name: impl Into<String>, img: egui::ColorImage, opts: egui::TextureOptions) -> egui::TextureHandle {
    let max = ctx.input(|i| i.max_texture_side).max(1024);
    ctx.load_texture(name, fit_texture(img, max), opts)
}

pub struct Preview {
    pub pages: Vec<egui::ColorImage>,
    pub text: Option<String>,
    /// Monospaced text (code, CSV, logs) rather than prose (Word, PDF text).
    pub mono: bool,
    /// More pages exist than were rendered.
    pub truncated: bool,
    /// Only the first page of a PDF, shown while the rest is rendered.
    partial: bool,
    /// Code colours, Markdown, tables, audio/video (see `rich`).
    pub rich: crate::rich::Rich,
    /// An Office file whose pages are being made: show "preparing", not
    /// its bare text (the pages follow in a moment).
    pub loading: bool,
    /// Lowercase text of each rendered PDF page, to open on the page where
    /// the searched word is.
    pub page_text: Vec<String>,
}

impl Preview {
    /// Every rendered page whose text contains one of `terms` (lowercase).
    pub fn pages_with(&self, terms: &[String]) -> Vec<usize> {
        if terms.is_empty() {
            return Vec::new();
        }
        self.page_text.iter().take(self.pages.len()).enumerate().filter(|(_, t)| terms.iter().any(|w| !w.is_empty() && t.contains(w.as_str()))).map(|(i, _)| i).collect()
    }

    /// First rendered page whose text contains one of `terms` (lowercase).
    pub fn page_with(&self, terms: &[String]) -> Option<usize> {
        if terms.is_empty() {
            return None;
        }
        self.page_text.iter().take(self.pages.len()).position(|t| terms.iter().any(|w| !w.is_empty() && t.contains(w.as_str())))
    }
}

/// PDF pages rendered at most, and their width in pixels.
const PDF_PAGES: u32 = 15;
const PDF_WIDTH: u32 = 1000;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    path: String,
    big: bool,
}

enum Msg {
    /// The item on screen: render it fully, first.
    Show(Key),
    /// Its neighbours: render them quickly (first PDF page) in idle time,
    /// so moving through the results shows them at once.
    Prefetch(Vec<Key>),
}

/// Previews kept in memory.
const CACHE: usize = 32;
/// Previews kept in memory at most (PDF pages are big): 160 MB.
const BUDGET: usize = 160 << 20;

#[derive(Default)]
struct Cache {
    map: HashMap<Key, Arc<Preview>>,
    order: VecDeque<Key>,
    bytes: usize,
}

fn weight(p: &Preview) -> usize {
    p.pages.iter().map(|i| i.width() * i.height() * 4).sum::<usize>() + p.text.as_ref().map_or(0, |t| t.len())
}

impl Cache {
    fn insert(&mut self, k: Key, p: Preview) {
        self.order.retain(|o| o != &k);
        if let Some(old) = self.map.remove(&k) {
            self.bytes -= weight(&old);
        }
        self.bytes += weight(&p);
        self.order.push_back(k.clone());
        self.map.insert(k, Arc::new(p));
        // Oldest out first; the newest always stays.
        while self.order.len() > 1 && (self.order.len() > CACHE || self.bytes > BUDGET) {
            if let Some(old) = self.order.pop_front() {
                if let Some(p) = self.map.remove(&old) {
                    self.bytes -= weight(&p);
                }
            }
        }
    }

    fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
        self.bytes = 0;
    }
}

pub struct Previewer {
    tx: Sender<Msg>,
    done: Arc<Mutex<Cache>>,
    asked: Mutex<Option<Key>>,
    prefetched: Mutex<Vec<String>>,
}

const TEXT_EXTS: &[&str] = &[
    "txt", "md", "log", "csv", "tsv", "json", "xml", "yml", "yaml", "toml", "ini", "cfg", "rs", "js", "ts", "tsx", "jsx",
    "py", "c", "h", "cpp", "hpp", "cs", "java", "go", "html", "css", "scss", "sql", "sh", "ps1", "bat", "cmd", "php",
    "rb", "kt", "swift", "lua", "dart", "vue", "tex", "bas", "vbs", "reg", "srt",
];

fn px(k: &Key) -> u32 {
    if k.big { 1600 } else { 1200 }
}

impl Previewer {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = channel::<Msg>();
        let done: Arc<Mutex<Cache>> = Arc::default();
        let out = done.clone();
        std::thread::spawn(move || {
            #[cfg(windows)]
            unsafe {
                use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let mut want: Option<Key> = None;
            let mut queue: VecDeque<Key> = VecDeque::new();
            let take = |m: Msg, want: &mut Option<Key>, queue: &mut VecDeque<Key>| match m {
                Msg::Show(k) => *want = Some(k),
                Msg::Prefetch(v) => *queue = v.into(),
            };
            loop {
                // Wait only when there is nothing to do.
                if want.is_none() && queue.is_empty() {
                    match rx.recv() {
                        Ok(m) => take(m, &mut want, &mut queue),
                        Err(_) => return,
                    }
                }
                while let Ok(m) = rx.try_recv() {
                    take(m, &mut want, &mut queue);
                }
                let cached = |k: &Key| out.lock().map.get(k).map(|p| p.partial);
                if let Some(key) = want.take() {
                    match cached(&key) {
                        Some(false) => continue,
                        None => {
                            // First page right away, the rest after.
                            let quick = build(&key.path, px(&key), 1);
                            let more = quick.partial;
                            out.lock().insert(key.clone(), quick);
                            ctx.request_repaint();
                            if !more {
                                continue;
                            }
                            // The user moved on: do not render pages nobody sees.
                            if let Ok(m) = rx.try_recv() {
                                take(m, &mut want, &mut queue);
                                if want.as_ref().is_some_and(|w| w != &key) {
                                    continue;
                                }
                            }
                        }
                        Some(true) => {}
                    }
                    let full = build(&key.path, px(&key), PDF_PAGES);
                    out.lock().insert(key, full);
                    ctx.request_repaint();
                } else if let Some(key) = queue.pop_front() {
                    if cached(&key).is_none() {
                        let p = build(&key.path, px(&key), 1);
                        out.lock().insert(key, p);
                    }
                }
            }
        });
        Previewer { tx, done, asked: Mutex::new(None), prefetched: Mutex::default() }
    }

    /// Returns the preview if ready (perhaps only its first page while the
    /// rest renders); otherwise requests it and returns None.
    pub fn get(&self, path: &str, big: bool) -> Option<Arc<Preview>> {
        let key = Key { path: path.to_string(), big };
        let found = self.done.lock().map.get(&key).cloned();
        if found.as_ref().is_some_and(|p| !p.partial) {
            return found;
        }
        let mut asked = self.asked.lock();
        if asked.as_ref() != Some(&key) {
            *asked = Some(key.clone());
            let _ = self.tx.send(Msg::Show(key));
        }
        found
    }

    /// Prepares previews of these items (nearest first) in the background.
    /// A handle that empties the cache, for trimming memory while hidden.
    pub fn trimmer(&self) -> impl Fn() + Send + 'static {
        let done = self.done.clone();
        move || done.lock().clear()
    }

    /// Drops this file's preview so it is drawn again (e.g. CAD layers changed).
    pub fn forget(&self, path: &str) {
        let mut c = self.done.lock();
        let keys: Vec<Key> = c.map.keys().filter(|k| k.path == path).cloned().collect();
        for k in keys {
            if let Some(p) = c.map.remove(&k) {
                c.bytes -= weight(&p);
            }
            c.order.retain(|o| o != &k);
        }
        *self.asked.lock() = None;
    }

    pub fn prefetch(&self, paths: Vec<String>) {
        let mut last = self.prefetched.lock();
        if *last == paths {
            return;
        }
        *last = paths.clone();
        let _ = self.tx.send(Msg::Prefetch(paths.into_iter().map(|path| Key { path, big: false }).collect()));
    }
}

/// A damaged file can make a reader library panic. Caught here, so the
/// preview thread keeps running: the file just shows no preview.
fn build(path: &str, px: u32, pdf_pages_max: u32) -> Preview {
    std::panic::catch_unwind(|| build_inner(path, px, pdf_pages_max)).unwrap_or_else(|_| {
        crate::log::error(&format!("preview failed: {path}"));
        Preview { pages: Vec::new(), text: None, mono: false, truncated: false, partial: false, rich: Default::default(), page_text: Vec::new(), loading: false }
    })
}

fn build_inner(path: &str, px: u32, pdf_pages_max: u32) -> Preview {
    let meta = std::fs::metadata(path).ok();
    let ext = std::path::Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut out = Preview { pages: Vec::new(), text: None, mono: false, truncated: false, partial: false, rich: Default::default(), page_text: Vec::new(), loading: false };
    let Some(meta) = meta else { return out };
    if meta.is_dir() {
        // A folder: its contents, folders first.
        let mut names: Vec<(bool, String)> = std::fs::read_dir(path)
            .map(|rd| rd.flatten().take(2000).map(|e| (!e.path().is_dir(), e.file_name().to_string_lossy().into_owned())).collect())
            .unwrap_or_default();
        names.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase())));
        out.text = Some(names.into_iter().map(|(file, n)| if file { n } else { format!("{n}\\") }).collect::<Vec<_>>().join("\n"));
        return out;
    }
    // Office files: the PDF made by Office or LibreOffice, shown like a PDF.
    // The quick pass uses it only if it is ready; the full pass makes it.
    let mut pdf_path = (ext == "pdf").then(|| path.to_string());
    let office = crate::docpdf::enabled() && crate::docpdf::EXTS.contains(&ext.as_str());
    if office {
        let src = std::path::Path::new(path);
        let made = if pdf_pages_max > 1 { crate::docpdf::convert(src) } else { crate::docpdf::ready(src) };
        pdf_path = made.map(|p| p.to_string_lossy().into_owned());
        if pdf_path.is_none() && pdf_pages_max == 1 {
            // Not made yet: wait for the pages instead of flashing the text first.
            out.loading = true;
            out.partial = true;
            return out;
        }
    }
    if let Some(pdf) = pdf_path.as_deref() {
        let (pages, more) = pdf_pages(pdf, pdf_pages_max);
        if !pages.is_empty() {
            // Page texts only for the full render (not the quick first page).
            if pdf_pages_max > 1 {
                out.page_text = pdf_page_text(pdf);
            }
            out.pages = pages;
            out.truncated = more;
            out.partial = more && pdf_pages_max < PDF_PAGES;
            return out;
        }
    }
    use crate::rich;
    let e = ext.as_str();
    if matches!(e, "csv" | "tsv") {
        if let Some(r) = rich::csv_table(path, e) {
            out.rich = r;
            return out;
        }
    }
    if matches!(e, "mdb" | "accdb") {
        if let Some(r) = rich::access_tables(path) {
            out.rich = r;
            return out;
        }
    }
    if e == "svg" {
        if let Some(img) = rich::svg(path, px) {
            out.pages.push(img);
            return out;
        }
    }
    if rich::FONT_EXTS.contains(&e) {
        if let Some(img) = rich::font_sample(path) {
            out.pages.push(img);
            return out;
        }
    }
    if rich::MODEL_EXTS.contains(&e) {
        if let Some(img) = rich::model(path, px) {
            out.pages.push(img);
            return out;
        }
    }
    if rich::AUDIO_EXTS.contains(&e) || rich::VIDEO_EXTS.contains(&e) {
        let video = rich::VIDEO_EXTS.contains(&e);
        let seconds = crate::metadata::read(std::path::Path::new(path)).and_then(|m| m.duration_s);
        out.rich = rich::Rich::Media { video, seconds };
        // The poster frame (video) or cover (audio) from Windows, if any.
        if let Some(img) = thumbnail(path, px) {
            out.pages.push(img);
        }
        return out;
    }
    if crate::plugins::for_extension(e).is_some() {
        if let Some(t) = crate::plugins::extract(std::path::Path::new(path)) {
            out.text = Some(t);
            return out;
        }
    }
    if TEXT_EXTS.contains(&e) || e == "dat" || e == "markdown" {
        if let Some(t) = read_text(path) {
            if matches!(e, "md" | "markdown") {
                out.rich = rich::Rich::Markdown;
                out.mono = false;
            } else {
                out.mono = true;
                if rich::CODE_EXTS.contains(&e) {
                    if let Some(r) = rich::highlight(&t, e) {
                        out.rich = r;
                    }
                }
            }
            out.text = Some(t);
            return out;
        }
    }
    if crate::cad::EXTS.contains(&e) {
        if let Some(img) = crate::cad::render(path, px) {
            out.pages.push(img);
            return out;
        }
    }
    if matches!(ext.as_str(), "docx" | "docm" | "odt" | "pptx" | "pptm" | "odp" | "xlsx" | "xlsm" | "ods" | "rtf" | "eml" | "msg" | "zip" | "7z") {
        if let Some(t) = crate::extract::extract(std::path::Path::new(path), false).filter(|t| !t.trim().is_empty()) {
            out.text = Some(t);
            // The text now; the pages once Office has made the PDF.
            out.partial = office && pdf_pages_max == 1;
            return out;
        }
    }
    if office && pdf_pages_max == 1 {
        out.partial = true;
    }
    if let Some(img) = thumbnail(path, px) {
        out.pages.push(img);
    }
    out
}

fn read_text(path: &str) -> Option<String> {
    use std::io::Read;
    let mut buf = vec![0u8; 512 * 1024];
    let n = std::fs::File::open(path).ok()?.read(&mut buf).ok()?;
    buf.truncate(n);
    if buf.iter().take(1024).filter(|b| **b == 0).count() > 2 {
        return None; // binary
    }
    Some(String::from_utf8_lossy(&buf).replace('\r', "").replace('\t', "    "))
}

#[cfg(windows)]
pub(crate) fn thumbnail(path: &str, px: u32) -> Option<egui::ColorImage> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, DIB_RGB_COLORS,
    };
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK};

    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let hbm = factory.GetImage(SIZE { cx: px as i32, cy: px as i32 }, SIIGBF_BIGGERSIZEOK).ok()?;
        let mut bm = BITMAP::default();
        GetObjectW(hbm.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _));
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w <= 0 || h <= 0 {
            let _ = DeleteObject(hbm.into());
            return None;
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let dc = CreateCompatibleDC(None);
        let lines = GetDIBits(dc, hbm, 0, h as u32, Some(pixels.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        let _ = DeleteObject(hbm.into());
        if lines == 0 {
            return None;
        }
        // BGRA (premultiplied) -> RGBA. Bitmaps without alpha report 0 everywhere.
        let has_alpha = pixels.chunks_exact(4).any(|p| p[3] != 0);
        for p in pixels.chunks_exact_mut(4) {
            p.swap(0, 2);
            if !has_alpha {
                p[3] = 255;
            }
        }
        Some(egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &pixels))
    }
}

/// Development fallback: decode common image formats directly.
#[cfg(not(windows))]
pub(crate) fn thumbnail(path: &str, px: u32) -> Option<egui::ColorImage> {
    let img = image::open(path).ok()?.thumbnail(px, px).to_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw()))
}

/// Renders the first pages of a PDF with the PDF engine built into Windows.
#[cfg(windows)]
pub(crate) fn pdf_pages(path: &str, max: u32) -> (Vec<egui::ColorImage>, bool) {
    use windows::core::HSTRING;
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Storage::StorageFile;
    use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};

    let render = || -> windows::core::Result<(Vec<egui::ColorImage>, bool)> {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.join()?;
        let doc = PdfDocument::LoadFromFileAsync(&file)?.join()?;
        let count = doc.PageCount()?;
        let mut pages = Vec::new();
        for i in 0..count.min(max) {
            let page = doc.GetPage(i)?;
            let stream = InMemoryRandomAccessStream::new()?;
            let opts = PdfPageRenderOptions::new()?;
            opts.SetDestinationWidth(PDF_WIDTH)?;
            page.RenderWithOptionsToStreamAsync(&stream, &opts)?.join()?;
            let size = stream.Size()? as u32;
            let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
            reader.LoadAsync(size)?.join()?;
            let mut png = vec![0u8; size as usize];
            reader.ReadBytes(&mut png)?;
            if let Ok(img) = image::load_from_memory(&png) {
                let img = img.to_rgba8();
                let (w, h) = img.dimensions();
                pages.push(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw()));
            }
        }
        Ok((pages, count > max))
    };
    // In a short-lived thread of its own (multithreaded apartment): the
    // preview thread is single-threaded (STA) and lives until Scovo closes, and
    // the PDF engine's objects left there made the process end with an error
    // (0xc000000d) when closing. Waiting on async WinRT calls from an STA is
    // also not allowed.
    std::thread::scope(|s| {
        s.spawn(|| {
            use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
            let inited = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            let out = render().unwrap_or_default();
            if inited {
                unsafe { CoUninitialize() };
            }
            out
        })
        .join()
        .unwrap_or_default()
    })
}

/// Lowercase text of each PDF page (empty if the PDF cannot be read).
fn pdf_page_text(path: &str) -> Vec<String> {
    let Ok(bytes) = std::fs::read(path) else { return Vec::new() };
    std::panic::catch_unwind(move || pdf_extract::extract_text_from_mem_by_pages(&bytes).ok())
        .ok()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .take(PDF_PAGES as usize)
        .map(|t| t.to_lowercase())
        .collect()
}

#[cfg(not(windows))]
pub(crate) fn pdf_pages(_: &str, _: u32) -> (Vec<egui::ColorImage>, bool) {
    (Vec::new(), false)
}
