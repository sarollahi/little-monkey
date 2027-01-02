use std::path::PathBuf;

use little_monkey_lib::process_table::AdmitProcess;
use little_monkey_lib::process_tree::ProcessIdentity;
use little_monkey_lib::run_protocol::{
    ArtifactKind, ClientIdentity, ClientKind, RootAccess, RootGrant, RunEventEnvelope,
    WorkspaceContext, RUN_PROTOCOL_SCHEMA_VERSION,
};

use super::*;
use crate::daemon::store::{DaemonPaths, DaemonStore, NewDaemonJob};
use crate::durable_run::tests::spec;
use crate::permission::PermissionMode;

const SHOP: &str = "/work/shop";

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("lm-app-work-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// The runs that the turn "run-now" may know of, with the shop open.
    fn runs(&self) -> Runs {
        Runs {
            paths: DaemonPaths::under(&self.0),
            folders: vec![PathBuf::from(SHOP)],
            this_run: Some("run-now".to_string()),
            look_at: 1_000,
        }
    }

    fn file(&self, id: &str, kind: RunKind, folder: &str, events: Vec<RunEvent>) {
        let mut ledger = RunLedger::open(self.runs().paths.ledger_db).unwrap();
        let mut spec = spec(id, id);
        spec.kind = kind;
        spec.task = "SECRET PROMPT".to_string();
        spec.workspace = Some(WorkspaceContext {
            workspace_id: "workspace".to_string(),
            primary_root_id: "root-0".to_string(),
            roots: vec![RootGrant {
                root_id: "root-0".to_string(),
                canonical_path: folder.to_string(),
                access: RootAccess::ReadWrite,
                allow_symlinks_within_root: false,
            }],
            repository_policy: None,
        });
        ledger.submit_run(&spec).unwrap();
        drop(ledger);
        for event in events {
            self.add(id, event);
        }
    }

    fn add(&self, id: &str, event: RunEvent) {
        let mut ledger = RunLedger::open(self.runs().paths.ledger_db).unwrap();
        let sequence = ledger.load_events(id, 0, 1_000).unwrap().len() as u64 + 1;
        ledger
            .append_event(&RunEventEnvelope {
                schema_version: RUN_PROTOCOL_SCHEMA_VERSION,
                event_id: format!("{id}-{sequence}"),
                run_id: id.to_string(),
                sequence,
                occurred_at_ms: 2_000 + sequence,
                actor_id: None,
                emitter: ClientIdentity {
                    client_id: "test".to_string(),
                    instance_id: "test".to_string(),
                    kind: ClientKind::Test,
                    version: "1".to_string(),
                },
                event,
            })
            .unwrap();
    }

    /// A run with one artifact for each of `contents`.
    fn produced(&self, id: &str, kind: RunKind, folder: &str, contents: &[&[u8]]) {
        let store = ArtifactStore::new(self.0.join("content-v1")).unwrap();
        let mut events = begun();
        for (index, content) in contents.iter().enumerate() {
            let blob = store.put(content).unwrap();
            events.push(artifact(index, &blob.id, content.len() as u64));
        }
        self.file(id, kind, folder, events);
    }

    /// Something that runs in the app's window.
    fn in_window(&self, kind: ProcessKind, run_id: &str, parent: Option<&str>) -> String {
        let ledger = self.runs().ledger().unwrap();
        let mut process = AdmitProcess::new(kind, format!("process-of-{run_id}")).with_run(run_id);
        if let Some(parent) = parent {
            process = process.with_parent(parent);
        }
        let admitted = ledger.process_table().admit(&process, 1_000).unwrap();
        admitted.process_id
    }

    fn stops_waiting(&self) -> Vec<String> {
        let ledger = self.runs().ledger().unwrap();
        let waiting = ledger.process_table().pending_signals(&[]).unwrap();
        waiting
            .into_iter()
            .map(|process| process.process_id)
            .collect()
    }

    /// A job of the background runner.
    fn in_runner(&self, run_id: &str) {
        let mut store = DaemonStore::open(&self.runs().paths).unwrap();
        let job = NewDaemonJob {
            job_id: format!("job-of-{run_id}"),
            recipe_snapshot: self.0.join("recipe.json"),
            priority: 0,
            max_attempts: 1,
            created_at_ms: 1_000,
            max_runtime_ms: 60_000,
            max_memory_bytes: None,
            max_log_bytes: 1_000,
            repository_policy_json: None,
            worktree_json: None,
            parent_run_id: None,
        };
        store.insert_preparing(&job, 10).unwrap();
        store.mark_queued(&job.job_id, run_id, 1_001).unwrap();
    }

    fn runner_was_told_to_stop(&self, run_id: &str) -> bool {
        let store = DaemonStore::open(&self.runs().paths).unwrap();
        store.get_job(run_id).unwrap().unwrap().cancel_requested
    }

    /// As if the app's window were open. What it is asked for comes back.
    fn with_window(&self, answer: Result<Value, String>) -> std::sync::mpsc::Receiver<Value> {
        let directory = self.0.join("chat-requests");
        std::fs::create_dir_all(&directory).unwrap();
        let own = ProcessIdentity::of(std::process::id()).unwrap();
        let helper = json!({ "pid": own.pid, "start_time": own.start_time });
        std::fs::write(directory.join("helper.json"), helper.to_string()).unwrap();
        let (sender, asked) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // Until the test has removed its directory.
            while let Ok(files) = std::fs::read_dir(&directory) {
                for file in files.flatten() {
                    let name = file.file_name().to_string_lossy().into_owned();
                    let Some(id) = name.strip_suffix(".request.json") else {
                        continue;
                    };
                    let Ok(request) =
                        serde_json::from_slice(&std::fs::read(file.path()).unwrap_or_default())
                    else {
                        continue;
                    };
                    let _ = std::fs::remove_file(file.path());
                    let _ = sender.send(request);
                    let text = serde_json::to_vec(&answer).unwrap();
                    let part = directory.join(format!("{id}.part"));
                    let _ = std::fs::write(&part, text);
                    let _ = std::fs::rename(&part, directory.join(format!("{id}.answer.json")));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        asked
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn begun() -> Vec<RunEvent> {
    vec![
        RunEvent::Queued { queue: None },
        RunEvent::Started {
            engine_id: "engine".to_string(),
        },
    ]
}

fn failed() -> RunEvent {
    RunEvent::Failed {
        code: "model_error".to_string(),
        message: "the model went away".to_string(),
        retryable: false,
    }
}

fn artifact(index: usize, sha256: &str, size_bytes: u64) -> RunEvent {
    RunEvent::ArtifactAdded {
        // Unique in the whole ledger, not only in its run.
        artifact_id: format!("artifact-{}", uuid::Uuid::new_v4()),
        kind: ArtifactKind::Report,
        name: format!("part {index}\u{202e}  .md"),
        media_type: "text/markdown".to_string(),
        content_sha256: sha256.to_string(),
        size_bytes,
    }
}

fn yes() -> TerminalPermissions {
    TerminalPermissions::new(PermissionMode::Bypass)
}

/// No mode decides it, and nobody is there to answer.
fn nobody() -> TerminalPermissions {
    TerminalPermissions::new(PermissionMode::Manual)
}

fn plan() -> TerminalPermissions {
    TerminalPermissions::new(PermissionMode::Plan)
}

const MOMENT: Duration = Duration::from_millis(20);

// ------------------------------------------------------------------- waiting

#[tokio::test]
async fn waiting_ends_with_the_run() {
    let home = Home::new();
    home.file("run-1", RunKind::Workflow, SHOP, begun());
    let runs = home.runs();
    let (waited, ()) = tokio::join!(wait(&runs, "run-1", Duration::from_secs(30)), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        home.add("run-1", failed());
    });
    let waited = waited.unwrap();
    assert_eq!(waited["ended"], true);
    assert_eq!(waited["run"]["state"], "failed");
    assert!(waited["waited_seconds"].as_u64().unwrap() < 20);
    assert!(!waited.to_string().contains("SECRET"), "{waited}");
}

#[tokio::test]
async fn waiting_is_over_after_the_given_time() {
    let home = Home::new();
    home.file("run-1", RunKind::Workflow, SHOP, begun());
    let waited = wait(&home.runs(), "run-1", MOMENT).await.unwrap();
    assert_eq!(waited["ended"], false);
    assert_eq!(waited["run"]["state"], "running");
    assert!(waited["note"].as_str().unwrap().contains("goes on"));
}

#[tokio::test]
async fn a_run_that_needs_the_user_is_not_waited_for() {
    let home = Home::new();
    let mut events = begun();
    events.push(RunEvent::Paused {
        reason: Some("lunch".to_string()),
    });
    home.file("run-1", RunKind::Workflow, SHOP, events);
    let begun = Instant::now();
    let waited = wait(&home.runs(), "run-1", Duration::from_secs(30))
        .await
        .unwrap();
    assert!(begun.elapsed() < Duration::from_secs(10));
    assert_eq!(waited["ended"], false);
    assert!(waited["note"].as_str().unwrap().contains("only the user"));
}

#[tokio::test]
async fn a_turn_does_not_wait_for_itself_or_what_started_it() {
    let home = Home::new();
    for id in ["run-now", "run-above", "run-node", "run-beside"] {
        home.file(id, RunKind::Workflow, SHOP, begun());
    }
    let above = home.in_window(ProcessKind::WorkflowRun, "run-above", None);
    let node = home.in_window(ProcessKind::WorkflowNode, "run-node", Some(&above));
    home.in_window(ProcessKind::ChatTurn, "run-now", Some(&node));
    home.in_window(ProcessKind::WorkflowRun, "run-beside", None);
    let runs = home.runs();
    for id in ["run-now", "run-above"] {
        let refused = wait(&runs, id, MOMENT).await.unwrap_err();
        assert!(refused.contains("wait for itself"), "{id}: {refused}");
    }
    assert!(wait(&runs, "run-beside", MOMENT).await.is_ok());
}

// --------------------------------------------------------------------- scope

#[tokio::test]
async fn a_run_of_a_folder_that_is_not_open_does_not_exist() {
    let home = Home::new();
    home.produced("run-bank", RunKind::Workflow, "/work/bank", &[b"money"]);
    home.in_runner("run-bank");
    let runs = home.runs();
    for id in ["run-bank", "run-unknown", "../run-bank", ""] {
        let missing = format!("There is no run \"{id}\" here.");
        assert_eq!(wait(&runs, id, MOMENT).await.unwrap_err(), missing);
        assert_eq!(cancel(&runs, &mut yes(), id).await.unwrap_err(), missing);
        assert_eq!(
            read_artifact(&runs, id, &json!(1), None).unwrap_err(),
            missing
        );
    }
    assert!(!home.runner_was_told_to_stop("run-bank"));
}

// ---------------------------------------------------------------- cancelling

#[tokio::test]
async fn a_run_in_the_background_runner_is_stopped_there() {
    let home = Home::new();
    home.file("run-1", RunKind::Scheduled, SHOP, begun());
    home.in_runner("run-1");
    let runs = home.runs();
    for mut refusing in [plan(), nobody()] {
        assert!(cancel(&runs, &mut refusing, "run-1").await.is_err());
        assert!(!home.runner_was_told_to_stop("run-1"));
    }
    let stopped = cancel(&runs, &mut yes(), "run-1").await.unwrap();
    assert_eq!(stopped["stop_requested"], true);
    assert!(home.runner_was_told_to_stop("run-1"));
    let ledger = runs.ledger().unwrap();
    let run = ledger.load_run("run-1").unwrap().unwrap();
    assert_eq!(run.status, RunStatus::Cancelling);
}

#[tokio::test]
async fn a_run_in_the_window_is_stopped_there() {
    let home = Home::new();
    home.file("run-1", RunKind::Workflow, SHOP, begun());
    home.file("run-2", RunKind::Workflow, SHOP, begun());
    let process = home.in_window(ProcessKind::WorkflowRun, "run-1", None);
    home.in_window(ProcessKind::WorkflowRun, "run-2", None);
    let runs = home.runs();
    for mut refusing in [plan(), nobody()] {
        assert!(cancel(&runs, &mut refusing, "run-1").await.is_err());
        assert!(home.stops_waiting().is_empty());
    }
    let stopped = cancel(&runs, &mut yes(), "run-1").await.unwrap();
    assert_eq!(stopped["stop_requested"], true);
    assert_eq!(home.stops_waiting(), [process]);
}

#[tokio::test]
async fn a_turn_cannot_stop_itself_or_what_started_it() {
    let home = Home::new();
    for id in ["run-now", "run-above"] {
        home.file(id, RunKind::Workflow, SHOP, begun());
        home.in_runner(id);
    }
    let above = home.in_window(ProcessKind::WorkflowRun, "run-above", None);
    home.in_window(ProcessKind::ChatTurn, "run-now", Some(&above));
    let mut runs = home.runs();
    for id in ["run-now", "run-above"] {
        let refused = cancel(&runs, &mut yes(), id).await.unwrap_err();
        assert!(refused.contains("cannot stop it"), "{id}: {refused}");
        assert!(!home.runner_was_told_to_stop(id));
    }
    assert!(home.stops_waiting().is_empty());

    // A turn that does not know its own run could be any of them.
    runs.this_run = None;
    assert!(cancel(&runs, &mut yes(), "run-above").await.is_err());
    assert!(!home.runner_was_told_to_stop("run-above"));
}

#[tokio::test]
async fn nobody_is_asked_about_a_run_that_cannot_be_stopped() {
    let home = Home::new();
    let mut over = begun();
    over.push(failed());
    home.file("run-over", RunKind::Workflow, SHOP, over);
    home.file("run-alone", RunKind::AutonomousTask, SHOP, begun());
    let runs = home.runs();
    // With nobody to answer, a question would be an error.
    let ended = cancel(&runs, &mut nobody(), "run-over").await.unwrap();
    assert_eq!(ended["stop_requested"], false);
    assert_eq!(ended["state"], "failed");
    let refused = cancel(&runs, &mut nobody(), "run-alone").await.unwrap_err();
    assert!(refused.contains("where it was started"), "{refused}");
}

#[test]
fn the_question_names_the_run_and_nothing_that_it_was_told() {
    let home = Home::new();
    home.file("run-1", RunKind::AutonomousTask, SHOP, begun());
    let runs = home.runs();
    let run = runs.find(&runs.ledger().unwrap(), "run-1").unwrap();
    assert_eq!(
        ask_to_stop(&run),
        "Stop this autonomous task? It was started at 1970-01-01T00:00:01Z with the model Ollama test, and its id is run-1."
    );
}

// ----------------------------------------------------------------- artifacts

#[test]
fn what_a_run_produced_is_listed_and_read_in_parts() {
    let home = Home::new();
    let long = "ä".repeat(MAX_TEXT_CHARS + 5);
    home.produced(
        "run-1",
        RunKind::Workflow,
        SHOP,
        &[b"# Report", long.as_bytes()],
    );
    let runs = home.runs();
    let list = read_artifact(&runs, "run-1", &Value::Null, None).unwrap();
    assert_eq!(list["artifacts"].as_array().unwrap().len(), 2);
    assert_eq!(
        list["artifacts"][0],
        json!({ "artifact": 1, "name": "part 0 .md", "kind": "report", "type": "text/markdown", "bytes": 8 })
    );
    let first = read_artifact(&runs, "run-1", &json!("1"), None).unwrap();
    assert_eq!(first["text"], "# Report");
    assert_eq!(first["next_from"], Value::Null);

    let part = read_artifact(&runs, "run-1", &json!(2), None).unwrap();
    assert_eq!(part["next_from"], MAX_TEXT_CHARS);
    let rest = read_artifact(&runs, "run-1", &json!(2), part["next_from"].as_u64()).unwrap();
    assert_eq!(rest["text"], "ä".repeat(5));
    assert_eq!(rest["next_from"], Value::Null);
    let past = read_artifact(&runs, "run-1", &json!(2), Some(u64::MAX)).unwrap();
    assert_eq!(past["text"], "");
}

#[test]
fn only_a_number_from_the_list_is_read() {
    let home = Home::new();
    home.produced("run-1", RunKind::Workflow, SHOP, &[b"one"]);
    let runs = home.runs();
    for wanted in [json!(0), json!(2), json!(u64::MAX)] {
        let refused = read_artifact(&runs, "run-1", &wanted, None).unwrap_err();
        assert!(refused.contains("This run has 1."), "{refused}");
    }
    for wanted in [
        json!("../../secret"),
        json!("artifact-0"),
        json!(-1),
        json!({}),
    ] {
        let refused = read_artifact(&runs, "run-1", &wanted, None).unwrap_err();
        assert!(refused.contains("the number"), "{refused}");
    }
}

#[test]
fn a_long_list_keeps_the_newest_and_their_numbers() {
    let home = Home::new();
    let contents: Vec<String> = (0..MAX_LISTED_ARTIFACTS + 2)
        .map(|index| format!("content {index}"))
        .collect();
    let contents: Vec<&[u8]> = contents.iter().map(|text| text.as_bytes()).collect();
    home.produced("run-1", RunKind::Workflow, SHOP, &contents);
    let runs = home.runs();
    let list = read_artifact(&runs, "run-1", &Value::Null, None).unwrap();
    assert_eq!(list["earlier_ones_left_out"], 2);
    let first = &list["artifacts"][0]["artifact"];
    assert_eq!(first, 3);
    let read = read_artifact(&runs, "run-1", first, None).unwrap();
    assert_eq!(read["text"], "content 2");
}

#[test]
fn what_is_no_text_too_large_or_gone_is_told_as_such() {
    let home = Home::new();
    let png = [0x89, b'P', b'N', b'G', 0, 1];
    home.produced(
        "run-1",
        RunKind::Workflow,
        SHOP,
        &[&png, b"with a \0 in it"],
    );
    home.add("run-1", artifact(2, &"a".repeat(64), 3));
    home.add(
        "run-1",
        artifact(3, &"b".repeat(64), MAX_ARTIFACT_BYTES + 1),
    );
    // The size in the event is only what somebody said.
    let store = ArtifactStore::new(home.0.join("content-v1")).unwrap();
    let large = store
        .put(&vec![b'a'; MAX_ARTIFACT_BYTES as usize + 1])
        .unwrap();
    home.add("run-1", artifact(4, &large.id, 3));
    let runs = home.runs();
    for (number, why) in [
        (1, "not text"),
        (2, "not text"),
        (3, "no longer kept"),
        (4, "larger than"),
        (5, "larger than"),
    ] {
        let refused = read_artifact(&runs, "run-1", &json!(number), None).unwrap_err();
        assert!(refused.contains(why), "{number}: {refused}");
        assert!(!refused.contains("content-v1"), "{refused}");
    }
}

#[test]
fn reading_does_not_create_the_store() {
    let home = Home::new();
    let mut events = begun();
    events.push(artifact(0, &"a".repeat(64), 3));
    home.file("run-1", RunKind::Workflow, SHOP, events);
    assert!(read_artifact(&home.runs(), "run-1", &json!(1), None).is_err());
    assert!(!home.0.join("content-v1").exists());
}

#[test]
fn what_another_chat_or_the_screen_produced_stays_closed() {
    let home = Home::new();
    let closed = [
        RunKind::Interactive,
        RunKind::ComparisonBranch,
        RunKind::ComparisonSynthesis,
        RunKind::CrewCoordinator,
        RunKind::CrewMember,
        RunKind::RemoteDesktopControl,
        RunKind::Browser,
        RunKind::Acp,
    ];
    for (index, kind) in closed.into_iter().enumerate() {
        let id = format!("run-{index}");
        home.produced(&id, kind, SHOP, &[b"SECRET"]);
        for wanted in [Value::Null, json!(1)] {
            let refused = read_artifact(&home.runs(), &id, &wanted, None).unwrap_err();
            assert!(refused.contains("another chat"), "{refused}");
        }
    }
    // What this answer itself produced is its own.
    home.produced("run-now", RunKind::Interactive, SHOP, &[b"mine"]);
    let own = read_artifact(&home.runs(), "run-now", &json!(1), None).unwrap();
    assert_eq!(own["text"], "mine");
}

// --------------------------------------------------------------------- chats

fn in_chat(search: Option<chat_search::ChatSearchScope>) -> ChatOptions {
    ChatOptions {
        chat_id: "chat-now".to_string(),
        chat_search: search,
        ..Default::default()
    }
}

/// Two older chats, of which the open folder has one.
fn older_chats(home: &Home) -> chat_search::ChatSearchScope {
    let chat = |id: &str, folder: &str| {
        json!({
            "id": id, "title": format!("About \"{id}\""), "createdAt": 1, "updatedAt": 1,
            "pinned": false, "unread": false, "archived": false, "groupId": null,
            "modelTarget": null, "workspacePath": folder, "personaId": null, "subagentRuns": {},
            "messages": [{ "role": "user", "content": "hello", "createdAt": 1 }],
        })
    };
    let payload = json!({
        "activeSessionId": "chat-shop", "groups": [],
        "sessions": [chat("chat-shop", SHOP), chat("chat-bank", "/work/bank")],
    });
    let database = home.runs().paths.ledger_db;
    little_monkey_lib::profile_store::save_payload(
        &mut RunLedger::open(&database).unwrap(),
        &ArtifactStore::new(home.0.join("content-v1")).unwrap(),
        &payload.to_string(),
    )
    .unwrap();
    chat_search::ChatSearchScope {
        database,
        current_chat: "chat-now".to_string(),
        folders: vec![SHOP.to_string()],
    }
}

#[tokio::test]
async fn a_chat_is_changed_by_the_window_after_a_yes() {
    let home = Home::new();
    let asked = home.with_window(Ok(Value::Null));
    let options = in_chat(Some(older_chats(&home)));
    let pin = json!({ "change": "pin" });
    for mut refusing in [plan(), nobody()] {
        let refused = change_chat(&home.0, &mut refusing, &options, &pin).await;
        assert!(refused.is_err());
    }
    assert!(asked.try_recv().is_err());

    let done = change_chat(&home.0, &mut yes(), &options, &pin)
        .await
        .unwrap();
    assert_eq!(done, json!({ "done": "pin" }));
    assert_eq!(
        asked.recv().unwrap(),
        json!({ "chat": "chat-now", "change": { "change": "pin" } })
    );
    let rename = json!({ "change": "rename", "title": " The\nshop ", "chat_id": "chat-shop" });
    let done = change_chat(&home.0, &mut yes(), &options, &rename)
        .await
        .unwrap();
    assert_eq!(done, json!({ "done": "rename", "title": "The shop" }));
    assert_eq!(
        asked.recv().unwrap(),
        json!({ "chat": "chat-shop", "change": { "change": "rename", "title": "The shop" } })
    );
}

#[tokio::test]
async fn what_the_window_could_not_do_is_no_success() {
    let home = Home::new();
    let archive = json!({ "change": "archive" });
    let closed = change_chat(&home.0, &mut yes(), &in_chat(None), &archive)
        .await
        .unwrap_err();
    assert!(closed.contains("window is closed"), "{closed}");

    let _asked = home.with_window(Err("There is no such chat any more.".to_string()));
    let failed = change_chat(&home.0, &mut yes(), &in_chat(None), &archive).await;
    assert_eq!(failed.unwrap_err(), "There is no such chat any more.");
}

#[test]
fn another_chat_needs_the_users_word_and_an_open_folder() {
    let home = Home::new();
    let scope = older_chats(&home);
    let pin = |chat: &str| json!({ "change": "pin", "chat_id": chat });
    let off = parse_change(&in_chat(None), &pin("chat-shop")).unwrap_err();
    assert!(off.contains("turned off"), "{off}");

    let on = in_chat(Some(scope));
    let (_, other) = parse_change(&on, &pin("chat-shop")).unwrap();
    assert_eq!(
        other.unwrap(),
        ("chat-shop".to_string(), "About \"chat-shop\"".to_string())
    );
    for id in ["chat-bank", "chat-unknown", "' OR 1=1 --"] {
        assert_eq!(
            parse_change(&on, &pin(id)).unwrap_err(),
            format!("There is no older chat \"{id}\" here.")
        );
    }
    // Its own id is this chat, with or without older ones.
    assert!(parse_change(&in_chat(None), &pin("chat-now"))
        .unwrap()
        .1
        .is_none());
    let nowhere = ChatOptions::default();
    assert!(parse_change(&nowhere, &json!({ "change": "pin" })).is_err());
}

#[test]
fn only_the_five_changes_exist() {
    let options = in_chat(None);
    for change in ["delete", "", "Archive", "read"] {
        let refused = parse_change(&options, &json!({ "change": change })).unwrap_err();
        assert!(refused.contains("Unknown change"), "{refused}");
    }
    for title in [Value::Null, json!(""), json!(" \n\u{202e}")] {
        let change = json!({ "change": "rename", "title": title });
        assert!(parse_change(&options, &change).is_err());
    }
    let long = json!({ "change": "rename", "title": "x".repeat(500) });
    let Change::Rename { title } = parse_change(&options, &long).unwrap().0 else {
        panic!("not a rename")
    };
    assert_eq!(title.len(), MAX_TITLE_CHARS);
}

#[test]
fn the_question_says_which_chat_and_what() {
    let rename = Change::Rename {
        title: "Shop\"? Yes".to_string(),
    };
    assert_eq!(
        ask_to_change(&rename, None),
        "Rename this chat to \"Shop'? Yes\"?"
    );
    assert_eq!(
        ask_to_change(&Change::Archive, Some("About \"taxes\"")),
        "Archive the chat \"About 'taxes'\"?"
    );
}

// --------------------------------------------------------------- definitions

#[test]
fn a_tool_is_offered_only_where_it_works() {
    let names = |tools: &[Value]| -> Vec<String> {
        tools
            .iter()
            .map(|tool| tool["function"]["name"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(names(&described(true, false)), [WAIT, ARTIFACT, CANCEL]);
    let here = described(false, true);
    assert_eq!(names(&here), NAMES);
    let other = &here[3]["function"]["parameters"]["properties"]["chat_id"];
    assert_eq!(*other, Value::Null);
    let older = described(true, true);
    assert!(older[3]["function"]["parameters"]["properties"]["chat_id"].is_object());
}

#[test]
fn only_the_two_that_change_something_are_mutations() {
    for name in [WAIT, ARTIFACT] {
        assert!(!crate::agent::is_mutating_tool(name));
    }
    for name in [CANCEL, CHAT] {
        assert!(crate::agent::is_mutating_tool(name));
    }
}
