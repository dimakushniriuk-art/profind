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
    /// Opaque-ish surface for menus and popups.
    pub menu: Color32,
}

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied_const(r, g, b, a)
}

pub const DARK: Palette = Palette {
    text: rgba(255, 255, 255, 240),
    text2: rgba(255, 255, 255, 185),
    text3: rgba(255, 255, 255, 140),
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
    menu: rgba(40, 40, 46, 245),
};

pub const LIGHT: Palette = Palette {
    text: rgba(0, 0, 0, 225),
    text2: rgba(0, 0, 0, 175),
    text3: rgba(0, 0, 0, 135),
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
    menu: rgba(250, 250, 252, 248),
};

/// The palette in use. `solid` ("reduce transparency") replaces the glass
/// with an opaque surface, for readability.
pub fn palette(dark: bool, solid: bool) -> Palette {
    let mut p = if dark { DARK } else { LIGHT };
    if solid {
        p.glass = if dark { rgba(30, 30, 36, 250) } else { rgba(246, 246, 248, 250) };
        p.sheen = Color32::TRANSPARENT;
    }
    p
}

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
        9 => (rgba(120, 132, 160, 255), rgba(74, 84, 110, 255)),
        10 => (rgba(70, 200, 110, 255), rgba(24, 140, 70, 255)),
        11 => (rgba(255, 140, 80, 255), rgba(222, 86, 40, 255)),
        12 => (rgba(79, 140, 255, 255), rgba(37, 87, 214, 255)),
        13 => (rgba(140, 150, 170, 255), rgba(90, 100, 120, 255)),
        14 => (rgba(70, 200, 110, 255), rgba(24, 140, 70, 255)),
        15 => (rgba(200, 60, 80, 255), rgba(150, 30, 50, 255)),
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

/// Styles egui's standard widgets (used on the settings page and in menus)
/// so they match the glass look.
pub fn apply_style(ctx: &egui::Context, p: &Palette, dark: bool) {
    use egui::{CornerRadius, Stroke};
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.override_text_color = Some(p.text);
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = p.menu;
    v.window_stroke = Stroke::new(1.0, p.edge);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(10);
    v.extreme_bg_color = p.chip;
    v.faint_bg_color = p.chip;
    v.selection.bg_fill = p.accent_soft;
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.hyperlink_color = p.accent;
    for (w, fill) in [
        (&mut v.widgets.inactive, p.chip),
        (&mut v.widgets.hovered, p.chip_hover),
        (&mut v.widgets.active, p.accent_soft),
        (&mut v.widgets.open, p.chip_hover),
    ] {
        w.weak_bg_fill = fill;
        w.bg_fill = fill;
        w.bg_stroke = Stroke::NONE;
        w.corner_radius = CornerRadius::same(7);
        w.fg_stroke.color = p.text;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    v.widgets.noninteractive.fg_stroke.color = p.text2;
    ctx.set_visuals(v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.interact_size.y = 26.0;
    });
}
