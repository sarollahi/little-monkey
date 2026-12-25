//! `browser_panel`: a chat turn uses the page in the desktop app's browser
//! panel. See `little_monkey_lib::agent_browser`.

use little_monkey_lib::agent_browser::{self, Action};
use serde_json::{json, Value};

use crate::permission::TerminalPermissions;

pub const NAME: &str = "browser_panel";

/// The tool, while the app is there to carry it out.
pub fn definition() -> Option<Value> {
    if !agent_browser::is_available(&crate::app_data_dir()?) {
        return None;
    }
    Some(json!({
        "type": "function",
        "function": {
            "name": NAME,
            "description": "See and use a page that this computer serves, such as a dev server you started, in the browser panel beside the chat. The user sees the same page. Every action returns the page afterwards: its address, title, text, the elements that can be used with their numbers, and errors the page reported. The numbers are new each time. Pages on the internet cannot be used.",
            "parameters": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["open", "read", "click", "type"] },
                    "url": { "type": "string", "description": "For open: the full address, such as http://localhost:5173/cart." },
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

fn describe(action: &Action) -> String {
    match action {
        Action::Open { url } => format!("Open {url} in the browser panel and use it"),
        Action::Read => "Read the page in the browser panel".to_string(),
        Action::Click { element } => format!("Click element {element} in the browser panel"),
        Action::Type {
            element,
            text,
            submit,
        } => format!(
            "Type \"{text}\" into element {element} in the browser panel{}",
            if *submit { " and press Enter" } else { "" }
        ),
    }
}

pub async fn run(perms: &mut TerminalPermissions, args: &Value) -> Result<Value, String> {
    let action = parse(args)?;
    // Before the question, so that nobody is asked about what cannot happen.
    if let Action::Open { url } = &action {
        agent_browser::require_local_page(url)?;
    }
    perms.request(NAME, &describe(&action)).await?;
    let data_dir = crate::app_data_dir()
        .ok_or_else(|| "Could not resolve the app data directory".to_string())?;
    tokio::task::spawn_blocking(move || agent_browser::request(&data_dir, &action))
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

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
