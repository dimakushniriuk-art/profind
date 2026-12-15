//! Copy of the file list of drives and shares that can go away (USB disks,
//! NAS, network shares), so their files can still be found when they are
//! not connected. Results from them are marked "scollegato".

use crate::index::Record;
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"SCOVOFF1";

fn file_for(root: &str) -> PathBuf {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in root.trim_end_matches(['\\', '/']).to_lowercase().bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    crate::config::Config::machine_dir().join("offline").join(format!("{h:016x}.bin"))
}

/// Should the list of this root be kept for when it is disconnected?
/// Everything except the Windows drive, which is always there.
pub fn worth_keeping(root: &str) -> bool {
    let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_lowercase();
    let r = root.to_lowercase();
    !(r.trim_end_matches(['\\', '/']) == sys || (cfg!(not(windows)) && r == "/"))
}

pub fn encode(root_id: u64, recs: &[Record]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(recs.len() * 48);
    raw.extend_from_slice(&root_id.to_le_bytes());
    raw.extend_from_slice(&(recs.len() as u64).to_le_bytes());
    for r in recs {
        raw.extend_from_slice(&r.id.to_le_bytes());
        raw.extend_from_slice(&r.parent_id.to_le_bytes());
        raw.extend_from_slice(&r.size.to_le_bytes());
        raw.extend_from_slice(&r.mtime.to_le_bytes());
        raw.push(r.is_dir as u8);
        let name = r.name.as_bytes();
        raw.extend_from_slice(&(name.len().min(u16::MAX as usize) as u16).to_le_bytes());
        raw.extend_from_slice(&name[..name.len().min(u16::MAX as usize)]);
    }
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&lz4_flex::compress_prepend_size(&raw));
    out
}

pub fn decode(bytes: &[u8]) -> Option<(u64, Vec<Record>)> {
    let raw = lz4_flex::decompress_size_prepended(bytes.strip_prefix(MAGIC)?).ok()?;
    let mut at = 0usize;
    let mut take = |n: usize| -> Option<&[u8]> {
        let s = raw.get(at..at.checked_add(n)?)?;
        at += n;
        Some(s)
    };
    let u64_of = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap());
    let root_id = u64_of(take(8)?);
    let n = u64_of(take(8)?) as usize;
    let mut recs = Vec::with_capacity(n.min(10_000_000));
    for _ in 0..n {
        let id = u64_of(take(8)?);
        let parent_id = u64_of(take(8)?);
        let size = u64_of(take(8)?);
        let mtime = u64_of(take(8)?) as i64;
        let is_dir = take(1)?[0] != 0;
        let len = u16::from_le_bytes(take(2)?.try_into().unwrap()) as usize;
        let name = String::from_utf8_lossy(take(len)?).into_owned();
        recs.push(Record { id, parent_id, name, is_dir, size, mtime });
    }
    Some((root_id, recs))
}

/// Saves in the background (the list can be large).
pub fn save(root: &str, root_id: u64, recs: Vec<Record>) {
    let f = file_for(root);
    std::thread::spawn(move || {
        let _ = std::fs::create_dir_all(f.parent().unwrap_or(Path::new(".")));
        let tmp = f.with_extension("tmp");
        if std::fs::write(&tmp, encode(root_id, &recs)).is_ok() {
            let _ = std::fs::rename(&tmp, &f);
        }
    });
}

pub fn load(root: &str) -> Option<(u64, Vec<Record>)> {
    decode(&std::fs::read(file_for(root)).ok()?)
}

/// Forget a root (removed from the settings).
#[allow(dead_code)]
pub fn forget(root: &str) {
    let _ = std::fs::remove_file(file_for(root));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut a = Record::new(7, 1, "Foto".into(), true);
        a.mtime = 1_765_000_000_000;
        let mut b = Record::new(8, 7, "mare è blu.jpg".into(), false);
        b.size = 123_456;
        let bytes = encode(42, &[a.clone(), b.clone()]);
        let (root, recs) = decode(&bytes).unwrap();
        assert_eq!(root, 42);
        assert_eq!(recs.len(), 2);
        assert_eq!((recs[1].name.as_str(), recs[1].size, recs[1].parent_id, recs[1].is_dir), ("mare è blu.jpg", 123_456, 7, false));
        assert_eq!((recs[0].mtime, recs[0].is_dir), (1_765_000_000_000, true));
        assert!(decode(&bytes[..bytes.len() - 3]).is_none());
        assert!(decode(b"garbage").is_none());
    }
}
