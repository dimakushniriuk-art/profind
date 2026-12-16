//! Ranking quality: a fake but realistic PC (`quality/files.txt`) and the
//! searches a person would type, with the file they expect
//! (`quality/ranking.txt`). Every change to the ranking runs against it;
//! the score is printed, and any miss fails the test with the list of
//! misses, so a "fix" for one search cannot quietly break another.

#![cfg(test)]

use crate::config::Config;
use crate::index::{Index, Record};
use crate::query::Query;
use crate::search::{run, Order};
use std::collections::HashMap;

/// The fake PC: one root per drive, folders end with a backslash.
fn fake_pc() -> Index {
    let text = include_str!("../quality/files.txt");
    let mut ix = Index::new();
    let mut roots: HashMap<String, (u8, u64, Vec<Record>)> = HashMap::new();
    let mut ids: HashMap<String, u64> = HashMap::new();
    let mut next = 1u64;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let is_dir = line.ends_with('\\');
        let path = line.trim_end_matches('\\');
        let Some((drive, rest)) = path.split_once('\\') else { continue };
        if !roots.contains_key(drive) {
            let slot = ix.add_root(format!("{drive}\\"));
            roots.insert(drive.to_string(), (slot, (slot as u64 + 1) << 40, Vec::new()));
        }
        let (_, root_id, recs) = roots.get_mut(drive).unwrap();
        // Folders along the way that the list does not name are made up.
        let mut parent = *root_id;
        let mut so_far = drive.to_string();
        let parts: Vec<&str> = rest.split('\\').collect();
        for (k, part) in parts.iter().enumerate() {
            so_far = format!("{so_far}\\{part}");
            let last = k + 1 == parts.len();
            if let Some(&id) = ids.get(&so_far) {
                parent = id;
                continue;
            }
            let id = next;
            next += 1;
            ids.insert(so_far.clone(), id);
            let dir = !last || is_dir;
            let mut r = Record::new(id, parent, part.to_string(), dir);
            r.size = if dir { 0 } else { 1000 };
            r.mtime = 1_765_000_000_000;
            recs.push(r);
            parent = id;
        }
    }
    let mut v: Vec<_> = roots.into_values().collect();
    v.sort_by_key(|r| r.0);
    for (slot, root_id, recs) in v {
        ix.add_records(slot, root_id, recs);
    }
    ix
}

#[test]
fn ranking_matches_expectations() {
    let ix = fake_pc();
    let cfg = Config { group: false, ..Config::default() };
    let cases: Vec<(&str, bool, &str)> = include_str!("../quality/ranking.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            if let Some((q, want)) = l.split_once(" => ") {
                Some((q.trim(), true, want.trim()))
            } else {
                l.split_once(" ~> ").map(|(q, want)| (q.trim(), false, want.trim()))
            }
        })
        .collect();
    assert!(cases.len() >= 40, "the ranking set lost cases");
    let mut misses = Vec::new();
    for (q, first, want) in &cases {
        let h = run(&ix, &Query::parse(q, &[]), Order { cfg: &cfg }, 10);
        let names: Vec<String> = h.top.iter().map(|&i| ix.name(&ix.entries[i as usize]).to_string()).collect();
        let pos = names.iter().position(|n| n == want);
        let ok = match pos {
            Some(0) => true,
            Some(p) => !first && p < 3,
            None => false,
        };
        if !ok {
            misses.push(format!("  «{q}»: atteso «{want}» {}, ottenuto {:?}", if *first { "primo" } else { "tra i primi 3" }, &names[..names.len().min(3)]));
        }
    }
    let score = 100 * (cases.len() - misses.len()) / cases.len();
    println!("ranking: {}/{} ricerche giuste ({score}%)", cases.len() - misses.len(), cases.len());
    assert!(misses.is_empty(), "ricerche sbagliate:\n{}", misses.join("\n"));
}

