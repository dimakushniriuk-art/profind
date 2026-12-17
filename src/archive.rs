//! Archives seen as folders. A path that goes on past an archive file, like
//! `C:\Backup\Log.zip\Programs\Log\a.txt`, means "the file `Programs/Log/a.txt`
//! inside `Log.zip`". The folder pane lists such paths like any folder, and a
//! file inside is copied out to a temporary folder (one file only, never the
//! whole archive) to preview or open it. Archives inside archives work the
//! same way: the inner one is copied out first.
//!
//! Read in pure Rust: zip, 7z, RAR (1.5 to 5, through `rar-reader`), tar and
//! tar.gz / .bz2 / .xz / .zst, and single .gz / .bz2 / .xz / .zst files.
//! Not read: password-protected entries, RAR 7's new compression, RAR 1.5-2.x
//! compression, ISO/IMG/DMG/CAB images.
//!
//! Everything that reads an archive runs on a background thread; the UI asks
//! with [`children`] and [`extract`], which answer at once with
//! [`State::Busy`] until the work is done.

use parking_lot::Mutex;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// Archives over this many entries are listed only up to it.
const MAX_ITEMS: usize = 300_000;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Comp {
    None,
    Gz,
    Bz2,
    Xz,
    Zst,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Zip,
    SevenZ,
    Rar,
    Tar(Comp),
    /// One compressed file (`notes.txt.gz`), seen as a folder holding it.
    Single(Comp),
}

/// What kind of archive a file name is, if any.
fn kind(name: &str) -> Option<Kind> {
    let low = name.to_lowercase();
    let ext = low.rsplit_once('.').map(|(_, e)| e)?;
    let tar = low.trim_end_matches(&format!(".{ext}")).ends_with(".tar");
    let comp = |c| if tar { Kind::Tar(c) } else { Kind::Single(c) };
    Some(match ext {
        "zip" => Kind::Zip,
        "7z" => Kind::SevenZ,
        "rar" => Kind::Rar,
        "tar" => Kind::Tar(Comp::None),
        "tgz" => Kind::Tar(Comp::Gz),
        "tbz" | "tbz2" => Kind::Tar(Comp::Bz2),
        "txz" => Kind::Tar(Comp::Xz),
        "tzst" => Kind::Tar(Comp::Zst),
        "gz" => comp(Comp::Gz),
        "bz2" => comp(Comp::Bz2),
        "xz" => comp(Comp::Xz),
        "zst" => comp(Comp::Zst),
        _ => return None,
    })
}

/// True for the archive types Scovo can open like a folder.
pub fn is_archive_name(name: &str) -> bool {
    kind(name).is_some()
}

/// True for an archive file on disk, or an archive inside an archive.
pub fn is_browsable(path: &str) -> bool {
    is_archive_name(path) && (Path::new(path).is_file() || split(path).is_some())
}

fn sep_of(path: &str) -> char {
    if path.contains('\\') {
        '\\'
    } else {
        '/'
    }
}

/// Splits a path into the archive file on disk and the path inside it
/// (with `/`, empty for the archive's top). None for an ordinary path.
pub fn split(path: &str) -> Option<(String, String)> {
    let path = path.trim_end_matches(['\\', '/']);
    // Cheap test first: some part of the path must look like an archive.
    if !path.split(['\\', '/']).any(is_archive_name) {
        return None;
    }
    let mut end = 0;
    for part in path.split_inclusive(['\\', '/']) {
        end += part.len();
        let name = part.trim_end_matches(['\\', '/']);
        if !is_archive_name(name) {
            continue;
        }
        let outer = path[..end].trim_end_matches(['\\', '/']);
        if Path::new(outer).is_file() {
            let inner = path[end..].trim_start_matches(['\\', '/']).replace('\\', "/");
            return Some((outer.to_string(), inner));
        }
        // A folder named like an archive (e.g. "dati.zip\"): keep looking.
        if Path::new(outer).is_dir() {
            continue;
        }
        return None;
    }
    None
}

/// True for a path inside an archive (not the archive file itself).
pub fn is_inside(path: &str) -> bool {
    split(path).is_some_and(|(_, inner)| !inner.is_empty())
}

/// The path of an entry `name` in the archive folder `dir` (both virtual).
pub fn join(dir: &str, name: &str) -> String {
    let dir = dir.trim_end_matches(['\\', '/']);
    format!("{dir}{}{name}", sep_of(dir))
}

/// One entry inside an archive.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Path inside the archive, with `/`, no trailing `/`.
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    /// Milliseconds since 1970, when stored.
    pub modified: Option<i64>,
}

impl Item {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

/// Everything in one archive.
#[derive(Debug, Default)]
pub struct Listing {
    pub items: Vec<Item>,
    /// More entries than [`MAX_ITEMS`]: only the first ones are listed.
    pub cut: bool,
}

impl Listing {
    /// The folders and files directly in `dir` ("" for the top). Folders
    /// that the archive does not store on their own are made up from the
    /// paths of the files in them.
    pub fn children(&self, dir: &str) -> Vec<Item> {
        let dir = dir.trim_matches('/');
        let prefix = if dir.is_empty() { String::new() } else { format!("{dir}/") };
        let mut out: Vec<Item> = Vec::new();
        let mut seen: HashMap<String, usize> = HashMap::new();
        for it in &self.items {
            let Some(rest) = it.path.strip_prefix(&prefix) else { continue };
            if rest.is_empty() {
                continue;
            }
            let (name, deeper) = match rest.split_once('/') {
                Some((n, _)) => (n, true),
                None => (rest, false),
            };
            let is_dir = deeper || it.is_dir;
            match seen.get(name) {
                Some(&k) => {
                    // A folder entry seen after its files: keep its date.
                    if !deeper && it.is_dir && out[k].modified.is_none() {
                        out[k].modified = it.modified;
                    }
                }
                None => {
                    seen.insert(name.to_string(), out.len());
                    out.push(Item {
                        path: format!("{prefix}{name}"),
                        is_dir,
                        size: if is_dir { 0 } else { it.size },
                        modified: if deeper { None } else { it.modified },
                    });
                }
            }
        }
        out
    }

    fn find_file(&self, inner: &str) -> Option<&Item> {
        self.items.iter().find(|i| !i.is_dir && i.path == inner)
    }
}

/// Normalizes a name as stored in an archive: `/` between parts, no `./`
/// or leading `/`, no empty or `..` parts (never written to disk anyway).
fn clean(name: &str) -> String {
    name.replace('\\', "/").split('/').filter(|p| !p.is_empty() && *p != "." && *p != "..").collect::<Vec<_>>().join("/")
}

fn ms(secs: i64) -> Option<i64> {
    (secs > 0).then(|| secs.saturating_mul(1000))
}

fn zip_ms(d: zip::DateTime) -> Option<i64> {
    use chrono::TimeZone;
    let date = chrono::NaiveDate::from_ymd_opt(d.year() as i32, d.month() as u32, d.day() as u32)?;
    let t = date.and_hms_opt(d.hour() as u32, d.minute() as u32, d.second() as u32)?;
    // Zip times are local times without a zone.
    chrono::Local.from_local_datetime(&t).earliest().map(|t| t.timestamp_millis())
}

fn decompress<'a>(comp: Comp, r: impl Read + 'a) -> std::io::Result<Box<dyn Read + 'a>> {
    Ok(match comp {
        Comp::None => Box::new(r),
        Comp::Gz => Box::new(flate2::read::MultiGzDecoder::new(r)),
        Comp::Bz2 => Box::new(bzip2::read::MultiBzDecoder::new(r)),
        Comp::Xz => Box::new(lzma_rust2::XzReader::new(r, true)),
        Comp::Zst => Box::new(ruzstd::decoding::StreamingDecoder::new(r).map_err(|e| std::io::Error::other(e.to_string()))?),
    })
}

fn open(path: &Path) -> std::io::Result<std::io::BufReader<std::fs::File>> {
    Ok(std::io::BufReader::with_capacity(1 << 16, std::fs::File::open(path)?))
}

/// The name of the one file inside `notes.txt.gz`.
fn single_name(path: &Path) -> String {
    let n = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match n.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => n,
    }
}

/// Reads the list of entries of an archive file on disk.
pub fn read_listing(path: &Path) -> Result<Listing, String> {
    let name = path.to_string_lossy();
    let k = kind(&name).ok_or_else(|| "non è un archivio".to_string())?;
    let mut out = Listing::default();
    let push = |out: &mut Listing, it: Item| {
        if it.path.is_empty() {
            return true;
        }
        if out.items.len() >= MAX_ITEMS {
            out.cut = true;
            return false;
        }
        out.items.push(it);
        true
    };
    match k {
        Kind::Zip => {
            let mut z = zip::ZipArchive::new(open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            for i in 0..z.len() {
                let Ok(f) = z.by_index_raw(i) else { continue };
                let p = clean(&f.name().map(|n| n.into_owned()).unwrap_or_default());
                let it = Item { path: p, is_dir: f.is_dir(), size: f.size(), modified: f.last_modified().and_then(zip_ms) };
                if !push(&mut out, it) {
                    break;
                }
            }
        }
        Kind::SevenZ => {
            let a = sevenz_rust2::Archive::open(path).map_err(|e| e.to_string())?;
            for e in &a.files {
                let modified = e.has_last_modified_date.then(|| std::time::SystemTime::from(e.last_modified_date)).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
                if !push(&mut out, Item { path: clean(&e.name), is_dir: e.is_directory, size: e.size, modified }) {
                    break;
                }
            }
        }
        Kind::Rar => {
            let a = rar_reader::Archive::open_path(path, rar_reader::Limits::default()).map_err(|e| e.to_string())?;
            for e in a.entries() {
                if e.is_link() {
                    continue;
                }
                let it = Item { path: clean(&e.name), is_dir: e.is_dir(), size: e.size, modified: e.modified.as_ref().and_then(|t| ms(t.unix_seconds())) };
                if !push(&mut out, it) {
                    break;
                }
            }
        }
        Kind::Tar(c) => {
            let mut t = tar::Archive::new(decompress(c, open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?);
            for e in t.entries().map_err(|e| e.to_string())? {
                let e = e.map_err(|e| e.to_string())?;
                let h = e.header();
                let ty = h.entry_type();
                if !(ty.is_file() || ty.is_dir() || ty.is_contiguous()) {
                    continue;
                }
                let p = clean(&e.path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default());
                let it = Item { path: p, is_dir: ty.is_dir(), size: h.size().unwrap_or(0), modified: h.mtime().ok().and_then(|s| ms(s as i64)) };
                if !push(&mut out, it) {
                    break;
                }
            }
        }
        Kind::Single(_) => {
            let m = std::fs::metadata(path).map_err(|e| e.to_string())?;
            // The real size is only known once unpacked: show the packed one.
            let modified = Some(crate::index::mtime_ms(&m)).filter(|&t| t != 0);
            push(&mut out, Item { path: single_name(path), is_dir: false, size: m.len(), modified });
        }
    }
    Ok(out)
}

/// Copies the file `inner` of the archive `path` into `out`.
pub fn copy_out(path: &Path, inner: &str, out: &mut dyn std::io::Write) -> Result<(), String> {
    let name = path.to_string_lossy();
    let k = kind(&name).ok_or_else(|| "non è un archivio".to_string())?;
    let not_found = || format!("{inner}: non trovato nell'archivio");
    match k {
        Kind::Zip => {
            let mut z = zip::ZipArchive::new(open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            let idx = (0..z.len()).find(|&i| z.by_index_raw(i).is_ok_and(|f| !f.is_dir() && f.name().is_ok_and(|n| clean(&n) == inner))).ok_or_else(not_found)?;
            if z.by_index_raw(idx).is_ok_and(|f| f.encrypted()) {
                return Err("file protetto da password".into());
            }
            let mut f = z.by_index(idx).map_err(|e| e.to_string())?;
            std::io::copy(&mut f, out).map_err(|e| e.to_string())?;
        }
        Kind::SevenZ => {
            let mut r = sevenz_rust2::ArchiveReader::open(path, sevenz_rust2::Password::empty()).map_err(|e| e.to_string())?;
            let mut found = false;
            let mut err = None;
            r.for_each_entries(|e, data| {
                if !e.is_directory && clean(e.name()) == inner {
                    found = true;
                    if let Err(x) = std::io::copy(data, out) {
                        err = Some(x.to_string());
                    }
                    return Ok(false);
                }
                // Entries must be read through to reach the next one.
                std::io::copy(data, &mut std::io::sink())?;
                Ok(true)
            })
            .map_err(|e| e.to_string())?;
            if let Some(e) = err {
                return Err(e);
            }
            if !found {
                return Err(not_found());
            }
        }
        Kind::Rar => {
            let mut a = rar_reader::Archive::open_path(path, rar_reader::Limits::default()).map_err(|e| e.to_string())?;
            let idx = a.entries().iter().position(|e| e.is_file() && clean(&e.name) == inner).ok_or_else(not_found)?;
            if a.entries()[idx].encrypted {
                return Err("file protetto da password".into());
            }
            a.extract(idx, out).map_err(|e| e.to_string())?;
        }
        Kind::Tar(c) => {
            let mut t = tar::Archive::new(decompress(c, open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?);
            for e in t.entries().map_err(|e| e.to_string())? {
                let mut e = e.map_err(|e| e.to_string())?;
                let ty = e.header().entry_type();
                if (ty.is_file() || ty.is_contiguous()) && e.path().is_ok_and(|p| clean(&p.to_string_lossy()) == inner) {
                    std::io::copy(&mut e, out).map_err(|e| e.to_string())?;
                    return Ok(());
                }
            }
            return Err(not_found());
        }
        Kind::Single(c) => {
            if inner != single_name(path) {
                return Err(not_found());
            }
            let mut r = decompress(c, open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            std::io::copy(&mut r, out).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

// ------------------------------------------------------------- copies on disk

/// Where files taken out of archives go: `%TEMP%\Scovo-archivi`.
pub fn temp_root() -> PathBuf {
    std::env::temp_dir().join("Scovo-archivi")
}

fn stamp(path: &Path) -> (u64, i64) {
    std::fs::metadata(path).map(|m| (m.len(), crate::index::mtime_ms(&m))).unwrap_or((0, 0))
}

/// A name that is safe as a single file name on Windows.
fn safe_file_name(name: &str) -> String {
    let n: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let n = n.trim_end_matches(['.', ' ']).to_string();
    let stem = n.split('.').next().unwrap_or("").to_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
    if n.is_empty() || reserved {
        format!("_{n}")
    } else {
        n
    }
}

/// Copies one file out of an archive (once: the same file of the same
/// archive is reused). The copy keeps the file's own name, so it opens
/// with the right program.
fn extract_file(archive: &Path, inner: &str) -> Result<PathBuf, String> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    archive.hash(&mut h);
    inner.hash(&mut h);
    stamp(archive).hash(&mut h);
    let dir = temp_root().join(format!("{:016x}", h.finish()));
    let name = safe_file_name(inner.rsplit('/').next().unwrap_or(inner));
    let dest = dir.join(&name);
    if dest.is_file() {
        return Ok(dest);
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Written under another name first: a half-written copy is never used.
    let part = dir.join(format!("{name}.scovo-tmp"));
    let res = (|| {
        let mut f = std::io::BufWriter::new(std::fs::File::create(&part).map_err(|e| e.to_string())?);
        copy_out(archive, inner, &mut f)?;
        std::io::Write::flush(&mut f).map_err(|e| e.to_string())?;
        drop(f);
        std::fs::rename(&part, &dest).map_err(|e| e.to_string())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    res.map(|_| dest)
}

/// Removes copies older than a day (called once per run).
fn cleanup_old() {
    let Ok(rd) = std::fs::read_dir(temp_root()) else { return };
    let day = std::time::Duration::from_secs(24 * 3600);
    for e in rd.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > day);
        if old {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Listings already read, by archive path and its size and date.
type ListingCache = Mutex<HashMap<(PathBuf, (u64, i64)), Arc<Listing>>>;

fn listing_cache() -> &'static ListingCache {
    static C: OnceLock<ListingCache> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn listing(path: &Path) -> Result<Arc<Listing>, String> {
    let key = (path.to_path_buf(), stamp(path));
    if let Some(l) = listing_cache().lock().get(&key) {
        return Ok(l.clone());
    }
    let l = Arc::new(read_listing(path)?);
    let mut c = listing_cache().lock();
    if c.len() > 32 {
        c.clear();
    }
    c.insert(key, l.clone());
    Ok(l)
}

/// Follows a path through archives inside archives: the archive file on
/// disk (maybe a copy taken out of another archive) and the path in it.
fn resolve(outer: &str, inner: &str) -> Result<(PathBuf, String), String> {
    let mut arch = PathBuf::from(outer);
    let mut inner = inner.to_string();
    for _ in 0..8 {
        let parts: Vec<&str> = inner.split('/').filter(|p| !p.is_empty()).collect();
        let mut nested = None;
        if !parts.is_empty() {
            let l = listing(&arch)?;
            for k in 1..=parts.len() {
                let pre = parts[..k].join("/");
                if is_archive_name(&pre) && l.find_file(&pre).is_some() {
                    nested = Some((pre, parts[k..].join("/")));
                    break;
                }
            }
        }
        match nested {
            Some((pre, rest)) => {
                arch = extract_file(&arch, &pre)?;
                inner = rest;
            }
            None => return Ok((arch, inner)),
        }
    }
    Err("troppi archivi uno dentro l'altro".into())
}

// ------------------------------------------------------------- background work

/// The answer to a question that may take a while.
#[derive(Clone, Debug, PartialEq)]
pub enum State<T> {
    Busy,
    Ready(T),
    Failed(String),
}

#[derive(Clone)]
enum Done {
    List(Arc<Listing>, String),
    File(PathBuf),
}

fn jobs() -> &'static Mutex<HashMap<String, State<Done>>> {
    static J: OnceLock<Mutex<HashMap<String, State<Done>>>> = OnceLock::new();
    J.get_or_init(Default::default)
}

/// Runs `work` once on a thread for `key`, and says how it is going.
fn job(key: String, work: impl FnOnce() -> Result<Done, String> + Send + 'static) -> State<Done> {
    static CLEANED: std::sync::Once = std::sync::Once::new();
    let mut j = jobs().lock();
    if let Some(s) = j.get(&key) {
        return s.clone();
    }
    if j.len() > 256 {
        j.retain(|_, s| matches!(s, State::Busy));
    }
    j.insert(key.clone(), State::Busy);
    drop(j);
    std::thread::spawn(move || {
        CLEANED.call_once(cleanup_old);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err("archivio danneggiato".into()));
        let s = match r {
            Ok(d) => State::Ready(d),
            Err(e) => State::Failed(e),
        };
        jobs().lock().insert(key, s);
    });
    State::Busy
}

fn job_key(what: &str, vpath: &str, outer: &str) -> String {
    let (size, t) = stamp(Path::new(outer));
    format!("{what}\n{vpath}\n{size}\n{t}")
}

/// The folders and files in an archive folder (a path from [`split`]).
pub fn children(vpath: &str) -> State<Vec<Item>> {
    let Some((outer, inner)) = split(vpath) else { return State::Failed("non è un archivio".into()) };
    let key = job_key("list", vpath, &outer);
    match job(key, move || {
        let (arch, dir) = resolve(&outer, &inner)?;
        // The path may name an archive copied out of another: its top.
        let (l, dir) = if dir.is_empty() || listing(&arch)?.find_file(&dir).is_none() { (listing(&arch)?, dir) } else { return Err("non è una cartella".into()) };
        Ok(Done::List(l, dir))
    }) {
        State::Busy => State::Busy,
        State::Failed(e) => State::Failed(e),
        State::Ready(Done::List(l, dir)) => State::Ready(l.children(&dir)),
        State::Ready(_) => State::Failed(String::new()),
    }
}

/// True when the archive has more entries than are shown.
pub fn is_cut(vpath: &str) -> bool {
    let Some((outer, _)) = split(vpath) else { return false };
    matches!(jobs().lock().get(&job_key("list", vpath, &outer)), Some(State::Ready(Done::List(l, _))) if l.cut)
}

/// A file inside an archive copied to a temporary folder, ready to
/// preview or open.
pub fn extract(vpath: &str) -> State<PathBuf> {
    let Some((outer, inner)) = split(vpath) else { return State::Failed("non è un archivio".into()) };
    if inner.is_empty() {
        return State::Ready(PathBuf::from(outer));
    }
    let key = job_key("file", vpath, &outer);
    match job(key, move || {
        let (arch, inner) = resolve(&outer, &inner)?;
        if inner.is_empty() {
            // An archive inside an archive: its copy.
            return Ok(Done::File(arch));
        }
        extract_file(&arch, &inner).map(Done::File)
    }) {
        State::Busy => State::Busy,
        State::Failed(e) => State::Failed(e),
        State::Ready(Done::File(p)) => {
            if p.is_file() {
                State::Ready(p)
            } else {
                // The copy was cleaned away: take it out again.
                jobs().lock().retain(|_, s| !matches!(s, State::Ready(Done::File(q)) if *q == p));
                State::Busy
            }
        }
        State::Ready(_) => State::Failed(String::new()),
    }
}

/// Waits for [`extract`] (for tests and actions that need the file now).
pub fn extract_wait(vpath: &str, timeout: std::time::Duration) -> Result<PathBuf, String> {
    let start = std::time::Instant::now();
    loop {
        match extract(vpath) {
            State::Ready(p) => return Ok(p),
            State::Failed(e) => return Err(e),
            State::Busy if start.elapsed() > timeout => return Err("tempo scaduto".into()),
            State::Busy => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("scovo-arch-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn make_zip(path: &Path, files: &[(&str, &[u8])]) {
        let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (n, b) in files {
            if n.ends_with('/') {
                z.add_directory(n.trim_end_matches('/'), zip::write::SimpleFileOptions::default()).unwrap();
            } else {
                z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(b).unwrap();
            }
        }
        z.finish().unwrap();
    }

    fn wait_children(v: &str) -> Vec<Item> {
        for _ in 0..500 {
            match children(v) {
                State::Ready(c) => return c,
                State::Failed(e) => panic!("{e}"),
                State::Busy => std::thread::sleep(std::time::Duration::from_millis(10)),
            }
        }
        panic!("timeout")
    }

    fn names(v: &[Item]) -> Vec<(String, bool)> {
        let mut n: Vec<(String, bool)> = v.iter().map(|i| (i.name().to_string(), i.is_dir)).collect();
        n.sort();
        n
    }

    #[test]
    fn kinds() {
        assert_eq!(kind("a.zip"), Some(Kind::Zip));
        assert_eq!(kind("A.RAR"), Some(Kind::Rar));
        assert_eq!(kind("x.tar.gz"), Some(Kind::Tar(Comp::Gz)));
        assert_eq!(kind("x.tgz"), Some(Kind::Tar(Comp::Gz)));
        assert_eq!(kind("x.txt.gz"), Some(Kind::Single(Comp::Gz)));
        assert_eq!(kind("x.tar.zst"), Some(Kind::Tar(Comp::Zst)));
        assert_eq!(kind("x.docx"), None);
        assert_eq!(kind("zip"), None);
    }

    #[test]
    fn folders_made_up_from_paths() {
        let l = Listing {
            items: vec![
                Item { path: "Programs/Log/a.mdb".into(), is_dir: false, size: 3, modified: None },
                Item { path: "Programs/Log/b.txt".into(), is_dir: false, size: 4, modified: None },
                Item { path: "Programs".into(), is_dir: true, size: 0, modified: Some(5) },
                Item { path: "readme.txt".into(), is_dir: false, size: 1, modified: Some(7) },
            ],
            cut: false,
        };
        assert_eq!(names(&l.children("")), vec![("Programs".into(), true), ("readme.txt".into(), false)]);
        assert_eq!(l.children("").iter().find(|i| i.is_dir).unwrap().modified, Some(5));
        assert_eq!(names(&l.children("Programs")), vec![("Log".into(), true)]);
        assert_eq!(names(&l.children("Programs/Log/")), vec![("a.mdb".into(), false), ("b.txt".into(), false)]);
        assert!(l.children("nothing").is_empty());
    }

    #[test]
    fn split_paths() {
        let d = tmp("split");
        let z = d.join("Log.zip");
        make_zip(&z, &[("a.txt", b"x")]);
        let zs = z.to_string_lossy().into_owned();
        assert_eq!(split(&zs), Some((zs.clone(), String::new())));
        assert_eq!(split(&join(&join(&zs, "Programs"), "Log")), Some((zs.clone(), "Programs/Log".into())));
        assert!(is_inside(&join(&zs, "a.txt")));
        assert!(!is_inside(&zs));
        assert_eq!(split(&d.join("other.txt").to_string_lossy()), None);
        // A folder whose name looks like an archive is an ordinary folder.
        let f = d.join("dati.zip");
        std::fs::create_dir_all(&f).unwrap();
        assert_eq!(split(&f.join("x.txt").to_string_lossy()), None);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn browse_and_extract_zip_and_nested() {
        let d = tmp("zip");
        let inner = d.join("inner.zip");
        make_zip(&inner, &[("deep/nota.txt", b"dentro dentro")]);
        let inner_bytes = std::fs::read(&inner).unwrap();
        let z = d.join("Log.zip");
        make_zip(&z, &[("Programs/", b""), ("Programs/Log/LastException.txt", b"Exception info"), ("pack/inner.zip", &inner_bytes), ("top.txt", b"ciao")]);
        let zs = z.to_string_lossy().into_owned();
        assert_eq!(names(&wait_children(&zs)), vec![("Programs".into(), true), ("pack".into(), true), ("top.txt".into(), false)]);
        let log = join(&join(&zs, "Programs"), "Log");
        assert_eq!(names(&wait_children(&log)), vec![("LastException.txt".into(), false)]);
        let f = extract_wait(&join(&log, "LastException.txt"), std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "Exception info");
        assert_eq!(f.file_name().unwrap(), "LastException.txt");
        // An archive inside the archive opens like a folder too.
        let nested = join(&join(&zs, "pack"), "inner.zip");
        assert_eq!(names(&wait_children(&nested)), vec![("deep".into(), true)]);
        let nf = extract_wait(&join(&join(&nested, "deep"), "nota.txt"), std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(std::fs::read_to_string(nf).unwrap(), "dentro dentro");
        // Asking for something that is not there fails, it does not hang.
        assert!(extract_wait(&join(&zs, "manca.txt"), std::time::Duration::from_secs(10)).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn tar_family_and_single_files() {
        let d = tmp("tar");
        let mut tb = tar::Builder::new(Vec::new());
        let mut h = tar::Header::new_gnu();
        h.set_size(5);
        h.set_mode(0o644);
        h.set_mtime(1_700_000_000);
        h.set_cksum();
        tb.append_data(&mut h, "src/main.rs", &b"hello"[..]).unwrap();
        let tar_bytes = tb.into_inner().unwrap();
        // .tar.gz
        let tgz = d.join("code.tar.gz");
        let mut gz = flate2::write::GzEncoder::new(std::fs::File::create(&tgz).unwrap(), flate2::Compression::fast());
        gz.write_all(&tar_bytes).unwrap();
        gz.finish().unwrap();
        // .tar.bz2
        let tbz = d.join("code.tar.bz2");
        let mut bz = bzip2::write::BzEncoder::new(std::fs::File::create(&tbz).unwrap(), bzip2::Compression::fast());
        bz.write_all(&tar_bytes).unwrap();
        bz.finish().unwrap();
        // .tar
        let t = d.join("code.tar");
        std::fs::write(&t, &tar_bytes).unwrap();
        for a in [&t, &tgz, &tbz] {
            let s = a.to_string_lossy().into_owned();
            let top = wait_children(&s);
            assert_eq!(names(&top), vec![("src".into(), true)], "{s}");
            let src = wait_children(&join(&s, "src"));
            assert_eq!(src[0].modified, Some(1_700_000_000_000));
            let f = extract_wait(&join(&join(&s, "src"), "main.rs"), std::time::Duration::from_secs(10)).unwrap();
            assert_eq!(std::fs::read(f).unwrap(), b"hello");
        }
        // A single .gz file is a folder holding the file.
        let g = d.join("note.txt.gz");
        let mut gz = flate2::write::GzEncoder::new(std::fs::File::create(&g).unwrap(), flate2::Compression::fast());
        gz.write_all(b"solo").unwrap();
        gz.finish().unwrap();
        let gs = g.to_string_lossy().into_owned();
        assert_eq!(names(&wait_children(&gs)), vec![("note.txt".into(), false)]);
        let f = extract_wait(&join(&gs, "note.txt"), std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(std::fs::read(f).unwrap(), b"solo");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn seven_zip() {
        let d = tmp("7z");
        let src = d.join("src");
        std::fs::create_dir_all(src.join("cartella")).unwrap();
        std::fs::write(src.join("cartella").join("dati.csv"), "a;b\n1;2\n").unwrap();
        let a = d.join("dati.7z");
        sevenz_rust2::compress_to_path(&src, &a).unwrap();
        let s = a.to_string_lossy().into_owned();
        assert_eq!(names(&wait_children(&s)), vec![("cartella".into(), true)]);
        let f = extract_wait(&join(&join(&s, "cartella"), "dati.csv"), std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(std::fs::read_to_string(f).unwrap(), "a;b\n1;2\n");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_file_name("a:b?.txt"), "a_b_.txt");
        assert_eq!(safe_file_name("CON.txt"), "_CON.txt");
        assert_eq!(safe_file_name("ok.pdf"), "ok.pdf");
        assert_eq!(clean("./a\\..\\b//c"), "a/b/c");
    }
}

#[cfg(test)]
mod rar_tests {
    use super::*;

    /// libarchive's own RAR 4 and RAR 5 test archives (tests/archivi).
    #[test]
    fn rar4_and_rar5() {
        for f in ["rar4.rar", "rar5.rar"] {
            let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("archivi").join(f);
            let l = read_listing(&p).unwrap();
            assert!(!l.items.is_empty(), "{f}");
            let file = l.items.iter().find(|i| !i.is_dir && i.size > 0).expect("a file");
            let mut out = Vec::new();
            copy_out(&p, &file.path, &mut out).unwrap();
            assert_eq!(out.len() as u64, file.size, "{f}");
        }
    }
}
