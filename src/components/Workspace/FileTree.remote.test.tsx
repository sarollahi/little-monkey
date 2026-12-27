// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async (original) => ({ ...(await original<object>()), isTauri: () => true, invoke }));

import { useSessionStore } from "../../store/sessionStore";
import { FileTree } from "./FileTree";

const chat = { ...useSessionStore.getState().sessions[0], id: "there", remoteWorkspace: { computer: "ssh:box", label: "The box", path: "~/project" } };

beforeEach(() => {
  invoke.mockReset().mockImplementation(async (command: string, args: { view: string }) => {
    if (command !== "remote_folder_look") throw new Error(`asked this computer: ${command}`);
    return args.view === "folder"
      ? [{ name: "a.txt", is_dir: false, size: 4 }, { name: "plan.pdf", is_dir: false, size: 9 }]
      : "one\n";
  });
  useSessionStore.setState({ sessions: [chat], activeSessionId: "there" });
});
afterEach(cleanup);

it("shows the files of the other computer, to read only", async () => {
  render(<FileTree />);
  fireEvent.click(await screen.findByText("a.txt"));
  await screen.findByText(/one/);
  screen.getByText("The box: ~/project");
  expect(invoke).toHaveBeenCalledWith("remote_folder_look", { view: "file", computer: "ssh:box", path: "~/project", of: "a.txt" });
  for (const name of [/edit/i, /side task/i]) expect(screen.queryByRole("button", { name })).toBeNull();

  fireEvent.click(screen.getByText("plan.pdf"));
  await screen.findByText("This kind of file cannot be shown from another computer.");
});
