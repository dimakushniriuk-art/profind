//! Fallback scanner: parallel directory walk. Used when the NTFS master file
//! table cannot be read (no administrator rights, or non-NTFS drives such as
//! USB sticks), and on non-Windows systems for development.

use crate::index::Record;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Walks `root` and returns all records below it. The root itself has id 0.
pub fn scan(root: &str) -> Vec<Record> {
    let out = Mutex::new(Vec::<Record>::with_capacity(1 << 16));
    let next_id = AtomicU64::new(1);
    rayon::scope(|s| visit(s, PathBuf::from(root), 0, &out, &next_id));
    out.into_inner()
}

fn visit<'s>(
    s: &rayon::Scope<'s>,
    dir: PathBuf,
    dir_id: u64,
    out: &'s Mutex<Vec<Record>>,
    next_id: &'s AtomicU64,
) {
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    let mut local = Vec::new();
    let mut subdirs = Vec::new();
    for ent in rd.flatten() {
        let Ok(ft) = ent.file_type() else { continue };
        // Never follow symlinks / junctions: avoids loops and duplicates.
        if ft.is_symlink() || is_reparse_point(&ent) {
            continue;
        }
        let id = next_id.fetch_add(1, Ordering::Relaxed);
        let name = ent.file_name().to_string_lossy().into_owned();
        if ft.is_dir() {
            subdirs.push((ent.path(), id));
        }
        local.push(Record { id, parent_id: dir_id, name, is_dir: ft.is_dir() });
    }
    out.lock().append(&mut local);
    for (path, id) in subdirs {
        s.spawn(move |s| visit(s, path, id, out, next_id));
    }
}

#[cfg(windows)]
fn is_reparse_point(ent: &std::fs::DirEntry) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    ent.metadata().map(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0).unwrap_or(false)
}

#[cfg(not(windows))]
fn is_reparse_point(_: &std::fs::DirEntry) -> bool {
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn walks_a_tree() {
        let tmp = std::env::temp_dir().join(format!("gs-walk-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("a/b")).unwrap();
        std::fs::write(tmp.join("a/b/c.txt"), "x").unwrap();
        std::fs::write(tmp.join("d.pdf"), "x").unwrap();
        let recs = super::scan(tmp.to_str().unwrap());
        let mut names: Vec<_> = recs.iter().map(|r| r.name.clone()).collect();
        names.sort();
        assert_eq!(names, ["a", "b", "c.txt", "d.pdf"]);
        std::fs::remove_dir_all(tmp).unwrap();
    }
}
