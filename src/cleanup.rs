//! Guided clean-up of the Downloads folder: unfinished downloads, old
//! installers, archives already extracted, duplicate copies, very big and
//! long-untouched files. Nothing is deleted without the user ticking it,
//! and what goes goes to the Recycle Bin (Ctrl+Z brings it back).

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reason {
    Partial,
    Installer,
    Extracted,
    Duplicate,
    Big,
    Old,
}

impl Reason {
    pub const ALL: [Reason; 6] = [Reason::Partial, Reason::Duplicate, Reason::Extracted, Reason::Installer, Reason::Big, Reason::Old];

    pub fn title(self) -> &'static str {
        match self {
            Reason::Partial => "Download non finiti",
            Reason::Installer => "Programmi di installazione vecchi",
            Reason::Extracted => "Archivi già estratti",
            Reason::Duplicate => "Copie doppie",
            Reason::Big => "File molto grandi",
            Reason::Old => "Non aperti da più di 6 mesi",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Reason::Partial => "Pezzi di download interrotti, più vecchi di un giorno.",
            Reason::Installer => "Setup .exe e .msi di più di 2 settimane fa: il programma è già installato o si riscarica.",
            Reason::Extracted => "ZIP e 7z con accanto la cartella estratta con lo stesso nome.",
            Reason::Duplicate => "Stesso contenuto, scaricato più volte: tengo il file con il nome più semplice.",
            Reason::Big => "Oltre 500 MB. Controlla prima di toglierli.",
            Reason::Old => "Non modificati da più di 180 giorni. Controlla prima di toglierli.",
        }
    }

    /// Safe groups start ticked; the ones that need a look do not.
    pub fn ticked(self) -> bool {
        matches!(self, Reason::Partial | Reason::Duplicate | Reason::Extracted | Reason::Installer)
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub path: String,
    pub size: u64,
    pub reason: Reason,
    pub ticked: bool,
}

pub fn downloads_dir() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    let d = PathBuf::from(home).join("Downloads");
    d.is_dir().then_some(d)
}

const DAY: u64 = 86_400;

/// Looks at the files directly in `dir`. Each file appears once, under its
/// most important reason.
pub fn scan(dir: &Path) -> Vec<Item> {
    let now = std::time::SystemTime::now();
    let mut files = Vec::new();
    let mut folders = std::collections::HashSet::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    for e in rd.flatten() {
        let Ok(md) = e.metadata() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if md.is_dir() {
            folders.insert(name.to_lowercase());
            continue;
        }
        let ago = md.modified().ok().and_then(|m| now.duration_since(m).ok()).map(|d| d.as_secs()).unwrap_or(0);
        files.push((e.path().to_string_lossy().into_owned(), name, md.len(), ago));
    }
    // Duplicates: same content. Keep the simplest name ("a.pdf" over "a (1).pdf").
    let dupes = crate::dupes::find(files.iter().map(|(p, _, s, _)| (p.clone(), *s)).collect(), 1);
    let mut dup_extra = std::collections::HashSet::new();
    for g in dupes.groups {
        let mut v = g.paths.clone();
        v.sort_by_key(|p| (Path::new(p).file_name().map(|n| n.len()).unwrap_or(0), p.clone()));
        dup_extra.extend(v.into_iter().skip(1));
    }
    let mut out = Vec::new();
    for (path, name, size, ago) in files {
        let low = name.to_lowercase();
        let ext = Path::new(&low).extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        let stem = Path::new(&low).file_stem().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        let reason = if matches!(ext.as_str(), "crdownload" | "part" | "partial" | "download" | "tmp") && ago > DAY {
            Some(Reason::Partial)
        } else if dup_extra.contains(&path) {
            Some(Reason::Duplicate)
        } else if matches!(ext.as_str(), "zip" | "7z" | "rar" | "tar" | "gz") && folders.contains(stem.trim_end_matches(".tar")) {
            Some(Reason::Extracted)
        } else if matches!(ext.as_str(), "exe" | "msi" | "msix" | "msixbundle" | "appx") && ago > 14 * DAY {
            Some(Reason::Installer)
        } else if size > 500 << 20 {
            Some(Reason::Big)
        } else if ago > 180 * DAY {
            Some(Reason::Old)
        } else {
            None
        };
        if let Some(reason) = reason {
            out.push(Item { path, size, reason, ticked: reason.ticked() });
        }
    }
    out.sort_by_key(|i| (Reason::ALL.iter().position(|r| *r == i.reason), std::cmp::Reverse(i.size)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_to_clean() {
        let d = std::env::temp_dir().join(format!("scovo-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("progetto")).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(20 * DAY);
        for (n, body) in [("progetto.zip", "zip"), ("setup.exe", "exe"), ("a.pdf", "same"), ("a (1).pdf", "same"), ("x.crdownload", "p"), ("nuovo.txt", "n")] {
            std::fs::write(d.join(n), body).unwrap();
            if n != "nuovo.txt" {
                std::fs::File::options().write(true).open(d.join(n)).unwrap().set_modified(old).unwrap();
            }
        }
        let items = scan(&d);
        let get = |n: &str| items.iter().find(|i| i.path.ends_with(n)).map(|i| i.reason);
        assert_eq!(get("progetto.zip"), Some(Reason::Extracted));
        assert_eq!(get("setup.exe"), Some(Reason::Installer));
        assert_eq!(get("a (1).pdf"), Some(Reason::Duplicate));
        assert_eq!(get("a.pdf"), None);
        assert_eq!(get("x.crdownload"), Some(Reason::Partial));
        assert_eq!(get("nuovo.txt"), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
