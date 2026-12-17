//! Copying text out of the preview the usual ways: select with the mouse,
//! Ctrl+C, Ctrl+A, and a right-click menu with "Copia".
//!
//! egui already selects text in labels and copies it on Ctrl+C. This module
//! adds what it lacks: a right click that keeps the selection (egui would
//! drop it on any press), the selected text for the menu, and "select all".

use std::sync::Arc;

use egui::{Event, OutputCommand, PointerButton, Pos2, Rect};
use parking_lot::Mutex;

/// Shared between the app and the egui hook.
#[derive(Default)]
pub struct State {
    /// The preview area with copyable text, as drawn last frame.
    pub body: Option<Rect>,
    /// A right click there: where to open the menu.
    pub menu_at: Option<Pos2>,
    /// The text of the current mouse selection, as egui last reported it.
    pub selected: String,
}

pub type Handle = Arc<Mutex<State>>;

struct Hook(Handle);

impl egui::Plugin for Hook {
    fn debug_name(&self) -> &'static str {
        "scovo-copy"
    }

    /// A right click over the preview text opens our menu and is kept away
    /// from egui, which would otherwise clear the selection on the press.
    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        let mut s = self.0.lock();
        let Some(body) = s.body else { return };
        let mut open = None;
        input.events.retain(|e| match e {
            Event::PointerButton { pos, button: PointerButton::Secondary, pressed, .. } if body.contains(*pos) => {
                if *pressed {
                    open = Some(*pos);
                }
                false
            }
            _ => true,
        });
        if open.is_some() {
            s.menu_at = open;
        }
    }

    /// egui reports the selected text once the mouse lets go of it.
    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        for c in &output.platform_output.commands {
            if let OutputCommand::TextSelectionSettled(t) = c {
                self.0.lock().selected = t.clone();
            }
        }
    }
}

pub fn install(ctx: &egui::Context) -> Handle {
    let h = Handle::default();
    ctx.add_plugin(Hook(h.clone()));
    h
}

/// Is some label text selected with the mouse or the keyboard?
pub fn has_selection(ctx: &egui::Context) -> bool {
    ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection()
}

pub fn clear_selection(ctx: &egui::Context) {
    ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().clear_selection();
}

/// Does the Ctrl+C of this frame belong to some selected text (a label or a
/// text box) rather than to the selected file?
pub fn copy_is_for_text(ctx: &egui::Context, text_box: egui::Id) -> bool {
    if has_selection(ctx) {
        return true;
    }
    egui::TextEdit::load_state(ctx, text_box).and_then(|s| s.cursor.char_range()).is_some_and(|r| !r.is_empty())
}

/// A table as text that pastes into Excel: tabs between cells, one row per line.
pub fn table_text(t: &crate::rich::Table) -> String {
    let mut out = String::new();
    let line = |out: &mut String, cells: &[String]| {
        let row: Vec<String> = cells.iter().map(|c| c.replace(['\t', '\r', '\n'], " ")).collect();
        out.push_str(&row.join("\t"));
        out.push_str("\r\n");
    };
    if !t.header.is_empty() {
        line(&mut out, &t.header);
    }
    for r in &t.rows {
        line(&mut out, r);
    }
    out
}

/// What the right-click menu asked for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuPick {
    Copy,
    SelectAll,
    CopyAll,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_as_tab_separated_text() {
        let t = crate::rich::Table {
            name: "Foglio1".into(),
            header: vec!["Nome".into(), "Valore".into()],
            rows: vec![vec!["a\tb".into(), "1".into()], vec!["c".into(), "2\n3".into()]],
            more: 0,
        };
        assert_eq!(table_text(&t), "Nome\tValore\r\na b\t1\r\nc\t2 3\r\n");
    }
}
