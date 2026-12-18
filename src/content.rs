//! Full-text index of file contents (Tantivy, BM25 ranking), kept on disk
//! next to the settings. Built in the background from the file name index
//! and refreshed incrementally: only new or changed files are read again.

use crate::extract;
use crate::index::Index as NameIndex;
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tantivy::collector::{DocSetCollector, TopDocs};
use tantivy::query::{AllQuery, QueryParser};
use tantivy::schema::{Field, IndexRecordOption, Schema, TextFieldIndexing, TextOptions, Value, FAST, INDEXED, STORED, STRING};
use tantivy::snippet::SnippetGenerator;
use tantivy::tokenizer::{AsciiFoldingFilter, LowerCaser, RemoveLongFilter, SimpleTokenizer, TextAnalyzer};
use tantivy::{doc, Index, IndexReader, ReloadPolicy, TantivyDocument, Term};

const TOKENIZER: &str = "scovo";

pub struct Hit {
    pub path: String,
    /// Text around the match, and byte ranges of the matched words in it.
    pub snippet: String,
    pub highlights: Vec<std::ops::Range<usize>>,
}

#[derive(Clone, Copy)]
struct Fields {
    path: Field,
    body: Field,
    mtime: Field,
    /// File properties (see `metadata`), each searchable on its own.
    people: Field,
    title: Field,
    camera: Field,
    duration: Field,
    gps: Field,
}

/// `autore:`, `fotocamera:`, `titolo:`, `durata:`, `gps:` in the query.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct MetaFilter {
    pub people: Vec<String>,
    pub title: Vec<String>,
    pub camera: Vec<String>,
    pub duration: Option<(u64, u64)>,
    pub gps: bool,
}

impl MetaFilter {
    pub fn is_empty(&self) -> bool {
        *self == MetaFilter::default()
    }
}

pub struct Content {
    index: Index,
    reader: IndexReader,
    fields: Fields,
    busy: AtomicBool,
    /// Files read so far in the current pass, and files to read.
    pub done: AtomicUsize,
    pub todo: AtomicUsize,
    /// Bumped after each commit, so the UI can refresh its results.
    pub commits: AtomicUsize,
    /// Files actually read (new or changed) in the current pass.
    pub read: AtomicUsize,
    stop: AtomicBool,
    writer_lock: Mutex<()>,
    /// Where the index lives (for the readers' version mark).
    dir: PathBuf,
    /// Files read by an older reader that must be read again (HTML, RTF,
    /// Markdown and e-books became plain text in readers version 2).
    reread: AtomicBool,
    last_error: RwLock<Option<String>>,
}

pub struct Limits {
    pub roots: Vec<String>,
    pub max_file_bytes: u64,
    pub max_total_bytes: u64,
    /// Read images and scanned PDFs with OCR.
    pub ocr: bool,
}

fn schema() -> (Schema, Fields) {
    let mut sb = Schema::builder();
    let path = sb.add_text_field("path", STRING | STORED);
    let text = TextOptions::default()
        .set_indexing_options(TextFieldIndexing::default().set_tokenizer(TOKENIZER).set_index_option(IndexRecordOption::WithFreqsAndPositions))
        .set_stored();
    let body = sb.add_text_field("body", text);
    let mtime = sb.add_i64_field("mtime", INDEXED | STORED | FAST);
    let short = TextOptions::default()
        .set_indexing_options(TextFieldIndexing::default().set_tokenizer(TOKENIZER).set_index_option(IndexRecordOption::WithFreqsAndPositions));
    let people = sb.add_text_field("people", short.clone());
    let title = sb.add_text_field("title", short.clone());
    let camera = sb.add_text_field("camera", short);
    let duration = sb.add_u64_field("duration", INDEXED | FAST);
    let gps = sb.add_u64_field("gps", INDEXED);
    (sb.build(), Fields { path, body, mtime, people, title, camera, duration, gps })
}

/// Bumped when a reader changes what text it gives, so those files are read again.
const READERS_VERSION: &str = "2";
const READERS_FILE: &str = "readers.ver";

/// Files whose reader changed in `READERS_VERSION`.
fn reread_ext(path: &str) -> bool {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "html" | "htm" | "xhtml" | "rtf" | "md" | "markdown" | "epub")
}

impl Content {
    pub fn open(dir: PathBuf) -> tantivy::Result<Arc<Self>> {
        std::fs::create_dir_all(&dir)?;
        let (schema, fields) = schema();
        let mmap = tantivy::directory::MmapDirectory::open(&dir)?;
        let index = match Index::open_or_create(mmap, schema.clone()) {
            Ok(i) => i,
            Err(_) => {
                // Unreadable or older format: start over.
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&dir)?;
                Index::create_in_dir(&dir, schema)?
            }
        };
        // Lowercase and fold accents, so "citta" also finds "città".
        let analyzer = TextAnalyzer::builder(SimpleTokenizer::default())
            .filter(RemoveLongFilter::limit(40))
            .filter(LowerCaser)
            .filter(AsciiFoldingFilter)
            .build();
        index.tokenizers().register(TOKENIZER, analyzer);
        let reader = index.reader_builder().reload_policy(ReloadPolicy::OnCommitWithDelay).try_into()?;
        Ok(Arc::new(Content {
            index,
            reader,
            fields,
            busy: AtomicBool::new(false),
            done: AtomicUsize::new(0),
            todo: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            commits: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
            writer_lock: Mutex::new(()),
            reread: AtomicBool::new(std::fs::read_to_string(dir.join(READERS_FILE)).ok().as_deref().map(str::trim) != Some(READERS_VERSION)),
            dir,
            last_error: RwLock::new(None),
        }))
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed)
    }

    pub fn doc_count(&self) -> u64 {
        self.reader.searcher().num_docs()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Searches file contents; every word must appear (accents ignored).
    pub fn search(&self, words: &[String], limit: usize) -> Vec<Hit> {
        if words.is_empty() {
            return Vec::new();
        }
        let searcher = self.reader.searcher();
        let mut qp = QueryParser::for_index(&self.index, vec![self.fields.body]);
        qp.set_conjunction_by_default();
        // Quote each word/phrase so user text is never parsed as syntax.
        let q: Vec<String> = words.iter().map(|w| format!("\"{}\"", w.replace('"', " "))).collect();
        let (query, _) = qp.parse_query_lenient(&q.join(" "));
        let Ok(top) = searcher.search(&query, &TopDocs::with_limit(limit).order_by_score()) else { return Vec::new() };
        let mut gen = SnippetGenerator::create(&searcher, &*query, self.fields.body).ok();
        if let Some(g) = &mut gen {
            g.set_max_num_chars(140);
        }
        top.into_iter()
            .filter_map(|(_, addr)| {
                let d: TantivyDocument = searcher.doc(addr).ok()?;
                let path = d.get_first(self.fields.path)?.as_str()?.to_string();
                let (snippet, highlights) = match &gen {
                    Some(g) => {
                        let s = g.snippet_from_doc(&d);
                        (s.fragment().to_string(), s.highlighted().to_vec())
                    }
                    None => (String::new(), Vec::new()),
                };
                Some(Hit { path, snippet, highlights })
            })
            .collect()
    }

    /// Paths of the files whose properties match every part of `f`.
    pub fn meta_paths(&self, f: &MetaFilter, limit: usize) -> std::collections::HashSet<String> {
        use std::ops::Bound;
        use tantivy::query::{BooleanQuery, Occur, Query, RangeQuery, TermQuery};
        let searcher = self.reader.searcher();
        let mut parts: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        let mut text = |field: Field, values: &[String]| {
            for v in values {
                let mut qp = QueryParser::for_index(&self.index, vec![field]);
                qp.set_conjunction_by_default();
                let (q, _) = qp.parse_query_lenient(&format!("\"{}\"", v.replace('"', " ")));
                parts.push((Occur::Must, q));
            }
        };
        text(self.fields.people, &f.people);
        text(self.fields.title, &f.title);
        text(self.fields.camera, &f.camera);
        if let Some((lo, hi)) = f.duration {
            let q = RangeQuery::new(Bound::Included(Term::from_field_u64(self.fields.duration, lo)), Bound::Included(Term::from_field_u64(self.fields.duration, hi)));
            parts.push((Occur::Must, Box::new(q)));
        }
        if f.gps {
            parts.push((Occur::Must, Box::new(TermQuery::new(Term::from_field_u64(self.fields.gps, 1), IndexRecordOption::Basic))));
        }
        if parts.is_empty() {
            return Default::default();
        }
        let q = BooleanQuery::new(parts);
        let Ok(top) = searcher.search(&q, &TopDocs::with_limit(limit).order_by_score()) else { return Default::default() };
        top.into_iter()
            .filter_map(|(_, addr)| {
                let d: TantivyDocument = searcher.doc(addr).ok()?;
                Some(d.get_first(self.fields.path)?.as_str()?.to_string())
            })
            .collect()
    }

    /// Paths and modification times already in the index.
    pub fn known(&self) -> HashMap<String, i64> {
        let searcher = self.reader.searcher();
        let Ok(all) = searcher.search(&AllQuery, &DocSetCollector) else { return HashMap::new() };
        all.into_iter()
            .filter_map(|addr| {
                let d: TantivyDocument = searcher.doc(addr).ok()?;
                let p = d.get_first(self.fields.path)?.as_str()?.to_string();
                let m = d.get_first(self.fields.mtime)?.as_i64()?;
                Some((p, m))
            })
            .collect()
    }

    /// Brings the index up to date with the files in `names` under the
    /// configured roots. Runs on the calling thread; call from a background
    /// thread. Returns early if `stop` is called.
    pub fn refresh(&self, names: &RwLock<NameIndex>, limits: &Limits) {
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        self.stop.store(false, Ordering::Relaxed);
        // Even if something panics, the index must not stay "busy" for ever
        // (settings changes wait for it).
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.refresh_inner(names, limits)))
            .unwrap_or_else(|_| Err(tantivy::TantivyError::InternalError("panic while indexing".into())));
        if let Err(e) = result {
            *self.last_error.write() = Some(e.to_string());
            crate::log::error(&format!("content index: {e}"));
        }
        self.busy.store(false, Ordering::SeqCst);
    }

    fn refresh_inner(&self, names: &RwLock<NameIndex>, limits: &Limits) -> tantivy::Result<()> {
        let _guard = self.writer_lock.lock();
        // Candidate files: supported type, under a content root, not too big.
        let roots: Vec<String> = limits.roots.iter().map(|r| r.trim_end_matches(['\\', '/']).to_lowercase()).collect();
        let candidates: Vec<(String, u64, i64)> = {
            let ix = names.read();
            (0..ix.entries.len() as u32)
                .filter_map(|i| {
                    let e = &ix.entries[i as usize];
                    if e.is_deleted() || e.is_dir() {
                        return None;
                    }
                    let name = ix.name(e);
                    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
                    if !extract::supported(&ext, limits.ocr) && !crate::metadata::supported(&ext) {
                        return None;
                    }
                    let m = ix.meta[i as usize];
                    if limits.ocr && crate::ocr::is_image(&ext) && m.mtime != 0 && m.size < crate::ocr::MIN_IMAGE_BYTES {
                        return None;
                    }
                    if m.mtime != 0 && m.size > limits.max_file_bytes {
                        return None;
                    }
                    let path = ix.full_path(i);
                    let low = path.to_lowercase();
                    let inside = roots.iter().any(|r| low.starts_with(r.as_str()) && matches!(low.as_bytes().get(r.len()), Some(b'\\' | b'/')));
                    inside.then_some((path, m.size, m.mtime))
                })
                .collect()
        };

        let mut known = self.known();
        let mut writer = self.index.writer::<TantivyDocument>(64 << 20)?;
        // Forget files that are gone or no longer under a root.
        let keep: std::collections::HashSet<&str> = candidates.iter().map(|(p, _, _)| String::as_str(p)).collect();
        for p in known.keys().filter(|p| !keep.contains(String::as_str(p))) {
            writer.delete_term(Term::from_field_text(self.fields.path, p));
        }
        known.retain(|p, _| keep.contains(String::as_str(p)));

        // Newest files first, so recent documents become searchable soonest.
        let mut todo: Vec<&(String, u64, i64)> = candidates.iter().filter(|(p, _, m)| known.get(p) != Some(m) || *m == 0).collect();
        todo.sort_by_key(|(_, _, m)| std::cmp::Reverse(*m));
        self.todo.store(todo.len(), Ordering::Relaxed);
        self.done.store(0, Ordering::Relaxed);
        self.read.store(0, Ordering::Relaxed);

        let mut total: u64 = 0;
        let mut since_commit = 0;
        crate::throttle::background_thread();
        let mut last_check = std::time::Instant::now() - std::time::Duration::from_secs(60);
        let reread = self.reread.load(Ordering::Relaxed);
        for (path, _, _) in todo {
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            // Every 10 s: step aside on battery or when the PC is busy.
            if last_check.elapsed() > std::time::Duration::from_secs(10) {
                crate::throttle::wait(&self.stop);
                last_check = std::time::Instant::now();
            }
            let p = std::path::Path::new(path);
            let Ok(meta) = std::fs::metadata(p) else { continue };
            if meta.len() > limits.max_file_bytes {
                continue;
            }
            let mtime = crate::index::mtime_ms(&meta);
            if known.get(path) == Some(&mtime) && !(reread && reread_ext(path)) {
                self.done.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            writer.delete_term(Term::from_field_text(self.fields.path, path));
            self.read.fetch_add(1, Ordering::Relaxed);
            let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            // Online-only cloud files stay findable by name; reading them
            // would download them.
            let online = crate::cloud::online_only(p);
            let text = if !online && extract::supported(&ext, limits.ocr) { extract::extract(p, limits.ocr) } else { None };
            let meta = if !online && crate::metadata::supported(&ext) { crate::metadata::read(p) } else { None };
            if text.is_some() || meta.is_some() {
                let mut body = text.unwrap_or_default();
                if let Some(m) = &meta {
                    body.push('\n');
                    body.push_str(&m.text());
                }
                total += body.len() as u64;
                if total > limits.max_total_bytes {
                    crate::log::error("content index: size limit reached, stopping");
                    break;
                }
                let f = self.fields;
                let mut d = doc!(f.path => path.as_str(), f.body => body, f.mtime => mtime);
                if let Some(m) = meta {
                    for person in &m.people {
                        d.add_text(f.people, person);
                    }
                    if let Some(t) = &m.title {
                        d.add_text(f.title, t);
                    }
                    if let Some(c) = &m.camera {
                        d.add_text(f.camera, c);
                    }
                    if let Some(sec) = m.duration_s {
                        d.add_u64(f.duration, sec);
                    }
                    if m.gps.is_some() {
                        d.add_u64(f.gps, 1);
                    }
                }
                writer.add_document(d)?;
            }
            self.done.fetch_add(1, Ordering::Relaxed);
            since_commit += 1;
            if since_commit >= 500 {
                self.commit(&mut writer)?;
                since_commit = 0;
            }
        }
        self.commit(&mut writer)?;
        if reread && !self.stop.load(Ordering::Relaxed) {
            let _ = std::fs::write(self.dir.join(READERS_FILE), READERS_VERSION);
            self.reread.store(false, Ordering::Relaxed);
        }
        Ok(())
    }

    fn commit(&self, w: &mut tantivy::IndexWriter<TantivyDocument>) -> tantivy::Result<()> {
        w.commit()?;
        self.reader.reload()?;
        self.commits.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// Documents sharing the most distinctive words with `path` ("more like
    /// this"), best first.
    pub fn similar(&self, path: &str, limit: usize) -> Vec<String> {
        let searcher = self.reader.searcher();
        let q = tantivy::query::TermQuery::new(Term::from_field_text(self.fields.path, path), IndexRecordOption::Basic);
        let Some((_, addr)) = searcher.search(&q, &TopDocs::with_limit(1).order_by_score()).ok().and_then(|v| v.into_iter().next()) else { return Vec::new() };
        let mlt = tantivy::query::MoreLikeThisQuery::builder()
            .with_min_doc_frequency(1)
            .with_max_doc_frequency(((searcher.num_docs() as f64 * 0.2) as u64).max(2))
            .with_min_term_frequency(1)
            .with_min_word_length(4)
            .with_max_query_terms(25)
            .with_document(addr);
        let Ok(top) = searcher.search(&mlt, &TopDocs::with_limit(limit + 1).order_by_score()) else { return Vec::new() };
        top.into_iter()
            .filter_map(|(_, a)| {
                let d: TantivyDocument = searcher.doc(a).ok()?;
                d.get_first(self.fields.path)?.as_str().map(str::to_string)
            })
            .filter(|p| p != path)
            .take(limit)
            .collect()
    }

    /// The text stored for `path`, if it is in the index.
    pub fn body(&self, path: &str) -> Option<String> {
        let searcher = self.reader.searcher();
        let q = tantivy::query::TermQuery::new(Term::from_field_text(self.fields.path, path), IndexRecordOption::Basic);
        let (_, addr) = searcher.search(&q, &TopDocs::with_limit(1).order_by_score()).ok()?.into_iter().next()?;
        let d: TantivyDocument = searcher.doc(addr).ok()?;
        Some(d.get_first(self.fields.body)?.as_str()?.to_string())
    }

    /// Deletes the whole content index from disk.
    pub fn clear(&self) -> tantivy::Result<()> {
        let _guard = self.writer_lock.lock();
        let mut w = self.index.writer::<TantivyDocument>(16 << 20)?;
        w.delete_all_documents()?;
        w.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Record;

    #[test]
    fn indexes_and_finds_contents() {
        let base = std::env::temp_dir().join(format!("pf-content-{}", std::process::id()));
        let files = base.join("files");
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("a.txt"), "Il contratto di locazione scade a dicembre nella città").unwrap();
        std::fs::write(files.join("b.md"), "Ricetta della torta di mele").unwrap();
        std::fs::write(files.join("c.bin"), "contratto").unwrap();

        let mut ix = NameIndex::new();
        let root = ix.add_root(files.to_string_lossy().into_owned());
        let recs = ["a.txt", "b.md", "c.bin"].iter().enumerate().map(|(i, n)| Record::new(i as u64 + 1, 0, n.to_string(), false)).collect();
        ix.add_records(root, 0, recs);
        let names = RwLock::new(ix);

        let c = Content::open(base.join("idx")).unwrap();
        let limits = Limits { roots: vec![files.to_string_lossy().into_owned()], max_file_bytes: 1 << 20, max_total_bytes: 1 << 30, ocr: false };
        c.refresh(&names, &limits);
        c.reader.reload().unwrap();
        assert_eq!(c.doc_count(), 2);

        let hits = c.search(&["contratto".into(), "dicembre".into()], 10);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].path.ends_with("a.txt"));
        assert!(hits[0].snippet.contains("contratto"));
        assert!(!hits[0].highlights.is_empty());
        // accents folded
        assert_eq!(c.search(&["citta".into()], 10).len(), 1);
        assert_eq!(c.search(&["torta mele".into()], 10).len(), 0, "phrase must be adjacent");
        assert_eq!(c.search(&["torta di mele".into()], 10).len(), 1);

        // Second pass reads nothing new.
        c.refresh(&names, &limits);
        assert_eq!(c.read.load(Ordering::Relaxed), 0);
        c.reader.reload().unwrap();
        assert_eq!(c.doc_count(), 2);
        std::fs::remove_dir_all(base).unwrap();
    }
}
