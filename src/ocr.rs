//! Optional text recognition (OCR) for images and scanned PDFs, using the
//! OCR engine built into Windows 10/11 (Windows.Media.Ocr). It reads the
//! languages installed in Windows, needs no download and runs offline.

/// Image types read with OCR when the option is on.
pub const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "bmp", "tif", "tiff", "gif", "webp"];

/// Images smaller than this are icons or thumbnails: never worth reading.
pub const MIN_IMAGE_BYTES: u64 = 16 * 1024;

/// Pages of a scanned PDF read with OCR at most.
pub const MAX_PDF_PAGES: u32 = 30;

#[cfg(windows)]
mod imp {
    use std::cell::RefCell;
    use std::path::Path;
    use windows::core::HSTRING;
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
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
            // About 200 dpi on an A4 page: sharp enough for body text.
            let _ = opts.SetDestinationWidth(1700);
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
        let (w, h) = (decoder.OrientedPixelWidth().ok()?, decoder.OrientedPixelHeight().ok()?);
        let max = OcrEngine::MaxImageDimension().ok()?;
        let transform = BitmapTransform::new().ok()?;
        if w > max || h > max {
            let scale = max as f64 / w.max(h) as f64;
            transform.SetScaledWidth(((w as f64 * scale) as u32).max(1)).ok()?;
            transform.SetScaledHeight(((h as f64 * scale) as u32).max(1)).ok()?;
            transform.SetInterpolationMode(BitmapInterpolationMode::Fant).ok()?;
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
        Some(result.Text().ok()?.to_string())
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
