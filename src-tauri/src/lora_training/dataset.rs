//! Turns files and chosen chats into the two files the trainer reads.
//!
//! The run keeps its own copy of what it trained on, so changing the original
//! afterwards changes nothing about the run, and repeating it needs neither the
//! file nor the chat.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::problem::{Outcome, Problem, ProblemCode};

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;
const MAX_EXAMPLES: usize = 50_000;
/// Below this there is nothing to learn from but the wording of a few lines.
pub const MIN_EXAMPLES: usize = 10;
/// A tenth is held back, and no more than this: it is read again at every check.
const MAX_VALIDATION: usize = 100;
/// Bytes per token used for every *estimate* here. Low on purpose: English text
/// has about four, code and most other languages fewer. Only the trainer's own
/// tokenizer knows the real number.
const BYTES_PER_TOKEN: usize = 3;
/// What a chat template adds around one message, about.
const TOKENS_PER_MESSAGE: usize = 8;
const PREVIEW_EXAMPLES: usize = 3;
const PREVIEW_CHARS: usize = 400;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum SourceRequest {
    File { path: PathBuf },
    Chat { id: String },
}

/// The role of a message that text alone does not stand for: a tool's result or
/// the call of one, a picture, or what another chat wrote.
pub const OTHER_ROLE: &str = "other";

/// One chat as it is stored, with the roles `system`, `user`, `assistant` and
/// [`OTHER_ROLE`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatTranscript {
    pub id: String,
    pub title: String,
    pub messages: Vec<Message>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SourceKind {
    File,
    Chat,
}

/// Where a part of the dataset came from, as the run records it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceOrigin {
    pub kind: SourceKind,
    /// The file name or the title of the chat.
    pub label: String,
    /// The full path or the id of the chat.
    pub reference: String,
    /// Of the file's bytes, or of the chat's messages as they were read.
    pub sha256: String,
    pub examples: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DatasetKind {
    Conversations,
    Text,
}

/// Why a record was left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SkipReason {
    /// Not JSON, or JSON without any field that is known here.
    Unknown,
    /// Pictures, tool calls, or a role that a chat template has no place for.
    Unsupported,
    NoAnswer,
    Empty,
    /// The question alone fills the sequence, so there is no room for an answer.
    TooLong,
    Duplicate,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Example {
    Conversation { messages: Vec<Message> },
    Text { text: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DatasetSummary {
    pub kind: DatasetKind,
    /// Of the two files below, which are what the trainer reads.
    pub sha256: String,
    pub train_sha256: String,
    pub validation_sha256: Option<String>,
    pub train_examples: usize,
    pub validation_examples: usize,
    pub bytes: u64,
    /// Estimated, see [`BYTES_PER_TOKEN`].
    pub longest_example_tokens: usize,
    /// Estimated as well: longer than the sequence, so the trainer cuts them.
    pub examples_cut: usize,
    pub skipped: BTreeMap<SkipReason, usize>,
    pub sources: Vec<SourceOrigin>,
}

#[derive(Clone, Debug)]
pub struct Dataset {
    pub summary: DatasetSummary,
    pub train: Vec<u8>,
    pub validation: Vec<u8>,
    pub preview: Vec<Example>,
}

/// What the split and the cut depend on.
#[derive(Clone, Copy, Debug)]
pub struct DatasetOptions {
    pub max_sequence_length: usize,
    pub batch_size: usize,
    pub seed: u32,
}

struct Candidate {
    example: Example,
    /// Examples of one chat repeat its earlier messages. They stay on the same
    /// side of the split, or the held-back part would test what was learned.
    group: String,
    tokens: usize,
}

#[derive(Default)]
struct Collected {
    candidates: Vec<Candidate>,
    skipped: BTreeMap<SkipReason, usize>,
    sources: Vec<SourceOrigin>,
    seen: HashSet<[u8; 32]>,
    bytes: usize,
}

/// `read_chat` returns `None` for a chat that no longer exists. It is called
/// with the ids in `sources` and with nothing else.
pub fn build(
    sources: &[SourceRequest],
    options: DatasetOptions,
    mut read_chat: impl FnMut(&str) -> Outcome<Option<ChatTranscript>>,
) -> Outcome<Dataset> {
    let mut collected = Collected::default();
    let mut used = HashSet::new();
    for source in sources {
        match source {
            SourceRequest::File { path } => {
                let path = path
                    .canonicalize()
                    .map_err(|error| unreadable(path).because(error))?;
                if used.insert(path.to_string_lossy().into_owned()) {
                    collected.add_file(&path, options)?;
                }
            }
            SourceRequest::Chat { id } => {
                if used.insert(format!("chat:{id}")) {
                    let chat = read_chat(id)?
                        .ok_or_else(|| Problem::new(ProblemCode::ChatNotFound).with("chat", id))?;
                    collected.add_chat(&chat, options)?;
                }
            }
        }
    }
    collected.finish(options)
}

fn unreadable(path: &Path) -> Problem {
    Problem::new(ProblemCode::FileUnreadable).with("file", file_name(path))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl Collected {
    fn skip(&mut self, reason: SkipReason) {
        *self.skipped.entry(reason).or_default() += 1;
    }

    fn add(&mut self, example: Example, group: String, options: DatasetOptions) -> Outcome<bool> {
        let (question, whole) = match &example {
            Example::Conversation { messages } => {
                let all: Vec<usize> = messages.iter().map(estimated_tokens).collect();
                let whole = all.iter().sum::<usize>();
                (whole - all.last().copied().unwrap_or(0), whole)
            }
            Example::Text { text } => (0, text.len().div_ceil(BYTES_PER_TOKEN)),
        };
        if question >= options.max_sequence_length {
            self.skip(SkipReason::TooLong);
            return Ok(false);
        }
        let line = serde_json::to_vec(&example).map_err(Problem::storage)?;
        if !self.seen.insert(Sha256::digest(&line).into()) {
            self.skip(SkipReason::Duplicate);
            return Ok(false);
        }
        self.bytes += line.len() + 1;
        if self.candidates.len() >= MAX_EXAMPLES || self.bytes > MAX_TOTAL_BYTES {
            return Err(Problem::new(ProblemCode::DatasetTooLarge)
                .with("examples", MAX_EXAMPLES)
                .with("limitBytes", MAX_TOTAL_BYTES));
        }
        self.candidates.push(Candidate {
            example,
            group,
            tokens: whole,
        });
        Ok(true)
    }

    fn add_file(&mut self, path: &Path, options: DatasetOptions) -> Outcome<()> {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !matches!(extension.as_str(), "jsonl" | "json" | "txt" | "md") {
            return Err(
                Problem::new(ProblemCode::FileTypeUnsupported).with("file", file_name(path))
            );
        }
        let bytes = read_bounded(path)?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|error| unreadable(path).because(error))?
            .trim_start_matches('\u{feff}');
        let reference = path.to_string_lossy().into_owned();
        let mut examples = 0;
        let mut add = |this: &mut Self, found: Result<Example, SkipReason>, place: usize| {
            match found {
                // Its place keeps two records of one file apart.
                Ok(example) => {
                    if this.add(example, format!("{reference}:{place}"), options)? {
                        examples += 1;
                    }
                }
                Err(reason) => this.skip(reason),
            }
            Ok(())
        };
        match extension.as_str() {
            "jsonl" => {
                for (place, line) in text.lines().enumerate() {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let found = serde_json::from_str::<Value>(line)
                        .map_err(|_| SkipReason::Unknown)
                        .and_then(|record| parse_record(&record));
                    add(self, found, place)?;
                }
            }
            "json" => {
                let records: Vec<Value> =
                    serde_json::from_str(text).map_err(|error| unreadable(path).because(error))?;
                for (place, record) in records.iter().enumerate() {
                    add(self, parse_record(record), place)?;
                }
            }
            _ => {
                let limit = options.max_sequence_length * BYTES_PER_TOKEN;
                for (place, text) in passages(text, limit).into_iter().enumerate() {
                    add(self, Ok(Example::Text { text }), place)?;
                }
            }
        }
        self.sources.push(SourceOrigin {
            kind: SourceKind::File,
            label: file_name(path),
            reference: path.to_string_lossy().into_owned(),
            sha256: format!("{:x}", Sha256::digest(&bytes)),
            examples,
        });
        Ok(())
    }

    /// Every answer becomes one example, with as much of the chat before it as
    /// fits. The trainer learns only the last answer of an example.
    fn add_chat(&mut self, chat: &ChatTranscript, options: DatasetOptions) -> Outcome<()> {
        let recorded = serde_json::to_vec(&chat.messages).map_err(Problem::storage)?;
        let mut examples = 0;
        for turns in self.usable_stretches(&chat.messages) {
            for place in (1..turns.len()).step_by(2) {
                let mut from = place - 1;
                let mut tokens: usize = turns[from..=place].iter().map(estimated_tokens).sum();
                while from >= 2 {
                    tokens += turns[from - 2..from].iter().map(estimated_tokens).sum::<usize>();
                    if tokens > options.max_sequence_length {
                        break;
                    }
                    from -= 2;
                }
                let messages = turns[from..=place].to_vec();
                if self.add(
                    Example::Conversation { messages },
                    format!("chat:{}", chat.id),
                    options,
                )? {
                    examples += 1;
                }
            }
        }
        self.sources.push(SourceOrigin {
            kind: SourceKind::Chat,
            label: chat.title.clone(),
            reference: chat.id.clone(),
            sha256: format!("{:x}", Sha256::digest(&recorded)),
            examples,
        });
        Ok(())
    }

    /// Question and answer in turn, without the notices of the app itself. An
    /// exchange that needed a tool or a picture ends a stretch and is left out:
    /// without what the model saw, its answer would teach it to make things up.
    fn usable_stretches(&mut self, messages: &[Message]) -> Vec<Vec<Message>> {
        let mut stretches = vec![Vec::new()];
        let mut messages = messages.iter().filter(|message| message.role != "system").peekable();
        while let Some(first) = messages.next() {
            let mut exchange = vec![first.clone()];
            while let Some(next) = messages.next_if(|next| {
                next.role != "user" || exchange.iter().all(|earlier| earlier.role == "user")
            }) {
                exchange.push(next.clone());
            }
            if exchange.iter().any(|message| message.role == OTHER_ROLE) {
                self.skip(SkipReason::Unsupported);
                stretches.push(Vec::new());
            } else if let Some(stretch) = stretches.last_mut() {
                stretch.extend(exchange);
            }
        }
        stretches
            .into_iter()
            .map(|stretch| normalized(stretch.into_iter()))
            .filter(|turns| !turns.is_empty())
            .collect()
    }

    fn finish(self, options: DatasetOptions) -> Outcome<Dataset> {
        let Self {
            mut candidates,
            skipped,
            sources,
            ..
        } = self;
        if candidates.is_empty() {
            return Err(Problem::new(ProblemCode::DatasetEmpty));
        }
        let texts = candidates
            .iter()
            .filter(|candidate| matches!(candidate.example, Example::Text { .. }))
            .count();
        let kind = match texts {
            0 => DatasetKind::Conversations,
            all if all == candidates.len() => DatasetKind::Text,
            _ => return Err(Problem::new(ProblemCode::DatasetMixed)),
        };
        // The trainer refuses a file with fewer rows than one batch.
        let needed = MIN_EXAMPLES.max(options.batch_size);
        if candidates.len() < needed {
            return Err(Problem::new(ProblemCode::DatasetTooSmall)
                .with("examples", candidates.len())
                .with("needed", needed));
        }

        let held_back = held_back_groups(&candidates, options);
        // In the order of a digest, so that it depends on the content and the
        // seed and not on the order in which the files were picked.
        candidates.sort_by_cached_key(|candidate| order(&candidate_line(candidate), options.seed));
        let (validation, train): (Vec<_>, Vec<_>) = candidates
            .iter()
            .partition(|candidate| held_back.contains(&candidate.group));

        let train_bytes = lines(&train);
        let validation_bytes = lines(&validation);
        let train_sha256 = format!("{:x}", Sha256::digest(&train_bytes));
        let validation_sha256 = (!validation.is_empty())
            .then(|| format!("{:x}", Sha256::digest(&validation_bytes)));
        Ok(Dataset {
            summary: DatasetSummary {
                kind,
                sha256: digest_of(&train_sha256, validation_sha256.as_deref()),
                train_sha256,
                validation_sha256,
                train_examples: train.len(),
                validation_examples: validation.len(),
                bytes: (train_bytes.len() + validation_bytes.len()) as u64,
                longest_example_tokens: candidates.iter().map(|c| c.tokens).max().unwrap_or(0),
                examples_cut: candidates
                    .iter()
                    .filter(|candidate| candidate.tokens > options.max_sequence_length)
                    .count(),
                skipped,
                sources,
            },
            preview: train
                .iter()
                .take(PREVIEW_EXAMPLES)
                .map(|candidate| shortened(&candidate.example))
                .collect(),
            train: train_bytes,
            validation: validation_bytes,
        })
    }
}

/// The digest of a dataset: over the digests of its two files.
pub fn digest_of(train_sha256: &str, validation_sha256: Option<&str>) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!(
            "train {train_sha256}\nvalidation {}\n",
            validation_sha256.unwrap_or("-")
        ))
    )
}

/// Whole groups, a tenth of the examples in all. Empty when that would leave
/// too little to learn from or less than one batch to check with.
fn held_back_groups(candidates: &[Candidate], options: DatasetOptions) -> HashSet<String> {
    let mut sizes: BTreeMap<&str, usize> = BTreeMap::new();
    for candidate in candidates {
        *sizes.entry(&candidate.group).or_default() += 1;
    }
    let mut groups: Vec<(&str, usize)> = sizes.into_iter().collect();
    groups.sort_by_cached_key(|(group, _)| order(group.as_bytes(), options.seed));

    let wanted = candidates
        .len()
        .div_ceil(10)
        .min(MAX_VALIDATION)
        .max(options.batch_size);
    let keep = MIN_EXAMPLES.max(options.batch_size).max(candidates.len() / 2);
    let mut taken = 0;
    let mut held_back = HashSet::new();
    for (group, size) in groups {
        if taken >= wanted {
            break;
        }
        // Skips one long chat rather than giving up on all the short ones.
        if candidates.len() - taken - size >= keep {
            taken += size;
            held_back.insert(group.to_string());
        }
    }
    if taken < options.batch_size {
        held_back.clear();
    }
    held_back
}

fn order(bytes: &[u8], seed: u32) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(seed.to_le_bytes());
    hasher.update(bytes);
    hasher.finalize().into()
}

fn candidate_line(candidate: &Candidate) -> Vec<u8> {
    serde_json::to_vec(&candidate.example).unwrap_or_default()
}

fn lines(candidates: &[&Candidate]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for candidate in candidates {
        bytes.extend(candidate_line(candidate));
        bytes.push(b'\n');
    }
    bytes
}

fn estimated_tokens(message: &Message) -> usize {
    message.content.len().div_ceil(BYTES_PER_TOKEN) + TOKENS_PER_MESSAGE
}

fn read_bounded(path: &Path) -> Outcome<Vec<u8>> {
    let file = fs::File::open(path).map_err(|error| unreadable(path).because(error))?;
    let metadata = file
        .metadata()
        .map_err(|error| unreadable(path).because(error))?;
    if !metadata.is_file() {
        return Err(unreadable(path));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| unreadable(path).because(error))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(Problem::new(ProblemCode::DatasetTooLarge)
            .with("examples", MAX_EXAMPLES)
            .with("limitBytes", MAX_FILE_BYTES));
    }
    Ok(bytes)
}

/// The record shapes in common use: OpenAI `messages`, ShareGPT
/// `conversations`, question and answer, instruction and output, plain `text`.
fn parse_record(record: &Value) -> Result<Example, SkipReason> {
    let text_of = |key: &str| record.get(key).and_then(Value::as_str);
    if record.get("tools").is_some_and(|tools| !tools.is_null()) {
        return Err(SkipReason::Unsupported);
    }
    if let Some(messages) = record.get("messages").and_then(Value::as_array) {
        return conversation(messages, "role", "content");
    }
    if let Some(messages) = record.get("conversations").and_then(Value::as_array) {
        return conversation(messages, "from", "value");
    }
    let pair = |system: Option<&str>, question: String, answer: &str| {
        let mut messages = Vec::new();
        if let Some(system) = system {
            messages.push(message("system", system));
        }
        messages.push(message("user", &question));
        messages.push(message("assistant", answer));
        finish_conversation(messages)
    };
    if let (Some(question), Some(answer)) = (text_of("prompt"), text_of("completion")) {
        return pair(text_of("system"), question.to_string(), answer);
    }
    if let (Some(instruction), Some(answer)) = (text_of("instruction"), text_of("output")) {
        let question = match text_of("input").filter(|input| !input.trim().is_empty()) {
            Some(input) => format!("{instruction}\n\n{input}"),
            None => instruction.to_string(),
        };
        return pair(text_of("system"), question, answer);
    }
    match text_of("text") {
        Some(text) if text.trim().is_empty() => Err(SkipReason::Empty),
        Some(text) => Ok(Example::Text {
            text: text.to_string(),
        }),
        None => Err(SkipReason::Unknown),
    }
}

fn message(role: &str, content: &str) -> Message {
    Message {
        role: role.to_string(),
        content: content.to_string(),
    }
}

fn conversation(entries: &[Value], role_key: &str, text_key: &str) -> Result<Example, SkipReason> {
    let mut messages = Vec::with_capacity(entries.len());
    for entry in entries {
        if entry.get("tool_calls").is_some_and(|calls| !calls.is_null()) {
            return Err(SkipReason::Unsupported);
        }
        let role = match entry.get(role_key).and_then(Value::as_str) {
            Some("user" | "human") => "user",
            Some("assistant" | "gpt") => "assistant",
            // Chat templates take an instruction only at the start.
            Some("system") if messages.is_empty() => "system",
            _ => return Err(SkipReason::Unsupported),
        };
        let content = entry
            .get(text_key)
            .and_then(Value::as_str)
            .ok_or(SkipReason::Unsupported)?;
        messages.push(message(role, content));
    }
    finish_conversation(messages)
}

fn finish_conversation(messages: Vec<Message>) -> Result<Example, SkipReason> {
    if messages.iter().all(|m| m.content.trim().is_empty()) {
        return Err(SkipReason::Empty);
    }
    let messages = normalized(messages.into_iter());
    if messages.is_empty() {
        return Err(SkipReason::NoAnswer);
    }
    Ok(Example::Conversation { messages })
}

/// Question and answer in turn, ending with an answer, because several chat
/// templates raise an error for anything else. Empty if there is no answer to
/// a question.
fn normalized(messages: impl Iterator<Item = Message>) -> Vec<Message> {
    let mut turns: Vec<Message> = Vec::new();
    for message in messages {
        if message.content.trim().is_empty() {
            continue;
        }
        let asked = turns.iter().any(|turn| turn.role == "user");
        if message.role == "assistant" && !asked {
            continue;
        }
        match turns.last_mut() {
            Some(last) if last.role == message.role => {
                last.content.push_str("\n\n");
                last.content.push_str(&message.content);
            }
            _ => turns.push(message),
        }
    }
    while turns.last().is_some_and(|turn| turn.role != "assistant") {
        turns.pop();
    }
    turns
}

/// Paragraphs joined up to `limit` bytes, and one longer than that cut.
fn passages(text: &str, limit: usize) -> Vec<String> {
    let limit = limit.max(64);
    let mut passages: Vec<String> = Vec::new();
    let mut current = String::new();
    let normalized = text.replace("\r\n", "\n");
    for paragraph in normalized.split("\n\n") {
        let mut rest = paragraph.trim();
        if rest.is_empty() {
            continue;
        }
        if !current.is_empty() && current.len() + 2 + rest.len() > limit {
            passages.push(std::mem::take(&mut current));
        }
        while rest.len() > limit {
            let mut end = limit;
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            // Between two words where there is a space.
            let end = rest[..end].rfind(char::is_whitespace).map_or(end, |at| {
                if at == 0 {
                    end
                } else {
                    at
                }
            });
            passages.push(rest[..end].trim().to_string());
            rest = rest[end..].trim_start();
        }
        if !current.is_empty() {
            current.push_str("\n\n");
        }
        current.push_str(rest);
    }
    if !current.is_empty() {
        passages.push(current);
    }
    passages
}

fn shortened(example: &Example) -> Example {
    let short = |text: &str| {
        let mut short: String = text.chars().take(PREVIEW_CHARS).collect();
        if short.len() < text.len() {
            short.push('…');
        }
        short
    };
    match example {
        Example::Conversation { messages } => Example::Conversation {
            messages: messages
                .iter()
                .map(|entry| message(&entry.role, &short(&entry.content)))
                .collect(),
        },
        Example::Text { text } => Example::Text { text: short(text) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const OPTIONS: DatasetOptions = DatasetOptions {
        max_sequence_length: 2048,
        batch_size: 4,
        seed: 42,
    };

    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("lm-lora-dataset-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn file(&self, name: &str, text: &str) -> SourceRequest {
            let path = self.0.join(name);
            fs::write(&path, text).unwrap();
            SourceRequest::File { path }
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn pairs(count: usize) -> String {
        (0..count)
            .map(|n| json!({"prompt": format!("Question {n}"), "completion": format!("Answer {n}")}).to_string() + "\n")
            .collect()
    }

    fn no_chat(id: &str) -> Outcome<Option<ChatTranscript>> {
        panic!("chat {id} was read without being chosen")
    }

    fn read(bytes: &[u8]) -> Vec<Example> {
        std::str::from_utf8(bytes)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    #[test]
    fn a_dataset_is_the_same_bytes_every_time_and_other_ones_for_another_seed() {
        let folder = Folder::new();
        let source = [folder.file("a.jsonl", &pairs(40))];
        let first = build(&source, OPTIONS, no_chat).unwrap();
        let again = build(&source, OPTIONS, no_chat).unwrap();
        assert_eq!(first.train, again.train);
        assert_eq!(first.summary, again.summary);
        assert_eq!(first.summary.train_examples, 36);
        assert_eq!(first.summary.validation_examples, 4);

        let other = build(&source, DatasetOptions { seed: 7, ..OPTIONS }, no_chat).unwrap();
        assert_ne!(first.summary.sha256, other.summary.sha256);
        // The file is the same, and its digest says so.
        assert_eq!(first.summary.sources, other.summary.sources);
    }

    #[test]
    fn nothing_held_back_is_also_trained_on() {
        let folder = Folder::new();
        let doubled = format!("{0}{0}", pairs(30));
        let dataset = build(&[folder.file("a.jsonl", &doubled)], OPTIONS, no_chat).unwrap();
        assert_eq!(dataset.summary.skipped[&SkipReason::Duplicate], 30);
        let train = read(&dataset.train);
        let validation = read(&dataset.validation);
        assert_eq!(train.len() + validation.len(), 30);
        assert!(validation.iter().all(|example| !train.contains(example)));
    }

    #[test]
    fn the_common_record_shapes_become_conversations() {
        let example = |record: Value| parse_record(&record);
        let expected = Example::Conversation {
            messages: vec![message("user", "Hi"), message("assistant", "Hello")],
        };
        for record in [
            json!({"prompt": "Hi", "completion": "Hello"}),
            json!({"instruction": "Hi", "input": "", "output": "Hello"}),
            json!({"messages": [{"role": "user", "content": "Hi"}, {"role": "assistant", "content": "Hello"}]}),
            json!({"conversations": [{"from": "human", "value": "Hi"}, {"from": "gpt", "value": "Hello"}]}),
            // A greeting before the first question, and a question left open.
            json!({"messages": [{"role": "assistant", "content": "Welcome"}, {"role": "user", "content": "Hi"},
                {"role": "assistant", "content": "Hello"}, {"role": "user", "content": "And?"}]}),
        ] {
            assert_eq!(example(record.clone()).as_ref(), Ok(&expected), "{record}");
        }
        assert_eq!(
            example(json!({"text": "Once"})),
            Ok(Example::Text { text: "Once".into() })
        );
    }

    #[test]
    fn a_record_that_cannot_be_used_is_counted_with_its_reason() {
        for (record, reason) in [
            (json!({"question": "Hi"}), SkipReason::Unknown),
            (json!({"text": "  "}), SkipReason::Empty),
            (json!({"messages": [{"role": "user", "content": "Hi"}]}), SkipReason::NoAnswer),
            (json!({"messages": [{"role": "user", "content": [{"type": "image_url"}]}]}), SkipReason::Unsupported),
            (json!({"messages": [{"role": "user", "content": "Hi"}, {"role": "tool", "content": "42"}]}), SkipReason::Unsupported),
            (json!({"messages": [{"role": "user", "content": "Hi"}, {"role": "system", "content": "Stop"},
                {"role": "assistant", "content": "Ok"}]}), SkipReason::Unsupported),
            (json!({"messages": [{"role": "user", "content": "Hi"},
                {"role": "assistant", "content": "", "tool_calls": [{}]}]}), SkipReason::Unsupported),
        ] {
            assert_eq!(parse_record(&record), Err(reason), "{record}");
        }
        let folder = Folder::new();
        let text = format!("{}not json\n\n{}", pairs(20), json!({"text": ""}));
        let summary = build(&[folder.file("a.jsonl", &text)], OPTIONS, no_chat)
            .unwrap()
            .summary;
        assert_eq!(
            summary.skipped,
            BTreeMap::from([(SkipReason::Unknown, 1), (SkipReason::Empty, 1)])
        );
    }

    fn chat(id: &str, turns: usize, words: usize) -> ChatTranscript {
        let mut messages = vec![message("system", "[Model switch] now using another model")];
        for turn in 0..turns {
            messages.push(message("user", &format!("{id} asks {turn} {}", "word ".repeat(words))));
            messages.push(message("assistant", &format!("{id} hears {turn}")));
        }
        ChatTranscript {
            id: id.into(),
            title: format!("About {id}"),
            messages,
        }
    }

    #[test]
    fn only_the_chosen_chats_are_read_and_each_answer_is_one_example() {
        let mut asked = Vec::new();
        let sources = [
            SourceRequest::Chat { id: "one".into() },
            SourceRequest::Chat { id: "two".into() },
        ];
        let dataset = build(&sources, OPTIONS, |id| {
            asked.push(id.to_string());
            Ok(Some(chat(id, 8, 1)))
        })
        .unwrap();
        assert_eq!(asked, ["one", "two"]);
        let all = [read(&dataset.train), read(&dataset.validation)].concat();
        assert_eq!(all.len(), 16);
        for example in &all {
            let Example::Conversation { messages } = example else {
                panic!("a chat became text")
            };
            assert_eq!(messages.last().unwrap().role, "assistant");
            assert!(messages.iter().all(|m| m.role != "system"));
        }
        assert_eq!(dataset.summary.sources[0].label, "About one");
        assert_eq!(dataset.summary.sources[0].examples, 8);
    }

    #[test]
    fn an_exchange_that_needed_more_than_text_is_left_out_whole() {
        let source = [SourceRequest::Chat { id: "one".into() }];
        let dataset = build(&source, OPTIONS, |id| {
            let mut chat = chat(id, 12, 1);
            // Of the fourth exchange: before its answer comes what a tool read.
            let answer = chat.messages.iter().position(|m| m.content == "one hears 3").unwrap();
            chat.messages.insert(answer, message(OTHER_ROLE, "secret"));
            Ok(Some(chat))
        })
        .unwrap();
        assert_eq!(dataset.summary.skipped, BTreeMap::from([(SkipReason::Unsupported, 1)]));
        assert_eq!(dataset.summary.train_examples, 11);
        for example in read(&dataset.train) {
            let Example::Conversation { messages } = example else { panic!() };
            let text: String = messages.iter().map(|m| m.content.as_str()).collect();
            assert!(!text.contains("asks 3") && !text.contains("hears 3"));
            assert!(!text.contains("secret"));
            // Nothing refers to an exchange that is not there.
            assert!(!(text.contains("hears 2") && text.contains("hears 4")));
        }
    }

    #[test]
    fn one_chat_is_never_on_both_sides_of_the_split() {
        let ids: Vec<String> = (0..12).map(|n| format!("chat{n}")).collect();
        let sources: Vec<_> = ids.iter().map(|id| SourceRequest::Chat { id: id.clone() }).collect();
        let dataset = build(&sources, OPTIONS, |id| Ok(Some(chat(id, 3, 1)))).unwrap();
        let chats = |bytes: &[u8]| -> HashSet<String> {
            read(bytes)
                .into_iter()
                .map(|example| match example {
                    Example::Conversation { messages } => {
                        messages[0].content.split(' ').next().unwrap().to_string()
                    }
                    Example::Text { text } => text,
                })
                .collect()
        };
        let held_back = chats(&dataset.validation);
        assert!(!held_back.is_empty());
        assert!(held_back.is_disjoint(&chats(&dataset.train)));

        // One chat cannot be split, so nothing is held back, and that is said.
        let single = build(&sources[..1], OPTIONS, |id| Ok(Some(chat(id, 20, 1)))).unwrap();
        assert_eq!(single.summary.validation_examples, 0);
        assert_eq!(single.summary.validation_sha256, None);
    }

    #[test]
    fn a_long_chat_keeps_what_fits_before_each_answer() {
        let options = DatasetOptions { max_sequence_length: 256, ..OPTIONS };
        let source = [SourceRequest::Chat { id: "long".into() }];
        let dataset = build(&source, options, |id| Ok(Some(chat(id, 12, 40)))).unwrap();
        for example in read(&dataset.train) {
            let Example::Conversation { messages } = example else { panic!() };
            assert!(messages.iter().map(estimated_tokens).sum::<usize>() <= 256);
            assert_eq!(messages[0].role, "user");
        }
        // A question longer than the sequence leaves no room for an answer.
        let error = build(&source, options, |id| Ok(Some(chat(id, 12, 400)))).unwrap_err();
        assert_eq!(error.code, ProblemCode::DatasetEmpty);
    }

    #[test]
    fn text_files_become_passages_that_lose_nothing() {
        let text = format!("First paragraph.\r\n\r\n{}\n\n\n\nLast ä paragraph.", "läng ".repeat(100));
        let found = passages(&text, 90);
        assert!(found.iter().all(|passage| passage.len() <= 90 && !passage.is_empty()));
        let words = |text: &str| text.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        assert_eq!(words(&found.join(" ")), words(&text));
    }

    #[test]
    fn a_dataset_that_cannot_be_trained_on_is_refused_with_the_reason() {
        let folder = Folder::new();
        let code = |sources: &[SourceRequest]| build(sources, OPTIONS, no_chat).unwrap_err().code;
        assert_eq!(code(&[]), ProblemCode::DatasetEmpty);
        assert_eq!(code(&[folder.file("few.jsonl", &pairs(9))]), ProblemCode::DatasetTooSmall);
        assert_eq!(code(&[folder.file("a.pdf", "x")]), ProblemCode::FileTypeUnsupported);
        assert_eq!(code(&[folder.file("a.json", "{")]), ProblemCode::FileUnreadable);
        assert_eq!(
            code(&[SourceRequest::File { path: folder.0.join("missing.jsonl") }]),
            ProblemCode::FileUnreadable
        );
        assert_eq!(
            code(&[folder.file("both.jsonl", &format!("{}{}", pairs(20), json!({"text": "Once"})))]),
            ProblemCode::DatasetMixed
        );
        let gone = build(&[SourceRequest::Chat { id: "gone".into() }], OPTIONS, |_| Ok(None));
        assert_eq!(gone.unwrap_err().code, ProblemCode::ChatNotFound);
    }
}
