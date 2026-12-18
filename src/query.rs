//! Search syntax.
//!
//! ```text
//! fattura 2026          every word must appear in the name (any order)
//! "rapporto finale"     exact phrase, spaces included
//! foto|video   foto OR video
//! -bozza  !bozza        exclude names containing the word
//! *.pdf  img_????.jpg   wildcards match the whole name
//! regex:^IMG_\d+        regular expression on the name
//! progetti\2026  path:clienti   match anywhere in the full path
//! ext:pdf,docx          extensions
//! type:immagine         category (cartella, pdf, documento, immagine, video, audio, archivio, codice, app)
//! size:>10mb  size:1mb..50mb  size:<100kb
//! date:oggi  date:settimana  date:2026  date:>2026-03-01  date:2026-01..2026-06
//! folder:  file:        only folders / only files
//! tag:lavoro  fav:      labelled / favourite items
//! big:                  biggest files first
//! dupe:                 identical files (same content)
//! ```

use crate::category as cat;
use chrono::{Datelike, Local, NaiveDate, TimeZone};
use memchr::memmem::Finder;
use regex::bytes::Regex;

// Not boxed: `Sub` is matched against every name in the index, and a
// pointer hop there costs more than the bigger enum.
#[allow(clippy::large_enum_variant)]
pub enum Matcher {
    Sub(Finder<'static>),
    Re(Regex),
}

impl Matcher {
    #[inline]
    pub fn is_match(&self, hay: &[u8]) -> bool {
        match self {
            Matcher::Sub(f) => f.find(hay).is_some(),
            Matcher::Re(r) => r.is_match(hay),
        }
    }
}

pub struct Term {
    /// Any alternative may match (`a|b`).
    pub alts: Vec<Matcher>,
    pub negate: bool,
    /// Matched against the full path instead of the name.
    pub path: bool,
}

#[derive(Default)]
pub struct Query {
    pub terms: Vec<Term>,
    /// Lowercase extensions with leading dot.
    pub exts: Vec<Vec<u8>>,
    pub cat_mask: u32,
    pub size: Option<(u64, u64)>,
    pub date: Option<(i64, i64)>,
    pub dirs: Option<bool>,
    /// Plain words, used for ranking, highlighting and typo-tolerant retry.
    pub words: Vec<String>,
    /// Lowercase whole query text, for the exact-name bonus.
    pub raw: String,
    /// Parts of the query that could not be understood.
    pub errors: Vec<String>,
    /// Labels every result must carry (`tag:`, `fav:`).
    pub tags: Vec<String>,
    /// `raccolta:nome`: only the files in these collections.
    pub collections: Vec<String>,
    /// `foto:"cane spiaggia"`: pictures that show this (local AI).
    pub photo: Option<String>,
    /// `simili:"C:\\…\\file"`: files like this one.
    pub similar: Option<String>,
    /// `big:` biggest files first; `dupe:` identical files.
    pub mode: Mode,
    /// File properties: author, camera, title, duration, GPS.
    pub meta: crate::content::MetaFilter,
    /// How the query was read when written in plain language.
    pub understood: Option<String>,
    /// The text as typed, before the plain-language reading.
    pub typed: String,
    /// Categories picked with the filter tiles (not from the text).
    pub chip_mask: u32,
    /// `in:"C:\\cartella"`: only what is directly inside this folder.
    pub inside: Option<String>,
    /// Set by the engine for property filters: only these files (lowercase
    /// names for a cheap first check, then lowercase full paths).
    pub only: Option<(std::collections::HashSet<Vec<u8>>, std::collections::HashSet<String>)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    #[default]
    Normal,
    Big,
    Dupes,
    /// `recenti:` files opened from Scovo, latest first.
    Recent,
}

impl Query {
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
            && self.exts.is_empty()
            && self.cat_mask == 0
            && self.size.is_none()
            && self.date.is_none()
            && self.dirs.is_none()
            && self.tags.is_empty()
            && self.collections.is_empty()
            && self.photo.is_none()
            && self.similar.is_none()
            && self.mode == Mode::Normal
            && self.meta.is_empty()
            && self.only.is_none()
            && self.inside.is_none()
    }

    pub fn needs_meta(&self) -> bool {
        self.size.is_some() || self.date.is_some()
    }

    pub fn parse(text: &str, chip_cats: &[u8]) -> Query {
        Self::parse_as(text, chip_cats, true)
    }

    /// The words as written, without the plain-language reading: used when
    /// that reading finds nothing ("codice fiscale" is a file name, not
    /// "code files about fiscale").
    pub fn literal(&self) -> Query {
        let mut q = Self::parse_as(&self.typed, &[], false);
        q.cat_mask |= self.chip_mask;
        q.chip_mask = self.chip_mask;
        q
    }

    fn parse_as(typed: &str, chip_cats: &[u8], natural: bool) -> Query {
        // "pdf di marzo sulle fatture" → `type:pdf date:marzo fattur*`.
        let rewritten = if natural { crate::natural::rewrite(typed, Local::now().date_naive()) } else { None };
        let text = rewritten.as_deref().unwrap_or(typed);
        let mut q = Query { raw: text.trim().to_lowercase(), understood: rewritten.clone(), typed: typed.to_string(), ..Default::default() };
        q.cat_mask = chip_cats.iter().fold(0, |m, c| m | (1 << *c as u32));
        q.chip_mask = q.cat_mask;
        let mut join_next = false;
        let mut not_next = false;
        for mut tok in tokenize(text) {
            if !tok.quoted && (tok.text == "|" || tok.text == "OR" || tok.text == "O") {
                join_next = true;
                continue;
            }
            // AND is what spaces already mean; NOT / NON excludes the next word.
            if !tok.quoted && (tok.text == "AND" || tok.text == "E" || tok.text == "&&") {
                continue;
            }
            if !tok.quoted && (tok.text == "NOT" || tok.text == "NON") {
                not_next = true;
                continue;
            }
            if std::mem::take(&mut not_next) {
                tok.text.insert(0, '-');
                tok.quoted = false;
            }
            let Some(term) = q.token(&tok) else { continue };
            if join_next {
                if let Some(prev) = q.terms.last_mut() {
                    if prev.negate == term.negate && prev.path == term.path {
                        prev.alts.extend(term.alts);
                        join_next = false;
                        continue;
                    }
                }
            }
            join_next = false;
            q.terms.push(term);
        }
        q
    }

    /// Handles one token; returns a name/path term or applies a filter.
    fn token(&mut self, tok: &Tok) -> Option<Term> {
        let mut s = tok.text.as_str();
        let mut negate = false;
        if !tok.quoted && s.len() > 1 && (s.starts_with('-') || s.starts_with('!')) {
            negate = true;
            s = &s[1..];
        }
        // `/regex/` is a regular expression on the name.
        if !tok.quoted && s.len() > 2 && s.starts_with('/') && s.ends_with('/') {
            let pat = &s[1..s.len() - 1];
            return match regex::bytes::RegexBuilder::new(pat).case_insensitive(true).build() {
                Ok(r) => Some(Term { alts: vec![Matcher::Re(r)], negate, path: false }),
                Err(_) => {
                    self.errors.push(format!("regex non valida: {pat}"));
                    None
                }
            };
        }
        if !tok.quoted {
            if let Some((key, val)) = s.split_once(':') {
                let key = key.to_lowercase();
                // `C:\...` is a path, not a "c:" filter.
                if key.len() > 1 {
                    let val = val.trim_matches('"');
                    match key.as_str() {
                        "ext" | "estensione" => {
                            self.exts.extend(
                                val.split([',', ';', '|'])
                                    .filter(|e| !e.is_empty())
                                    .map(|e| format!(".{}", e.trim_start_matches('.').to_lowercase()).into_bytes()),
                            );
                            return None;
                        }
                        "type" | "tipo" => {
                            for v in val.split([',', '|']) {
                                match category_named(v) {
                                    Some(c) => self.cat_mask |= 1 << c as u32,
                                    None => self.errors.push(format!("tipo sconosciuto: {v}")),
                                }
                            }
                            return None;
                        }
                        "size" | "dim" | "dimensione" => {
                            match parse_size(val) {
                                Some(r) => self.size = Some(r),
                                None => self.errors.push(format!("dimensione non valida: {val}")),
                            }
                            return None;
                        }
                        "date" | "data" | "dm" | "modified" | "modificato" => {
                            match parse_date(val, Local::now().timestamp_millis()) {
                                Some(r) => self.date = Some(r),
                                None => self.errors.push(format!("data non valida: {val}")),
                            }
                            return None;
                        }
                        "folder" | "cartella" | "cartelle" => {
                            self.dirs = Some(true);
                            return if val.is_empty() { None } else { self.plain(val, negate, false, tok.quoted) };
                        }
                        "file" => {
                            self.dirs = Some(false);
                            return if val.is_empty() { None } else { self.plain(val, negate, false, tok.quoted) };
                        }
                        "path" | "percorso" => return self.plain(val, negate, true, true),
                        "in" | "dentro" | "inside" => {
                            if !val.is_empty() {
                                self.inside = Some(val.to_string());
                            }
                            return None;
                        }
                        "tag" | "etichetta" => {
                            self.tags.extend(val.split([',', '|']).map(crate::tags::normalize).filter(|t| !t.is_empty()));
                            return None;
                        }
                        "fav" | "preferiti" | "preferito" => {
                            self.tags.push(crate::tags::FAVORITE.to_string());
                            return if val.is_empty() { None } else { self.plain(val, negate, false, tok.quoted) };
                        }
                        "big" | "pesanti" | "grandi" => {
                            self.mode = Mode::Big;
                            self.dirs = Some(false);
                            return if val.is_empty() { None } else { self.plain(val, negate, false, tok.quoted) };
                        }
                        "foto" | "photo" | "vede" | "mostra" => {
                            if !val.is_empty() {
                                self.photo = Some(val.to_string());
                            }
                            return None;
                        }
                        "simili" | "simile" | "similar" | "like" => {
                            if !val.is_empty() {
                                self.similar = Some(val.to_string());
                            }
                            return None;
                        }
                        "raccolta" | "raccolte" | "collection" | "collezione" => {
                            self.collections.extend(val.split([',', '|']).map(crate::tags::normalize).filter(|t| !t.is_empty()));
                            if val.is_empty() {
                                self.collections.push("*".into());
                            }
                            return None;
                        }
                        "recenti" | "recent" | "aperti" | "cronologia" | "history" => {
                            self.mode = Mode::Recent;
                            return if val.is_empty() { None } else { self.plain(val, negate, false, tok.quoted) };
                        }
                        "dupe" | "dupes" | "duplicati" | "doppioni" => {
                            self.mode = Mode::Dupes;
                            self.dirs = Some(false);
                            return if val.is_empty() { None } else { self.plain(val, negate, false, tok.quoted) };
                        }
                        "autore" | "author" | "artista" | "artist" | "by" => {
                            if !val.is_empty() {
                                self.meta.people.push(val.to_string());
                            }
                            return None;
                        }
                        "titolo" | "title" => {
                            if !val.is_empty() {
                                self.meta.title.push(val.to_string());
                            }
                            return None;
                        }
                        "fotocamera" | "camera" | "macchina" => {
                            if !val.is_empty() {
                                self.meta.camera.push(val.to_string());
                            }
                            return None;
                        }
                        "durata" | "duration" | "lungo" => {
                            match parse_duration(val) {
                                Some(r) => self.meta.duration = Some(r),
                                None => self.errors.push(format!("durata non valida: {val}")),
                            }
                            return None;
                        }
                        "gps" | "luogo" | "posizione" | "geo" => {
                            self.meta.gps = true;
                            return None;
                        }
                        "regex" | "re" => {
                            return match regex::bytes::RegexBuilder::new(val).case_insensitive(true).build() {
                                Ok(r) => Some(Term { alts: vec![Matcher::Re(r)], negate, path: false }),
                                Err(_) => {
                                    self.errors.push(format!("regex non valida: {val}"));
                                    None
                                }
                            };
                        }
                        _ => {}
                    }
                }
            }
        }
        self.plain(s, negate, false, tok.quoted)
    }

    fn plain(&mut self, s: &str, negate: bool, force_path: bool, quoted: bool) -> Option<Term> {
        // `~parola`: from a plain-language query; the name may be singular or plural.
        if let Some(w) = s.strip_prefix('~').filter(|w| !w.is_empty() && !quoted) {
            let w = w.to_lowercase();
            if !negate {
                self.words.push(w.clone());
            }
            let st = crate::natural::stem(&w).to_string();
            return Some(Term { alts: vec![Matcher::Sub(Finder::new(st.as_bytes()).into_owned())], negate, path: false });
        }
        let low = s.to_lowercase();
        if low.is_empty() {
            return None;
        }
        let path = force_path || low.contains(['\\', '/']);
        let parts: Vec<&str> = if quoted { vec![low.as_str()] } else { low.split('|').filter(|p| !p.is_empty()).collect() };
        let mut alts = Vec::new();
        for p in parts {
            let p = if path { p.replace('/', "\\") } else { p.to_string() };
            if !quoted && (p.contains('*') || p.contains('?')) {
                match glob_regex(&p, path) {
                    Some(r) => alts.push(Matcher::Re(r)),
                    None => self.errors.push(format!("jolly non valido: {p}")),
                }
            } else {
                if !negate && !path {
                    self.words.push(p.clone());
                }
                alts.push(Matcher::Sub(Finder::new(p.as_bytes()).into_owned()));
            }
        }
        (!alts.is_empty()).then_some(Term { alts, negate, path })
    }
}

/// The folder of an `in:"…"` filter in `text`, if there is one.
pub fn inside_of(text: &str) -> Option<String> {
    tokenize(text).into_iter().find_map(|t| {
        let (k, v) = t.text.split_once(':')?;
        matches!(k.to_lowercase().as_str(), "in" | "dentro" | "inside").then(|| v.trim_matches('"').to_string()).filter(|v| !v.is_empty())
    })
}

/// A filter read from the query, shown under the search box as a small
/// removable label ("PDF ×", "ieri ×").
#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    /// What the label says, already translated.
    pub label: String,
    /// The query text without this filter (written as syntax).
    pub without: String,
}

/// The filters in `text`, also when it is written in plain language
/// ("pdf di ieri" gives a type chip and a date chip).
pub fn chips(text: &str) -> Vec<Chip> {
    let rewritten = crate::natural::rewrite(text, Local::now().date_naive());
    let base = rewritten.as_deref().unwrap_or(text);
    let toks = tokenize(base);
    let render = |t: &Tok| -> String {
        if t.quoted {
            format!("\"{}\"", t.text)
        } else if t.text.contains(char::is_whitespace) {
            match t.text.split_once(':') {
                Some((k, v)) => format!("{k}:\"{v}\""),
                None => format!("\"{}\"", t.text),
            }
        } else {
            t.text.clone()
        }
    };
    let mut out = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        let Some(label) = chip_label(t) else { continue };
        let without = toks.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, t)| render(t)).collect::<Vec<_>>().join(" ");
        out.push(Chip { label, without });
    }
    out
}

/// `2026-12-14..2026-12-20` → `14/12–20/12/2026`; other values unchanged.
fn pretty_dates(v: &str) -> String {
    let day = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok();
    let (a, b) = match v.split_once("..") {
        Some((a, b)) => (day(a), day(b)),
        None => (day(v), day(v)),
    };
    match (a, b) {
        (Some(a), Some(b)) if a == b => a.format("%d/%m/%Y").to_string(),
        (Some(a), Some(b)) if a.year() == b.year() => format!("{}–{}", a.format("%d/%m"), b.format("%d/%m/%Y")),
        (Some(a), Some(b)) => format!("{}–{}", a.format("%d/%m/%Y"), b.format("%d/%m/%Y")),
        _ => v.to_string(),
    }
}

fn chip_label(t: &Tok) -> Option<String> {
    use crate::i18n::tr;
    if t.quoted {
        return None;
    }
    let s = t.text.as_str();
    if s.len() > 1 && (s.starts_with('-') || s.starts_with('!')) && !s[1..].contains(':') {
        return Some(format!("{} {}", tr("senza"), &s[1..]));
    }
    let (k, v) = s.split_once(':')?;
    let k = k.trim_start_matches(['-', '!']).to_lowercase();
    if k.len() < 2 {
        return None;
    }
    let v = v.trim_matches('"');
    let name = match k.as_str() {
        "ext" | "estensione" => return Some(v.split([',', ';', '|']).filter(|e| !e.is_empty()).map(|e| format!(".{}", e.trim_start_matches('.'))).collect::<Vec<_>>().join(" ")),
        "type" | "tipo" => return Some(v.split([',', '|']).map(|c| category_named(c).map(|c| tr(cat::label(c)).to_string()).unwrap_or_else(|| c.to_string())).collect::<Vec<_>>().join(", ")),
        "folder" | "cartella" | "cartelle" => return Some(tr("Solo cartelle").to_string()),
        "file" => return Some(tr("Solo file").to_string()),
        "fav" | "preferiti" | "preferito" => return Some(tr("Preferiti").to_string()),
        "big" | "pesanti" | "grandi" => return Some(tr("I più grandi").to_string()),
        "dupe" | "dupes" | "duplicati" | "doppioni" => return Some(tr("Duplicati").to_string()),
        "recenti" | "recent" | "aperti" | "cronologia" | "history" => return Some(tr("Aperti di recente").to_string()),
        "gps" | "luogo" | "posizione" | "geo" => return Some(tr("Con posizione").to_string()),
        "size" | "dim" | "dimensione" => "Dimensione",
        "date" | "data" | "dm" | "modified" | "modificato" => "Data",
        "path" | "percorso" => "Percorso",
        "in" | "dentro" | "inside" => {
            let name = v.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().filter(|n| !n.is_empty()).unwrap_or(v);
            return Some(format!("{}: {name}", tr("Dentro")));
        }
        "tag" | "etichetta" => "Etichetta",
        "foto" | "photo" | "vede" | "mostra" => "Foto",
        "simili" | "simile" | "similar" | "like" => "Simili a",
        "raccolta" | "raccolte" | "collection" | "collezione" => "Raccolta",
        "autore" | "author" | "artista" | "artist" | "by" => "Autore",
        "titolo" | "title" => "Titolo",
        "fotocamera" | "camera" | "macchina" => "Fotocamera",
        "durata" | "duration" | "lungo" => "Durata",
        "regex" | "re" => "Regex",
        _ => return None,
    };
    let v = if name == "Simili a" { v.rsplit(['\\', '/']).next().unwrap_or(v) } else { v };
    let pretty;
    let v = if name == "Data" {
        pretty = pretty_dates(v);
        pretty.as_str()
    } else {
        v
    };
    Some(if v.is_empty() { tr(name).to_string() } else { format!("{}: {v}", tr(name)) })
}

struct Tok {
    text: String,
    quoted: bool,
}

/// Splits on whitespace, keeping "quoted phrases" (also inside `key:"..."`).
fn tokenize(text: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => {
                in_q = !in_q;
                quoted = true;
            }
            c if c.is_whitespace() && !in_q => {
                if !cur.is_empty() {
                    out.push(Tok { text: std::mem::take(&mut cur), quoted });
                }
                quoted = false;
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(Tok { text: cur, quoted });
    }
    // A quoted value after `key:` is a filter value, not a phrase.
    for t in &mut out {
        if t.quoted && t.text.contains(':') && !t.text.starts_with(':') {
            let key = t.text.split(':').next().unwrap_or("");
            if key.len() > 1 && key.chars().all(|c| c.is_alphabetic()) {
                t.quoted = false;
            }
        }
    }
    out
}

fn glob_regex(p: &str, path: bool) -> Option<Regex> {
    let mut re = String::from("(?i)");
    // On names a wildcard pattern covers the whole name; on paths, the tail.
    if !path {
        re.push('^');
    }
    for c in p.chars() {
        match c {
            '*' => re.push_str(".*"),
            '?' => re.push('.'),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
    }
    re.push('$');
    Regex::new(&re).ok()
}

fn category_named(v: &str) -> Option<u8> {
    Some(match v.to_lowercase().as_str() {
        "folder" | "cartella" | "cartelle" | "dir" => cat::FOLDER,
        "pdf" => cat::PDF,
        "doc" | "docx" | "word" => cat::WORD,
        "testo" | "text" | "txt" | "documento" | "documenti" | "document" | "docs" => cat::DOCUMENT,
        "xls" | "excel" | "foglio" | "fogli" | "sheet" => cat::SHEET,
        "dat" => cat::DAT,
        "csv" => cat::CSV,
        "mdb" | "access" | "database" => cat::MDB,
        "image" | "immagine" | "immagini" | "foto" | "img" | "picture" => cat::IMAGE,
        "video" | "film" => cat::VIDEO,
        "audio" | "musica" | "music" => cat::AUDIO,
        "zip" | "archive" | "archivio" | "archivi" => cat::ARCHIVE,
        "code" | "codice" | "sorgente" => cat::CODE,
        "app" | "exe" | "programma" | "programmi" => cat::APP,
        _ => return None,
    })
}

/// Seconds from `90`, `90s`, `3m`, `1h30m`, `1:30`, `1:02:03`.
fn seconds(s: &str) -> Option<u64> {
    let s = s.trim().to_lowercase();
    if s.contains(':') {
        return s.split(':').try_fold(0u64, |acc, p| Some(acc * 60 + p.parse::<u64>().ok()?));
    }
    let mut total = 0u64;
    let mut num = String::new();
    for c in s.chars() {
        if c.is_ascii_digit() {
            num.push(c);
            continue;
        }
        let n: u64 = num.parse().ok()?;
        num.clear();
        total += n * match c {
            'h' | 'o' => 3600,
            'm' => 60,
            's' => 1,
            _ => return None,
        };
    }
    if !num.is_empty() {
        total += num.parse::<u64>().ok()?;
    }
    Some(total)
}

/// `durata:>3m`, `<30s`, `1m..5m`, `10m` (about ten minutes).
pub fn parse_duration(v: &str) -> Option<(u64, u64)> {
    let v = v.trim();
    if let Some((a, b)) = v.split_once("..") {
        return Some((seconds(a)?, seconds(b)?));
    }
    if let Some(x) = v.strip_prefix(">=").or_else(|| v.strip_prefix('>')) {
        return Some((seconds(x)?, u64::MAX));
    }
    if let Some(x) = v.strip_prefix("<=").or_else(|| v.strip_prefix('<')) {
        return Some((0, seconds(x)?));
    }
    let s = seconds(v)?;
    // A single value: within 10% (at least 5 seconds) of it.
    let d = (s / 10).max(5);
    Some((s.saturating_sub(d), s + d))
}

fn parse_bytes(s: &str) -> Option<u64> {
    let s = s.trim().to_lowercase().replace(',', ".");
    let split = s.find(|c: char| c.is_alphabetic()).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let n: f64 = num.trim().parse().ok()?;
    let mult = match unit.trim() {
        "" | "b" => 1u64,
        "k" | "kb" => 1 << 10,
        "m" | "mb" => 1 << 20,
        "g" | "gb" => 1 << 30,
        "t" | "tb" => 1 << 40,
        _ => return None,
    };
    Some((n * mult as f64) as u64)
}

pub fn parse_size(v: &str) -> Option<(u64, u64)> {
    let v = v.trim();
    match v.to_lowercase().as_str() {
        "empty" | "vuoto" | "0" => return Some((0, 0)),
        "small" | "piccolo" => return Some((1, 1 << 20)),
        "big" | "grande" | "large" => return Some((100 << 20, u64::MAX)),
        _ => {}
    }
    if let Some((a, b)) = v.split_once("..") {
        return Some((parse_bytes(a)?, parse_bytes(b)?));
    }
    if let Some(x) = v.strip_prefix(">=") {
        return Some((parse_bytes(x)?, u64::MAX));
    }
    if let Some(x) = v.strip_prefix("<=") {
        return Some((0, parse_bytes(x)?));
    }
    if let Some(x) = v.strip_prefix('>') {
        return Some((parse_bytes(x)?.saturating_add(1), u64::MAX));
    }
    if let Some(x) = v.strip_prefix('<') {
        return Some((0, parse_bytes(x)?.saturating_sub(1)));
    }
    let n = parse_bytes(v)?;
    Some((n, n))
}

fn local_ms(d: NaiveDate) -> i64 {
    Local
        .from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap())
        .earliest()
        .map(|t| t.timestamp_millis())
        .unwrap_or(0)
}

/// Start and end (exclusive) of a day, month or year written as text.
fn date_span(s: &str) -> Option<(i64, i64)> {
    let parts: Vec<&str> = s.split(['-', '/', '.']).collect();
    let nums: Vec<i32> = parts.iter().map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let (start, end) = match nums.as_slice() {
        [y] if *y > 1900 => (NaiveDate::from_ymd_opt(*y, 1, 1)?, NaiveDate::from_ymd_opt(y + 1, 1, 1)?),
        [y, m] if *y > 1900 => {
            let s = NaiveDate::from_ymd_opt(*y, *m as u32, 1)?;
            let e = if *m == 12 { NaiveDate::from_ymd_opt(y + 1, 1, 1)? } else { NaiveDate::from_ymd_opt(*y, *m as u32 + 1, 1)? };
            (s, e)
        }
        [y, m, d] if *y > 1900 => {
            let s = NaiveDate::from_ymd_opt(*y, *m as u32, *d as u32)?;
            (s, s.succ_opt()?)
        }
        // Italian order: dd/mm/yyyy
        [d, m, y] if *y > 1900 => {
            let s = NaiveDate::from_ymd_opt(*y, *m as u32, *d as u32)?;
            (s, s.succ_opt()?)
        }
        _ => return None,
    };
    Some((local_ms(start), local_ms(end)))
}

pub fn parse_date(v: &str, now_ms: i64) -> Option<(i64, i64)> {
    let v = v.trim().to_lowercase();
    let today = Local.timestamp_millis_opt(now_ms).single()?.date_naive();
    let day = 86_400_000i64;
    let t0 = local_ms(today);
    let rel = match v.as_str() {
        "today" | "oggi" => Some((t0, t0 + day)),
        "yesterday" | "ieri" => Some((t0 - day, t0)),
        "week" | "settimana" | "7d" => Some((t0 - 6 * day, i64::MAX)),
        "month" | "mese" | "30d" => Some((t0 - 29 * day, i64::MAX)),
        "year" | "anno" => Some((local_ms(NaiveDate::from_ymd_opt(today.year(), 1, 1)?), i64::MAX)),
        _ => None,
    };
    if rel.is_some() {
        return rel;
    }
    // "settimana-scorsa", "mese scorso", "marzo", "ultimi-3-giorni"…
    if let Some((a, b)) = crate::natural::date_range(&v, today) {
        return Some((local_ms(a), local_ms(b.succ_opt()?) - 1));
    }
    if let Some((a, b)) = v.split_once("..") {
        return Some((date_span(a)?.0, date_span(b)?.1 - 1));
    }
    if let Some(x) = v.strip_prefix(">=").or_else(|| v.strip_prefix('>')) {
        let (s, e) = date_span(x)?;
        return Some((if v.starts_with(">=") { s } else { e }, i64::MAX));
    }
    if let Some(x) = v.strip_prefix("<=").or_else(|| v.strip_prefix('<')) {
        let (s, e) = date_span(x)?;
        return Some((1, if v.starts_with("<=") { e - 1 } else { s - 1 }));
    }
    let (s, e) = date_span(&v)?;
    Some((s, e - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collections_and_recent() {
        let q = Query::parse("raccolta:Viaggio pdf", &[]);
        assert_eq!(q.collections, vec!["viaggio".to_string()]);
        assert!(!q.is_empty());
        assert_eq!(Query::parse("raccolta:", &[]).collections, vec!["*".to_string()]);
        let q = Query::parse("recenti:", &[]);
        assert_eq!(q.mode, Mode::Recent);
    }

    #[test]
    fn parses_filters() {
        let q = Query::parse(r#"fattura -bozza "rapporto finale" ext:pdf,docx size:>1mb type:immagine"#, &[]);
        assert_eq!(q.terms.len(), 3);
        assert!(q.terms[1].negate);
        assert_eq!(q.words, ["fattura", "rapporto finale"]);
        assert_eq!(q.exts, [b".pdf".to_vec(), b".docx".to_vec()]);
        assert_eq!(q.size, Some(((1 << 20) + 1, u64::MAX)));
        assert_eq!(q.cat_mask, 1 << cat::IMAGE);
        assert!(q.errors.is_empty());
    }

    #[test]
    fn operators_regex_and_properties() {
        let q = Query::parse("relazione NOT bozza AND /^rel.*\\.pdf$/ autore:rossi durata:>3m gps:", &[]);
        assert_eq!(q.terms.len(), 3);
        assert!(q.terms[1].negate);
        assert!(q.terms[2].alts[0].is_match(b"relazione.pdf"));
        assert_eq!(q.meta.people, ["rossi"]);
        assert_eq!(q.meta.duration, Some((180, u64::MAX)));
        assert!(q.meta.gps);
        assert_eq!(parse_duration("1:30"), Some((81, 99)));
        assert_eq!(parse_duration("1m..5m"), Some((60, 300)));
    }

    #[test]
    fn plain_language_matches_plurals() {
        let q = Query::parse("pdf di marzo sulle fatture", &[]);
        assert_eq!(q.cat_mask, 1 << cat::PDF);
        assert!(q.date.is_some());
        assert!(q.terms[0].alts[0].is_match(b"fattura-2026-03.pdf"));
        assert!(q.understood.is_some());
    }

    #[test]
    fn chips_from_syntax_and_plain_language() {
        let c = chips("fattura ext:pdf date:ieri -bozza");
        let labels: Vec<&str> = c.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, vec![".pdf", "Data: ieri", "senza bozza"]);
        assert_eq!(c[0].without, "fattura date:ieri -bozza");
        assert!(chips("fattura 2026").is_empty());
        assert_eq!(inside_of("in:\"C:\\Users\\Dima\" pdf").as_deref(), Some("C:\\Users\\Dima"));
        assert_eq!(chips("in:\"C:\\Users\\Dima\"")[0].label, "Dentro: Dima");
        assert_eq!(pretty_dates("2026-12-14..2026-12-14"), "14/12/2026");
        assert_eq!(pretty_dates("2026-12-14..2026-12-20"), "14/12–20/12/2026");
        assert_eq!(pretty_dates("ieri"), "ieri");
        // "C:\\..." is a path, not a filter.
        assert!(chips("C:\\Users").is_empty());
        let plain = chips("pdf di ieri");
        assert!(plain.len() >= 2, "{plain:?}");
    }

    #[test]
    fn alternatives_and_paths() {
        let q = Query::parse("foto|video OR audio clienti\\2026 C:\\Users", &[]);
        assert_eq!(q.terms.len(), 3);
        assert_eq!(q.terms[0].alts.len(), 3);
        assert!(q.terms[1].path && q.terms[2].path);
        assert!(q.terms[2].alts[0].is_match(b"c:\\users\\dima"));
    }

    #[test]
    fn wildcards_and_regex() {
        let q = Query::parse("img_????.jpg regex:^a\\d", &[]);
        assert!(q.terms[0].alts[0].is_match(b"img_0001.jpg"));
        assert!(!q.terms[0].alts[0].is_match(b"img_01.jpg"));
        assert!(!q.terms[0].alts[0].is_match(b"x_img_0001.jpg"));
        assert!(q.terms[1].alts[0].is_match(b"a1.txt"));
        assert!(Query::parse("regex:(", &[]).errors.len() == 1);
    }

    #[test]
    fn sizes_and_dates() {
        assert_eq!(parse_size("1mb..2mb"), Some((1 << 20, 2 << 20)));
        assert_eq!(parse_size("<1kb"), Some((0, 1023)));
        assert_eq!(parse_size("1,5k"), Some((1536, 1536)));
        assert!(parse_size("abc").is_none());

        let now = local_ms(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap()) + 3_600_000;
        let (s, e) = parse_date("oggi", now).unwrap();
        assert!(s <= now && now < e);
        let (s, e) = parse_date("2026-03", now).unwrap();
        assert_eq!(s, local_ms(NaiveDate::from_ymd_opt(2026, 3, 1).unwrap()));
        assert_eq!(e, local_ms(NaiveDate::from_ymd_opt(2026, 4, 1).unwrap()) - 1);
        let (s, _) = parse_date(">2026-01-01", now).unwrap();
        assert_eq!(s, local_ms(NaiveDate::from_ymd_opt(2026, 1, 2).unwrap()));
        let (s, e) = parse_date("14/12/2026", now).unwrap();
        assert!(s <= now && now <= e);
        assert!(parse_date("presto", now).is_none());
    }

    #[test]
    fn photo_and_similar() {
        let q = Query::parse(r#"foto:"cane in spiaggia" simili:"C:\foto\a.jpg""#, &[]);
        assert_eq!(q.photo.as_deref(), Some("cane in spiaggia"));
        assert_eq!(q.similar.as_deref(), Some("C:\\foto\\a.jpg"));
        assert!(!q.is_empty());
    }

    #[test]
    fn quoted_filter_value() {
        let q = Query::parse(r#"path:"program files" ext:exe"#, &[]);
        assert_eq!(q.terms.len(), 1);
        assert!(q.terms[0].path);
        assert!(q.terms[0].alts[0].is_match(b"c:\\program files\\x"));
    }
}

#[cfg(test)]
mod example_tests {
    #[test]
    fn start_page_examples_are_understood() {
        for ex in ["pdf di ieri", "foto della settimana", "pdf from yesterday", "photos from this week"] {
            assert!(!super::chips(ex).is_empty(), "{ex}");
        }
    }
}
