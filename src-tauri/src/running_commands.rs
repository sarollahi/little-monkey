//! The commands that the app runs and waits for, and their end when the app is closed:
//! verification, shell commands of an agent, runs in a disposable copy, hooks, the runs of
//! the Tests panel, and the shell steps of workflows.
//!
//! The app holds their time limits and is the only reader of their output. One that went
//! on without it would have neither until the next start of the app finds it.
//!
//! Commands that are meant to go on belong to the resident runner. It is a program of its
//! own with its own [`crate::AppState`], so nothing here reaches them. Nor the steps of
//! `monkey workflow`, which has a list of its own and ends them when a signal ends it.

use std::future::Future;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio_util::sync::CancellationToken;

/// How long the app waits for its commands to end when it is closed.
const QUIT_LIMIT: Duration = Duration::from_secs(5);

/// Why a command ended, for its row in the process table.
pub const APP_CLOSED: &str = "The app was closed while this was running";

/// The same for a command of `monkey workflow`.
const MONKEY_ENDED: &str = "monkey was ended while this was running";

pub struct RunningCommands {
    why_ended: &'static str,
    count: Mutex<usize>,
    ended: Condvar,
    app_quits: CancellationToken,
}

impl Default for RunningCommands {
    fn default() -> Self {
        Self {
            why_ended: APP_CLOSED,
            count: Mutex::default(),
            ended: Condvar::new(),
            app_quits: CancellationToken::new(),
        }
    }
}

impl RunningCommands {
    /// The list of a command-line program, which ends by a signal and not by being closed.
    pub fn of_monkey() -> Self {
        Self {
            why_ended: MONKEY_ENDED,
            ..Self::default()
        }
    }

    fn count(&self) -> MutexGuard<'_, usize> {
        self.count.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a command in, before it is started. Never returns while the app quits, so
    /// none is started then.
    pub async fn begin(&self) -> RunningCommand<'_> {
        {
            let mut count = self.count();
            if !self.app_quits.is_cancelled() {
                *count += 1;
                return RunningCommand { commands: self };
            }
        }
        std::future::pending().await
    }

    /// Ends every command because the app quits, and returns at once, so that the rest of
    /// the app can end meanwhile.
    pub fn end_all_for_quit(&self) {
        // Held, so that no command begins in between.
        let _count = self.count();
        self.app_quits.cancel();
    }

    /// Waits until what [`Self::end_all_for_quit`] ended is gone. On Windows, a process may
    /// take a moment longer: the system ends a job without waiting for it.
    pub fn wait_for_all_to_end(&self) {
        let _ = self
            .ended
            .wait_timeout_while(self.count(), QUIT_LIMIT, |count| *count > 0);
    }
}

/// One command, from before its start until its processes are gone.
pub struct RunningCommand<'a> {
    commands: &'a RunningCommands,
}

impl RunningCommand<'_> {
    /// Why the command ends when the app quits, for its row in the process table.
    pub fn why_ended(&self) -> &'static str {
        self.commands.why_ended
    }

    /// Returns when the app quits. The command then has to end its processes.
    pub async fn app_quits(&self) {
        self.commands.app_quits.cancelled().await;
    }

    /// What `work` returns, or nothing when the app quits first. Then the processes of the
    /// command are still there, and the caller ends them.
    pub async fn until_app_quits<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        tokio::select! {
            done = work => Some(done),
            _ = self.app_quits() => None,
        }
    }

    /// The last step before the caller gets its answer. While the app quits there is none:
    /// the caller would save that a check failed, although it was only ended. Without an
    /// answer its work stays interrupted, and the next start treats it like that.
    pub async fn finish(self) {
        let commands = self.commands;
        drop(self);
        if commands.app_quits.is_cancelled() {
            std::future::pending().await
        }
    }
}

impl Drop for RunningCommand<'_> {
    fn drop(&mut self) {
        *self.commands.count() -= 1;
        self.commands.ended.notify_all();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::process_table::{ExitStatus, ProcessRecord};
    use crate::process_tree::{self, ProcessIdentity};
    use std::time::Instant;

    /// Two long programs and the shell that waits for them, for `sh` or `cmd`.
    pub(crate) fn command_with_children() -> String {
        if cfg!(windows) {
            crate::verify::tests::long_running_command()
        } else {
            "sleep 30 & sleep 30; echo over".to_string()
        }
    }

    /// Closes the app while `command` runs, and checks that everything it started ends
    /// and that its caller gets no answer. Needs a test with more than one thread.
    pub(crate) async fn check_that_closing_the_app_ends(
        commands: &RunningCommands,
        command: tokio::task::JoinHandle<()>,
        row: impl Fn() -> Option<ProcessRecord>,
    ) {
        let begun = Instant::now();
        let mut started: Vec<ProcessIdentity> = Vec::new();
        // The shell and at least one program of it. Windows also lists the window of a
        // console program as its child.
        while started.len() < 2 {
            assert!(
                begun.elapsed() < Duration::from_secs(20),
                "the command did not start its programs: {started:?}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
            let Some(pid) = row().and_then(|row| row.native_pid) else {
                continue;
            };
            let nodes = process_tree::snapshot().unwrap();
            started = process_tree::owned_identities(&nodes, u32::try_from(pid).unwrap());
            started.retain(|process| {
                process_tree::process_image_path(process.pid)
                    .is_some_and(|path| !path.to_lowercase().ends_with("conhost.exe"))
            });
        }

        let closed = Instant::now();
        commands.end_all_for_quit();
        tokio::task::block_in_place(|| commands.wait_for_all_to_end());
        assert!(closed.elapsed() < QUIT_LIMIT, "it did not end by itself");
        // Windows ends the processes of a job without waiting until they are gone. One that
        // escaped runs for much longer than this.
        let patience = Duration::from_secs(if cfg!(windows) { 5 } else { 0 });
        let asked = Instant::now();
        loop {
            let left: Vec<_> = started.iter().filter(|one| one.is_running()).collect();
            if left.is_empty() {
                break;
            }
            assert!(
                asked.elapsed() < patience,
                "still running: {left:?} of {started:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let exit = row().unwrap().exit.expect("the row is closed");
        assert_eq!(exit.status, ExitStatus::Cancelled);
        assert_eq!(exit.reason.as_deref(), Some(APP_CLOSED));
        let answer = tokio::time::timeout(Duration::from_millis(300), command).await;
        assert!(answer.is_err(), "the caller got an answer");
    }

    #[tokio::test]
    async fn no_command_begins_while_the_app_quits() {
        let commands = RunningCommands::default();
        commands.end_all_for_quit();
        let begun = tokio::time::timeout(Duration::from_millis(100), commands.begin()).await;
        assert!(begun.is_err());
        let asked = Instant::now();
        commands.wait_for_all_to_end();
        assert!(asked.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test]
    async fn a_command_that_ends_by_itself_gives_its_answer() {
        let commands = RunningCommands::default();
        let running = commands.begin().await;
        assert_eq!(running.until_app_quits(async { 7 }).await, Some(7));
        running.finish().await;
        assert_eq!(*commands.count(), 0);
    }

    #[test]
    fn the_quit_handler_ends_the_commands() {
        let app = include_str!("lib.rs");
        let quit = app
            .split("if let tauri::RunEvent::Exit = event {")
            .nth(1)
            .unwrap();
        let quit = &quit[..quit.find("#[cfg(test)]").unwrap()];
        let quit: String = quit.split_whitespace().collect();
        let at = |call: &str| quit.find(call).unwrap_or_else(|| panic!("no {call}"));
        assert!(at("running_commands.end_all_for_quit();") < at("block_on("));
        assert!(at("block_on(") < at("running_commands.wait_for_all_to_end();"));
    }
}
