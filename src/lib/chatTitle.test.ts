// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";

const model = vi.hoisted(() => ({ askAside: vi.fn() }));
vi.mock("./askAside", () => ({ askAside: model.askAside }));

import { useSessionStore } from "../store/sessionStore";
import { useSettingsStore } from "../store/settingsStore";
import { readTitle } from "./chatTitle";
import type { ChatMessage } from "./llamaClient";
import { announceTurnEnd, noteTurnTarget, type TurnEnd } from "./turnEnd";
import type { ResolvedTarget } from "./turnEngine";

const target: ResolvedTarget = { kind: "ollama", baseUrl: "http://localhost", model: "m" };
const first: ChatMessage[] = [{ role: "user", content: "Why is my build slow?" }, { role: "assistant", content: "It runs twice." }];
let id = "";
const title = () => useSessionStore.getState().sessions.find((session) => session.id === id)?.title;

function start(messages: ChatMessage[]): void {
  useSessionStore.getState().newSession();
  id = useSessionStore.getState().activeSessionId;
  for (const message of messages) useSessionStore.getState().addMessage(id, message);
}
async function endTurn(end: TurnEnd = "done"): Promise<void> {
  noteTurnTarget(id, target);
  announceTurnEnd(id, end);
  await new Promise((done) => setTimeout(done, 0));
}

beforeEach(() => {
  model.askAside.mockReset().mockResolvedValue("Slow build");
  useSettingsStore.getState().setNameChats(true);
  start(first);
});

it("names a new chat once, by the model that answered", async () => {
  expect(title()).toBe("Why is my build slow?");
  await endTurn();
  expect(title()).toBe("Slow build");
  expect(model.askAside).toHaveBeenCalledExactlyOnceWith(
    id, target, expect.any(String), "User: Why is my build slow?\n\nAssistant: It runs twice.",
  );
  useSessionStore.getState().addMessage(id, { role: "user", content: "And now?" });
  useSessionStore.getState().addMessage(id, { role: "assistant", content: "Faster." });
  await endTurn();
  expect(model.askAside).toHaveBeenCalledTimes(1);
});

it("keeps a title the user chose, also while the model thinks", async () => {
  model.askAside.mockImplementation(async () => {
    useSessionStore.getState().renameSession(id, "Mine");
    return "Slow build";
  });
  await endTurn();
  expect(title()).toBe("Mine");
  await endTurn();
  expect(model.askAside).toHaveBeenCalledTimes(1);
});

it("tries again after a turn without a usable title, but not in an old chat", async () => {
  model.askAside.mockResolvedValueOnce(null);
  await endTurn();
  expect(title()).toBe("Why is my build slow?");
  await endTurn();
  expect(title()).toBe("Slow build");

  model.askAside.mockClear();
  start([...first, ...first, ...first, ...first]);
  await endTurn();
  expect(model.askAside).not.toHaveBeenCalled();
});

it("asks nothing when turned off, or after a stop or a failure", async () => {
  await endTurn("cancelled");
  await endTurn("error");
  useSettingsStore.getState().setNameChats(false);
  await endTurn();
  expect(model.askAside).not.toHaveBeenCalled();
});

it.each([
  ["Slow build", "Slow build"], ["\"Slow build.\"\n", "Slow build"], ["# **Slow build**", "Slow build"], ["«Slow build»", "Slow build"],
  ["What is C++?", "What is C++?"], ["", null], ["...", null], ["One\nTwo", null], ["x".repeat(61), null],
])("reads %j as %j", (reply, expected) => expect(readTitle(reply)).toBe(expected));
