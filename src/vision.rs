//! Optional search inside photos: "foto:cane spiaggia" finds pictures that
//! show a dog on a beach, whatever their file name.
//!
//! OpenAI's CLIP ViT-B/32 (MIT licence, about 600 MB) is downloaded once on
//! request and runs locally on the CPU with candle; no photo leaves the PC.
//! Each picture gets one vector (from Windows' own thumbnail, so RAW and
//! HEIC work when Windows can show them), kept in `images.bin`. CLIP reads
//! English, so common Italian words in the query are translated first.
//! The same vectors find pictures similar to a given one.

use crate::semantic::{quantize, Store};
use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::clip::{ClipConfig, ClipModel};
use parking_lot::{Condvar, Mutex, RwLock};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tokenizers::Tokenizer;

const MODEL_URL: &str = "https://huggingface.co/openai/clip-vit-base-patch32/resolve/main/";
const MODEL_FILES: &[&str] = &["tokenizer.json", "model.safetensors"];
pub const MODEL_MB: u64 = 610;
const SIZE: usize = 224;
/// CLIP text–image cosine scores are low (0.2–0.35 for a good match).
const MIN_TEXT_SCORE: f32 = 0.22;
const MIN_IMAGE_SCORE: f32 = 0.82;
const MAX_HITS: usize = 60;

pub use crate::semantic::State;

struct Model {
    clip: ClipModel,
    tok: Tokenizer,
    device: Device,
}

impl Model {
    fn load(dir: &Path) -> Result<Self, String> {
        let device = Device::Cpu;
        let tok = Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e| e.to_string())?;
        // SAFETY: the file is ours and is not modified while mapped.
        let vb = unsafe { VarBuilder::from_mmaped_safetensors(&[dir.join("model.safetensors")], DType::F32, &device) }.map_err(|e| e.to_string())?;
        let clip = ClipModel::new(vb, &ClipConfig::vit_base_patch32()).map_err(|e| e.to_string())?;
        Ok(Model { clip, tok, device })
    }

    fn norm(t: Tensor) -> candle_core::Result<Vec<Vec<f32>>> {
        let n = t.sqr()?.sum_keepdim(1)?.sqrt()?;
        t.broadcast_div(&n)?.to_vec2::<f32>()
    }

    fn text(&self, text: &str) -> Result<Vec<f32>, String> {
        let enc = self.tok.encode(text, true).map_err(|e| e.to_string())?;
        let mut ids: Vec<u32> = enc.get_ids().to_vec();
        ids.truncate(77);
        let run = || -> candle_core::Result<Vec<Vec<f32>>> {
            let ids = Tensor::new(ids.as_slice(), &self.device)?.unsqueeze(0)?;
            Self::norm(self.clip.get_text_features(&ids)?)
        };
        run().map(|mut v| v.remove(0)).map_err(|e| e.to_string())
    }

    /// `pixels`: one (3, 224, 224) normalised image per entry.
    fn images(&self, pixels: Vec<Vec<f32>>) -> Result<Vec<Vec<f32>>, String> {
        let n = pixels.len();
        let flat: Vec<f32> = pixels.into_iter().flatten().collect();
        let run = || -> candle_core::Result<Vec<Vec<f32>>> {
            let t = Tensor::from_vec(flat, (n, 3, SIZE, SIZE), &self.device)?;
            Self::norm(self.clip.get_image_features(&t)?)
        };
        run().map_err(|e| e.to_string())
    }
}

/// RGBA picture of any size -> CLIP input: shortest side to 224, centre
/// crop, scaled to 0..1 and normalised with CLIP's mean and deviation.
pub fn to_input(rgba: &[u8], w: usize, h: usize) -> Option<Vec<f32>> {
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return None;
    }
    const MEAN: [f32; 3] = [0.481_454_66, 0.457_827_5, 0.408_210_73];
    const STD: [f32; 3] = [0.268_629_54, 0.261_302_6, 0.275_777_1];
    let scale = SIZE as f32 / w.min(h) as f32;
    let (sw, sh) = (w as f32 * scale, h as f32 * scale);
    let (ox, oy) = ((sw - SIZE as f32) / 2.0, (sh - SIZE as f32) / 2.0);
    let mut out = vec![0f32; 3 * SIZE * SIZE];
    for y in 0..SIZE {
        // Nearest pixel of the source (thumbnails are already smooth).
        let sy = (((y as f32 + oy + 0.5) / scale) as usize).min(h - 1);
        for x in 0..SIZE {
            let sx = (((x as f32 + ox + 0.5) / scale) as usize).min(w - 1);
            let p = &rgba[(sy * w + sx) * 4..(sy * w + sx) * 4 + 3];
            for c in 0..3 {
                out[c * SIZE * SIZE + y * SIZE + x] = (p[c] as f32 / 255.0 - MEAN[c]) / STD[c];
            }
        }
    }
    Some(out)
}

/// CLIP was trained on English captions: translate common Italian words.
pub fn to_english(query: &str) -> String {
    const WORDS: &[(&str, &str)] = &[
        ("cane", "dog"), ("cani", "dogs"), ("gatto", "cat"), ("gatti", "cats"), ("cavallo", "horse"), ("uccello", "bird"), ("uccelli", "birds"),
        ("pesce", "fish"), ("mucca", "cow"), ("pecora", "sheep"), ("persona", "person"), ("persone", "people"), ("bambino", "child"),
        ("bambini", "children"), ("neonato", "baby"), ("uomo", "man"), ("donna", "woman"), ("famiglia", "family"), ("amici", "friends"),
        ("selfie", "selfie"), ("ritratto", "portrait"), ("viso", "face"), ("gruppo", "group"), ("matrimonio", "wedding"), ("compleanno", "birthday"),
        ("torta", "cake"), ("festa", "party"), ("natale", "christmas"), ("albero", "tree"), ("alberi", "trees"), ("fiore", "flower"),
        ("fiori", "flowers"), ("giardino", "garden"), ("bosco", "forest"), ("foresta", "forest"), ("montagna", "mountain"), ("montagne", "mountains"),
        ("mare", "sea"), ("spiaggia", "beach"), ("lago", "lake"), ("fiume", "river"), ("neve", "snow"), ("pioggia", "rain"), ("cielo", "sky"),
        ("nuvole", "clouds"), ("tramonto", "sunset"), ("alba", "sunrise"), ("notte", "night"), ("sole", "sun"), ("luna", "moon"),
        ("città", "city"), ("citta", "city"), ("strada", "street"), ("casa", "house"), ("chiesa", "church"), ("ponte", "bridge"),
        ("castello", "castle"), ("monumento", "monument"), ("piazza", "square"), ("porto", "harbour"), ("barca", "boat"), ("nave", "ship"),
        ("macchina", "car"), ("auto", "car"), ("moto", "motorbike"), ("bici", "bicycle"), ("bicicletta", "bicycle"), ("treno", "train"),
        ("aereo", "airplane"), ("cibo", "food"), ("pizza", "pizza"), ("pasta", "pasta"), ("piatto", "dish"), ("vino", "wine"), ("caffè", "coffee"),
        ("documento", "document"), ("scontrino", "receipt"), ("ricevuta", "receipt"), ("fattura", "invoice"), ("biglietto", "ticket"),
        ("carta", "paper"), ("testo", "text"), ("schermata", "screenshot"), ("lavagna", "whiteboard"), ("grafico", "chart"), ("mappa", "map"),
        ("libro", "book"), ("computer", "computer"), ("telefono", "phone"), ("ufficio", "office"), ("cucina", "kitchen"), ("camera", "bedroom"),
        ("bagno", "bathroom"), ("salotto", "living room"), ("piscina", "swimming pool"), ("sport", "sport"), ("calcio", "football"),
        ("palla", "ball"), ("concerto", "concert"), ("musica", "music"), ("disegno", "drawing"), ("quadro", "painting"), ("logo", "logo"),
        ("rosso", "red"), ("blu", "blue"), ("verde", "green"), ("giallo", "yellow"), ("nero", "black"), ("bianco", "white"),
        ("con", "with"), ("e", "and"), ("sul", "on the"), ("sulla", "on the"), ("nel", "in the"), ("nella", "in the"), ("al", "at the"),
        ("alla", "at the"), ("di", "of"), ("in", "in"), ("un", "a"), ("una", "a"), ("il", "the"), ("la", "the"), ("lo", "the"), ("i", "the"), ("le", "the"),
    ];
    query
        .split_whitespace()
        .map(|w| {
            let low = w.to_lowercase();
            WORDS.iter().find(|(it, _)| *it == low).map(|(_, en)| en.to_string()).unwrap_or(low)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub struct Hit {
    pub path: String,
    pub score: f32,
}

pub struct Vision {
    dir: PathBuf,
    vectors: PathBuf,
    model: Mutex<Option<Arc<Model>>>,
    store: RwLock<Store>,
    state: Mutex<State>,
    pub generation: AtomicUsize,
    pub done: AtomicUsize,
    pub todo: AtomicUsize,
    busy: AtomicBool,
    stop: AtomicBool,
    cancel_download: AtomicBool,
    results: Mutex<HashMap<String, Arc<Vec<Hit>>>>,
    pending: Mutex<Option<String>>,
    wake: Condvar,
    worker: AtomicBool,
}

impl Vision {
    pub fn new(dir: PathBuf, vectors: PathBuf) -> Arc<Self> {
        let _ = std::fs::create_dir_all(&dir);
        let present = MODEL_FILES.iter().all(|f| dir.join(f).is_file());
        Arc::new(Vision {
            store: RwLock::new(Store::load(&vectors)),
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
        })
    }

    pub fn state(&self) -> State {
        self.state.lock().clone()
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed)
    }

    pub fn image_count(&self) -> usize {
        self.store.read().entries.len()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.cancel_download.store(true, Ordering::Relaxed);
    }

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
                    *me.state.lock() = State::Downloading { done: all, total: (MODEL_MB << 20).max(all) };
                    notify();
                };
                if !crate::update::http_download(&format!("{MODEL_URL}{name}"), &dest, &progress, &me.cancel_download) {
                    let msg = format!("download of {name} failed");
                    crate::log::error(&format!("vision: {msg}"));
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
                    crate::log::error(&format!("vision: cannot load model: {e}"));
                    drop(slot);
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

    /// Gives every picture in `images` (path, modified ms) a vector, new and
    /// changed ones only, and forgets pictures no longer there. Blocking.
    pub fn refresh(&self, images: Vec<(String, i64)>) {
        let Some(model) = self.model() else { return };
        if self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let _busy = crate::throttle::ClearOnDrop(&self.busy);
        self.stop.store(false, Ordering::Relaxed);
        {
            let keep: std::collections::HashSet<&String> = images.iter().map(|(p, _)| p).collect();
            self.store.write().entries.retain(|p, _| keep.contains(p));
        }
        let todo: Vec<(String, i64)> = {
            let store = self.store.read();
            images.into_iter().filter(|(p, m)| store.entries.get(p).map(|e| e.0) != Some(*m)).collect()
        };
        self.todo.store(todo.len(), Ordering::Relaxed);
        self.done.store(0, Ordering::Relaxed);
        crate::throttle::background_thread();
        let mut since_save = 0;
        for batch in todo.chunks(8) {
            crate::throttle::wait(&self.stop);
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            let inputs: Vec<(String, i64, Vec<f32>)> = batch
                .iter()
                .filter_map(|(p, m)| {
                    let img = crate::preview::thumbnail(p, 256)?;
                    let [w, h] = img.resolution();
                    let rgba: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_array()).collect();
                    Some((p.clone(), *m, to_input(&rgba, w, h)?))
                })
                .collect();
            if !inputs.is_empty() {
                let (meta, pixels): (Vec<(String, i64)>, Vec<Vec<f32>>) = inputs.into_iter().map(|(p, m, x)| ((p, m), x)).unzip();
                match model.images(pixels) {
                    Ok(vecs) => {
                        let mut store = self.store.write();
                        for ((p, m), v) in meta.into_iter().zip(vecs) {
                            store.dim = v.len();
                            store.entries.insert(p, (m, quantize(&v)));
                        }
                    }
                    Err(e) => crate::log::error(&format!("vision: image embedding failed: {e}")),
                }
            }
            self.done.fetch_add(batch.len(), Ordering::Relaxed);
            since_save += batch.len();
            if since_save >= 200 {
                since_save = 0;
                let _ = self.store.read().save(&self.vectors);
                self.results.lock().clear();
            }
        }
        if let Err(e) = self.store.read().save(&self.vectors) {
            crate::log::error(&format!("vision: cannot save vectors: {e}"));
        }
        self.results.lock().clear();
        self.generation.fetch_add(1, Ordering::Relaxed);
    }

    /// Pictures matching `query`, if computed; otherwise starts the work
    /// (then `generation` changes) and returns None.
    pub fn search(self: &Arc<Self>, query: &str) -> Option<Arc<Vec<Hit>>> {
        let query = query.trim().to_lowercase();
        if query.is_empty() || self.state() != State::Ready {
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
            std::thread::sleep(std::time::Duration::from_millis(250));
            if self.pending.lock().is_some() {
                continue;
            }
            let Some(model) = self.model() else { continue };
            let hits = match model.text(&format!("a photo of {}", to_english(&query))) {
                Ok(v) => self.nearest(&quantize(&v), MIN_TEXT_SCORE, None),
                Err(e) => {
                    crate::log::error(&format!("vision: query failed: {e}"));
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

    /// Pictures that look like `path`, if it has a vector.
    pub fn similar(&self, path: &str) -> Option<Vec<Hit>> {
        let v = self.store.read().entries.get(path).map(|e| e.1.clone())?;
        Some(self.nearest(&v, MIN_IMAGE_SCORE, Some(path)))
    }

    fn nearest(&self, q: &[i8], min: f32, skip: Option<&str>) -> Vec<Hit> {
        let store = self.store.read();
        let mut hits: Vec<Hit> = store
            .entries
            .iter()
            .filter(|(p, (_, v))| v.len() == q.len() && Some(p.as_str()) != skip)
            .map(|(p, (_, v))| {
                let dot: i32 = v.iter().zip(q).map(|(a, b)| *a as i32 * *b as i32).sum();
                Hit { path: p.clone(), score: dot as f32 / (127.0 * 127.0) }
            })
            .filter(|h| h.score >= min)
            .collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        hits.truncate(MAX_HITS);
        hits
    }
}

/// Perceptual "difference hash" of a picture: 64 bits that stay almost the
/// same when the picture is resized, recompressed or slightly edited.
pub fn dhash(path: &str) -> Option<u64> {
    let (w, h, px) = small_grey(path)?;
    if w < 9 || h < 8 {
        return None;
    }
    // Average grey of each cell of a 9x8 grid.
    let mut g = [[0f32; 9]; 8];
    for (gy, row) in g.iter_mut().enumerate() {
        for (gx, cell) in row.iter_mut().enumerate() {
            let (x0, x1) = (gx * w / 9, ((gx + 1) * w / 9).max(gx * w / 9 + 1));
            let (y0, y1) = (gy * h / 8, ((gy + 1) * h / 8).max(gy * h / 8 + 1));
            let mut sum = 0.0;
            for y in y0..y1 {
                for x in x0..x1 {
                    sum += px[y * w + x];
                }
            }
            *cell = sum / ((x1 - x0) * (y1 - y0)) as f32;
        }
    }
    let mut bits = 0u64;
    for (y, row) in g.iter().enumerate() {
        for x in 0..8 {
            if row[x] < row[x + 1] {
                bits |= 1 << (y * 8 + x);
            }
        }
    }
    Some(bits)
}

/// A small grey copy of a picture: decoded directly for common formats,
/// otherwise the Windows thumbnail (HEIC, RAW…). The direct path also works
/// where the Shell has no thumbnails (services, CI).
fn small_grey(path: &str) -> Option<(usize, usize, Vec<f32>)> {
    let grey = |r: u8, g: u8, b: u8| 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
    if let Ok(img) = image::ImageReader::open(path).and_then(|r| r.with_guessed_format()).map_err(|_| ()).and_then(|r| r.decode().map_err(|_| ())) {
        let t = img.thumbnail(64, 64).to_rgb8();
        let px = t.pixels().map(|p| grey(p[0], p[1], p[2])).collect();
        return Some((t.width() as usize, t.height() as usize, px));
    }
    let img = crate::preview::thumbnail(path, 64)?;
    let [w, h] = img.resolution();
    Some((w, h, img.pixels().iter().map(|c| grey(c.r(), c.g(), c.b())).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_and_prepares_images() {
        assert_eq!(to_english("Cane sulla spiaggia al tramonto"), "dog on the beach at the sunset");
        assert_eq!(to_english("golden retriever"), "golden retriever");
        // 2x1 red/blue picture -> 3x224x224, normalised.
        let rgba = [255, 0, 0, 255, 0, 0, 255, 255];
        let x = to_input(&rgba, 2, 1).unwrap();
        assert_eq!(x.len(), 3 * 224 * 224);
        let red_left = x[0];
        assert!(red_left > 1.5, "{red_left}");
        assert!(to_input(&rgba, 3, 3).is_none());
    }

    #[test]
    fn dhash_survives_resizing() {
        let dir = std::env::temp_dir().join(format!("scovo-dhash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make = |w: u32, h: u32, flip: bool| {
            image::RgbImage::from_fn(w, h, |x, y| {
                let v = ((x * 255 / w) as u8).wrapping_add((y * 80 / h) as u8);
                if flip { image::Rgb([255 - v, v, 128]) } else { image::Rgb([v, 255 - v, 128]) }
            })
        };
        make(400, 300, false).save(dir.join("a.png")).unwrap();
        make(200, 150, false).save(dir.join("a-small.png")).unwrap();
        make(400, 300, true).save(dir.join("b.png")).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let (a, a2, b) = (dhash(&p("a.png")).unwrap(), dhash(&p("a-small.png")).unwrap(), dhash(&p("b.png")).unwrap());
        assert!((a ^ a2).count_ones() <= 6, "resized copy is close");
        assert!((a ^ b).count_ones() > 20, "different picture is far");
        let _ = std::fs::remove_dir_all(dir);
    }
}
