import { useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { activityCallCommandLine, recordedCalls, resultLooksLikeError, type ActivityCall } from "../components/Chat/activityTimeline";
import { sessionsAwaitingPermission, sessionStatus } from "../components/Chat/sessionStatus";
import { useExternalConversationStore } from "../store/externalConversationStore";
import { useMessageQueueStore } from "../store/messageQueueStore";
import { usePermissionStore } from "../store/permissionStore";
import { useRunApprovalStore } from "../store/runApprovalStore";
import { sessionDisplayTitle, useSessionStore } from "../store/sessionStore";
import { useTurnStatusStore } from "../store/turnStatusStore";
import { useModelStore } from "../store/modelStore";
import { useSettingsStore } from "../store/settingsStore";
import { stopTurn } from "./agentLoop";
import { saveBrowserWorkflow } from "./browserWorkflow";
import { chatModelChoice, chooseChatEffort, chooseChatModel, type ChatModelChoice } from "./chatModels";
import type { CompanionComposePayload } from "./companionClient";
import { errorMessage } from "./errors";
import { shownError } from "./i18n";
import { textContent, type ChatMessage } from "./llamaClient";
import { sendNextQueued } from "./messageQueue";
import { pageAttachment, withAddress } from "./quickEntry";
import { splitAtSteps } from "./turnSteps";

/** What somebody did in a panel beside a page of their own browser. */
export interface BrowserPanelStep {
  /** The panel, which has a new id each time it opens. */
  panel: string;
  /** `open` shows a chat, `show` brings it on screen here, `detach` ends its
   * connection to a tab, `model` and `effort` choose what answers, and
   * `workflow` keeps recorded steps. */
  op: "open" | "close" | "send" | "stop" | "show" | "detach" | "model" | "effort" | "workflow";
  /** The tab that the user connected the chat to. */
  scope?: { id: string; tab: number } | null;
  /** The chat it is about, or none for a new one. */
  chat?: string | null;
  text?: string | null;
  page?: CompanionComposePayload["page"] | null;
  /** The key of a model, or a level of effort. */
  choice?: string | null;
  workflow?: string | null;
  /** The backend says so: a paired browser signed the workflow. */
  trusted?: boolean;
}

/** Something the agent did. What came of it stays here: it can be a file. */
export interface BrowserPanelAct {
  text: string;
  /** What it did in the browser, which the panel has words of its own for. */
  action?: string;
  state: "running" | "done" | "failed";
}

export interface BrowserPanelMessage {
  role: "user" | "assistant" | "steps";
  text: string;
  steps?: BrowserPanelAct[];
}

/** What such a panel shows. Without a chat it still says what would answer. */
export interface BrowserPanelView {
  chat: string | null;
  title: string;
  messages: BrowserPanelMessage[];
  working: boolean;
  activity: string;
  /** The chat waits for an answer. A plain yes from the panel would not count:
   * it arrives in a file, which a program could write as well. */
  asks: boolean;
  /** The question, if the panel may answer it with a signature. The backend
   * checks all of that again: see chrome_approvals.rs. */
  approval?: { run: string; request: string; operation: string; question: string } | null;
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

/** The chat that each open panel shows, or null before there is one. */
const panels = new Map<string, string | null>();
/** Why the last choice of a model, or saving a workflow, did not work. */
let choiceFailed: string | null = null;
/** Why the last message of a chat was not sent. A chat that is on screen here
 * takes the reason out of the store at once, and the panel would never see it. */
const unsent = new Map<string, string>();

/** The newest messages that fit into `room` letters. */
function newest(messages: BrowserPanelView["messages"], room: number): BrowserPanelView["messages"] {
  const shown: BrowserPanelView["messages"] = [];
  let left = room;
  for (const message of messages.slice(-MOST_MESSAGES).reverse()) {
    if (left <= 0) break;
    const { text, steps } = message;
    const most = Math.min(MOST_TEXT, Math.floor(left));
    shown.unshift({ ...message, text: text.length > most ? `${text.slice(0, most)}…` : text });
    left -= Math.min(most, text.length) + (steps ? JSON.stringify(steps).length : 0);
  }
  return shown;
}

/** Of the steps of one part of an answer. An agent can take a hundred. */
const MOST_STEPS = 20;

function act(call: ActivityCall): BrowserPanelAct {
  let action: unknown;
  try {
    if (call.name === "chrome_browser") action = (JSON.parse(call.args) as { action?: unknown }).action;
  } catch {
    // Then it is named like any other tool.
  }
  return {
    text: activityCallCommandLine(call).slice(0, 200),
    ...(typeof action === "string" ? { action } : {}),
    state: call.result === undefined ? "running" : resultLooksLikeError(call.result) ? "failed" : "done",
  };
}

/** The transcript as the panel shows it: what was said, and between that what
 * the agent did. */
function conversation(messages: readonly ChatMessage[]): BrowserPanelMessage[] {
  const results = new Map(messages.flatMap(({ role, tool_call_id: id, content }) => (role === "tool" && id ? [[id, textContent(content)]] : [])));
  const shown: BrowserPanelMessage[] = [];
  const add = (role: "user" | "assistant", text: string, calls: ActivityCall[] = []) => {
    if (text.trim()) shown.push({ role, text: text.trim() });
    if (calls.length) shown.push({ role: "steps", text: "", steps: calls.slice(-MOST_STEPS).map(act) });
  };
  for (const { role, content, steps, tool_calls: calls } of messages) {
    if (role === "user") add(role, textContent(content));
    if (role !== "assistant") continue;
    if (steps?.length) {
      for (const part of splitAtSteps(textContent(content), steps)) add(role, part.text, recordedCalls(part.steps));
    } else {
      add(role, textContent(content), calls?.map(({ id, function: { name, arguments: args } }) => ({ id, name, args, result: results.get(id), recorded: true })));
    }
  }
  return shown;
}

const NO_CHAT: Omit<BrowserPanelView, "failed"> = { chat: null, title: "", messages: [], working: false, activity: "", asks: false };

function view(chat: string | null, room: number): BrowserPanelView | Gone {
  if (chat === null) return { ...NO_CHAT, failed: choiceFailed };
  const { sessions, runningTurns, turnOutcomes, turnSessions } = useSessionStore.getState();
  const session = sessions.find((candidate) => candidate.id === chat);
  if (!session) return { chat, gone: true };
  const { queues, dispatching } = useMessageQueueStore.getState();
  const status = sessionStatus(
    session,
    runningTurns[chat] === true || chat in dispatching,
    turnOutcomes[chat],
    sessionsAwaitingPermission(usePermissionStore.getState().queue, turnSessions, useRunApprovalStore.getState().waiting).has(chat),
  );
  const messages = conversation(session.messages);
  // What waits for the running answer has no message yet.
  for (const { text } of queues[chat] ?? []) messages.push({ role: "user", text });
  if (runningTurns[chat]) unsent.delete(chat);
  const waiting = useRunApprovalStore.getState().waiting[chat];
  const answerable = waiting?.tool === "chrome_browser" && !waiting.sensitive && waiting.question !== undefined;
  return {
    chat,
    title: sessionDisplayTitle(session),
    messages: newest(messages, room),
    working: status === "working",
    activity: useTurnStatusStore.getState().turns[chat]?.activity ?? "",
    asks: status === "attention",
    approval: answerable
      ? { run: waiting.runId, request: waiting.requestId, operation: waiting.operationSha256, question: waiting.question! }
      : null,
    failed: unsent.get(chat) ?? choiceFailed,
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

/** The path of a local model that is still loading: the message waits for it. */
function loadingModel(): string | undefined {
  const { activeProvider, llamaStatus, active } = useModelStore.getState();
  return activeProvider === "local" && llamaStatus === "starting" ? active?.path ?? undefined : undefined;
}

async function carryOut({ panel, op, chat, text, page, scope, choice, workflow, trusted }: BrowserPanelStep, showChat: () => void): Promise<void> {
  const known = chat && useSessionStore.getState().sessions.some((session) => session.id === chat) ? chat : null;
  if (op === "close") {
    panels.delete(panel);
    return;
  }
  // One that is gone is told as such.
  panels.set(panel, chat ?? null);
  choiceFailed = null;
  if (op === "send" && text?.trim()) {
    const target = known ?? newChat();
    panels.set(panel, target);
    unsent.delete(target);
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
      localModelPath: loadingModel(),
      changesOptional: Boolean(scope),
      draft: { input: message, attachments, pastedPlacements: [] },
    });
    // Unsent, it stays for another try instead of being answered without the page.
    if (refused !== null) useMessageQueueStore.getState().setFailure(target, refused);
    else void sendNextQueued(target);
  } else if (op === "detach" && known) {
    await invoke("chrome_unbind_chat", { chat: known });
  } else if (op === "model" && choice) {
    // Not awaited: a local one takes its time, and the panel shows that it loads.
    void chooseChatModel(choice).catch((reason) => { choiceFailed = String(shownError(errorMessage(reason))); });
  } else if (op === "workflow" && workflow) {
    await saveBrowserWorkflow(workflow, trusted === true).catch((reason) => { choiceFailed = String(shownError(errorMessage(reason))); });
  } else if (op === "effort") {
    chooseChatEffort(choice ?? null);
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
      const choice: ChatModelChoice | null = panels.size > 0 ? chatModelChoice() : null;
      const views = Object.fromEntries([...panels].map(([panel, chat]) => [panel, { ...view(chat, room), choice }]));
      const next = JSON.stringify(views);
      if (next === told) return;
      told = next;
      void invoke("chrome_panels_show", { views }).catch(() => { told = ""; });
    };
    const changed = () => {
      if (timer === undefined && (panels.size > 0 || told !== "{}")) timer = window.setTimeout(tell, PAUSE);
    };
    const stores = [useSessionStore, useMessageQueueStore, usePermissionStore, useRunApprovalStore, useTurnStatusStore, useModelStore, useSettingsStore].map((store) => store.subscribe(changed));

    stores.push(useMessageQueueStore.subscribe(({ failures }) => {
      for (const chat of panels.values()) {
        const failure = chat && failures[chat];
        if (failure) unsent.set(chat, String(shownError(errorMessage(failure.reason))));
      }
    }));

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
