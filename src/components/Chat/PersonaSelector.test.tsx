// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", () => ({ invoke: () => Promise.resolve([]), isTauri: () => false }));

import { PersonaSelector } from "./PersonaSelector";
import { currentSystemPrompt } from "../../lib/systemPrompt";
import { useSessionStore } from "../../store/sessionStore";
import { useSettingsStore } from "../../store/settingsStore";

let id = "";
const session = (of = id) => useSessionStore.getState().sessions.find((entry) => entry.id === of)!;
const pill = () => screen.getAllByRole("button")[0];
const pick = (name: RegExp) => {
  fireEvent.click(pill());
  fireEvent.click(screen.getByRole("button", { name }));
};

beforeEach(() => {
  useSettingsStore.getState().setAnswerStyle(null);
  useSessionStore.getState().newSession();
  id = useSessionStore.getState().activeSessionId;
  render(<PersonaSelector sessionId={id} onManagePrompts={() => {}} />);
});
afterEach(cleanup);

it("sets the answer style of this chat only", () => {
  const other = useSessionStore.getState().sessions.find((entry) => entry.id !== id);
  pick(/^Concise/);
  expect(session().answerStyle).toBe("concise");
  expect(other?.answerStyle ?? null).toBeNull();
  expect(pill().textContent).toBe("Concise");
  pick(/^Normal/);
  expect(session().answerStyle).toBeNull();
  expect(pill().textContent).toBe("None");
});

it("starts new chats with the style only when asked to", () => {
  pick(/^Learning/);
  useSessionStore.getState().addMessage(id, { role: "user", content: "Hi" });
  useSessionStore.getState().newSession();
  expect(session(useSessionStore.getState().activeSessionId).answerStyle).toBeNull();

  pick(/Use Learning for new chats/);
  useSessionStore.getState().addMessage(useSessionStore.getState().activeSessionId, { role: "user", content: "Hi" });
  useSessionStore.getState().newSession();
  expect(session(useSessionStore.getState().activeSessionId).answerStyle).toBe("learning");
});

it("has a prompt section after the app's own guidance", () => {
  const plain = currentSystemPrompt();
  const styled = currentSystemPrompt(null, [], false, "", false, false, "concise");
  expect(plain).not.toContain("## Answer style");
  expect(styled.startsWith(plain)).toBe(true);
  expect(styled).toContain("## Answer style: concise");
});
