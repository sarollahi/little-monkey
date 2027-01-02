//! Streams one chat turn against a model target. Ollama targets (`--ollama`,
//! `run`) speak the daemon's native `/api/chat` NDJSON protocol — which
//! carries options, thinking, format constraints, and keep_alive — while
//! `--local-url` servers and cloud providers use OpenAI-compatible
//! chat-completions SSE (reusing `little_monkey_lib::providers`' keychain-backed
//! key storage, the same as the GUI's Rust-side proxy).

use std::io::Write;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use futures_util::StreamExt;
use little_monkey_lib::egress;
use little_monkey_lib::providers::Utf8ChunkAccumulator;

use crate::ollama_api::{self, ChatEvent, ChatMetrics, NativeChatReq};
use crate::sse::{CallFilter, SseParser, StreamEvent, ToolCallEvent};
use crate::turn_limits;

#[derive(Debug)]
pub enum Target {
    Local {
        base_url: String,
        model: Option<String>,
        native_ollama: bool,
    },
    Provider {
        provider_id: String,
        model: String,
    },
}

impl Target {
    /// True when this target speaks the native Ollama `/api/chat` protocol
    /// (`--ollama` and `run`) rather than OpenAI chat-completions.
    pub fn is_native(&self) -> bool {
        matches!(
            self,
            Target::Local {
                native_ollama: true,
                ..
            }
        )
    }
}

/// Per-session generation options collected from the chat flags. `None` /
/// empty fields are omitted from requests entirely.
#[derive(Debug, Clone, Default)]
pub struct ChatOptions {
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub seed: Option<i64>,
    pub stop: Vec<String>,
    pub num_ctx: Option<i64>,
    pub num_predict: Option<i64>,
    pub system: Option<String>,
    /// `Value::String("json")` or an inline JSON schema object.
    pub format: Option<serde_json::Value>,
    /// `Value::Bool` or a `"low"/"medium"/"high"` string.
    pub think: Option<serde_json::Value>,
    pub hide_thinking: bool,
    pub keep_alive: Option<String>,
    /// Reasoning-effort level, shaped per provider on the wire (see
    /// `apply_provider_options`); desktop snapshots preserve the currently
    /// selected UI effort without consulting mutable state later.
    pub effort: Option<String>,
    pub verbose: bool,
    /// Opt-in for attaching prompt-referenced image files on OpenAI-compat
    /// targets (native Ollama targets auto-detect the model's vision
    /// capability instead; without this, non-native prompts pass through
    /// verbatim).
    pub attach_images: bool,
    /// `--verify`/`--no-verify` — see `agent::run_verification_phase`. Not a
    /// wire-protocol option (nothing here is sent to the model directly);
    /// carried on `ChatOptions` purely so it travels the same
    /// flag-parsing-to-`run_turn` path as everything else `ChatFlags`
    /// collects, rather than threading a separate parameter through
    /// `chat_setup`/`chat_loop`/`repl::run`.
    pub verify: bool,
    /// `None` keeps the CLI's historical one-round default. Desktop daemon
    /// snapshots always set the exact 0..=3 UI value.
    pub verify_max_rounds: Option<u32>,
    /// `--subagents` — offers the `task` tool this turn (explore-profile
    /// only; see `tools_def::task_tool_def`/`agent.rs`'s `"task"` arm).
    /// Mirrors the desktop app's `subagentsEnabled` setting: off by default,
    /// same "a weak local model should never even see the schema unless
    /// asked for" posture (docs/roadmap/p3-subagents.md).
    pub subagents: bool,
    /// `None` keeps ordinary CLI behavior (remember offered). Desktop daemon
    /// snapshots set the exact memoryEnabled toggle.
    pub memory_enabled: Option<bool>,
    /// The older chats this turn may look into; `None` offers no such tool.
    pub chat_search: Option<little_monkey_lib::chat_search::ChatSearchScope>,
    /// Whether this is a chat of the desktop app on this computer. Only there can
    /// a shell command go on after the turn, because somebody sees it and can stop
    /// it, and only there is a browser panel to use.
    pub beside_the_app: bool,
    /// Whether this turn may ask what the app is doing and has done: see
    /// [`crate::app_status_tool`]. A chat of the app may, and so may a schedule.
    pub app_status: bool,
    /// The hosts that a recipe may use in the user's own browser. A chat beside
    /// the app is not limited to any, because its user is there.
    pub browser_sites: Vec<String>,
    /// The desktop's id of that chat; empty for every other run.
    pub chat_id: String,
    /// Where this turn stands in that chat, so that it can be reverted there.
    pub checkpoint: Option<little_monkey_lib::recipes::DesktopCheckpointSnapshot>,
    /// Whether the model can see pictures, as far as the app knows.
    pub pictures: bool,
    /// Whether the project's page is loaded again after files were changed.
    pub page_check: bool,
    /// The folder on another computer that the file tools and the shell work in.
    pub remote_workspace: Option<std::sync::Arc<crate::remote_tools::RemoteWorkspace>>,
    /// What happens when a request fails before any of its answer arrived. Only
    /// a chat turn of the desktop app has one.
    pub recovery: Option<std::sync::Arc<crate::target_recovery::TargetRecovery>>,
    /// `--max-rounds`; `None` means `turn_limits::DEFAULT_MAX_ROUNDS`.
    pub max_rounds: Option<usize>,
    /// How this turn keeps its history inside the model's context window.
    pub context: crate::compaction::CompactionSettings,
    /// Ask for text and nothing else. The tools stay declared where they can —
    /// some endpoints insist on that once a history contains tool calls — but
    /// may not be used.
    pub answer_only: bool,
    /// Suppress assistant text on stdout. `task run --json` uses this so its
    /// stdout is exactly one JSON document; agent status still goes to stderr.
    pub quiet: bool,
}

impl ChatOptions {
    /// Whether the model that answers by now can see pictures.
    pub fn sees_pictures(&self) -> bool {
        let stand_in = self.recovery.as_ref().and_then(|one| one.stand_in());
        self.pictures && stand_in.is_none_or(|one| one.pictures)
    }
}

/// Parses a `--format` value: `json`, an inline JSON schema, or `@path` to a
/// schema file.
pub fn parse_format_flag(raw: &str) -> Result<serde_json::Value, String> {
    if raw == "json" {
        return Ok(serde_json::Value::String("json".to_string()));
    }
    let text = if let Some(path) = raw.strip_prefix('@') {
        std::fs::read_to_string(path)
            .map_err(|e| format!("Failed to read --format schema file '{path}': {e}"))?
    } else {
        raw.to_string()
    };
    serde_json::from_str(&text).map_err(|e| {
        format!("Invalid --format value (expected 'json', an inline JSON schema, or @file): {e}")
    })
}

/// Parses a `--think` value: the bare flag means `true`, otherwise an
/// explicit true/false or an effort level.
pub fn parse_think_flag(raw: &str) -> Result<serde_json::Value, String> {
    match raw {
        "true" => Ok(serde_json::Value::Bool(true)),
        "false" => Ok(serde_json::Value::Bool(false)),
        "low" | "medium" | "high" => Ok(serde_json::Value::String(raw.to_string())),
        other => Err(format!(
            "Invalid --think value '{other}' (expected true, false, low, medium, or high)"
        )),
    }
}

/// Ollama accepts `keep_alive` as a bare number of seconds or a Go duration
/// string ("5m", "0", "-1"): numeric values are sent as numbers, anything
/// else verbatim.
fn keep_alive_value(raw: &str) -> serde_json::Value {
    match raw.parse::<i64>() {
        Ok(n) => serde_json::Value::from(n),
        Err(_) => serde_json::Value::String(raw.to_string()),
    }
}

/// Splits image attachments out of a prompt: any whitespace-separated token
/// (after stripping quotes) with a png/jpg/jpeg/webp extension that exists
/// on disk becomes an attachment. The prompt is only rewritten (whitespace
/// collapsed) when something actually matched.
pub fn extract_image_paths(prompt: &str) -> (String, Vec<PathBuf>) {
    let mut images = Vec::new();
    let mut kept: Vec<&str> = Vec::new();
    for token in prompt.split_whitespace() {
        let candidate = token.trim_matches(|c| c == '"' || c == '\'');
        if is_image_path(candidate) {
            images.push(PathBuf::from(candidate));
        } else {
            kept.push(token);
        }
    }
    if images.is_empty() {
        (prompt.to_string(), images)
    } else {
        (kept.join(" "), images)
    }
}

fn is_image_path(candidate: &str) -> bool {
    let path = Path::new(candidate);
    let ext_matches = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp"
            )
        })
        .unwrap_or(false);
    ext_matches && path.is_file()
}

/// Reads and base64-encodes an image, returning its data and MIME type
/// (native messages want the bare base64; OpenAI content parts a data: URL).
pub fn encode_image(path: &Path) -> Result<(String, &'static str), String> {
    let bytes = std::fs::read(path)
        .map_err(|e| format!("Failed to read image '{}': {e}", path.display()))?;
    let mime = match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        _ => "image/jpeg",
    };
    Ok((
        base64::engine::general_purpose::STANDARD.encode(bytes),
        mime,
    ))
}

pub struct TurnUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
}

pub struct TurnResult {
    pub content: String,
    pub tool_calls: Vec<ToolCallEvent>,
    pub usage: Option<TurnUsage>,
    /// Timing metrics from the native path's final `done` line (`None` on
    /// OpenAI-compat paths).
    pub metrics: Option<ChatMetrics>,
    /// Wall-clock seconds the turn took, for `--verbose`'s tok/s.
    pub elapsed_secs: f64,
    /// The model only went on with the same passage, so it was stopped there.
    /// `content` has that passage once.
    pub stuck: bool,
}

/// How far a request got that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailedAt {
    /// This app did not let it out, so nothing is wrong with the server.
    Refused,
    /// The server could not be reached or, if it is a local one, still loads its
    /// model.
    NotUp,
    BeforeAnswer,
    /// Some text or a part of a tool call had arrived.
    InAnswer,
}

impl FailedAt {
    /// For a request that got no response.
    pub fn sending(error: &reqwest::Error) -> Self {
        if egress::denial_from_error(error).is_some() {
            Self::Refused
        } else if error.is_timeout() {
            Self::BeforeAnswer
        } else {
            Self::NotUp
        }
    }
}

#[derive(Debug)]
pub struct TurnFailure {
    pub message: String,
    pub at: FailedAt,
}

impl std::fmt::Display for TurnFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

type DeltaObserver<'a> = &'a mut dyn FnMut(&str) -> Result<(), String>;

fn show(text: &str, quiet: bool, observer: &mut Option<DeltaObserver<'_>>) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    if let Some(callback) = observer.as_deref_mut() {
        callback(text)?;
    }
    if !quiet {
        print!("{text}");
        std::io::stdout().flush().ok();
    }
    Ok(())
}

/// Watches an answer for a passage without an end, see [`turn_limits::stuck_at`].
#[derive(Default)]
struct StuckGuard {
    looked_at: usize,
    end: Option<usize>,
}

impl StuckGuard {
    fn look(&mut self, content: &str, filter: &CallFilter) -> bool {
        const EVERY: usize = 200;
        if self.end.is_none() && content.len() >= self.looked_at + EVERY {
            self.looked_at = content.len();
            self.end = turn_limits::stuck_at(content, filter.is_call());
        }
        self.end.is_some()
    }
}

/// Ends an answer: what it had to say too often goes, and a tool call that the
/// model wrote as prose instead of emitting it on the wire becomes the call it
/// meant, without its JSON. See `sse::recover_text_tool_calls`.
///
/// The last `held` bytes of `content` have not been shown. Returns what of them
/// is for the user.
fn settle(
    content: &mut String,
    tool_calls: &mut Vec<ToolCallEvent>,
    held: usize,
    tools: &[serde_json::Value],
    answer_only: bool,
    stuck: Option<usize>,
) -> String {
    let mut shown = content.len() - held;
    if let Some(end) = stuck {
        content.truncate(end);
        shown = shown.min(end);
    }
    if tool_calls.is_empty() {
        let (without_calls, calls) = crate::sse::recover_text_tool_calls(content, tools);
        if !calls.is_empty() {
            // Around a call that comes again and again there is only debris.
            let rest = if stuck.is_some() {
                content.truncate(shown);
                *content = content.trim().to_string();
                String::new()
            } else {
                let rest = crate::sse::recover_text_tool_calls(&content[shown..], tools).0;
                *content = without_calls;
                rest
            };
            if !answer_only {
                *tool_calls = calls;
            }
            return rest;
        }
    }
    content[shown..].to_string()
}

/// Declares the tools of an OpenAI-shaped request. An empty list is left out
/// altogether: the API rejects both `"tools": []` and a `tool_choice` with no
/// tools behind it.
fn apply_tools(body: &mut serde_json::Value, tools: &[serde_json::Value], options: &ChatOptions) {
    if tools.is_empty() {
        return;
    }
    body["tools"] = serde_json::json!(tools);
    body["tool_choice"] = serde_json::json!(if options.answer_only { "none" } else { "auto" });
}

/// The context window the target is actually running with, in tokens — which is
/// what has to fit, and is often far smaller than what the model was trained
/// for. `None` when the runtime does not say: a cloud provider, an Ollama too
/// old to report it, or a model that is not loaded yet.
pub async fn context_window(
    client: &reqwest::Client,
    target: &Target,
    options: &ChatOptions,
) -> Option<u64> {
    let positive = |value: u64| (value > 0).then_some(value);
    match target {
        Target::Local {
            model,
            native_ollama: true,
            ..
        } => {
            if let Some(num_ctx) = options.num_ctx {
                return u64::try_from(num_ctx).ok().and_then(positive);
            }
            let wanted = model.as_deref().unwrap_or_default();
            ollama_api::ps(client)
                .await
                .ok()?
                .models
                .into_iter()
                .find(|running| {
                    running.name == wanted || running.name.strip_suffix(":latest") == Some(wanted)
                })
                .and_then(|running| positive(running.context_length))
        }
        Target::Local { base_url, .. } => {
            let request = client
                .get(format!("{}/props", base_url.trim_end_matches('/')))
                .timeout(std::time::Duration::from_secs(5));
            let response = egress::send(request).await.ok()?;
            if !response.status().is_success() {
                return None;
            }
            llama_server_context(&response.json().await.ok()?).and_then(positive)
        }
        Target::Provider { .. } => None,
    }
}

/// One slot's share of the window in llama-server's `/props`: that, and not the
/// whole, is what a single conversation gets.
fn llama_server_context(props: &serde_json::Value) -> Option<u64> {
    props["default_generation_settings"]["n_ctx"].as_u64()
}

/// Streams one turn, printing assistant text to stdout as it arrives (so the
/// CLI "feels" like it's typing, same as the GUI's streamed bubble) and
/// collecting any requested tool calls to return once the stream ends. An
/// optional synchronous observer is invoked at every decoded assistant delta before more model bytes are
/// consumed. The daemon task supplies a durable-ledger observer so chat UI
/// streaming survives process/WebView restarts without scraping stdout.
pub async fn stream_turn_observed(
    client: &reqwest::Client,
    target: &Target,
    messages: &[serde_json::Value],
    tools: &[serde_json::Value],
    options: &ChatOptions,
    observer: Option<DeltaObserver<'_>>,
) -> Result<TurnResult, TurnFailure> {
    if let (
        Target::Local {
            native_ollama: false,
            ..
        },
        Some(recovery),
    ) = (target, &options.recovery)
    {
        recovery
            .confirm_local(client)
            .await
            .map_err(|message| TurnFailure {
                message,
                at: FailedAt::Refused,
            })?;
    }
    let mut at = FailedAt::BeforeAnswer;
    stream_turn(client, target, messages, tools, options, observer, &mut at)
        .await
        .map_err(|message| TurnFailure { message, at })
}

/// `at` is where the turn stands, for the case that it fails there.
async fn stream_turn(
    client: &reqwest::Client,
    target: &Target,
    messages: &[serde_json::Value],
    tools: &[serde_json::Value],
    options: &ChatOptions,
    mut observer: Option<DeltaObserver<'_>>,
    at: &mut FailedAt,
) -> Result<TurnResult, String> {
    let started = std::time::Instant::now();
    if let Target::Local {
        model,
        native_ollama: true,
        ..
    } = target
    {
        let model = model.clone().unwrap_or_default();
        return stream_turn_native(
            client, &model, messages, tools, options, started, observer, at,
        )
        .await;
    }

    let request = match target {
        Target::Local {
            base_url, model, ..
        } => {
            let url = format!("{}/v1/chat/completions", base_url.trim_end_matches('/'));
            let mut body = serde_json::json!({
                "messages": messages,
                "stream": true,
                "stream_options": { "include_usage": true },
                "model": model.clone().unwrap_or_else(|| "local".to_string()),
            });
            apply_tools(&mut body, tools, options);
            apply_openai_options(&mut body, options);
            client.post(url).json(&body)
        }
        Target::Provider { provider_id, model } => {
            // Same request `little_monkey_lib::providers::build_chat_request` builds,
            // inlined so the chat options (and the usage fix below) can be
            // attached without widening the GUI-shared helper.
            let custom = crate::providers_cli::load_custom_providers();
            let base_url = little_monkey_lib::providers::resolve_base_url(provider_id, &custom)?;
            // `_with_env` so `monkey-cli task run` works in CI, where
            // there's no OS keychain — see `providers::read_key_with_env`'s
            // doc comment. Behavior is unchanged when neither env var is
            // set: falls straight through to the same keychain read.
            let api_key = little_monkey_lib::providers::read_key_with_env(provider_id)?;
            let mut body = serde_json::json!({
                "messages": messages,
                "stream": true,
                "model": model,
            });
            apply_tools(&mut body, tools, options);
            // stream_options is OpenAI-schema-specific; anthropic/gemini's
            // compat layers aren't verified to tolerate it, so skip them.
            if !matches!(provider_id.as_str(), "anthropic" | "gemini") {
                body["stream_options"] = serde_json::json!({ "include_usage": true });
            }
            apply_provider_options(&mut body, provider_id, options)?;
            let mut request = client
                .post(format!("{base_url}/chat/completions"))
                .bearer_auth(&api_key)
                .json(&body);
            if provider_id == "anthropic" {
                request = request
                    .header("x-api-key", &api_key)
                    .header("anthropic-version", "2023-06-01");
            }
            request
        }
    };

    // The SSE body stays a stream: `bytes_stream` below consumes it frame by
    // frame and the meter is a passthrough.
    let response = egress::send(request).await.map_err(|e| {
        *at = FailedAt::sending(&e);
        format!("Request failed: {e}")
    })?;
    if !response.status().is_success() {
        let status = response.status();
        if status == reqwest::StatusCode::SERVICE_UNAVAILABLE {
            *at = FailedAt::NotUp;
        }
        let detail = response.text().await.unwrap_or_default();
        return Err(format!(
            "Request failed ({status}){}",
            if detail.is_empty() {
                String::new()
            } else {
                format!(": {detail}")
            }
        ));
    }

    let mut stream = response.bytes_stream();
    let mut acc = Utf8ChunkAccumulator::new();
    let mut parser = SseParser::new();
    let mut content = String::new();
    let mut tool_calls = Vec::new();
    let mut usage = None;
    let mut filter = CallFilter::new(tools);
    let mut guard = StuckGuard::default();
    let mut apply = |event| {
        apply_event(
            event,
            &mut content,
            &mut tool_calls,
            &mut usage,
            options.quiet,
            &mut filter,
            &mut observer,
        )?;
        Ok::<_, String>(guard.look(&content, &filter))
    };

    // Leaving the stream closes the connection, and that is what stops a local
    // server when the model is stuck.
    'answer: {
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("Stream error: {e}"))?;
            let text = acc.push(&chunk);
            if !text.is_empty() {
                let events = parser.feed(&text);
                if parser.answer_began() {
                    *at = FailedAt::InAnswer;
                }
                for event in events {
                    if apply(event)? {
                        break 'answer;
                    }
                }
            }
        }
        let mut events = acc
            .finish()
            .map_or_else(Vec::new, |tail| parser.feed(&tail));
        events.extend(parser.flush());
        if parser.answer_began() {
            *at = FailedAt::InAnswer;
        }
        for event in events {
            apply(event)?;
        }
    }
    drop(stream);

    let rest = settle(
        &mut content,
        &mut tool_calls,
        filter.held(),
        tools,
        options.answer_only,
        guard.end,
    );
    show(&rest, options.quiet, &mut observer)?;

    Ok(TurnResult {
        content,
        tool_calls,
        usage,
        metrics: None,
        elapsed_secs: started.elapsed().as_secs_f64(),
        stuck: guard.end.is_some(),
    })
}

/// The native `/api/chat` turn: an NDJSON stream with options/think/format/
/// keep_alive attached. Tool calls arrive complete (arguments as a JSON
/// object) and are adapted into the same `ToolCallEvent` shape the OpenAI
/// SSE path produces — a synthesized `call_N` id and the arguments
/// re-serialized to a string — so `agent.rs` consumes both paths uniformly.
#[allow(clippy::too_many_arguments)]
async fn stream_turn_native(
    client: &reqwest::Client,
    model: &str,
    messages: &[serde_json::Value],
    tools: &[serde_json::Value],
    options: &ChatOptions,
    started: std::time::Instant,
    mut observer: Option<DeltaObserver<'_>>,
    at: &mut FailedAt,
) -> Result<TurnResult, String> {
    let mut opts = serde_json::Map::new();
    if let Some(temperature) = options.temperature {
        opts.insert("temperature".to_string(), serde_json::json!(temperature));
    }
    if let Some(top_p) = options.top_p {
        opts.insert("top_p".to_string(), serde_json::json!(top_p));
    }
    if let Some(seed) = options.seed {
        opts.insert("seed".to_string(), serde_json::json!(seed));
    }
    if !options.stop.is_empty() {
        opts.insert("stop".to_string(), serde_json::json!(options.stop));
    }
    if let Some(num_ctx) = options.num_ctx {
        opts.insert("num_ctx".to_string(), serde_json::json!(num_ctx));
    }
    if let Some(num_predict) = options.num_predict {
        opts.insert("num_predict".to_string(), serde_json::json!(num_predict));
    }

    let req = NativeChatReq {
        model: model.to_string(),
        messages: messages.to_vec(),
        // Ollama has no way to declare a tool and forbid its use.
        tools: if tools.is_empty() || options.answer_only {
            None
        } else {
            Some(serde_json::Value::Array(tools.to_vec()))
        },
        stream: true,
        options: if opts.is_empty() { None } else { Some(opts) },
        keep_alive: options.keep_alive.as_deref().map(keep_alive_value),
        think: options.think.clone(),
        format: options.format.clone(),
    };

    let mut content = String::new();
    let mut tool_calls: Vec<ToolCallEvent> = Vec::new();
    let mut metrics: Option<ChatMetrics> = None;
    let mut thinking_open = false;
    // Print-side state for the leaked-tool-call fallback below: while the
    // reply's opening characters could still turn out to be a raw
    // `<tool_call>`/`<function=` block (which the daemon's parser sometimes
    // misses for qwen3-coder), hold streamed content back instead of
    // printing it. `None` = undecided, `Some(true)` = suppress (looks like
    // a leaked block), `Some(false)` = normal streaming.
    let mut suppress: Option<bool> = None;
    let mut pending = String::new();
    let mut filter = CallFilter::new(tools);
    let mut guard = StuckGuard::default();

    let mut answer_began = false;

    let ended = ollama_api::chat_stream(client, &req, at, |event| {
        answer_began |= matches!(event, ChatEvent::Content(_) | ChatEvent::ToolCall(_));
        match event {
            ChatEvent::Thinking(text) => {
                if !options.hide_thinking && !options.quiet {
                    if !thinking_open {
                        println!("Thinking...");
                        thinking_open = true;
                    }
                    print!("{text}");
                    std::io::stdout().flush().ok();
                }
            }
            ChatEvent::Content(text) => {
                if thinking_open {
                    print!("\n...done thinking.\n\n");
                    thinking_open = false;
                }
                content.push_str(&text);
                let text = filter.push(&text);
                if guard.look(&content, &filter) {
                    // An error is the only way out of the stream.
                    return Err(turn_limits::repeated_text_message());
                }
                if text.is_empty() {
                    return Ok(());
                }
                if let Some(callback) = observer.as_deref_mut() {
                    callback(&text)?;
                }
                match suppress {
                    Some(false) => {
                        if !options.quiet {
                            print!("{text}");
                            std::io::stdout().flush().ok();
                        }
                    }
                    Some(true) => {}
                    None => {
                        pending.push_str(&text);
                        let seen = pending.trim_start();
                        let candidate = ["<tool_call>", "<function="]
                            .iter()
                            .any(|p| p.starts_with(seen) || seen.starts_with(p));
                        if !candidate {
                            suppress = Some(false);
                            if !options.quiet {
                                print!("{pending}");
                                std::io::stdout().flush().ok();
                            }
                            pending.clear();
                        } else if ["<tool_call>", "<function="]
                            .iter()
                            .any(|p| seen.starts_with(p))
                        {
                            suppress = Some(true);
                            pending.clear();
                        }
                    }
                }
            }
            ChatEvent::ToolCall(call) => {
                let id = format!("call_{}", tool_calls.len() + 1);
                tool_calls.push(ToolCallEvent {
                    id,
                    name: call.name,
                    arguments: call.arguments.to_string(),
                });
            }
            ChatEvent::Done(m) => metrics = Some(m),
        }
        Ok(())
    })
    .await;
    if answer_began {
        *at = FailedAt::InAnswer;
    }
    if guard.end.is_none() {
        ended?;
    }
    if thinking_open {
        print!("\n...done thinking.\n\n");
        std::io::stdout().flush().ok();
    }

    // Every successful native turn ends with a `done: true` line. A stream
    // that closes without one means the runner died mid-turn (e.g. a GPU
    // out-of-memory compute error) — the daemon reports HTTP 200 and an
    // empty `done: false` line in that case, so silence here would look
    // like success.
    if metrics.is_none() && guard.end.is_none() {
        return Err(format!(
            "chat stream for '{model}' ended without completing{} — the model runner likely \
             failed mid-turn (check the Ollama server log, e.g. out of memory)",
            if content.is_empty() {
                " (no output)"
            } else {
                ""
            }
        ));
    }

    // Fallback for a daemon parser miss: qwen3-coder sometimes emits its
    // XML-ish function-call block in a way Ollama's parser doesn't catch
    // (observed on 0.31.1 with some tool lists), so the whole call leaks
    // into `content`. When the reply is exactly such a block and no
    // structured calls arrived, parse it ourselves; the withheld text is
    // never printed, matching a properly parsed call. Anything else that
    // was held back gets flushed here so no output is lost.
    let mut held = filter.held();
    if suppress == Some(true) && tool_calls.is_empty() {
        if let Some(leaked) = parse_leaked_tool_calls(&content) {
            for call in leaked {
                let id = format!("call_{}", tool_calls.len() + 1);
                tool_calls.push(ToolCallEvent {
                    id,
                    name: call.name,
                    arguments: call.arguments.to_string(),
                });
            }
            content.clear();
            held = 0;
        }
    }
    if !options.quiet && !content.is_empty() && suppress != Some(false) {
        // Undecided (reply shorter than the marker) or suppressed-but-not-
        // parseable: print what was withheld.
        print!("{}", &content[..content.len() - held]);
        std::io::stdout().flush().ok();
    }

    let usage = metrics.as_ref().map(|m| {
        let prompt_tokens = m.prompt_eval_count.unwrap_or(0);
        let completion_tokens = m.eval_count.unwrap_or(0);
        TurnUsage {
            prompt_tokens,
            completion_tokens,
            total_tokens: prompt_tokens + completion_tokens,
        }
    });
    // The same rescue as on the OpenAI-compat path above. What this path recovers
    // by itself, the qwen3-coder XML block, is the same failure with different
    // syntax.
    let rest = settle(
        &mut content,
        &mut tool_calls,
        held,
        tools,
        options.answer_only,
        guard.end,
    );
    show(&rest, options.quiet, &mut observer)?;

    Ok(TurnResult {
        content,
        tool_calls,
        usage,
        metrics,
        elapsed_secs: started.elapsed().as_secs_f64(),
        stuck: guard.end.is_some(),
    })
}

/// Parses a reply that is exactly a raw qwen3-coder-style tool-call block —
/// `<function=NAME><parameter=KEY>value</parameter>…</function>` with
/// optional `<tool_call>`/`</tool_call>` wrappers — into tool calls, for
/// when Ollama's own parser misses it and the block leaks into `content`.
/// Returns `None` (parse nothing, print verbatim) unless the entire text is
/// such a block; parameter values stay strings (all of monkey-cli's own tools
/// take strings).
fn parse_leaked_tool_calls(content: &str) -> Option<Vec<ollama_api::NativeToolCall>> {
    let text = content.trim();
    if !(text.starts_with("<tool_call>") || text.starts_with("<function=")) {
        return None;
    }
    let mut calls = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if let Some(r) = rest.strip_prefix("<tool_call>") {
            rest = r.trim_start();
        }
        if let Some(r) = rest.strip_prefix("</tool_call>") {
            rest = r;
            continue;
        }
        if rest.is_empty() {
            break;
        }
        let after_name = rest.strip_prefix("<function=")?;
        let name_end = after_name.find('>')?;
        let name = after_name[..name_end].trim();
        let body_and_rest = &after_name[name_end + 1..];
        let body_end = body_and_rest.find("</function>")?;
        let mut body = &body_and_rest[..body_end];
        rest = &body_and_rest[body_end + "</function>".len()..];

        let mut arguments = serde_json::Map::new();
        loop {
            body = body.trim_start();
            if body.is_empty() {
                break;
            }
            let after_key = body.strip_prefix("<parameter=")?;
            let key_end = after_key.find('>')?;
            let key = after_key[..key_end].trim();
            let value_and_rest = &after_key[key_end + 1..];
            let value_end = value_and_rest.find("</parameter>")?;
            let mut value = &value_and_rest[..value_end];
            // The wire format puts the value on its own line; strip exactly
            // that framing, preserving interior/intentional whitespace.
            value = value.strip_prefix('\n').unwrap_or(value);
            value = value.strip_suffix('\n').unwrap_or(value);
            arguments.insert(
                key.to_string(),
                serde_json::Value::String(value.to_string()),
            );
            body = &value_and_rest[value_end + "</parameter>".len()..];
        }
        if name.is_empty() {
            return None;
        }
        calls.push(ollama_api::NativeToolCall {
            name: name.to_string(),
            arguments: serde_json::Value::Object(arguments),
        });
    }
    if calls.is_empty() {
        None
    } else {
        Some(calls)
    }
}

/// Adds the OpenAI-schema equivalents of the set chat options to a
/// chat-completions body. num_ctx/keep_alive/think have no equivalent there
/// (the caller warns once when they're set on a non-native target).
fn apply_openai_options(body: &mut serde_json::Value, options: &ChatOptions) {
    if let Some(temperature) = options.temperature {
        body["temperature"] = serde_json::json!(temperature);
    }
    if let Some(top_p) = options.top_p {
        body["top_p"] = serde_json::json!(top_p);
    }
    if let Some(seed) = options.seed {
        body["seed"] = serde_json::json!(seed);
    }
    if !options.stop.is_empty() {
        body["stop"] = serde_json::json!(options.stop);
    }
    if let Some(num_predict) = options.num_predict {
        body["max_tokens"] = serde_json::json!(num_predict);
    }
    match &options.format {
        Some(serde_json::Value::String(s)) if s == "json" => {
            body["response_format"] = serde_json::json!({ "type": "json_object" });
        }
        Some(schema) => {
            body["response_format"] = serde_json::json!({
                "type": "json_schema",
                "json_schema": { "name": "response", "schema": schema },
            });
        }
        None => {}
    }
}

fn apply_provider_options(
    body: &mut serde_json::Value,
    provider_id: &str,
    options: &ChatOptions,
) -> Result<(), String> {
    apply_openai_options(body, options);
    if let Some(effort) = options.effort.as_deref() {
        if !matches!(effort, "low" | "medium" | "high" | "xhigh" | "max") {
            return Err(format!("Unknown effort level '{effort}'"));
        }
        // Same per-provider shaping as the GUI proxy's
        // `providers::build_chat_request`: Anthropic's native five-level
        // field verbatim, the three-level `reasoning_effort` scale (clamped)
        // for OpenAI/Gemini, OpenRouter's `reasoning.effort` nesting, and
        // nothing at all for custom/unknown endpoints.
        match provider_id {
            "anthropic" => body["output_config"] = serde_json::json!({ "effort": effort }),
            "openai" | "gemini" => {
                body["reasoning_effort"] = serde_json::json!(
                    little_monkey_lib::providers::clamped_reasoning_effort(effort)
                );
            }
            "openrouter" => {
                body["reasoning"] = serde_json::json!({
                    "effort": little_monkey_lib::providers::clamped_reasoning_effort(effort),
                });
            }
            _ => {}
        }
    }
    Ok(())
}

/// Prints `ollama run --verbose`'s post-response metrics block to stderr.
pub fn print_verbose_metrics(metrics: &ChatMetrics) {
    let rate = |count: Option<u64>, ns: Option<u64>| {
        let secs = ns.unwrap_or(0) as f64 / 1e9;
        if secs > 0.0 {
            format!("{:.2} tokens/s", count.unwrap_or(0) as f64 / secs)
        } else {
            "-".to_string()
        }
    };
    eprintln!();
    eprintln!(
        "total duration:       {}",
        fmt_duration_ns(metrics.total_duration.unwrap_or(0))
    );
    eprintln!(
        "load duration:        {}",
        fmt_duration_ns(metrics.load_duration.unwrap_or(0))
    );
    eprintln!(
        "prompt eval count:    {} token(s)",
        metrics.prompt_eval_count.unwrap_or(0)
    );
    eprintln!(
        "prompt eval duration: {}",
        fmt_duration_ns(metrics.prompt_eval_duration.unwrap_or(0))
    );
    eprintln!(
        "prompt eval rate:     {}",
        rate(metrics.prompt_eval_count, metrics.prompt_eval_duration)
    );
    eprintln!(
        "eval count:           {} token(s)",
        metrics.eval_count.unwrap_or(0)
    );
    eprintln!(
        "eval duration:        {}",
        fmt_duration_ns(metrics.eval_duration.unwrap_or(0))
    );
    eprintln!(
        "eval rate:            {}",
        rate(metrics.eval_count, metrics.eval_duration)
    );
}

/// Humanizes a nanosecond duration, roughly like Go's `Duration.String()`.
fn fmt_duration_ns(ns: u64) -> String {
    if ns < 1_000 {
        format!("{ns}ns")
    } else if ns < 1_000_000 {
        format!("{:.3}µs", ns as f64 / 1e3)
    } else if ns < 1_000_000_000 {
        format!("{:.3}ms", ns as f64 / 1e6)
    } else if ns < 60_000_000_000 {
        format!("{:.3}s", ns as f64 / 1e9)
    } else {
        let secs = ns as f64 / 1e9;
        format!("{}m{:.3}s", (secs / 60.0) as u64, secs % 60.0)
    }
}

fn apply_event(
    event: StreamEvent,
    content: &mut String,
    tool_calls: &mut Vec<ToolCallEvent>,
    usage: &mut Option<TurnUsage>,
    quiet: bool,
    filter: &mut CallFilter,
    observer: &mut Option<DeltaObserver<'_>>,
) -> Result<(), String> {
    match event {
        StreamEvent::Delta(text) => {
            show(&filter.push(&text), quiet, observer)?;
            content.push_str(&text);
        }
        StreamEvent::ToolCall(call) => tool_calls.push(call),
        StreamEvent::Error(reason) => return Err(reason),
        StreamEvent::Usage {
            prompt_tokens,
            completion_tokens,
            total_tokens,
        } => {
            *usage = Some(TurnUsage {
                prompt_tokens,
                completion_tokens,
                total_tokens,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_observer_receives_decoded_text_before_accumulation() {
        let mut observed = String::new();
        let mut observer = |text: &str| -> Result<(), String> {
            observed.push_str(text);
            Ok(())
        };
        let mut observer: Option<DeltaObserver<'_>> = Some(&mut observer);
        let mut content = String::new();
        let mut calls = Vec::new();
        let mut usage = None;
        apply_event(
            StreamEvent::Delta("live".to_string()),
            &mut content,
            &mut calls,
            &mut usage,
            true,
            &mut CallFilter::default(),
            &mut observer,
        )
        .unwrap();
        assert_eq!(observed, "live");
        assert_eq!(content, "live");
    }

    /// How an answer ends: what is shown at last, the answer, and the calls.
    fn settled(content: &str, answer_only: bool) -> (String, String, usize) {
        let tools = [serde_json::json!({ "function": { "name": "run_shell" } })];
        let mut filter = CallFilter::new(&tools);
        let mut guard = StuckGuard::default();
        let (mut written, mut shown) = (String::new(), String::new());
        for letter in content.chars() {
            written.push(letter);
            shown.push_str(&filter.push(&letter.to_string()));
            if guard.look(&written, &filter) {
                break;
            }
        }
        let mut calls = Vec::new();
        let held = filter.held();
        shown.push_str(&settle(
            &mut written,
            &mut calls,
            held,
            &tools,
            answer_only,
            guard.end,
        ));
        (shown, written, calls.len())
    }

    #[test]
    fn a_call_written_as_text_is_made_and_never_shown() {
        let call = r#"{"name": "run_shell", "arguments": {"command": "ls"}}"#;
        let fenced = format!("Looking.\n\n```json\n{call}\n```\n");
        let looking = "Looking.".to_string();
        assert_eq!(
            settled(&fenced, false),
            ("Looking.\n\n".into(), looking.clone(), 1)
        );
        // Asked for words alone, the model gets no call, and the user no JSON.
        assert_eq!(
            settled(&fenced, true),
            ("Looking.\n\n".into(), looking.clone(), 0)
        );
        let endless = format!(
            "Looking.\n\n{}",
            format!("{call}\n\n```{{\"name\":\n\n```\n\n").repeat(90)
        );
        assert_eq!(
            settled(&endless, false),
            ("Looking.\n\n".into(), looking, 1)
        );
        // It only began like one.
        let example = r#"{"name": "run_shell", "note": "an example"}"#.to_string();
        assert_eq!(
            settled(&example, false),
            (example.clone(), example.clone(), 0)
        );
    }

    #[test]
    fn an_endless_passage_is_in_the_answer_once() {
        let passage = "I will open the page again and look at what it shows.\n";
        let (shown, answer, calls) = settled(&passage.repeat(900), false);
        assert!(shown.len() < 9_000, "{}", shown.len());
        assert!(answer.len() < 2 * passage.len() && answer.contains(passage));
        assert_eq!(calls, 0);
    }

    #[test]
    fn tools_are_declared_only_when_there_are_some_and_can_be_forbidden() {
        let tool = serde_json::json!({ "type": "function", "function": { "name": "grep" } });
        let mut options = ChatOptions::default();
        let mut body = serde_json::json!({});
        apply_tools(&mut body, &[], &options);
        assert_eq!(body, serde_json::json!({}));

        apply_tools(&mut body, std::slice::from_ref(&tool), &options);
        assert_eq!(body["tool_choice"], "auto");
        options.answer_only = true;
        apply_tools(&mut body, &[tool], &options);
        assert_eq!(body["tool_choice"], "none");
        assert_eq!(body["tools"][0]["function"]["name"], "grep");
    }

    #[test]
    fn llama_server_reports_the_window_of_one_slot() {
        let props = serde_json::json!({
            "n_ctx": 32768, "total_slots": 4,
            "default_generation_settings": { "n_ctx": 8192 }
        });
        assert_eq!(llama_server_context(&props), Some(8192));
        assert_eq!(llama_server_context(&serde_json::json!({})), None);
    }

    #[test]
    fn parse_format_flag_forms() {
        assert_eq!(
            parse_format_flag("json").unwrap(),
            serde_json::json!("json")
        );

        let schema =
            parse_format_flag(r#"{"type":"object","properties":{"a":{"type":"string"}}}"#).unwrap();
        assert_eq!(schema["type"], "object");

        // A fixed directory name here would race any other concurrently
        // running copy of this same test binary (a second local `cargo test`
        // invocation, another CI shard, ...) writing/reading the same path —
        // exactly the "fixed literal port" bug class, just with a temp file
        // instead of a socket. `uuid`-suffix it per run, same as
        // `daemon::remote::api::tests::fixture`'s `root`.
        let dir = std::env::temp_dir().join(format!(
            "monkey_cli_chat_test_format-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("schema.json");
        std::fs::write(&file, r#"{"type":"object"}"#).unwrap();
        let from_file = parse_format_flag(&format!("@{}", file.display())).unwrap();
        assert_eq!(from_file["type"], "object");

        assert!(parse_format_flag("not json").is_err());
        assert!(parse_format_flag("@/definitely/not/a/file.json").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn parse_think_flag_levels_and_bools() {
        assert_eq!(parse_think_flag("true").unwrap(), serde_json::json!(true));
        assert_eq!(parse_think_flag("false").unwrap(), serde_json::json!(false));
        assert_eq!(parse_think_flag("high").unwrap(), serde_json::json!("high"));
        assert!(parse_think_flag("max").is_err());
    }

    #[test]
    fn keep_alive_numbers_stay_numbers() {
        assert_eq!(keep_alive_value("0"), serde_json::json!(0));
        assert_eq!(keep_alive_value("-1"), serde_json::json!(-1));
        assert_eq!(keep_alive_value("5m"), serde_json::json!("5m"));
    }

    #[test]
    fn extract_image_paths_finds_existing_images_only() {
        // Uuid-suffixed for the same reason as `parse_format_flag_forms`
        // above — a fixed directory name races any other concurrently
        // running copy of this test binary.
        let dir = std::env::temp_dir().join(format!(
            "monkey_cli_chat_test_images-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let img = dir.join("cat.png");
        std::fs::write(&img, [0x89u8, b'P', b'N', b'G']).unwrap();

        let prompt = format!("describe \"{}\" please", img.display());
        let (clean, images) = extract_image_paths(&prompt);
        assert_eq!(images, vec![img.clone()]);
        assert_eq!(clean, "describe please");

        // Non-existent path and non-image extension are left alone.
        let (clean, images) = extract_image_paths("look at /no/such/file.png and notes.txt");
        assert!(images.is_empty());
        assert_eq!(clean, "look at /no/such/file.png and notes.txt");

        // No matches: prompt returned verbatim, whitespace intact.
        let (clean, images) = extract_image_paths("two  spaces\nand a newline");
        assert!(images.is_empty());
        assert_eq!(clean, "two  spaces\nand a newline");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn apply_openai_options_maps_fields() {
        let options = ChatOptions {
            temperature: Some(0.0),
            top_p: Some(0.9),
            seed: Some(7),
            stop: vec!["END".to_string()],
            num_predict: Some(128),
            format: Some(serde_json::json!("json")),
            ..Default::default()
        };
        let mut body = serde_json::json!({ "stream": true });
        apply_openai_options(&mut body, &options);
        assert_eq!(body["temperature"], 0.0);
        assert_eq!(body["top_p"], 0.9);
        assert_eq!(body["seed"], 7);
        assert_eq!(body["stop"], serde_json::json!(["END"]));
        assert_eq!(body["max_tokens"], 128);
        assert_eq!(
            body["response_format"],
            serde_json::json!({ "type": "json_object" })
        );

        // A schema becomes response_format json_schema; nothing set adds nothing.
        let schema_options = ChatOptions {
            format: Some(serde_json::json!({ "type": "object" })),
            ..Default::default()
        };
        let mut body = serde_json::json!({ "stream": true });
        apply_openai_options(&mut body, &schema_options);
        assert_eq!(body["response_format"]["type"], "json_schema");
        assert_eq!(
            body["response_format"]["json_schema"]["schema"]["type"],
            "object"
        );

        let mut body = serde_json::json!({ "stream": true });
        apply_openai_options(&mut body, &ChatOptions::default());
        assert_eq!(body, serde_json::json!({ "stream": true }));
    }

    #[test]
    fn provider_options_shape_frozen_effort_per_provider() {
        let options = ChatOptions {
            effort: Some("xhigh".to_string()),
            ..Default::default()
        };
        let mut anthropic = serde_json::json!({});
        apply_provider_options(&mut anthropic, "anthropic", &options).unwrap();
        assert_eq!(anthropic["output_config"]["effort"], "xhigh");
        assert!(anthropic.get("reasoning_effort").is_none());

        // The three-level reasoning surfaces clamp the two Anthropic-only
        // top levels down to "high".
        let mut openai = serde_json::json!({});
        apply_provider_options(&mut openai, "openai", &options).unwrap();
        assert!(openai.get("output_config").is_none());
        assert_eq!(openai["reasoning_effort"], "high");

        let mut gemini = serde_json::json!({});
        apply_provider_options(&mut gemini, "gemini", &options).unwrap();
        assert_eq!(gemini["reasoning_effort"], "high");

        let low = ChatOptions {
            effort: Some("low".to_string()),
            ..Default::default()
        };
        let mut openrouter = serde_json::json!({});
        apply_provider_options(&mut openrouter, "openrouter", &low).unwrap();
        assert_eq!(openrouter["reasoning"]["effort"], "low");
        assert!(openrouter.get("reasoning_effort").is_none());

        // Custom/unknown endpoints must never receive a speculative field.
        let mut custom = serde_json::json!({});
        apply_provider_options(&mut custom, "my-custom-provider", &options).unwrap();
        assert!(custom.get("output_config").is_none());
        assert!(custom.get("reasoning_effort").is_none());
        assert!(custom.get("reasoning").is_none());

        let invalid = ChatOptions {
            effort: Some("impossible".to_string()),
            ..Default::default()
        };
        assert!(
            apply_provider_options(&mut serde_json::json!({}), "anthropic", &invalid)
                .unwrap_err()
                .contains("Unknown effort")
        );
    }

    #[test]
    fn quiet_stream_events_still_accumulate_model_content() {
        let mut content = String::new();
        let mut tool_calls = Vec::new();
        let mut usage = None;
        let mut observer = None;
        apply_event(
            StreamEvent::Delta("hello".to_string()),
            &mut content,
            &mut tool_calls,
            &mut usage,
            true,
            &mut CallFilter::default(),
            &mut observer,
        )
        .unwrap();
        assert_eq!(content, "hello");
        assert!(tool_calls.is_empty());
        assert!(usage.is_none());
    }

    #[test]
    fn parse_leaked_tool_calls_recovers_daemon_parser_misses() {
        // The observed leak shape: no opening <tool_call>, but a trailing
        // closer (Ollama 0.31.1 with qwen3-coder and some tool lists).
        let leaked = "<function=write_file>\n<parameter=path>\nhello.txt\n</parameter>\n<parameter=content>\nhi\n</parameter>\n</function>\n</tool_call>";
        let calls = parse_leaked_tool_calls(leaked).unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "write_file");
        assert_eq!(calls[0].arguments["path"], "hello.txt");
        assert_eq!(calls[0].arguments["content"], "hi");

        // Fully wrapped block, and two calls back to back.
        let wrapped = "<tool_call>\n<function=read_file>\n<parameter=path>\na.txt\n</parameter>\n</function>\n</tool_call>\n<tool_call>\n<function=list_dir>\n<parameter=path>\n.\n</parameter>\n</function>\n</tool_call>";
        let calls = parse_leaked_tool_calls(wrapped).unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].name, "read_file");
        assert_eq!(calls[1].name, "list_dir");

        // Multiline values keep interior newlines; only the framing ones go.
        let multiline = "<function=write_file>\n<parameter=path>\nf.txt\n</parameter>\n<parameter=content>\nline1\nline2\n</parameter>\n</function>";
        let calls = parse_leaked_tool_calls(multiline).unwrap();
        assert_eq!(calls[0].arguments["content"], "line1\nline2");

        // Ordinary prose, prose before a block, and truncated blocks parse
        // as nothing (printed verbatim instead).
        assert!(parse_leaked_tool_calls("just a normal reply").is_none());
        assert!(parse_leaked_tool_calls("Sure! <function=write_file>...</function>").is_none());
        assert!(parse_leaked_tool_calls("<function=write_file>\n<parameter=path>\nx").is_none());
        assert!(parse_leaked_tool_calls("<tool_call>\n</tool_call>").is_none());
    }

    #[test]
    fn fmt_duration_ns_buckets() {
        assert_eq!(fmt_duration_ns(500), "500ns");
        assert_eq!(fmt_duration_ns(1_500), "1.500µs");
        assert_eq!(fmt_duration_ns(2_746_875), "2.747ms");
        assert_eq!(fmt_duration_ns(8_583_802_625), "8.584s");
        assert_eq!(fmt_duration_ns(90_000_000_000), "1m30.000s");
    }
}
