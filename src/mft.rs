//! NTFS fast path: enumerate the master file table through the USN change
//! journal API (FSCTL_ENUM_USN_DATA), then follow the journal for live
//! updates. This is the same approach that makes Everything fast: no
//! directory is opened, a few million entries load in seconds.
//! Requires administrator rights to open the volume.

use crate::index::Record;
use std::ffi::c_void;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_HANDLE_EOF, GENERIC_READ, HANDLE,
    INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Ioctl::{
    FSCTL_CREATE_USN_JOURNAL, FSCTL_ENUM_USN_DATA, FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_USN_JOURNAL,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FRN_MASK: u64 = 0x0000_FFFF_FFFF_FFFF;
const ROOT_FRN: u64 = 5;

const USN_REASON_FILE_CREATE: u32 = 0x0000_0100;
const USN_REASON_FILE_DELETE: u32 = 0x0000_0200;
const USN_REASON_RENAME_OLD_NAME: u32 = 0x0000_1000;
const USN_REASON_RENAME_NEW_NAME: u32 = 0x0000_2000;
const USN_REASON_CLOSE: u32 = 0x8000_0000;

#[repr(C)]
struct MftEnumDataV0 {
    start_file_reference_number: u64,
    low_usn: i64,
    high_usn: i64,
}

#[repr(C)]
#[derive(Default)]
struct UsnJournalDataV0 {
    usn_journal_id: u64,
    first_usn: i64,
    next_usn: i64,
    lowest_valid_usn: i64,
    max_usn: i64,
    maximum_size: u64,
    allocation_delta: u64,
}

#[repr(C)]
struct CreateUsnJournalData {
    maximum_size: u64,
    allocation_delta: u64,
}

#[repr(C)]
struct ReadUsnJournalDataV0 {
    start_usn: i64,
    reason_mask: u32,
    return_only_on_close: u32,
    timeout: u64,
    bytes_to_wait_for: u64,
    usn_journal_id: u64,
}

pub struct Drive {
    pub letter: char,
    pub ntfs: bool,
}

/// Fixed and removable drives with a mounted file system.
pub fn drives() -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = wide(&format!("{letter}:\\"));
        let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
        if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE {
            continue;
        }
        let mut fs = [0u16; 32];
        let ok = unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs.as_mut_ptr(),
                fs.len() as u32,
            )
        };
        if ok == 0 {
            continue; // e.g. empty card reader
        }
        let fs_name = String::from_utf16_lossy(&fs[..fs.iter().position(|&c| c == 0).unwrap_or(0)]);
        out.push(Drive { letter, ntfs: fs_name.eq_ignore_ascii_case("NTFS") });
    }
    out
}

/// (letter, volume label) of every mounted drive, any kind.
pub fn volume_labels() -> Vec<(char, String)> {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = wide(&format!("{letter}:\\"));
        let mut label = [0u16; 64];
        let ok = unsafe {
            GetVolumeInformationW(root.as_ptr(), label.as_mut_ptr(), label.len() as u32, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0)
        };
        if ok != 0 {
            out.push((letter, String::from_utf16_lossy(&label[..label.iter().position(|&c| c == 0).unwrap_or(0)])));
        }
    }
    out
}

pub fn tag(letter: char) -> u64 {
    (letter.to_ascii_uppercase() as u64 - 'A' as u64) << 48
}

pub fn root_id(letter: char) -> u64 {
    tag(letter) | ROOT_FRN
}

/// A volume opened by this process (needs administrator rights).
pub struct Local {
    handle: HANDLE,
    pub letter: char,
    journal_id: u64,
    pub next_usn: i64,
}

unsafe impl Send for Local {}

impl Drop for Local {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.handle) };
    }
}

pub enum OpenError {
    AccessDenied,
    Other,
}

impl Local {
    pub fn open(letter: char) -> Result<Self, OpenError> {
        let path = wide(&format!("\\\\.\\{letter}:"));
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            let err = unsafe { GetLastError() };
            return Err(if err == ERROR_ACCESS_DENIED { OpenError::AccessDenied } else { OpenError::Other });
        }
        let mut v = Local { handle, letter, journal_id: 0, next_usn: 0 };
        let jd = match v.query_journal() {
            Some(jd) => jd,
            None => {
                // Journal disabled on this volume: create a small one.
                let create = CreateUsnJournalData { maximum_size: 32 << 20, allocation_delta: 4 << 20 };
                v.ioctl(FSCTL_CREATE_USN_JOURNAL, &create, &mut [])
                    .ok_or(OpenError::Other)?;
                v.query_journal().ok_or(OpenError::Other)?
            }
        };
        v.journal_id = jd.usn_journal_id;
        v.next_usn = jd.next_usn;
        Ok(v)
    }

    fn query_journal(&self) -> Option<UsnJournalDataV0> {
        let mut jd = UsnJournalDataV0::default();
        let mut ret = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                self.handle,
                FSCTL_QUERY_USN_JOURNAL,
                std::ptr::null(),
                0,
                &mut jd as *mut _ as *mut c_void,
                std::mem::size_of::<UsnJournalDataV0>() as u32,
                &mut ret,
                std::ptr::null_mut(),
            )
        };
        (ok != 0).then_some(jd)
    }

    fn ioctl<T>(&self, code: u32, input: &T, out: &mut [u8]) -> Option<usize> {
        let mut ret = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                self.handle,
                code,
                input as *const T as *const c_void,
                std::mem::size_of::<T>() as u32,
                out.as_mut_ptr() as *mut c_void,
                out.len() as u32,
                &mut ret,
                std::ptr::null_mut(),
            )
        };
        (ok != 0).then_some(ret as usize)
    }

    /// Reads every file and folder record of the volume.
    pub fn enumerate(&self) -> Vec<Record> {
        let tag = tag(self.letter);
        let mut out = Vec::with_capacity(1 << 20);
        let mut buf = vec![0u8; 1 << 20];
        let mut med = MftEnumDataV0 { start_file_reference_number: 0, low_usn: 0, high_usn: self.next_usn };
        loop {
            let Some(n) = self.ioctl(FSCTL_ENUM_USN_DATA, &med, &mut buf) else {
                let err = unsafe { GetLastError() };
                if err != ERROR_HANDLE_EOF {
                    log::warn(&format!("enum {}: error {err}", self.letter));
                }
                break;
            };
            if n <= 8 {
                break;
            }
            med.start_file_reference_number = u64::from_le_bytes(buf[0..8].try_into().unwrap());
            for_each_record(&buf[8..n], |frn, parent, attrs, _reason, name| {
                let frn = frn & FRN_MASK;
                if frn == ROOT_FRN {
                    return;
                }
                out.push(Record::new(tag | frn, tag | (parent & FRN_MASK), name, attrs & FILE_ATTRIBUTE_DIRECTORY != 0));
            });
        }
        out
    }

    /// Blocks until new journal entries exist, then returns them.
    pub fn wait_changes(&mut self, buf: &mut [u8]) -> Option<Vec<Change>> {
        let rd = ReadUsnJournalDataV0 {
            start_usn: self.next_usn,
            reason_mask: USN_REASON_FILE_CREATE
                | USN_REASON_FILE_DELETE
                | USN_REASON_RENAME_OLD_NAME
                | USN_REASON_RENAME_NEW_NAME
                | USN_REASON_CLOSE,
            return_only_on_close: 1,
            timeout: 0,
            bytes_to_wait_for: 1,
            usn_journal_id: self.journal_id,
        };
        let n = self.ioctl(FSCTL_READ_USN_JOURNAL, &rd, buf)?;
        if n < 8 {
            return Some(Vec::new());
        }
        self.next_usn = i64::from_le_bytes(buf[0..8].try_into().unwrap());
        let tag = tag(self.letter);
        let mut out = Vec::new();
        for_each_record(&buf[8..n], |frn, parent, attrs, reason, name| {
            let id = tag | (frn & FRN_MASK);
            if reason & USN_REASON_FILE_DELETE != 0 {
                out.push(Change::Remove(id));
            } else if reason & (USN_REASON_FILE_CREATE | USN_REASON_RENAME_NEW_NAME) != 0 {
                out.push(Change::Upsert(Record::new(id, tag | (parent & FRN_MASK), name, attrs & FILE_ATTRIBUTE_DIRECTORY != 0)));
            }
        });
        Some(out)
    }
}

/// A volume read either here (Scovo runs elevated) or by the elevated helper.
pub struct Volume {
    pub letter: char,
    inner: Inner,
}

enum Inner {
    Local(Local),
    Remote(crate::elevate::Remote),
}

impl Volume {
    pub fn open(letter: char) -> Result<Self, OpenError> {
        crate::elevate::open(letter)
    }

    pub(crate) fn local(v: Local) -> Self {
        Volume { letter: v.letter, inner: Inner::Local(v) }
    }

    pub(crate) fn remote(letter: char, r: crate::elevate::Remote) -> Self {
        Volume { letter, inner: Inner::Remote(r) }
    }

    pub fn enumerate(&mut self) -> Vec<Record> {
        match &mut self.inner {
            Inner::Local(v) => v.enumerate(),
            Inner::Remote(r) => r.enumerate(),
        }
    }

    pub fn wait_changes(&mut self, buf: &mut [u8]) -> Option<Vec<Change>> {
        match &mut self.inner {
            Inner::Local(v) => v.wait_changes(buf),
            Inner::Remote(r) => r.wait_changes(),
        }
    }
}

pub enum Change {
    Upsert(Record),
    Remove(u64),
}

/// Walks USN_RECORD_V2 entries in a buffer.
fn for_each_record(buf: &[u8], mut f: impl FnMut(u64, u64, u32, u32, String)) {
    let rd16 = |o: usize| u16::from_le_bytes([buf[o], buf[o + 1]]);
    let rd32 = |o: usize| u32::from_le_bytes(buf[o..o + 4].try_into().unwrap());
    let rd64 = |o: usize| u64::from_le_bytes(buf[o..o + 8].try_into().unwrap());
    let mut off = 0usize;
    while off + 60 <= buf.len() {
        let len = rd32(off) as usize;
        if len < 60 || off + len > buf.len() {
            break;
        }
        if rd16(off + 4) == 2 {
            let frn = rd64(off + 8);
            let parent = rd64(off + 16);
            let reason = rd32(off + 40);
            let attrs = rd32(off + 52);
            let name_len = rd16(off + 56) as usize;
            let name_off = rd16(off + 58) as usize;
            if name_off + name_len <= len {
                let raw = &buf[off + name_off..off + name_off + name_len];
                let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                f(frn, parent, attrs, reason, String::from_utf16_lossy(&units));
            }
        }
        off += len;
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

mod log {
    pub fn warn(msg: &str) {
        eprintln!("[scovo] {msg}");
    }
}
