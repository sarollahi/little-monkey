//! Reads the chats that the person chose, and no others.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use super::dataset::{ChatTranscript, Message, OTHER_ROLE};
use super::problem::{Outcome, Problem};

pub fn read(database: &Connection, id: &str) -> Outcome<Option<ChatTranscript>> {
    let read = || -> rusqlite::Result<Option<ChatTranscript>> {
        let title = database
            .query_row(
                "SELECT title FROM sessions WHERE session_id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(title) = title else {
            return Ok(None);
        };
        let messages = database
            .prepare(
                "SELECT role, content, metadata_json FROM messages
                  WHERE session_id = ?1 ORDER BY ordinal",
            )?
            .query_map([id], |row| {
                let role: String = row.get(0)?;
                let metadata: Option<Vec<u8>> = row.get(2)?;
                Ok(Message {
                    role: match role.as_str() {
                        "tool" => OTHER_ROLE.to_string(),
                        _ if metadata.is_some_and(|json| is_more_than_text(&json)) => {
                            OTHER_ROLE.to_string()
                        }
                        _ => role,
                    },
                    content: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Some(ChatTranscript {
            id: id.to_string(),
            title,
            messages,
        }))
    };
    read().map_err(Problem::storage)
}

/// The names are those of `ChatMessage` in `llamaClient.ts`, and of what
/// `profile_store` makes of a picture.
fn is_more_than_text(metadata: &[u8]) -> bool {
    let Ok(metadata) = serde_json::from_slice::<Value>(metadata) else {
        return true;
    };
    let some = |key: &str| {
        metadata
            .get(key)
            .and_then(Value::as_array)
            .is_some_and(|list| !list.is_empty())
    };
    let picture = metadata
        .get("contentParts")
        .and_then(Value::as_array)
        .is_some_and(|parts| parts.iter().any(|part| part["type"] != "text"));
    some("tool_calls")
        || some("steps")
        || picture
        || metadata.get("contentArtifact").is_some()
        || metadata.get("peerMail").is_some()
}

/// Opens the profile's database for one question.
pub fn open(database: &Path) -> Outcome<crate::run_ledger::RunLedger> {
    crate::run_ledger::RunLedger::open(database).map_err(Problem::storage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifact_store::ArtifactStore;
    use serde_json::json;

    #[test]
    fn a_chosen_chat_comes_with_its_roles_and_anything_else_is_marked() {
        let folder =
            std::env::temp_dir().join(format!("lm-lora-chats-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let database = folder.join("profile-v1.sqlite3");
        let session = |id: &str, messages: Value| {
            json!({
                "id": id, "title": format!("About {id}"), "createdAt": 1, "updatedAt": 1,
                "pinned": false, "unread": false, "archived": false, "groupId": null,
                "modelTarget": null, "workspacePath": null, "personaId": null,
                "subagentRuns": {}, "messages": messages,
            })
        };
        let call = json!([{"id": "1", "type": "function", "function": {"name": "read", "arguments": "{}"}}]);
        let payload = json!({"activeSessionId": "one", "groups": [], "sessions": [
            session("one", json!([
                {"role": "user", "content": "Hi", "at": 5},
                {"role": "assistant", "content": "Hello", "tool_calls": []},
                {"role": "user", "content": [{"type": "text", "text": "Only text"}]},
                {"role": "user", "content": [{"type": "text", "text": "Look"},
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,iVBORw0KGgo="}}]},
                {"role": "assistant", "content": "", "tool_calls": call},
                {"role": "tool", "content": "42", "tool_call_id": "1"},
                {"role": "assistant", "content": "Mail", "peerMail": {"id": "a", "senderSessionId": "two"}},
            ])),
            session("two", json!([{"role": "user", "content": "Private"}])),
        ]});
        crate::profile_store::save_payload(
            &mut crate::run_ledger::RunLedger::open(&database).unwrap(),
            &ArtifactStore::new(folder.join("artifacts")).unwrap(),
            &payload.to_string(),
        )
        .unwrap();

        let ledger = open(&database).unwrap();
        let chat = read(ledger.connection(), "one").unwrap().unwrap();
        assert_eq!(chat.title, "About one");
        let roles: Vec<_> = chat.messages.iter().map(|m| m.role.as_str()).collect();
        assert_eq!(
            roles,
            ["user", "assistant", "user", OTHER_ROLE, OTHER_ROLE, OTHER_ROLE, OTHER_ROLE]
        );
        assert_eq!(chat.messages[2].content, "Only text");
        assert!(chat.messages.iter().all(|m| m.content != "Private"));
        assert_eq!(read(ledger.connection(), "three"), Ok(None));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
