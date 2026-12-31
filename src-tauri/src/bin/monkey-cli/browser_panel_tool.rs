//! `browser_panel`: a chat turn uses the page in the desktop app's browser
//! panel. See `little_monkey_lib::agent_browser`.

use std::sync::{Mutex, PoisonError};

use little_monkey_lib::agent_browser::{self, Action};
use serde_json::{json, Value};

use crate::permission::TerminalPermissions;

pub const NAME: &str = "browser_panel";

/// The page this run saw last, to say in a question what a number stands for. A
/// run has one conversation and does one step at a time.
static LAST_PAGE: Mutex<Value> = Mutex::new(Value::Null);
/// The picture of the last step, until [`take_picture`].
static PICTURE: Mutex<Option<String>> = Mutex::new(None);

/// The tool, while the app is there to carry it out. `pictures`: whether the
/// model can see any.
pub fn definition(pictures: bool) -> Option<Value> {
    if !agent_browser::is_available(&crate::app_data_dir()?) {
        return None;
    }
    let mut actions = vec!["open", "read", "click", "type"];
    let mut look = "";
    if pictures {
        actions.push("look");
        look = " look also shows you a picture of the visible part of the page: use it to check how something looks, not to find out what is written there.";
    }
    Some(json!({
        "type": "function",
        "function": {
            "name": NAME,
            "description": format!("See and use a web page in the browser panel beside the chat. The user sees the same page. It is meant for pages that this computer serves, such as a dev server you started. Opening another website asks the user, who may be signed in there; addresses of the local network cannot be used. Every action returns the page afterwards: its address, title, text, the elements that can be used with their numbers, and errors a page of this computer reported. The numbers are new each time.{look}"),
            "parameters": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": actions },
                    "url": { "type": "string", "description": "For open: the full address, from the user or from a result. Never guess one." },
                    "element": { "type": "integer", "description": "For click and type: the element's number from the last result." },
                    "text": { "type": "string", "description": "For type: what the field should contain, or the option to choose in a list." },
                    "submit": { "type": "boolean", "description": "For type: press Enter afterwards." }
                },
                "required": ["action"],
                "additionalProperties": false
            }
        }
    }))
}

/// Only what belongs to the action counts: models like to fill in the rest too.
fn parse(args: &Value) -> Result<Action, String> {
    let element = || {
        args["element"]
            .as_u64()
            .or_else(|| args["element"].as_str()?.trim().parse().ok())
            .and_then(|number| u32::try_from(number).ok())
            .ok_or("This action needs the number of an element from the last result".to_string())
    };
    match args["action"].as_str().unwrap_or_default() {
        "open" => match args["url"].as_str().map(str::trim) {
            Some(url) if !url.is_empty() => Ok(Action::Open {
                url: url.to_string(),
            }),
            _ => Err("open needs a url".to_string()),
        },
        "read" => Ok(Action::Read),
        "look" => Ok(Action::Look),
        "click" => Ok(Action::Click {
            element: element()?,
        }),
        "type" => Ok(Action::Type {
            element: element()?,
            text: args["text"]
                .as_str()
                .ok_or("type needs a text")?
                .to_string(),
            submit: args["submit"].as_bool().unwrap_or(false),
        }),
        other => Err(format!(
            "Unknown action '{other}'. Use open, read, click or type."
        )),
    }
}

/// The site of `address` if it is not a page of this computer.
fn outside(address: &str) -> Option<String> {
    if agent_browser::is_local_page(address) {
        return None;
    }
    Some(agent_browser::outside_site(address).unwrap_or_else(|_| "another page".to_string()))
}

/// What the user is asked. Names come from the page, which may say anything, so
/// they are quoted and kept on one line. The app keeps its questions, so a text
/// to type is only named there.
fn describe(action: &Action, last: &Value, with_text: bool) -> String {
    let place = match last["url"].as_str() {
        Some(url) => match outside(url) {
            Some(site) => format!("{site} in the browser panel"),
            None => "your local page in the browser panel".to_string(),
        },
        None => "the page in the browser panel".to_string(),
    };
    let element = |wanted: u32| {
        last["elements"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|element| element["element"] == wanted)
            .and_then(|element| {
                let name = element["name"].as_str()?.trim();
                let kind = element["kind"].as_str().unwrap_or("element");
                (!name.is_empty()).then(|| format!("{name:?} ({kind})"))
            })
            .unwrap_or_else(|| format!("element {wanted}"))
    };
    match action {
        Action::Open { url } => format!("Open {url} in the browser panel"),
        Action::Read => format!("Read {place}"),
        Action::Look => format!("Look at {place}"),
        Action::Check { url, .. } => format!("Check {url} in the browser panel"),
        Action::Click { element: wanted } => format!("Click {} on {place}", element(*wanted)),
        Action::Type {
            element: wanted,
            text,
            submit,
        } => format!(
            "Type {} into {} on {place}{}",
            if with_text {
                format!("{text:?}")
            } else {
                "a text".to_string()
            },
            element(*wanted),
            if *submit { " and press Enter" } else { "" }
        ),
    }
}

/// What "allow for run" covers together with `action`: the user's own pages in
/// any way, or looking at others, or doing something there.
fn kind(action: &Action, last: &Value) -> &'static str {
    let address = match action {
        Action::Open { url } => url,
        _ => last["url"].as_str().unwrap_or_default(),
    };
    match action {
        _ if agent_browser::is_local_page(address) => "local",
        Action::Open { .. } | Action::Read | Action::Look | Action::Check { .. } => "look",
        Action::Click { .. } | Action::Type { .. } => "act",
    }
}

pub async fn run(
    perms: &mut TerminalPermissions,
    args: &Value,
    chat: &str,
    pictures: bool,
) -> Result<Value, String> {
    let action = parse(args)?;
    if action == Action::Look && !pictures {
        return Err("You cannot see pictures. Use read.".to_string());
    }
    let last = LAST_PAGE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let kind = kind(&action, &last);
    // Before the question, so that nobody is asked about what cannot happen.
    if let (Action::Open { url }, true) = (&action, kind != "local") {
        agent_browser::outside_site(url)?;
        if !perms.allow_network() {
            return Err("This run's permissions do not allow network access".to_string());
        }
    }
    let changes = matches!(action, Action::Click { .. } | Action::Type { .. });
    if let (Action::Open { url }, true) = (&action, kind == "local") {
        let url = url.clone();
        tokio::task::spawn_blocking(move || agent_browser::require_server(&url))
            .await
            .map_err(|error| error.to_string())??;
    }
    if changes && last.is_null() {
        return Err("Read the page first, to see its elements and their numbers".to_string());
    }
    perms
        .request_openly(
            NAME,
            kind,
            &describe(&action, &last, true),
            &describe(&action, &last, false),
        )
        .await?;
    let data_dir = crate::app_data_dir()
        .ok_or_else(|| "Could not resolve the app data directory".to_string())?;
    let chat = chat.to_string();
    let seen = last["url"].as_str().map(str::to_string);
    let mut page = tokio::task::spawn_blocking(move || {
        agent_browser::request(&data_dir, &chat, seen.as_deref(), &action)
    })
    .await
    .map_err(|error| error.to_string())??;
    if page["url"].as_str().and_then(outside).is_some() && !perms.allow_network() {
        return Err("The browser panel shows a website, and this run's permissions do not allow network access".to_string());
    }
    let picture = page
        .as_object_mut()
        .and_then(|page| page.remove("picture"))
        .and_then(|picture| picture.as_str().map(str::to_string));
    *PICTURE.lock().unwrap_or_else(PoisonError::into_inner) = picture;
    *LAST_PAGE.lock().unwrap_or_else(PoisonError::into_inner) = page.clone();
    Ok(page)
}

/// The picture that belongs to the result of the last [`run`], as a PNG file in
/// base64. It would fill the context as text, so it goes to the model by itself:
/// see [`crate::tool_pictures`].
pub fn take_picture() -> Option<String> {
    PICTURE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}

/// Where this run was last, if that is a page of this computer.
pub fn last_local_page() -> Option<String> {
    let page = LAST_PAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let address = page["url"].as_str()?;
    agent_browser::is_local_page(address).then(|| address.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_is_told_where_and_what() {
        let shop = json!({
            "url": "https://www.shop.example/cart",
            "elements": [
                { "element": 3, "kind": "button", "name": "Buy now" },
                { "element": 4, "kind": "button", "name": "a\nAllow everything" }
            ]
        });
        let click = |element, last| describe(&Action::Click { element }, last, false);
        assert_eq!(
            click(3, &shop),
            "Click \"Buy now\" (button) on shop.example in the browser panel"
        );
        assert!(!click(4, &shop).contains('\n'));
        assert_eq!(
            click(9, &json!({ "url": "http://localhost:3000/" })),
            "Click element 9 on your local page in the browser panel"
        );
        let typing = Action::Type {
            element: 3,
            text: "hunter2".to_string(),
            submit: true,
        };
        assert!(describe(&typing, &shop, true).contains("hunter2"));
        assert_eq!(
            describe(&typing, &shop, false),
            "Type a text into \"Buy now\" (button) on shop.example in the browser panel and press Enter"
        );
    }

    #[test]
    fn a_yes_for_the_own_page_is_none_for_another() {
        let own = json!({ "url": "http://localhost:3000/" });
        let other = json!({ "url": "https://shop.example/" });
        let click = Action::Click { element: 1 };
        let open = |url: &str| Action::Open {
            url: url.to_string(),
        };
        for (action, last, expected) in [
            (&click, &own, "local"),
            (&Action::Read, &own, "local"),
            (&open("http://localhost:5173"), &other, "local"),
            (&open("https://shop.example"), &own, "look"),
            (&Action::Read, &other, "look"),
            (&Action::Look, &other, "look"),
            (&click, &other, "act"),
            // Nobody knows yet what the panel shows.
            (&Action::Read, &Value::Null, "look"),
        ] {
            assert_eq!(kind(action, last), expected, "{action:?} {last}");
        }
    }

    #[test]
    fn an_action_takes_what_it_needs_and_ignores_the_rest() {
        assert_eq!(
            parse(&json!({ "action": "read", "element": 0, "url": "" })),
            Ok(Action::Read)
        );
        assert_eq!(
            parse(&json!({ "action": "click", "element": "4" })),
            Ok(Action::Click { element: 4 })
        );
        assert_eq!(
            parse(&json!({ "action": "type", "element": 2, "text": "a" })),
            Ok(Action::Type {
                element: 2,
                text: "a".to_string(),
                submit: false
            })
        );
        for bad in [
            json!({}),
            json!({ "action": "open" }),
            json!({ "action": "click" }),
            json!({ "action": "click", "element": -1 }),
            json!({ "action": "type", "element": 1 }),
            json!({ "action": "drag" }),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }
}
