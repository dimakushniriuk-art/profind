//! Plain-language queries, in Italian and English: "pdf di marzo sulle
//! fatture", "foto della settimana scorsa scattate con iphone", "video più
//! lunghi di 10 minuti", "documenti scritti da Mario Rossi". They are
//! rewritten into the filter syntax (`type:pdf date:2026-03 ~fatture`), and the
//! rewritten query is shown under the search box so the user sees how it
//! was read.

use chrono::{Datelike, Duration, NaiveDate};

const STOP: &[&str] = &[
    "di", "del", "della", "dei", "delle", "degli", "dello", "dell", "d", "da", "dal", "dalla", "dai", "in", "nel", "nella", "nei", "nelle", "su",
    "sul", "sulla", "sulle", "sui", "con", "per", "tra", "fra", "a", "al", "alla", "ai", "alle", "il", "lo", "la", "l", "i", "gli", "le", "un",
    "una", "uno", "che", "e", "ed", "mi", "trova", "trovami", "cerca", "cercami", "mostra", "mostrami", "voglio", "tutti", "tutte", "miei", "mie",
    "mio", "mia", "riguardo", "relativi", "relative", "su", "file", "the", "of", "on", "about", "from", "with", "for", "an", "and", "find", "show",
    "me", "all", "my", "files", "in", "to", "that", "are", "sono", "ho", "fatto", "fatti", "modificati", "modificate", "modificato", "salvati",
    "salvate", "creati", "create",
];

const MONTHS: &[(&str, u32)] = &[
    ("gennaio", 1), ("febbraio", 2), ("marzo", 3), ("aprile", 4), ("maggio", 5), ("giugno", 6), ("luglio", 7), ("agosto", 8), ("settembre", 9),
    ("ottobre", 10), ("novembre", 11), ("dicembre", 12), ("january", 1), ("february", 2), ("march", 3), ("april", 4), ("may", 5), ("june", 6),
    ("july", 7), ("august", 8), ("september", 9), ("october", 10), ("november", 11), ("december", 12),
];

fn kind(w: &str) -> Option<&'static str> {
    Some(match w {
        "pdf" => "type:pdf",
        "foto" | "fotografie" | "immagini" | "immagine" | "photo" | "photos" | "pictures" | "picture" | "images" | "screenshot" | "screenshots" => "type:immagine",
        "video" | "videos" | "filmati" | "filmato" | "film" => "type:video",
        "musica" | "canzoni" | "canzone" | "brani" | "audio" | "songs" | "music" => "type:audio",
        "word" => "type:word",
        "documenti" | "documento" | "documents" | "document" => "type:documento|word|pdf",
        "excel" | "fogli" | "foglio" | "spreadsheets" | "spreadsheet" => "type:excel",
        "presentazioni" | "presentazione" | "powerpoint" | "slides" => "ext:pptx,ppt,odp,key",
        "archivi" | "archivio" | "zip" | "archives" => "type:archivio",
        "codice" | "sorgenti" | "code" => "type:codice",
        "programmi" | "programma" | "app" | "applicazioni" | "programs" => "type:app",
        "cartelle" | "cartella" | "folders" | "folder" => "folder:",
        _ => return None,
    })
}

fn month(w: &str) -> Option<u32> {
    MONTHS.iter().find(|(n, _)| *n == w).map(|(_, m)| *m)
}

fn last_day(y: i32, m: u32) -> NaiveDate {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    NaiveDate::from_ymd_opt(ny, nm, 1).unwrap() - Duration::days(1)
}

fn unit_days(w: &str) -> Option<i64> {
    Some(match w {
        "giorno" | "giorni" | "day" | "days" => 1,
        "settimana" | "settimane" | "week" | "weeks" => 7,
        "mese" | "mesi" | "month" | "months" => 30,
        "anno" | "anni" | "year" | "years" => 365,
        _ => return None,
    })
}

/// A date phrase at the start of `w`: the range it means and the words used.
fn date_at(w: &[&str], today: NaiveDate) -> Option<((NaiveDate, NaiveDate), usize)> {
    let monday = today - Duration::days(today.weekday().num_days_from_monday() as i64);
    let first = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)?;
    let jan1 = NaiveDate::from_ymd_opt(today.year(), 1, 1)?;
    let get = |i: usize| w.get(i).copied().unwrap_or("");
    let two = format!("{} {}", get(0), get(1));
    let three = format!("{two} {}", get(2));
    // Longest phrases first.
    let table3: &[(&str, (NaiveDate, NaiveDate))] = &[("l altro ieri", (today - Duration::days(2), today - Duration::days(2)))];
    for (p, r) in table3 {
        if three == *p {
            return Some((*r, 3));
        }
    }
    let prev_month_end = first - Duration::days(1);
    let prev_month = NaiveDate::from_ymd_opt(prev_month_end.year(), prev_month_end.month(), 1)?;
    let table2: &[(&str, (NaiveDate, NaiveDate))] = &[
        ("settimana scorsa", (monday - Duration::days(7), monday - Duration::days(1))),
        ("scorsa settimana", (monday - Duration::days(7), monday - Duration::days(1))),
        ("last week", (monday - Duration::days(7), monday - Duration::days(1))),
        ("questa settimana", (monday, today)),
        ("this week", (monday, today)),
        ("mese scorso", (prev_month, prev_month_end)),
        ("scorso mese", (prev_month, prev_month_end)),
        ("last month", (prev_month, prev_month_end)),
        ("questo mese", (first, today)),
        ("this month", (first, today)),
        ("quest anno", (jan1, today)),
        ("questo anno", (jan1, today)),
        ("this year", (jan1, today)),
        ("anno scorso", (NaiveDate::from_ymd_opt(today.year() - 1, 1, 1)?, jan1 - Duration::days(1))),
        ("scorso anno", (NaiveDate::from_ymd_opt(today.year() - 1, 1, 1)?, jan1 - Duration::days(1))),
        ("last year", (NaiveDate::from_ymd_opt(today.year() - 1, 1, 1)?, jan1 - Duration::days(1))),
    ];
    for (p, r) in table2 {
        if two == *p {
            return Some((*r, 2));
        }
    }
    match get(0) {
        "oggi" | "today" => return Some(((today, today), 1)),
        "ieri" | "yesterday" => return Some(((today - Duration::days(1), today - Duration::days(1)), 1)),
        _ => {}
    }
    // "ultimi 3 giorni", "ultime 2 settimane", "last 10 days".
    if matches!(get(0), "ultimi" | "ultime" | "ultimo" | "ultima" | "last" | "past" | "scorsi" | "scorse") {
        let (n, used) = match get(1).parse::<i64>() {
            Ok(n) => (n, 3),
            Err(_) => (1, 2),
        };
        let unit = unit_days(get(used - 1))?;
        // "ultimi 999999999 anni" must not crash: past the oldest date the
        // calendar knows, the phrase is simply not a date.
        let back = n.checked_mul(unit)?.checked_sub(1)?;
        let start = Duration::try_days(back).and_then(|d| today.checked_sub_signed(d))?;
        return Some(((start, today), used));
    }
    // "marzo", "marzo 2025"
    if let Some(m) = month(get(0)) {
        if let Ok(y) = get(1).parse::<i32>() {
            if (1900..2200).contains(&y) {
                return Some(((NaiveDate::from_ymd_opt(y, m, 1)?, last_day(y, m)), 2));
            }
        }
        // A month later than now means last year's.
        let y = if m > today.month() { today.year() - 1 } else { today.year() };
        return Some(((NaiveDate::from_ymd_opt(y, m, 1)?, last_day(y, m)), 1));
    }
    None
}

/// Date range of a phrase such as "settimana scorsa" (used by `date:`).
pub fn date_range(phrase: &str, today: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
    let low = phrase.to_lowercase().replace(['\'', '-', '_'], " ");
    let words: Vec<&str> = low.split_whitespace().filter(|w| !matches!(*w, "la" | "il" | "the" | "l" | "di" | "del" | "nel" | "in")).collect();
    let (r, used) = date_at(&words, today)?;
    (used == words.len()).then_some(r)
}

/// Number + unit in bytes ("10 mb", "10mb", "2 giga").
fn size_at(w: &[&str]) -> Option<(String, usize)> {
    let get = |i: usize| w.get(i).copied().unwrap_or("");
    let unit = |u: &str| -> Option<&'static str> {
        Some(match u {
            "kb" | "k" | "kilo" => "kb",
            "mb" | "mega" | "m" => "mb",
            "gb" | "giga" | "g" => "gb",
            _ => return None,
        })
    };
    let w0 = get(0);
    let digits: String = w0.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
    if digits.is_empty() {
        return None;
    }
    let rest = &w0[digits.len()..];
    let n = digits.replace(',', ".");
    if !rest.is_empty() {
        return Some((format!("{n}{}", unit(rest)?), 1));
    }
    Some((format!("{n}{}", unit(get(1))?), 2))
}

fn minutes_at(w: &[&str]) -> Option<(String, usize)> {
    let n: u64 = w.first()?.parse().ok()?;
    let u = match *w.get(1)? {
        "secondi" | "secondo" | "seconds" | "sec" | "s" => "s",
        "minuti" | "minuto" | "minutes" | "min" | "m" => "m",
        "ore" | "ora" | "hours" | "hour" | "h" => "h",
        _ => return None,
    };
    Some((format!("{n}{u}"), 2))
}

/// The query in filter syntax, or None if it reads as plain words already.
pub fn rewrite(text: &str, today: NaiveDate) -> Option<String> {
    let t = text.trim();
    if t.is_empty() || t.contains([':', '"', '/', '\\', '*', '?', '|']) || t.starts_with(['=', '>', '-']) {
        return None;
    }
    // Keep the original spelling of names ("Mario Rossi"), lowercase the rest.
    let orig: Vec<String> = t.replace(['\'', '’'], " ").split_whitespace().map(str::to_string).collect();
    let low: Vec<String> = orig.iter().map(|w| w.to_lowercase()).collect();
    let w: Vec<&str> = low.iter().map(String::as_str).collect();
    // One word is a name to look for ("video" finds files called video).
    if w.len() < 2 {
        return None;
    }
    let mut out: Vec<String> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut understood = false;
    let mut dropped = false;
    let mut i = 0;
    while i < w.len() {
        let rest = &w[i..];
        // ----- dates -----
        if let Some(((a, b), n)) = date_at(rest, today) {
            out.push(format!("date:{}..{}", a.format("%Y-%m-%d"), b.format("%Y-%m-%d")));
            understood = true;
            i += n;
            continue;
        }
        // "nel 2025", "del 2024": a year, not a name part.
        if matches!(w[i], "nel" | "del" | "in" | "from" | "dal") {
            if let Some(y) = w.get(i + 1).and_then(|y| y.parse::<i32>().ok()).filter(|y| (1900..2200).contains(y)) {
                out.push(format!("date:{y}"));
                understood = true;
                i += 2;
                continue;
            }
        }
        // ----- inside photos: "foto con un cane", "photos of a beach" -----
        if matches!(w[i], "foto" | "fotografie" | "immagini" | "photo" | "photos" | "pictures" | "images")
            && rest.get(1).is_some_and(|x| matches!(*x, "con" | "di" | "del" | "della" | "dei" | "delle" | "with" | "of"))
            && rest.len() > 2
        {
            // Everything after "con"/"of" up to a date or size describes the picture.
            let mut j = 2;
            while j < rest.len() && date_at(&rest[j..], today).is_none() && !matches!(rest[j], "nel" | "del" | "dal" | "più" | "oltre") {
                j += 1;
            }
            let what: Vec<&str> = rest[2..j].iter().copied().filter(|x| !matches!(*x, "un" | "una" | "uno" | "a" | "an" | "the")).collect();
            if !what.is_empty() {
                out.push(format!("foto:\"{}\"", what.join(" ")));
                understood = true;
                i += j;
                continue;
            }
        }
        // ----- sizes -----
        let bigger = matches!(w[i], "oltre" | "sopra" | "over" | "larger" | "bigger")
            || (matches!(w[i], "più" | "piu") && matches!(rest.get(1).copied(), Some("grandi" | "grande" | "pesanti" | "di" | "lunghi" | "lunghe" | "lungo" | "lunga")));
        let smaller = matches!(w[i], "sotto" | "under" | "smaller") || (matches!(w[i], "meno") && rest.get(1) == Some(&"di"));
        if bigger || smaller {
            // Skip filler up to the number: "più grandi di 10 mb".
            let mut j = 1;
            while j < rest.len() && matches!(rest[j], "grandi" | "grande" | "pesanti" | "di" | "than" | "piccoli" | "lunghi" | "lunghe") {
                j += 1;
            }
            if let Some((v, n)) = size_at(&rest[j.min(rest.len())..]) {
                out.push(format!("size:{}{v}", if bigger { ">" } else { "<" }));
                understood = true;
                i += j + n;
                continue;
            }
            if let Some((v, n)) = minutes_at(&rest[j.min(rest.len())..]) {
                out.push(format!("durata:{}{v}", if bigger { ">" } else { "<" }));
                understood = true;
                i += j + n;
                continue;
            }
        }
        if matches!(w[i], "grandi" | "pesanti" | "enormi" | "big" | "large" | "huge") {
            out.push("size:>100mb".into());
            understood = true;
            i += 1;
            continue;
        }
        if matches!(w[i], "piccoli" | "piccole" | "small" | "tiny") {
            out.push("size:<100kb".into());
            understood = true;
            i += 1;
            continue;
        }
        if matches!(w[i], "vuoti" | "vuote" | "empty") {
            out.push("size:0".into());
            understood = true;
            i += 1;
            continue;
        }
        // "lunghi più di 10 minuti" handled above; "brevi" = under 1 minute.
        if matches!(w[i], "brevi" | "corti" | "short") {
            out.push("durata:<1m".into());
            understood = true;
            i += 1;
            continue;
        }
        // ----- people, camera, place -----
        let by = matches!(w[i], "scritto" | "scritti" | "scritta" | "scritte" | "creato" | "creati" | "creata" | "create" | "written" | "made")
            && rest.get(1).is_some_and(|x| matches!(*x, "da" | "by"));
        if by || w[i] == "by" || w[i] == "autore" {
            let start = i + if by { 2 } else { 1 };
            let mut end = start;
            while end < w.len() && end - start < 3 && !STOP.contains(&w[end]) && kind(w[end]).is_none() && date_at(&w[end..], today).is_none() {
                end += 1;
            }
            if end > start {
                out.push(format!("autore:\"{}\"", orig[start..end].join(" ")));
                understood = true;
                i = end;
                continue;
            }
        }
        let shot = matches!(w[i], "scattate" | "scattata" | "scattato" | "scattati" | "fatte" | "taken" | "shot") && rest.get(1).is_some_and(|x| matches!(*x, "con" | "with"));
        if shot {
            let start = i + 2;
            let mut end = start;
            while end < w.len() && end - start < 3 && !STOP.contains(&w[end]) && date_at(&w[end..], today).is_none() {
                end += 1;
            }
            if end > start {
                out.push(format!("fotocamera:\"{}\"", orig[start..end].join(" ")));
                understood = true;
                i = end;
                continue;
            }
        }
        if (matches!(w[i], "con") && rest.get(1).is_some_and(|x| matches!(*x, "gps" | "posizione" | "luogo")))
            || matches!(w[i], "geolocalizzate" | "geolocalizzati" | "geotagged")
        {
            out.push("gps:".into());
            understood = true;
            i += if w[i] == "con" { 2 } else { 1 };
            continue;
        }
        // ----- types -----
        if let Some(k) = kind(w[i]) {
            if !out.iter().any(|o| o == k) {
                out.push(k.to_string());
            }
            understood = true;
            i += 1;
            continue;
        }
        if STOP.contains(&w[i]) {
            dropped = true;
            i += 1;
            continue;
        }
        words.push(w[i].to_string());
        i += 1;
    }
    if !understood && !dropped {
        return None;
    }
    // Plain words match singular and plural on names (`~fatture` → "fattur").
    out.extend(words.into_iter().map(|w| if w.chars().count() >= 5 { format!("~{w}") } else { w }));
    let s = out.join(" ");
    (!s.is_empty() && s != t).then_some(s)
}

/// Name stem for `~word`: "fatture" → "fattur", so fattura/fatture both match.
pub fn stem(w: &str) -> &str {
    let n = w.chars().count();
    if n >= 5 && w.ends_with(['a', 'e', 'i', 'o', 's']) {
        &w[..w.len() - 1]
    } else {
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn pdf_of_march_about_invoices() {
        let r = rewrite("pdf di marzo sulle fatture", d(2026, 12, 15)).unwrap();
        assert_eq!(r, "type:pdf date:2026-03-01..2026-03-31 ~fatture");
    }

    #[test]
    fn photos_by_content() {
        assert_eq!(rewrite("foto con un cane al mare", d(2026, 12, 15)).unwrap(), "foto:\"cane al mare\"");
        assert_eq!(rewrite("photos of a beach", d(2026, 12, 15)).unwrap(), "foto:\"beach\"");
        assert_eq!(rewrite("foto di marzo 2025", d(2026, 12, 15)).unwrap(), "type:immagine date:2025-03-01..2025-03-31");
    }

    #[test]
    fn later_month_is_last_year() {
        let r = rewrite("foto di dicembre", d(2026, 3, 10)).unwrap();
        assert_eq!(r, "type:immagine date:2025-12-01..2025-12-31");
    }

    #[test]
    fn relative_dates() {
        let today = d(2026, 12, 16); // Wednesday
        assert_eq!(date_range("settimana scorsa", today), Some((d(2026, 12, 7), d(2026, 12, 13))));
        assert_eq!(date_range("l'anno scorso", today), Some((d(2025, 1, 1), d(2025, 12, 31))));
        assert_eq!(date_range("ultimi 3 giorni", today), Some((d(2026, 12, 14), d(2026, 12, 16))));
        assert_eq!(date_range("mese-scorso", today), Some((d(2026, 11, 1), d(2026, 11, 30))));
    }

    #[test]
    fn sizes_people_and_plain_words() {
        let today = d(2026, 12, 15);
        assert_eq!(rewrite("video più lunghi di 10 minuti", today).unwrap(), "type:video durata:>10m");
        assert_eq!(rewrite("documenti scritti da Mario Rossi", today).unwrap(), "type:documento|word|pdf autore:\"Mario Rossi\"");
        assert_eq!(rewrite("file più grandi di 2 gb", today).unwrap(), "size:>2gb");
        // Already plain words or syntax: left alone.
        assert_eq!(rewrite("vacanze 2026", today), None);
        assert_eq!(rewrite("ext:pdf fattura", today), None);
    }
}

