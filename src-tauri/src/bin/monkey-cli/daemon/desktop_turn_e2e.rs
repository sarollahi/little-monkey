//! Whole chat turns of the desktop app, from the recipe the window hands over to
//! what the runner's own `task run` child did: one whose process dies half way,
//! and one that works in a folder on another computer.
//!
//! The harness is that of [`super::channel_agent_e2e`]: the real command line
//! program, the real engine and an isolated home. Only the model is a stand-in,
//! and `ssh`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use little_monkey_lib::recipes::{
    DesktopGenerationSettingsSnapshot, DesktopToolProfileSnapshot, DesktopTurnSnapshot,
    DesktopWorkspaceRootSnapshot, RemoteWorkspaceSnapshot, DESKTOP_TURN_SCHEMA_VERSION,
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
        },
        mcp_servers: Vec::new(),
        attached_stack_ids: Vec::new(),
        attached_stack_names: Vec::new(),
        attachments: Vec::new(),
        workspace_mutation_required: false,
        context_policy: None,
        remote_workspace: remote,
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
        let file = root.join("turn-e2e.json");
        std::fs::write(&file, recipe.to_string()).expect("write the turn");
        let session = format!("desktop:{SESSION}");
        monkey(&[
            "daemon",
            "run",
            &file.to_string_lossy(),
            "--ingress-source",
            "desktop",
            "--ingress-account",
            SESSION,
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
}

/// A chat reads and writes in the other computer's folder, and only there.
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
            _ => says("Both are done."),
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
        "from the chat\n",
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
    // One connection for the whole turn.
    let connections = std::fs::read_to_string(root.join("ssh.log")).expect("ssh.log");
    assert_eq!(connections.lines().count(), 1, "{connections}");
}
