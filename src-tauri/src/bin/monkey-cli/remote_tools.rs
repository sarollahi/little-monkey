//! A chat works in a folder on another computer, or in WSL.
//!
//! The conversation, the model and its keys stay here. Only the file tools and the
//! shell run there: this end starts `monkey runner tools` on the other side, over
//! SSH or through `wsl.exe`, and the two exchange one line of JSON per call. The
//! person is asked here before anything is sent; the other side does what this end
//! tells it, as anybody could who may sign in there.
//!
//! The connection lasts as long as the turn. When it ends, for whatever reason,
//! the other side stops the command it is running and exits.
//!
//! The other side keeps every file as it was before the turn changed it, and says
//! under which name. See `remote_checkpoints` for how the chat takes a turn back.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use little_monkey_lib::execution_target::{SshRunnerConfig, TargetConfig, TargetRegistry};
use little_monkey_lib::recipes::RemoteWorkspaceSnapshot;
use little_monkey_lib::workspace::{self, WorkspaceRoot};
use little_monkey_lib::{checkpoints, git, remote_checkpoints, AppState};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::permission::{PermissionMode, TerminalPermissions};
use crate::tools_cli;

pub const NAMES: [&str; 7] = [
    "read_file",
    "list_dir",
    "glob",
    "grep",
    "write_file",
    "edit_file",
    "run_shell",
];

const CONNECT_TIMEOUT: Duration = Duration::from_secs(40);
/// A shell command ends by itself after two minutes; this only notices a
/// connection that no longer answers.
const CALL_TIMEOUT: Duration = Duration::from_secs(180);
/// The command line program on the other computer.
const PROGRAM: &str = "monkey";
const SSH: &str = "ssh:";
const WSL: &str = "wsl:";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    tool: String,
    args: Value,
}

/// What the other side says about itself and the folder once connected.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Opened {
    pub folder: String,
    pub platform: String,
    pub version: String,
    /// Where it keeps the files as they were, if this end asked for that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint: Option<String>,
}

// These are not tools of the model.
/// Shows what an edit would change.
const DESCRIBE_EDIT: &str = "describe_edit";
/// The full name of a file there, and whether this turn has changed it.
const LOCATE: &str = "locate";
/// Does something with the files of an earlier turn.
const EARLIER_TURN: &str = "earlier_turn";
/// Shows files and changes to the person. It changes nothing.
const LOOK: &str = "look";

/// What is sent of one file to be looked at. The panel shows no more, and one
/// character above it tells that there is more.
const LOOK_FILE_CHARS: usize = 200_001;
const LOOK_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// The app reads at most 4 MiB of one answer, and text grows in JSON.
const LOOK_TEXT_BYTES: usize = 2 * 1024 * 1024;
const LOOK_ENTRIES: usize = 20_000;

// ------------------------------------------------------------------ this side

pub struct RemoteWorkspace {
    snapshot: RemoteWorkspaceSnapshot,
    /// How many turns the other side keeps for taking back. Nothing if `None`.
    keep: Option<u32>,
    connection: Mutex<Option<Connection>>,
}

struct Connection {
    checkpoint: Option<String>,
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<String>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl std::fmt::Debug for RemoteWorkspace {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.snapshot.fmt(formatter)
    }
}

impl RemoteWorkspace {
    pub fn new(snapshot: RemoteWorkspaceSnapshot, keep: Option<u32>) -> Self {
        Self {
            snapshot,
            keep,
            connection: Mutex::new(None),
        }
    }

    /// What the model has to know about where it works.
    pub fn instruction(&self) -> String {
        format!(
            "[Working folder] You work in the folder {} on another computer ({}), not on the one the user sits at. {} act there, and relative paths start in that folder. If it has a MONKEY.md, read that first: it holds the project's instructions.{}",
            self.snapshot.path,
            self.snapshot.label,
            NAMES.join(", "),
            if self.keep.is_some() {
                ""
            } else {
                " Changes there cannot be reverted from the chat, so be careful with files that are not under version control."
            },
        )
    }

    /// Answers with where the other side keeps the files, too.
    fn call(&self, tool: &str, args: &Value) -> Result<(Value, Option<String>), Failure> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| "The connection to the other computer is broken".to_string())?;
        if connection.is_none() {
            *connection = Some(connect(&self.snapshot, self.keep)?.0);
        }
        let open = connection.as_mut().expect("connected above");
        let call = Call {
            tool: tool.to_string(),
            args: args.clone(),
        };
        match open.exchange(&call, CALL_TIMEOUT) {
            Ok(answer) => Ok((answer?, open.checkpoint.clone())),
            Err(problem) => {
                // The next call connects again. This one is not repeated, because it
                // may have been carried out.
                *connection = None;
                Err(Failure {
                    problem: format!(
                        "The connection to {} was lost ({problem}). The step may or may not have been carried out; check before repeating it.",
                        self.snapshot.label
                    ),
                    lost: true,
                })
            }
        }
    }
}

struct Failure {
    problem: String,
    /// Nobody knows whether the step was carried out.
    lost: bool,
}

impl From<String> for Failure {
    fn from(problem: String) -> Self {
        Self {
            problem,
            lost: false,
        }
    }
}

impl From<Failure> for String {
    fn from(failure: Failure) -> Self {
        failure.problem
    }
}

impl Connection {
    /// The outer error is about the connection, the inner one is the answer.
    fn exchange<T: Serialize>(
        &mut self,
        message: &T,
        timeout: Duration,
    ) -> Result<Result<Value, String>, String> {
        let mut line = serde_json::to_vec(message).map_err(|error| error.to_string())?;
        line.push(b'\n');
        self.stdin
            .write_all(&line)
            .and_then(|()| self.stdin.flush())
            .map_err(|error| error.to_string())?;
        let answer = self
            .lines
            .recv_timeout(timeout)
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => "no answer".to_string(),
                mpsc::RecvTimeoutError::Disconnected => "it was closed".to_string(),
            })?;
        serde_json::from_str(&answer).map_err(|_| "unexpected answer".to_string())
    }
}

fn connect(
    snapshot: &RemoteWorkspaceSnapshot,
    keep: Option<u32>,
) -> Result<(Connection, Opened), String> {
    let mut command = command_for(&snapshot.computer)?;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn().map_err(|error| {
        format!(
            "Could not start the connection to {}: {error}",
            snapshot.label
        )
    })?;
    let stdin = child.stdin.take().ok_or("The connection has no input")?;
    let stdout = child.stdout.take().ok_or("The connection has no output")?;
    let stderr = child
        .stderr
        .take()
        .ok_or("The connection has no error output")?;
    let (sender, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            // A login script may print something first.
            if line.starts_with('{') && sender.send(line).is_err() {
                break;
            }
        }
    });
    let problems = Arc::new(Mutex::new(String::new()));
    let kept = problems.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let mut kept = kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if kept.len() < 2_000 {
                kept.push_str(line.trim_end());
                kept.push('\n');
            }
        }
    });

    let mut connection = Connection {
        checkpoint: None,
        child,
        stdin,
        lines,
    };
    let open = Open {
        folder: snapshot.path.clone(),
        keep,
    };
    match connection.exchange(&open, CONNECT_TIMEOUT) {
        Ok(Ok(opened)) => serde_json::from_value(opened)
            .map(|opened: Opened| {
                connection.checkpoint = opened.checkpoint.clone();
                (connection, opened)
            })
            .map_err(|_| format!("{} has another version of Little Monkey", snapshot.label)),
        Ok(Err(problem)) => Err(format!("{}: {problem}", snapshot.label)),
        Err(problem) => {
            // What it printed says more; give it the moment to arrive.
            std::thread::sleep(Duration::from_millis(200));
            let said = problems
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let said = said.trim();
            let detail = if said.is_empty() {
                problem.as_str()
            } else {
                said
            };
            let hint = if ["not found", "not recognized", "No such file"]
                .iter()
                .any(|text| said.contains(text))
            {
                format!(" The command line program `{PROGRAM}` must be installed there, where a shell finds it without a login, such as /usr/local/bin.")
            } else {
                String::new()
            };
            Err(format!(
                "Could not connect to {}: {detail}{hint}",
                snapshot.label
            ))
        }
    }
}

fn command_for(computer: &str) -> Result<Command, String> {
    if let Some(distribution) = computer.strip_prefix(WSL) {
        if distribution.is_empty() || distribution.starts_with('-') {
            return Err("The WSL distribution has no usable name".to_string());
        }
        let mut command = Command::new("wsl.exe");
        command.args(["-d", distribution, "--", PROGRAM, "runner", "tools"]);
        return Ok(command);
    }
    let id = computer
        .strip_prefix(SSH)
        .ok_or("This kind of computer is not known")?;
    let registry = registry()?;
    match registry.get(id).map_err(|error| error.to_string())? {
        TargetConfig::SshRunner { config, .. } => ssh_command(config),
        _ => Err(format!("'{id}' is not reached over SSH")),
    }
}

fn ssh_command(config: &SshRunnerConfig) -> Result<Command, String> {
    let mut command = Command::new("ssh");
    command
        .args(["-T", "-o", "ConnectTimeout=20"])
        // A connection that silently died is noticed after about a minute.
        .args([
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=4",
        ])
        .args(config.ssh_args().map_err(|error| error.to_string())?)
        .args([config.runner_binary.as_str(), "runner", "tools"]);
    Ok(command)
}

fn registry() -> Result<TargetRegistry, String> {
    let path = crate::app_data_dir()
        .ok_or("Could not resolve the app data directory")?
        .join("execution-targets.json");
    if !path.exists() {
        return Ok(TargetRegistry::default());
    }
    TargetRegistry::load(&path).map_err(|error| error.to_string())
}

/// Carries out the model's call in the remote folder, after asking the person.
/// `checkpoint_id` is that of the turn on this computer.
pub async fn run(
    state: &AppState,
    remote: &Arc<RemoteWorkspace>,
    perms: &mut TerminalPermissions,
    checkpoint_id: Option<&str>,
    tool: &str,
    args: &Value,
) -> Result<Value, String> {
    let label = remote.snapshot.label.clone();
    let path = args["path"].as_str().unwrap_or_default();
    let question = match tool {
        "run_shell" => {
            if args["run_in_background"] == true {
                return Err("A command cannot go on in the background on another computer. Run it without run_in_background.".to_string());
            }
            Some(format!(
                "On {label}: {}",
                args["command"].as_str().unwrap_or_default()
            ))
        }
        "write_file" => Some(format!(
            "On {label}: write {} bytes to {path}",
            args["content"].as_str().unwrap_or_default().len()
        )),
        "edit_file" => {
            let (change, _) = send(remote, DESCRIBE_EDIT, args).await?;
            Some(format!(
                "On {label}: {}",
                change.as_str().unwrap_or_default()
            ))
        }
        _ => None,
    };
    if let Some(question) = question {
        if tool == "run_shell" {
            perms.request(tool, &question).await?;
            checkpoints::record_shell(state, checkpoint_id)?;
        } else {
            // Only the names in the path matter for its risk, not what is there.
            let root = Path::new("/");
            perms
                .request_with_path(tool, &question, &root.join(path), root)
                .await?;
            return change_file(state, remote, checkpoint_id, tool, args).await;
        }
    }
    Ok(send(remote, tool, args).await?.0)
}

/// Writes or edits a file. That it changes is noted here before it does, so that
/// the turn can be taken back even if this program or the connection ends then.
async fn change_file(
    state: &AppState,
    remote: &Arc<RemoteWorkspace>,
    checkpoint_id: Option<&str>,
    tool: &str,
    args: &Value,
) -> Result<Value, String> {
    let (Some(_), Some(_)) = (checkpoint_id, remote.keep) else {
        return Ok(send(remote, tool, args).await?.0);
    };
    let place = json!({ "path": args["path"] });
    let (located, kept) = send(remote, LOCATE, &place).await?;
    let file = located["file"].as_str().unwrap_or_default();
    let mut first = false;
    if let Some(kept) = &kept {
        first = checkpoints::record_elsewhere(state, checkpoint_id, &remote.snapshot, kept, file)?;
    }
    match send(remote, tool, args).await {
        Ok((answer, _)) => Ok(answer),
        Err(failure) => {
            if first && !failure.lost {
                // It may have failed before or after touching the file.
                let touched = send(remote, LOCATE, &place).await;
                if touched.is_ok_and(|(located, _)| located["changed"] == false) {
                    checkpoints::forget_elsewhere(state, checkpoint_id, file)?;
                }
            }
            Err(failure.problem)
        }
    }
}

async fn send(
    remote: &Arc<RemoteWorkspace>,
    tool: &str,
    args: &Value,
) -> Result<(Value, Option<String>), Failure> {
    let (remote, tool, args) = (remote.clone(), tool.to_string(), args.clone());
    tokio::task::spawn_blocking(move || remote.call(&tool, &args))
        .await
        .map_err(|error| Failure::from(error.to_string()))?
}

/// Connects once, to tell the person whether a chat could work there.
pub fn check(computer: &str, path: &str) -> Result<Opened, String> {
    connect(&place(computer, path)?, None).map(|(_, opened)| opened)
}

/// Reverts or reapplies an earlier turn there, or looks at what that would do.
pub fn earlier_turn(
    action: &str,
    computer: &str,
    path: &str,
    checkpoints: &[String],
) -> Result<Value, String> {
    let args = json!({ "action": action, "checkpoints": checkpoints });
    call_once(computer, path, EARLIER_TURN, args)
}

/// What a panel of the app shows of the folder there: see [`look_at`].
pub fn look(view: &str, computer: &str, path: &str, of: &str) -> Result<Value, String> {
    call_once(computer, path, LOOK, json!({ "view": view, "of": of }))
}

fn call_once(computer: &str, path: &str, tool: &str, args: Value) -> Result<Value, String> {
    let (mut connection, _) = connect(&place(computer, path)?, None)?;
    let call = Call {
        tool: tool.to_string(),
        args,
    };
    connection
        .exchange(&call, CALL_TIMEOUT)
        .unwrap_or_else(|problem| Err(format!("The connection was lost ({problem}).")))
}

fn place(computer: &str, path: &str) -> Result<RemoteWorkspaceSnapshot, String> {
    let snapshot = RemoteWorkspaceSnapshot {
        computer: computer.to_string(),
        label: computer
            .split_once(':')
            .map_or(computer, |(_, name)| name)
            .to_string(),
        path: path.to_string(),
    };
    snapshot.validate()?;
    Ok(snapshot)
}

/// The computers a chat can work on: those added for SSH, and WSL's systems.
pub fn computers() -> Result<Value, String> {
    let mut computers: Vec<Value> = registry()?
        .targets
        .iter()
        .filter(|(_, target)| matches!(target, TargetConfig::SshRunner { .. }))
        .map(|(id, target)| {
            json!({ "id": format!("{SSH}{id}"), "label": target.identity().display_name })
        })
        .collect();
    computers.extend(
        distributions()
            .into_iter()
            .map(|name| json!({ "id": format!("{WSL}{name}"), "label": format!("{name} (WSL)") })),
    );
    Ok(Value::Array(computers))
}

#[cfg(not(windows))]
fn distributions() -> Vec<String> {
    Vec::new()
}

#[cfg(windows)]
fn distributions() -> Vec<String> {
    use std::os::windows::process::CommandExt;
    Command::new("wsl.exe")
        .args(["--list", "--quiet"])
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| distribution_names(&output.stdout))
        .unwrap_or_default()
}

/// `wsl --list` writes UTF-16 unless it was told otherwise.
#[cfg_attr(not(windows), allow(dead_code))]
fn distribution_names(output: &[u8]) -> Vec<String> {
    let text = if output.contains(&0) {
        let units: Vec<u16> = output
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(output).into_owned()
    };
    text.lines()
        .map(|line| line.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}' || c == '\0'))
        // Docker's own systems are nobody's place to work.
        .filter(|name| !name.is_empty() && !name.starts_with("docker-desktop"))
        .map(str::to_string)
        .collect()
}

// ------------------------------------------------------------- the other side

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    folder: String,
    /// Keep the files as they were, and those of this many turns altogether.
    #[serde(default)]
    keep: Option<u32>,
}

/// The files as they were before this connection changed them.
struct Kept {
    base: PathBuf,
    id: String,
}

fn kept_files() -> Result<PathBuf, String> {
    let base = crate::app_data_dir()
        .ok_or("Could not resolve the app data directory")?
        .join(remote_checkpoints::FOLDER);
    std::fs::create_dir_all(&base)
        .map_err(|error| format!("Could not keep the files as they were: {error}"))?;
    Ok(base)
}

impl Kept {
    fn begin(state: &AppState, keep: u32) -> Result<Self, String> {
        let base = kept_files()?;
        let session = "remote".to_string();
        let keep = Some(keep as usize);
        let id = checkpoints::begin_impl(state, &base, session, 0, String::new(), keep)?;
        Ok(Self { base, id })
    }

    fn end(&self, state: &AppState) {
        // Already closed if the turn was taken back in the meantime.
        if let Ok(None) = checkpoints::finished_impl(&self.base, &self.id) {
            let _ = checkpoints::end_impl(state, &self.id);
        }
    }
}

/// `monkey runner tools`: carries out calls until the connection ends.
pub async fn serve() -> Result<(), String> {
    let (sender, mut lines) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    let Some(first) = lines.recv().await else {
        return Ok(());
    };
    let opened = serde_json::from_str::<Open>(&first)
        .map_err(|_| "This version of Little Monkey does not understand the other one".to_string())
        .and_then(|open| {
            let (state, folder) = open_folder(&open.folder)?;
            // As here: without a place to keep them, the turn runs anyway and
            // cannot be taken back.
            let kept = open.keep.and_then(|keep| Kept::begin(&state, keep).ok());
            Ok((state, folder, kept))
        });
    let (state, kept) = match opened {
        Ok((state, folder, kept)) => {
            answer(&Ok(json!(Opened {
                folder: folder.to_string_lossy().into_owned(),
                platform: std::env::consts::OS.to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                checkpoint: kept.as_ref().map(|kept| kept.id.clone()),
            })))?;
            (state, kept)
        }
        Err(problem) => return answer(&Err(problem)),
    };
    let checkpoint = kept.as_ref().map(|kept| kept.id.as_str());
    let mut told = Ok(());
    while let Some(line) = lines.recv().await {
        let work = carry_out(&state, checkpoint, &line);
        tokio::select! {
            result = work => told = answer(&result),
            // One call at a time, so this can only be the end of the connection.
            // Leaving `work` unfinished ends the command it runs.
            _ = lines.recv() => break,
        }
        if told.is_err() {
            break;
        }
    }
    if let Some(kept) = &kept {
        kept.end(&state);
    }
    told
}

fn answer(result: &Result<Value, String>) -> Result<(), String> {
    let mut line = serde_json::to_vec(result).map_err(|error| error.to_string())?;
    line.push(b'\n');
    let mut stdout = std::io::stdout().lock();
    stdout
        .write_all(&line)
        .and_then(|()| stdout.flush())
        .map_err(|error| error.to_string())
}

fn open_folder(folder: &str) -> Result<(AppState, PathBuf), String> {
    let path = match folder.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => dirs::home_dir()
            .ok_or("There is no home folder")?
            .join(rest.trim_start_matches('/')),
        _ => PathBuf::from(folder),
    };
    if !path.is_absolute() {
        return Err(format!(
            "'{folder}' must be a full path, such as /home/me/project"
        ));
    }
    let path = path
        .canonicalize()
        .map_err(|error| format!("The folder '{folder}' cannot be opened: {error}"))?;
    if !path.is_dir() {
        return Err(format!("'{folder}' is not a folder"));
    }
    let state = AppState::default();
    *state
        .workspace_roots
        .lock()
        .map_err(|_| "The folder cannot be opened".to_string())? = vec![WorkspaceRoot {
        id: "remote".to_string(),
        path: path.clone(),
        label: folder.to_string(),
    }];
    Ok((state, path))
}

async fn carry_out(
    state: &AppState,
    checkpoint: Option<&str>,
    line: &str,
) -> Result<Value, String> {
    let Call { tool, args } = serde_json::from_str(line).map_err(|error| error.to_string())?;
    // The person was asked on the computer they sit at.
    let mut perms = TerminalPermissions::new(PermissionMode::Bypass);
    let text = |name: &str| args[name].as_str().unwrap_or_default();
    match tool.as_str() {
        "read_file" => tools_cli::read_file(state, &args).map(Value::String),
        "list_dir" => tools_cli::list_dir(state, text("path")).map(Value::Array),
        "glob" => {
            tools_cli::glob(state, text("pattern"), args["path"].as_str()).map(|paths| json!(paths))
        }
        "grep" => tools_cli::grep(
            state,
            text("pattern"),
            args["path"].as_str(),
            args["structure"].as_bool().unwrap_or(false),
        )
        .map(Value::Array),
        "write_file" => {
            tools_cli::write_file(state, &mut perms, text("path"), text("content"), checkpoint)
                .await
                .map(Value::String)
        }
        DESCRIBE_EDIT => tools_cli::describe_edit(state, &args).map(Value::String),
        LOCATE => {
            let (file, _) = workspace::resolve_path_and_root(state, text("path"))?;
            let changed = checkpoints::recorded(state, checkpoint, &file)?;
            Ok(json!({ "file": file.to_string_lossy(), "changed": changed }))
        }
        EARLIER_TURN => {
            let ids: Vec<String> = serde_json::from_value(args["checkpoints"].clone())
                .map_err(|error| error.to_string())?;
            remote_checkpoints::carry_out(&kept_files()?, text("action"), &ids)
        }
        LOOK => look_at(state, text("view"), text("of")),
        "edit_file" => tools_cli::edit_file(state, &mut perms, &args, checkpoint)
            .await
            .map(Value::String),
        "run_shell" => {
            tools_cli::run_shell(
                state,
                &mut perms,
                text("command"),
                args["cwd"].as_str(),
                checkpoint,
            )
            .await
        }
        other => Err(format!(
            "The tool '{other}' does not work on another computer"
        )),
    }
}

/// The same answers that the panels get for a folder on their own computer.
fn look_at(state: &AppState, view: &str, of: &str) -> Result<Value, String> {
    let (root, _) = workspace::resolve_path_and_root(state, ".")?;
    let shown = match view {
        "folder" => {
            let entries = tools_cli::list_dir(state, of)?;
            if entries.len() > LOOK_ENTRIES {
                return Err(format!("'{of}' holds too many files to be shown from here"));
            }
            Value::Array(entries)
        }
        "file" => {
            let (file, _) = workspace::resolve_path_and_root(state, of)?;
            let size = std::fs::metadata(&file)
                .map_err(|error| format!("Failed to read '{of}': {error}"))?;
            if !size.is_file() {
                return Err(format!("'{of}' is not a file"));
            }
            if size.len() > LOOK_FILE_BYTES {
                return Err(format!("'{of}' is too large to be shown from here"));
            }
            let text = std::fs::read_to_string(&file)
                .map_err(|error| format!("Failed to read '{of}': {error}"))?;
            Value::String(text.chars().take(LOOK_FILE_CHARS).collect())
        }
        "review" => {
            let mut review = git::review(&root, of)?;
            let mut left = LOOK_TEXT_BYTES;
            for file in &mut review.files {
                let size = file.old_content.len() + file.new_content.len();
                if size > left {
                    file.old_content.clear();
                    file.new_content.clear();
                    file.omitted = true;
                } else {
                    left -= size;
                }
            }
            json!(review)
        }
        "changed" => json!(git::changed_files(&root)?),
        "diff" => {
            let mut diff = git::file_diff(&root, of)?;
            if diff.original.len() + diff.current.len() > LOOK_TEXT_BYTES {
                diff.original.clear();
                diff.current.clear();
                diff.oversize = true;
            }
            json!(diff)
        }
        other => return Err(format!("There is no view named '{other}'")),
    };
    Ok(shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wsl_names_are_read_in_both_encodings() {
        let names = "Ubuntu\r\ndocker-desktop\r\nDebian 12\r\n";
        let wide: Vec<u8> = "\u{feff}"
            .chars()
            .chain(names.chars())
            .flat_map(|c| (c as u32 as u16).to_le_bytes())
            .collect();
        for output in [names.as_bytes(), wide.as_slice()] {
            assert_eq!(distribution_names(output), ["Ubuntu", "Debian 12"]);
        }
    }

    #[test]
    fn the_remote_command_is_fixed_and_never_contains_the_folder() {
        let config = SshRunnerConfig {
            host: "box.example".into(),
            user: Some("me".into()),
            port: Some(2222),
            key_file: None,
            // Absolute on every system; "/home/…" is not on Windows.
            known_hosts: std::env::temp_dir().join("known_hosts"),
            jump_host: None,
            runner_binary: PROGRAM.into(),
        };
        let command = ssh_command(&config).unwrap();
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        // What follows the host is the command there; options must stand before it.
        assert_eq!(
            args[args.len() - 4..],
            ["box.example", PROGRAM, "runner", "tools"]
        );
        assert!(args.contains(&"BatchMode=yes".to_string()));
        assert!(command_for("wsl:-e").is_err());
        assert!(command_for("ftp:box").is_err());
    }

    #[tokio::test]
    async fn calls_work_in_the_opened_folder_and_nowhere_else() {
        let folder = std::env::temp_dir().join(format!("lm-remote-tools-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let (state, opened) = open_folder(&folder.to_string_lossy()).unwrap();
        assert_eq!(opened, folder.canonicalize().unwrap());
        let call = |tool: &str, args: Value| json!({ "tool": tool, "args": args }).to_string();

        let wrote = carry_out(
            &state,
            None,
            &call("write_file", json!({ "path": "a.txt", "content": "one\n" })),
        )
        .await;
        assert!(wrote.unwrap().as_str().unwrap().starts_with("Wrote "));
        let edit = json!({ "path": "a.txt", "old_string": "one", "new_string": "two" });
        assert!(carry_out(&state, None, &call(DESCRIBE_EDIT, edit.clone()))
            .await
            .is_ok());
        assert_eq!(
            std::fs::read_to_string(folder.join("a.txt")).unwrap(),
            "one\n"
        );
        carry_out(&state, None, &call("edit_file", edit))
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(folder.join("a.txt")).unwrap(),
            "two\n"
        );
        assert!(carry_out(
            &state,
            None,
            &call("read_file", json!({ "path": "../../etc/passwd" }))
        )
        .await
        .is_err());
        assert!(
            carry_out(&state, None, &call("remember", json!({ "text": "x" })))
                .await
                .is_err()
        );

        for bad in [
            "relative/path",
            "/no/such/folder",
            &folder.join("a.txt").to_string_lossy(),
        ] {
            assert!(open_folder(bad).is_err(), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&folder);
    }
}
