// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  invoke,
}));

import { isChanged, lineEnd, toEditor, toFile, useFileDraftStore } from "../../store/fileDraftStore";
import { useWorkspaceStore } from "../../store/workspaceStore";
import { FileTree } from "./FileTree";

let files: Record<string, string>;
const saves = () => invoke.mock.calls.filter(([command]) => command === "file_save");

async function open(name: string) {
  fireEvent.click(await screen.findByText(name));
  await waitFor(() => expect(screen.queryByText("Loading preview…")).toBeNull());
}
const editor = (name: string) => screen.getByLabelText<HTMLTextAreaElement>(`Edit ${name}`);
const type = (name: string, value: string) => fireEvent.change(editor(name), { target: { value } });
const press = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

beforeEach(() => {
  files = { "a.txt": "one\r\ntwo\r\n", "b.txt": "bee\n", "mixed.txt": "one\r\ntwo\n" };
  useFileDraftStore.setState({ drafts: {} });
  useWorkspaceStore.setState({ roots: [{ id: "w", path: "/work", label: "work", is_primary: true }] });
  invoke.mockReset().mockImplementation(async (command: string, args: Record<string, string>) => {
    if (command === "tool_list_dir") return Object.keys(files).map((name) => ({ name, is_dir: false, size: 1 }));
    if (!(args.path in files)) throw new Error(`no file ${args.path}`);
    if (command === "tool_read_file") return files[args.path];
    if (command !== "file_save") throw new Error(command);
    if (files[args.path] !== args.opened) return false;
    files[args.path] = args.content;
    return true;
  });
});
afterEach(cleanup);

describe("editing a file in the Files tab", () => {
  it("saves with the line ends the file had", async () => {
    render(<FileTree />);
    await open("a.txt");
    press("Edit");
    expect(editor("a.txt").value).toBe("one\ntwo\n");
    expect(screen.getByRole("button", { name: "Save" })).toHaveProperty("disabled", true);
    type("a.txt", "one\n2\n");
    fireEvent.keyDown(editor("a.txt"), { key: "s", ctrlKey: true });
    await screen.findByRole("button", { name: "Edit" });
    expect(files["a.txt"]).toBe("one\r\n2\r\n");
    expect(document.querySelector("pre")?.textContent).toBe("one\r\n2\r\n");
    expect(useFileDraftStore.getState().drafts).toEqual({});
  });

  it("shows the new size and hands on the new text", async () => {
    const selected = vi.fn();
    const before = useWorkspaceStore.getState().filesVersion;
    render(<FileTree onSelectFile={selected} />);
    await open("b.txt");
    press("Edit");
    type("b.txt", "bee é\n");
    press("Save");
    await waitFor(() => expect(selected).toHaveBeenLastCalledWith("b.txt", "bee é\n", true));
    expect(useWorkspaceStore.getState().filesVersion).toBe(before + 1);
    const row = () => screen.getByText("b.txt", { selector: "[role=treeitem] *" }).closest("[role=treeitem]")!.textContent;
    expect(row()).toBe("b.txt7 B");
    // Reading the folder again has the last word.
    press("Refresh file tree");
    await waitFor(() => expect(row()).toBe("b.txt1 B"));
  });

  it("keeps an unfinished edit while another file or panel is open", async () => {
    const { unmount } = render(<FileTree />);
    await open("a.txt");
    press("Edit");
    expect(screen.queryByLabelText("Not saved")).toBeNull();
    type("a.txt", "mine");
    await open("b.txt");
    expect(screen.getByLabelText("Not saved")).toBeTruthy();
    expect(screen.queryByLabelText("Edit a.txt")).toBeNull();
    unmount();
    render(<FileTree />);
    await open("a.txt");
    expect(editor("a.txt").value).toBe("mine");
    press("Discard changes");
    await screen.findByRole("button", { name: "Edit" });
    expect(files["a.txt"]).toBe("one\r\ntwo\r\n");
    expect(screen.queryByLabelText("Not saved")).toBeNull();
  });

  it("does not show a draft in another folder", async () => {
    render(<FileTree />);
    await open("a.txt");
    press("Edit");
    type("a.txt", "mine");
    act(() => useWorkspaceStore.setState({ roots: [{ id: "x", path: "/other", label: "other", is_primary: true }] }));
    expect(screen.queryByLabelText("Edit a.txt")).toBeNull();
    expect(screen.queryByLabelText("Not saved")).toBeNull();
  });

  it("asks which version to keep when the file was changed meanwhile", async () => {
    render(<FileTree />);
    await open("b.txt");
    press("Edit");
    type("b.txt", "mine\n");
    files["b.txt"] = "agent\n";
    press("Save");
    expect((await screen.findByRole("alert")).textContent).toContain("changed while you were editing");
    expect(files["b.txt"]).toBe("agent\n");
    // Ctrl+S must not answer the question.
    fireEvent.keyDown(editor("b.txt"), { key: "s", ctrlKey: true });
    expect(saves()).toHaveLength(1);
    press("Overwrite with mine");
    await waitFor(() => expect(files["b.txt"]).toBe("mine\n"));

    press("Edit");
    type("b.txt", "mine again\n");
    files["b.txt"] = "agent again\n";
    press("Save");
    fireEvent.click(await screen.findByRole("button", { name: "Take the new version" }));
    expect(document.querySelector("pre")?.textContent).toBe("agent again\n");
    expect(files["b.txt"]).toBe("agent again\n");
  });

  it("keeps the edit when saving fails", async () => {
    render(<FileTree />);
    await open("b.txt");
    press("Edit");
    type("b.txt", "mine\n");
    delete files["b.txt"];
    press("Save");
    expect((await screen.findByRole("alert")).textContent).toContain("no file b.txt");
    expect(editor("b.txt").value).toBe("mine\n");
  });

  it("does not offer to edit a file with different line ends", async () => {
    render(<FileTree />);
    await open("mixed.txt");
    expect(screen.getByRole("button", { name: "Edit" })).toHaveProperty("disabled", true);
  });
});

it("tells line ends apart and gives them back", () => {
  expect(["", "a", "a\n", "a\r\nb\r\n", "a\r\nb\n", "\na\r\n", "a\rb", "a\r\r\n"].map(lineEnd)).toEqual([
    "\n", "\n", "\n", "\r\n", null, null, null, null,
  ]);
  for (const opened of ["", "a\n", "\uFEFFa\r\n\r\nb\r\n"]) {
    expect(toFile({ opened, text: toEditor(opened) })).toBe(opened);
    expect(isChanged({ opened, text: toEditor(opened) })).toBe(false);
  }
});
