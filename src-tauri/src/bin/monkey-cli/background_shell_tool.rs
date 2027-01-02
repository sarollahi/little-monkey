//! `run_shell` with `run_in_background`, `shell_output` and `shell_kill` for a
//! turn in the resident runner. See `little_monkey_lib::runner_shell`.
//!
//! Offered only to a chat turn of the desktop app, whose Background Tasks panel
//! shows what runs and can stop it. Any other run would leave commands behind
//! that nobody sees.
//!
//! A subagent of such a turn has them too, with [`SubagentCommands`] between: it
//! reaches only what it started itself, and its report waits for that.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use little_monkey_lib::runner_shell::{self, RunnerShell};
use little_monkey_lib::{checkpoints, output_cap, workspace, AppState};
use serde_json::{json, Value};

use crate::agent::wrap_untrusted_content;
use crate::permission::TerminalPermissions;

/// How much of a command line the tool description repeats.
const LISTED_COMMAND_CHARS: usize = 200;
/// How many ended commands a compacted turn is told about, the last to end first.
/// The running ones are all named; the store limits those.
const MAX_LISTED_ENDED: usize = 5;
/// How long the report of a subagent waits for its commands. Longer than a
/// command in the foreground may take, which is why one is started like this.
const REPORT_WAITS: Duration = Duration::from_secs(10 * 60);
/// How much of its output comes with the news that a command has ended.
const NEWS_OUTPUT_CAP: usize = 4_000;

/// Adds the background tools to `tools`, if all of them may be used.
pub fn offer(tools: &mut Vec<Value>, state: &AppState, perms: &TerminalPermissions) {
    let running = workspace::primary_root_canon(state)
        .ok()
        .map(|root| running_in(&root))
        .unwrap_or_default();
    add(
        tools,
        perms,
        "Set run_in_background for a command that should go on after this call and after your answer (a dev server, a file watcher, a long build): it returns a task id at once, and the command runs until it ends by itself or is stopped.",
        &describe(&running),
    );
}

/// The same for a subagent. Returns whether it got them.
pub fn offer_to_subagent(tools: &mut Vec<Value>, perms: &TerminalPermissions) -> bool {
    let Some(shell) = add(
        tools,
        perms,
        "Set run_in_background for a command that should run beside your next steps (a long build, a test server): it returns a task id at once. Your report waits until such a command has ended, and you are told how it ended. A server is stopped when you report.",
        "It reaches only commands that you started yourself.",
    ) else {
        return false;
    };
    tools[shell]["function"]["parameters"]["properties"]["persistent"] = json!({
        "type": "boolean",
        "description": "Together with run_in_background, only for a command that was asked for and has to go on after your report. Name its task id in the report."
    });
    true
}

/// Returns where in `tools` the shell is, if the background tools were added.
fn add(
    tools: &mut Vec<Value>,
    perms: &TerminalPermissions,
    when_to_use: &str,
    reach: &str,
) -> Option<usize> {
    if !["run_shell", "shell_output", "shell_kill"]
        .iter()
        .all(|name| perms.tool_allowed(name))
    {
        return None;
    }
    let shell = tools
        .iter()
        .position(|tool| tool["function"]["name"] == "run_shell")?;
    let function = &mut tools[shell]["function"];
    let description = format!(
        "{} {when_to_use}",
        function["description"].as_str().unwrap_or_default()
    );
    function["description"] = json!(description);
    function["parameters"]["properties"]["run_in_background"] = json!({
        "type": "boolean",
        "description": "Do not wait for the command. Read its output later with shell_output and stop it with shell_kill."
    });
    // See `workspace_shell::spawn_listening`.
    if !cfg!(windows) {
        function["parameters"]["properties"]["accept_connections"] = json!({
            "type": "boolean",
            "description": "For a dev server, together with run_in_background: the command may accept connections. Let it listen on 127.0.0.1. It still cannot make any, so downloads, databases and other servers stay out of its reach."
        });
    }

    let id = json!({ "type": "string", "description": "The task id returned by run_shell." });
    tools.push(json!({
        "type": "function",
        "function": {
            "name": "shell_output",
            "description": format!("Read what a background command printed since the last time you read it, with its status and exit code. {reach}"),
            "parameters": {
                "type": "object",
                "properties": {
                    "id": id.clone(),
                    "drain": { "type": "boolean", "description": "Pass false to read the end of the output again instead of only what is new." }
                },
                "required": ["id"],
                "additionalProperties": false
            }
        }
    }));
    tools.push(json!({
        "type": "function",
        "function": {
            "name": "shell_kill",
            "description": "Stop a background command and everything it started.",
            "parameters": {
                "type": "object",
                "properties": { "id": id },
                "required": ["id"],
                "additionalProperties": false
            }
        }
    }));
    Some(shell)
}

/// `task` as one short line of text: its id, and what it runs.
fn listed(task: &RunnerShell) -> String {
    let line = task
        .command
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let short: String = line.chars().take(LISTED_COMMAND_CHARS).collect();
    format!("{} ({short})", task.id)
}

/// The ids are the only way to reach a command from an earlier turn, whose tool
/// results are not part of the history.
fn describe(running: &[RunnerShell]) -> String {
    if running.is_empty() {
        return "None is running in this workspace at the start of this turn.".to_string();
    }
    let list: Vec<String> = running.iter().map(listed).collect();
    format!(
        "Running in this workspace at the start of this turn: {}.",
        list.join("; ")
    )
}

/// Tells a turn whose history is compacted which commands it has. The result that
/// named a command's id may be among what was removed, and a summary may leave the
/// id out or describe a command that has ended since.
pub struct CommandList {
    data_dir: PathBuf,
    roots: Vec<PathBuf>,
    turn_started_at_ms: u64,
    /// Only these, for a subagent.
    only: Option<Arc<SubagentCommands>>,
}

impl CommandList {
    /// For a turn that starts now. `None` if `tools` cannot reach such commands.
    pub fn for_turn(state: &AppState, tools: &[Value]) -> Option<Self> {
        if !tools
            .iter()
            .any(|tool| tool["function"]["name"] == "shell_output")
        {
            return None;
        }
        let roots = state.workspace_roots.lock().ok()?;
        Some(Self {
            data_dir: data_dir().ok()?,
            roots: roots
                .iter()
                .filter_map(|root| root.path.canonicalize().ok())
                .collect(),
            turn_started_at_ms: chrono::Utc::now().timestamp_millis().try_into().ok()?,
            only: None,
        })
    }

    /// The same for a subagent that starts now.
    pub fn for_subagent(
        state: &AppState,
        tools: &[Value],
        commands: Arc<SubagentCommands>,
    ) -> Option<Self> {
        let list = Self::for_turn(state, tools)?;
        Some(Self {
            only: Some(commands),
            ..list
        })
    }

    /// What runs, and what ended during this turn, whose output the model may not
    /// have read yet.
    pub fn describe(&self) -> Option<String> {
        let tasks = runner_shell::list(&self.data_dir).unwrap_or_default();
        self.describe_tasks(&tasks)
    }

    fn describe_tasks(&self, tasks: &[RunnerShell]) -> Option<String> {
        let (running, mut ended): (Vec<_>, Vec<_>) = tasks
            .iter()
            .filter(|task| self.roots.contains(&task.workspace_root))
            .filter(|task| self.only.as_ref().is_none_or(|own| own.has(&task.id)))
            .filter(|task| {
                task.is_running()
                    || task
                        .finished_at_ms
                        .is_some_and(|finished| finished >= self.turn_started_at_ms)
            })
            .partition(|task| task.is_running());
        // `tasks` is in the order they started in. A long build started first and
        // ends last, and it is the one the turn waits for.
        ended.sort_by_key(|task| std::cmp::Reverse(task.finished_at_ms));
        let running = running
            .into_iter()
            .map(|task| format!("- running: {}", listed(task)));
        let ended = ended.into_iter().take(MAX_LISTED_ENDED).map(|task| {
            let code = task
                .exit_code
                .map_or_else(String::new, |code| format!(" with exit code {code}"));
            format!("- ended{code}: {}", listed(task))
        });
        let lines: Vec<String> = running.chain(ended).collect();
        (!lines.is_empty()).then(|| {
            format!(
                "Background commands as they are now. Read their output with shell_output and stop them with shell_kill.\n{}",
                wrap_untrusted_content("the list of background commands", &lines.join("\n"))
            )
        })
    }
}

fn data_dir() -> Result<PathBuf, String> {
    crate::app_data_dir().ok_or_else(|| "Could not resolve the app data directory".to_string())
}

fn running_in(root: &Path) -> Vec<RunnerShell> {
    data_dir()
        .and_then(|data_dir| runner_shell::list(&data_dir))
        .unwrap_or_default()
        .into_iter()
        .filter(|task| task.is_running() && task.workspace_root == root)
        .collect()
}

pub async fn start(
    state: &AppState,
    perms: &mut TerminalPermissions,
    command: &str,
    cwd: Option<&str>,
    listens: bool,
    ends_with_turn: bool,
    checkpoint_id: Option<&str>,
) -> Result<Value, String> {
    if listens && cfg!(windows) {
        return Err("On Windows only a dev server that the user saved for this project may accept connections. Start one with start_dev_server, or ask the user to run the command in the Terminal panel.".to_string());
    }
    let launch = Launch {
        command,
        cwd,
        listens,
        open_question: None,
        every_time: false,
        ends_with_turn,
    };
    let task = self::launch(state, perms, launch, checkpoint_id).await?;
    Ok(json!({ "id": task.id, "command": task.command, "status": task.status }))
}

pub struct Launch<'a> {
    pub command: &'a str,
    pub cwd: Option<&'a str>,
    pub listens: bool,
    /// What the user is asked, for a command that is no secret: see
    /// [`TerminalPermissions::request_openly`].
    pub open_question: Option<&'a str>,
    /// Whether the question is asked in every mode, and names all the user has to
    /// know. See [`TerminalPermissions::request_every_time`].
    pub every_time: bool,
    /// Whether it is stopped when the process of this turn is gone. Stopping a
    /// turn ends that process, and nothing in it gets to clean up.
    pub ends_with_turn: bool,
}

/// `text` with what else the user should know about the command.
pub fn with_note(text: &str, listens: bool) -> String {
    if listens {
        format!("{text}  # may accept network connections")
    } else {
        text.to_string()
    }
}

/// Asks for a command as `run_shell` does, and starts it.
pub async fn launch(
    state: &AppState,
    perms: &mut TerminalPermissions,
    launch: Launch<'_>,
    checkpoint_id: Option<&str>,
) -> Result<RunnerShell, String> {
    let Launch {
        command,
        cwd,
        listens,
        open_question,
        every_time,
        ends_with_turn,
    } = launch;
    let with_note = |text: &str| with_note(text, listens);
    match open_question {
        Some(question) if every_time => {
            perms
                .request_every_time("run_shell", question, question)
                .await?;
        }
        Some(question) => {
            perms
                .request_openly(
                    "run_shell",
                    "saved",
                    &with_note(command),
                    &with_note(question),
                )
                .await?;
        }
        None => perms.request("run_shell", &with_note(command)).await?,
    }
    checkpoints::record_shell(state, checkpoint_id)?;
    let (cwd, root) = match cwd {
        Some(cwd) => workspace::resolve_path_and_root(state, cwd)?,
        None => {
            let root = workspace::primary_root_canon(state)?;
            (root.clone(), root)
        }
    };
    let program = crate::daemon::monkey_executable()?;
    let data_dir = data_dir()?;
    let command = command.to_string();
    tokio::task::spawn_blocking(move || {
        runner_shell::start(
            &data_dir,
            &program,
            &command,
            &root,
            &cwd,
            listens,
            ends_with_turn,
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

pub async fn output(state: &AppState, args: &Value) -> Result<Value, String> {
    let data_dir = data_dir()?;
    let task = reachable(state, &data_dir, args)?;
    let read = if args["drain"].as_bool() == Some(false) {
        runner_shell::output(&data_dir, &task, 0)?
    } else {
        runner_shell::unread_output(&data_dir, &task)?
    };
    let (text, cut) = output_cap::cap_tail(read.text, output_cap::MODEL_OUTPUT_CAP);
    Ok(json!({
        "id": task.id,
        "status": task.status,
        "exit_code": task.exit_code,
        "reason": task.reason,
        "output": text,
        "output_truncated": read.missed || cut,
    }))
}

pub async fn kill(state: &AppState, args: &Value) -> Result<Value, String> {
    let data_dir = data_dir()?;
    let id = reachable(state, &data_dir, args)?.id;
    let task = tokio::task::spawn_blocking(move || runner_shell::stop(&data_dir, &id))
        .await
        .map_err(|error| error.to_string())??;
    Ok(json!({ "id": task.id, "status": task.status, "exit_code": task.exit_code }))
}

/// The command `args` names, if it belongs to a folder that is open in this turn.
fn reachable(state: &AppState, data_dir: &Path, args: &Value) -> Result<RunnerShell, String> {
    let id = args["id"].as_str().unwrap_or_default();
    let task = runner_shell::get(data_dir, id)?;
    let roots = state
        .workspace_roots
        .lock()
        .map_err(|_| "Workspace roots lock poisoned".to_string())?;
    let open = roots.iter().any(|root| {
        root.path
            .canonicalize()
            .is_ok_and(|path| path == task.workspace_root)
    });
    if open {
        Ok(task)
    } else {
        Err(format!("No background command with id '{id}'"))
    }
}

/// The background commands that one subagent started.
///
/// A report is the last that a turn hears of its subagent. So none of them may
/// still run by then, or have failed without the subagent knowing, except for
/// those that are meant to go on.
#[derive(Default)]
pub struct SubagentCommands(Mutex<Vec<Started>>);

struct Started {
    id: String,
    persistent: bool,
    /// Whether the subagent knows how it ended.
    told: bool,
}

impl SubagentCommands {
    fn all(&self) -> MutexGuard<'_, Vec<Started>> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn has(&self, id: &str) -> bool {
        self.all().iter().any(|started| started.id == id)
    }

    fn add(&self, id: &str, persistent: bool) {
        self.all().push(Started {
            id: id.to_string(),
            persistent,
            told: false,
        });
    }

    fn told(&self, id: &str) {
        for started in self.all().iter_mut().filter(|started| started.id == id) {
            started.told = true;
        }
    }

    /// Those that the report has to wait for.
    fn awaited(&self) -> Vec<String> {
        self.all()
            .iter()
            .filter(|started| !started.persistent && !started.told)
            .map(|started| started.id.clone())
            .collect()
    }

    pub async fn start(
        &self,
        state: &AppState,
        perms: &mut TerminalPermissions,
        args: &Value,
        checkpoint_id: Option<&str>,
    ) -> Result<Value, String> {
        let persistent = args["persistent"] == true;
        let started = start(
            state,
            perms,
            args["command"].as_str().unwrap_or_default(),
            args["cwd"].as_str(),
            args["accept_connections"] == true,
            !persistent,
            checkpoint_id,
        )
        .await?;
        self.add(started["id"].as_str().unwrap_or_default(), persistent);
        Ok(started)
    }

    /// Reading also moves on what counts as new, so the turn's own commands stay
    /// the turn's.
    fn own<'a>(&self, args: &'a Value) -> Result<&'a str, String> {
        let id = args["id"].as_str().unwrap_or_default();
        if self.has(id) {
            Ok(id)
        } else {
            Err(format!("You started no background command with id '{id}'"))
        }
    }

    pub async fn output(&self, state: &AppState, args: &Value) -> Result<Value, String> {
        let id = self.own(args)?;
        let read = output(state, args).await?;
        if read["status"] != "running" {
            self.told(id);
        }
        Ok(read)
    }

    pub async fn kill(&self, state: &AppState, args: &Value) -> Result<Value, String> {
        let id = self.own(args)?;
        let killed = kill(state, args).await?;
        self.told(id);
        Ok(killed)
    }

    /// Waits until the commands have ended and returns what the subagent does not
    /// know yet, if there is anything. A server never ends by itself, so it only
    /// counts if it has.
    pub async fn news(&self) -> Option<String> {
        self.news_within(&data_dir().ok()?, REPORT_WAITS).await
    }

    async fn news_within(&self, data_dir: &Path, limit: Duration) -> Option<String> {
        let deadline = Instant::now() + limit;
        let mut news = Vec::new();
        for id in self.awaited() {
            let mut too_long = false;
            // `None` if the user deleted it, or if it is a server that runs.
            let ended = loop {
                let Ok(task) = runner_shell::get(data_dir, &id) else {
                    break None;
                };
                if !task.is_running() {
                    break Some(task);
                }
                if task.listens {
                    break None;
                }
                if Instant::now() >= deadline {
                    too_long = true;
                    break stop(data_dir, &id).await.ok();
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            };
            let Some(task) = ended else { continue };
            self.told(&id);
            let how = match (too_long, task.exit_code, &task.reason) {
                (true, ..) => {
                    format!("was stopped after {} more minutes", limit.as_secs() / 60)
                }
                (_, _, Some(reason)) => format!("ended, because {reason}"),
                (_, Some(code), None) => format!("ended with exit code {code}"),
                (_, None, None) => "was stopped".to_string(),
            };
            let (text, _) = runner_shell::unread_output(data_dir, &task)
                .map(|read| output_cap::cap_tail(read.text, NEWS_OUTPUT_CAP))
                .unwrap_or_default();
            news.push(match text.trim() {
                "" => format!("{} {how}. It printed nothing new.", listed(&task)),
                text => format!("{} {how}. New output:\n{text}", listed(&task)),
            });
        }
        (!news.is_empty()).then(|| {
            format!(
                "Background commands that you started have ended, and your report does not take that into account yet. Go on if something is left to do. Then give the whole report again, because only your last message is passed on.\n{}",
                wrap_untrusted_content("background commands", &news.join("\n\n"))
            )
        })
    }

    /// Stops what still runs and is not meant to go on. However a subagent ends,
    /// this comes last.
    pub async fn stop_rest(&self) {
        let Ok(data_dir) = data_dir() else { return };
        for id in self.awaited() {
            if let Err(error) = stop(&data_dir, &id).await {
                eprintln!("A background command of a subagent was not stopped: {error}");
            }
            self.told(&id);
        }
    }
}

async fn stop(data_dir: &Path, id: &str) -> Result<RunnerShell, String> {
    let (data_dir, id) = (data_dir.to_path_buf(), id.to_string());
    tokio::task::spawn_blocking(move || runner_shell::stop(&data_dir, &id))
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permission::PermissionMode;

    fn names(tools: &[Value]) -> Vec<&str> {
        tools
            .iter()
            .filter_map(|tool| tool["function"]["name"].as_str())
            .collect()
    }

    #[test]
    fn the_background_tools_come_together_or_not_at_all() {
        let base = crate::tools_def::tool_definitions()
            .as_array()
            .cloned()
            .unwrap();
        let state = AppState::default();
        let mut perms = TerminalPermissions::new(PermissionMode::Manual);

        let mut offered = base.clone();
        offer(&mut offered, &state, &perms);
        assert_eq!(offered.len(), base.len() + 2);
        assert!(names(&offered).ends_with(&["shell_output", "shell_kill"]));
        let shell = offered
            .iter()
            .find(|tool| tool["function"]["name"] == "run_shell")
            .unwrap();
        let parameters = &shell["function"]["parameters"];
        assert_eq!(
            parameters["properties"]["run_in_background"]["type"],
            "boolean"
        );
        assert_eq!(parameters["required"], json!(["command"]));

        // A contract that names only `run_shell` must not leave commands behind.
        perms.set_tool_allowlist(["run_shell".to_string()]);
        let mut restricted = base.clone();
        offer(&mut restricted, &state, &perms);
        assert_eq!(restricted, base);
    }

    #[test]
    fn a_compacted_turn_is_told_what_runs_and_what_ended_during_it() {
        let task = |id: &str, root: &str, finished: Option<u64>| -> RunnerShell {
            serde_json::from_value(json!({
                "id": id,
                "command": format!("npm  run\n{id}"),
                "cwd": root,
                "workspace_root": root,
                "status": if finished.is_some() { "exited" } else { "running" },
                "exit_code": finished.map(|_| 3),
                "reason": null,
                "started_at_ms": 1,
                "finished_at_ms": finished,
                "supervisor_pid": null,
                "supervisor_start_time": null,
            }))
            .unwrap()
        };
        let list = CommandList {
            data_dir: PathBuf::new(),
            roots: vec![PathBuf::from("/w"), PathBuf::from("/second")],
            turn_started_at_ms: 100,
            only: None,
        };
        let text = list
            .describe_tasks(&[
                task("server", "/w", None),
                task("other-folder", "/elsewhere", None),
                task("earlier-turn", "/w", Some(99)),
                task("build", "/second", Some(100)),
            ])
            .unwrap();
        assert!(
            text.contains("- running: server (npm run server)"),
            "{text}"
        );
        assert!(
            text.contains("- ended with exit code 3: build (npm run build)"),
            "{text}"
        );
        assert!(!text.contains("other-folder"), "{text}");
        assert!(!text.contains("earlier-turn"), "{text}");

        // In the order they started in: the build first, and it ends last.
        let mut many = vec![task("build", "/w", Some(900))];
        many.extend((0..9).map(|index| task(&format!("job{index}"), "/w", Some(200 + index))));
        let text = list.describe_tasks(&many).unwrap();
        let ended: Vec<_> = text
            .lines()
            .filter_map(|line| line.strip_prefix("- ended with exit code 3: "))
            .filter_map(|line| line.split(' ').next())
            .collect();
        assert_eq!(ended, ["build", "job8", "job7", "job6", "job5"], "{text}");
        assert_eq!(list.describe_tasks(&[]), None);
    }

    #[test]
    fn a_subagent_can_say_what_goes_on_after_its_report() {
        let base = crate::tools_def::tool_definitions()
            .as_array()
            .cloned()
            .unwrap();
        let mut perms = TerminalPermissions::new(PermissionMode::Manual);
        let mut offered = base.clone();
        assert!(offer_to_subagent(&mut offered, &perms));
        assert!(names(&offered).ends_with(&["shell_output", "shell_kill"]));
        let shell = offered
            .iter()
            .find(|tool| tool["function"]["name"] == "run_shell")
            .unwrap();
        let properties = &shell["function"]["parameters"]["properties"];
        assert_eq!(properties["persistent"]["type"], "boolean");

        perms.set_tool_allowlist(["run_shell".to_string()]);
        let mut restricted = base.clone();
        assert!(!offer_to_subagent(&mut restricted, &perms));
        assert_eq!(restricted, base);
    }

    #[tokio::test]
    async fn a_subagent_reaches_only_the_commands_it_started() {
        let commands = SubagentCommands::default();
        commands.add("sh-own", false);
        commands.add("sh-goes-on", true);
        assert_eq!(commands.awaited(), ["sh-own"]);
        let state = AppState::default();
        for args in [json!({ "id": "sh-of-the-turn" }), json!({})] {
            for result in [
                commands.output(&state, &args).await,
                commands.kill(&state, &args).await,
            ] {
                assert!(result.unwrap_err().starts_with("You started no"));
            }
        }
        commands.told("sh-own");
        assert!(commands.awaited().is_empty());
        let nowhere = Path::new("/nowhere");
        assert_eq!(commands.news_within(nowhere, REPORT_WAITS).await, None);
    }

    #[test]
    fn a_turn_without_the_background_tools_is_told_nothing() {
        let tools = [json!({ "function": { "name": "run_shell" } })];
        assert!(CommandList::for_turn(&AppState::default(), &tools).is_none());
    }

    #[test]
    fn a_later_turn_learns_the_ids_of_what_still_runs() {
        assert!(describe(&[]).starts_with("None is running"));
    }
}
