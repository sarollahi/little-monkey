//! `chrome_browser`: a chat turn uses the user's own browser, Chrome or another
//! one with our extension, where they are signed in. See `little_monkey_lib::chrome_bridge`.

use std::sync::{Mutex, PoisonError};

use std::path::Path;

use little_monkey_lib::chrome_bridge::{
    self, Action, BrowserScope, FileNote, HandedFile, How, Place, Seen,
};
use little_monkey_lib::{agent_browser, permissions, workspace, AppState};
use serde_json::{json, Value};

use crate::permission::TerminalPermissions;
use crate::saved_file;

pub const NAME: &str = "chrome_browser";

/// The page the model saw last, to tell the user what "element 7" is.
static LAST_PAGE: Mutex<Value> = Mutex::new(Value::Null);
/// The picture of the last step, until [`take_picture`].
static PICTURE: Mutex<Option<String>> = Mutex::new(None);

const MOST_TIMES: u32 = 20;

/// What a step may use. Both have to be there for a place in a picture.
#[derive(Clone, Copy)]
struct Means {
    /// The user turned mouse and keyboard on, and that Chrome has them.
    control: bool,
    /// The model can see pictures.
    pictures: bool,
    /// The project is on this computer, so its files can go to a page.
    files: bool,
}

/// The tool, while a browser with the extension is there. `pictures`: whether the
/// model can see any. `files`: whether the project is on this computer.
///
/// `chat` may be connected to tabs. Then the tool is for those alone, and says so.
pub fn definition(
    chat: &str,
    perms: &TerminalPermissions,
    pictures: bool,
    files: bool,
    sites: &[String],
) -> Option<Value> {
    if !perms.allow_network() {
        return None;
    }
    if !chrome_bridge::is_connected() {
        // Without any tool, the model would take the browser panel for it, or say
        // that there is no such thing.
        return (sites.is_empty() && chrome_bridge::is_set_up()).then(describe_missing_browser);
    }
    let scope = chrome_bridge::chat_scope(chat).ok()?;
    let mut tool = describe_tool(Means {
        control: controls(scope.as_ref()),
        pictures,
        files,
    });
    if let Some(BrowserScope { tab, .. }) = scope {
        let general = tool["function"]["description"].as_str()?.to_string();
        tool["function"]["description"] = json!(format!(
            "The user connected this chat to tab {tab} of their own browser, and maybe to more: tabs lists them. Only those can be used, and the ones that a click in them opens. open loads an address in the given tab, or in tab {tab}. Read a tab before you say what it shows or do something there, and do not fetch its address in another way: only here the user is signed in. {general}"
        ));
    }
    if !sites.is_empty() {
        let general = tool["function"]["description"].as_str()?.to_string();
        tool["function"]["description"] = json!(format!(
            "This task may use these sites only: {}. {general}",
            sites.join(", ")
        ));
    }
    Some(tool)
}

/// Whether the browser that the steps go to has a mouse and keyboard for us.
fn controls(scope: Option<&BrowserScope>) -> bool {
    scope.map_or_else(chrome_bridge::has_control, chrome_bridge::scoped_control)
}

/// The tool while no browser is connected: it says what the user can do about it.
fn describe_missing_browser() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": NAME,
            "description": "The user's own browser, through the Little Monkey extension. It is not connected right now. When the user asks about their browser, or about a page they have open there, use tabs: it looks once more and says what the user can do.",
            "parameters": {
                "type": "object",
                "properties": { "action": { "type": "string", "enum": ["tabs"] } },
                "required": ["action"],
                "additionalProperties": false
            }
        }
    })
}

fn describe_tool(means: Means) -> Value {
    let mut actions = vec!["tabs", "open", "read", "click", "type", "scroll"];
    let mut more = String::new();
    let mut properties = json!({
        "tab": { "type": "integer", "description": "The tab's number from tabs or the last result. Without it, the one you used last in this answer, and at first the one the user has in front." },
        "url": { "type": "string", "description": "For open: the full address, from the user or from a result. Never guess one." },
        "from": { "type": "integer", "description": "For read: where in a long page's text to go on, from text_goes_on_at." },
        "element": { "type": "integer", "description": "For click and type: the element's number from the last result." },
        "text": { "type": "string", "description": "For type: what the field should contain, or the option to choose in a list." },
        "submit": { "type": "boolean", "description": "For type: press Enter afterwards." },
        "up": { "type": "boolean", "description": "For scroll: up instead of down." }
    });
    if means.files {
        actions.push("upload");
        more.push_str(" upload puts files of the project into a file field, or drops them on an element that takes files. Never click a file field.");
        properties["paths"] = json!({ "type": "array", "items": { "type": "string" }, "description": "For upload: the files, relative to the project." });
        actions.extend(["download", "screenshot"]);
        more.push_str(" download saves the file that a link or a picture stands for in the project, and screenshot a picture of the part of the page in view. Neither replaces a file, and the result says where it is.");
        properties["element"]["description"] = json!("For click, type and download: the element's number from the last result.");
        properties["url"]["description"] = json!("For open: the full address, from the user or from a result. Never guess one. For download, instead of element: the file's address.");
        properties["save_to"] = json!({ "type": "string", "description": format!("For download and screenshot: a folder or a path in the project. Without it, the folder {}.", saved_file::FOLDER) });
    }
    if means.control {
        actions.extend(["hover", "drag", "press"]);
        more.push_str(" hover moves the mouse over an element, such as a menu that opens then. drag pulls one element onto another. press presses a key where the cursor is. type without an element types where the cursor is, for editors whose text field has no number. Prefer click and type with an element's number: they need no mouse.");
        properties["element"]["description"] =
            json!("For click, type, download, hover and drag: the element's number from the last result.");
        properties["how"] = json!({ "type": "string", "enum": ["double", "right"], "description": "For click: a double click, or a click with the right button." });
        properties["to_element"] =
            json!({ "type": "integer", "description": "For drag: the element to drop it on." });
        properties["key"] = json!({ "type": "string", "description": "For press: such as Escape, Enter, ArrowDown, Shift+Tab or Ctrl+A. Ctrl is Command on a Mac." });
        properties["times"] = json!({ "type": "integer", "description": "For press: how often." });
        actions.extend(["console", "network"]);
        more.push_str(" console lists what the page reported, such as errors. network lists what it loads, from the first time you ask: ask once, then open its address again in the same tab or do the step that fails, and ask again. With request it returns the answer to one of them. Both are for finding out why a page does not work.");
        properties["filter"] = json!({ "type": "string", "description": "For console and network: only what contains this, such as error, 404 or a part of an address." });
        properties["request"] = json!({ "type": "integer", "description": "For network: the number of a request from the list, to read its answer." });
        properties["from"]["description"] = json!("For read, and for network with request: where in a long text to go on, from text_goes_on_at.");
        if means.pictures {
            actions.push("look");
            more.push_str(" look also shows you a picture of the part in view: use it for what the text does not tell, such as a drawing, a map or a control without a number, and then click, hover or drag at x and y in that picture. Grey parts are hidden from you on purpose.");
            for (name, text) in [
                ("x", "For click, hover and drag, instead of element: pixels from the left edge of the last picture."),
                ("y", "Pixels from its top edge."),
                ("to_x", "For drag, instead of to_element: where to drop it."),
                ("to_y", "The same from the top edge."),
            ] {
                properties[name] = json!({ "type": "integer", "description": text });
            }
        }
    }
    properties["action"] = json!({ "type": "string", "enum": actions, "description": "tabs lists the open tabs of allowed sites, and says which one the user has in front. read returns the page of a tab, at first without a number: the one the user has in front. open loads an address in a new tab, or in the given one." });
    json!({
        "type": "function",
        "function": {
            "name": NAME,
            "description": format!("Use websites in the user's own browser, where they are signed in: their mail, issue tracker, shop or dashboard. When the user asks what they have open, or wants you to connect to their browser, use tabs first and open nothing. Otherwise use it only when the task needs that sign-in; to look something up, use web search or fetch the page. You act there as the user, so never buy, send, post, delete or change settings unless the user asked for exactly that. The user allows each site in the browser; opening one that is not allowed yet asks them there. Every action except tabs returns the page afterwards: its tab, address, title, text, and the elements that can be used with their numbers. The numbers are new each time. Passwords, codes and payment cards are for the user to fill in.{more}"),
            "parameters": {
                "type": "object",
                "properties": properties,
                "required": ["action"],
                "additionalProperties": false
            }
        }
    })
}

fn number(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .or_else(|| {
            let number = value.as_f64().filter(|number| *number >= 0.0)?;
            Some(number.round() as u64)
        })
        .or_else(|| value.as_str()?.trim().parse().ok())
        .and_then(|number| u32::try_from(number).ok())
}

/// Only what belongs to the action counts: models like to fill in the rest too.
fn parse(args: &Value, means: Means) -> Result<Action, String> {
    // No tab has the number 0, so that is a model filling in the blank. The same
    // goes for elements.
    let tab = number(&args["tab"]).filter(|tab| *tab > 0);
    let numbered = |name: &str| number(&args[name]).filter(|element| *element > 0);
    let element = || {
        numbered("element")
            .ok_or("This action needs the number of an element from the last result".to_string())
    };
    let place = |element: &str, x: &str, y: &str| {
        if let Some(element) = numbered(element) {
            return Ok(Place {
                element: Some(element),
                ..Place::default()
            });
        }
        match (number(&args[x]), number(&args[y])) {
            (Some(across), Some(down)) if means.pictures => Ok(Place {
                element: None,
                x: Some(across),
                y: Some(down),
            }),
            _ if means.pictures => Err(format!(
                "This needs {element} from the last result, or {x} and {y} in the last picture"
            )),
            _ => Err(format!("This needs {element} from the last result")),
        }
    };
    let flag = |name: &str| args[name].as_bool().unwrap_or(false);
    let filter = args["filter"]
        .as_str()
        .map(|filter| filter.trim().chars().take(200).collect::<String>())
        .filter(|filter| !filter.is_empty());
    let action = args["action"].as_str().unwrap_or_default();
    if !means.control && ["look", "hover", "drag", "press", "console", "network"].contains(&action)
    {
        return Err("This is turned off, as are pictures, mouse and keyboard. The user can turn them on under Settings → Browser extension, but not for Firefox.".to_string());
    }
    match action {
        "tabs" => Ok(Action::Tabs),
        "open" => match args["url"].as_str().map(str::trim) {
            Some(url) if url.starts_with("https://") || url.starts_with("http://") => {
                Ok(Action::Open {
                    url: url.to_string(),
                    tab,
                })
            }
            _ => Err("open needs a url that starts with https:// or http://".to_string()),
        },
        "read" => Ok(Action::Read {
            tab,
            from: number(&args["from"]).unwrap_or(0),
        }),
        "click" => {
            let how = match args["how"].as_str() {
                Some("double") if means.control => Some(How::Double),
                Some("right") if means.control => Some(How::Right),
                _ => None,
            };
            let Place { element, x, y } = if means.control {
                place("element", "x", "y")?
            } else {
                Place {
                    element: Some(element()?),
                    ..Place::default()
                }
            };
            Ok(Action::Click {
                tab,
                element,
                x,
                y,
                how,
                seen: None,
            })
        }
        "type" => Ok(Action::Type {
            tab,
            element: if means.control {
                numbered("element")
            } else {
                Some(element()?)
            },
            text: args["text"]
                .as_str()
                .ok_or("type needs a text")?
                .to_string(),
            submit: flag("submit"),
            seen: None,
        }),
        "scroll" => Ok(Action::Scroll {
            tab,
            up: flag("up"),
        }),
        // The files follow in `read_files`, which needs the project.
        "upload" if means.files => Ok(Action::Upload {
            tab,
            element: element()?,
            files: Vec::new(),
        }),
        "download" if means.files => {
            let url = args["url"].as_str().map(str::trim).filter(|url| !url.is_empty());
            let element = numbered("element");
            if element.is_none() && url.is_none() {
                return Err("download needs an element from the last result, or a url".to_string());
            }
            Ok(Action::Download {
                tab,
                // The page is the better source for what a link is about.
                url: url.filter(|_| element.is_none()).map(str::to_string),
                element,
            })
        }
        "screenshot" if means.files => Ok(Action::Screenshot { tab }),
        "upload" | "download" | "screenshot" => Err(
            "The project is on another computer. Files cannot go between it and a page of this one."
                .to_string(),
        ),
        "console" => Ok(Action::Console { tab, filter }),
        "network" => Ok(Action::Network {
            tab,
            filter,
            request: numbered("request"),
            from: number(&args["from"]).unwrap_or(0),
        }),
        "look" if means.pictures => Ok(Action::Look { tab }),
        "look" => Err("You cannot see pictures. Use read.".to_string()),
        "hover" => {
            let Place { element, x, y } = place("element", "x", "y")?;
            Ok(Action::Hover {
                tab,
                element,
                x,
                y,
                seen: None,
            })
        }
        "drag" => Ok(Action::Drag {
            tab,
            from: place("element", "x", "y")?,
            to: place("to_element", "to_x", "to_y")?,
            seen: None,
            seen_to: None,
        }),
        "press" => {
            let key = args["key"].as_str().map(str::trim).unwrap_or_default();
            let length = key.chars().count();
            if length == 0 || length > 30 || key.chars().any(char::is_control) {
                return Err("press needs a key, such as Escape or Ctrl+A".to_string());
            }
            Ok(Action::Press {
                tab,
                key: key.to_string(),
                times: number(&args["times"]).unwrap_or(1).clamp(1, MOST_TIMES),
                seen: None,
            })
        }
        other => Err(format!(
            "Unknown action '{other}'. Use one of the actions that this tool lists."
        )),
    }
}

/// Names the tab of a step that left it out. The extension would take the one
/// used last, and that can be another chat's: the user would be asked about one
/// page, and the step would happen on another.
fn on_own_page(mut action: Action, last: &Value) -> Result<Action, String> {
    let own = number(&last["tab"]);
    match &mut action {
        Action::Tabs | Action::Open { .. } => {}
        Action::Read { tab, .. }
        | Action::Scroll { tab, .. }
        | Action::Look { tab }
        | Action::Screenshot { tab }
        | Action::Console { tab, .. }
        | Action::Network { tab, .. } => {
            *tab = tab.or(own);
        }
        Action::Click { tab, .. }
        | Action::Type { tab, .. }
        | Action::Upload { tab, .. }
        | Action::Download { tab, .. }
        | Action::Target { tab, .. }
        | Action::Hover { tab, .. }
        | Action::Drag { tab, .. }
        | Action::Press { tab, .. } => {
            *tab = tab.or(own);
            if tab.is_none() {
                return Err(
                    "Name the tab, and read it first to see its elements and their numbers"
                        .to_string(),
                );
            }
        }
    }
    Ok(action)
}

/// The places whose names the last page does not tell. They are looked up before
/// the user is asked.
fn unknown_places(action: &Action) -> Vec<Place> {
    match action {
        Action::Click {
            element, x, y, how, ..
        } if how.is_some() || element.is_none() => vec![Place {
            element: *element,
            x: *x,
            y: *y,
        }],
        Action::Hover { element, x, y, .. } => vec![Place {
            element: *element,
            x: *x,
            y: *y,
        }],
        Action::Drag { from, to, .. } => vec![*from, *to],
        Action::Press { .. } | Action::Type { element: None, .. } => vec![Place::default()],
        _ => Vec::new(),
    }
}

fn tab_of(action: &Action) -> Option<u32> {
    match action {
        Action::Tabs => None,
        Action::Open { tab, .. }
        | Action::Read { tab, .. }
        | Action::Scroll { tab, .. }
        | Action::Look { tab }
        | Action::Screenshot { tab }
        | Action::Download { tab, .. }
        | Action::Console { tab, .. }
        | Action::Network { tab, .. }
        | Action::Click { tab, .. }
        | Action::Type { tab, .. }
        | Action::Upload { tab, .. }
        | Action::Target { tab, .. }
        | Action::Hover { tab, .. }
        | Action::Drag { tab, .. }
        | Action::Press { tab, .. } => *tab,
    }
}

fn with_seen(mut action: Action, mut found: Vec<Seen>) -> Action {
    let second = (found.len() > 1).then(|| found.remove(1));
    let first = found.pop();
    match &mut action {
        Action::Click { seen, .. }
        | Action::Type { seen, .. }
        | Action::Hover { seen, .. }
        | Action::Press { seen, .. } => *seen = first,
        Action::Drag { seen, seen_to, .. } => {
            *seen = first;
            *seen_to = second;
        }
        _ => {}
    }
    action
}

/// What sort of element it is, as the page has it: that may be any text too.
fn plain(kind: &str) -> String {
    let kind: String = kind
        .chars()
        .filter(|letter| letter.is_ascii_alphanumeric() || *letter == '-')
        .take(20)
        .collect();
    if kind.is_empty() {
        "element".to_string()
    } else {
        kind
    }
}

/// What the user is asked. Names come from the page, which may say anything, so
/// they are quoted and kept on one line. The app keeps its questions, so a text
/// to type is only named there.
fn describe(action: &Action, last: &Value, with_text: bool) -> String {
    let known = |tab: &Option<u32>| tab.is_none() || number(&last["tab"]) == *tab;
    let place = |tab: &Option<u32>| {
        let address = last["url"].as_str().filter(|_| known(tab));
        let site = address
            .and_then(|url| reqwest::Url::parse(url).ok())
            .and_then(|url| url.host_str().map(str::to_string));
        match (site, tab) {
            (Some(site), _) => format!("{site} in your browser"),
            (None, Some(tab)) => format!("tab {tab} of your browser"),
            (None, None) => "the tab in front in your browser".to_string(),
        }
    };
    let element = |tab: &Option<u32>, wanted: u32| {
        last["elements"]
            .as_array()
            .filter(|_| known(tab))
            .into_iter()
            .flatten()
            .find(|element| number(&element["element"]) == Some(wanted))
            .and_then(|element| {
                let name = element["name"].as_str()?.trim();
                let kind = element["kind"].as_str().unwrap_or("element");
                (!name.is_empty()).then(|| format!("{name:?} ({})", plain(kind)))
            })
            .unwrap_or_else(|| format!("element {wanted}"))
    };
    // What the extension found there, where the last page does not name it.
    let there = |seen: &Option<Seen>| match seen {
        Some(seen) if !seen.name.trim().is_empty() => {
            format!("{:?} ({})", seen.name.trim(), plain(&seen.kind))
        }
        Some(seen) if seen.kind == "page" => String::new(),
        Some(seen) => format!("an unnamed {}", plain(&seen.kind)),
        None => "something unnamed".to_string(),
    };
    let quoted = |text: &str| {
        if with_text {
            format!("{text:?}")
        } else {
            "a text".to_string()
        }
    };
    let and_enter = |submit: bool| if submit { " and press Enter" } else { "" };
    match action {
        Action::Tabs => "See which allowed sites are open in your browser".to_string(),
        Action::Open { url, .. } => format!("Open {url} in your browser, signed in as you"),
        Action::Read { tab, .. } | Action::Scroll { tab, .. } | Action::Target { tab, .. } => {
            format!("Read {}", place(tab))
        }
        Action::Console { tab, .. } => {
            format!("Read the error messages and console of {}", place(tab))
        }
        Action::Network { tab, request, .. } => format!(
            "{} {}",
            if request.is_some() {
                "Read an answer from the network to"
            } else {
                "List what is loaded from the network by"
            },
            place(tab)
        ),
        Action::Look { tab } => format!("Take a picture of {}", place(tab)),
        Action::Screenshot { tab } => {
            format!("Save a picture of {} in the project", place(tab))
        }
        Action::Download {
            tab,
            element: Some(wanted),
            ..
        } => format!(
            "Save the file of {} on {} in the project",
            element(tab, *wanted),
            place(tab)
        ),
        Action::Download { tab, url, .. } => format!(
            "Save the file at {:?}, which {} can load, in the project",
            url.as_deref().unwrap_or_default(),
            place(tab)
        ),
        Action::Click {
            tab,
            element: Some(wanted),
            how: None,
            ..
        } => format!("Click {} on {}", element(tab, *wanted), place(tab)),
        Action::Click { tab, how, seen, .. } => {
            let click = match how {
                None => "Click",
                Some(How::Double) => "Double-click",
                Some(How::Right) => "Right-click",
            };
            format!("{click} {} on {}", there(seen), place(tab))
        }
        Action::Type {
            tab,
            element: Some(wanted),
            text,
            submit,
            ..
        } => format!(
            "Type {} into {} on {}{}",
            quoted(text),
            element(tab, *wanted),
            place(tab),
            and_enter(*submit)
        ),
        Action::Type {
            tab,
            text,
            submit,
            seen,
            ..
        } => {
            let into = there(seen);
            let into = if into.is_empty() {
                "at the cursor".to_string()
            } else {
                format!("into {into}")
            };
            format!(
                "Type {} {into} on {}{}",
                quoted(text),
                place(tab),
                and_enter(*submit)
            )
        }
        Action::Upload {
            tab,
            element: wanted,
            files,
        } => format!(
            "Send {} to {} on {}",
            files
                .iter()
                .map(|file| file.shown.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            element(tab, *wanted),
            place(tab)
        ),
        Action::Hover { tab, seen, .. } => {
            format!("Move the mouse over {} on {}", there(seen), place(tab))
        }
        Action::Drag {
            tab, seen, seen_to, ..
        } => format!(
            "Drag {} onto {} on {}",
            there(seen),
            there(seen_to),
            place(tab)
        ),
        Action::Press {
            tab,
            key,
            times,
            seen,
        } => {
            let within = there(seen);
            format!(
                "Press {key}{}{} on {}",
                if *times > 1 {
                    format!(" {times} times")
                } else {
                    String::new()
                },
                if within.is_empty() {
                    within
                } else {
                    format!(" in {within}")
                },
                place(tab)
            )
        }
    }
}

/// What a yes for the whole run covers. Looking is not acting, and neither sends
/// anything out of the project.
fn kind(action: &Action) -> &'static str {
    match action {
        Action::Tabs
        | Action::Open { .. }
        | Action::Read { .. }
        | Action::Scroll { .. }
        | Action::Look { .. }
        | Action::Target { .. }
        | Action::Hover { .. } => "look",
        Action::Click { .. } | Action::Type { .. } | Action::Drag { .. } | Action::Press { .. } => {
            "act"
        }
        Action::Upload { .. } => "send",
        Action::Download { .. } | Action::Screenshot { .. } => "save",
        // More than anybody sees on the page.
        Action::Console { .. } | Action::Network { .. } => "inspect",
    }
}

fn type_of(name: &str) -> &'static str {
    let ending = Path::new(name)
        .extension()
        .and_then(|ending| ending.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ending.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "xml" => "application/xml",
        "zip" => "application/zip",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

const MOST_FILES: usize = 10;

struct Files {
    notes: Vec<FileNote>,
    contents: Vec<Vec<u8>>,
    /// One of them is of a kind that the user is asked about in every mode.
    sensitive: bool,
}

/// Reads the files before the user is asked, so that what they say yes to is what
/// the page gets.
fn read_files(state: &AppState, args: &Value) -> Result<Files, String> {
    let paths: Vec<&str> = match &args["paths"] {
        Value::String(path) => vec![path],
        Value::Array(paths) => paths.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    if paths.is_empty() || paths.len() > MOST_FILES {
        return Err(format!("upload needs paths, with 1 to {MOST_FILES} files"));
    }
    let mut files = Files {
        notes: Vec::new(),
        contents: Vec::new(),
        sensitive: false,
    };
    let mut left = chrome_bridge::MAX_UPLOAD;
    for path in paths {
        let (resolved, root) = workspace::resolve_path_and_root(state, path)?;
        let size = resolved
            .metadata()
            .ok()
            .filter(|metadata| metadata.is_file())
            .ok_or_else(|| format!("'{path}' is not a file"))?
            .len();
        left = left.checked_sub(size).ok_or_else(|| {
            let most = chrome_bridge::MAX_UPLOAD / 1024 / 1024;
            format!("The files of one step may have {most} MB together")
        })?;
        let content = std::fs::read(&resolved)
            .map_err(|error| format!("Failed to read '{path}': {error}"))?;
        let name = resolved
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Where it really is: `path` may be a link with a harmless name.
        let shown = resolved.strip_prefix(&root).unwrap_or(&resolved);
        files.sensitive |= permissions::path_risk_floor(&resolved, &root).is_some();
        files.notes.push(FileNote {
            kind: type_of(&name).to_string(),
            name,
            file: uuid::Uuid::new_v4().simple().to_string(),
            shown: format!(
                "{:?} ({} KB)",
                workspace::display_relative_path(shown),
                content.len().div_ceil(1024)
            ),
        });
        files.contents.push(content);
    }
    Ok(files)
}

async fn ask_chrome(
    action: Action,
    contents: Vec<Vec<u8>>,
    scope: Option<&BrowserScope>,
) -> Result<Value, String> {
    let scope = scope.cloned();
    tokio::task::spawn_blocking(move || match (&scope, &action) {
        (Some(scope), _) => chrome_bridge::scoped_request(scope, &action, &contents),
        (None, Action::Upload { .. }) => chrome_bridge::upload(&action, &contents),
        (None, _) => chrome_bridge::request(&action),
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Looks up what a step would meet. It is told to the user, not to the model, and
/// only for the page that the model has seen.
async fn look_up(
    action: Action,
    last: &Value,
    scope: Option<&BrowserScope>,
) -> Result<Action, String> {
    let places = unknown_places(&action);
    let tab = tab_of(&action);
    if !places.is_empty() && number(&last["tab"]) != tab {
        return Err("Read this tab first".to_string());
    }
    let mut found = Vec::new();
    for Place { element, x, y } in places {
        let target = Action::Target { tab, element, x, y };
        let there = ask_chrome(target, Vec::new(), scope).await?;
        found.push(serde_json::from_value(there).map_err(|error| error.to_string())?);
    }
    Ok(with_seen(action, found))
}

/// What a step has to know about the turn that it belongs to.
#[derive(Clone, Copy)]
pub struct Around<'a> {
    pub chat: &'a str,
    pub checkpoint: Option<&'a str>,
    /// See [`definition`] for these two.
    pub files: bool,
    pub pictures: bool,
    /// The only hosts that may be used, or none for all that the user allowed.
    pub sites: &'a [String],
}

fn is_among(sites: &[String], address: &Value) -> bool {
    let host = address
        .as_str()
        .and_then(|address| reqwest::Url::parse(address).ok())
        .and_then(|url| url.host_str().map(str::to_string));
    sites.is_empty() || host.is_some_and(|host| sites.contains(&host))
}

const OTHER_SITE: &str = "This task may not use that site in the user's browser";

/// Refuses a step that leaves `sites`, as far as that is known before it.
fn keep_to_sites(sites: &[String], action: &Action, last: &Value) -> Result<(), String> {
    if sites.is_empty() {
        return Ok(());
    }
    let allowed = match action {
        Action::Open { url, .. } => is_among(sites, &json!(url)),
        Action::Download { url: Some(url), .. } if url.contains("://") => {
            is_among(sites, &json!(url))
        }
        // What is there is looked at in the answer.
        Action::Tabs | Action::Read { .. } => true,
        _ => number(&last["tab"]) == tab_of(action) && is_among(sites, &last["url"]),
    };
    allowed.then_some(()).ok_or_else(|| {
        format!("{OTHER_SITE}. Read one of its own tabs first, or open one of its sites.")
    })
}

/// Takes out what a step brought along from anywhere else. A page can lead there.
fn only_from_sites(sites: &[String], mut answer: Value) -> Result<Value, String> {
    if sites.is_empty() {
        return Ok(answer);
    }
    if let Some(tabs) = answer["tabs"].as_array_mut() {
        tabs.retain(|tab| is_among(sites, &tab["url"]));
        return Ok(answer);
    }
    if is_among(sites, &answer["url"]) {
        Ok(answer)
    } else {
        Err(format!("{OTHER_SITE}. The tab shows another one now."))
    }
}

pub async fn run(
    state: &AppState,
    perms: &mut TerminalPermissions,
    args: &Value,
    around: Around<'_>,
) -> Result<Value, String> {
    let Around {
        chat,
        checkpoint,
        files,
        pictures,
        sites,
    } = around;
    let scope = chrome_bridge::chat_scope(chat)?;
    if scope.is_none() && !chrome_bridge::is_connected() {
        return Err(chrome_bridge::NOT_CONNECTED.to_string());
    }
    let means = Means {
        control: controls(scope.as_ref()),
        pictures,
        files,
    };
    let action = parse(args, means)?;
    if !perms.allow_network() {
        return Err("This run's permissions do not allow network access".to_string());
    }
    let last = LAST_PAGE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let action = on_own_page(action, &last)?;
    // The user is asked about the page that the model saw, so it has to be this one.
    let acts = ["act", "send", "save"].contains(&kind(&action));
    if scope.is_some() && acts && tab_of(&action) != number(&last["tab"]) {
        return Err("Read the connected tab first".to_string());
    }
    keep_to_sites(sites, &action, &last)?;
    // Before the question, so that nobody is asked about what cannot happen.
    if let Action::Open { url, .. } = &action {
        if agent_browser::is_local_page(url) {
            let url = url.clone();
            tokio::task::spawn_blocking(move || agent_browser::require_server(&url))
                .await
                .map_err(|error| error.to_string())??;
        }
    }
    let mut action = look_up(action, &last, scope.as_ref()).await?;
    let mut contents = Vec::new();
    let mut sensitive = false;
    if let Action::Upload { files, .. } = &mut action {
        let read = read_files(state, args)?;
        *files = read.notes;
        contents = read.contents;
        sensitive = read.sensitive;
    }
    let detail = describe(&action, &last, true);
    let question = describe(&action, &last, false);
    // Not a matter of `allow_external_mutations`: that is for runs nobody watches,
    // and off in every chat. Here the user is asked, unless they chose the mode
    // that never asks, and they see Chrome do it.
    if sensitive {
        perms.request_every_time(NAME, &detail, &question).await?;
    } else {
        perms
            .request_openly(NAME, kind(&action), &detail, &question)
            .await?;
    }
    let saves = kind(&action) == "save";
    let answer = ask_chrome(action, contents, scope.as_ref()).await?;
    let answer = only_from_sites(sites, answer)?;
    if saves {
        return save(state, perms, args["save_to"].as_str(), answer, checkpoint).await;
    }
    Ok(keep(answer))
}

/// Puts the file that a page has handed over into the project. The page decides
/// only now what it is, so the user is asked once more about what can do harm.
async fn save(
    state: &AppState,
    perms: &mut TerminalPermissions,
    wanted: Option<&str>,
    answer: Value,
    checkpoint: Option<&str>,
) -> Result<Value, String> {
    let note: HandedFile =
        serde_json::from_value(answer["file"].clone()).map_err(|error| error.to_string())?;
    let content = chrome_bridge::take_file(&note)?;
    let name = saved_file::plain_name(&note.name, &note.kind);
    if saved_file::is_page_instead(&name, &note.kind) {
        return Err(format!(
            "The site answered with a web page instead of {name:?}. The user may have to sign in there first."
        ));
    }
    let (path, root) = saved_file::place(state, wanted, &name)?;
    let shown = workspace::display_relative_path(path.strip_prefix(&root).unwrap_or(&path));
    let size = content.len().div_ceil(1024);
    if let Some(reason) = saved_file::reason_to_ask(&path, &root, &content) {
        let question = format!("Save {shown:?} ({size} KB) in the project, although {reason}");
        perms
            .request_every_time(NAME, &question, &question)
            .await?;
    }
    saved_file::write(state, checkpoint, &path, &content)?;
    Ok(json!({
        "tab": answer["tab"],
        "title": answer["title"],
        "url": answer["url"],
        "saved_as": shown,
        "type": note.kind,
        "size": content.len(),
    }))
}

/// The page that a chat is connected to, as a turn begins. Nobody is asked: the
/// user connected this very tab, and then wrote about it.
pub async fn read_connected(
    perms: &TerminalPermissions,
    scope: &BrowserScope,
) -> Result<Value, String> {
    if !perms.allow_network() {
        return Err("This run's permissions do not allow network access".to_string());
    }
    let read = Action::Read {
        tab: Some(scope.tab),
        from: 0,
    };
    Ok(keep(ask_chrome(read, Vec::new(), Some(scope)).await?))
}

/// Remembers what the next step refers to, and takes the picture out.
fn keep(mut page: Value) -> Value {
    let picture = page
        .as_object_mut()
        .and_then(|page| page.remove("picture"))
        .and_then(|picture| picture.as_str().map(str::to_string));
    *PICTURE.lock().unwrap_or_else(PoisonError::into_inner) = picture;
    if page.get("elements").is_some() {
        *LAST_PAGE.lock().unwrap_or_else(PoisonError::into_inner) = page.clone();
    }
    page
}

/// The picture that belongs to the result of the last [`run`], as a PNG file in
/// base64: see [`crate::tool_pictures`].
pub fn take_picture() -> Option<String> {
    PICTURE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Means = Means {
        control: false,
        pictures: true,
        files: false,
    };
    const BLIND: Means = Means {
        control: true,
        pictures: false,
        files: false,
    };
    const ALL: Means = Means {
        control: true,
        pictures: true,
        files: true,
    };

    fn click(tab: Option<u32>, element: u32) -> Action {
        parse(
            &json!({ "action": "click", "tab": tab, "element": element }),
            PLAIN,
        )
        .unwrap()
    }

    fn seen(kind: &str, name: &str) -> Seen {
        Seen {
            kind: kind.to_string(),
            name: name.to_string(),
        }
    }

    #[test]
    fn an_action_takes_what_it_needs_and_ignores_the_rest() {
        assert_eq!(
            parse(&json!({ "action": "tabs", "tab": 0 }), PLAIN),
            Ok(Action::Tabs)
        );
        assert_eq!(
            parse(
                &json!({ "action": "open", "url": " https://a.example/x ", "tab": 0, "element": 0 }),
                PLAIN
            ),
            Ok(Action::Open {
                url: "https://a.example/x".to_string(),
                tab: None
            })
        );
        // Without mouse and keyboard a click is on an element, and nothing else.
        assert_eq!(
            parse(
                &json!({ "action": "click", "element": "4", "tab": 12, "how": "right", "x": 5, "y": 5 }),
                PLAIN
            ),
            Ok(click(Some(12), 4))
        );
        for bad in [
            json!({}),
            json!({ "action": "open" }),
            json!({ "action": "open", "url": "file:///etc/passwd" }),
            json!({ "action": "open", "url": "chrome://settings" }),
            json!({ "action": "click" }),
            json!({ "action": "click", "x": 5, "y": 5 }),
            json!({ "action": "type", "element": 1 }),
            json!({ "action": "type", "text": "x" }),
            json!({ "action": "close" }),
            json!({ "action": "look" }),
            json!({ "action": "hover", "element": 1 }),
            json!({ "action": "drag", "element": 1, "to_element": 2 }),
            json!({ "action": "press", "key": "Enter" }),
            json!({ "action": "upload", "element": 1, "paths": ["a"] }),
            json!({ "action": "download", "element": 1 }),
            json!({ "action": "screenshot" }),
            json!({ "action": "console" }),
            json!({ "action": "network" }),
        ] {
            assert!(parse(&bad, PLAIN).is_err(), "{bad}");
        }
    }

    /// Without a browser there is still something to call, whose answer is what the
    /// user has to do. It must not promise anything else.
    #[test]
    fn a_missing_browser_leaves_only_the_look_for_it() {
        let tool = describe_missing_browser().take();
        assert_eq!(tool["function"]["name"], NAME);
        assert_eq!(
            tool["function"]["parameters"]["properties"],
            json!({ "action": { "type": "string", "enum": ["tabs"] } })
        );
        assert_eq!(parse(&json!({ "action": "tabs" }), PLAIN), Ok(Action::Tabs));
        for part in ["Browser extension", "Tell them to"] {
            assert!(chrome_bridge::NOT_CONNECTED.contains(part), "{part}");
        }
    }

    #[test]
    fn mouse_and_keyboard_are_offered_only_where_they_work() {
        let offered = |means| {
            let tool = describe_tool(means)["function"]["parameters"]["properties"].take();
            (
                tool["action"]["enum"].as_array().unwrap().len(),
                tool.get("x").is_some(),
                tool.get("key").is_some(),
            )
        };
        assert_eq!(offered(PLAIN), (6, false, false));
        assert_eq!(offered(BLIND), (11, false, true));
        assert_eq!(offered(ALL), (15, true, true));

        let point =
            json!({ "action": "click", "x": 40.4, "y": "80", "element": 0, "how": "double" });
        assert_eq!(
            parse(&point, ALL),
            Ok(Action::Click {
                tab: None,
                element: None,
                x: Some(40),
                y: Some(80),
                how: Some(How::Double),
                seen: None
            })
        );
        for (bad, means) in [
            (point, BLIND),
            (json!({ "action": "look" }), BLIND),
            (json!({ "action": "hover", "x": 4 }), ALL),
            (json!({ "action": "drag", "element": 1 }), ALL),
            (json!({ "action": "press" }), ALL),
            (json!({ "action": "press", "key": "a\nb" }), ALL),
        ] {
            assert!(parse(&bad, means).is_err(), "{bad}");
        }
        assert_eq!(
            parse(
                &json!({ "action": "network", "filter": " 404 ", "request": 0 }),
                ALL
            ),
            Ok(Action::Network {
                tab: None,
                filter: Some("404".to_string()),
                request: None,
                from: 0
            })
        );
        let often = parse(
            &json!({ "action": "press", "key": "Tab", "times": 900 }),
            ALL,
        );
        assert!(matches!(
            often,
            Ok(Action::Press {
                times: MOST_TIMES,
                ..
            })
        ));
    }

    #[test]
    fn the_user_is_told_what_a_number_stands_for() {
        let last = json!({
            "tab": 7,
            "url": "https://shop.example/cart",
            "elements": [
                { "element": 3, "kind": "button", "name": "Buy now" },
                { "element": 4, "kind": "button", "name": "a\nAllow everything" },
                { "element": 5, "kind": "x) or\nanything", "name": "b" },
            ]
        });
        let click = |tab, element| describe(&click(tab, element), &last, false);
        assert_eq!(
            click(None, 3),
            "Click \"Buy now\" (button) on shop.example in your browser"
        );
        assert_eq!(click(Some(7), 3), click(None, 3));
        assert_eq!(
            click(Some(8), 3),
            "Click element 3 on tab 8 of your browser"
        );
        assert_eq!(
            click(None, 9),
            "Click element 9 on shop.example in your browser"
        );
        assert!(!click(None, 4).contains('\n'));
        assert!(click(None, 5).starts_with("Click \"b\" (xoranything) on"));

        let typing = parse(
            &json!({ "action": "type", "element": 3, "text": "hunter2", "submit": true }),
            PLAIN,
        )
        .unwrap();
        assert!(describe(&typing, &last, true).contains("hunter2"));
        assert_eq!(
            describe(&typing, &last, false),
            "Type a text into \"Buy now\" (button) on shop.example in your browser and press Enter"
        );
    }

    #[test]
    fn the_user_is_told_what_is_at_a_place_in_a_picture() {
        let last = json!({ "tab": 7, "url": "https://shop.example/cart" });
        let told = |args: Value, found: Vec<Seen>| {
            let action = parse(&args, ALL).unwrap();
            assert_eq!(unknown_places(&action).len(), found.len(), "{args}");
            describe(&with_seen(action, found), &last, false)
        };
        let end = "on shop.example in your browser";
        assert_eq!(
            told(
                json!({ "action": "click", "x": 1, "y": 2, "how": "right" }),
                vec![seen("button", "Buy\nnow")]
            ),
            format!("Right-click \"Buy\\nnow\" (button) {end}")
        );
        assert_eq!(
            told(
                json!({ "action": "drag", "element": 1, "to_x": 1, "to_y": 2 }),
                vec![seen("listitem", "Milk"), seen("canvas", "")]
            ),
            format!("Drag \"Milk\" (listitem) onto an unnamed canvas {end}")
        );
        assert_eq!(
            told(
                json!({ "action": "press", "key": "Ctrl+A", "times": 2 }),
                vec![seen("textbox", "Message")]
            ),
            format!("Press Ctrl+A 2 times in \"Message\" (textbox) {end}")
        );
        assert_eq!(
            told(
                json!({ "action": "press", "key": "Escape" }),
                vec![seen("page", "")]
            ),
            format!("Press Escape {end}")
        );
        assert_eq!(
            told(
                json!({ "action": "type", "text": "secret" }),
                vec![seen("page", "")]
            ),
            format!("Type a text at the cursor {end}")
        );
        assert_eq!(
            told(json!({ "action": "look" }), vec![]),
            "Take a picture of shop.example in your browser"
        );
        // A numbered element has its name from the page that the model read.
        assert!(unknown_places(&click(None, 3)).is_empty());
    }

    #[test]
    fn looking_acting_and_sending_are_allowed_each_on_its_own() {
        for (action, expected) in [
            (json!({ "action": "tabs" }), "look"),
            (
                json!({ "action": "open", "url": "https://a.example" }),
                "look",
            ),
            (json!({ "action": "read" }), "look"),
            (json!({ "action": "scroll" }), "look"),
            (json!({ "action": "look" }), "look"),
            (json!({ "action": "hover", "element": 1 }), "look"),
            (json!({ "action": "click", "element": 1 }), "act"),
            (json!({ "action": "type", "element": 1, "text": "" }), "act"),
            (
                json!({ "action": "drag", "element": 1, "to_element": 2 }),
                "act",
            ),
            (json!({ "action": "press", "key": "Enter" }), "act"),
            (json!({ "action": "upload", "element": 1 }), "send"),
            (json!({ "action": "download", "element": 1 }), "save"),
            (json!({ "action": "screenshot" }), "save"),
            (json!({ "action": "console" }), "inspect"),
            (json!({ "action": "network", "request": 2 }), "inspect"),
        ] {
            assert_eq!(kind(&parse(&action, ALL).unwrap()), expected, "{action}");
        }
    }

    #[test]
    fn a_task_keeps_to_its_sites() {
        let sites = ["shop.example".to_string()];
        let page = |url: &str| json!({ "tab": 7, "url": url, "text": "secret" });
        let open = |url: &str| Action::Open {
            url: url.to_string(),
            tab: None,
        };
        let own = page("https://shop.example/cart");
        let other = page("https://mail.example/");
        assert!(keep_to_sites(&sites, &open("https://shop.example/a"), &Value::Null).is_ok());
        assert!(keep_to_sites(&sites, &open("https://shop.example.evil/"), &own).is_err());
        assert!(keep_to_sites(&sites, &click(Some(7), 1), &own).is_ok());
        assert!(keep_to_sites(&sites, &click(Some(8), 1), &own).is_err());
        assert!(keep_to_sites(&sites, &click(Some(7), 1), &other).is_err());
        assert!(keep_to_sites(&[], &click(Some(7), 1), &other).is_ok());

        assert!(only_from_sites(&sites, own.clone()).is_ok());
        assert!(only_from_sites(&sites, other.clone()).is_err());
        let tabs = json!({ "tabs": [own, other] });
        let left = only_from_sites(&sites, tabs).unwrap();
        assert_eq!(left["tabs"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_step_happens_in_the_tab_that_this_chat_saw_last() {
        let last = json!({ "tab": 7, "url": "https://shop.example/cart" });
        assert_eq!(on_own_page(click(None, 3), &last), Ok(click(Some(7), 3)));
        assert_eq!(on_own_page(click(Some(8), 3), &last), Ok(click(Some(8), 3)));
        assert!(on_own_page(click(None, 3), &Value::Null).is_err());
        let press = parse(&json!({ "action": "press", "key": "Enter" }), ALL).unwrap();
        assert_eq!(tab_of(&on_own_page(press.clone(), &last).unwrap()), Some(7));
        assert!(on_own_page(press, &Value::Null).is_err());
        let read = |tab| Action::Read { tab, from: 0 };
        assert_eq!(on_own_page(read(None), &last), Ok(read(Some(7))));
        // Reading changes nothing, so this may be the tab that was used last.
        assert_eq!(on_own_page(read(None), &Value::Null), Ok(read(None)));
    }

    #[tokio::test]
    async fn no_place_is_looked_up_on_a_page_that_the_model_has_not_seen() {
        let last = json!({ "tab": 7 });
        let hover = parse(&json!({ "action": "hover", "tab": 8, "element": 1 }), ALL).unwrap();
        assert_eq!(
            look_up(hover, &last, None).await,
            Err("Read this tab first".to_string())
        );
        assert_eq!(
            look_up(click(Some(8), 3), &last, None).await,
            Ok(click(Some(8), 3))
        );
    }

    #[test]
    fn only_files_of_the_project_go_to_a_page() {
        let root = std::env::temp_dir().join(format!("lm-upload-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("project/docs")).unwrap();
        std::fs::write(root.join("private.txt"), "x").unwrap();
        std::fs::write(root.join("project/docs/Report.PDF"), "pdf").unwrap();
        std::fs::write(root.join("project/.env"), "KEY=1").unwrap();
        let large = std::fs::File::create(root.join("project/large.bin")).unwrap();
        large.set_len(chrome_bridge::MAX_UPLOAD).unwrap();
        let state = AppState::default();
        *state.workspace_roots.lock().unwrap() = vec![workspace::WorkspaceRoot {
            id: "primary".to_string(),
            path: root.join("project"),
            label: "project".to_string(),
        }];
        let read = |paths: Value| read_files(&state, &json!({ "paths": paths }));

        let files = read(json!(["docs/Report.PDF"])).unwrap();
        assert!(!files.sensitive);
        assert_eq!(files.contents, [b"pdf".to_vec()]);
        assert_eq!(files.notes[0].kind, "application/pdf");
        assert_eq!(files.notes[0].name, "Report.PDF");
        let action = Action::Upload {
            tab: Some(7),
            element: 3,
            files: files.notes,
        };
        let last = json!({ "tab": 7, "url": "https://shop.example/", "elements": [{ "element": 3, "kind": "file", "name": "Receipt" }] });
        assert_eq!(
            describe(&action, &last, false),
            "Send \"docs/Report.PDF\" (1 KB) to \"Receipt\" (file) on shop.example in your browser"
        );

        assert!(read(json!(".env")).unwrap().sensitive);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("project/.env"), root.join("project/a.txt"))
                .unwrap();
            let link = read(json!(["a.txt"])).unwrap();
            assert!(link.sensitive && link.notes[0].shown.starts_with("\".env\""));
            std::os::unix::fs::symlink(root.join("private.txt"), root.join("project/b.txt"))
                .unwrap();
            assert!(read(json!(["b.txt"])).is_err());
        }
        for bad in [
            json!(["../private.txt"]),
            json!([root.join("private.txt")]),
            json!(["docs"]),
            json!(["missing"]),
            json!(["large.bin", ".env"]),
            json!([]),
            json!(vec![".env"; MOST_FILES + 1]),
            Value::Null,
        ] {
            assert!(read(bad.clone()).is_err(), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
