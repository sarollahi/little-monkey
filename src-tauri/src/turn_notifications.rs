//! Notifications about a chat that is done or waits for an answer.
//!
//! *When* to send one is decided in `src/lib/turnNotifications.ts`, which knows
//! what is on screen. This side shows it, and on a click brings the window back
//! and asks it to open the chat.

use serde::Deserialize;
use tauri::{Emitter, Manager};

use crate::desktop_notice::{ActivationToken, Notice, Notifier};

const MAIN_WINDOW: &str = "main";

/// Long enough for any chat title, short enough that a notification stays one.
const MAX_TITLE_CHARS: usize = 120;

#[derive(Default)]
pub struct TurnNotificationState {
    notifier: Notifier,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnNotification {
    /// The chat a click opens. `None` when it is about no chat in particular.
    session_id: Option<String>,
    title: String,
    /// One of the app's own sentences, never text from a chat.
    body: String,
}

/// One line without control characters, cut to a readable length.
fn single_line(text: &str) -> String {
    let words = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if words.chars().count() <= MAX_TITLE_CHARS {
        return words;
    }
    let mut cut: String = words.chars().take(MAX_TITLE_CHARS - 1).collect();
    cut.push('…');
    cut
}

#[tauri::command]
pub async fn turn_notification_show(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, TurnNotificationState>,
    notification: TurnNotification,
) -> Result<(), String> {
    let app = window.app_handle().clone();
    let label = window.label().to_string();
    let session_id = notification.session_id;
    let notice = Notice {
        key: session_id.clone().unwrap_or_else(|| "app".to_string()),
        title: single_line(&notification.title),
        body: notification.body,
    };
    state
        .notifier
        .show(notice, move |token| {
            let (label, session_id) = (label.clone(), session_id.clone());
            let handle = app.clone();
            // Windows may only be touched from the main thread.
            let _ = app.run_on_main_thread(move || open(&handle, &label, session_id, token));
        })
        .await
}

fn open(app: &tauri::AppHandle, label: &str, session_id: Option<String>, token: ActivationToken) {
    // The window that sent it may have been closed since.
    let Some(window) = app
        .get_webview_window(label)
        .or_else(|| app.get_webview_window(MAIN_WINDOW))
    else {
        return;
    };
    adopt_activation_token(token);
    if window.is_minimized().unwrap_or(false) {
        let _ = window.unminimize();
    }
    let _ = window.show();
    let _ = window.set_focus();
    if let Some(session_id) = session_id {
        let _ = window.emit_to(window.label(), "turn-notification://open", session_id);
    }
}

/// Wayland lets an app raise its own window only with a token that proves the
/// user asked for it. GTK uses this one for the next window it presents.
#[cfg(target_os = "linux")]
fn adopt_activation_token(token: ActivationToken) {
    use gtk::gdk::prelude::*;
    use gtk::glib::translate::ToGlibPtr;

    let (Some(token), Some(display)) = (token, gtk::gdk::Display::default()) else {
        return;
    };
    if !display.backend().is_wayland() {
        return;
    }
    let display: *mut gtk::gdk::ffi::GdkDisplay = display.to_glib_none().0;
    // SAFETY: the backend check above makes this a `GdkWaylandDisplay`, and GDK
    // copies the string before the call returns.
    unsafe {
        gdk_wayland_sys::gdk_wayland_display_set_startup_notification_id(
            display.cast(),
            token.to_glib_none().0,
        );
    }
}

#[cfg(not(target_os = "linux"))]
fn adopt_activation_token(_token: ActivationToken) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_becomes_one_short_line() {
        assert_eq!(
            single_line("  Fix the\n\tlogin \u{7} page "),
            "Fix the login page"
        );
        assert_eq!(
            single_line(&"é".repeat(MAX_TITLE_CHARS)).chars().count(),
            MAX_TITLE_CHARS
        );
        let cut = single_line(&"é".repeat(MAX_TITLE_CHARS + 1));
        assert_eq!(cut.chars().count(), MAX_TITLE_CHARS);
        assert!(cut.ends_with('…'));
    }
}
