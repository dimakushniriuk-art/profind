//! Text extraction for the content index: plain text and code, PDF,
//! Office Open XML (docx, xlsx, pptx) and OpenDocument (odt, ods, odp).

use std::io::Read;

/// Most text kept per file; enough for search, keeps the index small.
pub const MAX_CHARS: usize = 1 << 20;

pub const TEXT_EXTS: &[&str] = &[
    "txt", "md", "markdown", "log", "csv", "tsv", "json", "xml", "yml", "yaml", "toml", "ini", "cfg", "conf", "rs", "js",
    "ts", "tsx", "jsx", "py", "c", "h", "cpp", "hpp", "cs", "java", "go", "html", "htm", "css", "scss", "sql", "sh",
    "ps1", "bat", "cmd", "php", "rb", "kt", "swift", "lua", "dart", "vue", "tex", "rtf", "srt",
];
pub const DOC_EXTS: &[&str] = &["pdf", "docx", "docm", "xlsx", "xlsm", "pptx", "pptm", "odt", "ods", "odp"];

pub fn supported(ext: &str, ocr: bool) -> bool {
    TEXT_EXTS.contains(&ext) || DOC_EXTS.contains(&ext) || (ocr && crate::ocr::is_image(ext))
}

/// Extracts searchable text, or None if the file cannot be read. With `ocr`,
/// images and PDFs without a text layer (scans) are read with Windows OCR.
pub fn extract(path: &std::path::Path, ocr: bool) -> Option<String> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let text = match ext.as_str() {
        "pdf" => {
            let text = pdf(path).unwrap_or_default();
            if ocr && text.trim().len() < 32 {
                crate::ocr::pdf(path).unwrap_or(text)
            } else {
                text
            }
        }
        e if ocr && crate::ocr::is_image(e) => crate::ocr::image(path)?,
        "docx" | "docm" => zip_xml(path, |n| n == "word/document.xml" || n.starts_with("word/header") || n.starts_with("word/footer"))?,
        "xlsx" | "xlsm" => zip_xml(path, |n| n == "xl/sharedStrings.xml")?,
        "pptx" | "pptm" => zip_xml(path, |n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"))?,
        "odt" | "ods" | "odp" => zip_xml(path, |n| n == "content.xml")?,
        e if TEXT_EXTS.contains(&e) => plain(path)?,
        _ => return None,
    };
    let mut text = text;
    if text.len() > MAX_CHARS {
        let mut end = MAX_CHARS;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    Some(text)
}

fn plain(path: &std::path::Path) -> Option<String> {
    let mut buf = Vec::new();
    std::fs::File::open(path).ok()?.take(4 * MAX_CHARS as u64).read_to_end(&mut buf).ok()?;
    // UTF-16 with byte-order mark (common for Windows text files).
    if buf.len() >= 2 && (buf[0..2] == [0xFF, 0xFE] || buf[0..2] == [0xFE, 0xFF]) {
        let le = buf[0] == 0xFF;
        let units: Vec<u16> = buf[2..]
            .chunks_exact(2)
            .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        return Some(String::from_utf16_lossy(&units));
    }
    if buf.iter().take(4096).filter(|b| **b == 0).count() > 4 {
        return None; // binary file with a text extension
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn pdf(path: &std::path::Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    // The PDF parser can panic on malformed files; never let that take the app down.
    std::panic::catch_unwind(move || pdf_extract::extract_text_from_mem(&bytes).ok()).ok().flatten()
}

/// Reads the XML parts of a zip-based document and returns their text.
fn zip_xml(path: &std::path::Path, want: impl Fn(&str) -> bool) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file)).ok()?;
    let mut names: Vec<String> = zip.file_names().flatten().map(|n| n.into_owned()).filter(|n| want(n)).collect();
    names.sort_by_key(|n| (n.len(), n.clone())); // slide2 before slide10
    let mut out = String::new();
    for name in names {
        let mut xml = String::new();
        let Ok(mut f) = zip.by_name(&name) else { continue };
        if f.size() > 64 << 20 || f.read_to_string(&mut xml).is_err() {
            continue;
        }
        xml_text(&xml, &mut out);
        if out.len() > MAX_CHARS {
            break;
        }
    }
    Some(out)
}

/// Appends the text content of an XML document, with a newline after each
/// paragraph-like element.
pub fn xml_text(xml: &str, out: &mut String) {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Text(t)) => out.push_str(t.as_ref()),
            Ok(Event::GeneralRef(r)) => {
                // &amp; &lt; &#233; … inside text
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    out.push(c);
                } else {
                    out.push_str(match r.as_ref() {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "quot" => "\"",
                        "apos" => "'",
                        _ => "",
                    });
                }
            }
            Ok(Event::End(e)) => {
                let n = e.local_name();
                if matches!(n.as_ref(), "p" | "si" | "h" | "tr") {
                    out.push('\n');
                } else if matches!(n.as_ref(), "tc" | "table-cell") {
                    out.push('\t');
                }
            }
            Ok(Event::Empty(e)) => {
                if matches!(e.local_name().as_ref(), "tab" | "s") {
                    out.push(' ');
                } else if matches!(e.local_name().as_ref(), "br" | "line-break") {
                    out.push('\n');
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reads_docx_and_text() {
        let dir = std::env::temp_dir().join(format!("pf-extract-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let docx = dir.join("contratto.docx");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&docx).unwrap());
            z.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(br#"<w:document xmlns:w="x"><w:body><w:p><w:r><w:t>Contratto di locazione</w:t></w:r></w:p><w:p><w:r><w:t>Canone &amp; spese</w:t></w:r></w:p></w:body></w:document>"#).unwrap();
            z.finish().unwrap();
        }
        let t = extract(&docx, false).unwrap();
        assert!(t.contains("Contratto di locazione\n"), "{t}");
        assert!(t.contains("Canone & spese"), "{t}");

        let txt = dir.join("note.txt");
        std::fs::write(&txt, "ciao mondo").unwrap();
        assert_eq!(extract(&txt, false).unwrap(), "ciao mondo");
        let utf16 = dir.join("w.txt");
        let mut b = vec![0xFF, 0xFE];
        b.extend("òk".encode_utf16().flat_map(|u| u.to_le_bytes()));
        std::fs::write(&utf16, b).unwrap();
        assert_eq!(extract(&utf16, false).unwrap(), "òk");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
