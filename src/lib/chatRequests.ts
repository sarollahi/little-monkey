import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect } from "react";
import { flushSessionPersistence, useSessionStore } from "../store/sessionStore";
import { errorMessage } from "./errors";

/** What the agent of a chat may have changed. The user has said yes to it by the
 * time it arrives here: see `chat_requests.rs`. */
export interface ChatChange {
  id: string;
  chat: string;
  change: "rename" | "pin" | "unpin" | "archive" | "unarchive";
  title?: string;
}

async function carryOut({ chat, change, title }: ChatChange): Promise<void> {
  const store = useSessionStore.getState();
  const session = store.sessions.find(({ id }) => id === chat);
  // The agent reads these, not the user.
  if (!session) throw new Error("There is no such chat any more.");
  if (change === "rename" && title?.trim()) store.renameSession(chat, title);
  else if (change === "pin" && session.archived) throw new Error("The chat is archived. Bring it back first.");
  else if (change === "pin" || change === "unpin") {
    if (session.pinned !== (change === "pin")) store.togglePin(chat);
  } else if (change === "archive") store.archiveSession(chat);
  else if (change === "unarchive") store.unarchiveSession(chat);
  else throw new Error("The app does not know this change.");
  // Only what is on disk is done.
  await flushSessionPersistence();
}

/** Renames, pins and archives chats for the agent, and tells it what became of it. */
export function useChatRequests(): void {
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void listen<ChatChange>("chats://change", ({ payload }) => {
      // Every window of the app hears this event, and only this one keeps the chats.
      if (disposed || getCurrentWindow().label !== "main") return;
      void carryOut(payload)
        .then(() => null, (reason: unknown) => errorMessage(reason))
        .then((error) => invoke("chat_change_done", { id: payload.id, error }))
        .catch(() => undefined);
    }).then((cleanup) => {
      if (disposed) cleanup();
      else unlisten = cleanup;
    }).catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);
}
