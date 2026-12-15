//! Ctrl+Z: undoes Scovo's last file operations, newest first. Renames and
//! moves are put back, copies and new ZIP files go to the Recycle Bin, and
//! files sent to the Recycle Bin are restored to where they were.

use parking_lot::Mutex;

pub enum Op {
    /// (from, to): renamed or moved; undo moves `to` back to `from`.
    Moved(Vec<(String, String)>),
    /// Files that the operation created (copies, ZIP): undo recycles them.
    Created(Vec<String>),
    /// Files sent to the Recycle Bin: undo restores them.
    Recycled(Vec<String>),
}

struct Entry {
    what: String,
    op: Op,
}

static STACK: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
const MAX: usize = 50;

pub fn push(what: impl Into<String>, op: Op) {
    let mut s = STACK.lock();
    s.push(Entry { what: what.into(), op });
    if s.len() > MAX {
        s.remove(0);
    }
}

pub fn can_undo() -> bool {
    !STACK.lock().is_empty()
}

/// Undoes the newest operation. Ok(description) or Err(what failed).
pub fn undo() -> Result<String, String> {
    let Some(e) = STACK.lock().pop() else { return Err(crate::i18n::tr("Niente da annullare").into()) };
    let mut failed = Vec::new();
    match &e.op {
        Op::Moved(pairs) => {
            // Reverse order, so chained renames (a→b, b→c) unwind correctly.
            for (from, to) in pairs.iter().rev() {
                if std::fs::rename(to, from).is_err() {
                    // Another drive: copy back with the Windows file operation.
                    let dir = std::path::Path::new(from).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
                    if !crate::platform::transfer(std::slice::from_ref(to), &dir, true) {
                        failed.push(to.clone());
                        continue;
                    }
                }
                crate::tags::moved(to, from);
            }
        }
        Op::Created(paths) => {
            for p in paths {
                if !crate::platform::recycle(p) {
                    failed.push(p.clone());
                }
            }
        }
        Op::Recycled(paths) => {
            for p in paths {
                if !crate::platform::restore(p) {
                    failed.push(p.clone());
                }
            }
        }
    }
    if failed.is_empty() {
        Ok(e.what)
    } else {
        Err(format!("{}: {}", crate::i18n::tr("Non annullato"), failed.join(", ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undoes_renames_in_reverse() {
        let dir = std::env::temp_dir().join(format!("scovo-undo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        let c = dir.join("c.txt");
        std::fs::write(&a, "x").unwrap();
        std::fs::rename(&a, &b).unwrap();
        std::fs::rename(&b, &c).unwrap();
        let s = |p: &std::path::Path| p.to_string_lossy().into_owned();
        push("rinomina", Op::Moved(vec![(s(&a), s(&b)), (s(&b), s(&c))]));
        assert!(undo().is_ok());
        assert!(a.exists() && !c.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
