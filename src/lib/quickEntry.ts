import { useEffect } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { useExternalConversationStore } from "../store/externalConversationStore";
import type { ComposerDraft } from "../store/messageQueueStore";
import { useSessionStore } from "../store/sessionStore";
import { companionClient, type CompanionComposePayload } from "./companionClient";
import { keepDraft } from "./composerDrafts";

type Page = NonNullable<CompanionComposePayload["page"]>;

/** A page of the user's browser, as something that a website wrote. */
export function pageAttachment(page: Page): ComposerDraft["attachments"][number] {
  const part = page.selection ? "Only the text that the user selected" : "The page's text";
  return {
    path: page.url,
    isDir: false,
    kind: "inline_text",
    label: page.title.trim() || page.url,
    content: `Title: ${page.title}\n${part}:\n\n${page.selection || page.text}`,
  };
}

/** The page itself is not shown with a sent message, so its address is. */
export const withAddress = (text: string, page: Page) => `${text}\n\n${page.url}`;

/** Starts a chat with what was typed in the companion window. The composer of
 * the new chat sends it, so that it is treated like any other message, and
 * still has the text if it could not be sent. */
export function startQuickEntry({ text, imageDataUrl, source, page }: CompanionComposePayload): void {
  useSessionStore.getState().newSession();
  const attachments: ComposerDraft["attachments"] = [];
  if (imageDataUrl) {
    attachments.push({ path: `companion://${source}/${Date.now()}.png`, isDir: false, kind: "image", dataUrl: imageDataUrl });
  }
  if (page) attachments.push(pageAttachment(page));
  const input = page ? withAddress(text, page) : text;
  keepDraft(useSessionStore.getState().activeSessionId, { input, attachments, pastedPlacements: [], send: true });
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
