use little_monkey_lib::run_protocol::{
    ClientIdentity, ClientKind, RedactedPayload, RedactionState, RootAccess, RootGrant,
    ToolOutcome, UsageSnapshot, WorkspaceContext, RUN_PROTOCOL_SCHEMA_VERSION,
};

use super::*;
use crate::daemon::ledger::SharedLedger;
use crate::durable_run::tests::spec;
use crate::turn_limits;

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("lm-app-status-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn runs(&self, folders: &[&str]) -> Runs {
        Runs {
            paths: DaemonPaths::under(&self.0),
            folders: folders.iter().map(PathBuf::from).collect(),
            this_run: Some("run-now".to_string()),
            look_at: RUNS_LOOKED_AT,
        }
    }

    /// Files a run that could use `folders`, with `events`.
    fn file(&self, id: &str, folders: &[&str], events: Vec<RunEvent>) {
        let mut ledger = RunLedger::open(self.runs(&[]).paths.ledger_db).unwrap();
        let mut spec = spec(id, id);
        spec.task = "SECRET PROMPT".to_string();
        spec.workspace = (!folders.is_empty()).then(|| WorkspaceContext {
            workspace_id: "workspace".to_string(),
            primary_root_id: "root-0".to_string(),
            roots: folders
                .iter()
                .enumerate()
                .map(|(index, folder)| RootGrant {
                    root_id: format!("root-{index}"),
                    canonical_path: folder.to_string(),
                    access: RootAccess::ReadWrite,
                    allow_symlinks_within_root: false,
                })
                .collect(),
            repository_policy: None,
        });
        ledger.submit_run(&spec).unwrap();
        for (index, event) in events.into_iter().enumerate() {
            let sequence = index as u64 + 1;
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

/// A run that called a tool, with something private at every place that has text.
fn failed() -> Vec<RunEvent> {
    let mut events = begun();
    events.extend([
        RunEvent::ToolProposed {
            tool_call_id: "call-1".to_string(),
            tool_name: "run_shell".to_string(),
            arguments: RedactedPayload {
                value: json!({ "command": "SECRET ARGUMENT" }),
                redaction: RedactionState::NotNeeded,
            },
            arguments_sha256: "a".repeat(64),
            mutation: true,
        },
        RunEvent::ToolStarted {
            tool_call_id: "call-1".to_string(),
        },
        RunEvent::ToolFinished {
            tool_call_id: "call-1".to_string(),
            outcome: ToolOutcome::Failed,
            output_excerpt: Some("SECRET OUTPUT".to_string()),
            output_sha256: None,
            duration_ms: 12,
        },
        RunEvent::Failed {
            code: "model_error".to_string(),
            message: "the model\nwent away".to_string(),
            retryable: false,
        },
    ]);
    events
}

fn ids(list: &Value) -> Vec<&str> {
    list["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|run| run["run_id"].as_str().unwrap())
        .collect()
}

#[test]
fn a_turn_learns_how_a_run_went_but_not_what_it_was_about() {
    let home = Home::new();
    home.file("run-bad", &["/work/shop"], failed());
    let runs = home.runs(&["/work/shop"]);

    let list = runs.list("failed", None).unwrap();
    assert_eq!(ids(&list), ["run-bad"]);
    assert_eq!(list["runs"][0]["state"], "failed");
    assert_eq!(
        list["runs"][0]["reason"],
        "model_error: the model went away"
    );
    let read = runs.read("run-bad").unwrap();
    assert_eq!(
        read["steps"],
        json!([{ "tool": "run_shell", "outcome": "failed", "duration_ms": 12 }])
    );
    for text in [list.to_string(), read.to_string()] {
        assert!(!text.contains("SECRET"), "{text}");
    }
}

/// Such a run keeps the model's progress report, or what it wrote again and again,
/// behind the notice.
#[test]
fn a_recovery_is_told_with_both_models_and_the_reason() {
    let home = Home::new();
    let recovery = |kind, to: &str| RunEvent::RecoveryAttempted {
        kind,
        from: "OpenAI · gpt".to_string(),
        to: to.to_string(),
        reason: "503\nService Unavailable".to_string(),
    };
    let mut switched = begun();
    switched.push(recovery(RecoveryKind::AlternateTarget, "OpenRouter · free"));
    home.file("run-switched", &["/work/shop"], switched);
    let mut waited = begun();
    waited.push(recovery(RecoveryKind::LocalReadiness, "OpenAI · gpt"));
    home.file("run-waited", &["/work/shop"], waited);
    home.file("run-plain", &["/work/shop"], begun());
    let runs = home.runs(&["/work/shop"]);

    let list = runs.list("active", None).unwrap();
    assert_eq!(list["runs"].as_array().unwrap().len(), 3);

    let run = runs.read("run-switched").unwrap();
    assert_eq!(run["state"], "running");
    assert_eq!(
        run["recoveries"],
        json!([{
            "how": "switched to another model",
            "from": "OpenAI · gpt",
            "to": "OpenRouter · free",
            "reason": "503 Service Unavailable",
            "at": "1970-01-01T00:00:02Z",
        }])
    );
    assert_eq!(run["last_model"], "OpenRouter · free");

    let run = runs.read("run-waited").unwrap();
    assert_eq!(run["recoveries"][0]["how"], "waited for the local model");

    let run = runs.read("run-plain").unwrap();
    assert!(run.get("recoveries").is_none());
    assert!(run.get("last_model").is_none());
}

#[test]
fn a_stopped_run_gives_the_notice_and_not_what_the_model_wrote() {
    let home = Home::new();
    let runs = home.runs(&["/w"]);
    for (index, notice) in [
        turn_limits::round_limit_message(25),
        turn_limits::repeat_message(Some("no such file")),
        turn_limits::repeated_text_message(),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("run-{index}");
        let mut events = begun();
        events.push(RunEvent::Failed {
            code: "stopped".to_string(),
            message: format!("{notice}\n\nSECRET REPORT\n\nSECRET REST"),
            retryable: false,
        });
        home.file(&id, &["/w"], events);
        let read = runs.read(&id).unwrap();
        assert_eq!(read["reason"], format!("stopped: {notice}"));
    }
    let list = runs.list("failed", None).unwrap();
    assert_eq!(ids(&list).len(), 3);
    assert!(!list.to_string().contains("SECRET"), "{list}");
}

#[test]
fn a_run_in_its_own_worktree_belongs_to_the_project() {
    let home = Home::new();
    let worktree = "/runner/worktrees/job-1";
    home.file("run-trigger", &[worktree], failed());
    home.file("run-both", &[worktree, "/work/bank"], begun());
    home.file("run-unknown", &["/runner/worktrees/job-2"], begun());
    let mut ledger = SharedLedger::open(&home.runs(&[]).paths.ledger_db).unwrap();
    let mut lease = |id: &str, run: &str, path: &str| {
        let git_dir = "/work/shop/.git";
        ledger
            .record_worktree_lease(
                id, run, "repo", git_dir, path, "branch", "oid", None, "active", 1,
            )
            .unwrap();
    };
    lease("lease-1", "run-trigger", worktree);
    lease("lease-2", "run-both", "/runner/worktrees/job-1b");

    let shop = home.runs(&["/work/shop"]);
    assert_eq!(ids(&shop.list("all", None).unwrap()), ["run-trigger"]);
    assert_eq!(shop.read("run-trigger").unwrap()["state"], "failed");
    for folders in [&["/work/bank"][..], &["/work"], &["/work/shop/web"], &[]] {
        let runs = home.runs(folders);
        assert!(ids(&runs.list("all", None).unwrap()).is_empty());
        assert!(runs.read("run-trigger").is_err());
    }
}

#[test]
fn a_run_that_waits_is_found_however_many_came_after_it() {
    let home = Home::new();
    // The same time for all, so the later name is the newer run.
    home.file("run-a-waits", &["/w"], begun());
    home.file("run-b-bad", &["/w"], failed());
    home.file("run-c-elsewhere", &["/other"], failed());
    let mut runs = home.runs(&["/w"]);
    let all = runs.list("all", None).unwrap();
    assert_eq!(ids(&all), ["run-b-bad", "run-a-waits"]);
    assert_eq!(all["not_looked_at"], Value::Null);

    runs.look_at = 1;
    assert_eq!(ids(&runs.list("active", None).unwrap()), ["run-a-waits"]);
    let all = runs.list("all", None).unwrap();
    assert!(ids(&all).is_empty());
    assert_eq!(
        all["not_looked_at"],
        "runs created before 1970-01-01T00:00:01Z"
    );

    runs.look_at = 2;
    assert_eq!(ids(&runs.list("failed", None).unwrap()), ["run-b-bad"]);
    let mut ledger = runs.ledger().unwrap();
    ledger.archive_run("run-b-bad", 5_000).unwrap();
    assert!(ids(&runs.list("failed", None).unwrap()).is_empty());
}

#[test]
fn runs_of_folders_that_are_not_open_do_not_exist() {
    let home = Home::new();
    home.file("run-here", &["/work/shop"], begun());
    home.file("run-elsewhere", &["/work/bank"], begun());
    home.file("run-both", &["/work/shop", "/work/bank"], begun());
    home.file("run-nowhere", &[], begun());

    let here = home.runs(&["/work/shop"]);
    assert_eq!(ids(&here.list("all", None).unwrap()), ["run-here"]);
    for id in ["run-elsewhere", "run-both", "run-nowhere", "run-unknown"] {
        assert_eq!(
            here.read(id).unwrap_err(),
            format!("There is no run \"{id}\" here.")
        );
    }
    let both = home.runs(&["/work/shop", "/work/bank"]);
    assert_eq!(ids(&both.list("all", None).unwrap()).len(), 3);
    let none = home.runs(&[]);
    assert_eq!(ids(&none.list("all", None).unwrap()), ["run-nowhere"]);
}

#[test]
fn the_list_can_be_narrowed_and_marks_this_answer() {
    let home = Home::new();
    home.file("run-bad", &["/w"], failed());
    home.file("run-now", &["/w"], begun());
    let mut done = begun();
    done.push(RunEvent::Completed {
        summary: Some("SECRET ANSWER".to_string()),
        result_artifact_ids: Vec::new(),
        usage: UsageSnapshot {
            input_tokens: 7,
            output_tokens: 1,
            cached_input_tokens: 0,
            model_calls: 1,
            tool_calls: 0,
            cost_micros: None,
        },
    });
    home.file("run-good", &["/w"], done);
    let runs = home.runs(&["/w"]);

    let active = runs.list("active", None).unwrap();
    assert_eq!(ids(&active), ["run-now"]);
    assert_eq!(active["runs"][0]["this_answer"], true);
    assert_eq!(ids(&runs.list("failed", None).unwrap()), ["run-bad"]);
    let first = runs.list("all", Some(1)).unwrap();
    assert_eq!((ids(&first).len(), &first["more"]), (1, &json!(2)));
    let good = runs.read("run-good").unwrap();
    assert_eq!(good["usage"]["input_tokens"], 7);
    assert!(!good.to_string().contains("SECRET"), "{good}");
}

#[test]
fn a_question_that_waits_is_named_without_its_details() {
    let home = Home::new();
    let mut events = begun();
    events.push(RunEvent::PermissionRequested {
        request_id: "ask-1".to_string(),
        tool_call_id: "call-1".to_string(),
        tool_name: "write_file".to_string(),
        operation_sha256: "a".repeat(64),
        expires_at_ms: 9_000_000,
        detail: "SECRET DETAIL".to_string(),
        risk_level: None,
        risk_reason: None,
    });
    let mut course = Course::default();
    for (index, event) in events.into_iter().enumerate() {
        course.add(&RunEventEnvelope {
            schema_version: RUN_PROTOCOL_SCHEMA_VERSION,
            event_id: format!("e-{index}"),
            run_id: "run".to_string(),
            sequence: index as u64 + 1,
            occurred_at_ms: 1,
            actor_id: None,
            emitter: ClientIdentity {
                client_id: "test".to_string(),
                instance_id: "test".to_string(),
                kind: ClientKind::Test,
                version: "1".to_string(),
            },
            event,
        });
    }
    let mut described = json!({});
    course.describe(&mut described);
    assert_eq!(
        described["waits_for_permission_to_use"],
        json!(["write_file"])
    );
    assert!(!described.to_string().contains("SECRET"));
    drop(home);
}

#[test]
fn asking_does_not_create_the_runners_store() {
    let home = Home::new();
    home.file("run-one", &["/w"], begun());
    let runs = home.runs(&["/w"]);
    runs.list("all", None).unwrap();
    assert!(!runs.paths.state_db.exists());
}

#[test]
fn servers_are_described_without_how_they_are_reached() {
    let server = |id: &str, enabled: bool, transport: Value| -> McpServerEntry {
        serde_json::from_value(json!({
            "id": id, "label": format!("The {id}"), "enabled": enabled,
            "transport": transport, "tool_allowlist": ["read"],
        }))
        .unwrap()
    };
    let program = serde_json::to_value(McpTransport::Stdio {
        command: "SECRET".to_string(),
        args: vec!["SECRET".to_string()],
        env: [("TOKEN".to_string(), "SECRET".to_string())].into(),
    })
    .unwrap();
    let address = serde_json::to_value(McpTransport::Http {
        url: "https://example.test/?key=SECRET".to_string(),
    })
    .unwrap();
    let connected = [(
        "files".to_string(),
        vec!["read".to_string(), "write".to_string()],
    )]
    .into();
    let described = describe_servers(
        &[
            server("files", true, program.clone()),
            server("web", true, address),
            server("old", false, program),
        ],
        &connected,
    );
    let servers = described["servers"].as_array().unwrap();
    assert_eq!(servers[0]["state"], "connected in this answer");
    assert_eq!(servers[0]["tools"], json!(["read"]));
    assert_eq!(servers[0]["tools_turned_off"], json!(["write"]));
    assert_eq!(servers[1]["state"], "turned on, not used in this answer");
    assert_eq!(servers[2]["state"], "turned off");
    assert!(!described.to_string().contains("SECRET"), "{described}");
}

#[test]
fn only_a_schedule_is_told_what_the_app_does() {
    use crate::daemon::store::NewDaemonJob;

    let home = Home::new();
    let paths = home.runs(&[]).paths;
    paths.ensure().unwrap();
    let mut store = DaemonStore::open(&paths).unwrap();
    let mut shared = SharedLedger::open(&paths.ledger_db).unwrap();
    for job in ["cron", "signed_webhook", "message"] {
        store
            .insert_preparing(
                &NewDaemonJob {
                    job_id: job.to_string(),
                    recipe_snapshot: paths.root.join("recipe.json"),
                    priority: 0,
                    max_attempts: 1,
                    created_at_ms: 1,
                    max_runtime_ms: 1_000,
                    max_memory_bytes: None,
                    max_log_bytes: 1_024,
                    repository_policy_json: None,
                    worktree_json: None,
                    parent_run_id: None,
                },
                10,
            )
            .unwrap();
        if job != "message" {
            let trigger = format!("of-{job}");
            shared
                .upsert_trigger(&trigger, job, b"{}", 1, None)
                .unwrap();
            store
                .reserve_delivery_payload(&trigger, "1", None, "{}", 1)
                .unwrap();
            store.activate_delivery_payload(&trigger, "1").unwrap();
            store.mark_delivery_submitted(&trigger, "1", job).unwrap();
        }
    }
    assert_eq!(was_scheduled(&paths, "cron"), Ok(true));
    for other in ["signed_webhook", "message", "unknown"] {
        assert_eq!(was_scheduled(&paths, other), Ok(false), "{other}");
    }
}
