//! User settings, saved as `Scovo.toml` next to the executable (portable)
//! or, if that folder is read-only, in %APPDATA%\Scovo.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Config {
    /// Index every local drive (internal and USB) automatically.
    pub all_drives: bool,
    /// Extra or specific places: folders, network shares (\\server\share), drives.
    pub locations: Vec<Location>,
    /// Folder names or full paths that are never indexed.
    pub exclude: Vec<String>,
    /// Re-scan locations that cannot be followed live, in minutes (0 = never).
    pub rescan_minutes: u32,
    pub sort: Sort,
    /// Show results in groups, in this order.
    pub group: bool,
    pub group_order: Vec<Group>,
    /// Filter chips in display order, with visibility.
    pub filters: Vec<Filter>,
    pub theme: ThemeChoice,
    pub language: Language,
    /// "double-ctrl", "double-shift", "double-alt" or a key combination
    /// such as "Alt+Space" / "Ctrl+Shift+F".
    pub hotkey: String,
    /// None until the user has answered the first-run question.
    pub autostart: Option<bool>,
    /// Last window position and size (physical pixels).
    pub window: Option<[i32; 4]>,
    pub preview: bool,
    /// Search inside files (text, code, PDF, Office, OpenDocument).
    pub content: bool,
    /// Folders whose files are read for content search; empty = user folder.
    pub content_roots: Vec<String>,
    pub content_max_file_mb: u32,
    pub content_max_total_mb: u32,
    /// Read text in images and scanned PDFs (Windows OCR). Off by default: slower.
    pub content_ocr: bool,
    /// Text size in percent; 0 = follow Windows (Settings > Accessibility > Text size).
    pub text_size: u16,
    /// Opaque window instead of glass; also on when Windows transparency effects are off.
    pub reduce_transparency: bool,
    /// Accent colour: "sistema" (Windows accent) or a name from theme::ACCENTS.
    pub accent: String,
    /// How see-through the glass is, 0 (almost solid) to 100 (very clear).
    pub glass: u8,
    /// Strong contrast: off, on, or follow Windows' contrast themes (auto).
    pub contrast: Contrast,
    /// Shorter result rows, so more fit.
    pub compact: bool,
    /// Names under the file-type icons (off: icons only, name on hover).
    pub tile_labels: bool,
    /// Line with the useful keys under the results.
    #[serde(default = "yes")]
    pub key_bar: bool,
    /// Columns (name, folder, date, size, type) when the window is wide.
    #[serde(default = "yes")]
    pub columns: bool,
    /// "Cerca con Scovo qui" in Explorer's right-click menu.
    #[serde(default)]
    pub explorer_menu: bool,
    /// Word, Excel, PowerPoint… previewed as pages, through the office
    /// suite installed on the PC (see `docpdf`).
    #[serde(default = "yes")]
    pub office_pages: bool,
    #[serde(default)]
    pub backdrop: Backdrop,
    /// Width of the window in points, set by dragging its sides.
    pub window_width: f32,
    /// Images as a grid of thumbnails instead of a list.
    pub grid: bool,
    /// Read NTFS drives directly (instant index, live updates) through a small elevated helper.
    pub fast_index: bool,
    /// Start that helper through a scheduled task, so Windows does not ask each time.
    pub fast_index_task: bool,
    /// Content indexing waits while the PC runs on battery.
    pub pause_on_battery: bool,
    /// Content indexing waits while other programs keep the CPU busy.
    pub pause_when_busy: bool,
    /// Search by meaning with a local AI model (downloaded on request).
    pub semantic: bool,
    /// Search inside photos with a local AI model (downloaded on request).
    pub vision: bool,
    /// Plugin files (`*.wasm`) the user turned off.
    pub plugins_off: Vec<String>,
    /// Look for new versions on GitHub Releases (install only on request).
    pub check_updates: bool,
    /// Install updates without asking, while Scovo is hidden (the previous
    /// version is kept and can be restored).
    pub auto_update: bool,
    /// Last update check, ms since epoch (checks at most once a day).
    pub last_update_check: i64,
    /// Automatic rules (move or copy matching files).
    pub rules: Vec<crate::rules::Rule>,
    /// Folders whose files stay hidden until unlocked.
    pub private_folders: Vec<String>,
    /// "salt$hash" of the PIN for private folders; empty = no PIN.
    pub private_pin: String,
    /// Warn about suspicious file activity (encryption, bursts of changes).
    pub guard: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Filter {
    pub cat: u8,
    pub visible: bool,
}

/// Which Windows backdrop is behind the glass.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Backdrop {
    /// Clear glass: what is behind the window shows through, blurred.
    #[default]
    Auto,
    /// Blurs what is behind the window: the most "glass".
    Acrylic,
    /// Tinted by the wallpaper (Windows 11): uses less battery.
    Mica,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Contrast {
    Auto,
    Off,
    On,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    Auto,
    Light,
    Dark,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Auto,
    It,
    En,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Location {
    pub path: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SortKey {
    Relevance,
    Name,
    Modified,
    Size,
    Type,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Sort {
    pub key: SortKey,
    pub descending: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    Folders,
    Files,
    Images,
    /// Matches found inside files (always shown last).
    Content,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Group::Folders => "Cartelle",
            Group::Files => "File",
            Group::Images => "Immagini",
            Group::Content => "Nel contenuto",
        }
    }

    pub fn of(is_dir: bool, cat: u8) -> Group {
        if is_dir {
            Group::Folders
        } else if cat == crate::category::IMAGE {
            Group::Images
        } else {
            Group::Files
        }
    }
}

impl SortKey {
    pub fn label(self) -> &'static str {
        match self {
            SortKey::Relevance => "Pertinenza",
            SortKey::Name => "Nome",
            SortKey::Modified => "Data modifica",
            SortKey::Size => "Dimensione",
            SortKey::Type => "Tipo",
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            all_drives: true,
            locations: Vec::new(),
            exclude: vec![
                "$Recycle.Bin".into(),
                "System Volume Information".into(),
                "C:\\Windows\\WinSxS".into(),
                "node_modules".into(),
                ".git".into(),
                // Scovo's own index and model, next to the exe.
                "Scovo-data".into(),
            ],
            rescan_minutes: 30,
            sort: Sort { key: SortKey::Relevance, descending: false },
            group: true,
            group_order: vec![Group::Folders, Group::Files, Group::Images],
            filters: crate::category::ALL.iter().map(|&cat| Filter { cat, visible: true }).collect(),
            theme: ThemeChoice::Auto,
            language: Language::Auto,
            hotkey: "double-ctrl".into(),
            autostart: None,
            window: None,
            preview: false,
            content: true,
            content_roots: Vec::new(),
            content_max_file_mb: 25,
            content_max_total_mb: 4096,
            content_ocr: false,
            text_size: 0,
            reduce_transparency: false,
            accent: "sistema".into(),
            glass: 50,
            contrast: Contrast::Auto,
            compact: false,
            tile_labels: false,
            key_bar: true,
            columns: true,
            explorer_menu: false,
            office_pages: true,
            backdrop: Backdrop::Auto,
            window_width: crate::app::WIDTH,
            grid: false,
            fast_index: true,
            fast_index_task: true,
            pause_on_battery: true,
            pause_when_busy: true,
            semantic: false,
            vision: false,
            plugins_off: Vec::new(),
            check_updates: true,
            auto_update: false,
            last_update_check: 0,
            rules: Vec::new(),
            private_folders: Vec::new(),
            private_pin: String::new(),
            guard: true,
        }
    }
}

/// Tests only: a private folder for settings and indexes, so a test run
/// never touches the ones next to the test program.
#[cfg(test)]
pub static TEST_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

impl Config {
    pub fn path() -> PathBuf {
        let name = "Scovo.toml";
        #[cfg(test)]
        if let Some(dir) = TEST_DIR.get() {
            return dir.join(name);
        }
        if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
            let candidate = dir.join(name);
            if candidate.exists() || is_writable(&dir) {
                return candidate;
            }
        }
        let base = std::env::var("APPDATA").or_else(|_| std::env::var("HOME")).unwrap_or_else(|_| ".".into());
        PathBuf::from(base).join("Scovo").join(name)
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| toml::from_str::<Config>(&s).ok())
            .map(Config::normalized)
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, text)
    }

    /// Makes sure every group appears exactly once in `group_order`.
    fn normalized(mut self) -> Self {
        let mut seen = vec![Group::Content];
        self.group_order.retain(|g| {
            let fresh = !seen.contains(g);
            seen.push(*g);
            fresh
        });
        for g in [Group::Folders, Group::Files, Group::Images] {
            if !self.group_order.contains(&g) {
                self.group_order.push(g);
            }
        }
        // Keep known categories once each; add new ones at the end.
        let mut seen = Vec::new();
        self.filters.retain(|f| {
            let ok = crate::category::ALL.contains(&f.cat) && !seen.contains(&f.cat);
            seen.push(f.cat);
            ok
        });
        for c in crate::category::ALL {
            if !self.filters.iter().any(|f| f.cat == c) {
                self.filters.push(Filter { cat: c, visible: true });
            }
        }
        self
    }

    /// Where the content index lives (next to the settings).
    pub fn data_dir() -> PathBuf {
        Self::path().with_file_name("Scovo-data")
    }

    /// What belongs to this PC only (its file index, content index and
    /// vectors), so one USB stick can serve several PCs: settings, labels,
    /// favourites and saved searches are shared, indexes are not.
    pub fn machine_dir() -> PathBuf {
        let name = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "pc".into());
        let safe: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        Self::data_dir().join("pc").join(safe)
    }

    /// Moves indexes kept by older versions in the shared folder to this
    /// PC's folder, so nothing is indexed again after the update.
    pub fn migrate_machine_data() {
        let (shared, mine) = (Self::data_dir(), Self::machine_dir());
        let _ = std::fs::create_dir_all(&mine);
        for (from, to) in [
            (shared.join("content"), mine.join("content")),
            (shared.join("index.bin"), mine.join("index.bin")),
            (shared.join("semantic").join("vectors.bin"), mine.join("vectors.bin")),
        ] {
            if from.exists() && !to.exists() {
                let _ = std::fs::rename(&from, &to);
            }
        }
    }

    /// Other PCs that keep an index on this stick, with the space used.
    pub fn other_machines() -> Vec<(String, u64)> {
        let mine = Self::machine_dir();
        let Ok(rd) = std::fs::read_dir(Self::data_dir().join("pc")) else { return Vec::new() };
        let mut v: Vec<(String, u64)> = rd
            .flatten()
            .filter(|e| e.path() != mine && e.path().is_dir())
            .map(|e| (e.file_name().to_string_lossy().into_owned(), dir_size(&e.path())))
            .collect();
        v.sort();
        v
    }

    pub fn remove_machine(name: &str) -> std::io::Result<()> {
        if name.is_empty() || name.contains(['/', '\\', '.']) {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        std::fs::remove_dir_all(Self::data_dir().join("pc").join(name))
    }

    /// Folders to read for content search.
    pub fn content_roots(&self) -> Vec<String> {
        if !self.content_roots.is_empty() {
            return self.content_roots.clone();
        }
        std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).map(|h| vec![h]).unwrap_or_default()
    }

    /// Rank of a group in the configured order (0 when grouping is off).
    pub fn group_rank(&self, g: Group) -> u8 {
        if !self.group {
            return 0;
        }
        self.group_order.iter().position(|x| *x == g).unwrap_or(0) as u8
    }

    /// True if a folder with this name / full path must be skipped.
    pub fn is_excluded(&self, name: &str, full_path: impl FnOnce() -> String) -> bool {
        let mut need_path = false;
        for x in &self.exclude {
            if x.contains(['\\', '/']) {
                let last = x.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("");
                if last.eq_ignore_ascii_case(name) {
                    need_path = true;
                }
            } else if x.eq_ignore_ascii_case(name) {
                return true;
            }
        }
        if need_path {
            let full = full_path();
            let full = full.trim_end_matches(['\\', '/']);
            return self
                .exclude
                .iter()
                .any(|x| x.contains(['\\', '/']) && x.trim_end_matches(['\\', '/']).eq_ignore_ascii_case(full));
        }
        false
    }
}

fn is_writable(dir: &std::path::Path) -> bool {
    let probe = dir.join(".scovo-write-test");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}


fn dir_size(p: &std::path::Path) -> u64 {
    std::fs::read_dir(p)
        .map(|rd| {
            rd.flatten()
                .map(|e| match e.metadata() {
                    Ok(m) if m.is_dir() => dir_size(&e.path()),
                    Ok(m) => m.len(),
                    Err(_) => 0,
                })
                .sum()
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_excludes() {
        let mut c = Config::default();
        c.locations.push(Location { path: "\\\\nas\\foto".into(), enabled: true });
        let text = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back, c);
        // Missing fields fall back to defaults.
        let partial: Config = toml::from_str("group = false").unwrap();
        assert!(!partial.group && partial.all_drives);

        assert!(c.is_excluded("node_modules", || unreachable!()));
        assert!(c.is_excluded("WinSxS", || "C:\\Windows\\WinSxS".into()));
        assert!(!c.is_excluded("WinSxS", || "D:\\Backup\\WinSxS".into()));
        assert!(!c.is_excluded("Documenti", || unreachable!()));
        assert_eq!(c.group_rank(Group::Images), 2);
    }
}
