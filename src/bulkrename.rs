//! Rename many files at once: find/replace (plain or regex), prefix, suffix,
//! numbering and letter case, with a live preview of every new name and its
//! problems before anything is touched.

use regex::RegexBuilder;
use std::collections::HashSet;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Case {
    #[default]
    Keep,
    Lower,
    Upper,
    /// Every Word Starts Upper.
    Title,
}

#[derive(Clone, Default)]
pub struct Rules {
    pub find: String,
    pub replace: String,
    pub regex: bool,
    pub match_case: bool,
    pub prefix: String,
    pub suffix: String,
    /// Adds " 001", " 002"… after the name.
    pub number: bool,
    pub start: u32,
    pub digits: u8,
    pub case: Case,
    /// Leave the extension as it is (rules apply to the base name only).
    pub keep_ext: bool,
}

impl Rules {
    pub fn new() -> Self {
        Self { start: 1, digits: 3, keep_ext: true, ..Default::default() }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Problem {
    Unchanged,
    Empty,
    BadChars,
    /// Two files in the same folder would get the same name.
    Duplicate,
    /// A different file with that name is already in the folder.
    Exists,
    BadRegex,
}

impl Problem {
    pub fn label(&self) -> &'static str {
        match self {
            Problem::Unchanged => "invariato",
            Problem::Empty => "nome vuoto",
            Problem::BadChars => "caratteri non validi",
            Problem::Duplicate => "nome doppio",
            Problem::Exists => "esiste già",
            Problem::BadRegex => "espressione non valida",
        }
    }
    /// Unchanged rows are simply skipped; the rest block the rename.
    pub fn blocks(&self) -> bool {
        !matches!(self, Problem::Unchanged)
    }
}

pub struct Row {
    pub path: String,
    pub old: String,
    pub new: String,
    pub problem: Option<Problem>,
}

fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

fn title(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut start = true;
    for c in s.chars() {
        if start {
            out.extend(c.to_uppercase());
        } else {
            out.extend(c.to_lowercase());
        }
        start = !c.is_alphanumeric();
    }
    out
}

/// New name for one file, or Err if the regex does not compile.
pub fn new_name(r: &Rules, name: &str, index: usize) -> Result<String, ()> {
    let (base, ext) = if r.keep_ext { split(name) } else { (name, "") };
    let mut s = base.to_string();
    if !r.find.is_empty() {
        let pat = if r.regex { r.find.clone() } else { regex::escape(&r.find) };
        let re = RegexBuilder::new(&pat).case_insensitive(!r.match_case).build().map_err(|_| ())?;
        // Plain text: "$" in the replacement is literal.
        s = if r.regex { re.replace_all(&s, r.replace.as_str()).into_owned() } else { re.replace_all(&s, regex::NoExpand(&r.replace)).into_owned() };
    }
    s = match r.case {
        Case::Keep => s,
        Case::Lower => s.to_lowercase(),
        Case::Upper => s.to_uppercase(),
        Case::Title => title(&s),
    };
    s = format!("{}{s}{}", r.prefix, r.suffix);
    if r.number {
        let n = r.start as usize + index;
        s = format!("{s} {n:0width$}", width = r.digits.clamp(1, 9) as usize);
    }
    Ok(format!("{}{ext}", s.trim_end()))
}

/// Preview of every rename, with what is wrong with each.
pub fn plan(r: &Rules, paths: &[String]) -> Vec<Row> {
    let mut rows: Vec<Row> = paths
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let old = Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            match new_name(r, &old, i) {
                Ok(new) => Row { path: p.clone(), old, new, problem: None },
                Err(()) => Row { path: p.clone(), new: old.clone(), old, problem: Some(Problem::BadRegex) },
            }
        })
        .collect();
    let lower = |s: &str| s.to_lowercase(); // Windows names ignore case
    let dir = |p: &str| Path::new(p).parent().map(|d| d.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut seen: std::collections::HashMap<(String, String), usize> = Default::default();
    for row in &rows {
        if row.problem.is_none() {
            *seen.entry((dir(&row.path), lower(&row.new))).or_default() += 1;
        }
    }
    let sources: HashSet<String> = rows.iter().map(|r| r.path.to_lowercase()).collect();
    for row in &mut rows {
        if row.problem.is_some() {
            continue;
        }
        let trimmed = row.new.trim();
        row.problem = if trimmed.is_empty() || trimmed.trim_matches('.').is_empty() {
            Some(Problem::Empty)
        } else if row.new.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) || row.new.chars().any(|c| (c as u32) < 32) {
            Some(Problem::BadChars)
        } else if row.new == row.old {
            Some(Problem::Unchanged)
        } else if seen.get(&(dir(&row.path), lower(&row.new))).copied().unwrap_or(0) > 1 {
            Some(Problem::Duplicate)
        } else {
            let target = Path::new(&row.path).with_file_name(&row.new);
            let t = target.to_string_lossy().to_lowercase();
            // Fine if it only differs in case, or if that file is renamed too.
            if target.exists() && t != row.path.to_lowercase() && !sources.contains(&t) {
                Some(Problem::Exists)
            } else {
                None
            }
        };
    }
    rows
}

/// Renames in two steps (first to temporary names), so swaps and chains
/// work. Returns (from, to) steps in order, for undo, and the failures.
pub fn apply(rows: &[Row]) -> (Vec<(String, String)>, Vec<String>) {
    let todo: Vec<&Row> = rows.iter().filter(|r| r.problem.is_none()).collect();
    let mut steps = Vec::new();
    let mut failed = Vec::new();
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let mut temp = Vec::new();
    for (i, r) in todo.iter().enumerate() {
        let tmp = Path::new(&r.path).with_file_name(format!(".scovo-{stamp}-{i}.tmp")).to_string_lossy().into_owned();
        if std::fs::rename(&r.path, &tmp).is_ok() {
            steps.push((r.path.clone(), tmp.clone()));
            temp.push(Some(tmp));
        } else {
            failed.push(r.old.clone());
            temp.push(None);
        }
    }
    for (r, tmp) in todo.iter().zip(temp) {
        let Some(tmp) = tmp else { continue };
        let to = Path::new(&r.path).with_file_name(&r.new).to_string_lossy().into_owned();
        if std::fs::rename(&tmp, &to).is_ok() {
            steps.push((tmp, to.clone()));
            crate::tags::moved(&r.path, &to);
        } else {
            // Put it back under its old name.
            if std::fs::rename(&tmp, &r.path).is_ok() {
                steps.retain(|(_, t)| t != &tmp);
            }
            failed.push(r.old.clone());
        }
    }
    (steps, failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_build_names() {
        let mut r = Rules::new();
        r.find = "IMG_".into();
        r.replace = "Vacanze ".into();
        assert_eq!(new_name(&r, "img_0001.JPG", 0).unwrap(), "Vacanze 0001.JPG");
        r.find.clear();
        r.number = true;
        r.prefix = "Foto".into();
        assert_eq!(new_name(&r, "a.jpg", 4).unwrap(), "Fotoa 005.jpg");
        let mut r = Rules::new();
        r.regex = true;
        r.find = r"(\d{4})-(\d{2})".into();
        r.replace = "$2.$1".into();
        assert_eq!(new_name(&r, "report 2026-03.pdf", 0).unwrap(), "report 03.2026.pdf");
        r.find = "(".into();
        assert!(new_name(&r, "x", 0).is_err());
        let mut r = Rules::new();
        r.case = Case::Title;
        assert_eq!(new_name(&r, "CONTRATTO affitto.docx", 0).unwrap(), "Contratto Affitto.docx");
        r.find = "$".into();
        r.replace = "€".into();
        r.case = Case::Keep;
        assert_eq!(new_name(&r, "costo $.txt", 0).unwrap(), "costo €.txt");
    }

    #[test]
    fn plan_flags_problems_and_apply_swaps() {
        let dir = std::env::temp_dir().join(format!("scovo-bulk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["a.txt", "b.txt", "c.txt", "keep.txt"] {
            std::fs::write(dir.join(n), n).unwrap();
        }
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        // Everything to the same name: duplicates.
        let mut r = Rules::new();
        r.regex = true;
        r.find = ".*".into();
        r.replace = "x".into();
        let rows = plan(&r, &[p("a.txt"), p("b.txt")]);
        assert!(rows.iter().all(|r| r.problem == Some(Problem::Duplicate)));
        // c → keep: exists.
        r.find = "^c$".into();
        r.replace = "keep".into();
        assert_eq!(plan(&r, &[p("c.txt")])[0].problem, Some(Problem::Exists));
        // a ↔ b swap works thanks to the temporary names.
        r.find = "^(a|b)$".into();
        r.replace = "$1".into();
        let mut rows = plan(&r, &[p("a.txt"), p("b.txt")]);
        rows[0].new = "b.txt".into();
        rows[1].new = "a.txt".into();
        rows.iter_mut().for_each(|r| r.problem = None);
        let (steps, failed) = apply(&rows);
        assert!(failed.is_empty());
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "b.txt");
        assert_eq!(steps.len(), 4);
        // Undo in reverse puts them back.
        for (from, to) in steps.iter().rev() {
            std::fs::rename(to, from).unwrap();
        }
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "a.txt");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
