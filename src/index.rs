//! In-memory file index.
//!
//! Every file and folder is one compact `Entry`. Names are stored once in a
//! shared byte buffer, plus a lowercase copy used for matching. Full paths are
//! rebuilt on demand by walking up the `parent` links, so the index for a few
//! million files stays in the low hundreds of MB.

use std::collections::HashMap;

pub const NO_PARENT: u32 = u32::MAX;

const FLAG_DIR: u8 = 1;
const FLAG_DELETED: u8 = 2;

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    name_off: u32,
    lower_off: u32,
    name_len: u16,
    lower_len: u16,
    pub parent: u32,
    pub root: u8,
    pub cat: u8,
    flags: u8,
}

impl Entry {
    #[inline]
    pub fn is_dir(&self) -> bool {
        self.flags & FLAG_DIR != 0
    }
    #[inline]
    pub fn is_deleted(&self) -> bool {
        self.flags & FLAG_DELETED != 0
    }
}

/// A raw record coming from a scanner (MFT reader or directory walker).
/// `id` and `parent_id` are scanner-specific unique keys.
#[derive(Clone)]
pub struct Record {
    pub id: u64,
    pub parent_id: u64,
    pub name: String,
    pub is_dir: bool,
    /// Size in bytes and last-modified time (ms since epoch); 0 = unknown.
    pub size: u64,
    pub mtime: i64,
}

impl Record {
    pub fn new(id: u64, parent_id: u64, name: String, is_dir: bool) -> Self {
        Record { id, parent_id, name, is_dir, size: 0, mtime: 0 }
    }
}

/// File size and modification time, kept apart from `Entry` so the hot
/// search loop touches less memory. `mtime == 0` means not loaded yet.
#[derive(Clone, Copy, Default, Debug)]
pub struct Meta {
    pub size: u64,
    pub mtime: i64,
}

#[derive(Default)]
pub struct Index {
    names: Vec<u8>,
    lower: Vec<u8>,
    pub entries: Vec<Entry>,
    pub meta: Vec<Meta>,
    /// Root path per volume/root slot, e.g. `C:\`.
    pub roots: Vec<String>,
    /// Scanner id -> entry index; kept so live updates can find entries.
    ids: HashMap<u64, u32>,
    live: usize,
}

impl Index {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.live
    }

    /// Entries kept only as "deleted" markers since the last full scan.
    pub fn dead(&self) -> usize {
        self.entries.len() - self.live
    }

    /// Approximate memory used by the index, in bytes.
    pub fn mem_bytes(&self) -> usize {
        self.names.capacity()
            + self.lower.capacity()
            + self.entries.capacity() * std::mem::size_of::<Entry>()
            + self.meta.capacity() * std::mem::size_of::<Meta>()
            + self.ids.capacity() * (std::mem::size_of::<u64>() + std::mem::size_of::<u32>() + 1)
            + self.roots.iter().map(|r| r.capacity()).sum::<usize>()
    }

    /// Gives back spare capacity after a scan.
    pub fn shrink(&mut self) {
        self.names.shrink_to_fit();
        self.lower.shrink_to_fit();
        self.entries.shrink_to_fit();
        self.meta.shrink_to_fit();
        self.ids.shrink_to_fit();
    }

    /// Up to `n` live entries spread evenly over the index, for health checks.
    pub fn sample(&self, n: usize) -> Vec<u32> {
        let total = self.entries.len();
        if total == 0 || n == 0 {
            return Vec::new();
        }
        let step = (total / n).max(1);
        // Start at an offset that changes with the size, so checks vary.
        let start = (total * 7919) % step.max(1);
        (start..total).step_by(step).filter(|&i| !self.entries[i].is_deleted()).map(|i| i as u32).take(n).collect()
    }

    pub fn add_root(&mut self, path: String) -> u8 {
        self.roots.push(path);
        (self.roots.len() - 1) as u8
    }

    #[inline]
    pub fn name(&self, e: &Entry) -> &str {
        let s = &self.names[e.name_off as usize..e.name_off as usize + e.name_len as usize];
        // Names are only ever inserted from `&str`, so this is valid UTF-8.
        unsafe { std::str::from_utf8_unchecked(s) }
    }

    #[inline]
    pub fn lower_name(&self, e: &Entry) -> &[u8] {
        &self.lower[e.lower_off as usize..e.lower_off as usize + e.lower_len as usize]
    }

    fn push_name(&mut self, name: &str) -> (u32, u16, u32, u16) {
        let name = truncate_utf8(name, u16::MAX as usize);
        let name_off = self.names.len() as u32;
        self.names.extend_from_slice(name.as_bytes());
        let low = name.to_lowercase();
        let low = truncate_utf8(&low, u16::MAX as usize);
        let lower_off = self.lower.len() as u32;
        self.lower.extend_from_slice(low.as_bytes());
        (name_off, name.len() as u16, lower_off, low.len() as u16)
    }

    fn make_entry(&mut self, name: &str, parent: u32, root: u8, is_dir: bool) -> Entry {
        let (name_off, name_len, lower_off, lower_len) = self.push_name(name);
        Entry {
            name_off,
            lower_off,
            name_len,
            lower_len,
            parent,
            root,
            cat: if is_dir { crate::category::FOLDER } else { crate::category::of_name(name) },
            flags: if is_dir { FLAG_DIR } else { 0 },
        }
    }

    /// Adds a batch of records belonging to one root. Records whose parent is
    /// `root_id` hang directly off the root. Records whose parent cannot be
    /// resolved are dropped (they would produce wrong paths).
    pub fn add_records(&mut self, root: u8, root_id: u64, records: Vec<Record>) {
        let base = self.entries.len() as u32;
        self.entries.reserve(records.len());
        self.meta.reserve(records.len());
        self.ids.reserve(records.len());
        for (i, r) in records.iter().enumerate() {
            self.ids.insert(r.id, base + i as u32);
        }
        for r in &records {
            let parent = if r.parent_id == root_id {
                NO_PARENT
            } else {
                match self.ids.get(&r.parent_id) {
                    Some(&p) => p,
                    None => u32::MAX - 1, // orphan, fixed below
                }
            };
            let mut e = self.make_entry(&r.name, parent, root, r.is_dir);
            if parent == u32::MAX - 1 {
                e.parent = NO_PARENT;
                e.flags |= FLAG_DELETED;
            } else {
                self.live += 1;
            }
            self.entries.push(e);
            self.meta.push(Meta { size: r.size, mtime: r.mtime });
        }
        // Entries whose ancestor chain is broken (orphans) are hidden too.
        self.hide_orphan_descendants(base as usize);
    }

    fn hide_orphan_descendants(&mut self, from: usize) {
        // Iterate until stable; chains are short so this converges quickly.
        loop {
            let mut changed = false;
            for i in from..self.entries.len() {
                let e = self.entries[i];
                if e.is_deleted() || e.parent == NO_PARENT {
                    continue;
                }
                if self.entries[e.parent as usize].is_deleted() {
                    self.entries[i].flags |= FLAG_DELETED;
                    self.live -= 1;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// Throws away everything under root `root` and puts `records` in its
    /// place (a folder walk done again after a change on a non-NTFS drive).
    pub fn replace_root(&mut self, root: u8, root_id: u64, records: Vec<Record>) {
        let entries = &mut self.entries;
        let mut gone = 0;
        self.ids.retain(|_, &mut i| {
            let e = &mut entries[i as usize];
            if e.root != root {
                return true;
            }
            if !e.is_deleted() {
                e.flags |= FLAG_DELETED;
                gone += 1;
            }
            false
        });
        self.live -= gone;
        self.add_records(root, root_id, records);
    }

    /// Inserts or updates one record (used by live change tracking).
    pub fn upsert(&mut self, root: u8, root_id: u64, r: Record) {
        let parent = if r.parent_id == root_id {
            NO_PARENT
        } else {
            match self.ids.get(&r.parent_id) {
                Some(&p) if !self.entries[p as usize].is_deleted() => p,
                _ => return,
            }
        };
        let e = self.make_entry(&r.name, parent, root, r.is_dir);
        match self.ids.get(&r.id) {
            Some(&i) => {
                let old = &mut self.entries[i as usize];
                if old.is_deleted() {
                    self.live += 1;
                }
                *old = e;
                self.meta[i as usize] = Meta { size: r.size, mtime: r.mtime };
            }
            None => {
                let i = self.entries.len() as u32;
                self.entries.push(e);
                self.meta.push(Meta { size: r.size, mtime: r.mtime });
                self.ids.insert(r.id, i);
                self.live += 1;
            }
        }
    }

    /// Entry index for a scanner id, if it is live.
    pub fn lookup(&self, id: u64) -> Option<u32> {
        self.ids.get(&id).copied().filter(|&i| !self.entries[i as usize].is_deleted())
    }

    pub fn remove(&mut self, id: u64) {
        if let Some(i) = self.ids.remove(&id) {
            let e = &mut self.entries[i as usize];
            if !e.is_deleted() {
                e.flags |= FLAG_DELETED;
                self.live -= 1;
            }
        }
    }

    /// Hides every entry that is, or lies below, a folder for which
    /// `excluded(index, folder_name)` returns true.
    pub fn apply_excludes(&mut self, excluded: impl Fn(&Index, u32) -> bool) {
        // 0 = unknown, 1 = kept, 2 = excluded
        let n = self.entries.len();
        let mut state = vec![0u8; n];
        let mut chain = Vec::new();
        for start in 0..n {
            if state[start] != 0 {
                continue;
            }
            chain.clear();
            let mut cur = start as u32;
            let mut verdict = 1u8;
            while cur != NO_PARENT {
                let s = state[cur as usize];
                if s != 0 {
                    verdict = s;
                    break;
                }
                chain.push(cur);
                cur = self.entries[cur as usize].parent;
            }
            // Resolve from the top of the chain down.
            for &i in chain.iter().rev() {
                if verdict != 2 && self.entries[i as usize].is_dir() && excluded(self, i) {
                    verdict = 2;
                }
                state[i as usize] = verdict;
            }
        }
        for (i, st) in state.iter().enumerate() {
            if *st == 2 && !self.entries[i].is_deleted() {
                self.entries[i].flags |= FLAG_DELETED;
                self.live -= 1;
            }
        }
    }

    /// Full path of the entry at `idx`.
    pub fn full_path(&self, idx: u32) -> String {
        let mut parts: Vec<&str> = Vec::with_capacity(16);
        let mut cur = idx;
        let root = self.entries[idx as usize].root;
        let mut guard = 0;
        while cur != NO_PARENT && guard < 4096 {
            let e = &self.entries[cur as usize];
            parts.push(self.name(e));
            cur = e.parent;
            guard += 1;
        }
        let mut out = self.roots[root as usize].clone();
        let sep = std::path::MAIN_SEPARATOR;
        for (n, p) in parts.iter().rev().enumerate() {
            if n > 0 || !(out.ends_with('\\') || out.ends_with('/')) {
                out.push(sep);
            }
            out.push_str(p);
        }
        out
    }

    /// Folder that contains the entry at `idx`.
    pub fn parent_path(&self, idx: u32) -> String {
        let e = &self.entries[idx as usize];
        if e.parent == NO_PARENT {
            self.roots[e.root as usize].clone()
        } else {
            self.full_path(e.parent)
        }
    }
}

/// Saved index format; bump when `Entry` or the categories change.
/// 3: adds a checksum, so a damaged file is rebuilt instead of trusted.
const SNAPSHOT_VERSION: u32 = 3;

/// FNV-1a, 64 bit: fast, enough to notice a damaged file.
fn checksum(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for chunk in b.chunks(8) {
        for &x in chunk {
            h ^= x as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

impl Index {
    /// Writes the index to disk (LZ4-compressed), so the next start can
    /// search at once while the fresh scan runs. `key` identifies the
    /// settings it was built with; a snapshot with another key is ignored.
    pub fn save(&self, path: &std::path::Path, key: u64) -> std::io::Result<()> {
        let mut raw = Vec::with_capacity(self.names.len() * 2 + self.entries.len() * 36 + 64);
        let put = |raw: &mut Vec<u8>, b: &[u8]| {
            raw.extend_from_slice(&(b.len() as u64).to_le_bytes());
            raw.extend_from_slice(b);
        };
        put(&mut raw, &self.names);
        put(&mut raw, &self.lower);
        raw.extend_from_slice(&(self.entries.len() as u64).to_le_bytes());
        for e in &self.entries {
            raw.extend_from_slice(&e.name_off.to_le_bytes());
            raw.extend_from_slice(&e.lower_off.to_le_bytes());
            raw.extend_from_slice(&e.name_len.to_le_bytes());
            raw.extend_from_slice(&e.lower_len.to_le_bytes());
            raw.extend_from_slice(&e.parent.to_le_bytes());
            raw.extend_from_slice(&[e.root, e.cat, e.flags]);
        }
        for m in &self.meta {
            raw.extend_from_slice(&m.size.to_le_bytes());
            raw.extend_from_slice(&m.mtime.to_le_bytes());
        }
        raw.extend_from_slice(&(self.roots.len() as u64).to_le_bytes());
        for r in &self.roots {
            put(&mut raw, r.as_bytes());
        }
        raw.extend_from_slice(&(self.live as u64).to_le_bytes());

        let packed = lz4_flex::compress_prepend_size(&raw);
        drop(raw);
        let tmp = path.with_extension("tmp");
        {
            use std::io::Write;
            let mut f = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
            f.write_all(b"SCIX")?;
            f.write_all(&SNAPSHOT_VERSION.to_le_bytes())?;
            f.write_all(&key.to_le_bytes())?;
            f.write_all(&checksum(&packed).to_le_bytes())?;
            f.write_all(&packed)?;
            f.flush()?;
        }
        std::fs::rename(tmp, path)
    }

    /// Reads a snapshot written by [`Index::save`] with the same `key`.
    /// Live-update ids are not saved: a full scan follows anyway.
    pub fn load(path: &std::path::Path, key: u64) -> Option<Index> {
        let file = std::fs::read(path).ok()?;
        if file.len() < 24 || &file[..4] != b"SCIX" {
            return None;
        }
        if u32::from_le_bytes(file[4..8].try_into().ok()?) != SNAPSHOT_VERSION || u64::from_le_bytes(file[8..16].try_into().ok()?) != key {
            return None;
        }
        if u64::from_le_bytes(file[16..24].try_into().ok()?) != checksum(&file[24..]) {
            crate::log::error("saved index damaged: rebuilding");
            return None;
        }
        let raw = lz4_flex::decompress_size_prepended(&file[24..]).ok()?;
        drop(file);
        let mut at = 0usize;
        let mut take = |n: usize| -> Option<&[u8]> {
            let s = raw.get(at..at.checked_add(n)?)?;
            at += n;
            Some(s)
        };
        fn u64_of(b: &[u8]) -> u64 {
            u64::from_le_bytes(b.try_into().unwrap())
        }
        let n = u64_of(take(8)?) as usize;
        let names = take(n)?.to_vec();
        let n = u64_of(take(8)?) as usize;
        let lower = take(n)?.to_vec();
        let count = u64_of(take(8)?) as usize;
        let mut entries = Vec::with_capacity(count.min(raw.len() / 19));
        for _ in 0..count {
            let b = take(19)?;
            let e = Entry {
                name_off: u32::from_le_bytes(b[0..4].try_into().unwrap()),
                lower_off: u32::from_le_bytes(b[4..8].try_into().unwrap()),
                name_len: u16::from_le_bytes(b[8..10].try_into().unwrap()),
                lower_len: u16::from_le_bytes(b[10..12].try_into().unwrap()),
                parent: u32::from_le_bytes(b[12..16].try_into().unwrap()),
                root: b[16],
                cat: b[17],
                flags: b[18],
            };
            // Never trust offsets from disk blindly.
            if e.name_off as usize + e.name_len as usize > names.len() || e.lower_off as usize + e.lower_len as usize > lower.len() || (e.parent != NO_PARENT && e.parent as usize >= count) {
                return None;
            }
            std::str::from_utf8(&names[e.name_off as usize..e.name_off as usize + e.name_len as usize]).ok()?;
            entries.push(e);
        }
        let mut meta = Vec::with_capacity(entries.len());
        for _ in 0..count {
            let b = take(16)?;
            meta.push(Meta { size: u64_of(&b[0..8]), mtime: u64_of(&b[8..16]) as i64 });
        }
        let nroots = u64_of(take(8)?) as usize;
        let mut roots = Vec::with_capacity(nroots.min(64));
        for _ in 0..nroots {
            let n = u64_of(take(8)?) as usize;
            roots.push(String::from_utf8(take(n)?.to_vec()).ok()?);
        }
        let live = u64_of(take(8)?) as usize;
        if entries.iter().any(|e| e.root as usize >= roots.len().max(1)) {
            return None;
        }
        Some(Index { names, lower, entries, meta, roots, ids: HashMap::new(), live })
    }
}

pub fn mtime_ms(m: &std::fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn truncate_utf8(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_one_root_only() {
        let mut ix = Index::new();
        let a = ix.add_root("A".into());
        let b = ix.add_root("B".into());
        ix.add_records(a, 0, vec![Record::new(1, 0, "uno.txt".into(), false)]);
        ix.add_records(b, 100, vec![Record::new(101, 100, "due.txt".into(), false)]);
        ix.replace_root(a, 0, vec![Record::new(1, 0, "tre.txt".into(), false), Record::new(2, 0, "quattro.txt".into(), false)]);
        assert_eq!(ix.len(), 3);
        let names: Vec<String> = (0..ix.entries.len()).filter(|&i| !ix.entries[i].is_deleted()).map(|i| ix.name(&ix.entries[i]).to_string()).collect();
        assert_eq!(names, vec!["due.txt", "tre.txt", "quattro.txt"]);
        assert!(ix.lookup(101).is_some());
    }

    #[test]
    fn snapshot_roundtrip() {
        let mut ix = Index::new();
        let root = ix.add_root("C:\\".into());
        let mut recs = vec![Record::new(1, 0, "Documenti".into(), true), Record::new(2, 1, "Fattura è.pdf".into(), false)];
        recs[1].size = 1234;
        recs[1].mtime = 99;
        ix.add_records(root, 0, recs);
        let path = std::env::temp_dir().join(format!("scovo-ix-{}.bin", std::process::id()));
        ix.save(&path, 7).unwrap();
        assert!(Index::load(&path, 8).is_none(), "other settings key must be ignored");
        let back = Index::load(&path, 7).unwrap();
        assert_eq!(back.len(), 2);
        let i = back.entries.iter().position(|e| back.name(e) == "Fattura è.pdf").unwrap();
        assert_eq!(back.full_path(i as u32), ix.full_path(i as u32));
        assert!(back.full_path(i as u32).ends_with("Documenti\\Fattura è.pdf") || back.full_path(i as u32).ends_with("Documenti/Fattura è.pdf"));
        assert_eq!(back.meta[i].size, 1234);
        assert_eq!(back.lower_name(&back.entries[i]), "fattura è.pdf".as_bytes());
        // A damaged file is refused (and then rebuilt by the engine).
        let mut bytes = std::fs::read(&path).unwrap();
        let last = bytes.len() - 3;
        bytes[last] ^= 0x55;
        std::fs::write(&path, bytes).unwrap();
        assert!(Index::load(&path, 7).is_none());
        assert!(ix.mem_bytes() > 0);
        assert_eq!(ix.sample(10).len(), 2);
        let _ = std::fs::remove_file(path);
    }

    fn rec(id: u64, parent: u64, name: &str, dir: bool) -> Record {
        Record::new(id, parent, name.into(), dir)
    }

    #[test]
    fn builds_paths_and_tracks_changes() {
        let mut ix = Index::new();
        let root = ix.add_root("C:\\".into());
        ix.add_records(
            root,
            5,
            vec![
                rec(10, 5, "Users", true),
                rec(11, 10, "Dima", true),
                rec(12, 11, "Report.PDF", false),
                rec(13, 999, "orphan.txt", false),
            ],
        );
        assert_eq!(ix.len(), 3);
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(ix.full_path(2), format!("C:\\Users{sep}Dima{sep}Report.PDF"));
        assert_eq!(ix.lower_name(&ix.entries[2]), b"report.pdf");
        assert_eq!(ix.entries[2].cat, crate::category::PDF);

        ix.upsert(root, 5, rec(12, 10, "Renamed.pdf", false));
        assert_eq!(ix.full_path(2), format!("C:\\Users{sep}Renamed.pdf"));
        ix.remove(12);
        assert_eq!(ix.len(), 2);
        assert!(ix.entries[2].is_deleted());
    }

    #[test]
    fn excludes_subtrees() {
        let mut ix = Index::new();
        let root = ix.add_root("C:\\".into());
        ix.add_records(
            root,
            5,
            vec![
                rec(10, 5, "proj", true),
                rec(11, 10, "node_modules", true),
                rec(12, 11, "lib.js", false),
                rec(13, 10, "main.rs", false),
            ],
        );
        ix.apply_excludes(|ix, i| ix.name(&ix.entries[i as usize]) == "node_modules");
        assert_eq!(ix.len(), 2);
        assert!(ix.entries[2].is_deleted());
        assert!(!ix.entries[3].is_deleted());
    }
}
