//! Owns the index: builds it, keeps it fresh, answers searches.

use crate::index::Index;
use crate::search::{self, Query};
use parking_lot::{Mutex, RwLock};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Instant, UNIX_EPOCH};

#[derive(Clone, Default)]
pub struct Status {
    pub indexing: bool,
    pub count: usize,
    /// "mft" (instant NTFS index), "scan" (folder walk) or "mixed".
    pub mode: String,
    /// True when running without admin rights, so NTFS drives were walked.
    pub needs_admin: bool,
    /// True when changes on disk are followed live.
    pub live: bool,
    pub elapsed_ms: u64,
}


pub struct Item {
    pub name: String,
    pub dir: String,
    pub path: String,
    pub is_dir: bool,
    pub cat: u8,
    pub size: Option<u64>,
    /// Last modified, milliseconds since the Unix epoch.
    pub modified: Option<u64>,
}


pub struct Results {
    pub total: usize,
    pub items: Vec<Item>,
    pub took_ms: f64,
}

pub struct Engine {
    pub index: RwLock<Index>,
    status: Mutex<Status>,
    generation: AtomicU64,
}

impl Engine {
    pub fn new() -> Arc<Self> {
        Arc::new(Engine {
            index: RwLock::new(Index::new()),
            status: Mutex::new(Status { indexing: true, ..Default::default() }),
            generation: AtomicU64::new(0),
        })
    }

    pub fn status(&self) -> Status {
        let mut s = self.status.lock().clone();
        if !s.indexing {
            s.count = self.index.read().len();
        }
        s
    }

    pub fn search(&self, text: &str, cats: &[u8], limit: usize) -> Results {
        let t0 = Instant::now();
        let q = Query::parse(text, cats);
        let ix = self.index.read();
        let hits = search::run(&ix, &q, limit.clamp(1, 2000));
        let items = hits
            .top
            .iter()
            .map(|&i| {
                let e = &ix.entries[i as usize];
                let path = ix.full_path(i);
                Item {
                    name: ix.name(e).to_string(),
                    dir: ix.parent_path(i),
                    path,
                    is_dir: e.is_dir(),
                    cat: e.cat,
                    size: None,
                    modified: None,
                }
            })
            .collect::<Vec<_>>();
        drop(ix);
        let mut items = items;
        // Size and date come from the file system, only for the rows shown first.
        use rayon::prelude::*;
        items.par_iter_mut().take(120).for_each(|it| {
            if let Ok(m) = std::fs::metadata(&it.path) {
                if !it.is_dir {
                    it.size = Some(m.len());
                }
                it.modified = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64);
            }
        });
        Results { total: hits.total, items, took_ms: t0.elapsed().as_secs_f64() * 1000.0 }
    }

    /// (Re)builds the whole index in the background. `notify` is called with
    /// the new status when indexing finishes.
    pub fn rebuild(self: &Arc<Self>, notify: impl Fn(Status) + Send + 'static) {
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut s = self.status.lock();
            s.indexing = true;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let t0 = Instant::now();
            let (ix, mut st) = build_index(&me, gen);
            st.elapsed_ms = t0.elapsed().as_millis() as u64;
            st.count = ix.len();
            if me.generation.load(Ordering::SeqCst) != gen {
                return;
            }
            *me.index.write() = ix;
            *me.status.lock() = st.clone();
            notify(st);
        });
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }
}

#[cfg(windows)]
fn build_index(engine: &Arc<Engine>, gen: u64) -> (Index, Status) {
    use crate::index::Record;
    use crate::mft::{self, OpenError, Volume};
    use rayon::prelude::*;

    enum Source {
        Mft(Volume, Vec<Record>),
        Walk(Vec<Record>),
    }

    let drives = mft::drives();
    let results: Vec<(char, Source, bool)> = drives
        .par_iter()
        .map(|d| {
            let mut denied = false;
            if d.ntfs {
                match Volume::open(d.letter) {
                    Ok(v) => {
                        let recs = v.enumerate();
                        return (d.letter, Source::Mft(v, recs), false);
                    }
                    Err(OpenError::AccessDenied) => denied = true,
                    Err(OpenError::Other) => {}
                }
            }
            let mut recs = crate::walk::scan(&format!("{}:\\", d.letter));
            let tag = mft::tag(d.letter);
            for r in &mut recs {
                r.id |= tag;
                r.parent_id |= tag;
            }
            (d.letter, Source::Walk(recs), denied)
        })
        .collect();

    let mut ix = Index::new();
    let mut st = Status::default();
    let (mut n_mft, mut n_walk) = (0, 0);
    let mut volumes = Vec::new();
    for (letter, src, denied) in results {
        st.needs_admin |= denied;
        let slot = ix.add_root(format!("{letter}:\\"));
        match src {
            Source::Mft(v, recs) => {
                n_mft += 1;
                ix.add_records(slot, mft::root_id(letter), recs);
                volumes.push((slot, v));
            }
            Source::Walk(recs) => {
                n_walk += 1;
                ix.add_records(slot, mft::tag(letter), recs);
            }
        }
    }
    st.mode = match (n_mft, n_walk) {
        (_, 0) => "mft",
        (0, _) => "scan",
        _ => "mixed",
    }
    .into();
    st.live = !volumes.is_empty() && n_walk == 0;
    for (slot, v) in volumes {
        spawn_monitor(engine.clone(), gen, slot, v);
    }
    (ix, st)
}

#[cfg(windows)]
fn spawn_monitor(engine: Arc<Engine>, gen: u64, slot: u8, mut vol: crate::mft::Volume) {
    use crate::mft::{root_id, Change};
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 256 * 1024];
        let root = root_id(vol.letter);
        // Wait until the freshly built index has been installed.
        while engine.status.lock().indexing && engine.generation() == gen {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        while engine.generation() == gen {
            let Some(changes) = vol.wait_changes(&mut buf) else {
                std::thread::sleep(std::time::Duration::from_secs(2));
                continue;
            };
            if changes.is_empty() || engine.generation() != gen {
                continue;
            }
            let mut ix = engine.index.write();
            for c in changes {
                match c {
                    Change::Upsert(r) => ix.upsert(slot, root, r),
                    Change::Remove(id) => ix.remove(id),
                }
            }
        }
    });
}

/// Development build on Linux/macOS: walk $PROFIND_ROOT or $HOME.
#[cfg(not(windows))]
fn build_index(_engine: &Arc<Engine>, _gen: u64) -> (Index, Status) {
    let root = std::env::var("PROFIND_ROOT")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| "/".into());
    let mut ix = Index::new();
    let slot = ix.add_root(root.clone());
    ix.add_records(slot, 0, crate::walk::scan(&root));
    (ix, Status { mode: "scan".into(), ..Default::default() })
}

