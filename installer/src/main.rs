//! Scovo setup: installs Scovo for the current user (no administrator
//! rights), or copies the portable version to a folder or USB stick, and
//! removes it again from Settings › Apps.
//!
//! One program, two builds: the setup carries Scovo.exe and the
//! uninstaller inside it; the uninstaller is the same program without
//! Scovo.exe, copied next to Scovo as "Disinstalla Scovo.exe".
//!
//! Switches: `--silent` (no window, default choices), `--dir PATH`,
//! `--portable`, `--desktop`, `--no-start-menu`, `--no-launch`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod sys;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use egui::{Align, Color32, CornerRadius, Layout, RichText, Stroke, Vec2};

static PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.bin"));
static UNINSTALLER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/uninstaller.bin"));
const LICENSE: &str = include_str!("../../LICENSE");
const ICON: &[u8] = include_bytes!("../../icons/icon.png");
const VERSION: &str = env!("SCOVO_VERSION");

fn tr(it: &'static str, en: &'static str) -> &'static str {
    use std::sync::OnceLock;
    static IT: OnceLock<bool> = OnceLock::new();
    if *IT.get_or_init(sys::italian) {
        it
    } else {
        en
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Install,
    Portable,
    Uninstall,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    Welcome,
    License,
    Folder,
    Options,
    Summary,
    Work,
    Done,
}

#[derive(Clone)]
struct Choices {
    mode: Mode,
    dir: PathBuf,
    start_menu: bool,
    desktop: bool,
    launch: bool,
    /// Uninstall: also delete settings, index and favourites.
    delete_data: bool,
}

#[derive(Default)]
struct Progress {
    frac: f32,
    step: String,
    log: Vec<String>,
    result: Option<Result<(), String>>,
}

fn arg_value(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn has_arg(name: &str) -> bool {
    std::env::args().any(|a| a == name)
}

fn is_uninstaller() -> bool {
    if cfg!(debug_assertions) {
        if let Ok(m) = std::env::var("SETUP_MODE") {
            return m == "uninstall";
        }
    }
    PAYLOAD.is_empty() || has_arg("--uninstall")
}

// ---------------------------------------------------------------- the work

fn install(c: &Choices, p: &Arc<Mutex<Progress>>) -> Result<(), String> {
    let set = |frac: f32, step: &str| {
        let mut g = p.lock().unwrap();
        g.frac = frac;
        g.step = step.to_string();
        g.log.push(step.to_string());
    };
    let dir = &c.dir;
    set(0.05, tr("Chiudo Scovo se è aperto…", "Closing Scovo if it is open…"));
    sys::stop_running(dir);
    set(0.15, tr("Creo la cartella…", "Creating the folder…"));
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    set(0.25, tr("Copio Scovo…", "Copying Scovo…"));
    if PAYLOAD.is_empty() {
        return Err(tr("Questo file non contiene Scovo.exe.", "This file does not contain Scovo.exe.").into());
    }
    sys::write_exe(&dir.join(sys::EXE), PAYLOAD).map_err(|e| format!("{}: {e}", sys::EXE))?;
    if c.mode == Mode::Portable {
        set(0.9, tr("Versione portatile pronta.", "Portable version ready."));
        set(1.0, tr("Fatto.", "Done."));
        return Ok(());
    }
    set(0.55, tr("Aggiungo la disinstallazione…", "Adding the uninstaller…"));
    if !UNINSTALLER.is_empty() {
        sys::write_exe(&dir.join(sys::UNINSTALLER), UNINSTALLER).map_err(|e| format!("{}: {e}", sys::UNINSTALLER))?;
    }
    set(0.7, tr("Creo i collegamenti…", "Creating shortcuts…"));
    sys::remove_shortcuts();
    sys::create_shortcuts(dir, c.start_menu, c.desktop)?;
    set(0.85, tr("Registro Scovo in Impostazioni › App…", "Adding Scovo to Settings › Apps…"));
    let size = (PAYLOAD.len() + UNINSTALLER.len()) as u64;
    sys::register(dir, VERSION, size)?;
    set(1.0, tr("Fatto.", "Done."));
    Ok(())
}

fn uninstall(c: &Choices, p: &Arc<Mutex<Progress>>) -> Result<(), String> {
    let set = |frac: f32, step: &str| {
        let mut g = p.lock().unwrap();
        g.frac = frac;
        g.step = step.to_string();
        g.log.push(step.to_string());
    };
    let dir = &c.dir;
    set(0.05, tr("Chiudo Scovo se è aperto…", "Closing Scovo if it is open…"));
    sys::stop_running(dir);
    set(0.2, tr("Tolgo menu di Esplora file, tipo di file e attività pianificate…", "Removing Explorer menu, file type and scheduled tasks…"));
    sys::scovo_unregister(dir);
    sys::stop_running(dir);
    set(0.5, tr("Tolgo i collegamenti…", "Removing shortcuts…"));
    sys::remove_shortcuts();
    set(0.65, tr("Elimino i file del programma…", "Deleting program files…"));
    for f in [sys::EXE, "Scovo.old.exe", "Scovo.new.exe", "Scovo.discarded.exe", "Disinstalla Scovo.discarded.exe", sys::UNINSTALLER] {
        sys::remove_file(&dir.join(f));
    }
    if c.delete_data {
        set(0.8, tr("Elimino impostazioni e indice…", "Deleting settings and index…"));
        let _ = std::fs::remove_file(dir.join("Scovo.toml"));
        let _ = std::fs::remove_file(dir.join("Scovo.log"));
        let _ = std::fs::remove_dir_all(dir.join("Scovo-data"));
        if let Ok(appdata) = std::env::var("APPDATA") {
            let _ = std::fs::remove_dir_all(Path::new(&appdata).join("Scovo"));
        }
    }
    let _ = std::fs::remove_dir(dir); // only if empty
    set(0.95, tr("Tolgo Scovo da Impostazioni › App…", "Removing Scovo from Settings › Apps…"));
    sys::unregister_app();
    set(1.0, tr("Fatto.", "Done."));
    Ok(())
}

fn run(c: &Choices, p: &Arc<Mutex<Progress>>) {
    let r = if c.mode == Mode::Uninstall { uninstall(c, p) } else { install(c, p) };
    p.lock().unwrap().result = Some(r);
}

/// An uninstaller cannot delete itself while it runs: the copy inside
/// the program folder starts a copy of itself from the temp folder.
fn relaunch_from_temp(dir: &Path) -> bool {
    let Ok(me) = std::env::current_exe() else { return false };
    if me.parent() != Some(dir) {
        return false;
    }
    let tmp = std::env::temp_dir().join(format!("scovo-disinstalla-{}.exe", std::process::id()));
    if std::fs::copy(&me, &tmp).is_err() {
        return false;
    }
    let mut cmd = std::process::Command::new(&tmp);
    cmd.args(["--uninstall", "--dir"]).arg(dir);
    for a in ["--silent", "--delete-data"] {
        if has_arg(a) {
            cmd.arg(a);
        }
    }
    cmd.spawn().is_ok()
}

// ---------------------------------------------------------------- window

struct Setup {
    c: Choices,
    page: Page,
    accepted: bool,
    existing: Option<(PathBuf, String)>,
    progress: Arc<Mutex<Progress>>,
    icon: Option<egui::TextureHandle>,
    dir_text: String,
    glass: bool,
}

impl Setup {
    fn new(cc: &eframe::CreationContext, c: Choices, existing: Option<(PathBuf, String)>) -> Self {
        #[cfg(windows)]
        let glass = window_vibrancy::apply_mica(cc, Some(cc.egui_ctx.global_style().visuals.dark_mode)).is_ok();
        #[cfg(not(windows))]
        let glass = false;
        style(&cc.egui_ctx);
        let icon = image::load_from_memory(ICON).ok().map(|img| {
            let img = img.to_rgba8();
            let size = [img.width() as usize, img.height() as usize];
            cc.egui_ctx.load_texture("icon", egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()), Default::default())
        });
        let dir_text = c.dir.display().to_string();
        let page = if cfg!(debug_assertions) {
            match std::env::var("SETUP_PAGE").as_deref() {
                Ok("license") => Page::License,
                Ok("folder") => Page::Folder,
                Ok("options") => Page::Options,
                Ok("summary") => Page::Summary,
                Ok("work") => Page::Work,
                Ok("done") => Page::Done,
                _ => Page::Welcome,
            }
        } else {
            Page::Welcome
        };
        let progress = Arc::new(Mutex::new(Progress::default()));
        if page == Page::Work || page == Page::Done {
            let mut g = progress.lock().unwrap();
            g.frac = if page == Page::Done { 1.0 } else { 0.55 };
            g.step = tr("Aggiungo la disinstallazione…", "Adding the uninstaller…").into();
            g.log = vec![tr("Chiudo Scovo se è aperto…", "Closing Scovo if it is open…").into(), tr("Copio Scovo…", "Copying Scovo…").into()];
            if page == Page::Done {
                g.result = Some(Ok(()));
            }
        }
        Self { accepted: page != Page::Welcome && page != Page::License, c, page, existing, progress, icon, dir_text, glass }
    }

    fn pages(&self) -> Vec<(Page, &'static str)> {
        match self.c.mode {
            Mode::Install => vec![
                (Page::Welcome, tr("Benvenuto", "Welcome")),
                (Page::License, tr("Licenza", "License")),
                (Page::Folder, tr("Destinazione", "Destination")),
                (Page::Options, tr("Opzioni", "Options")),
                (Page::Summary, tr("Riepilogo", "Summary")),
                (Page::Work, tr("Installazione", "Installation")),
                (Page::Done, tr("Fine", "Finish")),
            ],
            Mode::Portable => vec![
                (Page::Welcome, tr("Benvenuto", "Welcome")),
                (Page::License, tr("Licenza", "License")),
                (Page::Folder, tr("Destinazione", "Destination")),
                (Page::Summary, tr("Riepilogo", "Summary")),
                (Page::Work, tr("Copia", "Copy")),
                (Page::Done, tr("Fine", "Finish")),
            ],
            Mode::Uninstall => vec![
                (Page::Welcome, tr("Disinstalla", "Uninstall")),
                (Page::Work, tr("Rimozione", "Removal")),
                (Page::Done, tr("Fine", "Finish")),
            ],
        }
    }

    fn go(&mut self, delta: i32) {
        let pages = self.pages();
        let i = pages.iter().position(|(p, _)| *p == self.page).unwrap_or(0) as i32 + delta;
        if let Some((p, _)) = pages.get(i.clamp(0, pages.len() as i32 - 1) as usize) {
            self.page = *p;
        }
        if self.page == Page::Work {
            self.start();
        }
    }

    fn start(&mut self) {
        let c = self.c.clone();
        let p = self.progress.clone();
        *p.lock().unwrap() = Progress::default();
        std::thread::spawn(move || run(&c, &p));
    }

    fn sidebar(&self, ui: &mut egui::Ui) {
        ui.add_space(26.0);
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            if let Some(t) = &self.icon {
                ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(40.0)));
            }
            ui.vertical(|ui| {
                ui.label(RichText::new("Scovo").size(20.0).strong());
                ui.label(RichText::new(format!("{} {VERSION}", tr("Versione", "Version"))).size(12.0).weak());
            });
        });
        ui.add_space(28.0);
        let pages = self.pages();
        let cur = pages.iter().position(|(p, _)| *p == self.page).unwrap_or(0);
        for (i, (_, name)) in pages.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.add_space(22.0);
                let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
                let accent = ui.visuals().selection.bg_fill;
                let painter = ui.painter();
                if i < cur {
                    painter.circle_filled(r.center(), 7.0, accent);
                    tick(painter, r.center(), 3.5, Color32::WHITE);
                } else if i == cur {
                    painter.circle_stroke(r.center(), 6.0, Stroke::new(2.0, accent));
                    painter.circle_filled(r.center(), 3.0, accent);
                } else {
                    painter.circle_stroke(r.center(), 6.0, Stroke::new(1.0, ui.visuals().weak_text_color()));
                }
                ui.add_space(6.0);
                let t = RichText::new(*name).size(14.0);
                ui.label(if i == cur { t.strong() } else if i > cur { t.weak() } else { t });
            });
            ui.add_space(10.0);
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.add_space(22.0);
                ui.label(RichText::new("Creato da Kushniriuk D.").size(11.5).weak());
            });
        });
    }

    fn title(ui: &mut egui::Ui, t: &str, sub: &str) {
        ui.label(RichText::new(t).size(24.0).strong());
        ui.add_space(4.0);
        ui.label(RichText::new(sub).size(14.0).weak());
        ui.add_space(18.0);
    }

    fn body(&mut self, ui: &mut egui::Ui) {
        match (self.c.mode, self.page) {
            (Mode::Uninstall, Page::Welcome) => {
                Self::title(ui, tr("Disinstalla Scovo", "Uninstall Scovo"), tr("Scovo verrà tolto da questo PC.", "Scovo will be removed from this PC."));
                card(ui, |ui| {
                    ui.label(RichText::new(tr("Cartella", "Folder")).weak());
                    ui.label(RichText::new(self.c.dir.display().to_string()).monospace());
                });
                ui.add_space(12.0);
                card(ui, |ui| {
                    ui.checkbox(&mut self.c.delete_data, tr("Elimina anche impostazioni, indice, preferiti ed etichette", "Also delete settings, index, favourites and labels"));
                    ui.label(RichText::new(tr("Lascia vuoto per ritrovare tutto se reinstalli Scovo.", "Leave unticked to find everything again if you reinstall Scovo.")).size(12.5).weak());
                });
                ui.add_space(12.0);
                ui.label(RichText::new(tr("Tolgo anche il menu \"Cerca con Scovo qui\", l'apertura dei file .scovo, l'avvio con Windows e i collegamenti.", "The \"Search with Scovo here\" menu, .scovo files, start with Windows and the shortcuts are removed too.")).size(13.0).weak());
            }
            (_, Page::Welcome) => {
                Self::title(ui, tr("Benvenuto in Scovo", "Welcome to Scovo"), tr("Trova qualsiasi file sul tuo PC in un istante, per nome o per contenuto.", "Find any file on your PC in an instant, by name or by content."));
                if let Some((dir, v)) = &self.existing {
                    card(ui, |ui| {
                        ui.label(RichText::new(format!("{} {v}", tr("Scovo è già installato, versione", "Scovo is already installed, version"))).strong());
                        ui.label(RichText::new(format!("{} {}. {}", tr("In", "In"), dir.display(), tr("Installando lo aggiorni: impostazioni e indice restano.", "Installing updates it: settings and index are kept."))).size(12.5).weak());
                    });
                    ui.add_space(12.0);
                }
                ui.label(RichText::new(tr("Come vuoi usarlo?", "How do you want to use it?")).size(15.0).strong());
                ui.add_space(8.0);
                let installed_dir = self.existing.as_ref().map(|(d, _)| d.clone());
                if choice(ui, self.c.mode == Mode::Install, tr("Installa su questo PC", "Install on this PC"), tr("Consigliato. Menu Start, disinstallazione da Impostazioni › App, nessuna richiesta di amministratore.", "Recommended. Start menu, uninstall from Settings › Apps, no administrator prompt.")) {
                    self.c.mode = Mode::Install;
                    self.c.dir = installed_dir.unwrap_or_else(sys::default_install_dir);
                    self.dir_text = self.c.dir.display().to_string();
                }
                ui.add_space(8.0);
                if choice(ui, self.c.mode == Mode::Portable, tr("Versione portatile", "Portable version"), tr("Copia Scovo in una cartella o su una chiavetta USB. Non tocca Windows: impostazioni e indice restano accanto a Scovo.exe.", "Copies Scovo to a folder or USB stick. Leaves Windows untouched: settings and index stay next to Scovo.exe.")) {
                    self.c.mode = Mode::Portable;
                    self.c.dir = sys::default_portable_dir();
                    self.dir_text = self.c.dir.display().to_string();
                }
            }
            (_, Page::License) => {
                Self::title(ui, tr("Licenza", "License"), tr("Scovo è gratuito e open source, con licenza MIT.", "Scovo is free and open source, under the MIT license."));
                card(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        // The file has hard line breaks: one paragraph per block.
                        for para in LICENSE.split("\n\n") {
                            ui.label(RichText::new(para.split_whitespace().collect::<Vec<_>>().join(" ")).size(12.5));
                            ui.add_space(6.0);
                        }
                    });
                });
                ui.add_space(12.0);
                ui.checkbox(&mut self.accepted, tr("Accetto i termini della licenza", "I accept the license terms"));
                ui.add_space(6.0);
                ui.label(RichText::new(tr("Scovo non invia dati: nessuna telemetria. Si collega a Internet solo per cercare aggiornamenti, se lo lasci attivo.", "Scovo sends no data: no telemetry. It only goes online to look for updates, if you leave that on.")).size(12.5).weak());
            }
            (mode, Page::Folder) => {
                let (t, s) = if mode == Mode::Portable {
                    (tr("Dove copio Scovo?", "Where should Scovo go?"), tr("Scegli una cartella o una chiavetta USB. Puoi spostarla quando vuoi.", "Pick a folder or a USB stick. You can move it whenever you like."))
                } else {
                    (tr("Dove installo Scovo?", "Where should Scovo be installed?"), tr("La cartella proposta è solo tua e non chiede permessi di amministratore.", "The suggested folder is yours alone and needs no administrator rights."))
                };
                Self::title(ui, t, s);
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        let w = ui.available_width() - 100.0;
                        if ui.add(egui::TextEdit::singleline(&mut self.dir_text).desired_width(w)).changed() {
                            self.c.dir = PathBuf::from(self.dir_text.trim());
                        }
                        if ui.button(tr("Sfoglia…", "Browse…")).clicked() {
                            if let Some(d) = sys::pick_folder(&self.c.dir) {
                                let d = if d.file_name().is_some_and(|n| n.eq_ignore_ascii_case("scovo")) { d } else { d.join("Scovo") };
                                self.c.dir = d;
                                self.dir_text = self.c.dir.display().to_string();
                            }
                        }
                    });
                    ui.add_space(8.0);
                    let need = (PAYLOAD.len() + UNINSTALLER.len()) as u64;
                    let free = sys::free_space(&self.c.dir);
                    ui.label(RichText::new(format!("{} {}   ·   {} {}", tr("Spazio richiesto:", "Space needed:"), size(need.max(1)), tr("disponibile:", "available:"), free.map(size).unwrap_or_else(|| "?".into()))).size(12.5).weak());
                    if free.is_some_and(|f| f < need) {
                        ui.colored_label(Color32::from_rgb(220, 70, 60), tr("Spazio insufficiente su questo disco.", "Not enough space on this drive."));
                    }
                });
                if mode == Mode::Portable {
                    let sticks = sys::removable_drives();
                    if !sticks.is_empty() {
                        ui.add_space(12.0);
                        ui.label(RichText::new(tr("Chiavette trovate:", "USB sticks found:")).weak());
                        ui.horizontal(|ui| {
                            for d in sticks {
                                if ui.button(format!("{d}:\\Scovo")).clicked() {
                                    self.c.dir = PathBuf::from(format!("{d}:\\Scovo"));
                                    self.dir_text = self.c.dir.display().to_string();
                                }
                            }
                        });
                    }
                }
                ui.add_space(12.0);
                ui.label(RichText::new(tr("Impostazioni e indice si salvano in questa cartella, accanto a Scovo.exe.", "Settings and index are saved in this folder, next to Scovo.exe.")).size(12.5).weak());
            }
            (_, Page::Options) => {
                Self::title(ui, tr("Opzioni", "Options"), tr("Puoi cambiare tutto anche dopo, dalle impostazioni di Scovo.", "You can change everything later in Scovo's settings."));
                card(ui, |ui| {
                    ui.checkbox(&mut self.c.start_menu, tr("Collegamento nel menu Start", "Start menu shortcut"));
                    ui.label(RichText::new(tr("Serve anche per le notifiche delle ricerche controllate.", "Also used for watched-search notifications.")).size(12.5).weak());
                    ui.add_space(8.0);
                    ui.checkbox(&mut self.c.desktop, tr("Collegamento sul desktop", "Desktop shortcut"));
                    ui.add_space(8.0);
                    ui.checkbox(&mut self.c.launch, tr("Apri Scovo alla fine", "Open Scovo when done"));
                });
                ui.add_space(12.0);
                ui.label(RichText::new(tr("Al primo avvio Scovo ti chiede dove cercare e se partire con Windows. Poi lo richiami con doppio Ctrl.", "On first start Scovo asks where to search and whether to start with Windows. Then call it with a double Ctrl.")).size(12.5).weak());
            }
            (mode, Page::Summary) => {
                Self::title(ui, tr("Tutto pronto", "Ready"), tr("Controlla e premi il pulsante per iniziare.", "Check and press the button to start."));
                card(ui, |ui| {
                    egui::Grid::new("sum").num_columns(2).spacing([18.0, 8.0]).show(ui, |ui| {
                        ui.label(RichText::new(tr("Tipo", "Type")).weak());
                        ui.label(if mode == Mode::Portable { tr("Versione portatile", "Portable version") } else { tr("Installazione per questo utente", "Installation for this user") });
                        ui.end_row();
                        ui.label(RichText::new(tr("Cartella", "Folder")).weak());
                        ui.label(self.c.dir.display().to_string());
                        ui.end_row();
                        if mode == Mode::Install {
                            let yes = |b: bool| if b { tr("sì", "yes") } else { tr("no", "no") };
                            ui.label(RichText::new(tr("Menu Start", "Start menu")).weak());
                            ui.label(yes(self.c.start_menu));
                            ui.end_row();
                            ui.label(RichText::new(tr("Desktop", "Desktop")).weak());
                            ui.label(yes(self.c.desktop));
                            ui.end_row();
                        }
                        ui.label(RichText::new(tr("Versione", "Version")).weak());
                        ui.label(VERSION);
                        ui.end_row();
                    });
                });
            }
            (mode, Page::Work) => {
                let (t, s) = match mode {
                    Mode::Uninstall => (tr("Rimozione in corso", "Removing"), tr("Un momento…", "One moment…")),
                    Mode::Portable => (tr("Copia in corso", "Copying"), tr("Un momento…", "One moment…")),
                    Mode::Install => (tr("Installazione in corso", "Installing"), tr("Un momento…", "One moment…")),
                };
                Self::title(ui, t, s);
                let g = self.progress.lock().unwrap();
                ui.add(egui::ProgressBar::new(g.frac).desired_height(8.0).corner_radius(CornerRadius::same(4)));
                ui.add_space(10.0);
                ui.label(&g.step);
                ui.add_space(14.0);
                let green = Color32::from_rgb(48, 190, 90);
                for l in g.log.iter().rev().skip(1).take(6) {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
                        tick(ui.painter(), r.center(), 4.0, green);
                        ui.label(RichText::new(l).size(12.5).weak());
                    });
                }
                let done = g.result.is_some();
                drop(g);
                if done {
                    self.page = Page::Done;
                } else {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                }
            }
            (mode, Page::Done) => {
                let result = self.progress.lock().unwrap().result.clone().unwrap_or(Ok(()));
                match result {
                    Ok(()) => {
                        let (t, s) = match mode {
                            Mode::Uninstall => (tr("Scovo è stato disinstallato", "Scovo has been uninstalled"), if self.c.delete_data { tr("Grazie per averlo usato.", "Thanks for using it.") } else { tr("Impostazioni e indice sono rimasti nella cartella, se reinstalli li ritrovi.", "Settings and index are still in the folder for a reinstall.") }),
                            Mode::Portable => (tr("Versione portatile pronta", "Portable version ready"), tr("Apri Scovo.exe da quella cartella, su qualsiasi PC Windows.", "Open Scovo.exe from that folder, on any Windows PC.")),
                            Mode::Install => (tr("Scovo è installato", "Scovo is installed"), tr("Lo trovi nel menu Start. Richiamalo in qualsiasi momento con doppio Ctrl.", "Find it in the Start menu. Call it any time with a double Ctrl.")),
                        };
                        Self::title(ui, t, s);
                        if mode != Mode::Uninstall {
                            ui.checkbox(&mut self.c.launch, tr("Apri Scovo adesso", "Open Scovo now"));
                        }
                    }
                    Err(e) => {
                        Self::title(ui, tr("Qualcosa non è andato", "Something went wrong"), tr("Nessun problema per il PC: puoi riprovare.", "Your PC is fine: you can try again."));
                        card(ui, |ui| {
                            ui.colored_label(Color32::from_rgb(220, 70, 60), e);
                        });
                        ui.add_space(10.0);
                        if ui.button(tr("Riprova", "Try again")).clicked() {
                            self.page = Page::Work;
                            self.start();
                        }
                        if ui.link(tr("Segnala il problema", "Report the problem")).clicked() {
                            sys::open_url(&format!("{}/issues/new", sys::REPO));
                        }
                    }
                }
            }
        }
    }

    fn buttons(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            match self.page {
                Page::Work => {
                    ui.add_enabled(false, egui::Button::new(tr("Attendi…", "Please wait…")).min_size(Vec2::new(110.0, 32.0)));
                }
                Page::Done => {
                    let ok = self.progress.lock().unwrap().result.as_ref().is_none_or(|r| r.is_ok());
                    if primary(ui, tr("Fine", "Finish")).clicked() {
                        if ok && self.c.launch && self.c.mode != Mode::Uninstall {
                            sys::launch(&self.c.dir);
                        }
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                page => {
                    let next = match (self.c.mode, page) {
                        (Mode::Uninstall, _) => tr("Disinstalla", "Uninstall"),
                        (Mode::Install, Page::Summary) => if self.existing.is_some() { tr("Aggiorna", "Update") } else { tr("Installa", "Install") },
                        (Mode::Portable, Page::Summary) => tr("Copia", "Copy"),
                        _ => tr("Avanti", "Next"),
                    };
                    let can = match page {
                        Page::License => self.accepted,
                        Page::Folder => self.c.dir.is_absolute(),
                        _ => true,
                    };
                    if ui.add_enabled_ui(can, |ui| primary(ui, next)).inner.clicked() {
                        self.go(1);
                    }
                    if page != Page::Welcome && ui.add(egui::Button::new(tr("Indietro", "Back")).min_size(Vec2::new(96.0, 32.0))).clicked() {
                        self.go(-1);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        if ui.add(egui::Button::new(tr("Annulla", "Cancel")).frame(false)).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                }
            }
        });
    }
}

impl eframe::App for Setup {
    fn clear_color(&self, v: &egui::Visuals) -> [f32; 4] {
        if self.glass {
            [0.0; 4]
        } else {
            v.panel_fill.to_normalized_gamma_f32()
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let dark = ui.visuals().dark_mode;
        let side_fill = if self.glass { Color32::TRANSPARENT } else if dark { Color32::from_rgb(30, 30, 34) } else { Color32::from_rgb(236, 236, 241) };
        let main_fill = if self.glass {
            if dark { Color32::from_black_alpha(90) } else { Color32::from_white_alpha(150) }
        } else {
            ui.visuals().panel_fill
        };
        egui::Panel::left("steps").exact_size(210.0).resizable(false).frame(egui::Frame::NONE.fill(side_fill)).show(ui, |ui| self.sidebar(ui));
        egui::Panel::bottom("buttons")
            .exact_size(64.0)
            .frame(egui::Frame::NONE.fill(main_fill).inner_margin(egui::Margin::symmetric(28, 14)))
            .show(ui, |ui| self.buttons(ui));
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(main_fill).inner_margin(egui::Margin { left: 32, right: 32, top: 30, bottom: 8 })).show(ui, |ui| self.body(ui));
    }
}

fn style(ctx: &egui::Context) {
    ctx.all_styles_mut(|s| {
        s.spacing.button_padding = Vec2::new(14.0, 6.0);
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
        s.visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
        s.visuals.widgets.active.corner_radius = CornerRadius::same(8);
        s.visuals.selection.bg_fill = Color32::from_rgb(10, 132, 255);
        for (_, f) in s.text_styles.iter_mut() {
            f.size = f.size.max(14.0);
        }
    });
}

fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let fill = if ui.visuals().dark_mode { Color32::from_white_alpha(14) } else { Color32::from_white_alpha(200) };
    egui::Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color.gamma_multiply(0.6)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// A big selectable card with a radio dot. True when clicked.
fn choice(ui: &mut egui::Ui, on: bool, title: &str, text: &str) -> bool {
    let accent = ui.visuals().selection.bg_fill;
    let fill = if on { accent.gamma_multiply(0.18) } else if ui.visuals().dark_mode { Color32::from_white_alpha(10) } else { Color32::from_white_alpha(180) };
    let stroke = if on { Stroke::new(1.5, accent) } else { Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color) };
    let r = egui::Frame::NONE
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(18.0), egui::Sense::hover());
                if on {
                    ui.painter().circle_filled(r.center(), 8.0, accent);
                    ui.painter().circle_filled(r.center(), 3.0, Color32::WHITE);
                } else {
                    ui.painter().circle_stroke(r.center(), 8.0, Stroke::new(1.5, ui.visuals().weak_text_color()));
                }
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(title).size(15.0).strong());
                    ui.add(egui::Label::new(RichText::new(text).size(12.5).weak()).wrap());
                });
            });
        });
    ui.interact(r.response.rect, ui.make_persistent_id(("choice", title)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// A check mark drawn with two strokes (no font needed).
fn tick(p: &egui::Painter, c: egui::Pos2, s: f32, color: Color32) {
    let st = Stroke::new(1.8, color);
    let a = c + Vec2::new(-s, 0.0);
    let b = c + Vec2::new(-s * 0.3, s * 0.7);
    let e = c + Vec2::new(s, -s * 0.7);
    p.line_segment([a, b], st);
    p.line_segment([b, e], st);
}

fn primary(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let accent = ui.visuals().selection.bg_fill;
    ui.add(egui::Button::new(RichText::new(text).color(Color32::WHITE).strong()).fill(accent).min_size(Vec2::new(110.0, 32.0)))
}

fn size(b: u64) -> String {
    if b >= 1 << 30 {
        format!("{:.1} GB", b as f64 / (1u64 << 30) as f64)
    } else {
        format!("{:.0} MB", (b as f64 / (1u64 << 20) as f64).max(1.0))
    }
}

// ---------------------------------------------------------------- start

fn main() -> eframe::Result {
    let uninstall = is_uninstaller();
    let existing = sys::installed();
    let dir = if uninstall {
        arg_value("--dir")
            .map(PathBuf::from)
            .or_else(|| std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).filter(|d| d.join(sys::EXE).is_file()))
            .or_else(|| existing.as_ref().map(|(d, _)| d.clone()))
            .unwrap_or_else(sys::default_install_dir)
    } else if let Some(d) = arg_value("--dir") {
        PathBuf::from(d)
    } else if has_arg("--portable") {
        sys::default_portable_dir()
    } else {
        existing.as_ref().map(|(d, _)| d.clone()).unwrap_or_else(sys::default_install_dir)
    };
    if uninstall && !cfg!(debug_assertions) && relaunch_from_temp(&dir) {
        return Ok(());
    }
    let mode = if uninstall {
        Mode::Uninstall
    } else if has_arg("--portable") || (cfg!(debug_assertions) && std::env::var("SETUP_MODE").as_deref() == Ok("portable")) {
        Mode::Portable
    } else {
        Mode::Install
    };
    let c = Choices { mode, dir, start_menu: !has_arg("--no-start-menu"), desktop: has_arg("--desktop"), launch: !has_arg("--no-launch"), delete_data: has_arg("--delete-data") };

    if has_arg("--silent") {
        let p = Arc::new(Mutex::new(Progress::default()));
        run(&c, &p);
        let ok = matches!(p.lock().unwrap().result, Some(Ok(())));
        std::process::exit(if ok { 0 } else { 1 });
    }

    let (w, h) = (760.0, 520.0);
    let icon = image::load_from_memory(ICON).ok().map(|i| {
        let i = i.to_rgba8();
        egui::IconData { width: i.width(), height: i.height(), rgba: i.into_raw() }
    });
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(if uninstall { tr("Disinstalla Scovo", "Uninstall Scovo") } else { tr("Installazione di Scovo", "Scovo Setup") })
        .with_app_id("scovo-setup")
        .with_inner_size([w, h])
        .with_resizable(false)
        .with_maximize_button(false)
        .with_transparent(cfg!(windows));
    if let Some(i) = icon {
        viewport = viewport.with_icon(i);
    }
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    let title = if uninstall { "Scovo uninstall" } else { "Scovo setup" };
    eframe::run_native(title, options, Box::new(move |cc| Ok(Box::new(Setup::new(cc, c, existing)))))
}
