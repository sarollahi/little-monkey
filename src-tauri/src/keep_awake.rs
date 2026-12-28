//! The "Keep this computer awake" setting: when to hold a [`SleepBlocker`].
//!
//! The decision is made here rather than in the webview because a hidden
//! window's timers are throttled, and because "is anything working" already has
//! one answer on this side: the process table, which also lists the runs of the
//! background service.
//!
//! The setting lives and dies with the app. A run that the background service
//! starts while the app is closed does not hold the computer awake.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::Manager;
use tokio::sync::Notify;

use crate::process_table::{
    ProcessFilter, ProcessKind, ProcessState, ProcessTable, ProcessTableError,
};
use crate::profiles::ProfileScopedPaths;
use crate::sleep_blocker::SleepBlocker;
use crate::AppState;

const SETTINGS_FILE: &str = "keep-awake.json";

/// How often the process table is looked at. The shortest idle-sleep timers are
/// a minute or more, so nothing is gained by looking faster.
const CHECK_INTERVAL: Duration = Duration::from_secs(10);

/// Shown by system tools that list what keeps the computer awake.
const REASON: &str = "Little Monkey is working";

/// What counts as work.
///
/// Left out on purpose: a background shell and a browser session stay open for
/// as long as someone wants them (a dev server, usually), and a remote run uses
/// another machine.
const WORKING_KINDS: [ProcessKind; 11] = [
    ProcessKind::ChatTurn,
    ProcessKind::DaemonJob,
    ProcessKind::Subagent,
    ProcessKind::CrewMember,
    ProcessKind::WorkflowRun,
    ProcessKind::WorkflowNode,
    ProcessKind::ForegroundShell,
    ProcessKind::SideTask,
    ProcessKind::VerifyCommand,
    ProcessKind::HookCommand,
    ProcessKind::SandboxRun,
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeepAwakeMode {
    #[default]
    Off,
    WhileWorking,
    Always,
}

#[derive(Debug, Serialize, Deserialize)]
struct Settings {
    mode: KeepAwakeMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeepAwakeStatus {
    pub mode: KeepAwakeMode,
    /// Whether the computer is being kept awake at this moment.
    pub active: bool,
    /// Why it is not, when the mode asks for it.
    pub error: Option<String>,
}

#[derive(Default)]
struct Held {
    blocker: Option<SleepBlocker>,
    error: Option<String>,
}

#[derive(Default)]
pub struct KeepAwakeState {
    mode: Mutex<KeepAwakeMode>,
    /// An async lock, held across the whole of [`reconcile`], so that the timer
    /// and a change of the setting never act on the blocker at the same time.
    held: tokio::sync::Mutex<Held>,
    changed: Notify,
}

impl KeepAwakeState {
    fn mode(&self) -> KeepAwakeMode {
        *self
            .mode
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn set_mode(&self, mode: KeepAwakeMode) {
        *self
            .mode
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = mode;
        self.changed.notify_one();
    }
}

/// A missing or unreadable file means the default. Not worth an error at
/// startup: the setting shows as off and can be chosen again.
fn load_mode(dir: &Path) -> KeepAwakeMode {
    std::fs::read(dir.join(SETTINGS_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Settings>(&bytes).ok())
        .map(|settings| settings.mode)
        .unwrap_or_default()
}

fn save_mode(dir: &Path, mode: KeepAwakeMode) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("Could not save the setting: {error}");
    let bytes = serde_json::to_vec_pretty(&Settings { mode }).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(dir).map_err(failed)?;
    // Written beside the target and moved over it, so an interrupted write
    // cannot leave half a file.
    let staged = dir.join(format!("{SETTINGS_FILE}.tmp"));
    std::fs::write(&staged, bytes).map_err(failed)?;
    std::fs::rename(&staged, dir.join(SETTINGS_FILE)).map_err(failed)
}

/// Only `Running` counts. An admitted process has not started, and a suspended
/// one was stopped by someone who may well want the computer to sleep.
fn anything_working(table: &ProcessTable<'_>) -> Result<bool, ProcessTableError> {
    let live = table.list(&ProcessFilter {
        kinds: WORKING_KINDS.to_vec(),
        live_only: true,
        ..ProcessFilter::default()
    })?;
    Ok(live
        .iter()
        .any(|record| record.state == ProcessState::Running))
}

/// Not in the process table: a run of the trainer belongs to no chat or agent.
fn training(app: &tauri::AppHandle) -> bool {
    app.state::<Arc<crate::lora_training::LoraTrainingState>>()
        .is_running()
}

async fn should_be_awake(app: &tauri::AppHandle, mode: KeepAwakeMode) -> Result<bool, String> {
    match mode {
        KeepAwakeMode::Off => Ok(false),
        KeepAwakeMode::Always => Ok(true),
        KeepAwakeMode::WhileWorking if training(app) => Ok(true),
        KeepAwakeMode::WhileWorking => {
            let app = app.clone();
            // The ledger is behind a blocking lock and reads from disk.
            tauri::async_runtime::spawn_blocking(move || {
                let state = app.state::<AppState>();
                crate::process_commands::with_process_table(&app, state.inner(), anything_working)
            })
            .await
            .map_err(|error| error.to_string())?
        }
    }
}

/// Brings the held request in line with the setting and the running work.
async fn reconcile(app: &tauri::AppHandle, state: &KeepAwakeState) -> KeepAwakeStatus {
    let mut held = state.held.lock().await;
    // Read under the lock, so that a change made while this waited is seen.
    let mode = state.mode();

    // A request the system has dropped is no longer worth holding on to.
    let lost = match held.blocker.as_mut() {
        Some(blocker) => !blocker.is_held().await,
        None => false,
    };
    if lost {
        held.blocker = None;
    }

    match should_be_awake(app, mode).await {
        Ok(true) if held.blocker.is_none() => match SleepBlocker::acquire(REASON).await {
            Ok(blocker) => {
                held.blocker = Some(blocker);
                held.error = None;
            }
            Err(error) => held.error = Some(error),
        },
        Ok(true) => held.error = None,
        Ok(false) => {
            held.error = None;
            if let Some(blocker) = held.blocker.take() {
                blocker.release().await;
            }
        }
        // Not knowing whether something runs is no reason to let the computer
        // sleep in the middle of it, so a held request stays.
        Err(error) => held.error = Some(error),
    }

    KeepAwakeStatus {
        mode,
        active: held.blocker.is_some(),
        error: held.error.clone(),
    }
}

/// Loads the setting and follows it until the app exits. Called once, from
/// `run()`'s setup.
pub fn start(app: tauri::AppHandle) {
    if let Ok(dir) = app.profile_data_dir() {
        app.state::<KeepAwakeState>().set_mode(load_mode(&dir));
    }
    tauri::async_runtime::spawn(async move {
        let state = app.state::<KeepAwakeState>();
        loop {
            let status = reconcile(&app, state.inner()).await;
            if status.mode == KeepAwakeMode::Off {
                // Nothing can change until the setting does.
                state.changed.notified().await;
            } else {
                let _ = tokio::time::timeout(CHECK_INTERVAL, state.changed.notified()).await;
            }
        }
    });
}

#[tauri::command]
pub async fn keep_awake_status(
    app: tauri::AppHandle,
    state: tauri::State<'_, KeepAwakeState>,
) -> Result<KeepAwakeStatus, String> {
    Ok(reconcile(&app, state.inner()).await)
}

#[tauri::command]
pub async fn keep_awake_set_mode(
    app: tauri::AppHandle,
    state: tauri::State<'_, KeepAwakeState>,
    mode: KeepAwakeMode,
) -> Result<KeepAwakeStatus, String> {
    let dir = app
        .profile_data_dir()
        .map_err(|error| format!("Failed to resolve app data dir: {error}"))?;
    save_mode(&dir, mode)?;
    state.set_mode(mode);
    Ok(reconcile(&app, state.inner()).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process_table::{AdmitProcess, ProcessExit};
    use crate::run_ledger::RunLedger;

    const T0: i64 = 1_800_000_000_000;

    fn temp_dir() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("little-monkey-keep-awake-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn the_setting_survives_a_restart() {
        let dir = temp_dir();
        for mode in [
            KeepAwakeMode::Always,
            KeepAwakeMode::WhileWorking,
            KeepAwakeMode::Off,
        ] {
            save_mode(&dir, mode).expect("the setting saves");
            assert_eq!(load_mode(&dir), mode);
        }
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_missing_or_unreadable_setting_is_off() {
        let dir = temp_dir();
        assert_eq!(load_mode(&dir), KeepAwakeMode::Off);

        std::fs::create_dir_all(&dir).expect("create");
        for content in ["", "{", r#"{"mode":"sometimes"}"#] {
            std::fs::write(dir.join(SETTINGS_FILE), content).expect("write");
            assert_eq!(load_mode(&dir), KeepAwakeMode::Off, "content: {content:?}");
        }
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn modes_are_spelled_the_way_the_frontend_sends_them() {
        for (mode, text) in [
            (KeepAwakeMode::Off, "\"off\""),
            (KeepAwakeMode::WhileWorking, "\"whileWorking\""),
            (KeepAwakeMode::Always, "\"always\""),
        ] {
            assert_eq!(serde_json::to_string(&mode).expect("serializes"), text);
        }
    }

    #[test]
    fn only_running_work_keeps_the_computer_awake() {
        let ledger = RunLedger::open_in_memory().expect("in-memory ledger opens");
        let table = ProcessTable::new(ledger.connection());
        let run = |kind: ProcessKind, id: &str| {
            let record = table
                .admit(&AdmitProcess::new(kind, id), T0)
                .expect("admit succeeds");
            table
                .transition(&record.process_id, ProcessState::Running, None, T0 + 1)
                .expect("the process starts");
            record.process_id
        };

        assert!(!anything_working(&table).expect("lists"));

        // Neither of these is work, however long it runs.
        run(ProcessKind::BackgroundShell, "dev-server");
        run(ProcessKind::BrowserSession, "tab");
        assert!(!anything_working(&table).expect("lists"));

        // Queued is not running.
        table
            .admit(&AdmitProcess::new(ProcessKind::DaemonJob, "queued"), T0)
            .expect("admit succeeds");
        assert!(!anything_working(&table).expect("lists"));

        let turn = run(ProcessKind::ChatTurn, "turn");
        assert!(anything_working(&table).expect("lists"));

        table
            .transition(
                &turn,
                ProcessState::Exited,
                Some(ProcessExit::succeeded()),
                T0 + 2,
            )
            .expect("the turn ends");
        assert!(!anything_working(&table).expect("lists"));
    }
}
