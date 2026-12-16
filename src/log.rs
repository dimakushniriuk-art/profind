//! Local error log: `Scovo.log` next to the settings. Nothing is sent
//! anywhere; the "Report a problem" button only opens a pre-filled GitHub
//! issue in the browser, and the user decides what to paste.

use std::io::Write;

const MAX_BYTES: u64 = 512 * 1024;

pub fn path() -> std::path::PathBuf {
    crate::config::Config::path().with_file_name("Scovo.log")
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

/// Marks that Scovo stopped because of an error, with what happened, so
/// the next start can offer to report it.
pub fn crash_path() -> std::path::PathBuf {
    crate::config::Config::path().with_file_name("Scovo-crash.txt")
}

fn mark_crash(what: &str) {
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let _ = std::fs::write(crash_path(), format!("{now}  Scovo {}\n{what}\n", env!("CARGO_PKG_VERSION")));
}

/// The crash left by the last run, if any (read once, then forgotten).
pub fn take_crash() -> Option<String> {
    let p = crash_path();
    let text = std::fs::read_to_string(&p).ok()?;
    let _ = std::fs::remove_file(&p);
    Some(text)
}

/// The last lines of the log, for a report.
pub fn tail(lines: usize) -> String {
    let text = std::fs::read_to_string(path()).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Logs panics (crashes) before the process ends; on Windows also the
/// errors that are not panics (access violations in system code).
pub fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = format!("panic: {info}");
        error(&msg);
        // Only the main thread's panics close Scovo; a background job that
        // fails (and is often caught, like a damaged drawing) does not.
        if std::thread::current().name() == Some("main") {
            mark_crash(&msg);
        }
        prev(info);
    }));
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::{SetUnhandledExceptionFilter, EXCEPTION_POINTERS};
        unsafe extern "system" fn on_crash(info: *const EXCEPTION_POINTERS) -> i32 {
            let code = unsafe { info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()).map(|r| (r.ExceptionCode as u32, r.ExceptionAddress as usize)) };
            let msg = match code {
                Some((c, at)) => format!("crash: exception 0x{c:08X} at 0x{at:X}"),
                None => "crash: unknown exception".to_string(),
            };
            error(&msg);
            mark_crash(&msg);
            0 // EXCEPTION_CONTINUE_SEARCH: let Windows end the process as usual
        }
        SetUnhandledExceptionFilter(Some(on_crash));
    }
}
