//! The real Windows icons for files and folders, the same ones Explorer
//! shows (from the user's installed apps: Acrobat, Word, VS Code…).
//! Icons are read once per file type on a background thread and kept as
//! textures; programs, shortcuts and .ico files get their own icon.

use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

/// Extensions whose icon belongs to each file, not to the type.
const OWN_ICON: &[&str] = &["exe", "lnk", "ico", "url", "msc", "cpl", "scr", "appref-ms"];

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    /// "<folder>", an extension ("pdf"), or a full path for OWN_ICON files.
    id: String,
    big: bool,
}

static ICONS: std::sync::OnceLock<Icons> = std::sync::OnceLock::new();

/// Starts the icon loader (once, with the UI context).
pub fn init(ctx: egui::Context) {
    let _ = ICONS.set(Icons::new(ctx));
}

/// The system icon for `path`, if loaded (see [`Icons::get`]).
pub fn get(path: &str, is_dir: bool, big: bool) -> Option<egui::TextureHandle> {
    ICONS.get()?.get(path, is_dir, big)
}

pub struct Icons {
    tx: Option<Sender<(Key, String)>>,
    done: Arc<Mutex<HashMap<Key, Option<egui::TextureHandle>>>>,
    asked: Mutex<HashSet<Key>>,
}

impl Icons {
    pub fn new(ctx: egui::Context) -> Self {
        let done: Arc<Mutex<HashMap<Key, Option<egui::TextureHandle>>>> = Arc::default();
        if !cfg!(windows) {
            return Icons { tx: None, done, asked: Mutex::default() };
        }
        let (tx, rx) = channel::<(Key, String)>();
        let out = done.clone();
        std::thread::spawn(move || {
            #[cfg(windows)]
            unsafe {
                use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            while let Ok((key, path)) = rx.recv() {
                let image = load(&key.id, &path, key.big);
                let tex = image.map(|img| crate::preview::load_texture(&ctx, format!("icon:{}:{}", key.id, key.big), img, egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear))));
                out.lock().insert(key, tex);
                ctx.request_repaint();
            }
        });
        Icons { tx: Some(tx), done, asked: Mutex::default() }
    }

    /// The system icon for this file or folder if loaded; otherwise asks for
    /// it and returns None (the caller draws a placeholder for now).
    pub fn get(&self, path: &str, is_dir: bool, big: bool) -> Option<egui::TextureHandle> {
        let tx = self.tx.as_ref()?;
        let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
        let ext = if is_dir { String::new() } else { name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default() };
        let id = if is_dir {
            "<folder>".to_string()
        } else if OWN_ICON.contains(&ext.as_str()) {
            path.to_string()
        } else {
            ext
        };
        let key = Key { id, big };
        if let Some(t) = self.done.lock().get(&key) {
            return t.clone();
        }
        let mut asked = self.asked.lock();
        if asked.len() > 4000 {
            // Many programs browsed: start over rather than grow forever.
            asked.clear();
            self.done.lock().retain(|k, _| !k.id.contains('\\'));
        }
        if asked.insert(key.clone()) {
            let _ = tx.send((key, path.to_string()));
        }
        None
    }
}

/// Small icons are 48 px (sharp at 150% scaling), big ones 256 px.
#[cfg(windows)]
fn load(id: &str, path: &str, big: bool) -> Option<egui::ColorImage> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES};
    use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
    use windows::Win32::UI::Shell::{SHGetFileInfoW, SHGetImageList, SHFILEINFOW, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES, SHIL_EXTRALARGE, SHIL_JUMBO};
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;

    unsafe {
        let mut info = SHFILEINFOW::default();
        let own = id.contains(['\\', '/']) && std::path::Path::new(path).exists();
        let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
        // Type icons come from the registry by a made-up name, so no file is touched.
        let (name, attrs, flags) = if id == "<folder>" {
            ("folder".to_string(), FILE_ATTRIBUTE_DIRECTORY, SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES)
        } else if own {
            (path.to_string(), FILE_FLAGS_AND_ATTRIBUTES(0), SHGFI_SYSICONINDEX)
        } else {
            (format!("file.{ext}"), FILE_ATTRIBUTE_NORMAL, SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES)
        };
        let ok = SHGetFileInfoW(&HSTRING::from(name), attrs, Some(&mut info), std::mem::size_of::<SHFILEINFOW>() as u32, flags);
        if ok == 0 {
            return None;
        }
        let list: IImageList = SHGetImageList(if big { SHIL_JUMBO } else { SHIL_EXTRALARGE } as i32).ok()?;
        let icon = list.GetIcon(info.iIcon, ILD_TRANSPARENT.0).ok()?;
        let image = icon_to_image(icon);
        let _ = DestroyIcon(icon);
        let image = image?;
        // Jumbo lists hold small icons padded with transparency in a corner
        // for types without a 256 px picture: crop to the visible part.
        Some(if big { crop_padding(image) } else { image })
    }
}

#[cfg(windows)]
unsafe fn icon_to_image(icon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Option<egui::ColorImage> {
    use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP};
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    let mut ii = ICONINFO::default();
    GetIconInfo(icon, &mut ii).ok()?;
    let read = |hbm: HBITMAP| -> Option<(i32, i32, Vec<u8>)> {
        if hbm.is_invalid() {
            return None;
        }
        let mut bm = BITMAP::default();
        GetObjectW(hbm.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _));
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w <= 0 || h <= 0 {
            return None;
        }
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = CreateCompatibleDC(None);
        let lines = GetDIBits(dc, hbm, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        (lines != 0).then_some((w, h, px))
    };
    let color = read(ii.hbmColor);
    let mask = read(ii.hbmMask);
    let _ = DeleteObject(ii.hbmColor.into());
    let _ = DeleteObject(ii.hbmMask.into());
    let (w, h, mut px) = color?;
    let has_alpha = px.chunks_exact(4).any(|p| p[3] != 0);
    for (i, p) in px.chunks_exact_mut(4).enumerate() {
        p.swap(0, 2); // BGRA -> RGBA
        if !has_alpha {
            // Old-style icon: transparency comes from the mask (white = clear).
            let opaque = mask.as_ref().is_none_or(|(mw, _, m)| {
                let (x, y) = (i as i32 % w, i as i32 / w);
                let j = ((y * mw + x) * 4) as usize;
                m.get(j).is_none_or(|v| *v == 0)
            });
            p[3] = if opaque { 255 } else { 0 };
        }
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px))
}

#[cfg(windows)]
fn crop_padding(img: egui::ColorImage) -> egui::ColorImage {
    let [w, h] = img.resolution();
    let px = img.pixels();
    let (mut x1, mut y1) = (0, 0);
    for y in 0..h {
        for x in 0..w {
            if px[y * w + x].a() > 8 {
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    // Only crop when the picture sits small in the top-left corner.
    let side = x1.max(y1);
    if side == 0 || side * 2 > w {
        return img;
    }
    let mut out = Vec::with_capacity(side * side);
    for y in 0..side {
        out.extend_from_slice(&px[y * w..y * w + side]);
    }
    egui::ColorImage::new([side, side], out)
}

#[cfg(not(windows))]
fn load(_: &str, _: &str, _: bool) -> Option<egui::ColorImage> {
    None
}
