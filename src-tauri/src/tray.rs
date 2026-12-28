//! The icon in the system tray (the menu bar on macOS), and an app that keeps
//! running when its window is closed.
//!
//! The settings are kept by the frontend, which also knows the language of the
//! menu. It sends them when it starts and whenever one of them changes.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::Deserialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

const TRAY_ID: &str = "little-monkey";
const OPEN: &str = "tray-open";
const ASK: &str = "tray-ask";
const QUIT: &str = "tray-quit";

#[derive(Default)]
pub struct TrayState {
    keep_running: AtomicBool,
    /// One change at a time, or two of them could each create an icon.
    changing: tauri::async_runtime::Mutex<()>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraySettings {
    show_icon: bool,
    keep_running: bool,
    open_label: String,
    ask_label: String,
    quit_label: String,
}

/// Whether closing the main window only hides it. That needs the icon: without
/// it nobody could see that the app still runs, or quit it.
pub fn keeps_running(app: &AppHandle) -> bool {
    app.state::<TrayState>().keep_running.load(Ordering::SeqCst)
}

/// Returns whether this desktop has a place for the icon.
#[tauri::command]
pub async fn tray_configure(
    app: AppHandle,
    window: tauri::WebviewWindow,
    settings: TraySettings,
) -> Result<bool, String> {
    if window.label() != "main" {
        return Err("Only the main window can change the tray icon".into());
    }
    let state = app.state::<TrayState>();
    let _changing = state.changing.lock().await;
    // Stays off if anything below fails.
    state.keep_running.store(false, Ordering::SeqCst);

    let available = tray_available().await;
    if available && settings.show_icon {
        show_icon(&app, &settings).map_err(|error| error.to_string())?;
        state
            .keep_running
            .store(settings.keep_running, Ordering::SeqCst);
    } else if let Some(tray) = app.tray_by_id(TRAY_ID) {
        tray.set_visible(false).map_err(|error| error.to_string())?;
    }
    Ok(available)
}

fn show_icon(app: &AppHandle, settings: &TraySettings) -> tauri::Result<()> {
    let menu = Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, OPEN, &settings.open_label, true, None::<&str>)?,
            &MenuItem::with_id(app, ASK, &settings.ask_label, true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, QUIT, &settings.quit_label, true, None::<&str>)?,
        ],
    )?;
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        tray.set_menu(Some(menu))?;
        return tray.set_visible(true);
    }

    let tray = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("Little Monkey")
        // On Windows a click opens the app and a right click the menu.
        .show_menu_on_left_click(!cfg!(windows))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                if cfg!(windows) {
                    open_main_window(tray.app_handle());
                }
            }
        })
        .on_menu_event(|app, event| match event.id().as_ref() {
            OPEN => open_main_window(app),
            ASK => {
                let app = app.clone();
                std::thread::spawn(move || crate::m7_companion::show_overlay(&app));
            }
            QUIT => app.exit(0),
            _ => {}
        });
    // macOS colours a black drawing to fit the menu bar.
    #[cfg(target_os = "macos")]
    let tray = tray
        .icon(tauri::include_image!("icons/tray-macos.png"))
        .icon_as_template(true);
    #[cfg(not(target_os = "macos"))]
    let tray = match app.default_window_icon() {
        Some(icon) => tray.icon(icon.clone()),
        None => tray,
    };
    tray.build(app)?;
    Ok(())
}

/// Brings the main window back, also when it was closed while a chat was still
/// open in a window of its own.
pub fn open_main_window(app: &AppHandle) {
    let app = app.clone();
    // Not on the thread of the event: on Windows, creating a webview there
    // waits for itself.
    std::thread::spawn(move || {
        let window = app.get_webview_window("main").or_else(|| {
            let config = app.config().app.windows.first()?;
            tauri::WebviewWindowBuilder::from_config(&app, config)
                .and_then(|builder| builder.build())
                .ok()
        });
        if let Some(window) = window {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    });
}

#[cfg(not(target_os = "linux"))]
async fn tray_available() -> bool {
    true
}

/// On Linux the desktop decides: KDE has a tray, GNOME needs an extension.
#[cfg(target_os = "linux")]
async fn tray_available() -> bool {
    // The tray crate ends the program if it cannot load this library.
    let library = [c"libayatana-appindicator3.so.1", c"libappindicator3.so.1"]
        .iter()
        // SAFETY: the names are valid C strings. The library stays loaded, as it
        // will be used for as long as the app runs.
        .any(|name| !unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_LAZY) }.is_null());
    library && tray_on_the_bus().await.unwrap_or(false)
}

#[cfg(target_os = "linux")]
async fn tray_on_the_bus() -> zbus::Result<bool> {
    let bus = zbus::Connection::session().await?;
    let proxy = zbus::fdo::DBusProxy::new(&bus).await?;
    Ok(proxy
        .name_has_owner("org.kde.StatusNotifierWatcher".try_into()?)
        .await?)
}
