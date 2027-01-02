//! Background shell commands started by a turn in the resident runner.
//!
//! `background_shell.rs` keeps the commands of the desktop's own loop: the app
//! holds the child, so it lives as long as the app. A turn in the runner is a
//! process of its own that exits with the answer, and a dev server it started
//! has to stay. So each command here gets a supervisor, a small `monkey-cli`
//! process in a process group of its own, which holds the child and the
//! containment until the command ends or somebody stops it.
//!
//! The runner, the app and the supervisor share no memory. What they share is
//! one private directory per command, below the profile's data directory:
//!
//! - `task.json`: what runs, and how it ended. Written by the supervisor only,
//!   except before it starts and after it died.
//! - `output.log`: the end of the output, bounded like the desktop's. Its first
//!   line counts the bytes that were dropped from the front.
//! - `cursor`: how much of the output the model has read.
//! - `stop`: exists once somebody asked for the command to end.
//!
//! The command runs in the same confinement and under the same limits as every
//! other agent shell, except that one started to do so may accept network
//! connections, and has a row in the process table. Finished commands and
//! their output are deleted after a day, or when the panel is cleared.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::background_shell::{BackgroundShellStatus, BackgroundShellView, MAX_OUTPUT_BYTES};
use crate::bounded_execution::{cli_projector, BoundedExecution};
use crate::process_table::{
    ExitStatus, LedgerSignalSource, ProcessExit, ProcessKind, ProcessLimits, ProcessState,
    SignalSource,
};
use crate::process_tree::ProcessIdentity;
use crate::resource_control::{ResourceCheck, ResourceSample};

const DIRECTORY: &str = "runner-shells";
const TASK_FILE: &str = "task.json";
const OUTPUT_FILE: &str = "output.log";
const CURSOR_FILE: &str = "cursor";
const STOP_FILE: &str = "stop";
/// The hidden `monkey-cli` command that runs [`supervise`].
pub const SUPERVISOR_COMMAND: &str = "background-shell";

const POLL_INTERVAL: Duration = Duration::from_millis(100);
/// Usage is written, and the process table's signals are read, once a second.
const LEDGER_TICKS: u32 = 10;
/// Measuring reads the whole process table. That is too much for every tick of a
/// server that runs all day, so it happens as often as for any other command: see
/// [`crate::resource_control::SAMPLE_INTERVAL`].
const SAMPLE_TICKS: u32 = 5;
/// The first start in a project opens it and the tools to the command. On Windows
/// that goes through every file, and to stop halfway would leave some closed.
const START_TIMEOUT: Duration = Duration::from_secs(if cfg!(windows) { 600 } else { 15 });
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the output pipes may stay open after the command's tree is gone.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_RUNNING: usize = 16;
const KEEP_FINISHED_MS: u64 = 24 * 60 * 60 * 1_000;
/// Digits of the dropped-bytes count that starts the output file.
const HEADER_DIGITS: usize = 20;
const HEADER_BYTES: usize = HEADER_DIGITS + 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunnerShell {
    pub id: String,
    pub command: String,
    pub cwd: PathBuf,
    pub workspace_root: PathBuf,
    /// It may accept network connections, but not make any. On Windows see
    /// [`crate::workspace_shell::spawn_listening`].
    #[serde(default)]
    pub listens: bool,
    pub status: BackgroundShellStatus,
    pub exit_code: Option<i32>,
    /// Why it ended, where the exit code does not say it.
    pub reason: Option<String>,
    pub started_at_ms: u64,
    pub finished_at_ms: Option<u64>,
    /// The supervisor, once the command really runs.
    supervisor_pid: Option<u32>,
    supervisor_start_time: Option<u64>,
    /// The process that the command must not outlive, if there is one.
    #[serde(default)]
    ends_with: Option<ProcessIdentity>,
}

impl RunnerShell {
    pub fn is_running(&self) -> bool {
        self.status == BackgroundShellStatus::Running
    }

    fn finish(&mut self, status: BackgroundShellStatus, reason: Option<String>) {
        self.status = status;
        self.reason = reason;
        self.finished_at_ms = Some(now_ms());
    }

    fn supervisor_is_alive(&self) -> bool {
        match (self.supervisor_pid, self.supervisor_start_time) {
            (Some(pid), Some(start_time)) => ProcessIdentity { pid, start_time }.is_running(),
            _ => false,
        }
    }
}

/// Part of a command's output. Positions count from its very first byte, so
/// they stay valid when the front is dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    pub text: String,
    /// Bytes before `text` that are gone for good.
    pub missed: bool,
    pub end: u64,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// An id is a directory name that a model may supply, so only the exact shape
/// [`start`] makes is one.
fn task_directory(data_dir: &Path, id: &str) -> Result<PathBuf, String> {
    id.strip_prefix(ProcessKind::BackgroundShell.tag())
        .and_then(|rest| rest.strip_prefix('-'))
        .filter(|rest| rest.len() == 36 && uuid::Uuid::parse_str(rest).is_ok())
        .map(|_| data_dir.join(DIRECTORY).join(id))
        .ok_or_else(|| format!("No background command with id '{id}'"))
}

fn read_task(directory: &Path) -> Result<RunnerShell, String> {
    let bytes = fs::read(directory.join(TASK_FILE))
        .map_err(|error| format!("Failed to read a background command: {error}"))?;
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("Failed to read a background command: {error}"))
}

fn write_task(directory: &Path, task: &RunnerShell) -> Result<(), String> {
    let bytes = serde_json::to_vec(task).map_err(|error| error.to_string())?;
    crate::m4_runtime::atomic_write_private(&directory.join(TASK_FILE), &bytes, true)
}

fn header(dropped: u64) -> String {
    format!("{dropped:0width$}\n", width = HEADER_DIGITS)
}

/// The writing end of `output.log`, shared by the readers of both pipes.
struct OutputWriter {
    path: PathBuf,
    /// Closed while the file is replaced, which Windows asks for.
    file: Option<File>,
    kept: usize,
    dropped: u64,
}

impl OutputWriter {
    fn create(directory: &Path) -> Result<Self, String> {
        let path = directory.join(OUTPUT_FILE);
        crate::m4_runtime::atomic_write_private(&path, header(0).as_bytes(), true)?;
        let file = Self::open(&path)?;
        Ok(OutputWriter {
            path,
            file: Some(file),
            kept: 0,
            dropped: 0,
        })
    }

    fn open(path: &Path) -> Result<File, String> {
        OpenOptions::new()
            .append(true)
            .open(path)
            .map_err(|error| format!("Failed to open a background command's output: {error}"))
    }

    fn append(&mut self, bytes: &[u8]) -> Result<(), String> {
        if self.file.is_none() {
            self.file = Some(Self::open(&self.path)?);
        }
        if let Some(file) = &mut self.file {
            file.write_all(bytes).map_err(|error| {
                format!("Failed to keep a background command's output: {error}")
            })?;
        }
        self.kept += bytes.len();
        // Twice the bound before it is cut, so a chatty command does not cause a
        // rewrite for every line. The new file replaces the old one in one step,
        // so a reader never sees a count that belongs to other bytes.
        if self.kept > MAX_OUTPUT_BYTES * 2 {
            let all = fs::read(&self.path).map_err(|error| error.to_string())?;
            let body = all.get(HEADER_BYTES..).unwrap_or_default();
            let tail = &body[body.len().saturating_sub(MAX_OUTPUT_BYTES)..];
            let dropped = self.dropped + (body.len() - tail.len()) as u64;
            let mut next = header(dropped).into_bytes();
            next.extend_from_slice(tail);
            // If a reader is in the way, the next piece of output tries again.
            self.file = None;
            crate::m4_runtime::atomic_write_private(&self.path, &next, true)?;
            self.dropped = dropped;
            self.kept = tail.len();
        }
        Ok(())
    }
}

/// The retained output from position `from` on. `complete` says that no more
/// will come; until then, half a character at the end waits for the other half.
fn read_output(directory: &Path, from: u64, complete: bool) -> Result<Output, String> {
    let all = match fs::read(directory.join(OUTPUT_FILE)) {
        Ok(all) => all,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            return Err(format!(
                "Failed to read a background command's output: {error}"
            ))
        }
    };
    let body = all.get(HEADER_BYTES..).unwrap_or_default();
    let dropped = all
        .get(..HEADER_DIGITS)
        .and_then(|digits| std::str::from_utf8(digits).ok())
        .and_then(|digits| digits.parse::<u64>().ok())
        .unwrap_or(0);
    // The file may hold up to twice the bound.
    let first = dropped + body.len().saturating_sub(MAX_OUTPUT_BYTES) as u64;
    let end = dropped + body.len() as u64;
    let start = from.clamp(first, end);
    let mut bytes = &body[usize::try_from(start - dropped).unwrap_or(body.len())..];
    if !complete {
        bytes = &bytes[..bytes.len() - unfinished_character(bytes)];
    }
    if start > from {
        // Cut in the middle of the output, so perhaps in the middle of a character.
        let skip = bytes
            .iter()
            .take(3)
            .take_while(|byte| **byte & 0xC0 == 0x80)
            .count();
        bytes = &bytes[skip..];
    }
    let consumed = bytes.as_ptr() as usize - body.as_ptr() as usize + bytes.len();
    Ok(Output {
        text: String::from_utf8_lossy(bytes).into_owned(),
        missed: start > from,
        end: dropped + consumed as u64,
    })
}

/// How many bytes at the end start a character that is not complete yet.
fn unfinished_character(bytes: &[u8]) -> usize {
    match std::str::from_utf8(&bytes[bytes.len().saturating_sub(4)..]) {
        Ok(_) => 0,
        Err(_) => (1..=bytes.len().min(3))
            .find(|back| bytes[bytes.len() - back] >= 0xC0)
            .filter(|back| {
                let lead = bytes[bytes.len() - back];
                let length = if lead >= 0xF0 {
                    4
                } else if lead >= 0xE0 {
                    3
                } else {
                    2
                };
                *back < length
            })
            .unwrap_or(0),
    }
}

/// Starts `command` under a supervisor and returns once it runs.
///
/// `program` is the `monkey-cli` to supervise with. The caller has asked for
/// permission and resolved both directories. With `ends_with_caller` the command
/// is stopped once this process is gone, however that ended.
pub fn start(
    data_dir: &Path,
    program: &Path,
    command: &str,
    workspace_root: &Path,
    cwd: &Path,
    listens: bool,
    ends_with_caller: bool,
) -> Result<RunnerShell, String> {
    let ends_with = if ends_with_caller {
        let caller = ProcessIdentity::of(std::process::id());
        Some(caller.ok_or("this process could not be identified".to_string())?)
    } else {
        None
    };
    let running = list(data_dir)?
        .iter()
        .filter(|task| task.is_running())
        .count();
    if running >= MAX_RUNNING {
        return Err(format!(
            "Too many background commands are already running (limit {MAX_RUNNING}). Stop one with shell_kill first."
        ));
    }
    let task = RunnerShell {
        id: format!(
            "{}-{}",
            ProcessKind::BackgroundShell.tag(),
            uuid::Uuid::new_v4()
        ),
        command: command.to_string(),
        cwd: cwd.to_path_buf(),
        workspace_root: workspace_root.to_path_buf(),
        listens,
        status: BackgroundShellStatus::Running,
        exit_code: None,
        reason: None,
        started_at_ms: now_ms(),
        finished_at_ms: None,
        supervisor_pid: None,
        supervisor_start_time: None,
        ends_with,
    };
    let directory = task_directory(data_dir, &task.id)?;
    write_task(&directory, &task)?;

    let mut supervisor = Command::new(program);
    supervisor
        .arg(SUPERVISOR_COMMAND)
        .arg(&task.id)
        // What this turn may do is not the supervisor's to pass on.
        .env_remove("LITTLE_MONKEY_DAEMON_JOB_ID")
        .env_remove("LITTLE_MONKEY_DAEMON_REPOSITORY_POLICY_JSON")
        .env_remove("LITTLE_MONKEY_DAEMON_ALLOW_EXTERNAL_MUTATIONS")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Stopping the turn signals the turn's own group.
        supervisor.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        supervisor.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    let mut child = supervisor.spawn().map_err(|error| {
        let _ = fs::remove_dir_all(&directory);
        format!("Failed to start a background command: {error}")
    })?;

    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        let exited = child.try_wait().ok().flatten().is_some();
        let current = read_task(&directory)?;
        if current.supervisor_pid.is_some() || !current.is_running() {
            return match (&current.status, &current.reason) {
                (BackgroundShellStatus::Error, Some(reason))
                    if current.supervisor_pid.is_none() =>
                {
                    let reason = reason.clone();
                    let _ = fs::remove_dir_all(&directory);
                    Err(format!("Failed to start a background command: {reason}"))
                }
                _ => Ok(current),
            };
        }
        if exited || Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_dir_all(&directory);
            return Err("The background command did not start".to_string());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Runs one command to its end. The body of the hidden `monkey-cli` command.
pub fn supervise(data_dir: &Path, id: &str) -> Result<(), String> {
    let directory = task_directory(data_dir, id)?;
    let mut task = read_task(&directory)?;
    if let Err(error) = run(data_dir, &directory, &mut task) {
        task.finish(BackgroundShellStatus::Error, Some(error));
    }
    write_task(&directory, &task)
}

fn run(data_dir: &Path, directory: &Path, task: &mut RunnerShell) -> Result<(), String> {
    let kind = ProcessKind::BackgroundShell;
    let own = ProcessIdentity::of(std::process::id())
        .ok_or("this process could not be identified".to_string())?;
    let mut execution = BoundedExecution::admit_as(
        cli_projector()?,
        kind,
        task.id.clone(),
        Some(task.workspace_root.to_string_lossy().into_owned()),
        crate::workspace_shell::effective_shell_limits(kind, ProcessLimits::default())
            .to_process_limits(),
    )
    .map_err(|error| error.to_string())?;
    let output = Arc::new(Mutex::new(OutputWriter::create(directory)?));

    let spawn = if task.listens {
        crate::workspace_shell::spawn_listening
    } else {
        crate::workspace_shell::spawn_background
    };
    let crate::workspace_shell::BackgroundSpawn {
        mut child,
        mut controller,
        stdout,
        stderr,
    } = spawn(
        &task.workspace_root,
        &task.cwd,
        &task.command,
        ProcessLimits::default(),
    )
    .map_err(|error| format!("Failed to spawn shell: {error}"))?;
    execution.running(&controller);
    // Fail-closed, like the desktop: a tree that could not be found again after a
    // crash is not left running.
    if let Err(error) = controller.persist_ownership_to(execution.ownership_journal()) {
        let _ = child.kill();
        let _ = controller.terminate_tree();
        return Err(format!(
            "what this command owns could not be recorded: {error}"
        ));
    }
    let readers: Vec<_> = [stdout, stderr]
        .into_iter()
        .flatten()
        .map(|pipe| read_pipe(pipe, output.clone()))
        .collect();

    task.supervisor_pid = Some(own.pid);
    task.supervisor_start_time = Some(own.start_time);
    if let Err(error) = write_task(directory, task) {
        let _ = child.kill();
        let _ = controller.terminate_tree();
        return Err(error);
    }

    let signals = LedgerSignalSource::new(data_dir.join(crate::run_commands::DATABASE_FILE));
    let group = child.id();
    let mut last_sample: Option<ResourceSample> = None;
    let mut suspended = false;
    let mut ticks: u32 = 0;
    let exit = loop {
        let on_ledger_tick = ticks % LEDGER_TICKS == 0;
        let on_sample_tick = ticks % SAMPLE_TICKS == 0;
        ticks = ticks.wrapping_add(1);
        let intent = on_ledger_tick
            .then(|| signals.signal_intent(kind, &task.id))
            .flatten()
            .unwrap_or_default();
        if directory.join(STOP_FILE).exists() || intent.stop_requested || intent.kill_requested {
            task.finish(BackgroundShellStatus::Killed, None);
            break ProcessExit::cancelled("stopped");
        }
        if on_ledger_tick && task.ends_with.is_some_and(|caller| !caller.is_running()) {
            let reason = "what started this command has ended";
            task.finish(BackgroundShellStatus::Killed, Some(reason.to_string()));
            break ProcessExit::cancelled(reason);
        }
        if on_ledger_tick && intent.suspend_requested != suspended {
            let delivered = if suspended {
                crate::os_signal::resume_process_group(group)
            } else {
                crate::os_signal::suspend_process_group(group)
            };
            if delivered.is_ok() {
                suspended = !suspended;
                record_suspension(data_dir, &task.id, suspended);
            }
        }
        match child.try_wait() {
            Ok(None) => {}
            Ok(Some(status)) => {
                // Asked first: a command ended by a limit also has an exit code.
                let breach = controller
                    .mechanism_breach(crate::resource_control::now_ms_for_breach())
                    .ok()
                    .flatten()
                    .or_else(|| controller.recorded_breach());
                task.exit_code = status.code();
                if let Some(breach) = breach {
                    task.finish(BackgroundShellStatus::Error, Some(breach.describe()));
                    break ProcessExit::limit_exceeded(breach);
                }
                let (shown, recorded) = if status.success() {
                    (BackgroundShellStatus::Exited, ExitStatus::Succeeded)
                } else {
                    (BackgroundShellStatus::Error, ExitStatus::Failed)
                };
                task.finish(shown, None);
                break ProcessExit {
                    status: recorded,
                    code: status.code(),
                    signal: None,
                    reason: None,
                    breach: None,
                };
            }
            Err(error) => {
                task.finish(BackgroundShellStatus::Error, Some(error.to_string()));
                break ProcessExit::failed(error.to_string());
            }
        }
        let measured =
            on_sample_tick.then(|| controller.check(crate::resource_control::now_ms_for_breach()));
        match measured {
            Some(Ok(ResourceCheck::Breached { breach, sample })) => {
                last_sample = sample.or(last_sample);
                task.finish(BackgroundShellStatus::Error, Some(breach.describe()));
                break ProcessExit::limit_exceeded(breach);
            }
            Some(Ok(ResourceCheck::Running(sample))) => {
                last_sample = Some(sample);
                if on_ledger_tick && !suspended {
                    execution.sampled(&sample);
                }
            }
            Some(Ok(ResourceCheck::Gone) | Err(_)) | None => {}
        }
        std::thread::sleep(POLL_INTERVAL);
    };

    if suspended {
        // A stopped process does not act on a request to end.
        let _ = crate::os_signal::resume_process_group(group);
    }
    let _ = child.kill();
    let _ = controller.terminate_tree();
    let deadline = Instant::now() + DRAIN_TIMEOUT;
    while readers.iter().any(|reader| !reader.is_finished()) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    execution.exited(exit, last_sample);
    Ok(())
}

fn read_pipe(
    mut pipe: Box<dyn Read + Send>,
    output: Arc<Mutex<OutputWriter>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut buffer = [0_u8; 8 * 1024];
        // The pipe is read to its end even if the output cannot be kept, or a
        // full pipe would stop the command.
        while let Ok(read) = pipe.read(&mut buffer) {
            if read == 0 {
                break;
            }
            if let Ok(mut output) = output.lock() {
                let _ = output.append(&buffer[..read]);
            }
        }
    })
}

fn record_suspension(data_dir: &Path, id: &str, suspended: bool) {
    let Ok(ledger) =
        crate::run_ledger::RunLedger::open(data_dir.join(crate::run_commands::DATABASE_FILE))
    else {
        return;
    };
    let table = ledger.process_table();
    if let Ok(Some(record)) = table.find_by_external_id(ProcessKind::BackgroundShell, id) {
        let state = if suspended {
            ProcessState::Suspended
        } else {
            ProcessState::Running
        };
        let now = i64::try_from(now_ms()).unwrap_or(i64::MAX);
        let _ = table.transition(&record.process_id, state, None, now);
    }
}

/// Whether the process table's row `external_id` is a command of the runner that
/// is still being looked after. The desktop ends every shell an earlier session
/// of it left behind, and must not end these.
pub fn is_supervised(external_id: &str) -> bool {
    crate::app_paths::data_dir()
        .and_then(|data_dir| task_directory(&data_dir, external_id).ok())
        .and_then(|directory| read_task(&directory).ok())
        .is_some_and(|task| task.is_running() && task.supervisor_is_alive())
}

/// Every command of the runner that is known, oldest first.
///
/// Also where a command whose supervisor died, for example because the runner's
/// service was stopped, gets its end, and where old ones are deleted.
pub fn list(data_dir: &Path) -> Result<Vec<RunnerShell>, String> {
    let entries = match fs::read_dir(data_dir.join(DIRECTORY)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("Failed to list background commands: {error}")),
    };
    let mut tasks = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(Ok(directory)) = name.to_str().map(|id| task_directory(data_dir, id)) else {
            continue;
        };
        // One that cannot be read hides itself, not all the others.
        let Ok(mut task) = read_task(&directory) else {
            continue;
        };
        if task.is_running() {
            settle_if_abandoned(data_dir, &directory, &mut task);
        }
        if task
            .finished_at_ms
            .is_some_and(|finished| now_ms().saturating_sub(finished) > KEEP_FINISHED_MS)
        {
            let _ = fs::remove_dir_all(&directory);
            continue;
        }
        tasks.push(task);
    }
    tasks.sort_by_key(|task| task.started_at_ms);
    Ok(tasks)
}

fn settle_if_abandoned(data_dir: &Path, directory: &Path, task: &mut RunnerShell) {
    let starting = task.supervisor_pid.is_none()
        && now_ms().saturating_sub(task.started_at_ms) < 2 * START_TIMEOUT.as_millis() as u64;
    if starting || task.supervisor_is_alive() {
        return;
    }
    // It may have ended properly between the two looks.
    if let Ok(current) = read_task(directory) {
        *task = current;
    }
    if !task.is_running() {
        return;
    }
    let reason = "the background service ended while this command was running";
    if let Ok(ledger) =
        crate::run_ledger::RunLedger::open(data_dir.join(crate::run_commands::DATABASE_FILE))
    {
        let now = i64::try_from(now_ms()).unwrap_or(i64::MAX);
        let _ = crate::orphan_reclaim::reclaim_one(
            &ledger.process_table(),
            ProcessKind::BackgroundShell,
            &task.id,
            reason,
            now,
        );
    }
    task.finish(BackgroundShellStatus::Error, Some(reason.to_string()));
    let _ = write_task(directory, task);
}

pub fn get(data_dir: &Path, id: &str) -> Result<RunnerShell, String> {
    let directory = task_directory(data_dir, id)?;
    let mut task =
        read_task(&directory).map_err(|_| format!("No background command with id '{id}'"))?;
    if task.is_running() {
        settle_if_abandoned(data_dir, &directory, &mut task);
    }
    Ok(task)
}

/// The retained output from position `from` on.
pub fn output(data_dir: &Path, task: &RunnerShell, from: u64) -> Result<Output, String> {
    read_output(
        &task_directory(data_dir, &task.id)?,
        from,
        !task.is_running(),
    )
}

/// The output the model has not read yet, and from now on has.
pub fn unread_output(data_dir: &Path, task: &RunnerShell) -> Result<Output, String> {
    let cursor = task_directory(data_dir, &task.id)?.join(CURSOR_FILE);
    let from = fs::read_to_string(&cursor)
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0);
    let unread = output(data_dir, task, from)?;
    if unread.end != from {
        crate::m4_runtime::atomic_write_private(&cursor, unread.end.to_string().as_bytes(), true)?;
    }
    Ok(unread)
}

/// Ends a command and everything it started. One that has ended is left as it is.
pub fn stop(data_dir: &Path, id: &str) -> Result<RunnerShell, String> {
    let mut task = get(data_dir, id)?;
    if !task.is_running() {
        return Ok(task);
    }
    let directory = task_directory(data_dir, id)?;
    crate::m4_runtime::atomic_write_private(&directory.join(STOP_FILE), b"", true)?;
    let deadline = Instant::now() + STOP_TIMEOUT;
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
        task = get(data_dir, id)?;
        if !task.is_running() {
            return Ok(task);
        }
    }
    Err("The background command was asked to stop but is still running".to_string())
}

/// Deletes the finished commands and their output. Running ones stay.
pub fn clear_finished(data_dir: &Path) -> Result<(), String> {
    for task in list(data_dir)?.iter().filter(|task| !task.is_running()) {
        fs::remove_dir_all(task_directory(data_dir, &task.id)?)
            .map_err(|error| format!("Failed to delete a background command: {error}"))?;
    }
    Ok(())
}

/// The command as the Background Tasks panel knows it, with its output.
pub fn view(data_dir: &Path, task: &RunnerShell) -> Result<BackgroundShellView, String> {
    let retained = output(data_dir, task, 0)?;
    let mut text = retained.text;
    if let Some(reason) = &task.reason {
        text.push_str(&format!("\n[{reason}]\n"));
    }
    Ok(BackgroundShellView {
        id: task.id.clone(),
        command: task.command.clone(),
        cwd: task.cwd.to_string_lossy().into_owned(),
        status: task.status,
        exit_code: task.exit_code,
        output: text,
        output_truncated: retained.missed,
        started_at_ms: task.started_at_ms,
        finished_at_ms: task.finished_at_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("lm-runner-shell-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn task(id: &str) -> RunnerShell {
        RunnerShell {
            id: id.to_string(),
            command: "npm run dev".to_string(),
            cwd: PathBuf::from("/w"),
            workspace_root: PathBuf::from("/w"),
            listens: false,
            status: BackgroundShellStatus::Running,
            exit_code: None,
            reason: None,
            started_at_ms: now_ms(),
            finished_at_ms: None,
            supervisor_pid: None,
            supervisor_start_time: None,
            ends_with: None,
        }
    }

    fn new_id() -> String {
        format!("sh-{}", uuid::Uuid::new_v4())
    }

    #[test]
    fn an_id_can_only_name_a_directory_of_its_own() {
        let data = Path::new("/data");
        assert!(task_directory(data, &new_id()).is_ok());
        for bad in [
            "",
            "sh-",
            "sh-../../../etc",
            "../secrets",
            "x",
            "sh-00000000000000000000000000000000",
        ] {
            assert!(task_directory(data, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn output_is_bounded_and_positions_survive_the_cut() {
        let scratch = Scratch::new();
        let mut writer = OutputWriter::create(&scratch.0).unwrap();
        writer.append(b"first\n").unwrap();
        let first = read_output(&scratch.0, 0, false).unwrap();
        assert_eq!(
            first,
            Output {
                text: "first\n".into(),
                missed: false,
                end: 6
            }
        );

        let line = vec![b'x'; 64 * 1024];
        for _ in 0..12 {
            writer.append(&line).unwrap();
        }
        writer.append(b"last\n").unwrap();
        let total = 6 + 12 * 64 * 1024 + 5;
        assert!(
            fs::metadata(&writer.path).unwrap().len()
                <= (MAX_OUTPUT_BYTES * 2 + HEADER_BYTES) as u64
        );

        let rest = read_output(&scratch.0, first.end, false).unwrap();
        assert!(rest.missed && rest.text.ends_with("last\n"));
        assert!(rest.text.len() <= MAX_OUTPUT_BYTES);
        assert_eq!(rest.end, total);
        let nothing = read_output(&scratch.0, rest.end, false).unwrap();
        assert_eq!(
            nothing,
            Output {
                text: String::new(),
                missed: false,
                end: total
            }
        );
    }

    #[test]
    fn half_a_character_waits_for_its_other_half() {
        let scratch = Scratch::new();
        let mut writer = OutputWriter::create(&scratch.0).unwrap();
        writer.append(&[b'a', 0xE2, 0x82]).unwrap();
        let half = read_output(&scratch.0, 0, false).unwrap();
        assert_eq!((half.text.as_str(), half.end), ("a", 1));
        writer.append(&[0xAC]).unwrap();
        assert_eq!(read_output(&scratch.0, half.end, false).unwrap().text, "€");
        // A command that ended with half a character still shows what it wrote.
        writer.append(&[0xE2]).unwrap();
        assert_eq!(read_output(&scratch.0, 4, true).unwrap().text, "\u{FFFD}");
    }

    #[test]
    fn the_model_reads_each_part_once() {
        let scratch = Scratch::new();
        let task = task(&new_id());
        let directory = task_directory(&scratch.0, &task.id).unwrap();
        write_task(&directory, &task).unwrap();
        let mut writer = OutputWriter::create(&directory).unwrap();
        writer.append(b"one").unwrap();
        assert_eq!(unread_output(&scratch.0, &task).unwrap().text, "one");
        assert_eq!(unread_output(&scratch.0, &task).unwrap().text, "");
        writer.append(b"two").unwrap();
        assert_eq!(unread_output(&scratch.0, &task).unwrap().text, "two");
        assert_eq!(output(&scratch.0, &task, 0).unwrap().text, "onetwo");
    }

    #[test]
    fn a_command_whose_supervisor_is_gone_does_not_stay_running() {
        let scratch = Scratch::new();
        let mut lost = task(&new_id());
        // This process's id with another start time: the id was reused.
        lost.supervisor_pid = Some(std::process::id());
        lost.supervisor_start_time = Some(1);
        write_task(&task_directory(&scratch.0, &lost.id).unwrap(), &lost).unwrap();
        let starting = task(&new_id());
        write_task(
            &task_directory(&scratch.0, &starting.id).unwrap(),
            &starting,
        )
        .unwrap();

        let listed = list(&scratch.0).unwrap();
        let find = |id: &str| listed.iter().find(|task| task.id == id).unwrap();
        assert_eq!(find(&lost.id).status, BackgroundShellStatus::Error);
        assert!(find(&lost.id)
            .reason
            .as_deref()
            .unwrap()
            .contains("background service ended"));
        assert!(find(&starting.id).is_running());

        clear_finished(&scratch.0).unwrap();
        let left: Vec<_> = list(&scratch.0)
            .unwrap()
            .into_iter()
            .map(|task| task.id)
            .collect();
        assert_eq!(left, [starting.id]);
    }

    #[test]
    fn finished_commands_are_deleted_after_a_day() {
        let scratch = Scratch::new();
        let mut old = task(&new_id());
        old.finish(BackgroundShellStatus::Exited, None);
        old.finished_at_ms = Some(now_ms() - KEEP_FINISHED_MS - 1_000);
        let directory = task_directory(&scratch.0, &old.id).unwrap();
        write_task(&directory, &old).unwrap();
        assert!(list(&scratch.0).unwrap().is_empty());
        assert!(!directory.exists());
    }
}
