//! Files the user opened, so that they rise to the top of later searches
//! ("frecency": opened often and recently). Kept in `Scovo-data/recent.txt`,
//! one `count<TAB>last_open_secs<TAB>path` line per file, at most 2000 lines.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX: usize = 2000;

#[derive(Default)]
pub struct Recent {
    /// Lowercase full path -> (times opened, last open in Unix seconds).
    paths: HashMap<String, (u32, u64)>,
    /// Lowercase file names in `paths`, a cheap first check during search.
    names: HashSet<Vec<u8>>,
    /// Lowercase path -> the path as it was written, for display.
    shown: HashMap<String, String>,
}

impl Recent {
    /// True if some opened file has this lowercase name.
    pub fn has_name(&self, name: &[u8]) -> bool {
        !self.names.is_empty() && self.names.contains(name)
    }

    /// 0 (best) to 7 (never opened), from how often and how recently
    /// `lower_path` was opened.
    pub fn level(&self, lower_path: &str, now: u64) -> u32 {
        let Some(&(count, last)) = self.paths.get(lower_path) else { return 7 };
        let days = now.saturating_sub(last) as f64 / 86_400.0;
        // Weight halves every 2 weeks; each open counts.
        let w = count as f64 * 0.5f64.powf(days / 14.0);
        match w {
            w if w >= 16.0 => 0,
            w if w >= 8.0 => 1,
            w if w >= 4.0 => 2,
            w if w >= 2.0 => 3,
            w if w >= 1.0 => 4,
            w if w >= 0.5 => 5,
            _ => 6,
        }
    }

    /// Every opened file (lowercase path) with when it was last opened.
    pub fn last_opened(&self) -> impl Iterator<Item = (&String, u64)> {
        self.paths.iter().map(|(p, (_, t))| (p, *t))
    }

    pub fn last(&self, lower_path: &str) -> u64 {
        self.paths.get(lower_path).map(|(_, t)| *t).unwrap_or(0)
    }

    /// The `n` files opened last, as written, most recent first.
    #[cfg(test)]
    pub fn latest(&self, n: usize) -> Vec<String> {
        let mut v: Vec<_> = self.paths.iter().map(|(p, (_, t))| (*t, p)).collect();
        v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
        v.into_iter().take(n).map(|(_, p)| self.display(p)).collect()
    }

    /// Folders that hold the files opened most, with how many opens.
    #[cfg(test)]
    pub fn top_folders(&self, n: usize) -> Vec<(String, u32)> {
        let mut count: HashMap<String, (u32, String)> = HashMap::new();
        for (p, (c, _)) in &self.paths {
            if let Some(i) = p.rfind(['\\', '/']) {
                let shown = self.display(p);
                let dir = shown.rfind(['\\', '/']).map(|j| shown[..j].to_string()).unwrap_or_else(|| p[..i].to_string());
                let e = count.entry(p[..i].to_string()).or_insert((0, dir.clone()));
                e.0 += c;
                // Prefer a spelling that kept its capitals.
                if e.1 == e.1.to_lowercase() {
                    e.1 = dir;
                }
            }
        }
        let mut v: Vec<(String, u32)> = count.into_values().map(|(c, d)| (d, c)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v.truncate(n);
        v
    }

    fn display(&self, lower: &str) -> String {
        self.shown.get(lower).cloned().unwrap_or_else(|| lower.to_string())
    }

    fn rebuild_names(&mut self) {
        self.names = self.paths.keys().map(|p| name_of(p).as_bytes().to_vec()).collect();
    }
}

fn name_of(p: &str) -> &str {
    p.rsplit(['\\', '/']).next().unwrap_or(p)
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn cell() -> &'static RwLock<Arc<Recent>> {
    static CELL: OnceLock<RwLock<Arc<Recent>>> = OnceLock::new();
    CELL.get_or_init(|| RwLock::new(Arc::new(load())))
}

/// The current list, cheap to clone into a search.
pub fn get() -> Arc<Recent> {
    cell().read().map(|g| g.clone()).unwrap_or_default()
}

fn file() -> std::path::PathBuf {
    crate::config::Config::data_dir().join("recent.txt")
}

fn load() -> Recent {
    let mut r = Recent::default();
    if let Ok(text) = std::fs::read_to_string(file()) {
        for line in text.lines() {
            let mut it = line.splitn(3, '\t');
            if let (Some(c), Some(t), Some(p)) = (it.next(), it.next(), it.next()) {
                if let (Ok(c), Ok(t)) = (c.parse(), t.parse()) {
                    r.paths.insert(p.to_lowercase(), (c, t));
                    if p != p.to_lowercase() {
                        r.shown.insert(p.to_lowercase(), p.to_string());
                    }
                }
            }
        }
    }
    r.rebuild_names();
    r
}

/// Records that `path` was opened now and saves the list.
pub fn record(path: &str) {
    crate::together::record(path);
    let Ok(mut g) = cell().write() else { return };
    let mut paths = g.paths.clone();
    let mut shown = g.shown.clone();
    shown.insert(path.to_lowercase(), path.to_string());
    let now = now_secs();
    let e = paths.entry(path.to_lowercase()).or_insert((0, now));
    e.0 = e.0.saturating_add(1);
    e.1 = now;
    if paths.len() > MAX {
        // Drop the least recently opened.
        let mut v: Vec<_> = paths.into_iter().collect();
        v.sort_by_key(|(_, (_, t))| std::cmp::Reverse(*t));
        v.truncate(MAX);
        paths = v.into_iter().collect();
    }
    shown.retain(|k, _| paths.contains_key(k));
    let mut r = Recent { paths, names: HashSet::new(), shown };
    r.rebuild_names();
    let text: String = r.paths.iter().map(|(p, (c, t))| format!("{c}\t{t}\t{}\n", r.display(p))).collect();
    *g = Arc::new(r);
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
    fn levels() {
        let mut r = Recent::default();
        let now = 10_000_000;
        r.paths.insert("c:\\a\\fattura.pdf".into(), (20, now));
        r.paths.insert("c:\\a\\vecchio.pdf".into(), (1, now - 90 * 86_400));
        r.rebuild_names();
        assert!(r.has_name(b"fattura.pdf"));
        assert!(!r.has_name(b"altro.pdf"));
        assert_eq!(r.level("c:\\a\\fattura.pdf", now), 0);
        assert_eq!(r.level("c:\\a\\vecchio.pdf", now), 6);
        assert_eq!(r.level("c:\\a\\altro.pdf", now), 7);
        r.shown.insert("c:\\a\\fattura.pdf".into(), "C:\\A\\Fattura.pdf".into());
        assert_eq!(r.latest(1), vec!["C:\\A\\Fattura.pdf".to_string()]);
        assert_eq!(r.top_folders(1), vec![("C:\\A".to_string(), 21)]);
    }
}
