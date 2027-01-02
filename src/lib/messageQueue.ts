/**
 * Messages written while the agent is still working, sent one at a time when
 * it is done.
 *
 * This runs outside the composer so that a queue keeps going when the user
 * switches to another chat. A queue only moves on after a turn that gave an
 * answer. After a stop, an error, or a question to the user it waits, because
 * what was queued was written for a different outcome.
 */
import { useModelStore } from "../store/modelStore";
import { useMessageQueueStore } from "../store/messageQueueStore";
import { sessionMessages, useSessionStore } from "../store/sessionStore";
import { awaitsPlanApproval } from "../components/Chat/sessionStatus";
import { runAgentTurn, stopTurn } from "./agentLoop";
import { startInWorktree } from "./chatWorktree";
import { textContent } from "./llamaClient";
import { localModelOf } from "./localHold";
import { ownModelOf } from "./sessionModel";
import { onTurnEnd } from "./turnEnd";
import { prepareTurnInstructions } from "./turnInstructions";
import { awaitsAnswer } from "./questions";
import { canContinue } from "./turnLimits";

/** How a turn that failed without throwing ends its message: see `streamError`
 * and `daemonProjectionContent` in `agentLoop.ts`. */
const FAILURE_NOTICE = /(?:^|\n\n)\[(?:Error|Background run error|Needs reconciliation): [^]*\]\s*$/;

/** Sessions whose running turn was stopped to make way for a queued message. */
const replacing = new Set<string>();

/** Whether the last turn gave an answer, so that a follow-up makes sense. */
export function answered(sessionId: string): boolean {
  const session = useSessionStore.getState().sessions.find((candidate) => candidate.id === sessionId);
  if (!session || awaitsPlanApproval(session) || awaitsAnswer(session) || canContinue(session.messages)) return false;
  const last = session.messages.filter((message) => message.role !== "system").pop();
  return last?.role === "assistant" && !FAILURE_NOTICE.test(textContent(last.content));
}

/** Sends the oldest queued message, unless the session is busy. */
export async function sendNextQueued(sessionId: string): Promise<void> {
  const queue = useMessageQueueStore.getState();
  const sessions = useSessionStore.getState();
  if (queue.dispatching[sessionId] || sessions.runningTurns[sessionId]) return;
  if (!sessions.sessions.some((session) => session.id === sessionId)) {
    queue.clear(sessionId);
    return;
  }
  const next = queue.queues[sessionId]?.[0];
  if (!next) return;

  // Bind automatic delivery to the local selection at submission. A failed
  // start or a provider change leaves the draft available for explicit retry.
  const path = next.localModelPath;
  const localStatus = () => {
    if (localModelOf(sessionId) !== path) return null;
    // The turn of a chat with its own model loads it and waits for it.
    return ownModelOf(sessionId) ? "ready" : useModelStore.getState().llamaStatus;
  };
  if (path && localStatus() === "starting") {
    const unsubscribe = useModelStore.subscribe(() => {
      if (localStatus() === "starting") return;
      unsubscribe();
      const head = useMessageQueueStore.getState().queues[sessionId]?.[0];
      if (localStatus() === "ready" && head?.localModelPath === path) {
        void sendNextQueued(sessionId);
      }
    });
    return;
  }
  if (path && localStatus() !== "ready") return;

  queue.setDispatching(sessionId, next.id);
  queue.setFailure(sessionId, null);
  const messagesBefore = sessionMessages(sessionId).length;
  try {
    await startInWorktree(sessionId, next.text);
    const { invocations, availableSkills } = await prepareTurnInstructions(next.text);
    // It may have been taken back for editing in the meantime.
    if ((path && localStatus() !== "ready") || !queue.remove(sessionId, next.id)) {
      queue.setDispatching(sessionId, null);
      return;
    }
    await runAgentTurn(sessionId, next.text, next.attachments, undefined, undefined, invocations, availableSkills, next.ultracode, undefined, undefined, next.changesOptional);
  } catch (reason) {
    const current = useMessageQueueStore.getState().dispatching[sessionId];
    // Stopped to make way for another message, which is being sent by now.
    if (current !== undefined && current !== next.id) return;
    // Nothing reached the chat, so the message is still unsent.
    if (sessionMessages(sessionId).length === messagesBefore) queue.putFirst(sessionId, next);
    queue.setDispatching(sessionId, null);
    queue.setFailure(sessionId, reason);
  }
}

/** Sends one queued message ahead of the others, stopping the running turn. */
export function sendQueuedNow(sessionId: string, id: string): void {
  const queue = useMessageQueueStore.getState();
  const message = queue.queues[sessionId]?.find((candidate) => candidate.id === id);
  if (!message) return;
  queue.putFirst(sessionId, { ...message, localModelPath: undefined });
  if (useSessionStore.getState().runningTurns[sessionId]) {
    replacing.add(sessionId);
    stopTurn(sessionId);
  } else {
    void sendNextQueued(sessionId);
  }
}

/** Sends a message written by the app for the user, such as a clicked answer,
 * ahead of whatever is queued. */
export function sendFirst(sessionId: string, text: string, changesOptional = false): void {
  useMessageQueueStore.getState().putFirst(sessionId, {
    id: crypto.randomUUID(),
    text,
    attachments: [],
    ultracode: false,
    changesOptional,
    draft: { input: text, attachments: [], pastedPlacements: [] },
  });
  void sendNextQueued(sessionId);
}

onTurnEnd((sessionId, end) => {
  useMessageQueueStore.getState().setDispatching(sessionId, null);
  const wasReplaced = replacing.delete(sessionId);
  if (wasReplaced || (end === "done" && answered(sessionId))) void sendNextQueued(sessionId);
});
