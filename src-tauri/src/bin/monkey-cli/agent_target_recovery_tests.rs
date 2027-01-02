//! A provider that fails in the middle of a run, and who goes on with it: the
//! real loop and the real request code against providers that live in the test.
//!
//! Providers are looked up in the user's settings, so this runs in a process of
//! its own with a home of its own.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use little_monkey_lib::egress;
use little_monkey_lib::recipes::DesktopStandInSnapshot;
use little_monkey_lib::run_protocol::{EgressAllowlist, RecoveryKind};
use little_monkey_lib::run_scope::{scoped, RunScope};
use serde_json::{json, Value};

use super::long_turn_tests::{Recorded, Workspace};
use super::*;
use crate::daemon::channel_agent_e2e::{
    in_isolated_process, isolation_is_real, json_response, sse_response, HttpFixture, SKIPPED,
};
use crate::target_recovery::{tests::target, TargetRecovery};

const PROVIDERS: [&str; 3] = ["first", "second", "third"];

fn event(delta: Value) -> Value {
    json!({ "choices": [{ "index": 0, "delta": delta }] })
}

fn says(text: &str) -> String {
    sse_response(&[event(json!({ "content": text }))])
}

fn tool_call(name: &str, arguments: &str) -> Value {
    event(json!({ "tool_calls": [{
        "index": 0, "id": "call-1", "type": "function",
        "function": { "name": name, "arguments": arguments }
    }] }))
}

fn reads_a_file() -> String {
    sse_response(&[tool_call("read_file", r#"{"path":"0.txt"}"#)])
}

fn fails(status: &str, message: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{message}",
        message.len()
    )
}

fn down() -> String {
    fails("500 Internal Server Error", "out of order")
}

/// The connection ends after `sent`, in the middle of the answer.
fn breaks_off(sent: Value) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Length: 100000\r\nConnection: close\r\n\r\ndata: {sent}\n\n"
    )
}

/// Has an answer for each request it gets, in order.
fn answers(mut all: Vec<String>) -> HttpFixture {
    all.push(says("ASKED TOO OFTEN"));
    HttpFixture::spawn(move |_, _, index| all[index.min(all.len() - 1)].clone())
        .expect("a provider")
}

struct Scene {
    providers: [HttpFixture; 3],
    /// Who the app lets take over from the first provider.
    stand_ins: Vec<DesktopStandInSnapshot>,
    message: Value,
}

struct Outcome {
    result: Result<(), String>,
    history: Vec<Value>,
    asked: [usize; 3],
    events: Arc<Recorded>,
}

impl Scene {
    fn new(first: Vec<String>, second: Vec<String>, third: Vec<String>) -> Self {
        let providers = [answers(first), answers(second), answers(third)];
        let stand_ins = [1, 2].map(|index| DesktopStandInSnapshot {
            target: provider(PROVIDERS[index], &providers[index].base),
            pictures: index == 2,
            effort: Some("high".to_string()),
            limit_tokens: None,
        });
        Self {
            stand_ins: stand_ins.into(),
            providers,
            message: json!("THE TASK"),
        }
    }

    async fn play(&self) -> Outcome {
        let custom: Vec<Value> = PROVIDERS
            .iter()
            .zip(&self.providers)
            .map(|(id, server)| json!({ "id": id, "label": id, "base_url": server.base }))
            .collect();
        let settings = little_monkey_lib::app_paths::data_dir().expect("the data folder");
        std::fs::create_dir_all(&settings).expect("the data folder");
        std::fs::write(
            settings.join("providers.json"),
            json!({ "custom": custom }).to_string(),
        )
        .expect("the providers");

        let own = provider(PROVIDERS[0], &self.providers[0].base);
        let target = Target::Provider {
            provider_id: PROVIDERS[0].to_string(),
            model: "first-model".to_string(),
        };
        let recovery = TargetRecovery::new(own, None, self.stand_ins.clone());
        let (result, history, events) = run(target, recovery, self.message.clone()).await;
        Outcome {
            result,
            history,
            asked: [0, 1, 2].map(|index| self.providers[index].count()),
            events,
        }
    }

    /// What a provider was sent with each request.
    fn requests(&self, provider: usize) -> Vec<Value> {
        let sent = self.providers[provider].requests();
        sent.iter()
            .map(|request| {
                let (_, body) = request.split_once("\n{").expect("a body");
                serde_json::from_str(&format!("{{{body}")).expect("a request")
            })
            .collect()
    }
}

/// One run that is asked for `message`, in a folder with one file.
async fn run(
    target: Target,
    recovery: TargetRecovery,
    message: Value,
) -> (Result<(), String>, Vec<Value>, Arc<Recorded>) {
    let workspace = Workspace::with_files(1, 200);
    let events = Arc::new(Recorded::default());
    let mut perms =
        TerminalPermissions::with_event_sink(PermissionMode::Auto, events.clone(), 60_000, true);
    let options = chat::ChatOptions {
        quiet: true,
        pictures: true,
        subagents: true,
        effort: Some("low".to_string()),
        recovery: Some(Arc::new(recovery)),
        ..Default::default()
    };
    let mut history = vec![
        json!({ "role": "system", "content": "You are a test." }),
        json!({ "role": "user", "content": message }),
    ];
    let result = run_tool_loop(
        &egress::hardened().build().expect("client"),
        &target,
        &workspace.state,
        &mut perms,
        &mut history,
        &options,
        None,
        &[],
        &[],
        None,
        &[],
        &mut zero_usage(),
        &mut ObservedMutations::default(),
    )
    .await;
    (result, history, events)
}

impl Outcome {
    fn answer(&self) -> &str {
        self.result.as_ref().expect("the run ends well");
        self.history.last().unwrap()["content"].as_str().unwrap()
    }

    /// From whom to whom, and why.
    fn recoveries(&self) -> Vec<(String, String, String)> {
        let events = self.events.0.lock().unwrap();
        events
            .iter()
            .filter_map(|event| match event {
                RunEvent::RecoveryAttempted {
                    kind: RecoveryKind::AlternateTarget,
                    from,
                    to,
                    reason,
                } => Some((from.clone(), to.clone(), reason.clone())),
                RunEvent::RecoveryAttempted { .. } => panic!("there is no local model here"),
                _ => None,
            })
            .collect()
    }

    fn fails_with(&self, message: &str, asked: [usize; 3], recoveries: usize) {
        let error = self.result.as_ref().expect_err("the run fails");
        assert!(error.contains(message), "{error}");
        assert_eq!(self.asked, asked);
        assert_eq!(self.recoveries().len(), recoveries);
    }
}

fn provider(id: &str, endpoint: &str) -> little_monkey_lib::run_protocol::ModelTargetSnapshot {
    target(json!({
        "kind": "provider",
        "label": format!("{id} · {id}-model"),
        "provider_id": id,
        "endpoint": endpoint,
        "model": format!("{id}-model"),
        "credential_ref_id": format!("credential:{id}"),
    }))
}

/// Runs `body` with a home of its own, where every provider has a key.
fn alone(name: &'static str, body: impl FnOnce(PathBuf) -> Play) {
    in_isolated_process("crate::agent::target_recovery_tests", name, |root| {
        if !can_run(&root) {
            return Box::pin(async {});
        }
        std::env::set_var("LITTLE_MONKEY_API_KEY", "test-key");
        body(root)
    });
}
type Play = std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>;

fn can_run(root: &Path) -> bool {
    let isolated = isolation_is_real(root);
    if !isolated {
        println!("{SKIPPED}: the home folder cannot be moved here");
    }
    isolated
}

#[test]
fn another_provider_goes_on_when_nothing_of_an_answer_arrived() {
    alone(
        "another_provider_goes_on_when_nothing_of_an_answer_arrived",
        |_| Box::pin(goes_on()),
    );
}

async fn goes_on() {
    let scene = Scene::new(
        vec![down()],
        vec![reads_a_file(), says("Done.")],
        Vec::new(),
    );
    let played = scene.play().await;
    assert_eq!(played.answer(), "Done.");
    // It stays there for the rest of the run.
    assert_eq!(played.asked, [1, 2, 0]);
    let [(from, to, reason)] = &played.recoveries()[..] else {
        panic!("one recovery");
    };
    assert_eq!(from, "first · first-model");
    assert_eq!(to, "second · second-model");
    assert!(reason.contains("500") && reason.contains("out of order"));
    let requests = scene.requests(1);
    for request in &requests {
        assert_eq!(request["model"], "second-model");
    }
    // The recovery was on record before the tool that the second one asked for.
    let events = played.events.0.lock().unwrap();
    let at = |wanted: fn(&RunEvent) -> bool| events.iter().position(wanted);
    assert!(
        at(|event| matches!(event, RunEvent::RecoveryAttempted { .. }))
            < at(|event| matches!(event, RunEvent::ToolProposed { .. }))
    );
    drop(events);

    // A tool that had run by then is not run again, and its result is passed on.
    let scene = Scene::new(
        vec![reads_a_file(), down()],
        vec![says("Done.")],
        Vec::new(),
    );
    let played = scene.play().await;
    assert_eq!(played.answer(), "Done.");
    assert_eq!(played.asked, [2, 1, 0]);
    assert_eq!(
        played.events.calls().len(),
        2,
        "{:?}",
        played.events.calls()
    );
    let request = scene.requests(1)[0]["messages"].to_string();
    assert!(request.contains("file 0 says something"), "{request}");

    // Nobody listens where the first one should be.
    let mut scene = Scene::new(Vec::new(), vec![says("Done.")], Vec::new());
    let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    scene.providers[0].base = format!("http://{}", port.local_addr().unwrap());
    drop(port);
    let played = scene.play().await;
    assert_eq!((played.answer(), played.asked), ("Done.", [0, 1, 0]));

    // A request that is too long for the first one, with nothing to shorten.
    let refusal = r#"{"error":{"code":"context_length_exceeded","message":"too long"}}"#;
    let scene = Scene::new(
        vec![fails("400 Bad Request", refusal)],
        vec![says("Done.")],
        Vec::new(),
    );
    let played = scene.play().await;
    assert_eq!((played.answer(), played.asked), ("Done.", [1, 1, 0]));
}

#[test]
fn the_first_provider_that_can_go_on_is_asked() {
    alone("the_first_provider_that_can_go_on_is_asked", |_| {
        Box::pin(picks())
    });
}

async fn picks() {
    // Only the third one sees pictures.
    let mut scene = Scene::new(vec![down()], Vec::new(), vec![says("A cat.")]);
    scene.message = json!([
        { "type": "text", "text": "What is this?" },
        { "type": "image_url", "image_url": { "url": "data:image/png;base64,AA==" } },
    ]);
    let played = scene.play().await;
    assert_eq!((played.answer(), played.asked), ("A cat.", [1, 0, 1]));
    assert_eq!(played.recoveries()[0].1, "third · third-model");

    // The second one is no longer where it was when the turn was sent.
    let mut scene = Scene::new(vec![down()], Vec::new(), vec![says("Done.")]);
    scene.stand_ins[0].target = provider("second", "https://elsewhere.example/v1");
    let played = scene.play().await;
    assert_eq!((played.answer(), played.asked), ("Done.", [1, 0, 1]));
}

#[test]
fn a_failure_is_final_where_asking_again_would_be_wrong() {
    alone(
        "a_failure_is_final_where_asking_again_would_be_wrong",
        |_| Box::pin(is_final()),
    );
}

async fn is_final() {
    let second = || vec![says("Done.")];
    // Some text had arrived, and a part of a tool call.
    for sent in [
        event(json!({ "content": "The answer is" })),
        tool_call("read_file", r#"{"pa"#),
    ] {
        let scene = Scene::new(vec![breaks_off(sent)], second(), Vec::new());
        scene.play().await.fails_with("Stream error", [1, 0, 0], 0);
    }

    // The setting is off, so the app lists nobody.
    let mut scene = Scene::new(vec![down()], second(), Vec::new());
    scene.stand_ins.clear();
    scene.play().await.fails_with("out of order", [1, 0, 0], 0);

    // A run has one recovery. It ends with what the last one said.
    let broken = fails("502 Bad Gateway", "broken as well");
    let scene = Scene::new(vec![down()], vec![broken], second());
    scene
        .play()
        .await
        .fails_with("broken as well", [1, 1, 0], 1);

    // The run may not reach the first one. That is a rule and not a failure, and
    // it is checked before anything is sent.
    egress::install_run_policy_source(|_| {
        egress::RunEgressPolicy::Declared(Arc::new(EgressAllowlist {
            hosts: vec!["elsewhere.example".to_string()],
            ports: vec![443],
            protocols: vec!["https".to_string()],
        }))
    });
    let mut scene = Scene::new(second(), second(), Vec::new());
    scene.providers[0].base = "https://first.example/v1".to_string();
    let played = scoped(RunScope::Run("run-1".to_string()), scene.play()).await;
    played.fails_with("Request failed", [0, 0, 0], 0);
}

/// The agents that a run starts share its recovery.
#[test]
fn a_subagent_uses_the_recovery_of_its_run() {
    alone("a_subagent_uses_the_recovery_of_its_run", |_| {
        Box::pin(with_a_subagent())
    });
}

async fn with_a_subagent() {
    let delegates = json!({
        "description": "look", "prompt": "Look around", "subagent_type": "explore",
    });
    let scene = Scene::new(
        vec![
            sse_response(&[tool_call("task", &delegates.to_string())]),
            down(),
        ],
        vec![says("It looks fine."), says("Done.")],
        Vec::new(),
    );
    let played = scene.play().await;
    assert_eq!(played.answer(), "Done.");
    assert_eq!(played.asked, [2, 2, 0]);
    assert_eq!(played.recoveries().len(), 1);
}

/// Ollama has its own protocol and is asked for the same model again.
#[test]
fn ollama_is_asked_again_once_it_answers() {
    alone("ollama_is_asked_again_once_it_answers", |_| {
        Box::pin(with_ollama())
    });
}

async fn with_ollama() {
    let line = |done: bool| {
        json!({ "message": { "role": "assistant", "content": "Done." }, "done": done }).to_string()
    };
    let busy = || fails("503 Service Unavailable", "server busy");
    let half = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: 100000\r\nConnection: close\r\n\r\n{}\n",
        line(false)
    );
    for (replies, asked, recoveries, answered) in [
        (vec![busy(), json_response(&line(true))], 2, 1, true),
        (vec![busy(), busy()], 2, 1, false),
        (vec![half], 1, 0, false),
        (vec![down()], 1, 0, false),
    ] {
        let chats = Arc::new(AtomicUsize::new(0));
        let counted = chats.clone();
        let server = HttpFixture::spawn(move |head, _, _| {
            if head.contains("/api/chat") {
                let index = counted.fetch_add(1, Ordering::SeqCst);
                return replies.get(index).cloned().unwrap_or_else(down);
            }
            json_response(r#"{ "version": "1", "models": [] }"#)
        })
        .expect("Ollama");
        // This process is the test's own.
        std::env::set_var("OLLAMA_HOST", &server.base);
        let own = target(json!({
            "kind": "ollama",
            "label": "Ollama · qwen",
            "base_url": server.base,
            "model": "qwen",
            "is_cloud": false,
        }));
        let ollama = Target::Local {
            base_url: server.base.clone(),
            model: Some("qwen".to_string()),
            native_ollama: true,
        };
        let recovery = TargetRecovery::new(own, None, Vec::new());
        let (result, _, events) = run(ollama, recovery, json!("THE TASK")).await;
        assert_eq!(result.is_ok(), answered, "{result:?}");
        assert_eq!(chats.load(Ordering::SeqCst), asked, "{result:?}");
        let events = events.0.lock().unwrap();
        let waits = events.iter().filter(|event| {
            matches!(
                event,
                RunEvent::RecoveryAttempted {
                    kind: RecoveryKind::LocalReadiness,
                    ..
                }
            )
        });
        assert_eq!(waits.count(), recoveries, "{result:?}");
    }
}
