//! Local error log: `ProFind.log` next to the settings. Nothing is sent
//! anywhere; the "Report a problem" button only opens a pre-filled GitHub
//! issue in the browser, and the user decides what to paste.

use std::io::Write;

const MAX_BYTES: u64 = 512 * 1024;

pub fn path() -> std::path::PathBuf {
    crate::config::Config::path().with_file_name("ProFind.log")
}

pub fn error(msg: &str) {
    let p = path();
    // Keep the log small: start over when it grows too big.
    if std::fs::metadata(&p).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
        let _ = std::fs::remove_file(&p);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let _ = writeln!(f, "{now}  {msg}");
    }
}

/// Logs panics (crashes) before the process ends.
pub fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        error(&format!("panic: {info}"));
        prev(info);
    }));
}
