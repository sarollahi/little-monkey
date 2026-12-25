/**
 * Suggests what the user may want to say next, shown in the empty composer.
 *
 * One small model call after a turn that gave an answer, so it is opt-in.
 */
import { create } from "zustand";
import { useMessageQueueStore } from "../store/messageQueueStore";
import { sessionMessages, useSessionStore } from "../store/sessionStore";
import { useSettingsStore } from "../store/settingsStore";
import { textContent, type ChatMessage } from "./llamaClient";
import { answered } from "./messageQueue";
import { askAside } from "./askAside";
import { onTurnEnd } from "./turnEnd";
import type { ResolvedTarget } from "./turnEngine";

const MAX_CONTEXT_CHARS = 4_000;
const MAX_SUGGESTION_CHARS = 160;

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

async function suggest(sessionId: string, target: ResolvedTarget): Promise<void> {
  const messages = sessionMessages(sessionId);
  const reply = await askAside(sessionId, target, INSTRUCTIONS, lastExchange(messages));
  const text = reply && readSuggestion(reply);
  if (text) setSuggestion(sessionId, { text, messages: messages.length });
}

onTurnEnd((sessionId, end, target) => {
  setSuggestion(sessionId, undefined);
  if (
    end === "done"
    && target
    && useSettingsStore.getState().suggestNextPrompt
    && !useMessageQueueStore.getState().queues[sessionId]?.length
    && answered(sessionId)
  ) void suggest(sessionId, target);
});
