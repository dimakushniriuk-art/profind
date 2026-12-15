//! Windows-only shell integration: Alt+Space hotkey and the tray icon.

use crate::app::Shared;
use crate::engine::Engine;
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::sync::Arc;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// Keeps the hotkey registration and tray icon alive.
pub struct OsUi {
    hotkeys: Option<GlobalHotKeyManager>,
    current: Option<HotKey>,
    _tray: Option<TrayIcon>,
}

impl OsUi {
    pub fn new(shared: Arc<Shared>, engine: Arc<Engine>, hotkey: &str) -> Self {
        let s = shared.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
            if e.state == HotKeyState::Pressed {
                s.toggle();
            }
        }));
        let mut me = OsUi { hotkeys: GlobalHotKeyManager::new().ok(), current: None, _tray: build_tray(shared, engine) };
        me.set_hotkey(hotkey);
        me
    }

    /// Registers a key combination such as "Alt+Space" (uses the Windows
    /// RegisterHotKey API). Double-tap settings need no registration.
    /// Returns false if the combination is invalid or taken.
    pub fn set_hotkey(&mut self, setting: &str) -> bool {
        let Some(m) = &self.hotkeys else { return false };
        if let Some(old) = self.current.take() {
            let _ = m.unregister(old);
        }
        if setting.starts_with("double-") {
            return true;
        }
        let Ok(hk) = setting.replace(' ', "").parse::<HotKey>() else { return false };
        if m.register(hk).is_err() {
            return false;
        }
        self.current = Some(hk);
        true
    }
}

fn build_tray(shared: Arc<Shared>, engine: Arc<Engine>) -> Option<TrayIcon> {
    use crate::i18n::tr;
    let show = MenuItem::new(tr("Apri Scovo"), true, None);
    let rescan = MenuItem::new(tr("Ricostruisci indice ora"), true, None);
    let admin = MenuItem::new(tr("Attiva l'indice istantaneo"), !crate::platform::is_admin(), None);
    let quit = MenuItem::new(tr("Esci"), true, None);
    let menu = Menu::with_items(&[&show, &rescan, &admin, &PredefinedMenuItem::separator(), &quit]).ok()?;

    let (show_id, rescan_id, admin_id, quit_id) =
        (show.id().clone(), rescan.id().clone(), admin.id().clone(), quit.id().clone());
    let s = shared.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
        if e.id == show_id {
            s.show();
        } else if e.id == rescan_id {
            let ctx = s.ctx.clone();
            engine.rebuild(move |_| ctx.request_repaint());
            s.ctx.request_repaint();
        } else if e.id == admin_id {
            crate::platform::retry_fast_index();
            let _ = engine.update_config(|c| c.fast_index = true);
            let ctx = s.ctx.clone();
            engine.rebuild(move |_| ctx.request_repaint());
        } else if e.id == quit_id {
            std::process::exit(0);
        }
    })));

    let s = shared;
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            s.show();
        }
    }));

    let (rgba, w, h) = crate::icon_rgba();
    let icon = tray_icon::Icon::from_rgba(rgba, w, h).ok()?;
    TrayIconBuilder::new()
        .with_icon(icon)
        .with_tooltip("Scovo")
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()
        .map_err(|e| eprintln!("[scovo] tray: {e}"))
        .ok()
}
