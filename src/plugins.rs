//! Plugins written in Rust and compiled to WebAssembly (`*.wasm` in the
//! `plugins` folder next to the settings). They run in a sandbox (wasmi):
//! no files, network or system calls, a memory cap and a time budget, so a
//! plugin can only turn the bytes Scovo gives it into text.
//!
//! What a plugin exports (see `PLUGINS.md` and `plugins/esempio`):
//! - `memory`, and `scovo_alloc(len) -> ptr` for Scovo to write inputs;
//! - `scovo_info() -> i64`: JSON `{"name", "version", "extensions": [..],
//!   "commands": [{"id", "label"}]}`;
//! - `scovo_extract(ptr, len) -> i64` (optional): file bytes in, text out,
//!   used for content search and the preview of its extensions;
//! - `scovo_command(id_ptr, id_len, path_ptr, path_len, data_ptr, data_len)
//!   -> i64` (optional): a command on one file, the text is shown to the user.
//!
//! Results are returned as `(ptr << 32) | len` of UTF-8 in the plugin memory.

use parking_lot::RwLock;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use wasmi::{Config as WasmConfig, Engine, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, TypedFunc};

/// Instructions a single call may run (a few seconds at most).
const FUEL: u64 = 3_000_000_000;
const MEMORY_CAP: usize = 256 << 20;
/// Files larger than this are not handed to plugins.
pub const MAX_INPUT: u64 = 64 << 20;

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Command {
    pub id: String,
    pub label: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Info {
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub commands: Vec<Command>,
}

pub struct Plugin {
    pub file: PathBuf,
    pub info: Info,
    engine: Engine,
    module: Module,
    fuel: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LoadError {
    NotWasm,
    MissingExport(&'static str),
    BadInfo(String),
    Trap(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::NotWasm => write!(f, "non è un modulo WebAssembly valido"),
            LoadError::MissingExport(e) => write!(f, "manca la funzione {e}"),
            LoadError::BadInfo(e) => write!(f, "scovo_info non valido: {e}"),
            LoadError::Trap(e) => write!(f, "errore nel plugin: {e}"),
        }
    }
}

struct Call {
    store: Store<StoreLimits>,
    memory: Memory,
    alloc: TypedFunc<i32, i32>,
    instance: wasmi::Instance,
}

impl Plugin {
    pub fn load(file: &Path, bytes: &[u8]) -> Result<Plugin, LoadError> {
        Self::load_with(file, bytes, FUEL)
    }

    fn load_with(file: &Path, bytes: &[u8], fuel: u64) -> Result<Plugin, LoadError> {
        let mut cfg = WasmConfig::default();
        cfg.consume_fuel(true);
        let engine = Engine::new(&cfg);
        let module = Module::new(&engine, bytes).map_err(|_| LoadError::NotWasm)?;
        let mut p = Plugin { file: file.to_path_buf(), info: Info { name: String::new(), version: String::new(), extensions: vec![], commands: vec![] }, engine, module, fuel };
        let mut c = p.start()?;
        let f = c.instance.get_typed_func::<(), i64>(&c.store, "scovo_info").map_err(|_| LoadError::MissingExport("scovo_info"))?;
        let packed = f.call(&mut c.store, ()).map_err(|e| LoadError::Trap(e.to_string()))?;
        let json = c.read(packed).ok_or_else(|| LoadError::BadInfo("risultato fuori dalla memoria".into()))?;
        let mut info: Info = serde_json::from_str(&json).map_err(|e| LoadError::BadInfo(e.to_string()))?;
        if info.name.trim().is_empty() {
            info.name = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        for e in &mut info.extensions {
            *e = e.trim_start_matches('.').to_lowercase();
        }
        if !info.extensions.is_empty() && c.instance.get_typed_func::<(i32, i32), i64>(&c.store, "scovo_extract").is_err() {
            return Err(LoadError::MissingExport("scovo_extract"));
        }
        if !info.commands.is_empty() && c.instance.get_typed_func::<(i32, i32, i32, i32, i32, i32), i64>(&c.store, "scovo_command").is_err() {
            return Err(LoadError::MissingExport("scovo_command"));
        }
        p.info = info;
        Ok(p)
    }

    /// A fresh instance for each call: no state survives between files.
    fn start(&self) -> Result<Call, LoadError> {
        let limits = StoreLimitsBuilder::new().memory_size(MEMORY_CAP).build();
        let mut store = Store::new(&self.engine, limits);
        store.limiter(|l| l);
        store.set_fuel(self.fuel).map_err(|e| LoadError::Trap(e.to_string()))?;
        let linker = Linker::<StoreLimits>::new(&self.engine);
        let instance = linker.instantiate_and_start(&mut store, &self.module).map_err(|e| LoadError::Trap(e.to_string()))?;
        let memory = instance.get_memory(&store, "memory").ok_or(LoadError::MissingExport("memory"))?;
        let alloc = instance.get_typed_func::<i32, i32>(&store, "scovo_alloc").map_err(|_| LoadError::MissingExport("scovo_alloc"))?;
        Ok(Call { store, memory, alloc, instance })
    }

    pub fn handles(&self, ext: &str) -> bool {
        self.info.extensions.iter().any(|e| e == ext)
    }

    pub fn extract(&self, data: &[u8]) -> Result<String, LoadError> {
        let mut c = self.start()?;
        let f = c.instance.get_typed_func::<(i32, i32), i64>(&c.store, "scovo_extract").map_err(|_| LoadError::MissingExport("scovo_extract"))?;
        let (p, n) = c.write(data)?;
        let packed = f.call(&mut c.store, (p, n)).map_err(|e| LoadError::Trap(e.to_string()))?;
        c.read(packed).ok_or_else(|| LoadError::Trap("risultato fuori dalla memoria".into()))
    }

    pub fn command(&self, id: &str, path: &str, data: &[u8]) -> Result<String, LoadError> {
        let mut c = self.start()?;
        let f = c
            .instance
            .get_typed_func::<(i32, i32, i32, i32, i32, i32), i64>(&c.store, "scovo_command")
            .map_err(|_| LoadError::MissingExport("scovo_command"))?;
        let (ip, il) = c.write(id.as_bytes())?;
        let (pp, pl) = c.write(path.as_bytes())?;
        let (dp, dl) = c.write(data)?;
        let packed = f.call(&mut c.store, (ip, il, pp, pl, dp, dl)).map_err(|e| LoadError::Trap(e.to_string()))?;
        c.read(packed).ok_or_else(|| LoadError::Trap("risultato fuori dalla memoria".into()))
    }
}

impl Call {
    fn write(&mut self, data: &[u8]) -> Result<(i32, i32), LoadError> {
        let len = i32::try_from(data.len()).map_err(|_| LoadError::Trap("file troppo grande".into()))?;
        let ptr = self.alloc.call(&mut self.store, len).map_err(|e| LoadError::Trap(e.to_string()))?;
        self.memory.write(&mut self.store, ptr as u32 as usize, data).map_err(|e| LoadError::Trap(e.to_string()))?;
        Ok((ptr, len))
    }

    fn read(&self, packed: i64) -> Option<String> {
        let ptr = (packed as u64 >> 32) as usize;
        let len = (packed as u64 & 0xffff_ffff) as usize;
        let mem = self.memory.data(&self.store);
        let bytes = mem.get(ptr..ptr.checked_add(len)?)?;
        Some(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// A plugin file and what happened when it was loaded.
pub struct Entry {
    pub file: PathBuf,
    pub plugin: Option<Arc<Plugin>>,
    pub error: Option<String>,
}

fn registry() -> &'static RwLock<Vec<Entry>> {
    static R: OnceLock<RwLock<Vec<Entry>>> = OnceLock::new();
    R.get_or_init(|| RwLock::new(Vec::new()))
}

pub fn dir() -> PathBuf {
    crate::config::Config::data_dir().join("plugins")
}

/// (Re)loads every `*.wasm` in the plugins folder; `off` lists the file
/// names the user turned off.
pub fn reload(off: &[String]) {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir()) {
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wasm"))).collect();
        files.sort();
        for f in files {
            let name = f.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            if off.iter().any(|o| o.eq_ignore_ascii_case(&name)) {
                out.push(Entry { file: f, plugin: None, error: None });
                continue;
            }
            match std::fs::read(&f).map_err(|e| e.to_string()).and_then(|b| Plugin::load(&f, &b).map_err(|e| e.to_string())) {
                Ok(p) => out.push(Entry { file: f, plugin: Some(Arc::new(p)), error: None }),
                Err(e) => {
                    crate::log::error(&format!("plugin {name}: {e}"));
                    out.push(Entry { file: f, plugin: None, error: Some(e) });
                }
            }
        }
    }
    *registry().write() = out;
}

/// Name, file name, extensions and commands of each plugin file, for the
/// settings page. `None` info = turned off or failed (with the reason).
pub fn list() -> Vec<(String, Option<Info>, Option<String>)> {
    registry()
        .read()
        .iter()
        .map(|e| (e.file.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), e.plugin.as_ref().map(|p| p.info.clone()), e.error.clone()))
        .collect()
}

pub fn for_extension(ext: &str) -> Option<Arc<Plugin>> {
    if ext.is_empty() {
        return None;
    }
    registry().read().iter().filter_map(|e| e.plugin.clone()).find(|p| p.handles(ext))
}

/// Every plugin command: (plugin, command).
pub fn commands() -> Vec<(Arc<Plugin>, Command)> {
    registry().read().iter().filter_map(|e| e.plugin.clone()).flat_map(|p| p.info.commands.clone().into_iter().map(move |c| (p.clone(), c))).collect()
}

/// Text of a file through the plugin that handles its extension.
pub fn extract(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let p = for_extension(&ext)?;
    if std::fs::metadata(path).ok()?.len() > MAX_INPUT {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    p.extract(&data).map_err(|e| crate::log::error(&format!("plugin {}: {e}", p.info.name))).ok().filter(|t| !t.trim().is_empty())
}

/// Runs a command on a file and returns the text to show.
pub fn run(plugin: &Plugin, id: &str, path: &str) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let data = if meta.is_file() && meta.len() <= MAX_INPUT { std::fs::read(path).map_err(|e| e.to_string())? } else { Vec::new() };
    plugin.command(id, path, &data).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny plugin written by hand: extracts upper-cased text from `.up`
    /// files and has one command that answers with the path.
    const UPPER: &str = r#"
    (module
      (memory (export "memory") 2)
      (global $next (mut i32) (i32.const 1024))
      (data (i32.const 16) "{\"name\":\"Maiuscole\",\"version\":\"1.0\",\"extensions\":[\".UP\"],\"commands\":[{\"id\":\"eco\",\"label\":\"Eco\"}]}")
      (func (export "scovo_alloc") (param $n i32) (result i32)
        (local $p i32)
        (local.set $p (global.get $next))
        (global.set $next (i32.add (global.get $next) (local.get $n)))
        (local.get $p))
      (func (export "scovo_info") (result i64)
        (i64.or (i64.shl (i64.const 16) (i64.const 32)) (i64.const 97)))
      (func (export "scovo_extract") (param $p i32) (param $n i32) (result i64)
        (local $i i32) (local $c i32)
        (block $done
          (loop $l
            (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
            (local.set $c (i32.load8_u (i32.add (local.get $p) (local.get $i))))
            (if (i32.and (i32.ge_u (local.get $c) (i32.const 97)) (i32.le_u (local.get $c) (i32.const 122)))
              (then (i32.store8 (i32.add (local.get $p) (local.get $i)) (i32.sub (local.get $c) (i32.const 32)))))
            (local.set $i (i32.add (local.get $i) (i32.const 1)))
            (br $l)))
        (i64.or (i64.shl (i64.extend_i32_u (local.get $p)) (i64.const 32)) (i64.extend_i32_u (local.get $n))))
      (func (export "scovo_command") (param i32 i32 i32 i32 i32 i32) (result i64)
        (i64.or (i64.shl (i64.extend_i32_u (local.get 2)) (i64.const 32)) (i64.extend_i32_u (local.get 3))))
    )"#;

    const LOOP: &str = r#"
    (module
      (memory (export "memory") 1)
      (func (export "scovo_alloc") (param i32) (result i32) (i32.const 0))
      (func (export "scovo_info") (result i64) (loop $l (br $l)) (i64.const 0))
    )"#;

    #[test]
    fn runs_a_plugin() {
        let wasm = wat::parse_str(UPPER).unwrap();
        let p = Plugin::load(Path::new("maiuscole.wasm"), &wasm).unwrap();
        assert_eq!(p.info.name, "Maiuscole");
        assert!(p.handles("up"));
        assert_eq!(p.info.commands, vec![Command { id: "eco".into(), label: "Eco".into() }]);
        assert_eq!(p.extract(b"ciao mondo 2026").unwrap(), "CIAO MONDO 2026");
        assert_eq!(p.command("eco", "C:\\a.up", b"x").unwrap(), "C:\\a.up");
    }

    /// The example plugin in `plugins/esempio`, when it has been built
    /// (CI builds it before the tests).
    #[test]
    fn example_plugin() {
        let f = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins/esempio/target/wasm32-unknown-unknown/release/scovo_plugin_sottotitoli.wasm");
        let Ok(wasm) = std::fs::read(&f) else {
            eprintln!("plugin di esempio non compilato, salto");
            return;
        };
        let p = Plugin::load(&f, &wasm).unwrap();
        assert_eq!(p.info.name, "Sottotitoli");
        assert!(p.handles("srt") && p.handles("vtt"));
        let srt = "1\n00:00:01,000 --> 00:00:03,000\n<i>Ciao, come stai?</i>\n\n2\n00:00:04,000 --> 00:00:05,000\nBene grazie\n";
        assert_eq!(p.extract(srt.as_bytes()).unwrap(), "Ciao, come stai?\nBene grazie\n");
        assert_eq!(p.command("parole", "C:\\film\\a.srt", b"uno due tre").unwrap(), "a.srt\n\nParole: 3\nRighe: 1\nCaratteri: 11");
    }

    #[test]
    fn endless_plugin_is_stopped() {
        let wasm = wat::parse_str(LOOP).unwrap();
        assert!(matches!(Plugin::load_with(Path::new("loop.wasm"), &wasm, 5_000_000), Err(LoadError::Trap(_))));
        assert_eq!(Plugin::load(Path::new("x.wasm"), b"not wasm").err(), Some(LoadError::NotWasm));
    }
}
