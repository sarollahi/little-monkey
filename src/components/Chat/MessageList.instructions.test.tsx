// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const mocks = vi.hoisted(() => ({ rules: [] as unknown[], draft: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (command: string) => Promise.resolve(command === "rules_read" ? mocks.rules : []),
  isTauri: () => false,
}));
vi.mock("../../lib/projectInstructions", () => ({ draftProjectInstructions: mocks.draft }));

import { useWorkspaceStore } from "../../store/workspaceStore";
import MessageList from "./MessageList";

const OFFER = "Write this project's instructions";
const file = (scope: string, label: string) => ({ scope, label, path: "/p/MONKEY.md", content: "x", truncated: false });
const show = async (rules: unknown[], folder = true) => {
  mocks.rules = rules;
  useWorkspaceStore.setState({ roots: folder ? [{ id: "1", path: "/p", label: "p", is_primary: true }] : [] } as never);
  await act(async () => { render(<MessageList sessionId="s" messages={[]} />); });
};

beforeEach(() => mocks.draft.mockReset());
afterEach(cleanup);

it("offers to write the instructions of a project that has none", async () => {
  await show([file("global", "global"), file("project", "another folder")]);
  fireEvent.click(await screen.findByRole("button", { name: OFFER }));
  await waitFor(() => expect(mocks.draft).toHaveBeenCalledWith(undefined, "s"));
});

it.each([
  ["has instructions", [file("project", "p")], true],
  ["is not there", [], false],
])("offers nothing when the project %s", async (_when, rules, folder) => {
  await show(rules, folder);
  expect(screen.queryByRole("button", { name: OFFER })).toBeNull();
});
