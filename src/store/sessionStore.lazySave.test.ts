import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invokeMock = vi.fn(async (..._args: unknown[]): Promise<unknown> => null);
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invokeMock(...args), isTauri: () => true }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ label: "test" }) }));

import { flushSessionPersistence, useSessionStore } from "./sessionStore";

const savesOf = (calls: unknown[][]) =>
  calls.filter(([command]) => command === "sessions_save").map(([, args]) => (args as { payload: string }).payload);

describe("saving while a reply streams", () => {
  beforeEach(async () => {
    await flushSessionPersistence();
    invokeMock.mockClear();
    useSessionStore.setState({ persistError: null });
  });
  afterEach(() => { vi.restoreAllMocks(); });

  it("converts the history once per save, not once per chunk", async () => {
    const { activeSessionId: id, replaceMessages, updateLastMessage } = useSessionStore.getState();
    replaceMessages(id, [{ role: "user", content: "q" }, { role: "assistant", content: "" }]);
    const stringify = vi.spyOn(JSON, "stringify");
    for (let i = 0; i < 50; i += 1) updateLastMessage(id, { content: `text ${i}` });
    const whole = () => stringify.mock.calls.filter(([value]) => typeof value === "object" && value !== null && "sessions" in value);
    expect(whole()).toHaveLength(0);

    await flushSessionPersistence();
    expect(whole()).toHaveLength(1);
    const saves = savesOf(invokeMock.mock.calls);
    expect(saves).toHaveLength(1);
    const saved = JSON.parse(saves[0]);
    expect(Object.keys(saved).sort()).toEqual(["activeSessionId", "crews", "groups", "sessions"]);
    expect(saved.sessions.find((session: { id: string }) => session.id === id).messages[1].content).toBe("text 49");
  });

  it("reports a history that cannot be saved to the user and to whoever waits for it", async () => {
    const { activeSessionId: id, replaceMessages } = useSessionStore.getState();
    replaceMessages(id, [{ role: "user", content: "q" }]);
    vi.spyOn(JSON, "stringify").mockImplementationOnce(() => { throw new Error("too large"); });
    await expect(flushSessionPersistence()).rejects.toThrow("too large");
    expect(useSessionStore.getState().persistError).toContain("too large");
  });
});
