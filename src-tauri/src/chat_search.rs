//! Lets the agent look something up in the user's older chats.
//!
//! Read-only, and off unless the user turns it on: with a cloud model, what is
//! found here leaves the machine as part of the conversation. A turn sees the
//! chats the user's own search shows with the same folders open, which are the
//! chats of those folders and the chats of none. It never sees its own chat,
//! which it already has.

use std::path::PathBuf;

use rusqlite::{params_from_iter, types::Value};
use serde::Serialize;

use crate::run_ledger::RunLedger;

const DEFAULT_CHATS: usize = 5;
const MAX_CHATS: usize = 10;
const MATCHES_PER_CHAT: usize = 3;
/// Enough rows to fill `MAX_CHATS` when a few chats have most of the matches.
const MAX_ROWS: usize = 200;
const MAX_TERMS: usize = 16;
const MESSAGES_PER_READ: usize = 30;
const MAX_MESSAGE_CHARS: usize = 4_000;
const MAX_READ_CHARS: usize = 24_000;

/// Which chats one turn may look into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatSearchScope {
    pub database: PathBuf,
    /// The chat the turn belongs to.
    pub current_chat: String,
    pub folders: Vec<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct FoundChat {
    pub chat_id: String,
    pub title: String,
    pub last_message: String,
    pub archived: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub matches: Vec<FoundMessage>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct FoundMessage {
    /// Its place in the chat, for `read_chat`.
    pub message: i64,
    pub from: String,
    pub date: String,
    pub text: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ChatExcerpt {
    pub chat_id: String,
    pub title: String,
    pub messages: Vec<FoundMessage>,
    /// Where to go on reading, if there is more.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_message: Option<i64>,
}

/// Searches the scope's chats, best match first, or lists the latest chats if
/// there is nothing to search for.
pub fn search_chats(
    scope: &ChatSearchScope,
    query: &str,
    max_chats: Option<usize>,
) -> Result<Vec<FoundChat>, String> {
    let ledger = open(scope)?;
    let max_chats = max_chats.unwrap_or(DEFAULT_CHATS).clamp(1, MAX_CHATS);
    let terms = terms(query);
    if terms.is_empty() {
        return latest(&ledger, scope, max_chats);
    }
    // Models ask in sentences. All words together is the better answer when
    // there is one, and any of them is better than nothing.
    let mut found = matching(&ledger, scope, &terms.join(" AND "), max_chats)?;
    if found.is_empty() && terms.len() > 1 {
        found = matching(&ledger, scope, &terms.join(" OR "), max_chats)?;
    }
    Ok(found)
}

/// One stretch of a chat, from message `from` on.
pub fn read_chat(scope: &ChatSearchScope, chat_id: &str, from: i64) -> Result<ChatExcerpt, String> {
    let ledger = open(scope)?;
    let (allowed, mut values) = in_scope(scope);
    values.extend([
        Value::Text(chat_id.to_string()),
        Value::Integer(from.max(0)),
        Value::Integer(MESSAGES_PER_READ as i64 + 1),
    ]);
    let rows = rows(
        &ledger,
        &format!(
            "SELECT d.session_id, d.title, d.archived, m.ordinal, d.role, d.content, d.occurred_at_ms
               FROM messages m
               JOIN profile_search_documents d
                 ON d.source_kind = 'message' AND d.source_id = m.message_id
              WHERE {allowed} AND d.session_id = ? AND m.ordinal >= ?
              ORDER BY m.ordinal LIMIT ?"
        ),
        values,
    )?;
    let Some(first) = rows.first() else {
        // Does not say which: that a chat of another folder exists is not this
        // turn's business.
        return Err(format!(
            "There is no older chat \"{chat_id}\" with a message {from} here."
        ));
    };
    let mut excerpt = ChatExcerpt {
        chat_id: first.chat_id.clone(),
        title: first.title.clone(),
        messages: Vec::new(),
        next_message: None,
    };
    let mut chars = 0;
    for row in rows {
        let message = row.message(MAX_MESSAGE_CHARS);
        chars += message.text.chars().count();
        if excerpt.messages.len() == MESSAGES_PER_READ
            || (chars > MAX_READ_CHARS && !excerpt.messages.is_empty())
        {
            excerpt.next_message = Some(message.message);
            break;
        }
        excerpt.messages.push(message);
    }
    Ok(excerpt)
}

fn matching(
    ledger: &RunLedger,
    scope: &ChatSearchScope,
    terms: &str,
    max_chats: usize,
) -> Result<Vec<FoundChat>, String> {
    let (allowed, mut values) = in_scope(scope);
    // Only the words of a chat, not the index's own columns, which would make
    // "user" match every message a user wrote.
    values.push(Value::Text(format!("{{content title}} : ({terms})")));
    let rows = rows(
        ledger,
        &format!(
            "SELECT d.session_id, d.title, d.archived, m.ordinal, d.role,
                    snippet(profile_search_fts, 0, '', '', ' … ', 48), d.occurred_at_ms
               FROM profile_search_fts
               JOIN profile_search_documents d ON d.rowid = profile_search_fts.rowid
               JOIN messages m ON m.message_id = d.source_id
              WHERE {allowed} AND profile_search_fts MATCH ?
              ORDER BY bm25(profile_search_fts), d.occurred_at_ms DESC
              LIMIT {MAX_ROWS}"
        ),
        values,
    )?;
    let mut chats: Vec<FoundChat> = Vec::new();
    for row in rows {
        let at = chats.iter().position(|chat| chat.chat_id == row.chat_id);
        let at = match at {
            Some(at) => at,
            None if chats.len() < max_chats => {
                chats.push(row.chat());
                chats.len() - 1
            }
            None => continue,
        };
        let chat = &mut chats[at];
        chat.last_message = chat.last_message.clone().max(day(row.at_ms));
        if chat.matches.len() < MATCHES_PER_CHAT {
            chat.matches.push(row.message(MAX_MESSAGE_CHARS));
        }
    }
    Ok(chats)
}

fn latest(
    ledger: &RunLedger,
    scope: &ChatSearchScope,
    max_chats: usize,
) -> Result<Vec<FoundChat>, String> {
    let (allowed, values) = in_scope(scope);
    let rows = rows(
        ledger,
        &format!(
            "SELECT d.session_id, d.title, d.archived, 0, '', '', max(d.occurred_at_ms) AS last
               FROM profile_search_documents d
              WHERE {allowed}
              GROUP BY d.session_id ORDER BY last DESC LIMIT {max_chats}"
        ),
        values,
    )?;
    Ok(rows.iter().map(Row::chat).collect())
}

/// The condition every query starts with, and its values.
fn in_scope(scope: &ChatSearchScope) -> (String, Vec<Value>) {
    let folders = vec!["?"; scope.folders.len()].join(", ");
    let mut values = vec![Value::Text(scope.current_chat.clone())];
    values.extend(scope.folders.iter().cloned().map(Value::Text));
    (
        format!(
            "d.source_kind = 'message' AND d.role IN ('user', 'assistant') AND d.session_id <> ?
             AND (d.workspace_path IS NULL OR d.workspace_path IN ({folders}))"
        ),
        values,
    )
}

struct Row {
    chat_id: String,
    title: String,
    archived: bool,
    ordinal: i64,
    role: String,
    text: String,
    at_ms: i64,
}

impl Row {
    fn chat(&self) -> FoundChat {
        FoundChat {
            chat_id: self.chat_id.clone(),
            title: self.title.clone(),
            last_message: day(self.at_ms),
            archived: self.archived,
            matches: Vec::new(),
        }
    }

    fn message(&self, max_chars: usize) -> FoundMessage {
        let mut text: String = self.text.chars().take(max_chars).collect();
        if text.len() < self.text.len() {
            text.push_str(" … [shortened]");
        }
        FoundMessage {
            message: self.ordinal,
            from: self.role.clone(),
            date: day(self.at_ms),
            text,
        }
    }
}

fn open(scope: &ChatSearchScope) -> Result<RunLedger, String> {
    RunLedger::open(&scope.database).map_err(|error| error.to_string())
}

fn rows(ledger: &RunLedger, sql: &str, values: Vec<Value>) -> Result<Vec<Row>, String> {
    let read = || -> rusqlite::Result<Vec<Row>> {
        ledger
            .connection()
            .prepare(sql)?
            .query_map(params_from_iter(values), |row| {
                Ok(Row {
                    chat_id: row.get(0)?,
                    title: row.get(1)?,
                    archived: row.get::<_, i64>(2)? != 0,
                    ordinal: row.get(3)?,
                    role: row.get(4)?,
                    text: row.get(5)?,
                    at_ms: row.get(6)?,
                })
            })?
            .collect()
    };
    read().map_err(|error| format!("Older chats could not be searched: {error}"))
}

/// Every word as a literal, so nothing in a query is read as search syntax.
fn terms(query: &str) -> Vec<String> {
    query
        .split(|c: char| c.is_whitespace() || c == '\0')
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .take(MAX_TERMS)
        .map(|word| format!("\"{}\"", word.replace('"', "\"\"")))
        .collect()
}

fn day(at_ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at_ms)
        .map(|at| at.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifact_store::ArtifactStore;
    use serde_json::{json, Value as Json};
    use std::sync::atomic::{AtomicU32, Ordering};

    const DAY: i64 = 86_400_000;

    fn chat(id: &str, folder: Option<&str>, day: i64, messages: &[(&str, &str)]) -> Json {
        json!({
            "id": id, "title": format!("About {id}"), "createdAt": day * DAY, "updatedAt": day * DAY,
            "pinned": false, "unread": false, "archived": id == "old", "groupId": null,
            "modelTarget": null, "workspacePath": folder, "personaId": null, "subagentRuns": {},
            "messages": messages.iter().map(|(role, content)| json!({
                "role": role, "content": content, "createdAt": day * DAY,
            })).collect::<Vec<_>>(),
        })
    }

    /// Removed again with everything in it.
    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn store(sessions: Vec<Json>) -> (Folder, ChatSearchScope) {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = Folder(std::env::temp_dir().join(format!(
            "little-monkey-chat-search-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        std::fs::create_dir_all(&dir.0).unwrap();
        let database = dir.0.join("profile-v1.sqlite3");
        let artifacts = ArtifactStore::new(dir.0.join("artifacts")).unwrap();
        let payload =
            json!({ "activeSessionId": sessions[0]["id"], "groups": [], "sessions": sessions });
        crate::profile_store::save_payload(
            &mut RunLedger::open(&database).unwrap(),
            &artifacts,
            &payload.to_string(),
        )
        .unwrap();
        let scope = ChatSearchScope {
            database,
            current_chat: "now".into(),
            folders: vec!["/work/shop".into()],
        };
        (dir, scope)
    }

    fn ids(chats: &[FoundChat]) -> Vec<&str> {
        chats.iter().map(|chat| chat.chat_id.as_str()).collect()
    }

    fn shop() -> (Folder, ChatSearchScope) {
        let here = Some("/work/shop");
        store(vec![
            chat(
                "now",
                here,
                9,
                &[("user", "What did we decide about the rounding?")],
            ),
            chat(
                "old",
                here,
                2,
                &[
                    ("user", "How should rounding work?"),
                    ("tool", "rounding in a tool result"),
                    ("assistant", "Decided: rounding happens once, on the total."),
                ],
            ),
            chat("free", None, 5, &[("user", "Rounding numbers in general")]),
            chat(
                "secret",
                Some("/work/bank"),
                6,
                &[("user", "rounding at the bank")],
            ),
        ])
    }

    #[test]
    fn finds_chats_of_the_open_folder_and_of_none_but_not_its_own() {
        let (_dir, scope) = shop();
        let mut found = search_chats(&scope, "rounding", None).unwrap();
        found.sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
        assert_eq!(ids(&found), ["free", "old"]);
        assert_eq!(
            (found[1].last_message.as_str(), found[1].archived),
            ("1970-01-03", true)
        );
        // Tool results are not part of what was said.
        assert_eq!(found[1].matches.len(), 2);

        let nowhere = ChatSearchScope {
            folders: vec![],
            ..scope
        };
        assert_eq!(
            ids(&search_chats(&nowhere, "rounding", None).unwrap()),
            ["free"]
        );
    }

    #[test]
    fn prefers_all_words_and_falls_back_to_any() {
        let (_dir, scope) = shop();
        let all = search_chats(&scope, "decided rounding total", None).unwrap();
        assert_eq!(ids(&all), ["old"]);
        assert_eq!(all[0].matches[0].message, 2);
        let any = search_chats(&scope, "what about numbers, please?", None).unwrap();
        assert!(ids(&any).contains(&"free"), "{any:?}");
        // The index's own columns are not text to search.
        assert!(search_chats(&scope, "assistant", None).unwrap().is_empty());
        // Search syntax is only text here.
        assert!(search_chats(&scope, "\"x* OR NEAR( role:user", Some(3)).is_ok());
    }

    #[test]
    fn lists_the_latest_chats_when_there_is_nothing_to_search_for() {
        let (_dir, scope) = shop();
        assert_eq!(
            ids(&search_chats(&scope, " ? ", None).unwrap()),
            ["free", "old"]
        );
        assert_eq!(ids(&search_chats(&scope, "", Some(1)).unwrap()), ["free"]);
    }

    #[test]
    fn reads_a_long_chat_in_parts() {
        let long = "word ".repeat(1_000);
        let messages: Vec<_> = (0..12).map(|_| ("user", long.as_str())).collect();
        let (_dir, scope) = store(vec![chat("long", None, 3, &messages)]);
        let first = read_chat(&scope, "long", 0).unwrap();
        assert!(first.messages[0].text.ends_with("[shortened]"));
        let next = first.next_message.unwrap();
        assert_eq!(next as usize, first.messages.len());
        let mut seen = first.messages.len();
        let mut from = Some(next);
        while let Some(at) = from {
            let part = read_chat(&scope, "long", at).unwrap();
            assert_eq!(part.messages[0].message, at);
            seen += part.messages.len();
            from = part.next_message;
        }
        assert_eq!(seen, 12);
    }

    #[test]
    fn refuses_to_read_what_it_would_not_find() {
        let (_dir, scope) = shop();
        assert_eq!(read_chat(&scope, "old", 0).unwrap().messages.len(), 2);
        for id in ["secret", "now", "missing"] {
            assert!(
                read_chat(&scope, id, 0)
                    .unwrap_err()
                    .contains("no older chat"),
                "{id}"
            );
        }
    }
}
