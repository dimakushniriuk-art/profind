//! Help while typing: syntax suggestions, search history and saved
//! searches, a calculator and Windows commands (Spotlight-style).

use parking_lot::Mutex;
use std::sync::OnceLock;

// ------------------------------------------------------------ suggestions

/// A completion for the word being typed: what to show and the whole new query.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub label: String,
    pub query: String,
}

const KEYS: &[(&str, &str)] = &[
    ("ext:", "estensione"),
    ("type:", "categoria"),
    ("size:", "dimensione"),
    ("date:", "data di modifica"),
    ("path:", "nel percorso"),
    ("folder:", "solo cartelle"),
    ("file:", "solo file"),
    ("regex:", "espressione regolare"),
    ("autore:", "autore o artista"),
    ("titolo:", "titolo del documento o del brano"),
    ("fotocamera:", "fotocamera della foto"),
    ("durata:", "durata di audio e video"),
    ("gps:", "foto con posizione"),
    ("raccolta:", "file di una raccolta"),
    ("recenti:", "file aperti di recente"),
    ("foto:", "foto per quello che mostrano"),
    ("simili:", "file simili a un percorso"),
];

fn values(key: &str) -> &'static [&'static str] {
    match key {
        "ext" | "estensione" => &["pdf", "docx", "xlsx", "csv", "txt", "jpg", "png", "mp4", "zip", "dat", "mdb"],
        "type" | "tipo" => &["cartella", "pdf", "doc", "xls", "immagine", "video", "audio", "archivio", "codice", "app"],
        "size" | "dim" | "dimensione" => &[">1mb", ">10mb", ">100mb", ">1gb", "<100kb", "1mb..50mb"],
        "date" | "data" | "dm" | "modified" | "modificato" => &["oggi", "ieri", "settimana", "settimana-scorsa", "mese", "mese-scorso", "anno", "anno-scorso"],
        "durata" | "duration" => &[">1m", ">10m", ">1h", "<30s", "1m..5m"],
        _ => &[],
    }
}

/// Suggestions for the last word of `query`, then earlier searches that
/// start with it. At most 6.
pub fn suggest(query: &str, history: &[String]) -> Vec<Suggestion> {
    let mut out = Vec::new();
    if query.is_empty() {
        return out;
    }
    let start = query.rfind(' ').map_or(0, |i| i + 1);
    let (head, word) = query.split_at(start);
    let w = word.trim_start_matches(['-', '!']).to_lowercase();
    let neg = &word[..word.len() - word.trim_start_matches(['-', '!']).len()];
    if let Some((key, val)) = w.split_once(':') {
        for v in values(key).iter().filter(|v| v.starts_with(val) && **v != val) {
            out.push(Suggestion { label: format!("{key}:{v}"), query: format!("{head}{neg}{key}:{v} ") });
        }
        if matches!(key, "raccolta" | "raccolte" | "collection") {
            for (n, count) in crate::collections::get().names() {
                if n.starts_with(val) && n != val {
                    out.push(Suggestion { label: format!("{key}:{n}  ({count})"), query: format!("{head}{neg}{key}:{n} ") });
                }
            }
        }
    } else if w.len() >= 2 {
        for (k, what) in KEYS {
            if k.starts_with(&w) {
                out.push(Suggestion { label: format!("{k}  {}", crate::i18n::tr(what)), query: format!("{head}{neg}{k}") });
            }
        }
    }
    let lower = query.to_lowercase();
    for h in history {
        if out.len() >= 6 {
            break;
        }
        if h.len() > query.len() && h.to_lowercase().starts_with(&lower) && !out.iter().any(|s| s.query.trim() == h) {
            out.push(Suggestion { label: h.clone(), query: h.clone() });
        }
    }
    out.truncate(6);
    out
}

// ------------------------------------------------------ history and saved

#[derive(Default)]
pub struct Lists {
    /// Most recent first.
    pub history: Vec<String>,
    pub saved: Vec<String>,
}

/// Searches kept in the history (the ▾ menu shows the last 10, or all).
pub const HISTORY_MAX: usize = 100;

fn lists() -> &'static Mutex<Lists> {
    static L: OnceLock<Mutex<Lists>> = OnceLock::new();
    L.get_or_init(|| {
        let read = |f: &str| -> Vec<String> {
            std::fs::read_to_string(crate::config::Config::data_dir().join(f))
                .map(|t| t.lines().filter(|l| !l.trim().is_empty()).map(str::to_string).collect())
                .unwrap_or_default()
        };
        Mutex::new(Lists { history: read("history.txt"), saved: read("saved.txt") })
    })
}

fn write(f: &str, v: &[String]) {
    let dir = crate::config::Config::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join(f), v.join("\n"));
}

pub fn history() -> Vec<String> {
    lists().lock().history.clone()
}

pub fn saved() -> Vec<String> {
    lists().lock().saved.clone()
}

/// Remembers a search that led somewhere (a file was opened).
pub fn remember(query: &str) {
    let q = query.trim();
    if q.is_empty() {
        return;
    }
    let mut l = lists().lock();
    l.history.retain(|h| h != q);
    l.history.insert(0, q.to_string());
    l.history.truncate(HISTORY_MAX);
    write("history.txt", &l.history);
}

/// Remembers a search the user typed and then paused on. If it only extends
/// the latest entry ("rel" -> "relazione"), it replaces that entry, so the
/// history holds what was searched and not every half-typed word.
pub fn remember_typed(query: &str) {
    let q = query.trim();
    if q.chars().count() < 2 {
        return;
    }
    let mut l = lists().lock();
    if l.history.first().is_some_and(|h| q.len() > h.len() && q.starts_with(h.as_str())) {
        l.history.remove(0);
    }
    l.history.retain(|h| h != q);
    l.history.insert(0, q.to_string());
    l.history.truncate(HISTORY_MAX);
    write("history.txt", &l.history);
}

/// Removes one search from the history.
pub fn forget(query: &str) {
    let mut l = lists().lock();
    l.history.retain(|h| h != query);
    write("history.txt", &l.history);
}

/// Empties the search history.
pub fn clear_history() {
    let mut l = lists().lock();
    l.history.clear();
    write("history.txt", &l.history);
}

pub fn is_saved(query: &str) -> bool {
    let q = query.trim();
    lists().lock().saved.iter().any(|s| s == q)
}

/// Saves the search, or removes it if already saved. Returns true if saved.
pub fn toggle_saved(query: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return false;
    }
    let mut l = lists().lock();
    let now = if let Some(i) = l.saved.iter().position(|s| s == q) {
        l.saved.remove(i);
        false
    } else {
        l.saved.push(q.to_string());
        true
    };
    write("saved.txt", &l.saved);
    now
}

// ------------------------------------------------------------ calculator

/// The value of `q` if it is arithmetic like `2+2`, `= 15% * 80`,
/// `(3,5 + 1) ^ 2`. Plain numbers and dates (2026-01) are not calculated.
pub fn calculate(q: &str) -> Option<f64> {
    let t = q.trim();
    let forced = t.starts_with('=');
    let t = t.trim_start_matches('=').trim();
    // The parser is recursive: a very long pasted line of "-" or "(" could
    // run out of stack. Real calculations are short.
    if t.is_empty() || t.len() > 200 || !t.chars().all(|c| c.is_ascii_digit() || " .,+-*/^%()x×÷".contains(c)) {
        return None;
    }
    if !forced {
        let ops = t.chars().filter(|c| "+*/^%x×÷".contains(*c)).count();
        let minus = t.trim_start_matches('-').contains('-');
        // "2026-01-15" or "12-3" alone look like dates or names: need "=".
        if ops == 0 && !(minus && t.contains(' ')) {
            return None;
        }
    }
    let s: Vec<char> = t.replace(['x', '×'], "*").replace('÷', "/").replace(',', ".").chars().filter(|c| !c.is_whitespace()).collect();
    let mut p = Parser { s: &s, i: 0 };
    let v = p.expr()?;
    (p.i == s.len() && v.is_finite()).then_some(v)
}

struct Parser<'a> {
    s: &'a [char],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        while let Some(c @ ('+' | '-')) = self.peek() {
            self.i += 1;
            let r = self.term()?;
            v = if c == '+' { v + r } else { v - r };
        }
        Some(v)
    }
    fn term(&mut self) -> Option<f64> {
        let mut v = self.power()?;
        while let Some(c @ ('*' | '/')) = self.peek() {
            self.i += 1;
            let r = self.power()?;
            v = if c == '*' { v * r } else { v / r };
        }
        Some(v)
    }
    fn power(&mut self) -> Option<f64> {
        let b = self.unary()?;
        if self.peek() == Some('^') {
            self.i += 1;
            let e = self.power()?;
            return Some(b.powf(e));
        }
        Some(b)
    }
    fn unary(&mut self) -> Option<f64> {
        if self.peek() == Some('-') {
            self.i += 1;
            return Some(-self.unary()?);
        }
        let mut v = self.atom()?;
        if self.peek() == Some('%') {
            self.i += 1;
            v /= 100.0;
        }
        Some(v)
    }
    fn atom(&mut self) -> Option<f64> {
        if self.peek() == Some('(') {
            self.i += 1;
            let v = self.expr()?;
            if self.peek() != Some(')') {
                return None;
            }
            self.i += 1;
            return Some(v);
        }
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
            self.i += 1;
        }
        self.s[start..self.i].iter().collect::<String>().parse().ok()
    }
}

/// A result formatted the Italian way when the UI is Italian: 1.234,5
pub fn format_number(v: f64) -> String {
    let r = (v * 1e10).round() / 1e10;
    let mut s = format!("{r}");
    if s.contains('e') {
        return s;
    }
    if !crate::i18n::is_english() {
        let (int, frac) = s.split_once('.').map(|(a, b)| (a.to_string(), Some(b.to_string()))).unwrap_or((s.clone(), None));
        let neg = int.starts_with('-');
        let digits: Vec<char> = int.trim_start_matches('-').chars().collect();
        let mut g = String::new();
        for (i, c) in digits.iter().enumerate() {
            if i > 0 && (digits.len() - i) % 3 == 0 {
                g.push('.');
            }
            g.push(*c);
        }
        s = format!("{}{g}{}", if neg { "-" } else { "" }, frac.map(|f| format!(",{f}")).unwrap_or_default());
    }
    s
}

// ------------------------------------------------------------- commands

/// Windows places and tools that can be opened from the search bar.
pub struct Command {
    pub names: &'static [&'static str],
    pub label_it: &'static str,
    pub label_en: &'static str,
    pub target: &'static str,
}

pub const COMMANDS: &[Command] = &[
    Command { names: &["duplicati", "doppioni", "file uguali", "duplicates"], label_it: "Trova file duplicati", label_en: "Find duplicate files", target: "scovo:dupe: " },
    Command { names: &["file pesanti", "file grandi", "spazio", "pesanti", "biggest files", "large files"], label_it: "File più pesanti", label_en: "Biggest files", target: "scovo:big: " },
    Command { names: &["recenti", "aperti di recente", "cronologia", "recent", "history"], label_it: "Aperti di recente", label_en: "Recently opened", target: "scovo:recenti: " },
    Command { names: &["raccolte", "collections"], label_it: "Tutte le raccolte", label_en: "All collections", target: "scovo:raccolta: " },
    Command { names: &["pulizia", "pulisci download", "pulizia download", "clean downloads", "cleanup"], label_it: "Pulizia guidata dei Download", label_en: "Guided Downloads clean-up", target: "scovo-cleanup" },
    Command { names: &["regole", "regole automatiche", "rules"], label_it: "Applica le regole automatiche", label_en: "Run automatic rules", target: "scovo-rules" },
    Command { names: &["preferiti", "favorites"], label_it: "I miei preferiti", label_en: "My favourites", target: "scovo:fav: " },
    Command { names: &["wi-fi", "wifi", "rete", "network"], label_it: "Impostazioni Wi-Fi", label_en: "Wi-Fi settings", target: "ms-settings:network-wifi" },
    Command { names: &["bluetooth", "dispositivi"], label_it: "Impostazioni Bluetooth", label_en: "Bluetooth settings", target: "ms-settings:bluetooth" },
    Command { names: &["schermo", "display", "risoluzione", "monitor"], label_it: "Impostazioni schermo", label_en: "Display settings", target: "ms-settings:display" },
    Command { names: &["suono", "audio", "volume", "sound"], label_it: "Impostazioni audio", label_en: "Sound settings", target: "ms-settings:sound" },
    Command { names: &["windows update", "aggiornamenti", "update"], label_it: "Windows Update", label_en: "Windows Update", target: "ms-settings:windowsupdate" },
    Command { names: &["app installate", "disinstalla", "programmi installati", "apps"], label_it: "App installate", label_en: "Installed apps", target: "ms-settings:appsfeatures" },
    Command { names: &["stampanti", "printer", "scanner"], label_it: "Stampanti e scanner", label_en: "Printers & scanners", target: "ms-settings:printers" },
    Command { names: &["batteria", "risparmio energia", "alimentazione", "battery", "power"], label_it: "Alimentazione e batteria", label_en: "Power & battery", target: "ms-settings:powersleep" },
    Command { names: &["archiviazione", "spazio disco", "storage"], label_it: "Archiviazione", label_en: "Storage", target: "ms-settings:storagesense" },
    Command { names: &["sfondo", "personalizzazione", "wallpaper", "tema"], label_it: "Personalizzazione", label_en: "Personalization", target: "ms-settings:personalization" },
    Command { names: &["impostazioni", "settings"], label_it: "Impostazioni di Windows", label_en: "Windows Settings", target: "ms-settings:" },
    Command { names: &["pannello di controllo", "control panel"], label_it: "Pannello di controllo", label_en: "Control Panel", target: "control" },
    Command { names: &["gestione attività", "task manager", "processi"], label_it: "Gestione attività", label_en: "Task Manager", target: "taskmgr" },
    Command { names: &["esplora file", "explorer"], label_it: "Esplora file", label_en: "File Explorer", target: "explorer" },
    Command { names: &["prompt dei comandi", "cmd", "terminale", "terminal"], label_it: "Prompt dei comandi", label_en: "Command Prompt", target: "cmd" },
    Command { names: &["powershell"], label_it: "PowerShell", label_en: "PowerShell", target: "powershell" },
    Command { names: &["calcolatrice", "calculator"], label_it: "Calcolatrice", label_en: "Calculator", target: "calc" },
    Command { names: &["blocco note", "notepad"], label_it: "Blocco note", label_en: "Notepad", target: "notepad" },
    Command { names: &["cestino", "recycle bin"], label_it: "Cestino", label_en: "Recycle Bin", target: "shell:RecycleBinFolder" },
    Command { names: &["download", "scaricati"], label_it: "Cartella Download", label_en: "Downloads folder", target: "shell:Downloads" },
    Command { names: &["desktop"], label_it: "Desktop", label_en: "Desktop", target: "shell:Desktop" },
    Command { names: &["avvio automatico", "esecuzione automatica", "startup"], label_it: "App all'avvio", label_en: "Startup apps", target: "ms-settings:startupapps" },
];

/// Commands whose name starts with the query (at least 3 letters), or with
/// the query after a leading ">". At most 3.
pub fn commands(q: &str) -> Vec<&'static Command> {
    let t = q.trim().to_lowercase();
    let forced = t.starts_with('>');
    let t = t.trim_start_matches('>').trim().to_string();
    if t.chars().count() < if forced { 1 } else { 3 } || t.contains(':') || q.ends_with(' ') && !forced {
        return Vec::new();
    }
    let hit = |n: &str| n.starts_with(&t) || n.split(' ').any(|w| w.starts_with(&t)) || (t.contains(' ') && t.split(' ').all(|w| n.contains(w)));
    COMMANDS
        .iter()
        .filter(|c| c.names.iter().any(|n| hit(n)) || hit(&c.label_it.to_lowercase()) || hit(&c.label_en.to_lowercase()))
        .take(3)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calc() {
        assert_eq!(calculate("2+2"), Some(4.0));
        assert_eq!(calculate("= (3,5 + 1) ^ 2"), Some(20.25));
        assert_eq!(calculate("15% * 80"), Some(12.0));
        assert_eq!(calculate("10 x 3 ÷ 2"), Some(15.0));
        assert_eq!(calculate("2026-01-15"), None);
        assert_eq!(calculate("fattura 2+2"), None);
        assert_eq!(calculate("123"), None);
        assert_eq!(calculate("=123"), Some(123.0));
        assert_eq!(calculate("2+"), None);
    }

    #[test]
    fn suggestions() {
        let h = vec!["fattura enel".to_string()];
        let s = suggest("fattura da", &h);
        assert_eq!(s[0].query, "fattura date:");
        let s = suggest("report date:i", &h);
        assert_eq!(s[0].query, "report date:ieri ");
        let s = suggest("fatt", &h);
        assert_eq!(s[0].query, "fattura enel");
        assert!(suggest("", &h).is_empty());
    }

    #[test]
    fn cmds() {
        assert!(commands("wi").is_empty());
        assert_eq!(commands("wifi")[0].target, "ms-settings:network-wifi");
        assert_eq!(commands("impostazioni wi")[0].target, "ms-settings:network-wifi");
        assert_eq!(commands(">calc")[0].target, "calc");
        assert!(commands("date:oggi").is_empty());
    }
}
