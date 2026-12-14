//! Previews for the side panel and Quick Look: Windows Shell thumbnails
//! (the same images Explorer shows, for photos, PDFs, videos, Office files…),
//! the start of text files, and file details. Work happens on a background
//! thread; the UI asks again on the next frame until the preview is ready.

use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

pub struct Preview {
    pub image: Option<egui::ColorImage>,
    pub text: Option<String>,
    pub created: Option<i64>,
    pub modified: Option<i64>,
    pub size: Option<u64>,
}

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
    "rb", "kt", "swift", "lua", "dart", "vue", "tex",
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
                let p = build(&key.path, if key.big { 1024 } else { 320 });
                let mut map = out.lock();
                if map.len() > 48 {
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
    let ms = |t: std::io::Result<std::time::SystemTime>| {
        t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64)
    };
    let ext = std::path::Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let is_file = meta.as_ref().is_some_and(|m| m.is_file());
    let text = if is_file && TEXT_EXTS.contains(&ext.as_str()) { read_text(path) } else { None };
    Preview {
        image: if text.is_some() { None } else { thumbnail(path, px) },
        text,
        created: meta.as_ref().and_then(|m| ms(m.created())),
        modified: meta.as_ref().and_then(|m| ms(m.modified())),
        size: meta.as_ref().filter(|m| m.is_file()).map(|m| m.len()),
    }
}

fn read_text(path: &str) -> Option<String> {
    use std::io::Read;
    let mut buf = vec![0u8; 16 * 1024];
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
