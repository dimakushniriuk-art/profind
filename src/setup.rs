//! What the installer needs from Scovo itself.
//!
//! `--unregister` (run by the uninstaller) removes everything Scovo added
//! to Windows on its own: the "Search with Scovo here" Explorer menu, the
//! .scovo file type, the notification name and the scheduled tasks (start
//! with Windows, instant index). The two tasks were created with highest
//! privileges, so if they cannot be deleted as the user, Scovo asks once
//! for administrator rights.
//!
//! An installed copy (the uninstaller sits next to it) keeps the version
//! shown in Settings › Apps up to date after an in-app update.

/// The uninstaller's file name, next to an installed Scovo.exe.
pub const UNINSTALLER: &str = "Disinstalla Scovo.exe";
/// Settings › Apps entry, per user.
#[cfg(windows)]
const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Scovo";

#[cfg(windows)]
fn reg(args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("reg.exe").args(args).creation_flags(0x0800_0000).status().map(|s| s.success()).unwrap_or(false)
}

#[cfg(windows)]
fn schtasks(args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("schtasks.exe").args(args).creation_flags(0x0800_0000).status().map(|s| s.success()).unwrap_or(false)
}

/// Removes Scovo's own Windows registrations. Returns the process exit code.
#[cfg(windows)]
pub fn unregister(elevated: bool) -> i32 {
    if !elevated {
        crate::explorer::set_menu(false);
        for k in [r"HKCU\Software\Classes\.scovo", r"HKCU\Software\Classes\Scovo.Cartelle", r"HKCU\Software\Classes\AppUserModelId\Kushniriuk.Scovo"] {
            reg(&["delete", k, "/f"]);
        }
    }
    let _ = schtasks(&["/Delete", "/F", "/TN", "Scovo"]);
    let autostart_left = schtasks(&["/Query", "/TN", "Scovo"]);
    let index_left = !crate::elevate::remove_task();
    if (autostart_left || index_left) && !elevated {
        crate::elevate::relaunch_elevated("--unregister --elevated-cleanup");
    }
    0
}

#[cfg(not(windows))]
pub fn unregister(_: bool) -> i32 {
    0
}

/// After an update inside the app, show the new version in Settings › Apps.
#[cfg(windows)]
pub fn refresh_installed_version() {
    let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf())) else { return };
    if dir.join(UNINSTALLER).is_file() {
        reg(&["add", UNINSTALL_KEY, "/v", "DisplayVersion", "/d", env!("CARGO_PKG_VERSION"), "/f"]);
    }
}

#[cfg(not(windows))]
pub fn refresh_installed_version() {}
