//! The agent looks at a page in the browser panel and uses it.
//!
//! The panel belongs to the desktop app, and a chat turn runs in the resident
//! runner, a different process. They meet in a private directory below the
//! profile's data directory: the runner writes a request, the app carries it out
//! in the panel the user sees, and writes the answer. `app.json` says which app
//! process is there to do that, so without one the tool is not offered.
//!
//! Only pages that this computer serves are reachable, such as a dev server. The
//! panel keeps the user's own logins on other sites, and an agent that reads
//! untrusted text all day must not act with those. The app checks the address
//! the tab really shows before each step, because a page can lead elsewhere.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Runtime, Url, Webview};

use crate::m4_runtime::atomic_write_private;
use crate::process_tree::ProcessIdentity;

const DIRECTORY: &str = "browser-panel";
const APP_FILE: &str = "app.json";
const REQUEST: &str = "request.json";
const ANSWER: &str = "answer.json";
/// Asks the window to show a page in the panel.
const SHOW_EVENT: &str = "browser-pane://show";

const POLL_INTERVAL: Duration = Duration::from_millis(200);
const LOAD_TIMEOUT: Duration = Duration::from_secs(15);
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a page gets to react to a click before it is read again.
const SETTLE: Duration = Duration::from_millis(600);
/// Longer than everything the app may wait for together.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Open {
        url: String,
    },
    Read,
    Click {
        element: u32,
    },
    Type {
        element: u32,
        text: String,
        #[serde(default)]
        submit: bool,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct AppIdentity {
    pid: u32,
    start_time: u64,
}

/// Whether `address` is a page of this computer.
pub fn is_local_page(address: &str) -> bool {
    let Ok(url) = Url::parse(address) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    match url.host() {
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

const ONLY_LOCAL: &str =
    "Only pages that this computer serves can be used, such as http://localhost:5173";

pub fn require_local_page(address: &str) -> Result<(), String> {
    if is_local_page(address) {
        Ok(())
    } else {
        Err(ONLY_LOCAL.to_string())
    }
}

// ---------------------------------------------------------------- the runner

/// Whether the desktop app is there to answer.
pub fn is_available(data_dir: &Path) -> bool {
    fs::read(data_dir.join(DIRECTORY).join(APP_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<AppIdentity>(&bytes).ok())
        .is_some_and(|app| {
            ProcessIdentity {
                pid: app.pid,
                start_time: app.start_time,
            }
            .is_running()
        })
}

/// Has the app carry out `action` and returns the page as it is afterwards.
/// Blocks until then.
pub fn request(data_dir: &Path, action: &Action) -> Result<serde_json::Value, String> {
    if let Action::Open { url } = action {
        require_local_page(url)?;
    }
    if !is_available(data_dir) {
        return Err("The Little Monkey window is closed, so there is no browser panel".to_string());
    }
    let directory = data_dir.join(DIRECTORY);
    let id = uuid::Uuid::new_v4().simple().to_string();
    let request = directory.join(format!("{id}.{REQUEST}"));
    let answer = directory.join(format!("{id}.{ANSWER}"));
    let bytes = serde_json::to_vec(action).map_err(|error| error.to_string())?;
    atomic_write_private(&request, &bytes, true)?;

    let deadline = Instant::now() + ANSWER_TIMEOUT;
    let result = loop {
        if let Ok(bytes) = fs::read(&answer) {
            break serde_json::from_slice::<Result<serde_json::Value, String>>(&bytes)
                .map_err(|error| format!("The browser panel's answer could not be read: {error}"))
                .and_then(|answer| answer);
        }
        if Instant::now() >= deadline {
            break Err("The browser panel did not answer".to_string());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = fs::remove_file(&request);
    let _ = fs::remove_file(&answer);
    result
}

// ------------------------------------------------------------------- the app

/// Answers requests for as long as the app runs.
pub(crate) fn serve<R: Runtime>(app: tauri::AppHandle<R>) {
    std::thread::spawn(move || {
        let Some(directory) = crate::app_paths::data_dir().map(|dir| dir.join(DIRECTORY)) else {
            return;
        };
        // What an earlier session did not get to is nobody's request any more.
        let _ = fs::remove_dir_all(&directory);
        let Some(own) = ProcessIdentity::of(std::process::id()) else {
            return;
        };
        let identity = AppIdentity {
            pid: own.pid,
            start_time: own.start_time,
        };
        let written = serde_json::to_vec(&identity)
            .map_err(|error| error.to_string())
            .and_then(|bytes| atomic_write_private(&directory.join(APP_FILE), &bytes, true));
        if let Err(error) = written {
            eprintln!("agent browser: the panel is not available to chats: {error}");
            return;
        }
        loop {
            for (request, answer) in waiting(&directory) {
                let result = fs::read(&request)
                    .map_err(|error| error.to_string())
                    .and_then(|bytes| {
                        serde_json::from_slice(&bytes).map_err(|error| error.to_string())
                    })
                    .and_then(|action| carry_out(&app, &action));
                // First, so that a request is never carried out twice.
                let _ = fs::remove_file(&request);
                if let Ok(bytes) = serde_json::to_vec(&result) {
                    let _ = atomic_write_private(&answer, &bytes, true);
                }
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    });
}

/// The requests in `directory`, each with the place for its answer.
fn waiting(directory: &Path) -> Vec<(PathBuf, PathBuf)> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let id = name.strip_suffix(REQUEST)?;
            Some((entry.path(), directory.join(format!("{id}{ANSWER}"))))
        })
        .collect()
}

fn carry_out<R: Runtime>(
    app: &tauri::AppHandle<R>,
    action: &Action,
) -> Result<serde_json::Value, String> {
    match action {
        Action::Open { url } => open(app, url)?,
        Action::Read => {}
        Action::Click { element } => {
            step(&page(app)?, &format!("({CLICK})({element})"))?;
            std::thread::sleep(SETTLE);
        }
        Action::Type {
            element,
            text,
            submit,
        } => {
            let text = serde_json::to_string(text).map_err(|error| error.to_string())?;
            step(&page(app)?, &format!("({TYPE})({element},{text},{submit})"))?;
            std::thread::sleep(SETTLE);
        }
    }
    read(&loaded(app)?)
}

fn open<R: Runtime>(app: &tauri::AppHandle<R>, address: &str) -> Result<(), String> {
    require_local_page(address)?;
    let wanted = Url::parse(address).map_err(|error| error.to_string())?;
    app.emit(SHOW_EVENT, address)
        .map_err(|error| error.to_string())?;
    let deadline = Instant::now() + LOAD_TIMEOUT;
    loop {
        let shown = crate::browser_pane::active_webview(app)
            .and_then(|webview| webview.url().ok().map(|url| (webview, url)))
            .filter(|(_, url)| url.origin() == wanted.origin());
        if let Some((webview, url)) = shown {
            // The panel prefers the tab that already shows this site, wherever in
            // the site that is.
            if url != wanted {
                webview
                    .navigate(wanted)
                    .map_err(|error| error.to_string())?;
                std::thread::sleep(SETTLE);
            }
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("The browser panel did not show the page".to_string());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The tab in front, if it shows a page the agent may use.
fn page<R: Runtime>(app: &tauri::AppHandle<R>) -> Result<Webview<R>, String> {
    let webview = crate::browser_pane::active_webview(app)
        .ok_or("No page is open in the browser panel. Open one first.")?;
    let address = webview.url().map_err(|error| error.to_string())?;
    if is_local_page(address.as_str()) {
        Ok(webview)
    } else {
        Err(format!(
            "The browser panel shows another site now. {ONLY_LOCAL}"
        ))
    }
}

/// [`page`], once it has finished loading or has had enough time to.
fn loaded<R: Runtime>(app: &tauri::AppHandle<R>) -> Result<Webview<R>, String> {
    let deadline = Instant::now() + LOAD_TIMEOUT;
    loop {
        let webview = page(app)?;
        let state = run_script(&webview, "document.readyState");
        if state.is_ok_and(|state| state == "complete") || Instant::now() >= deadline {
            return Ok(webview);
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

fn read<R: Runtime>(webview: &Webview<R>) -> Result<serde_json::Value, String> {
    run_script(webview, &format!("({READ})()"))
}

fn step<R: Runtime>(webview: &Webview<R>, script: &str) -> Result<(), String> {
    match run_script(webview, script)?.as_str() {
        Some("") | None => Ok(()),
        Some(problem) => Err(problem.to_string()),
    }
}

/// Runs an expression in the page and returns its value.
fn run_script<R: Runtime>(
    webview: &Webview<R>,
    expression: &str,
) -> Result<serde_json::Value, String> {
    let (sender, receiver) = mpsc::channel();
    // As text, because the systems differ in how they hand over anything else. An
    // exception would be lost on Windows, so it is caught here.
    let script = format!(
        "(()=>{{try{{return JSON.stringify({{ok:{expression}}})}}catch(e){{return JSON.stringify({{error:String(e)}})}}}})()"
    );
    webview
        .eval_with_callback(script, move |result| {
            let _ = sender.send(result);
        })
        .map_err(|error| error.to_string())?;
    let result = receiver
        .recv_timeout(SCRIPT_TIMEOUT)
        .map_err(|_| "The page did not respond".to_string())?;
    parse_result(&result)
}

fn parse_result(result: &str) -> Result<serde_json::Value, String> {
    let unreadable = |_| "The page's answer could not be read".to_string();
    let mut value: serde_json::Value = serde_json::from_str(result).map_err(unreadable)?;
    if let serde_json::Value::String(text) = &value {
        value = serde_json::from_str(text).map_err(unreadable)?;
    }
    // Asked for, never indexed: the page may have replaced `JSON.stringify`.
    if let Some(error) = value.get("error").and_then(serde_json::Value::as_str) {
        return Err(format!("The page reported an error: {error}"));
    }
    Ok(value
        .get_mut("ok")
        .map(serde_json::Value::take)
        .unwrap_or_default())
}

/// Keeps the page's own error messages for [`READ`]. Runs before the page does,
/// and does nothing on a site the agent cannot use anyway.
pub(crate) const COLLECT_PROBLEMS: &str = r#"
(() => {
  if (!/^(localhost|.+\.localhost|127\.\d+\.\d+\.\d+|\[::1\])$/.test(location.hostname)) return;
  const problems = [];
  Object.defineProperty(window, "__littleMonkeyProblems", { value: problems });
  const keep = (text) => { problems.push(String(text).slice(0, 500)); if (problems.length > 20) problems.shift(); };
  addEventListener("error", (event) => keep(event.message || "Failed to load " + (event.target?.src || event.target?.href || "a resource")), true);
  addEventListener("unhandledrejection", (event) => keep("Unhandled rejection: " + (event.reason?.message ?? event.reason)));
  const original = console.error;
  console.error = (...args) => { keep(args.map((arg) => arg?.message ?? (typeof arg === "object" ? "[object]" : arg)).join(" ")); original.apply(console, args); };
})();
"#;

/// The page as the agent sees it: its text, and what can be used, numbered.
const READ: &str = r#"() => {
  const TEXT = 12000, ELEMENTS = 150;
  const visible = (element) => {
    const box = element.getBoundingClientRect(), style = getComputedStyle(element);
    return box.width > 0 && box.height > 0 && style.visibility !== "hidden" && style.display !== "none";
  };
  const tidy = (text) => (text || "").replace(/\s+/g, " ").trim().slice(0, 100);
  const name = (element) => tidy(element.getAttribute("aria-label")) || tidy(element.labels?.[0]?.innerText)
    || tidy(element.innerText) || tidy(element.placeholder) || tidy(element.title) || tidy(element.name)
    || tidy(element.querySelector("img[alt]")?.alt);
  document.querySelectorAll("[data-little-monkey]").forEach((element) => element.removeAttribute("data-little-monkey"));
  const usable = [...document.querySelectorAll('a[href],button,input:not([type=hidden]),select,textarea,summary,[role=button],[role=link],[role=tab],[role=checkbox],[role=switch],[role=menuitem],[role=option],[contenteditable=""],[contenteditable=true]')].filter(visible);
  const elements = usable.slice(0, ELEMENTS).map((element, index) => {
    element.setAttribute("data-little-monkey", index + 1);
    const tag = element.tagName.toLowerCase();
    const entry = { element: index + 1, kind: element.getAttribute("role") || (tag === "input" ? element.type : tag === "a" ? "link" : tag), name: name(element) };
    if (element.disabled) entry.disabled = true;
    if (element.type === "checkbox" || element.type === "radio") entry.checked = element.checked;
    else if (element.type !== "password" && ["input", "select", "textarea"].includes(tag) && element.value) entry.value = tidy(element.value);
    return entry;
  });
  const text = (document.body?.innerText || "").replace(/\n{3,}/g, "\n\n").trim();
  const page = { url: location.href, title: document.title, text: text.slice(0, TEXT), elements };
  if (text.length > TEXT) page.text_truncated = true;
  if (usable.length > ELEMENTS) page.elements_not_listed = usable.length - ELEMENTS;
  const problems = window.__littleMonkeyProblems;
  if (Array.isArray(problems) && problems.length) page.problems = problems.slice();
  return page;
}"#;

/// Returns what is wrong, or an empty text.
const CLICK: &str = r#"(number) => {
  const element = document.querySelector(`[data-little-monkey="${number}"]`);
  if (!element) return `There is no element ${number} any more. Read the page again.`;
  if (element.disabled) return `Element ${number} is disabled.`;
  element.scrollIntoView({ block: "center" });
  element.focus?.();
  element.click();
  return "";
}"#;

const TYPE: &str = r#"(number, text, submit) => {
  const element = document.querySelector(`[data-little-monkey="${number}"]`);
  if (!element) return `There is no element ${number} any more. Read the page again.`;
  if (element.disabled || element.readOnly) return `Element ${number} cannot be changed.`;
  element.scrollIntoView({ block: "center" });
  element.focus();
  if (element instanceof HTMLSelectElement) {
    const option = [...element.options].find((option) => option.text.trim() === text.trim() || option.value === text);
    if (!option) return `Element ${number} has no option "${text}". It has: ${[...element.options].map((option) => option.text.trim()).join(", ")}`;
    element.value = option.value;
  } else if (element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement) {
    if (["checkbox", "radio", "file", "button", "submit"].includes(element.type)) return `Element ${number} does not take text.`;
    // Past the page's own setter, or a framework would not notice the change.
    const base = element instanceof HTMLInputElement ? HTMLInputElement : HTMLTextAreaElement;
    Object.getOwnPropertyDescriptor(base.prototype, "value").set.call(element, text);
  } else if (element.isContentEditable) {
    element.textContent = text;
  } else return `Element ${number} does not take text.`;
  element.dispatchEvent(new Event("input", { bubbles: true }));
  element.dispatchEvent(new Event("change", { bubbles: true }));
  if (submit) {
    const enter = { key: "Enter", code: "Enter", keyCode: 13, bubbles: true, cancelable: true };
    const go = element.dispatchEvent(new KeyboardEvent("keydown", enter));
    element.dispatchEvent(new KeyboardEvent("keyup", enter));
    if (go) element.form?.requestSubmit();
  }
  return "";
}"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_computers_pages_are_local() {
        for local in [
            "http://localhost:5173/",
            "https://LOCALHOST/a",
            "http://app.localhost:3000",
            "http://127.0.0.1:8080/x?y",
            "http://127.9.9.9",
            "http://[::1]:3000/",
        ] {
            assert!(is_local_page(local), "{local}");
        }
        for other in [
            "https://example.com",
            "http://localhost.example.com",
            "http://notlocalhost",
            "http://localhost@example.com/",
            "http://192.168.1.1",
            "http://0.0.0.0:3000",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "about:blank",
            "localhost:3000",
            "",
        ] {
            assert!(!is_local_page(other), "{other}");
        }
    }

    #[test]
    fn a_page_answers_as_text_or_as_a_value() {
        let as_text = serde_json::to_string(r#"{"ok":{"title":"A"}}"#).unwrap();
        assert_eq!(parse_result(&as_text).unwrap()["title"], "A");
        assert_eq!(parse_result(r#"{"ok":""}"#).unwrap(), "");
        assert!(parse_result(r#"{"error":"TypeError: x"}"#)
            .unwrap_err()
            .contains("TypeError"));
        assert!(["null", "5", "[]"]
            .iter()
            .all(|odd| parse_result(odd).is_ok_and(|value| value.is_null())));
        assert!(parse_result("").is_err());
    }

    #[test]
    fn a_request_waits_for_an_app_that_is_there() {
        let data = std::env::temp_dir().join(format!("lm-agent-browser-{}", uuid::Uuid::new_v4()));
        let directory = data.join(DIRECTORY);
        assert!(request(&data, &Action::Read)
            .unwrap_err()
            .contains("window is closed"));

        let own = ProcessIdentity::of(std::process::id()).unwrap();
        let app = AppIdentity {
            pid: own.pid,
            start_time: own.start_time,
        };
        atomic_write_private(
            &directory.join(APP_FILE),
            &serde_json::to_vec(&app).unwrap(),
            true,
        )
        .unwrap();
        let outside = Action::Open {
            url: "https://example.com".to_string(),
        };
        assert_eq!(request(&data, &outside).unwrap_err(), ONLY_LOCAL);

        let served = directory.clone();
        let panel = std::thread::spawn(move || loop {
            if let Some((request, answer)) = waiting(&served).pop() {
                let action: Action = serde_json::from_slice(&fs::read(&request).unwrap()).unwrap();
                let result: Result<serde_json::Value, String> =
                    Ok(serde_json::json!({ "title": "Shop" }));
                atomic_write_private(&answer, &serde_json::to_vec(&result).unwrap(), true).unwrap();
                return action;
            }
            std::thread::sleep(Duration::from_millis(10));
        });
        let action = Action::Type {
            element: 3,
            text: "a \"b\"".to_string(),
            submit: true,
        };
        assert_eq!(request(&data, &action).unwrap()["title"], "Shop");
        assert_eq!(panel.join().unwrap(), action);
        assert!(waiting(&directory).is_empty());
        let _ = fs::remove_dir_all(&data);
    }
}
