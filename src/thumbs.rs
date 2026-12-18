//! Small thumbnails for the image grid: made by two background threads
//! (Windows' own thumbnails, so RAW, HEIC and videos work when Windows can
//! show them), newest request first, kept for the last few hundred files.

use egui::TextureHandle;
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

pub const PX: u32 = 256;
const KEEP: usize = 400;

#[derive(Default)]
struct State {
    /// None = could not be made (show the icon instead).
    done: HashMap<String, Option<TextureHandle>>,
    order: VecDeque<String>,
    /// Waiting, newest last (taken from the back: what is on screen now).
    wanted: Vec<String>,
    busy: std::collections::HashSet<String>,
}

pub struct Thumbs {
    state: Arc<Mutex<State>>,
}

impl Thumbs {
    pub fn new(ctx: egui::Context) -> Self {
        let state: Arc<Mutex<State>> = Arc::default();
        for _ in 0..2 {
            let (st, ctx) = (state.clone(), ctx.clone());
            std::thread::spawn(move || {
                #[cfg(windows)]
                unsafe {
                    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                }
                loop {
                    let path = {
                        let mut g = st.lock();
                        loop {
                            if let Some(p) = g.wanted.pop() {
                                break p;
                            }
                            drop(g);
                            std::thread::sleep(std::time::Duration::from_millis(40));
                            g = st.lock();
                        }
                    };
                    let img = crate::preview::thumbnail(&path, PX);
                    let tex = img.map(|i| crate::preview::load_texture(&ctx, format!("thumb:{path}"), i, egui::TextureOptions::LINEAR));
                    let mut g = st.lock();
                    g.busy.remove(&path);
                    g.done.insert(path.clone(), tex);
                    g.order.push_back(path);
                    while g.order.len() > KEEP {
                        if let Some(old) = g.order.pop_front() {
                            g.done.remove(&old);
                        }
                    }
                    drop(g);
                    ctx.request_repaint();
                }
            });
        }
        Self { state }
    }

    /// A handle that drops every thumbnail, for trimming memory while hidden.
    pub fn trimmer(&self) -> impl Fn() + Send + 'static {
        let st = self.state.clone();
        move || {
            let mut g = st.lock();
            g.done.clear();
            g.order.clear();
        }
    }

    /// The thumbnail if ready. `Some(None)` = none possible; `None` = coming.
    pub fn get(&self, path: &str) -> Option<Option<TextureHandle>> {
        let mut g = self.state.lock();
        if let Some(t) = g.done.get(path) {
            return Some(t.clone());
        }
        if !g.busy.contains(path) {
            g.busy.insert(path.to_string());
            g.wanted.push(path.to_string());
            // Don't let a long scroll pile up old requests.
            if g.wanted.len() > 120 {
                let drop_n = g.wanted.len() - 120;
                let old: Vec<String> = g.wanted.drain(..drop_n).collect();
                for o in old {
                    g.busy.remove(&o);
                }
            }
        }
        None
    }
}
