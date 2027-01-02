//! `list_runs`, `read_run` and `list_mcp_servers`: what the app itself is doing
//! and has done, for a chat turn of the desktop app, its subagents and the
//! schedules that the user made.
//!
//! Read-only, and about facts only: states, times, tool names, errors, counts.
//! What was asked and answered in a run is another chat's content, which a turn
//! may only see through `search_chats`, and only if the user turned that on. How
//! an MCP server is started or reached may hold a secret, so that stays out too.
//!
//! These are named tools and not routes of the local web server, which keeps
//! everything an agent can do off the network on purpose.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use little_monkey_lib::mcp::{McpServerEntry, McpTransport};
use little_monkey_lib::run_ledger::{RunLedger, StoredRun};
use little_monkey_lib::run_protocol::{
    ModelTargetSnapshot, RecoveryKind, RunEvent, RunEventEnvelope, RunStatus,
};
use little_monkey_lib::AppState;
use serde_json::{json, Value};

use crate::daemon::ledger::SharedLedger;
use crate::daemon::store::{DaemonJob, DaemonPaths, DaemonStore};
use crate::permission::TerminalPermissions;

pub const NAMES: [&str; 3] = ["list_runs", "read_run", "list_mcp_servers"];

const DEFAULT_RUNS: usize = 10;
const MAX_RUNS: usize = 30;
/// How far back the list looks for runs of the open folders. It says so when there
/// is more.
const RUNS_LOOKED_AT: usize = 1_000;
pub const EVENTS_PER_READ: usize = 500;
const MAX_STEPS: usize = 80;
const MAX_REASON_CHARS: usize = 400;
const ACTIVE: [RunStatus; 5] = [
    RunStatus::Queued,
    RunStatus::Running,
    RunStatus::WaitingForPermission,
    RunStatus::Paused,
    RunStatus::Cancelling,
];
const FAILED: [RunStatus; 2] = [RunStatus::Failed, RunStatus::NeedsReconciliation];

/// Whether this process carries out a schedule.
///
/// Only the record of what queued the job can say so. A message, a web request or
/// a GitHub event also starts a run that nobody watches, but there somebody else
/// wrote what it works on, and must not learn from it what this app does.
pub fn is_scheduled() -> bool {
    std::env::var("LITTLE_MONKEY_DAEMON_JOB_ID").is_ok_and(|job| {
        DaemonPaths::resolve().is_ok_and(|paths| was_scheduled(&paths, &job).unwrap_or(false))
    })
}

fn was_scheduled(paths: &DaemonPaths, job: &str) -> Result<bool, String> {
    let Some(trigger) = DaemonStore::open(paths)?.trigger_for_job(job)? else {
        return Ok(false);
    };
    let trigger = SharedLedger::open(&paths.ledger_db)?.trigger(&trigger)?;
    Ok(trigger.is_some_and(|trigger| trigger.kind == "cron"))
}

pub fn definitions() -> Vec<Value> {
    let tool = |name: &str, description: &str, properties: Value, required: Value| {
        json!({
            "type": "function",
            "function": {
                "name": name,
                "description": description,
                "parameters": {
                    "type": "object",
                    "properties": properties,
                    "required": required,
                    "additionalProperties": false
                }
            }
        })
    };
    vec![
        tool(
            NAMES[0],
            "List what this app is running or has run lately in the open folder: chat answers, scheduled jobs, workflows and background tasks, newest first, each with its id, state, model, times, and why it waits or failed. Use it when the user asks about the state of the app's own work. It does not say what a run was asked or answered.",
            json!({
                "state": { "type": "string", "enum": ["all", "active", "failed"], "description": "active: not ended yet. Default: all." },
                "max_results": { "type": "integer", "description": "Maximum number of runs to return, 1-30 (default 10)." }
            }),
            json!([]),
        ),
        tool(
            NAMES[1],
            "Read how one run from list_runs went: the tools it called with outcome and duration, its checks, a switch to another model and the reason for it, token use, and why it ended. Without the content of calls and answers.",
            json!({ "run_id": { "type": "string", "description": "The run_id from list_runs." } }),
            json!(["run_id"]),
        ),
        tool(
            NAMES[2],
            "List the MCP servers set up in this app, whether each is turned on and connected in this answer, and the names of its tools. Use it when the user asks why a connected tool is missing.",
            json!({}),
            json!([]),
        ),
    ]
}

pub async fn run(
    state: &AppState,
    perms: &TerminalPermissions,
    name: &str,
    args: &Value,
) -> Result<Value, String> {
    if name == NAMES[2] {
        let connected = state
            .mcp
            .lock()
            .await
            .iter()
            .map(|(id, connection)| {
                let tools = connection.tools.iter().map(|tool| tool.name.clone());
                (id.clone(), tools.collect())
            })
            .collect();
        return Ok(describe_servers(
            &crate::mcp_cli::load_all_servers_strict()?,
            &connected,
        ));
    }
    let runs = Runs::here(state, perms)?;
    if name == NAMES[0] {
        runs.list(
            args["state"].as_str().unwrap_or("all"),
            args["max_results"].as_u64(),
        )
    } else {
        runs.read(args["run_id"].as_str().unwrap_or_default())
    }
}

fn open_folders(state: &AppState) -> Result<Vec<PathBuf>, String> {
    let roots = state
        .workspace_roots
        .lock()
        .map_err(|_| "Workspace roots lock poisoned".to_string())?;
    Ok(roots.iter().map(|root| real_path(&root.path)).collect())
}

/// The path to compare. A folder that is gone keeps the name it had.
fn real_path(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn describe_servers(servers: &[McpServerEntry], connected: &HashMap<String, Vec<String>>) -> Value {
    let servers: Vec<Value> = servers
        .iter()
        .map(|server| {
            let tools = connected.get(&server.id);
            let allowed = |tool: &&String| {
                server
                    .tool_allowlist
                    .as_ref()
                    .is_none_or(|allowed| allowed.contains(tool))
            };
            let mut described = json!({
                "id": server.id,
                "name": server.label,
                "kind": match server.transport {
                    McpTransport::Stdio { .. } => "program on this computer",
                    McpTransport::Http { .. } => "web address",
                },
                "state": match (server.enabled, tools) {
                    (_, Some(_)) => "connected in this answer",
                    (true, None) => "turned on, not used in this answer",
                    (false, None) => "turned off",
                },
            });
            if let Some(tools) = tools {
                described["tools"] = json!(tools.iter().filter(allowed).collect::<Vec<_>>());
                described["tools_turned_off"] = json!(tools
                    .iter()
                    .filter(|tool| !allowed(tool))
                    .collect::<Vec<_>>());
            }
            described
        })
        .collect();
    json!({ "servers": servers })
}

/// The runs that a turn may know of.
pub struct Runs {
    pub paths: DaemonPaths,
    pub folders: Vec<PathBuf>,
    pub this_run: Option<String>,
    pub look_at: usize,
}

impl Runs {
    pub fn here(state: &AppState, perms: &TerminalPermissions) -> Result<Self, String> {
        Ok(Self {
            paths: DaemonPaths::resolve()?,
            folders: open_folders(state)?,
            this_run: perms.event_sink().map(|sink| sink.run_id()),
            look_at: RUNS_LOOKED_AT,
        })
    }

    pub fn ledger(&self) -> Result<RunLedger, String> {
        RunLedger::open(&self.paths.ledger_db).map_err(|error| error.to_string())
    }

    /// A run belongs here if every folder it could use is open, so that nothing
    /// is said about a folder that is not. A chat without a folder has the runs
    /// without one.
    fn in_scope(&self, ledger: &RunLedger, run: &StoredRun) -> Result<bool, String> {
        let Some(workspace) = &run.spec.workspace else {
            return Ok(self.folders.is_empty());
        };
        let open = |path: &Path| self.folders.contains(&real_path(path));
        let mut elsewhere = workspace
            .roots
            .iter()
            .map(|root| root.canonical_path.as_str())
            .filter(|path| !open(Path::new(path)))
            .peekable();
        if elsewhere.peek().is_none() {
            return Ok(true);
        }
        // A job that a GitHub trigger started works in a worktree of the project,
        // which the runner keeps in a folder of its own.
        let worktree = ledger
            .owned_worktree(&run.spec.run_id)
            .map_err(|error| error.to_string())?;
        let Some((worktree, git_dir)) = worktree else {
            return Ok(false);
        };
        let git_dir = Path::new(&git_dir);
        let of_an_open_folder = git_dir.ends_with(".git") && git_dir.parent().is_some_and(open);
        Ok(of_an_open_folder && elsewhere.all(|path| path == worktree))
    }

    /// The background runner's side of the runs that have not ended.
    pub fn jobs(&self) -> Result<HashMap<String, DaemonJob>, String> {
        // Opening it would create it.
        if !self.paths.state_db.exists() {
            return Ok(HashMap::new());
        }
        let jobs = DaemonStore::open(&self.paths)?.nonterminal_jobs()?;
        Ok(jobs
            .into_iter()
            .filter_map(|job| Some((job.run_id.clone()?, job)))
            .collect())
    }

    fn list(&self, state: &str, max: Option<u64>) -> Result<Value, String> {
        let max = max.map_or(DEFAULT_RUNS, |max| max.clamp(1, MAX_RUNS as u64) as usize);
        let ledger = self.ledger()?;
        let jobs = self.jobs()?;
        let looked_at = match state {
            "active" => ledger.list_runs_with_status(&ACTIVE, self.look_at),
            "failed" => ledger.list_runs_with_status(&FAILED, self.look_at),
            _ => ledger.list_runs(self.look_at, false),
        }
        .map_err(|error| error.to_string())?;
        let looked_back_to = looked_at
            .last()
            .filter(|_| looked_at.len() == self.look_at)
            .and_then(|oldest| date(oldest.spec.created_at_ms));
        let mut found = Vec::new();
        for run in looked_at {
            if self.in_scope(&ledger, &run)? {
                found.push(run);
            }
        }
        let more = found.len().saturating_sub(max);
        found.truncate(max);
        let runs = found
            .iter()
            .map(|run| self.describe(&ledger, run, jobs.get(&run.spec.run_id)))
            .collect::<Result<Vec<_>, _>>()?;
        let mut listed = json!({
            "covers": if self.folders.is_empty() {
                "runs without a folder"
            } else {
                "runs in the folders open here"
            },
            "runs": runs,
            "more": more,
        });
        if let Some(date) = looked_back_to {
            listed["not_looked_at"] = json!(format!("runs created before {date}"));
        }
        Ok(listed)
    }

    pub fn describe(
        &self,
        ledger: &RunLedger,
        run: &StoredRun,
        job: Option<&DaemonJob>,
    ) -> Result<Value, String> {
        let spec = &run.spec;
        let mut described = json!({
            "run_id": spec.run_id,
            "kind": token(&spec.kind),
            "state": token(&run.status),
            "model": model(&spec.target),
            "created": date(spec.created_at_ms),
            "last_change": date(run.updated_at_ms),
        });
        if self.this_run.as_ref() == Some(&spec.run_id) {
            described["this_answer"] = json!(true);
        }
        if let Some(reason) = job.and_then(|job| job.hold_reason.as_deref()) {
            described["waits_because"] = json!(short(reason));
        }
        if let Some(job) = job.filter(|job| job.attempt > 1) {
            described["attempt"] = json!(format!("{} of {}", job.attempt, job.max_attempts));
        }
        if let Some(last) = run.terminal_sequence {
            let events = ledger
                .load_events(&spec.run_id, last.saturating_sub(1), 1)
                .map_err(|error| error.to_string())?;
            if let Some(reason) = events.first().and_then(|event| end_reason(&event.event)) {
                described["reason"] = json!(reason);
            }
        }
        Ok(described)
    }

    /// The run with this id, if the turn may know of it.
    pub fn find(&self, ledger: &RunLedger, run_id: &str) -> Result<StoredRun, String> {
        // Does not say which: that a run of another folder exists is not this turn's
        // business.
        let missing = || format!("There is no run \"{run_id}\" here.");
        let run = ledger
            .load_run(run_id)
            .map_err(|error| error.to_string())?
            .ok_or_else(missing)?;
        if !self.in_scope(ledger, &run)? {
            return Err(missing());
        }
        Ok(run)
    }

    fn read(&self, run_id: &str) -> Result<Value, String> {
        let ledger = self.ledger()?;
        let run = self.find(&ledger, run_id)?;
        let mut described = self.describe(&ledger, &run, self.jobs()?.get(run_id))?;
        let mut course = Course::default();
        let mut after = 0;
        loop {
            let events = ledger
                .load_events(run_id, after, EVENTS_PER_READ)
                .map_err(|error| error.to_string())?;
            let Some(last) = events.last() else { break };
            after = last.sequence;
            events.iter().for_each(|event| course.add(event));
        }
        course.describe(&mut described);
        Ok(described)
    }
}

struct Step {
    id: String,
    tool: String,
    outcome: Option<String>,
    duration_ms: Option<u64>,
}

/// What a run's events say about how it went.
#[derive(Default)]
struct Course {
    started_at_ms: Option<u64>,
    steps: Vec<Step>,
    checks: Vec<Value>,
    recoveries: Vec<Value>,
    last_model: Option<String>,
    usage: Option<Value>,
    /// Permission questions without an answer, and the tool each is about.
    asking: Vec<(String, String)>,
}

impl Course {
    fn add(&mut self, envelope: &RunEventEnvelope) {
        match &envelope.event {
            RunEvent::Started { .. } => {
                self.started_at_ms.get_or_insert(envelope.occurred_at_ms);
            }
            RunEvent::ToolProposed {
                tool_call_id,
                tool_name,
                ..
            } => self.steps.push(Step {
                id: tool_call_id.clone(),
                tool: tool_name.clone(),
                outcome: None,
                duration_ms: None,
            }),
            RunEvent::ToolFinished {
                tool_call_id,
                outcome,
                duration_ms,
                ..
            } => {
                let step = self.steps.iter_mut().rev();
                if let Some(step) = step.into_iter().find(|step| step.id == *tool_call_id) {
                    step.outcome = Some(token(outcome));
                    step.duration_ms = Some(*duration_ms);
                }
            }
            RunEvent::PermissionRequested {
                request_id,
                tool_name,
                ..
            } => self.asking.push((request_id.clone(), tool_name.clone())),
            RunEvent::PermissionDecided { request_id, .. } => {
                self.asking.retain(|(id, _)| id != request_id);
            }
            RunEvent::VerificationFinished {
                name,
                passed,
                duration_ms,
                ..
            } => self.checks.push(json!({
                "check": short(name),
                "passed": passed,
                "duration_ms": duration_ms,
            })),
            RunEvent::RecoveryAttempted {
                kind,
                from,
                to,
                reason,
            } => {
                self.recoveries.push(json!({
                    "how": match kind {
                        RecoveryKind::AlternateTarget => "switched to another model",
                        RecoveryKind::LocalReadiness => "waited for the local model",
                    },
                    "from": short(from),
                    "to": short(to),
                    "reason": short(reason),
                    "at": date(envelope.occurred_at_ms),
                }));
                self.last_model = Some(short(to));
            }
            RunEvent::UsageRecorded { usage, .. } | RunEvent::Completed { usage, .. } => {
                self.usage = serde_json::to_value(usage).ok();
            }
            _ => {}
        }
        if envelope.event.terminal_status().is_some() {
            self.asking.clear();
        }
    }

    fn describe(self, described: &mut Value) {
        if let Some(started) = self.started_at_ms {
            described["started"] = json!(date(started));
        }
        let earlier = self.steps.len().saturating_sub(MAX_STEPS);
        if earlier > 0 {
            described["earlier_steps_left_out"] = json!(earlier);
        }
        let steps = self.steps.into_iter().skip(earlier);
        described["steps"] = steps
            .map(|step| {
                json!({
                    "tool": step.tool,
                    "outcome": step.outcome.unwrap_or_else(|| "not finished".to_string()),
                    "duration_ms": step.duration_ms,
                })
            })
            .collect();
        if !self.checks.is_empty() {
            described["checks"] = json!(self.checks);
        }
        if !self.recoveries.is_empty() {
            described["recoveries"] = json!(self.recoveries);
            described["last_model"] = json!(self.last_model);
        }
        if let Some(usage) = self.usage {
            described["usage"] = usage;
        }
        if !self.asking.is_empty() {
            let tools: Vec<_> = self.asking.into_iter().map(|(_, tool)| tool).collect();
            described["waits_for_permission_to_use"] = json!(tools);
        }
    }
}

/// Why a run ended, unless it simply finished.
fn end_reason(event: &RunEvent) -> Option<String> {
    match event {
        RunEvent::Failed { code, message, .. } => {
            // A turn that was stopped ends with the notice about it and then, after
            // an empty line, what the model wrote: the answer of that chat.
            let notice = message
                .trim_start()
                .split("\n\n")
                .next()
                .unwrap_or_default();
            Some(short(&format!("{code}: {notice}")))
        }
        RunEvent::Cancelled { reason } => reason.as_deref().map(short),
        RunEvent::NeedsReconciliation { reason, .. } => Some(short(reason)),
        _ => None,
    }
}

pub fn model(target: &ModelTargetSnapshot) -> &str {
    match target {
        ModelTargetSnapshot::ManagedLlama { label, .. }
        | ModelTargetSnapshot::Ollama { label, .. }
        | ModelTargetSnapshot::Provider { label, .. } => label,
    }
}

/// The word the protocol writes for a state.
pub fn token(value: &impl serde::Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(word)) => word,
        _ => "unknown".to_string(),
    }
}

fn short(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(MAX_REASON_CHARS).collect()
}

pub fn date(at_ms: u64) -> Option<String> {
    let at = chrono::DateTime::from_timestamp_millis(i64::try_from(at_ms).ok()?)?;
    Some(at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

#[cfg(test)]
#[path = "app_status_tool_tests.rs"]
mod tests;
