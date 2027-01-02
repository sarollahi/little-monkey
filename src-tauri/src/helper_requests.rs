//! One of our processes carries out what another one asks for.
//!
//! They meet in a private directory. `helper.json` says which process answers
//! there, a request is a file, and so is its answer. No port is opened, and only
//! the user's own programs can reach the directory.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::m4_runtime::atomic_write_private;
use crate::process_tree::ProcessIdentity;

const HELPER_FILE: &str = "helper.json";
const REQUEST: &str = ".request.json";
const ANSWER: &str = ".answer.json";
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(200);
/// How often a request looks whether anybody is still there to answer it.
const LOOK_AFTER_HELPER: Duration = Duration::from_secs(1);

pub(crate) type Answer = Result<serde_json::Value, String>;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Helper {
    pid: u32,
    start_time: u64,
}

// ------------------------------------------------------------ who is asking

/// When the process that answers in `directory` started, if it still runs. The
/// unit differs between systems, but later is always more.
pub(crate) fn helper_since(directory: &Path) -> Option<u64> {
    let bytes = fs::read(directory.join(HELPER_FILE)).ok()?;
    let Helper { pid, start_time } = serde_json::from_slice(&bytes).ok()?;
    ProcessIdentity { pid, start_time }
        .is_running()
        .then_some(start_time)
}

/// Has the helper carry out `action`, and blocks until it answers. Ask
/// [`helper_since`] first: nobody may be there.
pub(crate) fn request(
    directory: &Path,
    action: &impl Serialize,
    timeout: Duration,
    helper: &str,
) -> Answer {
    let id = uuid::Uuid::new_v4().simple().to_string();
    let request = directory.join(format!("{id}{REQUEST}"));
    let answer = directory.join(format!("{id}{ANSWER}"));
    let bytes = serde_json::to_vec(action).map_err(|error| error.to_string())?;
    atomic_write_private(&request, &bytes, true)?;

    let deadline = Instant::now() + timeout;
    let mut looked = Instant::now();
    let result = loop {
        if let Ok(bytes) = fs::read(&answer) {
            break serde_json::from_slice::<Answer>(&bytes)
                .map_err(|error| format!("{helper}'s answer could not be read: {error}"))
                .and_then(|answer| answer);
        }
        if Instant::now() >= deadline {
            break Err(format!("{helper} did not answer"));
        }
        // Nobody will answer any more. Whether the action was carried out is not
        // known, so it is not repeated here.
        if looked.elapsed() >= LOOK_AFTER_HELPER {
            looked = Instant::now();
            if helper_since(directory).is_none() && !answer.is_file() {
                break Err(format!("{helper} closed the connection. The step may have happened, so look before you try it again"));
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = fs::remove_file(&request);
    let _ = fs::remove_file(&answer);
    result
}

// ---------------------------------------------------------- who is answering

/// Makes this process the one that answers in `directory`.
pub(crate) fn open(directory: &Path) -> Result<(), String> {
    // What an earlier process did not get to is nobody's request any more.
    let _ = fs::remove_dir_all(directory);
    let own = ProcessIdentity::of(std::process::id())
        .ok_or("This process could not be identified".to_string())?;
    let helper = Helper {
        pid: own.pid,
        start_time: own.start_time,
    };
    let bytes = serde_json::to_vec(&helper).map_err(|error| error.to_string())?;
    atomic_write_private(&directory.join(HELPER_FILE), &bytes, true)
}

/// Whether [`open`] still holds: somebody may have removed the directory.
pub(crate) fn is_open(directory: &Path) -> bool {
    directory.join(HELPER_FILE).is_file()
}

/// Takes the requests out of `directory`, each with the id to [`answer`] to. None
/// is ever handed out twice.
pub(crate) fn take<A: DeserializeOwned>(directory: &Path) -> Vec<(String, A)> {
    waiting(directory)
        .into_iter()
        .filter_map(|(id, path)| {
            let bytes = fs::read(&path);
            let _ = fs::remove_file(&path);
            let action = bytes.map_err(|error| error.to_string()).and_then(|bytes| {
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())
            });
            match action {
                Ok(action) => Some((id, action)),
                Err(error) => {
                    let _ = answer(directory, &id, &Err(error));
                    None
                }
            }
        })
        .collect()
}

pub(crate) fn answer(directory: &Path, id: &str, answer: &Answer) -> Result<(), String> {
    if id.is_empty() || !id.chars().all(|ch| ch.is_ascii_alphanumeric()) {
        return Err("This is not the id of a request".to_string());
    }
    let bytes = serde_json::to_vec(answer).map_err(|error| error.to_string())?;
    atomic_write_private(&directory.join(format!("{id}{ANSWER}")), &bytes, true)
}

/// Answers in `directory` for as long as this process runs.
pub(crate) fn serve<A: DeserializeOwned>(
    directory: &Path,
    mut carry_out: impl FnMut(A) -> Answer,
) -> Result<(), String> {
    open(directory)?;
    loop {
        for (id, action) in take(directory) {
            let _ = answer(directory, &id, &carry_out(action));
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

fn waiting(directory: &Path) -> Vec<(String, PathBuf)> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            Some((name.strip_suffix(REQUEST)?.to_string(), entry.path()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_carried_out_once_and_leaves_nothing_behind() {
        let data = std::env::temp_dir().join(format!("lm-helper-{}", uuid::Uuid::new_v4()));
        let directory = data.join("panel");
        assert_eq!(helper_since(&directory), None);
        open(&directory).unwrap();
        assert!(is_open(&directory) && helper_since(&directory).is_some());

        let served = directory.clone();
        let helper = std::thread::spawn(move || loop {
            if let Some((id, action)) = take::<String>(&served).pop() {
                assert!(take::<String>(&served).is_empty());
                answer(&served, &id, &Ok(serde_json::json!({ "title": "Shop" }))).unwrap();
                return action;
            }
            std::thread::sleep(Duration::from_millis(10));
        });
        let answered = request(&directory, &"read", Duration::from_secs(10), "The panel");
        assert_eq!(answered.unwrap()["title"], "Shop");
        assert_eq!(helper.join().unwrap(), "read");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);

        assert_eq!(
            request(&directory, &"read", Duration::ZERO, "The panel").unwrap_err(),
            "The panel did not answer"
        );
        assert!(answer(&directory, "../x", &Ok(serde_json::Value::Null)).is_err());
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn a_request_does_not_wait_for_a_helper_that_is_gone() {
        let directory = std::env::temp_dir().join(format!("lm-helper-{}", uuid::Uuid::new_v4()));
        open(&directory).unwrap();
        let gone = std::thread::spawn({
            let directory = directory.clone();
            move || {
                std::thread::sleep(Duration::from_millis(300));
                fs::remove_file(directory.join(HELPER_FILE)).unwrap();
            }
        });
        let begun = Instant::now();
        let answered = request(&directory, &"read", Duration::from_secs(60), "Chrome");
        assert!(answered.unwrap_err().contains("closed the connection"));
        assert!(begun.elapsed() < Duration::from_secs(20));
        gone.join().unwrap();
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn a_request_that_makes_no_sense_is_answered_too() {
        let directory = std::env::temp_dir().join(format!("lm-helper-{}", uuid::Uuid::new_v4()));
        open(&directory).unwrap();
        fs::write(directory.join(format!("a1{REQUEST}")), "{").unwrap();
        assert!(take::<String>(&directory).is_empty());
        let answered: Answer =
            serde_json::from_slice(&fs::read(directory.join(format!("a1{ANSWER}"))).unwrap())
                .unwrap();
        assert!(answered.is_err());
        let _ = fs::remove_dir_all(&directory);
    }
}
