//! Reserving the shortcuts that work while another program has the focus.
//!
//! Windows and X11 give a shortcut to one program only, and which one is not ours
//! to decide. `tauri_plugin_global_shortcut::Builder::with_shortcut` returns the
//! refusal as an error of the plugin, and that ends the app before it has a window.
//! So the plugin is built without any, and each is asked for here, where a refusal
//! costs that one shortcut. It is kept in [`RefusedShortcuts`] for the windows to
//! show: someone could otherwise rely on a key that does nothing.
use std::sync::{Mutex, MutexGuard};

use serde::Serialize;
use tauri::{Emitter, Manager};
use tauri_plugin_global_shortcut::GlobalShortcutExt;

/// Carries the whole list, each time it changes.
const REFUSED_EVENT: &str = "global-shortcuts://refused";
/// How the plugin begins the error for a shortcut that another program has.
const TAKEN: &str = "HotKey already registered";

/// Ends all desktop control at once. Not configurable, unlike the others.
///
/// Windows keeps Ctrl+Shift+Esc for the Task Manager and gives it to nobody.
pub const EMERGENCY_STOP: &str = if cfg!(windows) {
    "Control+Alt+Escape"
} else {
    "CommandOrControl+Shift+Escape"
};

/// What a shortcut of the app does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Purpose {
    EmergencyStop,
    Companion,
    CommandPalette,
    Dictation,
}

/// A shortcut that the app asked for and did not get.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Refusal {
    purpose: Purpose,
    keys: String,
    /// Another program has it, so `reason` says nothing more.
    taken: bool,
    reason: String,
}

#[derive(Default)]
pub struct RefusedShortcuts(Mutex<Vec<Refusal>>);

impl RefusedShortcuts {
    fn lock(&self) -> MutexGuard<'_, Vec<Refusal>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn list(&self) -> Vec<Refusal> {
        self.lock().clone()
    }

    /// Keeps what the system answered. Returns whether that is news.
    fn note(&self, purpose: Purpose, keys: &str, answer: Result<(), String>) -> bool {
        let refusal = answer.err().map(|reason| Refusal {
            purpose,
            keys: keys.to_string(),
            taken: reason.starts_with(TAKEN),
            reason,
        });
        let mut refused = self.lock();
        if refused.iter().find(|known| known.purpose == purpose) == refusal.as_ref() {
            return false;
        }
        refused.retain(|known| known.purpose != purpose);
        refused.extend(refusal);
        true
    }
}

fn note(app: &tauri::AppHandle, purpose: Purpose, keys: &str, answer: Result<(), String>) {
    let refused = app.state::<RefusedShortcuts>();
    let reason = answer.clone().err();
    // The windows ask again and again, so what is not news is not logged either.
    if !refused.note(purpose, keys, answer) {
        return;
    }
    if let Some(reason) = reason {
        eprintln!("{purpose:?} shortcut {keys}: {reason}");
    }
    let _ = app.emit(REFUSED_EVENT, refused.list());
}

/// Asks for the shortcuts of the companion, the command palette and the emergency
/// stop. Dictation has its own switch and is in `dictate_anywhere::register`.
pub fn reserve_at_startup(app: &tauri::AppHandle) {
    reserve(app, Purpose::EmergencyStop, EMERGENCY_STOP);
    for (purpose, configured) in [
        (
            Purpose::Companion,
            app.state::<crate::m7_companion::M7CompanionState>()
                .overlay_shortcut(),
        ),
        (
            Purpose::CommandPalette,
            app.state::<crate::command_palette::CommandPaletteState>()
                .shortcut(),
        ),
    ] {
        match configured {
            Ok(keys) => reserve(app, purpose, &keys),
            Err(error) => eprintln!("{purpose:?} shortcut: {error}"),
        }
    }
}

/// Asks for one shortcut, unless the app has it already.
pub fn reserve(app: &tauri::AppHandle, purpose: Purpose, keys: &str) {
    let shortcuts = app.global_shortcut();
    let answer = if shortcuts.is_registered(keys) {
        Ok(())
    } else {
        shortcuts.register(keys).map_err(|error| error.to_string())
    };
    note(app, purpose, keys, answer);
}

/// For a shortcut that was exchanged for one the app has, or turned off.
pub fn forget_refusal(app: &tauri::AppHandle, purpose: Purpose) {
    note(app, purpose, "", Ok(()));
}

/// The shortcuts the app does not have. Each is asked for once more, because the
/// other program may have ended since. Not `async`: like the commands that change a
/// shortcut it has to run on the main thread, or it could ask for the old one after.
#[tauri::command]
pub fn refused_shortcuts(app: tauri::AppHandle) -> Vec<Refusal> {
    for refusal in app.state::<RefusedShortcuts>().list() {
        reserve(&app, refusal.purpose, &refusal.keys);
    }
    app.state::<RefusedShortcuts>().list()
}

/// Gives a shortcut back. One that the app never got is not an error: it has to be
/// possible to choose another one because this one was taken.
pub fn release(
    app: &tauri::AppHandle,
    keys: &str,
) -> Result<(), tauri_plugin_global_shortcut::Error> {
    let shortcuts = app.global_shortcut();
    if shortcuts.is_registered(keys) {
        shortcuts.unregister(keys)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri_plugin_global_shortcut::Shortcut;

    #[test]
    fn the_emergency_stop_is_not_the_task_manager_of_windows() {
        let own: Shortcut = EMERGENCY_STOP.parse().unwrap();
        let task_manager: Shortcut = "Control+Shift+Escape".parse().unwrap();
        assert_eq!(own == task_manager, cfg!(target_os = "linux"));
    }

    #[test]
    fn a_refused_shortcut_is_known_until_the_system_gives_it() {
        let shortcuts = RefusedShortcuts::default();
        let taken = || Err(format!("{TAKEN}: HotKey {{ .. }}"));
        assert!(!shortcuts.note(Purpose::Companion, "Alt+A", Ok(())));
        assert!(shortcuts.note(Purpose::EmergencyStop, EMERGENCY_STOP, taken()));
        assert!(shortcuts.note(Purpose::CommandPalette, "Alt+B", Err("no display".into())));
        assert_eq!(
            serde_json::to_value(shortcuts.list()).unwrap(),
            serde_json::json!([
                {
                    "purpose": "emergencyStop",
                    "keys": EMERGENCY_STOP,
                    "taken": true,
                    "reason": "HotKey already registered: HotKey { .. }",
                },
                {
                    "purpose": "commandPalette",
                    "keys": "Alt+B",
                    "taken": false,
                    "reason": "no display",
                },
            ])
        );

        // Asked again: the same answer is no news, another one is.
        assert!(!shortcuts.note(Purpose::EmergencyStop, EMERGENCY_STOP, taken()));
        assert!(shortcuts.note(Purpose::EmergencyStop, EMERGENCY_STOP, Ok(())));
        assert!(shortcuts.note(Purpose::CommandPalette, "Alt+C", taken()));
        let left = shortcuts.list();
        assert_eq!(left.len(), 1);
        assert_eq!((left[0].keys.as_str(), left[0].taken), ("Alt+C", true));
    }

    /// A shortcut that the plugin is built with ends the app when another program
    /// has it.
    #[test]
    fn no_shortcut_can_keep_the_app_from_starting() {
        let source = include_str!("lib.rs");
        assert!(source.contains("tauri_plugin_global_shortcut::Builder::new()"));
        assert!(source.contains("global_keys::reserve_at_startup("));
        for ends_the_app in ["with_shortcut(", "with_shortcuts("] {
            assert!(!source.contains(ends_the_app), "{ends_the_app}");
        }
    }
}
