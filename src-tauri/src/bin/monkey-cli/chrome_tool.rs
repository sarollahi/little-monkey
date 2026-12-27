//! `chrome_browser`: a chat turn uses the user's own Chrome, where they are
//! signed in. See `little_monkey_lib::chrome_bridge`.

use std::sync::{Mutex, PoisonError};

use little_monkey_lib::chrome_bridge::{self, Action, How, Place, Seen};
use serde_json::{json, Value};

use crate::permission::TerminalPermissions;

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
}

/// The tool, while a Chrome with the extension is there. `pictures`: whether the
/// model can see any.
pub fn definition(perms: &TerminalPermissions, pictures: bool) -> Option<Value> {
    if !perms.allow_network() || !chrome_bridge::is_connected() {
        return None;
    }
    Some(describe_tool(Means {
        control: chrome_bridge::has_control(),
        pictures,
    }))
}

fn describe_tool(means: Means) -> Value {
    let mut actions = vec!["tabs", "open", "read", "click", "type", "scroll"];
    let mut more = String::new();
    let mut properties = json!({
        "tab": { "type": "integer", "description": "The tab's number from tabs or the last result. Without it, the tab used last." },
        "url": { "type": "string", "description": "For open: the full address." },
        "from": { "type": "integer", "description": "For read: where in a long page's text to go on, from text_goes_on_at." },
        "element": { "type": "integer", "description": "For click and type: the element's number from the last result." },
        "text": { "type": "string", "description": "For type: what the field should contain, or the option to choose in a list." },
        "submit": { "type": "boolean", "description": "For type: press Enter afterwards." },
        "up": { "type": "boolean", "description": "For scroll: up instead of down." }
    });
    if means.control {
        actions.extend(["hover", "drag", "press"]);
        more.push_str(" hover moves the mouse over an element, such as a menu that opens then. drag pulls one element onto another. press presses a key where the cursor is. type without an element types where the cursor is, for editors whose text field has no number. Prefer click and type with an element's number: they need no mouse.");
        properties["element"]["description"] =
            json!("For click, type, hover and drag: the element's number from the last result.");
        properties["how"] = json!({ "type": "string", "enum": ["double", "right"], "description": "For click: a double click, or a click with the right button." });
        properties["to_element"] =
            json!({ "type": "integer", "description": "For drag: the element to drop it on." });
        properties["key"] = json!({ "type": "string", "description": "For press: such as Escape, Enter, ArrowDown, Shift+Tab or Ctrl+A. Ctrl is Command on a Mac." });
        properties["times"] = json!({ "type": "integer", "description": "For press: how often." });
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
    properties["action"] = json!({ "type": "string", "enum": actions, "description": "tabs lists the open tabs of allowed sites. open loads an address in a new tab, or in the given one. read returns the page again." });
    json!({
        "type": "function",
        "function": {
            "name": NAME,
            "description": format!("Use websites in the user's own Chrome, where they are signed in: their mail, issue tracker, shop or dashboard. Use it only when the task needs that sign-in; to look something up, use web search or fetch the page. You act there as the user, so never buy, send, post, delete or change settings unless the user asked for exactly that. The user allows each site in Chrome; opening one that is not allowed yet asks them there. Every action except tabs returns the page afterwards: its tab, address, title, text, and the elements that can be used with their numbers. The numbers are new each time. Passwords, codes and payment cards are for the user to fill in.{more}"),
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
    let action = args["action"].as_str().unwrap_or_default();
    if !means.control && ["look", "hover", "drag", "press"].contains(&action) {
        return Err("Pictures, mouse and keyboard are turned off. The user can turn them on under Settings → Chrome.".to_string());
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
        Action::Read { tab, .. } | Action::Scroll { tab, .. } | Action::Look { tab } => {
            *tab = tab.or(own);
        }
        Action::Click { tab, .. }
        | Action::Type { tab, .. }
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
        | Action::Click { tab, .. }
        | Action::Type { tab, .. }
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
            (Some(site), _) => format!("{site} in your Chrome"),
            (None, Some(tab)) => format!("tab {tab} of your Chrome"),
            (None, None) => "the last used tab of your Chrome".to_string(),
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
        Action::Tabs => "See which allowed sites are open in your Chrome".to_string(),
        Action::Open { url, .. } => format!("Open {url} in your Chrome, signed in as you"),
        Action::Read { tab, .. } | Action::Scroll { tab, .. } | Action::Target { tab, .. } => {
            format!("Read {}", place(tab))
        }
        Action::Look { tab } => format!("Take a picture of {}", place(tab)),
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

/// Whether a step can do something on a website, rather than only look at it.
fn changes_something(action: &Action) -> bool {
    match action {
        Action::Tabs
        | Action::Open { .. }
        | Action::Read { .. }
        | Action::Scroll { .. }
        | Action::Look { .. }
        | Action::Target { .. }
        | Action::Hover { .. } => false,
        Action::Click { .. } | Action::Type { .. } | Action::Drag { .. } | Action::Press { .. } => {
            true
        }
    }
}

async fn ask_chrome(action: Action) -> Result<Value, String> {
    tokio::task::spawn_blocking(move || chrome_bridge::request(&action))
        .await
        .map_err(|error| error.to_string())?
}

/// Looks up what a step would meet. It is told to the user, not to the model, and
/// only for the page that the model has seen.
async fn look_up(action: Action, last: &Value) -> Result<Action, String> {
    let places = unknown_places(&action);
    let tab = tab_of(&action);
    if !places.is_empty() && number(&last["tab"]) != tab {
        return Err("Read this tab first".to_string());
    }
    let mut found = Vec::new();
    for Place { element, x, y } in places {
        let there = ask_chrome(Action::Target { tab, element, x, y }).await?;
        found.push(serde_json::from_value(there).map_err(|error| error.to_string())?);
    }
    Ok(with_seen(action, found))
}

pub async fn run(
    perms: &mut TerminalPermissions,
    args: &Value,
    pictures: bool,
) -> Result<Value, String> {
    let means = Means {
        control: chrome_bridge::has_control(),
        pictures,
    };
    let action = parse(args, means)?;
    if !perms.allow_network() {
        return Err("This run's permissions do not allow network access".to_string());
    }
    let last = LAST_PAGE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let action = look_up(on_own_page(action, &last)?, &last).await?;
    let kind = if changes_something(&action) {
        "act"
    } else {
        "look"
    };
    // Not a matter of `allow_external_mutations`: that is for runs nobody watches,
    // and off in every chat. Here the user is asked, unless they chose the mode
    // that never asks, and they see Chrome do it.
    perms
        .request_openly(
            NAME,
            kind,
            &describe(&action, &last, true),
            &describe(&action, &last, false),
        )
        .await?;
    let mut page = ask_chrome(action).await?;
    let picture = page
        .as_object_mut()
        .and_then(|page| page.remove("picture"))
        .and_then(|picture| picture.as_str().map(str::to_string));
    *PICTURE.lock().unwrap_or_else(PoisonError::into_inner) = picture;
    if page.get("elements").is_some() {
        *LAST_PAGE.lock().unwrap_or_else(PoisonError::into_inner) = page.clone();
    }
    Ok(page)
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
    };
    const BLIND: Means = Means {
        control: true,
        pictures: false,
    };
    const ALL: Means = Means {
        control: true,
        pictures: true,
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
        ] {
            assert!(parse(&bad, PLAIN).is_err(), "{bad}");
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
        assert_eq!(offered(BLIND), (9, false, true));
        assert_eq!(offered(ALL), (10, true, true));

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
            "Click \"Buy now\" (button) on shop.example in your Chrome"
        );
        assert_eq!(click(Some(7), 3), click(None, 3));
        assert_eq!(click(Some(8), 3), "Click element 3 on tab 8 of your Chrome");
        assert_eq!(
            click(None, 9),
            "Click element 9 on shop.example in your Chrome"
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
            "Type a text into \"Buy now\" (button) on shop.example in your Chrome and press Enter"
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
        let end = "on shop.example in your Chrome";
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
            "Take a picture of shop.example in your Chrome"
        );
        // A numbered element has its name from the page that the model read.
        assert!(unknown_places(&click(None, 3)).is_empty());
    }

    #[test]
    fn clicking_and_typing_are_more_than_looking() {
        for (action, changes) in [
            (json!({ "action": "tabs" }), false),
            (
                json!({ "action": "open", "url": "https://a.example" }),
                false,
            ),
            (json!({ "action": "read" }), false),
            (json!({ "action": "scroll" }), false),
            (json!({ "action": "look" }), false),
            (json!({ "action": "hover", "element": 1 }), false),
            (json!({ "action": "click", "element": 1 }), true),
            (json!({ "action": "type", "element": 1, "text": "" }), true),
            (
                json!({ "action": "drag", "element": 1, "to_element": 2 }),
                true,
            ),
            (json!({ "action": "press", "key": "Enter" }), true),
        ] {
            assert_eq!(
                changes_something(&parse(&action, ALL).unwrap()),
                changes,
                "{action}"
            );
        }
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
            look_up(hover, &last).await,
            Err("Read this tab first".to_string())
        );
        assert_eq!(
            look_up(click(Some(8), 3), &last).await,
            Ok(click(Some(8), 3))
        );
    }
}
