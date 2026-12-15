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
                }
            }
        }
    }
    r.rebuild_names();
    r
}

/// Records that `path` was opened now and saves the list.
pub fn record(path: &str) {
    let Ok(mut g) = cell().write() else { return };
    let mut paths = g.paths.clone();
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
    let mut r = Recent { paths, names: HashSet::new() };
    r.rebuild_names();
    let text: String = r.paths.iter().map(|(p, (c, t))| format!("{c}\t{t}\t{p}\n")).collect();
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
    }
}
