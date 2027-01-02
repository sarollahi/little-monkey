//! The agent of a chat renames, pins or archives a chat.
//!
//! The app's window keeps the chats and writes all of them at once, so a chat
//! that the resident runner changed in the file would be overwritten a moment
//! later. The runner asks the window instead, as it does for a page in the
//! browser panel: see [`crate::helper_requests`]. What may be asked is the list
//! below. Nothing here reads a chat, and nothing deletes one.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{mpsc, Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Runtime};

use crate::helper_requests::{self, Answer};

const DIRECTORY: &str = "chat-requests";
/// Has the window change a chat.
const CHANGE_EVENT: &str = "chats://change";
const WINDOW_TIMEOUT: Duration = Duration::from_secs(15);
/// Longer than the window may take.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    Rename { title: String },
    Pin,
    Unpin,
    Archive,
    Unarchive,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    chat: String,
    change: Change,
}

// ---------------------------------------------------------------- the runner

/// Whether the desktop app is there to answer.
pub fn is_available(data_dir: &Path) -> bool {
    helper_requests::helper_since(&data_dir.join(DIRECTORY)).is_some()
}

/// Has the app change `chat`, and blocks until it has.
pub fn request(data_dir: &Path, chat: &str, change: &Change) -> Result<(), String> {
    if !is_available(data_dir) {
        return Err("The Little Monkey window is closed, so no chat can be changed".to_string());
    }
    let request = Request {
        chat: chat.to_string(),
        change: change.clone(),
    };
    let directory = data_dir.join(DIRECTORY);
    helper_requests::request(&directory, &request, ANSWER_TIMEOUT, "The app").map(|_| ())
}

// ------------------------------------------------------------------- the app

type Waiting = HashMap<String, mpsc::Sender<Result<(), String>>>;

static WAITING: Mutex<Option<Waiting>> = Mutex::new(None);

fn with_waiting<T>(work: impl FnOnce(&mut Waiting) -> T) -> T {
    let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
    work(waiting.get_or_insert_with(Waiting::default))
}

/// What the window gets to hear.
#[derive(Clone, Serialize)]
struct Asked {
    id: String,
    chat: String,
    #[serde(flatten)]
    change: Change,
}

/// Answers requests for as long as the app runs.
pub(crate) fn serve<R: Runtime>(app: tauri::AppHandle<R>) {
    std::thread::spawn(move || {
        let Some(data_dir) = crate::app_paths::data_dir() else {
            return;
        };
        let served = helper_requests::serve(&data_dir.join(DIRECTORY), |request: Request| {
            carry_out(request, WINDOW_TIMEOUT, |asked| {
                app.emit(CHANGE_EVENT, asked)
                    .map_err(|error| error.to_string())
            })
        });
        if let Err(error) = served {
            eprintln!("chat requests: an agent cannot change chats: {error}");
        }
    });
}

fn carry_out(
    request: Request,
    timeout: Duration,
    tell_window: impl FnOnce(Asked) -> Result<(), String>,
) -> Answer {
    let (sender, answer) = mpsc::channel();
    let id = uuid::Uuid::new_v4().to_string();
    with_waiting(|waiting| waiting.insert(id.clone(), sender));
    let told = tell_window(Asked {
        id: id.clone(),
        chat: request.chat,
        change: request.change,
    });
    let done = told.and_then(|()| {
        answer
            .recv_timeout(timeout)
            .map_err(|_| {
                "The app's window did not answer. Whether the chat was changed is not known."
                    .to_string()
            })
            .and_then(|done| done)
    });
    with_waiting(|waiting| waiting.remove(&id));
    done.map(|()| serde_json::Value::Null)
}

/// What became of a change, from the window.
#[tauri::command]
pub async fn chat_change_done(id: String, error: Option<String>) -> Result<(), String> {
    // Nobody waits for it any more after the time is over.
    if let Some(waiting) = with_waiting(|waiting| waiting.remove(&id)) {
        let _ = waiting.send(error.map_or(Ok(()), Err));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rename() -> Request {
        Request {
            chat: "chat-1".to_string(),
            change: Change::Rename {
                title: "Shop".to_string(),
            },
        }
    }

    fn answer_with(error: Option<&str>) -> Answer {
        let error = error.map(str::to_string);
        carry_out(rename(), Duration::from_secs(10), |asked| {
            let heard = serde_json::to_value(&asked).unwrap();
            assert_eq!(heard["chat"], "chat-1");
            assert_eq!(heard["change"], "rename");
            assert_eq!(heard["title"], "Shop");
            std::thread::spawn(move || {
                tauri::async_runtime::block_on(chat_change_done(asked.id, error))
            });
            Ok(())
        })
    }

    #[test]
    fn the_runner_hears_what_became_of_a_change() {
        assert!(answer_with(None).is_ok());
        assert_eq!(
            answer_with(Some("No such chat")).unwrap_err(),
            "No such chat"
        );
    }

    #[test]
    fn a_window_that_does_not_answer_is_no_success() {
        let silent = carry_out(rename(), Duration::ZERO, |_| Ok(()));
        assert!(silent.unwrap_err().contains("did not answer"));
        let gone = carry_out(rename(), Duration::from_secs(10), |_| {
            Err("gone".to_string())
        });
        assert_eq!(gone.unwrap_err(), "gone");
    }

    #[test]
    fn only_the_listed_changes_can_be_asked_for() {
        let read = |text: &str| serde_json::from_str::<Request>(text);
        assert_eq!(
            read(r#"{"chat":"a","change":{"change":"pin"}}"#)
                .unwrap()
                .change,
            Change::Pin
        );
        for refused in [
            r#"{"chat":"a","change":{"change":"delete"}}"#,
            r#"{"chat":"a","change":{"change":"rename"}}"#,
            r#"{"chat":"a","change":{"change":"rename","title":"b","messages":[]}}"#,
            r#"{"chat":"a","path":"/x","change":{"change":"pin"}}"#,
        ] {
            assert!(read(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn without_the_app_the_runner_says_so() {
        let data = std::env::temp_dir().join(format!("lm-chats-{}", uuid::Uuid::new_v4()));
        assert!(!is_available(&data));
        assert!(request(&data, "a", &Change::Pin)
            .unwrap_err()
            .contains("window is closed"));
    }

    #[test]
    fn a_change_travels_from_the_runner_to_the_app() {
        let data = std::env::temp_dir().join(format!("lm-chats-{}", uuid::Uuid::new_v4()));
        let directory = data.join(DIRECTORY);
        helper_requests::open(&directory).unwrap();
        let app = std::thread::spawn(move || loop {
            if let Some((id, asked)) = helper_requests::take::<Request>(&directory).pop() {
                helper_requests::answer(&directory, &id, &Ok(serde_json::Value::Null)).unwrap();
                return asked;
            }
            std::thread::sleep(Duration::from_millis(10));
        });
        request(&data, "chat-1", &rename().change).unwrap();
        assert_eq!(app.join().unwrap(), rename());
        let _ = std::fs::remove_dir_all(&data);
    }
}
