// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// Some Windows-only helpers are unused in Linux development builds.
#![cfg_attr(not(windows), allow(dead_code))]

mod app;
mod assist;
mod category;
mod config;
mod content;
mod log;
mod metadata;
mod natural;
mod engine;
mod extract;
mod i18n;
mod icons;
mod index;
#[cfg(windows)]
mod elevate;
#[cfg(windows)]
mod mft;
mod ocr;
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
mod tags;
mod dupes;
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

fn main() -> eframe::Result {
    log::install_panic_hook();
    // The small elevated copy that reads NTFS volumes for the window.
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().collect();
        if let Some(i) = args.iter().position(|a| a == "--indexer") {
            elevate::serve(args.get(i + 1).map(String::as_str).unwrap_or(""), args.iter().any(|a| a == "notask"));
            return Ok(());
        }
    }
    update::cleanup();
    if !platform::single_instance() {
        platform::activate_existing(app::TITLE);
        return Ok(());
    }

    let cfg = config::Config::load();
    plugins::reload(&cfg.plugins_off);
    let geom = cfg.window;
    let start_hidden = std::env::args().any(|a| a == "--background");
    let engine = engine::Engine::new(cfg);
    let (rgba, width, height) = icon_rgba();

    let viewport = egui::ViewportBuilder::default()
        .with_title(app::TITLE)
        .with_app_id("scovo")
        .with_inner_size([app::WIDTH, app::HEIGHT])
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
