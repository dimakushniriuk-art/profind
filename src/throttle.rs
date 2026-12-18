//! Background indexing that steps aside: it pauses on battery and while
//! the PC is busy (other programs using most of the CPU), and runs at
//! background priority so it never slows down what the user is doing.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Duration;

static ON_BATTERY: AtomicBool = AtomicBool::new(true);
static WHEN_BUSY: AtomicBool = AtomicBool::new(true);
/// 0 = running, 1 = on battery, 2 = PC busy.
static PAUSED: AtomicU8 = AtomicU8::new(0);

/// CPU use above which indexing waits.
const BUSY_PERCENT: f64 = 70.0;

pub fn configure(pause_on_battery: bool, pause_when_busy: bool) {
    ON_BATTERY.store(pause_on_battery, Ordering::Relaxed);
    WHEN_BUSY.store(pause_when_busy, Ordering::Relaxed);
}

/// Why indexing is waiting, for the status line.
pub fn paused() -> Option<&'static str> {
    match PAUSED.load(Ordering::Relaxed) {
        1 => Some(crate::i18n::tr("in pausa: PC a batteria")),
        2 => Some(crate::i18n::tr("in pausa: PC occupato")),
        _ => None,
    }
}

/// Lowers the calling thread's CPU and disk priority (Windows background mode).
pub fn background_thread() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
}

/// Returns at once when indexing may go on; otherwise waits, checking
/// every few seconds, until it may or `stop` is set.
pub fn wait(stop: &AtomicBool) {
    // Checking takes a second (CPU sample): do it at most every 10 s.
    static LAST_OK: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    if let Ok(last) = LAST_OK.lock() {
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
            return;
        }
    }
    loop {
        let why = reason();
        PAUSED.store(why, Ordering::Relaxed);
        if why == 0 || stop.load(Ordering::Relaxed) {
            PAUSED.store(0, Ordering::Relaxed);
            if let Ok(mut last) = LAST_OK.lock() {
                *last = Some(std::time::Instant::now());
            }
            return;
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

fn reason() -> u8 {
    if ON_BATTERY.load(Ordering::Relaxed) && on_battery() {
        return 1;
    }
    if WHEN_BUSY.load(Ordering::Relaxed) && cpu_percent() > BUSY_PERCENT {
        return 2;
    }
    0
}

#[cfg(windows)]
pub fn on_battery() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    // ACLineStatus: 0 = on battery, 1 = plugged in, 255 = unknown (desktops).
    unsafe { GetSystemPowerStatus(&mut s) != 0 && s.ACLineStatus == 0 }
}

/// Whole-system CPU use over the last second.
#[cfg(windows)]
fn cpu_percent() -> f64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetSystemTimes;
    fn sample() -> Option<(u64, u64)> {
        let (mut idle, mut kernel, mut user): (FILETIME, FILETIME, FILETIME) = unsafe { std::mem::zeroed() };
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return None;
        }
        let v = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
        // Kernel time includes idle time.
        Some((v(idle), v(kernel) + v(user)))
    }
    let Some((i0, t0)) = sample() else { return 0.0 };
    std::thread::sleep(Duration::from_secs(1));
    let Some((i1, t1)) = sample() else { return 0.0 };
    let total = t1.saturating_sub(t0);
    if total == 0 {
        return 0.0;
    }
    100.0 * (1.0 - i1.saturating_sub(i0) as f64 / total as f64)
}

#[cfg(not(windows))]
pub fn on_battery() -> bool {
    std::env::var_os("SCOVO_FAKE_BATTERY").is_some()
}

#[cfg(not(windows))]
fn cpu_percent() -> f64 {
    0.0
}

/// Sets a "busy" flag back to false when dropped, also when the work
/// panics: otherwise the flag would stay on and everything waiting for it
/// would wait for ever.
pub struct ClearOnDrop<'a>(pub &'a std::sync::atomic::AtomicBool);

impl Drop for ClearOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}
