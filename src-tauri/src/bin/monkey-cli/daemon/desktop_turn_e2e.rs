//! Whole chat turns of the desktop app, from the recipe the window hands over to
//! what the runner's own `task run` child did: one whose process dies half way,
//! one that works in a folder on another computer, one that breaks its page, one
//! that outgrows the context window while its commands run, two whose subagent
//! starts commands, one that is stopped, and one whose provider is down.
//!
//! The harness is that of [`super::channel_agent_e2e`]: the real command line
//! program, the real engine and an isolated home. Only the model is a stand-in,
//! and `ssh`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use little_monkey_lib::checkpoints;
use little_monkey_lib::recipes::{
    DesktopCheckpointSnapshot, DesktopGenerationSettingsSnapshot, DesktopToolProfileSnapshot,
    DesktopTurnSnapshot, DesktopWorkspaceRootSnapshot, RemoteWorkspaceSnapshot,
    DESKTOP_TURN_SCHEMA_VERSION,
};
use little_monkey_lib::run_protocol::{
    CapabilityAssessment, CapabilityState, ModelCapabilitiesSnapshot, ModelTargetSnapshot,
    PermissionMode, PermissionPolicySnapshot, RootAccess, RootGrant, ToolPolicyDecision,
    WorkspaceContext,
};
use serde_json::{json, Value};

use super::channel_agent_e2e::{
    approve_pending, in_isolated_process, isolation_is_real, json_response, sse_response,
    HttpFixture, SilentNotifier, SKIPPED,
};
use super::engine::{DaemonEngine, RealProcessAdapter, SystemClock};
use super::ingress_store::StoredIngressTurn;
use super::ledger::SharedLedger;
use super::store::{DaemonConfig, DaemonPaths, DaemonStore, JobState};

const SESSION: &str = "session-e2e";
const MODEL: &str = "e2e-fixture";
const PATIENCE: Duration = Duration::from_secs(120);

fn calls(name: &str, arguments: Value) -> String {
    let call = json!({
        "index": 0,
        "id": format!("call_{name}"),
        "type": "function",
        "function": { "name": name, "arguments": arguments.to_string() },
    });
    sse_response(&[
        json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [call] } }] }),
        json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": "tool_calls" }] }),
    ])
}

fn says(text: &str) -> String {
    sse_response(&[
        json!({ "choices": [{ "index": 0, "delta": { "content": text } }] }),
        json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": "stop" }] }),
    ])
}

/// How many tool results the model was shown, which is how far the turn is.
fn results(body: &str) -> usize {
    let request: Value = serde_json::from_str(body).unwrap_or_default();
    let messages = request["messages"].as_array().cloned().unwrap_or_default();
    messages
        .iter()
        .filter(|message| message["role"] == "tool")
        .count()
}

/// What the model was asked, without the questions about its settings.
fn questions(model: &HttpFixture) -> Vec<String> {
    let mut asked = model.requests();
    asked.retain(|request| request.contains("/chat/completions"));
    asked
}

/// A turn as the window freezes it, working in `folder` here or in `remote`.
fn recipe(model: &str, folder: Option<&Path>, remote: Option<RemoteWorkspaceSnapshot>) -> Value {
    let unknown = || CapabilityAssessment {
        state: CapabilityState::Unknown,
        evidence: "stand-in".to_string(),
    };
    let folder = folder.map(|folder| folder.to_string_lossy().into_owned());
    let turn = DesktopTurnSnapshot {
        schema_version: DESKTOP_TURN_SCHEMA_VERSION,
        session_id: SESSION.to_string(),
        turn_id: "turn-e2e".to_string(),
        submitted_at_ms: 1,
        execution_base_url: Some(model.to_string()),
        history: vec![json!({ "role": "user", "content": "do the work" })],
        target: ModelTargetSnapshot::ManagedLlama {
            target_id: "target-e2e".to_string(),
            label: "Stand-in".to_string(),
            model_id: MODEL.to_string(),
            model_path: "/models/e2e.gguf".to_string(),
            capabilities: ModelCapabilitiesSnapshot {
                tool_calling: unknown(),
                vision: unknown(),
                embeddings: unknown(),
                structured_output: unknown(),
                image_generation: unknown(),
                audio: unknown(),
                runtime_lifecycle: unknown(),
                fim: unknown(),
                code_completion: unknown(),
                inline_edit: unknown(),
                fim_metadata: None,
            },
            estimated_memory_bytes: None,
        },
        workspace: folder.as_ref().map(|folder| WorkspaceContext {
            workspace_id: "workspace-e2e".to_string(),
            primary_root_id: "root-e2e".to_string(),
            roots: vec![RootGrant {
                root_id: "root-e2e".to_string(),
                canonical_path: folder.clone(),
                access: RootAccess::ReadWrite,
                allow_symlinks_within_root: false,
            }],
            repository_policy: None,
        }),
        execution_roots: folder
            .iter()
            .map(|folder| DesktopWorkspaceRootSnapshot {
                root_id: "root-e2e".to_string(),
                canonical_path: folder.clone(),
                label: "project".to_string(),
                is_primary: true,
            })
            .collect(),
        permission_policy: PermissionPolicySnapshot {
            mode: PermissionMode::AcceptEdits,
            unattended: true,
            approval_timeout_ms: 60_000,
            default_tool_decision: ToolPolicyDecision::Prompt,
            tool_rules: Vec::new(),
            allow_network: false,
            allow_external_mutations: false,
            egress_allowlist: None,
            channel_send: None,
        },
        generation: DesktopGenerationSettingsSnapshot {
            temperature: None,
            top_p: None,
            seed: None,
            stop: Vec::new(),
            num_ctx: None,
            num_predict: None,
            format: None,
            think: None,
            hide_thinking: false,
            keep_alive: None,
            effort: None,
        },
        tool_profile: DesktopToolProfileSnapshot {
            memory_enabled: false,
            web_tools_enabled: false,
            verify_enabled: false,
            verify_max_rounds: 0,
            standards_checker_command_ids: Vec::new(),
            subagents_enabled: false,
            chat_search_enabled: false,
            pictures_enabled: false,
            page_check_enabled: false,
        },
        mcp_servers: Vec::new(),
        attached_stack_ids: Vec::new(),
        attached_stack_names: Vec::new(),
        attachments: Vec::new(),
        workspace_mutation_required: false,
        context_policy: None,
        checkpoint: Some(DesktopCheckpointSnapshot {
            anchor_index: 4,
            label: "Mend it".to_string(),
            max_keep: 20,
        }),
        remote_workspace: remote,
        stand_ins: Vec::new(),
    };
    json!({
        "version": 1,
        "name": "desktop-e2e",
        "target": { "local_url": model, "model": MODEL },
        "workspace": folder,
        "permission_mode": "acceptEdits",
        "system": "You help.",
        "prompt": "do the work",
        "max_iterations": 6,
        "timeout_seconds": 120,
        "desktop_turn": turn,
    })
}

fn monkey(args: &[&str]) -> String {
    let program = super::monkey_executable().expect("the command line program");
    let output = Command::new(program).args(args).output().expect("start it");
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The resident runner, in this process.
struct Runner {
    paths: DaemonPaths,
    engine: DaemonEngine<RealProcessAdapter, SilentNotifier, SystemClock>,
}

impl Runner {
    fn new() -> Self {
        let roots = little_monkey_lib::app_paths::ensure_agent_config_roots().expect("roots");
        let paths = DaemonPaths::under(&roots.legacy);
        paths.ensure().expect("daemon paths");
        let config = DaemonConfig::default();
        config.save(&paths).expect("daemon config");
        let engine = DaemonEngine::new(
            DaemonStore::open(&paths).expect("engine store"),
            SharedLedger::open(&paths.ledger_db).expect("engine ledger"),
            paths.clone(),
            config,
            RealProcessAdapter::current().expect("process adapter"),
            SilentNotifier,
            SystemClock,
            "e2e-daemon".to_string(),
        );
        Self { paths, engine }
    }

    /// Hands the turn over with the command the app uses.
    fn submit(&self, root: &Path, recipe: &Value) {
        self.submit_in(SESSION, root, recipe);
    }

    /// The same for the chat `session`.
    fn submit_in(&self, session_id: &str, root: &Path, recipe: &Value) {
        let mut recipe = recipe.clone();
        recipe["desktop_turn"]["session_id"] = json!(session_id);
        let file = root.join(format!("turn-of-{session_id}.json"));
        std::fs::write(&file, recipe.to_string()).expect("write the turn");
        let session = format!("desktop:{session_id}");
        monkey(&[
            "daemon",
            "run",
            &file.to_string_lossy(),
            "--ingress-source",
            "desktop",
            "--ingress-account",
            session_id,
            "--ingress-event",
            "turn-e2e",
            "--ingress-session",
            &session,
            "--max-attempts",
            "1",
            "--allow-commit",
            "false",
            "--json",
        ]);
    }

    fn store(&self) -> DaemonStore {
        DaemonStore::open(&self.paths).expect("store")
    }

    /// The accepted turns, oldest first.
    fn turns(&self) -> Vec<StoredIngressTurn> {
        let mut turns = self.store().recent_ingress_turns(10).expect("turns");
        turns.sort_by_key(|turn| (turn.continuation_attempt, turn.created_at_ms));
        turns
    }

    /// Works until `done`, and fails with the runs' own words if it takes long.
    async fn work(&mut self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !done(self) {
            assert!(
                Instant::now() < deadline,
                "timed out: {what}\n{}",
                self.logs()
            );
            self.engine.tick().expect("engine tick");
            for turn in self.turns() {
                if let Some(run) = turn.job_id.and_then(|job| self.job(&job).1) {
                    approve_pending(&self.paths, &run);
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    fn job(&self, job_id: &str) -> (JobState, Option<String>, Option<u32>) {
        let job = self
            .store()
            .get_job(job_id)
            .expect("job read")
            .expect("job");
        (job.state, job.run_id, job.process_id)
    }

    fn state(&self, turn: usize) -> Option<JobState> {
        Some(self.job(self.turns().get(turn)?.job_id.as_deref()?).0)
    }

    /// The checkpoints that the run's events name.
    fn checkpoints(&self, turn: usize) -> Vec<String> {
        let events: Value = serde_json::from_str(&self.events(turn)).expect("events");
        events
            .as_array()
            .expect("a list")
            .iter()
            .filter(|envelope| envelope["event"]["type"] == "checkpoint_linked")
            .map(|envelope| envelope["event"]["payload"]["checkpoint_id"].as_str())
            .map(|id| id.expect("an id").to_string())
            .collect()
    }

    fn events(&self, turn: usize) -> String {
        let job = self.turns()[turn].job_id.clone().expect("a job");
        let run = self.job(&job).1.expect("a run");
        let ledger = SharedLedger::open(&self.paths.ledger_db).expect("ledger");
        let events = ledger
            .run_ledger()
            .expect("runs")
            .load_events(&run, 0, 500)
            .expect("events");
        serde_json::to_string(&events).expect("events as text")
    }

    fn logs(&self) -> String {
        let logs = std::fs::read_dir(&self.paths.logs)
            .into_iter()
            .flatten()
            .flatten();
        logs.filter_map(|log| std::fs::read_to_string(log.path()).ok())
            .collect()
    }
}

fn skipped(root: &Path) -> bool {
    let skipped = !isolation_is_real(root);
    if skipped {
        println!("{SKIPPED}: the app-data directory cannot be moved here");
    }
    skipped
}

/// The run's process is killed while the model answers for the second time. The
/// turn goes on in a new run that knows what was done, and does none of it again.
#[test]
fn a_turn_whose_process_dies_goes_on_where_it_was() {
    in_isolated_process(
        "desktop_turn_e2e",
        "a_turn_whose_process_dies_goes_on_where_it_was",
        |root| Box::pin(cut_off(root)),
    );
}

async fn cut_off(root: PathBuf) {
    if skipped(&root) {
        return;
    }
    let root = root.canonicalize().expect("root");
    let project = root.join("project");
    std::fs::create_dir_all(&project).expect("project");
    let (thinking, killed) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (reached, over) = (thinking.clone(), killed.clone());
    let model = HttpFixture::spawn(move |head, body, _| {
        if !head.contains("/chat/completions") {
            return json_response(r#"{"error":"unexpected"}"#);
        }
        if body.contains("[Interrupted turn]") {
            return says("The rest is done.");
        }
        if results(body) == 0 {
            return calls("write_file", json!({ "path": "a.txt", "content": "one\n" }));
        }
        reached.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + PATIENCE;
        while !over.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        says("nobody hears this")
    })
    .expect("the model");

    let mut runner = Runner::new();
    runner.submit(&root, &recipe(&model.base, Some(&project), None));
    runner
        .work("the second question", |_| thinking.load(Ordering::SeqCst))
        .await;
    assert_eq!(
        std::fs::read_to_string(project.join("a.txt")).expect("a.txt"),
        "one\n"
    );
    // Changed by the person in the meantime; doing the step again would undo it.
    std::fs::write(project.join("a.txt"), "two\n").expect("change a.txt");

    let job = runner.turns()[0].job_id.clone().expect("a job");
    let process = runner.job(&job).2.expect("a process").to_string();
    let status = Command::new("kill")
        .args(["-KILL", &process])
        .status()
        .expect("kill");
    assert!(status.success());
    killed.store(true, Ordering::SeqCst);

    runner
        .work("the rest of the turn", |runner| {
            runner.state(1) == Some(JobState::Succeeded)
        })
        .await;
    let turns = runner.turns();
    assert_eq!(turns.len(), 2, "{turns:?}");
    assert_eq!(
        turns[1].parent_ingress_id.as_deref(),
        Some(turns[0].ingress_id.as_str())
    );
    assert_eq!(runner.state(0), Some(JobState::Failed));
    assert!(
        runner.events(0).contains("The turn goes on in a new run"),
        "{}",
        runner.events(0)
    );
    assert!(
        runner.events(1).contains("The rest is done."),
        "{}",
        runner.events(1)
    );
    assert_eq!(
        std::fs::read_to_string(project.join("a.txt")).expect("a.txt"),
        "two\n"
    );
    let asked = questions(&model);
    let rest: Vec<_> = asked
        .iter()
        .filter(|text| text.contains("[Interrupted turn]"))
        .collect();
    assert_eq!((asked.len(), rest.len()), (3, 1), "{asked:?}");
    assert!(
        rest[0].contains("- write_file ") && rest[0].contains(": done"),
        "{}",
        rest[0]
    );

    // The ended process left its checkpoint open. The app closes it, and the chat
    // can take back what the turn did.
    let kept = little_monkey_lib::app_paths::data_dir()
        .expect("data")
        .join("checkpoints");
    let filed = || checkpoints::list_impl(&kept, Some(SESSION)).expect("checkpoints");
    assert!(filed().is_empty());
    let linked: Vec<String> = [0, 1]
        .into_iter()
        .flat_map(|turn| runner.checkpoints(turn))
        .collect();
    let changed: Vec<_> = linked
        .iter()
        .filter_map(|id| checkpoints::finished_impl(&kept, id).expect("close it"))
        .filter(|summary| !summary.files.is_empty())
        .collect();
    assert_eq!(changed.len(), 1, "{linked:?}");
    let file = project.join("a.txt");
    assert_eq!(changed[0].files, [file.to_string_lossy()]);
    let filed = filed();
    assert_eq!((filed.len(), filed[0].anchor_index), (1, 4));
    assert_eq!(filed[0].label, "Mend it");
    checkpoints::revert_impl(&kept, &changed[0].id).expect("revert");
    assert!(!file.exists());
    checkpoints::reapply_impl(&kept, &changed[0].id).expect("reapply");
    assert_eq!(std::fs::read_to_string(&file).expect("a.txt"), "two\n");
}

/// The page works again once a second edit has put right what the first one
/// broke, and the turn ends only then.
#[test]
fn a_turn_mends_the_page_its_edit_broke() {
    in_isolated_process(
        "desktop_turn_e2e",
        "a_turn_mends_the_page_its_edit_broke",
        |root| Box::pin(broken_page(root)),
    );
}

/// The window's side of the browser panel. Answers with what the page is like
/// after each edit, and returns what it was asked for.
fn panel(directory: PathBuf, file: PathBuf) -> Arc<Mutex<Vec<Value>>> {
    let own = little_monkey_lib::process_tree::ProcessIdentity::of(std::process::id())
        .expect("this process");
    std::fs::create_dir_all(&directory).expect("the panel's folder");
    std::fs::write(
        directory.join("helper.json"),
        json!({ "pid": own.pid, "start_time": own.start_time }).to_string(),
    )
    .expect("helper.json");
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(50));
        for entry in std::fs::read_dir(&directory)
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".request.json") else {
                continue;
            };
            let request: Value =
                serde_json::from_slice(&std::fs::read(entry.path()).expect("a request"))
                    .expect("a request as JSON");
            std::fs::remove_file(entry.path()).expect("take the request");
            let problems = match std::fs::read_to_string(&file).unwrap_or_default().trim() {
                "broken" => json!(["cart is not defined"]),
                _ => json!([]),
            };
            let url = &request["action"]["url"];
            let page = json!({ "Ok": { "url": url, "title": "Shop", "text": "Cart", "elements": [], "problems": problems } });
            seen.lock().expect("asked").push(request.clone());
            let answer = directory.join(format!("{id}.answer.json"));
            std::fs::write(answer.with_extension("new"), page.to_string()).expect("the answer");
            std::fs::rename(answer.with_extension("new"), answer).expect("hand it over");
        }
    });
    asked
}

async fn broken_page(root: PathBuf) {
    if skipped(&root) {
        return;
    }
    let root = root.canonicalize().expect("root");
    let project = root.join("project");
    std::fs::create_dir_all(&project).expect("project");
    let page = Arc::new(Mutex::new(String::new()));
    let address = page.clone();
    let model = HttpFixture::spawn(move |head, body, _| {
        if !head.contains("/chat/completions") {
            return json_response("{}");
        }
        let write = |content: &str| {
            calls(
                "write_file",
                json!({ "path": "app.js", "content": content }),
            )
        };
        let page = address.lock().expect("address").clone();
        match (results(body), body.contains("[Page check]")) {
            (0, _) => calls("browser_panel", json!({ "action": "open", "url": page })),
            (1, _) => write("broken\n"),
            (2, false) => says("The cart is ready."),
            (2, true) => write("mended\n"),
            _ => says("I mended the cart."),
        }
    })
    .expect("the model");
    let shop = format!("{}/shop", model.base);
    page.lock().expect("address").clone_from(&shop);
    let data = little_monkey_lib::app_paths::data_dir().expect("the data folder");
    let asked = panel(data.join("browser-panel"), project.join("app.js"));

    let mut runner = Runner::new();
    let mut recipe = recipe(&model.base, Some(&project), None);
    recipe["desktop_turn"]["tool_profile"]["page_check_enabled"] = json!(true);
    runner.submit(&root, &recipe);
    runner
        .work("the turn", |runner| {
            runner.state(0) == Some(JobState::Succeeded)
        })
        .await;

    assert_eq!(
        std::fs::read_to_string(project.join("app.js")).expect("app.js"),
        "mended\n"
    );
    let kept = data.join("checkpoints");
    let filed = checkpoints::list_impl(&kept, Some(SESSION)).expect("checkpoints");
    assert_eq!((filed.len(), filed[0].files), (1, 1));
    assert_eq!(runner.checkpoints(0), [filed[0].id.clone()]);
    let asked: Vec<_> = asked
        .lock()
        .expect("asked")
        .iter()
        .map(|request| (request["chat"].clone(), request["action"].clone()))
        .collect();
    let check = json!({ "action": "check", "url": shop, "picture": false });
    assert_eq!(
        asked,
        [
            (json!(SESSION), json!({ "action": "open", "url": shop })),
            (json!(SESSION), check.clone()),
            (json!(SESSION), check),
        ]
    );
    let questions = questions(&model);
    assert_eq!(questions.len(), 5, "{questions:?}");
    assert!(
        questions[3].contains("cart is not defined"),
        "{}",
        questions[3]
    );
    let events = runner.events(0);
    for expected in [
        format!("{shop}: 1 problem"),
        format!("{shop} loads without errors"),
        "I mended the cart.".to_string(),
    ] {
        assert!(events.contains(&expected), "{expected}: {events}");
    }
}

/// The turn starts a command that goes on and one that ends, and is compacted
/// before it needs either again. The summary names no id, as a real one may not.
#[test]
fn a_compacted_turn_still_reaches_its_background_commands() {
    in_isolated_process(
        "desktop_turn_e2e",
        "a_compacted_turn_still_reaches_its_background_commands",
        |root| Box::pin(compacted(root)),
    );
}

/// The id after `state` in the list that a compaction leaves.
fn listed_id(body: &str, state: &str) -> Option<String> {
    let request: Value = serde_json::from_str(body).ok()?;
    let text = request["messages"]
        .as_array()?
        .iter()
        .filter(|message| message["role"] == "user")
        .filter_map(|message| message["content"].as_str())
        .find(|text| text.contains("Background commands as they are now"))?;
    let line = text.lines().find(|line| line.starts_with(state))?;
    Some(line.strip_prefix(state)?.split_whitespace().next()?.into())
}

fn wait_for_an_ended_command() {
    let data = little_monkey_lib::app_paths::data_dir().expect("data");
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        let commands = little_monkey_lib::runner_shell::list(&data).expect("commands");
        if commands.iter().any(|command| !command.is_running()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

async fn compacted(root: PathBuf) {
    if skipped(&root) {
        return;
    }
    let root = root.canonicalize().expect("root");
    let project = root.join("project");
    std::fs::create_dir_all(&project).expect("project");
    let line = "a long file that fills the context window\n";
    std::fs::write(project.join("long.txt"), line.repeat(1_000)).expect("long.txt");

    let step = Arc::new(Mutex::new(0));
    let model = HttpFixture::spawn(move |head, body, _| {
        if !head.contains("/chat/completions") {
            return json_response(r#"{"error":"unexpected"}"#);
        }
        if body.contains("You compress the working history") {
            return says("SUMMARY: two commands were started");
        }
        let mut step = step.lock().expect("step");
        *step += 1;
        let start = |command: &str| {
            calls(
                "run_shell",
                json!({ "command": command, "run_in_background": true }),
            )
        };
        let long = || calls("read_file", json!({ "path": "long.txt" }));
        match *step {
            1 => start("echo server-is-up; sleep 60"),
            2 => start("sleep 1; echo build-is-done; exit 3"),
            3 => {
                // The turn is faster than the build, which has to end first.
                wait_for_an_ended_command();
                long()
            }
            4..=5 => long(),
            6 => match listed_id(body, "- ended with exit code 3: ") {
                Some(id) => calls("shell_output", json!({ "id": id })),
                None => says("The build is lost."),
            },
            7 => match listed_id(body, "- running: ") {
                Some(id) => calls("shell_kill", json!({ "id": id })),
                None => says("The server is lost."),
            },
            _ => says("Both were found."),
        }
    })
    .expect("the model");

    let mut runner = Runner::new();
    let mut recipe = recipe(&model.base, Some(&project), None);
    recipe["max_iterations"] = json!(12);
    recipe["desktop_turn"]["context_policy"] = json!({
        "enabled": true,
        "threshold_percent": 85,
        "summarize": true,
        "limit_tokens": 32_768,
    });
    runner.submit(&root, &recipe);
    runner
        .work("the turn", |runner| {
            matches!(
                runner.state(0),
                Some(JobState::Succeeded | JobState::Failed)
            )
        })
        .await;

    let events = runner.events(0);
    let asked = questions(&model);
    let last = asked.last().expect("a question");
    assert!(events.contains("Context compacted"), "{events}");
    assert!(
        events.contains("Both were found."),
        "{events}\n{}\n{last}",
        runner.logs()
    );
    assert!(last.contains("build-is-done"), "{last}");
    let data = little_monkey_lib::app_paths::data_dir().expect("data");
    let left = little_monkey_lib::runner_shell::list(&data).expect("commands");
    assert_eq!(left.len(), 2);
    assert!(left.iter().all(|task| !task.is_running()), "{left:?}");
}

/// A turn whose subagent may start commands.
fn with_subagents(model: &str, project: &Path) -> Value {
    let mut recipe = recipe(model, Some(project), None);
    recipe["desktop_turn"]["tool_profile"]["subagents_enabled"] = json!(true);
    recipe["max_iterations"] = json!(12);
    recipe
}

fn commands() -> Vec<little_monkey_lib::runner_shell::RunnerShell> {
    let data = little_monkey_lib::app_paths::data_dir().expect("data");
    little_monkey_lib::runner_shell::list(&data).expect("commands")
}

fn delegate() -> String {
    calls(
        "task",
        json!({ "description": "build it", "prompt": "Build it.", "profile": "code" }),
    )
}

/// The subagent reports while its build runs. The build fails after that, and the
/// turn has to hear of it; a server ends with the report, and only what is meant
/// to go on does.
#[test]
fn the_report_of_a_subagent_waits_for_its_commands() {
    in_isolated_process(
        "desktop_turn_e2e",
        "the_report_of_a_subagent_waits_for_its_commands",
        |root| Box::pin(subagent_waits(root)),
    );
}

async fn subagent_waits(root: PathBuf) {
    if skipped(&root) {
        return;
    }
    let root = root.canonicalize().expect("root");
    let project = root.join("project");
    std::fs::create_dir_all(&project).expect("project");

    let step = Arc::new(Mutex::new(0));
    let model = HttpFixture::spawn(move |head, body, _| {
        if !head.contains("/chat/completions") {
            return json_response(r#"{"error":"unexpected"}"#);
        }
        let mut step = step.lock().expect("step");
        *step += 1;
        let start = |command: &str, more: &str| {
            let mut arguments = json!({ "command": command, "run_in_background": true });
            if !more.is_empty() {
                arguments[more] = json!(true);
            }
            calls("run_shell", arguments)
        };
        match *step {
            1 => delegate(),
            2 => start("sleep 2; echo the-build-is-broken; exit 3", ""),
            3 => start("echo watching; sleep 300", "persistent"),
            4 => start("echo serving; sleep 300", "accept_connections"),
            5 => says("The build is under way."),
            6 if body.contains("ended with exit code 3")
                && body.contains("the-build-is-broken") =>
            {
                says("The build failed.")
            }
            7 if body.contains("The build failed.") && !body.contains("under way") => {
                says("The turn knows.")
            }
            other => says(&format!("Step {other} is wrong.")),
        }
    })
    .expect("the model");

    let mut runner = Runner::new();
    runner.submit(&root, &with_subagents(&model.base, &project));
    runner
        .work("the turn", |runner| {
            matches!(
                runner.state(0),
                Some(JobState::Succeeded | JobState::Failed)
            )
        })
        .await;

    let events = runner.events(0);
    assert!(
        events.contains("The turn knows."),
        "{events}\n{}",
        runner.logs()
    );
    let data = little_monkey_lib::app_paths::data_dir().expect("data");
    let running: Vec<_> = commands()
        .into_iter()
        .filter(|command| command.is_running())
        .collect();
    for command in &running {
        little_monkey_lib::runner_shell::stop(&data, &command.id).expect("stop it");
    }
    assert_eq!(commands().len(), 3);
    assert_eq!(running.len(), 1, "{running:?}");
    assert!(running[0].command.contains("watching"), "{running:?}");
}

/// Stopping a turn ends its process, and a subagent in it cleans up nothing.
#[test]
fn what_a_subagent_started_ends_with_a_stopped_turn() {
    in_isolated_process(
        "desktop_turn_e2e",
        "what_a_subagent_started_ends_with_a_stopped_turn",
        |root| Box::pin(stopped_subagent(root)),
    );
}

async fn stopped_subagent(root: PathBuf) {
    if skipped(&root) {
        return;
    }
    let root = root.canonicalize().expect("root");
    let project = root.join("project");
    std::fs::create_dir_all(&project).expect("project");

    let step = Arc::new(Mutex::new(0));
    let model = HttpFixture::spawn(move |head, _, _| {
        if !head.contains("/chat/completions") {
            return json_response(r#"{"error":"unexpected"}"#);
        }
        let mut step = step.lock().expect("step");
        *step += 1;
        match *step {
            1 => delegate(),
            2 => calls(
                "run_shell",
                json!({ "command": "echo building; sleep 300", "run_in_background": true }),
            ),
            _ => says("The build is under way."),
        }
    })
    .expect("the model");

    let mut runner = Runner::new();
    runner.submit(&root, &with_subagents(&model.base, &project));
    runner
        .work("the command", |_| {
            commands().iter().any(|command| command.is_running())
        })
        .await;
    let job = runner.turns()[0].job_id.clone().expect("a job");
    let now = chrono::Utc::now().timestamp_millis() as u64;
    runner.store().request_cancel(&job, now).expect("stop");
    runner
        .work("the end of the command", |runner| {
            runner.state(0) == Some(JobState::Cancelled)
                && commands().iter().all(|command| !command.is_running())
        })
        .await;
    let ended = commands();
    assert_eq!(ended.len(), 1);
    let reason = ended[0].reason.as_deref().unwrap_or_default();
    assert!(reason.contains("has ended"), "{ended:?}");
}

/// A command has a process group of its own, which the signal to the turn's does not reach.
#[test]
fn a_stopped_turn_takes_the_command_with_it_that_it_waits_for() {
    in_isolated_process(
        "desktop_turn_e2e",
        "a_stopped_turn_takes_the_command_with_it_that_it_waits_for",
        |root| Box::pin(stopped_command(root)),
    );
}

async fn stopped_command(root: PathBuf) {
    if skipped(&root) {
        return;
    }
    let root = root.canonicalize().expect("root");
    let project = root.join("project");
    std::fs::create_dir_all(&project).expect("project");
    std::fs::write(project.join("package.json"), "{}").expect("package");
    let test = "const { it } = require('node:test');\nit('adds', () => {});\n";
    std::fs::write(project.join("a.test.js"), test).expect("test");

    let model = HttpFixture::spawn(|head, body, _| {
        if !head.contains("/chat/completions") {
            return json_response(r#"{"error":"unexpected"}"#);
        }
        match results(body) {
            0 => calls("list_tests", json!({})),
            _ if !body.contains(r#"\"found\":1"#) => says("There are no tests."),
            _ => calls(
                "run_shell",
                json!({ "command": "echo $$ > started; sleep 300 & sleep 300" }),
            ),
        }
    })
    .expect("the model");

    let mut runner = Runner::new();
    runner.submit(&root, &recipe(&model.base, Some(&project), None));
    let started = || -> Option<u32> {
        let started = std::fs::read_to_string(project.join("started")).ok()?;
        started.trim().parse().ok()
    };
    runner
        .work("the command", |runner| {
            started().is_some()
                || matches!(
                    runner.state(0),
                    Some(JobState::Succeeded | JobState::Failed)
                )
        })
        .await;
    let Some(command) = started() else {
        panic!("it ran none: {:?}\n{}", questions(&model), runner.logs());
    };
    assert!(little_monkey_lib::os_signal::process_is_alive(command));
    let job = runner.turns()[0].job_id.clone().expect("a job");
    let now = chrono::Utc::now().timestamp_millis() as u64;
    runner.store().request_cancel(&job, now).expect("stop");
    runner
        .work("the end of the command", |runner| {
            runner.state(0) == Some(JobState::Cancelled)
                && !little_monkey_lib::os_signal::process_is_alive(command)
        })
        .await;
}

/// Writes the text of both files into the second and says how many there were.
const ADD_THE_NOTES: &str = r#"
const texts = [];
for (const path of ["answer.txt", "notes.txt"]) texts.push(await tools.read_file({ path }));
await tools.write_file({ path: "answer.txt", content: texts.join("") });
return texts.length;
"#;

/// A chat reads and writes in the other computer's folder, and only there: with
/// direct calls and in a program.
#[test]
fn a_turn_works_in_a_folder_on_another_computer() {
    in_isolated_process(
        "desktop_turn_e2e",
        "a_turn_works_in_a_folder_on_another_computer",
        |root| Box::pin(on_another_computer(root)),
    );
}

async fn on_another_computer(root: PathBuf) {
    use std::os::unix::fs::PermissionsExt;

    if skipped(&root) {
        return;
    }
    let root = root.canonicalize().expect("root");
    let there = root.join("there");
    let project = there.join("home/project");
    for folder in [&root.join("bin"), &there.join("bin"), &project] {
        std::fs::create_dir_all(folder).expect("folders");
    }
    std::fs::write(project.join("notes.txt"), "written over there\n").expect("notes");
    let ssh = root.join("bin/ssh");
    std::fs::write(&ssh, include_str!("../../../../tests/stand-in-ssh.sh")).expect("ssh");
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).expect("ssh");
    let program = super::monkey_executable().expect("the command line program");
    std::os::unix::fs::symlink(program, there.join("bin/monkey")).expect("monkey");
    // This process is the test's own; see `in_isolated_process`.
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{path}", root.join("bin").display()));
    std::env::set_var("LM_TEST_SSH_LOG", root.join("ssh.log"));
    std::env::set_var("LM_TEST_THERE", &there);
    monkey(&[
        "targets",
        "add",
        "ssh",
        "box",
        "box",
        "--known-hosts",
        "/dev/null",
    ]);

    let model = HttpFixture::spawn(|head, body, _| {
        if !head.contains("/chat/completions") {
            return json_response(r#"{"error":"unexpected"}"#);
        }
        match results(body) {
            0 => calls("read_file", json!({ "path": "notes.txt" })),
            1 => calls(
                "write_file",
                json!({ "path": "answer.txt", "content": "from the chat\n" }),
            ),
            2 => calls("run_program", json!({ "source": ADD_THE_NOTES })),
            _ => says("All is done."),
        }
    })
    .expect("the model");

    let mut runner = Runner::new();
    let remote = RemoteWorkspaceSnapshot {
        computer: "ssh:box".to_string(),
        label: "The box".to_string(),
        path: project.to_string_lossy().into_owned(),
    };
    runner.submit(&root, &recipe(&model.base, None, Some(remote)));
    runner
        .work("the turn", |runner| {
            matches!(
                runner.state(0),
                Some(JobState::Succeeded | JobState::Failed)
            )
        })
        .await;
    assert_eq!(
        runner.state(0),
        Some(JobState::Succeeded),
        "{}",
        runner.logs()
    );
    let answer = std::fs::read_to_string(project.join("answer.txt"));
    assert_eq!(
        answer.unwrap_or_default(),
        "from the chat\nwritten over there\n",
        "{}",
        runner.events(0)
    );

    let asked = questions(&model);
    assert!(
        asked[0].contains("[Working folder]") && asked[0].contains("The box"),
        "{}",
        asked[0]
    );
    assert!(asked[0].contains(r#""name":"run_shell""#), "{}", asked[0]);
    assert!(asked[1].contains("written over there"), "{}", asked[1]);
    // The program's calls are steps of the run, and only its answer is the model's.
    assert!(asked[3].contains(r#"{\"value\":2}"#), "{}", asked[3]);
    let events = runner.events(0);
    for step in ["tool-3-1.1", "tool-3-1.2", "tool-3-1.3"] {
        assert!(events.contains(step), "{step}: {events}");
    }
    // One connection for the whole turn.
    let connections = std::fs::read_to_string(root.join("ssh.log")).expect("ssh.log");
    assert_eq!(connections.lines().count(), 1, "{connections}");

    // The chat can take it back; the files as they were are over there.
    let kept = little_monkey_lib::app_paths::data_dir()
        .expect("the data folder")
        .join("checkpoints");
    let filed = checkpoints::list_impl(&kept, Some(SESSION)).expect("checkpoints");
    assert_eq!((filed.len(), filed[0].files), (1, 1), "{filed:?}");
    assert!(checkpoints::revert_impl(&kept, &filed[0].id).is_err());
    let elsewhere = checkpoints::elsewhere(&kept, &filed[0].id)
        .expect("the checkpoint")
        .expect("another computer");
    let answer = project.join("answer.txt");
    assert_eq!(elsewhere.files, [answer.to_string_lossy()]);
    assert_eq!(elsewhere.checkpoints.len(), 1);
    let folder = project.to_string_lossy();
    for (action, there) in [("revert", false), ("reapply", true)] {
        let done = monkey(&[
            "runner",
            "turn",
            action,
            "--",
            "ssh:box",
            &folder,
            &elsewhere.checkpoints[0],
        ]);
        assert_eq!(done.trim(), "1");
        assert_eq!(answer.exists(), there);
    }
}

/// The turn finds itself among the runs of its folder, and a run by its id.
#[test]
fn a_turn_can_ask_what_the_app_is_doing() {
    in_isolated_process(
        "desktop_turn_e2e",
        "a_turn_can_ask_what_the_app_is_doing",
        |root| Box::pin(asks_about_the_app(root)),
    );
}

async fn asks_about_the_app(root: PathBuf) {
    if skipped(&root) {
        return;
    }
    let root = root.canonicalize().expect("root");
    let project = root.join("project");
    std::fs::create_dir_all(&project).expect("project");
    let model = HttpFixture::spawn(|head, body, _| {
        if !head.contains("/chat/completions") {
            return json_response(r#"{"error":"unexpected"}"#);
        }
        let last = || -> Option<Value> {
            let request: Value = serde_json::from_str(body).ok()?;
            let text = request["messages"].as_array()?.last()?["content"]
                .as_str()?
                .to_string();
            let line = text.lines().find(|line| line.starts_with('{'))?;
            serde_json::from_str(line).ok()
        };
        match results(body) {
            0 => calls("list_runs", json!({ "state": "active" })),
            1 => match last() {
                Some(list) if list["runs"][0]["this_answer"] == true => {
                    calls("read_run", json!({ "run_id": list["runs"][0]["run_id"] }))
                }
                _ => says("The run is missing."),
            },
            2 => match last() {
                Some(run) if run["steps"][0]["outcome"] == "succeeded" => {
                    calls("list_mcp_servers", json!({}))
                }
                _ => says("The step is missing."),
            },
            _ => match last() {
                Some(list) if list["servers"] == json!([]) => says("All was found."),
                _ => says("The servers are missing."),
            },
        }
    })
    .expect("the model");

    let mut runner = Runner::new();
    runner.submit(&root, &recipe(&model.base, Some(&project), None));
    runner
        .work("the turn", |runner| {
            matches!(
                runner.state(0),
                Some(JobState::Succeeded | JobState::Failed)
            )
        })
        .await;
    let events = runner.events(0);
    assert!(
        events.contains("All was found."),
        "{events}\n{}\n{:?}",
        runner.logs(),
        questions(&model).last()
    );
}

/// The turn finds the run of another chat in the same folder, stops it after a yes,
/// and waits until it has ended. It can do neither to itself.
#[test]
fn a_turn_stops_another_run_and_waits_for_its_end() {
    in_isolated_process(
        "desktop_turn_e2e",
        "a_turn_stops_another_run_and_waits_for_its_end",
        |root| Box::pin(stops_another_run(root)),
    );
}

async fn stops_another_run(root: PathBuf) {
    if skipped(&root) {
        return;
    }
    let root = root.canonicalize().expect("root");
    let project = root.join("project");
    std::fs::create_dir_all(&project).expect("project");
    let busy = HttpFixture::spawn(|head, _, _| {
        if !head.contains("/chat/completions") {
            return json_response(r#"{"error":"unexpected"}"#);
        }
        std::thread::sleep(PATIENCE);
        says("Nobody waited for this.")
    })
    .expect("the busy model");
    let run_id = |body: &str, this_answer: bool| -> Option<Value> {
        let request: Value = serde_json::from_str(body).ok()?;
        let messages = request["messages"].as_array()?;
        let text = messages
            .iter()
            .filter_map(|message| message["content"].as_str())
            .find(|text| text.contains("\"runs\":["))?;
        let list: Value =
            serde_json::from_str(text.lines().find(|line| line.starts_with('{'))?).ok()?;
        let runs = list["runs"].as_array()?;
        let run = runs
            .iter()
            .find(|run| (run["this_answer"] == true) == this_answer)?;
        Some(run["run_id"].clone())
    };
    let model = HttpFixture::spawn(move |head, body, _| {
        if !head.contains("/chat/completions") {
            return json_response(r#"{"error":"unexpected"}"#);
        }
        let (Some(own), Some(other)) = (run_id(body, true), run_id(body, false)) else {
            return match results(body) {
                0 => calls("list_runs", json!({ "state": "active" })),
                _ => says("A run is missing."),
            };
        };
        match results(body) {
            1 => calls("cancel_run", json!({ "run_id": own })),
            2 => calls("wait_for_run", json!({ "run_id": own })),
            3 => calls("cancel_run", json!({ "run_id": other })),
            4 => calls("wait_for_run", json!({ "run_id": other, "seconds": 60 })),
            _ => says("It has ended."),
        }
    })
    .expect("the model");

    let mut runner = Runner::new();
    runner.submit_in(
        "chat-busy",
        &root,
        &recipe(&busy.base, Some(&project), None),
    );
    runner
        .work("the busy run", |runner| {
            runner.state(0) == Some(JobState::Running) && busy.count() > 0
        })
        .await;
    runner.submit(&root, &recipe(&model.base, Some(&project), None));
    runner
        .work("the turn", |runner| {
            matches!(
                runner.state(1),
                Some(JobState::Succeeded | JobState::Failed)
            )
        })
        .await;

    let asked = questions(&model);
    let last = asked.last().expect("a question");
    let seen = || format!("{}\n{}\n{last}", runner.events(1), runner.logs());
    assert!(last.contains("so it cannot stop it"), "{}", seen());
    assert!(last.contains("so it would wait for itself"), "{}", seen());
    assert!(last.contains(r#"\"stop_requested\":true"#), "{}", seen());
    assert!(last.contains(r#"\"ended\":true"#), "{}", seen());
    assert_eq!(runner.state(0), Some(JobState::Cancelled), "{}", seen());
    assert!(
        runner.events(1).contains("Stop this "),
        "the user was asked: {}",
        seen()
    );
}

/// The provider that the chat uses is down, and the one that the app named goes
/// on with the turn.
#[test]
fn a_turn_goes_on_with_another_provider() {
    in_isolated_process(
        "desktop_turn_e2e",
        "a_turn_goes_on_with_another_provider",
        |root| Box::pin(with_another_provider(root)),
    );
}

async fn with_another_provider(root: PathBuf) {
    if skipped(&root) {
        return;
    }
    let root = root.canonicalize().expect("root");
    let project = root.join("project");
    std::fs::create_dir_all(&project).expect("project");
    let down = HttpFixture::spawn(|_, _, _| {
        "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndown"
            .to_string()
    })
    .expect("the provider of the chat");
    let other = HttpFixture::spawn(|_, body, _| match results(body) {
        0 => calls("write_file", json!({ "path": "a.txt", "content": "one\n" })),
        _ => says("All is done."),
    })
    .expect("the other provider");

    let mut runner = Runner::new();
    let data = little_monkey_lib::app_paths::data_dir().expect("the data folder");
    let custom = [("down", &down), ("other", &other)]
        .map(|(id, server)| json!({ "id": id, "label": id, "base_url": server.base }));
    let providers = json!({ "custom": custom }).to_string();
    std::fs::write(data.join("providers.json"), providers).expect("the providers");
    std::env::set_var("LITTLE_MONKEY_API_KEY", "test-key");
    let provider = |id: &str, server: &HttpFixture| {
        crate::target_recovery::tests::target(json!({
            "kind": "provider",
            "label": format!("{id} · {MODEL}"),
            "provider_id": id,
            "endpoint": server.base,
            "model": MODEL,
            "credential_ref_id": format!("credential:{id}"),
        }))
    };
    let mut turn = recipe("", Some(&project), None);
    turn["target"] = json!({ "provider": "down", "model": MODEL });
    turn["desktop_turn"]["execution_base_url"] = Value::Null;
    turn["desktop_turn"]["target"] = json!(provider("down", &down));
    turn["desktop_turn"]["stand_ins"] = json!([{
        "target": provider("other", &other), "pictures": false, "effort": null, "limit_tokens": null,
    }]);
    runner.submit(&root, &turn);
    runner
        .work("the turn", |runner| {
            matches!(
                runner.state(0),
                Some(JobState::Succeeded | JobState::Failed)
            )
        })
        .await;
    let events = runner.events(0);
    assert_eq!(
        runner.state(0),
        Some(JobState::Succeeded),
        "{events}\n{}",
        runner.logs()
    );
    assert!(events.contains("All is done."), "{events}");
    let written = std::fs::read_to_string(project.join("a.txt"));
    assert_eq!(written.unwrap_or_default(), "one\n");
    assert_eq!((questions(&down).len(), questions(&other).len()), (1, 2));
    let events: Vec<Value> = serde_json::from_str(&events).expect("events");
    let recoveries: Vec<&Value> = events
        .iter()
        .map(|envelope| &envelope["event"])
        .filter(|event| event["type"] == "recovery_attempted")
        .map(|event| &event["payload"])
        .collect();
    let [recovery] = recoveries[..] else {
        panic!("one recovery: {recoveries:?}");
    };
    assert_eq!(recovery["kind"], "alternate_target");
    assert_eq!(recovery["from"], format!("down · {MODEL}"));
    assert_eq!(recovery["to"], format!("other · {MODEL}"));
}

/// The same recipe, once queued by a schedule and once by something else.
#[test]
fn a_schedule_can_ask_what_the_app_is_doing() {
    in_isolated_process(
        "desktop_turn_e2e",
        "a_schedule_can_ask_what_the_app_is_doing",
        |root| Box::pin(scheduled(root)),
    );
}

async fn scheduled(root: PathBuf) {
    if skipped(&root) {
        return;
    }
    let root = root.canonicalize().expect("root");
    let project = root.join("project");
    std::fs::create_dir_all(&project).expect("project");
    let model = HttpFixture::spawn(|head, body, _| {
        if !head.contains("/chat/completions") {
            return json_response(r#"{"error":"unexpected"}"#);
        }
        if body.contains(r#""name":"list_runs""#) && results(body) == 0 {
            return calls("list_runs", json!({}));
        }
        says("That is all.")
    })
    .expect("the model");

    let mut runner = Runner::new();
    let mut recipe = recipe(&model.base, Some(&project), None);
    recipe
        .as_object_mut()
        .expect("a recipe")
        .remove("desktop_turn");
    let file = root.join("report.json");
    std::fs::write(&file, recipe.to_string()).expect("write the recipe");
    let mut shared = SharedLedger::open(&runner.paths.ledger_db).expect("ledger");
    for (kind, runs) in [("cron", 2), ("signed_webhook", 1)] {
        let before = questions(&model).len();
        let queued = monkey(&["daemon", "run", &file.to_string_lossy(), "--json"]);
        let queued: Value = serde_json::from_str(&queued).expect("the queued job");
        let job = queued["job_id"].as_str().expect("a job");
        // What the service records when a trigger is due.
        shared
            .upsert_trigger(kind, kind, b"{}", 1, None)
            .expect("trigger");
        let mut store = runner.store();
        store
            .reserve_delivery_payload(kind, "1", None, "{}", 1)
            .expect("delivery");
        store
            .activate_delivery_payload(kind, "1")
            .expect("delivery");
        store
            .mark_delivery_submitted(kind, "1", job)
            .expect("delivery");
        runner
            .work("the job", |runner| runner.job(job).0 == JobState::Succeeded)
            .await;
        let asked = questions(&model).split_off(before);
        assert_eq!(asked.len(), runs, "{kind}: {asked:?}");
        let last = asked.last().expect("a question");
        assert_eq!(
            last.contains("runs in the folders open here"),
            runs == 2,
            "{last}"
        );
        // Stopping a run or changing a chat is for somebody who is there.
        for name in crate::app_work_tool::NAMES {
            assert!(!last.contains(&format!(r#""name":"{name}""#)), "{last}");
        }
    }
}
