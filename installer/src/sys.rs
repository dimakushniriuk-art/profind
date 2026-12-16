//! Windows side of the setup: files, shortcuts, the Settings › Apps entry,
//! running copies of Scovo. Everything is per user (no administrator
//! rights), under HKEY_CURRENT_USER and the user's own folders.

#![cfg_attr(not(windows), allow(dead_code))]

use std::path::{Path, PathBuf};

pub const EXE: &str = "Scovo.exe";
pub const UNINSTALLER: &str = "Disinstalla Scovo.exe";
pub const AUMID: &str = "Kushniriuk.Scovo";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Scovo";
pub const REPO: &str = "https://github.com/dimakushniriuk-art/profind";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ---------------------------------------------------------------- language

#[cfg(windows)]
pub fn italian() -> bool {
    use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
    (unsafe { GetUserDefaultUILanguage() } & 0x3ff) == 0x10
}

#[cfg(not(windows))]
pub fn italian() -> bool {
    std::env::var("LANG").map(|l| l.starts_with("it")).unwrap_or(true)
}

// ---------------------------------------------------------------- folders

#[cfg(windows)]
fn known(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KNOWN_FOLDER_FLAG};
    unsafe {
        let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

/// %LOCALAPPDATA%\Programs\Scovo: per user, no administrator rights.
#[cfg(windows)]
pub fn default_install_dir() -> PathBuf {
    use windows::Win32::UI::Shell::FOLDERID_UserProgramFiles;
    known(&FOLDERID_UserProgramFiles)
        .or_else(|| std::env::var("LOCALAPPDATA").ok().map(|d| PathBuf::from(d).join("Programs")))
        .unwrap_or_else(|| PathBuf::from(r"C:\Scovo"))
        .join("Scovo")
}

#[cfg(not(windows))]
pub fn default_install_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share/Scovo")
}

/// A USB stick if one is plugged in, else the desktop.
#[cfg(windows)]
pub fn default_portable_dir() -> PathBuf {
    use windows::Win32::UI::Shell::FOLDERID_Desktop;
    if let Some(d) = removable_drives().first() {
        return PathBuf::from(format!("{d}:\\Scovo"));
    }
    known(&FOLDERID_Desktop).unwrap_or_else(|| PathBuf::from(r"C:\")).join("Scovo")
}

#[cfg(not(windows))]
pub fn default_portable_dir() -> PathBuf {
    PathBuf::from("/media/USB/Scovo")
}

#[cfg(windows)]
pub fn removable_drives() -> Vec<char> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| (b'A' + i) as char)
        .filter(|&c| unsafe { GetDriveTypeW(wide(&format!("{c}:\\")).as_ptr()) } == 2)
        .collect()
}

#[cfg(not(windows))]
pub fn removable_drives() -> Vec<char> {
    Vec::new()
}

/// Free bytes on the drive of `dir` (or of its first existing parent).
#[cfg(windows)]
pub fn free_space(dir: &Path) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut d = dir;
    while !d.exists() {
        d = d.parent()?;
    }
    let mut free = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(wide(&d.to_string_lossy()).as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
pub fn free_space(_: &Path) -> Option<u64> {
    Some(64 << 30)
}

// ---------------------------------------------------------------- registry

#[cfg(windows)]
fn reg_get(value: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let key = wide(UNINSTALL_KEY);
    let name = wide(value);
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len) };
    if r != 0 {
        return None;
    }
    let n = (len as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..n]))
}

#[cfg(windows)]
fn reg_set_sz(value: &str, data: &str) -> bool {
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    let d = wide(data);
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, wide(UNINSTALL_KEY).as_ptr(), wide(value).as_ptr(), REG_SZ, d.as_ptr().cast(), (d.len() * 2) as u32) == 0 }
}

#[cfg(windows)]
fn reg_set_dword(value: &str, data: u32) -> bool {
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD};
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, wide(UNINSTALL_KEY).as_ptr(), wide(value).as_ptr(), REG_DWORD, (&data as *const u32).cast(), 4) == 0 }
}

/// Where Scovo is installed and which version, from Settings › Apps.
#[cfg(windows)]
pub fn installed() -> Option<(PathBuf, String)> {
    let dir = PathBuf::from(reg_get("InstallLocation")?);
    dir.join(EXE).is_file().then(|| (dir, reg_get("DisplayVersion").unwrap_or_default()))
}

#[cfg(not(windows))]
pub fn installed() -> Option<(PathBuf, String)> {
    std::env::var("SETUP_INSTALLED").ok().map(|v| (default_install_dir(), v))
}

/// The entry in Settings › Apps › Installed apps.
#[cfg(windows)]
pub fn register(dir: &Path, version: &str, size: u64) -> Result<(), String> {
    let d = dir.to_string_lossy();
    let exe = dir.join(EXE);
    let un = dir.join(UNINSTALLER);
    let ok = reg_set_sz("DisplayName", "Scovo")
        && reg_set_sz("DisplayVersion", version)
        && reg_set_sz("Publisher", "Kushniriuk D.")
        && reg_set_sz("DisplayIcon", &format!("\"{}\",0", exe.display()))
        && reg_set_sz("InstallLocation", &d)
        && reg_set_sz("UninstallString", &format!("\"{}\"", un.display()))
        && reg_set_sz("QuietUninstallString", &format!("\"{}\" --silent", un.display()))
        && reg_set_sz("URLInfoAbout", REPO)
        && reg_set_sz("HelpLink", &format!("{REPO}/issues"))
        && reg_set_dword("NoModify", 1)
        && reg_set_dword("NoRepair", 1)
        && reg_set_dword("EstimatedSize", (size / 1024) as u32);
    if ok {
        Ok(())
    } else {
        Err("registro di Windows".into())
    }
}

#[cfg(not(windows))]
pub fn register(_: &Path, _: &str, _: u64) -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
pub fn unregister_app() {
    use windows_sys::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(UNINSTALL_KEY).as_ptr()) };
}

#[cfg(not(windows))]
pub fn unregister_app() {}

// ---------------------------------------------------------------- shortcuts

#[cfg(windows)]
fn shortcut_dirs() -> (Option<PathBuf>, Option<PathBuf>) {
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs};
    (known(&FOLDERID_Programs), known(&FOLDERID_Desktop))
}

/// Start menu (with Scovo's app id, so its notifications carry its name
/// and icon) and, if asked, the desktop.
#[cfg(windows)]
pub fn create_shortcuts(dir: &Path, start: bool, desktop: bool) -> Result<(), String> {
    let (programs, desk) = shortcut_dirs();
    let target = dir.join(EXE);
    let mut err = None;
    for (on, folder) in [(start, programs), (desktop, desk)] {
        if !on {
            continue;
        }
        let Some(folder) = folder else { continue };
        if let Err(e) = make_link(&target, dir, &folder.join("Scovo.lnk")) {
            err = Some(format!("collegamento: {e}"));
        }
    }
    err.map_or(Ok(()), Err)
}

#[cfg(windows)]
fn make_link(target: &Path, workdir: &Path, lnk: &Path) -> windows::core::Result<()> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(target.as_os_str()))?;
        link.SetWorkingDirectory(&HSTRING::from(workdir.as_os_str()))?;
        link.SetDescription(&HSTRING::from("Scovo: ricerca istantanea di file"))?;
        link.SetIconLocation(&HSTRING::from(target.as_os_str()), 0)?;
        let store: IPropertyStore = link.cast()?;
        store.SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from(AUMID))?;
        store.Commit()?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(lnk.as_os_str()), true)
    }
}

#[cfg(windows)]
pub fn remove_shortcuts() {
    let (programs, desk) = shortcut_dirs();
    for d in [programs, desk].into_iter().flatten() {
        let _ = std::fs::remove_file(d.join("Scovo.lnk"));
    }
}

#[cfg(not(windows))]
pub fn create_shortcuts(_: &Path, _: bool, _: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(not(windows))]
pub fn remove_shortcuts() {}

// ---------------------------------------------------------------- processes

/// Closes the copies of Scovo started from `dir` (the window and its
/// helpers), so their files can be replaced. Returns how many were closed.
#[cfg(windows)]
pub fn stop_running(dir: &Path) -> usize {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE};
    let want = dir.to_string_lossy().to_lowercase();
    let me = std::process::id();
    let mut closed = 0;
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return 0;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut e) != 0;
        while more {
            if e.th32ProcessID != me {
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, e.th32ProcessID);
                if !h.is_null() {
                    let mut buf = [0u16; 1024];
                    let mut len = buf.len() as u32;
                    if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0 {
                        let path = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
                        let parent = path.parent().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
                        let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                        if parent == want && name.starts_with("scovo") && TerminateProcess(h, 0) != 0 {
                            WaitForSingleObject(h, 3000);
                            closed += 1;
                        }
                    }
                    CloseHandle(h);
                }
            }
            more = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    closed
}

#[cfg(not(windows))]
pub fn stop_running(_: &Path) -> usize {
    0
}

/// Runs `Scovo.exe --unregister` and waits: Scovo removes what it added to
/// Windows by itself (Explorer menu, .scovo files, scheduled tasks).
pub fn scovo_unregister(dir: &Path) {
    let exe = dir.join(EXE);
    if exe.is_file() {
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--unregister");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let _ = cmd.status();
    }
}

// ---------------------------------------------------------------- files

/// Writes an exe, even over a running one: a running exe cannot be
/// overwritten or deleted, but it can be renamed out of the way.
/// Scovo removes `*.discarded.exe` by itself at the next start.
pub fn write_exe(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    for attempt in 0..20 {
        match std::fs::write(path, bytes) {
            Ok(()) => return Ok(()),
            Err(e) if attempt == 19 => return Err(e),
            Err(_) => {
                let aside = path.with_extension("discarded.exe");
                let _ = std::fs::remove_file(&aside);
                if std::fs::rename(path, &aside).is_err() {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            }
        }
    }
    unreachable!()
}

/// Deletes a file; if it is still in use, moves it to the temp folder.
pub fn remove_file(path: &Path) {
    if !path.exists() {
        return;
    }
    for _ in 0..12 {
        if std::fs::remove_file(path).is_ok() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let _ = std::fs::rename(path, std::env::temp_dir().join(format!("{}-{name}", std::process::id())));
}

/// Opens Scovo after the setup, as the normal user.
pub fn launch(dir: &Path) {
    let _ = std::process::Command::new(dir.join(EXE)).current_dir(dir).spawn();
}

/// Opens a web page in the default browser.
pub fn open_url(url: &str) {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        unsafe { ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL) };
    }
    #[cfg(not(windows))]
    let _ = url;
}

/// Folder picker.
#[cfg(windows)]
pub fn pick_folder(start: &Path) -> Option<PathBuf> {
    let mut d = start;
    while !d.exists() {
        match d.parent() {
            Some(p) => d = p,
            None => break,
        }
    }
    rfd::FileDialog::new().set_directory(d).pick_folder()
}

#[cfg(not(windows))]
pub fn pick_folder(_: &Path) -> Option<PathBuf> {
    None
}
