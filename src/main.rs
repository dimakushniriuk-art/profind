// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// Some Windows-only helpers are unused in Linux development builds.
#![cfg_attr(not(windows), allow(dead_code))]

mod app;
mod category;
mod engine;
mod index;
#[cfg(windows)]
mod mft;
#[cfg(windows)]
mod os_ui;
mod platform;
mod search;
mod theme;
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
    if !platform::single_instance() {
        platform::activate_existing(app::TITLE);
        return Ok(());
    }

    let engine = engine::Engine::new();
    let (rgba, width, height) = icon_rgba();

    let viewport = egui::ViewportBuilder::default()
        .with_title(app::TITLE)
        .with_app_id("profind")
        .with_inner_size([app::WIDTH, app::HEIGHT])
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_icon(egui::IconData { rgba, width, height });

    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    eframe::run_native(app::TITLE, options, Box::new(|cc| Ok(Box::new(app::App::new(cc, engine)))))
}
