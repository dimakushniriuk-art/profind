//! `scovo.exe --bench [--everything CARTELLA]`: how fast Scovo reads the C:
//! drive and answers searches, and, when the folder of voidtools Everything
//! (Everything.exe + es.exe) is given, the same numbers for Everything.
//! Prints a Markdown table; CI puts it in the run summary and the README
//! quotes it. Everything is asked through es.exe, so its times include
//! starting es.exe: the "es.exe a vuoto" line shows that cost on its own.

use crate::config::Config;
use crate::index::Index;
use crate::query::Query;
use crate::search::{run, Order};
use std::time::{Duration, Instant};

const QUERIES: &[&str] = &["notepad", "*.dll", "ext:exe", "system32 drivers", "fattura", "zzqqxx"];
const RUNS: usize = 15;

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

fn ms(d: Duration) -> String {
    format!("{:.1} ms", d.as_secs_f64() * 1000.0)
}

/// The C: drive (Windows, through the MFT) or $SCOVO_ROOT / the home folder.
fn read_index() -> (Index, Duration, &'static str) {
    let t = Instant::now();
    let mut ix = Index::new();
    #[cfg(windows)]
    {
        if let Ok(mut v) = crate::mft::Volume::open('C') {
            let slot = ix.add_root("C:\\".into());
            let recs = v.enumerate();
            ix.add_records(slot, crate::mft::root_id('C'), recs);
            return (ix, t.elapsed(), "MFT di C:");
        }
    }
    let root = std::env::var("SCOVO_ROOT").or_else(|_| std::env::var("HOME")).unwrap_or_else(|_| "C:\\".into());
    let slot = ix.add_root(root.clone());
    ix.add_records(slot, 0, crate::walk::scan_with(&root, &|_| false));
    (ix, t.elapsed(), "lettura cartelle")
}

/// Runs es.exe and returns (time, what it printed).
fn es(dir: &std::path::Path, args: &[&str]) -> Option<(Duration, String)> {
    let mut c = std::process::Command::new(dir.join("es.exe"));
    c.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let t = Instant::now();
    let out = c.output().ok()?;
    let took = t.elapsed();
    out.status.success().then(|| (took, String::from_utf8_lossy(&out.stdout).trim().to_string()))
}

pub fn bench(everything: Option<std::path::PathBuf>) -> i32 {
    let mut out = String::new();
    let (ix, took, how) = read_index();
    out += &format!("### Scovo {} contro Everything\n\n", env!("CARGO_PKG_VERSION"));
    out += "| | Scovo | Everything |\n|---|---|---|\n";
    let mut rows: Vec<(String, String, String)> = vec![(format!("Indice completo ({how}, {} elementi)", ix.len()), ms(took), "-".into())];
    let snap = std::env::temp_dir().join("scovo-bench-snapshot.bin");
    if ix.save(&snap, 7).is_ok() {
        let t = Instant::now();
        let back = Index::load(&snap, 7);
        rows.push(("Avvio con l'indice salvato".into(), if back.is_some() { ms(t.elapsed()) } else { "errore".into() }, "-".into()));
        let _ = std::fs::remove_file(&snap);
    }

    // Everything: start it, wait until its database answers.
    let mut ev: Option<std::path::PathBuf> = None;
    if let Some(dir) = everything.filter(|d| d.join("Everything.exe").exists() && d.join("es.exe").exists()) {
        let t = Instant::now();
        let started = std::process::Command::new(dir.join("Everything.exe")).args(["-startup"]).spawn().is_ok();
        let mut ready = None;
        while started && t.elapsed() < Duration::from_secs(300) {
            if let Some((_, n)) = es(&dir, &["-timeout", "1000", "-get-result-count", "*.exe"]) {
                if n.parse::<u64>().is_ok_and(|n| n > 100) {
                    ready = Some(t.elapsed());
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        rows[0].2 = ready.map(ms).unwrap_or_else(|| "non partito".into());
        if ready.is_some() {
            std::thread::sleep(Duration::from_secs(3));
            ev = Some(dir);
        }
    }
    if let Some(dir) = &ev {
        let idle: Vec<Duration> = (0..RUNS).filter_map(|_| es(dir, &["-get-everything-version"]).map(|r| r.0)).collect();
        if !idle.is_empty() {
            rows.push(("es.exe a vuoto (solo avvio, da togliere)".into(), "-".into(), ms(median(idle))));
        }
    }
    let cfg = Config::default();
    for q in QUERIES {
        let parsed = Query::parse(q, &[]);
        let mut times = Vec::new();
        let mut total = 0;
        for _ in 0..RUNS {
            let t = Instant::now();
            total = run(&ix, &parsed, Order { cfg: &cfg }, 100).total;
            times.push(t.elapsed());
        }
        let mine = format!("{} ({total})", ms(median(times)));
        let theirs = match &ev {
            Some(dir) => {
                let count = es(dir, &["-get-result-count", q]).map(|r| r.1).unwrap_or_default();
                let t: Vec<Duration> = (0..RUNS).filter_map(|_| es(dir, &["-n", "100", q]).map(|r| r.0)).collect();
                if t.is_empty() { "errore".into() } else { format!("{} ({count})", ms(median(t))) }
            }
            None => "-".into(),
        };
        rows.push((format!("Ricerca `{q}`"), mine, theirs));
    }
    for (a, b, c) in rows {
        out += &format!("| {a} | {b} | {c} |\n");
    }
    out += &format!("\nMediana di {RUNS} ricerche, primi 100 risultati; tra parentesi quanti ne trova in tutto.\n");
    println!("{out}");
    if let Some(dir) = &ev {
        let _ = es(dir, &["-exit"]);
    }
    0
}
