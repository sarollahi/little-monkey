// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true }));

import { DevServersSection } from "./DevServersSection";

const web = { name: "web", command: "npm run dev", folder: "", port: 5173 };
const suggestion = { name: "api", command: "python3 app.py", folder: "api", port: null, source: "api/.claude/launch.json" };
let saved = [web];

beforeEach(() => {
  saved = [web];
  invoke.mockReset();
  invoke.mockImplementation(async (command: string, args?: { servers: (typeof web)[] }) => {
    if (command === "dev_servers_save") saved = args!.servers;
    return command === "dev_servers_get" ? { project: "/shop", servers: saved, suggestions: [suggestion] } : saved;
  });
});
afterEach(cleanup);
const saves = () => invoke.mock.calls.filter(([command]) => command === "dev_servers_save").map(([, args]) => args.servers);
const type = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });

it("saves what a project's file suggests only once the user has completed and saved it", async () => {
  render(<DevServersSection rootsVersion={1} />);
  fireEvent.click(await screen.findByLabelText("Use api"));
  expect(saves()).toEqual([]);
  const save = screen.getByText("Save").closest("button")!;
  // The file did not say on which port.
  expect(save.disabled).toBe(true);
  type("Port", "70000");
  expect(save.disabled).toBe(true);
  type("Port", "8000");
  fireEvent.click(save);
  await waitFor(() => expect(saves()).toEqual([[web, { name: "api", command: "python3 app.py", folder: "api", port: 8000 }]]));
});

it("changes and deletes a saved server", async () => {
  render(<DevServersSection rootsVersion={1} />);
  fireEvent.click(await screen.findByLabelText("Edit web"));
  type("Command", "pnpm dev");
  fireEvent.click(screen.getByText("Save"));
  await waitFor(() => expect(saves()).toEqual([[{ ...web, command: "pnpm dev" }]]));
  fireEvent.click(await screen.findByLabelText("Delete web"));
  await waitFor(() => expect(saves()[1]).toEqual([]));
});

it("says what a dev server may do on Windows, and only there", async () => {
  const agent = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (X11; Linux x86_64)");
  const view = render(<DevServersSection rootsVersion={1} />);
  expect(screen.queryByText(/user folder stays closed/)).toBeNull();
  agent.mockReturnValue("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
  view.rerender(<DevServersSection rootsVersion={2} />);
  expect(screen.getByText(/user folder stays closed/)).toBeTruthy();
  agent.mockRestore();
});

it("sets up the Windows account for dev servers, and removes it", async () => {
  const agent = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
  const answer = invoke.getMockImplementation()!;
  let refused = true;
  let account = "missing";
  invoke.mockImplementation(async (command: string, args?: { wanted: boolean }) => {
    if (command === "dev_server_account_get") return account;
    if (command !== "dev_server_account_set") return answer(command, args);
    if (refused) throw "Windows was not allowed to do this";
    account = args!.wanted ? "set_up" : "missing";
    return account;
  });
  render(<DevServersSection rootsVersion={1} />);
  fireEvent.click(await screen.findByText("Set up"));
  expect((await screen.findByRole("alert")).textContent).toContain("not allowed");
  refused = false;
  fireEvent.click(screen.getByText("Set up"));
  fireEvent.click(await screen.findByText("Remove account"));
  expect(await screen.findByText("Set up")).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
  agent.mockRestore();
});

it("drops an open form when another project is opened, and says why nothing was saved", async () => {
  const view = render(<DevServersSection rootsVersion={1} />);
  fireEvent.click(await screen.findByLabelText("Edit web"));
  view.rerender(<DevServersSection rootsVersion={2} />);
  expect(screen.queryByText("Save")).toBeNull();
  fireEvent.click(await screen.findByLabelText("Edit web"));
  invoke.mockRejectedValueOnce("There are two dev servers named \"web\"");
  fireEvent.click(screen.getByText("Save"));
  expect((await screen.findByRole("alert")).textContent).toContain("two dev servers");
});
