// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  invoke: (...args: unknown[]) => invoke(...args),
}));

import type { StorageReport } from "../../lib/storageUsage";
import { StoragePanel } from "./StoragePanel";

const MIB = 1024 ** 2;
const REPORT: StorageReport = {
  root: "/data",
  totalBytes: 130 * MIB,
  freeBytes: 500 * MIB,
  unreadable: 0,
  entries: [
    { kind: "models", bytes: 100 * MIB, path: "/data/models" },
    { kind: "undoHistory", bytes: 20 * MIB, path: "/data/checkpoints" },
    { kind: "worktrees", bytes: 10 * MIB, path: "/data/agent-worktrees" },
  ],
};
let answers: Record<string, () => unknown>;
const called = (command: string) => invoke.mock.calls.filter(([name]) => name === command).length;
const row = (name: string) => within(screen.getByText(name).closest("li")!);

beforeEach(() => {
  answers = { storage_report: () => REPORT };
  invoke.mockReset().mockImplementation(async (command: string) => answers[command]?.());
});
afterEach(cleanup);

describe("StoragePanel", () => {
  it("lists what is kept, with its size and where it is managed", async () => {
    const onOpenTab = vi.fn();
    render(<StoragePanel onOpenTab={onOpenTab} />);
    expect(await screen.findByText(/130\.0 MB|130\.0 MiB/)).toBeTruthy();
    expect(screen.getAllByRole("listitem")).toHaveLength(3);
    expect(row("Models").queryByRole("button", { name: "Delete…" })).toBeNull();

    fireEvent.click(row("Models").getByRole("button", { name: "Manage" }));
    expect(onOpenTab).toHaveBeenCalledWith("runtimehub");
    fireEvent.click(row("Models").getByRole("button", { name: "Show" }));
    expect(invoke).toHaveBeenCalledWith("reveal_in_finder", { path: "/data/models" });
  });

  it("deletes only after a second, explained step, and measures again", async () => {
    answers.storage_clear_worktrees = () => ({ removed: 2, kept: 1 });
    render(<StoragePanel onOpenTab={vi.fn()} />);
    await screen.findByText("Agent working copies");

    fireEvent.click(row("Agent working copies").getByRole("button", { name: "Delete…" }));
    expect(screen.getByText(/those less than three days old, are kept/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(called("storage_clear_worktrees")).toBe(0);

    fireEvent.click(row("Agent working copies").getByRole("button", { name: "Delete…" }));
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    expect(await screen.findByText(/Deleted: 2\. Kept: 1/)).toBeTruthy();
    await waitFor(() => expect(called("storage_report")).toBe(2));
    expect(called("storage_clear_worktrees")).toBe(1);
    expect(called("storage_clear_undo_history")).toBe(0);
  });

  it("says why something was not deleted, and keeps the list", async () => {
    answers.storage_clear_undo_history = () => {
      throw new Error("An undo is running. Try again when it is done.");
    };
    render(<StoragePanel onOpenTab={vi.fn()} />);
    await screen.findByText("Undo history");
    fireEvent.click(row("Undo history").getByRole("button", { name: "Delete…" }));
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    expect((await screen.findByRole("alert")).textContent).toContain("An undo is running");
    expect(screen.getAllByRole("listitem")).toHaveLength(3);
  });

  it("does not pass a partial sum off as the whole", async () => {
    answers.storage_report = () => ({ ...REPORT, unreadable: 4, freeBytes: null });
    render(<StoragePanel onOpenTab={vi.fn()} />);
    expect(await screen.findByText(/could not be read: 4/)).toBeTruthy();
    expect(screen.queryByText(/free on this disk/)).toBeNull();
  });
});
