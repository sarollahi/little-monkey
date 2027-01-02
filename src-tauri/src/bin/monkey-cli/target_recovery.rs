//! What a chat turn does when a model request fails before any of its answer
//! arrived.
//!
//! The run asks once more, and only once, whichever of its agents the failed
//! request came from: it goes to one other configured provider, or to the same
//! local model as soon as that is ready. A local model has no stand-in: what it
//! was given may be there because it must not leave this computer.
//!
//! The app decides who may stand in and freezes them into the turn
//! (`standInsForRunner` in `src/lib/targetRecovery.ts`, which also has these
//! rules for the agents that run in the window). The list is empty while
//! "Auto-failover between providers" is off.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use little_monkey_lib::egress;
use little_monkey_lib::recipes::DesktopStandInSnapshot;
use little_monkey_lib::run_protocol::{ModelTargetSnapshot, RecoveryKind, RunEvent};
use serde_json::Value;

use crate::chat::{ChatOptions, FailedAt, Target, TurnFailure};
use crate::durable_run::bounded_text;
use crate::{ollama_api, tool_pictures};

const MAX_REASON_BYTES: usize = 8 * 1024;
const LOOK_TIMEOUT: Duration = Duration::from_secs(2);

/// How long a local model is waited for.
#[derive(Debug, Clone)]
struct Patience {
    /// While nothing answers. It may never come back.
    silent: Duration,
    /// While the server says that it loads the model.
    loading: Duration,
    poll: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            silent: Duration::from_secs(15),
            loading: Duration::from_secs(5 * 60),
            poll: Duration::from_millis(500),
        }
    }
}

/// The provider that took over.
#[derive(Debug)]
pub struct StandIn {
    pub target: Target,
    pub pictures: bool,
    pub limit_tokens: Option<u64>,
    effort: Option<String>,
}

impl StandIn {
    /// Effort is chosen for each model, and some refuse a request that has one.
    pub fn options(&self, options: &ChatOptions) -> ChatOptions {
        ChatOptions {
            effort: self.effort.clone(),
            ..options.clone()
        }
    }
}

#[derive(Debug)]
enum State {
    Unused,
    Waited,
    Switched(Arc<StandIn>),
}

enum Local {
    Ready,
    Loading,
    Silent,
    Another,
}

/// The one recovery of a run. Every agent of the run shares it.
#[derive(Debug)]
pub struct TargetRecovery {
    target: ModelTargetSnapshot,
    /// Where the run's local model answers.
    local_url: Option<String>,
    stand_ins: Vec<DesktopStandInSnapshot>,
    state: Mutex<State>,
    patience: Patience,
}

impl TargetRecovery {
    pub fn new(
        target: ModelTargetSnapshot,
        local_url: Option<String>,
        stand_ins: Vec<DesktopStandInSnapshot>,
    ) -> Self {
        Self {
            target,
            local_url,
            stand_ins,
            state: Mutex::new(State::Unused),
            patience: Patience::default(),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Who answers instead of the run's own target by now.
    pub fn stand_in(&self) -> Option<Arc<StandIn>> {
        match &*self.state() {
            State::Switched(stand_in) => Some(stand_in.clone()),
            State::Unused | State::Waited => None,
        }
    }

    /// Whether the failed request may be sent once more. If so, the recovery is
    /// on record, and [`Self::stand_in`] says who is asked from now on.
    pub async fn recover(
        &self,
        client: &reqwest::Client,
        failure: &TurnFailure,
        history: &[Value],
        record: impl Fn(RunEvent) -> Result<(), String>,
    ) -> Result<bool, String> {
        // A refusal is this app's own decision. Another provider would be a way
        // around it.
        if matches!(failure.at, FailedAt::Refused | FailedAt::InAnswer) {
            return Ok(false);
        }
        let (kind, to) = {
            let mut state = self.state();
            if !matches!(*state, State::Unused) {
                return Ok(false);
            }
            if matches!(self.target, ModelTargetSnapshot::Provider { .. }) {
                let Some((label, stand_in)) = self.choose(history) else {
                    return Ok(false);
                };
                *state = State::Switched(Arc::new(stand_in));
                (RecoveryKind::AlternateTarget, label)
            } else if failure.at == FailedAt::NotUp {
                *state = State::Waited;
                (RecoveryKind::LocalReadiness, self.target.label())
            } else {
                return Ok(false);
            }
        };
        let waits = kind == RecoveryKind::LocalReadiness;
        let reason = bounded_text(failure.message.trim(), MAX_REASON_BYTES).replace('\0', " ");
        eprintln!(
            "[recovery] {} failed, going on with {to}",
            self.target.label()
        );
        record(RunEvent::RecoveryAttempted {
            kind,
            from: self.target.label().to_string(),
            to: to.to_string(),
            reason: if reason.is_empty() {
                "No reason given.".to_string()
            } else {
                reason
            },
        })?;
        if waits {
            self.wait_until_ready(client)
                .await
                .map_err(|not_ready| format!("{} {not_ready}", failure.message))?;
        }
        Ok(true)
    }

    /// The first one that can go on with this history and is still set up as it
    /// was when the turn was sent.
    fn choose(&self, history: &[Value]) -> Option<(&str, StandIn)> {
        let pictures = history.iter().any(tool_pictures::shows_any);
        let custom = crate::providers_cli::load_custom_providers();
        self.stand_ins.iter().find_map(|stand_in| {
            let ModelTargetSnapshot::Provider {
                label,
                provider_id,
                endpoint,
                model,
                ..
            } = &stand_in.target
            else {
                return None;
            };
            if pictures && !stand_in.pictures {
                return None;
            }
            let current =
                little_monkey_lib::providers::resolve_base_url(provider_id, &custom).ok()?;
            if current.trim_end_matches('/') != endpoint.trim_end_matches('/') {
                return None;
            }
            little_monkey_lib::providers::read_key_with_env(provider_id).ok()?;
            let taking_over = StandIn {
                target: Target::Provider {
                    provider_id: provider_id.clone(),
                    model: model.clone(),
                },
                pictures: stand_in.pictures,
                limit_tokens: stand_in.limit_tokens,
                effort: stand_in.effort.clone(),
            };
            Some((label.as_str(), taking_over))
        })
    }

    async fn wait_until_ready(&self, client: &reqwest::Client) -> Result<(), String> {
        let name = self.target.label();
        let started = tokio::time::Instant::now();
        let mut heard = started;
        loop {
            match self.look(client).await {
                Local::Ready => return Ok(()),
                Local::Another => {
                    return Err(format!("Another model was started instead of {name}."))
                }
                Local::Loading => heard = tokio::time::Instant::now(),
                Local::Silent => {}
            }
            if heard.elapsed() >= self.patience.silent || started.elapsed() >= self.patience.loading
            {
                return Err(format!("{name} did not become ready."));
            }
            tokio::time::sleep(self.patience.poll).await;
        }
    }

    /// Refuses a request that another model would answer. The app may have
    /// started one at this address since the turn was sent, and the answer
    /// would not say so. A server that does not tell what it serves is asked as
    /// before.
    pub async fn confirm_local(&self, client: &reqwest::Client) -> Result<(), String> {
        let (ModelTargetSnapshot::ManagedLlama { model_path, .. }, Some(url)) =
            (&self.target, &self.local_url)
        else {
            return Ok(());
        };
        if serves(client, url, model_path).await == Some(false) {
            return Err(format!(
                "Another model was started instead of {}.",
                self.target.label()
            ));
        }
        Ok(())
    }

    async fn look(&self, client: &reqwest::Client) -> Local {
        let (
            ModelTargetSnapshot::ManagedLlama {
                model_path,
                model_id,
                ..
            },
            Some(url),
        ) = (&self.target, &self.local_url)
        else {
            // Ollama loads a model when it is asked for it.
            return match ollama_api::version(client).await {
                Ok(_) => Local::Ready,
                Err(_) => Local::Silent,
            };
        };
        match ask(client, url, "/health").await {
            Ok(response) if response.status().is_success() => {}
            Ok(response) if response.status() == reqwest::StatusCode::SERVICE_UNAVAILABLE => {
                return Local::Loading
            }
            _ => return Local::Silent,
        }
        // The app may have put another model at this address. llama-server says
        // which file it serves. The MLX endpoint does not, but lists the model's id.
        match serves(client, url, model_path).await {
            Some(true) => return Local::Ready,
            Some(false) => return Local::Another,
            None => {}
        }
        let models = answer(client, url, "/v1/models").await.unwrap_or_default();
        let listed = models["data"]
            .as_array()
            .is_some_and(|models| models.iter().any(|model| model["id"] == model_id.as_str()));
        if listed {
            Local::Ready
        } else {
            Local::Silent
        }
    }
}

async fn ask(
    client: &reqwest::Client,
    url: &str,
    path: &str,
) -> Result<reqwest::Response, reqwest::Error> {
    let url = format!("{}{path}", url.trim_end_matches('/'));
    egress::send(client.get(url).timeout(LOOK_TIMEOUT)).await
}

async fn answer(client: &reqwest::Client, url: &str, path: &str) -> Option<Value> {
    ask(client, url, path).await.ok()?.json().await.ok()
}

/// Whether the llama-server at `url` serves this file, if it says so.
async fn serves(client: &reqwest::Client, url: &str, model_path: &str) -> Option<bool> {
    let props = answer(client, url, "/props").await?;
    let served = props["model_path"].as_str()?;
    let file = |path: &str| std::fs::canonicalize(path).ok();
    Some(
        served == model_path || file(served).is_some_and(|served| Some(served) == file(model_path)),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;
    use crate::daemon::channel_agent_e2e::{json_response, HttpFixture};

    /// A target as the app freezes it, without what its model can do.
    pub(crate) fn target(mut fields: Value) -> ModelTargetSnapshot {
        let unknown = json!({ "state": "unknown", "evidence": "stand-in" });
        let capabilities = [
            "tool_calling",
            "vision",
            "embeddings",
            "structured_output",
            "image_generation",
            "audio",
            "runtime_lifecycle",
            "fim",
            "code_completion",
            "inline_edit",
        ];
        fields["target_id"] = json!("target-1");
        for capability in capabilities {
            fields["capabilities"][capability] = unknown.clone();
        }
        serde_json::from_value(fields).expect("a target")
    }

    fn local(url: &str) -> TargetRecovery {
        let target = target(json!({
            "kind": "managed_llama",
            "label": "Local · Qwen",
            "model_id": "qwen",
            "model_path": "/models/qwen.gguf",
        }));
        TargetRecovery {
            patience: Patience {
                silent: Duration::from_millis(300),
                loading: Duration::from_secs(20),
                poll: Duration::from_millis(10),
            },
            ..TargetRecovery::new(target, Some(url.to_string()), Vec::new())
        }
    }

    /// What came of it, and the recoveries that were put on record.
    async fn recover(
        recovery: &TargetRecovery,
        at: FailedAt,
    ) -> (Result<bool, String>, Vec<RunEvent>) {
        let events = Mutex::new(Vec::new());
        let failure = TurnFailure {
            message: "Request failed (503): Loading model".to_string(),
            at,
        };
        let client = egress::hardened().build().expect("client");
        let result = recovery
            .recover(&client, &failure, &[], |event| {
                event.validate().map_err(|error| error.to_string())?;
                events.lock().unwrap().push(event);
                Ok(())
            })
            .await;
        (result, events.into_inner().unwrap())
    }

    fn status(line: &str) -> String {
        format!("HTTP/1.1 {line}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    }

    /// A server that loads for its first two answers and then says `props` and
    /// lists the model `listed`.
    fn server(props: Option<&'static str>, listed: &'static str) -> HttpFixture {
        HttpFixture::spawn(move |head, _, index| {
            if head.contains("/health") {
                return status(if index < 2 {
                    "503 Service Unavailable"
                } else {
                    "200 OK"
                });
            }
            match props {
                Some(path) if head.contains("/props") => {
                    json_response(&json!({ "model_path": path }).to_string())
                }
                None if head.contains("/v1/models") => {
                    json_response(&json!({ "data": [{ "id": listed }] }).to_string())
                }
                _ => status("404 Not Found"),
            }
        })
        .expect("the server")
    }

    #[tokio::test]
    async fn a_local_model_is_waited_for_once() {
        for server in [
            server(Some("/models/qwen.gguf"), ""),
            // The MLX endpoint has no `/props`.
            server(None, "qwen"),
        ] {
            let recovery = local(&server.base);
            let (result, events) = recover(&recovery, FailedAt::NotUp).await;
            assert_eq!(result, Ok(true));
            assert_eq!(
                events,
                [RunEvent::RecoveryAttempted {
                    kind: RecoveryKind::LocalReadiness,
                    from: "Local · Qwen".to_string(),
                    to: "Local · Qwen".to_string(),
                    reason: "Request failed (503): Loading model".to_string(),
                }]
            );
            assert!(recovery.stand_in().is_none());
            let (again, events) = recover(&recovery, FailedAt::NotUp).await;
            assert_eq!((again, events.len()), (Ok(false), 0));
        }
    }

    #[tokio::test]
    async fn a_local_model_that_does_not_come_back_fails_the_turn() {
        let other = server(Some("/models/other.gguf"), "");
        let (result, events) = recover(&local(&other.base), FailedAt::NotUp).await;
        let error = result.unwrap_err();
        assert!(error.starts_with("Request failed (503)"), "{error}");
        assert!(error.contains("Another model was started"), "{error}");
        assert_eq!(events.len(), 1);

        // Nothing listens there any more.
        let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let gone = format!("http://{}", port.local_addr().unwrap());
        drop(port);
        let (result, _) = recover(&local(&gone), FailedAt::NotUp).await;
        assert!(result.unwrap_err().contains("did not become ready"));
    }

    #[tokio::test]
    async fn no_other_model_answers_for_the_one_of_the_turn() {
        let client = egress::hardened().build().expect("client");
        for (served, refused) in [("/models/other.gguf", true), ("/models/qwen.gguf", false)] {
            let server = HttpFixture::spawn(move |head, _, _| {
                if head.contains("/props") {
                    return json_response(&json!({ "model_path": served }).to_string());
                }
                let event = json!({ "choices": [{ "delta": { "content": "Hello" } }] });
                let body = format!("data: {event}\n\ndata: [DONE]\n\n");
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
            })
            .expect("the server");
            let target = Target::Local {
                base_url: server.base.clone(),
                model: None,
                native_ollama: false,
            };
            let options = ChatOptions {
                quiet: true,
                recovery: Some(Arc::new(local(&server.base))),
                ..Default::default()
            };
            let result =
                crate::chat::stream_turn_observed(&client, &target, &[], &[], &options, None).await;
            match result {
                Ok(reply) => assert!(!refused && reply.content == "Hello"),
                Err(failure) => {
                    assert!(refused, "{}", failure.message);
                    assert_eq!(failure.at, FailedAt::Refused);
                    assert!(
                        failure.message.contains("Another model"),
                        "{}",
                        failure.message
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn a_local_model_that_answered_with_an_error_is_not_asked_again() {
        for at in [
            FailedAt::BeforeAnswer,
            FailedAt::InAnswer,
            FailedAt::Refused,
        ] {
            let (result, events) = recover(&local("http://127.0.0.1:1"), at).await;
            assert_eq!((result, events.len()), (Ok(false), 0), "{at:?}");
        }
    }
}
