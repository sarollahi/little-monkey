//! Taking back what a turn changed in a folder on another computer, or in WSL.
//!
//! The files as they were before stay there: `monkey runner tools` keeps them with
//! the same code that keeps them here. The chat's checkpoint on this computer has no
//! files of its own. It says where they are, and undoing asks the other computer.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::checkpoints;
use crate::recipes::RemoteWorkspaceSnapshot;

/// Where the other computer keeps the files, in its data folder. Apart from the
/// checkpoints of its own chats, so that neither pushes out the other's.
pub const FOLDER: &str = "remote-checkpoints";

/// The part of a turn that happened on another computer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Elsewhere {
    pub workspace: RemoteWorkspaceSnapshot,
    /// The checkpoints there, oldest first: one for each connection of the turn
    /// that changed something.
    pub checkpoints: Vec<String>,
    /// What was changed, as the other computer names it.
    pub files: Vec<String>,
}

/// What the command line program is asked, to have `action` done there.
fn question(action: &str, workspace: &RemoteWorkspaceSnapshot, ids: &[String]) -> Vec<String> {
    let fixed = ["runner", "turn", action, "--"];
    let place = [workspace.computer.as_str(), workspace.path.as_str()];
    fixed
        .into_iter()
        .chain(place)
        .map(str::to_string)
        .chain(ids.iter().cloned())
        .collect()
}

async fn ask(action: &str, there: &Elsewhere) -> Result<Value, String> {
    let question = question(action, &there.workspace, &there.checkpoints);
    crate::daemon_commands::answer_of(question).await
}

/// Reverts or reapplies the turn there and, once that worked, says so here.
/// `None` if the turn worked on this computer.
pub(crate) async fn switch(base: &Path, id: &str, revert: bool) -> Result<Option<u32>, String> {
    let Some(there) = checkpoints::elsewhere(base, id)? else {
        return Ok(None);
    };
    let files = ask(if revert { "revert" } else { "reapply" }, &there).await?;
    checkpoints::set_reverted(base, id, revert)?;
    Ok(Some(
        files
            .as_u64()
            .and_then(|files| u32::try_from(files).ok())
            .unwrap_or_default(),
    ))
}

/// Puts the files of the other computer into a report about this checkpoint.
pub(crate) async fn with_files(
    base: &Path,
    id: &str,
    action: &str,
    report: impl Serialize,
) -> Result<Value, String> {
    let mut report = serde_json::to_value(report).map_err(|error| error.to_string())?;
    if let Some(there) = checkpoints::elsewhere(base, id)? {
        report["files"] = ask(action, &there).await?;
    }
    Ok(report)
}

/// Compares two turns. Both must have worked in the same place.
pub(crate) async fn compare(base: &Path, a: &str, b: &str) -> Result<Value, String> {
    let there = match (
        checkpoints::elsewhere(base, a)?,
        checkpoints::elsewhere(base, b)?,
    ) {
        (None, None) => {
            let compared = checkpoints::compare_impl(base, a, b)?;
            return serde_json::to_value(compared).map_err(|error| error.to_string());
        }
        (Some(a), Some(b)) if a.workspace == b.workspace => (a, b),
        _ => return Err("These two turns worked on different computers.".to_string()),
    };
    if there.0.checkpoints.len() + there.1.checkpoints.len() != 2 {
        return Err("A turn that lost its connection cannot be compared.".to_string());
    }
    let ids = [there.0.checkpoints, there.1.checkpoints].concat();
    let question = question("compare", &there.0.workspace, &ids);
    let mut compared = crate::daemon_commands::answer_of(question).await?;
    for (side, id) in [("a", a), ("b", b)] {
        // The chat's own words and times, with the files from there.
        let mut own = serde_json::to_value(checkpoints::preview_impl(base, id)?)
            .map_err(|error| error.to_string())?;
        own["files"] = compared[side]["files"].take();
        compared[side] = own;
    }
    Ok(compared)
}

/// The most text of changes that one answer carries; the app reads 4 MiB of it.
const MOST_CHANGED_TEXT: usize = 2 * 1024 * 1024;

/// Leaves out the lines of further changes once `left` is used up. The app then
/// says that the change is too large to show.
fn shorten(report: &mut Value, left: &mut usize) {
    if report["lines"].is_array() && report["truncated"].is_boolean() {
        let size = report["lines"].to_string().len();
        if size > *left {
            report["lines"] = json!([]);
            report["truncated"] = json!(true);
        } else {
            *left -= size;
        }
        return;
    }
    match report {
        Value::Array(parts) => parts.iter_mut().for_each(|part| shorten(part, left)),
        Value::Object(parts) => parts.values_mut().for_each(|part| shorten(part, left)),
        _ => {}
    }
}

/// The other computer's part: does `action` with the checkpoints it keeps in `base`.
pub fn carry_out(base: &Path, action: &str, ids: &[String]) -> Result<Value, String> {
    for id in ids {
        // A connection that broke may have left its checkpoint open.
        if checkpoints::finished_impl(base, id)?.is_none() {
            return Err(
                "The files as they were before that turn are no longer kept there.".to_string(),
            );
        }
    }
    let files = |report: Value| report["files"].as_array().cloned().unwrap_or_default();
    let collect = |look: &dyn Fn(&str) -> Result<Value, String>| -> Result<Value, String> {
        let mut all = Vec::new();
        for id in ids {
            all.extend(files(look(id)?));
        }
        Ok(Value::Array(all))
    };
    let mut done = 0;
    let mut report = match action {
        // The newest first: a file in two of them ends as the oldest found it.
        "revert" => {
            for id in ids.iter().rev() {
                done += checkpoints::revert_impl(base, id)?;
            }
            Ok(json!(done))
        }
        "reapply" => {
            for id in ids {
                done += checkpoints::reapply_impl(base, id)?;
            }
            Ok(json!(done))
        }
        "preview" => collect(&|id| Ok(json!(checkpoints::preview_impl(base, id)?))),
        "simulate" => collect(&|id| Ok(json!(checkpoints::simulate_restore_impl(base, id)?))),
        "compare" => match ids {
            [a, b] => Ok(json!(checkpoints::compare_impl(base, a, b)?)),
            _ => Err("Two turns are compared, not more or less.".to_string()),
        },
        other => Err(format!("'{other}' cannot be done with a turn")),
    }?;
    let mut left = MOST_CHANGED_TEXT;
    shorten(&mut report, &mut left);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_too_large_to_send_says_so_and_smaller_ones_stay() {
        let change = |text: &str| json!({ "lines": [text], "truncated": false, "added": 1 });
        let mut report = json!([
            { "path": "a", "diff": change("short") },
            { "path": "b", "diff": change(&"x".repeat(100)) },
            { "path": "c", "diff": null, "between": change("also short") },
        ]);
        shorten(&mut report, &mut 60);
        assert_eq!(report[0]["diff"], change("short"));
        assert_eq!(
            report[1]["diff"],
            json!({ "lines": [], "truncated": true, "added": 1 })
        );
        assert_eq!(report[2]["between"], change("also short"));
    }
}
