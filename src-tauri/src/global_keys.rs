//! Reserving the shortcuts that work while another program has the focus.
//!
//! Windows and X11 give a shortcut to one program only, and which one is not ours
//! to decide. `tauri_plugin_global_shortcut::Builder::with_shortcut` returns the
//! refusal as an error of the plugin, and that ends the app before it has a window.
//! So the plugin is built without any, and each is asked for here, where a refusal
//! costs that one shortcut.
use tauri::Manager;
use tauri_plugin_global_shortcut::GlobalShortcutExt;

/// Ends all desktop control at once. Not configurable, unlike the others.
///
/// Windows keeps Ctrl+Shift+Esc for the Task Manager and gives it to nobody.
pub const EMERGENCY_STOP: &str = if cfg!(windows) {
    "Control+Alt+Escape"
} else {
    "CommandOrControl+Shift+Escape"
};

/// Asks for the shortcuts of the companion, the command palette and the emergency
/// stop. Dictation has its own switch and is in `dictate_anywhere::register`.
pub fn reserve_at_startup(app: &tauri::AppHandle) {
    reserve(app, "emergency stop", EMERGENCY_STOP);
    for (what, configured) in [
        (
            "companion",
            app.state::<crate::m7_companion::M7CompanionState>()
                .overlay_shortcut(),
        ),
        (
            "command palette",
            app.state::<crate::command_palette::CommandPaletteState>()
                .shortcut(),
        ),
    ] {
        match configured {
            Ok(keys) => reserve(app, what, &keys),
            Err(error) => eprintln!("{what} shortcut: {error}"),
        }
    }
}

/// Asks for one shortcut, unless the app has it already.
pub fn reserve(app: &tauri::AppHandle, what: &str, keys: &str) {
    let shortcuts = app.global_shortcut();
    if shortcuts.is_registered(keys) {
        return;
    }
    if let Err(error) = shortcuts.register(keys) {
        eprintln!("{what} shortcut {keys}: {error}");
    }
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
