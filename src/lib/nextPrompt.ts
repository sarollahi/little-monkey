/**
 * Suggests what the user may want to say next, shown in the empty composer.
 *
 * One small model call after a turn that gave an answer, so it is opt-in. It
 * goes through `attemptStream` like every other call, with its privacy checks
 * and cost limit, and is dropped as soon as the chat moves on.
 */
import { create } from "zustand";
import { effortForTarget } from "../store/modelStore";
import { useMessageQueueStore } from "../store/messageQueueStore";
import { sessionMessages, useSessionStore } from "../store/sessionStore";
import { useSettingsStore } from "../store/settingsStore";
import { useUsageHistoryStore } from "../store/usageHistoryStore";
import { textContent, type ChatMessage } from "./llamaClient";
import { answered } from "./messageQueue";
import { resolveTarget } from "./targetRouting";
import { onTurnEnd } from "./turnEnd";
import { attemptStream, describeUsageTarget } from "./turnEngine";

const TIMEOUT_MS = 20_000;
const MAX_CONTEXT_CHARS = 4_000;
const MAX_SUGGESTION_CHARS = 160;
const MAX_TOKENS = 512;

const INSTRUCTIONS =
  "Below is the end of a conversation between a user and an assistant. Write the message the user is most likely to send next, as the user would write it: in their language, at most 12 words, about the next useful step. Reply with that message alone, or with NONE if no next step is obvious.";

/** A suggestion belongs to the chat as it was: `messages` is its length then. */
interface Suggestion {
  text: string;
  messages: number;
}

const useNextPromptStore = create<{ suggestions: Record<string, Suggestion | undefined> }>(() => ({ suggestions: {} }));

function setSuggestion(sessionId: string, suggestion: Suggestion | undefined): void {
  useNextPromptStore.setState(({ suggestions }) => ({ suggestions: { ...suggestions, [sessionId]: suggestion } }));
}

export function useNextPrompt(sessionId: string): string | null {
  const suggestion = useNextPromptStore((state) => state.suggestions[sessionId]);
  const current = useSessionStore((state) => suggestion !== undefined
    && !state.runningTurns[sessionId]
    && state.sessions.find((session) => session.id === sessionId)?.messages.length === suggestion.messages);
  return current && suggestion ? suggestion.text : null;
}

/** The model's reply as a suggestion, or null if it is not one. */
export function readSuggestion(reply: string): string | null {
  const text = reply.trim().replace(/^["'“”`]+|["'“”`]+$/g, "").trim();
  if (!text || /^none\.?$/i.test(text) || text.includes("\n") || text.length > MAX_SUGGESTION_CHARS) return null;
  // Picking one must not be able to run a command.
  return text.startsWith("/") ? null : text;
}

function lastExchange(messages: readonly ChatMessage[]): string {
  const said = (role: ChatMessage["role"]) =>
    textContent(messages.filter((message) => message.role === role).pop()?.content ?? "");
  return `User: ${said("user").slice(-MAX_CONTEXT_CHARS)}\n\nAssistant: ${said("assistant").slice(-MAX_CONTEXT_CHARS)}`;
}

async function suggest(sessionId: string): Promise<void> {
  const messages = sessionMessages(sessionId);
  const abort = new AbortController();
  const timeout = setTimeout(() => abort.abort(), TIMEOUT_MS);
  // The next turn needs the model more than this does.
  const unsubscribe = useSessionStore.subscribe((state) => {
    if (state.runningTurns[sessionId]) abort.abort();
  });
  try {
    const target = await resolveTarget();
    if (abort.signal.aborted) return;
    const reply = await attemptStream(
      target,
      [{ role: "system", content: INSTRUCTIONS }, { role: "user", content: lastExchange(messages) }],
      [], abort.signal, effortForTarget(target), sessionId, undefined, false, MAX_TOKENS, undefined, false,
    );
    if (reply.usage) useUsageHistoryStore.getState().recordUsage(describeUsageTarget(target), reply.usage);
    if (abort.signal.aborted || reply.streamError !== null) return;
    const text = readSuggestion(reply.content);
    if (text) setSuggestion(sessionId, { text, messages: messages.length });
  } catch (error) {
    // Only a convenience: the chat itself is unaffected.
    console.warn("No suggestion for the next message:", error);
  } finally {
    clearTimeout(timeout);
    unsubscribe();
  }
}

onTurnEnd((sessionId, end) => {
  setSuggestion(sessionId, undefined);
  if (
    end === "done"
    && useSettingsStore.getState().suggestNextPrompt
    && !useMessageQueueStore.getState().queues[sessionId]?.length
    && answered(sessionId)
  ) void suggest(sessionId);
});
