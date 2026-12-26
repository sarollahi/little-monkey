// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args), isTauri: () => true }));

import { ChangesPanel } from "./ChangesPanel";
import { MemoryHistory } from "./MemoryHistory";

const revision = (id: string, label: string, sequence = 1) => ({
  revisionId: id, parentId: null, branch: "main", sequence, createdAt: 1_790_000_000_000 + sequence, label, contentSha256: id, bytes: 1, changeId: "c",
});
const entry = (kind: string, entityId: string, title: string | null, label = "Saved") => ({ kind, entityId, title, revision: revision(`${kind}-${entityId}`, label) });
const change = (changeId: string | null, ...entries: ReturnType<typeof entry>[]) => ({ changeId, createdAt: 1_790_000_000_000, entries });

let changes: unknown[];
let histories: string[];
beforeEach(() => {
  changes = [
    change("1", entry("mcp-config", "servers", null), entry("mcp-server", "s1", "Files", "Edited Files")),
    change("2", entry("memory", "/home/me/shop", null, "Forgotten: likes tea")),
    change("3", entry("rules", "project:/home/me/shop/MONKEY.md", null)),
    change("4", entry("prompt-library", "library", null)),
  ];
  histories = ["/home/me/shop", "__global__"];
  invoke.mockReset();
  invoke.mockImplementation(async (command: string, args: Record<string, unknown>) => {
    if (command === "config_revisions_changes") return changes;
    if (command === "config_revisions_entities") return histories;
    if (command === "config_revisions_history") return [revision("new", "Forgotten: likes tea", 2), revision("old", "Remembered: likes tea")];
    if (command === "config_revisions_branches") return [];
    if (command === "config_revisions_get") return { ...revision(String(args.revisionId), ""), content: `state ${String(args.revisionId)}` };
    return 1;
  });
});
afterEach(cleanup);

it("lists what changed on every page of Settings, each thing once", async () => {
  render(<ChangesPanel />);
  const rows = await screen.findAllByRole("listitem");
  expect(rows.map((row) => within(row).getAllByRole("button")).flat()).toHaveLength(4);
  expect(within(rows[0]).getByText("Files")).toBeTruthy();
  expect(within(rows[0]).getByText("Edited")).toBeTruthy();
  expect(within(rows[0]).queryByText("MCP servers")).toBeNull();
  expect(within(rows[1]).getByText("/home/me/shop")).toBeTruthy();
  expect(within(rows[2]).getByText("/home/me/shop/MONKEY.md")).toBeTruthy();
  expect(within(rows[3]).getByText("Prompt library")).toBeTruthy();
});

it("shows one kind of entry when asked to", async () => {
  render(<ChangesPanel />);
  fireEvent.change(await screen.findByLabelText("Show"), { target: { value: "prompt" } });
  await waitFor(() => expect(screen.getAllByRole("listitem")).toHaveLength(1));
  fireEvent.change(screen.getByLabelText("Show"), { target: { value: "workflow" } });
  expect(await screen.findByText("No changes recorded yet.")).toBeTruthy();
});

it("restores memories right there and sends everything else to its own page", async () => {
  render(<ChangesPanel />);
  fireEvent.click(await screen.findByRole("button", { name: "Compare versions of Files" }));
  expect(await screen.findByText(/on this entry's own page/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Restore" })).toBeNull();

  fireEvent.click(screen.getByRole("button", { name: "Compare versions of /home/me/shop" }));
  fireEvent.click((await screen.findAllByRole("button", { name: "Restore" }))[1]);
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("memory_history_restore", { projectRoot: "/home/me/shop", snapshot: "state old" }),
  );
});

it("offers the history of every project that has one, and clears it only after a question", async () => {
  const onRestored = vi.fn(async () => {});
  render(<MemoryHistory changedBy={null} onRestored={onRestored} />);
  fireEvent.click(screen.getByRole("button", { name: "History" }));
  fireEvent.change(await screen.findByLabelText("Project"), { target: { value: "__global__" } });
  fireEvent.click((await screen.findAllByRole("button", { name: "Restore" }))[0]);
  await waitFor(() => expect(onRestored).toHaveBeenCalled());
  expect(invoke).toHaveBeenCalledWith("memory_history_restore", { projectRoot: null, snapshot: "state new" });

  fireEvent.click(screen.getByRole("button", { name: "Clear this history" }));
  expect(invoke).not.toHaveBeenCalledWith("memory_history_clear", expect.anything());
  fireEvent.click(screen.getByRole("button", { name: "Clear this history" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("memory_history_clear", { projectRoot: null }));
  await waitFor(() => expect(screen.queryByLabelText("Project")).toBeNull());
  expect(await screen.findByText(/shop/)).toBeTruthy();
});
