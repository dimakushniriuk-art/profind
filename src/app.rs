//! The Scovo window, drawn with egui on a translucent system backdrop.

use crate::category as cat;
use crate::config::{Config, Group, Language, Location, Sort, SortKey, ThemeChoice};
use crate::engine::{Engine, Item, Results, Status};
use crate::i18n::tr;
use crate::platform;
use crate::theme::{self, Palette};
use egui::text::{LayoutJob, TextFormat};
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, Event, FontFamily, FontId, Key, Mesh, Modifiers, Pos2, Rect,
    RichText, Sense, Shape, Stroke, StrokeKind, UiBuilder,
};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub const TITLE: &str = "Scovo";
pub const WIDTH: f32 = 880.0;
pub const HEIGHT: f32 = 560.0;

const HEADER_H: f32 = 64.0;
const CHIPS_H: f32 = 44.0;
const SORT_H: f32 = 30.0;
const FOOTER_H: f32 = 34.0;
const ROW_H: f32 = 48.0;
const GROUP_H: f32 = 28.0;
const LIMIT: usize = 500;

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// State shared with the hotkey, keyboard hook and tray threads.
pub struct Shared {
    pub ctx: egui::Context,
    pub hwnd: isize,
    pub engine: Arc<Engine>,
    just_shown: AtomicBool,
    shown_at: AtomicU64,
}

impl Shared {
    pub fn show(&self) {
        self.shown_at.store(now_ms(), Ordering::Relaxed);
        self.just_shown.store(true, Ordering::Relaxed);
        platform::present_at(self.hwnd, self.engine.config().window);
        self.ctx.request_repaint();
    }

    /// Hides the window and remembers where it was and how big.
    pub fn hide(&self) {
        if let Some(r) = platform::window_rect(self.hwnd) {
            if self.engine.config().window != Some(r) {
                let _ = self.engine.update_config(|c| c.window = Some(r));
            }
        }
        platform::hide(self.hwnd);
    }

    pub fn toggle(&self) {
        if platform::is_foreground(self.hwnd) {
            self.hide();
        } else {
            self.show();
        }
    }

    /// Avoids hiding while a system dialog (folder picker…) has focus.
    fn hold_focus(&self) {
        self.shown_at.store(now_ms() + 600, Ordering::Relaxed);
    }
}

#[derive(PartialEq)]
enum View {
    Search,
    Settings,
}

enum RowAction {
    Select,
    Open,
    Reveal,
    Copy,
    Rename,
    Recycle,
    OpenWith,
    Properties,
}

pub struct App {
    engine: Arc<Engine>,
    shared: Arc<Shared>,
    view: View,
    query: String,
    /// Selected filter categories; empty = everything.
    cats: Vec<u8>,
    seq: u64,
    inbox: Arc<Mutex<Option<(u64, Results)>>>,
    results: Option<Results>,
    sel: usize,
    scroll_to_sel: bool,
    renaming: Option<(usize, String)>,
    toast: Option<(String, f64)>,
    was_focused: bool,
    indexing_seen: bool,
    applied_theme: Option<(bool, ThemeChoice)>,
    // settings page drafts
    new_location: String,
    new_exclude: String,
    new_content_root: String,
    custom_hotkey: String,
    hotkey_error: bool,
    previewer: crate::preview::Previewer,
    /// Texture of the preview on screen: (path, big, texture).
    preview_tex: Option<(String, bool, egui::TextureHandle)>,
    quicklook: bool,
    /// True after arrow-key navigation: Space then opens Quick Look
    /// instead of typing a space.
    list_mode: bool,
    content_commits: usize,
    semantic_generation: usize,
    /// Newer release found on GitHub, and install progress text.
    update: Arc<Mutex<Option<crate::update::Update>>>,
    update_state: Arc<Mutex<Option<String>>>,
    #[cfg(windows)]
    os: crate::os_ui::OsUi,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, engine: Arc<Engine>, start_hidden: bool) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        let hwnd = window_handle(cc);
        platform::round_corners(hwnd);
        let cfg = engine.config();
        crate::i18n::set(cfg.language);

        let shared = Arc::new(Shared {
            ctx: cc.egui_ctx.clone(),
            hwnd,
            engine: engine.clone(),
            just_shown: AtomicBool::new(true),
            shown_at: AtomicU64::new(now_ms()),
        });

        let ctx = cc.egui_ctx.clone();
        engine.rebuild(move |_| ctx.request_repaint());

        let s = shared.clone();
        platform::on_double_ctrl(move || s.toggle());
        platform::set_double_tap(&cfg.hotkey);

        if start_hidden {
            platform::hide(hwnd);
        } else {
            shared.show();
        }

        // Development aid: start with a query (used for screenshots).
        #[cfg(debug_assertions)]
        let query = std::env::var("SCOVO_QUERY").unwrap_or_default();
        #[cfg(not(debug_assertions))]
        let query = String::new();
        #[cfg(debug_assertions)]
        let view = if std::env::var("SCOVO_SETTINGS").is_ok() { View::Settings } else { View::Search };
        #[cfg(not(debug_assertions))]
        let view = View::Search;

        let custom_hotkey = if cfg.hotkey.starts_with("double-") { String::new() } else { cfg.hotkey.clone() };
        let app = App {
            #[cfg(windows)]
            os: crate::os_ui::OsUi::new(shared.clone(), engine.clone(), &cfg.hotkey),
            engine,
            shared,
            view,
            query,
            cats: Vec::new(),
            seq: 0,
            inbox: Arc::new(Mutex::new(None)),
            results: None,
            sel: 0,
            scroll_to_sel: false,
            renaming: None,
            toast: None,
            was_focused: false,
            indexing_seen: true,
            applied_theme: None,
            new_location: String::new(),
            new_exclude: String::new(),
            new_content_root: String::new(),
            custom_hotkey,
            hotkey_error: false,
            previewer: { crate::icons::init(cc.egui_ctx.clone()); crate::preview::Previewer::new(cc.egui_ctx.clone()) },
            preview_tex: None,
            quicklook: false,
            list_mode: false,
            content_commits: 0,
            semantic_generation: 0,
            update: Arc::new(Mutex::new(None)),
            update_state: Arc::new(Mutex::new(None)),
        };
        app.check_updates_later();
        app
    }

    /// Looks for a new release once a day, in the background.
    fn check_updates_later(&self) {
        let cfg = self.engine.config();
        let now = chrono::Local::now().timestamp_millis();
        if !cfg.check_updates || now - cfg.last_update_check < 86_400_000 {
            return;
        }
        let (slot, engine, ctx) = (self.update.clone(), self.engine.clone(), self.shared.ctx.clone());
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(15));
            let found = crate::update::check();
            let _ = engine.update_config(|c| c.last_update_check = now);
            if found.is_some() {
                *slot.lock() = found;
                ctx.request_repaint();
            }
        });
    }

    fn install_update(&self, u: crate::update::Update) {
        let (state, ctx) = (self.update_state.clone(), self.shared.ctx.clone());
        *state.lock() = Some(tr("Download in corso…").to_string());
        std::thread::spawn(move || {
            match crate::update::install(&u) {
                Ok(()) => std::process::exit(0),
                Err(e) => {
                    crate::log::error(&format!("update failed: {e:?}"));
                    let msg = match e {
                        crate::update::InstallError::Checksum => tr("Aggiornamento annullato: il file scaricato non corrisponde"),
                        _ => tr("Aggiornamento non riuscito: riprova o scaricalo da GitHub"),
                    };
                    *state.lock() = Some(msg.to_string());
                }
            }
            ctx.request_repaint();
        });
    }

    fn is_dark(&self, ctx: &egui::Context) -> bool {
        match self.engine.config().theme {
            ThemeChoice::Dark => true,
            ThemeChoice::Light => false,
            ThemeChoice::Auto => ctx.system_theme().map(|t| t == egui::Theme::Dark).unwrap_or(true),
        }
    }

    fn start_search(&mut self) {
        self.seq += 1;
        let seq = self.seq;
        let text = self.query.clone();
        let cats = self.cats.clone();
        let engine = self.engine.clone();
        let inbox = self.inbox.clone();
        let ctx = self.shared.ctx.clone();
        std::thread::spawn(move || {
            let res = engine.search(&text, &cats, LIMIT);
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

    fn toast(&mut self, ctx: &egui::Context, msg: impl Into<String>) {
        self.toast = Some((msg.into(), ctx.input(|i| i.time) + 3.0));
    }

    fn act(&mut self, ctx: &egui::Context, a: RowAction) {
        let Some(it) = self.selected() else { return };
        let path = it.path.clone();
        let name = it.name.clone();
        match a {
            RowAction::Select => {}
            RowAction::Open => {
                self.shared.hide();
                platform::open(&path);
            }
            RowAction::Reveal => {
                self.shared.hide();
                platform::reveal(&path);
            }
            RowAction::Copy => {
                ctx.copy_text(path.clone());
                self.toast(ctx, tr("Percorso copiato").to_string());
            }
            RowAction::Rename => self.renaming = Some((self.sel, name)),
            RowAction::Recycle => {
                if platform::recycle(&path) {
                    if let Some(r) = &mut self.results {
                        r.items.remove(self.sel);
                        r.total = r.total.saturating_sub(1);
                        self.sel = self.sel.min(r.items.len().saturating_sub(1));
                    }
                    self.toast(ctx, format!("{}: {name}", tr("Spostato nel cestino")));
                } else {
                    self.toast(ctx, format!("{}: {name}", tr("Impossibile spostare nel cestino")));
                }
            }
            RowAction::OpenWith => {
                self.shared.hold_focus();
                platform::open_with(&path);
            }
            RowAction::Properties => {
                self.shared.hold_focus();
                platform::properties(&path);
            }
        }
    }

    fn finish_rename(&mut self, ctx: &egui::Context) {
        let Some((i, new_name)) = self.renaming.take() else { return };
        let new_name = new_name.trim().to_string();
        let Some(it) = self.results.as_mut().and_then(|r| r.items.get_mut(i)) else { return };
        if new_name.is_empty() || new_name == it.name || new_name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
            return;
        }
        let target = std::path::Path::new(&it.path).with_file_name(&new_name);
        match std::fs::rename(&it.path, &target) {
            Ok(()) => {
                it.name = new_name;
                it.path = target.to_string_lossy().into_owned();
            }
            Err(e) => {
                let msg = format!("{}: {e}", tr("Impossibile rinominare"));
                self.toast(ctx, msg);
            }
        }
    }

    /// Click = only this filter; Ctrl+click = add/remove it.
    fn click_chip(&mut self, cat: Option<u8>, ctrl: bool) {
        match cat {
            None => self.cats.clear(),
            Some(c) if ctrl => {
                if let Some(p) = self.cats.iter().position(|x| *x == c) {
                    self.cats.remove(p);
                } else {
                    self.cats.push(c);
                }
            }
            Some(c) => {
                if self.cats == [c] {
                    self.cats.clear();
                } else {
                    self.cats = vec![c];
                }
            }
        }
        self.start_search();
    }

    fn visible_chips(&self) -> Vec<Option<u8>> {
        std::iter::once(None)
            .chain(self.engine.config().filters.iter().filter(|f| f.visible).map(|f| Some(f.cat)))
            .collect()
    }

    fn set_sort(&mut self, key: SortKey) {
        let cur = self.engine.config().sort;
        let sort = if cur.key == key {
            Sort { key, descending: !cur.descending }
        } else {
            // Dates and sizes read best largest/newest first, like Explorer.
            Sort { key, descending: matches!(key, SortKey::Modified | SortKey::Size) }
        };
        let _ = self.engine.update_config(|c| c.sort = sort);
        self.start_search();
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if self.renaming.is_some() {
            let (enter, esc) = ctx.input_mut(|i| {
                (i.consume_key(Modifiers::NONE, Key::Enter), i.consume_key(Modifiers::NONE, Key::Escape))
            });
            if enter {
                self.finish_rename(ctx);
            }
            if esc {
                self.renaming = None;
            }
            return;
        }
        let n = self.results.as_ref().map_or(0, |r| r.items.len());
        if self.view == View::Search && n > 0 {
            let space = self.list_mode && ctx.input_mut(|i| {
                // Drop the typed space so it does not reach the search box.
                let hit = i.consume_key(Modifiers::NONE, Key::Space);
                if hit {
                    i.events.retain(|e| !matches!(e, Event::Text(t) if t == " "));
                }
                hit
            });
            let ctrl_y = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Y));
            if space || ctrl_y {
                self.quicklook = !self.quicklook;
            }
        }
        if self.quicklook && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.quicklook = false;
            return;
        }
        let mut moved = None::<isize>;
        let mut action = None;
        let (mut esc, mut copy) = (false, false);
        let mut chip_step = 0isize;
        let mut chip_jump = None;
        ctx.input_mut(|i| {
            for (m, k, d) in [
                (Modifiers::NONE, Key::ArrowDown, 1),
                (Modifiers::NONE, Key::ArrowUp, -1),
                (Modifiers::NONE, Key::PageDown, 8),
                (Modifiers::NONE, Key::PageUp, -8),
            ] {
                if i.consume_key(m, k) {
                    moved = Some(d);
                }
            }
            if i.consume_key(Modifiers::ALT, Key::Enter) {
                action = Some(RowAction::Properties);
            }
            if i.consume_key(Modifiers::SHIFT, Key::Enter) {
                action = Some(RowAction::OpenWith);
            }
            if i.consume_key(Modifiers::COMMAND, Key::Enter) {
                action = Some(RowAction::Reveal);
            }
            if i.consume_key(Modifiers::NONE, Key::Enter) {
                action = Some(RowAction::Open);
            }
            if i.consume_key(Modifiers::NONE, Key::F2) {
                action = Some(RowAction::Rename);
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
        // Delete moves the selected result to the Recycle Bin only when the
        // search box is empty of a selection-to-delete, i.e. via Shift+Del or
        // Del when the caret is at the end of the text.
        let del = ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Delete))
            || (self.query.is_empty() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete)));
        if del {
            action = Some(RowAction::Recycle);
        }

        if let Some(d) = moved {
            self.list_mode = true;
            if n > 0 {
                self.sel = (self.sel as isize + d).clamp(0, n as isize - 1) as usize;
                self.scroll_to_sel = true;
            }
        }
        let chips = self.visible_chips();
        if chip_step != 0 {
            let cur = chips.iter().position(|c| match c {
                None => self.cats.is_empty(),
                Some(c) => self.cats == [*c],
            });
            let len = chips.len() as isize;
            let next = (cur.unwrap_or(0) as isize + chip_step).rem_euclid(len) as usize;
            self.cats = chips[next].into_iter().collect();
            self.start_search();
        }
        if let Some(k) = chip_jump {
            if let Some(c) = chips.get(k) {
                self.cats = c.into_iter().copied().collect();
                self.start_search();
            }
        }
        if copy {
            action = Some(RowAction::Copy);
        }
        if esc {
            if self.view == View::Settings {
                self.view = View::Search;
            } else {
                self.shared.hide();
            }
        }
        if let Some(a) = action {
            if self.view == View::Search {
                self.act(ctx, a);
            }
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
        let choice = self.engine.config().theme;
        let dark = self.is_dark(ctx);
        if self.applied_theme != Some((dark, choice)) {
            self.applied_theme = Some((dark, choice));
            ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
            theme::apply_style(ctx, if dark { &theme::DARK } else { &theme::LIGHT }, dark);
            apply_glass(frame, dark);
        }

        if let Some((seq, res)) = self.inbox.lock().take() {
            if seq == self.seq {
                let same_first = self.results.as_ref().and_then(|r| r.items.first().map(|i| i.path.clone()))
                    == res.items.first().map(|i| i.path.clone());
                self.sel = if same_first { self.sel.min(res.items.len().saturating_sub(1)) } else { 0 };
                self.results = Some(res);
            }
        }

        // Refresh once indexing finishes, and each time the window appears.
        let indexing = self.engine.status().indexing;
        if self.indexing_seen && !indexing {
            self.start_search();
        }
        self.indexing_seen = indexing;
        // New file contents were indexed: refresh visible results.
        if let Some(c) = self.engine.content.clone() {
            let n = c.commits.load(Ordering::Relaxed);
            if n != self.content_commits {
                self.content_commits = n;
                if !self.query.trim().is_empty() {
                    self.start_search();
                }
            }
            if c.is_busy() {
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            }
        }
        // Results by meaning are computed in the background.
        {
            let s = self.engine.semantic.clone();
            let n = s.generation.load(Ordering::Relaxed);
            if n != self.semantic_generation {
                self.semantic_generation = n;
                if !self.query.trim().is_empty() {
                    self.start_search();
                }
            }
            if s.is_busy() {
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            }
        }
        if self.shared.just_shown.load(Ordering::Relaxed) && (!self.query.is_empty() || !self.cats.is_empty()) {
            self.start_search();
        }

        // Hide when the user clicks elsewhere, like Spotlight.
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(false);
        let shown_at = self.shared.shown_at.load(Ordering::Relaxed);
        if self.was_focused && !focused && now_ms().saturating_sub(shown_at) > 400 && now_ms() > shown_at {
            self.shared.hide();
        }
        self.was_focused = focused;

        if indexing {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let p = if self.is_dark(&ctx) { theme::DARK } else { theme::LIGHT };
        self.handle_keys(&ctx);

        let full = ui.max_rect();
        paint_backdrop(ui.painter(), full, &p);
        let status = self.engine.status();

        // ---------- header ----------
        let header = Rect::from_min_size(full.min, vec2(full.width(), HEADER_H));
        let drag = ui.interact(header, ui.scope_id().with("drag"), Sense::click_and_drag());
        if drag.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }

        // gear button (settings) on the right
        let gear = Rect::from_center_size(pos2(header.right() - 30.0, header.center().y + 2.0), vec2(30.0, 30.0));
        let gear_resp = ui.interact(gear, ui.scope_id().with("gear"), Sense::click()).on_hover_text(tr("Impostazioni"));
        let on = self.view == View::Settings;
        if gear_resp.hovered() || on {
            ui.painter().rect_filled(gear, CornerRadius::same(8), if on { p.accent_soft } else { p.chip_hover });
        }
        paint_gear(ui.painter(), gear.center(), if on { p.text } else { p.text2 });
        if gear_resp.clicked() {
            self.view = if on { View::Search } else { View::Settings };
        }

        if self.view == View::Settings {
            ui.painter().text(
                pos2(header.left() + 24.0, header.center().y + 2.0),
                Align2::LEFT_CENTER,
                tr("Impostazioni"),
                FontId::new(22.0, theme::bold()),
                p.text,
            );
            let body = Rect::from_min_max(pos2(full.left(), header.bottom()), pos2(full.right(), full.bottom() - FOOTER_H));
            ui.painter().hline(full.x_range().shrink(1.0), body.top(), Stroke::new(1.0, p.line));
            self.settings_ui(ui, body.shrink2(vec2(24.0, 10.0)), &status, &p);
        } else {
            self.search_ui(ui, full, header, gear, &status, &p);
        }

        // ---------- footer ----------
        let footer = Rect::from_min_max(pos2(full.left(), full.bottom() - FOOTER_H), full.max);
        ui.painter().hline(full.x_range().shrink(1.0), footer.top(), Stroke::new(1.0, p.line));
        let now = ctx.input(|i| i.time);
        let toast = self.toast.as_ref().filter(|(_, until)| *until > now).map(|(m, _)| m.clone());
        let content = self.engine.content.as_ref().filter(|c| c.is_busy()).map(|c| (c.done.load(Ordering::Relaxed), c.todo.load(Ordering::Relaxed)));
        if content.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        if draw_footer(ui, footer, &status, &p, toast.as_deref(), content) && platform::relaunch_as_admin() {
            std::process::exit(0);
        }
        if toast.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }

        // resize grip in the bottom-right corner
        let grip = Rect::from_min_max(full.max - vec2(16.0, 16.0), full.max);
        let g = ui.interact(grip, ui.scope_id().with("grip"), Sense::drag());
        if g.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe);
        }
        if g.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(egui::ResizeDirection::SouthEast));
        }
    }
}

impl App {
    fn search_ui(&mut self, ui: &mut egui::Ui, full: Rect, header: Rect, gear: Rect, status: &Status, p: &Palette) {
        let ctx = ui.ctx().clone();
        paint_magnifier(ui.painter(), pos2(header.left() + 31.0, header.center().y + 2.0), p.text2);

        let meta = meta_text(self.results.as_ref(), &self.query, &self.cats);
        let meta_galley = ui.painter().layout_no_wrap(meta, FontId::proportional(12.5), p.text3);
        let meta_pos = pos2(gear.left() - 12.0 - meta_galley.size().x, header.center().y + 2.0 - meta_galley.size().y / 2.0);
        ui.painter().galley(meta_pos, meta_galley.clone(), p.text3);

        let input_rect = Rect::from_min_max(pos2(header.left() + 52.0, header.top() + 16.0), pos2(meta_pos.x - 12.0, header.bottom() - 10.0));
        let edit = ui.put(
            input_rect,
            egui::TextEdit::singleline(&mut self.query)
                .frame(egui::Frame::NONE)
                .font(FontId::proportional(22.0))
                .text_color(p.text)
                .hint_text(RichText::new(tr("Cerca file e cartelle")).color(p.text3).size(22.0))
                .desired_width(input_rect.width()),
        );
        if self.shared.just_shown.swap(false, Ordering::Relaxed) {
            edit.request_focus();
            select_all(&ctx, edit.id, &self.query);
        }
        if !edit.has_focus() && self.renaming.is_none() {
            edit.request_focus();
        }
        if edit.changed() {
            self.list_mode = false;
            self.quicklook = false;
            self.start_search();
        }

        // ---------- autostart question (first run) ----------
        let mut top = header.bottom();
        if self.engine.config().autostart.is_none() {
            let bar = Rect::from_min_size(pos2(full.left() + 16.0, top), vec2(full.width() - 32.0, 34.0));
            ui.painter().rect_filled(bar, CornerRadius::same(9), p.accent_soft);
            ui.painter().text(
                pos2(bar.left() + 12.0, bar.center().y),
                Align2::LEFT_CENTER,
                if platform::exe_on_removable() {
                    tr("Scovo è su una chiavetta: vuoi che parta all'avvio di Windows quando è inserita?")
                } else {
                    tr("Vuoi che Scovo parta all'avvio di Windows?")
                },
                FontId::proportional(13.0),
                p.text,
            );
            let mut child = ui.new_child(UiBuilder::new().max_rect(bar.shrink2(vec2(8.0, 4.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
            let no = child.button(tr("No")).clicked();
            let yes = child.button(RichText::new(tr("Sì")).strong()).clicked();
            if yes || no {
                platform::set_autostart(yes);
                let _ = self.engine.update_config(|c| c.autostart = Some(yes));
            }
            top = bar.bottom() + 4.0;
        }

        // ---------- update available ----------
        let pending = self.update.lock().clone();
        if let Some(u) = pending {
            let bar = Rect::from_min_size(pos2(full.left() + 16.0, top), vec2(full.width() - 32.0, 34.0));
            ui.painter().rect_filled(bar, CornerRadius::same(9), p.accent_soft);
            let state = self.update_state.lock().clone();
            let text = state.unwrap_or_else(|| format!("Scovo {} {}", u.version, tr("è disponibile")));
            ui.painter().text(pos2(bar.left() + 12.0, bar.center().y), Align2::LEFT_CENTER, text, FontId::proportional(13.0), p.text);
            let mut child = ui.new_child(UiBuilder::new().max_rect(bar.shrink2(vec2(8.0, 4.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
            if child.button(tr("Più tardi")).clicked() {
                *self.update.lock() = None;
            }
            if child.button(RichText::new(tr("Installa")).strong()).clicked() && self.update_state.lock().is_none() {
                self.install_update(u.clone());
            }
            if child.button(tr("Novità")).clicked() {
                self.shared.hold_focus();
                platform::open(&u.notes_url);
            }
            top = bar.bottom() + 4.0;
        }

        // ---------- chips ----------
        let chips_rect = Rect::from_min_size(pos2(full.left(), top), vec2(full.width(), CHIPS_H));
        let chips = self.visible_chips();
        if let Some((c, ctrl)) = draw_chips(ui, chips_rect, &chips, &self.cats, p) {
            self.click_chip(c, ctrl);
        }

        // ---------- sort bar ----------
        let sort_rect = Rect::from_min_size(pos2(full.left(), chips_rect.bottom()), vec2(full.width(), SORT_H));
        ui.painter().hline(full.x_range().shrink(1.0), sort_rect.top(), Stroke::new(1.0, p.line));
        let cfg = self.engine.config();
        match draw_sort_bar(ui, sort_rect, &cfg, p) {
            Some(BarClick::Sort(key)) => self.set_sort(key),
            Some(BarClick::Group) => {
                let _ = self.engine.update_config(|c| c.group = !c.group);
                self.start_search();
            }
            Some(BarClick::Preview) => {
                let _ = self.engine.update_config(|c| c.preview = !c.preview);
            }
            None => {}
        }

        // ---------- results ----------
        let content = Rect::from_min_max(pos2(full.left() + 8.0, sort_rect.bottom() + 2.0), pos2(full.right() - 6.0, full.bottom() - FOOTER_H - 2.0));
        let show_panel = cfg.preview && content.width() > 560.0;
        let list_rect = if show_panel { Rect::from_min_max(content.min, pos2(content.right() - PANEL_W, content.bottom())) } else { content };
        if show_panel {
            let panel = Rect::from_min_max(pos2(list_rect.right() + 6.0, content.top() + 6.0), content.max - vec2(4.0, 6.0));
            self.preview_panel(ui, panel, p);
        }
        let terms = highlight_terms(&self.query);
        let mut action: Option<(usize, RowAction)> = None;
        let have_items = self.results.as_ref().is_some_and(|r| !r.items.is_empty());
        if have_items {
            let res = self.results.as_ref().unwrap();
            let mut child = ui.new_child(UiBuilder::new().max_rect(list_rect));
            let sel = self.sel;
            let scroll = std::mem::take(&mut self.scroll_to_sel);
            let grouped = cfg.group;
            let fuzzy = res.fuzzy;
            let mut renaming = self.renaming.take();
            egui::ScrollArea::vertical().auto_shrink(false).show(&mut child, |ui| {
                if fuzzy {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), GROUP_H), Sense::hover());
                    ui.painter().text(pos2(r.left() + 10.0, r.center().y), Align2::LEFT_CENTER, tr("Nessuna corrispondenza esatta: risultati simili"), FontId::proportional(12.0), p.busy);
                }
                let mut last_group: Option<Group> = None;
                for (i, it) in res.items.iter().enumerate() {
                    if (grouped || it.group == Group::Content) && last_group != Some(it.group) {
                        last_group = Some(it.group);
                        let count = res.group_counts[it.group as usize];
                        draw_group_header(ui, it.group, count, p);
                    }
                    let rename = renaming.as_mut().filter(|(ri, _)| *ri == i).map(|(_, s)| s);
                    if let Some(a) = draw_row(ui, it, i == sel, scroll && i == sel, &terms, p, rename) {
                        action = Some((i, a));
                    }
                }
            });
            self.renaming = renaming;
        } else {
            let (title, sub) = empty_text(&self.query, &self.cats, status, self.results.as_ref());
            let c = pos2(full.center().x, list_rect.top() + 90.0);
            ui.painter().text(c, Align2::CENTER_CENTER, title, FontId::new(15.5, theme::bold()), p.text2);
            ui.painter().text(c + vec2(0.0, 26.0), Align2::CENTER_CENTER, sub, FontId::proportional(12.5), p.text3);
            if let Some(r) = &self.results {
                for (n, e) in r.errors.iter().enumerate() {
                    ui.painter().text(c + vec2(0.0, 52.0 + 18.0 * n as f32), Align2::CENTER_CENTER, e, FontId::proportional(12.0), p.busy);
                }
            }
        }
        if self.quicklook {
            self.quick_look(ui, full, p);
        }
        if let Some((i, a)) = action {
            if self.renaming.as_ref().is_some_and(|(ri, _)| *ri != i) {
                self.finish_rename(&ctx);
            }
            self.sel = i;
            self.act(&ctx, a);
        }
    }

    /// Texture for the selected item's preview, created once per item.
    fn preview_texture(&mut self, ctx: &egui::Context, path: &str, big: bool) -> (Option<egui::TextureHandle>, Option<Arc<crate::preview::Preview>>) {
        let Some(pv) = self.previewer.get(path, big) else {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
            return (None, None);
        };
        if let Some((p, b, t)) = &self.preview_tex {
            if p == path && *b == big {
                return (Some(t.clone()), Some(pv));
            }
        }
        let tex = pv.image.as_ref().map(|img| ctx.load_texture("preview", img.clone(), egui::TextureOptions::LINEAR));
        self.preview_tex = tex.clone().map(|t| (path.to_string(), big, t));
        (tex, Some(pv))
    }

    fn preview_panel(&mut self, ui: &mut egui::Ui, r: Rect, p: &Palette) {
        let ctx = ui.ctx().clone();
        ui.painter().rect_filled(r, CornerRadius::same(12), p.chip);
        let Some(it) = self.selected().map(|i| (i.path.clone(), i.name.clone(), i.dir.clone(), i.cat, i.is_dir)) else { return };
        let (path, name, dir, c, is_dir) = it;
        let (tex, pv) = self.preview_texture(&ctx, &path, false);
        let inner = r.shrink(14.0);
        let img_box = Rect::from_min_size(inner.min, vec2(inner.width(), inner.width() * 0.75));
        let painter = ui.painter_at(r);
        if let Some(t) = &tex {
            let fit = fit_rect(t.resolution_vec2(), img_box);
            painter.image(t.id(), fit, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        } else if let Some(text) = pv.as_ref().and_then(|p| p.text.as_ref()) {
            painter.rect_filled(img_box, CornerRadius::same(8), p.chip);
            let job = LayoutJob::simple(text.lines().take(14).collect::<Vec<_>>().join("\n"), FontId::monospace(10.5), p.text2, img_box.width() - 16.0);
            let g = painter.layout_job(job);
            painter.with_clip_rect(img_box.shrink(8.0)).galley(img_box.min + vec2(8.0, 8.0), g, p.text2);
        } else {
            let icon = Rect::from_center_size(img_box.center(), vec2(72.0, 72.0));
            draw_icon(&painter, icon, c, if is_dir { "" } else { extension(&name) }, &path, is_dir);
        }
        let mut y = img_box.bottom() + 14.0;
        let mut job = LayoutJob::simple(name.clone(), FontId::new(14.5, theme::bold()), p.text, inner.width());
        job.wrap.max_rows = 3;
        let g = painter.layout_job(job);
        let h = g.size().y;
        painter.galley(pos2(inner.left(), y), g, p.text);
        y += h + 10.0;
        let mut line = |label: &str, value: String| {
            if value.is_empty() {
                return;
            }
            painter.text(pos2(inner.left(), y), Align2::LEFT_TOP, label, FontId::proportional(11.0), p.text3);
            let mut job = LayoutJob::simple(value, FontId::proportional(12.0), p.text2, inner.width());
            job.wrap.max_rows = 2;
            let g = painter.layout_job(job);
            let h = g.size().y;
            painter.galley(pos2(inner.left(), y + 15.0), g, p.text2);
            y += 15.0 + h + 8.0;
        };
        line(tr("Tipo"), tr(if is_dir { "Cartella" } else { cat::label(c) }).to_string());
        if let Some(pv) = &pv {
            line(tr("Dimensione"), pv.size.map(human_size).unwrap_or_default());
            line(tr("Data modifica"), pv.modified.map(human_date_time).unwrap_or_default());
            line(tr("Creato"), pv.created.map(human_date_time).unwrap_or_default());
        }
        line(tr("Cartella"), dir);
    }

    fn quick_look(&mut self, ui: &mut egui::Ui, full: Rect, p: &Palette) {
        let ctx = ui.ctx().clone();
        let Some((path, name, c, is_dir)) = self.selected().map(|i| (i.path.clone(), i.name.clone(), i.cat, i.is_dir)) else {
            self.quicklook = false;
            return;
        };
        // Block clicks to the list below while Quick Look is open.
        let shield = ui.interact(full, ui.scope_id().with("ql"), Sense::click());
        if shield.clicked() {
            self.quicklook = false;
        }
        let painter = ui.painter().clone();
        painter.rect_filled(full, CornerRadius::same(12), Color32::from_black_alpha(150));
        let card = full.shrink2(vec2(36.0, 30.0));
        painter.rect_filled(card, CornerRadius::same(14), p.menu);
        painter.rect_stroke(card, CornerRadius::same(14), Stroke::new(1.0, p.edge), StrokeKind::Inside);
        painter.text(pos2(card.left() + 18.0, card.top() + 20.0), Align2::LEFT_CENTER, &name, FontId::new(14.5, theme::bold()), p.text);
        painter.text(pos2(card.right() - 18.0, card.top() + 20.0), Align2::RIGHT_CENTER, tr("Spazio o Esc per chiudere"), FontId::proportional(11.5), p.text3);
        let body = Rect::from_min_max(card.min + vec2(18.0, 40.0), card.max - vec2(18.0, 18.0));
        let (tex, pv) = self.preview_texture(&ctx, &path, true);
        if let Some(t) = &tex {
            let fit = fit_rect(t.resolution_vec2(), body);
            painter.image(t.id(), fit, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        } else if let Some(text) = pv.as_ref().and_then(|p| p.text.as_ref()) {
            let job = LayoutJob::simple(text.clone(), FontId::monospace(12.0), p.text, body.width());
            let g = painter.layout_job(job);
            painter.with_clip_rect(body).galley(body.min, g, p.text);
        } else {
            let icon = Rect::from_center_size(body.center(), vec2(120.0, 120.0));
            draw_icon(&painter, icon, c, if is_dir { "" } else { extension(&name) }, &path, is_dir);
        }
    }

    fn apply_config(&mut self, cfg: Config) {
        let ctx = self.shared.ctx.clone();
        if let Err(e) = self.engine.set_config(cfg, move || ctx.request_repaint()) {
            let c = self.shared.ctx.clone();
            self.toast(&c, format!("{}: {e}", tr("Impossibile salvare le impostazioni")));
        }
        self.start_search();
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui, body: Rect, status: &Status, p: &Palette) {
        let mut cfg = self.engine.config();
        let before = cfg.clone();
        let mut child = ui.new_child(UiBuilder::new().max_rect(body));
        let mut rebuild_now = false;
        let mut browse = false;
        egui::ScrollArea::vertical().auto_shrink(false).show(&mut child, |ui| {
            ui.set_width(body.width() - 14.0);
            ui.spacing_mut().item_spacing.y = 8.0;

            // ----- where to search -----
            section(ui, tr("Dove cercare"), p);
            ui.checkbox(&mut cfg.all_drives, tr("Tutti i dischi del PC (interni e USB)"));
            if cfg.all_drives {
                for r in status.roots.iter().filter(|r| r.path.len() <= 3) {
                    root_line(ui, &r.path, status, p, None);
                }
            }
            let mut remove = None;
            for (i, loc) in cfg.locations.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut loc.enabled, "");
                    root_line(ui, &loc.path, status, p, Some(&mut || remove = Some(i)));
                });
            }
            if let Some(i) = remove {
                cfg.locations.remove(i);
            }
            ui.horizontal(|ui| {
                let w = ui.available_width() - 200.0;
                let r = ui.add(egui::TextEdit::singleline(&mut self.new_location).desired_width(w).hint_text(tr("Aggiungi cartella, disco o percorso di rete (\\\\server\\cartella)")));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if (ui.button(tr("Aggiungi")).clicked() || enter) && !self.new_location.trim().is_empty() {
                    cfg.locations.push(Location { path: self.new_location.trim().to_string(), enabled: true });
                    self.new_location.clear();
                }
                if cfg!(windows) && ui.button(tr("Sfoglia…")).clicked() {
                    browse = true;
                }
            });

            // ----- exclusions -----
            section(ui, tr("Escludi"), p);
            let mut remove = None;
            ui.horizontal_wrapped(|ui| {
                for (i, x) in cfg.exclude.iter().enumerate() {
                    if ui.button(format!("{x}   ×")).on_hover_text(tr("Rimuovi")).clicked() {
                        remove = Some(i);
                    }
                }
            });
            if let Some(i) = remove {
                cfg.exclude.remove(i);
            }
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.new_exclude).desired_width(ui.available_width() - 110.0).hint_text(tr("Nome di cartella o percorso completo")));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if (ui.button(tr("Aggiungi")).clicked() || enter) && !self.new_exclude.trim().is_empty() {
                    cfg.exclude.push(self.new_exclude.trim().to_string());
                    self.new_exclude.clear();
                }
            });
            ui.horizontal(|ui| {
                ui.label(tr("Riscansiona le posizioni non in tempo reale ogni"));
                ui.add(egui::DragValue::new(&mut cfg.rescan_minutes).range(0..=1440));
                ui.label(tr("minuti (0 = mai)"));
            });
            if ui.button(tr("Ricostruisci indice ora")).clicked() {
                rebuild_now = true;
            }

            // ----- file contents -----
            section(ui, tr("Contenuto dei file"), p);
            ui.checkbox(&mut cfg.content, tr("Cerca anche dentro i file (testo, codice, PDF, Word, Excel, PowerPoint, OpenDocument)"));
            if cfg.content {
                let roots = cfg.content_roots();
                let mut remove = None;
                for (i, r) in roots.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.add_space(24.0);
                        ui.label(RichText::new(r).strong());
                        if !cfg.content_roots.is_empty() && ui.small_button(tr("Rimuovi")).clicked() {
                            remove = Some(i);
                        }
                    });
                }
                if let Some(i) = remove {
                    cfg.content_roots.remove(i);
                }
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    let r = ui.add(egui::TextEdit::singleline(&mut self.new_content_root).desired_width(ui.available_width() - 110.0).hint_text(tr("Cartella in cui leggere i file")));
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if (ui.button(tr("Aggiungi")).clicked() || enter) && !self.new_content_root.trim().is_empty() {
                        if cfg.content_roots.is_empty() {
                            cfg.content_roots = cfg.content_roots();
                        }
                        cfg.content_roots.push(self.new_content_root.trim().to_string());
                        self.new_content_root.clear();
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    ui.label(tr("Salta i file più grandi di"));
                    ui.add(egui::DragValue::new(&mut cfg.content_max_file_mb).range(1..=1024).suffix(" MB"));
                    ui.label(tr("· dimensione massima dell'indice"));
                    ui.add(egui::DragValue::new(&mut cfg.content_max_total_mb).range(64..=65536).suffix(" MB"));
                });
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    ui.checkbox(&mut cfg.content_ocr, tr("Leggi anche il testo nelle immagini e nei PDF scansionati (OCR, più lento)"));
                });
                if cfg.content_ocr && !crate::ocr::available() && cfg!(windows) {
                    ui.horizontal(|ui| {
                        ui.add_space(24.0);
                        ui.label(egui::RichText::new(tr("Nessuna lingua OCR installata: aggiungila in Impostazioni di Windows → Lingua")).small().color(egui::Color32::from_rgb(230, 160, 60)));
                    });
                }
                if let Some(c) = &self.engine.content {
                    ui.horizontal(|ui| {
                        ui.add_space(24.0);
                        let docs = c.doc_count();
                        let text = if c.is_busy() {
                            format!("{} {} · {} {}/{}", thousands(docs), tr("documenti"), tr("lettura in corso"), thousands(c.done.load(Ordering::Relaxed) as u64), thousands(c.todo.load(Ordering::Relaxed) as u64))
                        } else {
                            format!("{} {}", thousands(docs), tr("documenti nell'indice"))
                        };
                        ui.label(RichText::new(text).color(p.text3));
                        if ui.small_button(tr("Svuota")).clicked() {
                            let _ = c.clear();
                        }
                    });
                }
                self.semantic_settings(ui, &mut cfg, p);
            }

            // ----- sorting and groups -----
            section(ui, tr("Ordinamento e gruppi"), p);
            ui.horizontal(|ui| {
                ui.label(tr("Ordina per"));
                egui::ComboBox::from_id_salt("sortkey").selected_text(tr(cfg.sort.key.label())).show_ui(ui, |ui| {
                    for k in [SortKey::Relevance, SortKey::Name, SortKey::Modified, SortKey::Size, SortKey::Type] {
                        ui.selectable_value(&mut cfg.sort.key, k, tr(k.label()));
                    }
                });
                ui.checkbox(&mut cfg.sort.descending, tr("Decrescente"));
            });
            ui.checkbox(&mut cfg.group, tr("Raggruppa i risultati, in questo ordine:"));
            let mut swap = None;
            let n = cfg.group_order.len();
            for (i, g) in cfg.group_order.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    ui.label(format!("{}.  {}", i + 1, tr(g.label())));
                    if arrow_button(ui, 0, i > 0) {
                        swap = Some((i, i - 1));
                    }
                    if arrow_button(ui, 1, i + 1 < n) {
                        swap = Some((i, i + 1));
                    }
                });
            }
            if let Some((a, b)) = swap {
                cfg.group_order.swap(a, b);
            }

            // ----- filters -----
            section(ui, tr("Filtri"), p);
            ui.label(RichText::new(tr("Scegli quali filtri mostrare e in che ordine. Clic = un filtro, Ctrl+clic = più filtri.")).color(p.text3));
            let mut swap = None;
            let n = cfg.filters.len();
            ui.horizontal_wrapped(|ui| {
                for (i, f) in cfg.filters.iter_mut().enumerate() {
                    egui::Frame::new().fill(p.chip).corner_radius(CornerRadius::same(9)).inner_margin(egui::Margin::symmetric(6, 3)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut f.visible, tr(cat::label(f.cat)));
                            if arrow_button(ui, 2, i > 0) {
                                swap = Some((i, i - 1));
                            }
                            if arrow_button(ui, 3, i + 1 < n) {
                                swap = Some((i, i + 1));
                            }
                        });
                    });
                }
            });
            if let Some((a, b)) = swap {
                cfg.filters.swap(a, b);
            }

            // ----- appearance -----
            section(ui, tr("Aspetto"), p);
            ui.horizontal(|ui| {
                ui.label(tr("Tema"));
                ui.selectable_value(&mut cfg.theme, ThemeChoice::Auto, tr("Automatico (come Windows)"));
                ui.selectable_value(&mut cfg.theme, ThemeChoice::Light, tr("Chiaro"));
                ui.selectable_value(&mut cfg.theme, ThemeChoice::Dark, tr("Scuro"));
            });
            ui.horizontal(|ui| {
                ui.label(tr("Lingua"));
                ui.selectable_value(&mut cfg.language, Language::Auto, tr("Automatica (come Windows)"));
                ui.selectable_value(&mut cfg.language, Language::It, "Italiano");
                ui.selectable_value(&mut cfg.language, Language::En, "English");
            });

            // ----- shortcut -----
            section(ui, tr("Scorciatoia"), p);
            ui.horizontal(|ui| {
                ui.label(tr("Richiama Scovo con"));
                for (v, label) in [("double-ctrl", "Doppio Ctrl"), ("double-shift", "Doppio Shift"), ("double-alt", "Doppio Alt")] {
                    if ui.selectable_label(cfg.hotkey == v, tr(label)).clicked() {
                        cfg.hotkey = v.into();
                    }
                }
                let custom = !cfg.hotkey.starts_with("double-");
                if ui.selectable_label(custom, tr("Personalizzata")).clicked() && !custom {
                    cfg.hotkey = if self.custom_hotkey.is_empty() { "Alt+Space".into() } else { self.custom_hotkey.clone() };
                    self.custom_hotkey = cfg.hotkey.clone();
                }
            });
            if !cfg.hotkey.starts_with("double-") {
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    let r = ui.add(egui::TextEdit::singleline(&mut self.custom_hotkey).desired_width(220.0).hint_text(tr("Combinazione, es. Ctrl+Shift+F")));
                    if r.lost_focus() && !self.custom_hotkey.trim().is_empty() {
                        cfg.hotkey = self.custom_hotkey.trim().to_string();
                    }
                    if self.hotkey_error {
                        ui.label(RichText::new(tr("Combinazione non valida o già in uso")).color(p.busy));
                    }
                });
            }

            // ----- startup -----
            section(ui, tr("Avvio"), p);
            let mut auto = cfg.autostart.unwrap_or(false);
            if ui.checkbox(&mut auto, tr("Avvia Scovo con Windows")).changed() {
                platform::set_autostart(auto);
                cfg.autostart = Some(auto);
            }

            // ----- syntax help -----
            section(ui, tr("Sintassi di ricerca"), p);
            for (code, it, en) in SYNTAX {
                ui.horizontal(|ui| {
                    ui.add_sized([210.0, 18.0], egui::Label::new(RichText::new(*code).monospace().color(p.accent)));
                    ui.label(RichText::new(if crate::i18n::is_english() { *en } else { *it }).color(p.text2));
                });
            }
            // ----- about -----
            section(ui, tr("Informazioni"), p);
            ui.label(RichText::new(format!("Scovo {}", env!("CARGO_PKG_VERSION"))).size(15.0).strong());
            ui.label(RichText::new(tr("Creato da Kushniriuk D.")).color(p.text2));
            ui.label(RichText::new(tr("Gratuito e open source, licenza MIT. Nessuna telemetria: tutto resta sul tuo PC.")).color(p.text3));
            ui.hyperlink_to("github.com/dimakushniriuk-art/scovo", REPO_URL);
            ui.checkbox(&mut cfg.check_updates, tr("Controlla se ci sono nuove versioni (l'installazione chiede sempre conferma)"));
            ui.horizontal(|ui| {
                if ui.button(tr("Segnala un problema")).clicked() {
                    self.shared.hold_focus();
                    platform::open(&report_url());
                }
                if ui.button(tr("Apri il log degli errori")).clicked() {
                    self.shared.hold_focus();
                    if crate::log::path().exists() {
                        platform::open(&crate::log::path().to_string_lossy());
                    } else {
                        let c = self.shared.ctx.clone();
                        self.toast(&c, tr("Nessun errore registrato"));
                    }
                }
            });
            ui.add_space(8.0);
            ui.label(RichText::new(format!("{} {}", tr("Impostazioni salvate in"), Config::path().display())).small().color(p.text3));
        });

        #[cfg(windows)]
        if browse {
            self.shared.hold_focus();
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                cfg.locations.push(Location { path: dir.to_string_lossy().into_owned(), enabled: true });
            }
            self.shared.hold_focus();
        }
        #[cfg(not(windows))]
        let _ = browse;

        if cfg.language != before.language {
            crate::i18n::set(cfg.language);
        }
        if cfg.hotkey != before.hotkey {
            platform::set_double_tap(&cfg.hotkey);
            #[cfg(windows)]
            {
                self.hotkey_error = !self.os.set_hotkey(&cfg.hotkey);
            }
        }
        if cfg != before {
            self.apply_config(cfg);
        }
        if rebuild_now {
            let ctx = self.shared.ctx.clone();
            self.engine.rebuild(move |_| ctx.request_repaint());
        }
    }
}

pub const REPO_URL: &str = "https://github.com/dimakushniriuk-art/scovo";

/// Pre-filled GitHub issue (opened in the browser; nothing is sent by the
/// app). The log is not included: the user can attach it if they want.
fn report_url() -> String {
    let enc = |s: &str| -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    format!(
        "{REPO_URL}/issues/new?template=bug.yml&version={}&windows={}",
        enc(env!("CARGO_PKG_VERSION")),
        enc(&platform::os_version())
    )
}

const SYNTAX: &[(&str, &str, &str)] = &[
    ("fattura 2026", "tutte le parole nel nome, in qualsiasi ordine", "all words in the name, any order"),
    ("\"rapporto finale\"", "frase esatta", "exact phrase"),
    ("foto|video   foto OR video", "una delle alternative", "either alternative"),
    ("-bozza", "escludi i nomi che contengono la parola", "exclude names containing the word"),
    ("*.pdf   img_????.jpg", "caratteri jolly sul nome intero", "wildcards on the whole name"),
    ("regex:^IMG_\\d+", "espressione regolare", "regular expression"),
    ("clienti\\2026   path:progetti", "cerca nel percorso completo", "search the full path"),
    ("ext:pdf,docx", "estensioni", "extensions"),
    ("type:immagine", "tipo (cartella, pdf, documento, foglio…)", "type (folder, pdf, document, sheet…)"),
    ("size:>10mb   size:1mb..50mb", "dimensione", "size"),
    ("date:oggi   date:settimana   date:2026-03", "data di modifica", "date modified"),
    ("folder:   file:", "solo cartelle / solo file", "folders only / files only"),
];

/// Small button with a painted triangle (fonts may lack arrow glyphs).
/// `dir`: 0 = up, 1 = down, 2 = left, 3 = right.
fn arrow_button(ui: &mut egui::Ui, dir: u8, enabled: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(22.0, 20.0), if enabled { Sense::click() } else { Sense::hover() });
    let v = ui.visuals();
    let fill = if !enabled { Color32::TRANSPARENT } else if resp.hovered() { v.widgets.hovered.bg_fill } else { v.widgets.inactive.bg_fill };
    let color = if enabled { v.text_color() } else { v.weak_text_color().gamma_multiply(0.5) };
    ui.painter().rect_filled(r, CornerRadius::same(5), fill);
    let c = r.center();
    let pts = match dir {
        0 => vec![c + vec2(-4.0, 2.5), c + vec2(4.0, 2.5), c + vec2(0.0, -3.0)],
        1 => vec![c + vec2(-4.0, -2.5), c + vec2(4.0, -2.5), c + vec2(0.0, 3.0)],
        2 => vec![c + vec2(2.5, -4.0), c + vec2(2.5, 4.0), c + vec2(-3.0, 0.0)],
        _ => vec![c + vec2(-2.5, -4.0), c + vec2(-2.5, 4.0), c + vec2(3.0, 0.0)],
    };
    ui.painter().add(Shape::convex_polygon(pts, color, Stroke::NONE));
    enabled && resp.clicked()
}

fn section(ui: &mut egui::Ui, title: &str, p: &Palette) {
    ui.add_space(10.0);
    ui.label(RichText::new(title.to_uppercase()).size(11.5).strong().color(p.text3));
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, p.line));
    ui.add_space(4.0);
}

fn root_line(ui: &mut egui::Ui, path: &str, status: &Status, p: &Palette, remove: Option<&mut dyn FnMut()>) {
    ui.horizontal(|ui| {
        let info = status.roots.iter().find(|r| r.path.trim_end_matches(['\\', '/']).eq_ignore_ascii_case(path.trim_end_matches(['\\', '/'])));
        let (dot, text) = match info {
            Some(r) if r.mode == "mft" => (p.ok, format!("{} · {} {}", tr("istantaneo"), thousands(r.count as u64), tr("elementi"))),
            Some(r) if r.mode == "scan" => (p.busy, format!("{} · {} {}", tr("scansione"), thousands(r.count as u64), tr("elementi"))),
            Some(_) => (Color32::from_rgb(255, 69, 58), tr("non raggiungibile").to_string()),
            None => (p.text3, if status.indexing { tr("Indicizzazione…").to_string() } else { String::new() }),
        };
        let (r, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 3.5, dot);
        ui.label(RichText::new(path).strong());
        ui.label(RichText::new(text).color(p.text3));
        if let Some(remove) = remove {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button(tr("Rimuovi")).clicked() {
                    remove();
                }
            });
        }
    });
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

fn paint_gear(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(2.0, color);
    for k in 0..8 {
        let a = k as f32 * std::f32::consts::TAU / 8.0;
        let d = vec2(a.cos(), a.sin());
        painter.line_segment([c + d * 6.0, c + d * 8.5], Stroke::new(2.6, color));
    }
    painter.circle_stroke(c, 6.0, stroke);
    painter.circle_stroke(c, 2.2, Stroke::new(1.6, color));
}

/// Rounded tile with a soft gloss on its upper part.
fn paint_tile(painter: &egui::Painter, r: Rect, top: Color32, bottom: Color32, radius: u8) {
    painter.rect_filled(r, CornerRadius::same(radius), bottom);
    let steps = 6;
    for k in 0..steps {
        let t = k as f32 / steps as f32;
        let band = Rect::from_min_max(r.min, pos2(r.right(), r.top() + r.height() * (1.0 - t) * 0.75));
        let c = top.gamma_multiply(1.0 / steps as f32 * 1.4);
        let low = if t < 0.4 { radius / 2 } else { 0 };
        painter.rect_filled(band, CornerRadius { nw: radius, ne: radius, sw: low, se: low }, c);
    }
    painter.rect_stroke(r, CornerRadius::same(radius), Stroke::new(1.0, Color32::from_white_alpha(46)), StrokeKind::Inside);
}

fn paint_folder_glyph(painter: &egui::Painter, c: Pos2, s: f32, color: Color32) {
    let body = Rect::from_center_size(c + vec2(0.0, 1.0 * s), vec2(14.0 * s, 9.5 * s));
    let tab = Rect::from_min_size(body.left_top() - vec2(0.0, 2.2 * s), vec2(6.0 * s, 3.0 * s));
    painter.rect_filled(tab, CornerRadius::same((1.5 * s) as u8), color);
    painter.rect_filled(body, CornerRadius::same((2.0 * s) as u8), color);
}

/// The file's real Windows icon; a coloured tile until it is loaded (and on
/// other systems, during development).
fn draw_icon(painter: &egui::Painter, r: Rect, c: u8, ext: &str, path: &str, is_dir: bool) {
    if let Some(t) = crate::icons::get(path, is_dir, r.width() > 48.0) {
        let fit = fit_rect(t.resolution_vec2(), r);
        painter.image(t.id(), fit, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        return;
    }
    let (top, bottom) = theme::cat_colors(c);
    paint_tile(painter, r, top, bottom, (r.width() * 0.25) as u8);
    if c == cat::FOLDER {
        paint_folder_glyph(painter, r.center(), r.width() / 32.0, Color32::WHITE);
    } else if !ext.is_empty() {
        let size = if ext.len() <= 3 { 10.0 } else { 8.5 };
        painter.text(r.center() + vec2(0.0, 0.5), Align2::CENTER_CENTER, ext.to_uppercase(), FontId::new(size, theme::bold()), Color32::WHITE);
    } else {
        let page = Rect::from_center_size(r.center(), vec2(r.width() * 0.38, r.height() * 0.48));
        painter.rect_filled(page, CornerRadius::same(2), Color32::from_white_alpha(235));
    }
}

/// Returns the clicked chip and whether Ctrl was held.
fn draw_chips(ui: &mut egui::Ui, area: Rect, chips: &[Option<u8>], active: &[u8], p: &Palette) -> Option<(Option<u8>, bool)> {
    // The row scrolls sideways (mouse wheel) when the chips do not fit.
    let mut child = ui.new_child(UiBuilder::new().max_rect(area));
    let mut clicked = None;
    let out = egui::ScrollArea::horizontal()
        .id_salt("chips")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(&mut child, |ui| {
            let (row, _) = ui.allocate_exact_size(vec2(chips_width(ui, chips, active), area.height()), Sense::hover());
            clicked = draw_chip_row(ui, row, chips, active, p);
        });
    // Fade on the right edge hints that more chips are hidden.
    if out.content_size.x > area.width() + 1.0 && out.state.clamped_offset().x + area.width() < out.content_size.x - 1.0 {
        let fade = Rect::from_min_max(pos2(area.right() - 40.0, area.top()), area.max);
        let mut mesh = Mesh::default();
        let solid = p.glass.gamma_multiply(1.6);
        mesh.colored_vertex(fade.left_top(), Color32::TRANSPARENT);
        mesh.colored_vertex(fade.right_top(), solid);
        mesh.colored_vertex(fade.right_bottom(), solid);
        mesh.colored_vertex(fade.left_bottom(), Color32::TRANSPARENT);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        ui.painter().add(Shape::mesh(mesh));
    }
    clicked
}

fn chip_label_width(ui: &egui::Ui, c: Option<u8>, on: bool) -> f32 {
    let label = tr(c.map(cat::label).unwrap_or("Tutto"));
    let font = FontId::new(12.5, if on { theme::bold() } else { FontFamily::Proportional });
    let w = ui.painter().layout_no_wrap(label.to_string(), font, Color32::WHITE).size().x;
    22.0 + if c.is_some() { 20.0 } else { 0.0 } + w
}

fn chips_width(ui: &egui::Ui, chips: &[Option<u8>], active: &[u8]) -> f32 {
    let on = |c: &Option<u8>| match c {
        None => active.is_empty(),
        Some(c) => active.contains(c),
    };
    32.0 + chips.iter().map(|c| chip_label_width(ui, *c, on(c)) + 6.0).sum::<f32>()
}

fn draw_chip_row(ui: &mut egui::Ui, area: Rect, chips: &[Option<u8>], active: &[u8], p: &Palette) -> Option<(Option<u8>, bool)> {
    let mut x = area.left() + 16.0;
    let h = 28.0;
    let y = area.top() + 6.0;
    let mut clicked = None;
    let painter = ui.painter().clone();
    for (i, c) in chips.iter().enumerate() {
        let on = match c {
            None => active.is_empty(),
            Some(c) => active.contains(c),
        };
        let label = tr(c.map(cat::label).unwrap_or("Tutto"));
        let font = FontId::new(12.5, if on { theme::bold() } else { FontFamily::Proportional });
        let galley = painter.layout_no_wrap(label.to_string(), font, if on { p.text } else { p.text2 });
        let icon_w = if c.is_some() { 20.0 } else { 0.0 };
        let w = 11.0 + icon_w + galley.size().x + 11.0;
        let r = Rect::from_min_size(pos2(x, y), vec2(w, h));
        let resp = ui.interact(r, ui.scope_id().with(("chip", i)), Sense::click());
        let fill = if on {
            p.accent_soft
        } else if resp.hovered() {
            p.chip_hover
        } else {
            p.chip
        };
        painter.rect_filled(r, CornerRadius::same(14), fill);
        if on {
            painter.rect_stroke(r, CornerRadius::same(14), Stroke::new(1.0, p.accent.gamma_multiply(0.6)), StrokeKind::Inside);
        }
        let mut tx = r.left() + 11.0;
        if let Some(c) = c {
            let ir = Rect::from_center_size(pos2(r.left() + 8.0 + 7.0, r.center().y), vec2(15.0, 15.0));
            let sample = match *c {
                cat::PDF => "x.pdf",
                cat::DOCUMENT => "x.docx",
                cat::SHEET => "x.xlsx",
                cat::SLIDES => "x.pptx",
                cat::IMAGE => "x.jpg",
                cat::VIDEO => "x.mp4",
                cat::AUDIO => "x.mp3",
                cat::ARCHIVE => "x.zip",
                cat::CODE => "x.json",
                cat::APP => "x.exe",
                _ => "",
            };
            if let Some(t) = crate::icons::get(sample, *c == cat::FOLDER, false) {
                painter.image(t.id(), ir.expand(1.5), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            } else {
                let (top, bottom) = theme::cat_colors(*c);
                paint_tile(&painter, ir, top, bottom, 4);
                if *c == cat::FOLDER {
                    paint_folder_glyph(&painter, ir.center(), 0.5, Color32::WHITE);
                }
            }
            tx += icon_w;
        }
        painter.galley(pos2(tx, r.center().y - galley.size().y / 2.0), galley, p.text);
        if resp.clicked() {
            clicked = Some((*c, ui.input(|i| i.modifiers.command)));
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        x += w + 6.0;
    }
    clicked
}

enum BarClick {
    Sort(SortKey),
    Group,
    Preview,
}

const PANEL_W: f32 = 290.0;

/// Fits an image of `size` inside `area`, centred, never enlarged past 2x.
fn fit_rect(size: egui::Vec2, area: Rect) -> Rect {
    let scale = (area.width() / size.x).min(area.height() / size.y).min(2.0);
    Rect::from_center_size(area.center(), size * scale)
}

/// Small on/off switch with a label; returns the clickable response.
fn toggle(ui: &mut egui::Ui, painter: &egui::Painter, right: f32, cy: f32, label: &str, on: bool, id: &str, p: &Palette) -> (egui::Response, f32) {
    let g = painter.layout_no_wrap(label.to_string(), FontId::proportional(11.5), if on { p.text } else { p.text3 });
    let sw = Rect::from_min_size(pos2(right - 26.0, cy - 7.0), vec2(26.0, 14.0));
    let br = Rect::from_min_max(pos2(sw.left() - g.size().x - 8.0, cy - 10.0), pos2(sw.right(), cy + 10.0));
    let resp = ui.interact(br, ui.scope_id().with(id), Sense::click());
    painter.galley(pos2(br.left(), cy - g.size().y / 2.0), g, p.text);
    painter.rect_filled(sw, CornerRadius::same(7), if on { p.accent } else { p.chip_hover });
    let knob = if on { sw.right() - 7.0 } else { sw.left() + 7.0 };
    painter.circle_filled(pos2(knob, cy), 5.0, Color32::WHITE);
    (resp, br.left())
}

/// Sort buttons on the left, group and preview switches on the right.
fn draw_sort_bar(ui: &mut egui::Ui, r: Rect, cfg: &Config, p: &Palette) -> Option<BarClick> {
    let mut x = r.left() + 18.0;
    let cy = r.center().y;
    let mut out = None;
    let painter = ui.painter().clone();
    let g = painter.layout_no_wrap(format!("{}:", tr("Ordina")), FontId::proportional(11.5), p.text3);
    painter.galley(pos2(x, cy - g.size().y / 2.0), g.clone(), p.text3);
    x += g.size().x + 8.0;
    for key in [SortKey::Relevance, SortKey::Name, SortKey::Modified, SortKey::Size, SortKey::Type] {
        let on = cfg.sort.key == key;
        let g = painter.layout_no_wrap(tr(key.label()).to_string(), FontId::new(11.5, if on { theme::bold() } else { FontFamily::Proportional }), if on { p.text } else { p.text2 });
        let w = g.size().x + if on && key != SortKey::Relevance { 24.0 } else { 14.0 };
        let br = Rect::from_min_size(pos2(x, cy - 10.0), vec2(w, 20.0));
        let resp = ui.interact(br, ui.scope_id().with(("sort", key as u8)), Sense::click());
        if on || resp.hovered() {
            painter.rect_filled(br, CornerRadius::same(6), if on { p.chip_hover } else { p.chip });
        }
        painter.galley(pos2(br.left() + 7.0, cy - g.size().y / 2.0), g, p.text);
        if on && key != SortKey::Relevance {
            let ax = br.right() - 10.0;
            let (a, b) = if cfg.sort.descending { (-3.0, 3.0) } else { (3.0, -3.0) };
            painter.add(Shape::convex_polygon(vec![pos2(ax - 3.5, cy - a * 0.6), pos2(ax + 3.5, cy - a * 0.6), pos2(ax, cy - b * 0.6)], p.text2, Stroke::NONE));
        }
        if resp.clicked() {
            out = Some(BarClick::Sort(key));
        }
        x += w + 4.0;
    }
    let (resp, left) = toggle(ui, &painter, r.right() - 18.0, cy, tr("Anteprima"), cfg.preview, "preview", p);
    if resp.clicked() {
        out = Some(BarClick::Preview);
    }
    let (resp, _) = toggle(ui, &painter, left - 18.0, cy, tr("Gruppi"), cfg.group, "group", p);
    if resp.clicked() {
        out = Some(BarClick::Group);
    }
    out
}

fn draw_group_header(ui: &mut egui::Ui, g: Group, count: usize, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, GROUP_H), Sense::hover());
    if !ui.is_rect_visible(r) {
        return;
    }
    let text = format!("{}  ·  {}", tr(g.label()).to_uppercase(), thousands(count as u64));
    ui.painter().text(pos2(r.left() + 10.0, r.bottom() - 9.0), Align2::LEFT_CENTER, text, FontId::new(10.5, theme::bold()), p.text3);
}

fn draw_row(
    ui: &mut egui::Ui,
    it: &Item,
    selected: bool,
    scroll: bool,
    terms: &[String],
    p: &Palette,
    rename: Option<&mut String>,
) -> Option<RowAction> {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, ROW_H), Sense::click());
    if scroll {
        resp.scroll_to_me(None);
    }
    if !ui.is_rect_visible(r) {
        return None;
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
    draw_icon(&painter, icon, it.cat, ext, &it.path, it.is_dir);

    let side_x = r.right() - 12.0;
    let size = it.size.map(human_size).unwrap_or_default();
    let date = it.modified.map(human_date).unwrap_or_default();
    painter.text(pos2(side_x, r.top() + 15.0), Align2::RIGHT_CENTER, size, FontId::proportional(11.5), p.text3);
    painter.text(pos2(side_x, r.top() + 32.0), Align2::RIGHT_CENTER, date, FontId::proportional(11.5), p.text3);

    let text_left = icon.right() + 12.0;
    let text_w = (side_x - 110.0 - text_left).max(50.0);

    if let Some(buf) = rename {
        let er = Rect::from_min_size(pos2(text_left - 4.0, r.top() + 4.0), vec2(text_w, 22.0));
        let e = ui.put(er, egui::TextEdit::singleline(buf).font(FontId::proportional(14.0)));
        e.request_focus();
    } else {
        let mut job = highlight(&it.name, terms, p);
        job.wrap = egui::text::TextWrapping::truncate_at_width(text_w);
        let name = painter.layout_job(job);
        painter.galley(pos2(text_left, r.top() + 7.0), name, p.text);
    }

    if let Some((snip, marks)) = &it.snippet {
        // Content match: show the text around the match instead of the folder.
        let mut job = LayoutJob::default();
        let normal = TextFormat { font_id: FontId::proportional(11.5), color: p.text2, ..Default::default() };
        let marked = TextFormat { font_id: FontId::new(11.5, theme::bold()), color: p.mark, ..Default::default() };
        let mut at = 0;
        for m in marks.iter().filter(|m| m.end <= snip.len() && snip.is_char_boundary(m.start) && snip.is_char_boundary(m.end)) {
            if m.start >= at {
                job.append(&snip[at..m.start], 0.0, normal.clone());
                job.append(&snip[m.start..m.end], 0.0, marked.clone());
                at = m.end;
            }
        }
        job.append(&snip[at..], 0.0, normal);
        job.wrap = egui::text::TextWrapping::truncate_at_width(text_w);
        let g = painter.layout_job(job);
        painter.galley(pos2(text_left, r.top() + 27.0), g, p.text2);
    } else {
        let path = elide_start(&painter, &it.dir, FontId::proportional(11.5), text_w);
        painter.text(pos2(text_left, r.top() + 27.0), Align2::LEFT_TOP, path, FontId::proportional(11.5), p.text3);
    }
    let resp = if it.snippet.is_some() { resp.on_hover_text(&it.path) } else { resp };

    let mut action = None;
    if resp.clicked() {
        action = Some(RowAction::Select);
    }
    if resp.double_clicked() {
        action = Some(RowAction::Open);
    }
    resp.context_menu(|ui| {
        ui.set_min_width(230.0);
        let item = |ui: &mut egui::Ui, label: &str, keys: &str| ui.add(egui::Button::new(label).shortcut_text(keys)).clicked();
        if item(ui, tr("Apri"), "Invio") {
            action = Some(RowAction::Open);
        }
        if item(ui, tr("Mostra nella cartella"), "Ctrl+Invio") {
            action = Some(RowAction::Reveal);
        }
        if item(ui, tr("Apri con…"), "Shift+Invio") {
            action = Some(RowAction::OpenWith);
        }
        ui.separator();
        if item(ui, tr("Copia percorso"), "Ctrl+C") {
            action = Some(RowAction::Copy);
        }
        if item(ui, tr("Rinomina"), "F2") {
            action = Some(RowAction::Rename);
        }
        if item(ui, tr("Sposta nel cestino"), "Shift+Canc") {
            action = Some(RowAction::Recycle);
        }
        ui.separator();
        if item(ui, tr("Proprietà"), "Alt+Invio") {
            action = Some(RowAction::Properties);
        }
        if action.is_some() {
            ui.close();
        }
    });
    action
}

fn draw_footer(ui: &mut egui::Ui, r: Rect, st: &Status, p: &Palette, toast: Option<&str>, content: Option<(usize, usize)>) -> bool {
    let painter = ui.painter().clone();
    let mut x = r.left() + 16.0;
    let cy = r.center().y;
    if let Some(t) = toast {
        painter.text(pos2(x, cy), Align2::LEFT_CENTER, t, FontId::new(12.0, theme::bold()), p.text);
    } else {
        let hints: &[(&[&str], &str)] = &[
            (&["Invio"], "Apri"),
            (&["Ctrl", "Invio"], "Cartella"),
            (&["Ctrl", "C"], "Copia percorso"),
            (&["F2"], "Rinomina"),
            (&["Spazio"], "Anteprima"),
            (&["Tab"], "Filtro"),
            (&["Esc"], "Chiudi"),
        ];
        // Leave room for the status text on the right.
        let limit = r.right() - 300.0;
        for (keys, label) in hints {
            let label_w = painter.layout_no_wrap(tr(label).to_string(), FontId::proportional(11.5), p.text3).size().x;
            if x + label_w + 30.0 * keys.len() as f32 > limit {
                break;
            }
            for k in *keys {
                let k = match (*k, crate::i18n::is_english()) {
                    ("Invio", true) => "Enter",
                    ("Spazio", true) => "Space",
                    (k, _) => k,
                };
                let g = painter.layout_no_wrap(k.to_string(), FontId::proportional(10.5), p.text2);
                let kr = Rect::from_min_size(pos2(x, cy - 9.0), vec2(g.size().x.max(10.0) + 10.0, 18.0));
                painter.rect_filled(kr, CornerRadius::same(5), p.chip_hover);
                painter.galley(kr.center() - g.size() / 2.0, g, p.text2);
                x = kr.right() + 3.0;
            }
            let g = painter.layout_no_wrap(tr(label).to_string(), FontId::proportional(11.5), p.text3);
            painter.galley(pos2(x + 2.0, cy - g.size().y / 2.0), g.clone(), p.text3);
            x += g.size().x + 14.0;
        }
    }

    let (dot, text) = if st.indexing {
        (p.busy, tr("Indicizzazione…").to_string())
    } else {
        let mode = if st.live { tr("in tempo reale") } else { tr("scansione cartelle") };
        let meta = if st.meta_ready { String::new() } else { format!(" · {}", tr("metadati in caricamento")) };
        let meta = match content {
            Some((done, todo)) if todo > 0 => format!("{meta} · {} {}/{}", tr("contenuti"), thousands(done as u64), thousands(todo as u64)),
            _ => meta,
        };
        (p.ok, format!("{} {} · {mode}{meta}", thousands(st.count as u64), tr("elementi")))
    };
    let mut right = r.right() - 22.0;
    let mut admin_clicked = false;
    if st.needs_admin && !st.indexing {
        let g = painter.layout_no_wrap(tr("Indice istantaneo").into(), FontId::new(11.0, theme::bold()), p.text);
        let br = Rect::from_min_size(pos2(right - g.size().x - 16.0, cy - 10.0), vec2(g.size().x + 16.0, 20.0));
        let resp = ui.interact(br, ui.scope_id().with("admin"), Sense::click()).on_hover_text(tr(
            "Riavvia come amministratore: legge la tabella NTFS, indicizza in pochi secondi e si aggiorna in tempo reale",
        ));
        painter.rect_filled(br, CornerRadius::same(6), if resp.hovered() { p.accent } else { p.accent_soft });
        painter.galley(br.center() - g.size() / 2.0, g, p.text);
        admin_clicked = resp.clicked();
        right = br.left() - 10.0;
    }
    let g = painter.layout_no_wrap(text, FontId::proportional(11.5), p.text3);
    let tx = (right - g.size().x).max(x + 10.0);
    painter.galley(pos2(tx, cy - g.size().y / 2.0), g, p.text3);
    let pulse = if st.indexing { 0.55 + 0.45 * ((ui.input(|i| i.time) * 4.0).sin() as f32).abs() } else { 1.0 };
    painter.circle_filled(pos2(tx - 9.0, cy), 3.5, dot.gamma_multiply(pulse));
    admin_clicked
}

// ---------------------------------------------------------------- text helpers

/// Plain words of the query, for highlighting matches in names.
fn highlight_terms(query: &str) -> Vec<String> {
    query
        .split(|c: char| c.is_whitespace() || c == '|' || c == '"')
        .filter(|t| !t.is_empty() && !t.contains(':') && !t.starts_with('-') && !t.starts_with('!') && !t.contains(['*', '?', '\\', '/']))
        .map(|t| t.to_lowercase())
        .filter(|t| t != "or")
        .collect()
}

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
    let sep = if crate::i18n::is_english() { ',' } else { '.' };
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(sep);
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
        let s = format!("{v:.1} {}", U[u]);
        if crate::i18n::is_english() { s } else { s.replace('.', ",") }
    } else {
        format!("{v:.0} {}", U[u])
    }
}

fn human_date_time(ms: i64) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_millis_opt(ms).single() {
        Some(t) if crate::i18n::is_english() => t.format("%Y-%m-%d %H:%M").to_string(),
        Some(t) => t.format("%d/%m/%Y %H:%M").to_string(),
        None => String::new(),
    }
}

/// Local date: dd/mm/yyyy in Italian, yyyy-mm-dd in English.
fn human_date(ms: i64) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_millis_opt(ms).single() {
        Some(t) if crate::i18n::is_english() => t.format("%Y-%m-%d").to_string(),
        Some(t) => t.format("%d/%m/%Y").to_string(),
        None => String::new(),
    }
}

fn meta_text(res: Option<&Results>, query: &str, cats: &[u8]) -> String {
    match res {
        Some(r) if !query.trim().is_empty() || !cats.is_empty() => {
            let n = if r.total == 1 { format!("1 {}", tr("risultato")) } else { format!("{} {}", thousands(r.total as u64), tr("risultati")) };
            format!("{n} · {:.0} ms", r.took_ms.max(1.0))
        }
        _ => String::new(),
    }
}

fn empty_text(query: &str, cats: &[u8], st: &Status, res: Option<&Results>) -> (String, String) {
    if st.indexing && st.count == 0 {
        return (tr("Sto indicizzando i tuoi file…").into(), tr("Puoi già scrivere: i risultati arrivano appena l'indice è pronto").into());
    }
    if query.trim().is_empty() && cats.is_empty() {
        return (
            tr("Digita per cercare in tutto il PC").into(),
            tr("\"frase esatta\"  ·  foto|video  ·  -escludi  ·  *.pdf  ·  size:>10mb  ·  date:settimana").into(),
        );
    }
    if res.is_some() {
        (tr("Nessun risultato").into(), tr("Prova un'altra parola o togli il filtro").into())
    } else {
        (String::new(), String::new())
    }
}

impl App {
    /// Settings for search by meaning: on/off, model download, progress.
    fn semantic_settings(&mut self, ui: &mut egui::Ui, cfg: &mut Config, p: &crate::theme::Palette) {
        use crate::semantic::State;
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            ui.checkbox(&mut cfg.semantic, tr("Cerca anche per significato (IA locale, funziona senza internet)"));
        });
        if !cfg.semantic {
            return;
        }
        let s = self.engine.semantic.clone();
        ui.horizontal(|ui| {
            ui.add_space(48.0);
            match s.state() {
                State::Missing => {
                    ui.label(RichText::new(tr("Serve un modello da scaricare una volta sola")).color(p.text3));
                    let label = format!("{} ({} MB)", tr("Scarica il modello"), crate::semantic::MODEL_MB);
                    if ui.button(label).clicked() {
                        self.download_semantic();
                    }
                }
                State::Downloading { done, total } => {
                    ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).desired_width(200.0));
                    ui.label(RichText::new(format!("{} / {} MB", done >> 20, total >> 20)).color(p.text3));
                    if ui.small_button(tr("Annulla")).clicked() {
                        s.stop();
                    }
                }
                State::Ready => {
                    let docs = s.doc_count() as u64;
                    let text = if s.is_busy() {
                        format!("{} {}/{}", tr("analisi in corso"), thousands(s.done.load(Ordering::Relaxed) as u64), thousands(s.todo.load(Ordering::Relaxed) as u64))
                    } else {
                        format!("{} {}", thousands(docs), tr("documenti analizzati"))
                    };
                    ui.label(RichText::new(text).color(p.text3));
                    if ui.small_button(tr("Rimuovi il modello")).clicked() {
                        s.remove();
                    }
                }
                State::Failed(e) => {
                    ui.label(RichText::new(format!("{}: {e}", tr("Errore"))).color(egui::Color32::from_rgb(230, 110, 90)));
                    if ui.small_button(tr("Riprova")).clicked() {
                        self.download_semantic();
                    }
                }
            }
        });
    }

    fn download_semantic(&self) {
        let (ctx, engine) = (self.shared.ctx.clone(), self.engine.clone());
        let ctx2 = ctx.clone();
        self.engine.semantic.download(
            move || ctx.request_repaint(),
            move || {
                engine.refresh_semantic();
                ctx2.request_repaint();
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formatting() {
        crate::i18n::set(Language::It);
        assert_eq!(thousands(1234567), "1.234.567");
        assert_eq!(thousands(12), "12");
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1,5 KB");
        assert_eq!(human_size(50 * 1024 * 1024), "50 MB");
        assert_eq!(extension("a.docx"), "docx");
        assert_eq!(extension("archive.tar.gz"), "gz");
        assert_eq!(extension(".bashrc"), "");
        assert_eq!(highlight_terms("Foto|video -bozza ext:pdf \"rapporto finale\" OR x"), ["foto", "video", "rapporto", "finale", "x"]);
    }
}
