//! What makes the agent loop stop before the model has answered: too many
//! rounds, the same round over and over, or the same text without an end.
//!
//! The desktop's in-process loop has the same rules in `src/lib/turnLimits.ts`;
//! keep the two in step. The notice prefixes in particular are read by the chat
//! window, which offers "Continue" under a turn that ended with one of them.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::LazyLock;

use regex::Regex;
use sha2::{Digest, Sha256};

/// Model/tool round trips one interactive turn may take unless the caller says
/// otherwise. A real change to a real codebase regularly needs more than the 25
/// this used to be; what the low number was really guarding against — a model
/// going round in circles — is [`RepeatGuard`]'s job now.
pub const DEFAULT_MAX_ROUNDS: usize = 100;

/// Prefix of the message a turn ends with when it runs out of rounds. The loop
/// still returns `Ok(())` in that case (an ordinary, if incomplete, chat turn),
/// so callers that care — `task.rs`'s exit code, the subagent coordinator —
/// recognise the message instead. See [`stopped_early`].
pub const ROUND_LIMIT_MESSAGE_PREFIX: &str = "Stopped after reaching the safety limit of";

/// The same, for a turn stopped by [`RepeatGuard`].
pub const REPEAT_MESSAGE_PREFIX: &str =
    "Stopped because the model kept repeating the same tool calls";

/// The same, for an answer that went on with one passage until [`stuck_at`]
/// noticed.
pub const REPEATED_TEXT_MESSAGE_PREFIX: &str =
    "Stopped because the model kept writing the same text";

/// Whether `message` is the loop's own notice that it stopped without an
/// answer, rather than an answer.
pub fn stopped_early(message: &str) -> bool {
    [
        ROUND_LIMIT_MESSAGE_PREFIX,
        REPEAT_MESSAGE_PREFIX,
        REPEATED_TEXT_MESSAGE_PREFIX,
    ]
    .iter()
    .any(|prefix| message.starts_with(prefix))
}

pub fn round_limit_message(rounds: usize) -> String {
    format!("{ROUND_LIMIT_MESSAGE_PREFIX} {rounds} tool-calling iterations without a final answer.")
}

/// `reason`: why the last of those calls failed, if it did.
pub fn repeat_message(reason: Option<&str>) -> String {
    match reason {
        Some(reason) => format!("{REPEAT_MESSAGE_PREFIX}, which failed each time: {reason}"),
        None => format!("{REPEAT_MESSAGE_PREFIX} and getting the same results."),
    }
}

pub fn repeated_text_message() -> String {
    format!("{REPEATED_TEXT_MESSAGE_PREFIX} over and over. A larger model does this less often.")
}

/// Sent to the model, not the user, once a repetition is noticed.
pub const REPEAT_WARNING: &str = "[Little Monkey] You have now made the same tool calls several times and got the same results each time. Repeating them again will not change anything, and this turn will be stopped if you do. Try a different approach, or tell the user what is blocking you.";

/// Asks for the summary a stopped turn leaves behind. The next turn may see
/// only this text and not the tool calls behind it, so it has to stand alone.
pub const PROGRESS_REPORT_REQUEST: &str = "[Little Monkey] This turn is over: no more tools will run, so do not call any. Write a short progress report so the work can be picked up later without the tool history. Say what is done, naming every file you changed; what is left; and what the next step is. Do not describe anything as finished or working unless a tool result showed it.";

/// Identical rounds in a row (or identical short cycles) before the model is
/// told, and before the turn is stopped.
const WARN_AFTER: usize = 3;
const STOP_AFTER: usize = 6;
/// The same for a step in a browser that fails with the same reason. Each try can
/// keep the user waiting for minutes, and what is missing is theirs to do.
const WARN_AFTER_FAILURES: usize = 2;
const STOP_AFTER_FAILURES: usize = 3;
/// Longest cycle looked for: A, A, A; A, B, A, B; or A, B, C, A, B, C.
const MAX_PERIOD: usize = 3;

/// Tools for which "same call, same result" means nothing was learned. Any
/// other tool — a background shell's output, a device, an MCP server — may be
/// being polled on purpose, so a round containing one never counts.
const COMPARABLE_TOOLS: [&str; 14] = [
    "read_file",
    "list_dir",
    "glob",
    "grep",
    "write_file",
    "edit_file",
    "run_shell",
    "list_tests",
    "run_tests",
    "read_test_run",
    "search_docs",
    "search_chats",
    "read_chat",
    "remember",
];

/// A page can be read again and again on purpose, until it shows something. Only
/// opening it again, or failing again, means that nothing was learned.
const BROWSER_TOOLS: [&str; 2] = ["browser_panel", "chrome_browser"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repetition {
    None,
    /// Worth telling the model about. Reported once per streak.
    Warn,
    Stop,
}

/// Notices a turn that has stopped getting anywhere.
#[derive(Default)]
pub struct RepeatGuard {
    recent: VecDeque<String>,
    warned: bool,
}

impl RepeatGuard {
    /// Records one finished round, given as (tool, arguments, result) triples.
    pub fn observe(&mut self, round: &[(&str, &str, &str)]) -> Repetition {
        if round
            .iter()
            .any(|(name, arguments, result)| is_waiting(name, arguments, result))
        {
            self.recent.clear();
            self.warned = false;
            return Repetition::None;
        }

        let failed = |name: &str, result: &str| BROWSER_TOOLS.contains(&name) && is_failure(result);
        let only_failures = round.iter().all(|(name, _, result)| failed(name, result));
        let (warn_after, stop_after) = if only_failures {
            (WARN_AFTER_FAILURES, STOP_AFTER_FAILURES)
        } else {
            (WARN_AFTER, STOP_AFTER)
        };

        let mut hasher = Sha256::new();
        for part in round.iter().flat_map(|(name, arguments, result)| {
            // Another page of a site that the user did not allow is the same wall.
            let arguments = if failed(name, result) {
                ""
            } else {
                arguments.trim()
            };
            [
                (*name).into(),
                arguments.into(),
                without_times(name, result),
            ]
        }) {
            hasher.update((part.len() as u64).to_le_bytes());
            hasher.update(part.as_bytes());
        }
        self.recent.push_back(format!("{:x}", hasher.finalize()));
        if self.recent.len() > MAX_PERIOD * STOP_AFTER {
            self.recent.pop_front();
        }

        let repeats = (1..=MAX_PERIOD)
            .map(|period| self.repeats_with_period(period))
            .max()
            .unwrap_or(1);
        if repeats >= stop_after {
            return Repetition::Stop;
        }
        if repeats < warn_after {
            self.warned = false;
            return Repetition::None;
        }
        if self.warned {
            return Repetition::None;
        }
        self.warned = true;
        Repetition::Warn
    }

    /// How many times in a row the last `period` rounds have now happened.
    fn repeats_with_period(&self, period: usize) -> usize {
        let matching = self
            .recent
            .iter()
            .rev()
            .zip(self.recent.iter().rev().skip(period))
            .take_while(|(newer, older)| newer == older)
            .count();
        matching / period + 1
    }
}

/// A test run never takes the same time twice, and has an id of its own.
fn without_times<'a>(name: &str, result: &'a str) -> Cow<'a, str> {
    static CHANGES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#""(?:run_id|seconds|ms)":(?:"[^"]*"|[0-9.]+)"#).expect("valid pattern")
    });
    if name == "run_tests" {
        CHANGES.replace_all(result, "")
    } else {
        result.into()
    }
}

fn is_failure(result: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(result)
        .is_ok_and(|result| result["error"].is_string())
}

fn is_waiting(name: &str, arguments: &str, result: &str) -> bool {
    if BROWSER_TOOLS.contains(&name) {
        let opens = serde_json::from_str::<serde_json::Value>(arguments)
            .is_ok_and(|arguments| arguments["action"] == "open");
        return !opens && !is_failure(result);
    }
    if !COMPARABLE_TOOLS.contains(&name) {
        return true;
    }
    // A shell command that sleeps or watches is waiting for something outside,
    // and an unchanged answer is what waiting looks like.
    name == "run_shell"
        && arguments
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| matches!(word, "sleep" | "wait" | "watch" | "timeout"))
}

/// Bytes of an answer that are looked through for the passage it ends with.
const LONGEST_PASSAGE: usize = 2_000;
/// So much of the end has to have been there before.
const SAME_END: usize = 32;

/// Whether `text`, an answer that is still being written, only goes on with the
/// same passage. Returns where that passage ends for the first time.
///
/// Small models get into this and never out again: they write until the context
/// is full, which takes a slow computer half an hour. A person may want a line a
/// hundred times, or a table of empty rows, so it takes much of it to count.
/// `in_call`: the text is a tool call, which nobody needs three times.
pub fn stuck_at(text: &str, in_call: bool) -> Option<usize> {
    let bytes = text.as_bytes();
    let window = &bytes[bytes.len().saturating_sub(LONGEST_PASSAGE + SAME_END)..];
    let last = window.len().checked_sub(SAME_END)?;
    let end = &window[last..];
    // The nearest place can be within the passage, so a few more are tried.
    let earlier = (0..last).rev().filter(|at| window[*at..].starts_with(end));
    for period in earlier.map(|at| last - at).take(8) {
        let shifted = bytes.iter().rev().skip(period);
        let same = bytes.iter().rev().zip(shifted);
        let repeated = period + same.take_while(|(one, other)| one == other).count();
        let start = bytes.len() - repeated;
        let is_call = in_call
            && bytes[start..start + period]
                .windows(6)
                .any(|part| part == b"\"name\"");
        let times = repeated / period;
        if times >= 8 && repeated >= 8_000 || is_call && times >= 3 {
            return (start + period..=text.len()).find(|at| text.is_char_boundary(*at));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &str) -> Vec<(&'static str, String, &'static str)> {
        vec![("read_file", format!("{{\"path\":\"{path}\"}}"), "same")]
    }

    fn observe(
        guard: &mut RepeatGuard,
        round: &[(&'static str, String, &'static str)],
    ) -> Repetition {
        let round: Vec<(&str, &str, &str)> =
            round.iter().map(|(a, b, c)| (*a, b.as_str(), *c)).collect();
        guard.observe(&round)
    }

    #[test]
    fn a_test_run_with_the_same_results_is_the_same_whenever_it_was() {
        let mut guard = RepeatGuard::default();
        let mut run = |failed: usize, id: usize| {
            let result = format!(
                r#"{{"run_id":"run-{id}","failed":{failed},"groups":[{{"seconds":{id}.25}}],"failures":[{{"ms":{id}.5}}]}}"#
            );
            guard.observe(&[("run_tests", r#"{"ids":["all"]}"#, &result)])
        };
        let seen: Vec<Repetition> = (0..6).map(|id| run(1, id)).collect();
        assert_eq!(seen[2], Repetition::Warn);
        assert_eq!(seen[5], Repetition::Stop);
        assert_eq!(run(0, 7), Repetition::None);
    }

    #[test]
    fn an_identical_round_is_warned_about_once_and_then_stopped() {
        let mut guard = RepeatGuard::default();
        let seen: Vec<Repetition> = (0..6).map(|_| observe(&mut guard, &read("a"))).collect();
        assert_eq!(
            seen,
            [
                Repetition::None,
                Repetition::None,
                Repetition::Warn,
                Repetition::None,
                Repetition::None,
                Repetition::Stop
            ]
        );
    }

    #[test]
    fn a_short_cycle_is_a_repetition_too() {
        let mut guard = RepeatGuard::default();
        let mut stopped_at = None;
        for index in 0..30 {
            let path = ["a", "b", "c"][index % 3];
            if observe(&mut guard, &read(path)) == Repetition::Stop {
                stopped_at = Some(index + 1);
                break;
            }
        }
        assert_eq!(stopped_at, Some(MAX_PERIOD * STOP_AFTER));
    }

    #[test]
    fn progress_of_any_kind_starts_the_count_again() {
        let mut guard = RepeatGuard::default();
        for index in 0..60 {
            // The same call each time, but its result moves on every second one.
            let result = ["x", "y", "z", "w"][(index / 2) % 4];
            let round = [("grep", "{\"pattern\":\"a\"}", result)];
            assert_ne!(guard.observe(&round), Repetition::Stop, "round {index}");
        }
        let mut guard = RepeatGuard::default();
        for index in 0..200 {
            assert_eq!(
                observe(&mut guard, &read(&index.to_string())),
                Repetition::None
            );
        }
    }

    #[test]
    fn waiting_is_never_mistaken_for_going_in_circles() {
        for round in [
            ("shell_output", "{\"id\":\"1\"}", "still running"),
            ("mcp__ci__status", "{}", "pending"),
            (
                "run_shell",
                "{\"command\":\"sleep 30; gh run view\"}",
                "in progress",
            ),
        ] {
            let mut guard = RepeatGuard::default();
            for _ in 0..50 {
                assert_eq!(guard.observe(&[round]), Repetition::None, "{}", round.0);
            }
        }
    }

    #[test]
    fn a_browser_step_that_fails_the_same_way_stops_after_the_third_time() {
        let refused = r#"{"error":"The user has not allowed localhost."}"#;
        let mut guard = RepeatGuard::default();
        let seen: Vec<Repetition> = ["/", "/cart", "/shop"]
            .iter()
            .map(|path| {
                let arguments =
                    format!("{{\"action\":\"open\",\"url\":\"http://localhost{path}\"}}");
                guard.observe(&[("chrome_browser", &arguments, refused)])
            })
            .collect();
        assert_eq!(seen, [Repetition::None, Repetition::Warn, Repetition::Stop]);
    }

    #[test]
    fn looking_at_a_page_again_is_waiting_but_opening_it_again_is_not() {
        let page = r#"{"url":"http://localhost:3000/","text":"Building"}"#;
        let mut guard = RepeatGuard::default();
        for _ in 0..20 {
            let round = [("browser_panel", r#"{"action":"read"}"#, page)];
            assert_eq!(guard.observe(&round), Repetition::None);
        }
        let open = [(
            "browser_panel",
            r#"{"action":"open","url":"http://localhost:3000/"}"#,
            page,
        )];
        let stopped = (1..=20).find(|_| guard.observe(&open) == Repetition::Stop);
        assert_eq!(stopped, Some(STOP_AFTER));
    }

    #[test]
    fn a_tool_call_that_is_written_again_and_again_is_noticed_at_once() {
        // What a 0.5B model wrote for 22 minutes, on 2026-12-30.
        let call = r#"{"name": "chrome_browser", "arguments": {"action": "open", "element": 0, "submit": false, "text": "", "url": "https://localhost/"}}"#;
        let passage = format!("{call}\n\n\n```{{\"name\":\n\n```\n\n");
        let mut written = String::new();
        let mut noticed = None;
        for letter in passage.repeat(20).chars() {
            written.push(letter);
            noticed = stuck_at(&written, true);
            if noticed.is_some() {
                break;
            }
        }
        assert!(written.len() <= passage.len() * 4, "{}", written.len());
        assert!(written[..noticed.unwrap()].contains(call));
        // The same as prose may still be wanted.
        assert_eq!(stuck_at(&written, false), None);
    }

    #[test]
    fn a_passage_without_end_is_noticed_and_kept_once() {
        let passage = "Jag försöker igen, och öppnar sidan en gång till. ✅\n";
        let text = format!("Först: {}", passage.repeat(200));
        let end = stuck_at(&text, false).unwrap();
        assert!(end <= "Först: ".len() + 2 * passage.len());
        assert!(text[..end].starts_with("Först: Jag försöker"));
    }

    #[test]
    fn an_answer_that_only_looks_repetitive_goes_on() {
        let board = "<tr><td class=\"cell\"></td><td class=\"cell\"></td></tr>\n".repeat(20);
        let lines = "I will not talk in class.\n".repeat(100);
        let numbers: String = (0..2_000)
            .map(|number| format!("row {number}: 0, 0, 0\n"))
            .collect();
        let zeros = format!(
            r#"{{"name": "write_file", "arguments": {{"content": "{}"#,
            "0, ".repeat(900)
        );
        for text in [&board, &lines, &numbers, "", "short"] {
            assert_eq!(stuck_at(text, false), None);
        }
        assert_eq!(stuck_at(&zeros, true), None);
    }

    #[test]
    fn only_the_loops_own_notices_read_as_stopped_early() {
        assert!(stopped_early(&round_limit_message(100)));
        assert!(stopped_early(&format!(
            "{}\n\nProgress so far",
            repeat_message(None)
        )));
        assert!(stopped_early(&repeat_message(Some("No page is open."))));
        assert!(stopped_early(&repeated_text_message()));
        assert!(!stopped_early(
            "I stopped the server and finished the change."
        ));
        assert!(!stopped_early(""));
    }
}
