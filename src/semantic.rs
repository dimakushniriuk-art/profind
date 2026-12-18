//! Optional search by meaning: finds documents about what you typed even
//! when they use other words ("contratto affitto" → "locazione").
//!
//! A small multilingual embedding model (multilingual-e5-small, MIT, about
//! 470 MB) is downloaded once on request and runs locally on the CPU with
//! candle; nothing leaves the PC. Each document of the content index gets one
//! vector, kept in `vectors.bin`; a query is compared with all of them.

use crate::content::Content;
use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config as BertConfig, DTYPE};
use parking_lot::{Condvar, Mutex, RwLock};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use tokenizers::{PaddingParams, Tokenizer, TruncationParams};

const MODEL_URL: &str = "https://huggingface.co/intfloat/multilingual-e5-small/resolve/main/";
const MODEL_FILES: &[&str] = &["config.json", "tokenizer.json", "model.safetensors"];
/// Approximate download size, shown before the user agrees to it.
pub const MODEL_MB: u64 = 470;
/// Tokens read per document and per query (speed over completeness).
const MAX_TOKENS: usize = 256;
/// Characters of a document given to the model (more would be truncated anyway).
const DOC_CHARS: usize = 2000;
/// Cosine similarity a document needs to be shown. e5 scores sit in a narrow
/// band (unrelated text is still around 0.7), so the bar is high.
const MIN_SCORE: f32 = 0.82;
const MAX_HITS: usize = 10;

#[derive(Clone, PartialEq)]
pub enum State {
    /// Model not on disk.
    Missing,
    Downloading { done: u64, total: u64 },
    Ready,
    Failed(String),
}

pub struct Hit {
    pub path: String,
    pub score: f32,
}

struct Model {
    bert: BertModel,
    tok: Tokenizer,
    device: Device,
}

impl Model {
    fn load(dir: &Path) -> Result<Self, String> {
        let device = Device::Cpu;
        let cfg: BertConfig = serde_json::from_slice(&std::fs::read(dir.join("config.json")).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let mut tok = Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e| e.to_string())?;
        let pad_id = tok.token_to_id("<pad>").unwrap_or(cfg.pad_token_id as u32);
        tok.with_padding(Some(PaddingParams { pad_id, pad_token: "<pad>".into(), ..Default::default() }));
        tok.with_truncation(Some(TruncationParams { max_length: MAX_TOKENS, ..Default::default() })).map_err(|e| e.to_string())?;
        // SAFETY: the file is ours and is not modified while mapped.
        let vb = unsafe { VarBuilder::from_mmaped_safetensors(&[dir.join("model.safetensors")], DTYPE, &device) }.map_err(|e| e.to_string())?;
        let bert = BertModel::load(vb, &cfg).map_err(|e| e.to_string())?;
        Ok(Model { bert, tok, device })
    }

    /// Mean-pooled, L2-normalised embeddings.
    fn embed(&self, texts: Vec<String>) -> Result<Vec<Vec<f32>>, String> {
        let enc = self.tok.encode_batch(texts, true).map_err(|e| e.to_string())?;
        let ids: Vec<Tensor> = enc.iter().map(|e| Tensor::new(e.get_ids(), &self.device)).collect::<Result<_, _>>().map_err(|e| e.to_string())?;
        let mask: Vec<Tensor> = enc.iter().map(|e| Tensor::new(e.get_attention_mask(), &self.device)).collect::<Result<_, _>>().map_err(|e| e.to_string())?;
        let run = || -> candle_core::Result<Vec<Vec<f32>>> {
            let ids = Tensor::stack(&ids, 0)?;
            let mask = Tensor::stack(&mask, 0)?;
            let types = ids.zeros_like()?;
            let out = self.bert.forward(&ids, &types, Some(&mask))?; // (batch, tokens, dim)
            let m = mask.to_dtype(DType::F32)?.unsqueeze(2)?;
            let summed = out.broadcast_mul(&m)?.sum(1)?;
            let counts = m.sum(1)?;
            let mean = summed.broadcast_div(&counts)?;
            let norm = mean.sqr()?.sum_keepdim(1)?.sqrt()?;
            mean.broadcast_div(&norm)?.to_vec2::<f32>()
        };
        run().map_err(|e| e.to_string())
    }
}

/// One vector per document, quantised to i8 (components of a unit vector
/// fit in [-1, 1]); 384 bytes per document.
#[derive(Default)]
pub(crate) struct Store {
    pub(crate) dim: usize,
    pub(crate) entries: HashMap<String, (i64, Vec<i8>)>,
}

impl Store {
    pub(crate) fn load(path: &Path) -> Store {
        let mut buf = Vec::new();
        if std::fs::File::open(path).and_then(|mut f| f.read_to_end(&mut buf)).is_err() || buf.len() < 12 || &buf[..4] != b"SCV1" {
            return Store::default();
        }
        let u32_at = |i: usize| u32::from_le_bytes(buf[i..i + 4].try_into().unwrap()) as usize;
        let dim = u32_at(4);
        let count = u32_at(8);
        // `count` comes from the file: a damaged one must not ask for terabytes.
        let mut entries = HashMap::with_capacity(count.min(buf.len() / (12 + dim).max(1)));
        let mut i = 12;
        for _ in 0..count {
            if i + 4 > buf.len() {
                return Store::default();
            }
            let n = u32_at(i);
            i += 4;
            if i + n + 8 + dim > buf.len() {
                return Store::default();
            }
            let path = String::from_utf8_lossy(&buf[i..i + n]).into_owned();
            i += n;
            let mtime = i64::from_le_bytes(buf[i..i + 8].try_into().unwrap());
            i += 8;
            let v = buf[i..i + dim].iter().map(|b| *b as i8).collect();
            i += dim;
            entries.insert(path, (mtime, v));
        }
        Store { dim, entries }
    }

    pub(crate) fn save(&self, path: &Path) -> std::io::Result<()> {
        let tmp = path.with_extension("tmp");
        let mut f = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
        f.write_all(b"SCV1")?;
        f.write_all(&(self.dim as u32).to_le_bytes())?;
        f.write_all(&(self.entries.len() as u32).to_le_bytes())?;
        for (p, (mtime, v)) in &self.entries {
            f.write_all(&(p.len() as u32).to_le_bytes())?;
            f.write_all(p.as_bytes())?;
            f.write_all(&mtime.to_le_bytes())?;
            f.write_all(&v.iter().map(|x| *x as u8).collect::<Vec<_>>())?;
        }
        f.flush()?;
        drop(f);
        std::fs::rename(tmp, path)
    }
}

pub(crate) fn quantize(v: &[f32]) -> Vec<i8> {
    v.iter().map(|x| (x * 127.0).round().clamp(-127.0, 127.0) as i8).collect()
}

pub struct Semantic {
    /// The model (shared by every PC that runs Scovo from the same stick).
    dir: PathBuf,
    /// This PC's document vectors.
    vectors: PathBuf,
    model: Mutex<Option<Arc<Model>>>,
    store: RwLock<Store>,
    state: Mutex<State>,
    /// Bumped when new query results are ready, so the UI searches again.
    pub generation: AtomicUsize,
    /// Documents embedded so far in the current pass, and documents to do.
    pub done: AtomicUsize,
    pub todo: AtomicUsize,
    busy: AtomicBool,
    stop: AtomicBool,
    cancel_download: AtomicBool,
    results: Mutex<HashMap<String, Arc<Vec<Hit>>>>,
    pending: Mutex<Option<String>>,
    wake: Condvar,
    worker: AtomicBool,
    downloaded: AtomicU64,
}

impl Semantic {
    pub fn new(dir: PathBuf, vectors: PathBuf) -> Arc<Self> {
        let _ = std::fs::create_dir_all(&dir);
        if let Some(d) = vectors.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let store = Store::load(&vectors);
        let present = MODEL_FILES.iter().all(|f| dir.join(f).is_file());
        Arc::new(Semantic {
            store: RwLock::new(store),
            state: Mutex::new(if present { State::Ready } else { State::Missing }),
            dir,
            vectors,
            model: Mutex::new(None),
            generation: AtomicUsize::new(0),
            done: AtomicUsize::new(0),
            todo: AtomicUsize::new(0),
            busy: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            cancel_download: AtomicBool::new(false),
            results: Mutex::new(HashMap::new()),
            pending: Mutex::new(None),
            wake: Condvar::new(),
            worker: AtomicBool::new(false),
            downloaded: AtomicU64::new(0),
        })
    }

    pub fn state(&self) -> State {
        self.state.lock().clone()
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed)
    }

    pub fn doc_count(&self) -> usize {
        self.store.read().entries.len()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.cancel_download.store(true, Ordering::Relaxed);
    }

    /// Downloads the model in the background; `notify` is called on progress.
    pub fn download(self: &Arc<Self>, notify: impl Fn() + Send + 'static, on_ready: impl FnOnce() + Send + 'static) {
        if matches!(self.state(), State::Downloading { .. } | State::Ready) {
            return;
        }
        self.cancel_download.store(false, Ordering::Relaxed);
        *self.state.lock() = State::Downloading { done: 0, total: MODEL_MB << 20 };
        let me = self.clone();
        std::thread::spawn(move || {
            let mut base = 0u64;
            for name in MODEL_FILES {
                let dest = me.dir.join(name);
                if dest.is_file() {
                    continue;
                }
                let progress = |done: u64, _total: u64| {
                    let all = base + done;
                    me.downloaded.store(all, Ordering::Relaxed);
                    *me.state.lock() = State::Downloading { done: all, total: (MODEL_MB << 20).max(all) };
                    notify();
                };
                if !crate::update::http_download(&format!("{MODEL_URL}{name}"), &dest, &progress, &me.cancel_download) {
                    let msg = format!("download of {name} failed");
                    crate::log::error(&format!("semantic: {msg}"));
                    *me.state.lock() = State::Failed(msg);
                    notify();
                    return;
                }
                base += std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
            }
            *me.state.lock() = State::Ready;
            notify();
            on_ready();
        });
    }

    /// Deletes the model and the vectors.
    pub fn remove(&self) {
        self.stop();
        *self.model.lock() = None;
        for f in MODEL_FILES {
            let _ = std::fs::remove_file(self.dir.join(f));
        }
        let _ = std::fs::remove_file(&self.vectors);
        *self.store.write() = Store::default();
        self.results.lock().clear();
        *self.state.lock() = State::Missing;
    }

    fn model(&self) -> Option<Arc<Model>> {
        if self.state() != State::Ready {
            return None;
        }
        let mut slot = self.model.lock();
        if slot.is_none() {
            match Model::load(&self.dir) {
                Ok(m) => *slot = Some(Arc::new(m)),
                Err(e) => {
                    crate::log::error(&format!("semantic: cannot load model: {e}"));
                    drop(slot);
                    // Corrupt download: remove it so the user can fetch it again.
                    for f in MODEL_FILES {
                        let _ = std::fs::remove_file(self.dir.join(f));
                    }
                    *self.state.lock() = State::Failed(e);
                    return None;
                }
            }
        }
        slot.clone()
    }

    /// Gives every document of the content index a vector (new and changed
    /// ones only) and forgets documents no longer there. Runs on the caller's
    /// thread; call it in the background.
    pub fn refresh(&self, content: &Content) {
        let Some(model) = self.model() else { return };
        if self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let _busy = crate::throttle::ClearOnDrop(&self.busy);
        self.stop.store(false, Ordering::Relaxed);
        let known = content.known();
        {
            let mut store = self.store.write();
            store.entries.retain(|p, _| known.contains_key(p));
        }
        let todo: Vec<(String, i64)> = {
            let store = self.store.read();
            known.into_iter().filter(|(p, m)| store.entries.get(p).map(|e| e.0) != Some(*m)).collect()
        };
        self.todo.store(todo.len(), Ordering::Relaxed);
        self.done.store(0, Ordering::Relaxed);
        let path = self.vectors.clone();
        let mut since_save = 0;
        crate::throttle::background_thread();
        for batch in todo.chunks(8) {
            crate::throttle::wait(&self.stop);
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            let texts: Vec<(String, i64, String)> = batch
                .iter()
                .filter_map(|(p, m)| {
                    let body = content.body(p)?;
                    let name = Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    let mut text: String = body.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(DOC_CHARS).collect();
                    text = format!("passage: {name}. {text}");
                    Some((p.clone(), *m, text))
                })
                .collect();
            if !texts.is_empty() {
                match model.embed(texts.iter().map(|t| t.2.clone()).collect()) {
                    Ok(vecs) => {
                        let mut store = self.store.write();
                        for ((p, m, _), v) in texts.into_iter().zip(vecs) {
                            store.dim = v.len();
                            store.entries.insert(p, (m, quantize(&v)));
                        }
                    }
                    Err(e) => crate::log::error(&format!("semantic: embedding failed: {e}")),
                }
            }
            self.done.fetch_add(batch.len(), Ordering::Relaxed);
            since_save += batch.len();
            if since_save >= 400 {
                since_save = 0;
                let _ = self.store.read().save(&path);
                self.results.lock().clear();
            }
        }
        if let Err(e) = self.store.read().save(&path) {
            crate::log::error(&format!("semantic: cannot save vectors: {e}"));
        }
        self.results.lock().clear();
        self.generation.fetch_add(1, Ordering::Relaxed);
    }

    /// Results for `query` if already computed; otherwise starts computing
    /// them in the background (then `generation` changes) and returns None.
    pub fn search(self: &Arc<Self>, query: &str) -> Option<Arc<Vec<Hit>>> {
        let query = query.trim().to_lowercase();
        if query.chars().count() < 3 || self.state() != State::Ready || self.store.read().entries.is_empty() {
            return None;
        }
        if let Some(r) = self.results.lock().get(&query) {
            return Some(r.clone());
        }
        *self.pending.lock() = Some(query);
        self.wake.notify_one();
        if !self.worker.swap(true, Ordering::AcqRel) {
            let me = self.clone();
            std::thread::spawn(move || me.query_worker());
        }
        None
    }

    fn query_worker(self: Arc<Self>) {
        loop {
            let query = {
                let mut p = self.pending.lock();
                while p.is_none() {
                    self.wake.wait(&mut p);
                }
                p.take().unwrap()
            };
            // Wait for typing to pause: only the latest query matters.
            std::thread::sleep(std::time::Duration::from_millis(250));
            if self.pending.lock().is_some() {
                continue;
            }
            let Some(model) = self.model() else { continue };
            let hits = match model.embed(vec![format!("query: {query}")]) {
                Ok(v) => self.nearest(&quantize(&v[0])),
                Err(e) => {
                    crate::log::error(&format!("semantic: query failed: {e}"));
                    Vec::new()
                }
            };
            let mut results = self.results.lock();
            if results.len() > 200 {
                results.clear();
            }
            results.insert(query, Arc::new(hits));
            drop(results);
            self.generation.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Documents whose meaning is close to `path`, if it has a vector.
    pub fn similar(&self, path: &str) -> Option<Vec<Hit>> {
        let v = self.store.read().entries.get(path).map(|e| e.1.clone())?;
        Some(self.nearest(&v).into_iter().filter(|h| h.path != path).collect())
    }

    fn nearest(&self, q: &[i8]) -> Vec<Hit> {
        let store = self.store.read();
        let mut hits: Vec<Hit> = store
            .entries
            .iter()
            .filter(|(_, (_, v))| v.len() == q.len())
            .map(|(p, (_, v))| {
                let dot: i32 = v.iter().zip(q).map(|(a, b)| *a as i32 * *b as i32).sum();
                Hit { path: p.clone(), score: dot as f32 / (127.0 * 127.0) }
            })
            .filter(|h| h.score >= MIN_SCORE)
            .collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        hits.truncate(MAX_HITS);
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_roundtrip_and_nearest() {
        let dir = std::env::temp_dir().join(format!("scovo-sem-{}", std::process::id()));
        let s = Semantic::new(dir.clone(), dir.join("vectors.bin"));
        {
            let mut st = s.store.write();
            st.dim = 3;
            st.entries.insert("a".into(), (1, quantize(&[1.0, 0.0, 0.0])));
            st.entries.insert("b".into(), (2, quantize(&[0.0, 1.0, 0.0])));
            st.save(&dir.join("vectors.bin")).unwrap();
        }
        let loaded = Store::load(&dir.join("vectors.bin"));
        assert_eq!(loaded.entries.len(), 2);
        assert_eq!(loaded.entries["b"].0, 2);
        let hits = s.nearest(&quantize(&[0.95, 0.31, 0.0]));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "a");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Runs the whole pipeline (tokenizer, BERT, pooling) on a tiny random
    /// model with the same file layout as the real one.
    #[test]
    fn tiny_model_embeds_unit_vectors() {
        let dir = std::env::temp_dir().join(format!("scovo-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = r#"{"vocab_size": 8, "hidden_size": 16, "num_hidden_layers": 2, "num_attention_heads": 2,
            "intermediate_size": 32, "hidden_act": "gelu", "hidden_dropout_prob": 0.0, "max_position_embeddings": 64,
            "type_vocab_size": 2, "initializer_range": 0.02, "layer_norm_eps": 1e-12, "pad_token_id": 1}"#;
        std::fs::write(dir.join("config.json"), config).unwrap();
        let tokenizer = r#"{"version": "1.0", "truncation": null, "padding": null, "added_tokens": [],
            "normalizer": {"type": "Lowercase"}, "pre_tokenizer": {"type": "Whitespace"}, "post_processor": null, "decoder": null,
            "model": {"type": "WordLevel", "vocab": {"<unk>": 0, "<pad>": 1, "query:": 2, "passage:": 3, "contratto": 4, "affitto": 5, "casa": 6, ".": 7}, "unk_token": "<unk>"}}"#;
        std::fs::write(dir.join("tokenizer.json"), tokenizer).unwrap();
        let cfg: BertConfig = serde_json::from_str(config).unwrap();
        let varmap = candle_nn::VarMap::new();
        let vb = VarBuilder::from_varmap(&varmap, DTYPE, &Device::Cpu);
        BertModel::load(vb, &cfg).unwrap();
        varmap.save(dir.join("model.safetensors")).unwrap();

        let model = Model::load(&dir).unwrap();
        let v = model.embed(vec!["query: contratto affitto".into(), "passage: casa . casa casa contratto".into()]).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].len(), 16);
        for e in &v {
            let norm: f32 = e.iter().map(|x| x * x).sum::<f32>().sqrt();
            assert!((norm - 1.0).abs() < 1e-3, "norm {norm}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
