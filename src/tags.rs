//! Labels on files and folders, and favourites (the label "preferiti").
//! Kept in `Scovo-data/tags.txt`, one `path<TAB>label,label` line per item.
//! Searchable with `tag:lavoro` or `fav:`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, OnceLock, RwLock};

pub const FAVORITE: &str = "preferiti";

#[derive(Default, Clone)]
pub struct Tags {
    /// Lowercase path -> (path as written, labels).
    items: HashMap<String, (String, BTreeSet<String>)>,
    /// Lowercase file names of tagged items: a cheap first check in search.
    names: HashSet<Vec<u8>>,
}

fn name_of(p: &str) -> &str {
    p.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(p)
}

impl Tags {
    pub fn has_name(&self, lower_name: &[u8]) -> bool {
        !self.names.is_empty() && self.names.contains(lower_name)
    }

    /// True if `lower_path` has every label in `wanted` (lowercase).
    pub fn has_all(&self, lower_path: &str, wanted: &[String]) -> bool {
        self.items.get(lower_path).is_some_and(|(_, t)| wanted.iter().all(|w| t.contains(w)))
    }

    pub fn of(&self, path: &str) -> Vec<String> {
        self.items.get(&path.to_lowercase()).map(|(_, t)| t.iter().cloned().collect()).unwrap_or_default()
    }

    pub fn is_favorite(&self, path: &str) -> bool {
        self.items.get(&path.to_lowercase()).is_some_and(|(_, t)| t.contains(FAVORITE))
    }

    /// Every label with how many items carry it, favourites first.
    pub fn all(&self) -> Vec<(String, usize)> {
        let mut m: BTreeMap<String, usize> = BTreeMap::new();
        for (_, t) in self.items.values() {
            for x in t {
                *m.entry(x.clone()).or_default() += 1;
            }
        }
        let mut v: Vec<_> = m.into_iter().collect();
        v.sort_by_key(|(t, _)| (t != FAVORITE, t.clone()));
        v
    }

    /// Paths (as written) that carry `label`, sorted by name.
    pub fn with(&self, label: &str) -> Vec<String> {
        let mut v: Vec<String> = self.items.values().filter(|(_, t)| t.contains(label)).map(|(p, _)| p.clone()).collect();
        v.sort_by_key(|p| name_of(p).to_lowercase());
        v
    }

    fn rebuild(&mut self) {
        self.items.retain(|_, (_, t)| !t.is_empty());
        self.names = self.items.keys().map(|p| name_of(p).as_bytes().to_vec()).collect();
    }

    fn to_text(&self) -> String {
        let mut v: Vec<_> = self.items.values().map(|(p, t)| format!("{p}\t{}\n", t.iter().cloned().collect::<Vec<_>>().join(","))).collect();
        v.sort();
        v.concat()
    }

    fn from_text(text: &str) -> Tags {
        let mut t = Tags::default();
        for line in text.lines() {
            if let Some((p, labels)) = line.split_once('\t') {
                let set: BTreeSet<String> = labels.split(',').map(normalize).filter(|l| !l.is_empty()).collect();
                t.items.insert(p.to_lowercase(), (p.to_string(), set));
            }
        }
        t.rebuild();
        t
    }
}

/// Labels are lowercase words: "Lavoro 2026" -> "lavoro-2026".
pub fn normalize(label: &str) -> String {
    label.trim().trim_start_matches('#').to_lowercase().split_whitespace().collect::<Vec<_>>().join("-").replace([',', '\t'], "")
}

fn cell() -> &'static RwLock<Arc<Tags>> {
    static C: OnceLock<RwLock<Arc<Tags>>> = OnceLock::new();
    C.get_or_init(|| {
        let text = std::fs::read_to_string(file()).unwrap_or_default();
        RwLock::new(Arc::new(Tags::from_text(&text)))
    })
}

fn file() -> std::path::PathBuf {
    crate::config::Config::data_dir().join("tags.txt")
}

pub fn get() -> Arc<Tags> {
    cell().read().map(|g| g.clone()).unwrap_or_default()
}

/// Adds `label` to all `paths`, or removes it if all already have it.
/// Returns true if the label was added.
pub fn toggle(paths: &[String], label: &str) -> bool {
    let label = normalize(label);
    if label.is_empty() || paths.is_empty() {
        return false;
    }
    let Ok(mut g) = cell().write() else { return false };
    let mut t = (**g).clone();
    let all = paths.iter().all(|p| t.items.get(&p.to_lowercase()).is_some_and(|(_, s)| s.contains(&label)));
    for p in paths {
        let e = t.items.entry(p.to_lowercase()).or_insert_with(|| (p.clone(), BTreeSet::new()));
        if all {
            e.1.remove(&label);
        } else {
            e.1.insert(label.clone());
        }
    }
    t.rebuild();
    let text = t.to_text();
    *g = Arc::new(t);
    drop(g);
    let f = file();
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(f, text);
    !all
}

/// Keeps labels when Scovo itself renames or moves an item.
pub fn moved(from: &str, to: &str) {
    let Ok(mut g) = cell().write() else { return };
    let Some(entry) = g.items.get(&from.to_lowercase()).cloned() else { return };
    let mut t = (**g).clone();
    t.items.remove(&from.to_lowercase());
    t.items.insert(to.to_lowercase(), (to.to_string(), entry.1));
    t.rebuild();
    let text = t.to_text();
    *g = Arc::new(t);
    drop(g);
    let _ = std::fs::write(file(), text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let t = Tags::from_text("C:\\Doc\\Fattura.pdf\tlavoro,preferiti\nC:\\Foto\tvacanze\n");
        assert!(t.is_favorite("c:\\doc\\fattura.pdf"));
        assert!(t.has_name(b"fattura.pdf"));
        assert!(t.has_all("c:\\doc\\fattura.pdf", &["lavoro".into()]));
        assert!(!t.has_all("c:\\foto", &["lavoro".into()]));
        assert_eq!(t.all()[0].0, FAVORITE);
        assert_eq!(t.with("vacanze"), vec!["C:\\Foto".to_string()]);
        assert_eq!(Tags::from_text(&t.to_text()).to_text(), t.to_text());
        assert_eq!(normalize(" #Lavoro 2026 "), "lavoro-2026");
    }
}
