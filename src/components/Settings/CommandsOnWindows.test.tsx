// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true }));

import { CommandsOnWindows } from "./CommandsOnWindows";

const agent = vi.spyOn(navigator, "userAgent", "get");
let folders = "closed";
let refused = false;

beforeEach(() => {
  folders = "closed";
  refused = false;
  agent.mockReturnValue("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
  invoke.mockReset();
  invoke.mockImplementation(async (command: string, args?: { open: boolean }) => {
    if (command === "command_folders_set") {
      if (refused) throw "Windows was not allowed to do this";
      folders = args!.open ? "open" : "closed";
    }
    return folders;
  });
});
afterEach(cleanup);

it("says what commands would see before it is allowed, and takes it back", async () => {
  render(<CommandsOnWindows />);
  expect((await screen.findByText(/see the names, but not the content/)).textContent).toContain("your user folder");
  fireEvent.click(screen.getByText("Allow"));
  expect(await screen.findByText(/Git, Node and npm work/)).toBeTruthy();
  fireEvent.click(screen.getByText("No longer allow"));
  expect(await screen.findByText("Allow")).toBeTruthy();
  expect(invoke.mock.calls.filter(([command]) => command === "command_folders_set").map(([, args]) => args)).toEqual([
    { open: true },
    { open: false },
  ]);
});

it("stays as it was when Windows is told no, and says so", async () => {
  refused = true;
  render(<CommandsOnWindows />);
  fireEvent.click(await screen.findByText("Allow"));
  expect((await screen.findByRole("alert")).textContent).toContain("not allowed");
  await waitFor(() => expect(screen.getByText("Allow").closest("button")!.disabled).toBe(false));
});

it("shows and asks nothing on other systems", () => {
  agent.mockReturnValue("Mozilla/5.0 (X11; Linux x86_64)");
  const { container } = render(<CommandsOnWindows />);
  expect(container.innerHTML).toBe("");
  expect(invoke).not.toHaveBeenCalled();
});
