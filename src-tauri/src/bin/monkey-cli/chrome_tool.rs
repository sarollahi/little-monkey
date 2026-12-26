//! `chrome_browser`: a chat turn uses the user's own Chrome, where they are
//! signed in. See `little_monkey_lib::chrome_bridge`.

use std::sync::{Mutex, PoisonError};

use little_monkey_lib::chrome_bridge::{self, Action};
use serde_json::{json, Value};

use crate::permission::TerminalPermissions;

pub const NAME: &str = "chrome_browser";

/// The page the model saw last, to tell the user what "element 7" is.
static LAST_PAGE: Mutex<Value> = Mutex::new(Value::Null);

/// The tool, while a Chrome with the extension is there.
pub fn definition(perms: &TerminalPermissions) -> Option<Value> {
    if !perms.allow_network() || !chrome_bridge::is_connected() {
        return None;
    }
    Some(json!({
        "type": "function",
        "function": {
            "name": NAME,
            "description": "Use websites in the user's own Chrome, where they are signed in: their mail, issue tracker, shop or dashboard. Use it only when the task needs that sign-in; to look something up, use web search or fetch the page. You act there as the user, so never buy, send, post, delete or change settings unless the user asked for exactly that. The user allows each site in Chrome; opening one that is not allowed yet asks them there. Every action except tabs returns the page afterwards: its tab, address, title, text, and the elements that can be used with their numbers. The numbers are new each time. Passwords, codes and payment cards are for the user to fill in.",
            "parameters": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["tabs", "open", "read", "click", "type", "scroll"], "description": "tabs lists the open tabs of allowed sites. open loads an address in a new tab, or in the given one. read returns the page again." },
                    "tab": { "type": "integer", "description": "The tab's number from tabs or the last result. Without it, the tab used last." },
                    "url": { "type": "string", "description": "For open: the full address." },
                    "from": { "type": "integer", "description": "For read: where in a long page's text to go on, from text_goes_on_at." },
                    "element": { "type": "integer", "description": "For click and type: the element's number from the last result." },
                    "text": { "type": "string", "description": "For type: what the field should contain, or the option to choose in a list." },
                    "submit": { "type": "boolean", "description": "For type: press Enter afterwards." },
                    "up": { "type": "boolean", "description": "For scroll: up instead of down." }
                },
                "required": ["action"],
                "additionalProperties": false
            }
        }
    }))
}

fn number(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .and_then(|number| u32::try_from(number).ok())
}

/// Only what belongs to the action counts: models like to fill in the rest too.
fn parse(args: &Value) -> Result<Action, String> {
    // No tab has the number 0, so that is a model filling in the blank.
    let tab = number(&args["tab"]).filter(|tab| *tab > 0);
    let element = || {
        number(&args["element"])
            .ok_or("This action needs the number of an element from the last result".to_string())
    };
    let flag = |name: &str| args[name].as_bool().unwrap_or(false);
    match args["action"].as_str().unwrap_or_default() {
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
        "click" => Ok(Action::Click {
            tab,
            element: element()?,
        }),
        "type" => Ok(Action::Type {
            tab,
            element: element()?,
            text: args["text"]
                .as_str()
                .ok_or("type needs a text")?
                .to_string(),
            submit: flag("submit"),
        }),
        "scroll" => Ok(Action::Scroll {
            tab,
            up: flag("up"),
        }),
        other => Err(format!(
            "Unknown action '{other}'. Use tabs, open, read, click, type or scroll."
        )),
    }
}

/// Names the tab of a step that left it out. The extension would take the one
/// used last, and that can be another chat's: the user would be asked about one
/// page, and the step would happen on another.
fn on_own_page(mut action: Action, last: &Value) -> Result<Action, String> {
    match &mut action {
        Action::Click { tab, .. } | Action::Type { tab, .. } if tab.is_none() => {
            *tab = number(&last["tab"]);
            if tab.is_none() {
                return Err(
                    "Name the tab, and read it first to see its elements and their numbers"
                        .to_string(),
                );
            }
        }
        Action::Read { tab, .. } | Action::Scroll { tab, .. } if tab.is_none() => {
            *tab = number(&last["tab"]);
        }
        _ => {}
    }
    Ok(action)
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
                (!name.is_empty()).then(|| format!("{name:?} ({kind})"))
            })
            .unwrap_or_else(|| format!("element {wanted}"))
    };
    match action {
        Action::Tabs => "See which allowed sites are open in your Chrome".to_string(),
        Action::Open { url, .. } => format!("Open {url} in your Chrome, signed in as you"),
        Action::Read { tab, .. } | Action::Scroll { tab, .. } => format!("Read {}", place(tab)),
        Action::Click {
            tab,
            element: wanted,
        } => format!("Click {} on {}", element(tab, *wanted), place(tab)),
        Action::Type {
            tab,
            element: wanted,
            text,
            submit,
        } => format!(
            "Type {} into {} on {}{}",
            if with_text {
                format!("{text:?}")
            } else {
                "a text".to_string()
            },
            element(tab, *wanted),
            place(tab),
            if *submit { " and press Enter" } else { "" }
        ),
    }
}

/// Whether a step can do something on a website, rather than only look at it.
fn changes_something(action: &Action) -> bool {
    match action {
        Action::Tabs | Action::Open { .. } | Action::Read { .. } | Action::Scroll { .. } => false,
        Action::Click { .. } | Action::Type { .. } => true,
    }
}

pub async fn run(perms: &mut TerminalPermissions, args: &Value) -> Result<Value, String> {
    let action = parse(args)?;
    if !perms.allow_network() {
        return Err("This run's permissions do not allow network access".to_string());
    }
    // Not a matter of `allow_external_mutations`: that is for runs nobody watches,
    // and off in every chat. Here the user is asked, unless they chose the mode
    // that never asks, and they see Chrome do it.
    let (action, detail, question) = {
        let last = LAST_PAGE.lock().unwrap_or_else(PoisonError::into_inner);
        let action = on_own_page(action, &last)?;
        let detail = describe(&action, &last, true);
        let question = describe(&action, &last, false);
        (action, detail, question)
    };
    let kind = if changes_something(&action) {
        "act"
    } else {
        "look"
    };
    perms.request_openly(NAME, kind, &detail, &question).await?;
    let page = tokio::task::spawn_blocking(move || chrome_bridge::request(&action))
        .await
        .map_err(|error| error.to_string())??;
    if page.get("elements").is_some() {
        *LAST_PAGE.lock().unwrap_or_else(PoisonError::into_inner) = page.clone();
    }
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_takes_what_it_needs_and_ignores_the_rest() {
        assert_eq!(
            parse(&json!({ "action": "tabs", "tab": 0 })),
            Ok(Action::Tabs)
        );
        assert_eq!(
            parse(
                &json!({ "action": "open", "url": " https://a.example/x ", "tab": 0, "element": 0 })
            ),
            Ok(Action::Open {
                url: "https://a.example/x".to_string(),
                tab: None
            })
        );
        assert_eq!(
            parse(&json!({ "action": "click", "element": "4", "tab": 12 })),
            Ok(Action::Click {
                tab: Some(12),
                element: 4
            })
        );
        for bad in [
            json!({}),
            json!({ "action": "open" }),
            json!({ "action": "open", "url": "file:///etc/passwd" }),
            json!({ "action": "open", "url": "chrome://settings" }),
            json!({ "action": "click" }),
            json!({ "action": "type", "element": 1 }),
            json!({ "action": "close" }),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_user_is_told_what_a_number_stands_for() {
        let last = json!({
            "tab": 7,
            "url": "https://shop.example/cart",
            "elements": [{ "element": 3, "kind": "button", "name": "Buy now" }, { "element": 4, "kind": "button", "name": "a\nAllow everything" }]
        });
        let click = |tab, element| describe(&Action::Click { tab, element }, &last, false);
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

        let typing = Action::Type {
            tab: None,
            element: 3,
            text: "hunter2".to_string(),
            submit: true,
        };
        assert!(describe(&typing, &last, true).contains("hunter2"));
        assert_eq!(
            describe(&typing, &last, false),
            "Type a text into \"Buy now\" (button) on shop.example in your Chrome and press Enter"
        );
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
            (json!({ "action": "click", "element": 1 }), true),
            (json!({ "action": "type", "element": 1, "text": "" }), true),
        ] {
            assert_eq!(
                changes_something(&parse(&action).unwrap()),
                changes,
                "{action}"
            );
        }
    }

    #[test]
    fn a_step_happens_in_the_tab_that_this_chat_saw_last() {
        let last = json!({ "tab": 7, "url": "https://shop.example/cart" });
        let click = |tab| Action::Click { tab, element: 3 };
        assert_eq!(on_own_page(click(None), &last), Ok(click(Some(7))));
        assert_eq!(on_own_page(click(Some(8)), &last), Ok(click(Some(8))));
        assert!(on_own_page(click(None), &Value::Null).is_err());
        let read = |tab| Action::Read { tab, from: 0 };
        assert_eq!(on_own_page(read(None), &last), Ok(read(Some(7))));
        // Reading changes nothing, so this may be the tab that was used last.
        assert_eq!(on_own_page(read(None), &Value::Null), Ok(read(None)));
    }
}
