//! `ios_simulator`: a chat turn runs and uses an app in the iOS Simulator. See
//! `little_monkey_lib::ios_simulator`.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use little_monkey_lib::ios_simulator::{self, Action, Screen};
use serde_json::{json, Value};

use crate::permission::TerminalPermissions;

pub const NAME: &str = "ios_simulator";

/// The screen the model saw last, which the number of an element refers to.
static LAST_SCREEN: Mutex<Option<Screen>> = Mutex::new(None);

/// The tool, on a Mac with Xcode.
pub fn definition() -> Option<Value> {
    ios_simulator::tools().map(|tools| describe_tool(tools.can_touch()))
}

fn describe_tool(can_touch: bool) -> Value {
    let mut actions = vec!["devices", "start", "stop", "install", "launch", "open"];
    let mut description = "Run and check an app in the iOS Simulator of this Mac. The user sees the same screen in the simulator panel. Build the app for the simulator first, for example with xcodebuild and -sdk iphonesimulator; install takes the .app folder that this makes, and opens it.".to_string();
    let mut parameters = json!({
        "device": { "type": "string", "description": "A device's name or id from devices. Without it, the one that runs." },
        "path": { "type": "string", "description": "For install: the absolute path of the .app folder." },
        "app": { "type": "string", "description": "For launch: the identifier of an installed app, such as com.example.shop. Starts it from the beginning." },
        "url": { "type": "string", "description": "For open: a web address or a link of an app, such as shop://cart." },
    });
    if can_touch {
        actions.extend(["read", "tap", "type", "scroll", "home"]);
        description += " Every action except devices and stop returns what is on the screen: texts and controls with their numbers, which are new each time.";
        parameters["element"] = json!({ "type": "integer", "description": "For tap: the element's number from the last result." });
        parameters["text"] = json!({ "type": "string", "description": "For type: goes to the field that has the cursor. Tap it first." });
        parameters["submit"] =
            json!({ "type": "boolean", "description": "For type: press Return afterwards." });
        parameters["direction"] = json!({ "type": "string", "enum": ["up", "down", "left", "right"], "description": "For scroll: down shows what is further down." });
    }
    parameters["action"] = json!({ "type": "string", "enum": actions });
    json!({
        "type": "function",
        "function": {
            "name": NAME,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": parameters,
                "required": ["action"],
                "additionalProperties": false
            }
        }
    })
}

/// Only what belongs to the action counts: models like to fill in the rest too.
fn parse(args: &Value) -> Result<Action, String> {
    let text = |name: &str| {
        args[name]
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
            .ok_or_else(|| format!("This action needs {name}"))
    };
    match args["action"].as_str().unwrap_or_default() {
        "devices" => Ok(Action::Devices),
        "start" => Ok(Action::Start),
        "stop" => Ok(Action::Stop),
        "install" => Ok(Action::Install {
            path: PathBuf::from(text("path")?),
        }),
        "launch" => Ok(Action::Launch { app: text("app")? }),
        "open" => Ok(Action::OpenUrl { url: text("url")? }),
        "read" => Ok(Action::Read),
        "tap" => Ok(Action::Tap {
            element: args["element"]
                .as_u64()
                .or_else(|| args["element"].as_str()?.trim().parse().ok())
                .and_then(|number| usize::try_from(number).ok())
                .ok_or("tap needs the number of an element from the last result")?,
        }),
        "type" => Ok(Action::Type {
            text: args["text"]
                .as_str()
                .ok_or("type needs a text")?
                .to_string(),
            submit: args["submit"].as_bool().unwrap_or(false),
        }),
        "scroll" => Ok(Action::Scroll {
            direction: text("direction")?,
        }),
        "home" => Ok(Action::Home),
        other => Err(format!("Unknown action '{other}'")),
    }
}

/// What the user is asked, or `None` for what only looks.
fn question(action: &Action, last: Option<&Screen>) -> Option<String> {
    let what = match action {
        Action::Devices | Action::Read => return None,
        Action::Start => "Start a device".to_string(),
        Action::Stop => "Shut the device down".to_string(),
        Action::Install { path } => format!("Install and open {}", path.display()),
        Action::Launch { app } => format!("Open the app {app}"),
        Action::OpenUrl { url } => format!("Open {url}"),
        Action::Tap { element } => match last.and_then(|screen| screen.describe(*element)) {
            Some(name) => format!("Tap {name}"),
            None => format!("Tap element {element}"),
        },
        Action::Type { text, submit } => format!(
            "Type {text:?}{}",
            if *submit { " and press Return" } else { "" }
        ),
        Action::Scroll { direction } => format!("Scroll {direction}"),
        Action::Home => "Go to the home screen".to_string(),
    };
    Some(format!("{what} in the iOS Simulator"))
}

pub async fn run(perms: &mut TerminalPermissions, args: &Value) -> Result<Value, String> {
    let action = parse(args)?;
    let asked = question(
        &action,
        LAST_SCREEN
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref(),
    );
    if let Some(asked) = asked {
        perms.request(NAME, &asked).await?;
    }
    let device = args["device"].as_str().map(str::to_string);
    tokio::task::spawn_blocking(move || {
        let tools = ios_simulator::tools().ok_or("The iOS Simulator needs a Mac with Xcode")?;
        // Held until the step is done: two at once would mix up the numbers.
        let mut last = LAST_SCREEN.lock().unwrap_or_else(PoisonError::into_inner);
        tools.carry_out(&action, device.as_deref(), &mut last)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_needs_axe_is_offered_only_with_it() {
        let actions = |can_touch| {
            describe_tool(can_touch)["function"]["parameters"]["properties"]["action"]["enum"]
                .to_string()
        };
        assert!(!actions(false).contains("tap") && actions(false).contains("install"));
        assert!(actions(true).contains("tap"));
        assert_eq!(definition().is_some(), ios_simulator::tools().is_some());
    }

    #[test]
    fn an_action_takes_what_it_needs_and_only_looking_asks_nobody() {
        let tap = parse(&json!({ "action": "tap", "element": "4", "text": "" })).unwrap();
        assert_eq!(tap, Action::Tap { element: 4 });
        assert_eq!(
            question(&tap, None).unwrap(),
            "Tap element 4 in the iOS Simulator"
        );
        let read = parse(&json!({ "action": "read", "element": 0 })).unwrap();
        assert_eq!((read.clone(), question(&read, None)), (Action::Read, None));
        for bad in [
            json!({}),
            json!({ "action": "tap" }),
            json!({ "action": "install", "path": " " }),
            json!({ "action": "erase" }),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }
}
