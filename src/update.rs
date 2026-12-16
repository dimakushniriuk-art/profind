//! Update check against GitHub Releases. By default nothing is installed
//! without the user pressing "Install"; with "install by itself" on, the
//! update waits until Scovo is not in use. Downloads are verified against
//! the SHA-256 published with the release before the executable is
//! replaced, and the previous version stays next to it for a rollback.

use sha2::{Digest, Sha256};

const API: &str = "https://api.github.com/repos/dimakushniriuk-art/profind/releases/latest";

#[derive(Clone, Debug)]
pub struct Update {
    pub version: String,
    pub exe_url: String,
    pub sha_url: Option<String>,
    pub notes_url: String,
}

fn asset_name() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "Scovo-arm64.exe"
    } else {
        "Scovo-x64.exe"
    }
}

/// "v1.2.10" -> [1, 2, 10]
fn parse_version(v: &str) -> Vec<u64> {
    v.trim_start_matches(['v', 'V']).split(['.', '-']).map_while(|p| p.parse().ok()).collect()
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    parse_version(candidate) > parse_version(current)
}

/// Reads the latest release; Some(update) only if it is newer than this build.
pub fn check() -> Option<Update> {
    check_now().ok().flatten()
}

/// Like `check`, but tells "already up to date" (Ok(None)) apart from
/// "could not reach GitHub" (Err), for the "Check now" button.
pub fn check_now() -> Result<Option<Update>, ()> {
    let body = http_get(API).ok_or(())?;
    let json: serde_json::Value = serde_json::from_slice(&body).map_err(|_| ())?;
    let version = json["tag_name"].as_str().ok_or(())?.to_string();
    if !is_newer(&version, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    Ok(release_update(&json, version))
}

fn release_update(json: &serde_json::Value, version: String) -> Option<Update> {
    let assets = json["assets"].as_array()?;
    let url_of = |name: &str| {
        assets.iter().find(|a| a["name"].as_str() == Some(name)).and_then(|a| a["browser_download_url"].as_str()).map(String::from)
    };
    Some(Update {
        exe_url: url_of(asset_name())?,
        sha_url: url_of(&format!("{}.sha256", asset_name())),
        notes_url: json["html_url"].as_str().unwrap_or_default().to_string(),
        version,
    })
}

#[derive(Debug)]
pub enum InstallError {
    Download,
    Checksum,
    Write(#[allow(dead_code)] std::io::Error), // shown in the log via Debug
}

/// Downloads, verifies and swaps in the new executable, then starts it.
/// The caller exits the current process on success.
pub fn install(u: &Update) -> Result<(), InstallError> {
    let bytes = http_get(&u.exe_url).ok_or(InstallError::Download)?;
    if bytes.len() < 1024 || &bytes[..2] != b"MZ" {
        return Err(InstallError::Download);
    }
    let sha = u.sha_url.as_deref().and_then(http_get).ok_or(InstallError::Checksum)?;
    let expected = String::from_utf8_lossy(&sha).split_whitespace().next().unwrap_or_default().to_lowercase();
    let actual: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    if expected != actual {
        return Err(InstallError::Checksum);
    }
    let exe = std::env::current_exe().map_err(InstallError::Write)?;
    let new = exe.with_extension("new.exe");
    let old = exe.with_extension("old.exe");
    std::fs::write(&new, &bytes).map_err(InstallError::Write)?;
    let _ = std::fs::remove_file(&old);
    // A running .exe can be renamed but not overwritten.
    std::fs::rename(&exe, &old).map_err(InstallError::Write)?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(InstallError::Write(e));
    }
    std::process::Command::new(&exe).arg("--updated").spawn().map_err(InstallError::Write)?;
    Ok(())
}

/// Removes what a rollback left behind. The previous version
/// (`scovo.old.exe`) is kept, so the update can be undone.
pub fn cleanup() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("discarded.exe"));
    }
}

/// The version before the last update, if it is still next to Scovo.
pub fn previous() -> Option<std::path::PathBuf> {
    let old = std::env::current_exe().ok()?.with_extension("old.exe");
    old.is_file().then_some(old)
}

/// Can Scovo replace itself here? False on a read-only stick or folder.
pub fn can_write_here() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let probe = exe.with_extension("write-test");
    let ok = std::fs::write(&probe, b"x").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// Goes back to the version before the last update and restarts it.
pub fn rollback() -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let old = exe.with_extension("old.exe");
    let discarded = exe.with_extension("discarded.exe");
    let _ = std::fs::remove_file(&discarded);
    std::fs::rename(&exe, &discarded)?;
    if let Err(e) = std::fs::rename(&old, &exe) {
        let _ = std::fs::rename(&discarded, &exe);
        return Err(e);
    }
    std::process::Command::new(&exe).arg("--rolled-back").spawn()?;
    Ok(())
}

/// HTTPS GET through the Windows HTTP stack (WinHTTP): system proxy and
/// certificate store, redirects followed. Returns the body on status 200.
pub fn http_get(url: &str) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    let ok = http_stream(url, &mut |_| {}, &mut |chunk| {
        body.extend_from_slice(chunk);
        body.len() <= 512 << 20
    });
    ok.then_some(body)
}

/// Downloads `url` into `dest` (through a `.part` file), reporting
/// (bytes so far, total if known). False on any failure or if `cancel` is set.
pub fn http_download(url: &str, dest: &std::path::Path, progress: &dyn Fn(u64, u64), cancel: &std::sync::atomic::AtomicBool) -> bool {
    use std::io::Write;
    use std::sync::atomic::Ordering;
    let part = dest.with_extension("part");
    let Ok(mut file) = std::fs::File::create(&part).map(std::io::BufWriter::new) else { return false };
    let total = std::cell::Cell::new(0u64);
    let mut done = 0u64;
    let mut failed = false;
    let ok = http_stream(url, &mut |len| total.set(len), &mut |chunk| {
        if cancel.load(Ordering::Relaxed) || file.write_all(chunk).is_err() {
            failed = true;
            return false;
        }
        done += chunk.len() as u64;
        progress(done, total.get());
        true
    });
    let ok = ok && !failed && file.flush().is_ok() && (total.get() == 0 || done == total.get());
    drop(file);
    if ok && std::fs::rename(&part, dest).is_ok() {
        return true;
    }
    let _ = std::fs::remove_file(&part);
    false
}

/// Streams the body of a 200 response to `on_data` (return false to stop).
/// `on_len` receives the Content-Length when the server sends one.
#[cfg(windows)]
fn http_stream(url: &str, on_len: &mut dyn FnMut(u64), on_data: &mut dyn FnMut(&[u8]) -> bool) -> bool {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Networking::WinHttp::*;

    let Some(rest) = url.strip_prefix("https://") else { return false };
    let (host, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
    unsafe {
        let session = WinHttpOpen(
            &HSTRING::from(format!("Scovo/{}", env!("CARGO_PKG_VERSION"))),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return false;
        }
        let close = |h: *mut core::ffi::c_void| {
            if !h.is_null() {
                let _ = WinHttpCloseHandle(h);
            }
        };
        let conn = WinHttpConnect(session, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0);
        let req = if conn.is_null() {
            std::ptr::null_mut()
        } else {
            WinHttpOpenRequest(conn, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE)
        };
        let mut complete = false;
        if !req.is_null() {
            let headers: Vec<u16> = "Accept: application/vnd.github+json, application/octet-stream\r\n".encode_utf16().collect();
            let ok = WinHttpSendRequest(req, Some(&headers), None, 0, 0, 0).is_ok() && WinHttpReceiveResponse(req, std::ptr::null_mut()).is_ok();
            let query_number = |flag: u32| -> Option<u64> {
                let mut value = 0u64;
                let mut len = 8u32;
                WinHttpQueryHeaders(req, flag | WINHTTP_QUERY_FLAG_NUMBER64, PCWSTR::null(), Some(&mut value as *mut u64 as *mut _), &mut len, std::ptr::null_mut())
                    .is_ok()
                    .then_some(value)
            };
            if ok && query_number(WINHTTP_QUERY_STATUS_CODE) == Some(200) {
                if let Some(len) = query_number(WINHTTP_QUERY_CONTENT_LENGTH) {
                    on_len(len);
                }
                let mut buf = vec![0u8; 256 * 1024];
                loop {
                    let mut read = 0u32;
                    if WinHttpReadData(req, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut read).is_err() {
                        break;
                    }
                    if read == 0 {
                        complete = true;
                        break;
                    }
                    if !on_data(&buf[..read as usize]) {
                        break;
                    }
                }
            }
        }
        close(req);
        close(conn);
        close(session);
        complete
    }
}

#[cfg(not(windows))]
fn http_stream(_url: &str, _on_len: &mut dyn FnMut(u64), _on_data: &mut dyn FnMut(&[u8]) -> bool) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compares_versions() {
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("v0.10.0", "0.9.0"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("garbage", "0.1.0"));
    }
}
