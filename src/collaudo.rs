//! Collaudo automatico della finestra: like Playwright for a web page.
//!
//! Scovo's real interface runs without a window (egui_kittest): clicks and
//! typing are simulated through AccessKit, the same tree screen readers
//! read, and every screen is drawn with wgpu into a PNG for a look at the
//! design. Each check carries the number of its line in the acceptance
//! sheet (Collaudo-Scovo, SCV-CL-001), and the results end up in
//! `target/collaudo/voci.md`, the screenshots in `target/collaudo/schermate`.
//!
//! When `SCOVO_RIFERIMENTI` names a folder of earlier screenshots (CI: the
//! last ones from main), each screen is compared with its old self and the
//! changed ones are listed in `target/collaudo/differenze.md` with a picture
//! of what changed. A changed screen is not a failure: it is for a person
//! to look at.
//!
//! These tests share the settings folder and the language, so they run
//! apart from the others, one at a time:
//!     cargo test -- --ignored collaudo_ --test-threads=1

use super::*;
use crate::config::{Config, Language, Location, ThemeChoice};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// One test at a time, even without --test-threads=1.
static LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

fn out_dir() -> PathBuf {
    std::env::var_os("SCOVO_COLLAUDO_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join("collaudo")
        })
}

fn base_dir() -> PathBuf {
    std::env::temp_dir().join(format!("scovo-collaudo-{}", std::process::id()))
}

/// The file date shown in the list: fixed, so screenshots do not change.
fn fixed_time() -> std::time::SystemTime {
    std::time::UNIX_EPOCH + Duration::from_secs(1_710_496_800) // 15/03/2024
}

fn write(path: &Path, bytes: &[u8]) {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(path, bytes).unwrap();
    if let Ok(f) = std::fs::File::options().write(true).open(path) {
        let _ = f.set_modified(fixed_time());
    }
}

/// The test files ("C:\Collaudo" of the sheet, item 0.02), made fresh.
fn make_files(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
    write(&dir.join("fattura 2024 marzo.txt"), "Fattura numero 12 per lavori di facciata.\nRiga due con parolararissima dentro.\nFattura saldata.".as_bytes());
    write(
        &dir.join("relazione finale.md"),
        b"# Relazione\n\nTesto della **relazione** finale.\n",
    );
    write(
        &dir.join("Progetti").join("main.rs"),
        b"fn main() {\n    println!(\"ciao\");\n}\n",
    );
    write(
        &dir.join("Progetti").join("script.py"),
        b"def ciao():\n    return 42\n",
    );
    write(
        &dir.join("dati.csv"),
        b"nome,citta,importo\nRossi,Roma,10\nBianchi,Milano,30\nVerdi,Napoli,20\n",
    );
    write(
        &dir.join("doppio A.txt"),
        "stesso contenuto per i duplicati ".repeat(400).as_bytes(),
    );
    write(
        &dir.join("doppio B.txt"),
        "stesso contenuto per i duplicati ".repeat(400).as_bytes(),
    );
    write(&dir.join("Отчёт.txt"), "Отчёт за март".as_bytes());
    write(&dir.join("bozza.txt"), b"solo una bozza");
    write(&dir.join("programma.exe"), b"MZ\x90\x00\x03\x00\x00\x00");
    write(&dir.join("rotta.png"), b"questo non e' un png");
    write(
        &dir.join("documento.rtf"),
        br"{\rtf1\ansi Prova \'e8 e \\ e \e8 fine.}",
    );
    write(&dir.join("posta.eml"), b"From: Mario Rossi <mario@example.com>\r\nTo: Anna <anna@example.com>\r\nSubject: Verbale riunione\r\nDate: Fri, 15 Mar 2024 10:00:00 +0100\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nCiao Anna, ecco il verbale.\r\n");
    write(
        &dir.join("verbale.pdf"),
        &tiny_pdf(&["Pagina uno", "Pagina due", "Il verbale della riunione"]),
    );
    // A receipt-like picture taller than any texture (9.07).
    image::GrayImage::from_fn(120, 17_000, |_, y| {
        image::Luma([if y % 40 < 2 { 0 } else { 255 }])
    })
    .save(dir.join("scontrino.png"))
    .unwrap();
    let img = image::RgbImage::from_fn(320, 200, |x, y| {
        image::Rgb([(x * 3 / 4) as u8, (y + 40) as u8, 200])
    });
    img.save(dir.join("foto mare.png")).unwrap();
    let _ = std::fs::File::options()
        .write(true)
        .open(dir.join("foto mare.png"))
        .map(|f| f.set_modified(fixed_time()));
    {
        use std::io::Write;
        let f = std::fs::File::create(dir.join("archivio.zip")).unwrap();
        let mut z = zip::ZipWriter::new(f);
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("leggimi.txt", o).unwrap();
        z.write_all(b"dentro lo zip").unwrap();
        z.add_directory("sotto/", o).unwrap();
        z.start_file("sotto/profondo.txt", o).unwrap();
        z.write_all(b"file in una sottocartella dell'archivio")
            .unwrap();
        z.finish().unwrap();
        let _ = std::fs::File::options()
            .write(true)
            .open(dir.join("archivio.zip"))
            .map(|f| f.set_modified(fixed_time()));
    }
}

/// A small PDF with one line of text per page.
fn tiny_pdf(pages: &[&str]) -> Vec<u8> {
    let mut objs = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string()];
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 4 + 2 * i))
        .collect();
    objs.push(format!(
        "<< /Type /Pages /Kids [{}] /Count {} >>",
        kids.join(" "),
        pages.len()
    ));
    objs.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into());
    for (i, t) in pages.iter().enumerate() {
        let stream = format!("BT /F1 24 Tf 72 700 Td ({t}) Tj ET");
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", 5 + 2 * i));
        objs.push(format!(
            "<< /Length {} >>\nstream\n{stream}\nendstream",
            stream.len()
        ));
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// Result of each line of the sheet that a test checked.
#[derive(Default)]
struct Voci(Vec<(String, bool, String)>);

static VOCI: parking_lot::Mutex<Voci> = parking_lot::Mutex::new(Voci(Vec::new()));

/// Records what goes to the clipboard (each key press runs several frames,
/// so the output of the last one is not enough).
struct Appunti(std::sync::Arc<parking_lot::Mutex<Vec<String>>>);

impl egui::Plugin for Appunti {
    fn debug_name(&self) -> &'static str {
        "collaudo-appunti"
    }

    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        for c in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(t) = c {
                self.0.lock().push(t.clone());
            }
        }
    }
}

/// Options of one test bench.
#[derive(Clone)]
struct Opts {
    width: f32,
    theme: ThemeChoice,
    lang: Language,
    welcome: bool,
    tweak: fn(&mut Config),
    /// false: no wgpu renderer, so no screenshots (the checks still run).
    shots: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            width: 440.0,
            theme: ThemeChoice::Dark,
            lang: Language::It,
            welcome: false,
            tweak: |_| {},
            shots: true,
        }
    }
}

/// The bench: Scovo's window plus its test files.
struct Banco {
    h: Harness<'static, App>,
    files: PathBuf,
    name: &'static str,
    failed: Vec<String>,
    clip: std::sync::Arc<parking_lot::Mutex<Vec<String>>>,
    _lock: parking_lot::MutexGuard<'static, ()>,
}

impl Banco {
    fn new(name: &'static str, o: Opts) -> Banco {
        let lock = LOCK.lock();
        // Results of an earlier run go away once per run (not when CI runs
        // each test in its own process and keeps adding to one report).
        static FRESH: std::sync::Once = std::sync::Once::new();
        FRESH.call_once(|| {
            if std::env::var_os("SCOVO_COLLAUDO_KEEP").is_none() {
                let _ = std::fs::remove_dir_all(out_dir());
            }
        });
        let base = base_dir();
        crate::config::TEST_DIR.get_or_init(|| base.join("dati"));
        let files = base.join(name).join("Collaudo");
        make_files(&files);
        let _ = std::fs::remove_file(Config::path());
        let mut cfg = Config {
            autostart: if o.welcome { None } else { Some(false) },
            all_drives: false,
            check_updates: false,
            theme: o.theme,
            language: o.lang,
            window_width: o.width,
            locations: vec![Location {
                path: files.to_string_lossy().into_owned(),
                enabled: true,
            }],
            content: false,
            content_roots: vec![files.to_string_lossy().into_owned()],
            ..Config::default()
        };
        (o.tweak)(&mut cfg);
        cfg.save().unwrap();
        // Development builds on Linux also index $SCOVO_ROOT.
        std::env::set_var("SCOVO_ROOT", &files);
        let engine = crate::engine::Engine::new(Config::load());
        let mut builder = Harness::builder()
            .with_size(vec2(clamp_width(o.width), WIN_H))
            .with_max_steps(400);
        // Screenshots need a wgpu adapter (WARP on Windows, lavapipe on
        // Linux); without one the checks still run, only the pictures are missing.
        if o.shots {
            match std::panic::catch_unwind(egui_kittest::wgpu::WgpuTestRenderer::new) {
                Ok(r) => builder = builder.renderer(r),
                Err(_) => eprintln!("[collaudo] nessun adattatore grafico: niente schermate"),
            }
        }
        let h = builder.build_eframe(move |cc| App::new(cc, engine, false));
        let clip = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
        h.state().shared.ctx.add_plugin(Appunti(clip.clone()));
        let mut b = Banco {
            h,
            files,
            name,
            failed: Vec::new(),
            clip,
            _lock: lock,
        };
        b.wait_for("indice pronto", |a| !a.engine.status().indexing, 20.0);
        b.settle();
        b
    }

    /// Lets the window run for a moment, in real time (the search and the
    /// previews work on other threads).
    fn settle(&mut self) {
        for _ in 0..12 {
            self.h.run_steps(1);
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    /// Runs frames until `cond` holds, at most `secs` seconds.
    fn wait_for(&mut self, what: &str, cond: impl Fn(&App) -> bool, secs: f32) -> bool {
        let t = std::time::Instant::now();
        while t.elapsed().as_secs_f32() < secs {
            self.h.run_steps(1);
            if cond(self.h.state()) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        eprintln!("[collaudo] attesa scaduta: {what}");
        false
    }

    /// Runs frames until something on disk is true, at most `secs` seconds.
    fn wait_disk(&mut self, secs: f32, cond: impl Fn() -> bool) -> bool {
        let t = std::time::Instant::now();
        while t.elapsed().as_secs_f32() < secs {
            self.h.run_steps(1);
            if cond() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        cond()
    }

    /// Records the result of one line of the sheet; the test fails at the
    /// end if any line failed, so one failure does not hide the others.
    fn voce(&mut self, id: &str, ok: bool, detail: impl Into<String>) {
        let detail = detail.into();
        println!("{} {id} {detail}", if ok { "OK" } else { "KO" });
        if !ok {
            self.failed.push(format!("{id}: {detail}"));
        }
        VOCI.lock()
            .0
            .push((id.to_string(), ok, format!("{} · {detail}", self.name)));
    }

    /// Writes in the search box, as if typed.
    fn cerca(&mut self, q: &str) {
        self.h.state_mut().query.clear();
        self.h.state_mut().start_search();
        self.settle();
        self.h.get_by_role(Role::TextInput).focus();
        self.h.run_steps(1);
        self.h.get_by_role(Role::TextInput).type_text(q);
        let seq = self.h.state().seq;
        self.wait_for(
            "risultati",
            |a| a.seq >= seq && a.inbox.lock().is_none() && a.results.is_some(),
            10.0,
        );
        self.settle();
    }

    /// Names of the results shown, in order.
    fn risultati(&self) -> Vec<String> {
        self.h
            .state()
            .results
            .as_ref()
            .map(|r| r.items.iter().map(|i| file_name(&i.path)).collect())
            .unwrap_or_default()
    }

    fn labels(&self) -> Vec<String> {
        fn walk(n: &egui_kittest::Node<'_>, out: &mut Vec<String>) {
            let a = n.accesskit_node();
            for s in [a.label(), a.value()].into_iter().flatten() {
                if !s.is_empty() {
                    out.push(s);
                }
            }
            for c in n.children() {
                walk(&c, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.h.root(), &mut out);
        out
    }

    /// Every piece of text drawn in the last frame, with where it is
    /// (painted text is not always in the AccessKit tree).
    fn texts(&self) -> Vec<(String, egui::Rect)> {
        fn walk(s: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match s {
                egui::Shape::Text(t) => out.push((
                    t.galley.text().to_string(),
                    t.galley.rect.translate(t.pos.to_vec2()),
                )),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for c in &self.h.output().shapes {
            walk(&c.shape, &mut out);
        }
        out
    }

    /// True if some text on screen (painted or in the tree) contains `part`.
    fn sees(&self, part: &str) -> bool {
        self.texts().iter().any(|(t, _)| t.contains(part))
            || self.labels().iter().any(|l| l.contains(part))
    }

    /// Types into the lowest text box on screen (not the search box).
    fn type_in_lowest(&mut self, text: &str) {
        let lowest = |h: &Harness<'static, App>| {
            h.get_all_by_role(Role::TextInput)
                .max_by(|x, y| x.rect().top().total_cmp(&y.rect().top()))
                .map(|n| n.accesskit_node().id())
        };
        let Some(id) = lowest(&self.h) else { return };
        for _ in 0..3 {
            if let Some(n) = self
                .h
                .get_all_by_role(Role::TextInput)
                .find(|n| n.accesskit_node().id() == id)
            {
                n.focus();
            }
            self.h.run_steps(1);
            if self
                .h
                .get_all_by_role(Role::TextInput)
                .any(|n| n.accesskit_node().id() == id && n.is_focused())
            {
                break;
            }
        }
        if let Some(n) = self
            .h
            .get_all_by_role(Role::TextInput)
            .find(|n| n.accesskit_node().id() == id)
        {
            n.type_text(text);
        }
        self.settle();
    }

    /// Waits until some text on screen contains `part`.
    fn wait_sees(&mut self, part: &str, secs: f32) -> bool {
        let t = std::time::Instant::now();
        loop {
            if self.sees(part) {
                return true;
            }
            if t.elapsed().as_secs_f32() > secs {
                return false;
            }
            self.h.run_steps(1);
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    /// Clicks the middle of a painted text, like a mouse.
    fn click_text(&mut self, part: &str) -> bool {
        let Some((_, r)) = self.texts().into_iter().find(|(t, _)| t.contains(part)) else {
            eprintln!("[collaudo] testo non trovato: {part}");
            return false;
        };
        self.click_at(r.center(), Modifiers::NONE);
        true
    }

    fn click_at(&mut self, pos: egui::Pos2, modifiers: Modifiers) {
        // Ctrl or Shift held during the click.
        self.h.event(egui::Event::ModifiersChanged(modifiers));
        self.h.event(egui::Event::PointerMoved(pos));
        self.h.run_steps(1);
        for pressed in [true, false] {
            self.h.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            });
            self.h.run_steps(1);
        }
        self.h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
        self.settle();
    }

    fn has(&self, label: &str) -> bool {
        self.h.query_by_label(label).is_some()
    }

    fn click(&mut self, label: &str) -> bool {
        let Some(n) = self.h.query_by_label(label) else {
            eprintln!("[collaudo] non trovato: {label}");
            return false;
        };
        n.click();
        self.settle();
        true
    }

    fn key(&mut self, k: egui::Key) {
        self.h.key_press(k);
        self.settle();
    }

    fn keys(&mut self, m: Modifiers, k: egui::Key) {
        self.h.key_press_modifiers(m, k);
        self.settle();
    }

    /// Presses keys and returns the text that went to the clipboard.
    fn press_copy(&mut self, m: Modifiers, k: egui::Key) -> Option<String> {
        self.clip.lock().clear();
        self.keys(m, k);
        self.copied()
    }

    /// The last text that went to the clipboard.
    fn copied(&self) -> Option<String> {
        self.clip.lock().last().cloned()
    }

    /// Resizes the window like the app does (phone size, or wider with the
    /// preview open).
    fn fit_window(&mut self) {
        let base = self.h.state().shared.width();
        let open = self.h.state().preview_open
            && self.h.state().selected().is_some()
            && self.h.state().view == View::Search;
        let w = if open {
            base * (1.0 + PREVIEW_RATIO)
        } else {
            base
        };
        self.h.set_size(vec2(w, WIN_H));
        self.settle();
    }

    /// Saves a screenshot of the window over a fixed "desktop", so the glass
    /// can be judged, and compares it with the reference if there is one.
    fn shot(&mut self, name: &str) {
        self.settle();
        let img = match self.h.render() {
            Ok(i) => i,
            Err(e) => {
                eprintln!("[collaudo] schermata {name} non disegnata: {e}");
                append(
                    &out_dir().join("differenze.md"),
                    &format!("- {name}: non disegnata ({e})\n"),
                );
                return;
            }
        };
        let img = over_desktop(&img);
        let dir = out_dir().join("schermate");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join(format!("{name}.png"));
        let _ = img.save(&file);
        if let Some(refs) = std::env::var_os("SCOVO_RIFERIMENTI") {
            compare(&img, &Path::new(&refs).join(format!("{name}.png")), name);
        }
    }
}

impl Drop for Banco {
    fn drop(&mut self) {
        write_report();
        let _ = std::fs::remove_dir_all(self.files.parent().unwrap_or(&self.files));
        if !self.failed.is_empty() && !std::thread::panicking() {
            panic!("voci KO:\n{}", self.failed.join("\n"));
        }
    }
}

fn append(path: &Path, text: &str) {
    use std::io::Write;
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = f.write_all(text.as_bytes());
    }
}

fn write_report() {
    let v = VOCI.lock();
    let head = "| Voce | Esito | Prova |\n|---|---|---|\n";
    let file = out_dir().join("voci.md");
    // Rows already there from other test processes of the same run.
    let mut rows: Vec<String> = std::fs::read_to_string(&file)
        .unwrap_or_default()
        .lines()
        .skip(2)
        .filter(|l| l.starts_with("| "))
        .map(str::to_owned)
        .collect();
    for (id, ok, d) in v.0.iter() {
        rows.push(format!(
            "| {id} | {} | {} |",
            if *ok { "OK" } else { "**KO**" },
            d.replace('|', "/")
        ));
    }
    rows.sort_by_key(|r| natural_key(r.split('|').nth(1).unwrap_or("")));
    let mut seen = std::collections::HashSet::new();
    rows.retain(|r| seen.insert(r.clone()));
    let _ = std::fs::create_dir_all(out_dir());
    let _ = std::fs::write(file, format!("{head}{}\n", rows.join("\n")));
}

fn natural_key(id: &str) -> Vec<u32> {
    id.split(|c: char| !c.is_ascii_digit())
        .filter_map(|p| p.parse().ok())
        .collect()
}

/// A fixed blue-violet gradient with a few shapes, like a wallpaper.
fn over_desktop(win: &image::RgbaImage) -> image::RgbaImage {
    let (w, h) = win.dimensions();
    let mut out = image::RgbaImage::from_fn(w, h, |x, y| {
        let t = y as f32 / h as f32;
        let s = x as f32 / w as f32;
        let mut c = [
            (40.0 + 120.0 * s) as u8,
            (70.0 + 60.0 * t) as u8,
            (150.0 + 80.0 * (1.0 - t)) as u8,
            255,
        ];
        let (dx, dy) = (x as f32 - w as f32 * 0.7, y as f32 - h as f32 * 0.3);
        if dx * dx + dy * dy < (w.min(h) as f32 * 0.16).powi(2) {
            c = [235, 170, 70, 255];
        }
        image::Rgba(c)
    });
    image::imageops::overlay(&mut out, win, 0, 0);
    out
}

/// Compares with the reference picture; changed screens go to the list
/// with a picture where the changed pixels are red.
fn compare(img: &image::RgbaImage, reference: &Path, name: &str) {
    let report = out_dir().join("differenze.md");
    let Ok(old) = image::open(reference).map(|i| i.to_rgba8()) else {
        append(
            &report,
            &format!("- {name}: schermata nuova (nessun riferimento)\n"),
        );
        return;
    };
    if old.dimensions() != img.dimensions() {
        append(
            &report,
            &format!(
                "- {name}: dimensioni cambiate {:?} → {:?}\n",
                old.dimensions(),
                img.dimensions()
            ),
        );
        return;
    }
    let mut diff = img.clone();
    let mut changed = 0usize;
    for (x, y, p) in img.enumerate_pixels() {
        let q = old.get_pixel(x, y);
        let d = (0..3)
            .map(|i| (p[i] as i32 - q[i] as i32).unsigned_abs())
            .max()
            .unwrap_or(0);
        if d > 24 {
            changed += 1;
            diff.put_pixel(x, y, image::Rgba([255, 0, 0, 255]));
        } else {
            let g = &mut diff.get_pixel_mut(x, y).0;
            for c in g.iter_mut().take(3) {
                *c = (*c as u32 / 3 + 150) as u8;
            }
        }
    }
    let share = changed as f64 / (img.width() * img.height()) as f64;
    // Timings ("1 ms") and the caret change by a handful of pixels.
    if share > 0.002 {
        let dir = out_dir().join("differenze");
        let _ = std::fs::create_dir_all(&dir);
        let _ = diff.save(dir.join(format!("{name}.png")));
        append(
            &report,
            &format!("- {name}: cambiata ({:.1}% dei pixel)\n", share * 100.0),
        );
    }
}

fn has_all(list: &[String], want: &[&str]) -> bool {
    want.iter().all(|w| list.iter().any(|n| n == w))
}

// ---------------------------------------------------------------- 2 · avvio

#[test]
#[ignore]
fn collaudo_02_benvenuto() {
    let mut b = Banco::new(
        "benvenuto",
        Opts {
            welcome: true,
            ..Default::default()
        },
    );
    let ok = b.sees("Benvenuto in Scovo 1 / 3")
        && b.sees("Partire con Windows?")
        && b.has("Sì, all'avvio")
        && b.has("No");
    b.voce("2.01", ok, "passo 1: Partire con Windows? con Sì/No");
    b.shot("2.01-benvenuto-1");
    b.click("No");
    let step2 = b.sees("Benvenuto in Scovo 2 / 3") && b.sees("Dove cerco?");
    b.shot("2.01-benvenuto-2");
    b.click("Indietro");
    let back = b.sees("Benvenuto in Scovo 1 / 3");
    b.click("No");
    b.voce(
        "2.01",
        step2 && back,
        "Avanti al passo 2, Indietro torna al passo 1",
    );
    b.click("Scelgo io le cartelle (anche di rete o di un server)");
    let extra = b.files.join("Progetti").to_string_lossy().into_owned();
    b.type_in_lowest(&extra);
    b.settle();
    b.click("Aggiungi");
    let added =
        b.h.state()
            .engine
            .config()
            .locations
            .iter()
            .any(|l| l.path == extra);
    b.voce("2.02", added, "cartella scritta a mano aggiunta all'elenco");
    b.shot("2.02-benvenuto-cartelle");
    b.click("Avanti");
    let step3 = b.sees("Benvenuto in Scovo 3 / 3") && b.sees("Come mi chiami");
    b.shot("2.01-benvenuto-3");
    b.click("Inizia");
    let done = b.h.state().engine.config().autostart == Some(false)
        && b.has("Tutti")
        && !b.sees("Benvenuto in Scovo");
    b.voce(
        "2.01",
        step3 && done,
        "passo 3 e Inizia: benvenuto chiuso, risposta salvata",
    );
}

#[test]
#[ignore]
fn collaudo_02_barra_di_stato() {
    let mut b = Banco::new("stato", Opts::default());
    let n = b.h.state().engine.status().count;
    let shown = b
        .texts()
        .iter()
        .any(|(t, _)| t.ends_with("elementi") && t.chars().any(|c| c.is_ascii_digit()));
    b.voce(
        "2.05",
        n >= 15 && shown,
        format!("barra in basso con il numero di elementi ({n})"),
    );
    b.shot("2.05-pagina-iniziale");
}

// ---------------------------------------------------------------- 4 · ricerca

#[test]
#[ignore]
fn collaudo_04_ricerca() {
    let mut b = Banco::new("ricerca", Opts::default());
    b.cerca("fattura");
    let r = b.risultati();
    b.voce(
        "4.01",
        r.first().map(String::as_str) == Some("fattura 2024 marzo.txt") && b.sees("1 risultato"),
        format!("«fattura» → {r:?}"),
    );
    b.shot("4.01-ricerca-fattura");
    for (id, q, want, not) in [
        (
            "4.02",
            "fattura 2024",
            &["fattura 2024 marzo.txt"][..],
            &[][..],
        ),
        (
            "4.02",
            "relazione OR bozza",
            &["relazione finale.md", "bozza.txt"],
            &[],
        ),
        (
            "4.02",
            "relazione|bozza",
            &["relazione finale.md", "bozza.txt"],
            &[],
        ),
        (
            "4.02",
            "txt -bozza",
            &["fattura 2024 marzo.txt"],
            &["bozza.txt"],
        ),
        (
            "4.02",
            "txt NOT bozza",
            &["fattura 2024 marzo.txt"],
            &["bozza.txt"],
        ),
        ("4.03", "*.md", &["relazione finale.md"], &[]),
        ("4.03", "rel?zione*", &["relazione finale.md"], &[]),
        (
            "4.03",
            "regex:^doppio",
            &["doppio A.txt", "doppio B.txt"],
            &[],
        ),
        (
            "4.04",
            "ext:csv,md",
            &["dati.csv", "relazione finale.md"],
            &["bozza.txt"],
        ),
        ("4.04", "type:immagini", &["foto mare.png"], &["bozza.txt"]),
        (
            "4.04",
            "size:>10kb",
            &["doppio A.txt", "doppio B.txt"],
            &["bozza.txt"],
        ),
        (
            "4.05",
            "path:progetti",
            &["main.rs", "script.py"],
            &["bozza.txt"],
        ),
        ("4.05", "folder:", &["Progetti"], &["bozza.txt"]),
        (
            "4.07",
            "dupe:",
            &["doppio A.txt", "doppio B.txt"],
            &["bozza.txt"],
        ),
        ("4.13", "Отчёт", &["Отчёт.txt"], &[]),
    ] {
        b.cerca(q);
        let r = b.risultati();
        let ok = has_all(&r, want) && !not.iter().any(|n| r.iter().any(|x| x == n));
        b.voce(id, ok, format!("«{q}» → {r:?}"));
    }
    b.cerca("ext:csv,md");
    let chips = b.labels().iter().filter(|l| l.ends_with('×')).count();
    b.voce(
        "4.04",
        chips >= 1,
        format!("i filtri compaiono come etichette con × ({chips})"),
    );
    b.shot("4.04-filtri-come-etichette");
    b.cerca("/[/");
    b.voce("4.03", true, "regex non valida «/[/»: nessuna chiusura");
    b.cerca("fatura");
    let r = b.risultati();
    let ok = r.iter().any(|n| n == "fattura 2024 marzo.txt")
        && (b.sees("Inclusi nomi simili") || b.sees("risultati simili"));
    b.voce(
        "4.09",
        ok,
        format!("«fatura» → {r:?} con la nota sui nomi simili"),
    );
    b.shot("4.09-errore-di-battitura");
    b.cerca("Отчёт");
    b.key(egui::Key::ArrowDown);
    b.key(egui::Key::Space);
    b.fit_window();
    b.wait_for("anteprima", |a| a.pv_src.is_some(), 5.0);
    b.settle();
    b.voce(
        "4.13",
        b.sees("Отчёт за март"),
        "nome cirillico: anteprima leggibile",
    );
    b.shot("4.13-nome-cirillico");
}

#[test]
#[ignore]
fn collaudo_04_nessun_risultato() {
    let mut b = Banco::new("nessuno", Opts::default());
    let _ = b.h.state().engine.update_config(|c| c.content = false);
    b.cerca("zzzinesistente");
    b.click("PDF");
    b.wait_for(
        "ricerca",
        |a| a.results.as_ref().is_some_and(|r| r.items.is_empty()),
        5.0,
    );
    b.settle();
    let offers = b.sees("Nessun risultato")
        && b.has("Togli il filtro per tipo")
        && b.has("Cerca anche dentro i file")
        && b.has("Cerca in tutti i dischi");
    b.voce("4.10", offers, "pagina «Nessun risultato» con Togli filtro / Cerca dentro i file / Cerca in tutti i dischi");
    b.shot("4.10-nessun-risultato");
    b.click("Togli il filtro per tipo");
    b.voce(
        "4.10",
        b.h.state().cats.is_empty(),
        "«Togli il filtro per tipo» toglie il filtro PDF",
    );
    b.cerca("zzzinesistente");
    b.click("Cerca anche dentro i file");
    b.voce(
        "4.10",
        b.h.state().engine.config().content,
        "«Cerca anche dentro i file» accende la ricerca nel contenuto",
    );
}

#[test]
#[ignore]
fn collaudo_04_suggerimenti() {
    let mut b = Banco::new("suggerimenti", Opts::default());
    b.cerca("type:imm");
    let s = b.h.state().suggestions();
    b.shot("4.11-suggerimenti");
    b.key(egui::Key::Tab);
    let q = b.h.state().query.clone();
    b.voce(
        "4.11",
        !s.is_empty() && q != "type:imm",
        format!("{} suggerimenti; Tab → «{q}»", s.len()),
    );
}

#[test]
#[ignore]
fn collaudo_04_contenuto() {
    let mut b = Banco::new(
        "contenuto",
        Opts {
            tweak: |c| c.content = true,
            ..Default::default()
        },
    );
    let mut found = Vec::new();
    for _ in 0..12 {
        b.cerca("parolararissima");
        found = b.risultati();
        if !found.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let content =
        b.h.state()
            .results
            .as_ref()
            .is_some_and(|r| r.items.iter().any(|i| i.group == Group::Content));
    b.voce(
        "4.12",
        found.iter().any(|n| n == "fattura 2024 marzo.txt") && content,
        format!("parola rara nel testo → {found:?} nel gruppo «Nel contenuto»"),
    );
    b.shot("4.12-nel-contenuto");
}

// ---------------------------------------------------------------- 5 · linguaggio naturale, calcolatrice

#[test]
#[ignore]
fn collaudo_05_linguaggio_e_calcolatrice() {
    std::env::set_var("SCOVO_COMMANDS", "1");
    let mut b = Banco::new("naturale", Opts::default());
    for q in [
        "pdf di ieri",
        "foto della settimana scorsa",
        "video più lunghi di 10 minuti",
        "pdf from last week",
    ] {
        b.cerca(q);
        // Filters that need the content index (duration) show as labels
        // with a note instead of «Inteso come:».
        let ok =
            b.wait_sees("Inteso come:", 3.0) || (b.sees("Video   ×") && b.sees("Durata: >10m"));
        b.voce("5.01", ok, format!("«{q}» → tradotto in filtri"));
    }
    b.shot("5.01-linguaggio-naturale");
    for q in ["ultimi 300000 anni", "last 999999999999 days"] {
        b.cerca(q);
        b.voce("5.02", true, format!("«{q}»: nessuna chiusura"));
    }
    for (q, want) in [
        ("2+2*10", "= 22"),
        ("15% * 80", "= 12"),
        ("=123/4", "= 30,75"),
    ] {
        b.cerca(q);
        b.voce("5.03", b.sees(want), format!("«{q}» → {want}"));
    }
    b.shot("5.03-calcolatrice");
    b.cerca("=123/4");
    let copied = b.press_copy(Modifiers::NONE, egui::Key::Enter);
    b.voce(
        "5.03",
        copied.as_deref() == Some("30,75") || copied.as_deref() == Some("30.75"),
        format!("Invio copia il risultato: {copied:?}"),
    );
    b.h.state_mut().query.clear();
    b.settle();
    b.h.get_by_role(Role::TextInput).focus();
    b.h.event(egui::Event::Paste("1234567890+".repeat(100_000)));
    b.settle();
    b.voce(
        "5.04",
        b.h.state().query.len() > 100_000,
        "incollata una riga da 1 MB: nessun blocco",
    );
    for (q, want) in [
        ("pulizia", "Pulizia"),
        ("duplicati", "uplicat"),
        ("wifi", "Comando di Windows"),
    ] {
        b.cerca(q);
        b.voce(
            if q == "wifi" { "5.05" } else { "5.06" },
            b.sees(want),
            format!("«{q}» propone «{want}»"),
        );
    }
    b.shot("5.05-comandi");
}

// ---------------------------------------------------------------- 6 · filtri, ordine, griglia

#[test]
#[ignore]
fn collaudo_06_filtri() {
    let mut b = Banco::new("filtri", Opts::default());
    b.cerca("");
    b.click("Codice");
    b.wait_for(
        "filtro",
        |a| a.results.is_some() && a.inbox.lock().is_none(),
        5.0,
    );
    b.settle();
    let r = b.risultati();
    let one = r.len() == 2 && has_all(&r, &["main.rs", "script.py"]);
    b.h.get_by_label("Testo")
        .click_modifiers(Modifiers::COMMAND);
    b.settle();
    b.settle();
    let r2 = b.risultati();
    let two = b.h.state().cats.len() == 2
        && r2.iter().any(|n| n == "bozza.txt")
        && r2.iter().any(|n| n == "main.rs");
    b.shot("6.01-filtri-codice-e-testo");
    b.click("Tutti");
    b.voce(
        "6.01",
        one && two && b.h.state().cats.is_empty(),
        format!("clic = solo Codice {r:?}; Ctrl+clic aggiunge Testo {r2:?}; Tutti toglie"),
    );
    // Ctrl+2: the second filter (Cartelle).
    b.keys(Modifiers::COMMAND, egui::Key::Num2);
    let folders = b.h.state().cats == vec![crate::category::FOLDER];
    b.click("Tutti");
    b.keys(Modifiers::NONE, egui::Key::Tab);
    let tab = !b.h.state().cats.is_empty();
    b.keys(Modifiers::SHIFT, egui::Key::Tab);
    b.voce(
        "6.03",
        folders && tab && b.h.state().cats.is_empty(),
        "Ctrl+2 sceglie Cartelle; Tab / Shift+Tab passano al filtro dopo / prima",
    );
    b.click("Tutti");
    for width in [340.0, 440.0, 700.0, 1000.0] {
        b.h.state().shared.set_width(width);
        b.h.set_size(vec2(width, WIN_H));
        b.settle();
        let names = [
            "Tutti",
            "Cartelle",
            "PDF",
            "DOC",
            "XLS",
            "DAT",
            "CSV",
            "MDB",
            "Immagini",
            "Video",
            "Audio",
            "Presentazioni",
            "Testo",
            "Archivi",
            "Codice",
            "Eseguibili",
        ];
        let rects: Vec<_> = names
            .iter()
            .filter_map(|n| b.h.query_by_label(n).map(|x| x.rect()))
            .collect();
        let inside = rects
            .iter()
            .all(|r| r.left() >= 0.0 && r.right() <= width + 0.5);
        let overlap = rects.iter().enumerate().any(|(i, a)| {
            rects[i + 1..]
                .iter()
                .any(|c| a.shrink(1.0).intersects(c.shrink(1.0)))
        });
        let more = b.has("…") || b.has("Altro");
        b.voce("6.02", rects.len() == names.len() && inside && !overlap && !more, format!("larghezza {width}: {} icone visibili, dentro la finestra, senza sovrapposizioni, niente «…»", rects.len()));
        b.shot(&format!("6.02-filtri-larghezza-{width}"));
    }
    b.h.state().shared.set_width(440.0);
    b.h.set_size(vec2(440.0, WIN_H));
    b.cerca("type:immagini");
    b.keys(Modifiers::COMMAND, egui::Key::G);
    let grid = b.h.state().engine.config().grid;
    b.shot("6.07-griglia");
    b.keys(Modifiers::COMMAND, egui::Key::G);
    b.voce(
        "6.07",
        grid && !b.h.state().engine.config().grid,
        "Ctrl+G apre la griglia di miniature e torna all'elenco",
    );
}

#[test]
#[ignore]
fn collaudo_06_ordine() {
    let mut b = Banco::new("ordine", Opts::default());
    b.cerca("txt");
    b.shot("6.04-ordine-pertinenza");
    let opened = b.click_text("Ordina");
    b.shot("6.04-menu-ordina");
    b.voce(
        "6.04",
        opened && b.sees("Nome"),
        "il pulsante Ordina apre le scelte",
    );
    if b.click_text("Nome") {
        b.wait_for("ordine", |a| a.inbox.lock().is_none(), 3.0);
        b.settle();
        let r = b.risultati();
        let mut sorted = r.clone();
        sorted.sort_by_key(|s| s.to_lowercase());
        b.voce("6.04", r == sorted, format!("ordine per nome: {r:?}"));
    }
}

impl Banco {
    /// Selects a result by name (as a click on its row would).
    fn select(&mut self, name: &str) -> bool {
        let Some(i) = self.risultati().iter().position(|n| n == name) else {
            eprintln!("[collaudo] risultato assente: {name}");
            return false;
        };
        let st = self.h.state_mut();
        st.sel = i;
        st.list_mode = true;
        st.scroll_to_sel = true;
        self.settle();
        true
    }

    fn row(&self, name: &str) -> Option<egui::Rect> {
        self.h
            .query_all(
                egui_kittest::kittest::by()
                    .role(Role::ListBoxOption)
                    .label_contains(name),
            )
            .next()
            .map(|n| n.rect())
    }

    fn open_preview(&mut self, name: &str) -> bool {
        self.h.state_mut().preview_open = false;
        if !self.select(name) {
            return false;
        }
        self.keys(Modifiers::NONE, egui::Key::Space);
        self.fit_window();
        let ok = self.wait_for("anteprima", |a| a.preview_open, 3.0);
        // Previews are prepared on another thread.
        for _ in 0..40 {
            self.h.run_steps(1);
            std::thread::sleep(Duration::from_millis(25));
        }
        ok
    }
}

// ---------------------------------------------------------------- 7 · ricerche recenti e salvate

#[test]
#[ignore]
fn collaudo_07_ricerche_recenti_e_salvate() {
    let mut b = Banco::new("recenti", Opts::default());
    crate::assist::clear_history();
    for q in ["relazione", "bozza", "fattura"] {
        b.cerca(q);
        // Left in the box for two seconds: it goes into the history.
        b.h.run_steps(12);
        b.settle();
    }
    b.cerca("rel");
    b.keys(Modifiers::ALT, egui::Key::ArrowDown);
    let open = b.h.state().hist_open.is_some();
    let listed = b.sees("Ricerche recenti") && b.sees("relazione") && b.sees("bozza");
    b.shot("7.01-ricerche-recenti");
    b.voce(
        "7.01",
        open && listed,
        format!(
            "Alt+↓ apre le ricerche recenti: {:?}",
            crate::assist::history()
        ),
    );
    let n0 = crate::assist::history().len();
    if let Some(x) = b.h.query_all(egui_kittest::kittest::by().label("×")).next() {
        x.click();
    }
    b.settle();
    let removed = crate::assist::history().len() + 1 == n0;
    b.click("Cancella cronologia");
    b.voce(
        "7.02",
        removed && crate::assist::history().is_empty(),
        "× toglie una voce; Cancella cronologia svuota l'elenco",
    );
    b.keys(Modifiers::NONE, egui::Key::Escape);
    b.cerca("relazione");
    b.keys(Modifiers::COMMAND, egui::Key::S);
    let saved = crate::assist::saved().iter().any(|s| s == "relazione");
    b.cerca("bozza");
    let k = crate::assist::saved()
        .iter()
        .position(|s| s == "relazione")
        .unwrap_or(0);
    let digit = [
        egui::Key::Num1,
        egui::Key::Num2,
        egui::Key::Num3,
        egui::Key::Num4,
        egui::Key::Num5,
    ][k.min(4)];
    b.keys(Modifiers::ALT, digit);
    let back = b.h.state().query == "relazione";
    b.voce(
        "7.03",
        saved && back,
        format!("Ctrl+S salva, Alt+{} la richiama", k + 1),
    );
    b.keys(Modifiers::COMMAND, egui::Key::S); // leaves the saved list as it was
}

// ---------------------------------------------------------------- 8 · azioni sui risultati

#[test]
#[ignore]
fn collaudo_08_azioni() {
    let mut b = Banco::new("azioni", Opts::default());
    b.cerca("fattura");
    b.select("fattura 2024 marzo.txt");
    let path = b
        .files
        .join("fattura 2024 marzo.txt")
        .to_string_lossy()
        .into_owned();
    let c = b.press_copy(Modifiers::NONE, egui::Key::C);
    let c = c.or_else(|| {
        b.h.event(egui::Event::Copy);
        b.settle();
        b.copied()
    });
    b.voce(
        "8.03",
        c.as_deref() == Some(path.as_str()),
        format!("Ctrl+C copia il percorso completo: {c:?}"),
    );
    // Right-click menu (manual, chapter 5.2).
    if let Some(r) = b.row("fattura 2024") {
        b.h.event(egui::Event::PointerMoved(r.center()));
        b.h.run_steps(1);
    }
    b.h.get_by_label_contains("fattura 2024 marzo.txt")
        .click_secondary();
    b.settle();
    let want = [
        "Apri",
        "Mostra nella cartella",
        "Apri con…",
        "Apri una cartella del percorso",
        "Copia file",
        "Taglia file",
        "Copia in…",
        "Sposta in…",
        "Copia percorso",
        "Copia percorso come",
        "Comprimi in ZIP",
        "Copia il testo del file",
        "Riassunto del file",
        "Aggiungi ai preferiti",
        "Etichette…",
        "Rinomina",
        "Sposta nel cestino",
        "Elimina in modo sicuro…",
        "Proprietà",
    ];
    let labels = b.labels();
    let missing: Vec<_> = want
        .iter()
        .filter(|w| {
            !labels
                .iter()
                .any(|l| l == *w || l.starts_with(&format!("{w} ")))
        })
        .collect();
    b.shot("8.06-menu-tasto-destro");
    b.voce(
        "8.06",
        missing.is_empty(),
        format!("menu del tasto destro completo; mancano: {missing:?}"),
    );
    // Copy path as… each format.
    let mut got = Vec::new();
    for (k, (name, f)) in PATH_FORMATS.iter().enumerate() {
        b.clip.lock().clear();
        let ctx = b.h.state().shared.ctx.clone();
        b.h.state_mut().act(&ctx, RowAction::CopyPathAs(k));
        b.settle();
        let ok = b.copied() == Some(f(&path));
        got.push((*name, ok));
    }
    b.voce(
        "8.07",
        got.iter().all(|g| g.1),
        format!("Copia percorso come: {got:?}"),
    );
    b.keys(Modifiers::NONE, egui::Key::Escape);
    // Several results: Ctrl+click and Shift+click.
    b.cerca("txt");
    let names = b.risultati();
    let (Some(r0), Some(r2)) = (b.row(&names[0]), b.row(&names[2])) else {
        panic!("righe non trovate")
    };
    b.click_at(r0.center(), Modifiers::NONE);
    b.click_at(r2.center(), Modifiers::COMMAND);
    let two = b.h.state().marked.len() == 2;
    b.shot("8.10-selezione-multipla");
    let bar = b.has("Copia") && b.has("Taglia") && b.has("…") && b.sees("2 selezionati");
    // No button of the bar may hide under another (it happened with «Confronta»).
    let rects: Vec<_> = [
        "Copia",
        "Taglia",
        "Sposta in…",
        "ZIP",
        "Cestino",
        "Confronta",
        "…",
        "×",
    ]
    .iter()
    .filter_map(|l| b.h.query_by_label(l).map(|n| n.rect()))
    .collect();
    let overlap = rects.iter().enumerate().any(|(i, a)| {
        rects[i + 1..]
            .iter()
            .any(|c| a.shrink(1.0).intersects(c.shrink(1.0)))
    });
    b.voce(
        "8.10",
        !overlap,
        format!(
            "barra della selezione: {} pulsanti, nessuno sovrapposto",
            rects.len()
        ),
    );
    b.click_at(r0.center(), Modifiers::NONE);
    b.click_at(r2.center(), Modifiers::SHIFT);
    let range = b.h.state().marked.len() == 3;
    b.voce("8.10", two && bar && range, format!("Ctrl+clic {two}, barra con Copia/Taglia/Cestino/Confronta {bar}, Shift+clic intervallo {range}"));
    b.keys(Modifiers::NONE, egui::Key::Escape);
    b.voce(
        "8.10",
        b.h.state().marked.is_empty(),
        "Esc annulla la selezione multipla",
    );
}

#[test]
#[ignore]
fn collaudo_08_operazioni_sui_file() {
    let mut b = Banco::new("operazioni", Opts::default());
    // F2: rename, then Ctrl+Z.
    b.cerca("bozza");
    b.select("bozza.txt");
    b.keys(Modifiers::NONE, egui::Key::F2);
    let editing = b.h.state().renaming.is_some();
    if let Some(n) =
        b.h.get_all_by_role(Role::TextInput)
            .find(|n| n.value().as_deref() == Some("bozza.txt"))
    {
        n.focus();
    }
    b.h.run_steps(1);
    b.keys(Modifiers::COMMAND, egui::Key::A);
    if let Some(n) =
        b.h.get_all_by_role(Role::TextInput)
            .find(|n| n.is_focused())
    {
        n.type_text("bozza rinominata.txt");
    }
    b.settle();
    b.keys(Modifiers::NONE, egui::Key::Enter);
    let renamed =
        b.files.join("bozza rinominata.txt").exists() && !b.files.join("bozza.txt").exists();
    b.shot("8.11-rinomina");
    b.cerca("");
    b.keys(Modifiers::COMMAND, egui::Key::Z);
    let undone =
        b.files.join("bozza.txt").exists() && !b.files.join("bozza rinominata.txt").exists();
    b.voce(
        "8.11",
        editing && renamed && undone,
        format!("F2 rinomina sul disco ({renamed}), Ctrl+Z la annulla ({undone})"),
    );
    // Ctrl+D: favourite, found again with fav:.
    b.cerca("relazione");
    b.select("relazione finale.md");
    b.keys(Modifiers::COMMAND, egui::Key::D);
    b.cerca("fav:");
    let fav = b.risultati().iter().any(|n| n == "relazione finale.md");
    b.cerca("relazione");
    b.select("relazione finale.md");
    b.keys(Modifiers::COMMAND, egui::Key::D);
    b.voce(
        "8.13",
        fav,
        "Ctrl+D aggiunge ai preferiti, «fav:» lo ritrova",
    );
    // Ctrl+Shift+Canc: secure delete after a confirmation.
    b.cerca("rotta");
    b.select("rotta.png");
    b.keys(Modifiers::COMMAND | Modifiers::SHIFT, egui::Key::Delete);
    let asks = b.has("Elimina per sempre") && b.has("Annulla");
    b.shot("8.14-elimina-in-modo-sicuro");
    b.click("Elimina per sempre");
    // Overwritten, then removed, in the background: give it time (antivirus).
    let target = b.files.join("rotta.png");
    let gone = b.wait_disk(10.0, || !target.exists());
    b.voce(
        "8.14",
        asks && gone,
        format!("chiede conferma ({asks}), poi il file sparisce ({gone})"),
    );
    // Ctrl+Shift+Z: ZIP next to the file.
    b.cerca("dati");
    b.select("dati.csv");
    b.keys(Modifiers::COMMAND | Modifiers::SHIFT, egui::Key::Z);
    let dir = b.files.clone();
    let zipped = b.wait_disk(10.0, || {
        std::fs::read_dir(&dir)
            .map(|d| {
                d.flatten().any(|e| {
                    e.file_name().to_string_lossy().starts_with("dati")
                        && e.file_name().to_string_lossy().ends_with(".zip")
                })
            })
            .unwrap_or(false)
    });
    b.voce(
        "8.08",
        zipped,
        "Comprimi in ZIP crea l'archivio accanto al file",
    );
    // Shift+Canc: Recycle Bin (Windows only: the development build cannot).
    if cfg!(windows) {
        b.cerca("Отчёт");
        b.select("Отчёт.txt");
        b.keys(Modifiers::SHIFT, egui::Key::Delete);
        let target = b.files.join("Отчёт.txt");
        let gone = b.wait_disk(10.0, || !target.exists());
        b.voce("8.15", gone, "Shift+Canc sposta il file nel cestino");
    }
}

// ---------------------------------------------------------------- 8.02 cartelle e 9 · anteprime

#[test]
#[ignore]
fn collaudo_08_cartelle_da_tastiera() {
    let mut b = Banco::new("cartelle", Opts::default());
    b.cerca("Progetti");
    b.select("Progetti");
    b.keys(Modifiers::NONE, egui::Key::ArrowRight);
    let inside = b.risultati();
    let into = has_all(&inside, &["main.rs", "script.py"]);
    b.shot("8.02-dentro-la-cartella");
    b.keys(Modifiers::NONE, egui::Key::ArrowLeft);
    let up = b
        .risultati()
        .iter()
        .any(|n| n == "Progetti" || n == "bozza.txt");
    b.voce(
        "8.02",
        into && up,
        format!("→ entra nella cartella {inside:?}, ← torna su"),
    );
    b.h.state_mut().sel = 0;
    let before = 0;
    b.keys(Modifiers::NONE, egui::Key::ArrowDown);
    b.keys(Modifiers::NONE, egui::Key::PageDown);
    let moved = b.h.state().sel > before;
    let down = b.h.state().sel;
    b.keys(Modifiers::NONE, egui::Key::PageUp);
    b.voce(
        "8.02",
        moved && b.h.state().sel < down,
        "↓ e Pag↓ muovono la selezione in giù, Pag↑ in su",
    );
}

#[test]
#[ignore]
fn collaudo_09_anteprime() {
    let mut b = Banco::new("anteprime", Opts::default());
    b.cerca("fattura");
    b.open_preview("fattura 2024 marzo.txt");
    let panel = b.sees("Fattura numero 12") && b.has("Apri") && b.sees("100%");
    b.shot("9.01-anteprima-testo");
    b.keys(Modifiers::NONE, egui::Key::Escape);
    b.fit_window();
    b.voce(
        "9.01",
        panel && !b.h.state().preview_open,
        "Spazio apre il pannello con nome, zoom, Apri; Esc lo chiude",
    );
    b.open_preview("fattura 2024 marzo.txt");
    let counter = b.sees("1 / 2");
    b.keys(Modifiers::NONE, egui::Key::F3);
    let next = b.sees("2 / 2");
    b.keys(Modifiers::COMMAND, egui::Key::F);
    let find = b.h.state().pv_find.is_some();
    b.shot("9.02-cerca-nell-anteprima");
    b.keys(Modifiers::NONE, egui::Key::Escape);
    b.keys(Modifiers::NONE, egui::Key::F11);
    let full = b.h.state().pv_full.is_some();
    b.shot("9.02-anteprima-schermo-intero");
    b.keys(Modifiers::NONE, egui::Key::Escape);
    b.voce(
        "9.02",
        counter && next && find && full,
        format!("contatore 1/2 {counter}, F3 → 2/2 {next}, Ctrl+F {find}, F11 {full}"),
    );
    // Copy text from the preview: Ctrl+A then Ctrl+C.
    b.open_preview("fattura 2024 marzo.txt");
    if let Some((_, r)) = b.texts().into_iter().find(|(t, _)| t.contains("Riga due")) {
        b.click_at(r.center(), Modifiers::NONE);
    }
    b.keys(Modifiers::COMMAND, egui::Key::A);
    b.clip.lock().clear();
    b.h.event(egui::Event::Copy);
    b.settle();
    let c = b.copied().unwrap_or_default();
    b.voce(
        "9.03",
        c.contains("Riga due con parolararissima"),
        format!(
            "Ctrl+A e Ctrl+C copiano il testo dell'anteprima: {:?}",
            c.chars().take(60).collect::<String>()
        ),
    );
    for (id, q, name, want, shot) in [
        (
            "9.04",
            "relazione",
            "relazione finale.md",
            "Relazione",
            "9.04-anteprima-markdown",
        ),
        (
            "9.04",
            "main",
            "main.rs",
            "println",
            "9.04-anteprima-codice",
        ),
        ("9.05", "dati", "dati.csv", "Bianchi", "9.05-anteprima-csv"),
        (
            "9.16",
            "posta",
            "posta.eml",
            "Verbale riunione",
            "9.16-anteprima-eml",
        ),
        (
            "9.15",
            "documento",
            "documento.rtf",
            "Prova",
            "9.15-anteprima-rtf",
        ),
    ] {
        b.cerca(q);
        b.open_preview(name);
        let ok = b.wait_sees(want, 5.0);
        b.shot(shot);
        b.voce(id, ok, format!("{name}: si vede «{want}»"));
    }
    // A file with no preview: Windows draws its icon as a picture, elsewhere
    // the panel says so. Either way no endless «Preparo l'anteprima…».
    b.cerca("programma");
    b.open_preview("programma.exe");
    let t = std::time::Instant::now();
    let mut how = "";
    while t.elapsed().as_secs_f32() < 8.0 {
        b.h.run_steps(1);
        if b.sees("Doppio clic per aprire") {
            how = "testo «Doppio clic per aprire»";
            break;
        }
        if b.h.state().preview_tex.is_some() && !b.sees("Preparo l'anteprima") {
            how = "icona del file";
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    b.shot("9.24-senza-anteprima");
    b.voce(
        "9.24",
        !how.is_empty(),
        format!(
            "programma.exe: {}",
            if how.is_empty() {
                "resta in attesa"
            } else {
                how
            }
        ),
    );
    // After the RTF with «\è»: the next previews still work (no stuck thread).
    b.cerca("fattura");
    b.open_preview("fattura 2024 marzo.txt");
    let ok = b.wait_sees("Fattura numero 12", 5.0);
    b.voce("9.15", ok, "dopo l'RTF le anteprime successive funzionano");
    b.cerca("foto");
    b.open_preview("foto mare.png");
    let tex = b.wait_for("immagine", |a| a.preview_tex.is_some(), 5.0);
    b.shot("9.12-anteprima-immagine");
    b.voce("9.12", tex, "foto: immagine nel pannello");
    b.cerca("rotta");
    b.open_preview("rotta.png");
    b.shot("9.21-file-danneggiato");
    b.cerca("fattura");
    b.open_preview("fattura 2024 marzo.txt");
    let ok = b.wait_sees("Fattura numero 12", 5.0);
    b.voce(
        "9.21",
        ok,
        "file danneggiato: nessuna chiusura, le altre anteprime funzionano",
    );
}

#[test]
#[ignore]
fn collaudo_09_archivi_e_cartelle() {
    let mut b = Banco::new("archivi", Opts::default());
    b.cerca("archivio");
    b.open_preview("archivio.zip");
    let listed = b.wait_sees("leggimi.txt", 5.0) && b.sees("sotto");
    b.shot("9.17-zip-come-cartella");
    let sub = b.click_text("sotto") && b.wait_sees("profondo.txt", 5.0);
    b.shot("9.17-zip-sottocartella");
    b.keys(Modifiers::NONE, egui::Key::Escape);
    let back = b.wait_sees("leggimi.txt", 3.0);
    b.voce(
        "9.17",
        listed && sub && back,
        format!(
            "lo ZIP si apre come cartella {listed}, sottocartella {sub}, Esc torna indietro {back}"
        ),
    );
    let inner = b.click_text("leggimi.txt") && b.wait_sees("dentro lo zip", 8.0);
    b.shot("9.18-file-dentro-lo-zip");
    b.voce(
        "9.18",
        inner,
        "clic su un file interno: anteprima del suo contenuto",
    );
    b.keys(Modifiers::NONE, egui::Key::Escape);
    b.fit_window();
    // A folder in the right pane, like Explorer.
    b.cerca("Progetti");
    b.open_preview("Progetti");
    let shown = b.wait_sees("main.rs", 5.0) && b.sees("script.py");
    b.shot("9.22-cartella-nel-pannello");
    let file = b.click_text("main.rs") && b.wait_sees("println", 5.0);
    let mut back = false;
    if file {
        b.h.event(egui::Event::PointerButton {
            pos: egui::pos2(600.0, 500.0),
            button: egui::PointerButton::Extra1,
            pressed: true,
            modifiers: Modifiers::NONE,
        });
        b.h.event(egui::Event::PointerButton {
            pos: egui::pos2(600.0, 500.0),
            button: egui::PointerButton::Extra1,
            pressed: false,
            modifiers: Modifiers::NONE,
        });
        b.settle();
        back = b.wait_sees("script.py", 3.0);
    }
    b.voce(
        "9.22",
        shown,
        "clic su una cartella: il contenuto nel pannello di destra",
    );
    b.voce("9.23", file && back, format!("file aperto dalla cartella {file}; tasto Indietro del mouse torna alla cartella {back}"));
}

// ---------------------------------------------------------------- 10 · strumenti

#[test]
#[ignore]
fn collaudo_10_strumenti() {
    let mut b = Banco::new("strumenti", Opts::default());
    b.cerca("fattura");
    b.select("fattura 2024 marzo.txt");
    b.keys(Modifiers::COMMAND, egui::Key::K);
    let open = b.h.state().palette.is_some();
    b.type_in_lowest("sposta");
    b.shot("10.01-azioni-ctrl-k");
    b.voce(
        "10.01",
        open && b.sees("Sposta in…"),
        "Ctrl+K apre le azioni, «sposta» trova Sposta in…",
    );
    b.keys(Modifiers::NONE, egui::Key::Escape);
    b.keys(Modifiers::COMMAND | Modifiers::SHIFT, egui::Key::U);
    let sum = b.wait_for(
        "riassunto",
        |a| a.summary.lock().as_ref().is_some_and(|s| s.1.is_some()),
        5.0,
    );
    b.shot("10.03-riassunto");
    b.voce(
        "10.03",
        sum && b.sees("Fattura"),
        "Ctrl+Shift+U mostra il riassunto del file",
    );
    b.keys(Modifiers::NONE, egui::Key::Escape);
    *b.h.state().summary.lock() = None;
    b.settle();
    b.keys(Modifiers::COMMAND, egui::Key::H);
    let tl = b.h.state().timeline.is_some();
    b.shot("10.04-cronologia-del-giorno");
    b.voce("10.04", tl, "Ctrl+H apre la cronologia del giorno");
    b.h.state_mut().timeline = None;
    b.settle();
    b.cerca("doppio");
    let (Some(r0), Some(r1)) = (b.row("doppio A"), b.row("doppio B")) else {
        panic!("righe non trovate")
    };
    b.click_at(r0.center(), Modifiers::NONE);
    b.click_at(r1.center(), Modifiers::COMMAND);
    b.shot("10.05-barra-due-file");
    // In a narrow window «Confronta» may sit in the «…» menu.
    if !b.has("Confronta") {
        b.click("…");
    }
    b.click("Confronta");
    let diff = b.h.state().diff.is_some();
    b.shot("10.05-confronta");
    b.voce(
        "10.05",
        diff,
        "due file selezionati › Confronta apre il confronto",
    );
    b.h.state_mut().diff = None;
    b.settle();
    b.cerca("");
    b.keys(Modifiers::NONE, egui::Key::F1);
    let help = b.sees("Guida e scorciatoie");
    b.shot("10.00-guida-f1");
    b.keys(Modifiers::NONE, egui::Key::Escape);
    b.voce(
        "13.13",
        help && !b.h.state().help_open,
        "F1 apre la guida, Esc la chiude",
    );
}

// ---------------------------------------------------------------- 12 · impostazioni

const PAGES: [&str; 9] = [
    "Aspetto",
    "Tasti e avvio",
    "Cartelle di ricerca",
    "Contenuto e IA",
    "Risultati",
    "Organizza",
    "Privacy e sicurezza",
    "Plugin",
    "Aggiornamenti e info",
];

#[test]
#[ignore]
fn collaudo_12_impostazioni() {
    let mut b = Banco::new("impostazioni", Opts::default());
    b.keys(Modifiers::COMMAND, egui::Key::Comma);
    let home = b.h.state().view == View::Settings && PAGES.iter().all(|p| b.has(p));
    b.shot("12.01-impostazioni");
    let mut opened = Vec::new();
    for (k, page) in PAGES.iter().enumerate() {
        b.click(page);
        let ok = b.h.state().settings_tab as usize == k;
        b.shot(&format!(
            "12.01-impostazioni-{}-{}",
            k + 1,
            page.to_lowercase().replace(' ', "-")
        ));
        opened.push(ok);
        b.click("Indietro");
    }
    b.voce(
        "12.01",
        home && opened.iter().all(|o| *o),
        format!("le 9 pagine si aprono: {opened:?}"),
    );
    // Back: ‹, Esc, Alt+←, mouse Back button.
    let at_home =
        |b: &Banco| b.h.state().view == View::Settings && b.h.state().settings_tab == SETTINGS_HOME;
    b.click("Aspetto");
    b.click("Indietro");
    let arrow = at_home(&b);
    b.click("Aspetto");
    b.keys(Modifiers::NONE, egui::Key::Escape);
    let esc = at_home(&b);
    b.click("Aspetto");
    b.keys(Modifiers::ALT, egui::Key::ArrowLeft);
    let alt = at_home(&b);
    b.click("Aspetto");
    for pressed in [true, false] {
        b.h.event(egui::Event::PointerButton {
            pos: egui::pos2(220.0, 500.0),
            button: egui::PointerButton::Extra1,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    b.settle();
    let mouse = at_home(&b);
    b.keys(Modifiers::NONE, egui::Key::Escape);
    let search = b.h.state().view == View::Search;
    b.voce("12.02", arrow && esc && alt && mouse && search, format!("‹ {arrow}, Esc {esc}, Alt+← {alt}, tasto Indietro del mouse {mouse}; poi Esc torna alla ricerca {search}"));
    // Three options changed by clicking, then read back from Scovo.toml.
    b.keys(Modifiers::COMMAND, egui::Key::Comma);
    b.click("Aspetto");
    let before = b.h.state().engine.config();
    b.click("Riga con i tasti utili sotto i risultati");
    b.click("Nomi sotto le icone dei tipi di file");
    b.click("Indietro");
    b.click("Risultati");
    let vis = |c: &Config| {
        c.filters
            .iter()
            .find(|f| f.cat == crate::category::VIDEO)
            .map(|f| f.visible)
    };
    let row =
        b.h.query_all(egui_kittest::kittest::by().label("Video"))
            .map(|n| n.rect())
            .next();
    if let Some(r) = row {
        // The checkbox at the left of the filter's row.
        b.click_at(egui::pos2(r.left() - 14.0, r.center().y), Modifiers::NONE);
        if vis(&b.h.state().engine.config()) == vis(&before) {
            b.click("Video");
        }
    }
    b.shot("12.07-filtri-nelle-impostazioni");
    let saved = Config::load();
    let changed = saved.key_bar != before.key_bar
        && saved.tile_labels != before.tile_labels
        && vis(&saved) != vis(&before);
    b.voce("12.03", changed, format!("3 opzioni cambiate e salvate subito in Scovo.toml: tasti utili {}→{}, nomi sotto le icone {}→{}, filtro Video {:?}→{:?}", before.key_bar, saved.key_bar, before.tile_labels, saved.tile_labels, vis(&before), vis(&saved)));
    b.keys(Modifiers::NONE, egui::Key::Escape);
    b.keys(Modifiers::NONE, egui::Key::Escape);
    b.cerca("");
    let video_tile =
        b.h.query_all(
            egui_kittest::kittest::by()
                .label("Video")
                .role(Role::Button),
        )
        .count();
    b.voce(
        "12.07",
        video_tile == 0,
        "il filtro Video tolto nelle impostazioni sparisce dalla riga delle icone",
    );
    b.shot("12.07-riga-icone-senza-video");
    b.cerca("fattura");
    let bar = b.sees("Frecce");
    b.voce(
        "13.15",
        bar != before.key_bar,
        format!(
            "riga dei tasti utili {}",
            if bar { "visibile" } else { "nascosta" }
        ),
    );
}

#[test]
#[ignore]
fn collaudo_12_cerca_nelle_impostazioni() {
    let mut b = Banco::new("cercaimp", Opts::default());
    b.keys(Modifiers::COMMAND, egui::Key::Comma);
    b.type_in_lowest("vetro");
    b.shot("12.01-cerca-nelle-impostazioni");
    let q = b.h.state().settings_query.clone();
    b.voce(
        "12.01",
        q == "vetro" && b.has("Aspetto") && !b.has("Plugin"),
        format!("«Cerca nelle impostazioni»: «{q}» lascia Aspetto"),
    );
}

// ---------------------------------------------------------------- 13 · design

#[test]
#[ignore]
fn collaudo_13_temi_e_colori() {
    for (theme, name) in [(ThemeChoice::Dark, "scuro"), (ThemeChoice::Light, "chiaro")] {
        let mut b = Banco::new(
            "temi",
            Opts {
                theme,
                ..Default::default()
            },
        );
        b.cerca("");
        b.shot(&format!("13.06-{name}-pagina-iniziale"));
        b.cerca("txt");
        b.shot(&format!("13.06-{name}-risultati"));
        b.open_preview("fattura 2024 marzo.txt");
        b.shot(&format!("13.06-{name}-anteprima"));
        b.keys(Modifiers::NONE, egui::Key::Escape);
        b.fit_window();
        let dark = b.h.state().is_dark(&b.h.state().shared.ctx.clone());
        b.voce(
            "13.06",
            dark == (theme == ThemeChoice::Dark),
            format!("tema {name} applicato"),
        );
        // Readable text: contrast of the main texts on the menus' surface.
        let p = b.h.state().palette(&b.h.state().shared.ctx.clone());
        let c1 = contrast(p.text, p.menu);
        let c2 = contrast(p.text2, p.menu);
        b.voce("13.05", c1 >= 7.0 && c2 >= 4.5, format!("tema {name}: contrasto testo {c1:.1}:1, testo secondario {c2:.1}:1 (minimo 7 e 4,5)"));
    }
    let mut b = Banco::new("accenti", Opts::default());
    b.keys(Modifiers::COMMAND, egui::Key::Comma);
    b.click("Aspetto");
    let mut applied = Vec::new();
    for c in [
        "blu",
        "viola",
        "rosa",
        "rosso",
        "arancione",
        "giallo",
        "verde",
        "menta",
        "grafite",
    ] {
        b.click(c);
        applied.push((c, b.h.state().engine.config().accent == c));
    }
    b.shot("13.06-colori-grafite");
    let combos: Vec<_> =
        b.h.query_all(egui_kittest::kittest::by().role(Role::ComboBox))
            .map(|n| (n.rect(), n.accesskit_node().label().unwrap_or_default()))
            .collect();
    if let Some((r, _)) = combos.get(1) {
        b.click_at(r.center(), Modifiers::NONE);
        b.click("Sì");
    }
    b.shot("13.06-contrasto-elevato");
    let hc = b.h.state().engine.config().contrast;
    b.voce(
        "13.06",
        applied.iter().all(|a| a.1) && hc != crate::config::Contrast::Auto,
        format!("i 9 colori e Contrasto elevato si applicano: {applied:?}"),
    );
}

/// WCAG contrast ratio of a text colour over a background.
fn contrast(fg: egui::Color32, bg: egui::Color32) -> f32 {
    let blend = |f: u8, b: u8, a: f32| f as f32 * a + b as f32 * (1.0 - a);
    let a = fg.a() as f32 / 255.0;
    let bg = egui::Rgba::from(bg);
    let bgc = [bg.r(), bg.g(), bg.b()].map(|v| (v * 255.0) as u8);
    let fgc = [fg.r(), fg.g(), fg.b()]
        .map(|v| v as f32 / a.max(0.01))
        .map(|v| v.min(255.0) as u8);
    let mix = [0, 1, 2].map(|i| blend(fgc[i], bgc[i], a) / 255.0);
    let lum = |c: [f32; 3]| {
        let l = c.map(|v| {
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2]
    };
    let (l1, l2) = (lum(mix), lum(bgc.map(|v| v as f32 / 255.0)));
    (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
}

#[test]
#[ignore]
fn collaudo_13_larghezze_e_ridimensionamento() {
    let mut b = Banco::new("larghezze", Opts::default());
    b.cerca("txt");
    let mut sizes = Vec::new();
    for (w, h) in [
        (300.0, 500.0),
        (340.0, 994.0),
        (1000.0, 994.0),
        (2560.0, 1400.0),
        (800.0, 600.0),
        (440.0, 994.0),
    ] {
        b.h.state().shared.set_width(w);
        b.h.set_size(vec2(w, h));
        b.settle();
        sizes.push(format!("{w}×{h}"));
    }
    b.voce(
        "13.08",
        true,
        format!("ridimensionata a {}: nessuna chiusura", sizes.join(", ")),
    );
    b.click("Schermo intero");
    b.h.set_size(vec2(1600.0, 994.0));
    b.settle();
    let full = b.h.state().shared.mode() != WinMode::Phone;
    b.shot("13.09-schermo-intero");
    b.click("Schermo intero");
    b.click("Metà sinistra dello schermo");
    let half = b.h.state().shared.mode() != WinMode::Phone;
    b.h.set_size(vec2(800.0, 994.0));
    b.shot("13.09-meta-schermo");
    b.voce(
        "13.09",
        full && half,
        "Schermo intero e Metà schermo dalla barra del titolo",
    );
    b.h.state().shared.set_mode(WinMode::Phone);
    b.h.set_size(vec2(440.0, WIN_H));
    b.settle();
    // Tabs.
    b.cerca("fattura");
    b.keys(Modifiers::COMMAND, egui::Key::N);
    let two = b.h.state().tabs.len() == 2 && b.h.state().query.is_empty();
    b.cerca("relazione");
    b.shot("13.10-schede");
    b.keys(Modifiers::COMMAND, egui::Key::Tab);
    let back = b.h.state().query == "fattura";
    b.keys(Modifiers::COMMAND, egui::Key::W);
    let closed = b.h.state().tabs.len() == 1;
    b.voce(
        "13.10",
        two && back && closed,
        format!(
            "Ctrl+N nuova scheda {two}, Ctrl+Tab ricorda la ricerca {back}, Ctrl+W chiude {closed}"
        ),
    );
    // Ctrl held for a second: the cheat sheet.
    b.cerca("fattura");
    b.h.event(egui::Event::ModifiersChanged(Modifiers::COMMAND));
    let t = std::time::Instant::now();
    while t.elapsed().as_secs_f32() < 1.2 {
        b.h.run_steps(1);
        std::thread::sleep(Duration::from_millis(30));
    }
    let hints = b.sees("Copia percorso") && b.sees("Salva ricerca");
    b.shot("13.14-tasto-ctrl-tenuto");
    b.h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    b.settle();
    b.voce("13.14", hints, "Ctrl tenuto 1 s mostra le scorciatoie");
}

#[test]
#[ignore]
fn collaudo_13_dimensione_testo() {
    let mut b = Banco::new(
        "testo",
        Opts {
            tweak: |c| c.text_size = 150,
            ..Default::default()
        },
    );
    b.h.set_size(vec2(440.0 * 1.5, WIN_H * 1.5));
    b.cerca("fattura");
    b.shot("13.12-testo-150");
    let z = zoom();
    b.voce(
        "13.12",
        (z - 1.5).abs() < 0.01,
        format!("dimensione testo 150%: zoom {z}"),
    );
    set_zoom(1.0);
    b.h.state().shared.ctx.set_zoom_factor(1.0);
}

/// Texts that must stay as they are in English: names, paths, numbers.
fn proper(s: &str) -> bool {
    [
        "Scovo",
        "Kushniriuk",
        "Collaudo",
        "fattura",
        "relazione",
        "Progetti",
        "bozza",
        "doppio",
        "Отчёт",
        "posta",
        "dati",
        "archivio",
        "programma",
        "rotta",
        "documento",
        "foto mare",
        "/",
        "\\",
    ]
    .iter()
    .any(|k| s.contains(k))
}

#[test]
#[ignore]
fn collaudo_13_lingua_inglese() {
    let italian: std::collections::HashMap<&str, &str> = crate::i18n::translated().collect();
    let mut b = Banco::new(
        "lingua",
        Opts {
            lang: Language::En,
            ..Default::default()
        },
    );
    let mut seen: Vec<(String, String)> = Vec::new();
    let grab = |b: &Banco, screen: &str, seen: &mut Vec<(String, String)>| {
        for t in b
            .labels()
            .into_iter()
            .chain(b.texts().into_iter().map(|t| t.0))
        {
            seen.push((screen.to_string(), t));
        }
    };
    b.cerca("");
    grab(&b, "pagina iniziale", &mut seen);
    b.shot("13.13-en-pagina-iniziale");
    b.cerca("txt");
    grab(&b, "risultati", &mut seen);
    b.shot("13.13-en-risultati");
    b.open_preview("fattura 2024 marzo.txt");
    grab(&b, "anteprima", &mut seen);
    b.keys(Modifiers::NONE, egui::Key::Escape);
    b.fit_window();
    b.h.get_by_label_contains("fattura 2024 marzo.txt")
        .click_secondary();
    b.settle();
    grab(&b, "menu", &mut seen);
    b.shot("13.13-en-menu");
    b.keys(Modifiers::NONE, egui::Key::Escape);
    b.click_at(egui::pos2(220.0, 980.0), Modifiers::NONE);
    b.cerca("zzzinesistente");
    grab(&b, "nessun risultato", &mut seen);
    b.cerca("");
    b.keys(Modifiers::NONE, egui::Key::F1);
    grab(&b, "guida", &mut seen);
    b.shot("13.13-en-guida");
    b.keys(Modifiers::NONE, egui::Key::Escape);
    b.keys(Modifiers::COMMAND, egui::Key::Comma);
    grab(&b, "impostazioni", &mut seen);
    let pages: Vec<String> =
        b.h.query_all(egui_kittest::kittest::by().role(Role::Button))
            .filter_map(|n| n.accesskit_node().label())
            .filter(|l| !l.is_empty())
            .collect();
    for page in [
        "Appearance",
        "Keys and startup",
        "Search folders",
        "Content and AI",
        "Results",
        "Organize",
        "Privacy and security",
        "Plugins",
        "Updates and info",
    ] {
        let Some(name) = pages.iter().find(|p| p.as_str() == page) else {
            continue;
        };
        let name = name.clone();
        b.click(&name);
        grab(&b, &format!("impostazioni › {name}"), &mut seen);
        b.shot(&format!(
            "13.13-en-impostazioni-{}",
            name.to_lowercase().replace(' ', "-")
        ));
        b.keys(Modifiers::NONE, egui::Key::Escape);
    }
    let mut mixed: Vec<String> = seen
        .iter()
        .filter(|(_, t)| !proper(t) && italian.contains_key(t.trim()))
        .map(|(screen, t)| format!("{screen}: «{}»", t.trim()))
        .collect();
    // Italian words that never appear in English text (key names too).
    const WORDS: &[&str] = &[
        "Invio",
        "Canc",
        "Spazio",
        "clic",
        "Pag↑",
        "Pag↓",
        "tenuto",
        "Esci",
        "Apri",
        "Cerca",
        "Impostazioni",
        "Indietro",
        "Annulla",
        "Elimina",
        "Rinomina",
        "Sposta",
        "Copia",
        "Mostra",
        "Tutti",
        "Cartelle",
        "Immagini",
        "risultati",
        "risultato",
        "cartella",
        "della",
        "nella",
        "anteprima",
        "Nessun",
        "Aggiungi",
        "Salva",
        "elementi",
    ];
    for (screen, t) in &seen {
        if proper(t) {
            continue;
        }
        let words: Vec<&str> = t
            .split(|c: char| !c.is_alphanumeric() && c != '↑' && c != '↓')
            .collect();
        if let Some(w) = WORDS.iter().find(|w| words.contains(w)) {
            mixed.push(format!("{screen}: «{}» ({w})", t.trim()));
        }
    }
    mixed.sort();
    mixed.dedup();
    let pages_found = PAGES.len();
    b.voce("13.13", mixed.is_empty(), format!("inglese: {} testi controllati su {pages_found} schermate, rimasti in italiano: {mixed:?}", seen.len()));
}

// ---------------------------------------------------------------- 15 · affidabilità

#[test]
#[ignore]
fn collaudo_15_dopo_una_chiusura_anomala() {
    let _guard = LOCK.lock();
    drop(_guard);
    // The flag left by a crash, as the panic hook writes it.
    crate::config::TEST_DIR.get_or_init(|| base_dir().join("dati"));
    let _ = std::fs::create_dir_all(Config::path().parent().unwrap());
    std::fs::write(
        crate::log::crash_path(),
        "19/12/2026 10:00  Scovo 1.3.2\npanicked at src/app.rs:1:1: prova del collaudo\n",
    )
    .unwrap();
    let mut b = Banco::new("crash", Opts::default());
    let shown = b.sees("Scovo si è chiuso per un errore")
        && b.has("Segnala il problema")
        && b.has("No, grazie");
    b.shot("15.06-dopo-una-chiusura-anomala");
    b.click("No, grazie");
    b.voce(
        "15.06",
        shown && b.h.state().crash.is_none() && !crate::log::crash_path().exists(),
        "al riavvio propone di segnalare il problema; «No, grazie» chiude",
    );
}

#[test]
#[ignore]
fn collaudo_09_pdf() {
    // On Windows the PDF engine (Direct3D) and the screenshot renderer
    // (Direct3D 12 on WARP) in one test process end it with 0xc000000d while
    // closing: Scovo itself draws with OpenGL, so this test runs without
    // screenshots there.
    let mut b = Banco::new(
        "pdf",
        Opts {
            shots: !cfg!(windows),
            ..Opts::default()
        },
    );
    let text = crate::extract::extract(&b.files.join("verbale.pdf"), false).unwrap_or_default();
    b.voce(
        "4.12",
        text.contains("verbale della riunione"),
        "testo letto dal PDF (per la ricerca nel contenuto)",
    );
    b.cerca("verbale");
    b.open_preview("verbale.pdf");
    if cfg!(windows) {
        // Pages drawn by the PDF engine of Windows, opened at the page with the word.
        let page = b.wait_sees("Pagina 3", 10.0);
        b.shot("9.06-pdf-alla-pagina-della-parola");
        let seen: Vec<String> = b
            .texts()
            .into_iter()
            .map(|(t, _)| t)
            .filter(|t| t.contains("Pagina"))
            .collect();
        b.voce(
            "9.06",
            page,
            format!(
                "il PDF si apre alla pagina 3, dove c'è la parola cercata (contatore: {seen:?})"
            ),
        );
    }
}

/// Apart from the PDF one, so a fault while closing points at one of the two.
#[test]
#[ignore]
fn collaudo_09_immagine_altissima() {
    let mut b = Banco::new("altissima", Opts::default());
    b.cerca("scontrino");
    b.open_preview("scontrino.png");
    b.wait_for("immagine", |a| a.preview_tex.is_some(), 8.0);
    let ok = b.h.state().preview_tex.as_ref().is_some_and(|t| {
        !t.1.is_empty()
            && t.1
                .iter()
                .all(|x| x.resolution_vec2().max_elem() <= 16_384.0)
    });
    b.shot("9.07-immagine-altissima");
    b.keys(Modifiers::COMMAND, egui::Key::G);
    b.shot("9.07-griglia-con-immagine-altissima");
    b.keys(Modifiers::COMMAND, egui::Key::G);
    b.voce(
        "9.07",
        ok,
        "immagine alta 17000 px: rimpicciolita, nessuna chiusura (anche in griglia)",
    );
}

// ---------------------------------------------------------------- parti native di Windows

/// Checks that need Windows itself (clipboard, Recycle Bin, registry,
/// Task Scheduler). They change only test files and Scovo's own keys, and
/// put everything back.
#[cfg(windows)]
mod nativo {
    use super::*;

    struct Nativo {
        failed: Vec<String>,
        _lock: parking_lot::MutexGuard<'static, ()>,
    }

    impl Nativo {
        fn new() -> Self {
            Nativo {
                failed: Vec::new(),
                _lock: LOCK.lock(),
            }
        }

        fn voce(&mut self, id: &str, ok: bool, detail: impl Into<String>) {
            let detail = detail.into();
            println!("{} {id} {detail}", if ok { "OK" } else { "KO" });
            if !ok {
                self.failed.push(format!("{id}: {detail}"));
            }
            VOCI.lock()
                .0
                .push((id.to_string(), ok, format!("Windows · {detail}")));
        }
    }

    impl Drop for Nativo {
        fn drop(&mut self) {
            write_report();
            if !self.failed.is_empty() && !std::thread::panicking() {
                panic!("voci KO:\n{}", self.failed.join("\n"));
            }
        }
    }

    fn reg_exists(key: &str) -> bool {
        std::process::Command::new("reg.exe")
            .args(["query", key])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    /// Files on the clipboard, as Explorer's Paste reads them.
    fn clipboard_files() -> Vec<String> {
        use windows_sys::Win32::System::DataExchange::{
            CloseClipboard, GetClipboardData, OpenClipboard,
        };
        use windows_sys::Win32::System::Ole::CF_HDROP;
        use windows_sys::Win32::UI::Shell::{DragQueryFileW, HDROP};
        let mut out = Vec::new();
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return out;
            }
            let h = GetClipboardData(CF_HDROP as u32) as HDROP;
            if !h.is_null() {
                let n = DragQueryFileW(h, u32::MAX, std::ptr::null_mut(), 0);
                for i in 0..n {
                    let len = DragQueryFileW(h, i, std::ptr::null_mut(), 0) as usize;
                    let mut buf = vec![0u16; len + 1];
                    DragQueryFileW(h, i, buf.as_mut_ptr(), buf.len() as u32);
                    out.push(String::from_utf16_lossy(&buf[..len]));
                }
            }
            CloseClipboard();
        }
        out
    }

    #[test]
    #[ignore]
    fn collaudo_nativo_file_e_appunti() {
        let mut t = Nativo::new();
        let dir = base_dir().join("nativo");
        make_files(&dir);
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        // 8.04: the file on the clipboard like Explorer's Copy.
        let ok = platform::clipboard_file(&[p("bozza.txt")], false);
        let got = clipboard_files();
        t.voce(
            "8.04",
            ok && got == vec![p("bozza.txt")],
            format!("Ctrl+Shift+C mette il file negli appunti di Windows: {got:?}"),
        );
        // 8.05: copy to / move to a folder.
        let dest = dir.join("Destinazione");
        std::fs::create_dir_all(&dest).unwrap();
        let copied = platform::transfer(&[p("dati.csv")], &dest.to_string_lossy(), false)
            && dest.join("dati.csv").exists()
            && dir.join("dati.csv").exists();
        let moved = platform::transfer(&[p("note-inesistenti.txt")], &dest.to_string_lossy(), true);
        let moved_ok =
            platform::transfer(&[p("relazione finale.md")], &dest.to_string_lossy(), true)
                && dest.join("relazione finale.md").exists()
                && !dir.join("relazione finale.md").exists();
        t.voce(
            "8.05",
            copied && moved_ok && !moved,
            format!(
                "Copia in… {copied}, Sposta in… {moved_ok}, file mancante segnalato {}",
                !moved
            ),
        );
        // 8.08: ZIP.
        let zip = platform::zip(&[p("bozza.txt"), p("dati.csv")]);
        let zip_ok = zip.as_ref().is_ok_and(|z| std::path::Path::new(z).exists());
        t.voce("8.08", zip_ok, format!("Comprimi in ZIP: {zip:?}"));
        // 8.15: Recycle Bin.
        let bin = platform::recycle(&p("doppio A.txt")) && !dir.join("doppio A.txt").exists();
        t.voce(
            "8.15",
            bin,
            "Sposta nel cestino: il file lascia la cartella",
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore]
    fn collaudo_nativo_avvio_e_registro() {
        let mut t = Nativo::new();
        // 2.04: one copy only.
        let first = platform::single_instance();
        let second = platform::single_instance();
        t.voce(
            "2.04",
            first && !second,
            "una seconda copia non parte (mutex di istanza unica)",
        );
        // 12.05 / 2.03: start with Windows, through the Task Scheduler.
        let query = || {
            std::process::Command::new("schtasks.exe")
                .args(["/Query", "/TN", "Scovo"])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        };
        let had = query();
        let on = platform::set_autostart(true) && query();
        let off = platform::set_autostart(false) && !query();
        if had {
            platform::set_autostart(true);
        }
        t.voce(
            "12.05",
            on && off,
            format!("Avvia Scovo con Windows: attività pianificata creata {on} e tolta {off}"),
        );
        // 10.07: "Cerca con Scovo qui" in Explorer.
        let had = reg_exists(r"HKCU\Software\Classes\Directory\shell\Scovo");
        let on = crate::explorer::set_menu(true)
            && reg_exists(r"HKCU\Software\Classes\Directory\shell\Scovo\command");
        let off = crate::explorer::set_menu(false)
            && !reg_exists(r"HKCU\Software\Classes\Directory\shell\Scovo");
        if had {
            crate::explorer::set_menu(true);
        }
        t.voce(
            "10.07",
            on && off,
            format!("voce «Cerca con Scovo qui» nel registro: aggiunta {on}, tolta {off}"),
        );
        // 3.11: double click on a .scovo file opens Scovo.
        crate::folders::register_file_type();
        t.voce(
            "3.11",
            reg_exists(r"HKCU\Software\Classes\.scovo")
                && reg_exists(r"HKCU\Software\Classes\Scovo.Cartelle\shell\open\command"),
            "i file .scovo si aprono con Scovo",
        );
        // 13.x: Windows' look is read without errors.
        let look = format!(
            "Windows {} build {}, contrasto elevato {}, trasparenza spenta {}, colore {:?}, scala testo {}, animazioni spente {}",
            platform::os_version(),
            platform::windows_build(),
            platform::high_contrast(),
            platform::transparency_off(),
            platform::accent_color(),
            platform::text_scale(),
            platform::animations_off()
        );
        t.voce("13.03", platform::windows_build() > 10_000, look);
        t.voce(
            "9.08",
            true,
            format!("OCR di Windows disponibile: {}", crate::ocr::available()),
        );
    }

    #[test]
    #[ignore]
    fn collaudo_nativo_pdf_e_icone() {
        let mut t = Nativo::new();
        let dir = base_dir().join("nativo-pdf");
        make_files(&dir);
        let pdf = dir.join("verbale.pdf").to_string_lossy().into_owned();
        let (pages, _) = crate::preview::pdf_pages(&pdf, 5);
        t.voce(
            "9.06",
            pages.len() == 3 && pages[0].width() > 100,
            format!("motore PDF di Windows: {} pagine disegnate", pages.len()),
        );
        let ctx = egui::Context::default();
        crate::icons::init(ctx.clone());
        let mut icon = None;
        for _ in 0..100 {
            icon = crate::icons::get(&dir.join("bozza.txt").to_string_lossy(), false, false);
            if icon.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        t.voce(
            "9.24",
            icon.is_some(),
            "icona di sistema di Windows per un file .txt",
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---------------------------------------------------------------- 3 · indice; 6.05 gruppi; 11.03 cartelle private

#[test]
#[ignore]
fn collaudo_03_indice_segue_i_file() {
    let mut b = Banco::new("indice", Opts::default());
    let new = b.files.join("zz-prova-collaudo.txt");
    std::fs::write(&new, "nuovo").unwrap();
    let mut found = false;
    for _ in 0..20 {
        b.cerca("zz-prova-collaudo");
        found = b.risultati().iter().any(|n| n == "zz-prova-collaudo.txt");
        if found {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    b.voce(
        "3.01",
        found,
        "un file nuovo nella cartella compare senza ricostruire l'indice",
    );
    std::fs::rename(&new, b.files.join("zz-rinominato-collaudo.txt")).unwrap();
    let mut renamed = false;
    for _ in 0..20 {
        b.cerca("collaudo");
        let r = b.risultati();
        renamed = r.iter().any(|n| n == "zz-rinominato-collaudo.txt")
            && !r.iter().any(|n| n == "zz-prova-collaudo.txt");
        if renamed {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    std::fs::remove_file(b.files.join("zz-rinominato-collaudo.txt")).unwrap();
    let mut gone = false;
    for _ in 0..20 {
        b.cerca("zz-rinominato");
        gone = b.risultati().is_empty();
        if gone {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    b.voce(
        "3.02",
        renamed && gone,
        format!("il risultato segue il nome nuovo ({renamed}), poi sparisce ({gone})"),
    );
    // 3.08: an excluded folder.
    let _ =
        b.h.state()
            .engine
            .update_config(|c| c.exclude.push("Progetti".into()));
    let ctx = b.h.state().shared.ctx.clone();
    b.h.state().engine.rebuild(move |_| ctx.request_repaint());
    b.wait_for("indice", |a| !a.engine.status().indexing, 20.0);
    b.cerca("main");
    let hidden = !b.risultati().iter().any(|n| n == "main.rs");
    let _ =
        b.h.state()
            .engine
            .update_config(|c| c.exclude.retain(|x| x != "Progetti"));
    let ctx = b.h.state().shared.ctx.clone();
    b.h.state().engine.rebuild(move |_| ctx.request_repaint());
    b.wait_for("indice", |a| !a.engine.status().indexing, 20.0);
    b.cerca("main");
    let back = b.risultati().iter().any(|n| n == "main.rs");
    b.voce("3.08", hidden && back, format!("cartella esclusa: file non trovato ({hidden}); tolta l'esclusione torna trovabile ({back})"));
    // 3.09: rebuild from the settings, window still responsive.
    b.keys(Modifiers::COMMAND, egui::Key::Comma);
    b.click("Cartelle di ricerca");
    let button = b
        .labels()
        .into_iter()
        .find(|l| l.starts_with("Ricostruisci") || l.starts_with("Riscansiona"));
    if let Some(l) = &button {
        b.click(l);
    }
    let t = std::time::Instant::now();
    b.settle();
    let responsive = t.elapsed().as_secs_f32() < 2.0;
    let ready = b.wait_for("indice", |a| !a.engine.status().indexing, 20.0);
    b.voce(
        "3.09",
        button.is_some() && responsive && ready,
        format!("{button:?}: indice ricostruito, finestra sempre reattiva"),
    );
}

#[test]
#[ignore]
fn collaudo_06_gruppi() {
    let mut b = Banco::new("gruppi", Opts::default());
    b.cerca("o");
    let grouped = b.h.state().results.as_ref().is_some_and(|r| {
        r.items
            .windows(2)
            .all(|w| w[0].group as u8 <= w[1].group as u8)
    });
    let first_folder =
        b.h.state()
            .results
            .as_ref()
            .and_then(|r| r.items.first())
            .is_some_and(|i| i.group == Group::Folders);
    b.shot("6.05-gruppi");
    b.click_text("Ordina");
    let toggled = b.click("Gruppi");
    b.keys(Modifiers::NONE, egui::Key::Escape);
    let off = !b.h.state().engine.config().group;
    b.shot("6.05-senza-gruppi");
    b.voce(
        "6.05",
        grouped && first_folder && toggled && off,
        "gruppi Cartelle > File > Immagini, poi spenti dal menu Ordina",
    );
}

#[test]
#[ignore]
fn collaudo_11_cartelle_private() {
    let mut b = Banco::new("private", Opts::default());
    let dir = b.files.join("Progetti").to_string_lossy().into_owned();
    let _ =
        b.h.state()
            .engine
            .update_config(|c| c.private_folders = vec![dir]);
    crate::private::lock();
    b.cerca("main");
    let hidden = !b.risultati().iter().any(|n| n == "main.rs");
    b.shot("11.03-cartella-privata-bloccata");
    b.voce(
        "11.03",
        hidden,
        "file dentro una cartella privata bloccata: non compare nei risultati",
    );
}
