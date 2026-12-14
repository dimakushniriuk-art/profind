//! Previews for the side panel and Quick Look: Windows Shell thumbnails
//! (the same images Explorer shows, for photos, PDFs, videos, Office files…),
//! the start of text files, and file details. Work happens on a background
//! thread; the UI asks again on the next frame until the preview is ready.

use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

/// What the preview panel shows: pictures (a photo, a thumbnail or the
/// pages of a PDF, top to bottom) or text, both scrollable and zoomable.
pub struct Preview {
    pub pages: Vec<egui::ColorImage>,
    pub text: Option<String>,
    /// Monospaced text (code, CSV, logs) rather than prose (Word, PDF text).
    pub mono: bool,
    /// More pages exist than were rendered.
    pub truncated: bool,
}

/// PDF pages rendered at most, and their width in pixels.
const PDF_PAGES: u32 = 15;
const PDF_WIDTH: u32 = 1000;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    path: String,
    big: bool,
}

pub struct Previewer {
    tx: Sender<Key>,
    done: Arc<Mutex<HashMap<Key, Arc<Preview>>>>,
    asked: Mutex<Option<Key>>,
}

const TEXT_EXTS: &[&str] = &[
    "txt", "md", "log", "csv", "tsv", "json", "xml", "yml", "yaml", "toml", "ini", "cfg", "rs", "js", "ts", "tsx", "jsx",
    "py", "c", "h", "cpp", "hpp", "cs", "java", "go", "html", "css", "scss", "sql", "sh", "ps1", "bat", "cmd", "php",
    "rb", "kt", "swift", "lua", "dart", "vue", "tex", "bas", "vbs", "reg", "srt",
];

impl Previewer {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = channel::<Key>();
        let done: Arc<Mutex<HashMap<Key, Arc<Preview>>>> = Arc::default();
        let out = done.clone();
        std::thread::spawn(move || {
            #[cfg(windows)]
            unsafe {
                use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            while let Ok(mut key) = rx.recv() {
                // Skip to the newest request when the user moves quickly.
                while let Ok(k) = rx.try_recv() {
                    key = k;
                }
                if out.lock().contains_key(&key) {
                    continue;
                }
                let p = build(&key.path, if key.big { 1600 } else { 1200 });
                let mut map = out.lock();
                if map.len() > 6 {
                    map.clear();
                }
                map.insert(key, Arc::new(p));
                drop(map);
                ctx.request_repaint();
            }
        });
        Previewer { tx, done, asked: Mutex::new(None) }
    }

    /// Returns the preview if ready; otherwise requests it and returns None.
    pub fn get(&self, path: &str, big: bool) -> Option<Arc<Preview>> {
        let key = Key { path: path.to_string(), big };
        if let Some(p) = self.done.lock().get(&key) {
            return Some(p.clone());
        }
        let mut asked = self.asked.lock();
        if asked.as_ref() != Some(&key) {
            *asked = Some(key.clone());
            let _ = self.tx.send(key);
        }
        None
    }
}

fn build(path: &str, px: u32) -> Preview {
    let meta = std::fs::metadata(path).ok();
    let ext = std::path::Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut out = Preview { pages: Vec::new(), text: None, mono: false, truncated: false };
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
    if ext == "pdf" {
        let (pages, more) = pdf_pages(path);
        if !pages.is_empty() {
            out.pages = pages;
            out.truncated = more;
            return out;
        }
    }
    if TEXT_EXTS.contains(&ext.as_str()) || ext == "dat" {
        if let Some(t) = read_text(path) {
            out.text = Some(t);
            out.mono = true;
            return out;
        }
    }
    if matches!(ext.as_str(), "docx" | "docm" | "odt" | "pptx" | "pptm" | "odp" | "xlsx" | "xlsm" | "ods" | "rtf") {
        if let Some(t) = crate::extract::extract(std::path::Path::new(path), false).filter(|t| !t.trim().is_empty()) {
            out.text = Some(t);
            return out;
        }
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
fn thumbnail(path: &str, px: u32) -> Option<egui::ColorImage> {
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
fn thumbnail(path: &str, px: u32) -> Option<egui::ColorImage> {
    let img = image::open(path).ok()?.thumbnail(px, px).to_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw()))
}

/// Renders the first pages of a PDF with the PDF engine built into Windows.
#[cfg(windows)]
fn pdf_pages(path: &str) -> (Vec<egui::ColorImage>, bool) {
    use windows::core::HSTRING;
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Storage::StorageFile;
    use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};

    let render = || -> windows::core::Result<(Vec<egui::ColorImage>, bool)> {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.join()?;
        let doc = PdfDocument::LoadFromFileAsync(&file)?.join()?;
        let count = doc.PageCount()?;
        let mut pages = Vec::new();
        for i in 0..count.min(PDF_PAGES) {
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
        Ok((pages, count > PDF_PAGES))
    };
    render().unwrap_or_default()
}

#[cfg(not(windows))]
fn pdf_pages(_: &str) -> (Vec<egui::ColorImage>, bool) {
    (Vec::new(), false)
}
