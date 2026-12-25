/**
 * Tells the user, through the operating system, that a chat is done or needs
 * them, when they are not looking at it.
 *
 * Loaded after the first paint (`main.tsx`). Every window reports the turns it
 * runs itself. A permission request reaches all windows at once, so only the
 * main window reports those.
 *
 * What a notification says is the chat's title and one of the app's own
 * sentences, never text from the chat: it may show up on a locked screen.
 */
import { invoke, isTauri } from "@tauri-apps/api/core";
import { getAllWindows, getCurrentWindow, type Window } from "@tauri-apps/api/window";
import { awaitsPlanApproval } from "../components/Chat/sessionStatus";
import { useLocaleStore } from "../store/localeStore";
import { useMessageQueueStore } from "../store/messageQueueStore";
import { usePermissionStore, type PermissionRequest } from "../store/permissionStore";
import { useSessionStore, type ChatSession } from "../store/sessionStore";
import { useSettingsStore } from "../store/settingsStore";
import { DEFAULT_LOCALE, loadLocaleTranslations, TRANSLATIONS } from "./i18n";
import { answered } from "./messageQueue";
import { awaitsAnswer } from "./questions";
import { onTurnEnd, onTurnWaiting, type TurnEnd } from "./turnEnd";
import { canContinue } from "./turnLimits";

const APP_NAME = "Little Monkey";

/** Time for the next queued message to start, or for a click on the request
 * that has just appeared. Neither is worth a notification. */
export const SETTLE_MS = 800;

/** `useT` is for components. */
async function t(key: string): Promise<string> {
  const { locale } = useLocaleStore.getState();
  await loadLocaleTranslations(locale);
  return TRANSLATIONS[locale]?.[key] ?? TRANSLATIONS[DEFAULT_LOCALE]?.[key] ?? key;
}

async function focused(window: Window): Promise<boolean> {
  try {
    return await window.isFocused();
  } catch {
    // Closed in the meantime.
    return false;
  }
}

function findSession(sessionId: string): ChatSession | undefined {
  return useSessionStore.getState().sessions.find((session) => session.id === sessionId);
}

/** Whether the user can see this chat in this window right now. */
async function looksAt(sessionId: string): Promise<boolean> {
  const { activeSessionId, splitSessionId } = useSessionStore.getState();
  return (sessionId === activeSessionId || sessionId === splitSessionId) && (await focused(getCurrentWindow()));
}

async function show(sessionId: string | null, body: string): Promise<void> {
  if (!useSettingsStore.getState().turnNotifications) return;
  const title = (sessionId && findSession(sessionId)?.title.trim()) || APP_NAME;
  try {
    await invoke("turn_notification_show", { notification: { sessionId, title, body } });
  } catch (error) {
    // The chat list shows the same state, so nothing is lost but the nudge.
    console.warn("Could not show a notification:", error);
  }
}

/** What to say about a turn that ended by itself. */
function describeEnd(session: ChatSession, end: TurnEnd): Promise<string> {
  if (end === "error") return t("TurnNotification.failed");
  if (awaitsPlanApproval(session)) return t("TurnNotification.plan");
  if (awaitsAnswer(session)) return t("TurnNotification.question");
  if (canContinue(session.messages)) return t("TurnNotification.stoppedEarly");
  return t(answered(session.id) ? "TurnNotification.finished" : "TurnNotification.failed");
}

async function reportEnd(sessionId: string, end: TurnEnd): Promise<void> {
  // The user pressed Stop, so they know.
  if (end === "cancelled") return;
  const busy = useSessionStore.getState().runningTurns[sessionId]
    || useMessageQueueStore.getState().dispatching[sessionId];
  const session = findSession(sessionId);
  if (busy || !session || (await looksAt(sessionId))) return;
  await show(sessionId, await describeEnd(session, end));
}

/** A background turn that waits for an approval, which is given in the inbox. */
async function reportWaiting(sessionId: string): Promise<void> {
  if (!useSessionStore.getState().runningTurns[sessionId] || (await looksAt(sessionId))) return;
  await show(sessionId, await t("TurnNotification.permission"));
}

async function reportRequest(request: PermissionRequest): Promise<void> {
  if (!usePermissionStore.getState().queue.some(({ id }) => id === request.id)) return;
  // The request covers every window, so looking at any of them is enough.
  if ((await Promise.all((await getAllWindows()).map(focused))).includes(true)) return;
  const sessionId = request.turn_id ? useSessionStore.getState().turnSessions[request.turn_id] : undefined;
  await show(sessionId ?? null, await t("TurnNotification.permission"));
}

function later(report: () => Promise<void>): void {
  setTimeout(() => {
    report().catch((error: unknown) => console.warn("Could not report on a turn:", error));
  }, SETTLE_MS);
}

/** Starts reporting for this window. Returns what stops it again. */
export function startTurnNotifications(): () => void {
  if (!isTauri()) return () => undefined;
  const window = getCurrentWindow();
  const stops = [
    onTurnEnd((sessionId, end) => later(() => reportEnd(sessionId, end))),
    onTurnWaiting((sessionId) => later(() => reportWaiting(sessionId))),
  ];
  if (window.label === "main") {
    stops.push(usePermissionStore.subscribe((state, previous) => {
      for (const request of state.queue) {
        if (!previous.queue.includes(request)) later(() => reportRequest(request));
      }
    }));
  }
  const listening = window.listen<string>("turn-notification://open", ({ payload: sessionId }) => {
    if (findSession(sessionId)) useSessionStore.getState().switchSession(sessionId);
  });
  listening.catch((error: unknown) => console.error("Clicks on notifications will not open their chat:", error));
  stops.push(() => void listening.then((stop) => stop(), () => undefined));
  return () => stops.forEach((stop) => stop());
}
