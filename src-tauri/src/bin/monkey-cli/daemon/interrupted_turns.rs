//! A chat turn goes on after its run was cut off: the computer restarted, the
//! runner was updated or crashed, or the run's own process died.
//!
//! The rest of the turn is a new run of the same accepted turn, with everything
//! it was frozen with. It cannot get the results of the earlier steps, because the
//! run's events leave them out on purpose. It gets a record of which steps were
//! taken and how they ended, and reads again what it needs.
//!
//! Nothing may happen twice because of this. So a turn goes on by itself only when
//! the events show that no step can be half done; otherwise it stays as it is and
//! says why, and the person decides.

use little_monkey_lib::channels::ingress::{ConversationIngress, ConversationSource};
use little_monkey_lib::run_protocol::{OutputChannel, RunEvent, RunEventEnvelope, ToolOutcome};

use super::channel_ingress::{submit_conversation_turn, SubmitOutcome};
use super::channel_worker::RunQueue;
use super::store::DaemonStore;

/// How often one turn may go on. A turn that ends its own process each time, for
/// example by using up the memory, must not do so forever.
const MAX_CONTINUATIONS: u32 = 2;
/// A turn from longer ago is no longer what the person is waiting for.
const MAX_AGE_MS: u64 = 24 * 60 * 60 * 1_000;
const MAX_LISTED_STEPS: usize = 150;
const MAX_TEXT_CHARS: usize = 4_000;
const MAX_ARGUMENT_CHARS: usize = 200;
/// What several interruptions may add up to.
const MAX_RECORD_BYTES: usize = 48 * 1024;

/// Starts the message of a turn that stays cut off. The chat offers "Continue"
/// for it; `src/lib/turnLimits.ts` knows the same text.
pub(super) const INTERRUPTED_PREFIX: &str = "Stopped because the background runner was interrupted";

/// Steps that leave everything as it was, so it does not matter where they were
/// cut off.
const ONLY_READS: [&str; 18] = [
    "read_file",
    "list_dir",
    "glob",
    "grep",
    "web_fetch",
    "web_search",
    "search_docs",
    "search_chats",
    "read_chat",
    "list_runs",
    "read_run",
    "wait_for_run",
    "read_run_artifact",
    "list_mcp_servers",
    "shell_output",
    "skill",
    "read_skill_resource",
    "present_plan",
];

struct Step {
    id: String,
    name: String,
    arguments: String,
    /// Waits for the person's answer, so it has not begun.
    asking: bool,
    outcome: Option<ToolOutcome>,
}

/// What a run had done when it was cut off.
#[derive(Default)]
pub(super) struct Progress {
    text: String,
    steps: Vec<Step>,
    last_event_ms: u64,
}

impl Progress {
    pub(super) fn add(&mut self, envelope: &RunEventEnvelope) {
        self.last_event_ms = self.last_event_ms.max(envelope.occurred_at_ms);
        match &envelope.event {
            RunEvent::ModelDelta {
                channel: OutputChannel::Assistant,
                text,
                ..
            } => {
                self.text.push_str(text);
            }
            RunEvent::ToolProposed {
                tool_call_id,
                tool_name,
                arguments,
                ..
            } => {
                self.steps.push(Step {
                    id: tool_call_id.clone(),
                    name: tool_name.clone(),
                    arguments: shorten(&arguments.value.to_string(), MAX_ARGUMENT_CHARS),
                    asking: false,
                    outcome: None,
                });
            }
            RunEvent::PermissionRequested { tool_call_id, .. } => {
                if let Some(step) = self.step(tool_call_id) {
                    step.asking = true;
                }
            }
            RunEvent::PermissionDecided { .. } => {
                // It names the question, not the step. Whichever it was may have
                // begun, so none counts as still waiting.
                self.steps.iter_mut().for_each(|step| step.asking = false);
            }
            RunEvent::ToolFinished {
                tool_call_id,
                outcome,
                ..
            } => {
                if let Some(step) = self.step(tool_call_id) {
                    step.outcome = Some(outcome.clone());
                }
            }
            _ => {}
        }
    }

    fn step(&mut self, id: &str) -> Option<&mut Step> {
        self.steps.iter_mut().rev().find(|step| step.id == id)
    }

    /// The step that may be half done, if there is one.
    fn half_done(&self) -> Option<&str> {
        self.steps
            .iter()
            .find(|step| step.outcome.is_none() && !step.asking && !self.only_read(step))
            .map(|step| step.name.as_str())
    }

    fn only_read(&self, step: &Step) -> bool {
        if step.name != crate::program_tool::NAME {
            return ONLY_READS.contains(&step.name.as_str());
        }
        // A program changes nothing itself. But it would be written again from its
        // start, so what its calls have changed so far would happen twice.
        let calls = format!("{}.", step.id);
        self.steps
            .iter()
            .filter(|call| call.id.starts_with(&calls))
            .all(|call| call.asking || ONLY_READS.contains(&call.name.as_str()))
    }

    fn record(&self) -> String {
        let mut record = String::from("Steps so far:\n");
        let skipped = self.steps.len().saturating_sub(MAX_LISTED_STEPS);
        if skipped > 0 {
            record.push_str(&format!("({skipped} earlier steps are not listed)\n"));
        }
        if self.steps.is_empty() {
            record.push_str("(none)\n");
        }
        for step in &self.steps[skipped..] {
            let end = match step.outcome {
                Some(ToolOutcome::Succeeded) => "done",
                Some(ToolOutcome::Failed) => "failed",
                Some(ToolOutcome::Denied) => "not allowed",
                Some(ToolOutcome::Cancelled) => "cancelled",
                None if step.asking => "not begun, was waiting for approval",
                None => "cut off",
            };
            record.push_str(&format!("- {} {}: {end}\n", step.name, step.arguments));
        }
        let text = self.text.trim();
        if !text.is_empty() {
            let from = text.chars().count().saturating_sub(MAX_TEXT_CHARS);
            let end: String = text.chars().skip(from).collect();
            record.push_str(if from > 0 {
                "The end of what you had written so far:\n"
            } else {
                "What you had written so far:\n"
            });
            record.push_str(&end);
            record.push('\n');
        }
        record
    }
}

fn shorten(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

/// What becomes of a cut-off run.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Decision {
    /// Not a chat of the desktop app; this has nothing to say about it.
    NotAChat,
    /// The rest of the turn is queued.
    GoesOn,
    /// The turn stays cut off, with this message.
    Stays(String),
}

/// Queues the rest of the turn that `job_id` ran, unless that could make
/// something happen twice.
///
/// To be called before the run is marked as failed: the continuation is named
/// after the run, so a runner that dies in between finds it again instead of
/// losing it or starting a second one.
pub(super) fn continue_turn(
    store: &mut DaemonStore,
    queue: &dyn RunQueue,
    job_id: &str,
    run_id: &str,
    progress: &Progress,
    now_ms: u64,
) -> Result<Decision, String> {
    let Some(turn) = store.accepted_ingress_turn_for_job(job_id)? else {
        return Ok(Decision::NotAChat);
    };
    if turn.ingress.source != ConversationSource::Desktop {
        return Ok(Decision::NotAChat);
    }
    let stays = |why: &str| Ok(Decision::Stays(format!("{INTERRUPTED_PREFIX}{why}.")));
    if let Some(step) = progress.half_done() {
        return stays(&format!(" during a step that may be half done ({step})"));
    }
    if turn.ingress.continuation_attempt() >= MAX_CONTINUATIONS {
        return stays(" again and again");
    }
    if now_ms.saturating_sub(progress.last_event_ms) > MAX_AGE_MS || store.kill_switch()? {
        return stays("");
    }
    let Some(execution) = turn.ingress.execution.as_ref() else {
        return stays("");
    };
    if let Some(reason) = queue.frozen_context_unusable(execution.as_v1()) {
        return stays(&format!(
            ", and the turn cannot go on: {}",
            reason.trim_end_matches('.')
        ));
    }

    let mut record = turn
        .ingress
        .continuation
        .as_ref()
        .and_then(|continuation| continuation.progress.clone())
        .unwrap_or_default();
    record.push_str(&progress.record());
    let record = crate::durable_run::bounded_text(&record, MAX_RECORD_BYTES);
    let rest =
        ConversationIngress::after_interruption(&turn.ingress, &turn.ingress_id, run_id, record);
    let now_ms = i64::try_from(now_ms).unwrap_or(i64::MAX);
    match submit_conversation_turn(store, queue, &rest, &turn.params, now_ms)? {
        SubmitOutcome::Parked { .. } => stays(""),
        // Accepted for good either way: what could not be queued now is queued
        // when the runner looks through its accepted turns again.
        _ => Ok(Decision::GoesOn),
    }
}

/// What the model is told when it goes on.
pub(super) fn instruction(record: &str) -> String {
    format!(
        "[Interrupted turn] The program that ran this turn was stopped from outside before it was finished, and you now go on with the same turn. The user still sees everything you had written and is not waiting for an explanation. Go on where the record below ends: do not start over, do not repeat text, do not redo a step that is done, and do not ask the user to repeat the request. The results of the earlier steps are gone, so read again what you rely on.\n\n{}",
        crate::agent::wrap_untrusted_content("the record of this turn", record)
    )
}

#[cfg(test)]
mod tests {
    use super::super::channel_worker::test_frozen_execution;
    use super::*;
    use little_monkey_lib::channels::ingress::FrozenExecutionContext;
    use little_monkey_lib::channels::routing::RouteTarget;
    use little_monkey_lib::run_protocol::{
        ClientIdentity, ClientKind, PermissionDecision, RedactedPayload, RedactionState,
    };
    use serde_json::json;
    use std::sync::Mutex;

    const NOW: u64 = 1_700_000_000_000;

    #[derive(Default)]
    struct Queue {
        jobs: Mutex<Vec<String>>,
        unusable: Option<String>,
    }

    impl RunQueue for Queue {
        fn freeze_execution(
            &self,
            ingress: &ConversationIngress,
        ) -> Result<FrozenExecutionContext, String> {
            Ok(test_frozen_execution(ingress))
        }
        fn submit(
            &self,
            ingress: &ConversationIngress,
            _params: Vec<String>,
        ) -> Result<String, String> {
            let id = ingress.deterministic_job_id();
            let mut jobs = self.jobs.lock().unwrap();
            if !jobs.contains(&id) {
                jobs.push(id.clone());
            }
            Ok(id)
        }
        fn frozen_context_unusable(
            &self,
            _context: &little_monkey_lib::channels::ingress::FrozenExecutionContextV1,
        ) -> Option<String> {
            self.unusable.clone()
        }
    }

    fn client() -> ClientIdentity {
        ClientIdentity {
            client_id: "test".into(),
            instance_id: "test".into(),
            kind: ClientKind::Daemon,
            version: "1".into(),
        }
    }

    fn progress(events: Vec<RunEvent>) -> Progress {
        let mut progress = Progress::default();
        for (index, event) in events.into_iter().enumerate() {
            progress.add(&RunEventEnvelope {
                schema_version: 1,
                event_id: format!("event-{index}"),
                run_id: "run-1".into(),
                sequence: index as u64 + 1,
                occurred_at_ms: NOW,
                actor_id: None,
                emitter: client(),
                event,
            });
        }
        progress
    }

    fn proposed(id: &str, tool: &str) -> RunEvent {
        RunEvent::ToolProposed {
            tool_call_id: id.into(),
            tool_name: tool.into(),
            arguments: RedactedPayload {
                value: json!({ "path": "src/a.ts" }),
                redaction: RedactionState::NotNeeded,
            },
            arguments_sha256: String::new(),
            mutation: false,
        }
    }

    fn finished(id: &str) -> RunEvent {
        RunEvent::ToolFinished {
            tool_call_id: id.into(),
            outcome: ToolOutcome::Succeeded,
            output_excerpt: None,
            output_sha256: None,
            duration_ms: 1,
        }
    }

    fn asked(id: &str) -> RunEvent {
        RunEvent::PermissionRequested {
            request_id: format!("ask-{id}"),
            tool_call_id: id.into(),
            tool_name: "run_shell".into(),
            operation_sha256: String::new(),
            expires_at_ms: NOW,
            detail: String::new(),
            risk_level: None,
            risk_reason: None,
        }
    }

    fn answered(id: &str) -> RunEvent {
        RunEvent::PermissionDecided {
            request_id: format!("ask-{id}"),
            operation_sha256: String::new(),
            decision: PermissionDecision::AllowOnce,
            decided_by: client(),
        }
    }

    fn said(text: &str) -> RunEvent {
        RunEvent::ModelDelta {
            message_id: "assistant-round-1".into(),
            channel: OutputChannel::Assistant,
            text: text.into(),
        }
    }

    fn accept(store: &mut DaemonStore, queue: &Queue, source: ConversationSource) -> String {
        let turn = ConversationIngress::direct(
            source,
            "chat-1",
            "turn-1",
            "desktop:chat-1",
            "please",
            RouteTarget::new("chat"),
            NOW as i64,
        );
        match submit_conversation_turn(store, queue, &turn, &["a=b".into()], NOW as i64).unwrap() {
            SubmitOutcome::Queued { job_id, .. } => job_id,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn only_a_step_that_may_be_half_done_holds_a_turn_back() {
        for events in [
            vec![],
            vec![said("Hello")],
            vec![proposed("1", "write_file"), finished("1")],
            vec![proposed("1", "read_file")],
            vec![proposed("1", "run_shell"), asked("1")],
            vec![
                proposed("1", "run_program"),
                proposed("1.1", "read_file"),
                finished("1.1"),
                proposed("1.2", "write_file"),
                asked("1.2"),
            ],
            // The write belongs to another call, which is done.
            vec![
                proposed("1", "write_file"),
                finished("1"),
                proposed("2", "run_program"),
                proposed("2.1", "grep"),
            ],
        ] {
            assert_eq!(progress(events).half_done(), None);
        }
        for (events, step) in [
            (vec![proposed("1", "write_file")], "write_file"),
            (
                vec![proposed("1", "run_shell"), asked("1"), answered("1")],
                "run_shell",
            ),
            (
                vec![proposed("1", "mcp__mail__send"), proposed("2", "grep")],
                "mcp__mail__send",
            ),
            (
                vec![proposed("1", "send_message"), finished("2")],
                "send_message",
            ),
            // The write is done, but the program would make it again.
            (
                vec![
                    proposed("1", "run_program"),
                    proposed("1.1", "write_file"),
                    finished("1.1"),
                    proposed("1.2", "read_file"),
                ],
                "run_program",
            ),
        ] {
            assert_eq!(progress(events).half_done(), Some(step));
        }
    }

    #[test]
    fn a_turn_goes_on_once_per_interruption_and_not_forever() {
        let mut store = DaemonStore::open_in_memory().unwrap();
        let queue = Queue::default();
        let first = accept(&mut store, &queue, ConversationSource::Desktop);
        let done = progress(vec![
            said("I look."),
            proposed("1", "edit_file"),
            finished("1"),
        ]);

        for _ in 0..2 {
            let decision = continue_turn(&mut store, &queue, &first, "run-1", &done, NOW).unwrap();
            assert_eq!(decision, Decision::GoesOn);
        }
        let second = queue.jobs.lock().unwrap()[1..].to_vec();
        assert_eq!(second.len(), 1, "a repeated decision reaches the same run");

        let later = progress(vec![
            said("Then this."),
            proposed("1", "write_file"),
            finished("1"),
        ]);
        assert_eq!(
            continue_turn(&mut store, &queue, &second[0], "run-2", &later, NOW + 1).unwrap(),
            Decision::GoesOn
        );
        let third = queue.jobs.lock().unwrap()[2].clone();
        let turn = store
            .accepted_ingress_turn_for_job(&third)
            .unwrap()
            .unwrap();
        let record = turn
            .ingress
            .continuation
            .as_ref()
            .unwrap()
            .progress
            .clone()
            .unwrap();
        for part in [
            "edit_file",
            "I look.",
            "write_file",
            "Then this.",
            "src/a.ts",
        ] {
            assert!(record.contains(part), "{part} is missing in: {record}");
        }
        let original = store
            .accepted_ingress_turn_for_job(&first)
            .unwrap()
            .unwrap();
        let children = store.ingress_continuations(&original.ingress_id).unwrap();
        assert_eq!(children.len(), 2, "both belong to the turn the person sent");
        assert_eq!(turn.params, original.params);
        assert_eq!(
            turn.ingress.execution.unwrap().digest(),
            original.ingress.execution.unwrap().digest()
        );

        let Decision::Stays(message) =
            continue_turn(&mut store, &queue, &third, "run-3", &later, NOW + 2).unwrap()
        else {
            panic!("it goes on forever");
        };
        assert!(message.starts_with(INTERRUPTED_PREFIX));
    }

    #[test]
    fn a_turn_stays_when_going_on_is_not_safe_or_not_possible() {
        let mut store = DaemonStore::open_in_memory().unwrap();
        let mut queue = Queue::default();
        let job = accept(&mut store, &queue, ConversationSource::Desktop);
        let stays = |store: &mut DaemonStore, queue: &Queue, progress: &Progress, now| {
            matches!(
                continue_turn(store, queue, &job, "run-1", progress, now).unwrap(),
                Decision::Stays(message) if message.starts_with(INTERRUPTED_PREFIX)
            )
        };
        let calm = progress(vec![said("Hello")]);
        assert!(stays(
            &mut store,
            &queue,
            &progress(vec![proposed("1", "run_shell")]),
            NOW
        ));
        assert!(stays(&mut store, &queue, &calm, NOW + MAX_AGE_MS + 1));
        queue.unusable = Some("The key is gone.".into());
        assert!(stays(&mut store, &queue, &calm, NOW));
        assert_eq!(queue.jobs.lock().unwrap().len(), 1);
    }

    #[test]
    fn only_chats_of_the_desktop_app_go_on() {
        let mut store = DaemonStore::open_in_memory().unwrap();
        let queue = Queue::default();
        let job = accept(&mut store, &queue, ConversationSource::Telephone);
        for job in [job.as_str(), "job-of-no-turn"] {
            assert_eq!(
                continue_turn(&mut store, &queue, job, "run-1", &progress(vec![]), NOW).unwrap(),
                Decision::NotAChat
            );
        }
    }

    #[test]
    fn a_long_record_keeps_the_newest_steps_and_the_end_of_the_text() {
        let mut events = vec![said(&"ä".repeat(MAX_TEXT_CHARS)), said("the end")];
        for index in 0..MAX_LISTED_STEPS + 5 {
            events.push(proposed(&index.to_string(), "grep"));
            events.push(finished(&index.to_string()));
        }
        let record = progress(events).record();
        assert!(record.contains("(5 earlier steps are not listed)"));
        assert_eq!(record.matches("- grep").count(), MAX_LISTED_STEPS);
        assert!(record.trim_end().ends_with("the end"));
        assert_eq!(shorten("äöü", 2), "äö…");
    }
}
