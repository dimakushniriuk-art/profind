//! File properties that are not in the name or the text: who wrote a
//! document, which camera took a photo and where, how long a song or video
//! lasts. Read when the content index visits a file, searched with
//! `autore:`, `fotocamera:`, `titolo:`, `durata:` and `gps:`.

use std::io::Read;
use std::path::Path;

#[derive(Default, Debug, Clone, PartialEq)]
pub struct FileMeta {
    /// Author, last editor, artist: everyone credited for the file.
    pub people: Vec<String>,
    pub title: Option<String>,
    /// "Canon EOS R6", "Apple iPhone 15 Pro".
    pub camera: Option<String>,
    /// Shooting date as written in the photo ("2024:05:01 18:22:10").
    pub taken: Option<String>,
    pub gps: Option<(f64, f64)>,
    pub duration_s: Option<u64>,
    pub album: Option<String>,
}

impl FileMeta {
    pub fn is_empty(&self) -> bool {
        *self == FileMeta::default()
    }

    /// One searchable line per property (also found by plain words).
    pub fn text(&self) -> String {
        let mut out = String::new();
        for p in &self.people {
            out.push_str(p);
            out.push('\n');
        }
        for v in [&self.title, &self.camera, &self.album, &self.taken].into_iter().flatten() {
            out.push_str(v);
            out.push('\n');
        }
        out
    }
}

const IMAGE: &[&str] = &["jpg", "jpeg", "tif", "tiff", "heic", "heif", "png", "webp", "avif", "dng", "cr2", "nef", "arw"];
const MEDIA: &[&str] = &["mp3", "flac", "wav", "ogg", "oga", "opus", "m4a", "m4b", "aac", "mp4", "m4v", "mov", "mkv", "webm"];
const OFFICE: &[&str] = &["docx", "docm", "xlsx", "xlsm", "pptx", "pptm", "odt", "ods", "odp"];

pub fn supported(ext: &str) -> bool {
    IMAGE.contains(&ext) || MEDIA.contains(&ext) || OFFICE.contains(&ext) || ext == "pdf"
}

pub fn read(path: &Path) -> Option<FileMeta> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    // Parsers of untrusted files must never take the app down.
    let p = path.to_path_buf();
    let m = std::panic::catch_unwind(move || {
        let e = ext.as_str();
        if IMAGE.contains(&e) {
            exif(&p)
        } else if MEDIA.contains(&e) {
            media(&p, e)
        } else if OFFICE.contains(&e) {
            office(&p, e)
        } else if e == "pdf" {
            pdf(&p)
        } else {
            None
        }
    })
    .ok()
    .flatten()?;
    (!m.is_empty()).then_some(m)
}

fn clean(s: &str) -> Option<String> {
    let s = s.trim_matches(|c: char| c.is_whitespace() || c == '"' || c == '\0').to_string();
    (!s.is_empty()).then_some(s)
}

fn exif(path: &Path) -> Option<FileMeta> {
    use exif::{In, Tag, Value};
    let mut f = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let ex = exif::Reader::new().read_from_container(&mut f).ok()?;
    let text = |t: Tag| ex.get_field(t, In::PRIMARY).and_then(|f| clean(&f.display_value().to_string()));
    let mut m = FileMeta::default();
    let make = text(Tag::Make).unwrap_or_default();
    let model = text(Tag::Model).unwrap_or_default();
    // Many cameras repeat the brand in the model ("Canon" + "Canon EOS R6").
    let camera = if model.to_lowercase().starts_with(&make.to_lowercase()) { model } else { format!("{make} {model}") };
    m.camera = clean(&camera);
    m.taken = text(Tag::DateTimeOriginal).or_else(|| text(Tag::DateTime));
    m.people.extend(text(Tag::Artist));
    m.title = text(Tag::ImageDescription);
    let coord = |v: Tag, r: Tag| -> Option<f64> {
        let f = ex.get_field(v, In::PRIMARY)?;
        let Value::Rational(ref parts) = f.value else { return None };
        let deg = parts.first()?.to_f64() + parts.get(1).map_or(0.0, |x| x.to_f64()) / 60.0 + parts.get(2).map_or(0.0, |x| x.to_f64()) / 3600.0;
        let neg = ex.get_field(r, In::PRIMARY).map(|f| f.display_value().to_string()).is_some_and(|s| s.contains('S') || s.contains('W'));
        deg.is_finite().then_some(if neg { -deg } else { deg })
    };
    if let (Some(lat), Some(lon)) = (coord(Tag::GPSLatitude, Tag::GPSLatitudeRef), coord(Tag::GPSLongitude, Tag::GPSLongitudeRef)) {
        if lat.abs() <= 90.0 && lon.abs() <= 180.0 && (lat, lon) != (0.0, 0.0) {
            m.gps = Some((lat, lon));
        }
    }
    Some(m)
}

fn media(path: &Path, ext: &str) -> Option<FileMeta> {
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::{MetadataOptions, StandardTagKey};
    use symphonia::core::probe::Hint;
    let file = std::fs::File::open(path).ok()?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(ext);
    let mut probed = symphonia::default::get_probe().format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default()).ok()?;
    let mut m = FileMeta::default();
    // Longest track: a video's audio and video tracks have about the same length.
    let secs = probed
        .format
        .tracks()
        .iter()
        .filter_map(|t| {
            let tb = t.codec_params.time_base?;
            let n = t.codec_params.n_frames?;
            Some(tb.calc_time(n).seconds)
        })
        .max();
    m.duration_s = secs.filter(|&s| s > 0);
    let mut take = |rev: &symphonia::core::meta::MetadataRevision| {
        for tag in rev.tags() {
            let v = tag.value.to_string();
            match tag.std_key {
                Some(StandardTagKey::Artist | StandardTagKey::AlbumArtist | StandardTagKey::Composer | StandardTagKey::Performer) => {
                    if let Some(v) = clean(&v) {
                        if !m.people.contains(&v) {
                            m.people.push(v);
                        }
                    }
                }
                Some(StandardTagKey::TrackTitle) => m.title = m.title.take().or_else(|| clean(&v)),
                Some(StandardTagKey::Album) => m.album = m.album.take().or_else(|| clean(&v)),
                _ => {}
            }
        }
    };
    if let Some(rev) = probed.metadata.get().as_ref().and_then(|md| md.current().cloned()) {
        take(&rev);
    }
    if let Some(rev) = probed.format.metadata().current().cloned() {
        take(&rev);
    }
    Some(m)
}

fn office(path: &Path, ext: &str) -> Option<FileMeta> {
    let f = std::fs::File::open(path).ok()?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(f)).ok()?;
    let part = if ext.starts_with('o') { "meta.xml" } else { "docProps/core.xml" };
    let mut xml = String::new();
    zip.by_name(part).ok()?.take(1 << 20).read_to_string(&mut xml).ok()?;
    let mut m = FileMeta::default();
    for tag in ["dc:creator", "cp:lastModifiedBy", "meta:initial-creator"] {
        if let Some(v) = element(&xml, tag).and_then(|v| clean(&v)) {
            if !m.people.contains(&v) {
                m.people.push(v);
            }
        }
    }
    m.title = element(&xml, "dc:title").and_then(|v| clean(&v));
    Some(m)
}

/// Text of the first `<tag ...>text</tag>`, with XML entities decoded.
fn element(xml: &str, tag: &str) -> Option<String> {
    let start = xml.find(&format!("<{tag}"))?;
    let open_end = start + xml[start..].find('>')? + 1;
    if xml[..open_end].ends_with("/>") {
        return None;
    }
    let close = open_end + xml[open_end..].find(&format!("</{tag}>"))?;
    let raw = &xml[open_end..close];
    Some(raw.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"))
}

fn pdf(path: &Path) -> Option<FileMeta> {
    let f = std::fs::File::open(path).ok()?;
    if f.metadata().ok()?.len() > 100 << 20 {
        return None;
    }
    let doc = lopdf::Document::load_from(std::io::BufReader::new(f)).ok()?;
    let info = doc.trailer.get(b"Info").ok()?;
    let dict = match info {
        lopdf::Object::Reference(id) => doc.get_dictionary(*id).ok()?,
        lopdf::Object::Dictionary(d) => d,
        _ => return None,
    };
    let get = |k: &[u8]| dict.get(k).ok().and_then(|o| o.as_str().ok()).map(pdf_string).and_then(|s| clean(&s));
    let mut m = FileMeta::default();
    m.people.extend(get(b"Author"));
    m.title = get(b"Title");
    Some(m)
}

/// PDF text strings are UTF-16BE with a byte-order mark, or PDFDocEncoding (≈ Latin-1).
fn pdf_string(b: &[u8]) -> String {
    if b.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = b[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else if let Ok(s) = std::str::from_utf8(b) {
        s.to_string()
    } else {
        b.iter().map(|&c| c as char).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn office_core_props() {
        let xml = r#"<cp:coreProperties><dc:title>Bilancio 2026</dc:title><dc:creator>Mario Rossi</dc:creator><cp:lastModifiedBy>Anna &amp; Co</cp:lastModifiedBy></cp:coreProperties>"#;
        assert_eq!(element(xml, "dc:creator").as_deref(), Some("Mario Rossi"));
        assert_eq!(element(xml, "cp:lastModifiedBy").as_deref(), Some("Anna & Co"));
        assert_eq!(element(xml, "dc:title").as_deref(), Some("Bilancio 2026"));
        assert_eq!(element(xml, "dc:subject"), None);
    }

    #[test]
    fn pdf_strings() {
        assert_eq!(pdf_string(&[0xFE, 0xFF, 0, b'M', 0, b'a']), "Ma");
        assert_eq!(pdf_string(b"Rossi"), "Rossi");
        assert_eq!(pdf_string(&[b'J', 0xE9]), "Jé");
    }
}
