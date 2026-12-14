//! Colours and fonts.

use egui::{Color32, FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Palette {
    pub text: Color32,
    pub text2: Color32,
    pub text3: Color32,
    pub glass: Color32,
    pub sheen: Color32,
    pub line: Color32,
    pub edge: Color32,
    pub chip: Color32,
    pub chip_hover: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub sel: Color32,
    pub mark: Color32,
    pub ok: Color32,
    pub busy: Color32,
}

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied_const(r, g, b, a)
}

pub const DARK: Palette = Palette {
    text: rgba(255, 255, 255, 240),
    text2: rgba(255, 255, 255, 150),
    text3: rgba(255, 255, 255, 100),
    glass: rgba(28, 28, 34, 110),
    sheen: rgba(255, 255, 255, 16),
    line: rgba(255, 255, 255, 24),
    edge: rgba(255, 255, 255, 40),
    chip: rgba(255, 255, 255, 18),
    chip_hover: rgba(255, 255, 255, 32),
    accent: rgba(61, 139, 255, 255),
    accent_soft: rgba(61, 139, 255, 80),
    sel: rgba(255, 255, 255, 26),
    mark: rgba(255, 214, 106, 255),
    ok: rgba(52, 199, 89, 255),
    busy: rgba(255, 159, 10, 255),
};

pub const LIGHT: Palette = Palette {
    text: rgba(0, 0, 0, 225),
    text2: rgba(0, 0, 0, 140),
    text3: rgba(0, 0, 0, 100),
    glass: rgba(255, 255, 255, 110),
    sheen: rgba(255, 255, 255, 120),
    line: rgba(0, 0, 0, 18),
    edge: rgba(255, 255, 255, 180),
    chip: rgba(0, 0, 0, 12),
    chip_hover: rgba(0, 0, 0, 22),
    accent: rgba(10, 108, 255, 255),
    accent_soft: rgba(10, 108, 255, 46),
    sel: rgba(0, 0, 0, 16),
    mark: rgba(178, 106, 0, 255),
    ok: rgba(40, 170, 70, 255),
    busy: rgba(230, 130, 0, 255),
};

/// Top and bottom colour of each category's icon tile.
pub fn cat_colors(cat: u8) -> (Color32, Color32) {
    match cat {
        1 => (rgba(90, 176, 255, 255), rgba(47, 124, 240, 255)),
        2 => (rgba(255, 107, 94, 255), rgba(224, 56, 44, 255)),
        3 => (rgba(79, 140, 255, 255), rgba(37, 87, 214, 255)),
        4 => (rgba(255, 179, 64, 255), rgba(240, 128, 26, 255)),
        5 => (rgba(194, 123, 255, 255), rgba(138, 61, 240, 255)),
        6 => (rgba(255, 95, 162, 255), rgba(224, 45, 116, 255)),
        7 => (rgba(201, 162, 107, 255), rgba(154, 116, 64, 255)),
        8 => (rgba(61, 214, 165, 255), rgba(22, 163, 122, 255)),
        9 => (rgba(107, 124, 255, 255), rgba(69, 82, 214, 255)),
        _ => (rgba(154, 163, 178, 255), rgba(107, 115, 131, 255)),
    }
}

pub const BOLD: &str = "bold";

pub fn bold() -> FontFamily {
    FontFamily::Name(BOLD.into())
}

/// Uses Segoe UI from Windows when available; egui's built-in font otherwise.
pub fn install_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::default();
    let dir = std::env::var("WINDIR").map(|w| format!("{w}\\Fonts")).unwrap_or_default();
    let regular = std::fs::read(format!("{dir}\\segoeui.ttf")).ok();
    let semibold = std::fs::read(format!("{dir}\\seguisb.ttf")).ok();

    if let Some(bytes) = regular {
        defs.font_data.insert("segoe".into(), Arc::new(FontData::from_owned(bytes)));
        defs.families.entry(FontFamily::Proportional).or_default().insert(0, "segoe".into());
    }
    let mut bold_stack = Vec::new();
    if let Some(bytes) = semibold {
        defs.font_data.insert("segoe-sb".into(), Arc::new(FontData::from_owned(bytes)));
        bold_stack.push("segoe-sb".to_string());
    }
    bold_stack.extend(defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    defs.families.insert(bold(), bold_stack);
    ctx.set_fonts(defs);
}
