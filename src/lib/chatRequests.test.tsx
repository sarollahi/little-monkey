// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const tauri = vi.hoisted(() => ({
  hear: null as null | ((event: { payload: unknown }) => void),
  done: [] as { id: string; error: string | null }[],
  label: "main",
  save: null as string | null,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (name: string, handler: (event: { payload: unknown }) => void) => {
    if (name === "chats://change") tauri.hear = handler;
    return Promise.resolve(() => { tauri.hear = null; });
  },
  emit: () => Promise.resolve(),
}));
vi.mock("@tauri-apps/api/core", async (original) => ({
  ...await original<typeof import("@tauri-apps/api/core")>(),
  isTauri: () => true,
  invoke: (command: string, args?: unknown) => {
    if (command === "chat_change_done") tauri.done.push(args as { id: string; error: string | null });
    if (command === "sessions_save" && tauri.save) return Promise.reject(tauri.save);
    return Promise.resolve(null);
  },
}));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ label: tauri.label }) }));

import { useSessionStore } from "../store/sessionStore";
import { useChatRequests, type ChatChange } from "./chatRequests";

const store = useSessionStore.getState;
let chat = "";
const session = () => store().sessions.find(({ id }) => id === chat)!;
const ask = (change: Partial<ChatChange>) =>
  act(async () => {
    tauri.hear?.({ payload: { id: "ask-1", chat, ...change } });
    await new Promise((resolve) => setTimeout(resolve, 20));
  });

beforeEach(async () => {
  tauri.done = [];
  tauri.label = "main";
  tauri.save = null;
  store().newSession();
  chat = store().activeSessionId;
  store().addMessage(chat, { role: "user", content: "mine" });
  renderHook(() => useChatRequests());
  await act(async () => {});
});
afterEach(cleanup);

it("renames, pins and archives the chat it is asked for, and no other", async () => {
  store().newSession();
  const others = JSON.stringify(store().sessions.filter(({ id }) => id !== chat));
  await ask({ change: "rename", title: "Shop" });
  expect(session().title).toBe("Shop");
  await ask({ change: "pin" });
  await ask({ change: "pin" });
  expect(session().pinned).toBe(true);
  await ask({ change: "unpin" });
  await ask({ change: "unpin" });
  expect(session().pinned).toBe(false);
  await ask({ change: "archive" });
  expect(session().archived).toBe(true);
  await ask({ change: "unarchive" });
  expect(session().archived).toBe(false);
  expect(session().messages).toHaveLength(1);
  expect(tauri.done).toEqual(Array(7).fill({ id: "ask-1", error: null }));
  expect(JSON.stringify(store().sessions.filter(({ id }) => id !== chat))).toBe(others);
});

it("says what it could not do", async () => {
  const before = JSON.stringify(store().sessions);
  await ask({ chat: "gone", change: "archive" });
  await ask({ change: "delete" as ChatChange["change"] });
  await ask({ change: "rename", title: " " });
  expect(tauri.done.map(({ error }) => error)).toEqual([
    "There is no such chat any more.",
    "The app does not know this change.",
    "The app does not know this change.",
  ]);
  expect(JSON.stringify(store().sessions)).toBe(before);

  await ask({ change: "archive" });
  await ask({ change: "pin" });
  expect(tauri.done[4].error).toContain("archived");
  expect(session().pinned).toBe(false);
});

it("is no success if the chats could not be saved", async () => {
  tauri.save = "disk full";
  await ask({ change: "pin" });
  expect(tauri.done[0].error).toContain("disk full");
});

it("leaves it to the main window", async () => {
  tauri.label = "quick-entry";
  await ask({ change: "pin" });
  expect(tauri.done).toEqual([]);
  expect(session().pinned).toBe(false);
});
