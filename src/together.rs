//! A log of opened files (`Scovo-data/opens.log`, `secs<TAB>path`), for the
//! day's timeline and for "Usati insieme": files you usually open within a
//! few minutes of each other (the offer and its price list, the invoice and
//! the bank statement).

use std::collections::HashMap;

const KEEP: usize = 5000;
/// Two opens this close belong to the same piece of work.
const WINDOW_SECS: u64 = 15 * 60;

fn file() -> std::path::PathBuf {
    crate::config::Config::data_dir().join("opens.log")
}

/// Every open, oldest first.
pub fn opens() -> Vec<(u64, String)> {
    std::fs::read_to_string(file())
        .map(|t| t.lines().filter_map(|l| l.split_once('\t')).filter_map(|(s, p)| Some((s.parse().ok()?, p.to_string()))).collect())
        .unwrap_or_default()
}

/// Adds an open of `path` now; keeps the newest `KEEP`.
pub fn record(path: &str) {
    record_at(path, crate::recent::now_secs());
}

fn record_at(path: &str, secs: u64) {
    let mut all = opens();
    all.push((secs, path.to_string()));
    if all.len() > KEEP {
        all.drain(..all.len() - KEEP);
    }
    let dir = crate::config::Config::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let text: String = all.iter().map(|(s, p)| format!("{s}\t{p}\n")).collect();
    let _ = std::fs::write(file(), text);
}

/// Files most often opened within 15 minutes of `path`, best first.
pub fn with(path: &str, n: usize) -> Vec<String> {
    together_in(&opens(), path, n).into_iter().filter(|p| std::path::Path::new(p).exists()).collect()
}

fn together_in(log: &[(u64, String)], path: &str, n: usize) -> Vec<String> {
    let me = path.to_lowercase();
    let mine: Vec<u64> = log.iter().filter(|(_, p)| p.to_lowercase() == me).map(|(s, _)| *s).collect();
    if mine.is_empty() {
        return Vec::new();
    }
    // Each other file counts once per open of `path` it was near.
    let mut score: HashMap<String, (u32, u64, String)> = HashMap::new();
    for &t in &mine {
        let mut near: HashMap<String, String> = HashMap::new();
        for (s, p) in log {
            let l = p.to_lowercase();
            if l != me && s.abs_diff(t) <= WINDOW_SECS {
                near.insert(l, p.clone());
            }
        }
        for (l, p) in near {
            let e = score.entry(l).or_insert((0, 0, p));
            e.0 += 1;
            e.1 = e.1.max(t);
        }
    }
    let mut v: Vec<(u32, u64, String)> = score.into_values().collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    v.into_iter().take(n).map(|(_, _, p)| p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_opened_close_together() {
        let log: Vec<(u64, String)> = vec![
            (1000, "C:\\offerta.docx".into()),
            (1300, "C:\\listino.xlsx".into()),
            (5000, "C:\\foto.jpg".into()),
            (90000, "C:\\Offerta.docx".into()),
            (90100, "C:\\listino.xlsx".into()),
            (90200, "C:\\logo.png".into()),
        ];
        assert_eq!(together_in(&log, "c:\\offerta.docx", 5), vec!["C:\\listino.xlsx", "C:\\logo.png"]);
        assert!(together_in(&log, "C:\\altro.txt", 5).is_empty());
    }
}
