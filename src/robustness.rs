//! Tests that throw odd input at the code that runs while the user types
//! and at the readers of damaged files: none of it may panic, because a
//! panic on the window's thread closes Scovo.

/// Small fixed pseudo-random generator, so failures repeat.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

const PIECES: &[&str] = &[
    "ultimi", "ultime", "last", "giorni", "anni", "settimane", "mesi", "999999999999", "300000", "-1", "0", "2026", "13", "32", "marzo",
    "dicembre", "date:", "size:", "durata:", "type:", "ext:", "path:", "in:", "tag:", "folder:", "foto:", "simili:", ">", "<", ">=", "..",
    "/", "\\", "-", "!", "\"", "~", "*", "?", "(", ")", "=", "+", "%", "^", "à", "è", "日本", "🙂", "İ", "ß", "\u{0301}", " ", "  ", "gb",
    "kb", "tb", "1e309", "NaN", "inf", "fatture", "pdf", "di", "del", "con", ",", ".", ":", "a", "C:\\", "\\\\srv\\x", "[", "]", "{",
    "}", "|", "$", "/a/", "/(/", "ultimi 300000 anni", "last 999999999999 days", "\\'", "\\è", "{\\rtf1 \\è}", "\\u-99999?",
];

#[test]
fn typing_never_panics() {
    let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    let mut bad = Vec::new();
    for _ in 0..20_000 {
        let mut s = String::new();
        for _ in 0..1 + r.next() % 6 {
            s.push_str(PIECES[(r.next() % PIECES.len() as u64) as usize]);
            if r.next() % 2 == 0 {
                s.push(' ');
            }
        }
        let t = s.clone();
        let ok = std::panic::catch_unwind(move || {
            let _ = crate::query::Query::parse(&t, &[]);
            let _ = crate::query::chips(&t);
            let _ = crate::natural::rewrite(&t, today);
            let _ = crate::assist::suggest(&t, &[]);
            let _ = crate::assist::calculate(&t);
            let _ = crate::query::parse_date(&t, 1_765_000_000_000);
            let _ = crate::query::parse_size(&t);
            let _ = crate::query::parse_duration(&t);
            let _ = crate::markup::html_text(&t);
            let _ = crate::markup::rtf_text(&t);
            let _ = crate::markup::md_text(&t);
        })
        .is_ok();
        if !ok {
            bad.push(s);
        }
    }
    assert!(bad.is_empty(), "panics on: {:?}", &bad[..bad.len().min(10)]);
}

#[test]
fn huge_relative_dates_are_not_dates() {
    let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
    assert_eq!(crate::natural::date_range("ultimi 300000 anni", today), None);
    assert_eq!(crate::natural::date_range("last 999999999999 days", today), None);
    assert!(crate::natural::date_range("ultimi 3 giorni", today).is_some());
}

#[test]
fn rtf_backslash_before_accent() {
    assert_eq!(crate::markup::rtf_text("{\\rtf1 caff\\è ok}"), "caff ok");
    assert!(crate::markup::rtf_text("{\\rtf1 \\'è x}").contains('x'));
}

#[test]
fn long_pasted_line_is_not_calculated() {
    let line = format!("2 {} 3", "-".repeat(100_000));
    assert_eq!(crate::assist::calculate(&line), None);
    assert_eq!(crate::assist::calculate("= 2 + 2"), Some(4.0));
}

#[test]
fn textures_fit_the_graphics_card() {
    let tall = egui::ColorImage::new([1000, 40_000], vec![egui::Color32::WHITE; 1000 * 40_000]);
    let fit = crate::preview::fit_texture(tall, 16_384);
    let [w, h] = fit.resolution();
    assert!(w <= 16_384 && h <= 16_384 && w >= 1 && h >= 1);
    assert_eq!(fit.pixels().len(), w * h);
    let empty = crate::preview::fit_texture(egui::ColorImage::new([0, 0], Vec::new()), 16_384);
    assert_eq!(empty.resolution(), [1, 1]);
    let small = crate::preview::fit_texture(egui::ColorImage::new([10, 20], vec![egui::Color32::RED; 200]), 16_384);
    assert_eq!(small.resolution(), [10, 20]);
}
