// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  invoke,
  isTauri: () => false,
}));

import { planPortableSessionImport, useSessionStore, type SessionGroup } from "../../store/sessionStore";
import { useSessionListViewStore } from "../../store/sessionListViewStore";
import { useStackStore } from "../../store/stackStore";
import { useWorkspaceStore } from "../../store/workspaceStore";
import ChatSessionList from "./ChatSessionList";

const shop: SessionGroup = {
  id: "shop",
  name: "Web shop",
  kind: "folder",
  createdAt: 1,
  project: { instructions: "Prices are in cents.", workspacePath: "/work/shop", stackIds: ["docs"] },
};
const root = (path: string) => ({ id: path, path, label: path, is_primary: true });

let openFolder = "/work/other";
let folderExists = true;

describe("groups as projects", () => {
  beforeEach(() => {
    openFolder = "/work/other";
    folderExists = true;
    invoke.mockImplementation(async (command: string, args?: { path?: string }) => {
      if (command === "set_primary_workspace_root") {
        if (!folderExists) throw new Error("not found");
        openFolder = args?.path ?? "";
        return root(openFolder);
      }
      if (command === "get_workspace_roots") return [root(openFolder)];
      if (command === "get_recent_workspaces") return [{ path: "/work/shop", label: "shop", last_opened_at: 1 }];
      if (command === "stacks_list") return [{ id: "docs", name: "Shop manual" }];
      return null;
    });
    const { sessions } = useSessionStore.getState();
    const chat = { ...sessions[0], groupId: null, attachedStackIds: ["mine"], messages: [{ role: "user" as const, content: "Hi" }] };
    useSessionStore.setState({ sessions: [{ ...chat, id: "one", title: "Loose chat" }], activeSessionId: "one", groups: [shop] });
    useWorkspaceStore.setState({ roots: [root(openFolder)], recent: [] });
    useStackStore.setState({ stacks: [] });
  });
  afterEach(cleanup);
  const active = () => {
    const { sessions, activeSessionId } = useSessionStore.getState();
    return sessions.find((session) => session.id === activeSessionId);
  };

  it("starts a chat with what the group holds", async () => {
    render(<ChatSessionList />);
    expect(screen.getByText("No chats yet")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "New chat in Web shop" }));
    await waitFor(() => expect(active()?.groupId).toBe("shop"));
    expect(active()).toMatchObject({ workspacePath: "/work/shop", attachedStackIds: ["docs"], messages: [] });
  });

  it("starts no chat when the folder cannot be opened", async () => {
    folderExists = false;
    render(<ChatSessionList />);
    fireEvent.click(screen.getByRole("button", { name: "New chat in Web shop" }));
    expect((await screen.findByRole("alert")).textContent).toContain("not found");
    expect(active()?.id).toBe("one");
  });

  it("gives a chat the group's knowledge when it is moved there", () => {
    useSessionStore.getState().moveToGroup("one", "shop");
    expect(active()).toMatchObject({ groupId: "shop", attachedStackIds: ["mine", "docs"] });
    useSessionStore.getState().moveToGroup("one", null);
    expect(active()).toMatchObject({ groupId: null, attachedStackIds: ["mine", "docs"] });
  });

  it("makes, changes and deletes a group in its settings", async () => {
    useSessionStore.setState({ groups: [] });
    useSessionListViewStore.getState().setPrefs({ groupBy: "none", environments: ["/work/shop"] });
    render(<ChatSessionList />);
    fireEvent.click(screen.getByRole("button", { name: "New group" }));
    fireEvent.change(await screen.findByLabelText("Name"), { target: { value: "  Thesis " } });
    fireEvent.click(screen.getByRole("button", { name: "Create" }));
    const [thesis] = useSessionStore.getState().groups;
    expect(thesis).toMatchObject({ name: "Thesis", kind: "folder" });
    expect(thesis).not.toHaveProperty("project");

    fireEvent.click(screen.getByRole("button", { name: "Settings for Thesis" }));
    fireEvent.change(await screen.findByLabelText("Instructions"), { target: { value: "Cite sources." } });
    await screen.findByRole("option", { name: "/work/shop" });
    fireEvent.change(screen.getByLabelText("Folder"), { target: { value: "/work/shop" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(useSessionStore.getState().groups[0].project).toEqual({
      instructions: "Cite sources.",
      workspacePath: "/work/shop",
      stackIds: [],
    });

    act(() => useSessionStore.getState().moveToGroup("one", thesis.id));
    fireEvent.click(screen.getByRole("button", { name: "Settings for Thesis" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete group" }));
    expect(useSessionStore.getState().groups).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Delete it, keep its chats" }));
    expect(useSessionStore.getState().groups).toEqual([]);
    expect(active()).toMatchObject({ id: "one", groupId: null });
  });

  it("closes the settings without saving on Escape", async () => {
    render(<ChatSessionList />);
    fireEvent.click(screen.getByRole("button", { name: "Settings for Web shop" }));
    fireEvent.change(await screen.findByLabelText("Name"), { target: { value: "Other" } });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(useSessionStore.getState().groups[0].name).toBe("Web shop");
  });

  it("does not take a folder from an imported file", () => {
    const state = useSessionStore.getState();
    const incoming = [{ ...state.sessions[0], id: "two" }];
    const groups = [{ ...shop, id: "theirs" }, { id: 5 } as unknown as SessionGroup];
    const merged = planPortableSessionImport(state, incoming, "merge", { groups });
    expect(merged.groups.map((group) => [group.id, group.project?.workspacePath])).toEqual([
      ["shop", "/work/shop"],
      ["theirs", null],
    ]);
    expect(merged.groups[1].project?.instructions).toBe("Prices are in cents.");
    // Restoring one's own backup brings everything back.
    expect(planPortableSessionImport(state, incoming, "replace", { groups: [shop] }).groups).toEqual([shop]);
  });
});
