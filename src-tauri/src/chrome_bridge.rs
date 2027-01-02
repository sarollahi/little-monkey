//! The agent uses the user's own browser, Chrome or another, through the extension in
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
//!
//! Pictures of a page, and a mouse and keyboard like the user's, need Chrome's
//! `debugger` permission. With it that is no longer so: the extension has to keep
//! to the allowed sites itself. Chrome has no way to ask for it later, so it is in
//! the manifest only while the user wants it, and the extension reloads for it.

use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{Emitter, Manager};

use crate::chrome_approvals::{self, Pairing, SignedAnswer};
use crate::helper_requests::{self, Answer};
use crate::m4_runtime::atomic_write_private;

/// The ID from the Chrome Web Store. It follows from `key` in the extension's
/// manifest, so a copy that is loaded from a folder has it too.
const EXTENSION_ID: &str = "fmoedbhkgjpkiooempmnehmeibafimno";
/// The same extension from Opera's store, which signs it with a key of its own.
const OPERA_STORE_ID: &str = "kokjfkpbmicpnbobanjgdibbjljncgka";
/// The name the extension asks Chrome for.
const HOST: &str = "com.littlemonkey.browser";

/// Below the app's data directory, and the same for all profiles: there is one
/// Chrome, and it knows nothing of them.
const DIRECTORY: &str = "chrome";
/// What the user loads into Chrome.
const EXTENSION: &str = "extension";
const PROGRAM: &str = "program";
const CONNECTIONS: &str = "connections";
/// The same for Firefox, with a manifest of its own.
const FIREFOX: &str = "firefox";
const MANIFEST: &str = "manifest.json";
const FIREFOX_MANIFEST: &str = "manifest.firefox.json";
/// The id that the extension gives itself in Firefox.
const FIREFOX_ID: &str = "browser@little-monkey";
/// Safari finds its extension in the app itself, where a small part of ours
/// (`src-tauri/safari`) starts this program. The folder only says that the user
/// has set it up.
const SAFARI: &str = "safari";
const SAFARI_ID: &str = "com.littlemonkey.app.safari";
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const SAFARI_PART: &str = "PlugIns/LittleMonkeySafari.appex";
const QUESTIONS: &str = "questions";
/// Where a browser looks for the programs that its extensions may start.
const HOSTS_FOLDER: &str = "NativeMessagingHosts";
/// The chats that are shown beside a page, while any is.
const PANELS: &str = "panels.json";
/// There while the user wants the extension to have `debugger`. In the directory
/// of a connection: while the extension at its end has it.
const CONTROL: &str = "control";
const CONTROL_PERMISSION: &str = "debugger";

/// Longer than the extension may wait for the user and for the page together, see
/// `ALLOW_TIMEOUT` and `LOAD_TIMEOUT` in background.js.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(160);
const QUESTION_TIMEOUT: Duration = Duration::from_secs(8);
/// Chrome takes no longer message than this from us.
const MAX_TO_CHROME: usize = 1024 * 1024;
const MAX_FROM_CHROME: usize = 8 * 1024 * 1024;
/// A part of a file, before base64 makes it a third longer. A multiple of three,
/// so that the parts can be put together as they are.
const FILE_PART: usize = 600 * 1024;
/// All files of one step together.
pub const MAX_UPLOAD: u64 = 10 * 1024 * 1024;
/// A file that a page hands over. The extension knows it as well, see save.js.
const MAX_SAVE: u64 = 25 * 1024 * 1024;
const MAX_QUESTION_CHARS: usize = 20_000;
pub const NOT_CONNECTED: &str = "No browser is connected, so you cannot see what the user has open there. Tell them to open the browser that has the Little Monkey extension, or to add the extension under Settings → Browser extension, and then to write to you again. An extension that was loaded by hand into Firefox is gone once Firefox was closed. The browser panel is another browser and shows none of those pages.";
/// How often a running extension is compared with the one on the disk.
const LOOK_AGAIN: Duration = Duration::from_secs(2);

macro_rules! extension_files {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../../extensions/little-monkey-chrome/", $name)))),*]
    };
}

const FILES: &[(&str, &[u8])] = extension_files![
    "manifest.json",
    "manifest.firefox.json",
    "background.js",
    "tab-session.js",
    "last-chat.js",
    "model-choice.js",
    "approval.js",
    "tools.js",
    "tools.firefox.js",
    "open-panel.js",
    "open-panel.firefox.js",
    "control.js",
    "inspect.js",
    "page.js",
    "picture.js",
    "save.js",
    "markdown.js",
    "panel.html",
    "panel.css",
    "panel.js",
    "recorder.js",
    "workflow.js",
    "popup.html",
    "popup.css",
    "popup.js",
    "safari.js",
    "site.js",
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        element: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        x: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        y: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        how: Option<How>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seen: Option<Seen>,
    },
    /// Without an element: where the cursor is.
    Type {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        element: Option<u32>,
        text: String,
        #[serde(default)]
        submit: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seen: Option<Seen>,
    },
    Scroll {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
        #[serde(default)]
        up: bool,
    },
    /// Puts files into a page. [`upload`] brings them along.
    Upload {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
        element: u32,
        files: Vec<FileNote>,
    },
    /// Like [`Action::Read`], with a picture of the part in view.
    Look {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
    },
    /// Hands over a file that the page links to. [`take_file`] has its content.
    Download {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        element: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
    },
    /// The same with a picture of the part in view.
    Screenshot {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
    },
    /// Says what a step would meet, so that the user can be asked about that.
    Target {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        element: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        x: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        y: Option<u32>,
    },
    /// What the page reported.
    Console {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<String>,
    },
    /// What the page loaded, or the answer to one of those requests.
    Network {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<u32>,
        #[serde(default)]
        from: u32,
    },
    Hover {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        element: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        x: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        y: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seen: Option<Seen>,
    },
    Drag {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
        from: Place,
        to: Place,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seen: Option<Seen>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seen_to: Option<Seen>,
    },
    Press {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u32>,
        key: String,
        times: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seen: Option<Seen>,
    },
}

/// What a page says about a file that it hands over.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct HandedFile {
    /// The name of its [`waiting_file`].
    file: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
}

/// What a page learns about a file, and where its content waits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileNote {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    /// The name of its [`waiting_file`].
    pub file: String,
    /// What the user is told: where it is in the project, and how large.
    #[serde(skip)]
    pub shown: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Double,
    Right,
}

/// A numbered element, or a point in the last picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<u32>,
}

/// What was there when the user was asked. The extension does nothing when it
/// meets something else.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    pub kind: String,
    pub name: String,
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

/// Whether the user has set the extension up, for any browser.
pub fn is_set_up() -> bool {
    directory().is_ok_and(|directory| is_set_up_in(&directory))
}

fn is_set_up_in(directory: &Path) -> bool {
    [EXTENSION, FIREFOX, SAFARI]
        .iter()
        .any(|folder| directory.join(folder).is_dir())
}

/// Whether that Chrome can take pictures, and has a mouse and keyboard for us.
pub fn has_control() -> bool {
    directory().is_ok_and(|directory| {
        connection(&directory).is_some_and(|connection| connection.join(CONTROL).is_file())
    })
}

/// What a chat beside a page is connected to. It says where a step goes and
/// allows nothing: the extension has its own note of the tabs, and asks its
/// browser about their sites. It comes from the panel and never from the model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserScope {
    pub id: String,
    /// The first of its tabs.
    pub tab: u32,
}

/// What a chat's file says. It stays until the next turn after the user has
/// disconnected, because a turn that is still running must not get to all the
/// other tabs then.
#[derive(Serialize, Deserialize)]
struct Binding {
    #[serde(flatten)]
    scope: BrowserScope,
    #[serde(default)]
    ended: bool,
}

/// How a chat is connected when a turn begins.
#[derive(Debug, PartialEq, Eq)]
pub enum ChatTab {
    None,
    Connected(BrowserScope),
    /// It was, until the user disconnected it or closed the tab or the browser.
    Ended,
}

/// The extension says it too, see `GONE` in tab-session.js.
const SESSION_GONE: &str = "Browser session disconnected";

fn binding_path(directory: &Path, chat: &str) -> PathBuf {
    use sha2::Digest;
    let key = sha2::Sha256::digest(chat.as_bytes());
    directory.join(format!("chat-{key:x}.json"))
}

fn binding(directory: &Path, chat: &str) -> Result<Option<Binding>, String> {
    match fs::read(binding_path(directory, chat)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn bind(directory: &Path, chat: &str, scope: BrowserScope, ended: bool) -> Result<(), String> {
    let bytes =
        serde_json::to_vec(&Binding { scope, ended }).map_err(|error| error.to_string())?;
    atomic_write_private(&binding_path(directory, chat), &bytes, true)
}

/// The file in the directory of a connection that says that its browser has the
/// session.
fn session_file(session: &str) -> Result<String, String> {
    let id = uuid::Uuid::parse_str(session).map_err(|_| "This is not a browser session")?;
    Ok(format!("session-{id}"))
}

/// The browser that a chat is connected to. With several open, that need not be
/// the one that was opened last.
fn owner(directory: &Path, scope: &BrowserScope) -> Result<PathBuf, String> {
    let name = session_file(&scope.id)?;
    connections(directory)
        .into_iter()
        .filter(|path| path.join(&name).is_file())
        .filter_map(|path| Some((helper_requests::helper_since(&path)?, path)))
        .max()
        .map(|(_, path)| path)
        .ok_or_else(|| SESSION_GONE.to_string())
}

/// How long a browser gets to come back. Its extension starts anew now and then,
/// and the program at its end with it.
const COMES_BACK: Duration = Duration::from_secs(8);

fn owner_soon(directory: &Path, scope: &BrowserScope, within: Duration) -> Result<PathBuf, String> {
    let until = Instant::now() + within;
    loop {
        let found = owner(directory, scope);
        if found.is_ok() || Instant::now() >= until {
            return found;
        }
        std::thread::sleep(helper_requests::POLL_INTERVAL);
    }
}

/// Connects a chat with the tab that the user chose in the panel.
#[tauri::command]
pub async fn chrome_bind_chat(chat: String, scope: BrowserScope) -> Result<(), String> {
    let directory = directory()?;
    owner(&directory, &scope)?;
    bind(&directory, &chat, scope, false)
}

/// The user has disconnected the tab.
#[tauri::command]
pub async fn chrome_unbind_chat(chat: String) -> Result<(), String> {
    let directory = directory()?;
    match binding(&directory, &chat)? {
        Some(found) => bind(&directory, &chat, found.scope, true),
        None => Ok(()),
    }
}

/// How `chat` is connected, asked once when a turn begins. After the end of a
/// connection it is a chat like any other again. Blocks until the browser has
/// answered.
pub fn begin_turn(chat: &str) -> Result<ChatTab, String> {
    begin_turn_in(&directory()?, chat, COMES_BACK, |scope| {
        scoped_request(scope, &Action::Tabs, &[])
    })
}

fn begin_turn_in(
    directory: &Path,
    chat: &str,
    comes_back: Duration,
    ask: impl FnOnce(&BrowserScope) -> Answer,
) -> Result<ChatTab, String> {
    let Some(Binding { mut scope, ended }) = binding(directory, chat)? else {
        return Ok(ChatTab::None);
    };
    if !ended && owner_soon(directory, &scope, comes_back).is_ok() {
        match ask(&scope) {
            Err(error) if error.starts_with(SESSION_GONE) => {}
            answer => {
                // The first one may have been closed, with others still there.
                let tabs = answer.ok().and_then(|answer| {
                    let tabs = answer["tabs"].as_array()?.iter();
                    let tabs = tabs.filter_map(|tab| u32::try_from(tab["tab"].as_u64()?).ok());
                    Some(tabs.collect::<Vec<_>>())
                });
                if let Some([first, ..]) = tabs.as_deref().filter(|tabs| !tabs.contains(&scope.tab)) {
                    scope.tab = *first;
                    bind(directory, chat, scope.clone(), false)?;
                }
                return Ok(ChatTab::Connected(scope));
            }
        }
    }
    fs::remove_file(binding_path(directory, chat)).map_err(|error| error.to_string())?;
    Ok(ChatTab::Ended)
}

/// The tab that a step of `chat` belongs to, or none when it may use any.
pub fn chat_scope(chat: &str) -> Result<Option<BrowserScope>, String> {
    match binding(&directory()?, chat)? {
        Some(Binding { ended: true, .. }) => Err(SESSION_GONE.to_string()),
        found => Ok(found.map(|found| found.scope)),
    }
}

/// [`has_control`] of the browser that a chat is connected to.
pub fn scoped_control(scope: &BrowserScope) -> bool {
    directory()
        .and_then(|directory| owner(&directory, scope))
        .is_ok_and(|connection| connection.join(CONTROL).is_file())
}

/// [`request`] or [`upload`] in the tab that a chat is connected to.
pub fn scoped_request(scope: &BrowserScope, action: &Action, contents: &[Vec<u8>]) -> Answer {
    let connection = owner_soon(&directory()?, scope, COMES_BACK)?;
    let mut step = serde_json::to_value(action).map_err(|error| error.to_string())?;
    step["scope"] = json!(scope);
    let send = || helper_requests::request(&connection, &step, ANSWER_TIMEOUT, "The browser");
    if matches!(action, Action::Upload { .. }) {
        with_files(&connection, action, contents, send)
    } else {
        send()
    }
}

/// Notes of chats that nobody has gone on with for long.
fn forget_old_bindings(directory: &Path) {
    const KEPT: Duration = Duration::from_secs(7 * 24 * 60 * 60);
    for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let old = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > KEPT));
        if old && name.to_string_lossy().starts_with("chat-") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Has the extension carry out `action`. Blocks until then.
pub fn request(action: &Action) -> Answer {
    request_in(&directory()?, action)
}

/// Has the extension put `contents` into a page. `action` is an
/// [`Action::Upload`] with a note for each of them. Blocks until then.
pub fn upload(action: &Action, contents: &[Vec<u8>]) -> Answer {
    upload_in(&directory()?, action, contents)
}

fn upload_in(directory: &Path, action: &Action, contents: &[Vec<u8>]) -> Answer {
    let connection = connection(directory).ok_or(NOT_CONNECTED)?;
    with_files(&connection, action, contents, || {
        helper_requests::request(&connection, action, ANSWER_TIMEOUT, "The browser")
    })
}

fn with_files(
    connection: &Path,
    action: &Action,
    contents: &[Vec<u8>],
    send: impl FnOnce() -> Answer,
) -> Answer {
    let Action::Upload { files, .. } = action else {
        return Err("This step has no files".to_string());
    };
    let waiting: Vec<PathBuf> = files
        .iter()
        .filter_map(|note| waiting_file(connection, &note.file))
        .collect();
    let put = waiting
        .iter()
        .zip(contents)
        .try_for_each(|(path, content)| atomic_write_private(path, content, false));
    let answer = put.and_then(|()| send());
    for path in waiting {
        let _ = fs::remove_file(path);
    }
    answer
}

/// The content of a file that a page has handed over. It is there once.
pub fn take_file(note: &HandedFile) -> Result<Vec<u8>, String> {
    take_file_in(&directory()?, note)
}

fn take_file_in(directory: &Path, note: &HandedFile) -> Result<Vec<u8>, String> {
    connections(directory)
        .iter()
        .filter_map(|connection| waiting_file(connection, &note.file))
        .find(|path| path.is_file())
        .ok_or("The file did not arrive. Try again.".to_string())
        .and_then(|path| {
            let content = fs::read(&path).map_err(|error| error.to_string());
            let _ = fs::remove_file(path);
            content
        })
}

/// Puts one more part of a file to the others.
fn keep_part(own: &Path, message: &Value) -> Result<(), String> {
    use base64::Engine;

    let file = message["file"].as_str().unwrap_or_default();
    let path = waiting_file(own, file).ok_or("This is not the name of a file")?;
    let part = base64::engine::general_purpose::STANDARD
        .decode(message["data"].as_str().unwrap_or_default())
        .map_err(|error| error.to_string())?;
    let there = fs::metadata(&path).map_or(0, |metadata| metadata.len());
    if there + part.len() as u64 > MAX_SAVE {
        let _ = fs::remove_file(path);
        return Err("The file is too large".to_string());
    }
    // The directory is the user's alone, and the file goes with the connection.
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(&part))
        .map_err(|error| error.to_string())
}

/// Where the content of a file is while it is on its way to or from the browser.
fn waiting_file(connection: &Path, file: &str) -> Option<PathBuf> {
    let plain = !file.is_empty() && file.chars().all(|letter| letter.is_ascii_alphanumeric());
    plain.then(|| connection.join(format!("{file}.file")))
}

fn request_in(directory: &Path, action: &Action) -> Answer {
    let connection = connection(directory).ok_or(NOT_CONNECTED)?;
    helper_requests::request(&connection, action, ANSWER_TIMEOUT, "The browser")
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

/// Whether a browser started this program. Chrome passes the extension then, as
/// our part in Safari does, and Firefox the file that names this program, and the
/// extension after it.
pub fn is_started_by_browser(arguments: &[String]) -> bool {
    arguments.first().is_some_and(|first| {
        first.starts_with("chrome-extension://")
            || first.starts_with("safari-web-extension://")
            || first.ends_with(".json") && first.contains(HOST) && arguments.len() > 1
    })
}

/// What a browser of the Chrome family calls our extension, by where it is from.
/// Opera looks for this program where Chrome does, too, so each gets them all.
fn chromium_origins() -> [String; 2] {
    [EXTENSION_ID, OPERA_STORE_ID].map(|id| format!("chrome-extension://{id}/"))
}

/// The folder of the extension that started this program.
fn started_for(arguments: &[String]) -> Option<&'static str> {
    let first = arguments.first()?;
    let origin = format!("{}/", first.trim_end_matches('/'));
    if chromium_origins().contains(&origin) {
        return Some(EXTENSION);
    }
    if *first == format!("safari-web-extension://{SAFARI_ID}") {
        return Some(SAFARI);
    }
    let firefox = is_started_by_browser(arguments) && arguments.get(1)? == FIREFOX_ID;
    firefox.then_some(FIREFOX)
}

/// Passes messages on until the browser closes the connection.
pub fn go_between(arguments: &[String]) -> Result<(), String> {
    let folder =
        started_for(arguments).ok_or("Only the Little Monkey extension can use this program")?;
    let directory = directory()?;
    // Our part in Safari comes with the app, whether the user set it up or not.
    if folder == SAFARI && !directory.join(folder).is_dir() {
        return Err("The extension has not been set up in Little Monkey".to_string());
    }
    pass_on(&directory, folder, std::io::stdin(), std::io::stdout())
}

/// `folder` is where the app keeps the extension for this browser.
fn pass_on(
    directory: &Path,
    folder: &str,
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
    let running = Arc::new(Mutex::new(None));
    std::thread::spawn({
        let (directory, own) = (directory.to_path_buf(), own.clone());
        let (chrome, closed) = (chrome.clone(), closed.clone());
        let running = running.clone();
        move || {
            let mut panels = BTreeSet::new();
            while let Ok(Some(message)) = read_message(&mut input) {
                if message["type"] == "hello" {
                    let control = message["control"] == true;
                    if control {
                        let _ = fs::write(own.join(CONTROL), []);
                    }
                    let version = message["version"].as_str().unwrap_or_default();
                    if let Ok(mut running) = running.lock() {
                        *running = Some(edition(version, control));
                    }
                    continue;
                }
                // Those from before the extension or this program started anew.
                if message["type"] == "sessions" {
                    for id in message["ids"].as_array().into_iter().flatten() {
                        let _ = keep_session(&own, id.as_str().unwrap_or_default());
                    }
                    continue;
                }
                if let (Some("panel"), Some(panel)) =
                    (message["type"].as_str(), message["panel"].as_str())
                {
                    if message["op"] == "close" {
                        panels.remove(panel);
                    } else {
                        panels.insert(panel.to_string());
                    }
                }
                receive(&directory, &own, &chrome, message);
            }
            // The browser is gone, and its panels had no time to say so.
            for panel in panels {
                let close = json!({ "type": "panel", "panel": panel, "op": "close" });
                let _ = ask_app(&directory.join(QUESTIONS), close);
            }
            closed.store(true, Ordering::Release);
        }
    });
    let mut looked: Option<Instant> = None;
    let mut shown = None;
    // The directory goes when the user removes the extension in the settings.
    while !closed.load(Ordering::Acquire) && helper_requests::is_open(&own) {
        let running = running.lock().ok().and_then(|running| running.clone());
        let due = looked.is_none_or(|at| at.elapsed() >= LOOK_AGAIN);
        if let Some(running) = running.filter(|_| due) {
            looked = Some(Instant::now());
            // The extension reloads once for each, so it may hear of it again.
            if let Some(version) = other_edition(&directory.join(folder), &running) {
                let _ = chrome.send(&json!({ "type": "reload", "version": version }));
            }
        }
        let panels = changed(&directory.join(PANELS));
        if panels != shown {
            // Without the file, no panel shows a chat.
            let views = fs::read(directory.join(PANELS))
                .ok()
                .and_then(|views| serde_json::from_slice(&views).ok())
                .unwrap_or_else(|| json!({}));
            let _ = chrome.send(&json!({ "type": "panels", "views": views }));
            shown = panels;
        }
        for (id, action) in helper_requests::take::<Value>(&own) {
            let sent = send_files(&own, &chrome, &action)
                .and_then(|()| chrome.send(&json!({ "id": &id, "action": action })));
            if let Err(error) = sent {
                let _ = helper_requests::answer(&own, &id, &Err(error));
            }
        }
        std::thread::sleep(helper_requests::POLL_INTERVAL);
    }
    let _ = fs::remove_dir_all(&own);
    Ok(())
}

/// Tells one state of a file from another. It is replaced as a whole.
fn changed(path: &Path) -> Option<(SystemTime, u64)> {
    let metadata = fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

/// Sends the files of a step ahead of it, in parts that Chrome accepts.
fn send_files<W: Write>(own: &Path, chrome: &Chrome<W>, action: &Value) -> Result<(), String> {
    use base64::Engine;

    let files = action["files"].as_array().map(Vec::as_slice);
    for note in files.unwrap_or_default() {
        let file = note["file"].as_str().unwrap_or_default();
        let path = waiting_file(own, file).ok_or("This is not the name of a file")?;
        let content = fs::read(&path).map_err(|error| error.to_string())?;
        let _ = fs::remove_file(&path);
        // An empty file has a part too, or it would seem lost.
        for start in (0..content.len().max(1)).step_by(FILE_PART) {
            let part = &content[start..content.len().min(start + FILE_PART)];
            let data = base64::engine::general_purpose::STANDARD.encode(part);
            chrome.send(&json!({ "type": "file", "file": file, "data": data }))?;
        }
    }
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
            .map_err(|_| "The connection to the browser is broken".to_string())?;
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
        // On its own, because the app may take a moment, and answers must not wait.
        Some("ask" | "panel" | "pair" | "answer") => {
            let session = message["scope"]["id"].as_str();
            if let Err(error) = session.map_or(Ok(()), |id| keep_session(own, id)) {
                let _ = chrome.send(&json!({ "type": "asked", "id": id, "error": error }));
                return;
            }
            let (directory, chrome) = (directory.join(QUESTIONS), chrome.clone());
            std::thread::spawn(move || {
                let mut answer = json!({ "type": "asked", "id": id });
                if let Err(error) = ask_app(&directory, message) {
                    answer["error"] = error.into();
                }
                let _ = chrome.send(&answer);
            });
        }
        // They come in order, and the answer that names the file after them.
        Some("part") => {
            if let Err(error) = keep_part(own, &message) {
                eprintln!("chrome: a part of a file was refused: {error}");
            }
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

/// Notes that the browser at this end has the session.
fn keep_session(own: &Path, session: &str) -> Result<(), String> {
    fs::write(own.join(session_file(session)?), []).map_err(|error| error.to_string())
}

/// The extension that waits on the disk, when Chrome still runs another one.
fn other_edition(extension: &Path, running: &str) -> Option<String> {
    let manifest = fs::read(extension.join(MANIFEST)).ok()?;
    let manifest: Value = serde_json::from_slice(&manifest).ok()?;
    let control = manifest["permissions"]
        .as_array()
        .is_some_and(|all| all.iter().any(|one| one == CONTROL_PERMISSION));
    let there = edition(manifest["version"].as_str()?, control);
    (there != running).then_some(there)
}

/// The same version with and without the permission are two.
fn edition(version: &str, control: bool) -> String {
    format!("{version}{}", if control { " with control" } else { "" })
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PanelOp {
    Open,
    Close,
    Send,
    Stop,
    Show,
    /// The user disconnected the tab.
    Detach,
    /// The user chose another model, or how long it may think.
    Model,
    Effort,
    /// The user recorded steps, for the app to keep as a recipe.
    Workflow,
}

/// See `browserPanel.ts`.
#[derive(Debug, Serialize, Deserialize)]
struct PanelStep {
    panel: String,
    op: PanelOp,
    #[serde(default)]
    scope: Option<BrowserScope>,
    #[serde(default)]
    chat: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    page: Option<Page>,
    #[serde(default)]
    choice: Option<String>,
    /// JSON, as the browser has signed it.
    #[serde(default)]
    workflow: Option<String>,
    #[serde(default)]
    signature: Option<String>,
    /// Whether a paired browser signed `workflow`. Only set in here.
    #[serde(default, skip_deserializing)]
    trusted: bool,
}

/// What the user does in the extension.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum FromUser {
    /// In the popup: a question for a new chat.
    Ask(Question),
    /// In the panel beside a page, which shows a chat.
    Panel(PanelStep),
    /// In the panel, to answer the agent's questions there: see
    /// [`crate::chrome_approvals`].
    Pair(Pairing),
    Answer(SignedAnswer),
}

fn ask_app(directory: &Path, message: Value) -> Result<(), String> {
    let question: FromUser = serde_json::from_value(message).map_err(|error| error.to_string())?;
    let text = match &question {
        FromUser::Ask(question) => Some(&question.question),
        FromUser::Panel(step) if step.op == PanelOp::Send => {
            Some(step.text.as_ref().ok_or("There is no text to send")?)
        }
        FromUser::Panel(_) | FromUser::Pair(_) | FromUser::Answer(_) => None,
    };
    if text.is_some_and(|text| text.trim().is_empty() || text.chars().count() > MAX_QUESTION_CHARS)
    {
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
                match question {
                    FromUser::Ask(question) => start_chat(&app, &question),
                    FromUser::Panel(step) => follow_panel(&app, step),
                    FromUser::Pair(pairing) => chrome_approvals::pair(&pairing),
                    FromUser::Answer(answer) => chrome_approvals::answer(&app, &answer),
                }
                .map(|()| Value::Null)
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
    bring_to_front(app);
    Ok(())
}

fn follow_panel(app: &tauri::AppHandle, mut step: PanelStep) -> Result<(), String> {
    if let (Some(workflow), Some(signature)) = (&step.workflow, &step.signature) {
        step.trusted = chrome_approvals::is_own_workflow(workflow, signature)?;
    }
    app.emit_to("main", "chrome://panel", &step)
        .map_err(|error| error.to_string())?;
    if step.op == PanelOp::Show {
        bring_to_front(app);
    }
    Ok(())
}

fn bring_to_front(app: &tauri::AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
    }
}

fn show_panels(directory: &Path, views: &Value) -> Result<(), String> {
    let path = directory.join(PANELS);
    if views.as_object().is_none_or(serde_json::Map::is_empty) {
        return match fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        };
    }
    let views = serde_json::to_vec(views).map_err(|error| error.to_string())?;
    // With room for what goes around it.
    if views.len() > MAX_TO_CHROME - 1024 {
        return Err("This is more than Chrome accepts at once".to_string());
    }
    atomic_write_private(&path, &views, true)
}

/// `views`: what each open panel shows, by the panel's id.
#[tauri::command]
pub async fn chrome_panels_show(views: Value) -> Result<(), String> {
    show_panels(&directory()?, &views)
}

/// Brings what Chrome uses up to date with this version of the app.
pub(crate) fn start(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let refreshed = directory().and_then(|directory| {
            if !is_set_up_in(&directory) {
                return Ok(());
            }
            // From before this start: nobody follows those chats any more.
            show_panels(&directory, &Value::Null)?;
            forget_old_bindings(&directory);
            answer_questions(&app, &directory);
            set_up_all(&directory)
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
    /// The folders where it looks for this program, elsewhere.
    #[cfg_attr(windows, allow(dead_code))]
    hosts: Vec<PathBuf>,
    /// Firefox, which takes manifests of its own.
    firefox: bool,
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
        ("Opera", "opera", ""),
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
        ("Opera", "com.operasoftware.Opera", ""),
        ("Opera GX", "com.operasoftware.OperaGX", ""),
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
        // Opera has no place of its own; see `looks_where_chrome_does`.
        ("Opera", r"Opera Software\Opera Stable", r"Google\Chrome"),
        (
            "Opera GX",
            r"Opera Software\Opera GX Stable",
            r"Google\Chrome",
        ),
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
        .map(|(name, data, registry)| {
            // On Windows, Opera's profiles are among those that roam.
            let root = match dirs::data_dir() {
                Some(roaming) if cfg!(windows) && looks_where_chrome_does(name) => roaming,
                _ => root.clone(),
            };
            let data = root.join(data);
            Browser {
                name,
                hosts: hosts_folders(name, &data),
                data,
                registry,
                firefox: false,
            }
        })
        .chain(firefox())
        .filter(|browser| is_installed(&browser.data))
        .collect()
}

fn hosts_folders(name: &str, data: &Path) -> Vec<PathBuf> {
    let mut folders = vec![data.join(HOSTS_FOLDER)];
    // On Linux, Opera names a folder that only an administrator can write to,
    // but takes its own as well.
    if cfg!(target_os = "macos") && looks_where_chrome_does(name) {
        folders.push(
            data.with_file_name("Google")
                .join("Chrome")
                .join(HOSTS_FOLDER),
        );
    }
    folders
}

fn firefox() -> Option<Browser> {
    let (data, hosts) = if cfg!(target_os = "linux") {
        // Profiles of a newer Firefox are in the second place, and it still
        // looks for programs in the first.
        let old = dirs::home_dir()?.join(".mozilla");
        let new = dirs::config_dir()?.join("mozilla").join("firefox");
        let data = [old.join("firefox"), new]
            .into_iter()
            .find(|data| data.is_dir())?;
        (data, old.join("native-messaging-hosts"))
    } else if cfg!(windows) {
        (
            dirs::data_dir()?.join("Mozilla").join("Firefox"),
            PathBuf::new(),
        )
    } else {
        let root = dirs::data_dir()?;
        (
            root.join("Firefox"),
            root.join("Mozilla").join(HOSTS_FOLDER),
        )
    };
    Some(Browser {
        name: "Firefox",
        data,
        registry: "Mozilla",
        hosts: vec![hosts],
        firefox: true,
    })
}

/// Opera reads the files that are meant for Google Chrome, says
/// <https://help.opera.com/en/extensions/message-passing/>.
fn looks_where_chrome_does(name: &str) -> bool {
    name.starts_with("Opera")
}

/// Whether a browser has been here. Programs like this one leave their file
/// in the folders of browsers that are not installed, too.
fn is_installed(data: &Path) -> bool {
    fs::read_dir(data).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|entry| entry.file_name() != HOSTS_FOLDER)
    })
}

/// Whether this app has its part in Safari: not in a development run.
fn is_in_safari() -> bool {
    #[cfg(target_os = "macos")]
    return std::env::current_exe().is_ok_and(|program| {
        // …/Little Monkey.app/Contents/MacOS/little-monkey
        let contents = program.parent().and_then(Path::parent);
        contents.is_some_and(|contents| contents.join(SAFARI_PART).is_dir())
    });
    #[cfg(not(target_os = "macos"))]
    false
}

fn set_up_all(directory: &Path) -> Result<(), String> {
    if is_in_safari() {
        fs::create_dir_all(directory.join(SAFARI)).map_err(|error| error.to_string())?;
    }
    set_up(directory, &browsers(), &lasting_program(directory)?)
}

/// Opens Safari's settings at our extension. Only the user can turn it on there.
#[cfg(target_os = "macos")]
fn show_in_safari() -> Result<(), String> {
    use objc2::runtime::AnyClass;
    use objc2_foundation::{NSBundle, NSError, NSString};

    const NOT_THERE: &str = "This Mac has no Safari that takes extensions";
    let framework = NSString::from_str("/System/Library/Frameworks/SafariServices.framework");
    let framework = NSBundle::bundleWithPath(&framework).ok_or(NOT_THERE)?;
    // Safe: a framework of the system, which has no code of ours to run.
    if !unsafe { framework.load() } {
        return Err(NOT_THERE.to_string());
    }
    let safari = AnyClass::get(c"SFSafariApplication").ok_or(NOT_THERE)?;
    let (answer, answered) = std::sync::mpsc::channel();
    let done = block2::RcBlock::new(move |error: *mut NSError| {
        // Safe: nothing, or an error that lives as long as this call.
        let error = unsafe { error.as_ref() };
        let _ = answer.send(error.map(|error| error.localizedDescription().to_string()));
    });
    let extension = NSString::from_str(SAFARI_ID);
    // Safe: the method takes a string and a block with one error, and returns
    // nothing. It copies the block.
    let () = unsafe {
        objc2::msg_send![
            safari,
            showPreferencesForExtensionWithIdentifier: &*extension,
            completionHandler: &*done
        ]
    };
    match answered.recv_timeout(Duration::from_secs(10)) {
        Ok(None) => Ok(()),
        Ok(Some(error)) => Err(error),
        Err(_) => Err("Safari did not answer".to_string()),
    }
}

#[cfg(not(target_os = "macos"))]
fn show_in_safari() -> Result<(), String> {
    Err("Safari is only on a Mac".to_string())
}

fn set_up(directory: &Path, browsers: &[Browser], program: &Path) -> Result<(), String> {
    for (folder, manifest, firefox) in [
        (EXTENSION, MANIFEST, false),
        (FIREFOX, FIREFOX_MANIFEST, true),
    ] {
        let folder = directory.join(folder);
        if folder.is_dir() || browsers.iter().any(|browser| browser.firefox == firefox) {
            let control = !firefox && directory.join(CONTROL).is_file();
            write_extension(&folder, manifest, control)?;
        }
    }
    for browser in browsers {
        let mut host = json!({
            "name": HOST,
            "description": "Little Monkey",
            "path": program,
            "type": "stdio",
        });
        if browser.firefox {
            host["allowed_extensions"] = json!([FIREFOX_ID]);
        } else {
            host["allowed_origins"] = json!(chromium_origins());
        }
        let host = serde_json::to_vec_pretty(&host).map_err(|error| error.to_string())?;
        register(directory, browser, &host)
            .map_err(|error| format!("{} could not be set up: {error}", browser.name))?;
    }
    Ok(())
}

/// Writes the extension with the manifest of this name.
fn write_extension(folder: &Path, manifest: &str, control: bool) -> Result<(), String> {
    let firefox = manifest == FIREFOX_MANIFEST;
    let mut last = Vec::new();
    for &(name, content) in FILES {
        let destination = match name {
            _ if name == manifest => {
                last = content.to_vec();
                continue;
            }
            MANIFEST | FIREFOX_MANIFEST => continue,
            "tools.firefox.js" if firefox => "tools.js",
            "open-panel.firefox.js" if firefox => "open-panel.js",
            "tools.firefox.js" | "open-panel.firefox.js" => continue,
            "tools.js" | "open-panel.js" if firefox => continue,
            "control.js" | "inspect.js" if firefox => {
                // Older versions wrote these Chrome-only scripts to both folders.
                if let Err(error) = fs::remove_file(folder.join(name)) {
                    if error.kind() != std::io::ErrorKind::NotFound {
                        return Err(error.to_string());
                    }
                }
                continue;
            }
            _ => name,
        };
        write_if_changed(&folder.join(destination), content)?;
    }
    if control {
        last = with_control(&last)?;
    }
    // Once this is there, a running extension reloads.
    write_if_changed(&folder.join(MANIFEST), &last)
}

fn with_control(manifest: &[u8]) -> Result<Vec<u8>, String> {
    let mut manifest: Value =
        serde_json::from_slice(manifest).map_err(|error| error.to_string())?;
    manifest["permissions"]
        .as_array_mut()
        .ok_or("The extension's manifest has no permissions")?
        .push(CONTROL_PERMISSION.into());
    serde_json::to_vec_pretty(&manifest).map_err(|error| error.to_string())
}

fn want_control(directory: &Path, on: bool) -> Result<(), String> {
    let note = directory.join(CONTROL);
    if on {
        return write_if_changed(&note, b"");
    }
    match fs::remove_file(note) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
        _ => Ok(()),
    }
}

fn remove(directory: &Path, browsers: &[Browser]) -> Result<(), String> {
    for browser in browsers {
        unregister(browser)
            .map_err(|error| format!("{} could not be changed: {error}", browser.name))?;
    }
    // Not the questions, which the app goes on listening for until it ends.
    for part in [EXTENSION, FIREFOX, SAFARI, CONNECTIONS, PROGRAM] {
        match fs::remove_dir_all(directory.join(part)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound && part != PROGRAM => {
                return Err(error.to_string());
            }
            _ => {}
        }
    }
    show_panels(directory, &Value::Null)?;
    want_control(directory, false)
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
fn host_files(browser: &Browser) -> Vec<PathBuf> {
    browser
        .hosts
        .iter()
        .map(|folder| folder.join(format!("{HOST}.json")))
        .collect()
}

#[cfg(not(windows))]
fn register(_: &Path, browser: &Browser, host: &[u8]) -> Result<(), String> {
    host_files(browser)
        .iter()
        .try_for_each(|file| write_if_changed(file, host))
}

#[cfg(not(windows))]
fn unregister(browser: &Browser) -> Result<(), String> {
    for file in host_files(browser) {
        match fs::remove_file(file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(error.to_string());
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(windows)]
fn host_key(browser: &Browser) -> String {
    format!(r"Software\{}\NativeMessagingHosts\{HOST}", browser.registry)
}

#[cfg(windows)]
fn register(directory: &Path, browser: &Browser, host: &[u8]) -> Result<(), String> {
    let of_firefox = if browser.firefox { ".firefox" } else { "" };
    let file = directory.join(format!("{HOST}{of_firefox}.json"));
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
    /// The same for Firefox.
    firefox_folder: Option<String>,
    /// Whether it is set up for Safari, which has it from the app.
    safari: bool,
    browsers: Vec<&'static str>,
    connected: bool,
    /// Whether the user wants pictures, mouse and keyboard.
    control: bool,
}

fn view(directory: &Path) -> ChromeExtensionView {
    let folder = |name: &str| {
        let folder = directory.join(name);
        folder
            .is_dir()
            .then(|| folder.to_string_lossy().into_owned())
    };
    ChromeExtensionView {
        folder: folder(EXTENSION),
        firefox_folder: folder(FIREFOX),
        safari: directory.join(SAFARI).is_dir(),
        browsers: browsers()
            .iter()
            .map(|browser| browser.name)
            .chain(is_in_safari().then_some("Safari"))
            .collect(),
        connected: connection(directory).is_some(),
        control: directory.join(CONTROL).is_file(),
    }
}

#[tauri::command]
pub async fn chrome_extension_view() -> Result<ChromeExtensionView, String> {
    Ok(view(&directory()?))
}

#[tauri::command]
pub async fn chrome_extension_set_up(app: tauri::AppHandle) -> Result<ChromeExtensionView, String> {
    let directory = directory()?;
    set_up_all(&directory)?;
    answer_questions(&app, &directory);
    Ok(view(&directory))
}

#[tauri::command]
pub async fn chrome_extension_set_control(on: bool) -> Result<ChromeExtensionView, String> {
    let directory = directory()?;
    if !directory.join(EXTENSION).is_dir() {
        return Err("Set the extension up first".to_string());
    }
    want_control(&directory, on)?;
    set_up_all(&directory)?;
    Ok(view(&directory))
}

#[tauri::command]
pub async fn chrome_extension_show_in_safari() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(show_in_safari)
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn chrome_extension_remove() -> Result<ChromeExtensionView, String> {
    let directory = directory()?;
    remove(&directory, &browsers())?;
    if let Err(error) = chrome_approvals::forget_all() {
        eprintln!("chrome: the paired browsers could not be forgotten: {error}");
    }
    Ok(view(&directory))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary() -> PathBuf {
        std::env::temp_dir().join(format!("lm-chrome-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn it_is_set_up_once_one_browser_has_its_folder() {
        for folder in [EXTENSION, FIREFOX, SAFARI] {
            let directory = temporary();
            assert!(!is_set_up_in(&directory));
            std::fs::create_dir_all(directory.join(folder)).unwrap();
            assert!(is_set_up_in(&directory), "{folder}");
            std::fs::remove_dir_all(&directory).unwrap();
        }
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
    }

    #[test]
    fn only_our_extension_gets_through() {
        let started = |arguments: &[&str]| {
            let arguments: Vec<_> = arguments.iter().map(ToString::to_string).collect();
            (is_started_by_browser(&arguments), started_for(&arguments))
        };
        for id in [EXTENSION_ID, OPERA_STORE_ID] {
            let origin = format!("chrome-extension://{id}/");
            assert_eq!(started(&[&origin]), (true, Some(EXTENSION)));
        }
        assert_eq!(started(&["chrome-extension://abc/"]), (true, None));
        let file = format!("/home/a/.mozilla/native-messaging-hosts/{HOST}.json");
        assert_eq!(started(&[&file, FIREFOX_ID]), (true, Some(FIREFOX)));
        assert_eq!(started(&[&file, "other@example.com"]), (true, None));
        let origin = format!("safari-web-extension://{SAFARI_ID}");
        assert_eq!(started(&[&origin]), (true, Some(SAFARI)));
        let other = format!("{origin}.other");
        assert_eq!(started(&[&other]), (true, None));
        for other in [&[][..], &["chat"], &["chat", FIREFOX_ID], &["notes.json"]] {
            assert_eq!(started(other), (false, None));
        }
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

        fn next(&mut self) -> Value {
            read_message(&mut self.from_us).unwrap().unwrap()
        }

        /// The next message that is not about another edition: those repeat.
        fn receive(&mut self) -> Value {
            loop {
                let message = self.next();
                if message["type"] != "reload" {
                    return message;
                }
            }
        }
    }

    #[test]
    fn steps_questions_and_updates_find_their_way() {
        let directory = temporary();
        assert_eq!(
            request_in(&directory, &Action::Tabs),
            Err(NOT_CONNECTED.to_string())
        );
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
            move || pass_on(&directory, EXTENSION, input, output)
        });

        extension.send(json!({ "type": "hello", "version": "1.0" }));
        let reload = json!({ "type": "reload", "version": "2.0" });
        assert_eq!(extension.next(), reload);
        assert!(!left_over.exists());

        // The same version with mouse and keyboard, which the user turned off.
        let own = connection(&directory).unwrap();
        assert!(!own.join(CONTROL).exists());
        extension.send(json!({ "type": "hello", "version": "2.0", "control": true }));
        while !own.join(CONTROL).exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(extension.next(), reload);
        write_if_changed(
            &directory.join(EXTENSION).join("manifest.json"),
            br#"{"version":"2.0","permissions":["debugger"]}"#,
        )
        .unwrap();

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

        // A file that is too large for one message.
        let content = vec![7; FILE_PART + 5];
        let asked = std::thread::spawn({
            let (directory, content) = (directory.clone(), content.clone());
            let action = Action::Upload {
                tab: Some(3),
                element: 4,
                files: vec![FileNote {
                    name: "a.bin".to_string(),
                    kind: "x/y".to_string(),
                    file: "f1".to_string(),
                    shown: String::new(),
                }],
            };
            move || upload_in(&directory, &action, &[content])
        });
        let mut arrived = String::new();
        let id = loop {
            let mut message = extension.receive();
            if message["type"] != "file" {
                assert_eq!(
                    message["action"]["files"],
                    json!([{ "name": "a.bin", "type": "x/y", "file": "f1" }])
                );
                break message["id"].take();
            }
            assert_eq!(message["file"], "f1");
            arrived.push_str(message["data"].as_str().unwrap());
        };
        extension.send(json!({ "id": id, "ok": {} }));
        assert_eq!(asked.join().unwrap(), Ok(json!({})));
        use base64::Engine;
        let engine = base64::engine::general_purpose::STANDARD;
        assert!(engine.decode(arrived).unwrap() == content);
        assert!(!waiting_file(&own, "f1").unwrap().exists());
        assert_eq!(waiting_file(&own, "../f1"), None);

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
            if let Some((id, asked)) = helper_requests::take::<FromUser>(&questions).pop() {
                helper_requests::answer(&questions, &id, &Ok(Value::Null)).unwrap();
                let FromUser::Ask(asked) = asked else {
                    panic!("{asked:?}");
                };
                break asked;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(
            (asked.question.as_str(), asked.page.text.as_str()),
            ("How much?", "9")
        );
        assert_eq!(extension.receive(), json!({ "type": "asked", "id": "q1" }));

        // A chat beside a page: what the user sends there, and what it shows.
        extension
            .send(json!({ "type": "panel", "id": "p1", "panel": "a", "op": "send", "text": " " }));
        assert!(extension.receive()["error"]
            .as_str()
            .unwrap()
            .contains("empty"));
        extension.send(json!({ "type": "panel", "id": "p2", "panel": "a", "op": "send", "text": "Hi", "chat": "c" }));
        loop {
            if let Some((id, asked)) = helper_requests::take::<FromUser>(&questions).pop() {
                helper_requests::answer(&questions, &id, &Ok(Value::Null)).unwrap();
                let FromUser::Panel(step) = asked else {
                    panic!("{asked:?}");
                };
                assert_eq!((step.op, step.chat.as_deref()), (PanelOp::Send, Some("c")));
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(extension.receive(), json!({ "type": "asked", "id": "p2" }));
        for views in [json!({ "a": { "title": "Hi" } }), json!({})] {
            show_panels(&directory, &views).unwrap();
            assert_eq!(
                extension.receive(),
                json!({ "type": "panels", "views": views })
            );
        }
        let long = json!({ "a": "x".repeat(MAX_TO_CHROME) });
        assert!(show_panels(&directory, &long).is_err());

        // Chrome closes, with the panel still open.
        drop(extension);
        loop {
            if let Some((id, asked)) = helper_requests::take::<FromUser>(&questions).pop() {
                helper_requests::answer(&questions, &id, &Ok(Value::Null)).unwrap();
                assert!(matches!(
                    asked,
                    FromUser::Panel(PanelStep {
                        op: PanelOp::Close,
                        ..
                    })
                ));
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        program.join().unwrap().unwrap();
        assert!(connections(&directory).is_empty());
        let _ = fs::remove_dir_all(&directory);
    }

    #[cfg(not(windows))]
    #[test]
    fn setting_up_touches_only_our_own_files() {
        let root = temporary();
        let (directory, data) = (root.join("app"), root.join("browser"));
        let others = data.join(HOSTS_FOLDER).join("com.other.json");
        write_if_changed(&others, b"{}").unwrap();
        // Other programs leave such files for browsers that are not there.
        assert!(!is_installed(&data) && !is_installed(&root.join("none")));
        write_if_changed(&data.join("Local State"), b"{}").unwrap();
        assert!(is_installed(&data));
        let browsers = ["Google Chrome", "Opera", "Firefox"].map(|name| {
            let data = match name {
                "Google Chrome" => data.clone(),
                _ => root.join(name),
            };
            Browser {
                name,
                hosts: hosts_folders(name, &data),
                data,
                registry: "",
                firefox: name == "Firefox",
            }
        });
        // An upgrade must also clear the scripts installed by 1.7.1.
        for name in ["control.js", "inspect.js"] {
            write_if_changed(&directory.join(FIREFOX).join(name), b"old").unwrap();
        }
        let host_file = |browser: &Browser| host_files(browser).remove(0);
        set_up(&directory, &browsers, Path::new("/opt/monkey-cli")).unwrap();

        let host: Value =
            serde_json::from_slice(&fs::read(host_file(&browsers[0])).unwrap()).unwrap();
        assert_eq!(host["path"], "/opt/monkey-cli");
        for file in host_files(&browsers[1]) {
            assert_eq!(
                fs::read(file).unwrap(),
                fs::read(host_file(&browsers[0])).unwrap()
            );
        }
        let of_chrome = root.join("Google/Chrome").join(HOSTS_FOLDER);
        assert_eq!(of_chrome.is_dir(), cfg!(target_os = "macos"));
        assert_eq!(
            host["allowed_origins"],
            json!([
                format!("chrome-extension://{EXTENSION_ID}/"),
                format!("chrome-extension://{OPERA_STORE_ID}/")
            ])
        );
        let host: Value =
            serde_json::from_slice(&fs::read(host_file(&browsers[2])).unwrap()).unwrap();
        assert_eq!(host["allowed_extensions"], json!([FIREFOX_ID]));
        assert!(host.get("allowed_origins").is_none());
        for folder in [EXTENSION, FIREFOX] {
            for &(name, _) in FILES {
                let there = fs::read(directory.join(folder).join(name)).ok();
                if name.contains(".firefox.")
                    || (folder == FIREFOX && matches!(name, "control.js" | "inspect.js"))
                {
                    assert!(there.is_none(), "{folder}/{name}");
                    continue;
                }
                let source = match (folder, name) {
                    (FIREFOX, MANIFEST) => FIREFOX_MANIFEST,
                    (FIREFOX, "tools.js") => "tools.firefox.js",
                    (FIREFOX, "open-panel.js") => "open-panel.firefox.js",
                    _ => name,
                };
                let expected = FILES.iter().find(|(file, _)| *file == source).unwrap();
                assert_eq!(there.as_deref(), Some(expected.1), "{folder}/{name}");
            }
        }

        // Mouse and keyboard only while the user wants them, also after an update.
        let has_permission = || {
            let manifest = fs::read(directory.join(EXTENSION).join("manifest.json")).unwrap();
            let manifest: Value = serde_json::from_slice(&manifest).unwrap();
            let all = manifest["permissions"].as_array().unwrap().clone();
            all.contains(&CONTROL_PERMISSION.into())
        };
        assert!(!has_permission());
        want_control(&directory, true).unwrap();
        for _ in 0..2 {
            set_up(&directory, &browsers, Path::new("/opt/monkey-cli")).unwrap();
            assert!(has_permission() && view(&directory).control);
        }
        let there = other_edition(&directory.join(EXTENSION), "").unwrap();
        assert!(there.ends_with(" with control"));
        assert_eq!(other_edition(&directory.join(EXTENSION), &there), None);
        // Firefox has no such permission, and would not take the extension with it.
        let there = other_edition(&directory.join(FIREFOX), "").unwrap();
        assert!(!there.ends_with(" with control"));
        want_control(&directory, false).unwrap();
        want_control(&directory, false).unwrap();
        set_up(&directory, &browsers, Path::new("/opt/monkey-cli")).unwrap();
        assert!(!has_permission());

        assert!(!view(&directory).safari);
        fs::create_dir(directory.join(SAFARI)).unwrap();
        assert!(view(&directory).safari);
        want_control(&directory, true).unwrap();
        remove(&directory, &browsers).unwrap();
        remove(&directory, &browsers).unwrap();
        assert!(!view(&directory).control && !view(&directory).safari);
        assert!(!browsers
            .iter()
            .flat_map(host_files)
            .any(|file| file.exists()));
        assert!(!directory.join(EXTENSION).exists() && !directory.join(FIREFOX).exists());
        assert!(others.exists());

        // Only for the browsers that are there.
        set_up(&directory, &browsers[2..], Path::new("/opt/monkey-cli")).unwrap();
        assert!(!directory.join(EXTENSION).exists() && directory.join(FIREFOX).is_dir());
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

#[cfg(test)]
mod session_tests {
    use super::*;

    fn data() -> PathBuf {
        std::env::temp_dir().join(format!("lm-session-{}", uuid::Uuid::new_v4()))
    }

    /// A browser that is connected, as this process.
    fn browser(directory: &Path, name: &str) -> PathBuf {
        let connection = directory.join(CONNECTIONS).join(name);
        helper_requests::open(&connection).unwrap();
        connection
    }

    fn scope() -> BrowserScope {
        BrowserScope {
            id: uuid::Uuid::new_v4().to_string(),
            tab: 4,
        }
    }

    #[test]
    fn a_connected_chat_keeps_to_its_own_browser() {
        let (data, scope) = (data(), scope());
        browser(&data, "another");
        assert_eq!(owner(&data, &scope).unwrap_err(), SESSION_GONE);
        let own = browser(&data, "own");
        keep_session(&own, &scope.id).unwrap();
        assert_eq!(owner(&data, &scope).unwrap(), own);

        assert!(keep_session(&own, "../x").is_err());
        assert_eq!(binding_path(&data, "../x").parent(), Some(data.as_path()));
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn a_file_from_a_page_arrives_in_parts_and_only_once() {
        let data = data();
        let own = browser(&data, "own");
        let part = |file: &str, data: &str| json!({ "type": "part", "file": file, "data": data });
        keep_part(&own, &part("f1", "YSxi")).unwrap();
        keep_part(&own, &part("f1", "Cg==")).unwrap();
        keep_part(&own, &part("empty", "")).unwrap();
        assert!(keep_part(&own, &part("../x", "YQ==")).is_err());
        let note = |file: &str| HandedFile {
            file: file.to_string(),
            name: "a.csv".to_string(),
            kind: "text/csv".to_string(),
        };
        assert_eq!(take_file_in(&data, &note("f1")).unwrap(), b"a,b\n");
        assert!(take_file_in(&data, &note("f1")).is_err());
        assert_eq!(take_file_in(&data, &note("empty")).unwrap(), b"");

        let large = fs::File::create(own.join("large.file")).unwrap();
        large.set_len(MAX_SAVE).unwrap();
        assert!(keep_part(&own, &part("large", "YQ==")).is_err());
        assert!(take_file_in(&data, &note("large")).is_err());
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn a_step_waits_for_a_browser_that_comes_back() {
        let (data, scope) = (data(), scope());
        assert!(owner_soon(&data, &scope, Duration::ZERO).is_err());
        let back = std::thread::spawn({
            let (data, id) = (data.clone(), scope.id.clone());
            move || {
                std::thread::sleep(Duration::from_millis(300));
                keep_session(&browser(&data, "new"), &id).unwrap();
            }
        });
        let found = owner_soon(&data, &scope, Duration::from_secs(10)).unwrap();
        assert!(found.ends_with("new"));
        back.join().unwrap();
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn a_chat_goes_on_after_its_tab_is_gone() {
        let (data, scope) = (data(), scope());
        let begin = |answer: Answer| begin_turn_in(&data, "chat", Duration::ZERO, |_| answer).unwrap();
        let open = || Ok(json!({ "tabs": [] }));
        let own = browser(&data, "own");
        assert_eq!(begin(open()), ChatTab::None);

        keep_session(&own, &scope.id).unwrap();
        bind(&data, "chat", scope.clone(), false).unwrap();
        assert_eq!(begin(open()), ChatTab::Connected(scope.clone()));
        // A page that does not answer is still the one the chat is about.
        let slow = Err("Chrome did not answer".to_string());
        assert_eq!(begin(slow), ChatTab::Connected(scope.clone()));
        // The first tab was closed, and the chat goes on with the others.
        let rest = || Ok(json!({ "tabs": [{ "tab": 7 }, { "tab": 9 }] }));
        let next = BrowserScope {
            tab: 7,
            ..scope.clone()
        };
        assert_eq!(begin(rest()), ChatTab::Connected(next.clone()));
        assert_eq!(binding(&data, "chat").unwrap().unwrap().scope, next);

        assert_eq!(begin(Err(SESSION_GONE.to_string())), ChatTab::Ended);
        assert_eq!(begin(open()), ChatTab::None);

        // Disconnected, or without its browser, it is told once as well.
        bind(&data, "chat", scope.clone(), true).unwrap();
        assert_eq!(begin(open()), ChatTab::Ended);
        bind(&data, "chat", scope, false).unwrap();
        fs::remove_dir_all(own).unwrap();
        assert_eq!(begin(open()), ChatTab::Ended);
        assert_eq!(begin(open()), ChatTab::None);
        fs::remove_dir_all(data).unwrap();
    }
}
