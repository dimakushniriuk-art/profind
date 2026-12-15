//! Richer previews, all in Rust: code with syntax colours, formatted
//! Markdown, CSV and Access tables as sortable grids, SVG drawings, font
//! samples, 3D models (STL, OBJ) and a side-by-side comparison of two files.

use std::ops::Range;
use std::sync::OnceLock;

/// Extra content of a preview beyond pictures and plain text.
#[derive(Default)]
pub enum Rich {
    #[default]
    None,
    /// Colours for the text: (byte range, dark-theme RGB, light-theme RGB).
    Code(Vec<(Range<usize>, [u8; 3], [u8; 3])>),
    /// The text is Markdown, shown formatted.
    Markdown,
    Tables(Vec<Table>),
    /// Audio or video, played in the panel.
    Media { video: bool, seconds: Option<u64> },
}

pub struct Table {
    pub name: String,
    pub header: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// Rows not shown (the file has more).
    pub more: usize,
}

const MAX_ROWS: usize = 2000;

pub const CODE_EXTS: &[&str] = &[
    "rs", "js", "ts", "tsx", "jsx", "py", "c", "h", "cpp", "hpp", "cs", "java", "go", "html", "css", "scss", "sql", "sh", "ps1", "bat", "cmd",
    "php", "rb", "kt", "swift", "lua", "json", "xml", "yml", "yaml", "toml", "ini", "vbs", "bas", "tex", "dart", "vue",
];
pub const AUDIO_EXTS: &[&str] = &["mp3", "flac", "wav", "ogg", "oga", "m4a", "aac", "aiff", "aif"];
pub const VIDEO_EXTS: &[&str] = &["mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv"];
pub const FONT_EXTS: &[&str] = &["ttf", "otf", "ttc"];
pub const MODEL_EXTS: &[&str] = &["stl", "obj"];

// ---------------------------------------------------------------- code

fn syntaxes() -> &'static (syntect::parsing::SyntaxSet, syntect::highlighting::ThemeSet) {
    static S: OnceLock<(syntect::parsing::SyntaxSet, syntect::highlighting::ThemeSet)> = OnceLock::new();
    S.get_or_init(|| (syntect::parsing::SyntaxSet::load_defaults_newlines(), syntect::highlighting::ThemeSet::load_defaults()))
}

/// Syntax colours for `text`, for the dark and the light theme.
pub fn highlight(text: &str, ext: &str) -> Option<Rich> {
    use syntect::easy::HighlightLines;
    use syntect::util::LinesWithEndings;
    let (ss, ts) = syntaxes();
    let syntax = ss.find_syntax_by_extension(ext).or_else(|| match ext {
        "ps1" | "bat" | "cmd" => ss.find_syntax_by_extension("sh"),
        "ts" | "tsx" | "jsx" | "vue" => ss.find_syntax_by_extension("js"),
        "toml" | "ini" => ss.find_syntax_by_extension("yaml"),
        "kt" | "swift" | "dart" => ss.find_syntax_by_extension("java"),
        "scss" => ss.find_syntax_by_extension("css"),
        "vbs" | "bas" => ss.find_syntax_by_extension("vb"),
        _ => None,
    })?;
    let dark = ts.themes.get("base16-ocean.dark")?;
    let light = ts.themes.get("InspiredGitHub")?;
    let mut hd = HighlightLines::new(syntax, dark);
    let mut hl = HighlightLines::new(syntax, light);
    let mut out = Vec::new();
    let mut at = 0usize;
    // Long files: colour the start, the rest stays plain.
    for line in LinesWithEndings::from(text).take(4000) {
        let a = hd.highlight_line(line, ss).ok()?;
        let b = hl.highlight_line(line, ss).ok()?;
        // Same tokenisation for both themes: walk them together.
        let mut off = at;
        for ((sa, ta), (sb, _)) in a.iter().zip(b.iter()) {
            let c = |s: &syntect::highlighting::Style| [s.foreground.r, s.foreground.g, s.foreground.b];
            out.push((off..off + ta.len(), c(sa), c(sb)));
            off += ta.len();
        }
        at += line.len();
    }
    Some(Rich::Code(out))
}

// ---------------------------------------------------------------- tables

pub fn csv_table(path: &str, ext: &str) -> Option<Rich> {
    let delim = if ext == "tsv" { b'\t' } else { sniff_delimiter(path) };
    let mut rd = csv::ReaderBuilder::new().delimiter(delim).flexible(true).has_headers(true).from_path(path).ok()?;
    let header: Vec<String> = rd.headers().ok()?.iter().map(str::to_string).collect();
    let mut rows = Vec::new();
    let mut more = 0;
    for r in rd.records() {
        let Ok(r) = r else { continue };
        if rows.len() < MAX_ROWS {
            rows.push(r.iter().map(str::to_string).collect());
        } else {
            more += 1;
        }
    }
    let name = std::path::Path::new(path).file_name()?.to_string_lossy().into_owned();
    Some(Rich::Tables(vec![Table { name, header, rows, more }]))
}

/// Comma, semicolon (Italian Excel) or tab, whichever the first line has most.
fn sniff_delimiter(path: &str) -> u8 {
    use std::io::BufRead;
    let mut line = String::new();
    if let Ok(f) = std::fs::File::open(path) {
        let _ = std::io::BufReader::new(f).read_line(&mut line);
    }
    [b';', b'\t', b',', b'|'].into_iter().max_by_key(|d| line.bytes().filter(|b| b == d).count()).unwrap_or(b',')
}

/// The tables of an Access database (.mdb, .accdb): up to 20, 500 rows each.
pub fn access_tables(path: &str) -> Option<Rich> {
    use jetdb::{find_table, read_catalog, read_table_def, table_names, PageReader, TableRows};
    let p = path.to_string();
    std::panic::catch_unwind(move || {
        let mut reader = PageReader::open(&p).ok()?;
        let names = table_names(&mut reader).ok()?;
        let catalog = read_catalog(&mut reader).ok()?;
        let mut out = Vec::new();
        for name in names.iter().take(20) {
            let Ok(entry) = find_table(&catalog, name) else { continue };
            let Ok(def) = read_table_def(&mut reader, &entry.name, entry.table_page) else { continue };
            let header: Vec<String> = def.columns.iter().map(|c| c.name.clone()).collect();
            let calc = std::collections::HashMap::new();
            let mut it = TableRows::new(&def, &calc);
            let mut rows = Vec::new();
            while rows.len() < 500 {
                match it.next_row(&mut reader) {
                    Ok(Some(r)) => rows.push(r.values.iter().map(jet_value).collect()),
                    _ => break,
                }
            }
            let more = (def.num_rows as usize).saturating_sub(rows.len());
            out.push(Table { name: name.clone(), header, rows, more });
        }
        (!out.is_empty()).then_some(Rich::Tables(out))
    })
    .ok()
    .flatten()
}

fn jet_value(v: &jetdb::Value) -> String {
    use jetdb::Value as V;
    match v {
        V::Null => String::new(),
        V::Bool(b) => if *b { "✓".into() } else { String::new() },
        V::Byte(n) => n.to_string(),
        V::Int(n) => n.to_string(),
        V::Long(n) => n.to_string(),
        V::BigInt(n) => n.to_string(),
        V::Float(n) => n.to_string(),
        V::Double(n) => n.to_string(),
        V::Text(s) | V::Money(s) | V::Numeric(s) | V::Guid(s) | V::DateTimeExtended(s) => s.clone(),
        V::Binary(b) => format!("({} byte)", b.len()),
        V::Timestamp(days) => {
            // Days since 1899-12-30.
            let base = chrono::NaiveDate::from_ymd_opt(1899, 12, 30).and_then(|d| d.and_hms_opt(0, 0, 0));
            base.map(|b| (b + chrono::Duration::milliseconds((days * 86_400_000.0) as i64)).format("%d/%m/%Y %H:%M").to_string()).unwrap_or_default()
        }
        _ => String::new(),
    }
}

/// Compares two cells the way people expect: numbers by value, text alphabetically.
pub fn cell_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let num = |s: &str| s.trim().replace('.', "").replace(',', ".").parse::<f64>().ok();
    match (num(a), num(b)) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
        _ => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

// ---------------------------------------------------------------- pictures

pub fn svg(path: &str, px: u32) -> Option<egui::ColorImage> {
    use resvg::{tiny_skia, usvg};
    let data = std::fs::read(path).ok()?;
    // System fonts for <text>, loaded once and only when a drawing has text.
    static FONTS: OnceLock<usvg::FontdbResolver> = OnceLock::new();
    let fonts = FONTS.get_or_init(usvg::FontdbResolver::system);
    let resolvers = usvg::Resolvers { font: fonts, ..Default::default() };
    let tree = usvg::Tree::from_data(&data, &usvg::Options::default(), &resolvers).ok()?;
    let size = tree.size();
    let scale = (px as f32 / size.width().max(size.height())).min(8.0);
    let (w, h) = (((size.width() * scale).ceil() as u32).max(1), ((size.height() * scale).ceil() as u32).max(1));
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    Some(egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], pixmap.data()))
}

/// The font's name and sample lines at a few sizes, dark text on white.
pub fn font_sample(path: &str) -> Option<egui::ColorImage> {
    use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
    let data = std::fs::read(path).ok()?;
    let font = FontRef::try_from_slice_and_index(&data, 0).ok()?;
    let name = std::path::Path::new(path).file_stem()?.to_string_lossy().into_owned();
    let lines: Vec<(String, f32)> = vec![
        (name, 54.0),
        ("ABCDEFGHIJKLMNOPQRSTUVWXYZ".into(), 34.0),
        ("abcdefghijklmnopqrstuvwxyz".into(), 34.0),
        ("0123456789 àèéìòù €$%&@ ?!".into(), 34.0),
        ("La volpe veloce salta sopra il cane pigro.".into(), 28.0),
        ("The quick brown fox jumps over the lazy dog.".into(), 22.0),
        ("Scovo trova tutto in un istante.".into(), 16.0),
    ];
    let w = 1200usize;
    let h: usize = lines.iter().map(|(_, s)| (*s * 1.5) as usize).sum::<usize>() + 60;
    let mut img = vec![255u8; w * h * 4];
    let mut y = 30.0f32;
    for (text, size) in &lines {
        let sf = font.as_scaled(PxScale::from(*size));
        let base = y + sf.ascent();
        let mut x = 30.0f32;
        let mut prev = None;
        for ch in text.chars() {
            let id = sf.glyph_id(ch);
            if let Some(p) = prev {
                x += sf.kern(p, id);
            }
            let g = id.with_scale_and_position(PxScale::from(*size), ab_glyph::point(x, base));
            x += sf.h_advance(id);
            prev = Some(id);
            if let Some(o) = font.outline_glyph(g) {
                let b = o.px_bounds();
                o.draw(|gx, gy, c| {
                    let px = b.min.x as i32 + gx as i32;
                    let py = b.min.y as i32 + gy as i32;
                    if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                        let i = (py as usize * w + px as usize) * 4;
                        let v = (255.0 * (1.0 - c.clamp(0.0, 1.0))) as u8;
                        for k in 0..3 {
                            img[i + k] = img[i + k].min(v);
                        }
                    }
                });
            }
        }
        y += size * 1.5;
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &img))
}

/// A shaded view of an STL or OBJ model, seen from above and to the side.
pub fn model(path: &str, px: u32) -> Option<egui::ColorImage> {
    let tris = if path.to_lowercase().ends_with(".stl") { stl(path)? } else { obj(path)? };
    if tris.is_empty() {
        return None;
    }
    // Fit to the view: centre and scale.
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for t in &tris {
        for v in t {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
    }
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    let ext = (0..3).map(|k| hi[k] - lo[k]).fold(0.0f32, f32::max).max(1e-6);
    let (w, h) = (px as usize, (px as f32 * 0.8) as usize);
    let scale = w.min(h) as f32 * 0.8 / ext;
    // Rotate 35° around the vertical axis and tilt 25°.
    let (ay, ax) = (35f32.to_radians(), 25f32.to_radians());
    let rot = |v: &[f32; 3]| -> [f32; 3] {
        let (x, y, z) = (v[0] - c[0], v[1] - c[1], v[2] - c[2]);
        // Models are usually Z-up: make Z the screen's up.
        let (x, y, z) = (x, z, -y);
        let (x, z) = (x * ay.cos() + z * ay.sin(), -x * ay.sin() + z * ay.cos());
        let (y, z) = (y * ax.cos() - z * ax.sin(), y * ax.sin() + z * ax.cos());
        [x, y, z]
    };
    let mut zbuf = vec![f32::MIN; w * h];
    let mut img = vec![0u8; w * h * 4];
    let light = { let l = [-0.4f32, 0.6, 0.7]; let n = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt(); [l[0] / n, l[1] / n, l[2] / n] };
    for t in tris.iter().take(3_000_000) {
        let p: Vec<[f32; 3]> = t.iter().map(rot).collect();
        let e1 = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
        let e2 = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
        let mut n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if len == 0.0 {
            continue;
        }
        n = [n[0] / len, n[1] / len, n[2] / len];
        let shade = 0.25 + 0.75 * (n[0] * light[0] + n[1] * light[1] + n[2] * light[2]).abs();
        let s: Vec<(f32, f32, f32)> = p.iter().map(|v| (w as f32 / 2.0 + v[0] * scale, h as f32 / 2.0 - v[1] * scale, v[2])).collect();
        let minx = s.iter().map(|v| v.0).fold(f32::MAX, f32::min).max(0.0) as usize;
        let maxx = (s.iter().map(|v| v.0).fold(f32::MIN, f32::max).min(w as f32 - 1.0)).max(0.0) as usize;
        let miny = s.iter().map(|v| v.1).fold(f32::MAX, f32::min).max(0.0) as usize;
        let maxy = (s.iter().map(|v| v.1).fold(f32::MIN, f32::max).min(h as f32 - 1.0)).max(0.0) as usize;
        let area = (s[1].0 - s[0].0) * (s[2].1 - s[0].1) - (s[2].0 - s[0].0) * (s[1].1 - s[0].1);
        if area.abs() < 1e-9 {
            continue;
        }
        for y in miny..=maxy {
            for x in minx..=maxx {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let w0 = ((s[1].0 - fx) * (s[2].1 - fy) - (s[2].0 - fx) * (s[1].1 - fy)) / area;
                let w1 = ((s[2].0 - fx) * (s[0].1 - fy) - (s[0].0 - fx) * (s[2].1 - fy)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let z = w0 * s[0].2 + w1 * s[1].2 + w2 * s[2].2;
                let i = y * w + x;
                if z > zbuf[i] {
                    zbuf[i] = z;
                    let k = i * 4;
                    img[k] = (90.0 * shade + 40.0) as u8;
                    img[k + 1] = (150.0 * shade + 40.0) as u8;
                    img[k + 2] = (230.0 * shade + 25.0) as u8;
                    img[k + 3] = 255;
                }
            }
        }
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &img))
}

type Tri = [[f32; 3]; 3];

fn stl(path: &str) -> Option<Vec<Tri>> {
    let data = std::fs::read(path).ok()?;
    let ascii = data.starts_with(b"solid") && data.windows(5).take(4096).any(|w| w == b"facet");
    let mut out = Vec::new();
    if ascii {
        let text = String::from_utf8_lossy(&data);
        let mut cur: Vec<[f32; 3]> = Vec::new();
        for line in text.lines() {
            let mut it = line.split_whitespace();
            if it.next() == Some("vertex") {
                let v: Vec<f32> = it.filter_map(|x| x.parse().ok()).collect();
                if v.len() == 3 {
                    cur.push([v[0], v[1], v[2]]);
                }
                if cur.len() == 3 {
                    out.push([cur[0], cur[1], cur[2]]);
                    cur.clear();
                }
            }
        }
    } else {
        let n = u32::from_le_bytes(data.get(80..84)?.try_into().ok()?) as usize;
        for i in 0..n {
            let o = 84 + i * 50;
            let rec = data.get(o..o + 50)?;
            let f = |k: usize| f32::from_le_bytes(rec[k..k + 4].try_into().unwrap());
            out.push([[f(12), f(16), f(20)], [f(24), f(28), f(32)], [f(36), f(40), f(44)]]);
        }
    }
    Some(out)
}

fn obj(path: &str) -> Option<Vec<Tri>> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut verts: Vec<[f32; 3]> = Vec::new();
    let mut out = Vec::new();
    for line in text.lines() {
        let mut it = line.split_whitespace();
        match it.next() {
            Some("v") => {
                let v: Vec<f32> = it.take(3).filter_map(|x| x.parse().ok()).collect();
                if v.len() == 3 {
                    verts.push([v[0], v[1], v[2]]);
                }
            }
            Some("f") => {
                let idx: Vec<usize> = it
                    .filter_map(|x| x.split('/').next()?.parse::<i64>().ok())
                    .filter_map(|i| if i > 0 { Some(i as usize - 1) } else { verts.len().checked_sub(i.unsigned_abs() as usize) })
                    .collect();
                // Fan triangulation of polygons.
                for k in 1..idx.len().saturating_sub(1) {
                    if let (Some(a), Some(b), Some(c)) = (verts.get(idx[0]), verts.get(idx[k]), verts.get(idx[k + 1])) {
                        out.push([*a, *b, *c]);
                    }
                }
            }
            _ => {}
        }
    }
    Some(out)
}

// ---------------------------------------------------------------- markdown

/// Markdown as a formatted layout: headings, bold, italic, code, lists, quotes, links.
pub fn markdown_job(md: &str, base: f32, wrap: f32, text: egui::Color32, accent: egui::Color32, weak: egui::Color32) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    use egui::FontId;
    use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    let (mut bold, mut italic, mut code_block, mut link, mut quote) = (0, 0, false, false, 0);
    let mut heading: Option<HeadingLevel> = None;
    let mut lists: Vec<Option<u64>> = Vec::new();
    let fmt = |bold: i32, italic: i32, heading: Option<HeadingLevel>, code: bool, link: bool, quote: i32| {
        let size = match heading {
            Some(HeadingLevel::H1) => base * 1.7,
            Some(HeadingLevel::H2) => base * 1.4,
            Some(HeadingLevel::H3) => base * 1.2,
            Some(_) => base * 1.05,
            None => base,
        };
        let font = if code {
            FontId::monospace(base * 0.92)
        } else if bold > 0 || heading.is_some() {
            FontId::new(size, crate::theme::bold())
        } else {
            FontId::proportional(size)
        };
        let color = if link { accent } else if quote > 0 { weak } else { text };
        let mut f = TextFormat { font_id: font, color, italics: italic > 0, underline: if link { egui::Stroke::new(1.0, accent) } else { egui::Stroke::NONE }, ..Default::default() };
        if code {
            f.background = weak.gamma_multiply(0.18);
        }
        f
    };
    let push = |job: &mut LayoutJob, s: &str, f: TextFormat| job.append(s, 0.0, f);
    for ev in Parser::new_ext(md, pulldown_cmark::Options::ENABLE_TABLES | pulldown_cmark::Options::ENABLE_STRIKETHROUGH | pulldown_cmark::Options::ENABLE_TASKLISTS) {
        match ev {
            Event::Start(Tag::Heading { level, .. }) => {
                if !job.text.is_empty() {
                    push(&mut job, "\n", fmt(0, 0, None, false, false, 0));
                }
                heading = Some(level);
            }
            Event::End(TagEnd::Heading(_)) => {
                heading = None;
                push(&mut job, "\n", fmt(0, 0, None, false, false, 0));
            }
            Event::Start(Tag::Paragraph) => {}
            Event::End(TagEnd::Paragraph) => push(&mut job, "\n\n", fmt(0, 0, None, false, false, 0)),
            Event::Start(Tag::Strong) => bold += 1,
            Event::End(TagEnd::Strong) => bold -= 1,
            Event::Start(Tag::Emphasis) => italic += 1,
            Event::End(TagEnd::Emphasis) => italic -= 1,
            Event::Start(Tag::Link { .. }) => link = true,
            Event::End(TagEnd::Link) => link = false,
            Event::Start(Tag::BlockQuote(_)) => quote += 1,
            Event::End(TagEnd::BlockQuote(_)) => quote -= 1,
            Event::Start(Tag::CodeBlock(_)) => code_block = true,
            Event::End(TagEnd::CodeBlock) => {
                code_block = false;
                push(&mut job, "\n", fmt(0, 0, None, false, false, 0));
            }
            Event::Start(Tag::List(start)) => lists.push(start),
            Event::End(TagEnd::List(_)) => {
                lists.pop();
                if lists.is_empty() {
                    push(&mut job, "\n", fmt(0, 0, None, false, false, 0));
                }
            }
            Event::Start(Tag::Item) => {
                let depth = lists.len().saturating_sub(1);
                let bullet = match lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{}. ", *n - 1)
                    }
                    _ => "•  ".to_string(),
                };
                push(&mut job, &format!("{}{bullet}", "    ".repeat(depth)), fmt(0, 0, None, false, false, quote));
            }
            Event::End(TagEnd::Item) => push(&mut job, "\n", fmt(0, 0, None, false, false, 0)),
            Event::Text(t) => push(&mut job, &t, fmt(bold, italic, heading, code_block, link, quote)),
            Event::Code(t) => push(&mut job, &t, fmt(bold, italic, heading, true, link, quote)),
            Event::SoftBreak => push(&mut job, " ", fmt(0, 0, None, false, false, 0)),
            Event::HardBreak => push(&mut job, "\n", fmt(0, 0, None, false, false, 0)),
            Event::Rule => push(&mut job, "────────────\n", fmt(0, 0, None, false, false, 1)),
            Event::TaskListMarker(done) => push(&mut job, if done { "☑ " } else { "☐ " }, fmt(0, 0, None, false, false, 0)),
            Event::Start(Tag::TableCell) => {}
            Event::End(TagEnd::TableCell) => push(&mut job, "   ", fmt(0, 0, None, false, false, 0)),
            Event::End(TagEnd::TableRow | TagEnd::TableHead) => push(&mut job, "\n", fmt(0, 0, None, false, false, 0)),
            _ => {}
        }
    }
    job
}

// ---------------------------------------------------------------- compare

pub enum DiffLine {
    Same(String),
    Removed(String),
    Added(String),
}

/// Line-by-line differences between two text files.
pub fn diff(a: &str, b: &str) -> Vec<DiffLine> {
    use similar::{ChangeTag, TextDiff};
    let d = TextDiff::from_lines(a, b);
    d.iter_all_changes()
        .take(20_000)
        .map(|c| {
            let s = c.value().trim_end_matches(['\n', '\r']).to_string();
            match c.tag() {
                ChangeTag::Equal => DiffLine::Same(s),
                ChangeTag::Delete => DiffLine::Removed(s),
                ChangeTag::Insert => DiffLine::Added(s),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diffs_lines() {
        let d = diff("a\nb\nc\n", "a\nB\nc\n");
        assert!(matches!(d[1], DiffLine::Removed(ref s) if s == "b"));
        assert!(matches!(d[2], DiffLine::Added(ref s) if s == "B"));
    }

    #[test]
    fn sorts_numbers_and_text() {
        assert_eq!(cell_cmp("9", "10"), std::cmp::Ordering::Less);
        assert_eq!(cell_cmp("1.200,50", "999"), std::cmp::Ordering::Greater);
        assert_eq!(cell_cmp("b", "A"), std::cmp::Ordering::Greater);
    }

    #[test]
    fn highlights_rust() {
        let Some(Rich::Code(spans)) = highlight("fn main() { let x = 1; }\n", "rs") else { panic!() };
        assert!(spans.len() > 3);
    }

    #[test]
    fn renders_obj_cube() {
        let dir = std::env::temp_dir().join("scovo-obj-test");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.obj");
        std::fs::write(&p, "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\nf 1 2 3 4\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\n").unwrap();
        let img = model(p.to_str().unwrap(), 200).unwrap();
        assert!(img.pixels().iter().any(|c| c.a() == 255));
    }
}
