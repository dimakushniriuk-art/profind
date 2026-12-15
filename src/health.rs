//! Index health: a sample of the index is checked against the disk, and
//! the saved index is protected by a checksum. If too much of the sample no
//! longer exists (missed changes, a drive restored from backup) or the index
//! is full of deleted markers, the engine rebuilds it by itself.

use crate::index::Index;
use std::time::Instant;

#[derive(Clone, Debug, Default)]
pub struct Report {
    /// Unix seconds of the check.
    pub at: u64,
    pub checked: usize,
    pub missing: usize,
    /// Deleted markers as a share of all entries, 0..1.
    pub dead_share: f32,
    pub took_ms: u64,
    /// True if the check started a rebuild.
    pub repaired: bool,
}

impl Report {
    pub fn healthy(&self) -> bool {
        !needs_rebuild(self)
    }
}

/// Over 10% of the sample gone, or a third of the index deleted markers.
pub fn needs_rebuild(r: &Report) -> bool {
    (r.checked >= 50 && r.missing * 10 > r.checked) || r.dead_share > 0.33
}

/// Checks up to `n` entries. `exists` is the disk check (a parameter for tests).
pub fn check(ix: &Index, n: usize, exists: impl Fn(&str) -> bool) -> Report {
    let t0 = Instant::now();
    let sample = ix.sample(n);
    let paths: Vec<String> = sample.iter().map(|&i| ix.full_path(i)).collect();
    let total = ix.entries.len().max(1);
    let missing = paths.iter().filter(|p| !exists(p)).count();
    Report {
        at: crate::recent::now_secs(),
        checked: paths.len(),
        missing,
        dead_share: ix.dead() as f32 / total as f32,
        took_ms: t0.elapsed().as_millis() as u64,
        repaired: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Record;

    #[test]
    fn decides_when_to_rebuild() {
        let mut ix = Index::new();
        let root = ix.add_root("C:\\".into());
        let recs: Vec<Record> = (1..=200).map(|i| Record::new(i, 0, format!("f{i}.txt"), false)).collect();
        ix.add_records(root, 0, recs);
        let ok = check(&ix, 100, |_| true);
        assert_eq!(ok.checked, 100);
        assert!(ok.healthy());
        // Every odd file gone: 50% missing.
        let bad = check(&ix, 100, |p| p.trim_end_matches(".txt").ends_with(['0', '2', '4', '6', '8']));
        assert!(bad.missing > 30 && !bad.healthy());
        for id in 1..=100 {
            ix.remove(id);
        }
        let r = check(&ix, 100, |_| true);
        assert!(r.dead_share >= 0.5 && !r.healthy());
    }
}
