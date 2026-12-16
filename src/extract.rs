//! Text extraction for the content index: plain text and code, PDF,
//! Office Open XML (docx, xlsx, pptx), OpenDocument (odt, ods, odp),
//! archives (zip, 7z: names and the text of the files inside) and e-mail
//! (eml, Outlook msg, Outlook pst mailboxes).

use mail_parser::MimeHeaders;
use std::io::Read;

/// Most text kept per file; enough for search, keeps the index small.
pub const MAX_CHARS: usize = 1 << 20;

pub const TEXT_EXTS: &[&str] = &[
    "txt", "md", "markdown", "log", "csv", "tsv", "json", "xml", "yml", "yaml", "toml", "ini", "cfg", "conf", "rs", "js",
    "ts", "tsx", "jsx", "py", "c", "h", "cpp", "hpp", "cs", "java", "go", "html", "htm", "css", "scss", "sql", "sh",
    "ps1", "bat", "cmd", "php", "rb", "kt", "swift", "lua", "dart", "vue", "tex", "rtf", "srt",
];
pub const DOC_EXTS: &[&str] = &["pdf", "docx", "docm", "xlsx", "xlsm", "pptx", "pptm", "odt", "ods", "odp", "epub"];
pub const ARCHIVE_EXTS: &[&str] = &["zip", "7z"];
pub const MAIL_EXTS: &[&str] = &["eml", "msg", "pst"];

/// A mailbox holds years of mail: it may keep more text than one document.
const MAX_MAILBOX_CHARS: usize = 16 * MAX_CHARS;
/// Files inside an archive larger than this are listed by name only.
const MAX_INNER_BYTES: u64 = 32 << 20;

pub fn supported(ext: &str, ocr: bool) -> bool {
    crate::plugins::for_extension(ext).is_some()
        || TEXT_EXTS.contains(&ext)
        || DOC_EXTS.contains(&ext)
        || ARCHIVE_EXTS.contains(&ext)
        || MAIL_EXTS.contains(&ext)
        || (ocr && crate::ocr::is_image(ext))
}

/// Extracts searchable text, or None if the file cannot be read. With `ocr`,
/// images and PDFs without a text layer (scans) are read with Windows OCR.
pub fn extract(path: &std::path::Path, ocr: bool) -> Option<String> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let text = match ext.as_str() {
        // A plugin for the extension comes first: the user added it on purpose.
        e if crate::plugins::for_extension(e).is_some() => crate::plugins::extract(path)?,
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
        "zip" => archive_zip(std::io::BufReader::new(std::fs::File::open(path).ok()?), 0)?,
        "7z" => archive_7z(path)?,
        "eml" => eml(&std::fs::read(path).ok()?)?,
        "msg" => msg(std::fs::File::open(path).ok()?)?,
        "pst" => pst(path)?,
        "epub" => epub(std::io::BufReader::new(std::fs::File::open(path).ok()?))?,
        "html" | "htm" | "xhtml" => crate::markup::html_text(&plain(path)?),
        "rtf" => crate::markup::rtf_text(&plain(path)?),
        "md" | "markdown" => crate::markup::md_text(&plain(path)?),
        e if TEXT_EXTS.contains(&e) => plain(path)?,
        _ => return None,
    };
    let max = if ext == "pst" { MAX_MAILBOX_CHARS } else { MAX_CHARS };
    let mut text = text;
    if text.len() > max {
        let mut end = max;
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
    zip_xml_from(std::io::BufReader::new(file), want)
}

fn zip_xml_from<R: Read + std::io::Seek>(reader: R, want: impl Fn(&str) -> bool) -> Option<String> {
    let mut zip = zip::ZipArchive::new(reader).ok()?;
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

/// Text of an e-book: its chapters (XHTML files inside the zip) in the
/// reading order of the book's spine, or by name when there is none.
fn epub<R: Read + std::io::Seek>(reader: R) -> Option<String> {
    let mut zip = zip::ZipArchive::new(reader).ok()?;
    let mut pages: Vec<String> = zip.file_names().flatten().map(|n| n.into_owned()).filter(|n| n.ends_with(".xhtml") || n.ends_with(".html") || n.ends_with(".htm")).collect();
    pages.sort_by_key(|n| (n.len(), n.clone()));
    let mut read = |name: &str| -> Option<String> {
        let mut f = zip.by_name(name).ok()?;
        if f.size() > 64 << 20 {
            return None;
        }
        let mut s = String::new();
        f.read_to_string(&mut s).ok()?;
        Some(s)
    };
    let mut order = Vec::new();
    // META-INF/container.xml names the .opf file; its spine lists the chapters.
    if let Some(container) = read("META-INF/container.xml") {
        if let Some(opf_path) = attr_after(&container, "rootfile", "full-path") {
            if let Some(opf) = read(&opf_path) {
                let base = opf_path.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
                let mut hrefs = std::collections::HashMap::new();
                for item in opf.split("<item ").skip(1) {
                    if let (Some(id), Some(href)) = (attr_in(item, "id"), attr_in(item, "href")) {
                        hrefs.insert(id, href);
                    }
                }
                for itemref in opf.split("<itemref ").skip(1) {
                    if let Some(h) = attr_in(itemref, "idref").and_then(|id| hrefs.get(&id)) {
                        order.push(format!("{base}{}", h.replace("%20", " ")));
                    }
                }
            }
        }
    }
    if order.is_empty() {
        order = pages;
    }
    let mut out = String::new();
    for name in order {
        if let Some(h) = read(&name) {
            out.push_str(&crate::markup::html_text(&h));
            out.push_str("\n\n");
        }
        if out.len() > MAX_CHARS {
            break;
        }
    }
    (!out.trim().is_empty()).then_some(out)
}

/// Value of `name="…"` inside one tag's attributes.
fn attr_in(tag: &str, name: &str) -> Option<String> {
    let tag = &tag[..tag.find('>').unwrap_or(tag.len())];
    let key = format!("{name}=");
    let mut from = 0;
    while let Some(k) = tag[from..].find(&key) {
        let at = from + k;
        // Whole attribute name only (idref is not id).
        if at == 0 || tag.as_bytes()[at - 1].is_ascii_whitespace() {
            let rest = &tag[at + key.len()..];
            let q = rest.chars().next()?;
            if q == '"' || q == '\'' {
                return rest[1..].find(q).map(|e| rest[1..1 + e].to_string());
            }
        }
        from = at + key.len();
    }
    None
}

/// `attr` of the first `<element …>` in `xml`.
fn attr_after(xml: &str, element: &str, attr: &str) -> Option<String> {
    let at = xml.find(&format!("<{element} "))?;
    attr_in(&xml[at + element.len() + 2..], attr)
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

    #[test]
    fn epub_chapters_in_spine_order() {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            let mut add = |n: &str, s: &str| {
                z.start_file(n, o).unwrap();
                z.write_all(s.as_bytes()).unwrap();
            };
            add("META-INF/container.xml", r#"<container><rootfiles><rootfile full-path="OEBPS/book.opf" media-type="x"/></rootfiles></container>"#);
            add("OEBPS/book.opf", r#"<package><manifest><item id="c2" href="b.xhtml"/><item id="c1" href="a.xhtml"/></manifest><spine><itemref idref="c2"/><itemref idref="c1"/></spine></package>"#);
            add("OEBPS/a.xhtml", "<html><body><p>Secondo capitolo</p></body></html>");
            add("OEBPS/b.xhtml", "<html><body><p>Primo capitolo &amp; inizio</p></body></html>");
            z.finish().unwrap();
        }
        buf.set_position(0);
        let t = epub(buf).unwrap();
        let (a, b) = (t.find("Primo capitolo & inizio").unwrap(), t.find("Secondo capitolo").unwrap());
        assert!(a < b);
    }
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

// ------------------------------------------------------------- archives

/// Text of a file found inside an archive or attached to an e-mail.
/// `depth` stops archives nested in archives from going on forever.
fn inner(name: &str, bytes: Vec<u8>, depth: u8) -> Option<String> {
    let ext = std::path::Path::new(name).extension()?.to_string_lossy().to_lowercase();
    let cursor = || std::io::Cursor::new(bytes.clone());
    match ext.as_str() {
        "pdf" => std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(&bytes).ok()).ok().flatten(),
        "docx" | "docm" => zip_xml_from(cursor(), |n| n == "word/document.xml" || n.starts_with("word/header") || n.starts_with("word/footer")),
        "xlsx" | "xlsm" => zip_xml_from(cursor(), |n| n == "xl/sharedStrings.xml"),
        "pptx" | "pptm" => zip_xml_from(cursor(), |n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml")),
        "odt" | "ods" | "odp" => zip_xml_from(cursor(), |n| n == "content.xml"),
        "epub" => epub(cursor()),
        "html" | "htm" | "xhtml" => Some(crate::markup::html_text(&String::from_utf8_lossy(&bytes))),
        "rtf" => Some(crate::markup::rtf_text(&String::from_utf8_lossy(&bytes))),
        "md" | "markdown" => Some(crate::markup::md_text(&String::from_utf8_lossy(&bytes))),
        "zip" if depth < 2 => archive_zip(cursor(), depth + 1),
        "eml" => eml(&bytes),
        "msg" => msg(cursor()),
        e if TEXT_EXTS.contains(&e) => {
            if bytes.iter().take(4096).filter(|b| **b == 0).count() > 4 {
                None
            } else {
                Some(String::from_utf8_lossy(&bytes).into_owned())
            }
        }
        _ => None,
    }
}

/// The names of all entries (so `fattura` finds the zip that holds
/// fattura.pdf), then the text of the readable ones.
fn archive_zip<R: Read + std::io::Seek>(reader: R, depth: u8) -> Option<String> {
    let mut zip = zip::ZipArchive::new(reader).ok()?;
    let mut out: String = zip.file_names().flatten().map(|n| format!("{n}\n")).collect();
    for i in 0..zip.len() {
        if out.len() > MAX_CHARS {
            break;
        }
        let Ok(mut f) = zip.by_index(i) else { continue };
        if f.is_dir() || f.encrypted() || f.size() > MAX_INNER_BYTES {
            continue;
        }
        let name = f.name().map(|n| n.into_owned()).unwrap_or_default();
        if !supported(&std::path::Path::new(&name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default(), false) {
            continue;
        }
        let mut buf = Vec::new();
        if f.read_to_end(&mut buf).is_err() {
            continue;
        }
        if let Some(t) = inner(&name, buf, depth) {
            out.push_str(&t);
            out.push('\n');
        }
    }
    Some(out)
}

fn archive_7z(path: &std::path::Path) -> Option<String> {
    let mut reader = sevenz_rust2::ArchiveReader::open(path, sevenz_rust2::Password::empty()).ok()?;
    let mut out = String::new();
    let _ = reader.for_each_entries(|entry, data| {
        out.push_str(entry.name());
        out.push('\n');
        let ext = std::path::Path::new(entry.name()).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !entry.is_directory() && entry.size() <= MAX_INNER_BYTES && out.len() < MAX_CHARS && supported(&ext, false) {
            let mut buf = Vec::new();
            if data.read_to_end(&mut buf).is_ok() {
                if let Some(t) = inner(entry.name(), buf, 1) {
                    out.push_str(&t);
                    out.push('\n');
                }
            }
        } else {
            // Entries must be read through to reach the next one.
            let _ = std::io::copy(data, &mut std::io::sink());
        }
        Ok(true)
    });
    Some(out)
}

// --------------------------------------------------------------- e-mail

/// From, To, Subject, Date, the text, attachment names and their text.
fn eml(bytes: &[u8]) -> Option<String> {
    let m = mail_parser::MessageParser::default().parse(bytes)?;
    let mut out = String::new();
    let who = |a: Option<&mail_parser::Address<'_>>| -> String {
        a.map(|a| {
            a.iter()
                .map(|x| format!("{} <{}>", x.name().unwrap_or_default(), x.address().unwrap_or_default()))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
    };
    out.push_str(&format!("{}\n{}\n{}\n", who(m.from()), who(m.to()), m.subject().unwrap_or_default()));
    if let Some(d) = m.date() {
        out.push_str(&format!("{}\n", d.to_rfc3339()));
    }
    let mut k = 0;
    while let Some(t) = m.body_text(k) {
        out.push_str(&t);
        out.push('\n');
        k += 1;
        if out.len() > MAX_CHARS {
            return Some(out);
        }
    }
    for a in m.attachments() {
        let name = a.attachment_name().unwrap_or_default().to_string();
        out.push_str(&name);
        out.push('\n');
        if (a.contents().len() as u64) < MAX_INNER_BYTES && out.len() < MAX_CHARS {
            if let Some(t) = inner(&name, a.contents().to_vec(), 1) {
                out.push_str(&t);
                out.push('\n');
            }
        }
    }
    Some(out)
}

/// Outlook .msg (a compound file): sender, recipients, subject, body and
/// attachment names, read from their Unicode or 8-bit property streams.
fn msg<R: Read + std::io::Seek>(reader: R) -> Option<String> {
    let mut cf = cfb::CompoundFile::open(reader).ok()?;
    let prop = |cf: &mut cfb::CompoundFile<R>, path: &str, id: &str| -> Option<String> {
        for (ty, unicode) in [("001F", true), ("001E", false)] {
            let name = format!("{path}__substg1.0_{id}{ty}");
            if let Ok(mut s) = cf.open_stream(&name) {
                let mut buf = Vec::new();
                s.read_to_end(&mut buf).ok()?;
                return Some(if unicode {
                    let u: Vec<u16> = buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                    String::from_utf16_lossy(&u).trim_end_matches('\0').to_string()
                } else {
                    buf.iter().map(|&b| b as char).collect::<String>().trim_end_matches('\0').to_string()
                });
            }
        }
        None
    };
    let mut out = String::new();
    // Sender name and address, display To and Cc, subject, body.
    for id in ["0C1A", "0C1F", "0E04", "0E03", "0037", "1000"] {
        if let Some(v) = prop(&mut cf, "/", id) {
            out.push_str(&v);
            out.push('\n');
        }
    }
    // Attachments live in storages named __attach_version1.0_#XXXXXXXX.
    let attach: Vec<String> = cf
        .read_root_storage()
        .filter(|e| e.is_storage() && e.name().starts_with("__attach_version1.0_"))
        .map(|e| format!("/{}/", e.name()))
        .collect();
    for a in attach {
        let name = prop(&mut cf, &a, "3707").or_else(|| prop(&mut cf, &a, "3704")).unwrap_or_default();
        out.push_str(&name);
        out.push('\n');
        if out.len() > MAX_CHARS {
            break;
        }
        if let Ok(mut s) = cf.open_stream(format!("{a}__substg1.0_37010102")) {
            let mut buf = Vec::new();
            if s.read_to_end(&mut buf).is_ok() && (buf.len() as u64) < MAX_INNER_BYTES {
                if let Some(t) = inner(&name, buf, 1) {
                    out.push_str(&t);
                    out.push('\n');
                }
            }
        }
    }
    Some(out)
}

/// Every message of an Outlook mailbox: folder, sender, recipients,
/// subject and text, until the size limit.
fn pst(path: &std::path::Path) -> Option<String> {
    use outlook_pst::ltp::prop_context::PropertyValue;
    use outlook_pst::ndb::node_id::NodeId;

    fn text(v: Option<&PropertyValue>) -> Option<String> {
        match v? {
            PropertyValue::Unicode(s) => {
                let b = s.buffer();
                let skip = usize::from(b.first() == Some(&1)) * 2;
                Some(String::from_utf16_lossy(b.get(skip..).unwrap_or_default()))
            }
            PropertyValue::String8(s) => {
                let b = s.buffer();
                let skip = usize::from(b.first() == Some(&1)) * 2;
                Some(b.get(skip..).unwrap_or_default().iter().map(|&c| c as char).collect())
            }
            _ => None,
        }
    }

    let store = outlook_pst::open_store(path).ok()?;
    let props = store.properties();
    let root = props.ipm_sub_tree_entry_id().ok()?;
    let mut out = String::new();
    let mut stack = vec![(store.open_folder(&root).ok()?, String::new())];
    let mut folders = 0;
    while let Some((folder, parent)) = stack.pop() {
        folders += 1;
        if folders > 5000 || out.len() > MAX_MAILBOX_CHARS {
            break;
        }
        let name = folder.properties().display_name().unwrap_or_default();
        let here = if parent.is_empty() { name } else { format!("{parent}/{name}") };
        if let Some(table) = folder.hierarchy_table() {
            for row in table.rows_matrix() {
                let Ok(id) = props.make_entry_id(NodeId::from(u32::from(row.id()))) else { continue };
                if let Ok(sub) = store.open_folder(&id) {
                    stack.push((sub, here.clone()));
                }
            }
        }
        let Some(contents) = folder.contents_table() else { continue };
        for row in contents.rows_matrix() {
            if out.len() > MAX_MAILBOX_CHARS {
                break;
            }
            let Ok(id) = props.make_entry_id(NodeId::from(u32::from(row.id()))) else { continue };
            let Ok(m) = store.open_message(&id, None) else { continue };
            let p = m.properties();
            out.push_str(&here);
            out.push('\n');
            // Sender, sender address, To, Cc, subject, body.
            for tag in [0x0C1A_u16, 0x0C1F, 0x0E04, 0x0E03, 0x0037, 0x1000] {
                if let Some(t) = text(p.get(tag)) {
                    out.push_str(t.trim_end_matches('\0'));
                    out.push('\n');
                }
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod archive_mail_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn zip_names_and_inner_text() {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            w.start_file("Fatture/fattura-enel.txt", o).unwrap();
            w.write_all(b"importo totale 123,45 euro").unwrap();
            w.start_file("foto.jpg", o).unwrap();
            w.write_all(&[0xFF, 0xD8, 0, 0, 0, 0, 0]).unwrap();
            w.finish().unwrap();
        }
        buf.set_position(0);
        let t = archive_zip(buf, 0).unwrap();
        assert!(t.contains("fattura-enel.txt"));
        assert!(t.contains("foto.jpg"));
        assert!(t.contains("importo totale"));
    }

    #[test]
    fn eml_headers_body_attachment() {
        let raw = b"From: Mario Rossi <mario@example.com>\r\nTo: Dima <d@example.com>\r\nSubject: Contratto affitto\r\nDate: Mon, 14 Dec 2026 10:00:00 +0100\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nCiao, ti mando il contratto.\r\n--b\r\nContent-Type: text/plain; name=\"note.txt\"\r\nContent-Disposition: attachment; filename=\"note.txt\"\r\n\r\ncanone mensile 800\r\n--b--\r\n";
        let t = eml(raw).unwrap();
        assert!(t.contains("Mario Rossi <mario@example.com>"));
        assert!(t.contains("Contratto affitto"));
        assert!(t.contains("ti mando il contratto"));
        assert!(t.contains("note.txt"));
        assert!(t.contains("canone mensile"));
    }

    #[test]
    fn msg_compound_file() {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut cf = cfb::CompoundFile::create(&mut buf).unwrap();
            let utf16 = |s: &str| s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>();
            cf.create_stream("/__substg1.0_0037001F").unwrap().write_all(&utf16("Preventivo cucina")).unwrap();
            cf.create_stream("/__substg1.0_1000001F").unwrap().write_all(&utf16("Totale 4.500 euro")).unwrap();
            cf.create_storage("/__attach_version1.0_#00000000").unwrap();
            cf.create_stream("/__attach_version1.0_#00000000/__substg1.0_3707001F").unwrap().write_all(&utf16("dettaglio.txt")).unwrap();
            cf.create_stream("/__attach_version1.0_#00000000/__substg1.0_37010102").unwrap().write_all(b"pensili e piano in quarzo").unwrap();
            cf.flush().unwrap();
        }
        buf.set_position(0);
        let t = msg(buf).unwrap();
        assert!(t.contains("Preventivo cucina"));
        assert!(t.contains("Totale 4.500"));
        assert!(t.contains("dettaglio.txt"));
        assert!(t.contains("piano in quarzo"));
    }

    /// The sample mailbox that ships with the outlook-pst crate, if the
    /// crate sources are on this machine.
    #[test]
    fn empty_pst_opens() {
        let home = std::env::var("CARGO_HOME").unwrap_or_else(|_| format!("{}/.cargo", std::env::var("HOME").unwrap_or_default()));
        let Some(pst_file) = std::fs::read_dir(format!("{home}/registry/src"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|d| d.path().join("outlook-pst-1.2.0/examples/Empty.pst"))
            .find(|p| p.exists())
        else {
            return;
        };
        assert!(pst(&pst_file).is_some());
    }
}
