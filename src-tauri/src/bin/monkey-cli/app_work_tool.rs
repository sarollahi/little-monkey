//! `wait_for_run`, `read_run_artifact`, `cancel_run` and `change_chat`: a chat turn
//! of the desktop app works with what the app does beside it.
//!
//! [`crate::app_status_tool`] says which runs there are, and the same rule about the
//! open folders holds here. Everything is named by an id that a tool has given out,
//! never by a path, a command or a query.
//!
//! The first two only look. The other two change something, so they ask like every
//! other change, and **Plan** refuses them. A run cannot stop itself or what started
//! it. A chat can be renamed, pinned and archived, all of which the user can take
//! back with a click; there is no way to delete one.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use little_monkey_lib::artifact_store::{ArtifactStore, ArtifactStoreError};
use little_monkey_lib::chat_requests::{self, Change};
use little_monkey_lib::chat_search;
use little_monkey_lib::process_table::{
    ProcessFilter, ProcessKind, ProcessRecord, ProcessSignal, MAX_LIST_LIMIT,
};
use little_monkey_lib::run_ledger::{RunLedger, StoredRun};
use little_monkey_lib::run_protocol::{RunEvent, RunKind, RunStatus};
use little_monkey_lib::AppState;
use serde_json::{json, Value};

use crate::app_status_tool::{date, model, token, Runs, EVENTS_PER_READ};
use crate::chat::ChatOptions;
use crate::durable_run::unix_time_ms;
use crate::permission::TerminalPermissions;

const WAIT: &str = "wait_for_run";
const ARTIFACT: &str = "read_run_artifact";
const CANCEL: &str = "cancel_run";
const CHAT: &str = "change_chat";
pub const NAMES: [&str; 4] = [WAIT, ARTIFACT, CANCEL, CHAT];

const DEFAULT_WAIT_SECONDS: u64 = 60;
const MAX_WAIT_SECONDS: u64 = 600;
const LOOK_INTERVAL: Duration = Duration::from_secs(1);
const MAX_LISTED_ARTIFACTS: usize = 50;
const MAX_ARTIFACT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_TEXT_CHARS: usize = 20_000;
const MAX_TITLE_CHARS: usize = 80;
/// More than any real chain of runs that started each other.
const MAX_ANCESTORS: usize = 32;
const CANCEL_REASON: &str = "Stopped by the agent of a chat";

/// The tools of this turn. A chat can only be changed while the app is there to do it.
pub fn definitions(options: &ChatOptions) -> Vec<Value> {
    let app_is_open = crate::app_data_dir().is_some_and(|data| chat_requests::is_available(&data));
    described(options.chat_search.is_some(), app_is_open)
}

fn described(older_chats: bool, app_is_open: bool) -> Vec<Value> {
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
    let run_id = json!({ "type": "string", "description": "The run_id from list_runs." });
    let mut tools = vec![
        tool(
            WAIT,
            "Wait until a run from list_runs has ended, and get its state. It returns earlier if the run needs the user, and at the latest after the given time, so look at \"ended\". Use it only if you need the run's result to go on.",
            json!({
                "run_id": run_id,
                "seconds": { "type": "integer", "description": "How long to wait at most, 1-600 (default 60)." }
            }),
            json!(["run_id"]),
        ),
        tool(
            ARTIFACT,
            "Read what a background task, scheduled job, workflow or sandboxed command from list_runs has produced, such as a patch or a log. Without \"artifact\" it lists what there is. Only text can be read.",
            json!({
                "run_id": run_id,
                "artifact": { "type": "integer", "description": "The artifact's number from the list." },
                "from": { "type": "integer", "description": "The character to start at: next_from of the last result." }
            }),
            json!(["run_id"]),
        ),
        tool(
            CANCEL,
            "Stop a run from list_runs that has not ended. What it has done so far stays. Only if the user wants it stopped. It cannot stop this answer. The run may need a moment to end: use wait_for_run if that matters.",
            json!({ "run_id": run_id }),
            json!(["run_id"]),
        ),
    ];
    if app_is_open {
        let mut properties = json!({
            "change": { "type": "string", "enum": ["rename", "pin", "unpin", "archive", "unarchive"] },
            "title": { "type": "string", "description": "For rename: the new title, at most 80 characters." }
        });
        let which = if older_chats {
            properties["chat_id"] = json!({ "type": "string", "description": "The chat_id from search_chats. Without it, this chat." });
            "this chat, or an older one from search_chats"
        } else {
            "this chat"
        };
        tools.push(tool(
            CHAT,
            &format!("Rename, pin or archive {which}. Only if the user asks for it. An archived chat is kept and can be brought back. Chats cannot be deleted."),
            properties,
            json!(["change"]),
        ));
    }
    tools
}

pub async fn run(
    state: &AppState,
    perms: &mut TerminalPermissions,
    options: &ChatOptions,
    name: &str,
    args: &Value,
) -> Result<Value, String> {
    if name == CHAT {
        let data = crate::app_data_dir().ok_or("Could not resolve the app data directory")?;
        return change_chat(&data, perms, options, args).await;
    }
    let runs = Runs::here(state, perms)?;
    let run_id = args["run_id"].as_str().unwrap_or_default();
    match name {
        WAIT => {
            let seconds = args["seconds"].as_u64().unwrap_or(DEFAULT_WAIT_SECONDS);
            let limit = Duration::from_secs(seconds.clamp(1, MAX_WAIT_SECONDS));
            wait(&runs, run_id, limit).await
        }
        ARTIFACT => read_artifact(&runs, run_id, &args["artifact"], args["from"].as_u64()),
        _ => cancel(&runs, perms, run_id).await,
    }
}

// ------------------------------------------------------------------- waiting

async fn wait(runs: &Runs, run_id: &str, limit: Duration) -> Result<Value, String> {
    {
        let ledger = runs.ledger()?;
        let run = runs.find(&ledger, run_id)?;
        if !run.status.is_terminal() && is_this_or_above(runs, &ledger, run_id)? {
            return Err(
                "This answer is part of that run, so it would wait for itself.".to_string(),
            );
        }
    }
    let begun = Instant::now();
    loop {
        // Looked up anew each time, and not kept open while nothing happens.
        let (status, described) = {
            let ledger = runs.ledger()?;
            let run = runs.find(&ledger, run_id)?;
            let job = runs.jobs()?;
            let described = runs.describe(&ledger, &run, job.get(run_id))?;
            (run.status, described)
        };
        let over = begun.elapsed() >= limit;
        let needs_the_user = match status {
            RunStatus::WaitingForPermission => Some("The run waits for an answer of the user."),
            RunStatus::Paused => Some("The run is paused, and only the user can let it go on."),
            _ => None,
        };
        if status.is_terminal() || needs_the_user.is_some() || over {
            let mut result = json!({
                "ended": status.is_terminal(),
                "waited_seconds": begun.elapsed().as_secs(),
                "run": described,
            });
            if let Some(why) = needs_the_user {
                result["note"] = json!(why);
            } else if !status.is_terminal() {
                result["note"] = json!("The time is over and the run goes on.");
            }
            return Ok(result);
        }
        tokio::time::sleep(LOOK_INTERVAL.min(limit.saturating_sub(begun.elapsed()))).await;
    }
}

/// Whether `run_id` is the run of this turn, or one that started it.
fn is_this_or_above(runs: &Runs, ledger: &RunLedger, run_id: &str) -> Result<bool, String> {
    // Without its own id, a turn could not tell.
    let this_run = runs
        .this_run
        .as_deref()
        .ok_or("This turn has no run of its own, so it cannot do that.")?;
    if this_run == run_id {
        return Ok(true);
    }
    let table = ledger.process_table();
    let live = table
        .list(&ProcessFilter {
            live_only: true,
            limit: Some(MAX_LIST_LIMIT),
            ..ProcessFilter::default()
        })
        .map_err(|error| error.to_string())?;
    let mut above: Vec<String> = live
        .iter()
        .filter(|process| is_of(process, this_run))
        .filter_map(|process| process.parent_process_id.clone())
        .collect();
    let mut seen = HashSet::new();
    while let Some(id) = above.pop() {
        if seen.len() == MAX_ANCESTORS || !seen.insert(id.clone()) {
            continue;
        }
        let Some(process) = table.get(&id).map_err(|error| error.to_string())? else {
            continue;
        };
        if is_of(&process, run_id) {
            return Ok(true);
        }
        above.extend(process.parent_process_id);
    }
    Ok(false)
}

fn is_of(process: &ProcessRecord, run_id: &str) -> bool {
    process.run_id.as_deref() == Some(run_id) || process.external_id == run_id
}

// ---------------------------------------------------------------- cancelling

/// Who can end a run.
enum Stopper {
    /// The background runner, which has it as a job.
    Runner,
    /// The app's window, which looks for such a request every two seconds.
    Window { process_id: String },
}

async fn cancel(
    runs: &Runs,
    perms: &mut TerminalPermissions,
    run_id: &str,
) -> Result<Value, String> {
    let question = {
        let ledger = runs.ledger()?;
        let run = runs.find(&ledger, run_id)?;
        if is_this_or_above(runs, &ledger, run_id)? {
            return Err("This answer is part of that run, so it cannot stop it. The user can, with the Stop button.".to_string());
        }
        if run.status.is_terminal() {
            return Ok(already_over(&run));
        }
        // Before the user is asked for something that cannot be done.
        stopper(runs, &ledger, run_id)?;
        ask_to_stop(&run)
    };
    // A yes "for this run" is one for stopping this one run, and no other.
    perms
        .request_openly(CANCEL, run_id, &question, &question)
        .await?;

    // The user may have taken a while.
    let ledger = runs.ledger()?;
    let run = runs.find(&ledger, run_id)?;
    if run.status.is_terminal() {
        return Ok(already_over(&run));
    }
    match stopper(runs, &ledger, run_id)? {
        Stopper::Runner => crate::daemon::cancel_run_at(&runs.paths, run_id, CANCEL_REASON)?,
        Stopper::Window { process_id } => {
            let now = i64::try_from(unix_time_ms()?).map_err(|error| error.to_string())?;
            ledger
                .process_table()
                .signal(&process_id, ProcessSignal::Stop, Some(CANCEL_REASON), now)
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(json!({ "run_id": run_id, "stop_requested": true }))
}

fn already_over(run: &StoredRun) -> Value {
    json!({
        "run_id": run.spec.run_id,
        "stop_requested": false,
        "state": token(&run.status),
        "note": "The run had ended before.",
    })
}

fn stopper(runs: &Runs, ledger: &RunLedger, run_id: &str) -> Result<Stopper, String> {
    if runs.jobs()?.contains_key(run_id) {
        return Ok(Stopper::Runner);
    }
    let live = ledger
        .process_table()
        .list(&ProcessFilter {
            // The kinds that `processSignalDelivery.ts` ends.
            kinds: vec![
                ProcessKind::ChatTurn,
                ProcessKind::CrewMember,
                ProcessKind::SideTask,
                ProcessKind::WorkflowRun,
            ],
            live_only: true,
            limit: Some(MAX_LIST_LIMIT),
            ..ProcessFilter::default()
        })
        .map_err(|error| error.to_string())?;
    live.into_iter()
        .find(|process| is_of(process, run_id))
        .map(|process| Stopper::Window {
            process_id: process.process_id,
        })
        .ok_or_else(|| {
            "This run cannot be stopped from a chat. Tell the user to stop it where it was started."
                .to_string()
        })
}

fn ask_to_stop(run: &StoredRun) -> String {
    let spec = &run.spec;
    let begun = date(spec.created_at_ms).unwrap_or_default();
    format!(
        "Stop this {}? It was started at {begun} with the model {}, and its id is {}.",
        token(&spec.kind).replace('_', " "),
        one_line(model(&spec.target)),
        spec.run_id
    )
}

// ----------------------------------------------------------------- artifacts

struct Artifact {
    blob: String,
    name: String,
    kind: String,
    media_type: String,
    bytes: u64,
}

fn read_artifact(
    runs: &Runs,
    run_id: &str,
    wanted: &Value,
    from: Option<u64>,
) -> Result<Value, String> {
    let ledger = runs.ledger()?;
    let run = runs.find(&ledger, run_id)?;
    if runs.this_run.as_deref() != Some(run_id) && !may_show_results(&run.spec.kind) {
        return Err("What this run produced belongs to another chat or to a session with the screen, so it cannot be read here.".to_string());
    }
    let artifacts = artifacts(&ledger, run_id)?;
    let Some(number) = number(wanted)? else {
        return Ok(listed(run_id, &artifacts));
    };
    let artifact = number
        .checked_sub(1)
        .and_then(|index| artifacts.get(index))
        .ok_or_else(|| {
            format!(
                "There is no artifact {number}. This run has {}.",
                artifacts.len()
            )
        })?;
    let text = text_of(runs, artifact)?;
    let from = from.map_or(0, |from| usize::try_from(from).unwrap_or(usize::MAX));
    let part: String = text.chars().skip(from).take(MAX_TEXT_CHARS).collect();
    let next = from.saturating_add(part.chars().count());
    let mut read = json!({
        "run_id": run_id,
        "artifact": number,
        "name": artifact.name,
        "text": part,
    });
    if text.chars().nth(next).is_some() {
        read["next_from"] = json!(next);
    }
    Ok(read)
}

/// The app's own work. What the answer of another chat produced is that chat's
/// content, and a session with the screen has pictures of all that was open. Named
/// one by one, so that a new kind stays closed until somebody has thought about it.
fn may_show_results(kind: &RunKind) -> bool {
    matches!(
        kind,
        RunKind::Workflow
            | RunKind::Scheduled
            | RunKind::Background
            | RunKind::AutonomousTask
            | RunKind::Sandboxed
    )
}

/// Models write a number as a text, too.
fn number(wanted: &Value) -> Result<Option<usize>, String> {
    if wanted.is_null() {
        return Ok(None);
    }
    let number = wanted
        .as_u64()
        .and_then(|number| usize::try_from(number).ok())
        .or_else(|| wanted.as_str()?.trim().parse().ok());
    number
        .map(Some)
        .ok_or_else(|| "\"artifact\" is the number from the list.".to_string())
}

fn artifacts(ledger: &RunLedger, run_id: &str) -> Result<Vec<Artifact>, String> {
    let mut found: Vec<Artifact> = Vec::new();
    let mut after = 0;
    loop {
        let events = ledger
            .load_events(run_id, after, EVENTS_PER_READ)
            .map_err(|error| error.to_string())?;
        let Some(last) = events.last() else { break };
        after = last.sequence;
        for envelope in events {
            if let RunEvent::ArtifactAdded {
                artifact_id: _,
                kind,
                name,
                media_type,
                content_sha256,
                size_bytes,
            } = envelope.event
            {
                found.push(Artifact {
                    blob: content_sha256,
                    name: one_line(&name),
                    kind: token(&kind),
                    media_type: one_line(&media_type),
                    bytes: size_bytes,
                });
            }
        }
    }
    Ok(found)
}

fn listed(run_id: &str, artifacts: &[Artifact]) -> Value {
    // The newest are the results, so what is left out is at the beginning.
    let earlier = artifacts.len().saturating_sub(MAX_LISTED_ARTIFACTS);
    let shown: Vec<Value> = artifacts
        .iter()
        .enumerate()
        .skip(earlier)
        .map(|(index, artifact)| {
            json!({
                "artifact": index + 1,
                "name": artifact.name,
                "kind": artifact.kind,
                "type": artifact.media_type,
                "bytes": artifact.bytes,
            })
        })
        .collect();
    let mut listed = json!({ "run_id": run_id, "artifacts": shown });
    if earlier > 0 {
        listed["earlier_ones_left_out"] = json!(earlier);
    }
    listed
}

fn text_of(runs: &Runs, artifact: &Artifact) -> Result<String, String> {
    let too_large = || {
        format!(
            "\"{}\" is larger than {} MB and cannot be read here.",
            artifact.name,
            MAX_ARTIFACT_BYTES / 1024 / 1024
        )
    };
    let gone = || format!("The content of \"{}\" is no longer kept.", artifact.name);
    if artifact.bytes > MAX_ARTIFACT_BYTES {
        return Err(too_large());
    }
    let content = runs
        .paths
        .ledger_db
        .parent()
        .map(|data| data.join("content-v1"))
        .filter(|content| content.is_dir())
        .ok_or_else(gone)?;
    let store = ArtifactStore::with_max_blob_size(content, MAX_ARTIFACT_BYTES)
        .map_err(|error| error.to_string())?;
    let bytes = store.read(&artifact.blob).map_err(|error| match error {
        ArtifactStoreError::BlobNotFound { .. } => gone(),
        ArtifactStoreError::BlobTooLarge { .. } => too_large(),
        // The store's own words name a file of the app.
        _ => format!("The content of \"{}\" could not be read.", artifact.name),
    })?;
    String::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains('\0'))
        .ok_or_else(|| {
            format!(
                "\"{}\" ({}) is not text and cannot be read here.",
                artifact.name, artifact.media_type
            )
        })
}

// --------------------------------------------------------------------- chats

async fn change_chat(
    data: &Path,
    perms: &mut TerminalPermissions,
    options: &ChatOptions,
    args: &Value,
) -> Result<Value, String> {
    let (change, other) = parse_change(options, args)?;
    if !chat_requests::is_available(data) {
        return Err("The Little Monkey window is closed, so no chat can be changed.".to_string());
    }
    let question = ask_to_change(&change, other.as_ref().map(|(_, title)| title.as_str()));
    let chat = other.map_or_else(|| options.chat_id.clone(), |(id, _)| id);
    // A yes "for this run" is one for this change of this chat.
    let kind = format!("{} {chat}", word(&change));
    perms
        .request_openly(CHAT, &kind, &question, &question)
        .await?;
    let done = change.clone();
    let data = data.to_path_buf();
    tokio::task::spawn_blocking(move || chat_requests::request(&data, &chat, &change))
        .await
        .map_err(|error| error.to_string())??;
    Ok(match done {
        Change::Rename { title } => json!({ "done": "rename", "title": title }),
        other => json!({ "done": word(&other) }),
    })
}

/// What to change, and the id and title of the chat if it is not this one.
fn parse_change(
    options: &ChatOptions,
    args: &Value,
) -> Result<(Change, Option<(String, String)>), String> {
    let change = match args["change"].as_str().unwrap_or_default() {
        "rename" => {
            let title = one_line(args["title"].as_str().unwrap_or_default());
            let title: String = title.chars().take(MAX_TITLE_CHARS).collect();
            if title.trim().is_empty() {
                return Err("rename needs a title".to_string());
            }
            Change::Rename {
                title: title.trim().to_string(),
            }
        }
        "pin" => Change::Pin,
        "unpin" => Change::Unpin,
        "archive" => Change::Archive,
        "unarchive" => Change::Unarchive,
        other => {
            return Err(format!(
                "Unknown change '{}'. Use rename, pin, unpin, archive or unarchive.",
                one_line(other)
            ))
        }
    };
    let chat_id = args["chat_id"].as_str().unwrap_or_default().trim();
    if chat_id.is_empty() || chat_id == options.chat_id {
        if options.chat_id.is_empty() {
            return Err("This turn belongs to no chat.".to_string());
        }
        return Ok((change, None));
    }
    // Which other chats there are is only for a turn that may look into them.
    let Some(scope) = &options.chat_search else {
        return Err("Only this chat can be changed: looking into older chats is turned off in the settings.".to_string());
    };
    let title = chat_search::read_chat(scope, chat_id, 0)
        .map_err(|_| format!("There is no older chat \"{}\" here.", one_line(chat_id)))?
        .title;
    Ok((change, Some((chat_id.to_string(), one_line(&title)))))
}

fn word(change: &Change) -> &'static str {
    match change {
        Change::Rename { .. } => "rename",
        Change::Pin => "pin",
        Change::Unpin => "unpin",
        Change::Archive => "archive",
        Change::Unarchive => "unarchive",
    }
}

fn ask_to_change(change: &Change, other: Option<&str>) -> String {
    let quoted = |text: &str| format!("\"{}\"", text.replace('"', "'"));
    let chat = match other {
        Some(title) => format!("the chat {}", quoted(title)),
        None => "this chat".to_string(),
    };
    match change {
        Change::Rename { title } => format!("Rename {chat} to {}?", quoted(title)),
        Change::Pin => format!("Pin {chat}?"),
        Change::Unpin => format!("Unpin {chat}?"),
        Change::Archive => format!("Archive {chat}?"),
        Change::Unarchive => format!("Bring {chat} back from the archive?"),
    }
}

/// Names come from models, files and other programs, and a question shows them.
fn one_line(text: &str) -> String {
    let hides = |letter: char| {
        letter.is_control()
            || matches!(letter, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
    };
    let visible: String = text
        .chars()
        .map(|letter| if letter.is_whitespace() { ' ' } else { letter })
        .filter(|letter| !hides(*letter))
        .collect();
    let line = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(200).collect()
}

#[cfg(test)]
#[path = "app_work_tool_tests.rs"]
mod tests;
