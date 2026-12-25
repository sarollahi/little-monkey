// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useSessionStore } from "../../store/sessionStore";
import { UndoToast } from "./UndoToast";

let id = "";
const has = () => useSessionStore.getState().sessions.some((session) => session.id === id);

beforeEach(() => {
  vi.useFakeTimers();
  useSessionStore.getState().newSession();
  id = useSessionStore.getState().activeSessionId;
  useSessionStore.getState().addMessage(id, { role: "user", content: "Plan the trip" });
  render(<UndoToast />);
  act(() => useSessionStore.getState().deleteSession(id));
});
afterEach(() => { cleanup(); vi.useRealTimers(); });

it("names the chat and brings it back", () => {
  expect(screen.getByRole("status").textContent).toContain("Plan the trip");
  expect(has()).toBe(false);
  fireEvent.click(screen.getByRole("button", { name: "Undo" }));
  expect(has()).toBe(true);
  expect(screen.getByRole("status").textContent).toBe("");
});

it("goes away by itself, but not from under the pointer", () => {
  const toast = screen.getByRole("status").firstElementChild!;
  act(() => { vi.advanceTimersByTime(9_000); });
  fireEvent.pointerEnter(toast);
  act(() => { vi.advanceTimersByTime(60_000); });
  expect(screen.queryByRole("button", { name: "Undo" })).not.toBeNull();
  fireEvent.pointerLeave(toast);
  act(() => { vi.advanceTimersByTime(10_000); });
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  expect(useSessionStore.getState().undoableSession).toBeNull();
});
