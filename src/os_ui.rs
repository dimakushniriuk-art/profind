//! Windows-only shell integration: Alt+Space hotkey and the tray icon.

use crate::app::Shared;
use crate::engine::Engine;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::sync::Arc;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub const HOTKEY_LABEL: &str = "Alt+Spazio";

/// Keeps the hotkey registration and tray icon alive.
pub struct OsUi {
    _hotkeys: Option<GlobalHotKeyManager>,
    _tray: Option<TrayIcon>,
}

impl OsUi {
    pub fn new(shared: Arc<Shared>, engine: Arc<Engine>) -> Self {
        let hotkeys = GlobalHotKeyManager::new().ok().filter(|m| {
            m.register(HotKey::new(Some(Modifiers::ALT), Code::Space))
                .map_err(|e| eprintln!("[profind] {HOTKEY_LABEL} non disponibile: {e}"))
                .is_ok()
        });
        let s = shared.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
            if e.state == HotKeyState::Pressed {
                s.toggle();
            }
        }));

        OsUi { _hotkeys: hotkeys, _tray: build_tray(shared, engine) }
    }
}

fn build_tray(shared: Arc<Shared>, engine: Arc<Engine>) -> Option<TrayIcon> {
    let show = MenuItem::new(format!("Apri ProFind   ({HOTKEY_LABEL} o Ctrl Ctrl)"), true, None);
    let rescan = MenuItem::new("Ricostruisci indice", true, None);
    let admin = MenuItem::new(
        "Riavvia come amministratore (indice istantaneo)",
        !crate::platform::is_admin(),
        None,
    );
    let quit = MenuItem::new("Esci", true, None);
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
            if crate::platform::relaunch_as_admin() {
                std::process::exit(0);
            }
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
        .with_tooltip(format!("ProFind — {HOTKEY_LABEL} o doppio Ctrl"))
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()
        .map_err(|e| eprintln!("[profind] tray: {e}"))
        .ok()
}
