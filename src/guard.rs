//! Early warning for suspicious file activity, from the live NTFS changes:
//! many files rewritten in a minute (what ransomware does), files renamed
//! to extensions such as `.locked` or `.encrypted`, ransom notes appearing,
//! or a burst of copies ("file (1).pdf"). Only a warning: Scovo changes
//! nothing. System and temporary folders are ignored.

use parking_lot::Mutex;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Alert {
    /// Files renamed to an encryption-like extension, or ransom notes.
    Encryption { count: usize, example: String },
    /// Very many files changed in a minute in personal folders.
    Burst { count: usize, folder: String },
    /// Many new copies "(1)", "- Copia".
    Copies { count: usize, folder: String },
}

impl Alert {
    pub fn text(&self) -> String {
        use crate::i18n::tr;
        match self {
            Alert::Encryption { count, example } => format!("{}: {count} ({example}). {}", tr("Attenzione, file che sembrano cifrati"), tr("Se non sei stato tu, scollega il PC dalla rete e controlla con l'antivirus.")),
            Alert::Burst { count, folder } => format!("{} {count} {} {folder}", tr("Modificati"), tr("file in un minuto in")),
            Alert::Copies { count, folder } => format!("{} {count} {} {folder}", tr("Create"), tr("copie di file in un minuto in")),
        }
    }
    pub fn serious(&self) -> bool {
        matches!(self, Alert::Encryption { .. })
    }
}

const WINDOW: Duration = Duration::from_secs(60);
const BURST: usize = 400;
const ENCRYPTED: usize = 8;
const COPIES: usize = 50;

const BAD_EXTS: &[&str] = &["locked", "encrypted", "crypt", "crypted", "cry", "enc", "crypz", "cerber", "locky", "zepto", "wncry", "wnry", "ryk", "lockbit", "conti", "akira", "basta", "phobos", "djvu", "stop"];
const NOTES: &[&str] = &["how_to_decrypt", "how-to-decrypt", "readme_decrypt", "decrypt_instructions", "restore_files", "recover_files", "your_files_are_encrypted", "!!!readme", "_readme.txt", "help_decrypt"];

#[derive(Default)]
pub struct Guard {
    events: VecDeque<(Instant, u8, String)>,
    last_alert: Option<Instant>,
    pending: Vec<Alert>,
}

fn ignored(lower: &str) -> bool {
    ["\\windows\\", "\\appdata\\", "\\programdata\\", "\\$recycle.bin\\", "\\temp\\", "\\tmp\\", "\\node_modules\\", "\\.git\\", "\\target\\", "scovo-data", "\\system volume information\\", "/proc/", "/tmp/"]
        .iter()
        .any(|x| lower.contains(x))
}

fn kind(lower: &str) -> u8 {
    let name = lower.rsplit(['\\', '/']).next().unwrap_or(lower);
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    if BAD_EXTS.contains(&ext) || NOTES.iter().any(|n| name.contains(n)) {
        2
    } else if name.contains(" (1)") || name.contains(" (2)") || name.contains(" - copia") || name.contains(" - copy") {
        1
    } else {
        0
    }
}

fn folder_of(p: &str) -> String {
    p.rsplit_once(['\\', '/']).map(|(d, _)| d.to_string()).unwrap_or_default()
}

/// Most common folder among the events of `kind` (or all).
fn top_folder(events: &VecDeque<(Instant, u8, String)>, k: Option<u8>) -> String {
    let mut m: std::collections::HashMap<String, usize> = Default::default();
    for (_, kk, p) in events {
        if k.is_none_or(|k| k == *kk) {
            *m.entry(folder_of(p)).or_default() += 1;
        }
    }
    m.into_iter().max_by_key(|(_, n)| *n).map(|(f, _)| f).unwrap_or_default()
}

impl Guard {
    pub fn observe(&mut self, now: Instant, paths: &[String]) {
        for p in paths {
            let lower = p.to_lowercase();
            if ignored(&lower) {
                continue;
            }
            self.events.push_back((now, kind(&lower), p.clone()));
        }
        while self.events.front().is_some_and(|(t, _, _)| now.duration_since(*t) > WINDOW) {
            self.events.pop_front();
        }
        // At most one warning every 10 minutes.
        if self.last_alert.is_some_and(|t| now.duration_since(t) < Duration::from_secs(600)) {
            return;
        }
        let enc: Vec<&String> = self.events.iter().filter(|e| e.1 == 2).map(|e| &e.2).collect();
        let copies = self.events.iter().filter(|e| e.1 == 1).count();
        let alert = if enc.len() >= ENCRYPTED {
            let example = enc[0].rsplit(['\\', '/']).next().unwrap_or("").to_string();
            Some(Alert::Encryption { count: enc.len(), example })
        } else if self.events.len() >= BURST {
            Some(Alert::Burst { count: self.events.len(), folder: top_folder(&self.events, None) })
        } else if copies >= COPIES {
            Some(Alert::Copies { count: copies, folder: top_folder(&self.events, Some(1)) })
        } else {
            None
        };
        if let Some(a) = alert {
            crate::log::error(&format!("guard: {a:?}"));
            self.last_alert = Some(now);
            self.pending.push(a);
        }
    }
}

static GUARD: Mutex<Option<Guard>> = Mutex::new(None);

/// Called with the paths of files that just changed.
pub fn observe(paths: &[String]) {
    let mut g = GUARD.lock();
    g.get_or_insert_with(Guard::default).observe(Instant::now(), paths);
}

/// Warnings not yet shown.
pub fn take() -> Vec<Alert> {
    GUARD.lock().as_mut().map(|g| std::mem::take(&mut g.pending)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spots_encryption_bursts_and_copies() {
        let t = Instant::now();
        let mut g = Guard::default();
        let enc: Vec<String> = (0..10).map(|i| format!("C:\\Users\\Io\\Documents\\f{i}.docx.locked")).collect();
        g.observe(t, &enc);
        assert!(matches!(g.pending.as_slice(), [Alert::Encryption { count: 10, .. }]));
        // Quiet for 10 minutes after a warning.
        g.observe(t, &enc);
        assert_eq!(g.pending.len(), 1);

        let mut g = Guard::default();
        let normal: Vec<String> = (0..500).map(|i| format!("C:\\Users\\Io\\Pictures\\img{i}.jpg")).collect();
        g.observe(t, &normal);
        assert!(matches!(&g.pending[0], Alert::Burst { folder, .. } if folder == "C:\\Users\\Io\\Pictures"));

        let mut g = Guard::default();
        let sys: Vec<String> = (0..1000).map(|i| format!("C:\\Windows\\Temp\\x{i}.tmp")).collect();
        g.observe(t, &sys);
        assert!(g.pending.is_empty(), "system folders are ignored");

        let copies: Vec<String> = (0..60).map(|i| format!("D:\\Foto\\a{i} (1).jpg")).collect();
        g.observe(t, &copies);
        assert!(matches!(&g.pending[0], Alert::Copies { count: 60, .. }));

        // Old events fall out of the window.
        let mut g = Guard::default();
        g.observe(t, &enc[..5]);
        g.observe(t + Duration::from_secs(120), &enc[5..]);
        assert!(g.pending.is_empty());
    }
}
