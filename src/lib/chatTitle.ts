/**
 * Names a new chat after what it is about, once its first answer is there.
 * Until then, and if no title comes back, it keeps the start of the first
 * message.
 */
import { hasAutomaticTitle, useSessionStore } from "../store/sessionStore";
import { useSettingsStore } from "../store/settingsStore";
import { askAside } from "./askAside";
import { textContent, type ChatMessage } from "./llamaClient";
import { answered } from "./messageQueue";
import { onTurnEnd } from "./turnEnd";
import type { ResolvedTarget } from "./turnEngine";

const MAX_CONTEXT_CHARS = 2_000;
const MAX_TITLE_CHARS = 60;
/** The first turns can fail or be stopped, but an old chat keeps its title. */
const MAX_USER_MESSAGES = 3;

const INSTRUCTIONS =
  "Write a title for the conversation below: what it is about, in the user's language, at most 6 words. Reply with the title alone, without quotes or a full stop.";

/** The model's reply as a title, or null if it is not one. */
export function readTitle(reply: string): string | null {
  const title = reply.trim()
    .replace(/^#+\s*/, "")
    .replace(/^[\s"'“”„«*`]+|[\s"'“”»*`.。]+$/g, "");
  return !title || title.includes("\n") || title.length > MAX_TITLE_CHARS ? null : title;
}

function beginning(messages: readonly ChatMessage[]): string {
  const first = (role: ChatMessage["role"]) =>
    textContent(messages.find((message) => message.role === role && textContent(message.content).trim())?.content ?? "")
      .slice(0, MAX_CONTEXT_CHARS);
  return `User: ${first("user")}\n\nAssistant: ${first("assistant")}`;
}

async function name(sessionId: string, target: ResolvedTarget, messages: readonly ChatMessage[]): Promise<void> {
  const reply = await askAside(sessionId, target, INSTRUCTIONS, beginning(messages));
  const title = reply && readTitle(reply);
  if (title) useSessionStore.getState().setModelTitle(sessionId, title);
}

onTurnEnd((sessionId, end, target) => {
  if (end !== "done" || !target || !useSettingsStore.getState().nameChats || !answered(sessionId)) return;
  const session = useSessionStore.getState().sessions.find((candidate) => candidate.id === sessionId);
  if (
    session
    && session.modelTitle === undefined
    && hasAutomaticTitle(session)
    && session.messages.filter((message) => message.role === "user").length <= MAX_USER_MESSAGES
  ) void name(sessionId, target, session.messages);
});
