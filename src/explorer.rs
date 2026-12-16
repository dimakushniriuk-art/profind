//! "Cerca con Scovo qui" in Explorer's right-click menu (folders, drives and
//! the empty space of a folder). Written in the user's own registry
//! (HKCU), so no administrator rights are needed; off by default, because
//! on a USB stick the path of the exe changes from PC to PC.

/// Where the request from Explorer waits for the window.
fn request_file() -> std::path::PathBuf {
    crate::config::Config::data_dir().join("request.txt")
}

/// Leaves `dir` for the window to show (`in:"dir"`).
pub fn request_folder(dir: &str) {
    let f = request_file();
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(f, dir.trim_end_matches('"'));
}

/// The search for a waiting request from Explorer, if any (taken once).
pub fn take_request() -> Option<String> {
    let f = request_file();
    let dir = std::fs::read_to_string(&f).ok()?;
    let _ = std::fs::remove_file(&f);
    let dir = dir.trim();
    (!dir.is_empty()).then(|| format!("in:\"{dir}\" "))
}

#[cfg(windows)]
const KEYS: &[&str] = &[
    r"HKCU\Software\Classes\Directory\shell\Scovo",
    r"HKCU\Software\Classes\Directory\Background\shell\Scovo",
    r"HKCU\Software\Classes\Drive\shell\Scovo",
];

/// Adds (or removes) the menu entry. Run again at each start while it is
/// on, so that it follows the exe if it moved.
#[cfg(windows)]
pub fn set_menu(on: bool) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let reg = |args: &[&str]| std::process::Command::new("reg.exe").args(args).creation_flags(CREATE_NO_WINDOW).status().map(|s| s.success()).unwrap_or(false);
    if !on {
        return KEYS.iter().map(|k| reg(&["delete", k, "/f"])).fold(true, |a, b| a & b);
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    let exe = exe.display().to_string();
    let label = crate::i18n::tr("Cerca con Scovo qui");
    let command = format!("\"{exe}\" --in \"%V\"");
    let icon = format!("\"{exe}\",0");
    let mut ok = true;
    for k in KEYS {
        ok &= reg(&["add", k, "/ve", "/d", label, "/f"]);
        ok &= reg(&["add", k, "/v", "Icon", "/d", &icon, "/f"]);
        ok &= reg(&["add", &format!(r"{k}\command"), "/ve", "/d", &command, "/f"]);
    }
    ok
}

#[cfg(not(windows))]
pub fn set_menu(_: bool) -> bool {
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn request_round_trip() {
        super::request_folder("C:\\Progetti\\Sito\"");
        assert_eq!(super::take_request().as_deref(), Some("in:\"C:\\Progetti\\Sito\" "));
        assert!(super::take_request().is_none());
    }
}
