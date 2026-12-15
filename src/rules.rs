//! Automatic rules: "PDFs in Downloads with 'fattura' in the name go to
//! Documenti\Fatture\{anno}". Each rule looks only at the files directly in
//! its folder. Rules run on request, or every minute when set to automatic;
//! every run can be undone with Ctrl+Z.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Rule {
    pub name: String,
    /// Folder to look in (only the files directly inside it).
    pub folder: String,
    /// Words that must all be in the file name (any case), space separated.
    pub words: String,
    /// Extensions, comma or space separated ("pdf, docx"); empty = any.
    pub exts: String,
    /// Only files not modified for at least this many days (0 = any).
    pub older_days: u32,
    /// Destination; may use {anno}, {mese} and {ext}.
    pub dest: String,
    /// Copy instead of move.
    pub copy: bool,
    /// Run by itself every minute.
    pub auto: bool,
    pub enabled: bool,
}

impl Rule {
    pub fn new() -> Self {
        Self { enabled: true, ..Default::default() }
    }

    fn ext_list(&self) -> Vec<String> {
        self.exts.split([',', ' ', ';']).map(|e| e.trim().trim_start_matches('.').to_lowercase()).filter(|e| !e.is_empty()).collect()
    }

    pub fn matches(&self, name: &str, modified_secs_ago: u64) -> bool {
        let low = name.to_lowercase();
        if low.ends_with(".crdownload") || low.ends_with(".part") || low.ends_with(".tmp") || low.starts_with('~') || low.starts_with(".scovo-") {
            return false; // still downloading, or temporary
        }
        if !self.words.split_whitespace().all(|w| low.contains(&w.to_lowercase())) {
            return false;
        }
        let exts = self.ext_list();
        let ext = Path::new(&low).extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        if !exts.is_empty() && !exts.contains(&ext) {
            return false;
        }
        self.older_days == 0 || modified_secs_ago >= self.older_days as u64 * 86_400
    }

    /// Destination folder for a file modified at `mtime` (Unix seconds).
    pub fn dest_for(&self, name: &str, mtime: i64) -> PathBuf {
        use chrono::{Datelike, TimeZone};
        let t = chrono::Local.timestamp_opt(mtime, 0).single().unwrap_or_else(chrono::Local::now);
        let ext = Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        PathBuf::from(
            self.dest
                .replace("{anno}", &t.year().to_string())
                .replace("{year}", &t.year().to_string())
                .replace("{mese}", &format!("{:02}", t.month()))
                .replace("{month}", &format!("{:02}", t.month()))
                .replace("{ext}", &ext),
        )
    }

    pub fn is_complete(&self) -> bool {
        !self.folder.trim().is_empty() && !self.dest.trim().is_empty() && (!self.words.trim().is_empty() || !self.exts.trim().is_empty() || self.older_days > 0)
    }
}

/// (file, destination path) pairs the rule would act on now.
pub fn preview(rule: &Rule) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if !rule.is_complete() {
        return out;
    }
    let now = std::time::SystemTime::now();
    let Ok(rd) = std::fs::read_dir(&rule.folder) else { return out };
    for e in rd.flatten() {
        let Ok(md) = e.metadata() else { continue };
        if !md.is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        let modified = md.modified().ok();
        let ago = modified.and_then(|m| now.duration_since(m).ok()).map(|d| d.as_secs()).unwrap_or(0);
        // Leave files that are still being written alone.
        if ago < 30 || !rule.matches(&name, ago) {
            continue;
        }
        let mtime = modified.and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
        let dir = rule.dest_for(&name, mtime);
        let from = e.path();
        if dir == from.parent().unwrap_or(Path::new("")) {
            continue;
        }
        out.push((from.to_string_lossy().into_owned(), free_name(&dir, &name).to_string_lossy().into_owned()));
    }
    out.sort();
    out
}

/// `dir\name`, or `dir\name (2).ext` etc. if taken.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let p = Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..).map(|i| dir.join(format!("{stem} ({i}){ext}"))).find(|c| !c.exists()).unwrap_or(first)
}

/// Runs the rule. Returns what was done, for undo: moved (from, to) pairs
/// or created copies; and how many files failed.
pub fn run(rule: &Rule) -> (Vec<(String, String)>, usize) {
    let mut done = Vec::new();
    let mut failed = 0;
    for (from, to) in preview(rule) {
        let to_p = Path::new(&to);
        if let Some(d) = to_p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let ok = if rule.copy {
            std::fs::copy(&from, &to).is_ok()
        } else {
            std::fs::rename(&from, &to).is_ok() || (std::fs::copy(&from, &to).is_ok() && std::fs::remove_file(&from).is_ok())
        };
        if ok {
            if !rule.copy {
                crate::tags::moved(&from, &to);
            }
            done.push((from, to));
        } else {
            failed += 1;
        }
    }
    (done, failed)
}

/// Runs every rule, pushing one undo step per rule that did something.
/// Returns a short summary, or None if nothing happened.
pub fn run_all(rules: &[Rule], only_auto: bool) -> Option<String> {
    let mut total = 0;
    for r in rules.iter().filter(|r| r.enabled && (!only_auto || r.auto)) {
        let (done, _) = run(r);
        if done.is_empty() {
            continue;
        }
        total += done.len();
        let what = format!("{} \"{}\": {} file", crate::i18n::tr("Regola"), r.name, done.len());
        let op = if r.copy { crate::undo::Op::Created(done.into_iter().map(|(_, t)| t).collect()) } else { crate::undo::Op::Moved(done) };
        crate::undo::push(what, op);
    }
    (total > 0).then(|| format!("{}: {total} file", crate::i18n::tr("Regole applicate")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_and_moves() {
        let mut r = Rule::new();
        r.words = "Fattura".into();
        r.exts = "pdf, .PDF".into();
        assert!(r.matches("fattura-marzo.PDF", 0));
        assert!(!r.matches("fattura-marzo.docx", 0));
        assert!(!r.matches("fattura.pdf.crdownload", 0));
        assert!(!r.matches("ricevuta.pdf", 0));
        r.older_days = 30;
        assert!(!r.matches("fattura.pdf", 86_400));
        assert!(r.matches("fattura.pdf", 31 * 86_400));
        r.dest = "C:\\Doc\\Fatture\\{anno}\\{mese}-{ext}".into();
        let mtime = chrono::NaiveDate::from_ymd_opt(2025, 3, 10).unwrap().and_hms_opt(12, 0, 0).unwrap().and_local_timezone(chrono::Local).unwrap().timestamp();
        assert_eq!(r.dest_for("a.pdf", mtime), PathBuf::from("C:\\Doc\\Fatture\\2025\\03-pdf"));

        let base = std::env::temp_dir().join(format!("scovo-rules-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("Download")).unwrap();
        std::fs::create_dir_all(base.join("Fatture")).unwrap();
        for n in ["fattura 1.pdf", "foto.jpg"] {
            std::fs::write(base.join("Download").join(n), n).unwrap();
        }
        std::fs::write(base.join("Fatture").join("fattura 1.pdf"), "old").unwrap();
        // Make them old enough to be left alone by the "still writing" check.
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(120);
        for n in ["fattura 1.pdf", "foto.jpg"] {
            std::fs::File::options().write(true).open(base.join("Download").join(n)).unwrap().set_modified(old).unwrap();
        }
        let mut r = Rule::new();
        r.folder = base.join("Download").to_string_lossy().into_owned();
        r.exts = "pdf".into();
        r.dest = base.join("Fatture").to_string_lossy().into_owned();
        let (done, failed) = run(&r);
        assert_eq!(failed, 0);
        assert_eq!(done.len(), 1);
        assert!(done[0].1.ends_with("fattura 1 (2).pdf"), "{}", done[0].1);
        assert!(base.join("Download").join("foto.jpg").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
