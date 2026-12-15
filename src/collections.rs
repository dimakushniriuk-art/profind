//! Collections: named groups of files and folders from anywhere on the PC,
//! shown together like one folder (`raccolta:viaggio`). Nothing is copied
//! or moved. Kept in `Scovo-data/collections.txt`, one `name<TAB>path` line
//! per item, in the order they were added.

use std::sync::{Arc, OnceLock, RwLock};

#[derive(Default, Clone)]
pub struct Collections {
    /// (name, items as written), in creation order.
    lists: Vec<(String, Vec<String>)>,
}

impl Collections {
    pub fn names(&self) -> Vec<(String, usize)> {
        self.lists.iter().map(|(n, v)| (n.clone(), v.len())).collect()
    }

    pub fn items(&self, name: &str) -> Vec<String> {
        let name = crate::tags::normalize(name);
        self.lists.iter().find(|(n, _)| *n == name).map(|(_, v)| v.clone()).unwrap_or_default()
    }

    /// Collections that hold `path`.
    pub fn of(&self, path: &str) -> Vec<String> {
        let low = path.to_lowercase();
        self.lists.iter().filter(|(_, v)| v.iter().any(|p| p.to_lowercase() == low)).map(|(n, _)| n.clone()).collect()
    }

    fn to_text(&self) -> String {
        let mut s = String::new();
        for (n, v) in &self.lists {
            if v.is_empty() {
                s.push_str(&format!("{n}\t\n"));
            }
            for p in v {
                s.push_str(&format!("{n}\t{p}\n"));
            }
        }
        s
    }

    fn from_text(text: &str) -> Self {
        let mut c = Collections::default();
        for line in text.lines() {
            if let Some((n, p)) = line.split_once('\t') {
                let i = match c.lists.iter().position(|(x, _)| x == n) {
                    Some(i) => i,
                    None => {
                        c.lists.push((n.to_string(), Vec::new()));
                        c.lists.len() - 1
                    }
                };
                if !p.is_empty() {
                    c.lists[i].1.push(p.to_string());
                }
            }
        }
        c
    }

    /// Adds `paths` to `name`, or takes them out if all are already there.
    /// Returns true if they were added.
    fn toggle(&mut self, name: &str, paths: &[String]) -> bool {
        let i = match self.lists.iter().position(|(x, _)| x == name) {
            Some(i) => i,
            None => {
                self.lists.push((name.to_string(), Vec::new()));
                self.lists.len() - 1
            }
        };
        let list = &mut self.lists[i].1;
        let has = |l: &Vec<String>, p: &String| l.iter().any(|x| x.eq_ignore_ascii_case(p));
        let all = paths.iter().all(|p| has(list, p));
        if all {
            list.retain(|x| !paths.iter().any(|p| x.eq_ignore_ascii_case(p)));
        } else {
            for p in paths {
                if !has(list, p) {
                    list.push(p.clone());
                }
            }
        }
        !all
    }
}

fn cell() -> &'static RwLock<Arc<Collections>> {
    static C: OnceLock<RwLock<Arc<Collections>>> = OnceLock::new();
    C.get_or_init(|| RwLock::new(Arc::new(Collections::from_text(&std::fs::read_to_string(file()).unwrap_or_default()))))
}

fn file() -> std::path::PathBuf {
    crate::config::Config::data_dir().join("collections.txt")
}

pub fn get() -> Arc<Collections> {
    cell().read().map(|g| g.clone()).unwrap_or_default()
}

fn update(f: impl FnOnce(&mut Collections) -> bool) -> bool {
    let Ok(mut g) = cell().write() else { return false };
    let mut c = (**g).clone();
    let r = f(&mut c);
    let text = c.to_text();
    *g = Arc::new(c);
    drop(g);
    let path = file();
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(path, text);
    r
}

/// Adds the files to the collection (created if new), or removes them if
/// they are all in it already. Returns true if added.
pub fn toggle(name: &str, paths: &[String]) -> bool {
    let name = crate::tags::normalize(name);
    if name.is_empty() {
        return false;
    }
    update(|c| c.toggle(&name, paths))
}

pub fn remove_collection(name: &str) {
    update(|c| {
        c.lists.retain(|(n, _)| n != name);
        true
    });
}

/// Keeps collections right when Scovo renames or moves a file.
pub fn moved(from: &str, to: &str) {
    if get().of(from).is_empty() {
        return;
    }
    update(|c| {
        for (_, v) in &mut c.lists {
            for p in v.iter_mut().filter(|p| p.eq_ignore_ascii_case(from)) {
                *p = to.to_string();
            }
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_and_roundtrips() {
        let mut c = Collections::default();
        let a = vec!["C:\\Foto\\mare.jpg".to_string(), "D:\\Doc\\biglietto.pdf".to_string()];
        assert!(c.toggle("viaggio", &a));
        assert_eq!(c.items("Viaggio"), a);
        assert_eq!(c.of("c:\\foto\\MARE.jpg"), vec!["viaggio".to_string()]);
        let c2 = Collections::from_text(&c.to_text());
        assert_eq!(c2.items("viaggio"), a);
        let mut c3 = c2.clone();
        assert!(!c3.toggle("viaggio", &a));
        assert!(c3.items("viaggio").is_empty());
        // An empty collection is kept.
        assert_eq!(Collections::from_text(&c3.to_text()).names(), vec![("viaggio".to_string(), 0)]);
    }
}
