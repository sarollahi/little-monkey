import { useEffect } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { useExternalConversationStore } from "../store/externalConversationStore";
import { useSessionStore } from "../store/sessionStore";
import { companionClient, type CompanionComposePayload } from "./companionClient";
import { keepDraft } from "./composerDrafts";

/** Starts a chat with what was typed in the companion window. The composer of
 * the new chat sends it, so that it is treated like any other message, and
 * still has the text if it could not be sent. */
export function startQuickEntry({ text, imageDataUrl, source }: CompanionComposePayload): void {
  useSessionStore.getState().newSession();
  keepDraft(useSessionStore.getState().activeSessionId, {
    input: text,
    attachments: imageDataUrl
      ? [{ path: `companion://${source}/${Date.now()}.png`, isDir: false, kind: "image", dataUrl: imageDataUrl }]
      : [],
    pastedPlacements: [],
    send: true,
  });
}

/** Listens for quick entries. `showChat` brings the chat area on screen, which
 * may be showing something else. */
export function useQuickEntry(showChat: () => void): void {
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void companionClient.onCompose((payload) => {
      // Every window of the app hears this event.
      if (disposed || !payload.newChat || getCurrentWindow().label !== "main") return;
      useExternalConversationStore.getState().select(null);
      showChat();
      startQuickEntry(payload);
    }).then((cleanup) => {
      if (disposed) cleanup();
      else unlisten = cleanup;
    }).catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [showChat]);
}
