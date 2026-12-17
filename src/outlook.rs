//! Outlook .msg messages (a compound file, MS-OXMSG) as readable text for
//! the preview and the content index: From, To, Cc, Date, Subject, the
//! body and the attachments, with the text of the readable ones.
//!
//! The body is taken from the plain text when Outlook saved it, otherwise
//! from the HTML or from the compressed RTF (MS-OXRTFCP), which is all many
//! messages carry. 8-bit strings follow the message's code page, so
//! accented letters and € come out right.

use std::collections::HashMap;
use std::io::{Read, Seek};

type Cf<R> = cfb::CompoundFile<R>;

/// Embedded messages (a mail attached to a mail) are read this deep.
const MAX_DEPTH: u8 = 3;

/// The text of a .msg file, or None if it is not a compound file.
pub fn text<R: Read + Seek>(reader: R) -> Option<String> {
    let mut cf = cfb::CompoundFile::open(reader).ok()?;
    let mut out = String::new();
    message(&mut cf, "/", 32, 0, &mut out);
    Some(out)
}

/// One message whose streams live under `base` ("/" or an embedded
/// message's storage, ending in "/"). `header` is the size of the
/// header of its fixed-size property stream: 32 for the top message, 24
/// for an embedded one.
fn message<R: Read + Seek>(cf: &mut Cf<R>, base: &str, header: usize, depth: u8, out: &mut String) {
    let fixed = fixed_props(cf, base, header);
    let cp = codepage(&fixed);
    let s = |cf: &mut Cf<R>, id: u16| string(cf, base, id, cp).filter(|v| !v.trim().is_empty());

    // From: the display name and a real address (not the Exchange X500 one).
    let name = s(cf, 0x0C1A).or_else(|| s(cf, 0x0042));
    let addr = [0x5D01, 0x5D02, 0x0C1F, 0x0065]
        .into_iter()
        .filter_map(|id| s(cf, id))
        .find(|a| a.contains('@') && !a.starts_with('/'));
    let from = person(name, addr);

    // To and Cc from the recipient table, else the display lists.
    let (mut to, mut cc) = recipients(cf, base, cp);
    if to.is_empty() {
        to = s(cf, 0x0E04).unwrap_or_default();
    }
    if cc.is_empty() {
        cc = s(cf, 0x0E03).unwrap_or_default();
    }
    // Sent, else received, else created.
    let date = [0x0039, 0x0E06, 0x3007].into_iter().find_map(|id| fixed.get(&id).filter(|(t, _)| *t == 0x0040).map(|(_, v)| *v)).and_then(filetime);
    let subject = s(cf, 0x0037);

    let t = crate::i18n::tr;
    let mut line = |label: &str, v: &str| {
        if !v.trim().is_empty() {
            out.push_str(&format!("{label} {}\n", v.trim()));
        }
    };
    line(t("Da:"), &from);
    line(t("A:"), &to);
    line(t("Cc:"), &cc);
    line(t("Data:"), &date.unwrap_or_default());
    line(t("Oggetto:"), &subject.unwrap_or_default());
    out.push('\n');

    let body = body(cf, base, &fixed, cp);
    out.push_str(body.trim());
    out.push('\n');

    attachments(cf, base, depth, cp, out);
}

/// "Name <address>", or whichever of the two is known.
fn person(name: Option<String>, addr: Option<String>) -> String {
    match (name, addr) {
        (Some(n), Some(a)) if n.trim() != a.trim() => format!("{} <{}>", n.trim(), a.trim()),
        (Some(n), _) => n,
        (None, Some(a)) => a,
        (None, None) => String::new(),
    }
}

/// Plain text if saved, else HTML, else the compressed RTF.
fn body<R: Read + Seek>(cf: &mut Cf<R>, base: &str, fixed: &HashMap<u16, (u16, [u8; 8])>, cp: u32) -> String {
    if let Some(t) = string(cf, base, 0x1000, cp).filter(|t| !t.trim().is_empty()) {
        return tidy(&t);
    }
    let html_cp = fixed.get(&0x3FDE).map(|(_, v)| u32::from_le_bytes([v[0], v[1], v[2], v[3]])).unwrap_or(cp);
    let html = stream(cf, &format!("{base}__substg1.0_10130102"))
        .map(|b| decode(&b, html_cp))
        .or_else(|| string(cf, base, 0x1013, cp));
    if let Some(h) = html.filter(|h| !h.trim().is_empty()) {
        return tidy(&crate::markup::html_text(&h));
    }
    if let Some(rtf) = stream(cf, &format!("{base}__substg1.0_10090102")).and_then(|b| decompress_rtf(&b)) {
        // HTML mails wrapped in RTF (\fromhtml) read fine as RTF too: the
        // HTML tags sit in {\*\htmltag} groups, which are skipped.
        return tidy(&crate::markup::rtf_text(&String::from_utf8_lossy(&rtf)));
    }
    String::new()
}

/// To and Cc from the __recip_version1.0_ storages, in their order.
fn recipients<R: Read + Seek>(cf: &mut Cf<R>, base: &str, cp: u32) -> (String, String) {
    let (mut to, mut cc) = (Vec::new(), Vec::new());
    for r in children(cf, base, "__recip_version1.0_") {
        let fixed = fixed_props(cf, &r, 8);
        let kind = fixed.get(&0x0C15).map(|(_, v)| v[0] & 0x0F).unwrap_or(1);
        let name = string(cf, &r, 0x3001, cp).filter(|v| !v.trim().is_empty());
        let addr = [0x39FE, 0x3003]
            .into_iter()
            .filter_map(|id| string(cf, &r, id, cp))
            .find(|a| a.contains('@') && !a.starts_with('/'));
        let p = person(name, addr);
        if p.is_empty() {
            continue;
        }
        match kind {
            1 => to.push(p),
            2 => cc.push(p),
            _ => {} // Bcc is not shown, as in Outlook.
        }
    }
    (to.join(", "), cc.join(", "))
}

/// Attachment names, the text of the readable ones and embedded messages.
fn attachments<R: Read + Seek>(cf: &mut Cf<R>, base: &str, depth: u8, cp: u32, out: &mut String) {
    let t = crate::i18n::tr;
    for a in children(cf, base, "__attach_version1.0_") {
        if out.len() > crate::extract::MAX_CHARS {
            break;
        }
        let fixed = fixed_props(cf, &a, 8);
        // Pictures inside the body (logos, signatures) are marked hidden.
        if fixed.get(&0x7FFE).is_some_and(|(_, v)| v[0] != 0) {
            continue;
        }
        let method = fixed.get(&0x3705).map(|(_, v)| v[0]).unwrap_or(1);
        let name = [0x3707, 0x3704, 0x3001].into_iter().find_map(|id| string(cf, &a, id, cp).filter(|v| !v.trim().is_empty()));
        let embedded = format!("{a}__substg1.0_3701000D/");
        if method == 5 && cf.is_storage(&embedded) {
            let name = name.or_else(|| string(cf, &embedded, 0x0037, cp)).unwrap_or_default();
            out.push_str(&format!("\n{} {}\n", t("Messaggio allegato:"), name.trim()));
            if depth < MAX_DEPTH {
                message(cf, &embedded, 24, depth + 1, out);
            }
            continue;
        }
        let name = name.unwrap_or_default();
        out.push_str(&format!("\n{} {}\n", t("Allegato:"), name.trim()));
        if let Some(data) = stream(cf, &format!("{a}__substg1.0_37010102")) {
            if (data.len() as u64) < crate::extract::MAX_INNER_BYTES {
                if let Some(text) = crate::extract::inner(&name, data, 1).filter(|t| !t.trim().is_empty()) {
                    out.push_str(text.trim());
                    out.push('\n');
                }
            }
        }
    }
}

/// Storages under `base` whose name starts with `prefix`, sorted, as
/// paths ending in "/".
fn children<R: Read + Seek>(cf: &Cf<R>, base: &str, prefix: &str) -> Vec<String> {
    let mut v: Vec<String> = match cf.read_storage(base) {
        Ok(entries) => entries.filter(|e| e.is_storage() && e.name().starts_with(prefix)).map(|e| format!("{base}{}/", e.name())).collect(),
        Err(_) => Vec::new(),
    };
    v.sort();
    v
}

fn stream<R: Read + Seek>(cf: &mut Cf<R>, path: &str) -> Option<Vec<u8>> {
    let mut s = cf.open_stream(path).ok()?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// A string property: Unicode (001F) or 8-bit in the message's code page (001E).
fn string<R: Read + Seek>(cf: &mut Cf<R>, base: &str, id: u16, cp: u32) -> Option<String> {
    if let Some(b) = stream(cf, &format!("{base}__substg1.0_{id:04X}001F")) {
        let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return Some(String::from_utf16_lossy(&u).trim_end_matches('\0').to_string());
    }
    let b = stream(cf, &format!("{base}__substg1.0_{id:04X}001E"))?;
    Some(decode(&b, cp).trim_end_matches('\0').to_string())
}

/// The fixed-size properties (numbers, dates, flags): id → (type, value).
fn fixed_props<R: Read + Seek>(cf: &mut Cf<R>, base: &str, header: usize) -> HashMap<u16, (u16, [u8; 8])> {
    let mut map = HashMap::new();
    if let Some(b) = stream(cf, &format!("{base}__properties_version1.0")) {
        for e in b.get(header..).unwrap_or_default().chunks_exact(16) {
            let ty = u16::from_le_bytes([e[0], e[1]]);
            let id = u16::from_le_bytes([e[2], e[3]]);
            let mut v = [0u8; 8];
            v.copy_from_slice(&e[8..16]);
            map.insert(id, (ty, v));
        }
    }
    map
}

/// The message code page, for its 8-bit strings; Windows-1252 if unknown.
fn codepage(fixed: &HashMap<u16, (u16, [u8; 8])>) -> u32 {
    [0x3FFD, 0x3FDE, 0x66C3]
        .into_iter()
        .find_map(|id| fixed.get(&id).filter(|(t, _)| *t == 0x0003).map(|(_, v)| u32::from_le_bytes([v[0], v[1], v[2], v[3]])))
        .filter(|&cp| cp != 0)
        .unwrap_or(1252)
}

/// Bytes in a Windows code page to text.
fn decode(b: &[u8], cp: u32) -> String {
    let label = match cp {
        65001 => "utf-8",
        1200 => "utf-16le",
        1201 => "utf-16be",
        874 | 1250..=1258 => return encoding_rs::Encoding::for_label(format!("windows-{cp}").as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252).decode(b).0.into_owned(),
        866 => "ibm866",
        932 => "shift_jis",
        936 | 54936 => "gb18030",
        949 => "euc-kr",
        950 => "big5",
        20866 => "koi8-r",
        21866 => "koi8-u",
        28591..=28606 => return encoding_rs::Encoding::for_label(format!("iso-8859-{}", cp - 28590).as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252).decode(b).0.into_owned(),
        50220..=50222 => "iso-2022-jp",
        51932 => "euc-jp",
        _ => "windows-1252",
    };
    encoding_rs::Encoding::for_label(label.as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252).decode(b).0.into_owned()
}

/// A FILETIME (100 ns since 1601) as a local date and time.
fn filetime(v: [u8; 8]) -> Option<String> {
    let ft = u64::from_le_bytes(v);
    if ft == 0 {
        return None;
    }
    let secs = (ft / 10_000_000) as i64 - 11_644_473_600;
    let t = chrono::DateTime::from_timestamp(secs, 0)?.with_timezone(&chrono::Local);
    Some(if crate::i18n::is_english() { t.format("%Y-%m-%d %H:%M").to_string() } else { t.format("%d/%m/%Y %H:%M").to_string() })
}

/// Windows line ends out, at most one empty line in a row.
fn tidy(s: &str) -> String {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(s.len());
    let mut empty = 0;
    for l in s.lines() {
        let l = l.trim_end();
        if l.is_empty() {
            empty += 1;
            if empty > 1 {
                continue;
            }
        } else {
            empty = 0;
        }
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// Compressed RTF (MS-OXRTFCP): a 16-byte header, then LZ77 runs against
/// a 4096-byte dictionary that starts with a fixed RTF preamble.
pub fn decompress_rtf(data: &[u8]) -> Option<Vec<u8>> {
    const PRE: &[u8] = b"{\\rtf1\\ansi\\mac\\deff0\\deftab720{\\fonttbl;}{\\f0\\fnil \\froman \\fswiss \\fmodern \\fscript \\fdecor MS Sans SerifSymbolArialTimes New RomanCourier{\\colortbl\\red0\\green0\\blue0\r\n\\par \\pard\\plain\\f0\\fs20\\b\\i\\u\\tab\\tx";
    if data.len() < 16 {
        return None;
    }
    let u32_at = |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
    let raw_size = u32_at(4) as usize;
    let kind = u32_at(8);
    let body = &data[16..];
    if kind == 0x414C_454D {
        // "MELA": stored without compression.
        return Some(body[..raw_size.min(body.len())].to_vec());
    }
    if kind != 0x7546_5A4C {
        return None; // not "LZFu"
    }
    let mut dict = [0u8; 4096];
    dict[..PRE.len()].copy_from_slice(PRE);
    let mut wp = PRE.len();
    let mut out = Vec::with_capacity(raw_size.min(64 << 20));
    let mut i = 0;
    'outer: while i < body.len() {
        let flags = body[i];
        i += 1;
        for bit in 0..8 {
            if i >= body.len() {
                break 'outer;
            }
            if flags & (1 << bit) == 0 {
                let b = body[i];
                i += 1;
                out.push(b);
                dict[wp] = b;
                wp = (wp + 1) % 4096;
            } else {
                let Some(pair) = body.get(i..i + 2) else { break 'outer };
                i += 2;
                let v = u16::from_be_bytes([pair[0], pair[1]]) as usize;
                let (offset, len) = (v >> 4, (v & 0xF) + 2);
                if offset == wp {
                    break 'outer; // end marker
                }
                for k in 0..len {
                    let b = dict[(offset + k) % 4096];
                    out.push(b);
                    dict[wp] = b;
                    wp = (wp + 1) % 4096;
                }
            }
        }
    }
    out.truncate(raw_size.max(1).min(out.len()));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
    }

    /// A property stream entry: tag (type, id), flags, 8-byte value.
    fn prop(ty: u16, id: u16, v: u64) -> Vec<u8> {
        let mut e = Vec::new();
        e.extend_from_slice(&ty.to_le_bytes());
        e.extend_from_slice(&id.to_le_bytes());
        e.extend_from_slice(&6u32.to_le_bytes());
        e.extend_from_slice(&v.to_le_bytes());
        e
    }

    /// The example from MS-OXRTFCP 3.1.1, compressed.
    #[test]
    fn rtf_decompression_spec_example() {
        let data: [u8; 49] = [
            0x2d, 0x00, 0x00, 0x00, 0x2b, 0x00, 0x00, 0x00, 0x4c, 0x5a, 0x46, 0x75, 0xf1, 0xc5, 0xc7, 0xa7, 0x03, 0x00, 0x0a, 0x00, 0x72, 0x63, 0x70, 0x67, 0x31, 0x32, 0x35, 0x42, 0x32, 0x0a, 0xf3, 0x20, 0x68, 0x65,
            0x6c, 0x09, 0x00, 0x20, 0x62, 0x77, 0x05, 0xb0, 0x6c, 0x64, 0x7d, 0x0a, 0x80, 0x0f, 0xa0,
        ];
        let out = decompress_rtf(&data).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "{\\rtf1\\ansi\\ansicpg1252\\pard hello world}\r\n");
    }

    #[test]
    fn headers_body_from_rtf_and_embedded_message() {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut cf = cfb::CompoundFile::create(&mut buf).unwrap();
            let mut w = |p: &str, b: &[u8]| cf.create_stream(p).unwrap().write_all(b).unwrap();
            w("/__substg1.0_0C1A001F", &utf16("Mario Rossi"));
            w("/__substg1.0_0C1F001F", &utf16("/O=EXCHANGELABS/OU=GROUP/CN=RECIPIENTS/CN=MARIO"));
            w("/__substg1.0_5D01001F", &utf16("mario@example.com"));
            w("/__substg1.0_0037001F", &utf16("Preventivo cucina"));
            // 8-bit body in Windows-1252: "Totale 4.500 € però".
            w("/__substg1.0_1000001E", b"Totale 4.500 \x80 per\xf2\r\n\r\n\r\n\r\nFine");
            let mut props = vec![0u8; 32];
            props.extend(prop(0x0003, 0x3FFD, 1252));
            props.extend(prop(0x0040, 0x0039, 134_100_000_000_000_000));
            w("/__properties_version1.0", &props);
            drop(w);
            cf.create_storage("/__recip_version1.0_#00000000").unwrap();
            cf.create_stream("/__recip_version1.0_#00000000/__substg1.0_3001001F").unwrap().write_all(&utf16("Dima")).unwrap();
            cf.create_stream("/__recip_version1.0_#00000000/__substg1.0_39FE001F").unwrap().write_all(&utf16("d@example.com")).unwrap();
            let mut rp = vec![0u8; 8];
            rp.extend(prop(0x0003, 0x0C15, 1));
            cf.create_stream("/__recip_version1.0_#00000000/__properties_version1.0").unwrap().write_all(&rp).unwrap();
            // An embedded message whose body is only compressed RTF.
            let a = "/__attach_version1.0_#00000000";
            cf.create_storage(a).unwrap();
            let mut ap = vec![0u8; 8];
            ap.extend(prop(0x0003, 0x3705, 5));
            cf.create_stream(&format!("{a}/__properties_version1.0")).unwrap().write_all(&ap).unwrap();
            let e = format!("{a}/__substg1.0_3701000D");
            cf.create_storage(&e).unwrap();
            cf.create_stream(&format!("{e}/__substg1.0_0037001F")).unwrap().write_all(&utf16("Misure")).unwrap();
            let rtf = b"{\\rtf1\\ansi{\\fonttbl{\\f0 Arial;}}\\pard Larghezza 240 cm\\par}";
            let mut stored = Vec::new();
            stored.extend_from_slice(&((rtf.len() + 12) as u32).to_le_bytes());
            stored.extend_from_slice(&(rtf.len() as u32).to_le_bytes());
            stored.extend_from_slice(b"MELA");
            stored.extend_from_slice(&0u32.to_le_bytes());
            stored.extend_from_slice(rtf);
            cf.create_stream(&format!("{e}/__substg1.0_10090102")).unwrap().write_all(&stored).unwrap();
            cf.create_stream(&format!("{e}/__properties_version1.0")).unwrap().write_all(&[0u8; 24]).unwrap();
            // A hidden inline picture is left out.
            let h = "/__attach_version1.0_#00000001";
            cf.create_storage(h).unwrap();
            cf.create_stream(&format!("{h}/__substg1.0_3707001F")).unwrap().write_all(&utf16("image001.png")).unwrap();
            let mut hp = vec![0u8; 8];
            hp.extend(prop(0x000B, 0x7FFE, 1));
            cf.create_stream(&format!("{h}/__properties_version1.0")).unwrap().write_all(&hp).unwrap();
            cf.flush().unwrap();
        }
        buf.set_position(0);
        let t = text(buf).unwrap();
        assert!(t.contains("Mario Rossi <mario@example.com>"), "{t}");
        assert!(!t.contains("EXCHANGELABS"), "{t}");
        assert!(t.contains("Dima <d@example.com>"), "{t}");
        assert!(t.contains("Preventivo cucina"), "{t}");
        assert!(t.contains("Totale 4.500 € però\n\nFine"), "{t}");
        assert!(!t.contains('\r'), "{t}");
        assert!(t.contains("2025"), "{t}");
        assert!(t.contains("Misure"), "{t}");
        assert!(t.contains("Larghezza 240 cm"), "{t}");
        assert!(!t.contains("image001.png"), "{t}");
    }
}
