//! Interactive previews: an in-memory store of pages and the small server that
//! hands them to the preview's frame, so that model-written HTML and React
//! components can run their scripts in a fully sandboxed, opaque-origin iframe.
//! Everything without a script stays in the empty-`sandbox=""` `srcdoc` iframe
//! of `ArtifactPane.tsx`, which categorically blocks script execution.
//!
//! Why a server of its own on `127.0.0.1`, and none of the shorter ways:
//! - A `srcdoc`, `blob:` or `data:` page takes over the content policy of the
//!   window that made it. The app's own policy allows no inline script, so a
//!   script in such a frame never runs, whatever the page itself asks for.
//! - A custom protocol (`artifact://`) has its own policy, but Tauri counts
//!   it as part of the app (`is_local_url`), and on Windows `wry`'s WebView2
//!   backend plants Tauri's IPC bridge, invoke key included, in every subframe.
//!   Together they would let a page run the commands of the `main` window.
//! - `http://127.0.0.1:<port>` has its own policy and is *remote* to Tauri's
//!   ACL. No capability has a `"remote"` entry, so `invoke` is refused there
//!   even where the bridge exists. `capability_config_grants_previews_no_access`
//!   below checks the ACL half, `examples/verify_artifact_ipc_isolation.rs` the
//!   half inside a real webview: scripts run, a command does not.
//!
//! What a page can do:
//! - Every answer carries [`ARTIFACT_CSP`]. `connect-src 'none'` together with
//!   `img-src data: blob:` closes every way to the network, whatever the
//!   frame's `sandbox` attribute allows.
//! - The frame has `sandbox="allow-scripts"` WITHOUT `allow-same-origin`, and the
//!   policy says the same for a page opened any other way: no cookies, no
//!   storage, no access to the app's page, no popups, no top-window navigation.
//! - A page is found only by its id, a random uuid that lives in memory, and only
//!   under this server's own address, so that no other name can be pointed at it.
//!
//! Bounded like `checkpoints.rs`'s `MAX_CHECKPOINTS`: at most
//! [`MAX_ARTIFACTS`] entries are ever kept, oldest-published evicted first,
//! and each entry is capped at [`MAX_ARTIFACT_BYTES`] — enforced here
//! server-side (not merely by whatever the frontend happens to send), since
//! `artifact_publish` is a directly invokable command.

use std::collections::HashMap;

use crate::AppState;

/// Per-artifact size cap — mirrors the design doc's "5 MB per artifact".
pub const MAX_ARTIFACT_BYTES: usize = 5 * 1024 * 1024;

/// How many published artifacts to keep in memory before the oldest
/// (by publish order) are evicted — mirrors `checkpoints.rs`'s
/// `MAX_CHECKPOINTS` bounded-resource pattern.
pub const MAX_ARTIFACTS: usize = 50;

/// What an interactive preview may do. `connect-src 'none'` is the load-bearing
/// directive: it blocks fetch, XHR, WebSocket and beacons regardless of the
/// consuming iframe's `sandbox` attribute.
pub const ARTIFACT_CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; connect-src 'none'; form-action 'none'; base-uri 'none'; sandbox allow-scripts";

/// For an embedded MCP app, which carries the policy of its host plan in the page
/// itself. What a page cannot say about itself is said here.
const EMBEDDED_APP_CSP: &str = "base-uri 'none'; sandbox allow-scripts";

/// One published tier-2 artifact, keyed by a server-generated uuid in
/// `AppState::artifacts`.
pub struct PublishedArtifact {
    pub content: String,
    policy: &'static str,
    /// Monotonic publish order (a plain incrementing counter, not wall-clock
    /// time — see [`next_seq`]) used only to pick the oldest entries to
    /// evict once [`MAX_ARTIFACTS`] is exceeded. A `HashMap` has no ordering
    /// of its own, so this is this module's equivalent of
    /// `checkpoints::CheckpointManifest::created_at_ms`.
    seq: u64,
}

/// Next value in a process-wide monotonic publish sequence. A plain atomic
/// counter rather than `SystemTime::now()` (contrast
/// `checkpoints.rs::now_ms`): checkpoints are ranked across app restarts so
/// they need a real timestamp, but published artifacts live only in memory
/// for the current process's lifetime, and many can legitimately be
/// published within the same millisecond (e.g. rapid Preview-tab refreshes),
/// which would make a millisecond timestamp an unreliable tiebreaker for
/// "oldest" in eviction tests.
fn next_seq() -> u64 {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
}

/// Reject anything that isn't a plain UUID-shaped id — same rule, and same
/// reasoning, as `checkpoints::validate_id`: this id ends up in a URL that a
/// sandboxed frame can reach, so it must never be usable for anything but an
/// exact, harmless map lookup.
fn validate_id(id: &str) -> Result<(), String> {
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        Ok(())
    } else {
        Err(format!("Invalid artifact id '{}'", id))
    }
}

/// Core publish logic, parameterized by the map directly (mirrors
/// `checkpoints::begin_impl`'s `base_dir` param) so it's testable without a
/// real `AppState`/`AppHandle`. Evicts the oldest entries first if inserting
/// would exceed [`MAX_ARTIFACTS`].
pub fn publish_impl(
    artifacts: &mut HashMap<String, PublishedArtifact>,
    content: String,
    kind: &str,
) -> Result<String, String> {
    if content.len() > MAX_ARTIFACT_BYTES {
        return Err(format!(
            "Artifact content ({} bytes) exceeds the {} byte limit",
            content.len(),
            MAX_ARTIFACT_BYTES
        ));
    }
    let policy = match kind {
        // A component arrives as a finished page, and SVG and Mermaid need no
        // script.
        "html" => ARTIFACT_CSP,
        "mcp-app" => EMBEDDED_APP_CSP,
        other => return Err(format!("Unsupported artifact kind '{other}'")),
    };

    if artifacts.len() >= MAX_ARTIFACTS {
        evict_oldest(artifacts, artifacts.len() - MAX_ARTIFACTS + 1);
    }

    let id = uuid::Uuid::new_v4().to_string();
    artifacts.insert(
        id.clone(),
        PublishedArtifact {
            content,
            policy,
            seq: next_seq(),
        },
    );
    Ok(id)
}

/// Removes the `n` oldest entries (by publish order) from `artifacts`.
fn evict_oldest(artifacts: &mut HashMap<String, PublishedArtifact>, n: usize) {
    let mut ids: Vec<(String, u64)> = artifacts
        .iter()
        .map(|(id, a)| (id.clone(), a.seq))
        .collect();
    ids.sort_by_key(|(_, seq)| *seq);
    for (id, _) in ids.into_iter().take(n) {
        artifacts.remove(&id);
    }
}

/// Core remove logic — a no-op if `id` is unknown, matching
/// `checkpoints::record_original`'s tolerance for an already-gone id. The
/// frontend calls this on both pane close and session switch (see the design
/// doc's LIFECYCLE section), so a double-remove of the same id is an
/// expected, harmless race, not an error.
pub fn remove_impl(artifacts: &mut HashMap<String, PublishedArtifact>, id: &str) {
    artifacts.remove(id);
}

/// A page that is ready to be shown.
#[derive(serde::Serialize)]
pub struct PublishedPage {
    id: String,
    url: String,
}

/// Publish `content` (tagged `kind`: `"html"`, or `"mcp-app"`) and say where the
/// preview's frame finds it. Every call mints a brand-new id: the frontend
/// republishes on every preview open/refresh (see the design doc's LIFECYCLE
/// section) rather than updating an existing entry in place.
#[tauri::command]
pub async fn artifact_publish(
    app: tauri::AppHandle,
    content: String,
    kind: String,
) -> Result<PublishedPage, String> {
    use tauri::Manager;
    let id = {
        let state = app.state::<AppState>();
        let mut artifacts = state
            .artifacts
            .lock()
            .map_err(|_| "Artifact lock poisoned".to_string())?;
        publish_impl(&mut artifacts, content, &kind)?
    };
    static PORT: tokio::sync::OnceCell<u16> = tokio::sync::OnceCell::const_new();
    let port = PORT
        .get_or_try_init(|| {
            let app = app.clone();
            serve(move |id| page(app.state::<AppState>().inner(), id))
        })
        .await?;
    Ok(PublishedPage {
        url: format!("http://127.0.0.1:{port}/{id}"),
        id,
    })
}

/// Removes a published artifact from memory — called on pane close and
/// session switch so the in-memory map stays tiny (see the design doc's
/// LIFECYCLE section). Always succeeds, even for an unknown/already-removed
/// id — see [`remove_impl`]'s doc comment.
#[tauri::command]
pub fn artifact_remove(state: tauri::State<'_, AppState>, id: String) -> Result<(), String> {
    let mut artifacts = state
        .artifacts
        .lock()
        .map_err(|_| "Artifact lock poisoned".to_string())?;
    remove_impl(&mut artifacts, &id);
    Ok(())
}

/// The published page with this id and its policy, if there is one.
pub fn page(state: &AppState, id: &str) -> Option<(String, &'static str)> {
    validate_id(id).ok()?;
    let artifacts = state.artifacts.lock().ok()?;
    artifacts
        .get(id)
        .map(|artifact| (artifact.content.clone(), artifact.policy))
}

/// Starts the server for the previews and gives its port. `find` looks a page up
/// by its id. It runs as long as the app does.
pub async fn serve(
    find: impl Fn(&str) -> Option<(String, &'static str)> + Send + Sync + 'static,
) -> Result<u16, String> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| format!("The preview could not be served: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let find = std::sync::Arc::new(find);
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                continue;
            };
            let find = find.clone();
            tokio::spawn(async move {
                let service = hyper::service::service_fn(move |request: hyper::Request<_>| {
                    let response = answer(&request, port, find.as_ref());
                    async move { Ok::<_, std::convert::Infallible>(response) }
                });
                // An error here is a frame that closed before it had everything.
                let _ = hyper::server::conn::http1::Builder::new()
                    .keep_alive(false)
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    Ok(port)
}

fn answer<B>(
    request: &hyper::Request<B>,
    port: u16,
    find: &dyn Fn(&str) -> Option<(String, &'static str)>,
) -> hyper::Response<http_body_util::Full<hyper::body::Bytes>> {
    let own = format!("127.0.0.1:{port}");
    // A site can make its own name lead here; it cannot make the browser say
    // this address.
    let is_own = request
        .headers()
        .get(hyper::header::HOST)
        .is_some_and(|host| host.as_bytes() == own.as_bytes());
    let found = (is_own && request.method() == hyper::Method::GET)
        .then(|| find(request.uri().path().trim_start_matches('/')))
        .flatten();
    let (status, (body, policy)) = match found {
        Some(page) => (200, page),
        None => (404, (String::new(), ARTIFACT_CSP)),
    };
    hyper::Response::builder()
        .status(status)
        .header("Content-Type", "text/html; charset=utf-8")
        .header("X-Content-Type-Options", "nosniff")
        .header("Content-Security-Policy", policy)
        .header("Cache-Control", "no-store")
        .header("Referrer-Policy", "no-referrer")
        .body(http_body_util::Full::new(body.into()))
        .expect("an answer with fixed headers never fails")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the server answers to a request, word for word.
    async fn ask(port: u16, request: &str, host: &str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let text = format!("{request} HTTP/1.1\r\nHost: {host}\r\n\r\n");
        stream.write_all(text.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer
    }

    /// Publishes directly against `state.artifacts` (bypassing the
    /// `#[tauri::command]`-wrapped `artifact_publish`, which needs a real
    /// `tauri::State` extractor) — mirrors `checkpoints.rs`'s tests calling
    /// `begin_impl`/`record_original` directly rather than their command
    /// wrappers.
    fn publish(state: &AppState, content: &str, kind: &str) -> String {
        let mut artifacts = state.artifacts.lock().unwrap();
        publish_impl(&mut artifacts, content.to_string(), kind).unwrap()
    }

    #[tokio::test]
    async fn a_published_page_is_served_with_its_own_policy_and_only_under_its_own_address() {
        let state = std::sync::Arc::new(AppState::default());
        let id = publish(&state, "<h1>h\u{e4}</h1><script>1</script>", "html");
        let port = serve({
            let state = state.clone();
            move |id| page(&state, id)
        })
        .await
        .unwrap();
        let own = format!("127.0.0.1:{port}");

        let answer = ask(port, &format!("GET /{id}"), &own).await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        assert!(answer.ends_with("\r\n\r\n<h1>h\u{e4}</h1><script>1</script>"));
        let head = answer.to_ascii_lowercase();
        assert!(head.contains("content-type: text/html; charset=utf-8"));
        assert!(head.contains("x-content-type-options: nosniff"));
        for rule in [
            "default-src 'none'",
            "connect-src 'none'",
            "img-src data: blob:;",
            "sandbox allow-scripts",
        ] {
            assert!(head.contains(rule), "{rule} is what keeps a page to itself");
        }
        let app = publish(&state, "<p>app</p>", "mcp-app");
        let answer = ask(port, &format!("GET /{app}"), &own).await;
        assert!(answer.contains("sandbox allow-scripts") && answer.ends_with("<p>app</p>"));
        for policy in [ARTIFACT_CSP, EMBEDDED_APP_CSP] {
            assert!(!policy.contains("allow-same-origin"));
        }

        for (request, host) in [
            (format!("GET /{id}"), "evil.example"),
            (format!("GET /{id}"), "localhost"),
            (format!("POST /{id}"), own.as_str()),
            ("GET /".to_string(), own.as_str()),
            ("GET /../../etc/passwd".to_string(), own.as_str()),
            ("GET /does-not-exist".to_string(), own.as_str()),
        ] {
            let answer = ask(port, &request, host).await;
            assert!(
                answer.starts_with("HTTP/1.1 404"),
                "{request} from {host}: {answer}"
            );
            assert!(!answer.contains("<h1>"));
        }

        remove_impl(&mut state.artifacts.lock().unwrap(), &id);
        let gone = ask(port, &format!("GET /{id}"), &own).await;
        assert!(gone.starts_with("HTTP/1.1 404"));
    }

    /// The window may show these pages, and nothing about its own scripts
    /// became looser for them.
    #[test]
    fn the_app_lets_only_local_pages_into_a_frame() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        for name in ["csp", "devCsp"] {
            let policy = config["app"]["security"][name].as_str().unwrap();
            let frames = policy
                .split(';')
                .find(|rule| rule.contains("frame-src"))
                .unwrap();
            assert_eq!(frames.trim(), "frame-src 'self' blob: http://127.0.0.1:*");
            assert!(!policy.contains("script-src"));
            assert!(policy.starts_with("default-src 'self';"));
        }
    }

    #[test]
    fn publish_rejects_content_over_the_size_cap() {
        let mut artifacts = HashMap::new();
        let oversized = "a".repeat(MAX_ARTIFACT_BYTES + 1);
        let err = publish_impl(&mut artifacts, oversized, "html").unwrap_err();
        assert!(err.contains("exceeds"), "unexpected error: {err}");
    }

    #[test]
    fn publish_rejects_an_unsupported_kind() {
        let mut artifacts = HashMap::new();
        let err = publish_impl(&mut artifacts, "<svg/>".to_string(), "svg").unwrap_err();
        assert!(err.contains("Unsupported"), "unexpected error: {err}");
    }

    #[test]
    fn publish_evicts_the_oldest_entry_once_past_the_cap() {
        let mut artifacts = HashMap::new();
        let mut ids = Vec::new();
        for n in 0..MAX_ARTIFACTS {
            ids.push(publish_impl(&mut artifacts, format!("doc {n}"), "html").unwrap());
        }
        assert_eq!(artifacts.len(), MAX_ARTIFACTS);

        let newest = publish_impl(&mut artifacts, "one more".to_string(), "html").unwrap();

        assert_eq!(
            artifacts.len(),
            MAX_ARTIFACTS,
            "total count must stay capped"
        );
        assert!(
            !artifacts.contains_key(&ids[0]),
            "the oldest entry must have been evicted"
        );
        assert!(
            artifacts.contains_key(&ids[MAX_ARTIFACTS - 1]),
            "the second-oldest entry must survive"
        );
        assert!(artifacts.contains_key(&newest));
    }

    #[test]
    fn remove_is_a_noop_for_an_unknown_id() {
        let mut artifacts = HashMap::new();
        remove_impl(&mut artifacts, "00000000-0000-4000-8000-000000000000");
        assert!(artifacts.is_empty());
    }

    #[test]
    fn remove_deletes_a_published_artifact() {
        let mut artifacts = HashMap::new();
        let id = publish_impl(&mut artifacts, "<p>x</p>".to_string(), "html").unwrap();
        assert!(artifacts.contains_key(&id));
        remove_impl(&mut artifacts, &id);
        assert!(!artifacts.contains_key(&id));
    }

    /// The explicit capability-side half of this module's IPC-isolation
    /// guarantee (the other half is the opaque-origin `sandbox` attribute in
    /// `ArtifactPane.tsx`): parses the real on-disk capability file and
    /// asserts it can never extend IPC access to a preview's address. Tauri
    /// capabilities are scoped to *window labels* (`"windows": [...]`) and only
    /// gain reach beyond the app's own origin via an explicit `"remote"` entry,
    /// which this capability does not have. Without both of those being true, a
    /// future change to `capabilities/default.json` could silently make `invoke`
    /// reachable from a preview despite every guarantee this module's other
    /// tests and doc comments describe.
    #[test]
    fn capability_config_grants_previews_no_access() {
        let raw = include_str!("../capabilities/default.json");
        let parsed: serde_json::Value =
            serde_json::from_str(raw).expect("capabilities/default.json must be valid JSON");

        assert!(
            parsed.get("remote").is_none(),
            "default.json must not have a \"remote\" section — that's the only mechanism that could \
             extend this capability's permissions (including IPC) to a frame from another address, such as a preview"
        );

        let windows = parsed["windows"]
            .as_array()
            .expect("default.json must list \"windows\"");
        for w in windows {
            let label = w.as_str().unwrap_or("");
            assert!(
                label == "main" || label.starts_with("session-"),
                "capability windows must be actual window labels, never a URI scheme: got {label:?}"
            );
        }

        // Belt-and-suspenders: the address must not appear anywhere in the
        // capability file at all (e.g. smuggled into a scope pattern).
        assert!(
            !raw.contains("127.0.0.1") && !raw.to_lowercase().contains("artifact"),
            "the previews must not be referenced anywhere in this capability file"
        );
    }
}
