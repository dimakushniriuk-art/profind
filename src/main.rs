// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// Some Windows-only helpers are unused in Linux development builds.
#![cfg_attr(not(windows), allow(dead_code))]

mod app;
mod archive;
mod assist;
mod category;
mod choices;
mod cloud;
mod config;
mod content;
mod copy;
mod log;
mod metadata;
mod natural;
mod offline;
mod engine;
mod markup;
mod watched;
mod together;
mod quality;
mod bench;
mod summary;
mod explorer;
mod folders;
mod extract;
mod i18n;
mod icons;
mod index;
#[cfg(windows)]
mod elevate;
#[cfg(windows)]
mod mft;
mod ocr;
mod outlook;
#[cfg(windows)]
mod os_ui;
mod platform;
mod player;
mod plugins;
mod preview;
mod query;
mod recent;
mod rich;
mod search;
mod setup;
mod tags;
mod dupes;
mod docpdf;
mod cad;
mod semantic;
mod theme;
mod thumbs;
mod throttle;
mod undo;
mod bulkrename;
mod cleanup;
mod collections;
mod rules;
mod guard;
mod health;
mod private;
mod shred;
mod update;
mod vision;
mod walk;
#[cfg(test)]
mod robustness;

const ICON_PNG: &[u8] = include_bytes!("../icons/icon.png");

pub fn icon_rgba() -> (Vec<u8>, u32, u32) {
    match image::load_from_memory(ICON_PNG) {
        Ok(img) => {
            let img = img.to_rgba8();
            let (w, h) = img.dimensions();
            (img.into_raw(), w, h)
        }
        Err(_) => (vec![0; 4], 1, 1),
    }
}

/// `scovo.exe --self-test`: indexes, saves, loads and searches a small
/// folder, reads text and pictures, without opening a window. CI runs it on
/// real x64 and ARM64 Windows machines. Exit code 0 = everything works.
fn self_test() -> i32 {
    use std::time::Instant;
    let dir = std::env::temp_dir().join(format!("scovo-self-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut failed = 0;
    let mut check = |what: &str, ok: bool, t: Instant| {
        println!("{} {what} ({:.1} ms)", if ok { "OK  " } else { "FAIL" }, t.elapsed().as_secs_f64() * 1000.0);
        failed += !ok as i32;
    };
    let t = Instant::now();
    let made = std::fs::create_dir_all(dir.join("Foto")).is_ok()
        && std::fs::write(dir.join("fattura 2026 marzo.txt"), "Fattura numero 12 per lavori di facciata").is_ok()
        && std::fs::write(dir.join("note.md"), "# Note\nnulla").is_ok()
        && {
            let img = image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([(x * 4) as u8, (y * 5) as u8, 128]));
            img.save(dir.join("Foto").join("mare.png")).is_ok()
        };
    check("file di prova", made, t);
    let root = dir.to_string_lossy().into_owned();
    let t = Instant::now();
    let recs = walk::scan_with(&root, &|_| false);
    check("scansione cartella", recs.len() >= 4, t);
    let t = Instant::now();
    let mut ix = index::Index::new();
    let slot = ix.add_root(root.clone());
    ix.add_records(slot, 0, recs);
    let snap = dir.join("indice.bin");
    let back = ix.save(&snap, 1).ok().and_then(|_| index::Index::load(&snap, 1));
    check("indice salvato e ricaricato", back.as_ref().is_some_and(|b| b.len() == ix.len()), t);
    let cfg = config::Config::default();
    for (q, want) in [("fattura", "fattura 2026 marzo.txt"), ("fatrura", "fattura 2026 marzo.txt"), ("*.png", "mare.png"), ("ext:md", "note.md")] {
        let t = Instant::now();
        let hits = search::run(&ix, &query::Query::parse(q, &[]), search::Order { cfg: &cfg }, 10);
        let ok = hits.top.iter().any(|&i| ix.full_path(i).ends_with(want));
        check(&format!("ricerca \"{q}\""), ok, t);
    }
    let t = Instant::now();
    let text = extract::extract(&dir.join("fattura 2026 marzo.txt"), false).unwrap_or_default();
    check("lettura contenuto", text.contains("facciata"), t);
    let t = Instant::now();
    let pic = image::open(dir.join("Foto").join("mare.png")).ok();
    let input = pic.as_ref().and_then(|p| {
        let rgba = p.to_rgba8();
        vision::to_input(rgba.as_raw(), rgba.width() as usize, rgba.height() as usize)
    });
    check("lettura immagini", input.is_some_and(|v| v.len() == 3 * 224 * 224), t);
    let t = Instant::now();
    check("somiglianza immagini", vision::dhash(&dir.join("Foto").join("mare.png").to_string_lossy()).is_some(), t);
    let _ = std::fs::remove_dir_all(&dir);
    println!("Scovo {} {}: {}", env!("CARGO_PKG_VERSION"), std::env::consts::ARCH, if failed == 0 { "tutto a posto" } else { "ci sono errori" });
    failed
}

fn main() -> eframe::Result {
    log::install_panic_hook();
    if std::env::args().any(|a| a == "--bench") {
        let args: Vec<String> = std::env::args().collect();
        let ev = args.iter().position(|a| a == "--everything").and_then(|i| args.get(i + 1)).map(std::path::PathBuf::from);
        std::process::exit(bench::bench(ev));
    }
    if std::env::args().any(|a| a == "--self-test") {
        // A window program has no console: CI reads the output from a file
        // (Start-Process -RedirectStandardOutput) and checks the exit code.
        std::process::exit(self_test());
    }
    // The small elevated copy that reads NTFS volumes for the window.
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().collect();
        if let Some(i) = args.iter().position(|a| a == "--indexer") {
            elevate::serve(args.get(i + 1).map(String::as_str).unwrap_or(""), args.iter().any(|a| a == "notask"));
            return Ok(());
        }
    }
    if std::env::args().any(|a| a == "--unregister") {
        std::process::exit(setup::unregister(std::env::args().any(|a| a == "--elevated-cleanup")));
    }
    update::cleanup();
    // "Cerca con Scovo qui" from Explorer: leave the folder for the window
    // (this copy, or the one already running).
    {
        let args: Vec<String> = std::env::args().collect();
        if let Some(dir) = args.iter().position(|a| a == "--in").and_then(|i| args.get(i + 1)) {
            explorer::request_folder(dir);
        }
        // Double click on a shared list of folders (.scovo).
        if let Some(f) = args.iter().skip(1).find(|a| a.to_lowercase().ends_with(".scovo")) {
            folders::request_import(f);
        }
    }
    if !platform::single_instance() {
        platform::activate_existing(app::TITLE);
        return Ok(());
    }

    let cfg = config::Config::load();
    plugins::reload(&cfg.plugins_off);
    std::thread::spawn(|| {
        folders::register_file_type();
        setup::refresh_installed_version();
    });
    let geom = cfg.window;
    let win_w = app::clamp_width(cfg.window_width);
    let start_hidden = std::env::args().any(|a| a == "--background");
    let engine = engine::Engine::new(cfg);
    let (rgba, width, height) = icon_rgba();

    let viewport = egui::ViewportBuilder::default()
        .with_title(app::TITLE)
        .with_app_id("scovo")
        .with_inner_size([win_w, app::WIN_H])
        .with_min_inner_size([300.0, 500.0])
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_always_on_top()
        // OLE drag and drop: files dragged in, and out to Explorer.
        .with_drag_and_drop(true)
        .with_taskbar(false)
        .with_icon(egui::IconData { rgba, width, height });

    let _ = geom; // position and size are applied when the window is shown
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    eframe::run_native(app::TITLE, options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, engine, start_hidden)))))
}
