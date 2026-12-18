//! Readable text out of HTML, RTF and Markdown, for the content index and
//! "Copia il testo del file". Small hand-written readers: no markup survives,
//! so searching "fattura" never matches `<div class="fattura">`.

/// Text of an HTML (or XHTML) page: tags dropped, scripts and styles
/// skipped, entities decoded, a line break after block elements.
pub fn html_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        push_decoded(&rest[..lt], &mut out);
        rest = &rest[lt..];
        if rest.starts_with("<!--") {
            rest = rest.find("-->").map(|e| &rest[e + 3..]).unwrap_or("");
            continue;
        }
        let Some(gt) = rest.find('>') else { break };
        let closing = rest[1..gt].starts_with('/');
        let tag = rest[1..gt].trim_start_matches('/').to_ascii_lowercase();
        let name: String = tag.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        rest = &rest[gt + 1..];
        if matches!(name.as_str(), "script" | "style" | "noscript" | "svg") && !closing && !tag.ends_with('/') {
            // Jump past the closing tag; its content is not text.
            let close = format!("</{name}");
            let lower = rest.to_ascii_lowercase();
            rest = match lower.find(&close) {
                Some(e) => rest[e..].find('>').map(|g| &rest[e + g + 1..]).unwrap_or(""),
                None => "",
            };
            continue;
        }
        if matches!(
            name.as_str(),
            "p" | "br" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "title" | "section" | "article" | "blockquote" | "pre" | "table" | "ul" | "ol"
        ) {
            out.push('\n');
        } else if matches!(name.as_str(), "td" | "th") {
            out.push('\t');
        }
    }
    push_decoded(rest, &mut out);
    tidy(&out)
}

/// Appends `s` with HTML entities (&amp; &#233; &#xE9; &nbsp; …) decoded.
fn push_decoded(s: &str, out: &mut String) {
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let end = rest[1..].find(|c: char| c == ';' || c.is_whitespace() || c == '&').map(|e| e + 1);
        match end.filter(|&e| rest.as_bytes().get(e) == Some(&b';') && e <= 10) {
            Some(e) => {
                let name = &rest[1..e];
                let c = if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                } else if let Some(dec) = name.strip_prefix('#') {
                    dec.parse().ok().and_then(char::from_u32)
                } else {
                    entity(name)
                };
                match c {
                    Some(c) => out.push(c),
                    None => out.push_str(&rest[..=e]),
                }
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "egrave" => 'è',
        "eacute" => 'é',
        "agrave" => 'à',
        "igrave" => 'ì',
        "ograve" => 'ò',
        "ugrave" => 'ù',
        "Egrave" => 'È',
        "Eacute" => 'É',
        "Agrave" => 'À',
        "rsquo" | "lsquo" => '\'',
        "ldquo" | "rdquo" | "laquo" | "raquo" => '"',
        "ndash" | "mdash" => '-',
        "hellip" => '…',
        "euro" => '€',
        "copy" => '©',
        _ => return None,
    })
}

/// Collapses runs of spaces and blank lines.
fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut blank = 0;
    for line in s.lines() {
        let l = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if l.is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        out.push_str(&l);
        blank = 0;
    }
    out
}

/// Text of an RTF document: control words dropped, \par as new lines,
/// \'e8 (Windows-1252) and \u232 characters decoded, font/colour tables
/// and hidden groups ({\* …}) skipped.
pub fn rtf_text(rtf: &str) -> String {
    const SKIP: &[&str] = &["fonttbl", "colortbl", "stylesheet", "info", "pict", "header", "footer", "listtable", "listoverridetable", "rsidtbl", "generator", "themedata", "colorschememapping", "latentstyles", "datastore", "xmlnstbl"];
    let b = rtf.as_bytes();
    let mut out = String::new();
    // Depth of each open group and whether it is skipped.
    let mut skip_stack: Vec<bool> = vec![false];
    let mut uc_skip = 0usize;
    let mut i = 0;
    while i < b.len() {
        // A damaged \'xx escape can stop halfway through a character:
        // always restart on a whole one.
        if !rtf.is_char_boundary(i) {
            i += 1;
            continue;
        }
        let skipping = *skip_stack.last().unwrap_or(&false);
        match b[i] {
            b'{' => {
                skip_stack.push(skipping);
                i += 1;
                if b[i..].starts_with(b"\\*") {
                    *skip_stack.last_mut().unwrap() = true;
                }
            }
            b'}' => {
                if skip_stack.len() > 1 {
                    skip_stack.pop();
                }
                i += 1;
            }
            b'\\' => {
                i += 1;
                let Some(&c) = b.get(i) else { break };
                if c == b'\'' {
                    let hex = std::str::from_utf8(b.get(i + 1..i + 3).unwrap_or(b"")).unwrap_or("");
                    if let Ok(v) = u8::from_str_radix(hex, 16) {
                        if !skipping && uc_skip == 0 {
                            out.push(cp1252(v));
                        }
                    }
                    uc_skip = uc_skip.saturating_sub(1);
                    i += 3;
                    continue;
                }
                if !c.is_ascii_alphabetic() {
                    // \\ \{ \} and \~ (non-breaking space)
                    if !skipping {
                        match c {
                            b'\\' | b'{' | b'}' => out.push(c as char),
                            b'~' => out.push(' '),
                            _ => {}
                        }
                    }
                    // Step over the whole character: a backslash before "è"
                    // must not leave `i` in the middle of it.
                    i += rtf[i..].chars().next().map_or(1, char::len_utf8);
                    continue;
                }
                let start = i;
                while i < b.len() && b[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let word = &rtf[start..i];
                let num_start = i;
                if i < b.len() && (b[i] == b'-' || b[i].is_ascii_digit()) {
                    i += 1;
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                let num: Option<i32> = rtf[num_start..i].parse().ok();
                if i < b.len() && b[i] == b' ' {
                    i += 1; // the space ends the control word
                }
                if SKIP.contains(&word) {
                    *skip_stack.last_mut().unwrap() = true;
                    continue;
                }
                if skipping {
                    continue;
                }
                match word {
                    "par" | "line" | "row" | "sect" | "page" => out.push('\n'),
                    "tab" | "cell" => out.push('\t'),
                    "u" => {
                        if let Some(n) = num {
                            let v = if n < 0 { (n + 65536) as u32 } else { n as u32 };
                            if let Some(ch) = char::from_u32(v) {
                                out.push(ch);
                            }
                            uc_skip = 1;
                        }
                    }
                    "emdash" | "endash" => out.push('-'),
                    "lquote" | "rquote" => out.push('\''),
                    "ldblquote" | "rdblquote" => out.push('"'),
                    _ => {}
                }
            }
            b'\r' | b'\n' => i += 1,
            _ => {
                // Plain text, up to the next special character.
                let start = i;
                while i < b.len() && !matches!(b[i], b'{' | b'}' | b'\\' | b'\r' | b'\n') {
                    i += 1;
                }
                if !skipping {
                    let mut t = &rtf[start..i];
                    if uc_skip > 0 && !t.is_empty() {
                        let first = t.chars().next().map(|c| c.len_utf8()).unwrap_or(0);
                        t = &t[first..];
                        uc_skip = 0;
                    }
                    out.push_str(t);
                }
            }
        }
    }
    tidy(&out)
}

/// Windows-1252 byte to char (the usual code page of Italian RTF files).
fn cp1252(v: u8) -> char {
    const HI: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    match v {
        0x80..=0x9F => HI[(v - 0x80) as usize],
        _ => v as char,
    }
}

/// Markdown without its marks: # headings, **bold**, `code`, links
/// `[text](url)` → text, images dropped, list bullets removed.
pub fn md_text(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    for line in md.lines() {
        let mut l = line.trim_start();
        l = l.trim_start_matches('#').trim_start_matches('>').trim_start();
        for bullet in ["- ", "* ", "+ "] {
            if let Some(r) = l.strip_prefix(bullet) {
                l = r;
            }
        }
        if l.starts_with("```") || l.chars().all(|c| matches!(c, '-' | '=' | '|' | ':' | ' ')) && !l.is_empty() {
            out.push('\n');
            continue;
        }
        // Links and images.
        let mut s = String::with_capacity(l.len());
        let mut rest = l;
        while let Some(open) = rest.find('[') {
            let img = open > 0 && rest.as_bytes()[open - 1] == b'!';
            s.push_str(&rest[..if img { open - 1 } else { open }]);
            let after = &rest[open + 1..];
            match after.find("](").and_then(|c| after[c + 2..].find(')').map(|e| (c, c + 2 + e))) {
                Some((c, e)) => {
                    if !img {
                        s.push_str(&after[..c]);
                    }
                    rest = &after[e + 1..];
                }
                None => {
                    s.push('[');
                    rest = after;
                }
            }
        }
        s.push_str(rest);
        let s: String = s.chars().filter(|c| !matches!(c, '*' | '`' | '|')).collect();
        let s = s.replace("__", "");
        out.push_str(&push_html_entities(&s));
        out.push('\n');
    }
    tidy(&out)
}

fn push_html_entities(s: &str) -> String {
    let mut o = String::new();
    push_decoded(s, &mut o);
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_without_tags_and_scripts() {
        let h = "<html><head><title>Fattura</title><style>p{color:red}</style><script>var x='<p>no</p>';</script></head>\
                 <body><h1>Caff&egrave; &amp; co.</h1><p>Totale&nbsp;12&#8364;</p><!-- nota --><table><tr><td>a</td><td>b</td></tr></table></body></html>";
        let t = html_text(h);
        assert!(t.contains("Fattura"));
        assert!(t.contains("Caffè & co."));
        assert!(t.contains("Totale 12€"));
        assert!(!t.contains("color") && !t.contains("var x") && !t.contains("nota") && !t.contains('<'));
    }

    #[test]
    fn rtf_plain_text() {
        let r = r"{\rtf1\ansi\deff0{\fonttbl{\f0 Times New Roman;}}{\colortbl;\red0\green0\blue0;}{\*\generator Riched20;}\f0\fs24 Perch\'e8 la fattura\par Citt\u224? di Milano\tab ok\par}";
        let t = rtf_text(r);
        assert_eq!(t, "Perchè la fattura\nCittà di Milano\tok".replace('\t', " "));
    }

    #[test]
    fn markdown_without_marks() {
        let m = "# Titolo\n\nUn **testo** con [un link](http://x.it) e ![foto](a.png) e `codice`.\n\n- primo\n- secondo\n\n| a | b |\n|---|---|\n";
        let t = md_text(m);
        assert!(t.starts_with("Titolo"));
        assert!(t.contains("Un testo con un link e e codice."));
        assert!(t.contains("primo\nsecondo"));
        assert!(!t.contains("http") && !t.contains("a.png") && !t.contains('#'));
    }
}
