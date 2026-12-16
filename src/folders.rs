//! The list of folders to search, shared as a file. "Esporta" writes the
//! folders (and exclusions) to a `.scovo` file; whoever opens that file
//! with Scovo (double click, "Importa", or dragging it onto the window)
//! gets the same folders added to their own list. Network folders
//! (\\server\share) and mapped drives work the same on every PC of an
//! office; personal paths like C:\Users\Name are adjusted to the new user.

use crate::config::{Config, Location};
use serde::{Deserialize, Serialize};

pub const EXT: &str = "scovo";

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Shared {
    /// Always "cartelle di ricerca": tells a Scovo file from anything else.
    pub scovo: String,
    pub versione: u32,
    #[serde(default)]
    pub cartelle: Vec<Folder>,
    #[serde(default)]
    pub escludi: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Folder {
    pub percorso: String,
    #[serde(default = "yes")]
    pub attiva: bool,
}

fn yes() -> bool {
    true
}

const KIND: &str = "cartelle di ricerca";

/// What kind of place a path is, for the list.
pub fn kind(path: &str) -> &'static str {
    let p = path.trim();
    if p.starts_with("\\\\") || p.starts_with("//") {
        "Cartella di rete"
    } else if p.trim_end_matches(['\\', '/']).len() == 2 && p.as_bytes().get(1) == Some(&b':') {
        "Disco"
    } else {
        "Cartella"
    }
}

/// The user folder, written as `%USERPROFILE%` in shared files so that it
/// points to each person's own folder.
fn home() -> Option<String> {
    std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).ok().filter(|h| !h.is_empty())
}

fn generalize(path: &str, home: Option<&str>) -> String {
    match home {
        Some(h) if path.to_lowercase().starts_with(&h.to_lowercase()) && path.get(h.len()..).is_some_and(|r| r.is_empty() || r.starts_with(['\\', '/'])) => {
            format!("%USERPROFILE%{}", &path[h.len()..])
        }
        _ => path.to_string(),
    }
}

fn localize(path: &str, home: Option<&str>) -> String {
    match (path.strip_prefix("%USERPROFILE%"), home) {
        (Some(rest), Some(h)) => format!("{h}{rest}"),
        _ => path.to_string(),
    }
}

pub fn to_shared(cfg: &Config) -> Shared {
    let h = home();
    Shared {
        scovo: KIND.into(),
        versione: 1,
        cartelle: cfg.locations.iter().map(|l| Folder { percorso: generalize(&l.path, h.as_deref()), attiva: l.enabled }).collect(),
        escludi: cfg.exclude.iter().map(|x| generalize(x, h.as_deref())).collect(),
    }
}

/// Writes the list to `path`; returns how many folders it holds.
pub fn export(cfg: &Config, path: &std::path::Path) -> std::io::Result<usize> {
    let s = to_shared(cfg);
    let text = serde_json::to_string_pretty(&s).map_err(std::io::Error::other)?;
    std::fs::write(path, text)?;
    Ok(s.cartelle.len())
}

pub fn read(path: &std::path::Path) -> Result<Shared, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let s: Shared = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| crate::i18n::tr("Non è un elenco di cartelle di Scovo").to_string())?;
    if s.scovo != KIND {
        return Err(crate::i18n::tr("Non è un elenco di cartelle di Scovo").to_string());
    }
    Ok(s)
}

/// Adds the shared folders and exclusions that are not there yet; returns
/// how many folders were added.
pub fn merge(cfg: &mut Config, s: &Shared) -> usize {
    let h = home();
    let same = |a: &str, b: &str| a.trim_end_matches(['\\', '/']).eq_ignore_ascii_case(b.trim_end_matches(['\\', '/']));
    let mut added = 0;
    for f in &s.cartelle {
        let p = localize(&f.percorso, h.as_deref());
        if p.trim().is_empty() || cfg.locations.iter().any(|l| same(&l.path, &p)) {
            continue;
        }
        cfg.locations.push(Location { path: p, enabled: f.attiva });
        added += 1;
    }
    for x in &s.escludi {
        let x = localize(x, h.as_deref());
        if !cfg.exclude.iter().any(|e| same(e, &x)) {
            cfg.exclude.push(x);
        }
    }
    added
}

// ------------------------------------------------ opened from Explorer

fn request_file() -> std::path::PathBuf {
    crate::config::Config::data_dir().join("import.txt")
}

/// Scovo was started with a .scovo file: leave it for the window.
pub fn request_import(file: &str) {
    let f = request_file();
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let file = std::path::Path::new(file);
    let abs = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let _ = std::fs::write(f, abs.to_string_lossy().trim_start_matches(r"\\?\").as_bytes());
}

/// A waiting .scovo file to import, if any (taken once).
pub fn take_request() -> Option<std::path::PathBuf> {
    let f = request_file();
    let p = std::fs::read_to_string(&f).ok()?;
    let _ = std::fs::remove_file(&f);
    let p = p.trim();
    (!p.is_empty()).then(|| std::path::PathBuf::from(p))
}

/// Double click on a .scovo file opens Scovo (this user only, no
/// administrator rights). Done at each start, so it follows the exe when
/// it runs from a USB stick.
#[cfg(windows)]
pub fn register_file_type() {
    use std::os::windows::process::CommandExt;
    let Ok(exe) = std::env::current_exe() else { return };
    let exe = exe.display().to_string();
    let reg = |args: &[&str]| std::process::Command::new("reg.exe").args(args).creation_flags(0x0800_0000).status().map(|s| s.success()).unwrap_or(false);
    let _ = reg(&["add", r"HKCU\Software\Classes\.scovo", "/ve", "/d", "Scovo.Cartelle", "/f"]);
    let _ = reg(&["add", r"HKCU\Software\Classes\Scovo.Cartelle", "/ve", "/d", crate::i18n::tr("Cartelle di ricerca di Scovo"), "/f"]);
    let _ = reg(&["add", r"HKCU\Software\Classes\Scovo.Cartelle\DefaultIcon", "/ve", "/d", &format!("\"{exe}\",0"), "/f"]);
    let _ = reg(&["add", r"HKCU\Software\Classes\Scovo.Cartelle\shell\open\command", "/ve", "/d", &format!("\"{exe}\" \"%1\""), "/f"]);
}

#[cfg(not(windows))]
pub fn register_file_type() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_then_import_on_another_pc() {
        let mut mine = Config { locations: vec![
            Location { path: "\\\\server\\Ufficio\\Fatture".into(), enabled: true },
            Location { path: "D:\\Archivio".into(), enabled: false },
        ], exclude: vec!["node_modules".into()], ..Config::default() };
        mine.locations.push(Location { path: "\\\\NAS\\Foto".into(), enabled: true });
        let file = std::env::temp_dir().join(format!("scovo-test-{}.scovo", std::process::id()));
        assert_eq!(export(&mine, &file).unwrap(), 3);
        let s = read(&file).unwrap();
        let mut theirs = Config { locations: vec![Location { path: "\\\\NAS\\foto\\".into(), enabled: true }], ..Config::default() };
        let before = theirs.exclude.len();
        assert_eq!(merge(&mut theirs, &s), 2, "\\\\NAS\\Foto is already there");
        assert!(theirs.locations.iter().any(|l| l.path == "D:\\Archivio" && !l.enabled));
        assert!(theirs.exclude.iter().any(|x| x == "node_modules"));
        assert!(theirs.exclude.len() >= before);
        assert_eq!(merge(&mut theirs, &s), 0, "importing twice adds nothing");
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn personal_folders_follow_the_user() {
        assert_eq!(generalize("C:\\Users\\Dima\\Documenti", Some("C:\\Users\\Dima")), "%USERPROFILE%\\Documenti");
        assert_eq!(generalize("C:\\Users\\Dimas", Some("C:\\Users\\Dima")), "C:\\Users\\Dimas");
        assert_eq!(localize("%USERPROFILE%\\Documenti", Some("C:\\Users\\Anna")), "C:\\Users\\Anna\\Documenti");
    }

    #[test]
    fn other_files_are_refused() {
        let file = std::env::temp_dir().join(format!("scovo-test-bad-{}.scovo", std::process::id()));
        std::fs::write(&file, "{\"altro\": 1}").unwrap();
        assert!(read(&file).is_err());
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn kinds() {
        assert_eq!(kind("\\\\server\\x"), "Cartella di rete");
        assert_eq!(kind("E:\\"), "Disco");
        assert_eq!(kind("C:\\Dati"), "Cartella");
    }
}
