//! The search window, drawn with egui on a translucent system backdrop.

use crate::category as cat;
use crate::engine::{Engine, Item, Results, Status};
use crate::platform;
use crate::theme::{self, Palette};
use egui::text::{LayoutJob, TextFormat};
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, Event, FontFamily, FontId, Key, Mesh, Modifiers,
    Pos2, Rect, Sense, Shape, Stroke, StrokeKind, UiBuilder,
};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub const TITLE: &str = "ProFind";
pub const WIDTH: f32 = 860.0;
pub const HEIGHT: f32 = 540.0;

const HEADER_H: f32 = 64.0;
const CHIPS_H: f32 = 44.0;
const FOOTER_H: f32 = 34.0;
const ROW_H: f32 = 48.0;

/// Filter chips: (category, label). `None` = everything.
const CHIPS: &[(Option<u8>, &str)] = &[
    (None, "Tutto"),
    (Some(cat::FOLDER), "Cartelle"),
    (Some(cat::PDF), "PDF"),
    (Some(cat::DOCUMENT), "Documenti"),
    (Some(cat::IMAGE), "Immagini"),
    (Some(cat::VIDEO), "Video"),
    (Some(cat::AUDIO), "Audio"),
    (Some(cat::ARCHIVE), "Archivi"),
    (Some(cat::CODE), "Codice"),
    (Some(cat::APP), "App"),
];

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// State shared with the hotkey, keyboard hook and tray threads.
pub struct Shared {
    pub ctx: egui::Context,
    pub hwnd: isize,
    just_shown: AtomicBool,
    shown_at: AtomicU64,
}

impl Shared {
    pub fn show(&self) {
        self.shown_at.store(now_ms(), Ordering::Relaxed);
        self.just_shown.store(true, Ordering::Relaxed);
        platform::present(self.hwnd);
        self.ctx.request_repaint();
    }

    pub fn hide(&self) {
        platform::hide(self.hwnd);
    }

    pub fn toggle(&self) {
        if platform::is_foreground(self.hwnd) {
            self.hide();
        } else {
            self.show();
        }
    }
}

pub struct App {
    engine: Arc<Engine>,
    shared: Arc<Shared>,
    query: String,
    chip: usize,
    /// Latest search issued, and the newest finished result.
    seq: u64,
    inbox: Arc<Mutex<Option<(u64, Results)>>>,
    results: Option<Results>,
    sel: usize,
    scroll_to_sel: bool,
    was_focused: bool,
    indexing_seen: bool,
    glass_dark: Option<bool>,
    #[cfg(windows)]
    _os: crate::os_ui::OsUi,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, engine: Arc<Engine>) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        let hwnd = window_handle(cc);
        platform::round_corners(hwnd);

        let shared = Arc::new(Shared {
            ctx: cc.egui_ctx.clone(),
            hwnd,
            just_shown: AtomicBool::new(true),
            shown_at: AtomicU64::new(now_ms()),
        });

        let ctx = cc.egui_ctx.clone();
        engine.rebuild(move |_| ctx.request_repaint());

        let s = shared.clone();
        platform::on_double_ctrl(move || s.toggle());

        // Development aid: start with a query (used for screenshots).
        #[cfg(debug_assertions)]
        let query = std::env::var("PROFIND_QUERY").unwrap_or_default();
        #[cfg(not(debug_assertions))]
        let query = String::new();

        App {
            #[cfg(windows)]
            _os: crate::os_ui::OsUi::new(shared.clone(), engine.clone()),
            engine,
            shared,
            query,
            chip: 0,
            seq: 0,
            inbox: Arc::new(Mutex::new(None)),
            results: None,
            sel: 0,
            scroll_to_sel: false,
            was_focused: false,
            indexing_seen: true,
            glass_dark: None,
        }
    }

    fn dark(&self, ctx: &egui::Context) -> bool {
        ctx.system_theme().map(|t| t == egui::Theme::Dark).unwrap_or(true)
    }

    fn start_search(&mut self) {
        self.seq += 1;
        let seq = self.seq;
        let text = self.query.clone();
        let cats: Vec<u8> = CHIPS[self.chip].0.into_iter().collect();
        let engine = self.engine.clone();
        let inbox = self.inbox.clone();
        let ctx = self.shared.ctx.clone();
        std::thread::spawn(move || {
            let res = engine.search(&text, &cats, 300);
            let mut slot = inbox.lock();
            if slot.as_ref().is_none_or(|(s, _)| *s < seq) {
                *slot = Some((seq, res));
            }
            ctx.request_repaint();
        });
    }

    fn selected(&self) -> Option<&Item> {
        self.results.as_ref().and_then(|r| r.items.get(self.sel))
    }

    fn open_selected(&mut self, reveal: bool) {
        if let Some(it) = self.selected() {
            let path = it.path.clone();
            self.shared.hide();
            if reveal {
                platform::reveal(&path);
            } else {
                platform::open(&path);
            }
        }
    }

    fn set_chip(&mut self, i: usize) {
        self.chip = i % CHIPS.len();
        self.start_search();
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let n = self.results.as_ref().map_or(0, |r| r.items.len());
        let mut moved = None::<isize>;
        let (mut open, mut reveal, mut esc, mut copy) = (false, false, false, false);
        let mut chip_step = 0isize;
        let mut chip_jump = None;
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                moved = Some(1);
            }
            if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                moved = Some(-1);
            }
            if i.consume_key(Modifiers::NONE, Key::PageDown) {
                moved = Some(8);
            }
            if i.consume_key(Modifiers::NONE, Key::PageUp) {
                moved = Some(-8);
            }
            if i.consume_key(Modifiers::COMMAND, Key::Enter) {
                reveal = true;
            }
            if i.consume_key(Modifiers::NONE, Key::Enter) {
                open = true;
            }
            if i.consume_key(Modifiers::NONE, Key::Escape) {
                esc = true;
            }
            if i.consume_key(Modifiers::SHIFT, Key::Tab) {
                chip_step = -1;
            }
            if i.consume_key(Modifiers::NONE, Key::Tab) {
                chip_step = 1;
            }
            let digits = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9, Key::Num0];
            for (k, key) in digits.iter().enumerate() {
                if i.consume_key(Modifiers::COMMAND, *key) {
                    chip_jump = Some(k);
                }
            }
            copy = i.events.iter().any(|e| matches!(e, Event::Copy));
        });

        if let Some(d) = moved {
            if n > 0 {
                self.sel = (self.sel as isize + d).clamp(0, n as isize - 1) as usize;
                self.scroll_to_sel = true;
            }
        }
        if chip_step != 0 {
            let len = CHIPS.len() as isize;
            self.set_chip(((self.chip as isize + chip_step).rem_euclid(len)) as usize);
        }
        if let Some(k) = chip_jump {
            self.set_chip(k);
        }
        if copy {
            if let Some(it) = self.selected() {
                ctx.copy_text(it.path.clone());
            }
        }
        if esc {
            self.shared.hide();
        }
        if reveal {
            self.open_selected(true);
        } else if open {
            self.open_selected(false);
        }
    }
}

#[cfg(windows)]
fn window_handle(cc: &eframe::CreationContext<'_>) -> isize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}

#[cfg(not(windows))]
fn window_handle(_: &eframe::CreationContext<'_>) -> isize {
    0
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4] // fully transparent: the system acrylic shows through
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // Glass backdrop, re-applied when the system theme changes.
        let dark = self.dark(ctx);
        if self.glass_dark != Some(dark) {
            self.glass_dark = Some(dark);
            ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
            apply_glass(frame, dark);
        }

        // New results from the worker thread.
        if let Some((seq, res)) = self.inbox.lock().take() {
            if seq == self.seq {
                self.sel = self.sel.min(res.items.len().saturating_sub(1));
                if self.results.as_ref().is_none_or(|r| r.items.first().map(|i| &i.path) != res.items.first().map(|i| &i.path)) {
                    self.sel = 0;
                }
                self.results = Some(res);
            }
        }

        // Refresh results once indexing finishes, and each time we appear.
        let indexing = self.engine.status().indexing;
        if self.indexing_seen && !indexing {
            self.start_search();
        }
        self.indexing_seen = indexing;
        if self.shared.just_shown.load(Ordering::Relaxed) && !self.query.is_empty() {
            self.start_search();
        }

        // Hide when the user clicks elsewhere, like Spotlight.
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(false);
        let since_show = now_ms().saturating_sub(self.shared.shown_at.load(Ordering::Relaxed));
        if self.was_focused && !focused && since_show > 400 {
            self.shared.hide();
        }
        self.was_focused = focused;

        if indexing {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let p = if self.dark(&ctx) { theme::DARK } else { theme::LIGHT };
        self.handle_keys(&ctx);

        let full = ui.max_rect();
        paint_backdrop(ui.painter(), full, &p);

        // ---------- header: search field ----------
        let header = Rect::from_min_size(full.min, vec2(full.width(), HEADER_H));
        let drag = ui.interact(header, ui.scope_id().with("drag"), Sense::click_and_drag());
        if drag.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        paint_magnifier(ui.painter(), pos2(header.left() + 31.0, header.center().y + 2.0), p.text2);

        let status = self.engine.status();
        let meta = meta_text(self.results.as_ref(), &self.query, self.chip);
        let meta_galley = ui.painter().layout_no_wrap(meta, FontId::proportional(12.5), p.text3);
        let meta_pos = pos2(header.right() - 20.0 - meta_galley.size().x, header.center().y + 2.0 - meta_galley.size().y / 2.0);
        ui.painter().galley(meta_pos, meta_galley.clone(), p.text3);

        let input_rect = Rect::from_min_max(
            pos2(header.left() + 52.0, header.top() + 16.0),
            pos2(meta_pos.x - 12.0, header.bottom() - 10.0),
        );
        let edit = ui.put(
            input_rect,
            egui::TextEdit::singleline(&mut self.query)
                .frame(egui::Frame::NONE)
                .font(FontId::proportional(22.0))
                .text_color(p.text)
                .hint_text(egui::RichText::new("Cerca file e cartelle").color(p.text3).size(22.0))
                .desired_width(input_rect.width()),
        );
        if self.shared.just_shown.swap(false, Ordering::Relaxed) {
            edit.request_focus();
            select_all(&ctx, edit.id, &self.query);
        }
        if !edit.has_focus() {
            edit.request_focus();
        }
        if edit.changed() {
            self.start_search();
        }

        // ---------- chips ----------
        let chips_rect = Rect::from_min_size(pos2(full.left(), header.bottom()), vec2(full.width(), CHIPS_H));
        if let Some(i) = draw_chips(ui, chips_rect, self.chip, &p) {
            self.set_chip(if i == self.chip { 0 } else { i });
        }
        ui.painter().hline(full.x_range().shrink(1.0), chips_rect.bottom(), Stroke::new(1.0, p.line));

        // ---------- results ----------
        let list_rect = Rect::from_min_max(
            pos2(full.left() + 8.0, chips_rect.bottom() + 6.0),
            pos2(full.right() - 6.0, full.bottom() - FOOTER_H - 2.0),
        );
        let mut action: Option<(usize, RowAction)> = None;
        let terms: Vec<String> = self
            .query
            .split_whitespace()
            .filter(|t| !t.to_lowercase().starts_with("ext:"))
            .map(|t| t.to_lowercase())
            .collect();
        match &self.results {
            Some(res) if !res.items.is_empty() => {
                let mut child = ui.new_child(UiBuilder::new().max_rect(list_rect));
                let sel = self.sel;
                let scroll = std::mem::take(&mut self.scroll_to_sel);
                egui::ScrollArea::vertical().auto_shrink(false).show_rows(&mut child, ROW_H, res.items.len(), |ui, range| {
                    for i in range {
                        if let Some(a) = draw_row(ui, &res.items[i], i == sel, scroll && i == sel, &terms, &p) {
                            action = Some((i, a));
                        }
                    }
                });
                if scroll {
                    // Rows outside the rendered range are scrolled into view by offset.
                    let target = sel as f32 * ROW_H;
                    child.scroll_to_rect(Rect::from_min_size(pos2(list_rect.left(), list_rect.top() + target), vec2(1.0, ROW_H)), None);
                }
            }
            _ => {
                let (title, sub) = empty_text(&self.query, self.chip, &status, self.results.as_ref());
                let c = pos2(full.center().x, list_rect.top() + 90.0);
                ui.painter().text(c, Align2::CENTER_CENTER, title, FontId::new(15.5, theme::bold()), p.text2);
                ui.painter().text(c + vec2(0.0, 26.0), Align2::CENTER_CENTER, sub, FontId::proportional(12.5), p.text3);
            }
        }
        if let Some((i, a)) = action {
            self.sel = i;
            match a {
                RowAction::Select => {}
                RowAction::Open => self.open_selected(false),
                RowAction::Reveal => self.open_selected(true),
                RowAction::Copy => {
                    if let Some(it) = self.selected() {
                        ctx.copy_text(it.path.clone());
                    }
                }
            }
        }

        // ---------- footer ----------
        let footer = Rect::from_min_max(pos2(full.left(), full.bottom() - FOOTER_H), full.max);
        ui.painter().hline(full.x_range().shrink(1.0), footer.top(), Stroke::new(1.0, p.line));
        if draw_footer(ui, footer, &status, &p) {
            if platform::relaunch_as_admin() {
                std::process::exit(0);
            }
        }
    }
}

#[cfg(windows)]
fn apply_glass(frame: &eframe::Frame, dark: bool) {
    use window_vibrancy::{apply_acrylic, clear_acrylic};
    let _ = clear_acrylic(frame);
    let tint = if dark { (20, 20, 26, 90) } else { (240, 240, 245, 80) };
    let _ = apply_acrylic(frame, Some(tint));
}

#[cfg(not(windows))]
fn apply_glass(_: &eframe::Frame, _: bool) {}

fn select_all(ctx: &egui::Context, id: egui::Id, text: &str) {
    if let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
        let range = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
        state.cursor.set_char_range(Some(range));
        state.store(ctx, id);
    }
}

// ---------------------------------------------------------------- painting

fn paint_backdrop(painter: &egui::Painter, r: Rect, p: &Palette) {
    let radius = CornerRadius::same(12);
    painter.rect_filled(r, radius, p.glass);
    // Soft vertical sheen on the upper part, the "light on glass" cue.
    let sheen = Rect::from_min_max(r.min + vec2(1.0, 1.0), pos2(r.right() - 1.0, r.top() + 150.0));
    let mut mesh = Mesh::default();
    let transparent = Color32::from_rgba_unmultiplied(p.sheen.r(), p.sheen.g(), p.sheen.b(), 0);
    mesh.colored_vertex(sheen.left_top(), p.sheen);
    mesh.colored_vertex(sheen.right_top(), p.sheen);
    mesh.colored_vertex(sheen.right_bottom(), transparent);
    mesh.colored_vertex(sheen.left_bottom(), transparent);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(mesh));
    painter.rect_stroke(r.shrink(0.5), radius, Stroke::new(1.0, p.edge), StrokeKind::Inside);
}

fn paint_magnifier(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(2.2, color);
    painter.circle_stroke(c - vec2(2.0, 2.0), 7.0, stroke);
    painter.line_segment([c + vec2(3.2, 3.2), c + vec2(9.0, 9.0)], stroke);
}

/// Rounded tile with a vertical gradient and a glossy top edge.
fn paint_tile(painter: &egui::Painter, r: Rect, top: Color32, bottom: Color32, radius: u8) {
    painter.rect_filled(r, CornerRadius::same(radius), bottom);
    // Lighter upper part fading into the base colour: a soft gloss.
    let steps = 6;
    for k in 0..steps {
        let t = k as f32 / steps as f32;
        let band = Rect::from_min_max(r.min, pos2(r.right(), r.top() + r.height() * (1.0 - t) * 0.75));
        let c = top.gamma_multiply(1.0 / steps as f32 * 1.4);
        let rad = CornerRadius { nw: radius, ne: radius, sw: if t < 0.4 { radius / 2 } else { 0 }, se: if t < 0.4 { radius / 2 } else { 0 } };
        painter.rect_filled(band, rad, c);
    }
    painter.rect_stroke(r, CornerRadius::same(radius), Stroke::new(1.0, Color32::from_white_alpha(46)), StrokeKind::Inside);
}

fn paint_folder_glyph(painter: &egui::Painter, c: Pos2, s: f32, color: Color32) {
    let body = Rect::from_center_size(c + vec2(0.0, 1.0 * s), vec2(14.0 * s, 9.5 * s));
    let tab = Rect::from_min_size(body.left_top() - vec2(0.0, 2.2 * s), vec2(6.0 * s, 3.0 * s));
    painter.rect_filled(tab, CornerRadius::same((1.5 * s) as u8), color);
    painter.rect_filled(body, CornerRadius::same((2.0 * s) as u8), color);
}

fn draw_icon(painter: &egui::Painter, r: Rect, c: u8, ext: &str) {
    let (top, bottom) = theme::cat_colors(c);
    paint_tile(painter, r, top, bottom, (r.width() * 0.25) as u8);
    if c == cat::FOLDER {
        paint_folder_glyph(painter, r.center(), r.width() / 32.0, Color32::WHITE);
    } else if !ext.is_empty() {
        let size = if ext.len() <= 3 { 10.0 } else { 8.5 };
        painter.text(r.center() + vec2(0.0, 0.5), Align2::CENTER_CENTER, ext.to_uppercase(), FontId::new(size, theme::bold()), Color32::WHITE);
    } else {
        // generic document: a page with a folded corner
        let page = Rect::from_center_size(r.center(), vec2(r.width() * 0.38, r.height() * 0.48));
        painter.rect_filled(page, CornerRadius::same(2), Color32::from_white_alpha(235));
    }
}

fn draw_chips(ui: &mut egui::Ui, area: Rect, active: usize, p: &Palette) -> Option<usize> {
    let mut x = area.left() + 16.0;
    let h = 28.0;
    let y = area.top() + 4.0;
    let mut clicked = None;
    for (i, (c, label)) in CHIPS.iter().enumerate() {
        let on = i == active;
        let font = FontId::new(12.5, if on { theme::bold() } else { FontFamily::Proportional });
        let galley = ui.painter().layout_no_wrap(label.to_string(), font, if on { p.text } else { p.text2 });
        let icon_w = if c.is_some() { 20.0 } else { 0.0 };
        let w = 12.0 + icon_w + galley.size().x + 12.0;
        let r = Rect::from_min_size(pos2(x, y), vec2(w, h));
        let resp = ui.interact(r, ui.scope_id().with(("chip", i)), Sense::click());
        let fill = if on {
            p.accent_soft
        } else if resp.hovered() {
            p.chip_hover
        } else {
            p.chip
        };
        ui.painter().rect_filled(r, CornerRadius::same(14), fill);
        if on {
            ui.painter().rect_stroke(r, CornerRadius::same(14), Stroke::new(1.0, p.accent.gamma_multiply(0.6)), StrokeKind::Inside);
        }
        let mut tx = r.left() + 12.0;
        if let Some(c) = c {
            let ir = Rect::from_center_size(pos2(r.left() + 9.0 + 7.0, r.center().y), vec2(15.0, 15.0));
            let (top, bottom) = theme::cat_colors(*c);
            paint_tile(ui.painter(), ir, top, bottom, 4);
            if *c == cat::FOLDER {
                paint_folder_glyph(ui.painter(), ir.center(), 0.5, Color32::WHITE);
            }
            tx += icon_w;
        }
        ui.painter().galley(pos2(tx, r.center().y - galley.size().y / 2.0), galley, p.text);
        if resp.clicked() {
            clicked = Some(i);
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        x += w + 6.0;
    }
    clicked
}

enum RowAction {
    Select,
    Open,
    Reveal,
    Copy,
}

fn draw_row(ui: &mut egui::Ui, it: &Item, selected: bool, scroll: bool, terms: &[String], p: &Palette) -> Option<RowAction> {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, ROW_H), Sense::click());
    if scroll {
        resp.scroll_to_me(None);
    }
    let painter = ui.painter_at(r.expand(1.0));
    if selected {
        painter.rect_filled(r, CornerRadius::same(10), p.sel);
        painter.rect_stroke(r, CornerRadius::same(10), Stroke::new(1.0, p.line), StrokeKind::Inside);
    } else if resp.hovered() {
        painter.rect_filled(r, CornerRadius::same(10), p.chip);
    }

    let icon = Rect::from_min_size(pos2(r.left() + 8.0, r.center().y - 16.0), vec2(32.0, 32.0));
    let ext = if it.is_dir { "" } else { extension(&it.name) };
    draw_icon(&painter, icon, it.cat, ext);

    // right column: size and date
    let side_w = 120.0;
    let side_x = r.right() - 12.0;
    let size = it.size.map(human_size).unwrap_or_default();
    let date = it.modified.map(human_date).unwrap_or_default();
    painter.text(pos2(side_x, r.top() + 15.0), Align2::RIGHT_CENTER, size, FontId::proportional(11.5), p.text3);
    painter.text(pos2(side_x, r.top() + 32.0), Align2::RIGHT_CENTER, date, FontId::proportional(11.5), p.text3);

    let text_left = icon.right() + 12.0;
    let text_w = (side_x - side_w - text_left).max(50.0);

    let mut job = highlight(&it.name, terms, p);
    job.wrap = egui::text::TextWrapping::truncate_at_width(text_w);
    let name = painter.layout_job(job);
    painter.galley(pos2(text_left, r.top() + 7.0), name, p.text);

    let path = elide_start(&painter, &it.dir, FontId::proportional(11.5), text_w);
    painter.text(pos2(text_left, r.top() + 27.0), Align2::LEFT_TOP, path, FontId::proportional(11.5), p.text3);

    let mut action = None;
    if resp.clicked() {
        action = Some(RowAction::Select);
    }
    if resp.double_clicked() {
        action = Some(RowAction::Open);
    }
    resp.context_menu(|ui| {
        if ui.button("Apri").clicked() {
            action = Some(RowAction::Open);
            ui.close();
        }
        if ui.button("Mostra nella cartella").clicked() {
            action = Some(RowAction::Reveal);
            ui.close();
        }
        if ui.button("Copia percorso").clicked() {
            action = Some(RowAction::Copy);
            ui.close();
        }
    });
    action
}

fn draw_footer(ui: &mut egui::Ui, r: Rect, st: &Status, p: &Palette) -> bool {
    let painter = ui.painter();
    let mut x = r.left() + 16.0;
    let cy = r.center().y;
    let hints: &[(&[&str], &str)] = &[
        (&["Invio"], "Apri"),
        (&["Ctrl", "Invio"], "Cartella"),
        (&["Ctrl", "C"], "Copia percorso"),
        (&["Tab"], "Filtro"),
        (&["Esc"], "Chiudi"),
    ];
    for (keys, label) in hints {
        for k in *keys {
            let g = painter.layout_no_wrap(k.to_string(), FontId::proportional(10.5), p.text2);
            let kr = Rect::from_min_size(pos2(x, cy - 9.0), vec2(g.size().x.max(10.0) + 10.0, 18.0));
            painter.rect_filled(kr, CornerRadius::same(5), p.chip_hover);
            painter.galley(kr.center() - g.size() / 2.0, g, p.text2);
            x = kr.right() + 3.0;
        }
        let g = painter.layout_no_wrap(label.to_string(), FontId::proportional(11.5), p.text3);
        painter.galley(pos2(x + 2.0, cy - g.size().y / 2.0), g.clone(), p.text3);
        x += g.size().x + 16.0;
    }

    // status on the right
    let (dot, text) = if st.indexing {
        (p.busy, "Indicizzazione…".to_string())
    } else {
        let mode = match st.mode.as_str() {
            "mft" if st.live => "in tempo reale",
            "mft" => "NTFS",
            _ => "scansione cartelle",
        };
        (p.ok, format!("{} elementi · {}", thousands(st.count as u64), mode))
    };
    let mut right = r.right() - 16.0;
    let mut admin_clicked = false;
    if st.needs_admin && !st.indexing {
        let g = painter.layout_no_wrap("Indice istantaneo".into(), FontId::new(11.0, theme::bold()), p.text);
        let br = Rect::from_min_size(pos2(right - g.size().x - 16.0, cy - 10.0), vec2(g.size().x + 16.0, 20.0));
        let resp = ui.interact(br, ui.scope_id().with("admin"), Sense::click()).on_hover_text(
            "Riavvia come amministratore: legge la tabella NTFS, indicizza in pochi secondi e si aggiorna in tempo reale",
        );
        let painter = ui.painter();
        painter.rect_filled(br, CornerRadius::same(6), if resp.hovered() { p.accent } else { p.accent_soft });
        painter.galley(br.center() - g.size() / 2.0, g, p.text);
        admin_clicked = resp.clicked();
        right = br.left() - 10.0;
    }
    let painter = ui.painter();
    let g = painter.layout_no_wrap(text, FontId::proportional(11.5), p.text3);
    let tx = right - g.size().x;
    painter.galley(pos2(tx, cy - g.size().y / 2.0), g, p.text3);
    let pulse = if st.indexing { 0.55 + 0.45 * ((ui.input(|i| i.time) * 4.0).sin() as f32).abs() } else { 1.0 };
    painter.circle_filled(pos2(tx - 9.0, cy), 3.5, dot.gamma_multiply(pulse));
    admin_clicked
}

// ---------------------------------------------------------------- text helpers

fn highlight(name: &str, terms: &[String], p: &Palette) -> LayoutJob {
    let lower = name.to_lowercase();
    let mut marks = vec![false; name.len()];
    // Only highlight when lowercase keeps byte offsets (true for nearly all names).
    if lower.len() == name.len() {
        for t in terms.iter().filter(|t| !t.is_empty()) {
            let mut from = 0;
            while let Some(pos) = lower[from..].find(t.as_str()) {
                let s = from + pos;
                marks[s..s + t.len()].iter_mut().for_each(|m| *m = true);
                from = s + t.len();
            }
        }
    }
    let normal = TextFormat { font_id: FontId::proportional(14.0), color: p.text, ..Default::default() };
    let marked = TextFormat { font_id: FontId::new(14.0, theme::bold()), color: p.mark, ..Default::default() };
    let mut job = LayoutJob::default();
    let mut start = 0;
    let mut cur = marks.first().copied().unwrap_or(false);
    for i in 1..=name.len() {
        let at_end = i == name.len();
        if at_end || (name.is_char_boundary(i) && marks[i] != cur) {
            job.append(&name[start..i], 0.0, if cur { marked.clone() } else { normal.clone() });
            if !at_end {
                start = i;
                cur = marks[i];
            }
        }
    }
    job
}

/// Shortens a path from the left ("…\Progetti\2026") so the end stays visible.
fn elide_start(painter: &egui::Painter, s: &str, font: FontId, max_w: f32) -> String {
    let fits = |t: &str| painter.layout_no_wrap(t.to_string(), font.clone(), Color32::WHITE).size().x <= max_w;
    if fits(s) {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        let cand: String = std::iter::once('…').chain(chars[mid..].iter().copied()).collect();
        if fits(&cand) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    std::iter::once('…').chain(chars[lo.min(chars.len())..].iter().copied()).collect()
}

fn extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && name.len() - i - 1 <= 4 && name.len() - i > 1 => &name[i + 1..],
        _ => "",
    }
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    out
}

fn human_size(b: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut u = 0;
    while v >= 1024.0 && u < U.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{b} B")
    } else if v < 10.0 {
        format!("{v:.1} {}", U[u]).replace('.', ",")
    } else {
        format!("{v:.0} {}", U[u])
    }
}

/// Date as dd/mm/yyyy (UTC-based civil date, adequate for a file list).
fn human_date(ms: u64) -> String {
    let days = (ms / 86_400_000) as i64;
    // Howard Hinnant's civil-from-days algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{d:02}/{m:02}/{y}")
}

fn meta_text(res: Option<&Results>, query: &str, chip: usize) -> String {
    match res {
        Some(r) if !query.trim().is_empty() || chip != 0 => {
            let n = if r.total == 1 { "1 risultato".to_string() } else { format!("{} risultati", thousands(r.total as u64)) };
            format!("{n} · {:.0} ms", r.took_ms.max(1.0))
        }
        _ => String::new(),
    }
}

fn empty_text(query: &str, chip: usize, st: &Status, res: Option<&Results>) -> (String, String) {
    if st.indexing && st.count == 0 {
        return ("Sto indicizzando i tuoi file…".into(), "Puoi già scrivere: i risultati arrivano appena l'indice è pronto".into());
    }
    if query.trim().is_empty() && chip == 0 {
        return (
            "Digita per cercare in tutto il PC".into(),
            "Più parole = tutte nel nome  ·  ext:pdf filtra per estensione  ·  Tab cambia filtro".into(),
        );
    }
    if res.is_some() {
        ("Nessun risultato".into(), "Prova un'altra parola o togli il filtro".into())
    } else {
        (String::new(), String::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formatting() {
        assert_eq!(thousands(1234567), "1.234.567");
        assert_eq!(thousands(12), "12");
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1,5 KB");
        assert_eq!(human_size(50 * 1024 * 1024), "50 MB");
        assert_eq!(human_date(0), "01/01/1970");
        assert_eq!(human_date(1_765_670_400_000), "14/12/2025");
        assert_eq!(extension("a.docx"), "docx");
        assert_eq!(extension("archive.tar.gz"), "gz");
        assert_eq!(extension(".bashrc"), "");
    }
}
