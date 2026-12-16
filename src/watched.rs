//! Watched searches: a saved search with the bell on tells you when new
//! files match it (a new invoice in Downloads, a scan in a shared folder).
//! Checked in the background after the index changes; the files already
//! seen are kept in Scovo-data\watched\, so files that arrive while Scovo is
//! closed are reported at the next start too.

use parking_lot::Mutex;
use std::collections::HashSet;
use std::sync::OnceLock;

/// New results not shown yet: (search, new paths).
static NEWS: Mutex<Vec<(String, Vec<String>)>> = Mutex::new(Vec::new());

fn list_file() -> std::path::PathBuf {
    crate::config::Config::data_dir().join("watched.txt")
}

fn seen_file(query: &str) -> std::path::PathBuf {
    // FNV-1a: a short, stable name for the query.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in query.trim().to_lowercase().bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    crate::config::Config::data_dir().join("watched").join(format!("{h:016x}.txt"))
}

fn queries() -> &'static Mutex<Vec<String>> {
    static Q: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    Q.get_or_init(|| {
        Mutex::new(std::fs::read_to_string(list_file()).map(|t| t.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()).unwrap_or_default())
    })
}

pub fn list() -> Vec<String> {
    queries().lock().clone()
}

pub fn is_watched(query: &str) -> bool {
    let q = query.trim();
    queries().lock().iter().any(|w| w.eq_ignore_ascii_case(q))
}

/// Turns the bell on or off for `query`; returns true when it is now on.
/// A watched search is also saved.
pub fn toggle(query: &str) -> bool {
    let q = query.trim().to_string();
    if q.is_empty() {
        return false;
    }
    let mut l = queries().lock();
    let on = if let Some(k) = l.iter().position(|w| w.eq_ignore_ascii_case(&q)) {
        l.remove(k);
        let _ = std::fs::remove_file(seen_file(&q));
        false
    } else {
        l.push(q.clone());
        if !crate::assist::is_saved(&q) {
            crate::assist::toggle_saved(&q);
        }
        true
    };
    let dir = crate::config::Config::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(list_file(), l.join("\n"));
    on
}

/// Compares the results of each watched search with the files seen
/// before. The first time a search is checked only remembers its results.
/// Returns what is new (also kept for the window, see `take_news`).
pub fn check(search: impl Fn(&str) -> Vec<String>) -> Vec<(String, Vec<String>)> {
    let mut found = Vec::new();
    for q in list() {
        let now = search(&q);
        let file = seen_file(&q);
        let text = std::fs::read_to_string(&file).ok();
        // First line: when the search was last checked (Unix seconds).
        let last: u64 = text.as_deref().and_then(|t| t.lines().next()?.strip_prefix("#t=")?.parse().ok()).unwrap_or(0);
        let before: Option<HashSet<String>> = text.map(|t| t.lines().filter(|l| !l.starts_with("#t=")).map(String::from).collect());
        let unseen = new_paths(before.as_ref(), &now);
        // Only files that really arrived since then: a file that just
        // started to match (its text was indexed later) is not news.
        let fresh: Vec<String> = unseen.iter().filter(|p| arrived_since(p, last)).cloned().collect();
        let checked = crate::recent::now_secs();
        let mut all: Vec<String> = before.unwrap_or_default().into_iter().collect();
        all.extend(unseen);
        all.sort();
        if let Some(d) = file.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(&file, format!("#t={checked}\n{}", all.join("\n")));
        if !fresh.is_empty() {
            found.push((q, fresh));
        }
    }
    if !found.is_empty() {
        let mut news = NEWS.lock();
        for (q, paths) in &found {
            match news.iter_mut().find(|(n, _)| n == q) {
                Some((_, p)) => p.extend(paths.iter().cloned()),
                None => news.push((q.clone(), paths.clone())),
            }
        }
    }
    found
}

/// Created or changed after `since` (Unix seconds), with a minute of slack.
fn arrived_since(path: &str, since: u64) -> bool {
    let Ok(m) = std::fs::metadata(path) else { return false };
    let secs = |t: std::io::Result<std::time::SystemTime>| t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    secs(m.created()).max(secs(m.modified())) + 60 >= since
}

/// Paths in `now` that were not in `before` (nothing is new the first time).
fn new_paths(before: Option<&HashSet<String>>, now: &[String]) -> Vec<String> {
    match before {
        None => Vec::new(),
        Some(b) => now.iter().filter(|p| !b.contains(*p)).cloned().collect(),
    }
}

/// New results waiting to be shown in the window.
pub fn news() -> Vec<(String, Vec<String>)> {
    NEWS.lock().clone()
}

/// Forgets the news of one search (shown, or dismissed).
pub fn clear_news(query: &str) {
    NEWS.lock().retain(|(q, _)| q != query);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_new_paths_after_the_first_look() {
        let now = vec!["a.pdf".to_string(), "b.pdf".to_string()];
        assert!(new_paths(None, &now).is_empty());
        let before: HashSet<String> = ["a.pdf".to_string()].into_iter().collect();
        assert_eq!(new_paths(Some(&before), &now), vec!["b.pdf"]);
    }

    #[test]
    fn same_file_for_same_search() {
        assert_eq!(seen_file("Fattura "), seen_file("fattura"));
        assert_ne!(seen_file("fattura"), seen_file("bolletta"));
    }
}
