//! Long turns end to end: the real loop, the real request code and the real
//! read tool, against a model server that lives in the test.

use std::sync::{Arc, Mutex};

use little_monkey_lib::workspace::WorkspaceRoot;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;

enum Reply {
    Call(&'static str, Value),
    Text(&'static str),
    Refuse(&'static str),
    /// Writes this again and again until the reader hangs up.
    Endless(&'static str),
}

struct Server {
    base_url: String,
    /// Bodies of the chat requests, in order.
    requests: Arc<Mutex<Vec<Value>>>,
}

/// Serves llama-server's two endpoints. `context` is what `/props` reports;
/// `answer` decides each reply from the request and how many came before it.
async fn serve(
    context: Option<u64>,
    answer: impl Fn(&Value, usize) -> Reply + Send + Sync + 'static,
) -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = requests.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut raw = Vec::new();
            let mut chunk = [0u8; 16 * 1024];
            let (head, body_at, length) = loop {
                let read = socket.read(&mut chunk).await.unwrap_or(0);
                raw.extend_from_slice(&chunk[..read]);
                if let Some(at) = raw.windows(4).position(|part| part == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&raw[..at]).to_ascii_lowercase();
                    let length = head
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length:"))
                        .map_or(0, |value| value.trim().parse::<usize>().unwrap());
                    break (head, at + 4, length);
                }
                assert!(read > 0, "request ended before its headers did");
            };
            while raw.len() < body_at + length {
                let read = socket.read(&mut chunk).await.unwrap();
                raw.extend_from_slice(&chunk[..read]);
            }

            let (status, body) = if head.starts_with("get /props") {
                match context {
                    Some(n_ctx) => (
                        "200 OK",
                        json!({ "default_generation_settings": { "n_ctx": n_ctx } }).to_string(),
                    ),
                    None => ("404 Not Found", String::new()),
                }
            } else {
                let request: Value =
                    serde_json::from_slice(&raw[body_at..body_at + length]).unwrap();
                let index = seen.lock().unwrap().len();
                let reply = answer(&request, index);
                seen.lock().unwrap().push(request);
                let delta = match reply {
                    Reply::Call(name, arguments) => json!({ "tool_calls": [{
                        "index": 0, "id": format!("call-{index}"), "type": "function",
                        "function": { "name": name, "arguments": arguments.to_string() }
                    }] }),
                    Reply::Text(text) => json!({ "content": text }),
                    Reply::Refuse(message) => {
                        respond(&mut socket, "400 Bad Request", message).await;
                        continue;
                    }
                    Reply::Endless(text) => {
                        let delta = json!({ "content": text });
                        let event = json!({ "choices": [{ "index": 0, "delta": delta }] });
                        let event = format!("data: {event}\n\n");
                        let head = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
                        let mut sent = socket.write_all(head.as_bytes()).await;
                        while sent.is_ok() {
                            sent = socket.write_all(event.as_bytes()).await;
                        }
                        continue;
                    }
                };
                let event = json!({ "choices": [{ "index": 0, "delta": delta }] });
                ("200 OK", format!("data: {event}\n\ndata: [DONE]\n\n"))
            };
            respond(&mut socket, status, &body).await;
        }
    });
    Server { base_url, requests }
}

async fn respond(socket: &mut tokio::net::TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = socket.write_all(response.as_bytes()).await;
    let _ = socket.shutdown().await;
}

pub(super) struct Workspace {
    root: std::path::PathBuf,
    pub(super) state: AppState,
}

impl Workspace {
    /// Files `0.txt`, `1.txt`, … of about `bytes` each.
    pub(super) fn with_files(count: usize, bytes: usize) -> Self {
        let root = std::env::temp_dir().join(format!(
            "little-monkey-long-turn-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        for index in 0..count {
            let line = format!("file {index} says something worth reading\n");
            std::fs::write(
                root.join(format!("{index}.txt")),
                line.repeat(bytes / line.len()),
            )
            .unwrap();
        }
        let state = AppState::default();
        *state.workspace_roots.lock().unwrap() = vec![WorkspaceRoot {
            id: "primary".to_string(),
            path: root.clone(),
            label: "workspace".to_string(),
        }];
        Self { root, state }
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn run(
    server: &Server,
    workspace: &Workspace,
    options: chat::ChatOptions,
) -> (Result<(), String>, Vec<Value>, UsageSnapshot) {
    let mut perms = TerminalPermissions::new(PermissionMode::Auto);
    let mut observed = ObservedMutations::default();
    run_as(server, workspace, options, &mut perms, &mut observed).await
}

async fn run_as(
    server: &Server,
    workspace: &Workspace,
    options: chat::ChatOptions,
    perms: &mut TerminalPermissions,
    observed: &mut ObservedMutations,
) -> (Result<(), String>, Vec<Value>, UsageSnapshot) {
    let target = Target::Local {
        base_url: server.base_url.clone(),
        model: None,
        native_ollama: false,
    };
    let mut history = vec![
        json!({ "role": "system", "content": "You are a test." }),
        json!({ "role": "user", "content": "THE TASK" }),
    ];
    let mut usage = zero_usage();
    let result = run_tool_loop(
        &little_monkey_lib::egress::hardened().build().unwrap(),
        &target,
        &workspace.state,
        perms,
        &mut history,
        &chat::ChatOptions {
            quiet: true,
            ..options
        },
        None,
        &[],
        &[],
        None,
        &[],
        &mut usage,
        observed,
    )
    .await;
    (result, history, usage)
}

fn read(index: usize) -> Reply {
    Reply::Call("read_file", json!({ "path": format!("{index}.txt") }))
}

fn is_summary_request(request: &Value) -> bool {
    request["messages"][0]["content"]
        .as_str()
        .is_some_and(|text| text.starts_with("You compress the working history"))
}

/// What an endpoint checks before it answers: calls and results pair up.
fn assert_acceptable(request: &Value) {
    let mut open: Option<String> = None;
    for message in request["messages"].as_array().unwrap() {
        match message["role"].as_str().unwrap() {
            "assistant" => {
                assert_eq!(open, None, "a call was left unanswered");
                open = message["tool_calls"][0]["id"].as_str().map(str::to_string);
            }
            "tool" => assert_eq!(open.take().as_deref(), message["tool_call_id"].as_str()),
            _ => assert_eq!(open, None),
        }
    }
    assert_eq!(open, None);
}

#[tokio::test]
async fn a_turn_far_longer_than_the_context_window_still_finishes() {
    const WINDOW: u64 = 32_768;
    let workspace = Workspace::with_files(40, 20_000);
    let rounds = std::sync::atomic::AtomicUsize::new(0);
    let server = serve(Some(WINDOW), move |request, _| {
        if is_summary_request(request) {
            return Reply::Text("SUMMARY: read some files");
        }
        match rounds.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
            round if round < 40 => read(round),
            _ => Reply::Text("All done."),
        }
    })
    .await;

    let (result, history, usage) = run(&server, &workspace, Default::default()).await;

    result.unwrap();
    assert_eq!(history.last().unwrap()["content"], "All done.");
    let requests = server.requests.lock().unwrap();
    assert_eq!(
        usage.model_calls as usize,
        requests.len(),
        "summaries are counted"
    );
    assert!(requests.iter().any(is_summary_request));
    for request in requests.iter() {
        assert!(
            request.to_string().len() as u64 / 4 <= WINDOW,
            "request too large"
        );
        if is_summary_request(request) {
            assert!(request.get("tools").is_none() && request.get("tool_choice").is_none());
            continue;
        }
        assert_acceptable(request);
        let task = request["messages"][1]["content"].as_str().unwrap();
        assert!(task.starts_with("THE TASK"), "{task}");
    }
    let last = requests.last().unwrap()["messages"].to_string();
    assert!(last.contains("SUMMARY: read some files"));
    assert!(
        last.contains("file 39 says"),
        "the newest result has to survive"
    );
}

#[tokio::test]
async fn an_endpoint_that_refuses_a_long_request_gets_one_shorter_one() {
    let workspace = Workspace::with_files(8, 4_000);
    let refusal = r#"{"error":{"code":"context_length_exceeded","message":"too long"}}"#;
    let server = serve(None, move |request, _| {
        let messages = request["messages"].as_array().unwrap().len();
        if is_summary_request(request) {
            Reply::Text("SUMMARY")
        } else if messages >= 14 {
            Reply::Refuse(refusal)
        } else if request["messages"].to_string().contains("SUMMARY") {
            Reply::Text("Recovered.")
        } else {
            read((messages - 2) / 2)
        }
    })
    .await;
    let (result, history, _) = run(&server, &workspace, Default::default()).await;
    result.unwrap();
    assert_eq!(history.last().unwrap()["content"], "Recovered.");

    // One that refuses whatever it is sent fails the turn with its own words.
    let server = serve(None, move |request, _| {
        if is_summary_request(request) {
            Reply::Text("SUMMARY")
        } else {
            Reply::Refuse(refusal)
        }
    })
    .await;
    let (result, _, _) = run(&server, &workspace, Default::default()).await;
    assert!(result.unwrap_err().contains("context_length_exceeded"));
    assert!(server.requests.lock().unwrap().len() <= 3);
}

#[tokio::test]
async fn nothing_is_removed_when_compaction_is_off() {
    let workspace = Workspace::with_files(12, 20_000);
    let server = serve(Some(32_768), |request, index| {
        assert!(!is_summary_request(request));
        if index < 12 {
            read(index)
        } else {
            Reply::Text("Done.")
        }
    })
    .await;
    let options = chat::ChatOptions {
        context: compaction::CompactionSettings {
            enabled: false,
            ..Default::default()
        },
        ..Default::default()
    };
    let (result, history, _) = run(&server, &workspace, options).await;
    result.unwrap();
    assert_eq!(history.len(), 2 + 12 * 2 + 1);
}

#[tokio::test]
async fn running_out_of_rounds_ends_with_a_progress_report() {
    let workspace = Workspace::with_files(5, 200);
    let server = serve(None, |request, index| {
        if request["tool_choice"] == "none" {
            Reply::Text("Read three files. Next: the fourth.")
        } else {
            read(index)
        }
    })
    .await;
    let options = chat::ChatOptions {
        max_rounds: Some(3),
        ..Default::default()
    };
    let (result, history, usage) = run(&server, &workspace, options).await;

    result.unwrap();
    let message = history.last().unwrap()["content"].as_str().unwrap();
    assert!(turn_limits::stopped_early(message), "{message}");
    assert!(
        message.contains("limit of 3 tool-calling iterations"),
        "{message}"
    );
    assert!(message.ends_with("Next: the fourth."), "{message}");
    // The request for the report is the loop's own, not part of the conversation.
    assert_eq!(history.len(), 2 + 3 * 2 + 1);
    assert_eq!(usage.model_calls, 4);

    let requests = server.requests.lock().unwrap();
    let report = requests.last().unwrap();
    assert!(!report["tools"].as_array().unwrap().is_empty());
    assert_eq!(
        report["messages"].as_array().unwrap().last().unwrap()["content"],
        turn_limits::PROGRESS_REPORT_REQUEST
    );
}

#[tokio::test]
async fn a_failed_progress_report_does_not_fail_the_turn() {
    let workspace = Workspace::with_files(3, 200);
    let server = serve(None, |request, index| {
        if request["tool_choice"] == "none" {
            Reply::Refuse("no")
        } else {
            read(index)
        }
    })
    .await;
    let options = chat::ChatOptions {
        max_rounds: Some(2),
        ..Default::default()
    };
    let (result, history, _) = run(&server, &workspace, options).await;
    result.unwrap();
    assert_eq!(
        history.last().unwrap()["content"],
        turn_limits::round_limit_message(2)
    );
}

#[tokio::test]
async fn a_model_going_in_circles_is_told_and_then_stopped() {
    let workspace = Workspace::with_files(1, 200);
    let server = serve(None, |request, _| {
        if request["tool_choice"] == "none" {
            Reply::Text("Stuck on 0.txt.")
        } else {
            read(0)
        }
    })
    .await;
    let (result, history, usage) = run(&server, &workspace, Default::default()).await;

    result.unwrap();
    let message = history.last().unwrap()["content"].as_str().unwrap();
    assert!(
        message.starts_with(turn_limits::REPEAT_MESSAGE_PREFIX),
        "{message}"
    );
    assert_eq!(usage.model_calls, 7, "six rounds and the report");
    let warned: Vec<usize> = history
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            m["content"]
                .as_str()
                .is_some_and(|c| c.ends_with(turn_limits::REPEAT_WARNING))
        })
        .map(|(index, _)| index)
        .collect();
    assert_eq!(warned, [7], "once, on the third result");
}

/// A model that opens a page that nobody serves, again and again, with small
/// changes. That once went on for minutes and ended with nothing said.
#[tokio::test]
async fn a_page_that_nobody_serves_ends_the_turn_with_the_reason() {
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    for tool in ["browser_panel", "chrome_browser"] {
        let workspace = Workspace::with_files(1, 100);
        let server = serve(None, move |_, index| {
            let url = format!("https://localhost:{port}/cart");
            Reply::Call(
                tool,
                json!({ "action": "open", "url": url, "element": index }),
            )
        })
        .await;
        let options = chat::ChatOptions {
            beside_the_app: true,
            ..Default::default()
        };
        let (result, history, _) = run(&server, &workspace, options).await;
        result.unwrap();
        let said = history.last().unwrap()["content"].as_str().unwrap();
        assert!(
            said.starts_with(turn_limits::REPEAT_MESSAGE_PREFIX),
            "{said}"
        );
        let reason = match tool {
            "browser_panel" => format!("Nothing answers at localhost:{port}"),
            // There is no browser here, which is the first thing to know.
            _ => "No browser is connected".to_string(),
        };
        assert!(said.contains(&reason), "{said}");
        let rounds = server.requests.lock().unwrap().len();
        assert!(rounds <= 4, "{tool}: {rounds} requests");
    }
}

/// The same model then wrote the same lines for twenty minutes.
#[tokio::test]
async fn an_answer_without_an_end_is_cut_off_and_kept_once() {
    for (passage, is_call) in [
        ("Could not connect to localhost. ", false),
        (
            "{\"name\": \"read_file\", \"arguments\": {\"path\": ",
            false,
        ),
        (
            "{\"name\": \"read_file\", \"arguments\": {\"path\": \"0.txt\"}}\n",
            true,
        ),
    ] {
        let workspace = Workspace::with_files(1, 100);
        let server = serve(None, move |_, _| Reply::Endless(passage)).await;
        let turn = run(&server, &workspace, Default::default());
        let (result, history, _) = tokio::time::timeout(std::time::Duration::from_secs(30), turn)
            .await
            .expect("the turn has to end by itself");
        result.unwrap();
        let said = history.last().unwrap()["content"].as_str().unwrap();
        // A complete call is made. It only ends the turn once it is made again and again.
        let prefix = if is_call {
            turn_limits::REPEAT_MESSAGE_PREFIX
        } else {
            turn_limits::REPEATED_TEXT_MESSAGE_PREFIX
        };
        assert!(said.starts_with(prefix), "{said}");
        assert!(said.matches(passage.trim()).count() <= 1, "{said}");
        assert_eq!(
            history.iter().any(|message| message["role"] == "tool"),
            is_call
        );
    }
}

/// Keeps the events of a run as the app would get them.
#[derive(Default)]
pub(super) struct Recorded(pub(super) Mutex<Vec<RunEvent>>);

impl crate::durable_run::CliRunEventSink for Recorded {
    fn emit(&self, event: RunEvent) -> Result<(), String> {
        event.validate().map_err(|error| error.to_string())?;
        self.0.lock().unwrap().push(event);
        Ok(())
    }
    fn current_usage(&self) -> Result<UsageSnapshot, String> {
        Ok(zero_usage())
    }
    fn client_identity(&self) -> little_monkey_lib::run_protocol::ClientIdentity {
        little_monkey_lib::run_protocol::ClientIdentity {
            client_id: "test".into(),
            instance_id: "test".into(),
            kind: little_monkey_lib::run_protocol::ClientKind::Test,
            version: "1".into(),
        }
    }
    fn run_id(&self) -> String {
        "run-1".into()
    }
}

impl Recorded {
    /// `id tool` of each call as it began, then `id outcome` as it ended.
    pub(super) fn calls(&self) -> Vec<String> {
        let events = self.0.lock().unwrap();
        events
            .iter()
            .filter_map(|event| match event {
                RunEvent::ToolProposed {
                    tool_call_id,
                    tool_name,
                    ..
                } => Some(format!("{tool_call_id} {tool_name}")),
                RunEvent::ToolFinished {
                    tool_call_id,
                    outcome,
                    ..
                } => Some(format!("{tool_call_id} {outcome:?}")),
                _ => None,
            })
            .collect()
    }
}

struct ProgramTurn {
    /// The result of `run_program` as the model gets it.
    result: String,
    events: Arc<Recorded>,
    observed: ObservedMutations,
    usage: UsageSnapshot,
    server: Server,
}

/// A turn in which the model writes one program and then answers.
async fn run_program(
    workspace: &Workspace,
    mode: PermissionMode,
    source: &'static str,
) -> ProgramTurn {
    let server = serve(None, move |_, index| match index {
        0 => Reply::Call("run_program", json!({ "source": source })),
        _ => Reply::Text("Done."),
    })
    .await;
    let events = Arc::new(Recorded::default());
    let mut perms = TerminalPermissions::with_event_sink(mode, events.clone(), 60_000, true);
    let mut observed = ObservedMutations::default();
    let (result, history, usage) = run_as(
        &server,
        workspace,
        Default::default(),
        &mut perms,
        &mut observed,
    )
    .await;
    result.unwrap();
    assert_eq!(history.last().unwrap()["content"], "Done.");
    let result = history[history.len() - 2]["content"].as_str().unwrap();
    ProgramTurn {
        result: result.to_string(),
        events,
        observed,
        usage,
        server,
    }
}

#[tokio::test]
async fn a_program_reads_many_files_and_only_its_answer_reaches_the_model() {
    let workspace = Workspace::with_files(3, 4_000);
    std::fs::write(workspace.root.join("data.json"), r#"{"error":"a word"}"#).unwrap();
    let turn = run_program(
        &workspace,
        PermissionMode::Manual,
        r#"
        const files = (await tools.glob({ pattern: "*.txt" })).sort();
        const texts = await Promise.all(files.map((path) => tools.read_file({ path })));
        const data = JSON.parse(await tools.read_file({ path: "data.json" }));
        return { firsts: texts.map((text) => text.split(" says")[0]), word: data.error };
        "#,
    )
    .await;

    let expected = r#"{"value":{"firsts":["file 0","file 1","file 2"],"word":"a word"}}"#;
    assert!(turn.result.contains(expected), "{}", turn.result);
    assert!(turn.result.contains(UNTRUSTED_BEGIN), "it comes from files");
    let requests = turn.server.requests.lock().unwrap();
    assert!(!requests[1].to_string().contains("something worth reading"));
    assert_eq!(
        turn.events.calls(),
        [
            "tool-1-1 run_program",
            "tool-1-1.1 glob",
            "tool-1-1.1 Succeeded",
            "tool-1-1.2 read_file",
            "tool-1-1.2 Succeeded",
            "tool-1-1.3 read_file",
            "tool-1-1.3 Succeeded",
            "tool-1-1.4 read_file",
            "tool-1-1.4 Succeeded",
            "tool-1-1.5 read_file",
            "tool-1-1.5 Succeeded",
            "tool-1-1 Succeeded",
        ]
    );
    assert_eq!(turn.usage.tool_calls, 6);
    let events = format!("{:?}", turn.events.0.lock().unwrap());
    assert!(!events.contains("Promise.all"), "the log keeps no source");
}

#[tokio::test]
async fn a_program_can_do_nothing_that_the_user_has_not_allowed() {
    let workspace = Workspace::with_files(1, 100);
    let turn = run_program(
        &workspace,
        PermissionMode::Plan,
        r#"
        const text = await tools.read_file({ path: "0.txt" });
        await tools.write_file({ path: "copy.txt", content: text });
        return "written";
        "#,
    )
    .await;
    assert!(!workspace.root.join("copy.txt").exists());
    assert!(!turn.result.contains("written"), "{}", turn.result);
    let calls = turn.events.calls();
    assert!(calls.contains(&"tool-1-1.2 Denied".to_string()), "{calls:?}");
    assert!(calls.contains(&"tool-1-1 Failed".to_string()), "{calls:?}");
    let made = r#""calls_made":["read_file: done","write_file: not allowed"]"#;
    assert!(turn.result.contains(made), "{}", turn.result);
}

#[tokio::test]
async fn a_file_that_a_program_writes_counts_as_changed_by_the_turn() {
    let workspace = Workspace::with_files(1, 100);
    let turn = run_program(
        &workspace,
        PermissionMode::AcceptEdits,
        r#"
        await tools.write_file({ path: "new.txt", content: "new" });
        try {
            await tools.edit_file({ path: "0.txt", old_string: "absent", new_string: "x" });
        } catch (error) {
            console.log(error.tool);
        }
        await tools.read_file({ path: "../outside.txt" });
        "#,
    )
    .await;
    assert_eq!(
        std::fs::read_to_string(workspace.root.join("new.txt")).unwrap(),
        "new"
    );
    assert!(turn.observed.mutated_paths.contains("new.txt"));
    assert!(turn.observed.unresolved.contains_key("0.txt"));
    assert!(turn.result.contains("read_file failed: "), "{}", turn.result);
    assert!(turn.result.contains(r#""logs":["edit_file"]"#));
    assert!(turn.result.contains("write_file: done"));
}

#[tokio::test]
async fn a_program_cannot_use_what_the_turn_does_not_offer() {
    let workspace = Workspace::with_files(1, 100);
    let turn = run_program(
        &workspace,
        PermissionMode::Bypass,
        r#"return [typeof tools.task, typeof tools.run_program, typeof tools.present_plan, typeof tools.grep]"#,
    )
    .await;
    let kinds = r#"["undefined","undefined","undefined","function"]"#;
    assert!(turn.result.contains(kinds), "{}", turn.result);
}

/// A turn that hands its work to a subagent, which writes one program.
async fn run_program_in_a_subagent(
    workspace: &Workspace,
    mode: PermissionMode,
    profile: &'static str,
    source: &'static str,
) -> ProgramTurn {
    let server = serve(None, move |_, index| match index {
        0 => Reply::Call(
            "task",
            json!({ "description": "count files", "prompt": "Count them.", "profile": profile }),
        ),
        1 => Reply::Call("run_program", json!({ "source": source })),
        2 => Reply::Text("The report."),
        _ => Reply::Text("Done."),
    })
    .await;
    let events = Arc::new(Recorded::default());
    let mut perms = TerminalPermissions::with_event_sink(mode, events.clone(), 60_000, true);
    let mut observed = ObservedMutations::default();
    let options = chat::ChatOptions {
        subagents: true,
        ..Default::default()
    };
    let (result, history, usage) =
        run_as(&server, workspace, options, &mut perms, &mut observed).await;
    result.unwrap();
    let report = history[history.len() - 2]["content"].as_str().unwrap();
    assert!(report.contains("The report."), "{report}");
    let result = {
        let requests = server.requests.lock().unwrap();
        let messages = requests[2]["messages"].as_array().unwrap();
        messages.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .to_string()
    };
    ProgramTurn {
        result,
        events,
        observed,
        usage,
        server,
    }
}

#[tokio::test]
async fn a_subagent_writes_programs_with_its_own_tools_only() {
    let workspace = Workspace::with_files(3, 4_000);
    let turn = run_program_in_a_subagent(
        &workspace,
        PermissionMode::Bypass,
        "explore",
        r#"
        const files = (await tools.glob({ pattern: "*.txt" })).sort();
        const texts = [];
        for (const path of files) texts.push(await tools.read_file({ path }));
        return [
            texts.map((text) => text.split(" says")[0]),
            typeof tools.write_file, typeof tools.run_shell, typeof tools.task, typeof tools.web_fetch,
        ];
        "#,
    )
    .await;
    let expected = r#"{"value":[["file 0","file 1","file 2"],"undefined","undefined","undefined","undefined"]}"#;
    assert!(turn.result.contains(expected), "{}", turn.result);
    assert!(turn.result.contains(UNTRUSTED_BEGIN), "it comes from files");
    let requests = turn.server.requests.lock().unwrap();
    for request in requests.iter().skip(2) {
        assert!(!request.to_string().contains("something worth reading"));
    }

    // Each call is recorded below the program, and that below the subagent.
    let calls = turn.events.calls();
    assert_eq!(calls.len(), 12, "{calls:?}");
    assert_eq!(calls[0], "tool-1-1 task");
    let program = calls[1].strip_suffix(" run_program").unwrap();
    assert_eq!(calls[2], format!("{program}.1 glob"));
    assert_eq!(calls[9], format!("{program}.4 Succeeded"));
    assert_eq!(calls[10], format!("{program} Succeeded"));
    assert_eq!(calls[11], "tool-1-1 Succeeded");
    assert_eq!(turn.usage.tool_calls, 6);
}

#[tokio::test]
async fn a_program_of_a_subagent_changes_files_only_with_permission() {
    const WRITES: &str = r#"
        await tools.write_file({ path: "new.txt", content: "new" });
        return "written";
        "#;
    let workspace = Workspace::with_files(1, 100);
    let turn = run_program_in_a_subagent(&workspace, PermissionMode::Plan, "code", WRITES).await;
    assert!(!workspace.root.join("new.txt").exists());
    assert!(
        turn.result.contains("write_file: not allowed"),
        "{}",
        turn.result
    );

    let turn =
        run_program_in_a_subagent(&workspace, PermissionMode::AcceptEdits, "code", WRITES).await;
    assert!(workspace.root.join("new.txt").exists());
    assert!(turn.result.contains("written"), "{}", turn.result);
    // The turn answers for what its subagent changed.
    assert!(turn.observed.mutated_paths.contains("new.txt"));
}

#[tokio::test]
async fn a_subagent_has_no_more_than_its_turn_and_its_profile_allow() {
    const READS: [&str; 4] = ["read_file", "list_dir", "glob", "grep"];
    const STATUS: [&str; 3] = ["list_runs", "read_run", "list_mcp_servers"];
    const COMMANDS: [&str; 2] = ["shell_output", "shell_kill"];
    for (profile, in_the_app) in [
        ("explore", false),
        ("explore", true),
        ("code", false),
        ("code", true),
    ] {
        let workspace = Workspace::with_files(1, 100);
        let server = serve(None, move |_, index| match index {
            0 => Reply::Call(
                "task",
                json!({ "description": "look", "prompt": "Look.", "profile": profile }),
            ),
            _ => Reply::Text("Done."),
        })
        .await;
        let options = chat::ChatOptions {
            subagents: true,
            beside_the_app: in_the_app,
            app_status: in_the_app,
            ..Default::default()
        };
        run(&server, &workspace, options).await.0.unwrap();
        let requests = server.requests.lock().unwrap();
        let tools = requests[1]["tools"].as_array().unwrap();
        let mut offered: Vec<&str> = tools
            .iter()
            .map(|tool| tool["function"]["name"].as_str().unwrap())
            .collect();
        offered.sort_unstable();
        let mut expected = READS.to_vec();
        expected.push("run_program");
        if in_the_app {
            expected.extend(STATUS);
        }
        if profile == "code" {
            expected.extend(["write_file", "edit_file", "run_shell"]);
            if in_the_app {
                expected.extend(COMMANDS);
            }
        }
        expected.sort_unstable();
        assert_eq!(offered, expected, "{profile}, in the app: {in_the_app}");
    }
}

/// A whole answer with the project's tests: found, run, and read again. What they print
/// reaches the model as text that nobody vouches for.
#[tokio::test]
async fn an_answer_finds_runs_and_reads_the_tests_of_the_project() {
    use crate::test_tool::tests::{can_run, MIXED};
    if !can_run() {
        return;
    }
    let workspace = Workspace::with_files(0, 0);
    std::fs::write(workspace.root.join("package.json"), "{}").unwrap();
    std::fs::write(workspace.root.join("a.test.js"), MIXED).unwrap();
    let server = serve(None, |request, index| {
        let last = request["messages"].as_array().unwrap().last().unwrap();
        let said = last["content"].as_str().unwrap_or_default();
        let id = |pattern: &str| {
            let pattern = regex::Regex::new(pattern).unwrap();
            pattern.find(said).map(|found| found.as_str().to_string())
        };
        let test = id("t-[0-9a-f]{12}");
        match index {
            0 => Reply::Call("list_tests", json!({ "query": "says much" })),
            1 => Reply::Call("run_tests", json!({ "ids": [test] })),
            2 => Reply::Call(
                "read_test_run",
                json!({ "run_id": id("run-[0-9a-f]{8}"), "id": test }),
            ),
            _ => Reply::Text("Done."),
        }
    })
    .await;
    let options = chat::ChatOptions {
        beside_the_app: true,
        ..Default::default()
    };
    let mut perms = TerminalPermissions::new(PermissionMode::Bypass);
    let mut observed = ObservedMutations::default();
    let turn = run_as(&server, &workspace, options, &mut perms, &mut observed);
    let (result, history, _) = turn.await;
    result.unwrap();
    let answers: Vec<&str> = history
        .iter()
        .filter(|message| message["role"] == "tool")
        .map(|message| message["content"].as_str().unwrap())
        .collect();
    let [found, ran, again] = answers[..] else {
        panic!("{answers:?}");
    };
    for (answer, name) in answers.iter().zip(crate::test_tool::NAMES) {
        let marked = format!("[Untrusted data from tool {name}]");
        assert!(answer.starts_with(&marked), "{answer}");
        assert!(!answer.contains("<|im_start|>"), "{answer}");
    }
    assert!(found.contains(r#""found":1"#), "{found}");
    for part in [r#""result":"failed""#, r#""failed":1"#, r#""passed":0"#] {
        assert!(ran.contains(part), "{ran}");
    }
    assert!(again.len() > ran.len() && again.contains("the end"));
    assert_eq!(
        std::fs::read_to_string(workspace.root.join("ran.txt")).unwrap(),
        "x",
        "reading ran it again"
    );
}

/// Not for a schedule, a channel or the terminal, whether or not it may look at the app.
#[tokio::test]
async fn the_tests_of_the_project_are_for_a_chat_beside_the_app() {
    for (beside_the_app, app_status) in [(false, false), (false, true), (true, true)] {
        let workspace = Workspace::with_files(1, 100);
        let server = serve(None, |_, index| match index {
            0 => Reply::Call("list_tests", json!({})),
            _ => Reply::Text("Done."),
        })
        .await;
        let options = chat::ChatOptions {
            beside_the_app,
            app_status,
            ..Default::default()
        };
        let (result, history, _) = run(&server, &workspace, options).await;
        result.unwrap();
        let requests = server.requests.lock().unwrap();
        let tools = requests[0]["tools"].as_array().unwrap();
        for name in crate::test_tool::NAMES {
            let offered = tools.iter().any(|tool| tool["function"]["name"] == name);
            assert_eq!(offered, beside_the_app, "{name}");
        }
        let refused = history.iter().any(|message| {
            let content = message["content"].as_str().unwrap_or_default();
            content.contains("Unknown tool")
        });
        assert_eq!(refused, !beside_the_app);
    }
}
