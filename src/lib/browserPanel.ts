import { useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { sessionsAwaitingPermission, sessionStatus } from "../components/Chat/sessionStatus";
import { useExternalConversationStore } from "../store/externalConversationStore";
import { useMessageQueueStore } from "../store/messageQueueStore";
import { usePermissionStore } from "../store/permissionStore";
import { useRunApprovalStore } from "../store/runApprovalStore";
import { sessionDisplayTitle, useSessionStore } from "../store/sessionStore";
import { useTurnStatusStore } from "../store/turnStatusStore";
import { stopTurn } from "./agentLoop";
import type { CompanionComposePayload } from "./companionClient";
import { errorMessage } from "./errors";
import { shownError } from "./i18n";
import { textContent } from "./llamaClient";
import { sendNextQueued } from "./messageQueue";
import { pageAttachment, withAddress } from "./quickEntry";

/** What somebody did in a panel beside a page of their own browser. */
export interface BrowserPanelStep {
  /** The panel, which has a new id each time it opens. */
  panel: string;
  /** `open` shows a chat, `show` brings it on screen here, and `detach` ends
   * its connection to a tab. */
  op: "open" | "close" | "send" | "stop" | "show" | "detach";
  /** The tab that the user connected the chat to. */
  scope?: { id: string; tab: number } | null;
  /** The chat it is about, or none for a new one. */
  chat?: string | null;
  text?: string | null;
  page?: CompanionComposePayload["page"] | null;
}

/** What such a panel shows. */
export interface BrowserPanelView {
  chat: string;
  title: string;
  messages: { role: "user" | "assistant"; text: string }[];
  working: boolean;
  activity: string;
  /** The chat waits for an answer that can only be given here. The panel must
   * not take it: it arrives in a file, which a program could write as well. */
  asks: boolean;
  failed: string | null;
}

/** For a chat that was deleted here. */
interface Gone {
  chat: string;
  gone: true;
}

const MOST_MESSAGES = 40;
const MOST_TEXT = 20_000;
/** For all panels together: Chrome takes 1 MB at once, and a letter can need three bytes. */
const MOST_AT_ONCE = 240_000;
/** While an answer is being written, it changes with every word. */
const PAUSE = 250;

/** The chat that each open panel shows. */
const panels = new Map<string, string>();

/** The newest messages that fit into `room` letters. */
function newest(messages: BrowserPanelView["messages"], room: number): BrowserPanelView["messages"] {
  const shown: BrowserPanelView["messages"] = [];
  let left = room;
  for (const { role, text } of messages.slice(-MOST_MESSAGES).reverse()) {
    if (left <= 0) break;
    const most = Math.min(MOST_TEXT, Math.floor(left));
    shown.unshift({ role, text: text.length > most ? `${text.slice(0, most)}…` : text });
    left -= Math.min(most, text.length);
  }
  return shown;
}

function view(chat: string, room: number): BrowserPanelView | Gone {
  const { sessions, runningTurns, turnOutcomes, turnSessions } = useSessionStore.getState();
  const session = sessions.find((candidate) => candidate.id === chat);
  if (!session) return { chat, gone: true };
  const { queues, dispatching, failures } = useMessageQueueStore.getState();
  const status = sessionStatus(
    session,
    runningTurns[chat] === true || chat in dispatching,
    turnOutcomes[chat],
    sessionsAwaitingPermission(usePermissionStore.getState().queue, turnSessions, useRunApprovalStore.getState().waiting).has(chat),
  );
  const messages: BrowserPanelView["messages"] = [];
  for (const { role, content } of session.messages) {
    const text = textContent(content).trim();
    if ((role === "user" || role === "assistant") && text) messages.push({ role, text });
  }
  // What waits for the running answer has no message yet.
  for (const { text } of queues[chat] ?? []) messages.push({ role: "user", text });
  const failure = failures[chat];
  return {
    chat,
    title: sessionDisplayTitle(session),
    messages: newest(messages, room),
    working: status === "working",
    activity: useTurnStatusStore.getState().turns[chat]?.activity ?? "",
    asks: status === "attention",
    failed: failure ? String(shownError(errorMessage(failure.reason))) : null,
  };
}

/** A new chat, without taking the one away that is on screen here. */
function newChat(): string {
  const before = useSessionStore.getState().activeSessionId;
  useSessionStore.getState().newSession();
  const chat = useSessionStore.getState().activeSessionId;
  // It took the place of an empty one, which then is not there any more.
  if (useSessionStore.getState().sessions.some((session) => session.id === before)) {
    useSessionStore.getState().switchSession(before);
  }
  return chat;
}

async function carryOut({ panel, op, chat, text, page, scope }: BrowserPanelStep, showChat: () => void): Promise<void> {
  const known = chat && useSessionStore.getState().sessions.some((session) => session.id === chat) ? chat : null;
  if (op === "close") {
    panels.delete(panel);
    return;
  }
  // One that is gone is told as such.
  if (chat) panels.set(panel, chat);
  else panels.delete(panel);
  if (op === "send" && text?.trim()) {
    const target = known ?? newChat();
    panels.set(panel, target);
    // Before the turn begins: it looks up then which tab it belongs to.
    const refused: unknown = scope
      ? await invoke("chrome_bind_chat", { chat: target, scope }).then(() => null, (reason) => reason ?? "unavailable")
      : null;
    const message = page ? withAddress(text.trim(), page) : text.trim();
    const attachments = page ? [pageAttachment(page)] : [];
    useMessageQueueStore.getState().add(target, {
      text: message,
      attachments,
      ultracode: false,
      changesOptional: Boolean(scope),
      draft: { input: message, attachments, pastedPlacements: [] },
    });
    // Unsent, it stays for another try instead of being answered without the page.
    if (refused !== null) useMessageQueueStore.getState().setFailure(target, refused);
    else void sendNextQueued(target);
  } else if (op === "detach" && known) {
    await invoke("chrome_unbind_chat", { chat: known });
  } else if (op === "stop" && known) {
    stopTurn(known);
  } else if (op === "show" && known) {
    useExternalConversationStore.getState().select(null);
    showChat();
    useSessionStore.getState().switchSession(known);
  }
}

/** Shows chats in the panels of the user's browser, and does what is asked for
 * there. `showChat` brings the chat area on screen. */
export function useBrowserPanels(showChat: () => void): void {
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    let timer: number | undefined;
    let told = "{}";

    const tell = () => {
      timer = undefined;
      const room = MOST_AT_ONCE / Math.max(panels.size, 1);
      const views = Object.fromEntries([...panels].map(([panel, chat]) => [panel, view(chat, room)]));
      const next = JSON.stringify(views);
      if (next === told) return;
      told = next;
      void invoke("chrome_panels_show", { views }).catch(() => { told = ""; });
    };
    const changed = () => {
      if (timer === undefined && (panels.size > 0 || told !== "{}")) timer = window.setTimeout(tell, PAUSE);
    };
    const stores = [useSessionStore, useMessageQueueStore, usePermissionStore, useRunApprovalStore, useTurnStatusStore].map((store) => store.subscribe(changed));

    void listen<BrowserPanelStep>("chrome://panel", ({ payload }) => {
      // Every window of the app hears this event.
      if (disposed || getCurrentWindow().label !== "main") return;
      void carryOut(payload, showChat).catch((reason) => {
        // The panel and the app both show it with the chat.
        const chat = panels.get(payload.panel);
        if (chat) useMessageQueueStore.getState().setFailure(chat, reason);
      }).finally(changed);
    }).then((cleanup) => {
      if (disposed) cleanup();
      else unlisten = cleanup;
    }).catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
      window.clearTimeout(timer);
      for (const stop of stores) stop();
    };
  }, [showChat]);
}
