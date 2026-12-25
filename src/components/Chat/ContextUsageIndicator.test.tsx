// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", () => ({ invoke: () => Promise.resolve([]), isTauri: () => false }));

import { ContextUsageIndicator } from "./ContextUsageIndicator";
import { showContext } from "../../lib/backgroundUsage";
import { useUsageStore } from "../../store/usageStore";

const context = {
  instructions_tokens: 3_000,
  tools_tokens: 5_000,
  connected_tools_tokens: 0,
  messages_tokens: 50,
  tool_results_tokens: 1_950,
  limit_tokens: 100_000 as number | null,
};
const open = () => {
  render(<ContextUsageIndicator sessionId="s" />);
  fireEvent.click(screen.getByRole("button"));
};
const rows = () => screen.getAllByRole("term").map((term) => [term, ...term.parentElement!.querySelectorAll("dd")].map((cell) => cell.textContent));

beforeEach(() => useUsageStore.setState({ usageBySession: {}, contextLimit: 8_000 }));
afterEach(cleanup);

it("lists what fills the window the turn ran in", () => {
  showContext("s", context);
  open();
  expect(screen.getByRole("button").title).toBe("10%");
  expect(rows()).toEqual([
    ["Instructions, rules, and memories", "3,000", "3%"],
    ["Built-in tools", "5,000", "5%"],
    ["Messages", "50", "<1%"],
    ["Tool results", "1,950", "2%"],
    ["Free", "90,000", "90%"],
  ]);
});

it("leaves out shares and free space when nobody knows the window", () => {
  useUsageStore.setState({ contextLimit: null });
  showContext("s", { ...context, limit_tokens: null });
  open();
  expect(rows()[0]).toEqual(["Instructions, rules, and memories", "3,000"]);
  expect(rows()).toHaveLength(4);
});

it("shows only the total for a turn that did not report its parts", () => {
  useUsageStore.getState().setUsage("s", { promptTokens: 3_000, completionTokens: 1_000, totalTokens: 4_000 });
  open();
  expect(screen.getByText("4,000 / 8,000 tokens (50%)")).toBeTruthy();
  expect(screen.queryAllByRole("term")).toEqual([]);
});
