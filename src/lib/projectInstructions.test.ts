import { beforeEach, expect, it, vi } from "vitest";

const sendFirst = vi.hoisted(() => vi.fn());
vi.mock("./messageQueue", () => ({ sendFirst }));

import { useSessionStore } from "../store/sessionStore";
import { draftProjectInstructions, draftRequest } from "./projectInstructions";

beforeEach(() => sendFirst.mockReset());

it("does not silence an AGENTS.md with a new file, also in an attached folder", () => {
  expect(draftRequest("MONKEY.md")).toContain("If only `AGENTS.md` exists, improve that one and don't create `MONKEY.md`");
  expect(draftRequest("web/MONKEY.md")).toContain("If only `web/AGENTS.md` exists, improve that one and don't create `web/MONKEY.md`");
});

it("asks in the given chat, or in a new one", () => {
  const open = useSessionStore.getState().activeSessionId;
  draftProjectInstructions(undefined, open);
  expect(sendFirst).toHaveBeenLastCalledWith(open, draftRequest("MONKEY.md"));

  useSessionStore.getState().addMessage(open, { role: "user", content: "Hello" });
  draftProjectInstructions("web/MONKEY.md");
  const [chat, text] = sendFirst.mock.calls[1];
  expect(chat).not.toBe(open);
  expect(chat).toBe(useSessionStore.getState().activeSessionId);
  expect(text).toBe(draftRequest("web/MONKEY.md"));
});
