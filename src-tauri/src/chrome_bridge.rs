//! The agent uses the user's own Chrome, through the extension in
//! `extensions/little-monkey-chrome`.
//!
//! Chrome starts our command line program for the extension and talks with it
//! over its input and output (native messaging), so nothing listens on the
//! network. That program is the go-between: it takes what a chat turn asks for
//! out of a private directory, hands it to the extension, and writes back the
//! answer; see [`crate::helper_requests`]. A question that the user types into
//! the extension goes the other way, to the app.
//!
//! Which sites the agent may use is not decided here. The user allows each one in
//! Chrome, and Chrome itself refuses the extension every other page.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{Emitter, Manager};

use crate::helper_requests::{self, Answer};

/// Follows from `key` in the extension's manifest, wherever it is loaded from.
const EXTENSION_ID: &str = "fccicjapppnkihelajkcfkehkgdljihp";
/// The name the extension asks Chrome for.
const HOST: &str = "com.littlemonkey.browser";

/// Below the app's data directory, and the same for all profiles: there is one
/// Chrome, and it knows nothing of them.
const DIRECTORY: &str = "chrome";
/// What the user loads into Chrome.
const EXTENSION: &str = "extension";
const PROGRAM: &str = "program";
const CONNECTIONS: &str = "connections";
const QUESTIONS: &str = "questions";

/// Longer than the extension may wait for the user and for the page together.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(100);
const QUESTION_TIMEOUT: Duration = Duration::from_secs(8);
/// Chrome takes no longer message than this from us.
const MAX_TO_CHROME: usize = 1024 * 1024;
const MAX_FROM_CHROME: usize = 8 * 1024 * 1024;
const MAX_QUESTION_CHARS: usize = 20_000;

macro_rules! extension_files {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../../extensions/little-monkey-chrome/", $name)))),*]
    };
}

const FILES: &[(&str, &[u8])] = extension_files![
    "manifest.json",
    "background.js",
    "page.js",
    "popup.html",
    "popup.css",
    "popup.js",
    "icons/32.png",
    "icons/128.png",
    "_locales/de/messages.json",
    "_locales/en/messages.json",
    "_locales/es/messages.json",
    "_locales/es_419/messages.json",
    "_locales/fr/messages.json",
    "_locales/hi/messages.json",
    "_locales/id/messages.json",
    "_locales/it/messages.json",
    "_locales/ja/messages.json",
    "_locales/ko/messages.json",
    "_locales/pt_BR/messages.json",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Tabs,
    Open {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
    },
    Read {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
        #[serde(default)]
        from: u32,
    },
    Click {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
        element: u32,
    },
    Type {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
        element: u32,
        text: String,
        #[serde(default)]
        submit: bool,
    },
    Scroll {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
        #[serde(default)]
        up: bool,
    },
}

fn directory() -> Result<PathBuf, String> {
    crate::app_paths::base_data_dir()
        .map(|dir| dir.join(DIRECTORY))
        .ok_or_else(|| "Could not resolve the app data directory".to_string())
}

// ---------------------------------------------------------------- the runner

/// Whether a Chrome with the extension is there to answer.
pub fn is_connected() -> bool {
    directory().is_ok_and(|directory| connection(&directory).is_some())
}

/// Has the extension carry out `action`. Blocks until then.
pub fn request(action: &Action) -> Answer {
    request_in(&directory()?, action)
}

fn request_in(directory: &Path, action: &Action) -> Answer {
    let connection = connection(directory).ok_or(
        "Chrome is not connected. The user can open Chrome, and set the extension up under Settings → Chrome.",
    )?;
    helper_requests::request(&connection, action, ANSWER_TIMEOUT, "Chrome")
}

/// Several browsers can be connected. The one that was opened last is the one
/// that the user is most likely looking at.
fn connection(directory: &Path) -> Option<PathBuf> {
    connections(directory)
        .into_iter()
        .filter_map(|path| Some((helper_requests::helper_since(&path)?, path)))
        .max()
        .map(|(_, path)| path)
}

fn connections(directory: &Path) -> Vec<PathBuf> {
    fs::read_dir(directory.join(CONNECTIONS))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect()
}

// ------------------------------------------------------------- the go-between

/// Whether Chrome started this program, which is what it passes then.
pub fn is_started_by_chrome(first_argument: Option<&str>) -> bool {
    first_argument.is_some_and(|argument| argument.starts_with("chrome-extension://"))
}

/// Passes messages on until Chrome closes the connection.
pub fn go_between(origin: &str) -> Result<(), String> {
    if origin.trim_end_matches('/') != format!("chrome-extension://{EXTENSION_ID}") {
        return Err("Only the Little Monkey extension can use this program".to_string());
    }
    pass_on(&directory()?, std::io::stdin(), std::io::stdout())
}

fn pass_on(
    directory: &Path,
    mut input: impl Read + Send + 'static,
    output: impl Write + Send + 'static,
) -> Result<(), String> {
    for closed in connections(directory) {
        if helper_requests::helper_since(&closed).is_none() {
            let _ = fs::remove_dir_all(closed);
        }
    }
    let own = directory
        .join(CONNECTIONS)
        .join(std::process::id().to_string());
    helper_requests::open(&own)?;

    let chrome = Chrome(Arc::new(Mutex::new(output)));
    let closed = Arc::new(AtomicBool::new(false));
    std::thread::spawn({
        let (directory, own) = (directory.to_path_buf(), own.clone());
        let (chrome, closed) = (chrome.clone(), closed.clone());
        move || {
            while let Ok(Some(message)) = read_message(&mut input) {
                receive(&directory, &own, &chrome, message);
            }
            closed.store(true, Ordering::Release);
        }
    });
    // The directory goes when the user removes the extension in the settings.
    while !closed.load(Ordering::Acquire) && helper_requests::is_open(&own) {
        for (id, action) in helper_requests::take::<Value>(&own) {
            if let Err(error) = chrome.send(&json!({ "id": &id, "action": action })) {
                let _ = helper_requests::answer(&own, &id, &Err(error));
            }
        }
        std::thread::sleep(helper_requests::POLL_INTERVAL);
    }
    let _ = fs::remove_dir_all(&own);
    Ok(())
}

struct Chrome<W>(Arc<Mutex<W>>);

impl<W> Clone for Chrome<W> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<W: Write> Chrome<W> {
    fn send(&self, message: &Value) -> Result<(), String> {
        let bytes = serde_json::to_vec(message).map_err(|error| error.to_string())?;
        if bytes.len() > MAX_TO_CHROME {
            return Err("This is more than Chrome accepts at once".to_string());
        }
        let length = u32::try_from(bytes.len()).map_err(|error| error.to_string())?;
        let mut output = self
            .0
            .lock()
            .map_err(|_| "The connection to Chrome is broken".to_string())?;
        output
            .write_all(&length.to_ne_bytes())
            .and_then(|()| output.write_all(&bytes))
            .and_then(|()| output.flush())
            .map_err(|error| format!("Chrome closed the connection: {error}"))
    }
}

/// The next message, or `None` once Chrome has closed the connection.
fn read_message(input: &mut impl Read) -> Result<Option<Value>, String> {
    let mut length = [0; 4];
    if input.read_exact(&mut length).is_err() {
        return Ok(None);
    }
    let length = u32::from_ne_bytes(length) as usize;
    if length > MAX_FROM_CHROME {
        return Err("Chrome sent more than expected".to_string());
    }
    let mut bytes = vec![0; length];
    input
        .read_exact(&mut bytes)
        .map_err(|error| error.to_string())?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| error.to_string())
}

fn receive<W: Write + Send + 'static>(
    directory: &Path,
    own: &Path,
    chrome: &Chrome<W>,
    message: Value,
) {
    let id = message["id"].as_str().unwrap_or_default().to_string();
    match message["type"].as_str() {
        Some("hello") => {
            if let Some(version) = newer_version(directory, message["version"].as_str()) {
                let _ = chrome.send(&json!({ "type": "reload", "version": version }));
            }
        }
        // On its own, because the app may take a moment, and answers must not wait.
        Some("ask") => {
            let (directory, chrome) = (directory.join(QUESTIONS), chrome.clone());
            std::thread::spawn(move || {
                let mut answer = json!({ "type": "asked", "id": id });
                if let Err(error) = ask_app(&directory, message) {
                    answer["error"] = error.into();
                }
                let _ = chrome.send(&answer);
            });
        }
        _ => {
            let answer = match message.get("error").and_then(Value::as_str) {
                Some(error) => Err(error.to_string()),
                None => Ok(message["ok"].clone()),
            };
            let _ = helper_requests::answer(own, &id, &answer);
        }
    }
}

/// The version that waits on the disk, when Chrome still runs another one.
fn newer_version(directory: &Path, running: Option<&str>) -> Option<String> {
    let manifest = fs::read(directory.join(EXTENSION).join("manifest.json")).ok()?;
    let manifest: Value = serde_json::from_slice(&manifest).ok()?;
    let version = manifest["version"].as_str()?;
    (Some(version) != running).then(|| version.to_string())
}

// ------------------------------------------------------------------- the app

#[derive(Debug, Serialize, Deserialize)]
struct Page {
    url: String,
    title: String,
    /// What was marked in the page. Empty when the whole page is meant.
    selection: String,
    text: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Question {
    question: String,
    page: Page,
}

fn ask_app(directory: &Path, message: Value) -> Result<(), String> {
    let question: Question = serde_json::from_value(message).map_err(|error| error.to_string())?;
    let length = question.question.chars().count();
    if question.question.trim().is_empty() || length > MAX_QUESTION_CHARS {
        return Err("The question is empty or too long".to_string());
    }
    if helper_requests::helper_since(directory).is_none() {
        return Err("The Little Monkey window is closed".to_string());
    }
    helper_requests::request(directory, &question, QUESTION_TIMEOUT, "The app").map(|_| ())
}

/// Starts a new chat with each question from the extension, once the user has
/// set it up.
fn answer_questions(app: &tauri::AppHandle, directory: &Path) {
    static STARTED: Once = Once::new();
    let (app, directory) = (app.clone(), directory.join(QUESTIONS));
    STARTED.call_once(|| {
        std::thread::spawn(move || {
            let ended = helper_requests::serve(&directory, |question| {
                start_chat(&app, &question).map(|()| Value::Null)
            });
            if let Err(error) = ended {
                eprintln!("chrome: questions from the extension do not arrive: {error}");
            }
        });
    });
}

fn start_chat(app: &tauri::AppHandle, question: &Question) -> Result<(), String> {
    app.emit_to(
        "main",
        "m7://compose",
        json!({
            "text": question.question.trim(),
            "imageDataUrl": null,
            "source": "chrome",
            "utteranceId": null,
            "newChat": true,
            "page": question.page,
        }),
    )
    .map_err(|error| error.to_string())?;
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
    }
    Ok(())
}

/// Brings what Chrome uses up to date with this version of the app.
pub(crate) fn start(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let refreshed = directory().and_then(|directory| {
            if !directory.join(EXTENSION).is_dir() {
                return Ok(());
            }
            answer_questions(&app, &directory);
            set_up(&directory, &browsers(), &lasting_program(&directory)?)
        });
        if let Err(error) = refreshed {
            eprintln!("chrome: the extension could not be brought up to date: {error}");
        }
    });
}

// ------------------------------------------------------------ setting it up

struct Browser {
    name: &'static str,
    /// Where the browser keeps the user's profiles.
    data: PathBuf,
    /// Its place in the registry, on Windows.
    #[cfg_attr(not(windows), allow(dead_code))]
    registry: &'static str,
}

/// The browsers that this extension runs in, as far as they are installed.
fn browsers() -> Vec<Browser> {
    #[cfg(target_os = "linux")]
    let known = [
        ("Google Chrome", "google-chrome", ""),
        ("Google Chrome Beta", "google-chrome-beta", ""),
        ("Google Chrome Dev", "google-chrome-unstable", ""),
        ("Chromium", "chromium", ""),
        ("Brave", "BraveSoftware/Brave-Browser", ""),
        ("Microsoft Edge", "microsoft-edge", ""),
        ("Vivaldi", "vivaldi", ""),
    ];
    #[cfg(target_os = "macos")]
    let known = [
        ("Google Chrome", "Google/Chrome", ""),
        ("Google Chrome Beta", "Google/Chrome Beta", ""),
        ("Google Chrome Dev", "Google/Chrome Dev", ""),
        ("Google Chrome Canary", "Google/Chrome Canary", ""),
        ("Chromium", "Chromium", ""),
        ("Brave", "BraveSoftware/Brave-Browser", ""),
        ("Microsoft Edge", "Microsoft Edge", ""),
        ("Vivaldi", "Vivaldi", ""),
        ("Arc", "Arc/User Data", ""),
    ];
    #[cfg(windows)]
    let known = [
        (
            "Google Chrome",
            r"Google\Chrome\User Data",
            r"Google\Chrome",
        ),
        ("Chromium", r"Chromium\User Data", "Chromium"),
        (
            "Brave",
            r"BraveSoftware\Brave-Browser\User Data",
            r"BraveSoftware\Brave-Browser",
        ),
        (
            "Microsoft Edge",
            r"Microsoft\Edge\User Data",
            r"Microsoft\Edge",
        ),
        ("Vivaldi", r"Vivaldi\User Data", "Vivaldi"),
    ];
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let known: [(&str, &str, &str); 0] = [];

    let root = if cfg!(windows) {
        dirs::data_local_dir()
    } else {
        dirs::config_dir()
    };
    let Some(root) = root else {
        return Vec::new();
    };
    known
        .into_iter()
        .map(|(name, data, registry)| Browser {
            name,
            data: root.join(data),
            registry,
        })
        .filter(|browser| browser.data.is_dir())
        .collect()
}

fn set_up(directory: &Path, browsers: &[Browser], program: &Path) -> Result<(), String> {
    for (name, content) in FILES {
        write_if_changed(&directory.join(EXTENSION).join(name), content)?;
    }
    let host = json!({
        "name": HOST,
        "description": "Little Monkey",
        "path": program,
        "type": "stdio",
        "allowed_origins": [format!("chrome-extension://{EXTENSION_ID}/")],
    });
    let host = serde_json::to_vec_pretty(&host).map_err(|error| error.to_string())?;
    for browser in browsers {
        register(directory, browser, &host)
            .map_err(|error| format!("{} could not be set up: {error}", browser.name))?;
    }
    Ok(())
}

fn remove(directory: &Path, browsers: &[Browser]) -> Result<(), String> {
    for browser in browsers {
        unregister(browser)
            .map_err(|error| format!("{} could not be changed: {error}", browser.name))?;
    }
    // Not the questions, which the app goes on listening for until it ends.
    for part in [EXTENSION, CONNECTIONS, PROGRAM] {
        match fs::remove_dir_all(directory.join(part)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound && part != PROGRAM => {
                return Err(error.to_string());
            }
            _ => {}
        }
    }
    Ok(())
}

fn write_if_changed(path: &Path, content: &[u8]) -> Result<(), String> {
    if fs::read(path).is_ok_and(|current| current == content) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(path, content).map_err(|error| format!("{}: {error}", path.display()))
}

/// The program that Chrome starts, at a place where it is still there tomorrow
/// and where an update can replace it.
fn lasting_program(directory: &Path) -> Result<PathBuf, String> {
    let bundled = crate::cli_install::bundled_cli_path()
        .ok_or_else(|| "The command line program of this app is missing".to_string())?;
    // An AppImage is mounted somewhere else each time, and Windows does not let
    // an update replace a program that Chrome keeps running.
    if !cfg!(windows) && std::env::var_os("APPIMAGE").is_none() {
        return Ok(bundled);
    }
    copy_program(
        &bundled,
        &directory.join(PROGRAM),
        env!("CARGO_PKG_VERSION"),
    )
}

fn copy_program(bundled: &Path, programs: &Path, version: &str) -> Result<PathBuf, String> {
    let own = programs.join(version);
    let copy = own.join(bundled.file_name().unwrap_or_default());
    let size = |path: &Path| fs::metadata(path).map(|metadata| metadata.len()).ok();
    if size(&copy) != size(bundled) {
        fs::create_dir_all(&own).map_err(|error| error.to_string())?;
        fs::copy(bundled, &copy).map_err(|error| error.to_string())?;
    }
    for other in fs::read_dir(programs).into_iter().flatten().flatten() {
        if other.path() != own {
            // One that Chrome still runs goes the next time.
            let _ = fs::remove_dir_all(other.path());
        }
    }
    Ok(copy)
}

#[cfg(not(windows))]
fn host_file(browser: &Browser) -> PathBuf {
    browser
        .data
        .join("NativeMessagingHosts")
        .join(format!("{HOST}.json"))
}

#[cfg(not(windows))]
fn register(_: &Path, browser: &Browser, host: &[u8]) -> Result<(), String> {
    write_if_changed(&host_file(browser), host)
}

#[cfg(not(windows))]
fn unregister(browser: &Browser) -> Result<(), String> {
    match fs::remove_file(host_file(browser)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
        _ => Ok(()),
    }
}

#[cfg(windows)]
fn host_key(browser: &Browser) -> String {
    format!(r"Software\{}\NativeMessagingHosts\{HOST}", browser.registry)
}

#[cfg(windows)]
fn register(directory: &Path, browser: &Browser, host: &[u8]) -> Result<(), String> {
    let file = directory.join(format!("{HOST}.json"));
    write_if_changed(&file, host)?;
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .create_subkey(host_key(browser))
        .and_then(|(key, _)| key.set_value("", &file.as_os_str()))
        .map_err(|error| error.to_string())
}

#[cfg(windows)]
fn unregister(browser: &Browser) -> Result<(), String> {
    match winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).delete_subkey(host_key(browser))
    {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
        _ => Ok(()),
    }
}

#[derive(Debug, Serialize)]
pub struct ChromeExtensionView {
    /// The folder to load into Chrome, once it is set up.
    folder: Option<String>,
    browsers: Vec<&'static str>,
    connected: bool,
}

fn view(directory: &Path) -> ChromeExtensionView {
    let folder = directory.join(EXTENSION);
    ChromeExtensionView {
        folder: folder
            .is_dir()
            .then(|| folder.to_string_lossy().into_owned()),
        browsers: browsers().iter().map(|browser| browser.name).collect(),
        connected: connection(directory).is_some(),
    }
}

#[tauri::command]
pub async fn chrome_extension_view() -> Result<ChromeExtensionView, String> {
    Ok(view(&directory()?))
}

#[tauri::command]
pub async fn chrome_extension_set_up(app: tauri::AppHandle) -> Result<ChromeExtensionView, String> {
    let directory = directory()?;
    set_up(&directory, &browsers(), &lasting_program(&directory)?)?;
    answer_questions(&app, &directory);
    Ok(view(&directory))
}

#[tauri::command]
pub async fn chrome_extension_remove() -> Result<ChromeExtensionView, String> {
    let directory = directory()?;
    remove(&directory, &browsers())?;
    Ok(view(&directory))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary() -> PathBuf {
        std::env::temp_dir().join(format!("lm-chrome-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn the_extension_has_the_id_that_chrome_lets_in() {
        use base64::Engine;
        use sha2::Digest;
        let manifest: Value = serde_json::from_slice(FILES[0].1).unwrap();
        let key = base64::engine::general_purpose::STANDARD
            .decode(manifest["key"].as_str().unwrap())
            .unwrap();
        let id: String = sha2::Sha256::digest(key)[..16]
            .iter()
            .flat_map(|byte| [byte >> 4, byte & 15])
            .map(|half| char::from(b'a' + half))
            .collect();
        assert_eq!(id, EXTENSION_ID);
        assert!(is_started_by_chrome(Some("chrome-extension://abc/")));
        assert!(!is_started_by_chrome(Some("chat")) && !is_started_by_chrome(None));
        assert!(go_between("chrome-extension://abc/").is_err());
    }

    /// What the extension does, on the other end of the program's input and output.
    struct Extension {
        to_us: std::io::PipeWriter,
        from_us: std::io::PipeReader,
    }

    impl Extension {
        fn send(&mut self, message: Value) {
            let bytes = serde_json::to_vec(&message).unwrap();
            self.to_us
                .write_all(&(bytes.len() as u32).to_ne_bytes())
                .unwrap();
            self.to_us.write_all(&bytes).unwrap();
        }

        fn receive(&mut self) -> Value {
            read_message(&mut self.from_us).unwrap().unwrap()
        }
    }

    #[test]
    fn steps_questions_and_updates_find_their_way() {
        let directory = temporary();
        assert!(request_in(&directory, &Action::Tabs)
            .unwrap_err()
            .contains("not connected"));
        let left_over = directory.join(CONNECTIONS).join("1");
        fs::create_dir_all(&left_over).unwrap();
        write_if_changed(
            &directory.join(EXTENSION).join("manifest.json"),
            br#"{"version":"2.0"}"#,
        )
        .unwrap();

        let (input, to_us) = std::io::pipe().unwrap();
        let (from_us, output) = std::io::pipe().unwrap();
        let mut extension = Extension { to_us, from_us };
        let program = std::thread::spawn({
            let directory = directory.clone();
            move || pass_on(&directory, input, output)
        });

        extension.send(json!({ "type": "hello", "version": "1.0" }));
        assert_eq!(
            extension.receive(),
            json!({ "type": "reload", "version": "2.0" })
        );
        assert!(!left_over.exists());

        // A step of the agent, one that works and one that does not.
        for (answer, expected) in [
            (
                json!({ "ok": { "title": "Shop" } }),
                Ok(json!({ "title": "Shop" })),
            ),
            (
                json!({ "error": "not allowed" }),
                Err("not allowed".to_string()),
            ),
        ] {
            let asked = std::thread::spawn({
                let directory = directory.clone();
                let action = Action::Open {
                    url: "https://shop.example".to_string(),
                    tab: None,
                };
                move || request_in(&directory, &action)
            });
            let mut message = extension.receive();
            assert_eq!(
                message["action"],
                json!({ "action": "open", "url": "https://shop.example" })
            );
            let id = message["id"].take();
            let mut answer = answer;
            answer["id"] = id;
            extension.send(answer);
            assert_eq!(asked.join().unwrap(), expected);
        }

        // A question of the user, without the app and with it.
        let question = json!({
            "type": "ask", "id": "q1", "question": "How much?",
            "page": { "url": "https://shop.example", "title": "Shop", "selection": "", "text": "9" },
        });
        extension.send(question.clone());
        assert!(extension.receive()["error"]
            .as_str()
            .unwrap()
            .contains("closed"));
        let questions = directory.join(QUESTIONS);
        helper_requests::open(&questions).unwrap();
        extension.send(question);
        let asked = loop {
            if let Some((id, asked)) = helper_requests::take::<Question>(&questions).pop() {
                helper_requests::answer(&questions, &id, &Ok(Value::Null)).unwrap();
                break asked;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(
            (asked.question.as_str(), asked.page.text.as_str()),
            ("How much?", "9")
        );
        assert_eq!(extension.receive(), json!({ "type": "asked", "id": "q1" }));

        // Chrome closes.
        drop(extension);
        program.join().unwrap().unwrap();
        assert!(connections(&directory).is_empty());
        let _ = fs::remove_dir_all(&directory);
    }

    #[cfg(not(windows))]
    #[test]
    fn setting_up_touches_only_our_own_files() {
        let root = temporary();
        let (directory, data) = (root.join("app"), root.join("browser"));
        let others = data.join("NativeMessagingHosts").join("com.other.json");
        write_if_changed(&others, b"{}").unwrap();
        let browsers = [Browser {
            name: "Google Chrome",
            data,
            registry: "",
        }];
        set_up(&directory, &browsers, Path::new("/opt/monkey-cli")).unwrap();

        let host: Value =
            serde_json::from_slice(&fs::read(host_file(&browsers[0])).unwrap()).unwrap();
        assert_eq!(host["path"], "/opt/monkey-cli");
        assert_eq!(
            host["allowed_origins"],
            json!([format!("chrome-extension://{EXTENSION_ID}/")])
        );
        for (name, content) in FILES {
            assert_eq!(
                &fs::read(directory.join(EXTENSION).join(name)).unwrap(),
                content
            );
        }

        remove(&directory, &browsers).unwrap();
        remove(&directory, &browsers).unwrap();
        assert!(!host_file(&browsers[0]).exists() && !directory.join(EXTENSION).exists());
        assert!(others.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn only_the_program_of_this_version_is_kept() {
        let root = temporary();
        let (bundled, programs) = (root.join("monkey-cli"), root.join("programs"));
        write_if_changed(&bundled, b"one").unwrap();
        let old = copy_program(&bundled, &programs, "1.0").unwrap();
        write_if_changed(&bundled, b"three").unwrap();
        let new = copy_program(&bundled, &programs, "1.1").unwrap();
        assert_eq!(fs::read(&new).unwrap(), b"three");
        assert!(!old.exists());
        let _ = fs::remove_dir_all(&root);
    }
}
