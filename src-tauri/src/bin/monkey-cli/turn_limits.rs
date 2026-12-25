//! What makes the agent loop stop before the model has answered: too many
//! rounds, or the same round over and over.
//!
//! The desktop's in-process loop has the same rules in `src/lib/turnLimits.ts`;
//! keep the two in step. The notice prefixes in particular are read by the chat
//! window, which offers "Continue" under a turn that ended with one of them.

use std::collections::VecDeque;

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

/// Whether `message` is the loop's own notice that it stopped without an
/// answer, rather than an answer.
pub fn stopped_early(message: &str) -> bool {
    message.starts_with(ROUND_LIMIT_MESSAGE_PREFIX) || message.starts_with(REPEAT_MESSAGE_PREFIX)
}

pub fn round_limit_message(rounds: usize) -> String {
    format!("{ROUND_LIMIT_MESSAGE_PREFIX} {rounds} tool-calling iterations without a final answer.")
}

pub fn repeat_message() -> String {
    format!("{REPEAT_MESSAGE_PREFIX} and getting the same results.")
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
/// Longest cycle looked for: A, A, A; A, B, A, B; or A, B, C, A, B, C.
const MAX_PERIOD: usize = 3;

/// Tools for which "same call, same result" means nothing was learned. Any
/// other tool — a background shell's output, a device, an MCP server — may be
/// being polled on purpose, so a round containing one never counts.
const COMPARABLE_TOOLS: [&str; 11] = [
    "read_file",
    "list_dir",
    "glob",
    "grep",
    "write_file",
    "edit_file",
    "run_shell",
    "search_docs",
    "search_chats",
    "read_chat",
    "remember",
];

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
            .any(|(name, arguments, _)| is_waiting(name, arguments))
        {
            self.recent.clear();
            self.warned = false;
            return Repetition::None;
        }

        let mut hasher = Sha256::new();
        for part in round.iter().flat_map(|(a, b, c)| [*a, b.trim(), *c]) {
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
        if repeats >= STOP_AFTER {
            return Repetition::Stop;
        }
        if repeats < WARN_AFTER {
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

fn is_waiting(name: &str, arguments: &str) -> bool {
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
    fn only_the_loops_own_notices_read_as_stopped_early() {
        assert!(stopped_early(&round_limit_message(100)));
        assert!(stopped_early(&format!(
            "{}\n\nProgress so far",
            repeat_message()
        )));
        assert!(!stopped_early(
            "I stopped the server and finished the change."
        ));
        assert!(!stopped_early(""));
    }
}
