//! OS integration: double-Ctrl detection, bringing the window to the front,
//! opening files, admin relaunch.

use std::sync::OnceLock;

static ON_DOUBLE_CTRL: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

#[cfg(windows)]
mod imp {
    use super::ON_DOUBLE_CTRL;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_CONTROL, VK_LCONTROL, VK_RCONTROL,
    };
    use windows_sys::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW,
        GetWindowThreadProcessId, SetForegroundWindow, SetWindowsHookExW,
        ShowWindow, TranslateMessage, KBDLLHOOKSTRUCT, MSG, SW_SHOW, SW_SHOWNORMAL, WH_KEYBOARD_LL,
        WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    /// Which modifier triggers the double tap: 0 = off, 1 = Ctrl, 2 = Shift, 3 = Alt.
    pub static DOUBLE_KEY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);

    // State machine for "tap Ctrl twice quickly, nothing else pressed".
    static CTRL_DOWN: AtomicBool = AtomicBool::new(false);
    static CLEAN: AtomicBool = AtomicBool::new(false);
    static DOWN_AT: AtomicU32 = AtomicU32::new(0);
    static LAST_TAP: AtomicU32 = AtomicU32::new(0);

    const TAP_MAX_MS: u32 = 300;
    const GAP_MAX_MS: u32 = 400;

    unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
            let vk = kb.vkCode as u16;
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
                VK_LMENU, VK_LSHIFT, VK_MENU, VK_RMENU, VK_RSHIFT, VK_SHIFT,
            };
            let is_ctrl = match DOUBLE_KEY.load(Ordering::Relaxed) {
                1 => vk == VK_LCONTROL || vk == VK_RCONTROL || vk == VK_CONTROL,
                2 => vk == VK_LSHIFT || vk == VK_RSHIFT || vk == VK_SHIFT,
                3 => vk == VK_LMENU || vk == VK_RMENU || vk == VK_MENU,
                _ => return CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam),
            };
            let now = kb.time;
            match wparam as u32 {
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    if is_ctrl {
                        if !CTRL_DOWN.swap(true, Ordering::Relaxed) {
                            DOWN_AT.store(now, Ordering::Relaxed);
                            CLEAN.store(true, Ordering::Relaxed);
                        }
                    } else {
                        // Any other key (Ctrl+C etc.) cancels the gesture.
                        CLEAN.store(false, Ordering::Relaxed);
                        LAST_TAP.store(0, Ordering::Relaxed);
                    }
                }
                WM_KEYUP | WM_SYSKEYUP if is_ctrl => {
                    CTRL_DOWN.store(false, Ordering::Relaxed);
                    let held = now.wrapping_sub(DOWN_AT.load(Ordering::Relaxed));
                    if CLEAN.load(Ordering::Relaxed) && held <= TAP_MAX_MS {
                        let last = LAST_TAP.load(Ordering::Relaxed);
                        if last != 0 && now.wrapping_sub(last) <= GAP_MAX_MS {
                            LAST_TAP.store(0, Ordering::Relaxed);
                            if let Some(cb) = ON_DOUBLE_CTRL.get() {
                                cb();
                            }
                        } else {
                            LAST_TAP.store(now, Ordering::Relaxed);
                        }
                    } else {
                        LAST_TAP.store(0, Ordering::Relaxed);
                    }
                }
                _ => {}
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
    }

    pub fn start_double_ctrl() {
        std::thread::spawn(|| unsafe {
            let h = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), GetModuleHandleW(std::ptr::null()), 0);
            if h.is_null() {
                eprintln!("[scovo] keyboard hook failed");
                return;
            }
            // A low-level hook needs a message loop on its thread.
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
    }

    /// Windows only lets the foreground app hand over focus. Briefly attach
    /// to the foreground thread's input queue so our window can take it.
    pub fn force_foreground(hwnd: isize) {
        unsafe {
            let hwnd = hwnd as HWND;
            let fg = GetForegroundWindow();
            let fg_thread = GetWindowThreadProcessId(fg, std::ptr::null_mut());
            let me = GetCurrentThreadId();
            let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, 1) != 0;
            ShowWindow(hwnd, SW_SHOW);
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
            if attached {
                AttachThreadInput(me, fg_thread, 0);
            }
        }
    }

    pub fn round_corners(hwnd: isize) {
        use windows_sys::Win32::Graphics::Dwm::{
            DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
        };
        unsafe {
            let pref = DWMWCP_ROUND;
            DwmSetWindowAttribute(
                hwnd as HWND,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                &pref as *const _ as *const _,
                std::mem::size_of_val(&pref) as u32,
            );
        }
    }

    /// Lets the Windows 11 backdrop (Mica, Acrylic) fill the whole window
    /// and not only the frame, which this borderless window does not have.
    /// Off: the backdrop is limited to the (absent) frame again.
    pub fn extend_frame(hwnd: isize, on: bool) {
        use windows_sys::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea;
        use windows_sys::Win32::UI::Controls::MARGINS;
        let m = if on { -1 } else { 0 };
        let margins = MARGINS { cxLeftWidth: m, cxRightWidth: m, cyTopHeight: m, cyBottomHeight: m };
        unsafe {
            DwmExtendFrameIntoClientArea(hwnd as HWND, &margins);
        }
    }

    /// A standard Open or Save window in front (not Scovo's own): its
    /// handle and title. Seen when Scovo is called, so that a result can
    /// be sent to it.
    pub fn file_dialog_in_front(me: isize) -> Option<(isize, String)> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowTextW};
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() || fg == me as HWND {
                return None;
            }
            let mut cls = [0u16; 64];
            let n = GetClassNameW(fg, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize;
            if String::from_utf16_lossy(&cls[..n]) != "#32770" {
                return None;
            }
            dialog_edit(fg)?;
            let mut t = [0u16; 256];
            let n = GetWindowTextW(fg, t.as_mut_ptr(), t.len() as i32).max(0) as usize;
            Some((fg as isize, String::from_utf16_lossy(&t[..n])))
        }
    }

    /// The "File name" box of an Open/Save window.
    unsafe fn dialog_edit(dlg: HWND) -> Option<HWND> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetDlgItem};
        unsafe {
            // Current dialogs: combo 1148 (cmb13) with a ComboBox and an Edit inside.
            let combo = GetDlgItem(dlg, 0x47C);
            if !combo.is_null() {
                let cb = FindWindowExW(combo, std::ptr::null_mut(), wide("ComboBox").as_ptr(), std::ptr::null());
                let parent = if cb.is_null() { combo } else { cb };
                let e = FindWindowExW(parent, std::ptr::null_mut(), wide("Edit").as_ptr(), std::ptr::null());
                if !e.is_null() {
                    return Some(e);
                }
            }
            // Older dialogs: edit 1152 (edt1).
            let e = GetDlgItem(dlg, 0x480);
            (!e.is_null()).then_some(e)
        }
    }

    /// Takes an Open/Save window to `folder` (as typing it in "File name"
    /// and pressing Enter does), then puts back what was in the box, or
    /// `file` when a file was chosen. Brings the window to the front.
    pub fn send_to_dialog(dlg: isize, folder: &str, file: Option<&str>) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindow, SendMessageW, WM_COMMAND, WM_GETTEXT, WM_SETTEXT};
        unsafe {
            let h = dlg as HWND;
            if IsWindow(h) == 0 {
                return false;
            }
            let Some(edit) = dialog_edit(h) else { return false };
            let mut old = vec![0u16; 1024];
            let n = SendMessageW(edit, WM_GETTEXT, old.len(), old.as_mut_ptr() as LPARAM).max(0) as usize;
            old.truncate(n.min(1023));
            let path = wide(folder);
            SendMessageW(edit, WM_SETTEXT, 0, path.as_ptr() as LPARAM);
            // IDOK with BN_CLICKED: the dialog opens the folder typed in the box.
            SendMessageW(h, WM_COMMAND, 1, 0);
            let mut name: Vec<u16> = match file {
                Some(f) => f.encode_utf16().collect(),
                None => old,
            };
            name.push(0);
            let edit = edit as isize;
            // The dialog may still be changing folder: put the name back a moment later.
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(250));
                SendMessageW(edit as HWND, WM_SETTEXT, 0, name.as_ptr() as LPARAM);
            });
            SetForegroundWindow(h);
            true
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn shell(verb: &str, file: &str, params: Option<&str>) -> bool {
        let verb = wide(verb);
        let file = wide(file);
        let params = params.map(wide);
        let r = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                params.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        r as isize > 32
    }

    pub fn open(path: &str) -> bool {
        shell("open", path, None)
    }

    /// Opens the file's folder in Explorer with the file selected. Through
    /// the Shell API: passing `/select,"path"` to explorer.exe breaks on
    /// Rust's argument quoting (Explorer then opens Documents).
    pub fn reveal(path: &str) -> bool {
        use windows::core::HSTRING;
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        use windows::Win32::UI::Shell::Common::ITEMIDLIST;
        use windows::Win32::UI::Shell::{ILFree, SHOpenFolderAndSelectItems, SHParseDisplayName};
        let path = path.trim_end_matches(['\\', '/']).to_string();
        let p2 = path.clone();
        let shown = std::thread::spawn(move || unsafe {
            let path = p2;
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            if SHParseDisplayName(&HSTRING::from(path.as_str()), None, &mut pidl, 0, None).is_err() || pidl.is_null() {
                return false;
            }
            let ok = SHOpenFolderAndSelectItems(pidl, None, 0).is_ok();
            ILFree(Some(pidl));
            ok
        })
        .join()
        .unwrap_or(false);
        // Last resort: just the folder.
        shown || std::path::Path::new(&path).parent().is_some_and(|d| std::process::Command::new("explorer.exe").arg(d).spawn().is_ok())
    }

    pub fn is_admin() -> bool {
        unsafe { IsUserAnAdmin() != 0 }
    }

    pub fn retry_fast_index() {
        crate::elevate::retry();
    }

    /// Drags files out of Scovo into Explorer, the desktop, mail or any app,
    /// as from Explorer itself (copy, move or shortcut). Blocks until dropped.
    pub fn drag_out(paths: &[String]) -> bool {
        use windows::core::HSTRING;
        use windows::Win32::System::Com::IDataObject;
        use windows::Win32::System::Ole::{IDropSource, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
        use windows::Win32::UI::Shell::Common::ITEMIDLIST;
        use windows::Win32::UI::Shell::{ILFree, SHCreateShellItemArrayFromIDLists, SHDoDragDrop, SHParseDisplayName, BHID_DataObject};
        unsafe {
            let mut pidls: Vec<*mut ITEMIDLIST> = Vec::new();
            for p in paths {
                let mut pidl = std::ptr::null_mut();
                if SHParseDisplayName(&HSTRING::from(p.as_str()), None, &mut pidl, 0, None).is_ok() && !pidl.is_null() {
                    pidls.push(pidl);
                }
            }
            if pidls.is_empty() {
                return false;
            }
            let list: Vec<*const ITEMIDLIST> = pidls.iter().map(|&p| p as *const _).collect();
            let ok = SHCreateShellItemArrayFromIDLists(&list)
                .and_then(|arr| arr.BindToHandler::<_, IDataObject>(None, &BHID_DataObject))
                .and_then(|data| SHDoDragDrop(None, &data, None::<&IDropSource>, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK))
                .is_ok();
            for p in pidls {
                ILFree(Some(p));
            }
            ok
        }
    }

    /// Shows the window centred in the upper part of the monitor under the
    /// mouse, on top of everything, with keyboard focus.
    pub fn present(hwnd: isize) {
        present_at(hwnd, None)
    }

    /// Like `present`, at a remembered position and size if that is still on a screen.
    pub fn present_at(hwnd: isize, geom: Option<[i32; 4]>) {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::Graphics::Gdi::{MonitorFromRect, MONITOR_DEFAULTTONULL};
        use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowPos, HWND_TOPMOST, SWP_SHOWWINDOW};
        if let Some([x, y, w, h]) = geom {
            let r = RECT { left: x, top: y, right: x + w, bottom: y + h };
            if w > 200 && h > 150 && unsafe { !MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_null() } {
                unsafe { SetWindowPos(hwnd as HWND, HWND_TOPMOST, x, y, w, h, SWP_SHOWWINDOW) };
                force_foreground(hwnd);
                return;
            }
        }
        present_centered(hwnd)
    }

    /// Sizes the window to `w_pt` × `h_pt` (logical points, like the UI) and
    /// centres it on the screen under the mouse (`show`) or on its own screen.
    /// If the screen is too short, everything shrinks to 94% of its height.
    pub fn place(hwnd: isize, w_pt: f32, h_pt: f32, show: bool) {
        use windows_sys::Win32::Foundation::{POINT, RECT};
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
        use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetWindowPos, HWND_TOPMOST, SWP_SHOWWINDOW};
        unsafe {
            let h = hwnd as HWND;
            let mon = if show {
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST)
            };
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(mon, &mut mi) == 0 {
                return;
            }
            let work: RECT = mi.rcWork;
            let (ww, wh) = ((work.right - work.left) as f32, (work.bottom - work.top) as f32);
            let dpi = GetDpiForWindow(h).max(96) as f32 / 96.0;
            let mut scale = dpi;
            if h_pt * scale > wh * 0.94 {
                scale = wh * 0.94 / h_pt;
            }
            if w_pt * scale > ww * 0.96 {
                scale = ww * 0.96 / w_pt;
            }
            let (w, hh) = ((w_pt * scale).round() as i32, (h_pt * scale).round() as i32);
            let x = work.left + (ww as i32 - w) / 2;
            let y = work.top + (wh as i32 - hh) / 2;
            if show {
                SetWindowPos(h, HWND_TOPMOST, x, y, w, hh, SWP_SHOWWINDOW);
            } else {
                move_later(hwnd, x, y, w, hh);
            }
        }
        if show {
            force_foreground(hwnd);
        }
    }

    /// Moves/resizes the window from a helper thread, so Windows queues the
    /// change for the window's own message loop. Done directly from inside
    /// a frame, the resize is handled re-entrantly while the frame is still
    /// running, which can bring the window down while it is being resized.
    fn move_later(hwnd: isize, x: i32, y: i32, w: i32, h: i32) {
        use std::sync::mpsc::{channel, Sender};
        use std::sync::{Mutex, OnceLock};
        /// Window handle, then x, y, width, height in pixels.
        type Move = (isize, i32, i32, i32, i32);
        static TX: OnceLock<Mutex<Sender<Move>>> = OnceLock::new();
        let tx = TX.get_or_init(|| {
            let (tx, rx) = channel::<Move>();
            std::thread::spawn(move || {
                use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowPos, HWND_TOPMOST, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE};
                while let Ok(mut m) = rx.recv() {
                    // Only the latest size matters while the mouse is still moving.
                    while let Ok(newer) = rx.try_recv() {
                        m = newer;
                    }
                    let (hwnd, x, y, w, h) = m;
                    if w > 0 && h > 0 {
                        unsafe { SetWindowPos(hwnd as HWND, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS) };
                    }
                }
            });
            Mutex::new(tx)
        });
        if let Ok(tx) = tx.lock() {
            let _ = tx.send((hwnd, x, y, w, h));
        }
    }

    /// Horizontal position of the mouse on the screen, in pixels. Unlike a
    /// position inside the window, it does not jump when the window moves.
    pub fn cursor_x() -> Option<f32> {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut pt = POINT { x: 0, y: 0 };
        (unsafe { GetCursorPos(&mut pt) } != 0).then_some(pt.x as f32)
    }

    /// Half (1 = left, 2 = right) or all (3) of the work area of the
    /// monitor the window is on.
    pub fn place_area(hwnd: isize, mode: u8, show: bool) {
        use windows_sys::Win32::Foundation::{POINT, RECT};
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetWindowPos, HWND_TOPMOST, SWP_SHOWWINDOW};
        unsafe {
            let h = hwnd as HWND;
            let mon = if show {
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST)
            };
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(mon, &mut mi) == 0 {
                return;
            }
            let w: RECT = mi.rcWork;
            let (ww, wh) = (w.right - w.left, w.bottom - w.top);
            let (x, cx) = match mode {
                1 => (w.left, ww / 2),
                2 => (w.left + ww / 2, ww - ww / 2),
                _ => (w.left, ww),
            };
            if show {
                SetWindowPos(h, HWND_TOPMOST, x, w.top, cx, wh, SWP_SHOWWINDOW);
            } else {
                move_later(hwnd, x, w.top, cx, wh);
            }
        }
        if show {
            force_foreground(hwnd);
        }
    }

    fn present_centered(hwnd: isize) {
        use windows_sys::Win32::Foundation::{POINT, RECT};
        use windows_sys::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetCursorPos, GetWindowRect, SetWindowPos, HWND_TOPMOST, SWP_NOSIZE, SWP_SHOWWINDOW,
        };
        unsafe {
            let h = hwnd as HWND;
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            let mut wr: RECT = std::mem::zeroed();
            if GetMonitorInfoW(mon, &mut mi) != 0 && GetWindowRect(h, &mut wr) != 0 {
                let work = mi.rcWork;
                let (w, wh) = (wr.right - wr.left, work.bottom - work.top);
                let x = work.left + ((work.right - work.left) - w) / 2;
                let y = work.top + wh * 18 / 100;
                SetWindowPos(h, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW);
            }
        }
        force_foreground(hwnd);
    }


    /// Moves files to the Recycle Bin (undoable).
    pub fn recycle(path: &str) -> bool {
        use windows_sys::Win32::UI::Shell::{
            SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE,
            SHFILEOPSTRUCTW,
        };
        let mut from: Vec<u16> = path.encode_utf16().collect();
        from.extend([0, 0]); // double-null terminated list
        let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
        op.wFunc = FO_DELETE;
        op.pFrom = from.as_ptr();
        op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16;
        unsafe { SHFileOperationW(&mut op) == 0 && op.fAnyOperationsAborted == 0 }
    }

    pub fn open_with(path: &str) -> bool {
        shell("openas", path, None)
    }

    /// Puts a file back from the Recycle Bin. Reads the bin's own records
    /// (`$I…` files: original path and deletion time) and moves the newest
    /// matching `$R…` item back.
    pub fn restore(path: &str) -> bool {
        let Some(sid) = crate::elevate::user_sid() else { return false };
        let root: String = path.chars().take(3).collect();
        let bin = std::path::Path::new(&root).join("$Recycle.Bin").join(sid);
        let Ok(rd) = std::fs::read_dir(&bin) else { return false };
        let want = path.to_lowercase();
        let mut best: Option<(u64, std::path::PathBuf)> = None;
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.starts_with("$I") {
                continue;
            }
            let Ok(b) = std::fs::read(e.path()) else { continue };
            if b.len() < 28 {
                continue;
            }
            let version = u64::from_le_bytes(b[0..8].try_into().unwrap());
            let when = u64::from_le_bytes(b[16..24].try_into().unwrap());
            // Version 2 (Windows 10+): length, then the path; version 1: fixed 260 chars.
            let units: Vec<u16> = if version >= 2 {
                let n = u32::from_le_bytes(b[24..28].try_into().unwrap()) as usize;
                b.get(28..28 + n * 2).unwrap_or(&[]).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
            } else {
                b.get(24..24 + 520).unwrap_or(&[]).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
            };
            let orig = String::from_utf16_lossy(&units).trim_end_matches('\0').to_lowercase();
            if orig == want && best.as_ref().is_none_or(|(t, _)| when > *t) {
                best = Some((when, e.path()));
            }
        }
        let Some((_, info)) = best else { return false };
        let data = info.with_file_name(info.file_name().unwrap().to_string_lossy().replacen("$I", "$R", 1));
        if std::path::Path::new(path).exists() || std::fs::rename(&data, path).is_err() {
            return false;
        }
        let _ = std::fs::remove_file(&info);
        true
    }

    /// Windows Terminal in the folder, or PowerShell if it is not installed.
    pub fn open_terminal(dir: &str) -> bool {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        std::process::Command::new("wt.exe").arg("-d").arg(dir).spawn().is_ok()
            || std::process::Command::new("powershell.exe").current_dir(dir).creation_flags(CREATE_NEW_CONSOLE).spawn().is_ok()
    }

    /// The Windows share sheet (mail, nearby sharing, apps) for the files.
    pub fn share(hwnd: isize, paths: Vec<String>) -> bool {
        use windows::core::{Interface, HSTRING};
        use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
        use windows::Foundation::TypedEventHandler;
        use windows::Storage::{IStorageItem, StorageFile};
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::IDataTransferManagerInterop;
        let run = || -> windows::core::Result<()> {
            let items: Vec<Option<IStorageItem>> = paths
                .iter()
                .filter_map(|p| StorageFile::GetFileFromPathAsync(&HSTRING::from(p.as_str())).ok()?.join().ok()?.cast::<IStorageItem>().ok())
                .map(Some)
                .collect();
            if items.is_empty() {
                return Err(windows::core::Error::empty());
            }
            let title = if items.len() == 1 {
                std::path::Path::new(&paths[0]).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            } else {
                format!("{} file", items.len())
            };
            let interop = windows::core::factory::<DataTransferManager, IDataTransferManagerInterop>()?;
            let hwnd = HWND(hwnd as _);
            let dtm: DataTransferManager = unsafe { interop.GetForWindow(hwnd)? };
            let list: windows_collections::IIterable<IStorageItem> = items.into();
            let list = windows::core::AgileReference::new(&list)?;
            let handler = TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(move |_, args| {
                if let Some(args) = args.as_ref() {
                    let data = args.Request()?.Data()?;
                    data.Properties()?.SetTitle(&HSTRING::from(title.as_str()))?;
                    data.SetStorageItemsReadOnly(&list.resolve()?)?;
                }
                Ok(())
            });
            dtm.DataRequested(&handler)?;
            unsafe { interop.ShowShareUIForWindow(hwnd) }
        };
        run().is_ok()
    }

    /// Asks for a folder, starting in `start`.
    pub fn pick_folder(title: &str, start: Option<&std::path::Path>) -> Option<String> {
        let mut dlg = rfd::FileDialog::new().set_title(title);
        if let Some(d) = start {
            dlg = dlg.set_directory(d);
        }
        dlg.pick_folder().map(|d| d.to_string_lossy().into_owned())
    }

    /// Asks for a file to open with extension `ext`.
    pub fn pick_file(title: &str, what: &str, ext: &str) -> Option<std::path::PathBuf> {
        rfd::FileDialog::new().set_title(title).add_filter(what, &[ext]).pick_file()
    }

    /// Asks where to save a new file, suggesting `name`.
    pub fn save_file(title: &str, what: &str, ext: &str, name: &str) -> Option<std::path::PathBuf> {
        rfd::FileDialog::new().set_title(title).add_filter(what, &[ext]).set_file_name(name).save_file()
    }

    /// Copies or moves a file into `dir` with the Windows file operation:
    /// progress bar for big files, "replace or skip" if the name exists,
    /// undo with Ctrl+Z in Explorer.
    pub fn transfer(paths: &[String], dir: &str, mv: bool) -> bool {
        use windows_sys::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FO_COPY, FO_MOVE, SHFILEOPSTRUCTW};
        // Several files: each null-terminated, the list ends with another null.
        let mut from: Vec<u16> = Vec::new();
        for p in paths {
            from.extend(p.encode_utf16());
            from.push(0);
        }
        from.push(0);
        let mut to: Vec<u16> = dir.encode_utf16().collect();
        to.extend([0, 0]);
        let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
        op.wFunc = if mv { FO_MOVE } else { FO_COPY };
        op.pFrom = from.as_ptr();
        op.pTo = to.as_ptr();
        op.fFlags = FOF_ALLOWUNDO as u16;
        unsafe { SHFileOperationW(&mut op) == 0 && op.fAnyOperationsAborted == 0 }
    }

    /// Puts a file on the clipboard like Explorer's Copy (or Cut), so it
    /// can be pasted into any folder, e-mail or chat.
    pub fn clipboard_file(paths: &[String], cut: bool) -> bool {
        use windows_sys::Win32::Foundation::{GlobalFree, HANDLE};
        use windows_sys::Win32::System::DataExchange::{
            CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
        };
        use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GHND};
        use windows_sys::Win32::System::Ole::CF_HDROP;
        use windows_sys::Win32::UI::Shell::DROPFILES;

        unsafe fn global(bytes: &[u8]) -> HANDLE {
            let h = GlobalAlloc(GHND, bytes.len());
            if h.is_null() {
                return h;
            }
            let p = GlobalLock(h) as *mut u8;
            if p.is_null() {
                GlobalFree(h);
                return std::ptr::null_mut();
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            GlobalUnlock(h);
            h
        }

        // DROPFILES header followed by the wide, double-null terminated list.
        let head = std::mem::size_of::<DROPFILES>();
        let mut drop: DROPFILES = unsafe { std::mem::zeroed() };
        drop.pFiles = head as u32;
        drop.fWide = 1;
        let mut bytes = unsafe { std::slice::from_raw_parts(&drop as *const DROPFILES as *const u8, head) }.to_vec();
        for p in paths {
            for u in p.encode_utf16().chain([0]) {
                bytes.extend_from_slice(&u.to_le_bytes());
            }
        }
        bytes.extend_from_slice(&0u16.to_le_bytes());
        // 1 = copy, 2 = move.
        let effect: u32 = if cut { 2 } else { 1 };
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return false;
            }
            EmptyClipboard();
            let files = global(&bytes);
            let ok = !files.is_null() && !SetClipboardData(CF_HDROP as u32, files).is_null();
            let fmt = RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());
            let eff = global(&effect.to_le_bytes());
            if !eff.is_null() && SetClipboardData(fmt, eff).is_null() {
                GlobalFree(eff);
            }
            CloseClipboard();
            ok
        }
    }

    /// Shows the Windows "Properties" dialog of a file.
    pub fn properties(path: &str) -> bool {
        use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW};
        let verb = wide("properties");
        let file = wide(path);
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_INVOKEIDLIST;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.nShow = SW_SHOW;
        unsafe { ShellExecuteExW(&mut info) != 0 }
    }

    /// True if Scovo runs from a removable drive (USB stick, SD card).
    pub fn exe_on_removable() -> bool {
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        const DRIVE_REMOVABLE: u32 = 2;
        let Some(exe) = std::env::current_exe().ok() else { return false };
        let s = exe.to_string_lossy();
        let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
        if s.len() < 2 || s.as_bytes()[1] != b':' {
            return false;
        }
        let root: Vec<u16> = format!("{}\\", &s[..2]).encode_utf16().chain([0]).collect();
        unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOVABLE }
    }

    /// Starts Scovo at logon with full rights, through the Task Scheduler
    /// (the Run registry key cannot start apps that need elevation).
    pub fn set_autostart(enable: bool) -> bool {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = std::process::Command::new("schtasks.exe");
        if enable {
            let Ok(exe) = std::env::current_exe() else { return false };
            cmd.args(["/Create", "/F", "/TN", "Scovo", "/SC", "ONLOGON", "/RL", "HIGHEST", "/TR"])
                .arg(format!("\"{}\" --background", exe.display()));
        } else {
            cmd.args(["/Delete", "/F", "/TN", "Scovo"]);
        }
        cmd.creation_flags(CREATE_NO_WINDOW).status().map(|s| s.success()).unwrap_or(false)
    }

    pub fn hide(hwnd: isize) {
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
        unsafe { ShowWindow(hwnd as HWND, SW_HIDE) };
    }

    pub fn is_foreground(hwnd: isize) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;
        unsafe { IsWindowVisible(hwnd as HWND) != 0 && GetForegroundWindow() == hwnd as HWND }
    }

    /// Returns false if another copy is already running. After an elevation
    /// relaunch, waits for the old copy to quit first.
    pub fn single_instance() -> bool {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
        use windows_sys::Win32::System::Threading::CreateMutexW;
        let name = wide("Local\\Scovo.SingleInstance");
        // After an update or a rollback the old process is still closing: wait for it.
        let elevated = std::env::args().any(|a| a == "--elevated" || a == "--updated" || a == "--rolled-back");
        for _ in 0..50 {
            unsafe {
                let m = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
                if GetLastError() != ERROR_ALREADY_EXISTS {
                    let _ = m; // handle intentionally never closed: held for the process lifetime
                    return true;
                }
                CloseHandle(m);
            }
            if !elevated {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        false
    }

    /// Brings the already running copy to the front.
    pub fn activate_existing(title: &str) {
        use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
        let t = wide(title);
        let h = unsafe { FindWindowW(std::ptr::null(), t.as_ptr()) };
        if !h.is_null() {
            present(h as isize);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn file_dialog_in_front(_: isize) -> Option<(isize, String)> {
        None
    }
    pub fn send_to_dialog(_: isize, _: &str, _: Option<&str>) -> bool {
        false
    }
    pub fn start_double_ctrl() {}
    pub fn force_foreground(_: isize) {}
    pub fn round_corners(_: isize) {}
    pub fn extend_frame(_: isize, _: bool) {}
    pub fn open(path: &str) -> bool {
        std::process::Command::new("xdg-open").arg(path).spawn().is_ok()
    }
    pub fn reveal(path: &str) -> bool {
        let dir = std::path::Path::new(path).parent().map(|p| p.to_path_buf()).unwrap_or_default();
        std::process::Command::new("xdg-open").arg(dir).spawn().is_ok()
    }
    pub fn is_admin() -> bool {
        true
    }
    pub fn retry_fast_index() {}
    pub fn drag_out(_: &[String]) -> bool {
        false
    }
    pub fn present(_: isize) {}
    pub fn place(_: isize, _: f32, _: f32, _: bool) {}
    pub fn place_area(_: isize, _: u8, _: bool) {}
    pub fn cursor_x() -> Option<f32> {
        None
    }
    pub fn present_at(_: isize, _: Option<[i32; 4]>) {}
    pub fn recycle(path: &str) -> bool {
        let _ = path;
        false
    }
    pub fn transfer(paths: &[String], dir: &str, mv: bool) -> bool {
        paths.iter().all(|path| {
            let name = std::path::Path::new(path).file_name().unwrap_or_default();
            let dest = std::path::Path::new(dir).join(name);
            if mv { std::fs::rename(path, dest).is_ok() } else { std::fs::copy(path, dest).is_ok() }
        })
    }
    pub fn clipboard_file(_: &[String], _: bool) -> bool {
        false
    }
    pub fn pick_folder(_: &str, _: Option<&std::path::Path>) -> Option<String> {
        None
    }
    pub fn pick_file(_: &str, _: &str, _: &str) -> Option<std::path::PathBuf> {
        None
    }
    pub fn save_file(_: &str, _: &str, _: &str, _: &str) -> Option<std::path::PathBuf> {
        None
    }
    pub fn open_with(_: &str) -> bool {
        false
    }
    pub fn restore(_: &str) -> bool {
        false
    }
    pub fn open_terminal(dir: &str) -> bool {
        std::process::Command::new("x-terminal-emulator").current_dir(dir).spawn().is_ok()
    }
    pub fn share(_: isize, _: Vec<String>) -> bool {
        false
    }
    pub fn properties(_: &str) -> bool {
        false
    }
    pub fn exe_on_removable() -> bool {
        false
    }
    pub fn set_autostart(_: bool) -> bool {
        false
    }
    pub fn hide(_: isize) {}
    pub fn is_foreground(_: isize) -> bool {
        false
    }
    pub fn single_instance() -> bool {
        true
    }
    pub fn activate_existing(_: &str) {}
}

pub use imp::*;

/// "Windows 10.0.26100 x64"-style text for problem reports.
pub fn os_version() -> String {
    let arch = if cfg!(target_arch = "aarch64") { "ARM64" } else { "x64" };
    #[cfg(windows)]
    {
        let (major, minor, build) = rtl_version();
        let name = if build >= 22000 { "Windows 11" } else { "Windows 10" };
        format!("{name} ({major}.{minor}.{build}) {arch}")
    }
    #[cfg(not(windows))]
    format!("{} {arch}", std::env::consts::OS)
}

/// Windows build number (22000 and up is Windows 11); 0 elsewhere.
pub fn windows_build() -> u32 {
    #[cfg(windows)]
    {
        rtl_version().2
    }
    #[cfg(not(windows))]
    0
}

/// Major, minor and build of Windows. RtlGetVersion is not affected by
/// compatibility shims, unlike GetVersionEx.
#[cfg(windows)]
fn rtl_version() -> (u32, u32, u32) {
    #[repr(C)]
    struct OsVersionInfoW {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        csd: [u16; 128],
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    }
    let mut v = OsVersionInfoW { size: std::mem::size_of::<OsVersionInfoW>() as u32, major: 0, minor: 0, build: 0, platform: 0, csd: [0; 128] };
    unsafe { RtlGetVersion(&mut v) };
    (v.major, v.minor, v.build)
}

pub fn on_double_ctrl(cb: impl Fn() + Send + Sync + 'static) {
    let _ = ON_DOUBLE_CTRL.set(Box::new(cb));
    start_double_ctrl();
}

/// Chooses the double-tap key from the hotkey setting ("double-ctrl",
/// "double-shift", "double-alt"); any other value turns double tap off.
pub fn set_double_tap(setting: &str) {
    #[cfg(windows)]
    {
        let v = match setting {
            "double-ctrl" => 1,
            "double-shift" => 2,
            "double-alt" => 3,
            _ => 0,
        };
        imp::DOUBLE_KEY.store(v, std::sync::atomic::Ordering::Relaxed);
    }
    #[cfg(not(windows))]
    let _ = setting;
}

/// Windows "Text size" (Accessibility), 1.0 to 2.25.
pub fn text_scale() -> f32 {
    #[cfg(windows)]
    {
        if let Some(v) = reg_dword("SOFTWARE\\Microsoft\\Accessibility", "TextScaleFactor") {
            return (v as f32 / 100.0).clamp(1.0, 2.25);
        }
    }
    1.0
}

/// True if "Transparency effects" are off in Windows (Personalization > Colors).
pub fn transparency_off() -> bool {
    #[cfg(windows)]
    {
        return reg_dword("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", "EnableTransparency") == Some(0);
    }
    #[allow(unreachable_code)]
    false
}

/// Asks for Windows Hello (face, fingerprint or the Windows PIN) over the
/// window. Some(true) = confirmed, Some(false) = refused or cancelled,
/// None = Windows Hello is not set up on this PC.
pub fn hello(hwnd: isize, message: &str) -> Option<bool> {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows_future::IAsyncOperation;
        use windows::Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability};
        use windows::Win32::Foundation::HWND;
        use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
        let avail = UserConsentVerifier::CheckAvailabilityAsync().ok()?.join().ok()?;
        if avail != UserConsentVerifierAvailability::Available {
            return None;
        }
        let interop = windows::core::factory::<UserConsentVerifier, IUserConsentVerifierInterop>().ok()?;
        let op: IAsyncOperation<UserConsentVerificationResult> = unsafe { interop.RequestVerificationForWindowAsync(HWND(hwnd as _), &HSTRING::from(message)) }.ok()?;
        return Some(op.join().ok()? == UserConsentVerificationResult::Verified);
    }
    #[allow(unreachable_code)]
    {
        let _ = (hwnd, message);
        None
    }
}

/// Memory the process uses now (working set), in bytes.
pub fn memory_used() -> Option<u64> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) != 0 {
            Some(c.WorkingSetSize as u64)
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        // Linux development: resident pages from /proc.
        let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
        let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
        Some(pages * 4096)
    }
}

/// Hands memory that is not in use back to Windows (while Scovo is hidden).
pub fn trim_memory() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::ProcessStatus::EmptyWorkingSet;
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        EmptyWorkingSet(GetCurrentProcess());
    }
}

/// True if a Windows contrast theme is on (Accessibility > Contrast themes).
pub fn high_contrast() -> bool {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
        use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETHIGHCONTRAST};
        let mut hc: HIGHCONTRASTW = std::mem::zeroed();
        hc.cbSize = std::mem::size_of::<HIGHCONTRASTW>() as u32;
        if SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, &mut hc as *mut _ as *mut _, 0) != 0 {
            return hc.dwFlags & HCF_HIGHCONTRASTON != 0;
        }
    }
    false
}

/// The Windows accent colour (Settings > Personalization > Colors), RGB.
pub fn accent_color() -> Option<[u8; 3]> {
    #[cfg(windows)]
    {
        // AccentColor is stored as 0xAABBGGRR.
        if let Some(v) = reg_dword("SOFTWARE\\Microsoft\\Windows\\DWM", "AccentColor") {
            return Some([(v & 0xff) as u8, ((v >> 8) & 0xff) as u8, ((v >> 16) & 0xff) as u8]);
        }
    }
    None
}

/// True if "Animation effects" are off in Windows (Accessibility > Visual effects).
pub fn animations_off() -> bool {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION};
        let mut on: i32 = 1;
        if SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut on as *mut i32 as *mut _, 0) != 0 {
            return on == 0;
        }
    }
    false
}

#[cfg(windows)]
fn reg_dword(key: &str, value: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let k: Vec<u16> = key.encode_utf16().chain([0]).collect();
    let v: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let mut data: u32 = 0;
    let mut size = 4u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut data as *mut u32 as *mut _, &mut size) };
    (r == 0).then_some(data)
}

/// Packs files and folders into a new ZIP next to the first one:
/// "name.zip" for one item, "Archivio.zip" for several, numbered if taken.
pub fn zip(paths: &[String]) -> std::io::Result<String> {
    use std::io::Write;
    use std::path::{Path, PathBuf};
    let first = Path::new(paths.first().ok_or(std::io::ErrorKind::InvalidInput)?);
    let dir = first.parent().unwrap_or(Path::new("."));
    let stem = if paths.len() == 1 {
        first.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Archivio".into())
    } else {
        crate::i18n::tr("Archivio").to_string()
    };
    let mut dest = dir.join(format!("{stem}.zip"));
    let mut n = 2;
    while dest.exists() {
        dest = dir.join(format!("{stem} ({n}).zip"));
        n += 1;
    }
    let file = std::fs::File::create(&dest)?;
    let mut w = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(true);
    fn add(w: &mut zip::ZipWriter<std::io::BufWriter<std::fs::File>>, src: &Path, name: &str, opts: zip::write::SimpleFileOptions) -> std::io::Result<()> {
        if src.is_dir() {
            w.add_directory(format!("{name}/"), opts).map_err(std::io::Error::other)?;
            let mut kids: Vec<PathBuf> = std::fs::read_dir(src)?.flatten().map(|e| e.path()).collect();
            kids.sort();
            for k in kids {
                let kn = k.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                add(w, &k, &format!("{name}/{kn}"), opts)?;
            }
        } else {
            w.start_file(name, opts).map_err(std::io::Error::other)?;
            let mut f = std::fs::File::open(src)?;
            std::io::copy(&mut f, w)?;
        }
        Ok(())
    }
    let result = (|| {
        for p in paths {
            let src = Path::new(p);
            let name = src.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            add(&mut w, src, &name, opts)?;
        }
        w.finish().map_err(std::io::Error::other)?.flush()
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&dest);
        return Err(e);
    }
    Ok(dest.to_string_lossy().into_owned())
}

/// Windows notification (bottom right, and in the notification centre).
/// Scovo is not installed, so it registers its own name under HKCU the
/// first time; if Windows refuses, the news still waits in the window.
#[cfg(windows)]
pub fn notify(title: &str, body: &str) -> bool {
    use windows::core::HSTRING;
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    const AUMID: &str = "Kushniriuk.Scovo";
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        use std::os::windows::process::CommandExt;
        let key = format!(r"HKCU\Software\Classes\AppUserModelId\{AUMID}");
        let _ = std::process::Command::new("reg.exe").args(["add", &key, "/v", "DisplayName", "/d", "Scovo", "/f"]).creation_flags(0x0800_0000).status();
    });
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let xml = format!(
        "<toast launch=\"scovo\"><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
        esc(title),
        esc(body)
    );
    let show = || -> windows::core::Result<()> {
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(xml))?;
        let toast = ToastNotification::CreateToastNotification(&doc)?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?.Show(&toast)
    };
    show().is_ok()
}

#[cfg(not(windows))]
pub fn notify(title: &str, body: &str) -> bool {
    eprintln!("[scovo] {title}: {body}");
    false
}
