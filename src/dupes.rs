//! Identical files: same size, then same first 64 KB, then same SHA-256
//! of the whole content. Biggest waste first. Reading stops after a
//! budget so a search never takes minutes.

use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::time::{Duration, Instant};

/// A set of files with the same content.
pub struct Group {
    pub size: u64,
    pub paths: Vec<String>,
}

pub struct Found {
    pub groups: Vec<Group>,
    /// True if the budget ran out before every candidate was checked.
    pub partial: bool,
}

const HEAD: usize = 64 * 1024;
const MAX_BYTES: u64 = 8 << 30;
const MAX_TIME: Duration = Duration::from_secs(25);

/// `files` are (path, size). Files smaller than `min_size` are ignored.
pub fn find(files: Vec<(String, u64)>, min_size: u64) -> Found {
    let t0 = Instant::now();
    let mut by_size: HashMap<u64, Vec<String>> = HashMap::new();
    for (p, s) in files {
        if s >= min_size.max(1) {
            by_size.entry(s).or_default().push(p);
        }
    }
    let mut sizes: Vec<(u64, Vec<String>)> = by_size.into_iter().filter(|(_, v)| v.len() > 1).collect();
    // Largest possible waste first, so the budget goes where it matters.
    sizes.sort_by_key(|(s, v)| std::cmp::Reverse(s * (v.len() as u64 - 1)));

    let mut groups = Vec::new();
    let mut read: u64 = 0;
    let mut partial = false;
    for (size, paths) in sizes {
        if read > MAX_BYTES || t0.elapsed() > MAX_TIME {
            partial = true;
            break;
        }
        // Step 1: the first 64 KB.
        let heads: Vec<(String, Option<Vec<u8>>)> = paths.into_par_iter().map(|p| {
            let h = head(&p);
            (p, h)
        }).collect();
        read += heads.len() as u64 * size.min(HEAD as u64);
        let mut by_head: HashMap<Vec<u8>, Vec<String>> = HashMap::new();
        for (p, h) in heads {
            if let Some(h) = h {
                by_head.entry(h).or_default().push(p);
            }
        }
        for (_, same) in by_head.into_iter().filter(|(_, v)| v.len() > 1) {
            // Step 2: the whole file, unless it fits in the head already.
            if size as usize <= HEAD {
                groups.push(Group { size, paths: same });
                continue;
            }
            read += same.len() as u64 * size;
            let full: Vec<(String, Option<[u8; 32]>)> = same.into_par_iter().map(|p| {
                let h = full_hash(&p);
                (p, h)
            }).collect();
            let mut by_hash: HashMap<[u8; 32], Vec<String>> = HashMap::new();
            for (p, h) in full {
                if let Some(h) = h {
                    by_hash.entry(h).or_default().push(p);
                }
            }
            groups.extend(by_hash.into_values().filter(|v| v.len() > 1).map(|mut paths| {
                paths.sort();
                Group { size, paths }
            }));
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.size * (g.paths.len() as u64 - 1)));
    Found { groups, partial }
}

fn head(path: &str) -> Option<Vec<u8>> {
    if crate::cloud::online_only(std::path::Path::new(path)) {
        return None; // reading it would download it
    }
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; HEAD];
    let mut n = 0;
    while n < HEAD {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(_) => return None,
        }
    }
    buf.truncate(n);
    Some(buf)
}

fn full_hash(path: &str) -> Option<[u8; 32]> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(h.finalize().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_identical() {
        let dir = std::env::temp_dir().join(format!("scovo-dupes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let mut other = big.clone();
        *other.last_mut().unwrap() ^= 1; // same size and head, different tail
        let files = [("a.bin", &big), ("b.bin", &big), ("c.bin", &other), ("d.txt", &b"ciao".to_vec()), ("e.txt", &b"ciao".to_vec())];
        let mut list = Vec::new();
        for (n, data) in files {
            let p = dir.join(n);
            std::fs::write(&p, data).unwrap();
            list.push((p.to_string_lossy().into_owned(), data.len() as u64));
        }
        let f = find(list, 1);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(f.groups.len(), 2);
        assert_eq!(f.groups[0].paths.len(), 2);
        assert!(f.groups[0].paths[0].ends_with("a.bin"));
        assert_eq!(f.groups[1].size, 4);
    }
}
