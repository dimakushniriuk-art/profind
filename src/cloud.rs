//! Cloud folders (OneDrive, Google Drive, Dropbox, iCloud) and files that
//! are only online. Online-only files are listed and found by name, but
//! Scovo never reads their content on its own, so nothing gets downloaded.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub service: &'static str,
    pub path: String,
}

/// Cloud folders on this PC. `env` reads environment variables, `exists`
/// checks folders, `volumes` gives (letter, label) of mounted drives.
/// Windows-style join, the same on every build (paths here are Windows paths).
fn join(a: &Path, b: &str) -> PathBuf {
    PathBuf::from(format!("{}\\{b}", a.to_string_lossy().trim_end_matches(['\\', '/'])))
}

pub fn detect_with(env: &dyn Fn(&str) -> Option<String>, exists: &dyn Fn(&Path) -> bool, read: &dyn Fn(&Path) -> Option<String>, volumes: &[(char, String)]) -> Vec<Folder> {
    let mut out: Vec<Folder> = Vec::new();
    let mut add = |service: &'static str, p: PathBuf| {
        let path = p.to_string_lossy().trim_end_matches(['\\', '/']).to_string();
        if !path.is_empty() && exists(&p) && !out.iter().any(|f| f.path.eq_ignore_ascii_case(&path)) {
            out.push(Folder { service, path });
        }
    };
    for (var, name) in [("OneDriveConsumer", "OneDrive"), ("OneDriveCommercial", "OneDrive (lavoro)"), ("OneDrive", "OneDrive")] {
        if let Some(v) = env(var) {
            add(name, PathBuf::from(v));
        }
    }
    let home = env("USERPROFILE").map(PathBuf::from);
    // Google Drive for desktop: a drive called "Google Drive" (G: by default).
    for (letter, label) in volumes {
        if label.eq_ignore_ascii_case("Google Drive") {
            let root = PathBuf::from(format!("{letter}:\\"));
            for sub in ["My Drive", "Il mio Drive"] {
                add("Google Drive", join(&root, sub));
            }
            add("Google Drive", join(&root, "Shared drives"));
            add("Google Drive", join(&root, "Drive condivisi"));
        }
    }
    if let Some(h) = &home {
        add("Google Drive", join(h, "Google Drive"));
        add("iCloud Drive", join(h, "iCloudDrive"));
    }
    // Dropbox writes where it lives in info.json.
    for base in [env("APPDATA"), env("LOCALAPPDATA")].into_iter().flatten() {
        if let Some(json) = read(&join(&join(Path::new(&base), "Dropbox"), "info.json")) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) {
                for kind in ["personal", "business"] {
                    if let Some(p) = v.get(kind).and_then(|k| k.get("path")).and_then(|p| p.as_str()) {
                        add("Dropbox", PathBuf::from(p));
                    }
                }
            }
        }
    }
    if let Some(h) = &home {
        add("Dropbox", join(h, "Dropbox"));
    }
    out
}

pub fn detect() -> Vec<Folder> {
    detect_with(
        &|k| std::env::var(k).ok().filter(|v| !v.is_empty()),
        &|p| p.is_dir(),
        &|p| std::fs::read_to_string(p).ok(),
        &volume_labels(),
    )
}

#[cfg(windows)]
fn volume_labels() -> Vec<(char, String)> {
    crate::mft::volume_labels()
}

#[cfg(not(windows))]
fn volume_labels() -> Vec<(char, String)> {
    Vec::new()
}

/// True for cloud placeholders whose content is not on the PC: opening
/// them would download them.
#[cfg(windows)]
pub fn online_only(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0)
}

#[cfg(not(windows))]
pub fn online_only(_: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_cloud_folders() {
        let env = |k: &str| match k {
            "OneDrive" | "OneDriveConsumer" => Some("C:\\Users\\dima\\OneDrive".to_string()),
            "USERPROFILE" => Some("C:\\Users\\dima".to_string()),
            "APPDATA" => Some("C:\\Users\\dima\\AppData\\Roaming".to_string()),
            _ => None,
        };
        let present = ["C:\\Users\\dima\\OneDrive", "G:\\Il mio Drive", "D:\\Dropbox", "C:\\Users\\dima\\iCloudDrive"];
        let exists = |p: &Path| present.iter().any(|x| p.to_string_lossy() == *x);
        let read = |p: &Path| p.to_string_lossy().contains("Dropbox").then(|| r#"{"personal":{"path":"D:\\Dropbox","host":1}}"#.to_string());
        let found = detect_with(&env, &exists, &read, &[('G', "Google Drive".into())]);
        let names: Vec<&str> = found.iter().map(|f| f.service).collect();
        assert_eq!(names, ["OneDrive", "Google Drive", "iCloud Drive", "Dropbox"]);
        assert_eq!(found[3].path, "D:\\Dropbox");
    }
}
