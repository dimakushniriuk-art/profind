//! Parallel search over the index, with grouping, sorting and
//! typo-tolerant matches added when few names match exactly.

use crate::config::{Config, Group, SortKey};
use crate::index::Index;
use crate::query::{Matcher, Query};
use rayon::prelude::*;
use std::cmp::Ordering;

pub struct Hits {
    pub total: usize,
    /// Matches per group, in `Group` declaration order (folders, files, images).
    pub group_counts: [usize; 3],
    pub top: Vec<u32>,
    /// True when approximate (typo-tolerant) matches are included.
    pub fuzzy: bool,
    /// Matches without typos (all of them when `fuzzy` is false).
    pub exact: usize,
}

#[derive(Clone, Copy)]
pub struct Order<'a> {
    pub cfg: &'a Config,
}

/// Below this many exact matches, typo-tolerant ones are added.
const FEW: usize = 5;

/// Index entries of the folder `dir`, and the roots that are `dir`.
fn inside_ids(ix: &Index, dir: &str) -> (Vec<u32>, Vec<u8>) {
    let norm = |p: &str| p.trim_end_matches(['\\', '/']).to_lowercase();
    let dir = norm(dir);
    let roots: Vec<u8> = ix.roots.iter().enumerate().filter(|(_, r)| norm(r) == dir).map(|(k, _)| k as u8).collect();
    let last = dir.rsplit(['\\', '/']).next().unwrap_or("").as_bytes().to_vec();
    let ids: Vec<u32> = ix
        .entries
        .par_iter()
        .enumerate()
        .filter(|(_, e)| e.is_dir() && !e.is_deleted() && ix.lower_name(e) == last.as_slice())
        .map(|(i, _)| i as u32)
        .filter(|&i| norm(&ix.full_path(i)) == dir)
        .collect();
    (ids, roots)
}

pub fn run(ix: &Index, q: &Query, order: Order<'_>, limit: usize) -> Hits {
    if q.is_empty() {
        return Hits { total: 0, group_counts: [0; 3], top: Vec::new(), fuzzy: false, exact: 0 };
    }
    let hits = run_with(ix, q, order, limit, false);
    // The plain-language reading found nothing: try the words as typed.
    if hits.total == 0 && q.understood.is_some() {
        let lit = q.literal();
        if !lit.is_empty() {
            let h = run(ix, &lit, order, limit);
            if h.total > 0 {
                return h;
            }
        }
    }
    // Few or no matches: add names that differ by a typo, after the exact ones.
    if hits.total < FEW && !q.words.is_empty() {
        let mut fuzzy = run_with(ix, q, order, limit, true);
        if fuzzy.total > hits.total {
            fuzzy.exact = hits.total;
            return fuzzy;
        }
    }
    hits
}

fn run_with(ix: &Index, q: &Query, order: Order<'_>, limit: usize, fuzzy: bool) -> Hits {
    let cfg = order.cfg;
    let recent = crate::recent::get();
    let tags = crate::tags::get();
    let now = crate::recent::now_secs();
    // `in:folder`: the folder's own entries (it can be in several roots), or
    // the roots themselves when it is a drive or an indexed folder.
    let inside = q.inside.as_ref().map(|dir| inside_ids(ix, dir));
    let mut matches: Vec<(u32, u32)> = ix
        .entries
        .par_iter()
        .enumerate()
        .with_min_len(4096)
        .filter_map(|(i, e)| {
            if e.is_deleted() {
                return None;
            }
            if let Some((ids, roots)) = &inside {
                let ok = if e.parent == crate::index::NO_PARENT { roots.contains(&e.root) } else { ids.contains(&e.parent) };
                if !ok {
                    return None;
                }
            }
            if q.cat_mask != 0 && q.cat_mask & (1 << e.cat) == 0 {
                return None;
            }
            if let Some(d) = q.dirs {
                if e.is_dir() != d {
                    return None;
                }
            }
            let name = ix.lower_name(e);
            if !q.exts.is_empty() && !q.exts.iter().any(|x| name.ends_with(x)) {
                return None;
            }
            if q.needs_meta() {
                let m = ix.meta[i];
                if let Some((lo, hi)) = q.size {
                    if e.is_dir() || m.mtime == 0 || m.size < lo || m.size > hi {
                        return None;
                    }
                }
                if let Some((lo, hi)) = q.date {
                    if m.mtime == 0 || m.mtime < lo || m.mtime > hi {
                        return None;
                    }
                }
            }
            if let Some((names, paths)) = &q.only {
                if !names.contains(name) || !paths.contains(&ix.full_path(i as u32).to_lowercase()) {
                    return None;
                }
            }
            if !q.tags.is_empty() && !(tags.has_name(name) && tags.has_all(&ix.full_path(i as u32).to_lowercase(), &q.tags)) {
                return None;
            }
            let mut path: Option<Vec<u8>> = None;
            let mut approx = false;
            for t in &q.terms {
                let hay: &[u8] = if t.path {
                    path.get_or_insert_with(|| ix.full_path(i as u32).to_lowercase().into_bytes())
                } else {
                    name
                };
                let mut hit = t.alts.iter().any(|m| m.is_match(hay));
                if !hit && fuzzy && !t.negate && !t.path {
                    hit = t.alts.iter().any(|m| matches!(m, Matcher::Sub(f) if fuzzy_contains(hay, f.needle())));
                    approx |= hit;
                }
                if hit == t.negate {
                    return None;
                }
            }
            let g = Group::of(e.is_dir(), e.cat);
            let rank = cfg.group_rank(g) as u32;
            // Files opened often and recently come first (bits 19-21).
            let frec = if recent.has_name(name) {
                recent.level(&ix.full_path(i as u32).to_lowercase(), now)
            } else {
                7
            };
            // Typo matches after exact ones (bit 22).
            let approx = u32::from(approx) << 22;
            Some(((rank << 29) | approx | (frec << 19) | score(name, q) | ((g as u32) << 27), i as u32))
        })
        .collect();

    let mut group_counts = [0usize; 3];
    for (k, _) in &matches {
        group_counts[((k >> 27) & 3) as usize] += 1;
    }
    let total = matches.len();

    let cmp = |a: &(u32, u32), b: &(u32, u32)| compare(ix, cfg, a, b);
    if matches.len() > limit {
        matches.select_nth_unstable_by(limit, cmp);
        matches.truncate(limit);
    }
    matches.par_sort_unstable_by(cmp);
    Hits { total, group_counts, top: matches.into_iter().map(|(_, i)| i).collect(), fuzzy, exact: if fuzzy { 0 } else { total } }
}

/// Orders by group rank first, then by the configured sort key.
fn compare(ix: &Index, cfg: &Config, a: &(u32, u32), b: &(u32, u32)) -> Ordering {
    let (ra, rb) = (a.0 >> 29, b.0 >> 29);
    if ra != rb {
        return ra.cmp(&rb);
    }
    let (ea, eb) = (&ix.entries[a.1 as usize], &ix.entries[b.1 as usize]);
    let (ma, mb) = (ix.meta[a.1 as usize], ix.meta[b.1 as usize]);
    let name = || ix.lower_name(ea).cmp(ix.lower_name(eb));
    let ord = match cfg.sort.key {
        SortKey::Relevance => (a.0 & ((1 << 27) - 1)).cmp(&(b.0 & ((1 << 27) - 1))),
        SortKey::Name => name(),
        SortKey::Modified => ma.mtime.cmp(&mb.mtime).then_with(name),
        SortKey::Size => ma.size.cmp(&mb.size).then_with(name),
        SortKey::Type => ext(ix.lower_name(ea)).cmp(ext(ix.lower_name(eb))).then_with(name),
    };
    let ord = if cfg.sort.descending { ord.reverse() } else { ord };
    ord.then(a.1.cmp(&b.1))
}

fn ext(name: &[u8]) -> &[u8] {
    match memchr::memrchr(b'.', name) {
        Some(i) if i > 0 => &name[i + 1..],
        _ => b"",
    }
}

/// Lower is better (27 bits). Exact name, then prefix, then word-start
/// matches, then the rest; shorter names first inside each tier.
fn score(name: &[u8], q: &Query) -> u32 {
    let first = q.words.first().map(|w| w.as_bytes());
    let tier: u32 = match first {
        None => 3,
        Some(_) if name == q.raw.as_bytes() => 0,
        Some(w) if name.starts_with(w) => 1,
        Some(w) => match memchr::memmem::find(name, w) {
            Some(pos) if pos == 0 || matches!(name[pos - 1], b' ' | b'_' | b'-' | b'.' | b'(' | b'[') => 2,
            Some(_) => 3,
            None => 4,
        },
    };
    let len = (name.len() as u32).min(0xFFFF);
    (tier << 16) | len
}

/// True if `needle` occurs in `hay` with at most 1 typo (2 for long words).
/// A typo is an inserted, missing, wrong or swapped letter: approximate
/// substring matching (Sellers) with adjacent transpositions.
fn fuzzy_contains(hay: &[u8], needle: &[u8]) -> bool {
    let n = needle.len();
    if !(4..=64).contains(&n) {
        return false; // too short to guess typos reliably (or a pasted sentence)
    }
    let k = if n >= 8 { 2 } else { 1 };
    if hay.len() + k < n {
        return false;
    }
    // Cheap first check: each typo spoils at most one letter of the word,
    // so at most `k` of its letters may be missing from the name. Most
    // names fail here, without the full comparison.
    let mut seen = [0u64; 4];
    for &b in hay {
        seen[(b >> 6) as usize] |= 1 << (b & 63);
    }
    let missing = needle.iter().filter(|&&b| seen[(b >> 6) as usize] & (1 << (b & 63)) == 0).count();
    if missing > k {
        return false;
    }
    // Columns on the stack: no allocation per name.
    let mut pp = [0usize; 65]; // column i-2
    let mut prev = [0usize; 65]; // column i-1
    let mut cur = [0usize; 65];
    for j in 0..=n {
        pp[j] = j;
        prev[j] = j;
    }
    for (i, &h) in hay.iter().enumerate() {
        cur[0] = 0;
        for j in 1..=n {
            let cost = usize::from(needle[j - 1] != h);
            let mut v = (prev[j - 1] + cost).min(prev[j] + 1).min(cur[j - 1] + 1);
            if i > 0 && j > 1 && h == needle[j - 2] && hay[i - 1] == needle[j - 1] {
                v = v.min(pp[j - 2] + 1);
            }
            cur[j] = v;
        }
        if cur[n] <= k {
            return true;
        }
        std::mem::swap(&mut pp, &mut prev);
        std::mem::swap(&mut prev, &mut cur);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Sort;
    use crate::index::{Index, Record};

    fn sample() -> Index {
        let mut ix = Index::new();
        let r = ix.add_root("/".into());
        let names = [
            ("Documents", true, 0, 0),
            ("budget 2026.xlsx", false, 300, 30),
            ("Budget", true, 0, 0),
            ("my-budget.pdf", false, 100, 20),
            ("photos.zip", false, 5_000_000, 10),
            ("holiday.JPG", false, 2_000, 40),
            ("budget-chart.png", false, 50, 50),
        ];
        let recs = names
            .iter()
            .enumerate()
            .map(|(i, (n, d, size, mtime))| {
                let mut r = Record::new(i as u64 + 1, 0, n.to_string(), *d);
                r.size = *size;
                r.mtime = *mtime;
                r
            })
            .collect();
        ix.add_records(r, 0, recs);
        ix
    }

    fn find(ix: &Index, text: &str, cfg: &Config) -> (Vec<String>, Hits) {
        let h = run(ix, &Query::parse(text, &[]), Order { cfg }, 10);
        (h.top.iter().map(|&i| ix.name(&ix.entries[i as usize]).to_string()).collect(), h)
    }

    #[test]
    fn inside_one_folder() {
        let mut ix = Index::new();
        let r = ix.add_root("/".into());
        ix.add_records(r, 0, vec![Record::new(1, 0, "Docs".into(), true), Record::new(2, 1, "a.txt".into(), false), Record::new(3, 0, "b.txt".into(), false), Record::new(4, 1, "Sub".into(), true), Record::new(5, 4, "deep.txt".into(), false)]);
        let cfg = Config { group: false, ..Config::default() };
        let mut n = find(&ix, "in:/Docs", &cfg).0;
        n.sort();
        assert_eq!(n, ["Sub", "a.txt"]);
        let mut n = find(&ix, "in:/", &cfg).0;
        n.sort();
        assert_eq!(n, ["Docs", "b.txt"]);
        assert_eq!(find(&ix, "in:\"/Docs\" txt", &cfg).0, ["a.txt"]);
    }

    #[test]
    fn groups_folders_files_images() {
        let ix = sample();
        let cfg = Config::default();
        let (n, h) = find(&ix, "budget", &cfg);
        assert_eq!(n, ["Budget", "budget 2026.xlsx", "my-budget.pdf", "budget-chart.png"]);
        assert_eq!(h.group_counts, [1, 2, 1]);

        let cfg = Config { group_order: vec![Group::Images, Group::Folders, Group::Files], ..Config::default() };
        assert_eq!(find(&ix, "budget", &cfg).0[0], "budget-chart.png");
    }

    #[test]
    fn sorts_by_user_choice() {
        let ix = sample();
        let mut cfg = Config { group: false, ..Config::default() };
        cfg.sort = Sort { key: SortKey::Size, descending: true };
        assert_eq!(find(&ix, "type:doc|pdf|zip|image", &cfg).0[0], "photos.zip");
        cfg.sort = Sort { key: SortKey::Modified, descending: true };
        assert_eq!(find(&ix, "budget file:", &cfg).0, ["budget-chart.png", "budget 2026.xlsx", "my-budget.pdf"]);
        cfg.sort = Sort { key: SortKey::Name, descending: false };
        assert_eq!(find(&ix, "budget", &cfg).0[0], "Budget");
    }

    #[test]
    fn filters_and_operators() {
        let ix = sample();
        let cfg = Config::default();
        assert_eq!(find(&ix, "budget -chart file:", &cfg).0, ["budget 2026.xlsx", "my-budget.pdf"]);
        assert_eq!(find(&ix, "size:>1mb", &cfg).0, ["photos.zip"]);
        assert_eq!(find(&ix, "*.jpg", &cfg).0, ["holiday.JPG"]);
        assert_eq!(find(&ix, "holiday|photos", &cfg).0.len(), 2);
        assert_eq!(find(&ix, "ext:zip", &cfg).0, ["photos.zip"]);
        assert_eq!(find(&ix, "2026 BUD", &cfg).0, ["budget 2026.xlsx"]);
        assert_eq!(find(&ix, "  ", &cfg).1.total, 0);
    }

    #[test]
    fn typo_tolerant_retry() {
        let ix = sample();
        let cfg = Config::default();
        let (n, h) = find(&ix, "holdiay", &cfg);
        assert!(h.fuzzy);
        assert_eq!(n, ["holiday.JPG"]);
        assert!(!find(&ix, "holiday", &cfg).1.fuzzy);
        assert!(fuzzy_contains(b"fattura-2026.pdf", b"fatura"));
        assert!(!fuzzy_contains(b"vacanze.jpg", b"fatura"));
        assert!(fuzzy_contains(b"holiday.jpg", b"holdiay"));
        assert!(fuzzy_contains(b"contratto", b"contrato"));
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
            let mut r = Record::new(i + 1, parent, name, is_dir);
            r.size = x % 10_000_000;
            r.mtime = 1_700_000_000_000 + (x % 100_000_000) as i64;
            recs.push(r);
        }
        let t = Instant::now();
        ix.add_records(root, 0, recs);
        println!("index build: {:?} ({} entries)", t.elapsed(), ix.len());
        let snap = std::env::temp_dir().join("scovo-bench.bin");
        let t = Instant::now();
        ix.save(&snap, 1).unwrap();
        println!("snapshot save: {:?} ({} MB)", t.elapsed(), std::fs::metadata(&snap).unwrap().len() >> 20);
        let t = Instant::now();
        let back = Index::load(&snap, 1).unwrap();
        println!("snapshot load: {:?} ({} entries)", t.elapsed(), back.len());
        let _ = std::fs::remove_file(snap);
        let mut cfg = Config::default();
        let cases = ["warmup", "fattura", "fattura 123", "type:immagine vacanze", "zzz", "a", "*.pdf", "size:>9mb", "fatrura", "path:report"];
        for q in cases {
            let t = Instant::now();
            let h = run(&ix, &Query::parse(q, &[]), Order { cfg: &cfg }, 300);
            println!("{q:>24}: {:>8} hits in {:?}{}", h.total, t.elapsed(), if h.fuzzy { " (fuzzy)" } else { "" });
        }
        cfg.sort = crate::config::Sort { key: SortKey::Modified, descending: true };
        let t = Instant::now();
        let h = run(&ix, &Query::parse("a", &[]), Order { cfg: &cfg }, 300);
        println!("{:>24}: {:>8} hits in {:?}", "a, newest first", h.total, t.elapsed());
    }

    /// Speed and memory budgets, checked in CI on every change so Scovo
    /// never gets slower without noticing:
    /// `cargo test --release -- --ignored --nocapture perf_budget`
    #[test]
    #[ignore]
    fn perf_budget() {
        const N: u64 = 1_000_000;
        let words = ["report", "foto", "budget", "progetto", "fattura", "vacanze", "backup", "setup", "note", "video"];
        let exts = ["pdf", "docx", "jpg", "png", "zip", "rs", "txt", "mp4", "exe", "xlsx"];
        let mut recs = Vec::with_capacity(N as usize);
        let mut x: u64 = 0x2545F4914F6CDD1D;
        for i in 0..N {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let is_dir = i % 10 == 0;
            let parent = if i < 1000 { 0 } else { (x % (i / 10)) * 10 + 1 };
            let w = words[(x % 10) as usize];
            let name = if is_dir { format!("{w} {}", x % 9999) } else { format!("{w}_{}.{}", x % 99999, exts[(x >> 20) as usize % 10]) };
            let mut r = Record::new(i + 1, parent, name, is_dir);
            r.size = x % 10_000_000;
            r.mtime = 1_700_000_000_000 + (x % 100_000_000) as i64;
            recs.push(r);
        }
        let mut report = vec![format!("| Misura | Tempo | Limite |"), "|---|---:|---:|".to_string()];
        let mut fail = Vec::new();
        let mut check = |what: &str, took: std::time::Duration, limit_ms: u128| {
            report.push(format!("| {what} | {:.1} ms | {limit_ms} ms |", took.as_secs_f64() * 1000.0));
            if took.as_millis() > limit_ms {
                fail.push(format!("{what}: {took:?} > {limit_ms} ms"));
            }
        };
        let mut ix = Index::new();
        let root = ix.add_root("C:\\".into());
        let t = Instant::now();
        ix.add_records(root, 0, recs);
        ix.shrink();
        check("costruzione indice (1 milione)", t.elapsed(), 8000);
        let snap = std::env::temp_dir().join(format!("scovo-perf-{}.bin", std::process::id()));
        let t = Instant::now();
        ix.save(&snap, 1).unwrap();
        check("salvataggio indice", t.elapsed(), 4000);
        let t = Instant::now();
        let back = Index::load(&snap, 1).unwrap();
        check("caricamento indice", t.elapsed(), 3000);
        assert_eq!(back.len(), ix.len());
        let _ = std::fs::remove_file(snap);
        let cfg = Config::default();
        // Limits about 3x what a 4-core PC takes, so only real slowdowns fail.
        for (q, limit) in [("fattura", 100), ("fattura 123", 100), ("type:immagine vacanze", 100), ("*.pdf", 300), ("size:>9mb", 100), ("fatrura", 500), ("path:report", 600), ("zzz", 100)] {
            // Median of 5 runs, after one warm-up.
            let _ = run(&ix, &Query::parse(q, &[]), Order { cfg: &cfg }, 300);
            let mut times: Vec<std::time::Duration> = (0..5)
                .map(|_| {
                    let t = Instant::now();
                    let _ = run(&ix, &Query::parse(q, &[]), Order { cfg: &cfg }, 300);
                    t.elapsed()
                })
                .collect();
            times.sort();
            check(&format!("ricerca `{q}`"), times[2], limit);
        }
        let per_entry = ix.mem_bytes() / ix.len();
        report.push(format!("| memoria indice | {} MB ({per_entry} byte/file) | 160 byte/file |", ix.mem_bytes() >> 20));
        if per_entry > 160 {
            fail.push(format!("memoria: {per_entry} byte per file > 160"));
        }
        let text = report.join("\n");
        println!("{text}");
        if let Ok(summary) = std::env::var("GITHUB_STEP_SUMMARY") {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(summary) {
                let _ = writeln!(f, "### Prestazioni di Scovo\n\n{text}\n");
            }
        }
        assert!(fail.is_empty(), "budget superato: {fail:?}");
    }

}
