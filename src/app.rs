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
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub const TITLE: &str = "Scovo";
/// The window is the size of an iPhone 18 Pro Max screen (6.9", 1320×2868
/// px at 3×, i.e. 440×956 points), shrunk if the monitor is shorter.
pub const WIDTH: f32 = 440.0;
/// The width can be dragged between these (points).
pub const MIN_WIDTH: f32 = 340.0;
pub const MAX_WIDTH: f32 = 1000.0;

pub fn clamp_width(w: f32) -> f32 {
    if w.is_finite() { w.clamp(MIN_WIDTH, MAX_WIDTH) } else { WIDTH }
}
pub const HEIGHT: f32 = 956.0;
/// The title bar on top (icon, name, version, window buttons).
pub const TITLE_H: f32 = 38.0;

/// State of the "Cerca aggiornamenti" button in Aggiornamenti e info.
#[derive(Clone, PartialEq)]
enum UpdateCheck {
    Idle,
    Checking,
    Latest,
    Failed,
}
/// Whole window height: the phone screen plus the title bar.
pub const WIN_H: f32 = HEIGHT + TITLE_H;

/// How the window is placed: phone-sized and centred (default), on half
/// of the screen, or on the whole screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WinMode {
    Phone = 0,
    HalfLeft = 1,
    HalfRight = 2,
    Full = 3,
}

impl WinMode {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => WinMode::HalfLeft,
            2 => WinMode::HalfRight,
            3 => WinMode::Full,
            _ => WinMode::Phone,
        }
    }
}
/// The preview opens to the right, this many times the phone width.
const PREVIEW_RATIO: f32 = 1.45;

const HEADER_H: f32 = 64.0;
/// One row of small file-type tiles (icons only, or icons with names);
/// more rows when the window is too narrow for all of them.
const TILES_H: f32 = 52.0;
const TILES_LABELS_H: f32 = 66.0;
const SORT_H: f32 = 30.0;
const FOOTER_H: f32 = 34.0;
/// Row of filter labels under the type icons.
const CHIPS_H: f32 = 30.0;
/// Line with the useful keys, above the footer.
const KEYBAR_H: f32 = 22.0;
const ROW_H: f32 = 48.0;
const GROUP_H: f32 = 28.0;
const LIMIT: usize = 500;

static ZOOM_BITS: AtomicU64 = AtomicU64::new(0x3FF0_0000_0000_0000); // 1.0

/// Current text/UI scale (1.0 = 100%).
fn zoom() -> f32 {
    f64::from_bits(ZOOM_BITS.load(Ordering::Relaxed)) as f32
}

fn set_zoom(z: f32) {
    ZOOM_BITS.store((z as f64).to_bits(), Ordering::Relaxed);
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// State shared with the hotkey, keyboard hook and tray threads.
pub struct Shared {
    pub ctx: egui::Context,
    pub hwnd: isize,
    just_shown: AtomicBool,
    shown_at: AtomicU64,
    /// Window width in points (f32 bits), as the user left it.
    width: AtomicU64,
    /// WinMode as u8.
    mode: AtomicU8,
    /// An Open/Save window that was in front when Scovo was called: the
    /// chosen result can be sent to it (handle, title).
    dialog: Mutex<Option<(isize, String)>>,
}

impl Shared {
    pub fn show(&self) {
        *self.dialog.lock() = platform::file_dialog_in_front(self.hwnd);
        self.shown_at.store(now_ms(), Ordering::Relaxed);
        self.just_shown.store(true, Ordering::Relaxed);
        self.apply_mode(true);
        self.ctx.request_repaint();
    }

    pub fn mode(&self) -> WinMode {
        WinMode::from_u8(self.mode.load(Ordering::Relaxed))
    }

    fn set_mode(&self, m: WinMode) {
        self.mode.store(m as u8, Ordering::Relaxed);
        self.apply_mode(false);
    }

    /// Puts the window where its mode says: centred phone size, or a half
    /// or all of the monitor's work area (the taskbar stays visible).
    fn apply_mode(&self, show: bool) {
        let z = zoom();
        match self.mode() {
            WinMode::Phone => platform::place(self.hwnd, self.width() * z, WIN_H * z, show),
            m => platform::place_area(self.hwnd, m as u8, show),
        }
        if !cfg!(windows) {
            let cmd = match self.mode() {
                WinMode::Phone => egui::ViewportCommand::InnerSize(vec2(self.width(), WIN_H)),
                _ => egui::ViewportCommand::InnerSize(vec2(1600.0, WIN_H)),
            };
            self.ctx.send_viewport_cmd(cmd);
        }
    }

    pub fn hide(&self) {
        crate::private::lock();
        platform::hide(self.hwnd);
    }

    /// Re-applies the window size (after a text size change) if shown.
    fn show_if_visible(&self) {
        if platform::is_foreground(self.hwnd) {
            self.apply_mode(false);
        }
    }

    pub fn width(&self) -> f32 {
        f64::from_bits(self.width.load(Ordering::Relaxed)) as f32
    }

    fn set_width(&self, w: f32) {
        self.width.store((clamp_width(w) as f64).to_bits(), Ordering::Relaxed);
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
    CopyFile,
    CutFile,
    CopyTo,
    MoveTo,
    Properties,
    Zip,
    Favorite,
    Tags,
    /// Two files side by side, differences marked.
    Compare,
    /// Dragged out of the list, into Explorer or another app.
    Drag,
    /// Windows Terminal (or PowerShell) in the file's folder.
    Terminal,
    /// Copies the path written in one of `PATH_FORMATS`.
    CopyPathAs(usize),
    /// Windows share window (Nearby sharing, Mail, apps).
    Share,
    /// Many names at once, with a preview.
    BulkRename,
    /// Add to (or take out of) a collection.
    Collection,
    /// Overwrite and delete for good (asks first).
    Shred,
    /// Files that look like this one (photos, documents, names).
    Similar,
    /// A command from a plugin, by its place in `plugins::commands()`.
    Plugin(usize),
    /// Opens one of the folders along the path (0 = the top one).
    OpenAncestor(usize),
    /// Takes the Open/Save window that was in front to this folder (or to
    /// this file's folder, with its name filled in).
    ToDialog,
    /// Puts the text inside the file (OCR for pictures) on the clipboard.
    CopyText,
    /// The few sentences that say the most, picked from the file's text.
    Summary,
    /// Adds to (or takes out of) the temporary basket.
    Basket,
    /// Opens another file (from "Usati insieme").
    OpenOther(String),
}

/// One line of the Ctrl+K action panel.
#[derive(Clone, Copy)]
enum PaletteCmd {
    /// Same as pressing these keys.
    Keys(Modifiers, Key),
    /// An action on the selected (or marked) results.
    Row(fn() -> RowAction),
    BasketShow,
    BasketClear,
    /// Bell on/off for the search in the box.
    WatchToggle,
    /// The day's timeline.
    Timeline,
}

/// Entries of the Ctrl+K panel: label, keys shown, command, needs a result.
fn palette_entries(marked: usize, basket: usize, query: &str) -> Vec<(String, &'static str, PaletteCmd, bool)> {
    use PaletteCmd::*;
    const C: Modifiers = Modifiers::COMMAND;
    let mut v: Vec<(String, &'static str, PaletteCmd, bool)> = vec![
        (tr("Apri").into(), "Invio", Row(|| RowAction::Open), true),
        (tr("Mostra nella cartella").into(), "Ctrl+Invio", Row(|| RowAction::Reveal), true),
        (tr("Apri con…").into(), "Shift+Invio", Row(|| RowAction::OpenWith), true),
        (tr("Anteprima").into(), "Spazio", Keys(C, Key::Y), true),
        (tr("Copia percorso").into(), "Ctrl+C", Row(|| RowAction::Copy), true),
        (tr("Copia file").into(), "Ctrl+Shift+C", Row(|| RowAction::CopyFile), true),
        (tr("Taglia file").into(), "Ctrl+Shift+X", Row(|| RowAction::CutFile), true),
        (tr("Copia in…").into(), "Ctrl+Shift+K", Row(|| RowAction::CopyTo), true),
        (tr("Sposta in…").into(), "Ctrl+Shift+M", Row(|| RowAction::MoveTo), true),
        (tr("Copia il testo del file").into(), "Ctrl+Shift+E", Row(|| RowAction::CopyText), true),
        (tr("Riassunto del file").into(), "Ctrl+Shift+U", Row(|| RowAction::Summary), true),
        (tr("Aggiungi alla raccolta temporanea").into(), "Ctrl+B", Row(|| RowAction::Basket), true),
        (tr("Comprimi in ZIP").into(), "Ctrl+Shift+Z", Row(|| RowAction::Zip), true),
        (tr("Rinomina").into(), "F2", Row(|| RowAction::Rename), true),
        (tr("Rinomina in blocco…").into(), "Ctrl+Shift+R", Row(|| RowAction::BulkRename), true),
        (tr("Sposta nel cestino").into(), "Shift+Canc", Row(|| RowAction::Recycle), true),
        (tr("Elimina in modo sicuro…").into(), "Ctrl+Shift+Canc", Row(|| RowAction::Shred), true),
        (tr("Aggiungi ai preferiti").into(), "Ctrl+D", Row(|| RowAction::Favorite), true),
        (tr("Etichette…").into(), "Ctrl+T", Row(|| RowAction::Tags), true),
        (tr("Aggiungi a raccolta…").into(), "Ctrl+Shift+A", Row(|| RowAction::Collection), true),
        (tr("Trova simili").into(), "Ctrl+Shift+S", Row(|| RowAction::Similar), true),
        (tr("Apri nel terminale").into(), "Ctrl+Shift+T", Row(|| RowAction::Terminal), true),
        (tr("Proprietà").into(), "Alt+Invio", Row(|| RowAction::Properties), true),
    ];
    if cfg!(windows) {
        v.push((tr("Condividi…").into(), "", Row(|| RowAction::Share), true));
    }
    if marked == 2 {
        v.insert(4, (tr("Confronta i due file").into(), "", Row(|| RowAction::Compare), true));
    }
    if basket > 0 {
        v.push((format!("{} ({basket})", tr("Mostra la raccolta temporanea")), "", BasketShow, false));
        v.push((tr("Svuota la raccolta temporanea").into(), "", BasketClear, false));
    }
    if !query.trim().is_empty() {
        let on = crate::watched::is_watched(query);
        v.push((tr(if on { "Non avvisarmi più per questa ricerca" } else { "Avvisami dei nuovi file per questa ricerca" }).into(), "", WatchToggle, false));
    }
    v.push((tr("Cronologia del giorno").into(), "Ctrl+H", Timeline, false));
    v.extend([
        (tr("Salva la ricerca").into(), "Ctrl+S", Keys(C, Key::S), false),
        (tr("Griglia di miniature / elenco").into(), "Ctrl+G", Keys(C, Key::G), false),
        (tr("Annulla l'ultima operazione").into(), "Ctrl+Z", Keys(C, Key::Z), false),
        (tr("Sblocca / blocca le cartelle private").into(), "Ctrl+L", Keys(C, Key::L), false),
        (tr("Impostazioni").into(), "Ctrl+,", Keys(C, Key::Comma), false),
        (tr("Guida e scorciatoie").into(), "F1", Keys(Modifiers::NONE, Key::F1), false),
    ]);
    v
}

/// Lines of `entries` whose label has every word of `filter` (any order).
fn palette_filter(labels: &[String], filter: &str) -> Vec<usize> {
    let words: Vec<String> = filter.split_whitespace().map(|w| w.to_lowercase()).collect();
    labels.iter().enumerate().filter(|(_, l)| {
        let l = l.to_lowercase();
        words.iter().all(|w| l.contains(w.as_str()))
    }).map(|(k, _)| k).collect()
}

/// The text in a file: what the content index reads (OCR for pictures
/// when Windows has it), otherwise the bytes when they are text.
fn file_text(p: &str) -> Option<String> {
    let path = std::path::Path::new(p);
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let ocr = crate::ocr::available();
    if crate::extract::supported(&ext, ocr) {
        return crate::extract::extract(path, ocr).filter(|t| !t.trim().is_empty());
    }
    let bytes = std::fs::read(p).ok()?;
    let head = &bytes[..bytes.len().min(8192)];
    if head.contains(&0) {
        return None;
    }
    let t = String::from_utf8_lossy(&bytes[..bytes.len().min(16 << 20)]).into_owned();
    (!t.trim().is_empty()).then_some(t)
}

/// "Copia percorso come": label and how to write the path.
/// A file name and its summary lines (None while being read).
type FileSummary = (String, Option<Vec<String>>);

/// Lines of one side of the file comparison, and whether each changed.
type DiffSide<'a> = Vec<(&'a str, bool)>;

/// Builds a row action (menus list them by label).
type RowMaker = fn() -> RowAction;

/// How a path is written out.
type PathFormat = fn(&str) -> String;

const PATH_FORMATS: &[(&str, PathFormat)] = &[
    ("Percorso completo", |p| p.to_string()),
    ("Tra virgolette", |p| format!("\"{p}\"")),
    ("Solo il nome", |p| file_name(p)),
    ("Nome senza estensione", |p| std::path::Path::new(p).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
    ("Cartella", |p| std::path::Path::new(p).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default()),
    ("Barre /", |p| p.replace('\\', "/")),
    ("Indirizzo file:///", |p| format!("file:///{}", url_escape(&p.replace('\\', "/")))),
    ("Percorso WSL (/mnt/c/…)", wsl_path),
    ("Link Markdown", |p| format!("[{}](<{}>)", file_name(p), p.replace('\\', "/"))),
];

fn file_name(p: &str) -> String {
    std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string())
}

fn url_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b':' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn wsl_path(p: &str) -> String {
    let b = p.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        format!("/mnt/{}{}", (b[0] as char).to_ascii_lowercase(), p[2..].replace('\\', "/"))
    } else {
        p.replace('\\', "/")
    }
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
    applied_theme: Option<(bool, ThemeChoice, Color32, Color32, Color32, Option<u8>)>,
    /// Mica instead of Acrylic, and when that was last decided.
    /// Backdrop in use (0 clear glass, 1 Acrylic, 2 Mica) and when it was chosen.
    mica: (u8, Option<std::time::Instant>),
    /// Closing animation under way (hide when it ends).
    closing: Option<std::time::Instant>,
    /// Since when Ctrl alone is held (shows the shortcut hints).
    ctrl_since: Option<std::time::Instant>,
    // settings page drafts
    new_location: String,
    new_exclude: String,
    new_content_root: String,
    custom_hotkey: String,
    hotkey_error: bool,
    previewer: crate::preview::Previewer,
    /// Textures of the preview on screen: (path, pages).
    preview_tex: Option<(usize, Vec<egui::TextureHandle>)>,
    /// Preview pane open on the right (single click on a result).
    preview_open: bool,
    /// Preview zoom; 1.0 = fit to the pane width.
    zoom: f32,
    /// Window layout last applied: preview open or not.
    layout: Option<bool>,
    /// True after arrow-key navigation: Space then opens Quick Look
    /// instead of typing a space.
    list_mode: bool,
    /// Columns of the image grid on screen (0 = list): arrows move by row.
    grid_cols: usize,
    /// Suggestions are hidden for this exact query (Esc or accepted).
    sugg_off: Option<String>,
    /// The ▾ menu of recent searches: None closed, Some(false) the last 10, Some(true) up to 100.
    hist_open: Option<bool>,
    /// When the search text last changed: after a pause it goes into the history.
    typed_at: Option<f64>,
    /// The text preview already scrolled to the first searched word.
    pv_scrolled: Option<String>,
    /// Which match of the searched words the text preview shows.
    pv_hit: usize,
    /// Audio or video playing in the preview, and its current frame.
    player: Option<crate::player::Player>,
    player_tex: Option<egui::TextureHandle>,
    player_seen: u64,
    /// Table preview: shown table, sorted column and direction.
    table_view: (String, usize, Option<(usize, bool)>),
    /// Two files compared side by side.
    diff: Option<(String, String, Vec<crate::rich::DiffLine>)>,
    /// The app icon (same picture as the taskbar and the exe), for the title bar.
    app_icon: Option<egui::TextureHandle>,
    /// Browsing inside a selected folder, in the preview pane.
    browse: Option<Browse>,
    /// A file inside an archive being copied out, opened when ready.
    arch_open: Option<String>,
    /// For the fade-in of the window and of new results.
    shown_at: std::time::Instant,
    results_at: std::time::Instant,
    anim_off: bool,
    /// Windows contrast theme, accent colour, transparency off: read when shown.
    sys_look: (bool, Option<[u8; 3]>, bool),
    fade_seen: bool,
    pv_jump: bool,
    /// Ctrl+F inside the preview: the words looked for (None = bar closed).
    pv_find: Option<String>,
    pv_find_focus: bool,
    /// Copying from the preview: right-click hook and selected text.
    copy_hook: crate::copy::Handle,
    /// Ctrl+A in the preview: all its text is selected (the file's path).
    pv_all: Option<String>,
    /// The text the preview shows, for Ctrl+A / "Copia tutto il testo".
    pv_src: Option<(String, PvText)>,
    pv_body_now: Option<Rect>,
    /// The right-click menu over the preview: where, and the text selected then.
    pv_menu: Option<(Pos2, Option<String>)>,
    /// Preview over the whole screen (F11), and the window mode to go back to.
    pv_full: Option<WinMode>,
    /// Search tabs: each keeps its words, filters and selected row.
    tabs: Vec<SearchTab>,
    tab: usize,
    /// Results picked with Ctrl+click / Shift+click / Ctrl+A.
    marked: std::collections::BTreeSet<usize>,
    /// Label editor: the items and the text being typed.
    tag_edit: Option<(Vec<String>, String)>,
    /// Bulk rename window: files and the rules being edited.
    bulk: Option<(Vec<String>, crate::bulkrename::Rules)>,
    /// "Aggiungi a raccolta" window: files and the name being typed.
    coll_edit: Option<(Vec<String>, String)>,
    thumbs: crate::thumbs::Thumbs,
    /// PIN window for private folders: the digits typed and a wrong-PIN flag.
    pin_prompt: Option<(String, bool)>,
    /// Windows Hello answer from its thread: Some(None) = not available.
    hello: Arc<Mutex<Option<Option<bool>>>>,
    /// Secure delete waiting for confirmation.
    shred_confirm: Option<Vec<String>>,
    /// Suspicious activity warning on screen.
    alert: Option<crate::guard::Alert>,
    /// The error that stopped Scovo last time, offered for a report.
    crash: Option<String>,
    /// Settings drafts: new private folder, new PIN.
    new_private: String,
    new_pin: String,
    settings_query: String,
    /// Filters read from the query, shown as labels: (query, chips).
    chip_cache: (String, Vec<crate::query::Chip>),
    /// Start page lists, refreshed every few seconds: (when, recent files, top folders, downloaded today).
    /// Downloads clean-up: None = closed; the list arrives from a thread.
    cleanup: Option<Arc<Mutex<Option<Vec<crate::cleanup::Item>>>>>,
    /// Rule whose preview is shown in settings, and its moves.
    rule_preview: Option<(usize, Vec<(String, String)>)>,
    /// Message from a background job (ZIP), shown as a toast.
    bg_toast: Arc<Mutex<Option<String>>>,
    /// What a plugin command answered: (title, text, still running).
    plugin_out: Arc<Mutex<Option<(String, String, bool)>>>,
    /// Cloud folders found on this PC (looked up when settings open).
    cloud: Option<Vec<crate::cloud::Folder>>,
    /// While a side is dragged: (pointer x on the screen, width) at the start.
    width_drag: Option<(f32, f32)>,
    /// Width chosen on the settings slider, applied when it is let go.
    width_slider: Option<f32>,
    /// Can the executable be replaced (not a read-only folder)? Checked once.
    can_update: Option<bool>,
    /// The keyboard shortcuts page (F1 or "?").
    help_open: bool,
    /// Day shown in the timeline (Ctrl+H), and its cached list.
    timeline: Option<chrono::NaiveDate>,
    timeline_cache: Option<(chrono::NaiveDate, std::time::Instant, Vec<TimelineRow>)>,
    /// A shared list of folders (.scovo) waiting to be imported.
    pending_import: Option<std::path::PathBuf>,
    /// First run: the "I pick the folders" list is open.
    welcome_custom: bool,
    /// Ctrl+K panel: filter text and selected line.
    palette: Option<(String, usize)>,
    /// Chosen in the panel, run on the next keyboard pass.
    palette_pick: Option<PaletteCmd>,
    /// Files put aside to copy, move or zip together later.
    basket: Vec<String>,
    basket_list: bool,
    /// When set, the next action works on these paths instead of the selection.
    act_on: Option<Vec<String>>,
    /// Text read in the background, to put on the clipboard.
    copy_out: Arc<Mutex<Option<String>>>,
    /// File name and its summary (None while it is being read).
    summary: Arc<Mutex<Option<FileSummary>>>,
    /// Settings page shown: 0 general, 1 index, 2 contents, 3 results, 4 about.
    settings_tab: u8,
    /// First-run steps: which one, and the start-with-Windows answer.
    welcome_step: u8,
    welcome_autostart: Option<bool>,
    content_commits: usize,
    semantic_generation: usize,
    vision_generation: usize,
    /// Newer release found on GitHub, and install progress text.
    update: Arc<Mutex<Option<crate::update::Update>>>,
    update_state: Arc<Mutex<Option<String>>>,
    /// Result of the "Cerca aggiornamenti" button.
    update_check: Arc<Mutex<UpdateCheck>>,
    /// Hotkeys and the tray icon; None without a real window (interface tests).
    #[cfg(windows)]
    os: Option<crate::os_ui::OsUi>,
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
            just_shown: AtomicBool::new(true),
            shown_at: AtomicU64::new(now_ms()),
            width: AtomicU64::new((clamp_width(cfg.window_width) as f64).to_bits()),
            dialog: Mutex::new(None),
            mode: AtomicU8::new(WinMode::Phone as u8),
        });

        let ctx = cc.egui_ctx.clone();
        engine.rebuild(move |_| ctx.request_repaint());

        // No real window: interface tests (egui_kittest). Nothing system-wide
        // is installed then (keyboard hook, hotkey, tray icon).
        let headless = cfg!(windows) && hwnd == 0;
        if !headless {
            let s = shared.clone();
            platform::on_double_ctrl(move || s.toggle());
            platform::set_double_tap(&cfg.hotkey);
        }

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
        let mut app = App {
            #[cfg(windows)]
            os: (!headless).then(|| crate::os_ui::OsUi::new(shared.clone(), engine.clone(), &cfg.hotkey)),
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
            mica: (0, None),
            closing: None,
            ctrl_since: None,
            new_location: String::new(),
            new_exclude: String::new(),
            new_content_root: String::new(),
            custom_hotkey,
            hotkey_error: false,
            previewer: { crate::icons::init(cc.egui_ctx.clone()); crate::preview::Previewer::new(cc.egui_ctx.clone()) },
            preview_tex: None,
            preview_open: cfg!(debug_assertions) && std::env::var("SCOVO_PREVIEW").is_ok(),
            zoom: 1.0,
            layout: None,
            list_mode: false,
            grid_cols: 0,
            sugg_off: None,
            hist_open: None,
            typed_at: None,
            pv_scrolled: None,
            pv_hit: 0,
            player: None,
            player_tex: None,
            player_seen: 0,
            table_view: (String::new(), 0, None),
            // Development screenshots only: SCOVO_DIFF=fileA|fileB.
            browse: None,
            arch_open: None,
            app_icon: None,
            diff: std::env::var("SCOVO_DIFF").ok().filter(|_| cfg!(debug_assertions)).and_then(|v| {
                let (a, b) = v.split_once('|')?;
                let (ta, tb) = (std::fs::read_to_string(a).ok()?, std::fs::read_to_string(b).ok()?);
                let name = |p: &str| std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                Some((name(a), name(b), crate::rich::diff(&ta, &tb)))
            }),
            shown_at: std::time::Instant::now(),
            results_at: std::time::Instant::now(),
            anim_off: platform::animations_off(),
            sys_look: (platform::high_contrast(), platform::accent_color(), platform::transparency_off()),
            fade_seen: false,
            pv_jump: false,
            pv_find: None,
            pv_find_focus: false,
            copy_hook: crate::copy::install(&cc.egui_ctx),
            pv_all: None,
            pv_src: None,
            pv_body_now: None,
            pv_menu: None,
            pv_full: None,
            tabs: vec![SearchTab::default()],
            tab: 0,
            marked: Default::default(),
            tag_edit: None,
            // Development screenshots only: SCOVO_BULK=fileA|fileB|… with rules find>replace.
            bulk: std::env::var("SCOVO_BULK").ok().filter(|_| cfg!(debug_assertions)).map(|v| {
                let mut r = crate::bulkrename::Rules::new();
                r.find = "IMG_".into();
                r.replace = "Vacanze ".into();
                r.number = true;
                (v.split('|').map(String::from).collect(), r)
            }),
            bg_toast: Default::default(),
            plugin_out: Default::default(),
            cloud: None,
            width_drag: None,
            width_slider: None,
            can_update: None,
            help_open: cfg!(debug_assertions) && std::env::var("SCOVO_HELP").is_ok(),
            palette: (cfg!(debug_assertions) && std::env::var("SCOVO_PALETTE").is_ok()).then(Default::default),
            palette_pick: None,
            pending_import: crate::folders::take_request(),
            welcome_custom: cfg!(debug_assertions) && std::env::var("SCOVO_WELCOME_CUSTOM").is_ok(),
            timeline: if cfg!(debug_assertions) && std::env::var("SCOVO_TIMELINE").is_ok() { Some(chrono::Local::now().date_naive()) } else { None },
            timeline_cache: None,
            basket: if cfg!(debug_assertions) { std::env::var("SCOVO_BASKET").map(|v| v.split('|').map(String::from).collect()).unwrap_or_default() } else { Vec::new() },
            basket_list: false,
            act_on: None,
            copy_out: Default::default(),
            summary: Arc::new(Mutex::new(if cfg!(debug_assertions) {
                std::env::var("SCOVO_SUMMARY").ok().map(|p| (file_name(&p), Some(file_text(&p).map(|t| crate::summary::summarize(&t, 5)).unwrap_or_default())))
            } else {
                None
            })),
            settings_tab: if cfg!(debug_assertions) { std::env::var("SCOVO_TAB").ok().and_then(|t| t.parse().ok()).unwrap_or(SETTINGS_HOME) } else { SETTINGS_HOME },
            welcome_step: if cfg!(debug_assertions) { std::env::var("SCOVO_WELCOME_STEP").ok().and_then(|v| v.parse().ok()).unwrap_or(0) } else { 0 },
            welcome_autostart: None,
            content_commits: 0,
            semantic_generation: 0,
            vision_generation: 0,
            update: Arc::new(Mutex::new(None)),
            update_state: Arc::new(Mutex::new(None)),
            update_check: Arc::new(Mutex::new(UpdateCheck::Idle)),
            coll_edit: None,
            thumbs: crate::thumbs::Thumbs::new(cc.egui_ctx.clone()),
            pin_prompt: None,
            hello: Default::default(),
            shred_confirm: None,
            alert: None,
            crash: crate::log::take_crash(),
            new_private: String::new(),
            new_pin: String::new(),
            settings_query: String::new(),
            chip_cache: (String::new(), Vec::new()),
            cleanup: None,
            rule_preview: None,
        };
        app.check_updates_later();
        crate::docpdf::set_enabled(app.engine.config().office_pages);
        if app.engine.config().explorer_menu {
            // The exe may have moved (USB stick): point the menu at this copy.
            std::thread::spawn(|| crate::explorer::set_menu(true));
        }
        let args: Vec<String> = std::env::args().collect();
        if args.iter().any(|a| a == "--updated") {
            *app.bg_toast.lock() = Some(format!("{} {}", tr("Scovo aggiornato alla versione"), env!("CARGO_PKG_VERSION")));
        } else if args.iter().any(|a| a == "--rolled-back") {
            *app.bg_toast.lock() = Some(format!("{} {}", tr("Tornato alla versione"), env!("CARGO_PKG_VERSION")));
        }
        if cfg!(debug_assertions) && std::env::var("SCOVO_CLEANUP").is_ok() {
            app.open_cleanup();
        }
        app.run_rules_in_background();
        app.trim_when_hidden();
        app
    }

    /// Looks for a new release once a day, in the background.
    fn check_updates_later(&self) {
        let cfg = self.engine.config();
        let now = chrono::Local::now().timestamp_millis();
        if !cfg.check_updates || now - cfg.last_update_check < 86_400_000 {
            return;
        }
        let (slot, engine, ctx, shared) = (self.update.clone(), self.engine.clone(), self.shared.ctx.clone(), self.shared.clone());
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(15));
            let found = crate::update::check();
            let _ = engine.update_config(|c| c.last_update_check = now);
            let Some(u) = found else { return };
            if !(engine.config().auto_update && crate::update::can_write_here()) {
                *slot.lock() = Some(u);
                ctx.request_repaint();
                return;
            }
            // Automatic: wait until Scovo has been out of the way for 2 minutes.
            loop {
                std::thread::sleep(std::time::Duration::from_secs(30));
                let idle = !platform::is_foreground(shared.hwnd) && now_ms().saturating_sub(shared.shown_at.load(Ordering::Relaxed)) > 120_000;
                if idle {
                    break;
                }
            }
            match crate::update::install(&u) {
                Ok(()) => std::process::exit(0),
                Err(e) => {
                    crate::log::error(&format!("automatic update failed: {e:?}"));
                    *slot.lock() = Some(u); // offer it by hand instead
                    ctx.request_repaint();
                }
            }
        });
    }

    /// "Cerca aggiornamenti": asks GitHub now, whatever the daily timer says.
    /// Nothing is installed until "Aggiorna ora" is pressed.
    fn check_updates_now(&self) {
        let (check, slot, ctx) = (self.update_check.clone(), self.update.clone(), self.shared.ctx.clone());
        *check.lock() = UpdateCheck::Checking;
        std::thread::spawn(move || {
            let r = crate::update::check_now();
            *check.lock() = match r {
                Ok(Some(u)) => {
                    *slot.lock() = Some(u);
                    UpdateCheck::Idle
                }
                Ok(None) => UpdateCheck::Latest,
                Err(()) => UpdateCheck::Failed,
            };
            ctx.request_repaint();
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

    fn palette(&self, ctx: &egui::Context) -> theme::Palette {
        let cfg = self.engine.config();
        let accent = match cfg.accent.as_str() {
            "sistema" | "" => self.sys_look.1,
            name => theme::ACCENTS.iter().find(|(n, _)| *n == name).map(|(_, c)| *c),
        };
        let contrast = match cfg.contrast {
            crate::config::Contrast::On => true,
            crate::config::Contrast::Off => false,
            crate::config::Contrast::Auto => self.sys_look.0,
        };
        theme::palette(theme::Look {
            dark: self.is_dark(ctx),
            solid: cfg.reduce_transparency || self.sys_look.2,
            accent,
            glass: cfg.glass.min(100),
            contrast,
        })
    }

    fn is_dark(&self, ctx: &egui::Context) -> bool {
        match self.engine.config().theme {
            ThemeChoice::Dark => true,
            ThemeChoice::Light => false,
            ThemeChoice::Auto => ctx.system_theme().map(|t| t == egui::Theme::Dark).unwrap_or(true),
        }
    }

    fn start_search(&mut self) {
        self.marked.clear();
        self.seq += 1;
        let seq = self.seq;
        // Empty box and no filter: the files opened lately, newest first.
        let text = if self.query.trim().is_empty() && self.cats.is_empty() { "recenti:".to_string() } else { self.query.clone() };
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

    /// The marked results, or the selected one.
    fn targets(&self) -> Vec<String> {
        let Some(r) = &self.results else { return Vec::new() };
        if self.marked.is_empty() {
            return r.items.get(self.sel).map(|i| vec![i.path.clone()]).unwrap_or_default();
        }
        self.marked.iter().filter_map(|&i| r.items.get(i)).map(|i| i.path.clone()).collect()
    }

    fn act(&mut self, ctx: &egui::Context, a: RowAction) {
        let over = self.act_on.take();
        let (path, name, it_dir, it_is_dir) = match &over {
            Some(t) => {
                let Some(p) = t.first() else { return };
                let dir = std::path::Path::new(p).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
                (p.clone(), file_name(p), dir, std::path::Path::new(p).is_dir())
            }
            None => {
                let Some(it) = self.selected() else { return };
                (it.path.clone(), it.name.clone(), it.dir.clone(), it.is_dir)
            }
        };
        let targets = over.unwrap_or_else(|| self.targets());
        let many = targets.len() > 1;
        let what = if many { format!("{} {}", targets.len(), tr("elementi")) } else { name.clone() };
        match a {
            RowAction::Select => {}
            RowAction::Compare => {
                if let [a, b] = targets.as_slice() {
                    let read = |p: &str| -> String {
                        let path = std::path::Path::new(p);
                        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                        if crate::extract::supported(&ext, false) {
                            if let Some(t) = crate::extract::extract(path, false) {
                                return t;
                            }
                        }
                        let bytes = std::fs::read(p).unwrap_or_default();
                        String::from_utf8_lossy(&bytes[..bytes.len().min(4 << 20)]).into_owned()
                    };
                    let lines = crate::rich::diff(&read(a), &read(b));
                    let name = |p: &str| std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.diff = Some((name(a), name(b), lines));
                    self.preview_open = true;
                }
            }
            RowAction::Drag => {
                platform::drag_out(&targets);
                // Windows took the mouse-up during the drag: forget the press.
                ctx.input_mut(|i| i.pointer = Default::default());
            }
            RowAction::Open if !std::path::Path::new(&path).exists() && is_under(&self.engine.offline_roots(), &path) => {
                self.toast(ctx, tr("Il disco o la cartella di rete di questo file non è collegato").to_string());
            }
            RowAction::Open => {
                crate::recent::record(&path);
                crate::choices::record(&self.query, &path);
                crate::assist::remember(&self.query);
                self.close();
                platform::open(&path);
            }
            RowAction::Reveal => {
                self.close();
                platform::reveal(&path);
            }
            RowAction::ToDialog => {
                let dlg = self.shared.dialog.lock().take();
                if let Some((h, _)) = dlg {
                    let (folder, file) = if it_is_dir { (path.clone(), None) } else { (it_dir.clone(), Some(name.clone())) };
                    crate::recent::record(&path);
                    crate::choices::record(&self.query, &path);
                    self.close();
                    if !platform::send_to_dialog(h, &folder, file.as_deref()) {
                        self.toast(ctx, tr("La finestra Apri/Salva non c'è più").to_string());
                    }
                }
            }
            RowAction::OpenOther(p) => {
                crate::recent::record(&p);
                self.close();
                platform::open(&p);
            }
            RowAction::OpenAncestor(k) => {
                if let Some(a) = ancestors(&it_dir).get(k) {
                    self.close();
                    platform::open(a);
                }
            }
            RowAction::Copy => {
                ctx.copy_text(path.clone());
                self.toast(ctx, tr("Percorso copiato").to_string());
            }
            RowAction::Rename if many => self.bulk = Some((targets, crate::bulkrename::Rules::new())),
            RowAction::Rename => self.renaming = Some((self.sel, name)),
            RowAction::Shred => self.shred_confirm = Some(targets),
            RowAction::Plugin(k) => {
                if let Some((plugin, cmd)) = crate::plugins::commands().into_iter().nth(k) {
                    let out = self.plugin_out.clone();
                    let title = format!("{} · {}", cmd.label, file_name(&path));
                    *out.lock() = Some((title.clone(), String::new(), true));
                    let c = ctx.clone();
                    std::thread::spawn(move || {
                        let text = crate::plugins::run(&plugin, &cmd.id, &path).unwrap_or_else(|e| format!("{}: {e}", tr("Errore")));
                        *out.lock() = Some((title, text, false));
                        c.request_repaint();
                    });
                }
            }
            RowAction::Similar => {
                let q = format!("simili:\"{path}\" ");
                self.set_query(ctx, &q);
            }
            RowAction::Collection => self.coll_edit = Some((targets, String::new())),
            RowAction::BulkRename => self.bulk = Some((targets, crate::bulkrename::Rules::new())),
            RowAction::Terminal => {
                let dir = if std::path::Path::new(&path).is_dir() { path.clone() } else { std::path::Path::new(&path).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default() };
                self.close();
                if !platform::open_terminal(&dir) {
                    self.toast(ctx, tr("Impossibile aprire il terminale").to_string());
                }
            }
            RowAction::CopyPathAs(k) => {
                let (label, f) = PATH_FORMATS[k.min(PATH_FORMATS.len() - 1)];
                let text: Vec<String> = targets.iter().map(|t| f(t)).collect();
                ctx.copy_text(text.join("\r\n"));
                self.toast(ctx, format!("{}: {}", tr("Copiato"), tr(label)));
            }
            RowAction::Share => {
                self.shared.hold_focus();
                if !platform::share(self.shared.hwnd, targets.clone()) {
                    self.toast(ctx, tr("Condivisione non disponibile").to_string());
                }
            }
            RowAction::Recycle => {
                let gone: Vec<String> = targets.iter().filter(|p| platform::recycle(p)).cloned().collect();
                if !gone.is_empty() {
                    crate::undo::push(format!("{}: {what}", tr("Spostato nel cestino")), crate::undo::Op::Recycled(gone.clone()));
                }
                if let Some(r) = &mut self.results {
                    let before = r.items.len();
                    r.items.retain(|i| !gone.contains(&i.path));
                    r.total = r.total.saturating_sub(before - r.items.len());
                    self.sel = self.sel.min(r.items.len().saturating_sub(1));
                }
                self.marked.clear();
                if gone.len() == targets.len() {
                    self.toast(ctx, format!("{}: {what} · {}", tr("Spostato nel cestino"), tr("Ctrl+Z per annullare")));
                } else {
                    self.toast(ctx, format!("{}: {}", tr("Impossibile spostare nel cestino"), targets.len() - gone.len()));
                }
            }
            RowAction::OpenWith => {
                crate::recent::record(&path);
                self.shared.hold_focus();
                platform::open_with(&path);
            }
            RowAction::Properties => {
                self.shared.hold_focus();
                platform::properties(&path);
            }
            RowAction::CopyFile | RowAction::CutFile => {
                let cut = matches!(a, RowAction::CutFile);
                let msg = match (platform::clipboard_file(&targets, cut), cut) {
                    (true, false) => tr("File copiato: incollalo dove vuoi"),
                    (true, true) => tr("File tagliato: incollalo nella cartella di destinazione"),
                    (false, _) => tr("Impossibile usare gli appunti"),
                };
                let msg = if many { format!("{what} · {msg}") } else { msg.to_string() };
                self.toast(ctx, msg);
            }
            RowAction::CopyTo | RowAction::MoveTo => {
                let mv = matches!(a, RowAction::MoveTo);
                self.shared.hold_focus();
                let title = if mv { tr("Sposta in…") } else { tr("Copia in…") };
                let picked = platform::pick_folder(title, std::path::Path::new(&path).parent());
                self.shared.hold_focus();
                if let Some(dir) = picked {
                    if platform::transfer(&targets, &dir, mv) {
                        let verb = if mv { tr("Spostato in") } else { tr("Copiato in") };
                        self.toast(ctx, format!("{what} · {verb} {dir} · {}", tr("Ctrl+Z per annullare")));
                        let sep = if dir.ends_with(['\\', '/']) { "" } else { std::path::MAIN_SEPARATOR_STR };
                        let dest = |p: &String| format!("{dir}{sep}{}", file_name(p));
                        let op = if mv {
                            crate::undo::Op::Moved(targets.iter().map(|p| (p.clone(), dest(p))).collect())
                        } else {
                            crate::undo::Op::Created(targets.iter().map(dest).collect())
                        };
                        crate::undo::push(format!("{verb} {dir}: {what}"), op);
                        if mv {
                            for b in self.basket.iter_mut().filter(|b| targets.contains(b)) {
                                *b = dest(b);
                            }
                            let sep = if dir.ends_with(['\\', '/']) { "" } else { std::path::MAIN_SEPARATOR_STR };
                            if let Some(r) = &mut self.results {
                                for it in r.items.iter_mut().filter(|i| targets.contains(&i.path)) {
                                    let to = format!("{dir}{sep}{}", it.name);
                                    crate::tags::moved(&it.path, &to);
                                    it.dir = dir.clone();
                                    it.path = to;
                                }
                            }
                        }
                    } else {
                        self.toast(ctx, format!("{}: {what}", tr("Operazione non riuscita")));
                    }
                }
            }
            RowAction::Zip => {
                self.toast(ctx, format!("{} {what}…", tr("Compressione di")));
                let shared_ctx = ctx.clone();
                let toast = self.bg_toast.clone();
                std::thread::spawn(move || {
                    let msg = match platform::zip(&targets) {
                        Ok(dest) => {
                            crate::undo::push(format!("{} {dest}", tr("Creato")), crate::undo::Op::Created(vec![dest.clone()]));
                            format!("{} {dest} · {}", tr("Creato"), tr("Ctrl+Z per annullare"))
                        }
                        Err(e) => format!("{}: {e}", tr("Impossibile creare lo ZIP")),
                    };
                    *toast.lock() = Some(msg);
                    shared_ctx.request_repaint();
                });
            }
            RowAction::Favorite => {
                let on = crate::tags::toggle(&targets, crate::tags::FAVORITE);
                self.toast(ctx, format!("{what}: {}", tr(if on { "aggiunto ai preferiti" } else { "tolto dai preferiti" })));
            }
            RowAction::Tags => self.tag_edit = Some((targets, String::new())),
            RowAction::Basket => {
                if targets.iter().all(|t| self.basket.contains(t)) {
                    self.basket.retain(|b| !targets.contains(b));
                    self.toast(ctx, format!("{what}: {}", tr("tolto dalla raccolta temporanea")));
                } else {
                    for t in targets {
                        if !self.basket.contains(&t) {
                            self.basket.push(t);
                        }
                    }
                    self.toast(ctx, format!("{what} · {} ({})", tr("nella raccolta temporanea"), self.basket.len()));
                }
            }
            RowAction::CopyText => {
                if it_is_dir {
                    return self.toast(ctx, tr("Le cartelle non hanno testo da copiare").to_string());
                }
                self.copy_file_text(ctx, &path);
            }
            RowAction::Summary => {
                if it_is_dir {
                    return self.toast(ctx, tr("Scegli un file, non una cartella").to_string());
                }
                *self.summary.lock() = Some((name.clone(), None));
                let (out, c) = (self.summary.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let lines = file_text(&path).map(|t| crate::summary::summarize(&t, 5)).unwrap_or_default();
                    if let Some(s) = out.lock().as_mut().filter(|s| s.0 == name) {
                        s.1 = Some(lines);
                    }
                    c.request_repaint();
                });
            }
        }
    }

    /// After two minutes hidden: drop previews and thumbnails and give the
    /// memory back to Windows. The index stays, so search is still instant.
    fn trim_when_hidden(&self) {
        let (pv, th, hwnd) = (self.previewer.trimmer(), self.thumbs.trimmer(), self.shared.hwnd);
        std::thread::spawn(move || {
            let mut hidden_for = 0u32;
            let mut trimmed = false;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(60));
                if platform::is_foreground(hwnd) {
                    hidden_for = 0;
                    trimmed = false;
                    continue;
                }
                hidden_for += 1;
                if hidden_for >= 2 && !trimmed {
                    pv();
                    th();
                    platform::trim_memory();
                    trimmed = true;
                }
            }
        });
    }

    /// Automatic rules: every minute, in the background.
    fn run_rules_in_background(&self) {
        let (engine, toast, ctx) = (self.engine.clone(), self.bg_toast.clone(), self.shared.ctx.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
            let rules = engine.config().rules;
            if rules.iter().any(|r| r.enabled && r.auto) {
                if let Some(msg) = crate::rules::run_all(&rules, true) {
                    *toast.lock() = Some(format!("{msg} · {}", tr("Ctrl+Z per annullare")));
                    ctx.request_repaint();
                }
            }
        });
    }

    fn open_cleanup(&mut self) {
        let slot: Arc<Mutex<Option<Vec<crate::cleanup::Item>>>> = Default::default();
        let (s2, ctx) = (slot.clone(), self.shared.ctx.clone());
        std::thread::spawn(move || {
            let items = crate::cleanup::downloads_dir().map(|d| crate::cleanup::scan(&d)).unwrap_or_default();
            *s2.lock() = Some(items);
            ctx.request_repaint();
        });
        self.cleanup = Some(slot);
    }

    fn cleanup_window(&mut self, ctx: &egui::Context, p: &Palette) {
        use crate::cleanup::Reason;
        let Some(slot) = self.cleanup.clone() else { return };
        let mut keep = true;
        let mut go = false;
        let mut guard = slot.lock();
        egui::Window::new(tr("Pulizia dei Download"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 70.0))
            .min_width(370.0)
            .max_width(370.0)
            .show(ctx, |ui| {
                let Some(items) = guard.as_mut() else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(tr("Controllo la cartella Download…")).color(p.text2));
                    });
                    if ui.button(tr("Annulla")).clicked() {
                        keep = false;
                    }
                    return;
                };
                if items.is_empty() {
                    ui.label(RichText::new(tr("La cartella Download è già in ordine.")).color(p.text2));
                    if ui.button(tr("Chiudi")).clicked() {
                        keep = false;
                    }
                    return;
                }
                egui::ScrollArea::vertical().max_height(560.0).auto_shrink([false, true]).show(ui, |ui| {
                    for reason in Reason::ALL {
                        let idx: Vec<usize> = (0..items.len()).filter(|&i| items[i].reason == reason).collect();
                        if idx.is_empty() {
                            continue;
                        }
                        let size: u64 = idx.iter().map(|&i| items[i].size).sum();
                        let mut all = idx.iter().all(|&i| items[i].ticked);
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui.checkbox(&mut all, RichText::new(tr(reason.title())).strong()).changed() {
                                for &i in &idx {
                                    items[i].ticked = all;
                                }
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(RichText::new(format!("{} · {}", idx.len(), human_size(size))).color(p.text3));
                            });
                        });
                        ui.label(RichText::new(tr(reason.hint())).size(12.5).color(p.text2));
                        egui::CollapsingHeader::new(RichText::new(tr("Mostra i file")).size(12.5)).id_salt(reason.title()).show(ui, |ui| {
                            for &i in &idx {
                                let it = &mut items[i];
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut it.ticked, "");
                                    let name = file_name(&it.path);
                                    ui.add(egui::Label::new(RichText::new(name).size(13.0)).truncate()).on_hover_text(&it.path);
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(RichText::new(human_size(it.size)).size(12.5).color(p.text3));
                                    });
                                });
                            }
                        });
                    }
                });
                ui.separator();
                let (n, size) = items.iter().filter(|i| i.ticked).fold((0, 0u64), |(n, s), i| (n + 1, s + i.size));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{n} file · {}", human_size(size))).color(p.text2));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(n > 0, egui::Button::new(tr("Sposta nel cestino"))).clicked() {
                            go = true;
                        }
                        if ui.button(tr("Annulla")).clicked() {
                            keep = false;
                        }
                    });
                });
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    keep = false;
                }
            });
        let chosen: Vec<String> = if go { guard.as_ref().map(|v| v.iter().filter(|i| i.ticked).map(|i| i.path.clone()).collect()).unwrap_or_default() } else { Vec::new() };
        drop(guard);
        if go {
            let gone: Vec<String> = chosen.iter().filter(|p| platform::recycle(p)).cloned().collect();
            if !gone.is_empty() {
                crate::undo::push(format!("{}: {} file", tr("Pulizia dei Download"), gone.len()), crate::undo::Op::Recycled(gone.clone()));
            }
            self.toast(ctx, format!("{}: {} file · {}", tr("Spostato nel cestino"), gone.len(), tr("Ctrl+Z per annullare")));
            self.cleanup = None;
            self.start_search();
        } else if !keep {
            self.cleanup = None;
        }
    }

    fn collection_editor(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some((paths, mut buf)) = self.coll_edit.take() else { return };
        let colls = crate::collections::get();
        let mut keep = true;
        let mut msg = None;
        egui::Window::new(tr("Raccolte"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 120.0))
            .default_width(320.0)
            .show(ctx, |ui| {
                let n = paths.len();
                ui.label(RichText::new(if n == 1 { file_name(&paths[0]) } else { format!("{n} {}", tr("elementi")) }).color(p.text2));
                ui.label(RichText::new(tr("Le raccolte mettono insieme file sparsi senza spostarli.")).size(12.5).color(p.text3));
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for (name, count) in colls.names() {
                        let on = paths.iter().all(|x| colls.of(x).contains(&name));
                        if ui.selectable_label(on, format!("{name} ({count})")).clicked() {
                            let added = crate::collections::toggle(&name, &paths);
                            msg = Some(format!("{} {name}", tr(if added { "Aggiunto a" } else { "Tolto da" })));
                        }
                    }
                });
                ui.add_space(6.0);
                let r = ui.add(egui::TextEdit::singleline(&mut buf).hint_text(tr("Nuova raccolta, poi Invio")).desired_width(f32::INFINITY));
                r.request_focus();
                let enter = ui.input(|i| i.key_pressed(Key::Enter));
                if enter && !buf.trim().is_empty() {
                    crate::collections::toggle(&buf, &paths);
                    msg = Some(format!("{} {}", tr("Aggiunto a"), crate::tags::normalize(&buf)));
                    buf.clear();
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr("Apri con raccolta:nome")).size(12.5).color(p.text2));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(tr("Fatto")).clicked() {
                            keep = false;
                        }
                    });
                });
                if ui.input(|i| i.key_pressed(Key::Escape)) || (enter && buf.trim().is_empty() && msg.is_none()) {
                    keep = false;
                }
            });
        if let Some(m) = msg {
            self.toast(ctx, m);
        }
        if keep {
            self.coll_edit = Some((paths, buf));
        }
    }

    /// Settings › Organizza: automatic rules, Downloads clean-up, collections.
    fn organize_ui(&mut self, ui: &mut egui::Ui, cfg: &mut Config, p: &Palette) {
        section(ui, tr("Regole automatiche"), p);
        note(ui, tr("Spostano o copiano i file che corrispondono, guardando solo dentro la cartella indicata. Nella destinazione puoi usare {anno}, {mese} e {ext}. Ogni esecuzione si annulla con Ctrl+Z."), p);
        let mut remove = None;
        let mut run = None;
        let mut preview = None;
        for (k, r) in cfg.rules.iter_mut().enumerate() {
            card(ui, p, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.checkbox(&mut r.enabled, "");
                    ui.add(egui::TextEdit::singleline(&mut r.name).hint_text(tr("Nome della regola")).desired_width(ui.available_width() - 30.0));
                    if ui.button("×").on_hover_text(tr("Elimina la regola")).clicked() {
                        remove = Some(k);
                    }
                });
                let row = |ui: &mut egui::Ui, label: &'static str, v: &mut String, hint: &'static str| {
                    ui.label(RichText::new(tr(label)).size(12.5).color(p.text2));
                    ui.add(egui::TextEdit::singleline(v).hint_text(tr(hint)).desired_width(f32::INFINITY));
                };
                row(ui, "Nella cartella", &mut r.folder, "es. C:\\Users\\Io\\Downloads");
                row(ui, "Con le parole", &mut r.words, "es. fattura");
                row(ui, "Estensioni", &mut r.exts, "es. pdf, docx (vuoto = tutte)");
                row(ui, "Destinazione", &mut r.dest, "es. D:\\Documenti\\Fatture\\{anno}");
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(tr("Più vecchi di")).color(p.text2));
                    ui.add(egui::DragValue::new(&mut r.older_days).range(0..=3650).suffix(tr(" giorni")));
                });
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut r.copy, false, tr("Sposta"));
                    ui.selectable_value(&mut r.copy, true, tr("Copia"));
                    ui.checkbox(&mut r.auto, tr("Da sola, ogni minuto"));
                });
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(r.is_complete(), egui::Button::new(tr("Anteprima"))).clicked() {
                        preview = Some(k);
                    }
                    if ui.add_enabled(r.is_complete() && r.enabled, egui::Button::new(tr("Applica ora"))).clicked() {
                        run = Some(k);
                    }
                    if !r.is_complete() {
                        ui.label(RichText::new(tr("Servono cartella, destinazione e almeno un criterio")).size(12.0).color(p.text3));
                    }
                });
                if let Some((pk, moves)) = &self.rule_preview {
                    if *pk == k {
                        if moves.is_empty() {
                            ui.label(RichText::new(tr("Nessun file corrisponde adesso.")).size(12.5).color(p.text3));
                        }
                        for (from, to) in moves.iter().take(12) {
                            ui.add(egui::Label::new(RichText::new(format!("{}  ›  {}", file_name(from), to)).size(12.5).color(p.text2)).truncate());
                        }
                        if moves.len() > 12 {
                            ui.label(RichText::new(format!("+{}", moves.len() - 12)).size(12.5).color(p.text3));
                        }
                    }
                }
            });
        }
        if let Some(k) = remove {
            cfg.rules.remove(k);
            self.rule_preview = None;
        }
        if let Some(k) = preview {
            self.rule_preview = Some((k, crate::rules::preview(&cfg.rules[k])));
        }
        if let Some(k) = run {
            let msg = crate::rules::run_all(std::slice::from_ref(&cfg.rules[k]), false).map(|m| format!("{m} · {}", tr("Ctrl+Z per annullare"))).unwrap_or_else(|| tr("Nessun file da sistemare").to_string());
            let c = self.shared.ctx.clone();
            self.toast(&c, msg);
            self.rule_preview = None;
        }
        if ui.button(tr("+ Aggiungi regola")).clicked() {
            let mut r = crate::rules::Rule::new();
            r.name = format!("{} {}", tr("Regola"), cfg.rules.len() + 1);
            if let Some(d) = crate::cleanup::downloads_dir() {
                r.folder = d.to_string_lossy().into_owned();
            }
            cfg.rules.push(r);
        }

        let mut cleanup = false;
        group(ui, tr("Pulizia guidata"), p, |ui| {
            note(ui, tr("Trova nella cartella Download i download non finiti, i setup vecchi, gli archivi già estratti, le copie doppie e i file molto grandi o mai riaperti. Scegli tu cosa togliere; va nel cestino."), p);
            cleanup = ui.button(tr("Pulisci i Download…")).clicked();
        });
        if cleanup {
            self.open_cleanup();
        }

        let mut open = None;
        group(ui, tr("Raccolte"), p, |ui| {
            let colls = crate::collections::get().names();
            if colls.is_empty() {
                note(ui, tr("Nessuna raccolta. Tasto destro su un file › Aggiungi a raccolta (Ctrl+Shift+A)."), p);
            }
            for (name, count) in colls {
                ui.horizontal_wrapped(|ui| {
                    if ui.link(name.as_str()).clicked() {
                        open = Some(name.clone());
                    }
                    ui.label(RichText::new(format!("{count} {}", tr("elementi"))).color(p.text3));
                    if ui.small_button("×").on_hover_text(tr("Elimina la raccolta (i file restano dove sono)")).clicked() {
                        crate::collections::remove_collection(&name);
                    }
                });
            }
        });
        group(ui, tr("Cronologia"), p, |ui| {
            note(ui, tr("I file aperti da Scovo, dal più recente: cerca recenti:"), p);
            if ui.button(tr("Mostra i file aperti di recente")).clicked() {
                open = Some(String::new());
            }
        });
        if let Some(name) = open {
            let c = self.shared.ctx.clone();
            self.view = View::Search;
            let q = if name.is_empty() { "recenti: ".to_string() } else { format!("raccolta:{name} ") };
            self.set_query(&c, &q);
        }
    }

    /// Holding Ctrl alone for a moment shows what Ctrl does, like a cheat sheet.
    fn ctrl_hints(&mut self, ui: &mut egui::Ui, col: Rect, footer: Rect, p: &Palette) {
        let ctx = ui.ctx().clone();
        let (ctrl_only, other) = ctx.input(|i| (i.modifiers.command_only(), i.events.iter().any(|e| matches!(e, Event::Key { pressed: true, key, .. } if !matches!(key, Key::Escape)) || matches!(e, Event::PointerButton { .. }))));
        // Development screenshots only: SCOVO_CTRL shows the hints.
        let forced = cfg!(debug_assertions) && std::env::var("SCOVO_CTRL").is_ok();
        if (!ctrl_only || other) && !forced {
            self.ctrl_since = None;
            return;
        }
        let since = *self.ctrl_since.get_or_insert_with(std::time::Instant::now);
        let held = if forced { 2.0 } else { since.elapsed().as_secs_f32() };
        if held < 0.7 {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        const HINTS: &[(&str, &str)] = &[
            ("C", "Copia percorso"),
            ("Z", "Annulla"),
            ("D", "Preferito"),
            ("T", "Etichette"),
            ("S", "Salva ricerca"),
            ("1…9", "Filtri"),
            ("Invio", "Mostra nella cartella"),
            ("Y", "Anteprima"),
            ("G", "Griglia / elenco"),
            (",", "Impostazioni"),
            ("A", "Seleziona tutto"),
            ("Shift+…", "Altro: premi F1"),
        ];
        let a = ((held - 0.7) / 0.15).min(1.0);
        let w = col.width() - 40.0;
        let h = (HINTS.len() as f32 / 2.0).ceil() * 26.0 + 40.0;
        let card = Rect::from_min_size(pos2(col.left() + 20.0, footer.top() - h - 12.0), vec2(w, h));
        egui::Area::new(egui::Id::unique("ctrl-hints")).order(egui::Order::Tooltip).fixed_pos(card.min).interactable(false).show(&ctx, |ui| {
            ui.set_opacity(a);
            let painter = ui.painter();
            painter.rect_filled(card, CornerRadius::same(14), p.menu);
            painter.rect_stroke(card, CornerRadius::same(14), Stroke::new(1.0, p.edge), StrokeKind::Inside);
            painter.text(card.left_top() + vec2(16.0, 12.0), Align2::LEFT_TOP, tr("Ctrl +"), FontId::new(13.0, theme::bold()), p.text2);
            let colw = (w - 32.0) / 2.0;
            for (k, (key, what)) in HINTS.iter().enumerate() {
                let x = card.left() + 16.0 + (k % 2) as f32 * colw;
                let y = card.top() + 36.0 + (k / 2) as f32 * 26.0;
                let g = painter.layout_no_wrap(crate::i18n::keys(tr(key)), FontId::new(12.5, theme::bold()), p.text);
                let kr = Rect::from_min_size(pos2(x, y), vec2(g.size().x.max(14.0) + 10.0, 20.0));
                painter.rect_filled(kr, CornerRadius::same(5), p.chip_hover);
                painter.galley(kr.center() - g.size() / 2.0, g, p.text);
                painter.text(pos2(kr.right() + 8.0, kr.center().y), Align2::LEFT_CENTER, tr(what), FontId::proportional(13.0), p.text2);
            }
        });
        if a < 1.0 {
            ctx.request_repaint();
        }
    }

    /// Windows Hello first; if it is not set up, the PIN window.
    fn unlock_private(&mut self) {
        let (slot, hwnd, ctx) = (self.hello.clone(), self.shared.hwnd, self.shared.ctx.clone());
        self.shared.hold_focus();
        std::thread::spawn(move || {
            let r = platform::hello(hwnd, crate::i18n::tr("Sblocca le cartelle private di Scovo"));
            *slot.lock() = Some(r);
            ctx.request_repaint();
        });
    }

    fn privacy_windows(&mut self, ctx: &egui::Context, p: &Palette) {
        // Windows Hello answered.
        let answer = self.hello.lock().take();
        match answer {
            Some(Some(true)) => {
                crate::private::unlock();
                self.toast(ctx, tr("Cartelle private sbloccate per 5 minuti (Ctrl+L per bloccarle)").to_string());
                self.start_search();
            }
            Some(Some(false)) => self.toast(ctx, tr("Sblocco annullato").to_string()),
            Some(None) => {
                if self.engine.config().private_pin.is_empty() {
                    self.toast(ctx, tr("Imposta un PIN in Impostazioni › Indice › Cartelle private").to_string());
                } else {
                    self.pin_prompt = Some((String::new(), false));
                }
            }
            None => {}
        }
        // PIN window.
        if let Some((mut pin, wrong)) = self.pin_prompt.take() {
            let mut keep = true;
            let mut ok = false;
            let mut try_now = false;
            egui::Window::new(tr("Cartelle private"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 140.0))
                .default_width(280.0)
                .show(ctx, |ui| {
                    ui.label(RichText::new(tr("Scrivi il PIN per vedere i file privati")).color(p.text2));
                    let r = ui.add(egui::TextEdit::singleline(&mut pin).password(true).desired_width(f32::INFINITY));
                    r.request_focus();
                    if wrong {
                        ui.label(RichText::new(tr("PIN sbagliato")).color(p.busy));
                    }
                    ui.horizontal(|ui| {
                        if ui.button(tr("Sblocca")).clicked() {
                            try_now = true;
                        }
                        if ui.button(tr("Annulla")).clicked() {
                            keep = false;
                        }
                    });
                    if ui.input(|i| i.key_pressed(Key::Enter)) {
                        try_now = true;
                    }
                    if ui.input(|i| i.key_pressed(Key::Escape)) {
                        keep = false;
                    }
                });
            if try_now {
                ok = crate::private::check_pin(&pin, &self.engine.config().private_pin);
                if ok {
                    crate::private::unlock();
                    self.toast(ctx, tr("Cartelle private sbloccate per 5 minuti (Ctrl+L per bloccarle)").to_string());
                    self.start_search();
                } else {
                    // A short pause after each wrong PIN slows guessing down.
                    std::thread::sleep(std::time::Duration::from_millis(600));
                    self.pin_prompt = Some((String::new(), true));
                }
            } else if keep {
                self.pin_prompt = Some((pin, wrong));
            }
            let _ = ok;
        }
        // Secure delete confirmation.
        if let Some(paths) = self.shred_confirm.take() {
            let mut keep = true;
            let mut go = false;
            egui::Window::new(tr("Elimina in modo sicuro"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 120.0))
                .default_width(330.0)
                .show(ctx, |ui| {
                    let what = if paths.len() == 1 { file_name(&paths[0]) } else { format!("{} {}", paths.len(), tr("elementi")) };
                    ui.label(RichText::new(what).strong());
                    ui.label(RichText::new(tr("Il contenuto viene sovrascritto e poi cancellato: non andrà nel cestino e non si potrà recuperare, nemmeno con Ctrl+Z.")).color(p.text2));
                    ui.label(RichText::new(tr("Sugli SSD il disco può conservare copie interne dei dati: la cancellazione è sicura su dischi tradizionali e chiavette, il più possibile sugli SSD.")).size(12.5).color(p.text3));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button(tr("Annulla")).clicked() {
                            keep = false;
                        }
                        let b = egui::Button::new(RichText::new(tr("Elimina per sempre")).color(Color32::WHITE)).fill(Color32::from_rgb(215, 50, 45));
                        if ui.add(b).clicked() {
                            go = true;
                        }
                    });
                    if ui.input(|i| i.key_pressed(Key::Escape)) {
                        keep = false;
                    }
                });
            if go {
                let (toast, c) = (self.bg_toast.clone(), ctx.clone());
                let n = paths.len();
                if let Some(r) = &mut self.results {
                    r.items.retain(|i| !paths.contains(&i.path));
                }
                std::thread::spawn(move || {
                    let mut files = 0;
                    let mut failed = Vec::new();
                    for p in &paths {
                        match crate::shred::shred(std::path::Path::new(p)) {
                            Ok(k) => files += k,
                            Err(e) => failed.push(format!("{}: {e}", file_name(p))),
                        }
                    }
                    *toast.lock() = Some(if failed.is_empty() {
                        format!("{} {files} file", tr("Eliminati in modo sicuro:"))
                    } else {
                        format!("{} {}/{n} · {}", tr("Non riuscito per"), failed.len(), failed.join(", "))
                    });
                    c.request_repaint();
                });
                self.marked.clear();
                self.start_search();
            } else if keep {
                self.shred_confirm = Some(paths);
            }
        }
        // Answer of a plugin command.
        let shown = self.plugin_out.lock().clone();
        if let Some((title, text, running)) = shown {
            let mut open = true;
            egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 120.0))
                .default_width(340.0)
                .show(ctx, |ui| {
                    if running {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new(tr("Il plugin sta lavorando…")).color(p.text2));
                        });
                    } else {
                        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(&text).color(p.text)).selectable(true));
                        });
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if !running && ui.button(tr("Copia")).clicked() {
                            ctx.copy_text(text.clone());
                        }
                        if ui.button(tr("Chiudi")).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                            open = false;
                        }
                    });
                });
            if !open {
                *self.plugin_out.lock() = None;
            }
        }
        // Scovo stopped because of an error last time: one click to report it.
        if let Some(text) = self.crash.clone() {
            let mut keep = true;
            egui::Window::new(tr("Scovo si è chiuso per un errore"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 120.0))
                .default_width(360.0)
                .show(ctx, |ui| {
                    ui.label(tr("L'ultima volta Scovo si è chiuso da solo. Vuoi segnalarlo? Si apre una segnalazione già compilata su GitHub: controlli il testo e la invii tu."));
                    ui.add_space(4.0);
                    ui.label(RichText::new(text.trim()).monospace().size(11.5).color(p.text3));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new(tr("Segnala il problema")).strong()).clicked() {
                            let log = format!("{}\n\n{}", text.trim(), crate::log::tail(30));
                            platform::open(&crash_report_url(&log));
                            keep = false;
                        }
                        if ui.button(tr("Apri il log")).clicked() {
                            platform::reveal(&crate::log::path().to_string_lossy());
                        }
                        if ui.button(tr("No, grazie")).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                            keep = false;
                        }
                    });
                });
            if !keep {
                self.crash = None;
            }
        }
        // Suspicious activity.
        if self.alert.is_none() {
            if let Some(a) = crate::guard::take().into_iter().next() {
                if a.serious() {
                    self.shared.show();
                }
                self.alert = Some(a);
            }
        }
        if let Some(a) = self.alert.clone() {
            let mut keep = true;
            egui::Window::new(tr(if a.serious() { "Attenzione" } else { "Attività sui file" }))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 120.0))
                .default_width(340.0)
                .show(ctx, |ui| {
                    ui.label(RichText::new(a.text()).color(if a.serious() { p.busy } else { p.text }));
                    ui.label(RichText::new(tr("Scovo ha solo notato le modifiche: non ha cambiato niente. Puoi spegnere questi avvisi in Impostazioni › Indice.")).size(12.5).color(p.text3));
                    ui.horizontal(|ui| {
                        if ui.button(tr("Mostra i file modificati")).clicked() {
                            self.set_query(ctx, "date:oggi ");
                            keep = false;
                        }
                        if ui.button(tr("Ok")).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                            keep = false;
                        }
                    });
                });
            if !keep {
                self.alert = None;
            }
        }
    }

    /// Hides the window with a short fade (or at once if animations are off).
    fn close(&mut self) {
        if self.anim_off {
            self.shared.hide();
        } else if self.closing.is_none() {
            self.closing = Some(std::time::Instant::now());
            self.shared.ctx.request_repaint();
        }
    }

    fn undo(&mut self, ctx: &egui::Context) {
        let msg = match crate::undo::undo() {
            Ok(what) => format!("{}: {what}", tr("Annullato")),
            Err(e) => e,
        };
        self.toast(ctx, msg);
        self.marked.clear();
        self.start_search();
    }

    /// Bulk rename: rules on top, live preview of old → new below.
    fn bulk_window(&mut self, ctx: &egui::Context, p: &Palette) {
        use crate::bulkrename::{self as br, Case};
        let Some((paths, mut r)) = self.bulk.take() else { return };
        let rows = br::plan(&r, &paths);
        let ok = rows.iter().filter(|x| x.problem.is_none()).count();
        let blocked = rows.iter().filter(|x| x.problem.as_ref().is_some_and(|p| p.blocks())).count();
        let mut keep = true;
        let mut go = false;
        egui::Window::new(tr("Rinomina in blocco"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 70.0))
            .min_width(370.0)
            .max_width(370.0)
            .show(ctx, |ui| {
                let field = |ui: &mut egui::Ui, label: &'static str, v: &mut String, hint: &'static str| {
                    ui.horizontal(|ui| {
                        ui.add_sized([78.0, 22.0], egui::Label::new(RichText::new(tr(label)).color(p.text2)));
                        ui.add(egui::TextEdit::singleline(v).hint_text(tr(hint)).desired_width(f32::INFINITY));
                    });
                };
                field(ui, "Trova", &mut r.find, "testo da cercare nel nome");
                field(ui, "Sostituisci", &mut r.replace, "con… (vuoto = togli)");
                ui.horizontal(|ui| {
                    ui.add_space(82.0);
                    ui.checkbox(&mut r.regex, tr("Espressione regolare")).on_hover_text(tr("Gruppi: $1, $2…"));
                    ui.checkbox(&mut r.match_case, tr("Maiuscole esatte"));
                });
                field(ui, "Prefisso", &mut r.prefix, "all'inizio");
                field(ui, "Suffisso", &mut r.suffix, "alla fine, prima dell'estensione");
                ui.horizontal(|ui| {
                    ui.add_space(82.0);
                    ui.checkbox(&mut r.number, tr("Numera"));
                    ui.add_enabled(r.number, egui::DragValue::new(&mut r.start).range(0..=999_999).prefix(tr("da ")));
                    ui.add_enabled(r.number, egui::DragValue::new(&mut r.digits).range(1..=9).suffix(tr(" cifre")));
                });
                ui.horizontal(|ui| {
                    ui.add_sized([78.0, 22.0], egui::Label::new(RichText::new(tr("Lettere")).color(p.text2)));
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (c, l) in [(Case::Keep, "come sono"), (Case::Lower, "minuscole"), (Case::Upper, "MAIUSCOLE"), (Case::Title, "Iniziali")] {
                        ui.selectable_value(&mut r.case, c, tr(l));
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_space(82.0);
                    ui.checkbox(&mut r.keep_ext, tr("Non toccare l'estensione"));
                });
                ui.separator();
                egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
                    // One row per file: old name above, new name (or the problem) below.
                    for (k, row) in rows.iter().enumerate() {
                        let fill = if k % 2 == 0 { p.chip } else { Color32::TRANSPARENT };
                        egui::Frame::new().fill(fill).corner_radius(6.0).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(egui::Label::new(RichText::new(&row.old).size(12.5).color(p.text3)).truncate());
                            match &row.problem {
                                None => ui.add(egui::Label::new(RichText::new(&row.new).color(p.text).strong()).truncate()),
                                Some(pr) if !pr.blocks() => ui.label(RichText::new(tr(pr.label())).color(p.text3).italics()),
                                Some(pr) => ui.add(egui::Label::new(RichText::new(format!("{}  ·  {}", row.new, tr(pr.label()))).color(p.busy).strong()).truncate()),
                            };
                        });
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    let msg = if blocked > 0 { format!("{}: {blocked}", tr("Nomi da correggere")) } else { format!("{ok} {}", tr("file da rinominare")) };
                    ui.label(RichText::new(msg).color(if blocked > 0 { p.busy } else { p.text2 }));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(ok > 0 && blocked == 0, egui::Button::new(tr("Rinomina"))).clicked() {
                            go = true;
                        }
                        if ui.button(tr("Annulla")).clicked() {
                            keep = false;
                        }
                    });
                });
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    keep = false;
                }
                if ui.input(|i| i.key_pressed(Key::Enter)) && ok > 0 && blocked == 0 {
                    go = true;
                }
            });
        if go {
            let (steps, failed) = br::apply(&rows);
            let done = ok - failed.len();
            if !steps.is_empty() {
                crate::undo::push(format!("{} {done} file", tr("Rinominati")), crate::undo::Op::Moved(steps));
            }
            let msg = if failed.is_empty() {
                format!("{} {done} file · {}", tr("Rinominati"), tr("Ctrl+Z per annullare"))
            } else {
                format!("{} {done} · {}: {}", tr("Rinominati"), tr("non riusciti"), failed.join(", "))
            };
            self.toast(ctx, msg);
            self.marked.clear();
            self.start_search();
        } else if keep {
            self.bulk = Some((paths, r));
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
                let to = target.to_string_lossy().into_owned();
                crate::tags::moved(&it.path, &to);
                crate::undo::push(format!("{}: {new_name}", tr("Rinominato")), crate::undo::Op::Moved(vec![(it.path.clone(), to.clone())]));
                it.name = new_name;
                it.path = to;
            }
            Err(e) => {
                let msg = format!("{}: {e}", tr("Impossibile rinominare"));
                self.toast(ctx, msg);
            }
        }
    }

    /// Click = only this filter; Ctrl+click = add/remove it.
    /// Applies a new width now; with `save`, also writes it to the settings.
    fn set_window_width(&mut self, ctx: &egui::Context, w: f32, save: bool) {
        self.shared.set_width(w);
        let w = self.shared.width();
        if cfg!(windows) {
            // Queued to the window's own message loop (see platform::place).
            let z = zoom();
            platform::place(self.shared.hwnd, w * z, WIN_H * z, false);
        } else {
            // While dragging, the window is resized by the window system
            // after the frame (not from inside it), keeping its centre:
            // resizing it from inside the frame could crash on Windows.
            let outer = ctx.input(|i| i.viewport().outer_rect);
            if let Some(o) = outer {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos2((o.center().x - w / 2.0).round(), o.top())));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(w, WIN_H)));
        }
        if save {
            let _ = self.engine.update_config(|c| c.window_width = w);
        }
    }

    /// Title bar like a Windows program: icon, name and version on the
    /// left; half screen, full screen and close on the right. Drag it to
    /// move the window, double click it for full screen.
    fn title_bar(&mut self, ui: &mut egui::Ui, r: Rect, p: &Palette) {
        let ctx = ui.ctx().clone();
        let mode = self.shared.mode();
        let bw = 46.0;
        let close = Rect::from_min_size(pos2(r.right() - bw, r.top()), vec2(bw, r.height()));
        let full_b = close.translate(vec2(-bw, 0.0));
        let half_b = full_b.translate(vec2(-bw, 0.0));
        // Drag area: everything left of the buttons.
        let drag_r = Rect::from_min_max(r.min, pos2(half_b.left(), r.bottom()));
        let drag = ui.interact(drag_r, ui.scope_id().with("titlebar"), Sense::click_and_drag());
        if drag.double_clicked() {
            self.shared.set_mode(if mode == WinMode::Full { WinMode::Phone } else { WinMode::Full });
        } else if drag.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        // Icon and name: 12 px from the edge, then 8 px to the name, 14 px to the tabs.
        let icon_tex = self
            .app_icon
            .get_or_insert_with(|| {
                let (rgba, w, h) = crate::icon_rgba();
                let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                crate::preview::load_texture(&ctx, "app-icon", img, egui::TextureOptions::LINEAR)
            })
            .id();
        let icon_r = Rect::from_min_size(pos2(r.left() + 12.0, r.center().y - 9.0), vec2(18.0, 18.0));
        ui.painter().image(icon_tex, icon_r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        let name_x = icon_r.right() + 8.0;
        let name = ui.painter().layout_no_wrap("Scovo".to_string(), FontId::proportional(13.0), p.text);
        let name_w = name.size().x;
        ui.painter().galley(pos2(name_x, r.center().y - name.size().y / 2.0), name, p.text);
        let mut text_right = name_x + name_w;
        if self.tabs.len() == 1 {
            let ver = ui.painter().layout_no_wrap(env!("CARGO_PKG_VERSION").to_string(), FontId::proportional(11.5), p.text3);
            let vx = text_right + 6.0;
            text_right = vx + ver.size().x;
            ui.painter().galley(pos2(vx, r.center().y - ver.size().y / 2.0 + 0.5), ver, p.text3);
        }
        let tabs_x = text_right + 14.0;
        let tab_h = 26.0;
        self.tab_strip(
            ui,
            Rect::from_min_max(pos2(tabs_x, r.center().y - tab_h / 2.0), pos2(half_b.left() - 8.0, r.center().y + tab_h / 2.0)),
            p,
        );
        // Buttons.
        let button = |ui: &mut egui::Ui, b: Rect, id: &str, tip: &str, danger: bool| -> (bool, Color32) {
            let resp = ui.interact(b, ui.scope_id().with(("winbtn", id)), Sense::click()).on_hover_text(tip);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
            let fg = if resp.hovered() && danger { Color32::WHITE } else { p.text2 };
            if resp.hovered() {
                ui.painter().rect_filled(b, CornerRadius::ZERO, if danger { Color32::from_rgb(196, 43, 28) } else { p.chip_hover });
            }
            (resp.clicked(), fg)
        };
        let st = |c: Color32| Stroke::new(1.2, c);
        // Half screen: left half, then right half, then back.
        let half_tip = match mode {
            WinMode::HalfLeft => tr("Metà destra dello schermo"),
            WinMode::HalfRight => tr("Dimensione normale"),
            _ => tr("Metà sinistra dello schermo"),
        };
        let (clicked, fg) = button(ui, half_b, "half", half_tip, false);
        let box_r = Rect::from_center_size(half_b.center(), vec2(12.0, 10.0));
        ui.painter().rect_stroke(box_r, CornerRadius::same(1), st(fg), StrokeKind::Middle);
        let fill_r = match mode {
            WinMode::HalfLeft => Rect::from_min_max(pos2(box_r.center().x, box_r.top()), box_r.max),
            _ => Rect::from_min_max(box_r.min, pos2(box_r.center().x, box_r.bottom())),
        };
        ui.painter().rect_filled(fill_r, CornerRadius::ZERO, fg);
        if clicked {
            self.shared.set_mode(match mode {
                WinMode::HalfLeft => WinMode::HalfRight,
                WinMode::HalfRight => WinMode::Phone,
                _ => WinMode::HalfLeft,
            });
        }
        // Full screen / back to normal.
        let full_tip = if mode == WinMode::Full { tr("Dimensione normale") } else { tr("Schermo intero") };
        let (clicked, fg) = button(ui, full_b, "full", full_tip, false);
        if mode == WinMode::Full {
            let a = Rect::from_center_size(full_b.center() + vec2(-1.5, 1.5), vec2(9.0, 9.0));
            ui.painter().rect_stroke(a, CornerRadius::same(1), st(fg), StrokeKind::Middle);
            ui.painter().line_segment([a.left_top() + vec2(3.0, -3.0), a.right_top() + vec2(3.0, -3.0)], st(fg));
            ui.painter().line_segment([a.right_top() + vec2(3.0, -3.0), a.right_bottom() + vec2(3.0, -3.0)], st(fg));
        } else {
            ui.painter().rect_stroke(Rect::from_center_size(full_b.center(), vec2(10.0, 10.0)), CornerRadius::same(1), st(fg), StrokeKind::Middle);
        }
        if clicked {
            self.shared.set_mode(if mode == WinMode::Full { WinMode::Phone } else { WinMode::Full });
        }
        // Close: hides Scovo (it stays ready for double Ctrl; quit from the tray icon).
        let (clicked, fg) = button(ui, close, "close", tr("Chiudi (Scovo resta pronto: doppio Ctrl)"), true);
        let c = close.center();
        ui.painter().line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], st(fg));
        ui.painter().line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], st(fg));
        if clicked {
            self.close();
        }
    }

    /// Thin grips on the left and right edges. The window stays centred, so
    /// it grows on both sides by what the mouse moved.
    fn resize_handles(&mut self, ui: &mut egui::Ui, col: Rect) {
        for (k, x, sign) in [(0, col.left(), -1.0f32), (1, col.right(), 1.0)] {
            let grip = Rect::from_center_size(pos2(x + if k == 0 { 3.0 } else { -3.0 }, col.center().y), vec2(6.0, col.height() - 140.0));
            let resp = ui.interact(grip, ui.scope_id().with(("width-grip", k)), Sense::drag());
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            // Measured on the screen, in points: the window itself moves
            // while it is re-centred. On Windows the mouse is asked to the
            // system: the window position egui knows can lag one move
            // behind the pointer, and that error (half the width change)
            // fed back into the next width, so the window kept resizing
            // itself on every frame and Scovo stopped responding.
            let screen_x = match platform::cursor_x() {
                Some(px) => Some(px / ui.ctx().pixels_per_point()),
                None => ui.ctx().input(|i| {
                    let origin = i.viewport().outer_rect.map(|r| r.left()).unwrap_or(0.0);
                    i.pointer.latest_pos().map(|p| origin + p.x)
                }),
            };
            if resp.drag_started() {
                self.width_drag = screen_x.map(|x| (x, self.shared.width()));
            }
            if resp.dragged() {
                if let (Some((x0, w0)), Some(x)) = (self.width_drag, screen_x) {
                    let w = (w0 + (x - x0) * sign * 2.0).round();
                    if (w - self.shared.width()).abs() >= 1.0 {
                        self.set_window_width(ui.ctx(), w, false);
                    }
                }
            }
            if resp.drag_stopped() {
                self.width_drag = None;
                let w = self.shared.width();
                self.set_window_width(ui.ctx(), w, true);
            }
        }
    }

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

    /// Folder navigation from the keyboard: `in:"folder"` lists what is
    /// directly inside. Into the selected folder (or a file's folder), or up.
    fn browse(&mut self, ctx: &egui::Context, into: bool) {
        let current = crate::query::inside_of(&self.query);
        let target = if into {
            let Some(it) = self.selected() else { return };
            if it.is_dir {
                Some(it.path.clone())
            } else if current.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(&it.dir)) {
                return;
            } else {
                Some(it.dir.clone())
            }
        } else {
            let Some(cur) = current else { return };
            let chain = ancestors(&cur);
            chain.len().checked_sub(2).and_then(|k| chain.get(k)).cloned()
        };
        let q = match target {
            Some(dir) => format!("in:\"{dir}\" "),
            None => String::new(),
        };
        self.set_query(ctx, &q);
        self.list_mode = true;
        self.sel = 0;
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

    /// Three short steps on the first run: start with Windows, where to
    /// search, how to call Scovo.
    fn welcome(&mut self, ui: &mut egui::Ui, area: Rect, p: &Palette) {
        let card = area.shrink2(vec2(22.0, 70.0));
        ui.painter().rect_filled(area, CornerRadius::ZERO, p.glass.gamma_multiply(0.6));
        ui.painter().rect_filled(card, CornerRadius::same(18), p.menu);
        ui.painter().rect_stroke(card, CornerRadius::same(18), Stroke::new(1.0, p.edge), StrokeKind::Inside);
        let mut child = ui.new_child(UiBuilder::new().max_rect(card.shrink(22.0)).layout(egui::Layout::top_down(egui::Align::Min)));
        let ui = &mut child;
        let step = self.welcome_step;
        ui.label(RichText::new(format!("{} {} / 3", tr("Benvenuto in Scovo"), step + 1)).size(13.0).color(p.text3));
        ui.add_space(8.0);
        let mut next = false;
        match step {
            0 => {
                ui.label(RichText::new(tr("Partire con Windows?")).size(20.0).strong());
                ui.add_space(6.0);
                ui.label(RichText::new(if platform::exe_on_removable() {
                    tr("Scovo è su una chiavetta: può partire da solo quando accendi il PC con la chiavetta inserita.")
                } else {
                    tr("Così è sempre pronto: premi Ctrl due volte e cerchi.")
                }).size(14.0).color(p.text2));
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new(tr("Sì, all'avvio")).strong().size(14.0)).min_size(vec2(130.0, 34.0))).clicked() {
                        platform::set_autostart(true);
                        self.welcome_autostart = Some(true);
                        next = true;
                    }
                    if ui.add(egui::Button::new(RichText::new(tr("No")).size(14.0)).min_size(vec2(80.0, 34.0))).clicked() {
                        platform::set_autostart(false);
                        self.welcome_autostart = Some(false);
                        next = true;
                    }
                });
            }
            1 => {
                ui.label(RichText::new(tr("Dove cerco?")).size(20.0).strong());
                ui.add_space(6.0);
                ui.label(RichText::new(tr("Puoi cambiarlo quando vuoi nelle impostazioni, pagina Cartelle di ricerca.")).size(14.0).color(p.text2));
                ui.add_space(14.0);
                let all = self.engine.config().all_drives;
                if self.welcome_custom {
                    // My own list: PC folders, external drives, shared and server folders.
                    let mut cfg = self.engine.config();
                    let before = cfg.clone();
                    let status = self.engine.status();
                    egui::ScrollArea::vertical().id_salt("welcome-folders").max_height(300.0).show(ui, |ui| {
                        folder_rows(ui, &mut cfg.locations, &status, p);
                    });
                    let r = ui.add(egui::TextEdit::singleline(&mut self.new_location).desired_width(ui.available_width()).hint_text(tr("Cartella, disco o percorso di rete (\\\\server\\cartella)")));
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let mut pick = false;
                    let mut import = false;
                    ui.horizontal_wrapped(|ui| {
                        if (ui.button(tr("Aggiungi")).clicked() || enter) && !self.new_location.trim().is_empty() {
                            add_location(&mut cfg.locations, self.new_location.trim());
                            self.new_location.clear();
                        }
                        if cfg!(windows) && ui.button(tr("Sfoglia…")).clicked() {
                            pick = true;
                        }
                        if cfg!(windows) && ui.button(tr("Importa elenco…")).on_hover_text(tr("Un file .scovo ricevuto da un collega")).clicked() {
                            import = true;
                        }
                    });
                    if pick {
                        self.shared.hold_focus();
                        if let Some(d) = platform::pick_folder(tr("Cartella in cui cercare"), None) {
                            add_location(&mut cfg.locations, &d);
                        }
                        self.shared.hold_focus();
                    }
                    if import {
                        self.shared.hold_focus();
                        if let Some(f) = platform::pick_file(tr("Importa le cartelle di ricerca"), tr("Cartelle di Scovo"), crate::folders::EXT) {
                            match crate::folders::read(&f) {
                                Ok(sh) => {
                                    let n = crate::folders::merge(&mut cfg, &sh);
                                    let c = self.shared.ctx.clone();
                                    self.toast(&c, imported_msg(n, &f));
                                }
                                Err(e) => {
                                    let c = self.shared.ctx.clone();
                                    self.toast(&c, e);
                                }
                            }
                        }
                        self.shared.hold_focus();
                    }
                    ui.add_space(8.0);
                    let ok = !cfg.locations.is_empty();
                    if ui.add_enabled(ok, egui::Button::new(RichText::new(tr("Avanti")).strong().size(14.0)).min_size(vec2(130.0, 34.0))).clicked() {
                        cfg.all_drives = false;
                        self.welcome_custom = false;
                        next = true;
                    }
                    if cfg != before || next {
                        self.apply_config(cfg);
                    }
                } else {
                if ui.add(egui::Button::new(RichText::new(tr("In tutti i dischi (consigliato)")).size(14.0)).selected(all).min_size(vec2(ui.available_width(), 34.0))).clicked() {
                    let _ = self.engine.update_config(|c| c.all_drives = true);
                    next = true;
                }
                if ui.add(egui::Button::new(RichText::new(tr("Solo nella mia cartella utente")).size(14.0)).min_size(vec2(ui.available_width(), 34.0))).clicked() {
                    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
                    let _ = self.engine.update_config(|c| {
                        c.all_drives = false;
                        if !home.is_empty() && !c.locations.iter().any(|l| l.path == home) {
                            c.locations.push(crate::config::Location { path: home.clone(), enabled: true });
                        }
                    });
                    next = true;
                }
                if ui.add(egui::Button::new(RichText::new(tr("Scelgo io le cartelle (anche di rete o di un server)")).size(14.0)).min_size(vec2(ui.available_width(), 34.0))).clicked() {
                    self.welcome_custom = true;
                }
                }
            }
            _ => {
                ui.label(RichText::new(tr("Come mi chiami")).size(20.0).strong());
                ui.add_space(6.0);
                ui.label(RichText::new(tr("Premi Ctrl due volte, da qualsiasi programma. Esc o un clic fuori mi nasconde. F1 mostra tutte le scorciatoie.")).size(14.0).color(p.text2));
                ui.add_space(10.0);
                ui.label(RichText::new(tr("Prova a scrivere: fattura, *.pdf, date:settimana, 2+2, wifi")).size(13.0).color(p.text3));
                ui.add_space(14.0);
                if ui.add(egui::Button::new(RichText::new(tr("Inizia")).strong().size(14.0)).min_size(vec2(130.0, 34.0))).clicked() {
                    let yes = self.welcome_autostart.unwrap_or(false);
                    let _ = self.engine.update_config(|c| c.autostart = Some(yes));
                }
            }
        }
        if next {
            self.welcome_step += 1;
        }
        if step > 0 && ui.add(egui::Button::new(RichText::new(tr("Indietro")).size(12.5).color(p.text3)).frame(false)).clicked() {
            self.welcome_step -= 1;
        }
    }

    /// Every keyboard shortcut, grouped.
    fn help_window(&mut self, ctx: &egui::Context, p: &Palette) {
        const GROUPS: &[(&str, &[(&str, &str)])] = &[
            ("Finestra", &[("Ctrl Ctrl", "Mostra o nasconde Scovo"), ("Ctrl+K", "Tutte le azioni, cercandole per nome"), ("Ctrl+H", "Cronologia del giorno"), ("Esc", "Chiude (o annulla la selezione)"), ("F1  ·  ?", "Questa pagina")]),
            ("Ricerca", &[("Tab", "Accetta il suggerimento"), ("Ctrl+S", "Salva la ricerca"), ("Alt+1…9", "Ricerche salvate"), ("Ctrl+1…9", "Filtri per tipo"), ("Tab · Shift+Tab", "Filtro successivo / precedente")]),
            ("Risultati", &[("↑ ↓ · Pag↑ Pag↓", "Muove la selezione"), ("Invio · doppio clic", "Apre"), ("Ctrl+Invio", "Mostra nella cartella"), ("Shift+Invio", "Apri con…"), ("Alt+Invio", "Proprietà"), ("Spazio · Ctrl+Y", "Anteprima"), ("→ · ←", "Entra nella cartella / torna su"), ("F3 · Shift+F3", "Parola successiva / precedente nell'anteprima")]),
            ("Selezione multipla", &[("Ctrl+clic", "Aggiunge o toglie"), ("Shift+clic", "Seleziona un intervallo"), ("Ctrl+A", "Seleziona tutto (dopo le frecce)")]),
            ("File", &[("Ctrl+C", "Copia il percorso (o il testo selezionato)"), ("Ctrl+A · Ctrl+C nell'anteprima", "Seleziona e copia il testo"), ("Ctrl+Shift+C · Ctrl+Shift+X", "Copia / taglia il file"), ("Ctrl+Shift+K · Ctrl+Shift+M", "Copia in… / Sposta in…"), ("Ctrl+Shift+Z", "Comprimi in ZIP"), ("F2", "Rinomina"), ("Shift+Canc", "Sposta nel cestino"), ("Ctrl+Z", "Annulla l'ultima operazione"), ("F2 (più file) · Ctrl+Shift+R", "Rinomina in blocco"), ("Ctrl+Shift+T", "Apri nel terminale"), ("Ctrl+D · Ctrl+T", "Preferito / Etichette"), ("Ctrl+Shift+A", "Aggiungi a raccolta"), ("Ctrl+Shift+Canc", "Elimina in modo sicuro"), ("Ctrl+L", "Sblocca / blocca le cartelle private"), ("Ctrl+B", "Aggiungi alla raccolta temporanea"), ("Ctrl+Shift+E", "Copia il testo del file"), ("Ctrl+Shift+U", "Riassunto del file")]),
            ("Vista", &[("Ctrl (tenuto premuto)", "Mostra le scorciatoie con Ctrl"), ("Ctrl+G", "Griglia di miniature / elenco"), ("← → ↑ ↓", "Nella griglia: muove tra le miniature"), ("Ctrl+,", "Impostazioni")]),
        ];
        let mut open = true;
        egui::Window::new(tr("Guida e scorciatoie"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .default_width(400.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().max_height(600.0).show(ui, |ui| {
                    for (title, rows) in GROUPS {
                        ui.add_space(4.0);
                        ui.label(RichText::new(tr(title)).strong().size(13.0).color(p.text2));
                        egui::Grid::new(*title).num_columns(2).spacing([14.0, 6.0]).show(ui, |ui| {
                            for (keys, what) in *rows {
                                ui.label(RichText::new(crate::i18n::keys(tr(keys))).monospace().size(12.5).color(p.accent));
                                ui.label(RichText::new(tr(what)).size(13.0));
                                ui.end_row();
                            }
                        });
                        ui.add_space(6.0);
                    }
                    ui.add_space(4.0);
                    ui.label(RichText::new(tr("Sintassi di ricerca")).strong().size(13.0).color(p.text2));
                    for (code, it, en) in SYNTAX {
                        ui.label(RichText::new(*code).monospace().size(12.5).color(p.accent));
                        ui.add(egui::Label::new(RichText::new(if crate::i18n::is_english() { *en } else { *it }).size(13.0)).wrap());
                        ui.add_space(2.0);
                    }
                });
            });
        if !open {
            self.help_open = false;
        }
    }

    /// Small window to add or remove labels on the chosen items.
    fn tag_editor(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some((paths, mut buf)) = self.tag_edit.take() else { return };
        let tags = crate::tags::get();
        let mut keep = true;
        let mut changed = false;
        egui::Window::new(tr("Etichette"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 120.0))
            .default_width(320.0)
            .show(ctx, |ui| {
                let n = paths.len();
                let first = std::path::Path::new(&paths[0]).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                ui.label(RichText::new(if n == 1 { first } else { format!("{n} {}", tr("elementi")) }).color(p.text2));
                ui.add_space(6.0);
                // Existing labels: click to put on / take off.
                ui.horizontal_wrapped(|ui| {
                    for (t, _) in tags.all() {
                        let on = paths.iter().all(|x| tags.of(x).contains(&t));
                        let label = if t == crate::tags::FAVORITE { format!("★ {}", tr("preferiti")) } else { format!("#{t}") };
                        if ui.selectable_label(on, label).clicked() {
                            crate::tags::toggle(&paths, &t);
                            changed = true;
                        }
                    }
                });
                ui.add_space(6.0);
                let r = ui.add(egui::TextEdit::singleline(&mut buf).hint_text(tr("Nuova etichetta, poi Invio")).desired_width(f32::INFINITY));
                r.request_focus();
                let enter = ui.input(|i| i.key_pressed(Key::Enter));
                if enter && !buf.trim().is_empty() {
                    crate::tags::toggle(&paths, &buf);
                    buf.clear();
                    changed = true;
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr("Cerca con tag:nome")).size(12.5).color(p.text2));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(tr("Fatto")).clicked() {
                            keep = false;
                        }
                    });
                });
                if ui.input(|i| i.key_pressed(Key::Escape)) || (enter && buf.trim().is_empty() && !changed) {
                    keep = false;
                }
            });
        if keep {
            self.tag_edit = Some((paths, buf));
        }
        let _ = changed;
    }

    fn suggestions(&self) -> Vec<crate::assist::Suggestion> {
        if self.sugg_off.as_deref() == Some(self.query.as_str()) {
            return Vec::new();
        }
        crate::assist::suggest(&self.query, &crate::assist::history())
    }

    fn accept_suggestion(&mut self, ctx: &egui::Context, q: &str) {
        self.set_query(ctx, q);
        self.sugg_off = Some(q.to_string());
    }

    /// Replaces the search text, puts the caret at the end and searches.
    fn set_query(&mut self, ctx: &egui::Context, q: &str) {
        self.query = q.to_string();
        let id = egui::Id::unique("search-box");
        if let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
            let end = egui::text::CCursor::new(self.query.chars().count());
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(ctx, id);
        }
        self.list_mode = false;
        self.preview_open = false;
        self.start_search();
    }

    fn quick_answer(&self) -> Vec<Quick> {
        let mut v = Vec::new();
        if let Some(x) = crate::assist::calculate(&self.query) {
            v.push(Quick::Calc(crate::assist::format_number(x)));
        }
        let all = cfg!(windows) || std::env::var_os("SCOVO_COMMANDS").is_some();
        v.extend(crate::assist::commands(&self.query).into_iter().filter(|c| all || c.target.starts_with("scovo:")).map(Quick::Cmd));
        v
    }

    fn run_quick(&mut self, ctx: &egui::Context, i: usize) {
        match self.quick_answer().into_iter().nth(i) {
            Some(Quick::Calc(r)) => {
                ctx.copy_text(r.clone());
                self.toast(ctx, format!("{} {r}", tr("Risultato copiato:")));
            }
            Some(Quick::Cmd(c)) => {
                if let Some(q) = c.target.strip_prefix("scovo:") {
                    // Scovo's own tools: a search with a special filter.
                    self.set_query(ctx, q);
                } else if c.target == "scovo-cleanup" {
                    self.set_query(ctx, "");
                    self.open_cleanup();
                } else if c.target == "scovo-rules" {
                    self.set_query(ctx, "");
                    let rules = self.engine.config().rules;
                    let msg = crate::rules::run_all(&rules, false).unwrap_or_else(|| tr("Nessun file da sistemare").to_string());
                    self.toast(ctx, msg);
                    self.start_search();
                } else {
                    self.close();
                    platform::open(c.target);
                }
            }
            None => {}
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        self.preview_copy_keys(ctx);
        let mut picked_row = None;
        match self.palette_pick.take() {
            Some(PaletteCmd::Keys(m, key)) => ctx.input_mut(|i| {
                let modifiers = Modifiers { ctrl: m.command || m.ctrl, command: m.command || m.ctrl, ..m };
                i.events.push(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
            }),
            Some(PaletteCmd::Row(f)) => picked_row = Some(f()),
            Some(PaletteCmd::BasketShow) => self.basket_list = true,
            Some(PaletteCmd::BasketClear) => self.basket.clear(),
            Some(PaletteCmd::WatchToggle) => self.toggle_watch(ctx),
            Some(PaletteCmd::Timeline) => self.timeline = Some(chrono::Local::now().date_naive()),
            None => {}
        }
        if self.view == View::Search && self.renaming.is_none() && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            self.palette = if self.palette.is_some() { None } else { Some(Default::default()) };
        }
        if self.view == View::Search && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::H)) {
            self.timeline = if self.timeline.is_some() { None } else { Some(chrono::Local::now().date_naive()) };
        }
        if self.palette.is_some() || self.timeline.is_some() {
            return; // the panel has the keyboard
        }
        if let Some(a) = picked_row {
            if self.view == View::Search && (self.selected().is_some() || !self.marked.is_empty()) {
                self.act(ctx, a);
            }
        }
        // Tabs: Ctrl+N new, Ctrl+W close, Ctrl+Tab / Ctrl+Shift+Tab to move.
        if self.view == View::Search {
            let (new, close, next, prev) = ctx.input_mut(|i| {
                (
                    i.consume_key(Modifiers::COMMAND, Key::N),
                    i.consume_key(Modifiers::COMMAND, Key::W),
                    i.consume_key(Modifiers::COMMAND, Key::Tab),
                    i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Tab),
                )
            });
            if new {
                self.new_tab(ctx);
            } else if close {
                self.close_tab(ctx, self.tab);
            } else if next || prev {
                let n = self.tabs.len();
                if n > 1 {
                    let k = if next { (self.tab + 1) % n } else { (self.tab + n - 1) % n };
                    self.switch_tab(ctx, k);
                }
            }
        }
        // F11: the preview over the whole screen; arrows go through the files.
        if self.view == View::Search && self.selected().is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F11)) {
            self.toggle_full_preview();
        }
        if self.pv_full.is_some() && self.pv_find.is_none() {
            let (esc, step) = ctx.input_mut(|i| {
                let esc = i.consume_key(Modifiers::NONE, Key::Escape);
                let mut step = 0isize;
                for (k, d) in [(Key::ArrowRight, 1), (Key::ArrowDown, 1), (Key::PageDown, 1), (Key::ArrowLeft, -1), (Key::ArrowUp, -1), (Key::PageUp, -1)] {
                    if i.consume_key(Modifiers::NONE, k) {
                        step = d;
                    }
                }
                (esc, step)
            });
            if esc {
                self.toggle_full_preview();
                return;
            }
            if step != 0 {
                self.step_file(step);
            }
        }
        // Ctrl+F: look for words inside the preview; Esc closes the bar.
        if self.preview_open && self.view == View::Search && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            self.pv_find.get_or_insert_with(String::new);
            self.pv_find_focus = true;
        }
        if self.pv_find.is_some() {
            if !self.preview_open || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.pv_find = None;
                self.pv_scrolled = None;
            }
            return; // the find bar has the keyboard
        }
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
        if self.view == View::Search {
            if ctx.input_mut(|i| i.consume_key(Modifiers::ALT, Key::ArrowDown)) {
                self.hist_open = if self.hist_open.is_some() { None } else { Some(false) };
                return;
            }
            if self.hist_open.is_some() {
                if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                    self.hist_open = None;
                }
                return; // the menu has the keyboard
            }
            let sugg = if !self.list_mode && !self.preview_open { self.suggestions() } else { Vec::new() };
            if !sugg.is_empty() {
                if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab)) {
                    self.accept_suggestion(ctx, &sugg[0].query);
                } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                    self.sugg_off = Some(self.query.clone());
                }
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S)) && !self.query.trim().is_empty() {
                let on = crate::assist::toggle_saved(&self.query);
                self.toast(ctx, tr(if on { "Ricerca salvata" } else { "Ricerca rimossa dalle salvate" }).to_string());
            }
            let digits = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
            let saved_hit = ctx.input_mut(|i| digits.iter().position(|k| i.consume_key(Modifiers::ALT, *k)));
            if let Some(k) = saved_hit {
                if let Some(q) = crate::assist::saved().get(k) {
                    self.set_query(ctx, q);
                }
            }
            let quick_enter = self.results.as_ref().is_none_or(|r| r.items.is_empty()) || self.query.trim_start().starts_with(['=', '>']);
            if quick_enter && !self.quick_answer().is_empty() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
                self.run_quick(ctx, 0);
            }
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
                self.preview_open = !self.preview_open;
                self.zoom = 1.0;
            }
        }
        if self.tag_edit.is_some() || self.bulk.is_some() || self.coll_edit.is_some() || self.cleanup.is_some() || self.pin_prompt.is_some() || self.shred_confirm.is_some() || self.alert.is_some() || self.plugin_out.lock().is_some() {
            return; // the label editor / bulk rename has the keyboard
        }
        // Ctrl+Z undoes the last file operation; with nothing to undo it
        // stays with the search box.
        if crate::undo::can_undo() && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Z)) {
            self.undo(ctx);
        }
        let f1 = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F1));
        // "?" opens the shortcuts only when nothing is typed (it is a wildcard in searches).
        let question = self.query.is_empty() && ctx.input_mut(|i| {
            let hit = i.events.iter().any(|e| matches!(e, Event::Text(t) if t == "?"));
            i.events.retain(|e| !matches!(e, Event::Text(t) if t == "?"));
            hit
        });
        if f1 || question {
            self.help_open = !self.help_open;
        }
        if self.help_open {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.help_open = false;
            }
            return;
        }
        if self.view == View::Search && self.list_mode && n > 0 && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
            self.marked = (0..n).collect();
        }
        if !self.marked.is_empty() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.marked.clear();
            return;
        }
        // In the folder pane, Esc, Alt+Left and the mouse "back" button go back
        // one step (file -> folder -> previous folder) before closing anything.
        if self.preview_open && self.browse.is_some() {
            let (esc, alt_left, mouse_back) = ctx.input(|i| (i.key_pressed(Key::Escape) && i.modifiers.is_none(), i.key_pressed(Key::ArrowLeft) && i.modifiers.alt, i.pointer.button_pressed(egui::PointerButton::Extra1)));
            if (esc || alt_left || mouse_back) && self.browse_back() {
                ctx.input_mut(|i| {
                    i.consume_key(Modifiers::NONE, Key::Escape);
                    i.consume_key(Modifiers::ALT, Key::ArrowLeft);
                });
                return;
            }
        }
        if self.preview_open && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.preview_open = false;
            return;
        }
        let mut moved = None::<isize>;
        let mut action = None;
        let (mut esc, mut copy) = (false, false);
        let mut chip_step = 0isize;
        let mut chip_jump = None;
        let mut open_settings = false;
        let mut toggle_grid = false;
        let cols = self.grid_cols.max(1) as isize;
        let grid_keys = self.grid_cols > 0 && self.list_mode;
        // In the list, → goes into the selected folder and ← back up.
        let (mut browse_in, mut browse_up) = (false, false);
        ctx.input_mut(|i| {
            for (m, k, d) in [
                (Modifiers::NONE, Key::ArrowDown, cols),
                (Modifiers::NONE, Key::ArrowUp, -cols),
                (Modifiers::NONE, Key::PageDown, 8 * cols),
                (Modifiers::NONE, Key::PageUp, -8 * cols),
            ] {
                if i.consume_key(m, k) {
                    moved = Some(d);
                }
            }
            // In the grid, left/right move by one tile once the arrows took over.
            if grid_keys {
                if i.consume_key(Modifiers::NONE, Key::ArrowRight) {
                    moved = Some(1);
                }
                if i.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                    moved = Some(-1);
                }
            } else if self.list_mode {
                browse_in = i.consume_key(Modifiers::NONE, Key::ArrowRight);
                browse_up = i.consume_key(Modifiers::NONE, Key::ArrowLeft);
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
                action = Some(if self.shared.dialog.lock().is_some() { RowAction::ToDialog } else { RowAction::Open });
            }
            if i.consume_key(Modifiers::NONE, Key::F2) {
                action = Some(RowAction::Rename);
            }
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::C) {
                action = Some(RowAction::CopyFile);
            }
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::X) {
                action = Some(RowAction::CutFile);
            }
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::M) {
                action = Some(RowAction::MoveTo);
            }
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::K) {
                action = Some(RowAction::CopyTo);
            }
            if i.consume_key(Modifiers::COMMAND, Key::D) {
                action = Some(RowAction::Favorite);
            }
            if i.consume_key(Modifiers::COMMAND, Key::T) {
                action = Some(RowAction::Tags);
            }
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) {
                action = Some(RowAction::Zip);
            }
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::T) {
                action = Some(RowAction::Terminal);
            }
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::R) {
                action = Some(RowAction::BulkRename);
            }
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::S) {
                action = Some(RowAction::Similar);
            }
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::A) {
                action = Some(RowAction::Collection);
            }
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::E) {
                action = Some(RowAction::CopyText);
            }
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::U) {
                action = Some(RowAction::Summary);
            }
            if i.consume_key(Modifiers::COMMAND, Key::B) {
                action = Some(RowAction::Basket);
            }
            if i.consume_key(Modifiers::COMMAND, Key::Comma) {
                open_settings = true;
            }
            if i.consume_key(Modifiers::COMMAND, Key::G) {
                toggle_grid = true;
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
        // Ctrl+C with text selected (preview or search box) copies that text, not the path.
        if copy && crate::copy::copy_is_for_text(ctx, egui::Id::unique("search-box")) {
            copy = false;
        }
        // Delete moves the selected result to the Recycle Bin only when the
        // search box is empty of a selection-to-delete, i.e. via Shift+Del or
        // Del when the caret is at the end of the text.
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Delete)) {
            action = Some(RowAction::Shred);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::L)) {
            if crate::private::unlocked() {
                crate::private::lock();
                self.toast(ctx, tr("Cartelle private bloccate").to_string());
                self.start_search();
            } else if !self.engine.config().private_folders.is_empty() {
                self.unlock_private();
            }
        }
        let del = ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Delete))
            || (self.query.is_empty() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete)));
        if del {
            action = Some(RowAction::Recycle);
        }

        if browse_in || browse_up {
            self.browse(ctx, browse_in);
        }
        if open_settings {
            self.view = if self.view == View::Settings { View::Search } else { View::Settings };
            self.settings_tab = SETTINGS_HOME;
        }
        if toggle_grid {
            let _ = self.engine.update_config(|c| c.grid = !c.grid);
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
                self.cats = c.iter().copied().collect();
                self.start_search();
            }
        }
        if copy {
            action = Some(RowAction::Copy);
        }
        if esc {
            if self.view == View::Settings && self.settings_tab != SETTINGS_HOME {
                self.settings_tab = SETTINGS_HOME;
            } else if self.view == View::Settings {
                self.view = View::Search;
            } else {
                self.close();
            }
        }
        if let Some(a) = action {
            if self.view == View::Search {
                self.act(ctx, a);
            }
        }
    }
}

/// How a result row looks beyond its data: picked, labels.
/// Below this list width the rows stay two-line; above it, columns.
const COLUMNS_MIN_W: f32 = 640.0;

/// Where each column starts, from the left of the row.
struct Cols {
    folder: f32,
    date: f32,
    size: f32,
    kind: f32,
}

impl Cols {
    fn new(w: f32) -> Cols {
        // Name and folder share what is left after date, size and type.
        let kind = w - 70.0;
        let size = kind - 80.0;
        let date = size - 120.0;
        let folder = 8.0 + (date - 8.0) * 0.5;
        Cols { folder, date, size, kind }
    }
}

struct RowLook {
    marked: bool,
    tags: Vec<String>,
    /// Shorter rows (setting "Righe compatte").
    compact: bool,
    /// On a drive or share that is not connected now.
    offline: bool,
    /// In the temporary basket.
    in_basket: bool,
}

/// Is `path` inside one of `roots` (lower case)?
fn is_under(roots: &[String], path: &str) -> bool {
    if roots.is_empty() {
        return false;
    }
    let p = path.to_lowercase();
    roots.iter().any(|r| {
        let r = r.trim_end_matches(['\\', '/']);
        p.strip_prefix(r).is_some_and(|rest| rest.is_empty() || rest.starts_with(['\\', '/']))
    })
}

/// A calculator result or a Windows command shown above the results.
enum Quick {
    Calc(String),
    Cmd(&'static crate::assist::Command),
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
        self.poll_archive_open(ctx);
        // Text size: the user's choice, or Windows' accessibility setting.
        let ts = self.engine.config().text_size;
        let z = if ts == 0 { platform::text_scale() } else { ts as f32 / 100.0 }.clamp(0.8, 2.0);
        if (z - zoom()).abs() > 0.001 {
            set_zoom(z);
            ctx.set_zoom_factor(z);
            self.layout = None; // re-place the window at the new size
            self.shared.show_if_visible();
        }
        let choice = self.engine.config().theme;
        let dark = self.is_dark(ctx);
        let pal = self.palette(ctx);
        // Mica or Acrylic: decided again every 10 s (the charger may be unplugged).
        if self.mica.1.is_none_or(|t| t.elapsed().as_secs() >= 10) {
            let want = match self.engine.config().backdrop {
                crate::config::Backdrop::Auto => 0,
                crate::config::Backdrop::Acrylic => 1,
                crate::config::Backdrop::Mica => 2,
            };
            self.mica = (want, Some(std::time::Instant::now()));
        }
        // Solid look (reduce transparency here or in Windows): no backdrop.
        let backdrop = if self.engine.config().reduce_transparency || self.sys_look.2 { None } else { Some(self.mica.0) };
        let key = (dark, choice, pal.accent, pal.text, pal.glass, backdrop);
        if self.applied_theme != Some(key) {
            self.applied_theme = Some(key);
            ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
            theme::apply_style(ctx, &self.palette(ctx), dark);
            apply_glass(frame, self.shared.hwnd, dark, backdrop);
        }

        if let Some((seq, res)) = self.inbox.lock().take() {
            if seq == self.seq {
                let same_first = self.results.as_ref().and_then(|r| r.items.first().map(|i| i.path.clone()))
                    == res.items.first().map(|i| i.path.clone());
                self.sel = if same_first { self.sel.min(res.items.len().saturating_sub(1)) } else { 0 };
                if !same_first {
                    self.results_at = std::time::Instant::now();
                }
                self.results = Some(res);
                if cfg!(debug_assertions) && std::env::var("SCOVO_MARK").is_ok() && self.marked.is_empty() {
                    self.marked = (0..3).collect(); // development screenshots only
                }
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
        // Photos are matched by what they show, also in the background.
        {
            let v = self.engine.vision.clone();
            let n = v.generation.load(Ordering::Relaxed);
            if n != self.vision_generation {
                self.vision_generation = n;
                if !self.query.trim().is_empty() {
                    self.start_search();
                }
            }
            if v.is_busy() {
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            }
        }
        if self.shared.just_shown.load(Ordering::Relaxed) {
            // Each time it appears: phone size, centred, no preview.
            self.preview_open = cfg!(debug_assertions) && std::env::var("SCOVO_PREVIEW").is_ok();
            self.layout = Some(false);
            // Also with an empty box: the start page lists the files opened lately.
            self.start_search();
        }
        // Grow to the right for the preview, shrink back when it closes.
        let want = self.view == View::Search && self.preview_open && self.selected().is_some();
        if self.layout != Some(want) && self.shared.mode() != WinMode::Phone {
            // Half or full screen: the window keeps its place, the list makes room.
            self.layout = Some(want);
        }
        if self.layout != Some(want) {
            self.layout = Some(want);
            let base = self.shared.width();
            let w = if want { base * (1.0 + PREVIEW_RATIO) } else { base };
            if cfg!(windows) {
                let z = zoom();
                platform::place(self.shared.hwnd, w * z, WIN_H * z, false);
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(w, WIN_H)));
            }
        }

        // Hide when the user clicks elsewhere, like Spotlight.
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(false);
        let shown_at = self.shared.shown_at.load(Ordering::Relaxed);
        if self.was_focused && !focused && self.shared.mode() == WinMode::Phone && now_ms().saturating_sub(shown_at) > 400 && now_ms() > shown_at {
            self.shared.hide();
        }
        self.was_focused = focused;

        if indexing {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let p = self.palette(&ctx);
        // A .scovo list opened from Explorer, or dropped on the window.
        if self.shared.just_shown.load(Ordering::Relaxed) && self.pending_import.is_none() {
            self.pending_import = crate::folders::take_request();
        }
        let dropped: Option<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(crate::folders::EXT))));
        if let Some(f) = self.pending_import.take().or(dropped) {
            self.import_folders(&ctx, &f);
        }
        self.handle_keys(&ctx);
        // Set again below by the preview, if it shows text.
        self.pv_src = None;
        self.pv_body_now = None;
        // A short fade-in each time the window appears, unless Windows has animations off.
        let shown = self.shared.just_shown.load(Ordering::Relaxed);
        if shown && !self.fade_seen {
            self.shown_at = std::time::Instant::now();
            self.anim_off = platform::animations_off();
            self.sys_look = (platform::high_contrast(), platform::accent_color(), platform::transparency_off());
        }
        if shown && !self.fade_seen {
            self.closing = None;
        }
        self.fade_seen = shown;
        // Opening: fade in and grow from 96% (ease-out); closing: the reverse, quicker.
        let fade = if self.anim_off { 1.0 } else { (self.shown_at.elapsed().as_secs_f32() / 0.18).min(1.0) };
        let mut k = 1.0 - (1.0 - fade).powi(3);
        if let Some(t) = self.closing {
            let c = (t.elapsed().as_secs_f32() / 0.11).min(1.0);
            if c >= 1.0 {
                self.closing = None;
                self.shared.hide();
            }
            k = k.min(1.0 - c);
        }
        if k < 1.0 {
            ui.set_opacity(k.max(0.0));
            let s = 0.96 + 0.04 * k;
            let c = ui.max_rect().center();
            ctx.set_transform_layer(ui.layer_id(), egui::emath::TSTransform::new(c.to_vec2() * (1.0 - s), s));
            ctx.request_repaint();
        } else {
            ctx.set_transform_layer(ui.layer_id(), egui::emath::TSTransform::IDENTITY);
        }

        let whole = ui.max_rect();
        paint_backdrop(ui.painter(), whole, &p);
        let status = self.engine.status();
        let title = Rect::from_min_size(whole.min, vec2(whole.width(), TITLE_H));
        self.title_bar(ui, title, &p);
        let full = Rect::from_min_max(pos2(whole.left(), title.bottom()), whole.max);
        let mode = self.shared.mode();
        if self.pv_full.is_some() {
            self.full_preview(ui, full, &p);
            return;
        }

        // The phone-sized column on the left; the preview fills the rest.
        // On half or full screen the list takes the window, or 40% of it
        // with the preview open.
        let col_w = if mode == WinMode::Phone {
            (full.height() * self.shared.width() / HEIGHT).min(full.width())
        } else if self.layout == Some(true) {
            (full.width() * 0.4).clamp(MIN_WIDTH.min(full.width()), MAX_WIDTH.max(MIN_WIDTH)).min(full.width())
        } else {
            full.width()
        };
        let col = Rect::from_min_size(full.min, vec2(col_w, full.height()));
        // Drag either side to change the width; it is kept for next time.
        if self.layout != Some(true) && mode == WinMode::Phone {
            self.resize_handles(ui, col);
        }

        // ---------- header ----------
        let header = Rect::from_min_size(full.min, vec2(full.width(), HEADER_H));
        let drag = ui.interact(header, ui.scope_id().with("drag"), Sense::click_and_drag());
        if drag.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }

        // ---------- footer: status, credit, settings ----------
        let footer = Rect::from_min_max(pos2(col.left(), col.bottom() - FOOTER_H), col.max);
        let gear = Rect::from_center_size(pos2(footer.right() - 26.0, footer.center().y), vec2(30.0, 30.0));
        // "?" next to the gear: the keyboard shortcuts.
        let help = gear.translate(vec2(-34.0, 0.0));
        let help_resp = ui.interact(help, ui.scope_id().with("help"), Sense::click()).on_hover_text(tr("Scorciatoie da tastiera (F1)"));
        help_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Scorciatoie da tastiera (F1)")));
        if help_resp.hovered() || self.help_open {
            ui.painter().rect_filled(help, CornerRadius::same(8), if self.help_open { p.accent_soft } else { p.chip_hover });
        }
        ui.painter().text(help.center(), Align2::CENTER_CENTER, "?", FontId::new(16.0, theme::bold()), if self.help_open { p.text } else { p.text2 });
        if help_resp.clicked() {
            self.help_open = !self.help_open;
        }
        if self.help_open {
            self.help_window(&ctx, &p);
        }
        let gear_resp = ui.interact(gear, ui.scope_id().with("gear"), Sense::click()).on_hover_text(tr("Impostazioni"));
        gear_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Impostazioni")));
        let on = self.view == View::Settings;
        if gear_resp.clicked() {
            self.view = if on { View::Search } else { View::Settings };
            self.settings_tab = SETTINGS_HOME;
        }

        if self.view == View::Settings {
            let header = Rect::from_min_size(col.min, vec2(col.width(), HEADER_H));
            let sub = self.settings_tab != SETTINGS_HOME;
            // Back arrow, always there: from a page to the list of pages,
            // from the list back to the search. Esc, Alt+Left and the mouse
            // back button do the same.
            let back = Rect::from_center_size(pos2(header.left() + 28.0, header.center().y + 2.0), vec2(32.0, 32.0));
            let tip = if sub { tr("Torna alle impostazioni") } else { tr("Torna alla ricerca") };
            let resp = ui.interact(back, ui.scope_id().with("settings_back"), Sense::click()).on_hover_text(tip);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Indietro")));
            if resp.hovered() {
                ui.painter().rect_filled(back, CornerRadius::same(8), p.chip_hover);
            }
            let c = back.center() + vec2(-2.0, 0.0);
            ui.painter().line(vec![c + vec2(5.0, -8.0), c + vec2(-3.0, 0.0), c + vec2(5.0, 8.0)], Stroke::new(2.4, p.accent));
            let modal = self.bulk.is_some() || self.coll_edit.is_some() || self.cleanup.is_some() || self.pin_prompt.is_some() || self.shred_confirm.is_some();
            let key_back = !self.help_open
                && !modal
                && ctx.input_mut(|i| {
                    let esc = i.consume_key(Modifiers::NONE, Key::Escape);
                    let alt = i.consume_key(Modifiers::ALT, Key::ArrowLeft);
                    esc || alt || i.pointer.button_pressed(egui::PointerButton::Extra1)
                });
            if resp.clicked() || key_back {
                if sub {
                    self.settings_tab = SETTINGS_HOME;
                } else {
                    self.view = View::Search;
                }
            }
            let x = back.right() + 6.0;
            ui.painter().text(
                pos2(x, header.center().y + 2.0),
                Align2::LEFT_CENTER,
                settings_title(self.settings_tab),
                FontId::new(22.0, theme::bold()),
                p.text,
            );
            let body = Rect::from_min_max(pos2(col.left(), header.bottom()), pos2(col.right(), footer.top()));
            ui.painter().hline(col.x_range().shrink(1.0), body.top(), Stroke::new(1.0, p.line));
            self.settings_ui(ui, body.shrink2(vec2(18.0, 10.0)), &status, &p);
        } else {
            self.search_ui(ui, col, full, &status, &p);
        }

        ui.painter().hline(col.x_range().shrink(1.0), footer.top(), Stroke::new(1.0, p.line));
        let now = ctx.input(|i| i.time);
        let toast = self.toast.as_ref().filter(|(_, until)| *until > now).map(|(m, _)| m.clone());
        let content = self.engine.content.as_ref().filter(|c| c.is_busy()).map(|c| (c.done.load(Ordering::Relaxed), c.todo.load(Ordering::Relaxed)));
        if content.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        let credit_left = gear.left() - 42.0;
        if draw_footer(ui, footer, credit_left, &status, &p, toast.as_deref(), content) {
            // Ask once more for the instant index (one Windows prompt), then rebuild.
            platform::retry_fast_index();
            let _ = self.engine.update_config(|c| c.fast_index = true);
            let c = ctx.clone();
            self.engine.rebuild(move |_| c.request_repaint());
        }
        if gear_resp.hovered() || on {
            ui.painter().rect_filled(gear, CornerRadius::same(8), if on { p.accent_soft } else { p.chip_hover });
        }
        paint_gear(ui.painter(), gear.center(), if on { p.text } else { p.text2 });
        if let Some(t) = &toast {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
            // "… Ctrl+Z per annullare": the message itself is the undo button.
            if t.contains(tr("Ctrl+Z per annullare")) && crate::undo::can_undo() {
                let area = Rect::from_min_max(pos2(footer.left() + 10.0, footer.top() + 4.0), pos2(credit_left - 110.0, footer.bottom() - 4.0));
                let r = ui.interact(area, ui.scope_id().with("toast-undo"), Sense::click()).on_hover_text(tr("Clic per annullare")).on_hover_cursor(egui::CursorIcon::PointingHand);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Annulla")));
                if r.hovered() {
                    ui.painter().rect_filled(area, CornerRadius::same(6), p.chip);
                }
                if r.clicked() {
                    self.undo(&ctx);
                }
            }
        }
        self.ctrl_hints(ui, col, footer, &p);
        self.preview_menu(&ctx);
        self.copy_hook.lock().body = self.pv_body_now;
    }
}

/// The text a preview shows, to select or copy all of it.
#[derive(Clone)]
enum PvText {
    /// Text, code or Markdown.
    Text(Arc<crate::preview::Preview>),
    /// The sheet shown of a table.
    Table(Arc<crate::preview::Preview>, usize),
    /// Pages drawn as pictures (PDF, Office): the text is read from the file.
    File,
}

impl App {
    /// Puts the text inside a file (OCR for pictures) on the clipboard, read
    /// in the background.
    fn copy_file_text(&mut self, ctx: &egui::Context, path: &str) {
        let name = file_name(path).to_string();
        self.toast(ctx, format!("{} {name}…", tr("Lettura del testo di")));
        let (out, toast, c, path) = (self.copy_out.clone(), self.bg_toast.clone(), ctx.clone(), path.to_string());
        std::thread::spawn(move || {
            let msg = match file_text(&path) {
                Some(t) => {
                    let n = t.split_whitespace().count();
                    *out.lock() = Some(t);
                    format!("{name} · {} {} {}", tr("testo copiato"), thousands(n as u64), tr("parole"))
                }
                None => format!("{name}: {}", tr("nessun testo da copiare")),
            };
            *toast.lock() = Some(msg);
            c.request_repaint();
        });
    }

    /// All the text of the preview on the clipboard.
    fn copy_all_preview(&mut self, ctx: &egui::Context) {
        let Some((path, src)) = self.pv_src.clone() else { return };
        let text = match &src {
            PvText::Text(pv) => pv.text.clone(),
            PvText::Table(pv, sheet) => match &pv.rich {
                crate::rich::Rich::Tables(t) => t.get(*sheet).map(crate::copy::table_text),
                _ => None,
            },
            PvText::File => return self.copy_file_text(ctx, &path),
        };
        match text.filter(|t| !t.trim().is_empty()) {
            Some(t) => self.copy_preview_text(ctx, t),
            None => self.toast(ctx, tr("Nessun testo da copiare").to_string()),
        }
    }

    fn copy_preview_text(&mut self, ctx: &egui::Context, t: String) {
        let n = t.split_whitespace().count();
        ctx.copy_text(t);
        self.toast(ctx, format!("{} · {} {}", tr("Testo copiato"), thousands(n as u64), tr("parole")));
    }

    fn select_all_preview(&mut self, ctx: &egui::Context, path: String) {
        crate::copy::clear_selection(ctx);
        self.pv_all = Some(path);
        ctx.request_repaint();
    }

    /// Copying from the preview, before the other keys: Ctrl+A selects all
    /// its text (when the pointer or a selection is there), Ctrl+C copies the
    /// selection, Esc lets go of it; a right click opens the "Copia" menu.
    fn preview_copy_keys(&mut self, ctx: &egui::Context) {
        let Some(path) = self.pv_src.as_ref().map(|(p, _)| p.clone()).filter(|_| self.view == View::Search && self.preview_open) else {
            self.pv_all = None;
            self.pv_menu = None;
            self.copy_hook.lock().menu_at = None;
            return;
        };
        if self.pv_all.as_ref().is_some_and(|p| *p != path) {
            self.pv_all = None;
        }
        let at = self.copy_hook.lock().menu_at.take();
        if let Some(at) = at {
            let sel = if crate::copy::has_selection(ctx) { Some(self.copy_hook.lock().selected.clone()).filter(|t| !t.is_empty()) } else { None };
            self.pv_menu = Some((at, sel));
        }
        if self.pv_menu.is_some() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.pv_menu = None;
            }
        } else if ctx.input(|i| i.pointer.primary_pressed()) {
            self.pv_all = None;
        }
        let has_sel = crate::copy::has_selection(ctx);
        let over = ctx.pointer_hover_pos().zip(self.pv_body_now).is_some_and(|(p, r)| r.contains(p));
        if (over || has_sel || self.pv_all.is_some()) && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
            self.select_all_preview(ctx, path);
        }
        if self.pv_all.is_some() {
            let copy = ctx.input_mut(|i| {
                let hit = i.events.iter().any(|e| matches!(e, Event::Copy));
                i.events.retain(|e| !matches!(e, Event::Copy));
                hit
            });
            if copy {
                self.copy_all_preview(ctx);
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.pv_all = None;
            }
        } else if has_sel && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            crate::copy::clear_selection(ctx);
        }
    }

    /// The right-click menu over the preview text.
    fn preview_menu(&mut self, ctx: &egui::Context) {
        let Some((at, sel)) = self.pv_menu.clone() else { return };
        if self.pv_src.is_none() {
            self.pv_menu = None;
            return;
        }
        let all = self.pv_all.is_some();
        let mut pick = None;
        let shown = egui::Area::new(egui::Id::unique("pv-copy-menu")).order(egui::Order::Foreground).fixed_pos(at).constrain(true).show(ctx, |ui| {
            egui::Frame::menu(ui.style()).show(ui, |ui| {
                ui.set_min_width(200.0);
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                    let mut item = |ui: &mut egui::Ui, label: &str, keys: &str, on: bool, what: crate::copy::MenuPick| {
                        let b = egui::Button::new(label).shortcut_text(crate::i18n::keys(keys)).frame(false);
                        if ui.add_enabled(on, b).clicked() {
                            pick = Some(what);
                        }
                    };
                    item(ui, tr("Copia"), "Ctrl+C", sel.is_some() || all, crate::copy::MenuPick::Copy);
                    item(ui, tr("Seleziona tutto"), "Ctrl+A", true, crate::copy::MenuPick::SelectAll);
                    ui.separator();
                    item(ui, tr("Copia tutto il testo"), "", true, crate::copy::MenuPick::CopyAll);
                });
            });
        });
        let outside = ctx.input(|i| i.pointer.any_pressed()) && ctx.pointer_interact_pos().is_some_and(|p| !shown.response.rect.contains(p));
        if pick.is_some() || outside {
            self.pv_menu = None;
        }
        match pick {
            Some(crate::copy::MenuPick::Copy) if !all => {
                if let Some(t) = sel {
                    self.copy_preview_text(ctx, t);
                }
            }
            Some(crate::copy::MenuPick::Copy | crate::copy::MenuPick::CopyAll) => self.copy_all_preview(ctx),
            Some(crate::copy::MenuPick::SelectAll) => {
                if let Some((path, _)) = self.pv_src.clone() {
                    self.select_all_preview(ctx, path);
                }
            }
            None => {}
        }
    }

    fn search_ui(&mut self, ui: &mut egui::Ui, col: Rect, full: Rect, status: &Status, p: &Palette) {
        let ctx = ui.ctx().clone();
        let bg = self.bg_toast.lock().take();
        if let Some(m) = bg {
            self.toast(&ctx, m);
        }
        if let Some(t) = self.copy_out.lock().take() {
            ctx.copy_text(t);
        }
        self.palette_window(&ctx, p);
        self.timeline_window(&ctx, p);
        self.summary_window(&ctx, p);
        self.basket_window(&ctx, p);
        self.tag_editor(&ctx, p);
        self.bulk_window(&ctx, p);
        self.collection_editor(&ctx, p);
        self.cleanup_window(&ctx, p);
        self.privacy_windows(&ctx, p);
        let header = Rect::from_min_size(col.min, vec2(col.width(), HEADER_H));
        // Search field in a rounded glass capsule.
        let capsule = header.shrink2(vec2(14.0, 11.0)).translate(vec2(0.0, 3.0));
        ui.painter().rect_filled(capsule, CornerRadius::same(14), p.chip);
        paint_magnifier(ui.painter(), pos2(capsule.left() + 20.0, capsule.center().y), p.text2);
        let has_text = !self.query.is_empty();
        let input_rect = Rect::from_min_max(pos2(capsule.left() + 38.0, capsule.top() + 7.0), pos2(capsule.right() - if has_text { 104.0 } else { 40.0 }, capsule.bottom() - 5.0));
        // ▾ on the right: the searches made lately (Alt+Down).
        let arrow_r = Rect::from_center_size(pos2(capsule.right() - 22.0, capsule.center().y), vec2(28.0, 28.0));
        let arrow = ui.interact(arrow_r, ui.scope_id().with("search-history"), Sense::click()).on_hover_text(tr("Ricerche recenti (Alt+giù)"));
        arrow.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Ricerche recenti")));
        if arrow.hovered() || self.hist_open.is_some() {
            ui.painter().rect_filled(arrow_r, CornerRadius::same(8), if self.hist_open.is_some() { p.accent_soft } else { p.chip_hover });
        }
        {
            let c = arrow_r.center();
            let up = if self.hist_open.is_some() { -1.0 } else { 1.0 };
            let st = Stroke::new(1.8, if arrow.hovered() || self.hist_open.is_some() { p.text } else { p.text2 });
            ui.painter().line_segment([c + vec2(-5.0, -2.5 * up), c + vec2(0.0, 2.5 * up)], st);
            ui.painter().line_segment([c + vec2(0.0, 2.5 * up), c + vec2(5.0, -2.5 * up)], st);
        }
        let arrow_clicked = arrow.clicked();
        if arrow_clicked {
            self.hist_open = if self.hist_open.is_some() { None } else { Some(false) };
        }
        // Star: save or forget this search (Ctrl+S).
        let star_r = arrow_r.translate(vec2(-32.0, 0.0));
        // ×: empty the box (like Esc), back to the files opened lately.
        let mut cleared = false;
        if has_text {
            let x_r = star_r.translate(vec2(-32.0, 0.0));
            let x = ui.interact(x_r, ui.scope_id().with("clear-search"), Sense::click()).on_hover_text(tr("Cancella la ricerca"));
            x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Cancella la ricerca")));
            let c = x_r.center();
            if x.hovered() {
                ui.painter().circle_filled(c, 11.0, p.chip_hover);
            }
            let st = Stroke::new(1.8, if x.hovered() { p.text } else { p.text2 });
            ui.painter().line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], st);
            ui.painter().line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], st);
            if x.clicked() {
                cleared = true;
            }
        }
        if !self.query.trim().is_empty() {
            let star = ui.interact(star_r, ui.scope_id().with("star"), Sense::click());
            let on = crate::assist::is_saved(&self.query);
            if star.hovered() {
                ui.painter().rect_filled(star_r, CornerRadius::same(8), p.chip_hover);
            }
            paint_star(ui.painter(), star_r.center(), 8.0, on, if on { p.accent } else { p.text3 });
            if star.clicked() {
                let on = crate::assist::toggle_saved(&self.query);
                self.toast(&ctx, tr(if on { "Ricerca salvata" } else { "Ricerca rimossa dalle salvate" }).to_string());
            }
            if star.secondary_clicked() {
                self.toggle_watch(&ctx);
            }
            if crate::watched::is_watched(&self.query) {
                paint_bell(ui.painter(), star_r.center() + vec2(7.0, -7.0), 3.5, p.accent);
            }
            let _ = star.on_hover_text(tr("Salva questa ricerca (Ctrl+S) · clic destro: avvisami dei nuovi file"));
        }
        let edit = ui.put(
            input_rect,
            egui::TextEdit::singleline(&mut self.query)
                .id(egui::Id::unique("search-box"))
                .frame(egui::Frame::NONE)
                .font(FontId::proportional(19.0))
                .text_color(p.text)
                .hint_text(RichText::new(tr("Cerca file e cartelle")).color(p.text3).size(19.0))
                .desired_width(input_rect.width()),
        );
        if cleared {
            self.set_query(&ctx, "");
            edit.request_focus();
        }
        if self.shared.just_shown.swap(false, Ordering::Relaxed) {
            edit.request_focus();
            // Called from Explorer's "Cerca con Scovo qui": show that folder.
            if let Some(q) = crate::explorer::take_request() {
                self.set_query(&ctx, &q);
                self.list_mode = true;
            }
            select_all(&ctx, edit.id, &self.query);
        }
        // Not during the welcome: its folder box must keep the keyboard.
        let welcome = self.engine.config().autostart.is_none();
        if !edit.has_focus() && !welcome && self.renaming.is_none() && self.palette.is_none() && self.tag_edit.is_none() && self.pv_find.is_none() {
            edit.request_focus();
        }
        if edit.changed() {
            self.list_mode = false;
            self.preview_open = false;
            self.hist_open = None;
            self.typed_at = Some(ctx.input(|i| i.time));
            self.start_search();
        }
        // A search left in the box for two seconds goes into the history.
        if let Some(t) = self.typed_at {
            let idle = ctx.input(|i| i.time) - t;
            if idle >= 2.0 {
                self.typed_at = None;
                crate::assist::remember_typed(&self.query);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(2.0 - idle));
            }
        }
        let outer = full;
        let full = col;

        let mut top = header.bottom();
        let first_run = self.engine.config().autostart.is_none();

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

        // ---------- file type tiles: "Tutti" and every visible type ----------
        let labels = self.engine.config().tile_labels;
        let filters: Vec<u8> = self.engine.config().filters.iter().filter(|f| f.visible).map(|f| f.cat).collect();
        let tiles_h = tiles_height(col.width(), filters.len() + 1, labels);
        let tiles_rect = Rect::from_min_size(pos2(full.left(), top), vec2(col.width(), tiles_h));
        match draw_tiles(ui, tiles_rect, &filters, &self.cats, labels, p) {
            TileClick::All => self.click_chip(None, false),
            TileClick::Cat(c, ctrl) => self.click_chip(Some(c), ctrl),
            TileClick::None => {}
        }

        // ---------- filters read from the query, as removable labels ----------
        if self.chip_cache.0 != self.query {
            self.chip_cache = (self.query.clone(), crate::query::chips(&self.query));
        }
        let mut below_tiles = tiles_rect.bottom();
        if !self.chip_cache.1.is_empty() {
            let row = Rect::from_min_size(pos2(full.left() + 14.0, tiles_rect.bottom()), vec2(full.width() - 28.0, CHIPS_H));
            below_tiles = row.bottom();
            let mut child = ui.new_child(UiBuilder::new().max_rect(row).layout(egui::Layout::left_to_right(egui::Align::Center)));
            let mut remove = None;
            egui::ScrollArea::horizontal().id_salt("query-chips").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(&mut child, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for c in &self.chip_cache.1 {
                        let b = ui
                            .add(egui::Button::new(RichText::new(format!("{}   ×", c.label)).size(12.5).color(p.text)).fill(p.accent_soft).corner_radius(CornerRadius::same(11)).min_size(vec2(0.0, 22.0)))
                            .on_hover_text(tr("Togli questo filtro"));
                        if b.clicked() {
                            remove = Some(c.without.clone());
                        }
                    }
                });
            });
            if let Some(q) = remove {
                self.set_query(&ctx, &q);
            }
        }

        // ---------- count and sort ----------
        let sort_rect = Rect::from_min_size(pos2(full.left(), below_tiles), vec2(full.width(), SORT_H));
        ui.painter().hline(full.x_range().shrink(14.0), sort_rect.top(), Stroke::new(1.0, p.line));
        let cfg = self.engine.config();
        let meta = if self.marked.len() > 1 {
            format!("{} {} · {}", self.marked.len(), tr("selezionati"), tr("tasto destro per le azioni"))
        } else {
            meta_text(self.results.as_ref(), &self.query, &self.cats)
        };
        // One line, cut with "…" before the sort button; the full text on hover.
        let max_w = sort_rect.width() * 0.6;
        let mut job = LayoutJob::simple(meta.clone(), FontId::proportional(13.0), p.text3, max_w);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let g = ui.painter().layout_job(job);
        let meta_rect = Rect::from_min_size(pos2(sort_rect.left() + 18.0, sort_rect.center().y - g.size().y / 2.0), g.size());
        let cut = g.elided;
        ui.painter().galley(meta_rect.min, g, p.text3);
        if cut {
            ui.interact(meta_rect, ui.scope_id().with("meta-tip"), Sense::hover()).on_hover_text(meta);
        }
        let images = self.results.as_ref().is_some_and(|r| r.items.iter().take(200).any(|i| matches!(i.cat, crate::category::IMAGE | crate::category::VIDEO)));
        if let Some(click) = draw_sort_menu(ui, sort_rect, &cfg, p, images) {
            match click {
                BarClick::Grid => {
                    let _ = self.engine.update_config(|c| c.grid = !c.grid);
                }
                BarClick::Sort(key) => self.set_sort(key),
                BarClick::Group => {
                    let _ = self.engine.update_config(|c| c.group = !c.group);
                    self.start_search();
                }
            }
        }

        // ---------- results ----------
        let mut list_rect = Rect::from_min_max(pos2(full.left() + 6.0, sort_rect.bottom() + 2.0), pos2(full.right() - 4.0, full.bottom() - FOOTER_H - 2.0));
        // ---------- calculator and commands ----------
        let quick = self.quick_answer();
        let mut run = None;
        for (k, q) in quick.iter().enumerate() {
            let r = Rect::from_min_size(list_rect.min + vec2(8.0, 4.0), vec2(list_rect.width() - 16.0, 44.0));
            let resp = ui.interact(r, ui.scope_id().with(("quick", k)), Sense::click());
            ui.painter().rect_filled(r, CornerRadius::same(10), if resp.hovered() { p.accent_soft } else { p.chip });
            let (title, sub) = match q {
                Quick::Calc(v) => (format!("= {v}"), tr("Invio o clic per copiare il risultato")),
                Quick::Cmd(c) => (
                    if crate::i18n::is_english() { c.label_en } else { c.label_it }.to_string(),
                    if c.target.starts_with("scovo:") { tr("Strumento di Scovo: clic per avviare") } else { tr("Comando di Windows: clic per aprire") },
                ),
            };
            ui.painter().text(pos2(r.left() + 14.0, r.top() + 15.0), Align2::LEFT_CENTER, title, FontId::new(15.0, theme::bold()), p.text);
            ui.painter().text(pos2(r.left() + 14.0, r.bottom() - 11.0), Align2::LEFT_CENTER, sub, FontId::proportional(12.5), p.text3);
            if resp.clicked() {
                run = Some(k);
            }
            list_rect.min.y = r.bottom() + 2.0;
        }
        if let Some(k) = run {
            self.run_quick(&ctx, k);
        }
        // ---------- actions for several picked results ----------
        if self.marked.len() > 1 {
            let bar = Rect::from_min_max(pos2(list_rect.left() + 6.0, list_rect.bottom() - 46.0), pos2(list_rect.right() - 6.0, list_rect.bottom() - 4.0));
            list_rect.max.y = bar.top() - 2.0;
            ui.painter().rect_filled(bar, CornerRadius::same(12), p.menu);
            ui.painter().rect_stroke(bar, CornerRadius::same(12), Stroke::new(1.0, p.accent.gamma_multiply(0.6)), StrokeKind::Inside);
            let mut child = ui.new_child(UiBuilder::new().max_rect(bar.shrink2(vec2(10.0, 6.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
            child.spacing_mut().item_spacing.x = 4.0;
            child.label(RichText::new(format!("{}", self.marked.len())).strong().color(p.accent));
            let mut act = None;
            let mut buttons = vec![
                (tr("Copia"), RowAction::CopyFile),
                (tr("Taglia"), RowAction::CutFile),
                (tr("Sposta in…"), RowAction::MoveTo),
                (tr("ZIP"), RowAction::Zip),
                (tr("Cestino"), RowAction::Recycle),
            ];
            if self.marked.len() == 2 {
                buttons.push((tr("Confronta"), RowAction::Compare));
            }
            // What does not fit before "…" and "×" goes into the "…" menu:
            // in a narrow window the last buttons slid under them.
            let font = egui::TextStyle::Button.resolve(child.style());
            let pad = 2.0 * child.spacing().button_padding.x + child.spacing().item_spacing.x;
            let mut room = child.available_width() - 64.0;
            let mut overflow = Vec::new();
            for (label, a) in buttons {
                let w = child.painter().layout_no_wrap(label.to_string(), font.clone(), p.text).size().x + pad;
                if w > room || !overflow.is_empty() {
                    overflow.push((label, a));
                    continue;
                }
                room -= w;
                let mut b = child.button(label);
                if matches!(a, RowAction::Compare) {
                    b = b.on_hover_text(tr("Mostra le differenze tra i due file"));
                }
                if b.clicked() {
                    act = Some(a);
                }
            }
            child.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("×").on_hover_text(tr("Annulla la selezione (Esc)")).clicked() {
                    self.marked.clear();
                }
                ui.menu_button("…", |ui| {
                    for (label, a) in overflow.drain(..) {
                        if ui.button(label).clicked() {
                            act = Some(a);
                            ui.close();
                        }
                    }
                    for (label, a) in [
                        (tr("Copia in…"), RowAction::CopyTo),
                        (tr("Aggiungi ai preferiti"), RowAction::Favorite),
                        (tr("Etichette…"), RowAction::Tags),
                    ] {
                        if ui.button(label).clicked() {
                            act = Some(a);
                            ui.close();
                        }
                    }
                });
            });
            if let Some(a) = act {
                self.act(&ctx, a);
            }
        }
        if self.preview_open && (self.selected().is_some() || self.diff.is_some()) {
            let pane = Rect::from_min_max(pos2(full.right(), outer.top()), outer.max);
            if pane.width() > 120.0 {
                ui.painter().vline(full.right(), outer.y_range().shrink(14.0), Stroke::new(1.0, p.line));
                self.preview_pane(ui, pane.shrink2(vec2(14.0, 12.0)), p);
            }
        }
        // Private folders locked: say how many results are behind the lock.
        let hidden = self.results.as_ref().map(|r| r.hidden).unwrap_or(0);
        if hidden > 0 {
            let strip = Rect::from_min_size(list_rect.min + vec2(6.0, 2.0), vec2(list_rect.width() - 16.0, 30.0));
            list_rect.min.y += 36.0;
            let r = ui.interact(strip, ui.scope_id().with("unlock-strip"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let label = format!("{hidden} {} · {}", tr("risultati in cartelle private"), tr("Sblocca (Ctrl+L)"));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
            ui.painter().rect_filled(strip, CornerRadius::same(9), if r.hovered() { p.chip_hover } else { p.chip });
            paint_lock(ui.painter(), pos2(strip.left() + 16.0, strip.center().y), p.text2);
            ui.painter().text(pos2(strip.left() + 30.0, strip.center().y), Align2::LEFT_CENTER, label, FontId::proportional(13.0), p.text2);
            if r.clicked() {
                self.unlock_private();
            }
        }
        // Called from an Open/Save window: say where Enter will send the result.
        let dialog = self.shared.dialog.lock().clone();
        if let Some((_, title)) = &dialog {
            let strip = Rect::from_min_size(list_rect.min + vec2(6.0, 2.0), vec2(list_rect.width() - 16.0, 30.0));
            list_rect.min.y += 36.0;
            ui.painter().rect_filled(strip, CornerRadius::same(9), p.accent_soft);
            let title = if title.is_empty() { tr("Apri/Salva").to_string() } else { title.clone() };
            let mut job = LayoutJob::simple_singleline(format!("{} «{title}»", tr("Invio porta la cartella nella finestra")), FontId::proportional(13.0), p.text);
            job.wrap = egui::text::TextWrapping::truncate_at_width(strip.width() - 50.0);
            let g = ui.painter().layout_job(job);
            ui.painter().galley(pos2(strip.left() + 12.0, strip.center().y - g.size().y / 2.0), g, p.text);
            let x = Rect::from_center_size(pos2(strip.right() - 16.0, strip.center().y), vec2(22.0, 22.0));
            let xr = ui.interact(x, ui.scope_id().with("dialog-x"), Sense::click()).on_hover_text(tr("Apri i file come al solito"));
            ui.painter().text(x.center(), Align2::CENTER_CENTER, "×", FontId::proportional(16.0), if xr.hovered() { p.text } else { p.text2 });
            if xr.clicked() {
                *self.shared.dialog.lock() = None;
            }
        }
        // ---------- new files for watched searches ----------
        let news = crate::watched::news();
        if !crate::watched::list().is_empty() {
            // News arrive from the background check: look again now and then.
            ctx.request_repaint_after(std::time::Duration::from_secs(10));
        }
        if let Some((q, paths)) = news.first() {
            let strip = Rect::from_min_size(list_rect.min + vec2(6.0, 2.0), vec2(list_rect.width() - 16.0, 30.0));
            list_rect.min.y += 36.0;
            ui.painter().rect_filled(strip, CornerRadius::same(9), p.accent_soft);
            paint_bell(ui.painter(), pos2(strip.left() + 16.0, strip.center().y), 5.5, p.accent);
            let n = paths.len();
            let more = if news.len() > 1 { format!(" · +{}", news.len() - 1) } else { String::new() };
            let text = format!("{n} {} «{q}»{more}", tr(if n == 1 { "file nuovo per" } else { "file nuovi per" }));
            let mut job = LayoutJob::simple_singleline(text, FontId::proportional(13.0), p.text);
            job.wrap = egui::text::TextWrapping::truncate_at_width(strip.width() - 70.0);
            let g = ui.painter().layout_job(job);
            ui.painter().galley(pos2(strip.left() + 30.0, strip.center().y - g.size().y / 2.0), g, p.text);
            let body = Rect::from_min_max(strip.min, pos2(strip.right() - 30.0, strip.bottom()));
            let open = ui.interact(body, ui.scope_id().with("news"), Sense::click()).on_hover_text(tr("Mostra i file nuovi"));
            let x = Rect::from_center_size(pos2(strip.right() - 16.0, strip.center().y), vec2(22.0, 22.0));
            let xr = ui.interact(x, ui.scope_id().with("news-x"), Sense::click()).on_hover_text(tr("Ho visto"));
            ui.painter().text(x.center(), Align2::CENTER_CENTER, "×", FontId::proportional(16.0), if xr.hovered() { p.text } else { p.text2 });
            if xr.clicked() {
                crate::watched::clear_news(q);
            }
            if open.clicked() {
                crate::watched::clear_news(q);
                let q = q.clone();
                self.set_query(&ctx, &q);
            }
        }
        let terms = highlight_terms(&self.query);
        let mut action: Option<(usize, RowAction)> = None;
        let mut sort_click: Option<SortKey> = None;
        let have_items = self.results.as_ref().is_some_and(|r| !r.items.is_empty());
        // ---------- temporary basket ----------
        if !self.basket.is_empty() {
            let strip = Rect::from_min_max(pos2(list_rect.left() + 6.0, list_rect.bottom() - 34.0), pos2(list_rect.right() - 10.0, list_rect.bottom() - 4.0));
            list_rect.max.y = strip.top() - 2.0;
            ui.painter().rect_filled(strip, CornerRadius::same(9), p.accent_soft);
            let mut child = ui.new_child(UiBuilder::new().max_rect(strip.shrink2(vec2(10.0, 3.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
            let n = self.basket.len();
            let label = format!("{n} {}", tr("file nella raccolta temporanea"));
            if child.add(egui::Label::new(RichText::new(label).size(13.0).color(p.text)).sense(Sense::click())).on_hover_text(tr("Mostra l'elenco")).clicked() {
                self.basket_list = true;
            }
            let mut pick = None;
            child.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(egui::Button::new("×").frame(false)).on_hover_text(tr("Svuota la raccolta temporanea")).clicked() {
                    self.basket.clear();
                }
                ui.menu_button(tr("Azioni"), |ui| {
                    ui.set_min_width(190.0);
                    let acts: [(&str, RowMaker); 6] = [
                        ("Copia file", || RowAction::CopyFile),
                        ("Taglia file", || RowAction::CutFile),
                        ("Copia in…", || RowAction::CopyTo),
                        ("Sposta in…", || RowAction::MoveTo),
                        ("Comprimi in ZIP", || RowAction::Zip),
                        ("Etichette…", || RowAction::Tags),
                    ];
                    for (label, f) in acts {
                        if ui.button(tr(label)).clicked() {
                            pick = Some(f());
                            ui.close();
                        }
                    }
                    if self.basket.len() == 2 && ui.button(tr("Confronta i due file")).clicked() {
                        pick = Some(RowAction::Compare);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(tr("Mostra l'elenco")).clicked() {
                        self.basket_list = true;
                        ui.close();
                    }
                });
            });
            if let Some(a) = pick {
                self.act_on = Some(self.basket.clone());
                self.act(&ctx, a);
            }
        }
        // ---------- the keys that help right now ----------
        if have_items && self.marked.len() <= 1 && cfg.key_bar {
            let bar = Rect::from_min_max(pos2(list_rect.left() + 12.0, list_rect.bottom() - KEYBAR_H), pos2(list_rect.right() - 8.0, list_rect.bottom()));
            list_rect.max.y = bar.top();
            let keys: &[(&str, &str)] = if self.preview_open {
                &[("Esc", "chiudi anteprima"), ("Frecce", "file"), ("F3", "parola successiva"), ("Invio", "apri")]
            } else if self.list_mode {
                &[("Invio", "apri"), ("Spazio", "anteprima"), ("Destra", "entra"), ("Sinistra", "esci"), ("Ctrl+Invio", "cartella"), ("F2", "rinomina")]
            } else {
                &[("Frecce", "scegli"), ("Invio", "apri il primo"), ("Tab", "filtro"), ("F1", "guida")]
            };
            let mut job = LayoutJob::default();
            for (k, (key, what)) in keys.iter().enumerate() {
                if k > 0 {
                    job.append("   ", 0.0, TextFormat::simple(FontId::proportional(11.5), p.text3));
                }
                job.append(&crate::i18n::keys(key), 0.0, TextFormat::simple(FontId::new(11.5, theme::bold()), p.text2));
                job.append(&format!(" {}", tr(what)), 0.0, TextFormat::simple(FontId::proportional(11.5), p.text3));
            }
            job.wrap = egui::text::TextWrapping::truncate_at_width(bar.width());
            let g = ui.painter().layout_job(job);
            ui.painter().galley(pos2(bar.left(), bar.center().y - g.size().y / 2.0), g, p.text3);
        }
        if have_items {
            let res = self.results.as_ref().unwrap();
            let mut child = ui.new_child(UiBuilder::new().max_rect(list_rect));
            let sel = self.sel;
            let scroll = std::mem::take(&mut self.scroll_to_sel);
            let grouped = cfg.group && !(self.query.trim().is_empty() && self.cats.is_empty());
            let fuzzy = res.fuzzy;
            let exact = res.exact;
            let mut renaming = self.renaming.take();
            let marked = self.marked.clone();
            let tags = crate::tags::get();
            let offline = self.engine.offline_roots();
            let basket = self.basket.clone();
            // New results ease in instead of popping.
            let t = if self.anim_off { 1.0 } else { (self.results_at.elapsed().as_secs_f32() / 0.12).min(1.0) };
            if t < 1.0 {
                child.multiply_opacity(0.4 + 0.6 * t);
                ctx.request_repaint();
            }
            let grid = cfg.grid && res.items.iter().take(200).any(|i| matches!(i.cat, crate::category::IMAGE | crate::category::VIDEO));
            let thumbs = &self.thumbs;
            let mut grid_cols = 0;
            if grid {
                egui::ScrollArea::vertical().auto_shrink(false).show(&mut child, |ui| {
                    let w = ui.available_width() - 6.0;
                    let cols = ((w / 130.0).floor() as usize).max(2);
                    let tile = (w - (cols as f32 - 1.0) * 6.0) / cols as f32;
                    grid_cols = cols;
                    for (row, chunk) in res.items.chunks(cols).enumerate() {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            for (k, it) in chunk.iter().enumerate() {
                                let i = row * cols + k;
                                let look = RowLook { marked: marked.contains(&i), tags: tags.of(&it.path), compact: false, offline: is_under(&offline, &it.path), in_basket: basket.contains(&it.path) };
                                if let Some(a) = draw_tile(ui, it, tile, i == sel, scroll && i == sel, &look, thumbs, p) {
                                    action = Some((i, a));
                                }
                            }
                        });
                        ui.add_space(2.0);
                    }
                });
            } else {
            // Wide window: Explorer-like columns, with sortable headings.
            let cols = (cfg.columns && list_rect.width() >= COLUMNS_MIN_W).then(|| Cols::new(list_rect.width() - 12.0));
            if let Some(c) = &cols {
                let head = Rect::from_min_size(child.cursor().min, vec2(list_rect.width() - 12.0, 24.0));
                child.advance_cursor_after_rect(head);
                let x0 = head.left();
                for (label, x, key) in [
                    (tr("Nome"), x0 + 8.0, Some(SortKey::Name)),
                    (tr("Cartella"), x0 + c.folder, None),
                    (tr("Modificato"), x0 + c.date, Some(SortKey::Modified)),
                    (tr("Dimensione"), x0 + c.size, Some(SortKey::Size)),
                    (tr("Tipo"), x0 + c.kind, Some(SortKey::Type)),
                ] {
                    let on = key.is_some_and(|k| k == cfg.sort.key);
                    let text = if on { format!("{label} {}", if cfg.sort.descending { "▾" } else { "▴" }) } else { label.to_string() };
                    let g = child.painter().layout_no_wrap(text, FontId::new(12.0, theme::bold()), if on { p.text } else { p.text3 });
                    let r = Rect::from_min_size(pos2(x, head.center().y - g.size().y / 2.0), g.size()).expand(3.0);
                    if let Some(k) = key {
                        let resp = child.interact(r, child.scope_id().with(("col", label)), Sense::click()).on_hover_text(tr("Clic per ordinare"));
                        if resp.hovered() {
                            child.painter().rect_filled(r, CornerRadius::same(4), p.chip_hover);
                        }
                        if resp.clicked() {
                            sort_click = Some(k);
                        }
                    }
                    child.painter().galley(r.min + vec2(3.0, 3.0), g, p.text3);
                }
                child.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0, p.line));
            }
            egui::ScrollArea::vertical().auto_shrink(false).show(&mut child, |ui| {
                if fuzzy {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), GROUP_H), Sense::hover());
                    ui.painter().text(pos2(r.left() + 10.0, r.center().y), Align2::LEFT_CENTER, if exact == 0 { tr("Nessuna corrispondenza esatta: risultati simili") } else { tr("Inclusi nomi simili (errori di battitura)") }, FontId::proportional(13.0), p.busy);
                }
                let mut last_group: Option<Group> = None;
                for (i, it) in res.items.iter().enumerate() {
                    if grouped && last_group != Some(it.group) {
                        last_group = Some(it.group);
                        let count = res.group_counts[it.group as usize];
                        draw_group_header(ui, it.group, count, p);
                    }
                    let rename = renaming.as_mut().filter(|(ri, _)| *ri == i).map(|(_, s)| s);
                    let look = RowLook { marked: marked.contains(&i), tags: tags.of(&it.path), compact: cfg.compact, offline: is_under(&offline, &it.path), in_basket: basket.contains(&it.path) };
                    let a = match &cols {
                        Some(c) => draw_row_cols(ui, it, i == sel, scroll && i == sel, &terms, p, rename, &look, c),
                        None => draw_row(ui, it, i == sel, scroll && i == sel, &terms, p, rename, &look),
                    };
                    if let Some(a) = a {
                        action = Some((i, a));
                    }
                }
            });
            }
            self.renaming = renaming;
            self.grid_cols = grid_cols;
            if let Some(k) = sort_click {
                self.set_sort(k);
            }
        } else {
            let (title, sub) = empty_text(&self.query, &self.cats, status, self.results.as_ref());
            let c = pos2(full.center().x, list_rect.top() + 90.0);
            ui.painter().text(c, Align2::CENTER_CENTER, title, FontId::new(15.5, theme::bold()), p.text2);
            let mut job = LayoutJob::simple(sub, FontId::proportional(12.5), p.text3, list_rect.width() - 40.0);
            job.halign = egui::Align::Center;
            let g = ui.painter().layout_job(job);
            ui.painter().galley(pos2(c.x, c.y + 18.0), g, p.text3);
            let mut y = c.y + 52.0;
            if let Some(r) = &self.results {
                for e in &r.errors {
                    ui.painter().text(pos2(c.x, y), Align2::CENTER_CENTER, e, FontId::proportional(13.0), p.busy);
                    y += 18.0;
                }
            }
            // Nothing found: offer the ways to widen the search.
            if self.results.as_ref().is_some_and(|r| r.items.is_empty()) && !self.query.trim().is_empty() {
                let cfg = self.engine.config();
                let mut offers: Vec<(String, u8)> = Vec::new();
                // Each filter that was read from the query can go on its own.
                for (k, c) in self.chip_cache.1.iter().enumerate().take(3) {
                    offers.push((format!("{} «{}»", tr("Togli"), c.label), 10 + k as u8));
                }
                if !self.cats.is_empty() {
                    offers.push((tr("Togli il filtro per tipo").to_string(), 0));
                }
                // A word of the query names an excluded folder.
                let low = self.query.to_lowercase();
                for (k, x) in cfg.exclude.iter().enumerate().take(20) {
                    let name = x.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(x).to_lowercase();
                    if name.len() > 2 && low.split_whitespace().any(|w| w.trim_matches('"') == name || low.contains(&x.to_lowercase())) {
                        offers.push((format!("{} «{}» ({})", tr("Cerca anche in"), x, tr("ora esclusa")), 20 + k as u8));
                        break;
                    }
                }
                if !cfg.content {
                    offers.push((tr("Cerca anche dentro i file").to_string(), 1));
                }
                if !cfg.all_drives {
                    offers.push((tr("Cerca in tutti i dischi").to_string(), 2));
                }
                if self.query.contains(':') && self.chip_cache.1.len() > 1 {
                    offers.push((tr("Cerca solo le parole, senza filtri").to_string(), 3));
                }
                let mut pick = None;
                for (k, (label, what)) in offers.iter().enumerate() {
                    let r = Rect::from_center_size(pos2(c.x, y + 12.0 + 40.0 * k as f32), vec2((list_rect.width() - 40.0).min(320.0), 32.0));
                    let resp = ui.interact(r, ui.scope_id().with(("offer", k)), Sense::click());
                    ui.painter().rect_filled(r, CornerRadius::same(10), if resp.hovered() { p.accent_soft } else { p.chip });
                    let mut job = LayoutJob::simple_singleline(label.clone(), FontId::proportional(13.5), p.text);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 16.0);
                    let g = ui.painter().layout_job(job);
                    ui.painter().galley(r.center() - g.size() / 2.0, g, p.text);
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
                    if resp.clicked() {
                        pick = Some(*what);
                    }
                }
                match pick {
                    Some(0) => {
                        self.cats.clear();
                        self.start_search();
                    }
                    Some(1) => {
                        let _ = self.engine.update_config(|c| c.content = true);
                        self.start_search();
                    }
                    Some(2) => {
                        let _ = self.engine.update_config(|c| c.all_drives = true);
                        self.start_search();
                    }
                    Some(3) => {
                        let plain: Vec<&str> = self.query.split_whitespace().filter(|w| !w.contains(':')).collect();
                        let q = plain.join(" ");
                        self.set_query(&ctx, &q);
                    }
                    Some(k @ 10..=19) => {
                        if let Some(c) = self.chip_cache.1.get((k - 10) as usize) {
                            let q = c.without.clone();
                            self.set_query(&ctx, &q);
                        }
                    }
                    Some(k @ 20..) => {
                        let i = (k - 20) as usize;
                        let _ = self.engine.update_config(|c| {
                            if i < c.exclude.len() {
                                c.exclude.remove(i);
                            }
                        });
                        let c2 = ctx.clone();
                        self.engine.rebuild(move |_| c2.request_repaint());
                    }
                    _ => {}
                }
            }
        }
        // ---------- welcome, first run only ----------
        if first_run {
            self.welcome(ui, outer, p);
            return;
        }
        // ---------- suggestions under the search box ----------
        // Hidden once the user moves into the results or opens a preview.
        if self.hist_open.is_some() {
            self.history_menu(&ctx, capsule, arrow_clicked, p);
        }
        let sugg = if !self.list_mode && !self.preview_open && self.hist_open.is_none() { self.suggestions() } else { Vec::new() };
        if !sugg.is_empty() {
            let mut picked = None;
            egui::Area::new(egui::Id::unique("suggestions"))
                .order(egui::Order::Foreground)
                .fixed_pos(pos2(capsule.left() + 6.0, capsule.bottom() + 4.0))
                .show(&ctx, |ui| {
                    egui::Frame::new().fill(p.menu).corner_radius(CornerRadius::same(10)).stroke(Stroke::new(1.0, p.line)).inner_margin(6.0).show(ui, |ui| {
                        ui.set_width(capsule.width() - 12.0);
                        for (k, sg) in sugg.iter().enumerate() {
                            let text = RichText::new(&sg.label).size(13.5).color(p.text);
                            let b = ui.add(egui::Button::new(text).frame(false).shortcut_text(if k == 0 { "Tab" } else { "" }).min_size(vec2(ui.available_width(), 26.0)));
                            if b.clicked() {
                                picked = Some(sg.query.clone());
                            }
                        }
                    });
                });
            if let Some(q) = picked {
                self.accept_suggestion(&ctx, &q);
            }
        }

        if let Some((i, a)) = action {
            if self.renaming.as_ref().is_some_and(|(ri, _)| *ri != i) {
                self.finish_rename(&ctx);
            }
            if matches!(a, RowAction::Select) {
                let m = ctx.input(|inp| inp.modifiers);
                if m.command {
                    // Ctrl+click: add or remove from the selection.
                    if self.marked.is_empty() && self.sel != i && self.results.as_ref().is_some_and(|r| self.sel < r.items.len()) {
                        self.marked.insert(self.sel);
                    }
                    if !self.marked.remove(&i) {
                        self.marked.insert(i);
                    }
                } else if m.shift {
                    let (a, b) = (self.sel.min(i), self.sel.max(i));
                    self.marked = (a..=b).collect();
                } else {
                    self.marked.clear();
                }
                // One click: show it on the right.
                if self.sel != i {
                    self.zoom = 1.0;
                }
                self.preview_open = self.marked.len() <= 1;
                self.diff = None;
            } else if !self.marked.is_empty() && !self.marked.contains(&i) {
                // Right-click on an unmarked row acts on that row only.
                self.marked.clear();
            }
            self.sel = i;
            // Double click while called from an Open/Save window: send it there.
            let a = if matches!(a, RowAction::Open) && self.shared.dialog.lock().is_some() { RowAction::ToDialog } else { a };
            self.act(&ctx, a);
        }
    }

    /// The ▾ menu under the search box: the last 10 searches, or up to 100.
    fn history_menu(&mut self, ctx: &egui::Context, capsule: Rect, arrow_clicked: bool, p: &Palette) {
        let all = self.hist_open == Some(true);
        let history = crate::assist::history();
        let shown = if all { history.len() } else { history.len().min(HISTORY_SHORT) };
        let mut picked = None;
        let mut forget = None;
        let (mut clear, mut toggle_all) = (false, false);
        let area = egui::Area::new(egui::Id::unique("search-history-menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(capsule.left() + 6.0, capsule.bottom() + 4.0))
            .show(ctx, |ui| {
                egui::Frame::new().fill(p.menu).corner_radius(CornerRadius::same(10)).stroke(Stroke::new(1.0, p.line)).inner_margin(6.0).show(ui, |ui| {
                    let w = capsule.width() - 12.0;
                    ui.set_width(w);
                    ui.horizontal(|ui| {
                        let title = if all { format!("{} ({})", tr("Ricerche recenti"), history.len()) } else { tr("Ricerche recenti").to_string() };
                        ui.label(RichText::new(title).size(12.5).color(p.text3));
                        if !history.is_empty() {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.add(egui::Button::new(RichText::new(tr("Cancella cronologia")).size(12.0).color(p.text3)).frame(false)).clicked() {
                                    clear = true;
                                }
                            });
                        }
                    });
                    if history.is_empty() {
                        ui.add_space(4.0);
                        ui.label(RichText::new(tr("Nessuna ricerca recente")).size(13.5).color(p.text2));
                        ui.add_space(4.0);
                        return;
                    }
                    let mut rows = |ui: &mut egui::Ui| {
                        for h in history.iter().take(shown) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                let b = ui.add(
                                    egui::Button::new(RichText::new(h).size(13.5).color(p.text))
                                        .frame(false)
                                        .truncate()
                                        .min_size(vec2(ui.available_width() - 26.0, 26.0)),
                                );
                                if b.clicked() {
                                    picked = Some(h.clone());
                                }
                                let x = ui.add(egui::Button::new(RichText::new("×").size(14.0).color(p.text3)).frame(false).min_size(vec2(24.0, 26.0))).on_hover_text(tr("Togli dalla cronologia"));
                                if x.clicked() {
                                    forget = Some(h.clone());
                                }
                            });
                        }
                    };
                    if all {
                        egui::ScrollArea::vertical().id_salt("search-history-all").max_height(380.0).auto_shrink([false, true]).show(ui, |ui| rows(ui));
                    } else {
                        rows(ui);
                    }
                    if history.len() > HISTORY_SHORT {
                        ui.separator();
                        let label = if all { tr("Mostra solo le ultime 10").to_string() } else { format!("{} ({})", tr("Mostra tutte"), history.len()) };
                        if ui.add(egui::Button::new(RichText::new(label).size(13.0).color(p.accent)).frame(false).min_size(vec2(ui.available_width(), 24.0))).clicked() {
                            toggle_all = true;
                        }
                    }
                });
            });
        if area.response.clicked_elsewhere() && !arrow_clicked {
            self.hist_open = None;
        }
        if toggle_all {
            self.hist_open = Some(!all);
        }
        if clear {
            crate::assist::clear_history();
        }
        if let Some(h) = forget {
            crate::assist::forget(&h);
        }
        if let Some(q) = picked {
            self.hist_open = None;
            self.typed_at = None;
            self.set_query(ctx, &q);
            self.sugg_off = Some(q);
        }
    }

    /// Textures for the selected item's preview, created once per item.
    fn preview_textures(&mut self, ctx: &egui::Context, path: &str) -> (Vec<egui::TextureHandle>, Option<Arc<crate::preview::Preview>>) {
        let Some(pv) = self.previewer.get(path, false) else {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
            return (Vec::new(), None);
        };
        // Keyed by the preview itself: a PDF's first page is replaced by
        // all its pages once they are ready.
        let id = Arc::as_ptr(&pv) as usize;
        if let Some((p, t)) = &self.preview_tex {
            if *p == id {
                return (t.clone(), Some(pv));
            }
        }
        let opts = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
        let tex: Vec<egui::TextureHandle> = pv.pages.iter().enumerate().map(|(i, img)| crate::preview::load_texture(ctx, format!("preview{i}"), img.clone(), opts)).collect();
        self.preview_tex = Some((id, tex.clone()));
        (tex, Some(pv))
    }

    /// The preview on the right: the file name, then the document itself,
    /// scrollable, zoomable with Ctrl+wheel or the buttons.
    fn preview_pane(&mut self, ui: &mut egui::Ui, r: Rect, p: &Palette) {
        let ctx = ui.ctx().clone();
        if self.diff.is_some() {
            self.diff_view(ui, r, p);
            return;
        }
        let Some((path, name, c, is_dir)) = self.selected().map(|i| (i.path.clone(), i.name.clone(), i.cat, i.is_dir)) else { return };
        // A folder: browse it like Explorer; a file picked inside shows here.
        if self.browse.as_ref().is_some_and(|b| b.root != path) {
            self.browse = None;
        }
        if self.browse.is_none() && (is_dir || crate::archive::is_browsable(&path)) {
            self.browse = Some(Browse::new(&path));
        }
        let browsing_file = self.browse.as_ref().and_then(|b| b.file.clone());
        if self.browse.is_some() && browsing_file.is_none() {
            self.folder_browser(ui, r, p);
            return;
        }
        let (path, name, c, is_dir) = match browsing_file {
            Some(f) => {
                let n = std::path::Path::new(&f).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let cat = crate::category::of_name(&n);
                (f, n, cat, false)
            }
            None => (path, name, c, is_dir),
        };
        // A file inside an archive is previewed from a copy taken out of it.
        let mut arch_err: Option<String> = None;
        let mut arch_busy = false;
        let path = if crate::archive::is_inside(&path) {
            match crate::archive::extract(&path) {
                crate::archive::State::Ready(f) => f.to_string_lossy().into_owned(),
                crate::archive::State::Busy => {
                    arch_busy = true;
                    path
                }
                crate::archive::State::Failed(e) => {
                    arch_err = Some(e);
                    path
                }
            }
        } else {
            path
        };
        // Another file selected: stop what was playing.
        if self.player.as_ref().is_some_and(|pl| pl.path != path) {
            self.player = None;
            self.player_tex = None;
        }

        // Title and zoom buttons.
        let title_h = 40.0;
        let bar = Rect::from_min_size(r.min, vec2(r.width(), title_h));
        let mut zoom = self.zoom;
        let mut x = bar.right();
        let button = |ui: &mut egui::Ui, label: &str, id: &str, x: &mut f32| -> bool {
            let g = ui.painter().layout_no_wrap(label.to_string(), FontId::new(13.0, theme::bold()), p.text2);
            let br = Rect::from_min_size(pos2(*x - g.size().x - 18.0, bar.center().y - 13.0), vec2(g.size().x + 18.0, 26.0));
            *x = br.left() - 6.0;
            let resp = ui.interact(br, ui.scope_id().with(("zoom", id)), Sense::click());
            ui.painter().rect_filled(br, CornerRadius::same(8), if resp.hovered() { p.chip_hover } else { p.chip });
            ui.painter().galley(br.center() - g.size() / 2.0, g, p.text2);
            resp.clicked()
        };
        if button(ui, "+", "in", &mut x) {
            zoom *= 1.25;
        }
        let pct = format!("{:.0}%", zoom * 100.0);
        if button(ui, &pct, "fit", &mut x) {
            zoom = 1.0;
        }
        if button(ui, "−", "out", &mut x) {
            zoom /= 1.25;
        }
        let mut title_x = bar.left();
        if let Some(folder) = self.browse.as_ref().filter(|b| b.file.is_some()).map(|b| crumb_name(&b.cur)) {
            // "‹ Folder": back to the folder list, named like on a phone.
            let (clicked, right) = back_pill(ui, pos2(bar.left(), bar.center().y), &folder, tr("Torna alla cartella (Esc, Alt+sinistra o tasto Indietro del mouse)"), "browse-back-file", true, p);
            if clicked {
                self.browse_back();
            }
            title_x = right + 10.0;
        }
        let mut job = LayoutJob::simple(name.clone(), FontId::new(16.0, theme::bold()), p.text, (x - title_x - 8.0).max(40.0));
        job.wrap.max_rows = 2;
        let g = ui.painter().layout_job(job);
        ui.painter().galley(pos2(title_x, bar.center().y - g.size().y / 2.0), g, p.text);

        // Second row: open / show in folder on the left, page or match counter on the right.
        let tools = Rect::from_min_size(pos2(r.left(), bar.bottom() + 2.0), vec2(r.width(), 28.0));
        // Drawings: size, measurements and layers to show or hide.
        let cad_h = if extension(&name).eq_ignore_ascii_case("dxf") { self.cad_bar(ui, &path, pos2(r.left(), tools.bottom() + 6.0), r.width(), p) } else { 0.0 };
        let find_h = if self.pv_find.is_some() { self.find_bar(ui, Rect::from_min_size(pos2(r.left(), tools.bottom() + 6.0 + cad_h), vec2(r.width(), 32.0)), p) } else { 0.0 };
        let body = Rect::from_min_max(pos2(r.left(), tools.bottom() + 6.0 + cad_h + find_h), r.max);
        let mut counter: Option<String> = None;
        let mut hits_n = 0usize;
        // Ctrl + mouse wheel (or a pinch) zooms, as in every viewer.
        if ui.rect_contains_pointer(body) {
            let z = ctx.input(|i| i.zoom_delta());
            if z != 1.0 {
                zoom *= z;
            }
        }
        zoom = zoom.clamp(0.25, 6.0);
        if (zoom - self.zoom).abs() > f32::EPSILON {
            self.zoom = zoom;
        }

        let (tex, pv) = if arch_busy || arch_err.is_some() { (Vec::new(), None) } else { self.preview_textures(&ctx, &path) };
        // Get the neighbours ready, so arrow keys show them at once.
        if let Some(res) = &self.results {
            let n = res.items.len();
            let near: Vec<String> = [1isize, -1, 2, -2, 3]
                .iter()
                .filter_map(|d| usize::try_from(self.sel as isize + d).ok().filter(|&i| i < n))
                .map(|i| res.items[i].path.clone())
                .collect();
            self.previewer.prefetch(near);
        }
        ui.painter().rect_filled(body, CornerRadius::same(12), p.chip);
        let mut child = ui.new_child(UiBuilder::new().max_rect(body.shrink(6.0)));
        let inner_w = body.width() - 12.0;
        let rich = pv.as_ref().map(|v| match &v.rich {
            crate::rich::Rich::Tables(_) => 1,
            crate::rich::Rich::Media { .. } => 2,
            _ => 0,
        });
        if rich == Some(1) {
            if let Some(v) = &pv {
                self.table_view(&mut child, v, &path, p);
                self.pv_src = Some((path.clone(), PvText::Table(v.clone(), self.table_view.1)));
                self.pv_body_now = Some(body);
            }
        } else if rich == Some(2) {
            if let Some(v) = pv.clone() {
                self.media_view(&mut child, &ctx, &path, &v, tex.first(), inner_w, p);
            }
        } else if !tex.is_empty() {
            let truncated = pv.as_ref().is_some_and(|v| v.truncated);
            let mut tops = Vec::with_capacity(tex.len());
            // Pages are pictures: Ctrl+A tints them, Ctrl+C reads the file's text.
            self.pv_src = Some((path.clone(), PvText::File));
            self.pv_body_now = Some(body);
            let all_selected = self.pv_all.as_deref() == Some(path.as_str());
            let sel_fill = ui.visuals().selection.bg_fill;
            // PDF: open on the first page where a searched word is.
            let page_key = format!("{path}\n{}", self.pv_key());
            let terms_low: Vec<String> = self.pv_terms().iter().map(|t| t.to_lowercase()).collect();
            let has_text = pv.as_ref().is_some_and(|v| !v.page_text.is_empty());
            let first_time = self.pv_scrolled.as_deref() != Some(page_key.as_str());
            // With Ctrl+F: every page with the words, stepped with Enter/F3.
            let finding = self.pv_find.as_deref().is_some_and(|f| !f.trim().is_empty());
            let matches: Vec<usize> = if finding { pv.as_ref().map(|v| v.pages_with(&terms_low)).unwrap_or_default() } else { Vec::new() };
            if first_time {
                self.pv_hit = 0;
            }
            let jump = std::mem::take(&mut self.pv_jump);
            let want_page = if finding {
                if first_time || jump { matches.get(wrap_hit(self.pv_hit, matches.len())).copied() } else { None }
            } else if has_text && first_time {
                pv.as_ref().and_then(|v| v.page_with(&terms_low))
            } else {
                None
            };
            if finding {
                hits_n = matches.len();
            }
            if has_text && want_page.is_none_or(|k| k < tex.len()) {
                self.pv_scrolled = Some(page_key);
            }
            let out = egui::ScrollArea::both().id_salt(("pv", &path)).auto_shrink(false).show(&mut child, |ui| {
                let w = (inner_w - 10.0) * zoom;
                let origin = ui.min_rect().top();
                for t in &tex {
                    tops.push(ui.cursor().top() - origin);
                    let size = t.resolution_vec2();
                    let h = w * size.y / size.x.max(1.0);
                    // A single picture smaller than the pane is not blown up at 100%.
                    let (w, h) = if tex.len() == 1 && zoom == 1.0 && size.x < w { (size.x, size.y) } else { (w, h) };
                    let img = ui.add(egui::Image::new((t.id(), vec2(w, h))).corner_radius(4));
                    if all_selected {
                        ui.painter().rect_filled(img.rect, CornerRadius::same(4), sel_fill.gamma_multiply(0.35));
                    }
                    if want_page == Some(tops.len() - 1) {
                        img.scroll_to_me(Some(egui::Align::TOP));
                    }
                    ui.add_space(8.0);
                }
                if truncated {
                    ui.label(RichText::new(tr("Doppio clic per aprire")).color(p.text3).size(13.0));
                }
            });
            if finding && hits_n > 0 {
                self.pv_hit = wrap_hit(self.pv_hit, hits_n);
                counter = Some(format!("{} {} / {hits_n}", tr("Pagina"), matches[self.pv_hit] + 1));
            } else if tex.len() > 1 {
                let y = out.state.clamped_offset().y + out.inner_rect.height() * 0.3;
                // Scrolled to the end: the last page, even if it is short.
                let at_end = out.state.clamped_offset().y >= (out.content_size.y - out.inner_rect.height()).max(0.0) - 1.0 && out.content_size.y > out.inner_rect.height();
                let page = if at_end { tops.len() } else { tops.iter().rposition(|&t| t <= y).unwrap_or(0) + 1 };
                let total = if truncated { format!("{}+", tex.len()) } else { tex.len().to_string() };
                counter = Some(format!("{} {page} {} {total}", tr("Pagina"), tr("di")));
            }
        } else if let Some(pv) = pv.as_ref().filter(|v| v.text.is_some()) {
            let text = pv.text.as_deref().unwrap_or_default();
            self.pv_src = Some((path.clone(), PvText::Text(pv.clone())));
            self.pv_body_now = Some(body);
            let all_selected = self.pv_all.as_deref() == Some(path.as_str());
            let font = if pv.mono { FontId::monospace(12.0 * zoom) } else { FontId::proportional(14.0 * zoom) };
            let terms = self.pv_terms();
            let scroll_key = format!("{path}\n{}", self.pv_key());
            let first_time = self.pv_scrolled.as_deref() != Some(scroll_key.as_str());
            if first_time {
                self.pv_hit = 0;
            }
            let jump = std::mem::take(&mut self.pv_jump);
            let want = self.pv_hit;
            let mut scrolled = false;
            egui::ScrollArea::both().id_salt(("pvt", &path)).auto_shrink(false).show(&mut child, |ui| {
                let wrap = if pv.mono { f32::INFINITY } else { inner_w - 16.0 };
                // The searched words are marked; the first one is scrolled into view.
                let dark = ui.visuals().dark_mode;
                let (job, hits) = match &pv.rich {
                    crate::rich::Rich::Code(spans) => code_text(text, spans, dark, &terms, font, wrap, p),
                    crate::rich::Rich::Markdown => (crate::rich::markdown_job(text, 14.5 * zoom, wrap, p.text, p.accent, p.text2), Vec::new()),
                    _ => marked_text(text, &terms, font, wrap, p),
                };
                hits_n = hits.len();
                let mut job = job;
                if all_selected {
                    // Ctrl+A: the whole text shows as selected.
                    let fill = ui.visuals().selection.bg_fill;
                    for sec in &mut job.sections {
                        sec.format.background = fill;
                    }
                }
                let galley = ui.painter().layout_job(job);
                let resp = ui.add(egui::Label::new(galley.clone()));
                if let (true, Some(&ch)) = (first_time || jump, hits.get(wrap_hit(want, hits.len()))) {
                    let at = galley.pos_from_cursor(egui::text::CCursor::new(ch)).translate(resp.rect.min.to_vec2());
                    ui.scroll_to_rect(at.expand(4.0), Some(egui::Align::Center));
                    scrolled = true;
                }
            });
            if first_time && (scrolled || terms.is_empty()) {
                self.pv_scrolled = Some(scroll_key);
            }
            if hits_n > 0 {
                self.pv_hit = wrap_hit(self.pv_hit, hits_n);
                counter = Some(format!("{} / {hits_n}", self.pv_hit + 1));
            }
        } else {
            let icon = Rect::from_center_size(body.center() - vec2(0.0, 20.0), vec2(128.0, 128.0));
            draw_icon(&ui.painter_at(body), icon, c, if is_dir { "" } else { extension(&name) }, &path, is_dir);
            if let Some(e) = &arch_err {
                ui.painter().text(icon.center_bottom() + vec2(0.0, 30.0), Align2::CENTER_CENTER, tr("Impossibile estrarre il file dall'archivio"), FontId::proportional(13.0), p.text3);
                let mut job = LayoutJob::simple(e.clone(), FontId::proportional(12.0), p.text3, body.width() - 40.0);
                job.halign = egui::Align::Center;
                let g = ui.painter().layout_job(job);
                ui.painter().galley(icon.center_bottom() + vec2(0.0, 44.0), g, p.text3);
            } else if pv.as_ref().is_some_and(|v| v.loading) || pv.is_none() {
                // Being prepared (Office pages take a moment the first time).
                let at = icon.center_bottom() + vec2(0.0, 34.0);
                ui.put(Rect::from_center_size(at, vec2(22.0, 22.0)), egui::Spinner::new().size(20.0).color(p.text2));
                ui.painter().text(at + vec2(0.0, 26.0), Align2::CENTER_CENTER, tr("Preparo l'anteprima…"), FontId::proportional(13.0), p.text3);
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            } else if pv.is_some() {
                ui.painter().text(icon.center_bottom() + vec2(0.0, 30.0), Align2::CENTER_CENTER, tr("Nessuna anteprima per questo file"), FontId::proportional(13.0), p.text3);
                ui.painter().text(icon.center_bottom() + vec2(0.0, 50.0), Align2::CENTER_CENTER, tr("Doppio clic per aprire"), FontId::proportional(13.0), p.text3);
            }
        }
        self.preview_tools(ui, tools, counter, hits_n, p);
    }

    /// A folder in the preview pane, like Explorer: its folders and files
    /// with Windows icons. Click a folder to go in, a file to preview it,
    /// double click to open; "‹" goes up.
    fn folder_browser(&mut self, ui: &mut egui::Ui, r: Rect, p: &Palette) {
        let ctx = ui.ctx().clone();
        let Some(b) = self.browse.as_mut() else { return };
        b.load();
        // Inside an archive the files can be looked at and opened, not moved.
        let in_arch = b.in_archive();
        if b.busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
        let mut go: Option<String> = None;
        let mut hist: i32 = 0;
        // Top row: back, forward, up, then view and sort buttons on the right.
        let bar = Rect::from_min_size(r.min, vec2(r.width(), 34.0));
        let btn = |ui: &mut egui::Ui, br: Rect, label: &str, tip: &str, id: &str, on: bool, enabled: bool| -> bool {
            let resp = ui.interact(br, ui.scope_id().with(("browse-btn", id)), if enabled { Sense::click() } else { Sense::hover() }).on_hover_text(tip);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
            let fill = if on { p.accent_soft } else if resp.hovered() && enabled { p.chip_hover } else { p.chip };
            ui.painter().rect_filled(br, CornerRadius::same(8), fill);
            ui.painter().text(br.center(), Align2::CENTER_CENTER, label, FontId::new(15.0, theme::bold()), if enabled { p.text } else { p.text3 });
            resp.clicked()
        };
        let mut x = bar.left();
        let size = vec2(30.0, 26.0);
        let at = |x: f32| Rect::from_min_size(pos2(x, bar.center().y - 13.0), size);
        let (clicked, right) = back_pill(ui, pos2(x, bar.center().y), tr("Indietro"), tr("Cartella precedente (Alt+sinistra o tasto Indietro del mouse)"), "back", b.pos > 0, p);
        if clicked {
            hist = -1;
        }
        x = right + 4.0;
        if btn(ui, at(x), "›", tr("Avanti (Alt+destra)"), "fwd", false, b.pos + 1 < b.history.len()) {
            hist = 1;
        }
        x += 34.0;
        let up = std::path::Path::new(&b.cur).parent().map(|d| d.to_string_lossy().into_owned()).filter(|d| !d.is_empty());
        if btn(ui, at(x), "", tr("Cartella superiore (Alt+su)"), "up", false, up.is_some()) {
            go = up.clone();
        }
        // Drawn, not a font glyph: an arrow pointing up.
        {
            let c = at(x).center();
            let col = if up.is_some() { p.text } else { p.text3 };
            let st = Stroke::new(1.6, col);
            ui.painter().line_segment([c + vec2(0.0, 6.0), c + vec2(0.0, -6.0)], st);
            ui.painter().line_segment([c + vec2(-5.0, -1.0), c + vec2(0.0, -6.0)], st);
            ui.painter().line_segment([c + vec2(5.0, -1.0), c + vec2(0.0, -6.0)], st);
        }
        // Right side: list or big icons; sort by name, date, size (click again to reverse).
        let mut rx = bar.right() - 30.0;
        if btn(ui, at(rx), "", tr("Icone grandi"), "grid", b.grid, true) {
            b.grid = true;
        }
        {
            let c = at(rx).center();
            for (dx, dy) in [(-4.0, -4.0), (4.0, -4.0), (-4.0, 4.0), (4.0, 4.0)] {
                ui.painter().rect_filled(Rect::from_center_size(c + vec2(dx, dy), vec2(6.0, 6.0)), CornerRadius::same(1), p.text);
            }
        }
        rx -= 34.0;
        if btn(ui, at(rx), "", tr("Elenco"), "list", !b.grid, true) {
            b.grid = false;
        }
        {
            let c = at(rx).center();
            for dy in [-5.0, 0.0, 5.0] {
                ui.painter().line_segment([c + vec2(-6.0, dy), c + vec2(6.0, dy)], Stroke::new(1.6, p.text));
            }
        }
        rx -= 12.0;
        for (key, label, tip) in [(2u8, tr("Dim."), tr("Ordina per dimensione")), (1, tr("Data"), tr("Ordina per data")), (0, tr("Nome"), tr("Ordina per nome"))] {
            let on = b.sort == key;
            let tw = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(12.5), p.text).size().x;
            let w = tw + if on { 30.0 } else { 16.0 };
            let br = Rect::from_min_size(pos2(rx - w, bar.center().y - 13.0), vec2(w, 26.0));
            let resp = ui.interact(br, ui.scope_id().with(("browse-sort", key)), Sense::click()).on_hover_text(tip);
            ui.painter().rect_filled(br, CornerRadius::same(8), if on { p.accent_soft } else if resp.hovered() { p.chip_hover } else { p.chip });
            ui.painter().text(pos2(br.left() + 8.0, br.center().y), Align2::LEFT_CENTER, label, FontId::proportional(12.5), p.text);
            if on {
                // Small triangle: up = ascending, down = descending.
                let c = pos2(br.right() - 11.0, br.center().y);
                let pts = if b.desc { vec![c + vec2(-4.0, -2.5), c + vec2(4.0, -2.5), c + vec2(0.0, 3.0)] } else { vec![c + vec2(-4.0, 2.5), c + vec2(4.0, 2.5), c + vec2(0.0, -3.0)] };
                ui.painter().add(egui::Shape::convex_polygon(pts, p.text, Stroke::NONE));
            }
            if resp.clicked() {
                if b.sort == key {
                    b.desc = !b.desc;
                } else {
                    b.sort = key;
                    b.desc = key != 0; // newest and biggest first
                }
                b.resort();
            }
            rx = br.left() - 4.0;
        }
        // Breadcrumb: every folder of the path is a button; files dropped on one move there.
        let crumbs_r = Rect::from_min_max(pos2(r.left(), bar.bottom() + 6.0), pos2(r.right(), bar.bottom() + 32.0));
        let crumbs = ancestors(&b.cur);
        let font = FontId::proportional(13.0);
        let widths: Vec<f32> = crumbs
            .iter()
            .map(|c| ui.painter().layout_no_wrap(crumb_name(c), font.clone(), p.text).size().x + 14.0)
            .collect();
        // Leave out the first folders if the whole path does not fit.
        let avail = crumbs_r.width();
        let mut first = 0;
        while first + 1 < crumbs.len() && widths[first..].iter().sum::<f32>() + (widths.len() - first) as f32 * 12.0 > avail {
            first += 1;
        }
        let mut cx = crumbs_r.left();
        let mut dropped: Option<(Vec<String>, String)> = None;
        if first > 0 {
            ui.painter().text(pos2(cx + 4.0, crumbs_r.center().y), Align2::LEFT_CENTER, "…", font.clone(), p.text3);
            cx += 18.0;
        }
        for (i, c) in crumbs.iter().enumerate().skip(first) {
            let br = Rect::from_min_size(pos2(cx, crumbs_r.top()), vec2(widths[i], crumbs_r.height()));
            let resp = ui.interact(br, ui.scope_id().with(("crumb", i)), Sense::click()).on_hover_text(c);
            let last = i + 1 == crumbs.len();
            let can_drop = crate::archive::split(c).is_none();
            let hover_drop = can_drop && resp.dnd_hover_payload::<Vec<String>>().is_some();
            if resp.hovered() || hover_drop {
                ui.painter().rect_filled(br, CornerRadius::same(6), if hover_drop { p.accent_soft } else { p.chip_hover });
            }
            ui.painter().text(br.center(), Align2::CENTER_CENTER, crumb_name(c), font.clone(), if last { p.text } else { p.text2 });
            if resp.clicked() && !last {
                go = Some(c.clone());
            }
            if let Some(paths) = resp.dnd_release_payload::<Vec<String>>().filter(|_| can_drop) {
                dropped = Some(((*paths).clone(), c.clone()));
            }
            cx = br.right();
            if !last {
                ui.painter().text(pos2(cx + 6.0, crumbs_r.center().y), Align2::CENTER_CENTER, "›", font.clone(), p.text3);
                cx += 12.0;
            }
        }
        let info_y = crumbs_r.bottom() + 10.0;
        let count = format!("{} {}", b.entries.len(), tr("elementi"));
        ui.painter().text(pos2(r.left() + 2.0, info_y), Align2::LEFT_CENTER, count, FontId::proportional(12.0), p.text3);
        let hint = if in_arch { tr("Archivio: clic per vedere un file, doppio clic per aprirlo") } else { tr("Trascina su una cartella per spostare, con Ctrl per copiare") };
        ui.painter().text(pos2(r.right() - 2.0, info_y), Align2::RIGHT_CENTER, hint, FontId::proportional(11.5), p.text3);
        let body = Rect::from_min_max(pos2(r.left(), info_y + 10.0), r.max);
        ui.painter().rect_filled(body, CornerRadius::same(12), p.chip);
        let mut child = ui.new_child(UiBuilder::new().max_rect(body.shrink(6.0)));
        let mut open: Option<String> = None;
        let mut show_file: Option<String> = None;
        let now = chrono::Local::now();
        let en = crate::i18n::is_english();
        let grid = b.grid;
        egui::ScrollArea::vertical().id_salt(("browse", &b.cur, grid)).auto_shrink(false).show(&mut child, |ui| {
            if b.busy {
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(16.0).color(p.text2));
                    ui.label(RichText::new(tr("Apro l'archivio…")).color(p.text3));
                });
            } else if b.entries.is_empty() {
                ui.add_space(20.0);
                let msg = if in_arch && b.error { tr("Impossibile aprire questo archivio") } else if b.error { tr("Impossibile aprire questa cartella") } else { tr("Cartella vuota") };
                ui.label(RichText::new(msg).color(p.text3));
                if let Some(why) = b.why.as_deref().filter(|w| !w.is_empty()) {
                    ui.label(RichText::new(why).color(p.text3).size(12.0));
                }
            } else if in_arch && crate::archive::is_cut(&b.cur) {
                ui.label(RichText::new(tr("Archivio molto grande: sono mostrati solo i primi 300.000 elementi")).color(p.text3).size(12.0));
            }
            let cell = vec2(104.0, 100.0);
            let cols = if grid { ((ui.available_width() / cell.x).floor() as usize).max(1) } else { 1 };
            let rows = b.entries.len().div_ceil(cols);
            for row_i in 0..rows {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    for e in b.entries.iter().skip(row_i * cols).take(cols) {
                        let sz = if grid { cell } else { vec2(ui.available_width(), 34.0) };
                        let (row, resp) = ui.allocate_exact_size(sz, Sense::click_and_drag());
                        let drop_here = e.is_dir && !in_arch && resp.dnd_hover_payload::<Vec<String>>().is_some_and(|v| !v.contains(&e.path));
                        if drop_here {
                            ui.painter().rect_filled(row.shrink(1.0), CornerRadius::same(8), p.accent_soft);
                        } else if resp.hovered() {
                            ui.painter().rect_filled(row.shrink(1.0), CornerRadius::same(8), p.chip_hover);
                        }
                        let cat = if e.is_dir { crate::category::FOLDER } else { crate::category::of_name(&e.name) };
                        let ext = if e.is_dir { "" } else { extension(&e.name) };
                        if grid {
                            let icon = Rect::from_center_size(pos2(row.center().x, row.top() + 34.0), vec2(48.0, 48.0));
                            draw_icon(ui.painter(), icon, cat, ext, &e.path, e.is_dir);
                            let mut job = LayoutJob::simple(e.name.clone(), FontId::proportional(12.0), p.text, row.width() - 8.0);
                            job.wrap.max_rows = 2;
                            job.halign = egui::Align::Center;
                            let g = ui.painter().layout_job(job);
                            ui.painter().galley(pos2(row.center().x, row.top() + 62.0), g, p.text);
                        } else {
                            let icon = Rect::from_min_size(pos2(row.left() + 6.0, row.center().y - 12.0), vec2(24.0, 24.0));
                            draw_icon(ui.painter(), icon, cat, ext, &e.path, e.is_dir);
                            let right = if e.is_dir {
                                e.modified.map(|m| relative_date(m, now, en)).unwrap_or_default()
                            } else {
                                let d = e.modified.map(|m| relative_date(m, now, en)).unwrap_or_default();
                                format!("{}   {d}", human_size(e.size))
                            };
                            let rg = ui.painter().layout_no_wrap(right, FontId::proportional(12.0), p.text3);
                            let rx = row.right() - rg.size().x - 8.0;
                            ui.painter().galley(pos2(rx, row.center().y - rg.size().y / 2.0), rg, p.text3);
                            let mut job = LayoutJob::simple(e.name.clone(), FontId::proportional(14.0), p.text, (rx - icon.right() - 18.0).max(40.0));
                            job.wrap.max_rows = 1;
                            let ng = ui.painter().layout_job(job);
                            ui.painter().galley(pos2(icon.right() + 10.0, row.center().y - ng.size().y / 2.0), ng, p.text);
                        }
                        if !in_arch {
                            resp.dnd_set_drag_payload(vec![e.path.clone()]);
                        }
                        if e.is_dir && !in_arch {
                            if let Some(paths) = resp.dnd_release_payload::<Vec<String>>() {
                                if !paths.contains(&e.path) {
                                    dropped = Some(((*paths).clone(), e.path.clone()));
                                }
                            }
                        }
                        let resp = resp.on_hover_text(&e.path);
                        // Archives open like folders.
                        let enter = e.is_dir || crate::archive::is_archive_name(&e.name);
                        if resp.double_clicked() {
                            if !(in_arch && enter) {
                                open = Some(e.path.clone());
                            }
                        } else if resp.clicked() {
                            if enter {
                                go = Some(e.path.clone());
                            } else {
                                show_file = Some(e.path.clone());
                            }
                        }
                    }
                });
            }
        });
        // Dragged item follows the mouse.
        if let (Some(paths), Some(pos)) = (egui::DragAndDrop::payload::<Vec<String>>(&ctx), ctx.pointer_interact_pos()) {
            let name = paths.first().and_then(|f| std::path::Path::new(f).file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.make_persistent_id("browse-drag")));
            let g = painter.layout_no_wrap(name, FontId::proportional(13.0), p.text);
            let tag = Rect::from_min_size(pos + vec2(14.0, 10.0), g.size() + vec2(16.0, 10.0));
            painter.rect_filled(tag, CornerRadius::same(8), p.menu);
            painter.galley(tag.min + vec2(8.0, 5.0), g, p.text);
        }
        // Keys: Alt+Right (or the mouse "forward" button) and Alt+Up for the parent folder.
        // (Back is handled with the other keys, so it also leaves a file view.)
        let (alt_r, bksp) = ctx.input(|i| (i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight) || i.pointer.button_pressed(egui::PointerButton::Extra2), i.modifiers.alt && i.key_pressed(egui::Key::ArrowUp)));
        if alt_r {
            hist = 1;
        } else if bksp && up.is_some() {
            go = up;
        }
        // Nothing to do when dropped where it already is, or a folder into itself.
        let dropped = dropped.map(|(paths, dir)| {
            let low = dir.to_lowercase();
            let keep: Vec<String> = paths
                .into_iter()
                .filter(|f| {
                    let parent = std::path::Path::new(f).parent().map(|d| d.to_string_lossy().to_lowercase()).unwrap_or_default();
                    let f_low = f.to_lowercase();
                    parent.trim_end_matches(['\\', '/']) != low.trim_end_matches(['\\', '/']) && !(low == f_low || low.starts_with(&format!("{f_low}\\")) || low.starts_with(&format!("{f_low}/")))
                })
                .collect();
            (keep, dir)
        });
        if let Some((paths, dir)) = dropped.filter(|(p, _)| !p.is_empty()) {
            let copy = ctx.input(|i| i.modifiers.ctrl);
            let ok = platform::transfer(&paths, &dir, !copy);
            let what = crumb_name(&dir);
            let msg = match (ok, copy) {
                (true, true) => format!("{} {what}", tr("Copiato in")),
                (true, false) => format!("{} {what}", tr("Spostato in")),
                (false, _) => tr("Impossibile spostare il file").to_string(),
            };
            b.loaded = None;
            self.toast(&ctx, msg);
            let Some(b) = self.browse.as_mut() else { return };
            b.load();
        }
        let Some(b) = self.browse.as_mut() else { return };
        if hist != 0 {
            b.step(hist);
        } else if let Some(d) = go {
            b.visit(d);
        }
        if let Some(f) = show_file {
            b.file = Some(f);
        }
        if let Some(f) = open {
            self.open_path(&ctx, &f);
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(2));
    }

    /// Opens a file with its program; a file inside an archive is copied
    /// out first (on a background thread), then opened.
    fn open_path(&mut self, ctx: &egui::Context, f: &str) {
        if crate::archive::is_inside(f) {
            self.arch_open = Some(f.to_string());
            self.poll_archive_open(ctx);
            return;
        }
        crate::recent::record(f);
        platform::open(f);
        self.close();
    }

    /// Opens the file taken out of an archive once it is ready.
    fn poll_archive_open(&mut self, ctx: &egui::Context) {
        let Some(v) = self.arch_open.clone() else { return };
        match crate::archive::extract(&v) {
            crate::archive::State::Busy => ctx.request_repaint_after(std::time::Duration::from_millis(80)),
            crate::archive::State::Ready(p) => {
                self.arch_open = None;
                platform::open(&p.to_string_lossy());
                self.close();
            }
            crate::archive::State::Failed(e) => {
                self.arch_open = None;
                self.toast(ctx, format!("{}: {e}", tr("Impossibile aprire il file")));
            }
        }
    }

    /// Tabs in the title bar: one pill per search, × to close, + for a new one.
    fn tab_strip(&mut self, ui: &mut egui::Ui, r: Rect, p: &Palette) {
        let ctx = ui.ctx().clone();
        self.tabs[self.tab] = self.current_tab();
        let n = self.tabs.len();
        let plus_w = 26.0;
        let gap = 6.0;
        let avail = (r.width() - plus_w - gap).max(0.0);
        let mut x = r.left();
        let mut switch_to = None;
        let mut close = None;
        if n > 1 {
            let w = (avail / n as f32).clamp(60.0, 170.0);
            for k in 0..n {
                if x + w > r.left() + avail + 0.5 {
                    break;
                }
                let tr_ = Rect::from_min_size(pos2(x, r.top()), vec2(w - gap, r.height()));
                let resp = ui.interact(tr_, ui.scope_id().with(("tab", k)), Sense::click());
                let on = k == self.tab;
                ui.painter().rect_filled(tr_, CornerRadius::same(7), if on { p.accent_soft } else if resp.hovered() { p.chip_hover } else { p.chip });
                let title = self.tabs[k].title();
                let resp = resp.on_hover_text(&title);
                let x_r = Rect::from_center_size(pos2(tr_.right() - 13.0, tr_.center().y), vec2(16.0, 16.0));
                let mut job = LayoutJob::simple(title, FontId::proportional(12.0), if on { p.text } else { p.text2 }, (x_r.left() - tr_.left() - 14.0).max(10.0));
                job.wrap.max_rows = 1;
                let g = ui.painter().layout_job(job);
                ui.painter().galley(pos2(tr_.left() + 10.0, tr_.center().y - g.size().y / 2.0), g, p.text);
                let xr = ui.interact(x_r, ui.scope_id().with(("tab-x", k)), Sense::click()).on_hover_text(tr("Chiudi la scheda (Ctrl+W)"));
                let c = x_r.center();
                let col = if xr.hovered() { p.text } else { p.text3 };
                ui.painter().line_segment([c + vec2(-3.5, -3.5), c + vec2(3.5, 3.5)], Stroke::new(1.3, col));
                ui.painter().line_segment([c + vec2(-3.5, 3.5), c + vec2(3.5, -3.5)], Stroke::new(1.3, col));
                if xr.clicked() {
                    close = Some(k);
                } else if resp.clicked() || resp.middle_clicked() {
                    if resp.middle_clicked() {
                        close = Some(k);
                    } else {
                        switch_to = Some(k);
                    }
                }
                x = tr_.right() + gap;
            }
        }
        let plus = Rect::from_min_size(pos2(x, r.top()), vec2(plus_w, r.height()));
        let pr = ui.interact(plus, ui.scope_id().with("tab-new"), Sense::click()).on_hover_text(tr("Nuova scheda (Ctrl+N)"));
        if pr.hovered() {
            ui.painter().rect_filled(plus, CornerRadius::same(7), p.chip_hover);
        }
        ui.painter().text(plus.center(), Align2::CENTER_CENTER, "+", FontId::proportional(17.0), p.text2);
        if pr.clicked() {
            self.new_tab(&ctx);
        } else if let Some(k) = close {
            self.close_tab(&ctx, k);
        } else if let Some(k) = switch_to {
            self.switch_tab(&ctx, k);
        }
    }

    fn current_tab(&self) -> SearchTab {
        SearchTab { query: self.query.clone(), cats: self.cats.clone(), sel: self.sel, preview: self.preview_open }
    }

    fn load_tab(&mut self, ctx: &egui::Context) {
        let t = self.tabs[self.tab].clone();
        self.cats = t.cats;
        self.set_query(ctx, &t.query);
        self.start_search();
        self.sel = t.sel;
        self.scroll_to_sel = true;
        self.preview_open = t.preview;
        self.browse = None;
        self.pv_find = None;
        self.pv_scrolled = None;
    }

    fn switch_tab(&mut self, ctx: &egui::Context, k: usize) {
        if k == self.tab || k >= self.tabs.len() {
            return;
        }
        self.tabs[self.tab] = self.current_tab();
        self.tab = k;
        self.load_tab(ctx);
    }

    fn new_tab(&mut self, ctx: &egui::Context) {
        if self.tabs.len() >= 12 {
            return;
        }
        self.tabs[self.tab] = self.current_tab();
        self.tabs.insert(self.tab + 1, SearchTab::default());
        self.tab += 1;
        self.load_tab(ctx);
    }

    fn close_tab(&mut self, ctx: &egui::Context, k: usize) {
        if self.tabs.len() <= 1 {
            // The last one is emptied instead.
            self.tabs[0] = SearchTab::default();
            self.tab = 0;
            self.load_tab(ctx);
            return;
        }
        self.tabs[self.tab] = self.current_tab();
        self.tabs.remove(k);
        if self.tab > k || self.tab >= self.tabs.len() {
            self.tab = self.tab.saturating_sub(1);
        }
        self.load_tab(ctx);
    }

    /// One step back in the folder pane: from a file to its folder, else to
    /// the folder seen before. False when there is nowhere to go back to.
    fn browse_back(&mut self) -> bool {
        let Some(b) = self.browse.as_mut() else { return false };
        if b.file.is_some() {
            b.file = None;
            true
        } else if b.pos > 0 {
            b.step(-1);
            true
        } else {
            false
        }
    }

    /// Opens or closes the full-screen preview (the window too goes full screen).
    fn toggle_full_preview(&mut self) {
        match self.pv_full.take() {
            Some(before) => {
                self.shared.set_mode(before);
                self.shared.apply_mode(false);
            }
            None => {
                self.pv_full = Some(self.shared.mode());
                self.preview_open = true;
                self.shared.set_mode(WinMode::Full);
                self.shared.apply_mode(false);
            }
        }
        self.layout = None;
    }

    /// Next or previous file of the results, skipping folders.
    fn step_file(&mut self, d: isize) {
        let Some(res) = self.results.as_ref() else { return };
        let n = res.items.len() as isize;
        let mut i = self.sel as isize;
        loop {
            i += d;
            if i < 0 || i >= n {
                return;
            }
            if !res.items[i as usize].is_dir {
                break;
            }
        }
        self.sel = i as usize;
        self.scroll_to_sel = true;
        self.browse = None;
        self.pv_scrolled = None;
    }

    /// The preview filling the window, with arrows to the other files.
    fn full_preview(&mut self, ui: &mut egui::Ui, r: Rect, p: &Palette) {
        let ctx = ui.ctx().clone();
        if self.selected().is_none() {
            self.toggle_full_preview();
            return;
        }
        let n = self.results.as_ref().map_or(0, |r| r.items.len());
        let side = 56.0;
        let inner = Rect::from_min_max(pos2(r.left() + side, r.top() + 12.0), pos2(r.right() - side, r.bottom() - 36.0));
        self.preview_pane(ui, inner, p);
        let mut step = 0isize;
        for (d, x, label, tip) in [(-1isize, r.left() + side / 2.0, "‹", tr("File precedente (←)")), (1, r.right() - side / 2.0, "›", tr("File successivo (→)"))] {
            let br = Rect::from_center_size(pos2(x, r.center().y), vec2(40.0, 64.0));
            let resp = ui.interact(br, ui.scope_id().with(("full-step", d)), Sense::click()).on_hover_text(tip);
            ui.painter().rect_filled(br, CornerRadius::same(12), if resp.hovered() { p.chip_hover } else { p.chip });
            ui.painter().text(br.center(), Align2::CENTER_CENTER, label, FontId::new(30.0, theme::bold()), p.text);
            if resp.clicked() {
                step = d;
            }
        }
        let info = format!("{} / {n}   ·   {}   ·   Esc {}", self.sel + 1, tr("frecce: altri file"), tr("esci"));
        ui.painter().text(pos2(r.center().x, r.bottom() - 18.0), Align2::CENTER_CENTER, info, FontId::proportional(12.5), p.text3);
        if step != 0 {
            self.step_file(step);
            ctx.request_repaint();
        }
    }

    /// Ctrl+F bar: a box for the words, Enter for the next one, × to close.
    fn find_bar(&mut self, ui: &mut egui::Ui, r: Rect, p: &Palette) -> f32 {
        let ctx = ui.ctx().clone();
        ui.painter().rect_filled(r, CornerRadius::same(9), p.chip);
        paint_magnifier(ui.painter(), pos2(r.left() + 16.0, r.center().y), p.text2);
        let close_r = Rect::from_center_size(pos2(r.right() - 16.0, r.center().y), vec2(24.0, 24.0));
        let input = Rect::from_min_max(pos2(r.left() + 32.0, r.top() + 4.0), pos2(close_r.left() - 8.0, r.bottom() - 4.0));
        let mut text = self.pv_find.clone().unwrap_or_default();
        let edit = ui.put(
            input,
            egui::TextEdit::singleline(&mut text)
                .id(egui::Id::unique("preview-find"))
                .frame(egui::Frame::NONE)
                .font(FontId::proportional(14.0))
                .text_color(p.text)
                .hint_text(RichText::new(tr("Cerca nell'anteprima (Invio: successivo, Esc: chiudi)")).color(p.text3).size(13.0))
                .desired_width(input.width()),
        );
        if std::mem::take(&mut self.pv_find_focus) || !edit.has_focus() && !ctx.input(|i| i.pointer.any_down()) {
            edit.request_focus();
        }
        if edit.changed() {
            self.pv_find = Some(text);
            self.pv_scrolled = None;
            self.pv_hit = 0;
        }
        if edit.lost_focus() && ctx.input(|i| i.key_pressed(Key::Enter)) {
            let back = ctx.input(|i| i.modifiers.shift);
            // Past either end wraps round (usize::MAX = the last one).
            self.pv_hit = if back { self.pv_hit.checked_sub(1).unwrap_or(usize::MAX) } else { self.pv_hit.saturating_add(1) };
            self.pv_jump = true;
            edit.request_focus();
        }
        let x = ui.interact(close_r, ui.scope_id().with("find-close"), Sense::click()).on_hover_text(tr("Chiudi (Esc)"));
        if x.hovered() {
            ui.painter().circle_filled(close_r.center(), 11.0, p.chip_hover);
        }
        let c = close_r.center();
        let st = Stroke::new(1.6, p.text2);
        ui.painter().line_segment([c + vec2(-4.5, -4.5), c + vec2(4.5, 4.5)], st);
        ui.painter().line_segment([c + vec2(-4.5, 4.5), c + vec2(4.5, -4.5)], st);
        if x.clicked() {
            self.pv_find = None;
            self.pv_scrolled = None;
        }
        38.0
    }

    /// Under a DXF preview: its size and measurements, then one chip per
    /// layer (click to hide or show it). Returns the height used.
    fn cad_bar(&mut self, ui: &mut egui::Ui, path: &str, at: egui::Pos2, w: f32, p: &Palette) -> f32 {
        let Some(info) = crate::cad::info(path) else { return 0.0 };
        let u = if info.units.is_empty() { String::new() } else { format!(" {}", info.units) };
        let num = |v: f64| if v.fract().abs() < 1e-6 { format!("{v:.0}") } else { format!("{v:.2}") };
        let mut line = match info.size {
            Some((dw, dh)) => format!("{} {} × {}{u}", tr("Ingombro"), num(dw), num(dh)),
            None => String::new(),
        };
        if !info.dims.is_empty() {
            let mut d = info.dims.clone();
            d.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
            d.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            let shown: Vec<String> = d.iter().take(6).map(|v| format!("{}{u}", num(*v))).collect();
            line.push_str(&format!("   ·   {} {}: {}{}", info.dims.len(), tr("quote"), shown.join(", "), if d.len() > 6 { " …" } else { "" }));
        }
        ui.painter().text(pos2(at.x + 2.0, at.y + 9.0), Align2::LEFT_CENTER, line, FontId::proportional(12.5), p.text2);
        if info.layers.len() < 2 {
            return 24.0;
        }
        // Layer chips, wrapping onto more rows if needed.
        let font = FontId::proportional(12.0);
        let (mut x, mut y) = (at.x, at.y + 22.0);
        let mut changed = false;
        for (name, rgb) in &info.layers {
            let hidden = crate::cad::is_hidden(path, name);
            let g = ui.painter().layout_no_wrap(name.clone(), font.clone(), if hidden { p.text3 } else { p.text });
            let cw = g.size().x + 30.0;
            if x + cw > at.x + w && x > at.x {
                x = at.x;
                y += 28.0;
            }
            let br = Rect::from_min_size(pos2(x, y), vec2(cw, 24.0));
            let resp = ui.interact(br, ui.scope_id().with(("cad-layer", name)), Sense::click()).on_hover_text(if hidden { tr("Mostra il livello") } else { tr("Nascondi il livello") });
            ui.painter().rect_filled(br, CornerRadius::same(7), if resp.hovered() { p.chip_hover } else { p.chip });
            let dot = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
            let c = pos2(br.left() + 11.0, br.center().y);
            if hidden {
                ui.painter().circle_stroke(c, 4.5, Stroke::new(1.2, p.text3));
            } else {
                ui.painter().circle_filled(c, 5.0, dot);
                ui.painter().circle_stroke(c, 5.0, Stroke::new(1.0, p.text3)); // dark colours on dark glass
            }
            ui.painter().galley(pos2(br.left() + 21.0, br.center().y - g.size().y / 2.0), g, p.text);
            if resp.clicked() {
                crate::cad::toggle_layer(path, name);
                changed = true;
            }
            x = br.right() + 6.0;
        }
        if changed {
            self.previewer.forget(path);
            self.preview_tex = None;
        }
        y + 30.0 - at.y
    }

    /// Buttons under the preview title: open, show in folder, page or match counter.
    fn preview_tools(&mut self, ui: &mut egui::Ui, r: Rect, counter: Option<String>, hits: usize, p: &Palette) {
        let ctx = ui.ctx().clone();
        let pill = |ui: &mut egui::Ui, x: f32, label: &str, id: &str, right: bool, enabled: bool| -> (bool, f32) {
            let g = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), p.text);
            let w = g.size().x + 20.0;
            let left = if right { x - w } else { x };
            let br = Rect::from_min_size(pos2(left, r.top()), vec2(w, r.height()));
            let resp = ui.interact(br, ui.scope_id().with(("pvtool", id)), if enabled { Sense::click() } else { Sense::hover() });
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
            let fill = if resp.hovered() && enabled { p.chip_hover } else { p.chip };
            ui.painter().rect_filled(br, CornerRadius::same(8), fill);
            ui.painter().galley(br.center() - g.size() / 2.0, g, if enabled { p.text } else { p.text3 });
            (resp.clicked(), if right { left - 6.0 } else { br.right() + 6.0 })
        };
        let (open, x) = pill(ui, r.left(), tr("Apri"), "open", false, true);
        let (reveal, x) = pill(ui, x, tr("Mostra nella cartella"), "reveal", false, true);
        let full_label = if self.pv_full.is_some() { tr("Esci da schermo intero") } else { tr("Schermo intero") };
        if pill(ui, x, full_label, "fullscreen", false, true).0 {
            self.toggle_full_preview();
            return;
        }
        if let Some(f) = self.browse.as_ref().and_then(|b| b.file.clone()) {
            if open {
                if crate::archive::is_inside(&f) {
                    self.open_path(&ctx, &f);
                } else {
                    crate::recent::record(&f);
                    platform::open(&f);
                }
                return;
            }
            if reveal {
                // Inside an archive: the archive file itself.
                let at = crate::archive::split(&f).map(|(outer, _)| outer).unwrap_or(f);
                platform::reveal(&at);
                return;
            }
        }
        if open {
            self.act(&ctx, RowAction::Open);
            return;
        }
        if reveal {
            self.act(&ctx, RowAction::Reveal);
            return;
        }
        let mut x = r.right();
        let (next, prev) = if hits > 1 {
            let (n, nx) = pill(ui, x, "›", "next", true, true);
            x = nx;
            if let Some(c) = &counter {
                let g = ui.painter().layout_no_wrap(c.clone(), FontId::proportional(13.0), p.text2);
                let gx = x - g.size().x;
                ui.painter().galley(pos2(gx, r.center().y - g.size().y / 2.0), g, p.text2);
                x = gx - 6.0;
            }
            let (pr, _) = pill(ui, x, "‹", "prev", true, true);
            (n, pr)
        } else {
            if let Some(c) = &counter {
                let g = ui.painter().layout_no_wrap(c.clone(), FontId::proportional(13.0), p.text2);
                ui.painter().galley(pos2(x - g.size().x, r.center().y - g.size().y / 2.0), g, p.text2);
            }
            (false, false)
        };
        let (f3, shift) = ctx.input(|i| (i.key_pressed(Key::F3), i.modifiers.shift));
        if hits > 1 && (next || prev || f3) {
            let back = prev || (f3 && shift);
            self.pv_hit = if back { (self.pv_hit + hits - 1) % hits } else { (self.pv_hit + 1) % hits };
            self.pv_jump = true;
            ctx.request_repaint();
        }
    }

    /// CSV and Access tables: a grid; click a column header to sort.
    fn table_view(&mut self, ui: &mut egui::Ui, pv: &crate::preview::Preview, path: &str, p: &Palette) {
        let crate::rich::Rich::Tables(tables) = &pv.rich else { return };
        if self.table_view.0 != path {
            self.table_view = (path.to_string(), 0, None);
        }
        let sheet = self.table_view.1.min(tables.len().saturating_sub(1));
        if tables.len() > 1 {
            egui::ScrollArea::horizontal().id_salt(("sheets", path)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (k, t) in tables.iter().enumerate() {
                        if ui.selectable_label(k == sheet, &t.name).clicked() {
                            self.table_view.1 = k;
                            self.table_view.2 = None;
                        }
                    }
                });
            });
            ui.add_space(4.0);
        }
        let Some(t) = tables.get(sheet) else { return };
        let all_selected = self.pv_all.as_deref() == Some(path);
        let sel_fill = ui.visuals().selection.bg_fill;
        let mut order: Vec<usize> = (0..t.rows.len()).collect();
        if let Some((col, asc)) = self.table_view.2 {
            order.sort_by(|&a, &b| {
                let o = crate::rich::cell_cmp(t.rows[a].get(col).map_or("", String::as_str), t.rows[b].get(col).map_or("", String::as_str));
                if asc { o } else { o.reverse() }
            });
        }
        let info = if t.more > 0 { format!("{} {} · {} {}", thousands(t.rows.len() as u64), tr("righe mostrate"), thousands(t.more as u64), tr("altre")) } else { format!("{} {}", thousands(t.rows.len() as u64), tr("righe")) };
        ui.label(RichText::new(info).size(12.5).color(p.text2));
        let mut click = None;
        // Cells with a searched word are marked; the first one is scrolled to once.
        let terms: Vec<String> = self.pv_terms().iter().map(|t| t.to_lowercase()).filter(|t| !t.is_empty()).collect();
        let key = format!("table\n{path}\n{sheet}\n{}", self.pv_key());
        let mut want = !terms.is_empty() && self.pv_scrolled.as_deref() != Some(key.as_str());
        if want {
            self.pv_scrolled = Some(key);
        }
        egui::ScrollArea::both().id_salt(("table", path, sheet)).auto_shrink(false).show(ui, |ui| {
            egui::Grid::new(("grid", path, sheet)).striped(true).spacing([14.0, 4.0]).show(ui, |ui| {
                for (k, h) in t.header.iter().enumerate() {
                    let arrow = match self.table_view.2 {
                        Some((c, true)) if c == k => " ▲",
                        Some((c, false)) if c == k => " ▼",
                        _ => "",
                    };
                    if ui.add(egui::Button::new(RichText::new(format!("{h}{arrow}")).strong().size(13.0)).frame(false)).on_hover_text(tr("Clic per ordinare")).clicked() {
                        click = Some(k);
                    }
                }
                ui.end_row();
                for &i in order.iter().take(2000) {
                    for k in 0..t.header.len().max(t.rows[i].len()) {
                        let cell = t.rows[i].get(k).map_or("", String::as_str);
                        let short: String = cell.chars().take(80).collect();
                        let hit = !terms.is_empty() && { let low = cell.to_lowercase(); terms.iter().any(|w| low.contains(w.as_str())) };
                        let text = if hit { RichText::new(short).size(13.0).strong().color(p.text).background_color(p.accent_soft) } else { RichText::new(short).size(13.0) };
                        let text = if all_selected { text.background_color(sel_fill) } else { text };
                        let resp = ui.label(text);
                        if hit && want {
                            resp.scroll_to_me(Some(egui::Align::Center));
                            want = false;
                        }
                        if cell.chars().count() > 80 {
                            resp.on_hover_text(cell);
                        }
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(k) = click {
            self.table_view.2 = match self.table_view.2 {
                Some((c, true)) if c == k => Some((k, false)),
                Some((c, false)) if c == k => None,
                _ => Some((k, true)),
            };
        }
    }

    /// Audio and video: picture or cover, play/pause, position bar, time.
    #[allow(clippy::too_many_arguments)]
    fn media_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, path: &str, pv: &crate::preview::Preview, poster: Option<&egui::TextureHandle>, width: f32, p: &Palette) {
        let crate::rich::Rich::Media { video, seconds } = pv.rich else { return };
        if let Some(pl) = &self.player {
            if let Some(img) = pl.take_frame(&mut self.player_seen) {
                match &mut self.player_tex {
                    Some(t) => t.set(crate::preview::fit_texture(img, ctx.input(|i| i.max_texture_side).max(1024)), egui::TextureOptions::LINEAR),
                    None => self.player_tex = Some(crate::preview::load_texture(ctx, "video-frame", img, egui::TextureOptions::LINEAR)),
                }
            }
            if pl.playing() {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
        let pic = self.player_tex.as_ref().or(poster);
        let avail = ui.available_size();
        let controls_h = 64.0;
        if let Some(t) = pic {
            let size = t.resolution_vec2();
            let s = ((width - 10.0) / size.x).min((avail.y - controls_h) / size.y).min(if video { 4.0 } else { 1.0 });
            let resp = ui.vertical_centered(|ui| ui.add(egui::Image::new((t.id(), size * s)).corner_radius(6).sense(Sense::click()))).inner;
            if resp.clicked() {
                self.toggle_play(path, video, seconds, ctx);
            }
        } else {
            // No cover: the file type's own icon.
            ui.add_space(24.0);
            let (r, _) = ui.allocate_exact_size(vec2(width, 128.0), Sense::hover());
            let icon = Rect::from_center_size(r.center(), vec2(128.0, 128.0));
            let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            draw_icon(&ui.painter_at(r), icon, crate::category::of_name(&name), extension(&name), path, false);
        }
        ui.add_space(10.0);
        let playing = self.player.as_ref().is_some_and(|pl| pl.playing());
        let (pos, len) = match &self.player {
            Some(pl) => (pl.position(), pl.length.or(seconds.map(std::time::Duration::from_secs))),
            None => (std::time::Duration::ZERO, seconds.map(std::time::Duration::from_secs)),
        };
        ui.horizontal(|ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, if playing { tr("Pausa") } else { tr("Riproduci") }));
            ui.painter().circle_filled(r.center(), 20.0, if resp.hovered() { p.accent } else { p.accent_soft });
            let c = r.center();
            if playing {
                for dx in [-5.0, 5.0] {
                    ui.painter().rect_filled(Rect::from_center_size(c + vec2(dx, 0.0), vec2(5.0, 16.0)), CornerRadius::same(1), p.text);
                }
            } else {
                ui.painter().add(Shape::convex_polygon(vec![c + vec2(-5.0, -9.0), c + vec2(-5.0, 9.0), c + vec2(10.0, 0.0)], p.text, Stroke::NONE));
            }
            if resp.clicked() || (ui.input(|i| i.key_pressed(Key::K))) {
                self.toggle_play(path, video, seconds, ctx);
            }
            // Position bar: click or drag to jump.
            let w = ui.available_width() - 110.0;
            let (bar, bresp) = ui.allocate_exact_size(vec2(w.max(60.0), 24.0), Sense::click_and_drag());
            let line = Rect::from_center_size(bar.center(), vec2(bar.width(), 4.0));
            ui.painter().rect_filled(line, CornerRadius::same(2), p.chip_hover);
            if let Some(l) = len.filter(|l| !l.is_zero()) {
                let f = (pos.as_secs_f32() / l.as_secs_f32()).clamp(0.0, 1.0);
                ui.painter().rect_filled(Rect::from_min_size(line.min, vec2(line.width() * f, 4.0)), CornerRadius::same(2), p.accent);
                ui.painter().circle_filled(pos2(line.left() + line.width() * f, line.center().y), 6.0, p.text);
                if let Some(at) = bresp.interact_pointer_pos().filter(|_| bresp.clicked() || bresp.dragged()) {
                    let to = l.mul_f32(((at.x - line.left()) / line.width()).clamp(0.0, 1.0));
                    if self.player.is_none() {
                        self.toggle_play(path, video, seconds, ctx);
                    }
                    if let Some(pl) = &mut self.player {
                        pl.seek(to);
                    }
                }
            }
            let time = match len {
                Some(l) => format!("{} / {}", crate::player::clock_text(pos), crate::player::clock_text(l)),
                None => crate::player::clock_text(pos),
            };
            ui.label(RichText::new(time).size(12.5).color(p.text2));
        });
        if !cfg!(windows) {
            ui.label(RichText::new(tr("La riproduzione funziona su Windows")).size(12.5).color(p.text3));
        }
    }

    fn toggle_play(&mut self, path: &str, video: bool, seconds: Option<u64>, ctx: &egui::Context) {
        if self.player.is_none() {
            self.player = crate::player::Player::open(path, video, seconds, ctx.clone());
            self.player_seen = 0;
            if self.player.is_none() {
                self.toast(ctx, tr("Impossibile riprodurre questo file").to_string());
                return;
            }
        }
        if let Some(pl) = &mut self.player {
            pl.toggle();
        }
    }

    /// Two files side by side: removed lines red on the left, added green on the right.
    fn diff_view(&mut self, ui: &mut egui::Ui, r: Rect, p: &Palette) {
        let Some((a, b, lines)) = &self.diff else { return };
        let bar = Rect::from_min_size(r.min, vec2(r.width(), 40.0));
        let close = Rect::from_center_size(pos2(bar.right() - 16.0, bar.center().y), vec2(28.0, 28.0));
        let cr = ui.interact(close, ui.scope_id().with("diff-close"), Sense::click()).on_hover_text(tr("Chiudi il confronto (Esc)"));
        ui.painter().rect_filled(close, CornerRadius::same(8), if cr.hovered() { p.chip_hover } else { p.chip });
        ui.painter().text(close.center(), Align2::CENTER_CENTER, "×", FontId::proportional(18.0), p.text2);
        let changed = lines.iter().filter(|l| !matches!(l, crate::rich::DiffLine::Same(_))).count();
        let title = format!("{a}  ·  {b}");
        let mut job = LayoutJob::simple(title, FontId::new(15.0, theme::bold()), p.text, bar.width() - 50.0);
        job.wrap.max_rows = 1;
        let g = ui.painter().layout_job(job);
        ui.painter().galley(pos2(bar.left(), bar.top() + 2.0), g, p.text);
        let sub = if changed == 0 { tr("I due file sono uguali").to_string() } else { format!("{changed} {}", tr("righe diverse")) };
        ui.painter().text(pos2(bar.left(), bar.bottom() - 6.0), Align2::LEFT_BOTTOM, sub, FontId::proportional(12.5), p.text2);
        let body = Rect::from_min_max(pos2(r.left(), bar.bottom() + 6.0), r.max);
        ui.painter().rect_filled(body, CornerRadius::same(12), p.chip);
        let mut child = ui.new_child(UiBuilder::new().max_rect(body.shrink(6.0)));
        let half = (body.width() - 20.0) / 2.0;
        let red = Color32::from_rgba_unmultiplied(230, 80, 80, 60);
        let green = Color32::from_rgba_unmultiplied(80, 200, 110, 60);
        egui::ScrollArea::both().id_salt("diff").auto_shrink(false).show(&mut child, |ui| {
            use crate::rich::DiffLine;
            ui.spacing_mut().item_spacing.y = 0.0;
            let font = FontId::monospace(12.0);
            let mut i = 0;
            while i < lines.len() {
                // A run of removed lines faces the run of added lines after it.
                let (mut left, mut right): (DiffSide, DiffSide) = Default::default();
                match &lines[i] {
                    DiffLine::Same(s) => {
                        left.push((s, false));
                        right.push((s, false));
                        i += 1;
                    }
                    _ => {
                        while let Some(DiffLine::Removed(s)) = lines.get(i) {
                            left.push((s, true));
                            i += 1;
                        }
                        while let Some(DiffLine::Added(s)) = lines.get(i) {
                            right.push((s, true));
                            i += 1;
                        }
                    }
                }
                for k in 0..left.len().max(right.len()) {
                    ui.horizontal(|ui| {
                        for (side, bg) in [(left.get(k), red), (right.get(k), green)] {
                            let (rect, _) = ui.allocate_exact_size(vec2(half, 16.0), Sense::hover());
                            if let Some((t, changed)) = side {
                                if *changed {
                                    ui.painter().rect_filled(rect, CornerRadius::ZERO, bg);
                                }
                                let mut job = LayoutJob::simple(t.to_string(), font.clone(), p.text, half - 6.0);
                                job.wrap.max_rows = 1;
                                let g = ui.painter().layout_job(job);
                                ui.painter().galley(rect.min + vec2(4.0, 1.0), g, p.text);
                            }
                        }
                    });
                }
            }
        });
        if cr.clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
            self.diff = None;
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
        let mut export_now = false;
        let mut import_now = false;
        let page = self.settings_tab;
        egui::ScrollArea::vertical().id_salt(("settings", page)).auto_shrink(false).show(&mut child, |ui| {
            ui.set_width(body.width() - 14.0);
            ui.spacing_mut().item_spacing.y = 8.0;

            if page == SETTINGS_HOME {
                self.settings_home(ui, p);
                return;
            }

            if page == 0 {
                // ----- appearance -----
                group(ui, tr("Tema e colori"), p, |ui| {
                    pick(ui, tr("Tema"), &mut cfg.theme, &[(ThemeChoice::Auto, tr("Automatico (come Windows)")), (ThemeChoice::Light, tr("Chiaro")), (ThemeChoice::Dark, tr("Scuro"))]);
                    {
                        use crate::config::Contrast;
                        pick(ui, tr("Contrasto elevato"), &mut cfg.contrast, &[(Contrast::Auto, tr("Come Windows")), (Contrast::On, tr("Sì")), (Contrast::Off, tr("No"))]);
                    }
                    ui.label(tr("Colore"));
                    ui.horizontal_wrapped(|ui| {
                        let sys = cfg.accent == "sistema" || cfg.accent.is_empty();
                        if ui.selectable_label(sys, tr("Come Windows")).clicked() {
                            cfg.accent = "sistema".into();
                        }
                        for (name, rgb) in theme::ACCENTS {
                            let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                            let on = cfg.accent == *name;
                            ui.painter().circle_filled(r.center(), 8.5, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
                            if on {
                                ui.painter().circle_stroke(r.center(), 10.5, Stroke::new(2.0, p.text));
                            } else if resp.hovered() {
                                ui.painter().circle_stroke(r.center(), 10.5, Stroke::new(1.0, p.text3));
                            }
                            let resp = resp.on_hover_text(tr(name));
                            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, tr(name)));
                            if resp.clicked() {
                                cfg.accent = name.to_string();
                            }
                        }
                    });
                });
                group(ui, tr("Vetro"), p, |ui| {
                    // Windows' own "Transparency effects" switch wins: with it
                    // off Windows draws no glass behind any window.
                    let windows_off = self.sys_look.2;
                    if windows_off {
                        note(ui, tr("Gli effetti di trasparenza di Windows sono disattivati: Scovo usa uno sfondo pieno finché non li riattivi."), p);
                        if ui.button(tr("Apri le impostazioni di Windows")).clicked() {
                            platform::open("ms-settings:personalization-colors");
                        }
                    }
                    ui.add_enabled_ui(!windows_off, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(tr("pieno")).size(12.5).color(p.text3));
                            ui.spacing_mut().slider_width = (ui.available_width() - 90.0).clamp(80.0, 260.0);
                            // Moving the slider means "I want glass": the
                            // solid background is turned off.
                            if ui.add(egui::Slider::new(&mut cfg.glass, 0..=100).show_value(false)).changed() {
                                cfg.reduce_transparency = false;
                            }
                            ui.label(RichText::new(tr("trasparente")).size(12.5).color(p.text3));
                        });
                        switch(ui, &mut cfg.reduce_transparency, tr("Riduci trasparenza (sfondo pieno invece del vetro)"), p);
                        if cfg.reduce_transparency {
                            note(ui, tr("Il vetro è spento. Spegni «Riduci trasparenza» o sposta il cursore per riaccenderlo."), p);
                        }
                        if cfg!(windows) {
                            use crate::config::Backdrop;
                            ui.add_enabled_ui(!cfg.reduce_transparency, |ui| {
                                pick(ui, tr("Effetto"), &mut cfg.backdrop, &[(Backdrop::Auto, tr("Vetro trasparente")), (Backdrop::Acrylic, tr("Acrylic: vetro smerigliato")), (Backdrop::Mica, tr("Mica: consuma meno (Windows 11)"))]);
                            });
                        }
                    });
                });
                group(ui, tr("Testo e righe"), p, |ui| {
                    let sizes = [(0u16, tr("Come Windows")), (100, "100%"), (115, "115%"), (130, "130%"), (150, "150%")];
                    pick(ui, tr("Dimensione testo"), &mut cfg.text_size, &sizes);
                    pick(ui, tr("Righe"), &mut cfg.compact, &[(false, tr("Comode")), (true, tr("Compatte"))]);
                    switch(ui, &mut cfg.tile_labels, tr("Nomi sotto le icone dei tipi di file"), p);
                    switch(ui, &mut cfg.key_bar, tr("Riga con i tasti utili sotto i risultati"), p);
                    switch(ui, &mut cfg.columns, tr("Colonne (nome, cartella, data, dimensione, tipo) quando la finestra è larga"), p);
                });
                group(ui, tr("Anteprima"), p, |ui| {
                    switch(ui, &mut cfg.office_pages, tr("Word, Excel, PowerPoint e Visio impaginati come i PDF (usa Office o LibreOffice del PC, la prima volta qualche secondo)"), p);
                });
                group(ui, tr("Finestra"), p, |ui| {
                    ui.label(tr("Larghezza della finestra"));
                    ui.horizontal(|ui| {
                        // While the handle is held the window keeps its size: the
                        // slider is laid out from the window width and the window
                        // re-centres, so resizing live moved the slider under the
                        // mouse, which changed the width again, on every frame
                        // (and saved the settings and searched each time), until
                        // Scovo stopped responding. The width is applied on release.
                        let mut w = self.width_slider.unwrap_or_else(|| self.shared.width());
                        ui.spacing_mut().slider_width = (ui.available_width() - 170.0).clamp(80.0, 260.0);
                        let resp = ui.add(egui::Slider::new(&mut w, MIN_WIDTH..=MAX_WIDTH).step_by(10.0).suffix(" pt"));
                        if resp.changed() {
                            self.width_slider = Some(w);
                        }
                        if let Some(w) = self.width_slider {
                            if !resp.dragged() && !resp.is_pointer_button_down_on() {
                                self.width_slider = None;
                                if (w - self.shared.width()).abs() >= 1.0 {
                                    self.set_window_width(ui.ctx(), w, false);
                                    cfg.window_width = self.shared.width();
                                }
                            }
                        }
                        if ui.small_button(tr("Predefinita")).clicked() {
                            self.width_slider = None;
                            self.set_window_width(ui.ctx(), WIDTH, false);
                            cfg.window_width = WIDTH;
                        }
                    });
                    note(ui, tr("Puoi anche trascinare i bordi destro e sinistro della finestra."), p);
                });
                group(ui, tr("Lingua"), p, |ui| {
                    pick(ui, tr("Lingua"), &mut cfg.language, &[(Language::Auto, tr("Automatica (come Windows)")), (Language::It, "Italiano"), (Language::En, "English")]);
                });
            }

            if page == 1 {
                // ----- shortcut and startup -----
                group(ui, tr("Scorciatoia"), p, |ui| {
                    let opts = [("double-ctrl", tr("Doppio Ctrl")), ("double-shift", tr("Doppio Shift")), ("double-alt", tr("Doppio Alt")), ("custom", tr("Personalizzata"))];
                    let custom = !cfg.hotkey.starts_with("double-");
                    let cur = if custom { "custom" } else { cfg.hotkey.as_str() };
                    let cur_label = opts.iter().find(|o| o.0 == cur).map(|o| o.1).unwrap_or("");
                    let mut chosen = None;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(tr("Richiama Scovo con"));
                        egui::ComboBox::from_id_salt("hotkey").selected_text(cur_label).show_ui(ui, |ui| {
                            for (v, l) in opts {
                                if ui.selectable_label(cur == v, l).clicked() {
                                    chosen = Some(v);
                                }
                            }
                        });
                    });
                    match chosen {
                        Some("custom") if !custom => {
                            cfg.hotkey = if self.custom_hotkey.is_empty() { "Alt+Space".into() } else { self.custom_hotkey.clone() };
                            self.custom_hotkey = cfg.hotkey.clone();
                        }
                        Some(v) if v != "custom" => cfg.hotkey = v.into(),
                        _ => {}
                    }
                    if !cfg.hotkey.starts_with("double-") {
                        let r = ui.add(egui::TextEdit::singleline(&mut self.custom_hotkey).desired_width(ui.available_width().min(260.0)).hint_text(tr("Combinazione, es. Ctrl+Shift+F")));
                        if r.lost_focus() && !self.custom_hotkey.trim().is_empty() {
                            cfg.hotkey = self.custom_hotkey.trim().to_string();
                        }
                        if self.hotkey_error {
                            ui.label(RichText::new(tr("Combinazione non valida o già in uso")).color(p.busy));
                        }
                    }
                    if cfg.hotkey.starts_with("double-") {
                        note(ui, tr("Premi due volte di seguito il tasto scelto, da qualsiasi programma."), p);
                    }
                });
                group(ui, tr("Avvio"), p, |ui| {
                    let mut auto = cfg.autostart.unwrap_or(false);
                    if switch(ui, &mut auto, tr("Avvia Scovo con Windows"), p).changed() {
                        platform::set_autostart(auto);
                        cfg.autostart = Some(auto);
                    }
                });
                if cfg!(windows) {
                    group(ui, tr("Esplora file"), p, |ui| {
                        if switch(ui, &mut cfg.explorer_menu, tr("Voce «Cerca con Scovo qui» nel menu del tasto destro"), p).changed() && !crate::explorer::set_menu(cfg.explorer_menu) {
                            let c = self.shared.ctx.clone();
                            self.toast(&c, tr("Non è stato possibile cambiare il menu di Esplora file"));
                        }
                        note(ui, tr("Su cartelle, dischi e spazio vuoto di una cartella; in Windows 11 è sotto «Mostra altre opzioni». Mostra subito il contenuto della cartella; con → e ← ti sposti tra le cartelle. Se Scovo è su una chiavetta, la voce si aggiorna a ogni avvio."), p);
                    });
                }
            }

            if page == 2 {
                // ----- where to search -----
                group(ui, tr("Dischi del PC"), p, |ui| {
                    switch(ui, &mut cfg.all_drives, tr("Tutti i dischi del PC (interni e USB)"), p);
                    if cfg.all_drives {
                        for r in status.roots.iter().filter(|r| r.path.len() <= 3) {
                            root_line(ui, &r.path, status, p, None);
                        }
                    }
                });
                group(ui, tr("Cartelle"), p, |ui| {
                    if cfg.locations.is_empty() {
                        note(ui, tr("Nessuna cartella aggiunta. Aggiungi cartelle del PC, dischi esterni, cartelle condivise o di un server (\\\\server\\cartella)."), p);
                    }
                    folder_rows(ui, &mut cfg.locations, status, p);
                    ui.add_space(4.0);
                    let r = ui.add(egui::TextEdit::singleline(&mut self.new_location).desired_width(ui.available_width()).hint_text(tr("Cartella, disco o percorso di rete (\\\\server\\cartella)")));
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if (ui.button(tr("Aggiungi")).clicked() || enter) && !self.new_location.trim().is_empty() {
                            add_location(&mut cfg.locations, self.new_location.trim());
                            self.new_location.clear();
                        }
                        if cfg!(windows) && ui.button(tr("Sfoglia…")).clicked() {
                            browse = true;
                        }
                    });
                });

                if self.cloud.is_none() {
                    self.cloud = Some(crate::cloud::detect());
                }
                let found = self.cloud.clone().unwrap_or_default();
                group(ui, tr("Cloud e rete"), p, |ui| {
                    if found.is_empty() {
                        note(ui, tr("Nessuna cartella di OneDrive, Google Drive, Dropbox o iCloud trovata su questo PC."), p);
                    }
                    for f in &found {
                        let low = f.path.to_lowercase();
                        let covered = (cfg.all_drives && f.path.as_bytes().get(1) == Some(&b':'))
                            || cfg.locations.iter().any(|l| l.enabled && is_under(&[l.path.to_lowercase()], &low));
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(f.service).strong());
                            if covered {
                                ui.label(RichText::new(tr("già inclusa")).color(p.text3));
                            } else if ui.small_button(tr("Aggiungi")).clicked() {
                                cfg.locations.push(Location { path: f.path.clone(), enabled: true });
                            }
                        });
                        note(ui, &f.path, p);
                    }
                    note(ui, tr("I file che sono solo online si trovano per nome, ma Scovo non ne legge il contenuto da solo, così non vengono scaricati. Per un NAS aggiungi il percorso di rete (\\\\server\\cartella). Dischi USB e cartelle di rete scollegati restano cercabili con l'elenco dell'ultima volta: i risultati sono segnati \"scollegato\"."), p);
                });

                group(ui, tr("Escludi"), p, |ui| {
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
                    let r = ui.add(egui::TextEdit::singleline(&mut self.new_exclude).desired_width(ui.available_width()).hint_text(tr("Nome di cartella o percorso completo")));
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if (ui.button(tr("Aggiungi")).clicked() || enter) && !self.new_exclude.trim().is_empty() {
                        cfg.exclude.push(self.new_exclude.trim().to_string());
                        self.new_exclude.clear();
                    }
                });

                group(ui, tr("Indice"), p, |ui| {
                    if cfg!(windows) {
                        switch(ui, &mut cfg.fast_index, tr("Leggi i dischi NTFS direttamente (pochi secondi, aggiornato in tempo reale)"), p);
                        ui.add_enabled_ui(cfg.fast_index, |ui| {
                            switch(ui, &mut cfg.fast_index_task, tr("Non chiedere il permesso a ogni avvio (attività pianificata su questo PC)"), p);
                        });
                        note(ui, tr("Scovo resta un programma normale: solo un piccolo aiutante legge i dischi con i permessi di amministratore. Togliendo la spunta, l'attività viene rimossa al prossimo avvio dell'indice."), p);
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(tr("Riscansiona le posizioni non in tempo reale ogni"));
                        ui.add(egui::DragValue::new(&mut cfg.rescan_minutes).range(0..=1440));
                        ui.label(tr("minuti (0 = mai)"));
                    });
                    if ui.button(tr("Ricostruisci indice ora")).clicked() {
                        rebuild_now = true;
                    }
                    // Several PCs on one stick: settings are shared, each PC has its index.
                    let me = Config::machine_dir().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    note(ui, &format!("{} {me}", tr("Indice di questo PC:")), p);
                    for (name, size) in Config::other_machines() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(format!("{} {name} · {}", tr("Indice di"), human_size(size))).size(12.5).color(p.text2));
                            if ui.small_button(tr("Elimina")).clicked() {
                                if let Err(e) = Config::remove_machine(&name) {
                                    crate::log::error(&format!("remove index of {name}: {e}"));
                                }
                            }
                        });
                    }
                });

                group(ui, tr("Condividi l'elenco delle cartelle"), p, |ui| {
                    note(ui, tr("Salva le cartelle e le esclusioni in un file .scovo. Chi lo apre con Scovo (doppio clic, trascinandolo nella finestra o con «Importa») si ritrova le stesse cartelle aggiunte alle sue. Le cartelle dentro la tua cartella utente diventano quelle dell'utente che importa."), p);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!cfg.locations.is_empty(), egui::Button::new(tr("Esporta…"))).clicked() {
                            export_now = true;
                        }
                        if ui.button(tr("Importa…")).clicked() {
                            import_now = true;
                        }
                    });
                });
            }

            if page == 3 {
                // ----- file contents and AI -----
                group(ui, tr("Contenuto dei file"), p, |ui| {
                    switch(ui, &mut cfg.content, tr("Cerca anche dentro i file (testo, codice, PDF, Word, Excel, PowerPoint, OpenDocument, ZIP, 7z, e-mail eml/msg/pst)"), p);
                    if !cfg.content {
                        return;
                    }
                    ui.label(tr("Cartelle in cui leggere i file"));
                    let roots = cfg.content_roots();
                    let mut remove = None;
                    for (i, r) in roots.iter().enumerate() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(r).strong());
                            if !cfg.content_roots.is_empty() && ui.small_button(tr("Rimuovi")).clicked() {
                                remove = Some(i);
                            }
                        });
                    }
                    if let Some(i) = remove {
                        cfg.content_roots.remove(i);
                    }
                    let r = ui.add(egui::TextEdit::singleline(&mut self.new_content_root).desired_width(ui.available_width()).hint_text(tr("Cartella in cui leggere i file")));
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if (ui.button(tr("Aggiungi")).clicked() || enter) && !self.new_content_root.trim().is_empty() {
                        if cfg.content_roots.is_empty() {
                            cfg.content_roots = cfg.content_roots();
                        }
                        cfg.content_roots.push(self.new_content_root.trim().to_string());
                        self.new_content_root.clear();
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(tr("Salta i file più grandi di"));
                        ui.add(egui::DragValue::new(&mut cfg.content_max_file_mb).range(1..=1024).suffix(" MB"));
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(tr("Dimensione massima dell'indice"));
                        ui.add(egui::DragValue::new(&mut cfg.content_max_total_mb).range(64..=65536).suffix(" MB"));
                    });
                    switch(ui, &mut cfg.content_ocr, tr("Testo in immagini e PDF scansionati (OCR, più lento)"), p);
                    if cfg.content_ocr && !crate::ocr::available() && cfg!(windows) {
                        ui.add(egui::Label::new(RichText::new(tr("Nessuna lingua OCR installata: aggiungila in Impostazioni di Windows → Lingua")).size(12.5).color(Color32::from_rgb(230, 160, 60))).wrap());
                    }
                    if let Some(c) = &self.engine.content {
                        ui.horizontal_wrapped(|ui| {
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
                });
                if cfg.content {
                    group(ui, tr("Quando leggere i file"), p, |ui| {
                        switch(ui, &mut cfg.pause_on_battery, tr("In pausa quando il PC va a batteria"), p);
                        switch(ui, &mut cfg.pause_when_busy, tr("In pausa quando il PC è occupato (CPU oltre il 70%)"), p);
                    });
                    section(ui, tr("Intelligenza artificiale locale"), p);
                    card(ui, p, |ui| self.semantic_settings(ui, &mut cfg, p));
                    card(ui, p, |ui| self.vision_settings(ui, &mut cfg, p));
                    note(ui, tr("I modelli girano sul tuo PC: nessun file viene inviato su internet."), p);
                }
            }

            if page == 4 {
                // ----- results -----
                group(ui, tr("Ordinamento"), p, |ui| {
                    let keys: Vec<(SortKey, &str)> = [SortKey::Relevance, SortKey::Name, SortKey::Modified, SortKey::Size, SortKey::Type].into_iter().map(|k| (k, tr(k.label()))).collect();
                    pick(ui, tr("Ordina per"), &mut cfg.sort.key, &keys);
                    switch(ui, &mut cfg.sort.descending, tr("Decrescente"), p);
                });
                group(ui, tr("Gruppi"), p, |ui| {
                    switch(ui, &mut cfg.group, tr("Raggruppa i risultati, in questo ordine:"), p);
                    let mut swap = None;
                    let n = cfg.group_order.len();
                    ui.add_enabled_ui(cfg.group, |ui| {
                        for (i, g) in cfg.group_order.iter().enumerate() {
                            ui.horizontal(|ui| {
                                if arrow_button(ui, 0, i > 0) {
                                    swap = Some((i, i - 1));
                                }
                                if arrow_button(ui, 1, i + 1 < n) {
                                    swap = Some((i, i + 1));
                                }
                                ui.label(format!("{}.  {}", i + 1, tr(g.label())));
                            });
                        }
                    });
                    if let Some((a, b)) = swap {
                        cfg.group_order.swap(a, b);
                    }
                });
                group(ui, tr("Filtri"), p, |ui| {
                    note(ui, tr("Scegli quali filtri mostrare e in che ordine. Clic = un filtro, Ctrl+clic = più filtri."), p);
                    let mut swap = None;
                    let n = cfg.filters.len();
                    for (i, f) in cfg.filters.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            if arrow_button(ui, 0, i > 0) {
                                swap = Some((i, i - 1));
                            }
                            if arrow_button(ui, 1, i + 1 < n) {
                                swap = Some((i, i + 1));
                            }
                            ui.checkbox(&mut f.visible, tr(cat::label(f.cat)));
                        });
                    }
                    if let Some((a, b)) = swap {
                        cfg.filters.swap(a, b);
                    }
                });
                if ui.link(tr("Sintassi di ricerca e scorciatoie (F1)")).clicked() {
                    self.help_open = true;
                }
            }

            if page == 5 {
                self.organize_ui(ui, &mut cfg, p);
            }

            if page == 6 {
                // ----- privacy and security -----
                group(ui, tr("Cartelle private"), p, |ui| {
                    note(ui, tr("I file dentro queste cartelle non compaiono nei risultati (né per nome, né per contenuto, né in anteprima) finché non le sblocchi con Windows Hello o con il PIN. Si richiudono dopo 5 minuti o quando chiudi Scovo."), p);
                    let mut remove = None;
                    for (i, f) in cfg.private_folders.iter().enumerate() {
                        ui.horizontal_wrapped(|ui| {
                            paint_lock(ui.painter(), ui.cursor().min + vec2(8.0, 10.0), p.text2);
                            ui.add_space(20.0);
                            ui.label(f);
                            if ui.small_button(tr("Rimuovi")).clicked() {
                                remove = Some(i);
                            }
                        });
                    }
                    if let Some(i) = remove {
                        cfg.private_folders.remove(i);
                    }
                    let r = ui.add(egui::TextEdit::singleline(&mut self.new_private).desired_width(ui.available_width()).hint_text(tr("Percorso della cartella")));
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if (ui.button(tr("Aggiungi")).clicked() || enter) && !self.new_private.trim().is_empty() {
                            cfg.private_folders.push(self.new_private.trim().to_string());
                            self.new_private.clear();
                        }
                        if cfg!(windows) && ui.button(tr("Sfoglia…")).clicked() {
                            self.shared.hold_focus();
                            if let Some(d) = platform::pick_folder(tr("Cartella privata"), None) {
                                cfg.private_folders.push(d);
                            }
                            self.shared.hold_focus();
                        }
                    });
                });
                group(ui, tr("PIN"), p, |ui| {
                    note(ui, tr("Serve solo se sul PC non c'è Windows Hello."), p);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(tr(if cfg.private_pin.is_empty() { "Nuovo PIN" } else { "Cambia PIN" }));
                        ui.add(egui::TextEdit::singleline(&mut self.new_pin).password(true).desired_width(90.0).hint_text("••••"));
                        let ok = self.new_pin.chars().count() >= 4;
                        if ui.add_enabled(ok, egui::Button::new(tr("Salva PIN"))).on_disabled_hover_text(tr("Almeno 4 caratteri")).clicked() {
                            cfg.private_pin = crate::private::hash_pin(&self.new_pin);
                            self.new_pin.clear();
                        }
                    });
                    if !cfg.private_pin.is_empty() && ui.small_button(tr("Togli PIN")).clicked() {
                        cfg.private_pin.clear();
                    }
                });
                group(ui, tr("Avvisi"), p, |ui| {
                    switch(ui, &mut cfg.guard, tr("Avvisami se molti file cambiano all'improvviso o sembrano cifrati (possibile ransomware)"), p);
                    note(ui, tr("Funziona con l'indice istantaneo NTFS. Scovo avvisa soltanto e non tocca i file."), p);
                });
                note(ui, tr("Nessuna telemetria: tutto resta sul tuo PC."), p);
            }

            if page == 7 {
                card(ui, p, |ui| self.plugin_settings(ui, &mut cfg, p));
            }

            if page == 8 {
                // ----- updates and about -----
                group(ui, tr("Informazioni"), p, |ui| {
                    ui.label(RichText::new(format!("Scovo {}", env!("CARGO_PKG_VERSION"))).size(15.0).strong());
                    ui.label(RichText::new(tr("Creato da Kushniriuk D.")).color(p.text2));
                    note(ui, tr("Gratuito e open source, licenza MIT. Nessuna telemetria: tutto resta sul tuo PC."), p);
                    ui.hyperlink_to("github.com/dimakushniriuk-art/profind", REPO_URL);
                });
                group(ui, tr("Aggiornamenti"), p, |ui| {
                    let pending = self.update.lock().clone();
                    let busy = self.update_state.lock().clone();
                    let state = self.update_check.lock().clone();
                    if let Some(u) = pending {
                        ui.label(RichText::new(format!("Scovo {} {}", u.version.trim_start_matches(['v', 'V']), tr("è disponibile"))).size(14.0).strong());
                        if let Some(msg) = &busy {
                            note(ui, msg, p);
                        } else {
                            ui.horizontal(|ui| {
                                let can = *self.can_update.get_or_insert_with(crate::update::can_write_here);
                                if ui.add_enabled(can, egui::Button::new(RichText::new(tr("Aggiorna ora")).strong()).fill(p.accent).corner_radius(8)).clicked() {
                                    self.install_update(u.clone());
                                }
                                if ui.button(tr("Novità")).clicked() {
                                    self.shared.hold_focus();
                                    platform::open(&u.notes_url);
                                }
                            });
                            note(ui, tr("Scarica la nuova versione, controlla che sia integra e riavvia Scovo. Le impostazioni restano."), p);
                        }
                    } else {
                        ui.horizontal(|ui| {
                            // Always visible, so it is clear where updates happen;
                            // it turns on only once a newer version is found.
                            ui.add_enabled(false, egui::Button::new(RichText::new(tr("Aggiorna ora")).strong()).corner_radius(8))
                                .on_disabled_hover_text(tr("Nessun aggiornamento disponibile"));
                            let checking = state == UpdateCheck::Checking;
                            if ui.add_enabled(!checking, egui::Button::new(tr("Cerca aggiornamenti")).corner_radius(8)).clicked() {
                                self.check_updates_now();
                            }
                            match state {
                                UpdateCheck::Checking => {
                                    ui.spinner();
                                    ui.label(RichText::new(tr("Controllo…")).color(p.text2));
                                }
                                UpdateCheck::Latest => {
                                    ui.label(RichText::new(tr("Hai già l'ultima versione")).color(p.text2));
                                }
                                UpdateCheck::Failed => {
                                    ui.label(RichText::new(tr("GitHub non risponde: controlla la connessione")).color(p.busy));
                                }
                                UpdateCheck::Idle => {}
                            }
                        });
                        note(ui, tr("Aggiorna ora si attiva quando c'è una versione nuova. Niente si installa senza il clic."), p);
                    }
                    ui.add_space(4.0);
                    switch(ui, &mut cfg.check_updates, tr("Controlla se ci sono nuove versioni"), p);
                    ui.add_enabled_ui(cfg.check_updates, |ui| {
                        switch(ui, &mut cfg.auto_update, tr("Installale da sola quando Scovo non è in uso (anche sulla chiavetta)"), p);
                    });
                    if cfg.auto_update && !self.can_update.get_or_insert_with(crate::update::can_write_here).to_owned() {
                        ui.add(egui::Label::new(RichText::new(tr("La cartella di Scovo è di sola lettura: gli aggiornamenti vanno installati a mano.")).size(12.5).color(p.busy)).wrap());
                    }
                    if crate::update::previous().is_some() {
                        note(ui, tr("Qualcosa non va dopo l'aggiornamento?"), p);
                        if ui.small_button(tr("Torna alla versione precedente")).clicked() {
                            match crate::update::rollback() {
                                Ok(()) => std::process::exit(0),
                                Err(e) => crate::log::error(&format!("rollback failed: {e}")),
                            }
                        }
                    }
                });
                group(ui, tr("Salute e memoria"), p, |ui| {
                    let mem = platform::memory_used();
                    let ix_bytes = self.engine.index.read().mem_bytes();
                    note(ui, &format!("{}: {} · {}: {}", tr("Memoria usata"), mem.map(human_size).unwrap_or_else(|| "?".into()), tr("di cui indice"), human_size(ix_bytes as u64)), p);
                    let health = self.engine.health.lock().clone();
                    match &health {
                        Some(h) => {
                            let when = human_date(h.at as i64 * 1000);
                            let state = if h.repaired {
                                tr("indice ricostruito perché non era più allineato al disco").to_string()
                            } else if h.healthy() {
                                format!("{} ({}/{} {})", tr("indice in ordine"), h.checked - h.missing, h.checked, tr("file controllati presenti"))
                            } else {
                                tr("indice da ricostruire").to_string()
                            };
                            note(ui, &format!("{}: {state} · {when} · {} ms", tr("Ultimo controllo"), h.took_ms), p);
                        }
                        None => note(ui, tr("Il primo controllo dell'indice parte 3 minuti dopo l'avvio, poi ogni 6 ore."), p),
                    }
                    if ui.button(tr("Controlla l'indice ora")).clicked() {
                        let e = self.engine.clone();
                        std::thread::spawn(move || {
                            e.health_check();
                        });
                    }
                });
                group(ui, tr("Problemi"), p, |ui| {
                    ui.horizontal_wrapped(|ui| {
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
                    note(ui, &format!("{} {}", tr("Impostazioni salvate in"), Config::path().display()), p);
                });
            }
            ui.add_space(12.0);
        });

        #[cfg(windows)]
        if browse {
            self.shared.hold_focus();
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                add_location(&mut cfg.locations, &dir.to_string_lossy());
            }
            self.shared.hold_focus();
        }
        #[cfg(not(windows))]
        let _ = browse;
        if export_now {
            self.shared.hold_focus();
            let pick = platform::save_file(tr("Esporta le cartelle di ricerca"), tr("Cartelle di Scovo"), crate::folders::EXT, &format!("{}.{}", tr("Cartelle di ricerca"), crate::folders::EXT));
            self.shared.hold_focus();
            if let Some(mut f) = pick {
                if f.extension().is_none() {
                    f.set_extension(crate::folders::EXT);
                }
                let c = self.shared.ctx.clone();
                match crate::folders::export(&cfg, &f) {
                    Ok(n) => self.toast(&c, format!("{n} {} {}", tr("cartelle salvate in"), f.display())),
                    Err(e) => self.toast(&c, format!("{}: {e}", tr("Impossibile salvare il file"))),
                }
            }
        }
        if import_now {
            self.shared.hold_focus();
            let pick = platform::pick_file(tr("Importa le cartelle di ricerca"), tr("Cartelle di Scovo"), crate::folders::EXT);
            self.shared.hold_focus();
            if let Some(f) = pick {
                let c = self.shared.ctx.clone();
                match crate::folders::read(&f) {
                    Ok(shared) => {
                        let n = crate::folders::merge(&mut cfg, &shared);
                        self.toast(&c, imported_msg(n, &f));
                    }
                    Err(e) => self.toast(&c, e),
                }
            }
        }

        if cfg.language != before.language {
            crate::i18n::set(cfg.language);
        }
        if cfg.hotkey != before.hotkey {
            platform::set_double_tap(&cfg.hotkey);
            #[cfg(windows)]
            {
                self.hotkey_error = !self.os.as_mut().is_some_and(|os| os.set_hotkey(&cfg.hotkey));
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

    /// First settings page: a search box and the list of pages, like the
    /// Settings app on a phone. Tapping a row opens that page.
    fn settings_home(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let r = ui.add(egui::TextEdit::singleline(&mut self.settings_query).desired_width(ui.available_width()).hint_text(tr("Cerca nelle impostazioni")));
        let q = self.settings_query.trim().to_lowercase();
        let hits: Vec<usize> = (0..SETTINGS_PAGES.len())
            .filter(|&k| {
                let (title, _, _, keys) = SETTINGS_PAGES[k];
                q.is_empty() || tr(title).to_lowercase().contains(&q) || keys.split(',').any(|w| tr(w.trim()).to_lowercase().contains(&q) || w.trim().to_lowercase().contains(&q))
            })
            .collect();
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            if let Some(&k) = hits.first() {
                self.settings_tab = k as u8;
            }
        }
        ui.add_space(6.0);
        if hits.is_empty() {
            note(ui, tr("Nessuna impostazione trovata"), p);
            return;
        }
        card(ui, p, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let w = ui.available_width();
            for (n, &k) in hits.iter().enumerate() {
                let (title, icon, rgb, _) = SETTINGS_PAGES[k];
                let (row, resp) = ui.allocate_exact_size(vec2(w, 44.0), Sense::click());
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, tr(title)));
                if resp.hovered() || resp.has_focus() {
                    ui.painter().rect_filled(row.expand2(vec2(6.0, 0.0)), CornerRadius::same(8), p.chip_hover);
                }
                let ic = Rect::from_min_size(pos2(row.left(), row.center().y - 14.0), vec2(28.0, 28.0));
                ui.painter().rect_filled(ic, CornerRadius::same(7), Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
                paint_settings_icon(ui.painter(), ic, icon);
                ui.painter().text(pos2(ic.right() + 12.0, row.center().y), Align2::LEFT_CENTER, tr(title), FontId::proportional(15.0), p.text);
                let c = pos2(row.right() - 8.0, row.center().y);
                ui.painter().line(vec![c + vec2(-4.0, -5.0), c, c + vec2(-4.0, 5.0)], Stroke::new(1.8, p.text3));
                if n + 1 < hits.len() {
                    ui.painter().hline(ic.right() + 12.0..=row.right(), row.bottom(), Stroke::new(1.0, p.line));
                }
                if resp.clicked() {
                    self.settings_tab = k as u8;
                }
            }
        });
        ui.add_space(10.0);
        if ui.link(tr("Sintassi di ricerca e scorciatoie (F1)")).clicked() {
            self.help_open = true;
        }
    }
}

pub const REPO_URL: &str = "https://github.com/dimakushniriuk-art/profind";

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

/// Like `report_url`, with the crash and the end of the log already in it.
fn crash_report_url(log: &str) -> String {
    let enc = |s: &str| -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    // Browsers and GitHub cut very long addresses: keep the end of the log.
    let mut log = log.to_string();
    if log.len() > 4000 {
        let cut = log.len() - 4000;
        let cut = (cut..log.len()).find(|&i| log.is_char_boundary(i)).unwrap_or(cut);
        log = log[cut..].to_string();
    }
    format!("{}&title={}&what={}&log={}", report_url(), enc("Scovo si è chiuso da solo"), enc("Scovo si è chiuso per un errore (segnalazione automatica al riavvio)."), enc(&log))
}

const SYNTAX: &[(&str, &str, &str)] = &[
    ("fattura 2026", "tutte le parole nel nome, in qualsiasi ordine", "all words in the name, any order"),
    ("\"rapporto finale\"", "frase esatta", "exact phrase"),
    ("foto|video   foto OR video", "una delle alternative", "either alternative"),
    ("-bozza   NOT bozza", "escludi i nomi che contengono la parola", "exclude names containing the word"),
    ("*.pdf   img_????.jpg", "caratteri jolly sul nome intero", "wildcards on the whole name"),
    ("regex:^IMG_\\d+   /^IMG_\\d+$/", "espressione regolare", "regular expression"),
    ("clienti\\2026   path:progetti", "cerca nel percorso completo", "search the full path"),
    ("ext:pdf,docx", "estensioni", "extensions"),
    ("type:immagine", "tipo (cartella, pdf, documento, foglio…)", "type (folder, pdf, document, sheet…)"),
    ("size:>10mb   size:1mb..50mb", "dimensione", "size"),
    ("date:oggi   date:settimana-scorsa   date:marzo", "data di modifica", "date modified"),
    ("autore:rossi   titolo:bilancio", "autore o artista, titolo (Office, PDF, musica)", "author or artist, title (Office, PDF, music)"),
    ("fotocamera:canon   gps:", "fotocamera e foto con posizione (EXIF)", "camera and photos with location (EXIF)"),
    ("durata:>10m   durata:1m..5m", "durata di audio e video", "length of audio and video"),
    ("pdf di marzo sulle fatture", "linguaggio naturale, in italiano o inglese", "plain language, Italian or English"),
    ("folder:   file:", "solo cartelle / solo file", "folders only / files only"),
    ("raccolta:viaggio   raccolta:", "file di una raccolta / di tutte", "files in a collection / in all of them"),
    ("recenti:   recenti:pdf", "aperti di recente da Scovo, dal più recente", "recently opened from Scovo, latest first"),
    ("foto:\"cane in spiaggia\"   foto con un cane", "foto per quello che mostrano (IA locale)", "photos by what they show (local AI)"),
    ("simili:\"C:\\foto\\mare.jpg\"", "file simili a questo (Ctrl+Shift+S)", "files similar to this one (Ctrl+Shift+S)"),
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
    ui.add_space(12.0);
    ui.label(RichText::new(title.to_uppercase()).size(12.0).strong().color(p.text3));
}

/// The settings list (title, icon, icon colour, search words). The index is
/// the page number kept in `settings_tab`.
pub const SETTINGS_HOME: u8 = 255;
const SETTINGS_PAGES: &[(&str, u8, [u8; 3], &str)] = &[
    ("Aspetto", 0, [10, 132, 255], "Tema, Colore, Vetro, Contrasto elevato, Dimensione testo, Righe, Larghezza della finestra, Lingua, scuro, chiaro"),
    ("Tasti e avvio", 1, [142, 142, 147], "Scorciatoia, Avvio, Doppio Ctrl, Windows, hotkey"),
    ("Cartelle di ricerca", 2, [52, 199, 89], "Dove cercare, Dischi e cartelle, Cartelle di rete, Server, Cloud e rete, Escludi, Indice, NAS, OneDrive, USB, NTFS, Ricostruisci indice ora, Esporta, Importa, Condividi"),
    ("Contenuto e IA", 3, [255, 149, 0], "Contenuto dei file, OCR, Intelligenza artificiale locale, PDF, Word, batteria, foto"),
    ("Risultati", 4, [88, 86, 214], "Ordinamento, Gruppi, Filtri, Ordina per, Sintassi di ricerca"),
    ("Organizza", 5, [255, 204, 0], "Regole automatiche, Pulizia guidata, Raccolte, Cronologia"),
    ("Privacy e sicurezza", 6, [255, 59, 48], "Cartelle private, PIN, Windows Hello, Avvisi, ransomware"),
    ("Plugin", 7, [175, 82, 222], "WebAssembly, wasm, Rust"),
    ("Aggiornamenti e info", 8, [100, 100, 110], "Informazioni, Aggiornamenti, Salute e memoria, Segnala un problema, log, versione, licenza, Kushniriuk"),
];

/// Title shown in the header for a settings page.
pub fn settings_title(page: u8) -> &'static str {
    SETTINGS_PAGES.get(page as usize).map(|p| tr(p.0)).unwrap_or_else(|| tr("Impostazioni"))
}

/// White pictogram on a settings icon tile.
fn paint_settings_icon(painter: &egui::Painter, r: Rect, icon: u8) {
    let c = r.center();
    let w = Color32::WHITE;
    let s = Stroke::new(1.8, w);
    match icon {
        // appearance: half-filled circle
        0 => {
            painter.circle_stroke(c, 7.5, s);
            let pts: Vec<Pos2> = (0..=16).map(|k| {
                let a = std::f32::consts::PI * (0.5 + k as f32 / 16.0);
                c + vec2(a.cos(), a.sin()) * 7.5
            }).collect();
            painter.add(Shape::convex_polygon(pts, w, Stroke::NONE));
        }
        // keys: a key cap with a power line
        1 => {
            painter.rect_stroke(Rect::from_center_size(c, vec2(16.0, 12.0)), CornerRadius::same(3), s, egui::StrokeKind::Middle);
            painter.hline(c.x - 4.0..=c.x + 4.0, c.y + 2.0, s);
        }
        // where to search: drive
        2 => {
            painter.rect_stroke(Rect::from_center_size(c, vec2(16.0, 10.0)), CornerRadius::same(2), s, egui::StrokeKind::Middle);
            painter.circle_filled(c + vec2(4.5, 0.0), 1.6, w);
        }
        // contents: page with lines
        3 => {
            painter.rect_stroke(Rect::from_center_size(c, vec2(12.0, 16.0)), CornerRadius::same(2), s, egui::StrokeKind::Middle);
            for dy in [-3.0, 0.5, 4.0] {
                painter.hline(c.x - 3.0..=c.x + 3.0, c.y + dy, Stroke::new(1.4, w));
            }
        }
        // results: list
        4 => {
            for dy in [-5.0, 0.0, 5.0] {
                painter.circle_filled(c + vec2(-6.0, dy), 1.5, w);
                painter.hline(c.x - 3.0..=c.x + 7.0, c.y + dy, s);
            }
        }
        // organize: folder
        5 => {
            let body = Rect::from_center_size(c + vec2(0.0, 1.5), vec2(17.0, 11.0));
            painter.rect_filled(Rect::from_min_size(body.min - vec2(0.0, 3.0), vec2(7.0, 4.0)), CornerRadius::same(1), w);
            painter.rect_filled(body, CornerRadius::same(2), w);
        }
        // privacy: lock
        6 => paint_lock(painter, c, w),
        // plugins: four blocks
        7 => {
            for (dx, dy) in [(-4.0, -4.0), (4.0, -4.0), (-4.0, 4.0), (4.0, 4.0)] {
                painter.rect_filled(Rect::from_center_size(c + vec2(dx, dy), vec2(6.0, 6.0)), CornerRadius::same(1), w);
            }
        }
        // info: "i" in a circle
        _ => {
            painter.circle_stroke(c, 8.0, s);
            painter.circle_filled(c + vec2(0.0, -4.0), 1.4, w);
            painter.vline(c.x, c.y - 1.0..=c.y + 4.5, s);
        }
    }
}

/// Rounded block that holds a group of settings.
fn card<R>(ui: &mut egui::Ui, p: &Palette, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(p.chip)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 10.0;
            add(ui)
        })
        .inner
}

/// Grey heading followed by a rounded block.
fn group<R>(ui: &mut egui::Ui, title: &str, p: &Palette, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    section(ui, title, p);
    card(ui, p, add)
}

/// Small grey explanation that wraps to the width.
fn note(ui: &mut egui::Ui, text: &str, p: &Palette) {
    ui.add(egui::Label::new(RichText::new(text).size(12.5).color(p.text3)).wrap());
}

/// On/off switch on the left with its label next to it (wraps).
fn switch(ui: &mut egui::Ui, on: &mut bool, label: &str, p: &Palette) -> egui::Response {
    let sw = vec2(36.0, 20.0);
    let gap = 10.0;
    let w = ui.available_width();
    let galley = egui::WidgetText::from(label).into_galley(ui, Some(egui::TextWrapMode::Wrap), w - sw.x - gap, egui::TextStyle::Body);
    let h = galley.size().y.max(sw.y);
    let (rect, mut resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let enabled = ui.is_enabled();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, enabled, *on, label));
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let line_h = ui.text_style_height(&egui::TextStyle::Body);
    let top = rect.top() + ((line_h.max(sw.y) - sw.y) / 2.0);
    let s = Rect::from_min_size(pos2(rect.left(), top), sw);
    let dim = |c: Color32| if enabled { c } else { c.gamma_multiply(0.45) };
    let off = p.text3.gamma_multiply(0.45);
    let fill = off.lerp_to_gamma(p.accent, t);
    ui.painter().rect_filled(s, CornerRadius::same(10), dim(fill));
    if resp.has_focus() {
        ui.painter().rect_stroke(s.expand(2.0), CornerRadius::same(12), Stroke::new(1.5, p.accent), egui::StrokeKind::Outside);
    }
    let x = egui::lerp(s.left() + 10.0..=s.right() - 10.0, t);
    ui.painter().circle_filled(pos2(x, s.center().y), 8.0, dim(Color32::WHITE));
    let text_top = rect.top() + ((sw.y - line_h).max(0.0) / 2.0);
    ui.painter().galley(pos2(s.right() + gap, text_top), galley, dim(p.text));
    resp
}

/// Label followed by a drop-down list, both on the left.
fn pick<T: PartialEq + Copy>(ui: &mut egui::Ui, label: &str, val: &mut T, opts: &[(T, &str)]) -> bool {
    let before = *val;
    ui.horizontal_wrapped(|ui| {
        ui.label(label);
        let cur = opts.iter().find(|o| o.0 == *val).map(|o| o.1).unwrap_or("");
        egui::ComboBox::from_id_salt(label).selected_text(cur).show_ui(ui, |ui| {
            for (v, l) in opts {
                ui.selectable_value(val, *v, *l);
            }
        });
    });
    *val != before
}

fn root_line(ui: &mut egui::Ui, path: &str, status: &Status, p: &Palette, remove: Option<&mut dyn FnMut()>) {
    ui.horizontal_wrapped(|ui| {
        let info = status.roots.iter().find(|r| r.path.trim_end_matches(['\\', '/']).eq_ignore_ascii_case(path.trim_end_matches(['\\', '/'])));
        let (dot, text) = match info {
            Some(r) if r.mode == "mft" => (p.ok, format!("{} · {} {}", tr("istantaneo"), thousands(r.count as u64), tr("elementi"))),
            Some(r) if r.mode == "watch" => (p.ok, format!("{} · {} {}", tr("segue le modifiche"), thousands(r.count as u64), tr("elementi"))),
            Some(r) if r.mode == "scan" => (p.busy, format!("{} · {} {}", tr("scansione"), thousands(r.count as u64), tr("elementi"))),
            Some(r) if r.mode == "saved" => (p.ok, format!("{} · {} {}", tr("rete, elenco salvato e aggiornato ogni 10 min"), thousands(r.count as u64), tr("elementi"))),
            Some(r) if r.count > 0 => (Color32::from_rgb(255, 159, 10), format!("{} · {} {}", tr("scollegato"), thousands(r.count as u64), tr("elementi"))),
            Some(_) => (Color32::from_rgb(255, 69, 58), tr("non raggiungibile").to_string()),
            None => (p.text3, if status.indexing { tr("Indicizzazione…").to_string() } else { String::new() }),
        };
        let (r, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 3.5, dot);
        ui.label(RichText::new(path).strong());
        ui.label(RichText::new(text).size(12.5).color(p.text3));
        if let Some(remove) = remove {
            if ui.small_button(tr("Rimuovi")).clicked() {
                remove();
            }
        }
    });
}

/// Windows backdrop behind the window: None = solid look (nothing),
/// Some(0) clear glass, Some(1) Acrylic, Some(2) Mica.
#[cfg(windows)]
fn apply_glass(frame: &eframe::Frame, hwnd: isize, dark: bool, kind: Option<u8>) {
    use window_vibrancy::{apply_acrylic, apply_blur, apply_mica, clear_acrylic, clear_blur, clear_mica};
    let _ = clear_acrylic(frame);
    let _ = clear_mica(frame);
    let _ = clear_blur(frame);
    // Windows 11 22H2 and later draw Mica and Acrylic as the window's
    // system backdrop, which only covers the frame: this window has none,
    // so without extending the frame over the whole window nothing shows.
    let system_backdrop = platform::windows_build() >= 22523;
    platform::extend_frame(hwnd, false);
    let Some(kind) = kind else { return };
    // Mica exists from Windows 11 on; elsewhere the clear glass is used.
    if kind == 2 && apply_mica(frame, Some(dark)).is_ok() {
        platform::extend_frame(hwnd, system_backdrop);
        return;
    }
    if kind == 1 {
        let tint = if dark { (20, 20, 26, 60) } else { (240, 240, 245, 50) };
        if apply_acrylic(frame, Some(tint)).is_ok() {
            platform::extend_frame(hwnd, system_backdrop);
            return;
        }
    }
    // Clear glass: Windows only blurs what is behind; the tint is painted
    // by Scovo itself, so the window really is see-through.
    let _ = apply_blur(frame, Some((0, 0, 0, 0)));
}

#[cfg(not(windows))]
fn apply_glass(_: &eframe::Frame, _: isize, _: bool, _: Option<u8>) {}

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

/// A small folder outline.
fn paint_folder_outline(painter: &egui::Painter, c: Pos2, color: Color32) {
    let s = Stroke::new(1.5, color);
    let body = Rect::from_center_size(c + vec2(0.0, 1.5), vec2(15.0, 10.5));
    painter.rect_stroke(body, CornerRadius::same(2), s, StrokeKind::Middle);
    painter.line_segment([body.left_top() + vec2(1.0, 0.0), body.left_top() + vec2(4.0, -3.0)], s);
    painter.line_segment([body.left_top() + vec2(4.0, -3.0), body.left_top() + vec2(7.5, -3.0)], s);
    painter.line_segment([body.left_top() + vec2(7.5, -3.0), body.left_top() + vec2(9.0, 0.0)], s);
}

/// Two overlapping sheets.
fn paint_copy_glyph(painter: &egui::Painter, c: Pos2, color: Color32) {
    let s = Stroke::new(1.5, color);
    painter.rect_stroke(Rect::from_center_size(c + vec2(2.0, 2.0), vec2(10.0, 12.0)), CornerRadius::same(2), s, StrokeKind::Middle);
    painter.rect_stroke(Rect::from_center_size(c + vec2(-2.0, -2.0), vec2(10.0, 12.0)), CornerRadius::same(2), s, StrokeKind::Middle);
}

/// A five-pointed star, filled or outlined.
/// Searches the ▾ menu shows before "Mostra tutte".
const HISTORY_SHORT: usize = 10;

fn paint_star(painter: &egui::Painter, c: Pos2, r: f32, filled: bool, color: Color32) {
    let pts: Vec<Pos2> = (0..10)
        .map(|k| {
            let a = std::f32::consts::PI * (k as f32) / 5.0 - std::f32::consts::FRAC_PI_2;
            let rr = if k % 2 == 0 { r } else { r * 0.45 };
            c + vec2(a.cos() * rr, a.sin() * rr)
        })
        .collect();
    if filled {
        // Convex fan from the centre: the star itself is not convex.
        for k in 0..10 {
            painter.add(egui::Shape::convex_polygon(vec![c, pts[k], pts[(k + 1) % 10]], color, Stroke::NONE));
        }
    } else {
        painter.add(egui::Shape::closed_line(pts, Stroke::new(1.4, color)));
    }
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

enum TileClick {
    None,
    /// "Tutti": no type filter.
    All,
    Cat(u8, bool),
}

/// Space between tiles, sideways and between rows.
const TILE_GAP: f32 = 6.0;
/// Margin on the left and right of the tile rows.
const TILE_PAD: f32 = 14.0;

/// How the type tiles fit in `width`: (rows, tiles per row, tile width).
/// All tiles are always shown: when one row would make them too narrow,
/// they wrap onto more rows, as evenly as possible.
fn tile_grid(width: f32, tiles: usize, labels: bool) -> (usize, usize, f32) {
    let th = if labels { TILES_LABELS_H } else { TILES_H } - 12.0;
    // Wide enough for the icon (and, with names, for a short name).
    let min_w = if labels { 50.0 } else { 34.0 };
    let max_w = th * 1.25;
    let avail = (width - 2.0 * TILE_PAD).max(min_w);
    let tiles = tiles.max(1);
    let mut rows = 1;
    loop {
        let per_row = tiles.div_ceil(rows);
        let tw = (avail - (per_row as f32 - 1.0) * TILE_GAP) / per_row as f32;
        if tw >= min_w || per_row == 1 {
            return (rows, per_row, tw.min(max_w));
        }
        rows += 1;
    }
}

/// Height of the tile area for `tiles` tiles in `width`.
fn tiles_height(width: f32, tiles: usize, labels: bool) -> f32 {
    let row = if labels { TILES_LABELS_H } else { TILES_H } - 12.0;
    let (rows, _, _) = tile_grid(width, tiles, labels);
    rows as f32 * row + (rows as f32 - 1.0) * TILE_GAP + 12.0
}

/// Small file-type tiles under the search box: "Tutti" first, then every
/// visible type with its real Windows icon. Nothing is hidden behind a
/// "more" button: in a narrow window the tiles wrap onto more rows. Names
/// under the icons only if `labels`; otherwise the name shows on hover.
fn draw_tiles(ui: &mut egui::Ui, area: Rect, types: &[u8], active: &[u8], labels: bool, p: &Palette) -> TileClick {
    // Slots: 0 = Tutti, 1..=n = types.
    let slots = types.len() + 1;
    let th = if labels { TILES_LABELS_H } else { TILES_H } - 12.0;
    let (_, per_row, tw) = tile_grid(area.width(), slots, labels);
    let mut out = TileClick::None;
    let painter = ui.painter().clone();
    for i in 0..slots {
        let (row, col) = (i / per_row, i % per_row);
        // Each row is centred; the last one may hold fewer tiles.
        let in_row = (slots - row * per_row).min(per_row);
        let row_w = in_row as f32 * tw + (in_row as f32 - 1.0) * TILE_GAP;
        let left = area.center().x - row_w / 2.0;
        let r = Rect::from_min_size(
            pos2(left + col as f32 * (tw + TILE_GAP), area.top() + 6.0 + row as f32 * (th + TILE_GAP)),
            vec2(tw, th),
        );
        let is_all = i == 0;
        let cat = (!is_all).then(|| types[i - 1]);
        let on = match cat {
            None => active.is_empty(),
            Some(c) => active.contains(&c),
        };
        let name = match cat {
            None => tr("Tutti").to_string(),
            Some(c) => tr(cat::label(c)).to_string(),
        };
        let resp = ui.interact(r, ui.scope_id().with(("tile", i)), Sense::click());
        // Screen readers: the tile's name and whether its filter is on.
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &name));
        let fill = if on {
            p.accent_soft
        } else if resp.hovered() {
            p.chip_hover
        } else {
            p.chip
        };
        painter.rect_filled(r, CornerRadius::same(10), fill);
        if on {
            painter.rect_stroke(r, CornerRadius::same(10), Stroke::new(1.2, p.accent.gamma_multiply(0.7)), StrokeKind::Inside);
        }
        let side = if labels { (th * 0.5).min(tw * 0.62) } else { (th * 0.6).min(tw * 0.66) };
        let cy = if labels { r.top() + th * 0.40 } else { r.center().y };
        let icon = Rect::from_center_size(pos2(r.center().x, cy), vec2(side, side));
        match cat {
            None => {
                // Four small squares: everything.
                let q = side * 0.42;
                let g = side * 0.12;
                for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    let c = icon.center() + vec2(dx * (q + g) / 2.0, dy * (q + g) / 2.0);
                    painter.rect_filled(Rect::from_center_size(c, vec2(q, q)), CornerRadius::same(3), if on { p.accent } else { p.text2 });
                }
            }
            Some(c) => {
                let sample = sample_name(c);
                draw_icon(&painter, icon, c, extension(sample), sample, c == cat::FOLDER);
            }
        }
        if labels {
            let family = if on { theme::bold() } else { FontFamily::Proportional };
            // Long names get a smaller font to fit the tile, down to 8.5 pt;
            // past that they are cut to the tile, not drawn over the next one.
            let fit = tw - 6.0;
            let wide = painter.layout_no_wrap(name.clone(), FontId::new(10.5, family.clone()), p.text).size().x;
            let size = if wide > fit { (10.5 * fit / wide).max(8.5) } else { 10.5 };
            let font = FontId::new(size, family);
            let clip = painter.with_clip_rect(r.shrink2(vec2(2.0, 0.0)));
            clip.text(pos2(r.center().x, r.bottom() - th * 0.16), Align2::CENTER_CENTER, &name, font, if on { p.text } else { p.text2 });
        }
        let resp = resp.on_hover_text(&name);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            out = match cat {
                None => TileClick::All,
                Some(c) => TileClick::Cat(c, ui.input(|i| i.modifiers.command)),
            };
        }
    }
    out
}

/// A made-up file name whose Windows icon stands for the category.
fn sample_name(c: u8) -> &'static str {
    match c {
        cat::PDF => "x.pdf",
        cat::WORD => "x.docx",
        cat::SHEET => "x.xlsx",
        cat::SLIDES => "x.pptx",
        cat::DAT => "x.dat",
        cat::CSV => "x.csv",
        cat::MDB => "x.mdb",
        cat::DOCUMENT => "x.txt",
        cat::IMAGE => "x.jpg",
        cat::VIDEO => "x.mp4",
        cat::AUDIO => "x.mp3",
        cat::ARCHIVE => "x.zip",
        cat::CODE => "x.json",
        cat::APP => "x.exe",
        _ => "",
    }
}

fn fit_rect(size: egui::Vec2, area: Rect) -> Rect {
    let scale = (area.width() / size.x).min(area.height() / size.y).min(2.0);
    Rect::from_center_size(area.center(), size * scale)
}

/// Sort buttons on the left, group and preview switches on the right.
enum BarClick {
    Sort(SortKey),
    Group,
    Grid,
}

/// "Ordina" menu on the right of the count line: sort keys and groups.
fn draw_sort_menu(ui: &mut egui::Ui, r: Rect, cfg: &Config, p: &Palette, images: bool) -> Option<BarClick> {
    let label = format!("{}: {}", tr("Ordina"), tr(cfg.sort.key.label()));
    let g = ui.painter().layout_no_wrap(label, FontId::proportional(13.0), p.text2);
    let br = Rect::from_min_size(pos2(r.right() - 16.0 - g.size().x - 14.0, r.center().y - 11.0), vec2(g.size().x + 14.0, 22.0));
    let resp = ui.interact(br, ui.scope_id().with("sort-menu"), Sense::click());
    ui.painter().rect_filled(br, CornerRadius::same(7), if resp.hovered() { p.chip_hover } else { p.chip });
    ui.painter().galley(br.center() - g.size() / 2.0, g, p.text2);
    let mut out = None;
    if images {
        // List / grid switch, painted: three lines or four squares.
        let gb = Rect::from_min_size(pos2(br.left() - 30.0, br.top()), vec2(24.0, 22.0));
        let tip = tr(if cfg.grid { "Mostra come elenco" } else { "Mostra come griglia di miniature" });
        let gr = ui.interact(gb, ui.scope_id().with("grid-toggle"), Sense::click()).on_hover_text(tip);
        gr.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, cfg.grid, tr("Griglia di miniature")));
        ui.painter().rect_filled(gb, CornerRadius::same(7), if gr.hovered() { p.chip_hover } else { p.chip });
        let c = gb.center();
        if cfg.grid {
            for k in 0..3 {
                let y = c.y - 4.0 + k as f32 * 4.0;
                ui.painter().line_segment([pos2(c.x - 5.0, y), pos2(c.x + 5.0, y)], Stroke::new(1.5, p.text2));
            }
        } else {
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                ui.painter().rect_filled(Rect::from_center_size(c + vec2(dx * 3.0, dy * 3.0), vec2(4.5, 4.5)), CornerRadius::same(1), p.text2);
            }
        }
        if gr.clicked() {
            out = Some(BarClick::Grid);
        }
    }
    egui::Popup::menu(&resp).show(|ui| {
        ui.set_min_width(190.0);
        for key in [SortKey::Relevance, SortKey::Name, SortKey::Modified, SortKey::Size, SortKey::Type] {
            let on = cfg.sort.key == key;
            let dir = if on && key != SortKey::Relevance { if cfg.sort.descending { format!(" ({})", tr("decrescente")) } else { format!(" ({})", tr("crescente")) } } else { String::new() };
            if ui.selectable_label(on, format!("{}{dir}", tr(key.label()))).clicked() {
                out = Some(BarClick::Sort(key));
            }
        }
        ui.separator();
        if ui.checkbox(&mut cfg.group.clone(), tr("Gruppi")).clicked() {
            out = Some(BarClick::Group);
        }
    });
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

/// One thumbnail in the image grid, name underneath.
#[allow(clippy::too_many_arguments)]
fn draw_tile(ui: &mut egui::Ui, it: &Item, size: f32, selected: bool, scroll: bool, look: &RowLook, thumbs: &crate::thumbs::Thumbs, p: &Palette) -> Option<RowAction> {
    let (r, resp) = ui.allocate_exact_size(vec2(size, size + 22.0), Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, selected || look.marked, format!("{}, {}", it.name, it.dir)));
    if scroll {
        resp.scroll_to_me(None);
    }
    let mut action = None;
    if ui.is_rect_visible(r) {
        let painter = ui.painter_at(r.expand(1.0));
        let pic = Rect::from_min_size(r.min, vec2(size, size));
        let bg = if look.marked { p.accent_soft } else if selected { p.sel } else if resp.hovered() { p.chip_hover } else { p.chip };
        painter.rect_filled(pic, CornerRadius::same(10), bg);
        let ext = if it.is_dir { "" } else { extension(&it.name) };
        match (!it.is_dir).then(|| thumbs.get(&it.path)).flatten() {
            Some(Some(tex)) => {
                // Fit inside the square, keeping the shape.
                let t = tex.resolution_vec2();
                let k = ((size - 8.0) / t.x).min((size - 8.0) / t.y);
                let img = Rect::from_center_size(pic.center(), t * k);
                painter.image(tex.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            Some(None) | None => {
                let icon = Rect::from_center_size(pic.center(), vec2(40.0, 40.0));
                draw_icon(&painter, icon, it.cat, ext, &it.path, it.is_dir);
            }
        }
        if selected || look.marked {
            painter.rect_stroke(pic, CornerRadius::same(10), Stroke::new(2.0, p.accent), StrokeKind::Inside);
        }
        if look.tags.iter().any(|t| t == crate::tags::FAVORITE) {
            paint_star(&painter, pic.right_top() + vec2(-10.0, 10.0), 6.5, true, p.accent);
        }
        let mut job = LayoutJob::simple_singleline(it.name.clone(), FontId::proportional(12.0), if selected { p.text } else { p.text2 });
        job.wrap = egui::text::TextWrapping::truncate_at_width(size - 4.0);
        job.halign = egui::Align::Center;
        let g = painter.layout_job(job);
        painter.galley(pos2(pic.center().x, pic.bottom() + 4.0), g, p.text2);
    }
    if resp.clicked() {
        action = Some(RowAction::Select);
    }
    if resp.double_clicked() {
        action = Some(RowAction::Open);
    }
    if resp.drag_started() && cfg!(windows) {
        action = Some(RowAction::Drag);
    }
    if let Some(a) = row_menu(&resp, it, look) {
        action = Some(a);
    }
    action
}

#[allow(clippy::too_many_arguments)]
fn draw_row(
    ui: &mut egui::Ui,
    it: &Item,
    selected: bool,
    scroll: bool,
    terms: &[String],
    p: &Palette,
    rename: Option<&mut String>,
    look: &RowLook,
) -> Option<RowAction> {
    let editing = rename.is_some();
    // (row height, icon size, name y, second line y, small font, side lines y)
    let (row_h, isz, name_y, line_y, small, side) = if look.compact { (36.0, 24.0, 2.0, 19.0, 11.5, (11.0, 25.0)) } else { (ROW_H, 32.0, 7.0, 27.0, 12.5, (15.0, 32.0)) };
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, row_h), Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, selected || look.marked, format!("{}, {}", it.name, it.dir)));
    if scroll {
        resp.scroll_to_me(None);
    }
    if !ui.is_rect_visible(r) {
        return None;
    }
    let painter = ui.painter_at(r.expand(1.0));
    if look.marked {
        painter.rect_filled(r, CornerRadius::same(10), p.accent_soft);
        painter.rect_stroke(r, CornerRadius::same(10), Stroke::new(1.0, p.accent), StrokeKind::Inside);
    } else if selected {
        painter.rect_filled(r, CornerRadius::same(10), p.sel);
        painter.rect_stroke(r, CornerRadius::same(10), Stroke::new(1.0, p.line), StrokeKind::Inside);
    } else if resp.hovered() {
        painter.rect_filled(r, CornerRadius::same(10), p.chip);
    }

    let icon = Rect::from_min_size(pos2(r.left() + 8.0, r.center().y - isz / 2.0), vec2(isz, isz));
    let ext = if it.is_dir { "" } else { extension(&it.name) };
    draw_icon(&painter, icon, it.cat, ext, &it.path, it.is_dir);
    if look.tags.iter().any(|t| t == crate::tags::FAVORITE) {
        paint_star(&painter, icon.right_top() + vec2(-2.0, 3.0), 6.0, true, p.accent);
    }
    if look.marked {
        let c = icon.left_bottom() + vec2(3.0, -3.0);
        painter.circle_filled(c, 7.0, p.accent);
        painter.line_segment([c + vec2(-3.2, 0.0), c + vec2(-0.8, 2.5)], Stroke::new(1.6, Color32::WHITE));
        painter.line_segment([c + vec2(-0.8, 2.5), c + vec2(3.4, -2.6)], Stroke::new(1.6, Color32::WHITE));
    }

    let side_x = r.right() - 12.0;
    let mut quick = None;
    if ui.rect_contains_pointer(r) && rename.is_none() {
        // Pointer over the row: "show in folder" and "copy" instead of size and date.
        let bs = if look.compact { 24.0 } else { 28.0 };
        let b1 = Rect::from_center_size(pos2(side_x - 14.0, r.center().y), vec2(bs, bs));
        let b2 = b1.translate(vec2(-34.0, 0.0));
        for (b, a, tip) in [(b1, RowAction::Reveal, tr("Mostra nella cartella")), (b2, RowAction::CopyFile, tr("Copia file"))] {
            let br = ui.interact(b, ui.scope_id().with((&it.path, tip)), Sense::click()).on_hover_text(tip);
            br.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
            painter.rect_filled(b, CornerRadius::same(8), if br.hovered() { p.accent_soft } else { p.chip_hover });
            if matches!(a, RowAction::Reveal) {
                paint_folder_outline(&painter, b.center(), p.text2);
            } else {
                paint_copy_glyph(&painter, b.center(), p.text2);
            }
            if br.clicked() {
                quick = Some(a);
            }
        }
    } else {
        let size = it.size.map(human_size).unwrap_or_default();
        let date = it.modified.map(human_date).unwrap_or_default();
        painter.text(pos2(side_x, r.top() + side.0), Align2::RIGHT_CENTER, size, FontId::proportional(small), p.text3);
        painter.text(pos2(side_x, r.top() + side.1), Align2::RIGHT_CENTER, date, FontId::proportional(small), p.text3);
    }

    let text_left = icon.right() + 12.0;
    let text_w = (side_x - 110.0 - text_left).max(50.0);
    let mut name_cut = false;

    if let Some(buf) = rename {
        let er = Rect::from_min_size(pos2(text_left - 4.0, r.top() + name_y - 3.0), vec2(text_w, 22.0));
        let e = ui.put(er, egui::TextEdit::singleline(buf).font(FontId::proportional(14.0)));
        e.request_focus();
    } else {
        let mut job = highlight(&it.name, terms, p);
        job.wrap = egui::text::TextWrapping::truncate_at_width(text_w);
        let name = painter.layout_job(job);
        name_cut = name.elided;
        painter.galley(pos2(text_left, r.top() + name_y), name, p.text);
    }

    // Why it is here, when it is not just the name: a small word in colour.
    let why = match it.reason {
        crate::engine::Reason::Chosen => Some(tr("scelto altre volte")),
        crate::engine::Reason::NameAndText => Some(tr("nome e testo")),
        crate::engine::Reason::Text => Some(tr("nel testo")),
        crate::engine::Reason::Meaning => Some(tr("per significato")),
        crate::engine::Reason::Name => None,
    };
    let mut text_left = text_left;
    let mut text_w = text_w;
    if let Some(w) = why {
        let g = painter.layout_no_wrap(format!("{w}  "), FontId::new(small - 0.5, theme::bold()), p.accent);
        let gw = g.size().x;
        painter.galley(pos2(text_left, r.top() + line_y + 0.5), g, p.accent);
        text_left += gw;
        text_w = (text_w - gw).max(30.0);
    }
    if let Some((snip, marks)) = &it.snippet {
        // Content match: show the text around the match instead of the folder.
        // Start a little before the first marked word, so it is in view.
        let (snip, marks) = snippet_from_first_mark(snip, marks, 12);
        let (snip, marks) = (&snip, &marks);
        let mut job = LayoutJob::default();
        let normal = TextFormat { font_id: FontId::proportional(12.5), color: p.text2, ..Default::default() };
        let marked = TextFormat { font_id: FontId::new(12.5, theme::bold()), color: p.mark, ..Default::default() };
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
        painter.galley(pos2(text_left, r.top() + line_y), g, p.text2);
    } else {
        // Labels first (#lavoro), then the folder.
        let labels: String = look.tags.iter().filter(|t| *t != crate::tags::FAVORITE).map(|t| format!("#{t} ")).collect();
        let mut x = text_left;
        if !labels.is_empty() {
            let g = painter.layout_no_wrap(labels, FontId::new(12.5, theme::bold()), p.accent);
            x += g.size().x + 2.0;
            painter.galley(pos2(text_left, r.top() + line_y), g, p.accent);
        }
        if look.offline {
            let g = painter.layout_no_wrap(format!("{} ", tr("scollegato")), FontId::new(12.5, theme::bold()), p.busy);
            x += g.size().x + 2.0;
            painter.galley(pos2(x - g.size().x - 2.0, r.top() + line_y), g, p.busy);
        }
        let path = elide_middle(&painter, &it.dir, FontId::proportional(12.5), (text_w - (x - text_left)).max(30.0));
        painter.text(pos2(x, r.top() + line_y), Align2::LEFT_TOP, path, FontId::proportional(small), p.text3);
    }
    // Full name and folder on hover when the line had to be cut.
    let resp = if it.snippet.is_some() || name_cut { resp.on_hover_text(&it.path) } else { resp };

    let mut action = quick;
    if resp.clicked() && action.is_none() {
        action = Some(RowAction::Select);
    }
    if resp.double_clicked() {
        action = Some(RowAction::Open);
    }
    if resp.drag_started() && !editing && cfg!(windows) {
        action = Some(RowAction::Drag);
    }
    if let Some(a) = row_menu(&resp, it, look) {
        action = Some(a);
    }
    action
}

/// One line per result, in columns: name, folder, modified, size, type.
#[allow(clippy::too_many_arguments)]
fn draw_row_cols(ui: &mut egui::Ui, it: &Item, selected: bool, scroll: bool, terms: &[String], p: &Palette, rename: Option<&mut String>, look: &RowLook, c: &Cols) -> Option<RowAction> {
    let editing = rename.is_some();
    let row_h = 28.0;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, row_h), Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, selected || look.marked, format!("{}, {}", it.name, it.dir)));
    if scroll {
        resp.scroll_to_me(None);
    }
    if !ui.is_rect_visible(r) {
        return None;
    }
    let painter = ui.painter_at(r.expand(1.0));
    if look.marked {
        painter.rect_filled(r, CornerRadius::same(6), p.accent_soft);
    } else if selected {
        painter.rect_filled(r, CornerRadius::same(6), p.sel);
    } else if resp.hovered() {
        painter.rect_filled(r, CornerRadius::same(6), p.chip);
    }
    let icon = Rect::from_min_size(pos2(r.left() + 8.0, r.center().y - 9.0), vec2(18.0, 18.0));
    let ext = if it.is_dir { "" } else { extension(&it.name) };
    draw_icon(&painter, icon, it.cat, ext, &it.path, it.is_dir);
    let cy = r.center().y;
    let name_x = icon.right() + 8.0;
    let name_w = (r.left() + c.folder - name_x - 12.0).max(40.0);
    if let Some(buf) = rename {
        let e = ui.put(Rect::from_min_size(pos2(name_x - 4.0, cy - 11.0), vec2(name_w, 22.0)), egui::TextEdit::singleline(buf).font(FontId::proportional(13.5)));
        e.request_focus();
    } else {
        let mut job = highlight(&it.name, terms, p);
        job.wrap = egui::text::TextWrapping::truncate_at_width(name_w);
        let g = painter.layout_job(job);
        painter.galley(pos2(name_x, cy - g.size().y / 2.0), g, p.text);
    }
    let folder_w = (c.date - c.folder - 12.0).max(30.0);
    let folder = elide_middle(&painter, &it.dir, FontId::proportional(12.5), folder_w);
    let col = |x: f32, t: String| {
        painter.text(pos2(r.left() + x, cy), Align2::LEFT_CENTER, t, FontId::proportional(12.5), p.text3);
    };
    col(c.folder, folder);
    col(c.date, it.modified.map(human_date).unwrap_or_default());
    col(c.size, it.size.map(human_size).unwrap_or_default());
    let kind = if it.is_dir { tr("Cartella").to_string() } else if ext.is_empty() { tr(cat::label(it.cat)).to_string() } else { ext.to_uppercase() };
    col(c.kind, kind);
    let resp = resp.on_hover_text(&it.path);
    let mut action = None;
    if resp.clicked() {
        action = Some(RowAction::Select);
    }
    if resp.double_clicked() {
        action = Some(RowAction::Open);
    }
    if resp.drag_started() && !editing && cfg!(windows) {
        action = Some(RowAction::Drag);
    }
    if let Some(a) = row_menu(&resp, it, look) {
        action = Some(a);
    }
    action
}

/// Cuts the start of a snippet so the first marked word comes after at
/// most `before` characters ("…di condominio del 12 marzo").
fn snippet_from_first_mark(snip: &str, marks: &[std::ops::Range<usize>], before: usize) -> (String, Vec<std::ops::Range<usize>>) {
    let first = marks.iter().filter(|m| m.end <= snip.len() && snip.is_char_boundary(m.start)).map(|m| m.start).min();
    let Some(first) = first else { return (snip.to_string(), marks.to_vec()) };
    if snip[..first].chars().count() <= before + 4 {
        return (snip.to_string(), marks.to_vec());
    }
    // Back `before` characters, then forward to the start of a word.
    let mut cut = snip[..first].char_indices().rev().nth(before).map(|(i, _)| i).unwrap_or(0);
    if let Some(sp) = snip[cut..first].find(' ') {
        cut += sp + 1;
    }
    let out = format!("…{}", &snip[cut..]);
    let shift = cut as isize - '…'.len_utf8() as isize;
    let marks = marks.iter().filter(|m| m.start >= cut).map(|m| ((m.start as isize - shift) as usize)..((m.end as isize - shift) as usize)).collect();
    (out, marks)
}

/// Right-click menu of a result (list row or grid tile).
fn row_menu(resp: &egui::Response, it: &Item, look: &RowLook) -> Option<RowAction> {
    let mut action = None;
    resp.context_menu(|ui| {
        ui.set_min_width(230.0);
        let item = |ui: &mut egui::Ui, label: &str, keys: &str| ui.add(egui::Button::new(label).shortcut_text(crate::i18n::keys(keys))).clicked();
        if item(ui, tr("Apri"), "Invio") {
            action = Some(RowAction::Open);
        }
        if item(ui, tr("Mostra nella cartella"), "Ctrl+Invio") {
            action = Some(RowAction::Reveal);
        }
        if item(ui, tr("Apri con…"), "Shift+Invio") {
            action = Some(RowAction::OpenWith);
        }
        let chain = ancestors(&it.dir);
        if chain.len() > 1 {
            ui.menu_button(tr("Apri una cartella del percorso"), |ui| {
                for (k, a) in chain.iter().enumerate().rev() {
                    let name = a.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().filter(|n| !n.is_empty()).unwrap_or(a);
                    if ui.add(egui::Button::new(format!("{}{name}", "  ".repeat(k)))).on_hover_text(a).clicked() {
                        action = Some(RowAction::OpenAncestor(k));
                    }
                }
            });
        }
        if !it.is_dir {
            ui.menu_button(tr("Usati insieme"), |ui| {
                let with = crate::together::with(&it.path, 8);
                if with.is_empty() {
                    ui.label(RichText::new(tr("Ancora nessuno: compaiono i file che apri a pochi minuti da questo")).size(12.0));
                }
                for p in with {
                    if ui.add(egui::Button::new(file_name(&p))).on_hover_text(&p).clicked() {
                        action = Some(RowAction::OpenOther(p.clone()));
                    }
                }
            });
        }
        ui.separator();
        if item(ui, tr("Copia file"), "Ctrl+Shift+C") {
            action = Some(RowAction::CopyFile);
        }
        if item(ui, tr("Taglia file"), "Ctrl+Shift+X") {
            action = Some(RowAction::CutFile);
        }
        if item(ui, tr("Copia in…"), "Ctrl+Shift+K") {
            action = Some(RowAction::CopyTo);
        }
        if item(ui, tr("Sposta in…"), "Ctrl+Shift+M") {
            action = Some(RowAction::MoveTo);
        }
        if item(ui, tr("Copia percorso"), "Ctrl+C") {
            action = Some(RowAction::Copy);
        }
        ui.menu_button(tr("Copia percorso come"), |ui| {
            for (k, (label, f)) in PATH_FORMATS.iter().enumerate() {
                if ui.add(egui::Button::new(tr(label)).shortcut_text(f(&it.path))).on_hover_text(f(&it.path)).clicked() {
                    action = Some(RowAction::CopyPathAs(k));
                }
            }
        });
        if item(ui, tr("Comprimi in ZIP"), "Ctrl+Shift+Z") {
            action = Some(RowAction::Zip);
        }
        if !it.is_dir && item(ui, tr("Copia il testo del file"), "Ctrl+Shift+E") {
            action = Some(RowAction::CopyText);
        }
        if !it.is_dir && item(ui, tr("Riassunto del file"), "Ctrl+Shift+U") {
            action = Some(RowAction::Summary);
        }
        if item(ui, tr(if look.in_basket { "Togli dalla raccolta temporanea" } else { "Aggiungi alla raccolta temporanea" }), "Ctrl+B") {
            action = Some(RowAction::Basket);
        }
        if cfg!(windows) && item(ui, tr("Condividi…"), "") {
            action = Some(RowAction::Share);
        }
        if item(ui, tr("Apri nel terminale"), "Ctrl+Shift+T") {
            action = Some(RowAction::Terminal);
        }
        if item(ui, tr("Trova simili"), "Ctrl+Shift+S") {
            action = Some(RowAction::Similar);
        }
        let cmds = crate::plugins::commands();
        if !cmds.is_empty() {
            ui.menu_button(tr("Plugin"), |ui| {
                for (k, (p, c)) in cmds.iter().enumerate() {
                    if ui.add(egui::Button::new(&c.label).shortcut_text(&p.info.name)).clicked() {
                        action = Some(RowAction::Plugin(k));
                    }
                }
            });
        }
        ui.separator();
        let fav = look.tags.iter().any(|t| t == crate::tags::FAVORITE);
        if item(ui, tr(if fav { "Togli dai preferiti" } else { "Aggiungi ai preferiti" }), "Ctrl+D") {
            action = Some(RowAction::Favorite);
        }
        if item(ui, tr("Etichette…"), "Ctrl+T") {
            action = Some(RowAction::Tags);
        }
        if item(ui, tr("Aggiungi a raccolta…"), "Ctrl+Shift+A") {
            action = Some(RowAction::Collection);
        }
        if item(ui, tr("Rinomina"), "F2") {
            action = Some(RowAction::Rename);
        }
        if item(ui, tr("Rinomina in blocco…"), "Ctrl+Shift+R") {
            action = Some(RowAction::BulkRename);
        }
        if item(ui, tr("Sposta nel cestino"), "Shift+Canc") {
            action = Some(RowAction::Recycle);
        }
        if item(ui, tr("Elimina in modo sicuro…"), "Ctrl+Shift+Canc") {
            action = Some(RowAction::Shred);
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

/// Bottom line: index status (or a message) on the left, the credit on the
/// right next to the settings button. Returns true if "Indice istantaneo"
/// (restart as administrator) was clicked.
fn draw_footer(ui: &mut egui::Ui, r: Rect, right: f32, st: &Status, p: &Palette, toast: Option<&str>, content: Option<(usize, usize)>) -> bool {
    let painter = ui.painter().clone();
    let cy = r.center().y;
    let credit = painter.layout_no_wrap(tr("Creato da Kushniriuk D.").to_string(), FontId::proportional(12.5), p.text3);
    let credit_x = right - credit.size().x;
    painter.galley(pos2(credit_x, cy - credit.size().y / 2.0), credit, p.text3);
    let x = r.left() + 16.0;
    let max_w = credit_x - x - 12.0;
    if let Some(t) = toast {
        let mut job = LayoutJob::simple_singleline(t.to_string(), FontId::new(12.5, theme::bold()), p.text);
        job.wrap = egui::text::TextWrapping::truncate_at_width(max_w);
        painter.galley(pos2(x, cy - 7.0), painter.layout_job(job), p.text);
        return false;
    }
    let (dot, text, tip) = if st.indexing {
        (p.busy, tr("Indicizzazione…").to_string(), String::new())
    } else {
        let mode = if st.live { tr("in tempo reale") } else { tr("scansione cartelle") };
        let tip = match content {
            Some((done, todo)) if todo > 0 => match crate::throttle::paused() {
                Some(why) => format!("{mode} · {} {why}", tr("contenuti")),
                None => format!("{mode} · {} {}/{}", tr("contenuti"), thousands(done as u64), thousands(todo as u64)),
            },
            _ => mode.to_string(),
        };
        (p.ok, format!("{} {}", thousands(st.count as u64), tr("elementi")), tip)
    };
    if st.needs_admin && !st.indexing {
        let g = painter.layout_no_wrap(tr("Indice istantaneo").into(), FontId::new(12.0, theme::bold()), p.text);
        let br = Rect::from_min_size(pos2(x, cy - 10.0), vec2(g.size().x + 16.0, 20.0));
        let resp = ui.interact(br, ui.scope_id().with("admin"), Sense::click()).on_hover_text(tr(
            "Attiva l'indice istantaneo: Windows chiede il permesso una volta, poi legge la tabella NTFS in pochi secondi e si aggiorna in tempo reale",
        ));
        painter.rect_filled(br, CornerRadius::same(6), if resp.hovered() { p.accent } else { p.accent_soft });
        painter.galley(br.center() - g.size() / 2.0, g, p.text);
        return resp.clicked();
    }
    let pulse = if st.indexing { 0.55 + 0.45 * ((ui.input(|i| i.time) * 4.0).sin() as f32).abs() } else { 1.0 };
    painter.circle_filled(pos2(x + 3.5, cy), 3.5, dot.gamma_multiply(pulse));
    let mut job = LayoutJob::simple_singleline(text, FontId::proportional(12.5), p.text3);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w - 12.0);
    let g = painter.layout_job(job);
    let tr_rect = Rect::from_min_size(pos2(x + 12.0, cy - g.size().y / 2.0), g.size());
    painter.galley(tr_rect.min, g, p.text3);
    if !tip.is_empty() {
        let _ = ui.interact(tr_rect, ui.scope_id().with("status"), Sense::hover()).on_hover_text(tip);
    }
    false
}

// ---------------------------------------------------------------- text helpers

/// Plain words of the query, for highlighting matches in names.
/// Which match to show when stepping past either end: past the last one
/// is the first again, `usize::MAX` (before the first) is the last one.
fn wrap_hit(hit: usize, n: usize) -> usize {
    match n {
        0 => 0,
        _ if hit == usize::MAX => n - 1,
        _ if hit >= n => 0,
        _ => hit,
    }
}

impl App {
    /// Words marked in the preview: those typed after Ctrl+F, else the search's.
    fn pv_terms(&self) -> Vec<String> {
        match self.pv_find.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
            Some(f) => f.split_whitespace().map(str::to_string).collect(),
            None => highlight_terms(&self.query),
        }
    }

    /// Changes when what is looked for in the preview changes.
    fn pv_key(&self) -> String {
        format!("{}\n{}", self.query, self.pv_find.as_deref().unwrap_or(""))
    }
}

fn highlight_terms(query: &str) -> Vec<String> {
    query
        .split(|c: char| c.is_whitespace() || c == '|' || c == '"')
        .filter(|t| !t.is_empty() && !t.contains(':') && !t.starts_with('-') && !t.starts_with('!') && !t.contains(['*', '?', '\\', '/']))
        .map(|t| t.to_lowercase())
        .filter(|t| t != "or")
        .collect()
}

/// Preview text with the searched words marked. Also returns the character
/// index of the first match.
fn marked_text(text: &str, terms: &[String], font: FontId, wrap: f32, p: &Palette) -> (LayoutJob, Vec<usize>) {
    let normal = TextFormat { font_id: font.clone(), color: p.text, ..Default::default() };
    let marked = TextFormat { font_id: font, color: p.text, background: p.mark.gamma_multiply(0.35), ..Default::default() };
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    // ASCII lowercase keeps byte offsets identical to the original text.
    let lower = text.to_ascii_lowercase();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for t in terms.iter().filter(|t| !t.is_empty()) {
        let t = t.to_ascii_lowercase();
        for (pos, _) in lower.match_indices(t.as_str()).take(2000) {
            spans.push((pos, pos + t.len()));
        }
    }
    spans.sort_unstable();
    let mut at = 0;
    let mut hits = Vec::new();
    // Char index of each match, counted incrementally.
    let (mut chars, mut counted) = (0usize, 0usize);
    for (a, b) in spans {
        if a < at || !text.is_char_boundary(a) || !text.is_char_boundary(b) {
            continue;
        }
        chars += text[counted..a].chars().count();
        counted = a;
        hits.push(chars);
        job.append(&text[at..a], 0.0, normal.clone());
        job.append(&text[a..b], 0.0, marked.clone());
        at = b;
    }
    job.append(&text[at..], 0.0, normal);
    (job, hits)
}

/// Code with syntax colours, the searched words marked on top.
fn code_text(text: &str, spans: &[(std::ops::Range<usize>, [u8; 3], [u8; 3])], dark: bool, terms: &[String], font: FontId, wrap: f32, p: &Palette) -> (LayoutJob, Vec<usize>) {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    let lower = text.to_ascii_lowercase();
    let mut marks: Vec<(usize, usize)> = Vec::new();
    for t in terms.iter().filter(|t| !t.is_empty()) {
        let t = t.to_ascii_lowercase();
        marks.extend(lower.match_indices(t.as_str()).take(2000).map(|(a, _)| (a, a + t.len())));
    }
    marks.sort_unstable();
    let hits: Vec<usize> = marks.iter().filter(|(a, _)| text.is_char_boundary(*a)).map(|(a, _)| text[..*a].chars().count()).collect();
    let marked = |a: usize, b: usize| marks.iter().any(|(x, y)| *x < b && a < *y);
    let fmt = |color: Color32, mark: bool| TextFormat { font_id: font.clone(), color, background: if mark { p.mark.gamma_multiply(0.35) } else { Color32::TRANSPARENT }, ..Default::default() };
    let mut at = 0;
    let push = |job: &mut LayoutJob, a: usize, b: usize, color: Color32| {
        // Cut the span where a mark starts or ends.
        let mut cuts: Vec<usize> = vec![a, b];
        for (x, y) in &marks {
            for c in [*x, *y] {
                if c > a && c < b && text.is_char_boundary(c) {
                    cuts.push(c);
                }
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        for w in cuts.windows(2) {
            job.append(&text[w[0]..w[1]], 0.0, fmt(color, marked(w[0], w[1])));
        }
    };
    for (range, d, l) in spans {
        if range.start < at || range.end > text.len() || !text.is_char_boundary(range.start) || !text.is_char_boundary(range.end) {
            continue;
        }
        if range.start > at {
            push(&mut job, at, range.start, p.text);
        }
        let c = if dark { d } else { l };
        push(&mut job, range.start, range.end, Color32::from_rgb(c[0], c[1], c[2]));
        at = range.end;
    }
    if at < text.len() {
        push(&mut job, at, text.len(), p.text);
    }
    (job, hits)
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

/// `C:\…\Fatture\2026`: keeps the drive and as many of the last folders
/// as fit, so both ends of the path stay readable.
fn elide_middle(painter: &egui::Painter, s: &str, font: FontId, max_w: f32) -> String {
    let fits = |t: &str| painter.layout_no_wrap(t.to_string(), font.clone(), Color32::WHITE).size().x <= max_w;
    if fits(s) {
        return s.to_string();
    }
    match middle_candidates(s).into_iter().find(|c| fits(c)) {
        Some(c) => c,
        None => elide_start(painter, s, font, max_w),
    }
}

/// Shorter and shorter forms of a path: root, "…", then the last folders.
fn middle_candidates(s: &str) -> Vec<String> {
    let sep = if s.contains('\\') { '\\' } else { '/' };
    let parts: Vec<&str> = s.split(sep).filter(|p| !p.is_empty()).collect();
    let unc = s.starts_with("\\\\");
    let lead = if !unc && s.starts_with(sep) { sep.to_string() } else { String::new() };
    let root = if unc && parts.len() >= 2 { format!("\\\\{}\\{}", parts[0], parts[1]) } else { format!("{lead}{}", parts.first().copied().unwrap_or_default()) };
    let skip = if unc { 2 } else { 1 };
    let rest = &parts[skip.min(parts.len())..];
    (1..rest.len()).map(|keep| format!("{root}{sep}…{sep}{}", rest[rest.len() - keep..].join(&sep.to_string()))).rev().collect()
}

/// Every folder from the drive down to `dir`: `C:\`, `C:\Users`, … `dir`.
/// "‹ Label" button, like the back button of a phone app. Returns whether
/// it was clicked and its right edge.
fn back_pill(ui: &mut egui::Ui, left_center: egui::Pos2, label: &str, tip: &str, id: &str, enabled: bool, p: &Palette) -> (bool, f32) {
    let font = FontId::new(13.5, theme::bold());
    let mut job = LayoutJob::simple(label.to_string(), font, if enabled { p.accent } else { p.text3 }, 150.0);
    job.wrap.max_rows = 1;
    let g = ui.painter().layout_job(job);
    let br = Rect::from_min_size(pos2(left_center.x, left_center.y - 13.0), vec2(g.size().x + 30.0, 26.0));
    let resp = ui.interact(br, ui.scope_id().with(("back-pill", id)), if enabled { Sense::click() } else { Sense::hover() }).on_hover_text(tip);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    ui.painter().rect_filled(br, CornerRadius::same(8), if resp.hovered() && enabled { p.chip_hover } else { p.chip });
    // Chevron drawn, so it looks the same with every font.
    let c = pos2(br.left() + 12.0, br.center().y);
    let st = Stroke::new(2.0, if enabled { p.accent } else { p.text3 });
    ui.painter().line_segment([c + vec2(3.0, -5.5), c + vec2(-2.5, 0.0)], st);
    ui.painter().line_segment([c + vec2(-2.5, 0.0), c + vec2(3.0, 5.5)], st);
    ui.painter().galley(pos2(br.left() + 22.0, br.center().y - g.size().y / 2.0), g, p.accent);
    (resp.clicked() && enabled, br.right())
}

/// Last part of a path for the breadcrumb ("C:" for a drive).
fn crumb_name(path: &str) -> String {
    let t = path.trim_end_matches(['\\', '/']);
    match t.rsplit(['\\', '/']).next() {
        Some(n) if !n.is_empty() => n.to_string(),
        _ => path.to_string(),
    }
}

fn ancestors(dir: &str) -> Vec<String> {
    let sep = if dir.contains('\\') { '\\' } else { '/' };
    let unc = dir.starts_with("\\\\");
    let parts: Vec<&str> = dir.split(sep).filter(|p| !p.is_empty()).collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    for (k, part) in parts.iter().enumerate() {
        if k == 0 {
            cur = if unc { format!("\\\\{part}") } else if sep == '/' && dir.starts_with('/') { format!("/{part}") } else { part.to_string() };
            if !unc {
                out.push(if part.ends_with(':') { format!("{cur}{sep}") } else { cur.clone() });
            }
            continue;
        }
        cur = format!("{cur}{sep}{part}");
        if unc && k == 1 {
            out.push(cur.clone());
            continue;
        }
        out.push(cur.clone());
    }
    out
}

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

pub(crate) fn human_size(b: u64) -> String {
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


/// Local date: dd/mm/yyyy in Italian, yyyy-mm-dd in English.
fn human_date(ms: i64) -> String {
    relative_date(ms, chrono::Local::now(), crate::i18n::is_english())
}

/// "Oggi 14:32", "Ieri 09:10", "Lunedì", then the date: easier to scan.
fn relative_date(ms: i64, now: chrono::DateTime<chrono::Local>, en: bool) -> String {
    use chrono::{Datelike, Local, TimeZone};
    let Some(t) = Local.timestamp_millis_opt(ms).single() else { return String::new() };
    let days = (now.date_naive() - t.date_naive()).num_days();
    match days {
        0 => format!("{} {}", if en { "Today" } else { "Oggi" }, t.format("%H:%M")),
        1 => format!("{} {}", if en { "Yesterday" } else { "Ieri" }, t.format("%H:%M")),
        2..=6 => {
            const IT: [&str; 7] = ["Lunedì", "Martedì", "Mercoledì", "Giovedì", "Venerdì", "Sabato", "Domenica"];
            const EN: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
            let d = t.weekday().num_days_from_monday() as usize;
            (if en { EN[d] } else { IT[d] }).to_string()
        }
        _ if en => t.format("%Y-%m-%d").to_string(),
        _ => t.format("%d/%m/%Y").to_string(),
    }
}

fn meta_text(res: Option<&Results>, query: &str, cats: &[u8]) -> String {
    match res {
        Some(r) if query.trim().is_empty() && cats.is_empty() => {
            if r.items.is_empty() {
                String::new()
            } else {
                tr("Aperti di recente").into()
            }
        }
        Some(r) if !query.trim().is_empty() || !cats.is_empty() => {
            let n = if r.total == 1 { format!("1 {}", tr("risultato")) } else { format!("{} {}", thousands(r.total as u64), tr("risultati")) };
            match &r.note {
                Some(note) if note.starts_with(tr("Inteso come:")) => format!("{n} · {note}"),
                Some(note) => format!("{note} · {:.0} ms", r.took_ms.max(1.0)),
                None => format!("{n} · {:.0} ms", r.took_ms.max(1.0)),
            }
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
        switch(ui, &mut cfg.semantic, tr("Cerca anche per significato (IA locale, funziona senza internet)"), p);
        if !cfg.semantic {
            return;
        }
        let s = self.engine.semantic.clone();
        ui.horizontal_wrapped(|ui| {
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

    fn vision_settings(&mut self, ui: &mut egui::Ui, cfg: &mut Config, p: &crate::theme::Palette) {
        use crate::vision::State;
        let was = cfg.vision;
        switch(ui, &mut cfg.vision, tr("Cerca nelle foto per quello che mostrano (IA locale)"), p);
        if !cfg.vision {
            return;
        }
        let v = self.engine.vision.clone();
        if !was && v.state() == State::Ready {
            let e = self.engine.clone();
            std::thread::spawn(move || e.refresh_vision());
        }
        ui.horizontal_wrapped(|ui| {
            match v.state() {
                State::Missing => {
                    ui.label(RichText::new(tr("Serve un modello da scaricare una volta sola")).color(p.text3));
                    let label = format!("{} ({} MB)", tr("Scarica il modello"), crate::vision::MODEL_MB);
                    if ui.button(label).clicked() {
                        self.download_vision();
                    }
                }
                State::Downloading { done, total } => {
                    ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).desired_width(200.0));
                    ui.label(RichText::new(format!("{} / {} MB", done >> 20, total >> 20)).color(p.text3));
                    if ui.small_button(tr("Annulla")).clicked() {
                        v.stop();
                    }
                }
                State::Ready => {
                    let text = if v.is_busy() {
                        format!("{} {}/{}", tr("analisi delle foto"), thousands(v.done.load(Ordering::Relaxed) as u64), thousands(v.todo.load(Ordering::Relaxed) as u64))
                    } else {
                        format!("{} {}", thousands(v.image_count() as u64), tr("foto analizzate"))
                    };
                    ui.label(RichText::new(text).color(p.text3));
                    if ui.small_button(tr("Rimuovi il modello")).clicked() {
                        v.remove();
                    }
                }
                State::Failed(e) => {
                    ui.label(RichText::new(format!("{}: {e}", tr("Errore"))).color(egui::Color32::from_rgb(230, 110, 90)));
                    if ui.small_button(tr("Riprova")).clicked() {
                        self.download_vision();
                    }
                }
            }
        });
    }

    fn plugin_settings(&mut self, ui: &mut egui::Ui, cfg: &mut Config, p: &crate::theme::Palette) {
        note(ui, tr("Plugin scritti in Rust e compilati in WebAssembly (.wasm): leggono nuovi tipi di file o aggiungono comandi al menu. Girano isolati, senza accesso a file, rete o sistema."), p);
        let list = crate::plugins::list();
        let mut changed = false;
        if list.is_empty() {
            ui.label(RichText::new(tr("Nessun plugin installato")).color(p.text2));
        }
        for (file, info, error) in &list {
            let mut on = !cfg.plugins_off.iter().any(|o| o.eq_ignore_ascii_case(file));
            ui.horizontal(|ui| {
                let label = match info {
                    Some(i) => format!("{} {}", i.name, i.version),
                    None => file.clone(),
                };
                if ui.checkbox(&mut on, label).changed() {
                    cfg.plugins_off.retain(|o| !o.eq_ignore_ascii_case(file));
                    if !on {
                        cfg.plugins_off.push(file.clone());
                    }
                    changed = true;
                }
            });
            let detail = match (info, error) {
                (_, Some(e)) => format!("{}: {e}", tr("Errore")),
                (Some(i), _) => {
                    let mut parts = Vec::new();
                    if !i.extensions.is_empty() {
                        parts.push(format!("{} {}", tr("legge"), i.extensions.iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join(" ")));
                    }
                    if !i.commands.is_empty() {
                        parts.push(format!("{} {}", tr("comandi:"), i.commands.iter().map(|c| c.label.as_str()).collect::<Vec<_>>().join(", ")));
                    }
                    parts.join(" · ")
                }
                (None, None) => tr("spento").to_string(),
            };
            ui.add(egui::Label::new(RichText::new(detail).size(12.5).color(if error.is_some() { Color32::from_rgb(230, 110, 90) } else { p.text3 })).wrap());
        }
        ui.horizontal(|ui| {
            if ui.button(tr("Apri la cartella dei plugin")).clicked() {
                let d = crate::plugins::dir();
                let _ = std::fs::create_dir_all(&d);
                platform::open(&d.to_string_lossy());
            }
            if ui.button(tr("Ricarica")).clicked() {
                changed = true;
            }
        });
        if changed {
            crate::plugins::reload(&cfg.plugins_off);
        }
    }

    fn download_vision(&self) {
        let (ctx, engine) = (self.shared.ctx.clone(), self.engine.clone());
        let ctx2 = ctx.clone();
        self.engine.vision.download(
            move || ctx.request_repaint(),
            move || {
                engine.refresh_vision();
                ctx2.request_repaint();
            },
        );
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
    fn snippet_starts_near_the_match() {
        let s = "Verbale dell'assemblea di condominio del 12 marzo 2026.";
        let at = s.find("condominio").unwrap();
        let (out, marks) = snippet_from_first_mark(s, std::slice::from_ref(&(at..at + 10)), 8);
        assert!(out.starts_with('…'), "{out}");
        assert_eq!(&out[marks[0].clone()], "condominio");
        let (same, _) = snippet_from_first_mark(s, std::slice::from_ref(&(0..7)), 8);
        assert_eq!(same, s);
    }

    #[test]
    fn hits_wrap_round() {
        assert_eq!(wrap_hit(3, 3), 0);
        assert_eq!(wrap_hit(usize::MAX, 3), 2);
        assert_eq!(wrap_hit(1, 3), 1);
        assert_eq!(wrap_hit(5, 0), 0);
    }

    #[test]
    fn breadcrumb_names() {
        assert_eq!(crumb_name("C:\\"), "C:");
        assert_eq!(crumb_name("C:\\Users\\Dima"), "Dima");
        assert_eq!(crumb_name("/tmp/demo"), "demo");
    }

    #[test]
    fn browse_history() {
        let mut b = Browse::new("/a");
        b.visit("/a/b".into());
        b.visit("/a/b/c".into());
        b.step(-1);
        assert_eq!(b.cur, "/a/b");
        b.visit("/a/x".into()); // forward history is dropped
        assert_eq!(b.history, vec!["/a", "/a/b", "/a/x"]);
        b.step(1);
        assert_eq!(b.cur, "/a/x");
    }

    #[test]
    fn path_ancestors() {
        assert_eq!(ancestors("C:\\Users\\Dima"), vec!["C:\\", "C:\\Users", "C:\\Users\\Dima"]);
        assert_eq!(ancestors("\\\\nas\\foto\\2024"), vec!["\\\\nas\\foto", "\\\\nas\\foto\\2024"]);
    }

    #[test]
    fn middle_paths() {
        let c = middle_candidates("C:\\Users\\Dima\\Documenti\\Fatture\\2026");
        assert_eq!(c.first().unwrap(), "C:\\…\\Dima\\Documenti\\Fatture\\2026");
        assert_eq!(c.last().unwrap(), "C:\\…\\2026");
        let u = middle_candidates("\\\\nas\\foto\\2024\\mare");
        assert_eq!(u.last().unwrap(), "\\\\nas\\foto\\…\\mare");
    }
    #[test]
    fn relative_dates() {
        use chrono::TimeZone;
        let now = chrono::Local.with_ymd_and_hms(2026, 12, 15, 18, 0, 0).unwrap();
        let at = |d: u32, h: u32| chrono::Local.with_ymd_and_hms(2026, 12, d, h, 5, 0).unwrap().timestamp_millis();
        assert_eq!(relative_date(at(15, 9), now, false), "Oggi 09:05");
        assert_eq!(relative_date(at(14, 23), now, false), "Ieri 23:05");
        assert_eq!(relative_date(at(11, 10), now, false), "Venerdì");
        assert_eq!(relative_date(at(1, 10), now, false), "01/12/2026");
    }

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

/// Small padlock.
fn paint_lock(painter: &egui::Painter, c: Pos2, color: Color32) {
    let body = Rect::from_center_size(c + vec2(0.0, 2.0), vec2(10.0, 8.0));
    painter.rect_filled(body, CornerRadius::same(2), color);
    let pts: Vec<Pos2> = (0..=12).map(|k| {
        let a = std::f32::consts::PI * k as f32 / 12.0;
        pos2(c.x - 3.2 * a.cos(), body.top() - 3.5 * a.sin())
    }).collect();
    painter.add(Shape::line(pts, Stroke::new(1.5, color)));
}

impl App {
    /// Ctrl+K: every action in one list, filtered as you type.
    fn palette_window(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some((mut filter, mut sel)) = self.palette.take() else { return };
        let has_sel = self.selected().is_some() || !self.marked.is_empty();
        let entries = palette_entries(self.marked.len(), self.basket.len(), &self.query);
        let labels: Vec<String> = entries.iter().map(|e| e.0.clone()).collect();
        let shown: Vec<usize> = palette_filter(&labels, &filter).into_iter().filter(|&k| has_sel || !entries[k].3).collect();
        let (up, down, enter, esc) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Escape) || i.consume_key(Modifiers::COMMAND, Key::K),
            )
        });
        if down && sel + 1 < shown.len() {
            sel += 1;
        }
        if up && sel > 0 {
            sel -= 1;
        }
        sel = sel.min(shown.len().saturating_sub(1));
        let mut chosen = enter.then(|| shown.get(sel).copied()).flatten();
        let mut keep = !esc;
        egui::Window::new(tr("Azioni"))
            .frame(egui::Frame::window(&ctx.global_style()).fill(p.menu.to_opaque()))
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 70.0))
            .min_width(360.0)
            .max_width(360.0)
            .show(ctx, |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut filter).hint_text(tr("Cerca un'azione…")).desired_width(f32::INFINITY).font(FontId::proportional(15.0)));
                r.request_focus();
                if r.changed() {
                    sel = 0;
                }
                ui.add_space(6.0);
                if !has_sel {
                    ui.label(RichText::new(tr("Seleziona un risultato per le azioni sui file")).size(12.0).color(p.text3));
                }
                egui::ScrollArea::vertical().max_height(380.0).min_scrolled_height(380.0_f32.min(shown.len().max(1) as f32 * 28.0)).show(ui, |ui| {
                    if shown.is_empty() {
                        ui.label(RichText::new(tr("Nessuna azione")).color(p.text2));
                    }
                    for (row, &k) in shown.iter().enumerate() {
                        let (label, keys, _, _) = &entries[k];
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
                        if row == sel {
                            ui.painter().rect_filled(rect, CornerRadius::same(7), p.accent_soft);
                            if up || down {
                                ui.scroll_to_rect(rect, None);
                            }
                        } else if resp.hovered() {
                            ui.painter().rect_filled(rect, CornerRadius::same(7), p.chip);
                        }
                        ui.painter().text(pos2(rect.left() + 10.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::proportional(14.0), p.text);
                        ui.painter().text(pos2(rect.right() - 10.0, rect.center().y), Align2::RIGHT_CENTER, crate::i18n::keys(keys), FontId::proportional(12.0), p.text3);
                        if resp.clicked() {
                            chosen = Some(k);
                        }
                    }
                });
            });
        if let Some(k) = chosen {
            self.palette_pick = Some(entries[k].2);
            keep = false;
            ctx.request_repaint();
        }
        if keep {
            self.palette = Some((filter, sel));
        }
    }

    /// The summary of one file, with a button to copy it.
    fn summary_window(&mut self, ctx: &egui::Context, p: &Palette) {
        let state = self.summary.lock().clone();
        let Some((name, lines)) = state else { return };
        let mut open = true;
        let mut copy = None;
        egui::Window::new(tr("Riassunto")).frame(egui::Frame::window(&ctx.global_style()).fill(p.menu.to_opaque()))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 90.0))
            .min_width(380.0)
            .max_width(380.0)
            .show(ctx, |ui| {
                ui.label(RichText::new(&name).strong().size(14.0));
                ui.add_space(6.0);
                match &lines {
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new(tr("Lettura del file…")).color(p.text2));
                        });
                    }
                    Some(l) if l.is_empty() => {
                        ui.label(RichText::new(tr("Non ho trovato abbastanza testo da riassumere.")).color(p.text2));
                    }
                    Some(l) => {
                        egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                            for s in l {
                                ui.horizontal_top(|ui| {
                                    ui.label(RichText::new("•").color(p.accent));
                                    ui.add(egui::Label::new(RichText::new(s).size(13.5)).wrap());
                                });
                                ui.add_space(4.0);
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(tr("Frasi scelte dal testo, sul tuo PC")).size(11.5).color(p.text3));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button(tr("Copia")).clicked() {
                                    copy = Some(l.iter().map(|s| format!("• {s}")).collect::<Vec<_>>().join("\n"));
                                }
                            });
                        });
                    }
                }
            });
        if let Some(t) = copy {
            ctx.copy_text(t);
            self.toast(ctx, tr("Riassunto copiato").to_string());
        }
        if !open || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            *self.summary.lock() = None;
        }
    }

    /// The list of files in the temporary basket; each can be taken out.
    fn basket_window(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.basket_list {
            return;
        }
        let mut open = true;
        let mut remove = None;
        let mut reveal = None;
        egui::Window::new(tr("Raccolta temporanea")).frame(egui::Frame::window(&ctx.global_style()).fill(p.menu.to_opaque()))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 90.0))
            .min_width(380.0)
            .max_width(380.0)
            .show(ctx, |ui| {
                if self.basket.is_empty() {
                    ui.label(RichText::new(tr("Vuota. Aggiungi file con Ctrl+B.")).color(p.text2));
                }
                egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                    for (k, b) in self.basket.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui.add(egui::Button::new("×").frame(false)).on_hover_text(tr("Togli")).clicked() {
                                remove = Some(k);
                            }
                            let r = ui.add(egui::Label::new(RichText::new(file_name(b)).size(13.5)).sense(Sense::click()).truncate()).on_hover_text(b);
                            if r.double_clicked() {
                                reveal = Some(b.clone());
                            }
                        });
                    }
                });
                ui.add_space(4.0);
                ui.label(RichText::new(tr("Resta finché chiudi Scovo · doppio clic mostra il file nella cartella")).size(11.5).color(p.text3));
            });
        if let Some(k) = remove {
            self.basket.remove(k);
        }
        if let Some(b) = reveal {
            platform::reveal(&b);
        }
        if !open || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.basket_list = false;
        }
    }
}

#[cfg(test)]
mod palette_tests {
    use super::*;

    #[test]
    fn filter_by_words_in_any_order() {
        let labels: Vec<String> = ["Copia file", "Copia in…", "Sposta in…", "Copia il testo del file"].iter().map(|s| s.to_string()).collect();
        assert_eq!(palette_filter(&labels, "file copia"), vec![0, 3]);
        assert_eq!(palette_filter(&labels, "SPOSTA"), vec![2]);
        assert_eq!(palette_filter(&labels, ""), vec![0, 1, 2, 3]);
    }

    #[test]
    fn compare_only_with_two_marked() {
        let has = |m| palette_entries(m, 0, "").iter().any(|e| matches!(e.2, PaletteCmd::Row(f) if matches!(f(), RowAction::Compare)));
        assert!(has(2));
        assert!(!has(1));
        assert!(palette_entries(0, 3, "").iter().any(|e| matches!(e.2, PaletteCmd::BasketClear)));
    }

    #[test]
    fn text_of_plain_files_only() {
        let dir = std::env::temp_dir().join("scovo-text-test");
        std::fs::create_dir_all(&dir).unwrap();
        let t = dir.join("nota.unknownext");
        std::fs::write(&t, "ciao mondo").unwrap();
        let b = dir.join("dati.bin");
        std::fs::write(&b, [0u8, 1, 2, 3]).unwrap();
        assert_eq!(file_text(t.to_str().unwrap()).as_deref(), Some("ciao mondo"));
        assert_eq!(file_text(b.to_str().unwrap()), None);
    }
}

/// Small bell: the search tells you about new files.
fn paint_bell(painter: &egui::Painter, c: Pos2, r: f32, color: Color32) {
    let top = c + vec2(0.0, -r);
    let pts = vec![
        top + vec2(-r * 0.15, 0.0),
        c + vec2(-r * 0.6, -r * 0.55),
        c + vec2(-r * 0.7, r * 0.45),
        c + vec2(-r, r * 0.7),
        c + vec2(r, r * 0.7),
        c + vec2(r * 0.7, r * 0.45),
        c + vec2(r * 0.6, -r * 0.55),
        top + vec2(r * 0.15, 0.0),
    ];
    painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
    painter.circle_filled(c + vec2(0.0, r * 0.95), r * 0.25, color);
}

impl App {
    /// Bell on or off for the search in the box.
    fn toggle_watch(&mut self, ctx: &egui::Context) {
        if self.query.trim().is_empty() {
            return;
        }
        let on = crate::watched::toggle(&self.query);
        self.toast(ctx, tr(if on { "Ti avviso quando arrivano file nuovi per questa ricerca" } else { "Avvisi tolti per questa ricerca" }).to_string());
    }
}

/// One file in the day's timeline.
#[derive(Clone)]
struct TimelineRow {
    /// Seconds since midnight (local time).
    at: u32,
    path: String,
    /// Opened with Scovo (otherwise: changed).
    opened: bool,
}

/// Files changed (`changed`: path, modified ms) and opened (`opens`: secs,
/// path) on `day`, latest first; a file opened and changed keeps both.
fn timeline_rows(day: chrono::NaiveDate, changed: &[(String, i64)], opens: &[(u64, String)]) -> Vec<TimelineRow> {
    use chrono::{Local, TimeZone, Timelike};
    let local = |secs: i64| Local.timestamp_opt(secs, 0).single();
    let mut rows = Vec::new();
    for (p, ms) in changed {
        if let Some(t) = local(ms / 1000).filter(|t| t.date_naive() == day) {
            rows.push(TimelineRow { at: t.num_seconds_from_midnight(), path: p.clone(), opened: false });
        }
    }
    let mut seen = std::collections::HashSet::new();
    for (secs, p) in opens.iter().rev() {
        if let Some(t) = local(*secs as i64).filter(|t| t.date_naive() == day) {
            // One line per file per hour is enough.
            if seen.insert((p.to_lowercase(), t.hour())) {
                rows.push(TimelineRow { at: t.num_seconds_from_midnight(), path: p.clone(), opened: true });
            }
        }
    }
    rows.sort_by(|a, b| b.at.cmp(&a.at).then(a.path.cmp(&b.path)));
    rows
}

impl App {
    /// Ctrl+H: what you changed and opened on one day, hour by hour.
    fn timeline_window(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(mut day) = self.timeline else { return };
        let today = chrono::Local::now().date_naive();
        let (left, right, esc) = ctx.input_mut(|i| {
            (i.consume_key(Modifiers::NONE, Key::ArrowLeft), i.consume_key(Modifiers::NONE, Key::ArrowRight), i.consume_key(Modifiers::NONE, Key::Escape))
        });
        if left {
            day = day.pred_opt().unwrap_or(day);
        }
        if right && day < today {
            day = day.succ_opt().unwrap_or(day);
        }
        // Read again every 5 s: the index may still be loading, files change.
        if self.timeline_cache.as_ref().is_none_or(|(d, at, _)| *d != day || at.elapsed().as_secs() >= 5) {
            let r = self.engine.search(&format!("date:{}", day.format("%Y-%m-%d")), &[], 400);
            let changed: Vec<(String, i64)> = r.items.into_iter().filter(|i| !i.is_dir).filter_map(|i| Some((i.path, i.modified?))).collect();
            self.timeline_cache = Some((day, std::time::Instant::now(), timeline_rows(day, &changed, &crate::together::opens())));
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(5));
        let rows = self.timeline_cache.as_ref().map(|(_, _, r)| r.clone()).unwrap_or_default();
        let mut open = !esc;
        let mut go: Option<String> = None;
        let mut reveal: Option<String> = None;
        egui::Window::new(tr("Cronologia del giorno")).frame(egui::Frame::window(&ctx.global_style()).fill(p.menu.to_opaque()))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 70.0))
            .min_width(380.0)
            .max_width(380.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("‹").on_hover_text(tr("Giorno prima (freccia sinistra)")).clicked() {
                        day = day.pred_opt().unwrap_or(day);
                    }
                    let label = if day == today { tr("Oggi").to_string() } else if Some(day) == today.pred_opt() { tr("Ieri").to_string() } else { day.format("%d/%m/%Y").to_string() };
                    ui.label(RichText::new(label).strong().size(15.0));
                    if ui.add_enabled(day < today, egui::Button::new("›")).on_hover_text(tr("Giorno dopo (freccia destra)")).clicked() {
                        day = day.succ_opt().unwrap_or(day);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("{} {}", rows.len(), tr("file"))).size(12.0).color(p.text3));
                    });
                });
                ui.add_space(6.0);
                egui::ScrollArea::vertical().max_height(520.0).min_scrolled_height(520.0_f32.min(rows.len().max(1) as f32 * 30.0 + 30.0)).show(ui, |ui| {
                    if rows.is_empty() {
                        ui.label(RichText::new(tr("Nessun file modificato o aperto in questo giorno.")).color(p.text2));
                    }
                    let mut hour = u32::MAX;
                    for r in &rows {
                        if r.at / 3600 != hour {
                            hour = r.at / 3600;
                            ui.add_space(4.0);
                            ui.label(RichText::new(format!("{hour:02}:00")).size(12.0).strong().color(p.text3));
                        }
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{:02}:{:02}", r.at / 3600, r.at / 60 % 60)).monospace().size(11.5).color(p.text3));
                            let b = ui.add(egui::Button::new(RichText::new(file_name(&r.path)).size(13.5)).frame(false)).on_hover_text(&r.path);
                            if b.clicked() {
                                go = Some(r.path.clone());
                            }
                            if b.secondary_clicked() {
                                reveal = Some(r.path.clone());
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(RichText::new(tr(if r.opened { "aperto" } else { "modificato" })).size(11.5).color(if r.opened { p.accent } else { p.text3 }));
                            });
                        });
                    }
                });
                ui.add_space(4.0);
                ui.label(RichText::new(tr("Clic apre · clic destro mostra nella cartella · Esc chiude")).size(11.5).color(p.text3));
            });
        if let Some(path) = go {
            crate::recent::record(&path);
            self.close();
            platform::open(&path);
            open = false;
        }
        if let Some(path) = reveal {
            platform::reveal(&path);
        }
        self.timeline = open.then_some(day);
    }
}

#[cfg(test)]
mod timeline_tests {
    use super::*;
    use chrono::{Local, TimeZone};

    #[test]
    fn changed_and_opened_on_one_day() {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let at = |h: u32, m: u32| Local.from_local_datetime(&day.and_hms_opt(h, m, 0).unwrap()).single().unwrap().timestamp();
        let changed = vec![("C:\\a.docx".to_string(), at(9, 15) * 1000), ("C:\\vecchio.txt".to_string(), at(9, 15) * 1000 - 86_400_000)];
        let opens = vec![(at(11, 0) as u64, "C:\\b.pdf".to_string()), (at(11, 30) as u64, "C:\\b.pdf".to_string())];
        let rows = timeline_rows(day, &changed, &opens);
        let names: Vec<(&str, bool)> = rows.iter().map(|r| (r.path.as_str(), r.opened)).collect();
        assert_eq!(names, vec![("C:\\b.pdf", true), ("C:\\a.docx", false)]);
        assert_eq!(rows[0].at, 11 * 3600 + 30 * 60);
    }
}

/// Adds a folder unless it is already in the list.
fn add_location(list: &mut Vec<Location>, path: &str) {
    let path = path.trim();
    if path.is_empty() || list.iter().any(|l| l.path.trim_end_matches(['\\', '/']).eq_ignore_ascii_case(path.trim_end_matches(['\\', '/']))) {
        return;
    }
    list.push(Location { path: path.to_string(), enabled: true });
}

fn imported_msg(n: usize, f: &std::path::Path) -> String {
    let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match n {
        0 => format!("«{name}»: {}", tr("le cartelle c'erano già tutte")),
        1 => format!("{} «{name}»", tr("1 cartella aggiunta da")),
        n => format!("{n} {} «{name}»", tr("cartelle aggiunte da")),
    }
}

/// The folders to search, one card each: kind, path, state, on/off, open
/// and remove.
fn folder_rows(ui: &mut egui::Ui, list: &mut Vec<Location>, status: &Status, p: &Palette) {
    let mut remove = None;
    for (i, loc) in list.iter_mut().enumerate() {
        let frame = egui::Frame::new().fill(p.chip).corner_radius(CornerRadius::same(10)).inner_margin(egui::Margin::symmetric(10, 8));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.checkbox(&mut loc.enabled, "").on_hover_text(tr("Cerca in questa cartella"));
                let net = crate::folders::kind(&loc.path) == "Cartella di rete";
                let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                let c = r.center();
                if net {
                    ui.painter().rect_stroke(Rect::from_center_size(c + vec2(0.0, -2.0), vec2(14.0, 9.0)), CornerRadius::same(2), Stroke::new(1.4, p.accent), StrokeKind::Middle);
                    ui.painter().line_segment([c + vec2(0.0, 3.0), c + vec2(0.0, 7.0)], Stroke::new(1.4, p.accent));
                    ui.painter().line_segment([c + vec2(-5.0, 7.0), c + vec2(5.0, 7.0)], Stroke::new(1.4, p.accent));
                } else {
                    ui.painter().rect_filled(Rect::from_center_size(c + vec2(0.0, 1.0), vec2(15.0, 11.0)), CornerRadius::same(2), p.accent);
                    ui.painter().rect_filled(Rect::from_min_size(c + vec2(-7.5, -6.5), vec2(6.0, 3.0)), CornerRadius::same(1), p.accent);
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new(&loc.path).strong().size(13.5).color(if loc.enabled { p.text } else { p.text3 }));
                    let info = status.roots.iter().find(|r| r.path.trim_end_matches(['\\', '/']).eq_ignore_ascii_case(loc.path.trim_end_matches(['\\', '/'])));
                    let state = match info {
                        _ if !loc.enabled => tr("spenta").to_string(),
                        Some(r) if r.mode == "mft" => format!("{} · {} {}", tr("istantaneo"), thousands(r.count as u64), tr("elementi")),
                        Some(r) if r.mode == "watch" => format!("{} · {} {}", tr("segue le modifiche"), thousands(r.count as u64), tr("elementi")),
                        Some(r) if r.mode == "scan" => format!("{} · {} {}", tr("scansione"), thousands(r.count as u64), tr("elementi")),
                        Some(r) if r.mode == "saved" => format!("{} · {} {}", tr("rete, elenco salvato"), thousands(r.count as u64), tr("elementi")),
                        Some(r) if r.count > 0 => format!("{} · {} {}", tr("scollegato"), thousands(r.count as u64), tr("elementi")),
                        Some(_) => tr("non raggiungibile").to_string(),
                        None => {
                            // Inside a drive or folder that is already searched.
                            let low = loc.path.to_lowercase();
                            match status.roots.iter().find(|r| is_under(&[r.path.to_lowercase()], &low)) {
                                Some(r) => format!("{} {}", tr("già cercata dentro"), r.path),
                                None => tr("in attesa dell'indice").to_string(),
                            }
                        }
                    };
                    ui.label(RichText::new(format!("{} · {state}", tr(crate::folders::kind(&loc.path)))).size(12.0).color(p.text3));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(tr("Rimuovi")).clicked() {
                        remove = Some(i);
                    }
                    if ui.small_button(tr("Apri")).on_hover_text(tr("Apri in Esplora file")).clicked() {
                        platform::open(&loc.path);
                    }
                });
            });
        });
        ui.add_space(4.0);
    }
    if let Some(i) = remove {
        list.remove(i);
    }
}

impl App {
    /// Adds the folders of a shared .scovo list and rebuilds the index.
    fn import_folders(&mut self, ctx: &egui::Context, f: &std::path::Path) {
        match crate::folders::read(f) {
            Ok(shared) => {
                let mut cfg = self.engine.config();
                let n = crate::folders::merge(&mut cfg, &shared);
                if n > 0 || cfg.exclude != self.engine.config().exclude {
                    self.apply_config(cfg);
                }
                self.toast(ctx, imported_msg(n, f));
                self.view = View::Settings;
                self.settings_tab = 2;
            }
            Err(e) => self.toast(ctx, format!("{}: {e}", f.display())),
        }
    }
}

/// One entry of a folder shown in the preview pane.
struct BrowseEntry {
    name: String,
    path: String,
    is_dir: bool,
    size: u64,
    modified: Option<i64>,
}

/// Browsing a folder in the preview pane.
/// One search tab.
#[derive(Clone, Default)]
struct SearchTab {
    query: String,
    cats: Vec<u8>,
    sel: usize,
    preview: bool,
}

impl SearchTab {
    fn title(&self) -> String {
        let q = self.query.trim();
        if q.is_empty() {
            if self.cats.is_empty() { tr("Recenti").to_string() } else { tr("Filtro").to_string() }
        } else {
            q.to_string()
        }
    }
}

struct Browse {
    /// The selected result the browsing started from.
    root: String,
    /// The folder shown now.
    cur: String,
    /// A file picked in it, previewed instead of the list.
    file: Option<String>,
    entries: Vec<BrowseEntry>,
    /// Which folder `entries` belongs to, and when it was read.
    loaded: Option<(String, std::time::Instant)>,
    error: bool,
    /// Inside an archive: still being read, or why it could not be.
    busy: bool,
    why: Option<String>,
    /// Folders visited, for back and forward, and where we are in it.
    history: Vec<String>,
    pos: usize,
    /// Big icons instead of the list.
    grid: bool,
    /// 0 name, 1 date, 2 size; and reversed.
    sort: u8,
    desc: bool,
}

impl Browse {
    fn new(root: &str) -> Self {
        Browse { root: root.to_string(), cur: root.to_string(), file: None, entries: Vec::new(), loaded: None, error: false, busy: false, why: None, history: vec![root.to_string()], pos: 0, grid: false, sort: 0, desc: false }
    }

    /// Opens a folder, dropping any "forward" history.
    fn visit(&mut self, dir: String) {
        self.history.truncate(self.pos + 1);
        self.history.push(dir.clone());
        self.pos = self.history.len() - 1;
        self.cur = dir;
        self.file = None;
        self.loaded = None;
    }

    /// Back (-1) or forward (+1) in the visited folders.
    fn step(&mut self, by: i32) {
        let to = self.pos as i32 + by;
        if to >= 0 && (to as usize) < self.history.len() {
            self.pos = to as usize;
            self.cur = self.history[self.pos].clone();
            self.file = None;
            self.loaded = None;
        }
    }

    /// Folders first, then files, in the chosen order.
    fn resort(&mut self) {
        let (key, desc) = (self.sort, self.desc);
        self.entries.sort_by(|a, b| {
            let o = match key {
                1 => a.modified.cmp(&b.modified),
                2 => a.size.cmp(&b.size),
                _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            };
            b.is_dir.cmp(&a.is_dir).then(if desc { o.reverse() } else { o })
        });
    }

    /// True when the folder shown is inside an archive (or is the archive).
    fn in_archive(&self) -> bool {
        crate::archive::split(&self.cur).is_some()
    }

    /// Reads the folder (again every few seconds, so new files appear).
    fn load(&mut self) {
        if !self.busy && self.loaded.as_ref().is_some_and(|(d, t)| d == &self.cur && (t.elapsed().as_secs() < 3 || self.in_archive())) {
            return;
        }
        self.loaded = Some((self.cur.clone(), std::time::Instant::now()));
        if self.in_archive() {
            // An archive, read on a background thread: asked again each frame until ready.
            let (busy, why, v) = match crate::archive::children(&self.cur) {
                crate::archive::State::Busy => (true, None, Vec::new()),
                crate::archive::State::Failed(e) => (false, Some(e), Vec::new()),
                crate::archive::State::Ready(items) => (
                    false,
                    None,
                    items.into_iter().map(|i| BrowseEntry { path: crate::archive::join(&self.cur, i.name()), name: i.name().to_string(), is_dir: i.is_dir, size: i.size, modified: i.modified }).collect(),
                ),
            };
            self.busy = busy;
            self.error = why.is_some();
            self.why = why;
            self.entries = v;
            self.resort();
            return;
        }
        self.busy = false;
        self.why = None;
        let rd = std::fs::read_dir(&self.cur);
        self.error = rd.is_err();
        let v: Vec<BrowseEntry> = rd
            .map(|rd| {
                rd.flatten()
                    .take(5000)
                    .filter_map(|e| {
                        let m = e.metadata().ok()?;
                        let name = e.file_name().to_string_lossy().into_owned();
                        if name.eq_ignore_ascii_case("desktop.ini") || name.eq_ignore_ascii_case("thumbs.db") {
                            return None;
                        }
                        Some(BrowseEntry { path: e.path().to_string_lossy().into_owned(), is_dir: m.is_dir(), size: m.len(), modified: Some(crate::index::mtime_ms(&m)).filter(|&t| t != 0), name })
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.entries = v;
        self.resort();
    }
}

// The window's acceptance test, with simulated clicks and screenshots.
#[cfg(test)]
#[path = "collaudo.rs"]
mod collaudo;
