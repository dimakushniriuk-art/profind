//! Owns the index and the settings: builds the index, keeps it fresh,
//! answers searches.

use crate::config::{Config, Group};
use crate::index::{Index, Record};
use crate::query::Query;
use crate::search::{self, Order};
use parking_lot::{Mutex, RwLock};
use rayon::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
pub struct RootInfo {
    pub path: String,
    /// "mft" (instant + live), "watch" (folder walk, then followed live),
    /// "scan" (folder walk) or "offline".
    pub mode: &'static str,
    pub count: usize,
    /// Place in the index's roots and the id the walk gave its top folder.
    pub slot: u8,
    pub tag: u64,
}

#[derive(Clone, Default)]
pub struct Status {
    pub indexing: bool,
    pub count: usize,
    /// True when running without admin rights, so NTFS drives were walked.
    pub needs_admin: bool,
    /// True when every root follows changes live.
    pub live: bool,
    /// Sizes and dates are known for all files (needed to sort by them).
    pub meta_ready: bool,
    pub elapsed_ms: u64,
    pub roots: Vec<RootInfo>,
}

pub struct Item {
    pub name: String,
    pub dir: String,
    pub path: String,
    pub is_dir: bool,
    pub cat: u8,
    pub group: Group,
    pub size: Option<u64>,
    /// Last modified, milliseconds since the Unix epoch.
    pub modified: Option<i64>,
    /// For content matches: text around the match and highlighted ranges.
    pub snippet: Option<(String, Vec<std::ops::Range<usize>>)>,
    /// Why the file is in the list (shown next to it).
    pub reason: Reason,
}

/// Why a result was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Reason {
    /// The name (or path) matches.
    #[default]
    Name,
    /// The name matches and the text inside too.
    NameAndText,
    /// Only the text inside matches.
    Text,
    /// Close in meaning (local AI).
    Meaning,
    /// Opened before after the same search.
    Chosen,
}

pub struct Results {
    pub total: usize,
    pub group_counts: [usize; 4],
    pub items: Vec<Item>,
    pub took_ms: f64,
    pub fuzzy: bool,
    /// Matches without typos, when `fuzzy`.
    pub exact: usize,
    pub errors: Vec<String>,
    /// Summary shown next to the count (duplicates found, space to free).
    pub note: Option<String>,
    /// Results left out because they are in locked private folders.
    pub hidden: usize,
}

pub struct Engine {
    pub index: RwLock<Index>,
    pub content: Option<Arc<crate::content::Content>>,
    pub semantic: Arc<crate::semantic::Semantic>,
    pub vision: Arc<crate::vision::Vision>,
    config: RwLock<Config>,
    status: Mutex<Status>,
    generation: AtomicU64,
    /// Live changes applied so far, and the count at the last saved snapshot.
    changes: AtomicU64,
    saved_changes: AtomicU64,
    /// Last index health check.
    pub health: Mutex<Option<crate::health::Report>>,
}

impl Engine {
    pub fn new(config: Config) -> Arc<Self> {
        crate::throttle::configure(config.pause_on_battery, config.pause_when_busy);
        Config::migrate_machine_data();
        let content = crate::content::Content::open(Config::machine_dir().join("content"))
            .map_err(|e| crate::log::error(&format!("content index unavailable: {e}")))
            .ok();
        let e = Arc::new(Engine {
            index: RwLock::new(Index::new()),
            content,
            semantic: crate::semantic::Semantic::new(Config::data_dir().join("semantic"), Config::machine_dir().join("vectors.bin")),
            vision: crate::vision::Vision::new(Config::data_dir().join("vision"), Config::machine_dir().join("images.bin")),
            config: RwLock::new(config),
            status: Mutex::new(Status { indexing: true, ..Default::default() }),
            generation: AtomicU64::new(0),
            changes: AtomicU64::new(0),
            saved_changes: AtomicU64::new(0),
            health: Mutex::new(None),
        });
        spawn_rescan_timer(e.clone());
        e
    }

    /// Roots that are not connected now (lower case), whose files come from
    /// the list saved last time.
    pub fn offline_roots(&self) -> Vec<String> {
        self.status.lock().roots.iter().filter(|r| r.mode == "offline").map(|r| r.path.to_lowercase()).collect()
    }

    pub fn status(&self) -> Status {
        let mut s = self.status.lock().clone();
        if !s.indexing {
            s.count = self.index.read().len();
        }
        s
    }

    pub fn config(&self) -> Config {
        self.config.read().clone()
    }

    /// Saves new settings; rebuilds the index if what is indexed changed.
    pub fn set_config(self: &Arc<Self>, cfg: Config, notify: impl Fn() + Send + 'static) -> std::io::Result<()> {
        crate::throttle::configure(cfg.pause_on_battery, cfg.pause_when_busy);
        crate::docpdf::set_enabled(cfg.office_pages);
        let old = std::mem::replace(&mut *self.config.write(), cfg.clone());
        let reindex = old.all_drives != cfg.all_drives || old.locations != cfg.locations || old.exclude != cfg.exclude
            || old.fast_index != cfg.fast_index
            || old.fast_index_task != cfg.fast_index_task;
        if old.fast_index != cfg.fast_index || old.fast_index_task != cfg.fast_index_task {
            crate::platform::retry_fast_index();
        }
        let recontent = old.content != cfg.content
            || old.content_roots != cfg.content_roots
            || old.content_max_file_mb != cfg.content_max_file_mb
            || old.content_max_total_mb != cfg.content_max_total_mb
            || old.content_ocr != cfg.content_ocr
            || old.semantic != cfg.semantic;
        // PDFs already read without OCR must be read again.
        let clear_content = cfg.content_ocr && !old.content_ocr;
        let saved = cfg.save();
        if reindex {
            self.rebuild(move |_| notify());
        } else if recontent {
            if let Some(c) = &self.content {
                c.stop();
            }
            self.semantic.stop();
            let me = self.clone();
            std::thread::spawn(move || {
                // Wait for a running pass to notice the stop request.
                while me.content.as_ref().is_some_and(|c| c.is_busy()) || me.semantic.is_busy() {
                    std::thread::sleep(Duration::from_millis(100));
                }
                if clear_content {
                    if let Some(c) = &me.content {
                        let _ = c.clear();
                    }
                }
                me.refresh_content();
            });
        }
        saved
    }

    /// Changes settings that do not affect the index (window size, sort…).
    pub fn update_config(&self, f: impl FnOnce(&mut Config)) -> std::io::Result<()> {
        let cfg = {
            let mut c = self.config.write();
            f(&mut c);
            c.clone()
        };
        cfg.save()
    }

    pub fn search(&self, text: &str, cats: &[u8], limit: usize) -> Results {
        let mut r = self.search_all(text, cats, limit);
        let folders = self.config.read().private_folders.clone();
        if !folders.is_empty() && !crate::private::unlocked() {
            let before = r.items.len();
            let mut counts = r.group_counts;
            r.items.retain(|it| {
                let keep = !crate::private::is_private(&it.path, &folders);
                if !keep {
                    let g = &mut counts[(it.group as usize).min(3)];
                    *g = g.saturating_sub(1);
                }
                keep
            });
            r.group_counts = counts;
            r.hidden = before - r.items.len();
            r.total = r.total.saturating_sub(r.hidden);
        }
        r
    }

    fn search_all(&self, text: &str, cats: &[u8], limit: usize) -> Results {
        let t0 = Instant::now();
        let mut q = Query::parse(text, cats);
        let mut cfg = self.config.read().clone();
        // Author, camera, duration, GPS: files whose properties match.
        let mut meta_note = None;
        if !q.meta.is_empty() {
            let paths: std::collections::HashSet<String> = match &self.content {
                Some(c) if cfg.content => c.meta_paths(&q.meta, 200_000).into_iter().map(|p| p.to_lowercase()).collect(),
                _ => {
                    meta_note = Some(crate::i18n::tr("Per cercare per autore, fotocamera o durata attiva la ricerca nel contenuto").to_string());
                    Default::default()
                }
            };
            let names = paths
                .iter()
                .filter_map(|p| p.rsplit(['\\', '/']).next().map(|n| n.as_bytes().to_vec()))
                .collect();
            q.only = Some((names, paths));
        }
        // Inside photos (local AI) and "similar to": a ranked list of paths.
        let mut ranked: Option<std::collections::HashMap<String, f32>> = None;
        if let Some(text) = q.photo.clone() {
            let ready = cfg.vision && self.vision.state() == crate::vision::State::Ready;
            if ready {
                match self.vision.search(&text) {
                    Some(hits) => ranked = Some(hits.iter().map(|h| (h.path.to_lowercase(), h.score)).collect()),
                    None => {
                        meta_note = Some(crate::i18n::tr("Cerco nelle foto…").to_string());
                        ranked = Some(Default::default());
                    }
                }
            } else {
                // No model: look for the words in the names of pictures.
                meta_note = Some(crate::i18n::tr("Per cercare dentro le foto attiva \"Cerca nelle foto\" in Impostazioni › Contenuto").to_string());
                let more = Query::parse(&format!("type:immagine {text}"), cats);
                q.words = more.words;
                q.terms = more.terms;
                q.cat_mask |= more.cat_mask;
            }
        }
        if let Some(target) = q.similar.clone() {
            let hits = self.similar_to(&target, &cfg);
            let name = target.rsplit(['\\', '/']).next().unwrap_or(&target).to_string();
            meta_note = Some(format!("{} {name}", crate::i18n::tr("Simili a")));
            ranked = Some(hits.into_iter().map(|(p, s)| (p.to_lowercase(), s)).collect());
        }
        if let Some(r) = &ranked {
            let paths: std::collections::HashSet<String> = r.keys().cloned().collect();
            let names = paths.iter().filter_map(|p| p.rsplit(['\\', '/']).next().map(|n| n.as_bytes().to_vec())).collect();
            q.only = Some((names, paths));
        }
        // Collections and recently opened files: a fixed list of paths.
        let fixed: Option<Vec<String>> = if !q.collections.is_empty() {
            let c = crate::collections::get();
            Some(if q.collections.iter().any(|n| n == "*") {
                c.names().iter().flat_map(|(n, _)| c.items(n)).collect()
            } else {
                q.collections.iter().flat_map(|n| c.items(n)).collect()
            })
        } else if q.mode == crate::query::Mode::Recent {
            Some(crate::recent::get().last_opened().map(|(p, _)| p.clone()).collect())
        } else {
            None
        };
        if let Some(list) = fixed {
            let mut paths: std::collections::HashSet<String> = list.iter().map(|p| p.to_lowercase()).collect();
            if let Some((_, before)) = &q.only {
                paths.retain(|p| before.contains(p));
            }
            let names = paths.iter().filter_map(|p| p.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().map(|n| n.as_bytes().to_vec())).collect();
            q.only = Some((names, paths));
        }
        if q.mode == crate::query::Mode::Dupes {
            return self.duplicates(&q, &cfg, t0);
        }
        if q.mode == crate::query::Mode::Big {
            cfg.sort.key = crate::config::SortKey::Size;
            cfg.sort.descending = true;
        }
        let ix = self.index.read();
        let hits = search::run(&ix, &q, Order { cfg: &cfg }, limit.clamp(1, 5000));
        let mut items: Vec<Item> = hits
            .top
            .iter()
            .map(|&i| {
                let e = &ix.entries[i as usize];
                let m = ix.meta[i as usize];
                Item {
                    name: ix.name(e).to_string(),
                    dir: ix.parent_path(i),
                    path: ix.full_path(i),
                    is_dir: e.is_dir(),
                    cat: e.cat,
                    group: Group::of(e.is_dir(), e.cat),
                    size: (!e.is_dir() && m.mtime != 0).then_some(m.size),
                    modified: (m.mtime != 0).then_some(m.mtime),
                    snippet: None,
                    reason: Reason::Name,
                }
            })
            .collect();
        drop(ix);
        let mut group_counts = [hits.group_counts[0], hits.group_counts[1], hits.group_counts[2], 0];
        if cfg.content && !q.words.is_empty() {
            let mut found = self.content_items(&q, &mut items, cats);
            if cfg.semantic {
                let meaning = self.meaning_items(text, &items, &found, cats);
                found.extend(meaning);
            }
            group_counts[3] = found.len();
            items.extend(found);
        }
        if let Some(r) = &ranked {
            items.sort_by(|a, b| r.get(&b.path.to_lowercase()).unwrap_or(&0.0).total_cmp(r.get(&a.path.to_lowercase()).unwrap_or(&0.0)));
        } else if cfg.sort.key == crate::config::SortKey::Relevance && q.inside.is_some() && q.words.is_empty() {
            // Looking inside a folder: A to Z, groups kept in their order.
            let mut rank: Vec<Group> = Vec::new();
            for it in &items {
                if !rank.contains(&it.group) {
                    rank.push(it.group);
                }
            }
            items.sort_by_cached_key(|it| (if cfg.group { rank.iter().position(|g| *g == it.group).unwrap_or(0) } else { 0 }, it.name.to_lowercase()));
        } else if cfg.sort.key == crate::config::SortKey::Relevance && q.mode == crate::query::Mode::Normal {
            rank_together(&mut items, &crate::choices::get().for_query(text), cfg.group);
        }
        if q.mode == crate::query::Mode::Recent {
            let r = crate::recent::get();
            items.sort_by_key(|it| std::cmp::Reverse(r.last(&it.path.to_lowercase())));
        }
        // Fill in size/date for the first rows if the background pass has
        // not reached them yet.
        items.par_iter_mut().take(120).filter(|it| it.modified.is_none()).for_each(|it| {
            if let Ok(m) = std::fs::metadata(&it.path) {
                if !it.is_dir {
                    it.size = Some(m.len());
                }
                it.modified = Some(crate::index::mtime_ms(&m)).filter(|&t| t != 0);
            }
        });
        Results {
            total: hits.total + group_counts[3],
            group_counts,
            items,
            took_ms: t0.elapsed().as_secs_f64() * 1000.0,
            fuzzy: hits.fuzzy,
            exact: hits.exact,
            note: meta_note.or_else(|| q.understood.as_ref().map(|u| format!("{} {u}", crate::i18n::tr("Inteso come:")))),
            errors: q.errors,
            hidden: 0,
        }
    }

    /// `dupe:` — files with identical content among the matches.
    fn duplicates(&self, q: &Query, cfg: &Config, t0: Instant) -> Results {
        let ix = self.index.read();
        let hits = search::run(&ix, q, Order { cfg }, ix.entries.len().max(1));
        let files: Vec<(String, u64)> = hits
            .top
            .iter()
            .filter_map(|&i| {
                let m = ix.meta[i as usize];
                (m.mtime != 0).then(|| (ix.full_path(i), m.size))
            })
            .collect();
        drop(ix);
        // Below 1 KB identical files are mostly empty or config files.
        let min = q.size.map_or(1024, |(lo, _)| lo.max(1));
        let found = crate::dupes::find(files, min);
        let mut items = Vec::new();
        let mut copies = 0;
        let mut waste = 0u64;
        for (n, g) in found.groups.iter().enumerate() {
            copies += g.paths.len();
            waste += g.size * (g.paths.len() as u64 - 1);
            if items.len() >= 5000 {
                continue;
            }
            // Group number marked, then the folder, so copies can be told apart.
            let tag = format!("#{}", n + 1);
            for p in &g.paths {
                let path = std::path::Path::new(p);
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let dir = path.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
                let modified = std::fs::metadata(p).ok().map(|m| crate::index::mtime_ms(&m)).filter(|&t| t != 0);
                let snippet = Some((format!("{tag} · {dir}"), vec![0..tag.len()]));
                items.push(Item {
                    cat: crate::category::of_name(&name),
                    name,
                    dir,
                    path: p.clone(),
                    is_dir: false,
                    group: Group::Files,
                    size: Some(g.size),
                    modified,
                    snippet,
                    reason: Reason::Name,
                });
            }
        }
        let errors = q.errors.clone();
        let mut note = format!("{} {} {} file · {} {}", found.groups.len(), crate::i18n::tr("gruppi,"), copies, crate::app::human_size(waste), crate::i18n::tr("recuperabili"));
        if found.partial {
            note.push_str(crate::i18n::tr(" (parziale: restringi la ricerca)"));
        }
        Results {
            total: items.len(),
            group_counts: [0, items.len(), 0, 0],
            items,
            took_ms: t0.elapsed().as_secs_f64() * 1000.0,
            fuzzy: false,
            exact: 0,
            errors,
            note: Some(note),
            hidden: 0,
        }
    }

    /// Content matches not already listed among the name matches.
    fn content_items(&self, q: &Query, shown: &mut [Item], cats: &[u8]) -> Vec<Item> {
        let Some(c) = &self.content else { return Vec::new() };
        let hits = c.search(&q.words, 60);
        // Listed by name and matching inside too: show the sentence as well.
        let mut inside: std::collections::HashMap<&str, &crate::content::Hit> = std::collections::HashMap::new();
        for h in &hits {
            inside.insert(h.path.as_str(), h);
        }
        for it in shown.iter_mut() {
            if let Some(h) = inside.get(it.path.as_str()) {
                it.snippet = Some((h.snippet.replace(['\n', '\r', '\t'], " "), h.highlights.clone()));
                it.reason = Reason::NameAndText;
            }
        }
        let seen: std::collections::HashSet<&str> = shown.iter().map(|i| i.path.as_str()).collect();
        hits.into_iter()
            .filter(|h| !seen.contains(h.path.as_str()))
            .filter(|h| q.only.as_ref().is_none_or(|(_, paths)| paths.contains(&h.path.to_lowercase())))
            .filter_map(|h| {
                let p = std::path::Path::new(&h.path);
                let name = p.file_name()?.to_string_lossy().into_owned();
                let c = crate::category::of_name(&name);
                if !cats.is_empty() && !cats.contains(&c) {
                    return None;
                }
                let meta = std::fs::metadata(p).ok()?; // skip files deleted since indexing
                Some(Item {
                    dir: p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
                    name,
                    is_dir: false,
                    cat: c,
                    group: Group::Content,
                    size: Some(meta.len()),
                    modified: Some(crate::index::mtime_ms(&meta)).filter(|t| *t != 0),
                    snippet: Some((h.snippet.replace(['\n', '\r', '\t'], " "), h.highlights)),
                    reason: Reason::Text,
                    path: h.path,
                })
            })
            .take(40)
            .collect()
    }

    /// Documents close in meaning to `text`, not already listed. Empty while
    /// the query is still being computed (the UI searches again when ready).
    fn meaning_items(&self, text: &str, shown: &[Item], found: &[Item], cats: &[u8]) -> Vec<Item> {
        let Some(hits) = self.semantic.search(text) else { return Vec::new() };
        let seen: std::collections::HashSet<&str> = shown.iter().chain(found).map(|i| i.path.as_str()).collect();
        hits.iter()
            .filter(|h| !seen.contains(h.path.as_str()))
            .filter_map(|h| {
                let p = std::path::Path::new(&h.path);
                let name = p.file_name()?.to_string_lossy().into_owned();
                let c = crate::category::of_name(&name);
                if !cats.is_empty() && !cats.contains(&c) {
                    return None;
                }
                let meta = std::fs::metadata(p).ok()?;
                let body = self.content.as_ref().and_then(|c| c.body(&h.path)).unwrap_or_default();
                let snippet: String = body.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(140).collect();
                Some(Item {
                    dir: p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
                    name,
                    is_dir: false,
                    cat: c,
                    group: Group::Content,
                    size: Some(meta.len()),
                    modified: Some(crate::index::mtime_ms(&meta)).filter(|t| *t != 0),
                    snippet: Some((snippet, Vec::new())),
                    reason: Reason::Meaning,
                    path: h.path.clone(),
                })
            })
            .collect()
    }

    /// Reads new and changed files into the content index, in the background.
    pub fn refresh_content(self: &Arc<Self>) {
        let cfg = self.config();
        let Some(c) = self.content.clone() else { return };
        if !cfg.content || c.is_busy() {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let limits = crate::content::Limits {
                roots: cfg.content_roots(),
                max_file_bytes: cfg.content_max_file_mb as u64 * 1024 * 1024,
                max_total_bytes: cfg.content_max_total_mb as u64 * 1024 * 1024,
                ocr: cfg.content_ocr,
            };
            c.refresh(&me.index, &limits);
            me.refresh_semantic();
        });
    }

    /// Gives new documents a meaning vector (if search by meaning is on).
    /// Files like `target`, best first, with a score 0..1: pictures by
    /// look (AI vectors, or a perceptual hash nearby), documents by content
    /// (shared rare words, and meaning if that is on), anything by a name
    /// that differs only in numbers or dates.
    pub fn similar_to(&self, target: &str, cfg: &Config) -> Vec<(String, f32)> {
        use rayon::prelude::*;
        let mut out: std::collections::HashMap<String, f32> = Default::default();
        let mut add = |p: String, s: f32| {
            if !p.eq_ignore_ascii_case(target) {
                let e = out.entry(p).or_insert(0.0);
                *e = e.max(s);
            }
        };
        let ext = std::path::Path::new(target).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let is_image = crate::category::of_name(&format!("x.{ext}")) == crate::category::IMAGE;
        let ix = self.index.read();
        // Name pattern: "fattura-2026-03.pdf" ~ "Fattura 2025 11.pdf".
        let key = |name: &str| -> String { name.to_lowercase().chars().filter(|c| c.is_alphabetic()).collect() };
        let tname = target.rsplit(['\\', '/']).next().unwrap_or(target);
        let tkey = key(tname);
        let tdir = target.rsplit_once(['\\', '/']).map(|(d, _)| d.to_string()).unwrap_or_default();
        let mut pics_near = Vec::new();
        if tkey.len() >= 4 {
            for (i, e) in ix.entries.iter().enumerate() {
                if e.is_deleted() || e.is_dir() {
                    continue;
                }
                let name = ix.name(e);
                if key(name) == tkey {
                    add(ix.full_path(i as u32), 0.6);
                }
            }
        }
        if is_image {
            if let Some(h) = self.vision.similar(target) {
                for hit in h {
                    add(hit.path, hit.score);
                }
            } else {
                // Perceptual hash of the pictures in the same folder tree.
                for (i, e) in ix.entries.iter().enumerate() {
                    if pics_near.len() >= 3000 {
                        break;
                    }
                    if !e.is_deleted() && e.cat == crate::category::IMAGE {
                        let p = ix.full_path(i as u32);
                        if p.len() > tdir.len() && p[..tdir.len()].eq_ignore_ascii_case(&tdir) {
                            pics_near.push(p);
                        }
                    }
                }
            }
        }
        drop(ix);
        if !pics_near.is_empty() {
            if let Some(th) = crate::vision::dhash(target) {
                let found: Vec<(String, u32)> = pics_near.into_par_iter().filter_map(|p| crate::vision::dhash(&p).map(|h| (p, (h ^ th).count_ones()))).collect();
                for (p, d) in found.into_iter().filter(|(_, d)| *d <= 10) {
                    add(p, 1.0 - d as f32 / 64.0);
                }
            }
        }
        if cfg.content {
            if let Some(c) = &self.content {
                for (k, p) in c.similar(target, 40).into_iter().enumerate() {
                    add(p, 0.9 - k as f32 * 0.01);
                }
            }
            if cfg.semantic {
                for h in self.semantic.similar(target).unwrap_or_default() {
                    add(h.path, h.score);
                }
            }
        }
        let mut v: Vec<(String, f32)> = out.into_iter().collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v.truncate(200);
        v
    }

    /// Gives new and changed pictures a vector for "foto:" searches.
    pub fn refresh_vision(self: &Arc<Self>) {
        let cfg = self.config();
        if !cfg.vision || self.vision.is_busy() || self.vision.state() != crate::vision::State::Ready {
            return;
        }
        let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("SCOVO_ROOT")).or_else(|_| std::env::var("HOME")).unwrap_or_default();
        let roots: Vec<String> = if cfg.content_roots.is_empty() { vec![home] } else { cfg.content_roots.clone() };
        let roots: Vec<String> = roots.into_iter().filter(|r| !r.is_empty()).map(|r| r.to_lowercase()).collect();
        let images: Vec<(String, i64)> = {
            let ix = self.index.read();
            ix.entries
                .iter()
                .enumerate()
                .filter(|(i, e)| !e.is_deleted() && e.cat == crate::category::IMAGE && ix.meta[*i].size >= 20_000)
                .map(|(i, _)| (ix.full_path(i as u32), ix.meta[i].mtime))
                .filter(|(p, _)| {
                    let low = p.to_lowercase();
                    roots.iter().any(|r| low.starts_with(r.as_str())) && !["\\appdata\\", "\\windows\\", "\\program files", "\\node_modules\\", "\\.git\\", "$recycle.bin"].iter().any(|x| low.contains(x))
                })
                .collect()
        };
        let v = self.vision.clone();
        std::thread::spawn(move || {
            // Cloud files that are only online would be downloaded: skip them.
            let images = images.into_iter().filter(|(p, _)| !crate::cloud::online_only(std::path::Path::new(p))).collect();
            v.refresh(images)
        });
    }

    pub fn refresh_semantic(self: &Arc<Self>) {
        let cfg = self.config();
        let Some(c) = self.content.clone() else { return };
        if !cfg.content || !cfg.semantic || c.is_busy() || self.semantic.is_busy() {
            return;
        }
        let s = self.semantic.clone();
        std::thread::spawn(move || s.refresh(&c));
    }

    /// (Re)builds the whole index in the background. `notify` is called
    /// when indexing finishes.
    /// Checks a sample of the index against the disk; rebuilds if it is off.
    pub fn health_check(self: &Arc<Self>) -> crate::health::Report {
        let mut r = {
            let ix = self.index.read();
            crate::health::check(&ix, 400, |p| std::fs::symlink_metadata(p).is_ok())
        };
        if !self.status.lock().indexing && crate::health::needs_rebuild(&r) {
            crate::log::error(&format!("index health: {}/{} missing, {:.0}% deleted markers: rebuilding", r.missing, r.checked, r.dead_share * 100.0));
            r.repaired = true;
            self.rebuild(|_| {});
        }
        *self.health.lock() = Some(r.clone());
        r
    }

    pub fn rebuild(self: &Arc<Self>, notify: impl Fn(Status) + Send + 'static) {
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.status.lock().indexing = true;
        let me = self.clone();
        std::thread::spawn(move || {
            let t0 = Instant::now();
            let cfg = me.config();
            // First start: show the index saved last time right away; the
            // fresh scan below replaces it a few seconds later.
            if me.index.read().len() == 0 {
                if let Some(saved) = Index::load(&snapshot_path(), snapshot_key(&cfg)) {
                    let mut st = me.status.lock();
                    st.count = saved.len();
                    st.meta_ready = true;
                    *me.index.write() = saved;
                    let st = st.clone();
                    notify(st);
                }
            }
            let (mut ix, mut st, monitors) = build_index(&cfg);
            ix.apply_excludes(|ix, i| cfg.is_excluded(ix.name(&ix.entries[i as usize]), || ix.full_path(i)));
            ix.shrink();
            st.elapsed_ms = t0.elapsed().as_millis() as u64;
            st.count = ix.len();
            if me.generation.load(Ordering::SeqCst) != gen {
                return;
            }
            st.meta_ready = ix.entries.iter().zip(&ix.meta).all(|(e, m)| e.is_deleted() || e.is_dir() || m.mtime != 0);
            *me.index.write() = ix;
            *me.status.lock() = st.clone();
            notify(st);
            start_monitors(&me, gen, monitors);
            refresh_saved_roots(&me, gen);
            watch_walked_roots(&me, gen);
            if !me.status.lock().meta_ready {
                load_metadata(&me, gen);
            }
            if me.generation() == gen {
                me.save_snapshot();
                me.refresh_content();
            }
        });
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Saves the current index for a fast next start.
    fn save_snapshot(&self) {
        let key = snapshot_key(&self.config());
        let changes = self.changes.load(Ordering::Relaxed);
        let t0 = Instant::now();
        let res = {
            let ix = self.index.read();
            ix.save(&snapshot_path(), key)
        };
        match res {
            Ok(()) => {
                self.saved_changes.store(changes, Ordering::Relaxed);
                if cfg!(debug_assertions) {
                    eprintln!("[scovo] index saved in {} ms", t0.elapsed().as_millis());
                }
            }
            Err(e) => crate::log::error(&format!("cannot save index: {e}")),
        }
    }
}

fn snapshot_path() -> std::path::PathBuf {
    let dir = Config::machine_dir();
    let _ = std::fs::create_dir_all(&dir);
    dir.join("index.bin")
}

/// Identifies what the index covers; a saved index for other settings is not used.
fn snapshot_key(cfg: &Config) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    cfg.all_drives.hash(&mut h);
    for l in cfg.locations.iter().filter(|l| l.enabled) {
        l.path.hash(&mut h);
    }
    cfg.exclude.hash(&mut h);
    h.finish()
}

/// Reads size and date of every file whose values are still unknown (NTFS
/// fast path), in the background, in slices so searches never wait long.
fn load_metadata(engine: &Arc<Engine>, gen: u64) {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build();
    let Ok(pool) = pool else { return };
    let total = engine.index.read().entries.len();
    let chunk = 20_000;
    let mut start = 0;
    while start < total {
        if engine.generation() != gen {
            return;
        }
        let end = (start + chunk).min(total);
        let todo: Vec<(u32, String)> = {
            let ix = engine.index.read();
            (start..end)
                .filter(|&i| {
                    let e = &ix.entries[i];
                    !e.is_deleted() && !e.is_dir() && ix.meta[i].mtime == 0
                })
                .map(|i| (i as u32, ix.full_path(i as u32)))
                .collect()
        };
        let found: Vec<(u32, u64, i64)> = pool.install(|| {
            todo.par_iter()
                .filter_map(|(i, p)| std::fs::symlink_metadata(p).ok().map(|m| (*i, m.len(), crate::index::mtime_ms(&m).max(1))))
                .collect()
        });
        {
            let mut ix = engine.index.write();
            for (i, size, mtime) in found {
                if let Some(m) = ix.meta.get_mut(i as usize) {
                    *m = crate::index::Meta { size, mtime };
                }
            }
        }
        start = end;
    }
    if engine.generation() == gen {
        engine.status.lock().meta_ready = true;
    }
}

/// `\\server\share` or a drive letter mapped to one.
pub fn is_network(path: &str) -> bool {
    if path.starts_with("\\\\") || path.starts_with("//") {
        return true;
    }
    #[cfg(windows)]
    {
        let b = path.as_bytes();
        if b.len() >= 2 && b[1] == b':' {
            use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
            let root: Vec<u16> = format!("{}:\\", b[0] as char).encode_utf16().chain([0]).collect();
            // DRIVE_REMOTE
            return unsafe { GetDriveTypeW(root.as_ptr()) } == 4;
        }
    }
    false
}

/// Network shares shown from their saved list: read them again now, then
/// every 10 minutes (change notifications over the network are not
/// reliable), keeping the saved list up to date for next time.
fn refresh_saved_roots(engine: &Arc<Engine>, gen: u64) {
    let roots: Vec<RootInfo> = engine.status.lock().roots.iter().filter(|r| r.mode == "saved").cloned().collect();
    if roots.is_empty() {
        return;
    }
    let engine = engine.clone();
    std::thread::spawn(move || {
        while engine.generation() == gen {
            for r in &roots {
                if !std::path::Path::new(&r.path).is_dir() {
                    continue; // not reachable now: keep the saved list
                }
                let cfg = engine.config();
                let recs = walk_records(&r.path, r.tag, &cfg);
                if engine.generation() != gen {
                    return;
                }
                if recs.is_empty() {
                    continue;
                }
                crate::offline::save(&r.path, r.tag, recs.clone());
                let mut ix = engine.index.write();
                ix.replace_root(r.slot, r.tag, recs);
                ix.apply_excludes(|ix, i| cfg.is_excluded(ix.name(&ix.entries[i as usize]), || ix.full_path(i)));
                let count = ix.len();
                drop(ix);
                let mut st = engine.status.lock();
                st.count = count;
                if let Some(x) = st.roots.iter_mut().find(|x| x.slot == r.slot) {
                    x.mode = "saved";
                }
                drop(st);
                engine.changes.fetch_add(1, Ordering::Relaxed);
            }
            for _ in 0..600 {
                if engine.generation() != gen {
                    return;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    });
}

/// Roots read by a folder walk (exFAT/FAT sticks, network shares, plain
/// folders) have no change journal: watch them with the system's folder
/// notifications and walk again only the root that changed, 2 s after the
/// last change.
fn watch_walked_roots(engine: &Arc<Engine>, gen: u64) {
    use notify::{RecursiveMode, Watcher};
    let roots: Vec<RootInfo> = engine.status.lock().roots.iter().filter(|r| r.mode == "scan").cloned().collect();
    if roots.is_empty() {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel::<u8>();
    let mut watchers = Vec::new();
    let mut watched = Vec::new();
    for r in &roots {
        let tx = tx.clone();
        let slot = r.slot;
        let w = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
            if ev.is_ok_and(|e| !matches!(e.kind, notify::EventKind::Access(_))) {
                let _ = tx.send(slot);
            }
        });
        let Ok(mut w) = w else { continue };
        if w.watch(std::path::Path::new(&r.path), RecursiveMode::Recursive).is_ok() {
            watchers.push(w);
            watched.push(r.slot);
        }
    }
    if watched.is_empty() {
        return;
    }
    {
        let mut st = engine.status.lock();
        for r in st.roots.iter_mut().filter(|r| watched.contains(&r.slot)) {
            r.mode = "watch";
        }
        st.live = st.roots.iter().all(|r| matches!(r.mode, "mft" | "watch" | "offline")) && st.roots.iter().any(|r| r.mode != "offline");
    }
    let engine = engine.clone();
    std::thread::spawn(move || {
        let _keep = watchers;
        let mut dirty: std::collections::HashSet<u8> = Default::default();
        while engine.generation() == gen {
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(slot) => {
                    dirty.insert(slot);
                    continue; // wait for 2 s of quiet
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => break,
            }
            if dirty.is_empty() || engine.status.lock().indexing {
                continue;
            }
            let cfg = engine.config();
            for slot in dirty.drain() {
                let Some(r) = roots.iter().find(|r| r.slot == slot) else { continue };
                let recs = walk_records(&r.path, r.tag, &cfg);
                if engine.generation() != gen {
                    return;
                }
                let mut ix = engine.index.write();
                ix.replace_root(slot, r.tag, recs);
                ix.apply_excludes(|ix, i| cfg.is_excluded(ix.name(&ix.entries[i as usize]), || ix.full_path(i)));
                let count = ix.len();
                drop(ix);
                engine.status.lock().count = count;
            }
            engine.changes.fetch_add(1, Ordering::Relaxed);
            if !engine.status.lock().meta_ready {
                load_metadata(&engine, gen);
            }
            engine.refresh_content();
        }
    });
}

/// Rebuilds periodically when some roots cannot be followed live.
fn spawn_rescan_timer(engine: Arc<Engine>) {
    std::thread::spawn(move || {
        let mut last = Instant::now();
        let mut last_save = Instant::now();
        let started = Instant::now();
        let mut last_health: Option<Instant> = None;
        let mut last_vision: Option<Instant> = None;
        let mut watched_at: Option<u64> = None;
        loop {
            std::thread::sleep(Duration::from_secs(30));
            // Watched searches: look again when the index changed.
            let changes = engine.changes.load(Ordering::Relaxed);
            let ready = { let st = engine.status.lock(); !st.indexing && st.count > 0 };
            if ready && watched_at != Some(changes) && !crate::watched::list().is_empty() {
                watched_at = Some(changes);
                let found = crate::watched::check(|q| engine.search(q, &[], 2000).items.into_iter().filter(|i| !i.is_dir).map(|i| i.path).collect());
                for (q, paths) in found {
                    let first = paths[0].rsplit(['\\', '/']).next().unwrap_or("").to_string();
                    let title = format!("{} {} «{q}»", paths.len(), crate::i18n::tr(if paths.len() == 1 { "file nuovo per" } else { "file nuovi per" }));
                    crate::platform::notify(&title, &first);
                }
            }
            // Pictures for "foto:": new ones every 20 minutes.
            if last_vision.is_none_or(|t: Instant| t.elapsed() > Duration::from_secs(1200)) && !engine.status.lock().indexing && engine.status.lock().count > 0 {
                last_vision = Some(Instant::now());
                engine.refresh_vision();
            }
            // Health: 3 minutes after start, then every 6 hours.
            let due = match last_health {
                None => started.elapsed() > Duration::from_secs(180),
                Some(t) => t.elapsed() > Duration::from_secs(6 * 3600),
            };
            if due && !engine.status.lock().indexing {
                last_health = Some(Instant::now());
                engine.health_check();
            }
            // Keep the saved index fresh: at most every 10 minutes, only if
            // files changed meanwhile.
            let st = engine.status.lock().clone();
            if !st.indexing
                && engine.changes.load(Ordering::Relaxed) != engine.saved_changes.load(Ordering::Relaxed)
                && last_save.elapsed() > Duration::from_secs(600)
            {
                last_save = Instant::now();
                engine.save_snapshot();
            }
            let minutes = engine.config.read().rescan_minutes;
            let st = engine.status.lock().clone();
            if minutes == 0 || st.indexing || last.elapsed() < Duration::from_secs(minutes as u64 * 60) {
                continue;
            }
            last = Instant::now();
            if st.live {
                // Names are already current; just pick up changed contents.
                engine.refresh_content();
            } else {
                engine.rebuild(|_| {}); // refreshes contents when done
            }
        }
    });
}

/// A place to index, resolved from the settings.
#[derive(Debug, PartialEq)]
enum Root {
    Drive(char),
    Folder(String),
}

fn drive_of(path: &str) -> Option<char> {
    let b = path.as_bytes();
    (b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic()).then(|| (b[0] as char).to_ascii_uppercase())
}

fn is_drive_root(path: &str) -> bool {
    drive_of(path).is_some() && path.trim_end_matches(['\\', '/']).len() == 2
}

/// Works out which drives and folders to index, dropping folders that a
/// listed drive already covers.
fn plan_roots(cfg: &Config, local_drives: &[char]) -> Vec<Root> {
    let mut drives: Vec<char> = if cfg.all_drives { local_drives.to_vec() } else { Vec::new() };
    let mut folders = Vec::new();
    for loc in cfg.locations.iter().filter(|l| l.enabled) {
        let p = loc.path.trim();
        if p.is_empty() {
            continue;
        }
        if is_drive_root(p) {
            let d = drive_of(p).unwrap();
            if !drives.contains(&d) {
                drives.push(d);
            }
        } else {
            folders.push(p.trim_end_matches(['\\', '/']).to_string());
        }
    }
    let mut out: Vec<Root> = drives.iter().map(|d| Root::Drive(*d)).collect();
    folders.sort_by_key(|f| f.len());
    let mut kept: Vec<String> = Vec::new();
    for f in folders {
        let covered_by_drive = drive_of(&f).is_some_and(|d| drives.contains(&d));
        let covered_by_folder = kept.iter().any(|k| {
            let k = k.to_lowercase();
            let fl = f.to_lowercase();
            fl == k || fl.starts_with(&format!("{k}\\")) || fl.starts_with(&format!("{k}/"))
        });
        if !covered_by_drive && !covered_by_folder {
            kept.push(f);
        }
    }
    out.extend(kept.into_iter().map(Root::Folder));
    out
}

fn walk_records(root: &str, tag: u64, cfg: &Config) -> Vec<Record> {
    let names: Vec<String> = cfg.exclude.iter().filter(|x| !x.contains(['\\', '/'])).map(|x| x.to_lowercase()).collect();
    let skip = move |name: &str| names.iter().any(|n| n.eq_ignore_ascii_case(name));
    let mut recs = crate::walk::scan_with(root, &skip);
    for r in &mut recs {
        r.id |= tag;
        r.parent_id |= tag;
    }
    recs
}

fn folder_tag(n: usize) -> u64 {
    (32 + n as u64) << 48
}

#[cfg(windows)]
type Monitors = Vec<(u8, crate::mft::Volume)>;
#[cfg(not(windows))]
type Monitors = ();

#[cfg(windows)]
fn build_index(cfg: &Config) -> (Index, Status, Monitors) {
    use crate::mft::{self, OpenError, Volume};

    enum Source {
        Mft(Volume, Vec<Record>),
        Walk(Vec<Record>),
        Offline,
        /// A network share's list from last time, read again in the background.
        Saved(u64, Vec<Record>),
    }

    crate::elevate::configure(cfg.fast_index, cfg.fast_index_task);
    let drives = mft::drives();
    let local: Vec<char> = drives.iter().map(|d| d.letter).collect();
    let roots = plan_roots(cfg, &local);

    let results: Vec<(String, Source, u64, bool)> = roots
        .par_iter()
        .enumerate()
        .map(|(n, root)| match root {
            Root::Drive(letter) => {
                let path = format!("{letter}:\\");
                let ntfs = drives.iter().any(|d| d.letter == *letter && d.ntfs);
                let mut denied = false;
                if ntfs {
                    match Volume::open(*letter) {
                        Ok(mut v) => {
                            let recs = v.enumerate();
                            return (path, Source::Mft(v, recs), mft::root_id(*letter), false);
                        }
                        Err(OpenError::AccessDenied) => denied = true,
                        Err(OpenError::Other) => {}
                    }
                }
                if is_network(&path) {
                    if let Some((rid, recs)) = crate::offline::load(&path) {
                        return (path, Source::Saved(rid, recs), rid, denied);
                    }
                }
                if !std::path::Path::new(&path).exists() {
                    return (path, Source::Offline, 0, denied);
                }
                let tag = mft::tag(*letter);
                (path.clone(), Source::Walk(walk_records(&path, tag, cfg)), tag, denied)
            }
            Root::Folder(path) => {
                // Network shares: the list saved last time right away, so
                // typing finds files at once; the share is read again after.
                if is_network(path) {
                    if let Some((rid, recs)) = crate::offline::load(path) {
                        return (path.clone(), Source::Saved(rid, recs), rid, false);
                    }
                }
                if !std::path::Path::new(path).is_dir() {
                    return (path.clone(), Source::Offline, 0, false);
                }
                let tag = folder_tag(n);
                (path.clone(), Source::Walk(walk_records(path, tag, cfg)), tag, false)
            }
        })
        .collect();

    let mut ix = Index::new();
    let mut st = Status::default();
    let mut volumes = Vec::new();
    let mut all_live = true;
    for (path, src, root_id, denied) in results {
        st.needs_admin |= denied;
        let before = ix.len();
        let slot = ix.add_root(path.clone());
        let mode = match src {
            Source::Mft(v, recs) => {
                if crate::offline::worth_keeping(&path) {
                    crate::offline::save(&path, root_id, recs.clone());
                }
                ix.add_records(slot, root_id, recs);
                volumes.push((slot, v));
                "mft"
            }
            Source::Walk(recs) => {
                all_live = false;
                if crate::offline::worth_keeping(&path) {
                    crate::offline::save(&path, root_id, recs.clone());
                }
                ix.add_records(slot, root_id, recs);
                "scan"
            }
            Source::Saved(rid, recs) => {
                all_live = false;
                ix.add_records(slot, rid, recs);
                "saved"
            }
            Source::Offline => {
                // Not connected: the list from last time, marked offline.
                if let Some((rid, recs)) = crate::offline::load(&path) {
                    ix.add_records(slot, rid, recs);
                }
                "offline"
            }
        };
        st.roots.push(RootInfo { path, mode, count: ix.len() - before, slot, tag: root_id });
    }
    st.live = all_live && !volumes.is_empty();
    (ix, st, volumes)
}

#[cfg(windows)]
fn start_monitors(engine: &Arc<Engine>, gen: u64, monitors: Monitors) {
    for (slot, vol) in monitors {
        spawn_monitor(engine.clone(), gen, slot, vol);
    }
}

#[cfg(windows)]
fn spawn_monitor(engine: Arc<Engine>, gen: u64, slot: u8, mut vol: crate::mft::Volume) {
    use crate::mft::{root_id, Change};
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 256 * 1024];
        let root = root_id(vol.letter);
        while engine.generation() == gen {
            let Some(changes) = vol.wait_changes(&mut buf) else {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            };
            if changes.is_empty() || engine.generation() != gen {
                continue;
            }
            let mut touched = Vec::new();
            {
                let mut ix = engine.index.write();
                for c in changes {
                    match c {
                        Change::Upsert(r) => {
                            let id = r.id;
                            ix.upsert(slot, root, r);
                            touched.push(id);
                        }
                        Change::Remove(id) => ix.remove(id),
                    }
                }
            }
            // Size and date of new or renamed files.
            let paths: Vec<(u32, String)> = {
                let ix = engine.index.read();
                touched.iter().filter_map(|id| ix.lookup(*id)).map(|i| (i, ix.full_path(i))).collect()
            };
            if engine.config.read().guard {
                crate::guard::observe(&paths.iter().map(|(_, p)| p.clone()).collect::<Vec<_>>());
            }
            let metas: Vec<(u32, crate::index::Meta)> = paths
                .into_iter()
                .filter_map(|(i, p)| {
                    std::fs::symlink_metadata(p).ok().map(|m| {
                        (i, crate::index::Meta { size: m.len(), mtime: crate::index::mtime_ms(&m).max(1) })
                    })
                })
                .collect();
            let mut ix = engine.index.write();
            for (i, m) in metas {
                ix.meta[i as usize] = m;
            }
            engine.changes.fetch_add(1, Ordering::Relaxed);
        }
    });
}

/// Development build on Linux/macOS: walk $SCOVO_ROOT (or $HOME) plus any
/// configured folders.
#[cfg(not(windows))]
fn build_index(cfg: &Config) -> (Index, Status, Monitors) {
    let home = std::env::var("SCOVO_ROOT").or_else(|_| std::env::var("HOME")).unwrap_or_else(|_| "/".into());
    let mut cfg = cfg.clone();
    cfg.locations.insert(0, crate::config::Location { path: home, enabled: true });
    let roots = plan_roots(&cfg, &[]);
    let mut ix = Index::new();
    let mut st = Status::default();
    for (n, root) in roots.iter().enumerate() {
        let Root::Folder(path) = root else { continue };
        let before = ix.len();
        let slot = ix.add_root(path.clone());
        let tag = folder_tag(n);
        let mode = if std::path::Path::new(path).is_dir() {
            let recs = walk_records(path, tag, &cfg);
            if n > 0 {
                crate::offline::save(path, tag, recs.clone());
            }
            ix.add_records(slot, tag, recs);
            "scan"
        } else {
            if let Some((rid, recs)) = crate::offline::load(path) {
                ix.add_records(slot, rid, recs);
            }
            "offline"
        };
        st.roots.push(RootInfo { path: path.clone(), mode, count: ix.len() - before, slot, tag });
    }
    (ix, st, ())
}

#[cfg(not(windows))]
fn start_monitors(_: &Arc<Engine>, _: u64, _: Monitors) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Location;

    #[test]
    fn plans_roots_without_duplicates() {
        let mut cfg = Config::default();
        let loc = |p: &str| Location { path: p.into(), enabled: true };
        cfg.locations = vec![loc("C:\\Users\\Dima"), loc("\\\\nas\\foto"), loc("\\\\nas\\foto\\2026"), loc("E:\\"), loc("")];
        assert_eq!(
            plan_roots(&cfg, &['C', 'D']),
            [Root::Drive('C'), Root::Drive('D'), Root::Drive('E'), Root::Folder("\\\\nas\\foto".into())]
        );
        cfg.all_drives = false;
        assert_eq!(
            plan_roots(&cfg, &['C', 'D']),
            [Root::Drive('E'), Root::Folder("\\\\nas\\foto".into()), Root::Folder("C:\\Users\\Dima".into())]
        );
    }
}

/// One list ordered by relevance: files opened before after this search
/// first, then files that match by name and inside, then the rest. Without
/// groups, text-only and meaning matches are mixed in (one every three rows)
/// instead of waiting at the bottom.
pub fn rank_together(items: &mut Vec<Item>, chosen: &[(String, f64)], grouped: bool) {
    let pos = |it: &Item| chosen.iter().position(|(p, _)| p.eq_ignore_ascii_case(&it.path));
    let mut picked: Vec<(usize, Item)> = Vec::new();
    let mut rest = Vec::with_capacity(items.len());
    for it in items.drain(..) {
        match pos(&it) {
            Some(k) => picked.push((k, it)),
            None => rest.push(it),
        }
    }
    picked.sort_by_key(|(k, _)| *k);
    for (_, it) in &mut picked {
        it.reason = Reason::Chosen;
    }
    if grouped {
        // Keep the groups in their order; a chosen file goes first in its own.
        for (_, it) in picked.into_iter().rev() {
            let at = rest.iter().position(|r| r.group == it.group).unwrap_or(rest.len());
            rest.insert(at, it);
        }
        *items = rest;
        return;
    }
    let (names, texts): (Vec<Item>, Vec<Item>) = rest.into_iter().partition(|it| matches!(it.reason, Reason::Name | Reason::NameAndText));
    let (mut both, names): (Vec<Item>, Vec<Item>) = names.into_iter().partition(|it| it.reason == Reason::NameAndText);
    let mut out: Vec<Item> = picked.into_iter().map(|(_, it)| it).collect();
    out.append(&mut both);
    let mut texts = texts.into_iter();
    for (k, it) in names.into_iter().enumerate() {
        out.push(it);
        if k % 2 == 1 {
            out.extend(texts.next());
        }
    }
    out.extend(texts);
    *items = out;
}

#[cfg(test)]
mod rank_tests {
    use super::*;

    fn item(path: &str, reason: Reason, group: Group) -> Item {
        Item { name: path.into(), dir: String::new(), path: path.into(), is_dir: false, cat: 0, group, size: None, modified: None, snippet: None, reason }
    }

    #[test]
    fn chosen_first_then_both_then_mixed() {
        let mut v = vec![
            item("a", Reason::Name, Group::Files),
            item("b", Reason::Name, Group::Files),
            item("c", Reason::NameAndText, Group::Files),
            item("d", Reason::Name, Group::Files),
            item("t1", Reason::Text, Group::Content),
            item("t2", Reason::Text, Group::Content),
        ];
        rank_together(&mut v, &[("D".into(), 2.0)], false);
        let order: Vec<&str> = v.iter().map(|i| i.path.as_str()).collect();
        assert_eq!(order, vec!["d", "c", "a", "b", "t1", "t2"]);
        assert_eq!(v[0].reason, Reason::Chosen);
    }

    #[test]
    fn groups_keep_their_order() {
        let mut v = vec![item("f", Reason::Name, Group::Folders), item("a", Reason::Name, Group::Files), item("b", Reason::Name, Group::Files)];
        rank_together(&mut v, &[("b".into(), 1.0)], true);
        let order: Vec<&str> = v.iter().map(|i| i.path.as_str()).collect();
        assert_eq!(order, vec!["f", "b", "a"]);
    }
}
