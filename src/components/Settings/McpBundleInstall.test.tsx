// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
const open = vi.fn();
vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  invoke: (...args: unknown[]) => invoke(...args),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: (...args: unknown[]) => open(...args) }));

import { firstValues, isComplete, type BundleField, type BundlePreview } from "../../lib/mcpBundle";
import { useMcpStore } from "../../store/mcpStore";
import { McpBundleInstall } from "./McpBundleInstall";

const field = (over: Partial<BundleField>): BundleField => ({
  key: "k", kind: "string", title: "Title", description: "", required: false, multiple: false,
  secret: false, value: null, saved: false, min: null, max: null, ...over,
});
const PREVIEW: BundlePreview = {
  path: "/tmp/notes.mcpb", sha256: "abc", title: "Notes", version: "1.2.0", description: "Reads notes", author: "Ann",
  license: null, privacyPolicies: [], tools: [{ name: "read", description: "Reads one" }], moreTools: false,
  command: "node ${__dirname}/index.js", missingProgram: null, installedVersion: null,
  fields: [
    field({ key: "token", title: "Token", secret: true, required: true }),
    field({ key: "folders", title: "Folders", kind: "directory", multiple: true, value: ["/home/me/notes"] }),
    field({ key: "limit", title: "Limit", kind: "number", value: 5 }),
    field({ key: "fast", title: "Fast", kind: "boolean" }),
  ],
};
let preview: BundlePreview;
let connect: () => unknown;
let servers: { id: string; status: string }[];
const calls = (command: string) => invoke.mock.calls.filter(([name]) => name === command);

beforeEach(() => {
  preview = PREVIEW;
  servers = [];
  connect = () => (servers = [{ id: "notes", status: "connected" }]);
  open.mockReset().mockResolvedValueOnce("/tmp/notes.mcpb");
  invoke.mockReset().mockImplementation(async (command: string) => {
    if (command === "mcp_bundle_open") return preview;
    if (command === "mcp_bundle_install") {
      servers = [{ id: "notes", status: "disconnected" }];
      return { id: "notes", label: "Notes" };
    }
    if (command === "mcp_connect") return connect();
    return command === "mcp_list_servers" ? servers : [];
  });
});
afterEach(cleanup);

const choose = async () => {
  render(<McpBundleInstall />);
  fireEvent.click(screen.getByRole("button", { name: "Choose a file…" }));
  await screen.findByRole("heading", { name: "Notes 1.2.0" });
};

describe("McpBundleInstall", () => {
  it("shows what a bundle runs, and installs it with the settings", async () => {
    await choose();
    expect(screen.getByText("node ${__dirname}/index.js")).toBeTruthy();
    expect(screen.getByText(/can do whatever you can/)).toBeTruthy();
    expect(calls("mcp_bundle_install")).toHaveLength(0);

    const install = screen.getByRole("button", { name: "Install" }) as HTMLButtonElement;
    expect(install.disabled).toBe(true);
    const token = screen.getByLabelText(/Token/) as HTMLInputElement;
    expect(token.type).toBe("password");
    fireEvent.change(token, { target: { value: "s3cret" } });
    fireEvent.change(screen.getByLabelText("Limit"), { target: { value: "" } });
    fireEvent.click(screen.getByLabelText("Fast"));
    open.mockResolvedValueOnce(["/home/me/more", "/home/me/notes"]);
    fireEvent.click(screen.getByRole("button", { name: "Choose folder…" }));
    await screen.findByText("/home/me/more");

    fireEvent.click(install);
    expect(await screen.findByText("Notes is installed and connected.")).toBeTruthy();
    expect(calls("mcp_bundle_install")).toEqual([
      [
        "mcp_bundle_install",
        {
          path: "/tmp/notes.mcpb",
          sha256: "abc",
          values: { token: "s3cret", folders: ["/home/me/notes", "/home/me/more"], limit: null, fast: true },
        },
      ],
    ]);
    expect(calls("mcp_connect")).toEqual([["mcp_connect", { server_id: "notes" }]]);
    expect(screen.queryByRole("heading", { name: "Notes 1.2.0" })).toBeNull();

    servers = [];
    await act(() => useMcpStore.getState().refresh());
    expect(screen.queryByText("Notes is installed and connected.")).toBeNull();
  });

  it("lets a saved secret stay as it is when it updates", async () => {
    preview = { ...PREVIEW, installedVersion: "1.0.0", fields: [field({ key: "token", title: "Token", secret: true, required: true, saved: true })] };
    await choose();
    expect(screen.getByText(/Replaces version 1\.0\.0/)).toBeTruthy();
    expect(screen.getByPlaceholderText("Saved. Leave empty to keep it.")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Update" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("says when the server is installed but does not start", async () => {
    preview = { ...PREVIEW, fields: [], missingProgram: "node >=18" };
    connect = () => {
      throw new Error("Failed to spawn");
    };
    await choose();
    expect(screen.getByText(/not found on this computer: node >=18/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Install" }));
    expect((await screen.findByRole("alert")).textContent).toBe("Notes is installed but did not start: Failed to spawn");

    servers = [{ id: "notes", status: "connected" }];
    await act(() => useMcpStore.getState().refresh());
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows why a file cannot be installed, and nothing when none is chosen", async () => {
    open.mockReset().mockResolvedValue(null);
    render(<McpBundleInstall />);
    const button = screen.getByRole("button", { name: "Choose a file…" }) as HTMLButtonElement;
    fireEvent.click(button);
    await waitFor(() => expect(button.disabled).toBe(false));
    expect(invoke).not.toHaveBeenCalled();

    open.mockResolvedValue("/tmp/other.mcpb");
    invoke.mockRejectedValue("This is not an MCP extension: it has no manifest.json");
    fireEvent.click(button);
    expect((await screen.findByRole("alert")).textContent).toContain("no manifest.json");
  });
});

describe("settings", () => {
  it("knows when the required ones are there", () => {
    const required = (over: Partial<BundleField>) => [field({ required: true, ...over })];
    expect(isComplete(required({}), {})).toBe(false);
    expect(isComplete(required({}), { k: " " })).toBe(false);
    expect(isComplete(required({}), { k: [] })).toBe(false);
    expect(isComplete(required({}), { k: 0 })).toBe(true);
    expect(isComplete(required({}), { k: false })).toBe(true);
    expect(isComplete(required({ saved: true }), {})).toBe(true);
    expect(isComplete([field({})], {})).toBe(true);
  });

  it("starts with values of the right shape", () => {
    expect(
      firstValues([
        field({ key: "a", kind: "boolean" }),
        field({ key: "b", kind: "file", multiple: true, value: "/x" }),
        field({ key: "c", multiple: true }),
        field({ key: "d", value: "text" }),
      ]),
    ).toEqual({ a: false, b: ["/x"], c: [], d: "text" });
  });
});
