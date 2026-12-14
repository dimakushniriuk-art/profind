//! Parallel substring search over the index.
//!
//! The query is split on spaces; every term must appear in the file name
//! (case-insensitive, any order), like Everything's default behaviour.
//! Terms may also be written as `ext:pdf` to filter by extension.

use crate::index::Index;
use memchr::memmem::Finder;
use rayon::prelude::*;

pub struct Query {
    terms: Vec<String>,
    exts: Vec<String>,
    /// Bit mask of allowed categories (bit n = category n). 0 = all.
    cat_mask: u32,
    raw: String,
}

impl Query {
    pub fn parse(text: &str, cats: &[u8]) -> Self {
        let mut terms = Vec::new();
        let mut exts = Vec::new();
        for t in text.split_whitespace() {
            let low = t.to_lowercase();
            if let Some(e) = low.strip_prefix("ext:") {
                exts.extend(e.split([',', ';']).filter(|s| !s.is_empty()).map(|s| format!(".{s}")));
            } else {
                terms.push(low);
            }
        }
        let cat_mask = cats.iter().fold(0u32, |m, c| m | (1u32 << (*c as u32 & 31)));
        Query { terms, exts, cat_mask, raw: text.trim().to_lowercase() }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty() && self.exts.is_empty() && self.cat_mask == 0
    }
}

pub struct Hits {
    pub total: usize,
    pub top: Vec<u32>,
}

pub fn run(ix: &Index, q: &Query, limit: usize) -> Hits {
    if q.is_empty() {
        return Hits { total: 0, top: Vec::new() };
    }
    let finders: Vec<Finder<'_>> = q.terms.iter().map(|t| Finder::new(t.as_bytes())).collect();

    let mut matches: Vec<(u32, u32)> = ix
        .entries
        .par_iter()
        .enumerate()
        .with_min_len(4096)
        .filter_map(|(i, e)| {
            if e.is_deleted() {
                return None;
            }
            if q.cat_mask != 0 && q.cat_mask & (1 << e.cat) == 0 {
                return None;
            }
            let name = ix.lower_name(e);
            if !q.exts.is_empty() && !q.exts.iter().any(|x| name.ends_with(x.as_bytes())) {
                return None;
            }
            for f in &finders {
                f.find(name)?;
            }
            Some((score(name, &q.raw, &finders, e.is_dir()), i as u32))
        })
        .collect();

    let total = matches.len();
    if matches.len() > limit {
        matches.select_nth_unstable(limit);
        matches.truncate(limit);
    }
    matches.par_sort_unstable();
    Hits { total, top: matches.into_iter().map(|(_, i)| i).collect() }
}

/// Lower is better. Exact name, then prefix, then word-start matches, then
/// the rest; shorter names first inside each group; folders slightly ahead.
fn score(name: &[u8], raw: &str, finders: &[Finder<'_>], is_dir: bool) -> u32 {
    let tier: u32 = if finders.is_empty() {
        3
    } else if name == raw.as_bytes() {
        0
    } else if name.starts_with(finders[0].needle()) {
        1
    } else {
        let pos = finders[0].find(name).unwrap_or(0);
        let prev = if pos == 0 { b' ' } else { name[pos - 1] };
        if matches!(prev, b' ' | b'_' | b'-' | b'.' | b'(' | b'[') {
            2
        } else {
            3
        }
    };
    let len = (name.len() as u32).min(0xFFFF);
    (tier << 24) | (len << 1) | (!is_dir as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{Index, Record};

    fn sample() -> Index {
        let mut ix = Index::new();
        let r = ix.add_root("/".into());
        let names = [
            ("Documents", true),
            ("budget 2026.xlsx", false),
            ("Budget", true),
            ("my-budget.pdf", false),
            ("photos.zip", false),
            ("holiday.JPG", false),
        ];
        let recs = names
            .iter()
            .enumerate()
            .map(|(i, (n, d))| Record { id: i as u64 + 1, parent_id: 0, name: n.to_string(), is_dir: *d })
            .collect();
        ix.add_records(r, 0, recs);
        ix
    }

    fn names(ix: &Index, h: &Hits) -> Vec<String> {
        h.top.iter().map(|&i| ix.name(&ix.entries[i as usize]).to_string()).collect()
    }

    #[test]
    fn ranks_and_filters() {
        let ix = sample();
        let h = run(&ix, &Query::parse("budget", &[]), 10);
        assert_eq!(h.total, 3);
        assert_eq!(names(&ix, &h), ["Budget", "budget 2026.xlsx", "my-budget.pdf"]);

        let h = run(&ix, &Query::parse("budget", &[crate::category::PDF]), 10);
        assert_eq!(names(&ix, &h), ["my-budget.pdf"]);

        let h = run(&ix, &Query::parse("", &[crate::category::IMAGE]), 10);
        assert_eq!(names(&ix, &h), ["holiday.JPG"]);

        let h = run(&ix, &Query::parse("ext:zip", &[]), 10);
        assert_eq!(names(&ix, &h), ["photos.zip"]);

        let h = run(&ix, &Query::parse("2026 BUD", &[]), 10);
        assert_eq!(names(&ix, &h), ["budget 2026.xlsx"]);

        assert_eq!(run(&ix, &Query::parse("  ", &[]), 10).total, 0);
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use crate::index::{Index, Record};
    use std::time::Instant;

    /// `cargo test --release -- --ignored --nocapture bench_3m`
    #[test]
    #[ignore]
    fn bench_3m() {
        let words = ["report", "foto", "budget", "progetto", "fattura", "vacanze", "backup", "setup", "note", "video"];
        let exts = ["pdf", "docx", "jpg", "png", "zip", "rs", "txt", "mp4", "exe", "xlsx"];
        let mut ix = Index::new();
        let root = ix.add_root("C:\\".into());
        let mut recs = Vec::with_capacity(3_000_000);
        let mut x: u64 = 0x9E3779B97F4A7C15;
        for i in 0..3_000_000u64 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let is_dir = i % 10 == 0;
            let parent = if i < 1000 { 0 } else { (x % (i / 10)) * 10 + 1 };
            let w = words[(x % 10) as usize];
            let name = if is_dir { format!("{w} {}", x % 9999) } else { format!("{w}_{}.{}", x % 99999, exts[(x >> 20) as usize % 10]) };
            recs.push(Record { id: i + 1, parent_id: parent, name, is_dir });
        }
        let t = Instant::now();
        ix.add_records(root, 0, recs);
        println!("index build: {:?} ({} entries)", t.elapsed(), ix.len());
        for (q, cats) in [("fattura", vec![]), ("fattura 123", vec![]), ("vacanze", vec![crate::category::IMAGE]), ("zzz", vec![]), ("a", vec![])] {
            let t = Instant::now();
            let h = run(&ix, &Query::parse(q, &cats), 300);
            println!("query {q:?} {cats:?}: {} hits in {:?}", h.total, t.elapsed());
        }
    }
}
