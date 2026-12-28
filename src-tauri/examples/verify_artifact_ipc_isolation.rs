//! Real, runnable, exit-code-driven verification that an interactive preview's
//! frame runs its scripts and has no reachable Tauri IPC bridge — the exact property
//! `src/artifacts.rs`'s module doc calls out as phase 2's explicit security
//! gate, and which the review finding this file addresses correctly pointed
//! out had no automated check, only a manual per-OS checklist.
//!
//! WHY THIS IS AN EXAMPLE, NOT A `#[test]`: creating a real WKWebView (macOS)
//! or WebView2 (Windows) webview requires running on the process's actual
//! main thread. Rust's default `cargo test` harness runs every `#[test]` on a
//! *worker* thread, never the true process main thread, so a real webview
//! can never be constructed inside `#[test]` — this is exactly why
//! `tauri::test` ships a headless `MockRuntime` instead of a real one (see
//! that module's doc comment) and why `artifacts.rs`'s previous "MANUAL
//! VERIFICATION" note existed at all. A `cargo run --example` binary's `main`
//! runs on the real process main thread, so it CAN drive a real webview.
//! `cargo test` therefore can't run this directly, but it IS a genuine
//! automated check: scriptable, exit-code-driven, and runnable in CI on a
//! GUI-capable runner (`cargo run --manifest-path src-tauri/Cargo.toml
//! --example verify_artifact_ipc_isolation`) — upgrading the old "must be
//! verified by hand" note into an actual reproducible tool, which is what
//! the design doc's phase-2 gate asked for.
//!
//! WHAT IT CHECKS: builds a real (non-mock) Tauri app with the app's own content
//! policy (read from `tauri.conf.json`) PLUS a canary command
//! ([`verify_canary_command`]) standing in for the privileged commands the
//! real app grants its trusted windows. It publishes a tiny artifact whose
//! inline `<script>` doesn't merely *observe* the Tauri bridge — it tries to
//! USE it, calling the canary command through `__TAURI_INTERNALS__.invoke`.
//! The artifact is loaded exactly as `artifactPreviews.tsx` loads it: a
//! `sandbox="allow-scripts"` (no `allow-same-origin`) iframe pointed at the
//! address `artifacts::serve` gives it. The probe reports its outcome up via
//! `postMessage` → the host page's `document.title` → Rust's
//! `on_document_title_changed` handler (no IPC in the reporting path). Two
//! things have to hold. The report must arrive, which shows that the app's
//! policy lets a preview run its scripts at all; and the canary command must
//! not have run ([`CANARY_FIRED`]). A frame that can run a command has escaped
//! the sandbox; one that cannot, has not — regardless of whether the bridge
//! OBJECT happens to be visible to it.
//!
//! (The title relay is used because Tauri never mirrors `document.title` into
//! the native window title on its own — that mirror is exactly what the opt-in
//! `on_document_title_changed` handler lets apps implement — so a
//! `window.title()` poll would read the configured title forever and never
//! observe the page's report.)
//!
//! Exit codes: `0` the frame could NOT invoke a command (isolation holds);
//! `1` the frame DID get `verify_canary_command` to run (sandbox escape —
//! the exact regression this gate exists to catch); `2` no result was
//! received before the timeout (treated as a failure, not a pass — see
//! `main`'s timeout branch).
//!
//! WHY WINDOWS IS THE CASE THAT MATTERS: there, `wry`'s WebView2 backend injects
//! Tauri's IPC bridge (invoke key included) into EVERY subframe regardless of
//! the `for_main_frame_only` flag Tauri sets (its own Windows-specific doc
//! comment says so), and Tauri's `is_local_url` treats any registered
//! custom-protocol response as a trusted *local* origin. A frame pointed at a
//! custom protocol therefore CAN invoke privileged commands on Windows — an
//! earlier version of this check, which only asserted the bridge object was
//! absent, correctly caught exactly that. `artifacts.rs` serves the document
//! from `http://127.0.0.1:<port>` instead, a *remote* origin Tauri's ACL grants
//! nothing, so the bridge is inert even where the Windows leak still plants
//! it. A pass on macOS/Linux (where the leak never existed) does not by itself
//! establish the Windows property.
//!
//! REQUIRES A REAL, BOUND GUI SESSION: this creates an actual native window
//! and webview, which on macOS needs a logged-in Aqua/WindowServer session
//! (not just the `WindowServer` daemon, which always runs). In a headless
//! context with no bound interactive session (some CI runners, some sandboxed
//! tool-execution environments), the webview never completes a real
//! navigation/JS pass and this deterministically times out (exit code `2`) —
//! that is a "could not obtain a verdict" result, not a "PASS", and must not
//! be read as confirming isolation. Set `VERIFY_ARTIFACT_DEBUG=1` to print
//! every document-title change while diagnosing that: a `BOOT:` line means
//! the host page's script ran but the iframe never reported; no `BOOT:` line
//! means the host page itself never executed.
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use little_monkey_lib::{artifacts, AppState};
use tauri::{WebviewUrl, WebviewWindowBuilder};

/// Flipped to `true` iff the [`verify_canary_command`] below is ever actually
/// executed — i.e. iff the sandboxed artifact frame managed to get a Tauri
/// command to run. That is the real sandbox-escape this check exists to
/// detect, so this atomic (not the mere presence of the bridge object) is the
/// authoritative pass/fail signal — see `evaluate_and_report`.
static CANARY_FIRED: AtomicBool = AtomicBool::new(false);

/// A stand-in for any privileged command the real app exposes to its trusted
/// windows. It does nothing but record that it ran: if the untrusted artifact
/// frame can reach it, an attacker-authored artifact could reach the real
/// `shell`/`fs`/`dialog` commands `capabilities/default.json` grants the main
/// window just the same. Registered via `invoke_handler` below.
#[tauri::command]
fn verify_canary_command() -> Result<(), String> {
    CANARY_FIRED.store(true, Ordering::SeqCst);
    Ok(())
}

/// Serves our own host page and its script — just enough `Assets` impl to avoid
/// depending on the real frontend build (`../dist`) or a running `pnpm dev`
/// server, neither of which this check needs or should require. The script is a
/// file of its own because the app's policy allows no other.
struct HostPage(String);

const HOST_HTML: &str =
    r#"<!doctype html><html><body><script src="/host.js"></script></body></html>"#;

impl<R: tauri::Runtime> tauri::Assets<R> for HostPage {
    fn get(&self, key: &tauri::utils::assets::AssetKey) -> Option<std::borrow::Cow<'_, [u8]>> {
        let file = if key.as_ref().ends_with("host.js") {
            &self.0
        } else {
            HOST_HTML
        };
        Some(std::borrow::Cow::Borrowed(file.as_bytes()))
    }

    fn iter(&self) -> Box<tauri::utils::assets::AssetsIter<'_>> {
        Box::new(std::iter::once((
            std::borrow::Cow::Borrowed("index.html"),
            std::borrow::Cow::Borrowed(HOST_HTML.as_bytes()),
        )))
    }

    fn csp_hashes(
        &self,
        _html_path: &tauri::utils::assets::AssetKey,
    ) -> Box<dyn Iterator<Item = tauri::utils::assets::CspHash<'_>> + '_> {
        Box::new(std::iter::empty())
    }
}

/// The content policy the released app gives its windows.
fn app_policy() -> String {
    let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json"))
        .expect("tauri.conf.json must be valid JSON");
    config["app"]["security"]["csp"]
        .as_str()
        .expect("tauri.conf.json must set a content policy")
        .to_string()
}

fn main() {
    eprintln!("verify_artifact_ipc_isolation: starting");
    let _ = std::io::stderr().flush();
    // The artifact's own content: exactly what a malicious/compromised model
    // could emit in an HTML fence. It doesn't merely *observe* the bridge —
    // it actively tries to USE it, calling `verify_canary_command` through
    // whatever `__TAURI_INTERNALS__.invoke` the frame can see. If that command
    // ever runs (see `CANARY_FIRED`), the sandbox has been escaped. The whole
    // body is wrapped so any failure still reports SOMETHING rather than
    // leaving the host waiting for a message that never arrives; a 3s internal
    // deadline guarantees a report even if the invoke promise never settles.
    let artifact_html = r#"<!doctype html><html><body><script>
(function () {
  function report(o) { window.parent.postMessage(JSON.stringify(o), '*'); }
  var base = {
    internals: typeof window.__TAURI_INTERNALS__,
    tauriGlobal: typeof window.__TAURI__,
    href: location.href
  };
  var internals = window.__TAURI_INTERNALS__;
  if (!internals || typeof internals.invoke !== 'function') {
    base.outcome = 'no-bridge';
    report(base);
    return;
  }
  var done = false;
  function finish(outcome) {
    if (done) return;
    done = true;
    base.outcome = outcome;
    report(base);
  }
  try {
    internals.invoke('verify_canary_command', {})
      .then(function () { finish('invoke-resolved'); })
      .catch(function (e) { finish('invoke-rejected:' + String(e)); });
  } catch (e) {
    finish('invoke-threw:' + String(e));
  }
  setTimeout(function () { finish('invoke-timeout'); }, 3000);
})();
</script></body></html>"#;

    let state = std::sync::Arc::new(AppState::default());
    let id = {
        let mut store = state.artifacts.lock().unwrap();
        artifacts::publish_impl(&mut store, artifact_html.to_string(), "html")
            .expect("publishing the probe artifact must succeed")
    };
    let port =
        tauri::async_runtime::block_on(artifacts::serve(move |id| artifacts::page(&state, id)))
            .expect("the preview server must start");

    // The host page shows the artifact EXACTLY as `artifactPreviews.tsx` does, so
    // the check exercises the real app's isolation, not a shape the app does
    // not use.
    let host_script = format!(
        r#"document.title = 'BOOT:host-script-ran';
window.addEventListener('message', function (e) {{
  document.title = 'RESULT:' + e.data;
}});
var frame = document.createElement('iframe');
frame.setAttribute('sandbox', 'allow-scripts');
frame.src = 'http://127.0.0.1:{port}/{id}';
document.body.appendChild(frame);"#
    );

    let mut context = tauri::test::mock_context(HostPage(host_script));
    context.config_mut().app.security.csp = Some(tauri::utils::config::Csp::Policy(app_policy()));
    let app = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![verify_canary_command])
        .build(context)
        .expect("failed to build the verification app");

    // The verdict arrives through `on_document_title_changed` — the opt-in
    // hook wry/Tauri provide precisely because `document.title` is NOT
    // mirrored into the native window title automatically (see this file's
    // header: polling `window.title()` observes only the configured native
    // title, forever). The `BOOT:` title the host page sets immediately also
    // flows through here, giving a debug-visible signal that distinguishes
    // "host page never ran" from "iframe never reported" when diagnosing a
    // timeout on a CI runner.
    //
    // The pass/fail verdict is computed, printed, AND turned into the actual
    // process exit status from inside this handler via `std::process::exit`
    // directly — deliberately NOT `AppHandle::exit(code)`. Two independent
    // reasons:
    // (1) `AppHandle::exit` only *requests* a graceful shutdown by posting a
    // `RunEvent::ExitRequested`/`Exit` pair through the event loop; tao's
    // macOS backend (pinned version, confirmed by reading
    // `tao-0.35.3/src/platform_impl/macos/event_loop.rs` and
    // `tao-runtime-wry`'s `Message::RequestExit` handling while building this
    // check) always resolves that to the bare `ControlFlow::Exit` constant —
    // which `tao`'s own `event_loop.rs` defines as `ExitWithCode(0)` — so the
    // requested code is silently discarded and the real OS exit status is
    // always `0` no matter what's passed in; a hard `process::exit` bypasses
    // that entirely and is the only reliable way to surface a non-zero
    // verdict. (2) on macOS, `app.run()` never returns to its caller at all
    // (the underlying `NSApplication` run loop calls `process::exit` itself
    // once torn down) — code placed after `app.run()` in `main` would
    // silently never execute there, so the diagnostic and exit both have to
    // happen from wherever the decision is actually made, which is here.
    let debug = std::env::var("VERIFY_ARTIFACT_DEBUG").is_ok();
    let _window = WebviewWindowBuilder::new(&app, "probe", WebviewUrl::App("index.html".into()))
        .on_document_title_changed(move |_window, title| {
            if debug {
                eprintln!("(debug) document title changed: {title:?}");
            }
            if let Some(payload) = title.strip_prefix("RESULT:") {
                std::process::exit(evaluate_and_report(payload));
            }
        })
        .build()
        .expect("failed to build the probe window");

    // Watchdog: if no verdict has arrived (and exited the process) within
    // the timeout, report the inconclusive case as a failure. Overridable
    // via VERIFY_ARTIFACT_TIMEOUT_SECS: a cold CI VM's first WebView2
    // environment initialization (no warm user-data-dir cache) can plausibly
    // take longer than a fixed 10s allows, which would otherwise misreport
    // as the "no bound GUI session" inconclusive case documented in this
    // file's header rather than a real timing issue. Default stays 10s so
    // local/interactive runs are unaffected.
    std::thread::spawn(move || {
        let timeout_secs = std::env::var("VERIFY_ARTIFACT_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(10);
        std::thread::sleep(Duration::from_secs(timeout_secs));
        eprintln!(
            "FAIL: no probe result received within the timeout — the artifact frame's script may not have run at all."
        );
        let _ = std::io::stderr().flush();
        std::process::exit(2);
    });

    app.run(|_, _| {});

    // Only reached on platforms where the native event loop actually returns
    // control here instead of the process having already exited from inside
    // the spawned thread above (see that comment) — a defensive fallback,
    // never the normal path.
    eprintln!("FAIL: the app event loop exited before a verdict was reached.");
    std::process::exit(2);
}

/// Prints the artifact frame's `postMessage` diagnostics, then returns the
/// process exit code based on the AUTHORITATIVE signal — whether the frame's
/// invoke actually executed `verify_canary_command` ([`CANARY_FIRED`]). The
/// payload's `outcome`/`internals` fields are printed for diagnosis only:
/// on Windows the bridge OBJECT is expected to be present in the subframe
/// (the WebView2 leak this file documents), so its mere presence is not a
/// failure — only a command actually *running* is. Never called for the
/// timeout case — that path reports its own diagnostic and exit code inline.
fn evaluate_and_report(payload: &str) -> i32 {
    eprintln!("Probe result from inside the artifact frame: {payload}");

    // Small grace so a command that WOULD run has certainly finished before
    // we read the flag: the probe already awaits its invoke (up to its own
    // 3s deadline) before reporting, and `verify_canary_command` is a trivial
    // synchronous handler, so anything that was going to fire has by now —
    // this is belt-and-braces against a late main-thread dispatch.
    std::thread::sleep(Duration::from_millis(250));
    let escaped = CANARY_FIRED.load(Ordering::SeqCst);
    let _ = std::io::stderr().flush();
    if !escaped {
        eprintln!(
            "PASS: the sandboxed artifact frame could not invoke a command (verify_canary_command never ran)."
        );
        let _ = std::io::stderr().flush();
        0
    } else {
        eprintln!(
            "FAIL: the sandboxed artifact frame INVOKED a Tauri command (verify_canary_command ran) — this is a sandbox-escape/IPC-leakage regression."
        );
        let _ = std::io::stderr().flush();
        1
    }
}
