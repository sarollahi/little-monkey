//! `run_program`: the model writes one short JavaScript program that uses the
//! other tools of the turn, instead of asking for them one message at a time.
//!
//! Only what the program returns comes back into the context window, so twenty
//! files can be read for one line of answer. What the program itself can do is in
//! [`little_monkey_lib::program_runtime`]; this module makes the calls that it
//! asks for. Each goes through [`agent::run_call`] like a call that the model
//! makes directly: the same permission question for exactly this operation, the
//! same events, the same checkpoint, one after another. A program is a way to ask
//! for tools and never a permission to use them.

use little_monkey_lib::program_runtime::{self, Failure, FailureKind, Program, Progress};
use little_monkey_lib::run_protocol::ToolOutcome;
use serde_json::{json, Value};

use crate::agent::{self, CallContext, CallEffects};
use crate::durable_run::safe_protocol_id;
use crate::permission::TerminalPermissions;
use crate::{remote_tools, tools_cli};

pub const NAME: &str = "run_program";

/// Offered in the turn, but not to a program. A plan is the user's to judge, and
/// each subagent is a turn of its own that a loop would start by the dozen.
const NOT_FOR_PROGRAMS: [&str; 4] = [NAME, "present_plan", "task", "workflow"];

/// Adds `run_program` to a turn's finished tools, unless the turn may not have it
/// or there is nothing for a program to use. Returns what programs may use.
pub fn offer(tools: &mut Vec<Value>, perms: &TerminalPermissions) -> Vec<String> {
    let usable: Vec<String> = tools
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .filter(|name| !NOT_FOR_PROGRAMS.contains(name))
        .map(str::to_string)
        .collect();
    if usable.is_empty() || !perms.tool_allowed(NAME) {
        return Vec::new();
    }
    tools.push(definition());
    usable
}

fn definition() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": NAME,
            "description": format!(
                "Run a short JavaScript program that uses your other tools, and get back only what it returns. Use it when several calls belong together: reading or searching many files, filtering or counting results, the same step for each item of a list. For a single call, or when you must see one result before you can decide the next step, use the tool directly.\n\nThe program is the body of an async function. Call a tool with `await tools.<name>({{…}})`, using the tool's own arguments; for a name with other characters write `tools[\"<name>\"]`. read_file gives the plain text without line numbers, a result that is JSON arrives as a value, and a failed call throws. Finish with `return` and JSON data, and return only what you need. `console.log` output is returned too.\n\nExample: const files = await tools.glob({{ pattern: \"src/**/*.ts\" }}); const found = []; for (const path of files) {{ const text = await tools.read_file({{ path }}); if (text.includes(\"TODO\")) found.push(path); }} return found;\n\nThere are no imports, timers, files, network or processes except through tools. At most {} tool calls per program. Tools ask the user for permission as always. Not available in a program: present_plan, task, workflow.",
                program_runtime::MAX_CALLS
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "source": {
                        "type": "string",
                        "description": "The JavaScript program."
                    }
                },
                "required": ["source"],
                "additionalProperties": false
            }
        }
    })
}

/// A call that a program made, for the model to know after a failure.
struct Made {
    tool: String,
    outcome: ToolOutcome,
}

/// Runs the program of one `run_program` call and returns the tool result.
///
/// An `Err` ends the turn, as it does for a direct call; everything that is wrong
/// with the program is part of the result.
pub async fn run(
    context: &CallContext<'_>,
    effects: &mut CallEffects<'_>,
    id: &str,
    arguments: &str,
    tools: &[String],
) -> Result<String, String> {
    let started = agent::begin_call(context, effects, id, NAME, arguments)?;
    let mut made = Vec::new();
    let (result, logs) = match source_of(arguments) {
        Ok(source) => carry_out(context, effects, id, source, tools, &mut made).await?,
        Err(failure) => (Err(failure), Vec::new()),
    };
    // Not read from the message: that may be a call's, and what became of each call
    // is recorded with the call.
    let outcome = if result.is_ok() {
        ToolOutcome::Succeeded
    } else {
        ToolOutcome::Failed
    };
    let content = report(result, &logs, &made);
    agent::finish_call(context, effects, id, &content, outcome, started)?;
    Ok(content)
}

fn source_of(arguments: &str) -> Result<String, Failure> {
    serde_json::from_str::<Value>(arguments)
        .ok()
        .and_then(|arguments| arguments["source"].as_str().map(str::to_string))
        .ok_or_else(|| Failure {
            kind: FailureKind::Source,
            message: "run_program needs the text \"source\" with the program.".to_string(),
        })
}

type Settled = Vec<(u64, Result<Value, String>)>;

async fn carry_out(
    context: &CallContext<'_>,
    effects: &mut CallEffects<'_>,
    id: &str,
    source: String,
    tools: &[String],
    made: &mut Vec<Made>,
) -> Result<(Result<Value, Failure>, Vec<String>), String> {
    let names = tools.to_vec();
    let mut program = match computing(move || Program::start(&source, &names)).await? {
        Ok(program) => program,
        Err(failure) => return Ok((Err(failure), Vec::new())),
    };
    let mut settled = Settled::new();
    loop {
        let (back, progress) = computing(move || {
            let progress = settled
                .iter()
                .try_for_each(|(call, result)| {
                    program.settle(*call, result.as_ref().map_err(String::as_str))
                })
                .and_then(|()| program.resume());
            (program, progress)
        })
        .await?;
        program = back;
        let result = match progress {
            Ok(Progress::Calls(calls)) => {
                settled = Settled::new();
                for call in calls {
                    // Where the call stands in the run, as for a direct one: a
                    // repeated run gives the same call the same id.
                    let call_id = safe_protocol_id("call", &format!("{id}.{}", made.len() + 1));
                    let answer = agent::run_call(
                        context,
                        effects,
                        &call_id,
                        &call.tool,
                        &call.arguments,
                        true,
                    )
                    .await?;
                    let result = as_value(&call.tool, answer.content, &answer.outcome);
                    made.push(Made {
                        tool: call.tool,
                        outcome: answer.outcome,
                    });
                    settled.push((call.id, result));
                }
                continue;
            }
            Ok(Progress::Returned(value)) => Ok(value),
            Err(failure) => Err(failure),
        };
        let logs = computing(move || program.logs()).await?;
        return Ok((result, logs));
    }
}

/// A program computes for up to its whole budget, which must not hold up the
/// other work of this process.
async fn computing<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| format!("The program could not be run: {error}"))
}

/// A tool result as the program gets it. Text that is a JSON list or object is
/// one, except in a file: that is always the text that the file has.
fn as_value(tool: &str, content: String, outcome: &ToolOutcome) -> Result<Value, String> {
    let parsed = if tool == "read_file" && *outcome == ToolOutcome::Succeeded {
        None
    } else {
        serde_json::from_str::<Value>(&content)
            .ok()
            .filter(|value| value.is_array() || value.is_object())
    };
    if *outcome == ToolOutcome::Succeeded {
        return Ok(parsed.unwrap_or(Value::String(content)));
    }
    Err(parsed
        .and_then(|value| value["error"].as_str().map(str::to_string))
        .unwrap_or(content))
}

/// Reads a file for a program: its text as it is, not the numbered lines that a
/// model is shown, and only cut where the program asked for a part.
pub async fn read_file(context: &CallContext<'_>, arguments: &str) -> Result<String, String> {
    let arguments: Value = serde_json::from_str(arguments).map_err(|error| error.to_string())?;
    match &context.options.remote_workspace {
        Some(remote) => remote_tools::read_plain(remote, &arguments).await,
        None => tools_cli::read_plain(context.state, &arguments, program_runtime::MAX_RESULT_BYTES),
    }
}

fn report(result: Result<Value, Failure>, logs: &[String], made: &[Made]) -> String {
    let (mut report, name, worth_naming): (_, _, fn(&Made) -> bool) = match result {
        // A program that did not wait for a call never learns that it failed.
        Ok(value) => (json!({ "value": value }), "failed_calls", |call| {
            call.outcome != ToolOutcome::Succeeded
        }),
        // What it did stays done, and the model must not do it again.
        Err(failure) => (
            json!({ "error": failure.message, "category": failure.kind.label() }),
            "calls_made",
            |_| true,
        ),
    };
    let calls: Vec<String> = made
        .iter()
        .filter(|call| worth_naming(call))
        .map(|call| {
            let how = match call.outcome {
                ToolOutcome::Succeeded => "done",
                ToolOutcome::Failed => "failed",
                ToolOutcome::Denied => "not allowed",
                ToolOutcome::Cancelled => "cancelled",
            };
            format!("{}: {how}", call.tool)
        })
        .collect();
    if !calls.is_empty() {
        report[name] = json!(calls);
    }
    if !logs.is_empty() {
        report["logs"] = json!(logs);
    }
    report.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permission::PermissionMode;

    fn tool(name: &str) -> Value {
        json!({ "type": "function", "function": { "name": name } })
    }

    #[test]
    fn programs_get_the_tools_of_the_turn_but_no_plan_subagent_or_program() {
        let perms = TerminalPermissions::new(PermissionMode::Manual);
        let mut tools: Vec<Value> = ["read_file", "present_plan", "task", "workflow", "mcp__a__b"]
            .iter()
            .map(|name| tool(name))
            .collect();
        assert_eq!(offer(&mut tools, &perms), ["read_file", "mcp__a__b"]);
        assert_eq!(tools.last().unwrap()["function"]["name"], NAME);

        let mut nothing_to_use = vec![tool("task")];
        assert!(offer(&mut nothing_to_use, &perms).is_empty());
        assert_eq!(nothing_to_use.len(), 1);
    }

    #[test]
    fn a_turn_with_a_fixed_tool_list_has_programs_only_if_they_are_on_it() {
        let mut perms = TerminalPermissions::new(PermissionMode::Manual);
        perms.set_tool_allowlist(["read_file".to_string()]);
        let mut tools = vec![tool("read_file")];
        assert!(offer(&mut tools, &perms).is_empty());
        assert_eq!(tools.len(), 1);
    }

    #[test]
    fn a_json_file_stays_text_and_other_json_becomes_a_value() {
        let done = ToolOutcome::Succeeded;
        let json_file = r#"{"error":"only a word in a file"}"#.to_string();
        assert_eq!(
            as_value("read_file", json_file.clone(), &done),
            Ok(json!(json_file))
        );
        assert_eq!(as_value("glob", r#"["a"]"#.into(), &done), Ok(json!(["a"])));
        assert_eq!(as_value("mcp__a__b", "42".into(), &done), Ok(json!("42")));
        let failed = as_value(
            "edit_file",
            json!({ "error": "no match\nclosest text" }).to_string(),
            &ToolOutcome::Failed,
        );
        assert_eq!(failed, Err("no match\nclosest text".to_string()));
    }

    #[test]
    fn a_result_names_the_calls_that_the_model_has_to_know_of() {
        let made = [
            Made {
                tool: "write_file".into(),
                outcome: ToolOutcome::Succeeded,
            },
            Made {
                tool: "run_shell".into(),
                outcome: ToolOutcome::Denied,
            },
        ];
        let failure = Failure {
            kind: FailureKind::Limit,
            message: "too long".into(),
        };
        let report: Value = serde_json::from_str(&report(Err(failure), &[], &made)).unwrap();
        assert_eq!(
            report,
            json!({
                "error": "too long",
                "category": "limit",
                "calls_made": ["write_file: done", "run_shell: not allowed"]
            })
        );
        // Without `await`, the program itself does not notice.
        let ended: Value = serde_json::from_str(&super::report(Ok(json!(1)), &[], &made)).unwrap();
        assert_eq!(
            ended,
            json!({ "value": 1, "failed_calls": ["run_shell: not allowed"] })
        );
    }
}
