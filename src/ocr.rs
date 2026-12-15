//! Optional text recognition (OCR) for images and scanned PDFs, using the
//! OCR engine built into Windows 10/11 (Windows.Media.Ocr). It reads the
//! languages installed in Windows, needs no download and runs offline.

/// Image types read with OCR when the option is on.
pub const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "bmp", "tif", "tiff", "gif", "webp"];

/// Images smaller than this are icons or thumbnails: never worth reading.
pub const MIN_IMAGE_BYTES: u64 = 16 * 1024;

/// Pages of a scanned PDF read with OCR at most.
pub const MAX_PDF_PAGES: u32 = 300;

#[cfg(windows)]
mod imp {
    use std::cell::RefCell;
    use std::path::Path;
    use windows::core::HSTRING;
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapRotation, BitmapTransform, ColorManagementMode,
        ExifOrientationMode, SoftwareBitmap,
    };
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::{FileAccessMode, StorageFile};
    use windows::Storage::Streams::{IRandomAccessStream, InMemoryRandomAccessStream};
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    thread_local! {
        static ENGINE: RefCell<Option<Option<OcrEngine>>> = const { RefCell::new(None) };
    }

    /// One OCR engine per thread, in the user's Windows languages.
    fn engine() -> Option<OcrEngine> {
        ENGINE.with(|e| {
            e.borrow_mut()
                .get_or_insert_with(|| {
                    // Safe to call more than once; WinRT needs it on this thread.
                    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                    OcrEngine::TryCreateFromUserProfileLanguages().ok()
                })
                .clone()
        })
    }

    /// True if Windows has an OCR language available.
    pub fn available() -> bool {
        engine().is_some()
    }

    pub fn image(path: &Path) -> Option<String> {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path)).ok()?.join().ok()?;
        let stream = file.OpenAsync(FileAccessMode::Read).ok()?.join().ok()?;
        recognize(&stream)
    }

    pub fn pdf(path: &Path) -> Option<String> {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path)).ok()?.join().ok()?;
        let doc = PdfDocument::LoadFromFileAsync(&file).ok()?.join().ok()?;
        let pages = doc.PageCount().ok()?.min(super::MAX_PDF_PAGES);
        let mut out = String::new();
        for i in 0..pages {
            let Ok(page) = doc.GetPage(i) else { continue };
            let stream = InMemoryRandomAccessStream::new().ok()?;
            let opts = PdfPageRenderOptions::new().ok()?;
            // About 300 dpi on an A4 page, the resolution OCR is tuned for;
            // landscape pages get the same dpi on their short side.
            let size = page.Size().ok()?;
            let target = if size.Width > size.Height { 3508 } else { 2480 };
            let _ = opts.SetDestinationWidth(target);
            if page.RenderWithOptionsToStreamAsync(&stream, &opts).ok()?.join().is_err() {
                continue;
            }
            if let Some(text) = recognize(&stream.cast().ok()?) {
                out.push_str(&text);
                out.push('\n');
            }
        }
        Some(out)
    }

    fn recognize(stream: &IRandomAccessStream) -> Option<String> {
        let engine = engine()?;
        let decoder = BitmapDecoder::CreateAsync(stream).ok()?.join().ok()?;
        let text = recognize_rotated(&engine, &decoder, BitmapRotation::None)?;
        // Few words: the page may be sideways (scanned rotated). Try the
        // two quarter turns and keep whatever reads best.
        if words(&text) >= 8 {
            return Some(text);
        }
        let mut best = text;
        for rot in [BitmapRotation::Clockwise90Degrees, BitmapRotation::Clockwise270Degrees] {
            if let Some(t) = recognize_rotated(&engine, &decoder, rot) {
                if words(&t) > words(&best) {
                    best = t;
                }
            }
        }
        Some(best)
    }

    fn words(t: &str) -> usize {
        t.split_whitespace().filter(|w| w.chars().filter(|c| c.is_alphanumeric()).count() >= 2).count()
    }

    fn recognize_rotated(engine: &OcrEngine, decoder: &BitmapDecoder, rot: BitmapRotation) -> Option<String> {
        let (w, h) = (decoder.OrientedPixelWidth().ok()?, decoder.OrientedPixelHeight().ok()?);
        let max = OcrEngine::MaxImageDimension().ok()?;
        let transform = BitmapTransform::new().ok()?;
        // Shrink what is too big for the engine; enlarge small pictures
        // (screenshots, photos of receipts) so letters are tall enough.
        let long = w.max(h).max(1);
        let scale = if long > max {
            max as f64 / long as f64
        } else if long < 1600 {
            (2.0f64).min(max as f64 / long as f64)
        } else {
            1.0
        };
        if scale != 1.0 {
            transform.SetScaledWidth(((w as f64 * scale) as u32).max(1)).ok()?;
            transform.SetScaledHeight(((h as f64 * scale) as u32).max(1)).ok()?;
            transform.SetInterpolationMode(BitmapInterpolationMode::Fant).ok()?;
        }
        if rot != BitmapRotation::None {
            transform.SetRotation(rot).ok()?;
        }
        let bitmap: SoftwareBitmap = decoder
            .GetSoftwareBitmapTransformedAsync(
                BitmapPixelFormat::Bgra8,
                BitmapAlphaMode::Premultiplied,
                &transform,
                ExifOrientationMode::RespectExifOrientation,
                ColorManagementMode::DoNotColorManage,
            )
            .ok()?
            .join()
            .ok()?;
        let result = engine.RecognizeAsync(&bitmap).ok()?.join().ok()?;
        // One line per recognised line keeps phrases together for search.
        let mut out = String::new();
        for line in result.Lines().ok()? {
            out.push_str(&line.Text().ok()?.to_string());
            out.push('\n');
        }
        Some(out)
    }

    use windows::core::Interface;
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;
    pub fn available() -> bool {
        false
    }
    pub fn image(_: &Path) -> Option<String> {
        None
    }
    pub fn pdf(_: &Path) -> Option<String> {
        None
    }
}

pub use imp::{available, image, pdf};

pub fn is_image(ext: &str) -> bool {
    IMAGE_EXTS.contains(&ext)
}
