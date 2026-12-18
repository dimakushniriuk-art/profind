//! Instant NTFS index without running the whole app as administrator.
//!
//! Only opening a volume (`\\.\C:`) needs administrator rights. So the window
//! runs as the normal user (no UAC prompt at each start, and files can be
//! dragged into Explorer) and a small copy of Scovo runs elevated, reads the
//! volumes and streams their records over a named pipe that only the window's
//! user, and only the window's process, can use.
//!
//! The elevated copy is started through a scheduled task ("run with highest
//! privileges"), which Windows starts without a prompt. The first time, or
//! when Scovo moved to another folder or drive letter, it is started with a
//! single UAC prompt instead, and it then registers the task.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::os::windows::io::FromRawHandle;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::index::Record;
use crate::mft::{Change, Local, OpenError};

/// The pipe of the running helper, if any.
static PIPE: Mutex<Option<String>> = Mutex::new(None);
/// The user said no to the UAC prompt: do not ask again until they ask.
static DECLINED: AtomicBool = AtomicBool::new(false);
static FAST: AtomicBool = AtomicBool::new(true);
static USE_TASK: AtomicBool = AtomicBool::new(true);

const OK: u8 = 0;
const DENIED: u8 = 1;
const FAILED: u8 = 2;
const RECORDS: u8 = 1;
const END: u8 = 2;
const CHANGES: u8 = 3;

/// Settings from the config: fast index allowed at all, and through the task.
pub fn configure(fast: bool, task: bool) {
    FAST.store(fast, Ordering::Relaxed);
    USE_TASK.store(task, Ordering::Relaxed);
}

/// The user asked for the instant index again (after saying no once).
pub fn retry() {
    DECLINED.store(false, Ordering::Relaxed);
}

fn elevated() -> bool {
    crate::platform::is_admin()
}

/// Opens one NTFS volume: directly when Scovo itself is elevated, otherwise
/// through the helper, starting it if needed.
pub fn open(letter: char) -> Result<crate::mft::Volume, OpenError> {
    if elevated() {
        return Local::open(letter).map(crate::mft::Volume::local);
    }
    let Some(pipe) = helper() else { return Err(OpenError::AccessDenied) };
    match Remote::connect(&pipe, letter) {
        Ok(r) => Ok(crate::mft::Volume::remote(letter, r)),
        Err(e) => {
            if matches!(e, OpenError::Other) && !pipe_alive(&pipe) {
                // The helper is gone (e.g. closed by the user): start it again next time.
                *PIPE.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            Err(e)
        }
    }
}

/// The pipe name of a running helper, starting one if allowed.
fn helper() -> Option<String> {
    if !FAST.load(Ordering::Relaxed) {
        return None;
    }
    // Held while starting, so drives opened in parallel share one helper.
    let mut slot = PIPE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = slot.as_ref() {
        if pipe_alive(p) {
            return Some(p.clone());
        }
        *slot = None;
    }
    let pid = std::process::id();
    let nonce = {
        use std::hash::{BuildHasher, Hasher};
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(Instant::now().elapsed().as_nanos() ^ pid as u128);
        h.finish()
    };
    let arg = format!("{pid}:{nonce:016x}");
    let name = pipe_name(&arg);
    let use_task = USE_TASK.load(Ordering::Relaxed);
    let started = (use_task && task::run(&arg)) || {
        if DECLINED.load(Ordering::Relaxed) {
            return None;
        }
        let extra = if use_task { "" } else { " notask" };
        let ok = run_elevated(&format!("--indexer {arg}{extra}"));
        if !ok {
            DECLINED.store(true, Ordering::Relaxed);
        }
        ok
    };
    if !started {
        return None;
    }
    // Wait for the helper to create its pipe.
    let until = Instant::now() + Duration::from_secs(20);
    while Instant::now() < until {
        if pipe_alive(&name) {
            *slot = Some(name.clone());
            return Some(name);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    crate::log::error("indexer helper did not start");
    None
}

fn pipe_name(arg: &str) -> String {
    format!(r"\\.\pipe\scovo-index-{}", arg.replace(':', "-"))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn pipe_alive(name: &str) -> bool {
    use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
    unsafe { WaitNamedPipeW(wide(name).as_ptr(), 500) != 0 }
}

/// Starts this exe elevated with a UAC prompt. False if the user said no.
fn run_elevated(args: &str) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
    let Ok(exe) = std::env::current_exe() else { return false };
    let verb = wide("runas");
    let file = wide(&exe.to_string_lossy());
    let params = wide(args);
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = SW_HIDE;
    let ok = unsafe { ShellExecuteExW(&mut info) } != 0;
    if ok && !info.hProcess.is_null() {
        unsafe { CloseHandle(info.hProcess) };
    }
    ok
}

// ---------------------------------------------------------------- client

/// A volume read by the helper.
pub struct Remote {
    rd: BufReader<File>,
    dead: bool,
}

impl Remote {
    fn connect(pipe: &str, letter: char) -> Result<Self, OpenError> {
        let mut file = None;
        for _ in 0..100 {
            match std::fs::OpenOptions::new().read(true).write(true).open(pipe) {
                Ok(f) => {
                    file = Some(f);
                    break;
                }
                // All instances busy: the helper makes a new one at once.
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        let mut f = file.ok_or(OpenError::Other)?;
        f.write_all(&[letter as u8]).map_err(|_| OpenError::Other)?;
        let mut rd = BufReader::with_capacity(1 << 20, f);
        let mut st = [0u8];
        rd.read_exact(&mut st).map_err(|_| OpenError::Other)?;
        match st[0] {
            OK => Ok(Remote { rd, dead: false }),
            DENIED => Err(OpenError::AccessDenied),
            _ => Err(OpenError::Other),
        }
    }

    fn frame(&mut self) -> Option<(u8, Vec<u8>)> {
        let mut head = [0u8; 5];
        self.rd.read_exact(&mut head).ok()?;
        let len = u32::from_le_bytes(head[1..5].try_into().unwrap()) as usize;
        let mut body = vec![0u8; len];
        self.rd.read_exact(&mut body).ok()?;
        Some((head[0], body))
    }

    pub fn enumerate(&mut self) -> Vec<Record> {
        let mut out = Vec::with_capacity(1 << 20);
        while let Some((kind, body)) = self.frame() {
            match kind {
                RECORDS => {
                    let mut c = Cursor(&body);
                    while let Some(r) = c.record() {
                        out.push(r);
                    }
                }
                END => return out,
                _ => break,
            }
        }
        self.dead = true;
        out
    }

    pub fn wait_changes(&mut self) -> Option<Vec<Change>> {
        if self.dead {
            return None;
        }
        let Some((CHANGES, body)) = self.frame() else {
            self.dead = true;
            return None;
        };
        let mut c = Cursor(&body);
        let mut out = Vec::new();
        while let Some(kind) = c.u8() {
            match kind {
                0 => out.extend(c.record().map(Change::Upsert)),
                _ => out.extend(c.u64().map(Change::Remove)),
            }
        }
        Some(out)
    }
}

struct Cursor<'a>(&'a [u8]);

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|b| u64::from_le_bytes(b.try_into().unwrap()))
    }
    fn record(&mut self) -> Option<Record> {
        let id = self.u64()?;
        let parent = self.u64()?;
        let dir = self.u8()? != 0;
        let n = u16::from_le_bytes(self.take(2)?.try_into().unwrap()) as usize;
        let name = String::from_utf8_lossy(self.take(n)?).into_owned();
        Some(Record::new(id, parent, name, dir))
    }
}

fn put_record(buf: &mut Vec<u8>, r: &Record) {
    buf.extend_from_slice(&r.id.to_le_bytes());
    buf.extend_from_slice(&r.parent_id.to_le_bytes());
    buf.push(r.is_dir as u8);
    let name = r.name.as_bytes();
    let n = name.len().min(u16::MAX as usize);
    buf.extend_from_slice(&(n as u16).to_le_bytes());
    buf.extend_from_slice(&name[..n]);
}

fn send(w: &mut impl Write, kind: u8, body: &[u8]) -> std::io::Result<()> {
    w.write_all(&[kind])?;
    w.write_all(&(body.len() as u32).to_le_bytes())?;
    w.write_all(body)?;
    w.flush()
}

// ---------------------------------------------------------------- helper

/// Entry point of the elevated copy: `Scovo.exe --indexer <pid>:<nonce> [notask]`.
pub fn serve(arg: &str, notask: bool) {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, INFINITE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE};

    let Some(pid) = arg.split(':').next().and_then(|p| p.parse::<u32>().ok()) else { return };
    // The window that asked for us; we only serve it, and stop when it closes.
    let proc = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid) };
    if proc.is_null() {
        return;
    }
    let Some(sid) = process_sid(proc) else { return };
    if notask {
        task::delete(&sid);
    } else {
        task::register(&sid);
    }
    let watch = proc as usize;
    std::thread::spawn(move || {
        unsafe { WaitForSingleObject(watch as _, INFINITE) };
        std::process::exit(0);
    });

    // Only the window's user may open the pipe; medium integrity so a normal
    // (not elevated) process can write to it.
    let sddl = wide(&format!("D:P(A;;GA;;;{sid})S:(ML;;NW;;;ME)"));
    let mut sd = std::ptr::null_mut();
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) } == 0 {
        return;
    }
    let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
    let name = wide(&pipe_name(arg));
    let mut first = true;
    loop {
        let flags = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
        let h = unsafe {
            CreateNamedPipeW(name.as_ptr(), flags, PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, PIPE_UNLIMITED_INSTANCES, 1 << 16, 1 << 16, 0, &sa)
        };
        if h == INVALID_HANDLE_VALUE {
            return; // someone else owns the name: never serve them
        }
        first = false;
        let connected = unsafe { ConnectNamedPipe(h, std::ptr::null_mut()) } != 0 || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        let mut client = 0u32;
        let ours = connected && unsafe { GetNamedPipeClientProcessId(h, &mut client) } != 0 && client == pid;
        if !ours {
            unsafe {
                DisconnectNamedPipe(h);
                CloseHandle(h);
            }
            continue;
        }
        let file = unsafe { File::from_raw_handle(h as _) };
        std::thread::spawn(move || serve_one(file));
    }
}

fn serve_one(file: File) {
    let Ok(read_half) = file.try_clone() else { return };
    let mut rd = read_half;
    let mut w = BufWriter::with_capacity(1 << 20, file);
    let mut letter = [0u8];
    if rd.read_exact(&mut letter).is_err() || !letter[0].is_ascii_alphabetic() {
        return;
    }
    let mut vol = match Local::open(letter[0] as char) {
        Ok(v) => {
            let _ = send_status(&mut w, OK);
            v
        }
        Err(e) => {
            let _ = send_status(&mut w, if matches!(e, OpenError::AccessDenied) { DENIED } else { FAILED });
            return;
        }
    };
    let mut buf = Vec::with_capacity(1 << 20);
    for chunk in vol.enumerate().chunks(8192) {
        buf.clear();
        chunk.iter().for_each(|r| put_record(&mut buf, r));
        if send(&mut w, RECORDS, &buf).is_err() {
            return;
        }
    }
    if send(&mut w, END, &[]).is_err() {
        return;
    }
    let mut raw = vec![0u8; 256 * 1024];
    loop {
        let Some(changes) = vol.wait_changes(&mut raw) else {
            std::thread::sleep(Duration::from_secs(2));
            continue;
        };
        if changes.is_empty() {
            continue;
        }
        buf.clear();
        for c in &changes {
            match c {
                Change::Upsert(r) => {
                    buf.push(0);
                    put_record(&mut buf, r);
                }
                Change::Remove(id) => {
                    buf.push(1);
                    buf.extend_from_slice(&id.to_le_bytes());
                }
            }
        }
        if send(&mut w, CHANGES, &buf).is_err() {
            return; // the window closed this volume
        }
    }
}

fn send_status(w: &mut impl Write, st: u8) -> std::io::Result<()> {
    w.write_all(&[st])?;
    w.flush()
}

/// The user SID ("S-1-5-21-…") a process runs as.
fn process_sid(proc: windows_sys::Win32::Foundation::HANDLE) -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Threading::OpenProcessToken;
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(proc, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut buf = vec![0u8; 256];
        let mut len = 0u32;
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr() as _, buf.len() as u32, &mut len);
        CloseHandle(token);
        if ok == 0 {
            return None;
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut s) == 0 {
            return None;
        }
        let n = (0..).take_while(|&i| *s.add(i) != 0).count();
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
        LocalFree(s as _);
        Some(out)
    }
}

/// Uninstall: removes this user's task. False if it is still there
/// (deleting it needs administrator rights).
pub fn remove_task() -> bool {
    let Some(sid) = current_sid() else { return true };
    task::delete(&sid);
    !task::exists(&sid)
}

/// Uninstall: runs this exe again elevated (one UAC prompt).
pub fn relaunch_elevated(args: &str) -> bool {
    run_elevated(args)
}

/// The SID of the user running Scovo ("S-1-5-21-…").
pub fn user_sid() -> Option<String> {
    current_sid()
}

fn current_sid() -> Option<String> {
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    process_sid(unsafe { GetCurrentProcess() })
}

// ---------------------------------------------------------------- task

/// The scheduled task that starts the helper elevated without a prompt.
mod task {
    use windows::core::BSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::System::TaskScheduler::{ITaskFolder, ITaskService, TaskScheduler, TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN};
    use windows::Win32::System::Variant::VARIANT;

    fn name(sid: &str) -> BSTR {
        // One per user, as two people may share the PC.
        BSTR::from(format!("Scovo - indice veloce ({sid})"))
    }

    fn root() -> Option<ITaskFolder> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).ok()?;
            let none = VARIANT::default();
            s.Connect(&none, &none, &none, &none).ok()?;
            s.GetFolder(&BSTR::from("\\")).ok()
        }
    }

    fn exe() -> Option<String> {
        std::env::current_exe().ok().map(|p| p.to_string_lossy().into_owned())
    }

    fn escape(s: &str) -> String {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
    }

    /// Starts the helper if the task exists and points to this very exe.
    pub fn run(arg: &str) -> bool {
        let (Some(sid), Some(exe), Some(root)) = (super::current_sid(), exe(), root()) else { return false };
        unsafe {
            let Ok(t) = root.GetTask(&name(&sid)) else { return false };
            let Ok(xml) = t.Xml() else { return false };
            // Moved to another folder or drive letter: register it again (one prompt).
            let wanted = format!("<Command>{}</Command>", escape(&exe)).to_lowercase();
            if !xml.to_string().to_lowercase().contains(&wanted) {
                return false;
            }
            t.Run(&VARIANT::from(BSTR::from(arg))).is_ok()
        }
    }

    pub fn register(sid: &str) {
        let (Some(exe), Some(root)) = (exe(), root()) else { return };
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>Scovo</Author>
    <Description>Avvia l'indice veloce di Scovo senza chiedere conferma. Si toglie dalle impostazioni di Scovo (Indice).</Description>
  </RegistrationInfo>
  <Principals>
    <Principal id="Author">
      <UserId>{sid}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd></IdleSettings>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>--indexer $(Arg0)</Arguments>
    </Exec>
  </Actions>
</Task>"#,
            sid = escape(sid),
            exe = escape(&exe)
        );
        let none = VARIANT::default();
        let res = unsafe {
            root.RegisterTask(&name(sid), &BSTR::from(xml), TASK_CREATE_OR_UPDATE.0, &none, &none, TASK_LOGON_INTERACTIVE_TOKEN, &none)
        };
        if let Err(e) = res {
            crate::log::error(&format!("register task: {e}"));
        }
    }

    pub fn exists(sid: &str) -> bool {
        root().is_some_and(|r| unsafe { r.GetTask(&name(sid)) }.is_ok())
    }

    pub fn delete(sid: &str) {
        if let Some(root) = root() {
            let _ = unsafe { root.DeleteTask(&name(sid), 0) };
        }
    }
}
