//! Update check against GitHub Releases. Nothing is installed without the
//! user pressing "Install"; downloads are verified against the SHA-256
//! published with the release before the executable is replaced.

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
        "ProFind-arm64.exe"
    } else {
        "ProFind-x64.exe"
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
    let body = http_get(API)?;
    let json: serde_json::Value = serde_json::from_slice(&body).ok()?;
    let version = json["tag_name"].as_str()?.to_string();
    if !is_newer(&version, env!("CARGO_PKG_VERSION")) {
        return None;
    }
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

/// Removes the previous executable left by an update.
pub fn cleanup() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("old.exe"));
    }
}

/// HTTPS GET through the Windows HTTP stack (WinHTTP): system proxy and
/// certificate store, redirects followed. Returns the body on status 200.
#[cfg(windows)]
pub fn http_get(url: &str) -> Option<Vec<u8>> {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Networking::WinHttp::*;

    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
    unsafe {
        let session = WinHttpOpen(
            &HSTRING::from(format!("ProFind/{}", env!("CARGO_PKG_VERSION"))),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return None;
        }
        let close = |h: *mut core::ffi::c_void| {
            if !h.is_null() {
                let _ = WinHttpCloseHandle(h);
            }
        };
        let conn = WinHttpConnect(session, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT as u16, 0);
        let req = if conn.is_null() {
            std::ptr::null_mut()
        } else {
            WinHttpOpenRequest(conn, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE)
        };
        let mut out = None;
        if !req.is_null() {
            let headers: Vec<u16> = "Accept: application/vnd.github+json, application/octet-stream\r\n".encode_utf16().collect();
            let ok = WinHttpSendRequest(req, Some(&headers), None, 0, 0, 0).is_ok() && WinHttpReceiveResponse(req, std::ptr::null_mut()).is_ok();
            let mut status = 0u32;
            let mut len = 4u32;
            let got_status = ok
                && WinHttpQueryHeaders(
                    req,
                    WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    PCWSTR::null(),
                    Some(&mut status as *mut u32 as *mut _),
                    &mut len,
                    std::ptr::null_mut(),
                )
                .is_ok();
            if got_status && status == 200 {
                let mut body = Vec::new();
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    let mut read = 0u32;
                    if WinHttpReadData(req, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut read).is_err() || read == 0 {
                        break;
                    }
                    body.extend_from_slice(&buf[..read as usize]);
                    if body.len() > 512 << 20 {
                        break;
                    }
                }
                out = Some(body);
            }
        }
        close(req);
        close(conn);
        close(session);
        out
    }
}

#[cfg(not(windows))]
pub fn http_get(_url: &str) -> Option<Vec<u8>> {
    None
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
