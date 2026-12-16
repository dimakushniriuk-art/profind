//! What the user opened after typing a given search, so that the same file
//! comes first the next time ("fatt" → the invoice opened last time).
//! Kept in `Scovo-data/choices.txt`, one `count<TAB>last_secs<TAB>query<TAB>path`
//! line per pair, at most 1000 lines.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

const MAX: usize = 1000;

#[derive(Default, Clone)]
pub struct Choices {
    /// (normalized query, lowercase path) -> (times chosen, last time).
    pairs: HashMap<(String, String), (u32, u64)>,
}

/// Lowercase, single spaces: "  Fatt  2026 " → "fatt 2026".
pub fn normalize(q: &str) -> String {
    q.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

impl Choices {
    /// Paths chosen before for this query (or one it is the start of, or
    /// one that is the start of it), best first, with a weight.
    pub fn for_query(&self, query: &str) -> Vec<(String, f64)> {
        let q = normalize(query);
        if q.chars().count() < 2 {
            return Vec::new();
        }
        let now = crate::recent::now_secs();
        let mut w: HashMap<&str, f64> = HashMap::new();
        for ((sq, path), (count, last)) in &self.pairs {
            let fit = if *sq == q {
                1.0
            } else if sq.starts_with(&q) {
                0.6
            } else if q.starts_with(sq.as_str()) && sq.chars().count() >= 3 {
                0.4
            } else {
                continue;
            };
            let days = now.saturating_sub(*last) as f64 / 86_400.0;
            *w.entry(path.as_str()).or_default() += fit * *count as f64 * 0.5f64.powf(days / 30.0);
        }
        let mut v: Vec<(String, f64)> = w.into_iter().filter(|(_, s)| *s >= 0.5).map(|(p, s)| (p.to_string(), s)).collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        v.truncate(5);
        v
    }
}

fn cell() -> &'static RwLock<Arc<Choices>> {
    static CELL: OnceLock<RwLock<Arc<Choices>>> = OnceLock::new();
    CELL.get_or_init(|| RwLock::new(Arc::new(load())))
}

pub fn get() -> Arc<Choices> {
    cell().read().map(|g| g.clone()).unwrap_or_default()
}

fn file() -> std::path::PathBuf {
    crate::config::Config::data_dir().join("choices.txt")
}

fn load() -> Choices {
    let mut c = Choices::default();
    if let Ok(text) = std::fs::read_to_string(file()) {
        for line in text.lines() {
            let mut it = line.splitn(4, '\t');
            if let (Some(n), Some(t), Some(q), Some(p)) = (it.next(), it.next(), it.next(), it.next()) {
                if let (Ok(n), Ok(t)) = (n.parse(), t.parse()) {
                    c.pairs.insert((q.to_string(), p.to_string()), (n, t));
                }
            }
        }
    }
    c
}

/// Remembers that `path` was opened after searching `query`.
pub fn record(query: &str, path: &str) {
    let q = normalize(query);
    if q.chars().count() < 2 || q.contains('\t') {
        return;
    }
    let Ok(mut g) = cell().write() else { return };
    let mut c = (**g).clone();
    let now = crate::recent::now_secs();
    let e = c.pairs.entry((q, path.to_lowercase())).or_insert((0, now));
    e.0 = e.0.saturating_add(1);
    e.1 = now;
    if c.pairs.len() > MAX {
        let mut v: Vec<_> = c.pairs.into_iter().collect();
        v.sort_by_key(|(_, (_, t))| std::cmp::Reverse(*t));
        v.truncate(MAX);
        c.pairs = v.into_iter().collect();
    }
    let text: String = c.pairs.iter().map(|((q, p), (n, t))| format!("{n}\t{t}\t{q}\t{p}\n")).collect();
    *g = Arc::new(c);
    drop(g);
    let f = file();
    if let Some(dir) = f.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(f, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_and_related_queries() {
        let now = crate::recent::now_secs();
        let mut c = Choices::default();
        c.pairs.insert(("fattura".into(), "c:\\doc\\fattura-marzo.pdf".into()), (3, now));
        c.pairs.insert(("budget".into(), "c:\\doc\\budget.xlsx".into()), (1, now));
        assert_eq!(c.for_query("Fattura")[0].0, "c:\\doc\\fattura-marzo.pdf");
        // "fatt" is the start of "fattura": still found.
        assert_eq!(c.for_query("fatt")[0].0, "c:\\doc\\fattura-marzo.pdf");
        assert!(c.for_query("contratto").is_empty());
        assert!(c.for_query("f").is_empty());
    }
}
