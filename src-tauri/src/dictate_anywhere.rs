//! Dictation into whatever app is in front.
//!
//! A key press opens a small window that listens. The next press (or letting go
//! of a key that was held) ends the recording, the words are recognized the same
//! way as everywhere else in the app, the window goes away, and the text is typed
//! where the cursor was. Nothing is kept: neither the sound nor the words.
//!
//! The window needs a microphone, and only a web view has one here, so this
//! module owns the state and the window follows it: every change is announced
//! with [`CHANGED_EVENT`], and the window asks for the state and acts on it.
//!
//! X11, macOS and Windows let an app reserve a key for the whole computer. Wayland
//! does not, so there the desktop's own settings bind a key to
//! `little-monkey --dictate`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

use crate::global_keys::Purpose;
use crate::m4_runtime::atomic_write_private;
use crate::m7_companion::M7CompanionState;

const CONFIG_FILE: &str = "dictate-anywhere-v1.json";
const DEFAULT_SHORTCUT: &str = "Alt+Shift+D";
pub const WINDOW: &str = "dictation";
const CHANGED_EVENT: &str = "dictate-anywhere://changed";

/// A key held at least this long is a "speak while I hold it".
const HELD: Duration = Duration::from_millis(600);
/// Longer than any recording; see `LONGEST_RECORDING_MS` in `DictationWindow.tsx`.
const GRANT_LIFETIME_MS: u64 = 10 * 60_000;
/// How long the desktop gets to give the focus back to the app that had it.
const FOCUS_RETURNS: Duration = Duration::from_millis(250);

const SIZE: (f64, f64) = (300.0, 56.0);
const SIZE_WITH_TEXT: (f64, f64) = (380.0, 190.0);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub enabled: bool,
    pub shortcut: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            shortcut: DEFAULT_SHORTCUT.to_string(),
        }
    }
}

impl Config {
    fn parsed(&self) -> Result<Shortcut, String> {
        self.shortcut
            .parse()
            .map_err(|error| format!("\"{}\" is not a key combination: {error}", self.shortcut))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Idle,
    /// The window records.
    Listening,
    /// The recording ends and is written down.
    Writing,
    /// The window shows text that could not be typed, or what went wrong.
    Showing,
}

/// What a key press, or letting go of the key, leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Start,
    Finish,
    Close,
    Nothing,
}

fn step_on_press(phase: Phase) -> Step {
    match phase {
        Phase::Idle => Step::Start,
        Phase::Listening => Step::Finish,
        Phase::Writing => Step::Nothing,
        Phase::Showing => Step::Close,
    }
}

fn step_on_release(phase: Phase, held: Option<Duration>) -> Step {
    match (phase, held) {
        (Phase::Listening, Some(held)) if held >= HELD => Step::Finish,
        _ => Step::Nothing,
    }
}

#[derive(Default)]
struct Current {
    phase: Phase,
    /// Counts the dictations, so that a late answer cannot act on a newer one.
    number: u64,
    grant_id: Option<String>,
    /// When the key went down that started this one, as long as it is down.
    pressed: Option<Instant>,
}

pub struct DictateAnywhereState {
    path: PathBuf,
    config: Mutex<Config>,
    current: Mutex<Current>,
}

impl DictateAnywhereState {
    /// A file that cannot be read turns the feature off rather than the app.
    pub fn production(app_data_dir: &Path) -> Self {
        let path = app_data_dir.join(CONFIG_FILE);
        let config = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Config>(&bytes).ok())
            .filter(|config| config.parsed().is_ok())
            .unwrap_or_default();
        Self {
            path,
            config: Mutex::new(config),
            current: Mutex::new(Current::default()),
        }
    }

    pub fn config(&self) -> Config {
        lock(&self.config).clone()
    }

    fn save(&self, config: Config) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&config).map_err(|error| error.to_string())?;
        atomic_write_private(&self.path, &bytes, true)?;
        *lock(&self.config) = config;
        Ok(())
    }

    /// Whether `shortcut` is the one that starts dictation.
    pub fn is_shortcut(&self, shortcut: &Shortcut) -> bool {
        let config = self.config();
        config.enabled && config.parsed().is_ok_and(|own| own == *shortcut)
    }
}

/// What is behind the lock stays usable after a panic: each is replaced whole.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

// ------------------------------------------------------------------ the keys

/// Reserves the key when the app starts. Another program may already have it,
/// which must not keep this one from starting.
pub fn register(app: &tauri::AppHandle) {
    let config = app.state::<DictateAnywhereState>().config();
    if !config.enabled {
        return;
    }
    crate::global_keys::reserve(app, Purpose::Dictation, &config.shortcut);
}

/// The desktop reports a held key again and again, so only the first press counts.
pub fn pressed(app: &tauri::AppHandle) {
    {
        let state = app.state::<DictateAnywhereState>();
        let mut current = lock(&state.current);
        if current.pressed.is_some() {
            return;
        }
        current.pressed = Some(Instant::now());
    }
    let app = app.clone();
    // Creating a window blocks inside a window procedure on Windows.
    std::thread::spawn(move || toggle(&app));
}

pub fn released(app: &tauri::AppHandle) {
    let state = app.state::<DictateAnywhereState>();
    let step = {
        let mut current = lock(&state.current);
        let held = current.pressed.take().map(|since| since.elapsed());
        step_on_release(current.phase, held)
    };
    if step == Step::Finish {
        finish(app);
    }
}

/// `little-monkey --dictate`: what the key does, for desktops that give no app a key.
pub fn asked_for_dictation(argv: &[String]) -> bool {
    argv.len() == 2 && argv[1] == "--dictate"
}

pub fn toggle(app: &tauri::AppHandle) {
    let state = app.state::<DictateAnywhereState>();
    if !state.config().enabled {
        return;
    }
    let step = step_on_press(lock(&state.current).phase);
    match step {
        Step::Start => {
            if let Err(error) = start(app) {
                eprintln!("dictation could not start: {error}");
                close(app);
            }
        }
        Step::Finish => finish(app),
        Step::Close => close(app),
        Step::Nothing => {}
    }
}

// ----------------------------------------------------------- one dictation

fn start(app: &tauri::AppHandle) -> Result<(), String> {
    // Two pairs of hands on one keyboard: the agent's keys would land in the text.
    if app
        .state::<crate::desktop_control::DesktopControlState>()
        .any_session_active()?
    {
        return Err("an agent is controlling the desktop".to_string());
    }
    let grant = app
        .state::<M7CompanionState>()
        .grant_microphone("dictation", GRANT_LIFETIME_MS)?;
    {
        let state = app.state::<DictateAnywhereState>();
        let mut current = lock(&state.current);
        current.phase = Phase::Listening;
        current.number += 1;
        current.grant_id = Some(grant.grant_id);
    }
    show(app, SIZE, false)?;
    announce(app);
    Ok(())
}

fn finish(app: &tauri::AppHandle) {
    {
        let state = app.state::<DictateAnywhereState>();
        let mut current = lock(&state.current);
        if current.phase != Phase::Listening {
            return;
        }
        current.phase = Phase::Writing;
    }
    announce(app);
}

/// Ends whatever goes on, without typing anything.
pub fn close(app: &tauri::AppHandle) {
    let grant = {
        let state = app.state::<DictateAnywhereState>();
        let mut current = lock(&state.current);
        current.phase = Phase::Idle;
        current.number += 1;
        current.grant_id.take()
    };
    if let Some(grant) = grant {
        let _ = app.state::<M7CompanionState>().revoke_grant(&grant);
    }
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.hide();
    }
    announce(app);
}

fn announce(app: &tauri::AppHandle) {
    let _ = app.emit_to(WINDOW, CHANGED_EVENT, ());
}

/// Shows the window at the bottom of the screen that has the pointer. It takes no
/// focus unless `focus` says so: the text belongs into the app that has it.
fn show(app: &tauri::AppHandle, size: (f64, f64), focus: bool) -> Result<(), String> {
    let failed = |error: tauri::Error| error.to_string();
    let window = match app.get_webview_window(WINDOW) {
        Some(window) => window,
        None => {
            let window = tauri::WebviewWindowBuilder::new(
                app,
                WINDOW,
                tauri::WebviewUrl::App("index.html?dictate=1".into()),
            )
            .title("Little Monkey Dictation")
            .inner_size(size.0, size.1)
            .always_on_top(true)
            .visible_on_all_workspaces(true)
            .decorations(false)
            .resizable(false)
            .skip_taskbar(true)
            .focused(false)
            .focusable(false)
            .visible(false)
            .build()
            .map_err(failed)?;
            crate::linux_microphone::allow(window.as_ref());
            window
        }
    };
    window.set_focusable(focus).map_err(failed)?;
    window
        .set_size(tauri::LogicalSize::new(size.0, size.1))
        .map_err(failed)?;
    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|at| app.monitor_from_point(at.x, at.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    if let Some(monitor) = monitor {
        let area = monitor.work_area();
        let scale = monitor.scale_factor();
        let x = f64::from(area.position.x) + (f64::from(area.size.width) - size.0 * scale) / 2.0;
        let y = f64::from(area.position.y) + f64::from(area.size.height) - (size.1 + 48.0) * scale;
        let _ = window.set_position(tauri::PhysicalPosition::new(x as i32, y as i32));
    }
    window.show().map_err(failed)?;
    if focus {
        let _ = window.set_focus();
    }
    Ok(())
}

/// One line, because in many apps Enter sends, and with a space at the end, so
/// that the next dictation does not stick to this one.
fn as_typed(text: &str) -> String {
    let mut words = text
        .split(|character: char| character.is_whitespace() || character.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if !words.is_empty() {
        words.push(' ');
    }
    words
}

// -------------------------------------------------------------- the commands

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    phase: Phase,
    number: u64,
}

#[tauri::command]
pub fn dictate_anywhere_view(state: tauri::State<'_, DictateAnywhereState>) -> View {
    let current = lock(&state.current);
    View {
        phase: current.phase,
        number: current.number,
    }
}

fn ensure_own_window(window: &tauri::Window) -> Result<(), String> {
    if window.label() == WINDOW {
        Ok(())
    } else {
        Err("Only the dictation window can do this".to_string())
    }
}

/// The button in the window, for whoever would rather click than press again.
#[tauri::command]
pub fn dictate_anywhere_finish(app: tauri::AppHandle, window: tauri::Window) -> Result<(), String> {
    ensure_own_window(&window)?;
    finish(&app);
    Ok(())
}

#[tauri::command]
pub fn dictate_anywhere_close(app: tauri::AppHandle, window: tauri::Window) -> Result<(), String> {
    ensure_own_window(&window)?;
    close(&app);
    Ok(())
}

/// Shows the window's message large enough to read, and lets it be clicked.
#[tauri::command]
pub fn dictate_anywhere_show(app: tauri::AppHandle, window: tauri::Window) -> Result<(), String> {
    ensure_own_window(&window)?;
    lock(&app.state::<DictateAnywhereState>().current).phase = Phase::Showing;
    show(&app, SIZE_WITH_TEXT, true)
}

/// What became of a recording.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
pub enum Written {
    Typed,
    /// Nobody spoke.
    Silence,
    /// Closed before it was written down.
    Closed,
    NotTyped {
        text: String,
        problem: String,
    },
}

/// Recognizes the recording of dictation `number` and types it where the cursor is.
#[tauri::command]
pub async fn dictate_anywhere_write(
    app: tauri::AppHandle,
    window: tauri::Window,
    number: u64,
    audio_base64: String,
    media_type: String,
) -> Result<Written, String> {
    ensure_own_window(&window)?;
    let is_current = || {
        let state = app.state::<DictateAnywhereState>();
        let current = lock(&state.current);
        (current.number == number && current.phase == Phase::Writing)
            .then(|| current.grant_id.clone())
            .flatten()
    };
    let Some(grant_id) = is_current() else {
        return Ok(Written::Closed);
    };
    let heard = app
        .state::<M7CompanionState>()
        .transcribe_and_forget(
            &grant_id,
            &format!("dictation-{}", uuid::Uuid::new_v4()),
            &audio_base64,
            &media_type,
            None,
        )
        .await?;
    let text = as_typed(&heard);
    if is_current().is_none() {
        return Ok(Written::Closed);
    }
    if text.is_empty() {
        return Ok(Written::Silence);
    }

    window.hide().map_err(|error| error.to_string())?;
    let typing = app.clone();
    let typed = tokio::task::spawn_blocking(move || {
        std::thread::sleep(FOCUS_RETURNS);
        typing
            .state::<crate::desktop_control::DesktopControlState>()
            .type_for_user(&text)
            .map_err(|problem| (text, problem))
    })
    .await
    .map_err(|error| error.to_string())?;
    match typed {
        Ok(()) => {
            close(&app);
            Ok(Written::Typed)
        }
        Err((text, problem)) => Ok(Written::NotTyped {
            text: text.trim_end().to_string(),
            problem,
        }),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(flatten)]
    config: Config,
    /// This desktop gives no app a key, so the user has to bind `command`.
    needs_command: bool,
    command: String,
}

fn settings(state: &DictateAnywhereState) -> Settings {
    Settings {
        config: state.config(),
        needs_command: crate::desktop_control::on_wayland(),
        command: "little-monkey --dictate".to_string(),
    }
}

#[tauri::command]
pub fn dictate_anywhere_settings(state: tauri::State<'_, DictateAnywhereState>) -> Settings {
    settings(&state)
}

#[tauri::command]
pub fn dictate_anywhere_save(
    app: tauri::AppHandle,
    window: tauri::Window,
    state: tauri::State<'_, DictateAnywhereState>,
    config: Config,
) -> Result<Settings, String> {
    if window.label() != "main" {
        return Err("Dictation can only be set up in the main window".to_string());
    }
    let next = config.parsed()?;
    let before = state.config();
    let reserved = before.enabled.then(|| before.parsed()).transpose()?;
    let wanted = config.enabled.then_some(next);
    let keys = app.global_shortcut();
    if wanted != reserved {
        if let Some(wanted) = wanted {
            keys.register(wanted)
                .map_err(|error| format!("{} could not be reserved: {error}", config.shortcut))?;
        }
    }
    if let Err(error) = state.save(config) {
        if let Some(wanted) = wanted.filter(|_| wanted != reserved) {
            let _ = keys.unregister(wanted);
        }
        return Err(error);
    }
    if wanted != reserved {
        crate::global_keys::forget_refusal(&app, Purpose::Dictation);
        if let Some(reserved) = reserved {
            let _ = keys.unregister(reserved);
        }
    }
    if wanted.is_none() {
        close(&app);
    }
    Ok(settings(&state))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_starts_and_the_next_one_ends_it() {
        assert_eq!(step_on_press(Phase::Idle), Step::Start);
        assert_eq!(step_on_press(Phase::Listening), Step::Finish);
        assert_eq!(step_on_press(Phase::Writing), Step::Nothing);
        assert_eq!(step_on_press(Phase::Showing), Step::Close);
    }

    #[test]
    fn letting_go_ends_it_only_after_holding_the_key() {
        let after = |ms| Some(Duration::from_millis(ms));
        assert_eq!(step_on_release(Phase::Listening, after(80)), Step::Nothing);
        assert_eq!(step_on_release(Phase::Listening, after(1500)), Step::Finish);
        assert_eq!(step_on_release(Phase::Listening, None), Step::Nothing);
        assert_eq!(step_on_release(Phase::Showing, after(1500)), Step::Nothing);
    }

    #[test]
    fn what_is_typed_never_presses_enter() {
        assert_eq!(
            as_typed(" Hello there.\n\nHow are\tyou? "),
            "Hello there. How are you? "
        );
        assert_eq!(as_typed("a\u{1b}[31mb\u{7f}"), "a [31mb ");
        assert_eq!(as_typed(" \n "), "");
        assert_eq!(as_typed("Grüße, 你好"), "Grüße, 你好 ");
    }

    #[test]
    fn settings_are_kept_and_a_broken_file_turns_it_off() {
        let root = std::env::temp_dir().join(format!("lm-dictate-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let state = DictateAnywhereState::production(&root);
        assert_eq!(state.config(), Config::default());
        assert!(!state.config().enabled);
        let own: Shortcut = "Alt+Shift+D".parse().unwrap();
        assert!(!state.is_shortcut(&own));

        state
            .save(Config {
                enabled: true,
                shortcut: "CommandOrControl+Alt+M".to_string(),
            })
            .unwrap();
        let again = DictateAnywhereState::production(&root);
        assert!(again.config().enabled);
        assert!(again.is_shortcut(&"CommandOrControl+Alt+M".parse().unwrap()));
        assert!(!again.is_shortcut(&own));

        for broken in ["{", r#"{"enabled":true,"shortcut":"nonsense"}"#] {
            fs::write(root.join(CONFIG_FILE), broken).unwrap();
            assert_eq!(
                DictateAnywhereState::production(&root).config(),
                Config::default()
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn only_the_exact_argument_asks_for_it() {
        let argv = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        assert!(asked_for_dictation(&argv(&["little-monkey", "--dictate"])));
        assert!(!asked_for_dictation(&argv(&["little-monkey"])));
        assert!(!asked_for_dictation(&argv(&[
            "little-monkey",
            "--dictate",
            "x"
        ])));
    }
}
