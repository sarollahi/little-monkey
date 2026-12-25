// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import type { CompanionComposePayload } from "./companionClient";

const tauri = vi.hoisted(() => ({
  label: "main",
  hear: null as null | ((event: { payload: unknown }) => void),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (_: string, handler: (event: { payload: unknown }) => void) => {
    tauri.hear = handler;
    return Promise.resolve(() => { tauri.hear = null; });
  },
  emit: () => Promise.resolve(),
}));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ label: tauri.label }) }));

import { useSessionStore } from "../store/sessionStore";
import { takeDraft } from "./composerDrafts";
import { useQuickEntry } from "./quickEntry";

const payload: CompanionComposePayload = { text: "hi", imageDataUrl: null, source: "text", utteranceId: null, newChat: true };
const showChat = vi.fn();
const active = () => useSessionStore.getState().activeSessionId;
const hear = (change: Partial<CompanionComposePayload>) => act(() => tauri.hear?.({ payload: { ...payload, ...change } }));

beforeEach(async () => {
  showChat.mockReset();
  tauri.label = "main";
  renderHook(() => useQuickEntry(showChat));
  await act(async () => {});
});
afterEach(cleanup);

it("opens a new chat with the text, ready to be sent", () => {
  const before = active();
  hear({});
  expect(active()).not.toBe(before);
  expect(showChat).toHaveBeenCalledTimes(1);
  expect(takeDraft(active())).toEqual({ input: "hi", attachments: [], pastedPlacements: [], send: true });
});

it("leaves everything else to the chat, and other windows alone", () => {
  const before = active();
  hear({ newChat: false });
  tauri.label = "session-1";
  hear({});
  expect(active()).toBe(before);
  expect(showChat).not.toHaveBeenCalled();
});
