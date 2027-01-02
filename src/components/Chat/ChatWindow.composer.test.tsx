// @vitest-environment jsdom
import { StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, createEvent, fireEvent, render, screen, waitFor } from "@testing-library/react";

const tauri = vi.hoisted(() => ({
  drop: null as null | ((event: { payload: unknown }) => void),
  run: vi.fn(),
  suggestion: null as null | string,
  folders: [] as string[],
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}), emit: () => Promise.resolve() }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn((command: string) => Promise.resolve(command.startsWith("conversations") ? { conversations: [] } : [])),
  isTauri: () => true,
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: (handler: (event: { payload: unknown }) => void) => {
      tauri.drop = handler;
      return Promise.resolve(() => { tauri.drop = null; });
    },
  }),
}));
vi.mock("@tauri-apps/plugin-fs", () => ({
  readDir: (path: string) => tauri.folders.includes(path) ? Promise.resolve([]) : Promise.reject(new Error("not a folder")),
  readFile: () => Promise.resolve(new Uint8Array([1, 2, 3])),
}));
vi.mock("../../lib/nextPrompt", () => ({ useNextPrompt: () => tauri.suggestion }));
vi.mock("../../lib/agentLoop", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/agentLoop")>()),
  runAgentTurn: tauri.run,
}));

import { invoke } from "@tauri-apps/api/core";
import { wishForWorktree } from "../../lib/chatWorktree";
import ChatWindow from "./ChatWindow";
import ChatSessionList from "./ChatSessionList";
import { hasDraft } from "../../lib/composerDrafts";
import { startQuickEntry } from "../../lib/quickEntry";
import { useModelStore } from "../../store/modelStore";
import { useMessageQueueStore } from "../../store/messageQueueStore";
import { useSessionStore } from "../../store/sessionStore";

const noop = () => {};
let id = "";
const box = () => screen.getByPlaceholderText<HTMLTextAreaElement>(/./);
const queued = () => (useMessageQueueStore.getState().queues[id] ?? []).map((message) => message.text);

beforeEach(() => {
  class Observer { observe() {} unobserve() {} disconnect() {} }
  vi.stubGlobal("ResizeObserver", Observer);
  vi.stubGlobal("IntersectionObserver", Observer);
  tauri.run.mockReset().mockResolvedValue(undefined);
  tauri.folders = [];
  tauri.suggestion = null;
  useMessageQueueStore.setState({ queues: {}, dispatching: {}, failures: {} });
  useSessionStore.getState().newSession();
  id = useSessionStore.getState().activeSessionId;
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useSessionStore.getState().markTurnRunning(id, false);
});

async function open() {
  render(<ChatWindow sessionId={id} onManagePrompts={noop} onOpenSettingsTab={noop} />);
  await act(async () => {});
}

async function send(text: string) {
  fireEvent.change(box(), { target: { value: text } });
  await act(async () => { fireEvent.keyDown(box(), { key: "Enter" }); });
}

describe("sending while a local model loads", () => {
  const initial = useModelStore.getState();
  beforeEach(async () => {
    useModelStore.setState({
      activeProvider: "local", llamaStatus: "starting",
      active: { id: "local", name: "Local", repo: "r", file: "f", size_gb: 1,
        tool_calling: true, installed: true, path: "/local.gguf", is_external: false, kind: "chat" },
    });
    await open();
  });
  afterEach(() => { act(() => useModelStore.setState(initial)); });

  it("accepts a prompt immediately and sends it once when ready", async () => {
    await send("hello");
    expect(queued()).toEqual(["hello"]);
    expect(tauri.run).not.toHaveBeenCalled();
    act(() => useModelStore.setState({ llamaStatus: "ready" }));
    await waitFor(() => expect(tauri.run).toHaveBeenCalledTimes(1));
    expect(queued()).toEqual([]);
  });

  it.each(["error", "provider"] as const)("pauses on %s and never forwards the draft", async (reason) => {
    await send("local only");
    await act(async () => {
      if (reason === "error") useModelStore.setState({ llamaStatus: "error" });
      else useModelStore.setState({ activeProvider: "provider" });
      useModelStore.setState({ llamaStatus: "ready" });
    });
    expect(queued()).toEqual(["local only"]);
    expect(tauri.run).not.toHaveBeenCalled();
  });
});

describe("starting in a new worktree", () => {
  const invoked = vi.mocked(invoke);
  const answer = invoked.getMockImplementation()!;
  afterEach(() => { invoked.mockImplementation(answer); });

  it("opens it before the first message is sent", async () => {
    const steps: string[] = [];
    invoked.mockImplementation((command, args) => {
      if (/^chat_worktree_create$|^set_primary/.test(command)) steps.push(command);
      return command === "chat_worktree_create" ? Promise.resolve({ path: "/trees/x" }) : answer(command, args);
    });
    tauri.run.mockImplementation(async () => { steps.push("run"); });
    await open();
    act(() => wishForWorktree(id, true));
    await send("Fix the total");
    await waitFor(() => expect(steps).toEqual(["chat_worktree_create", "set_primary_workspace_root", "run"]));
    expect(box().value).toBe("");
  });

  it("keeps the message in the box when that fails", async () => {
    invoked.mockImplementation((command, args) =>
      command === "chat_worktree_create" ? Promise.reject("not a repository") : answer(command, args));
    await open();
    act(() => wishForWorktree(id, true));
    await send("Fix the total");
    await screen.findByText(/not a repository/);
    expect(tauri.run).not.toHaveBeenCalled();
    expect(box().value).toBe("Fix the total");
  });
});

describe("writing while the agent works", () => {
  beforeEach(async () => {
    await open();
    act(() => useSessionStore.getState().markTurnRunning(id, true));
  });

  it("queues the message and empties the box", async () => {
    await send("and then this");
    expect(queued()).toEqual(["and then this"]);
    expect(box().value).toBe("");
    expect(tauri.run).not.toHaveBeenCalled();
    expect(screen.getByRole("region", { name: "Queued messages" }).textContent).toContain("and then this");
  });

  it("puts a queued message back in the box for editing, but never over a draft", async () => {
    await send("first thought");
    fireEvent.change(box(), { target: { value: "a draft" } });
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Edit" }).disabled).toBe(true);
    fireEvent.change(box(), { target: { value: "" } });
    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    expect(box().value).toBe("first thought");
    expect(queued()).toEqual([]);
  });

  it("still runs commands at once", async () => {
    await send("/usage");
    expect(queued()).toEqual([]);
  });
});

describe("an unsent message", () => {
  const view = (sessionId: string) => (
    <StrictMode><ChatWindow sessionId={sessionId} onManagePrompts={noop} onOpenSettingsTab={noop} /></StrictMode>
  );
  const show = async (change: () => void) => {
    change();
    await act(async () => {});
  };

  it("stays with its chat while another one is open", async () => {
    let rerender = (_: ReturnType<typeof view>) => {};
    let unmount = () => {};
    await show(() => ({ rerender, unmount } = render(view(id))));
    fireEvent.change(box(), { target: { value: "half a thought" } });
    expect(hasDraft(id)).toBe(true);
    await show(() => rerender(view("other")));
    expect(box().value).toBe("");
    expect(hasDraft("other")).toBe(false);
    await show(() => rerender(view(id)));
    expect(box().value).toBe("half a thought");

    // Also when something else than a chat takes the place.
    await show(() => unmount());
    await show(() => render(view(id)));
    expect(box().value).toBe("half a thought");
    expect(tauri.run).not.toHaveBeenCalled();

    await send("sent now");
    await show(() => cleanup());
    expect(hasDraft(id)).toBe(false);
  });

  it("is sent at once when it is a quick entry, with its picture", async () => {
    useSessionStore.getState().addMessage(id, { role: "user", content: "older" });
    startQuickEntry({ text: "what is this?", imageDataUrl: "data:image/png;base64,AA", source: "screen", utteranceId: null, newChat: true });
    const quick = useSessionStore.getState().activeSessionId;
    expect(quick).not.toBe(id);
    await show(() => render(view(quick)));
    await waitFor(() => expect(tauri.run).toHaveBeenCalledTimes(1));
    const [sessionId, text, attachments] = tauri.run.mock.calls[0];
    expect([sessionId, text]).toEqual([quick, "what is this?"]);
    expect(attachments).toMatchObject([{ kind: "image", dataUrl: "data:image/png;base64,AA" }]);
    expect(box().value).toBe("");
  });

  it("is still there when a quick entry could not be sent", async () => {
    tauri.run.mockRejectedValue(new Error("No model"));
    startQuickEntry({ text: "try this", imageDataUrl: null, source: "text", utteranceId: null, newChat: true });
    await show(() => render(view(useSessionStore.getState().activeSessionId)));
    await waitFor(() => expect(box().value).toBe("try this"));
    expect(screen.getAllByText(/No model/).length).toBeGreaterThan(0);
    expect(tauri.run).toHaveBeenCalledTimes(1);
  });

  it("can be found again in the list when nothing was sent in its chat yet", async () => {
    const { container } = render(<ChatSessionList />);
    const rows = () => container.textContent;
    await open();
    fireEvent.change(box(), { target: { value: "half a thought" } });
    expect(rows()).not.toContain("half a thought");
    act(() => useSessionStore.getState().newSession());
    const second = useSessionStore.getState().activeSessionId;
    expect(useSessionStore.getState().sessions.map((session) => session.id)).toContain(id);
    await show(() => cleanup());
    render(<ChatSessionList />);
    fireEvent.click(screen.getByText("Draft: half a thought"));
    expect(useSessionStore.getState().activeSessionId).toBe(id);

    // An empty chat without one is still replaced.
    act(() => useSessionStore.getState().switchSession(second));
    act(() => useSessionStore.getState().newSession());
    expect(useSessionStore.getState().sessions.map((session) => session.id)).not.toContain(second);
  });
});

describe("files", () => {
  const drop = (payload: object) => act(async () => { tauri.drop?.({ payload: { position: { x: 5, y: 5 }, ...payload } }); });

  it("attaches what is dropped, folders as folders", async () => {
    tauri.folders = ["/work/src"];
    await open();
    await drop({ type: "enter", paths: ["/work/notes.md", "/work/src"] });
    expect(screen.queryByText("Drop to attach")).not.toBeNull();
    await drop({ type: "drop", paths: ["/work/notes.md", "/work/src"] });
    await waitFor(() => expect(screen.queryByText("notes.md")).not.toBeNull());
    expect(screen.queryByText("src")).not.toBeNull();
    expect(screen.queryByText("Drop to attach")).toBeNull();
  });

  it("ignores text dragged around inside the window", async () => {
    await open();
    await drop({ type: "enter", paths: [] });
    await drop({ type: "over" });
    expect(screen.queryByText("Drop to attach")).toBeNull();
  });

  it("goes to the chat under the pointer when two are open", async () => {
    useSessionStore.setState({ splitSessionId: "other" });
    await open();
    await drop({ type: "drop", paths: ["/work/notes.md"] });
    expect(screen.queryByText("notes.md")).toBeNull();
    useSessionStore.setState({ splitSessionId: null });
  });

  async function paste(text: string, files: File[]) {
    const event = createEvent.paste(box(), { clipboardData: { getData: () => text, files } });
    await act(async () => { fireEvent(box(), event); });
    return event.defaultPrevented;
  }

  it("attaches a pasted screenshot", async () => {
    await open();
    expect(await paste("", [new File(["x"], "image.png", { type: "image/png" })])).toBe(true);
    await waitFor(() => expect(screen.queryByText("image.png")).not.toBeNull());
  });

  it("pastes the text when the clipboard holds both", async () => {
    await open();
    expect(await paste("hello", [new File(["x"], "image.png", { type: "image/png" })])).toBe(false);
    expect(screen.queryByText("image.png")).toBeNull();
  });
});

describe("a question from the agent", () => {
  const ask = (body: string) => act(async () => {
    useSessionStore.getState().replaceMessages(id, [
      { role: "user", content: "set it up" },
      { role: "assistant", content: `Which way?\n\n\`\`\`question\n${body}\n\`\`\`` },
    ]);
  });
  const option = (name: RegExp) => screen.findByRole<HTMLButtonElement>("button", { name });

  it("is answered with one click", async () => {
    await open();
    await ask("Which database?\n- SQLite: one file\n- Postgres: many writers");
    fireEvent.click(await option(/Postgres/));
    await waitFor(() => expect(tauri.run).toHaveBeenCalledTimes(1));
    expect(tauri.run.mock.calls[0].slice(0, 2)).toEqual([id, "> Which database?\nPostgres"]);
  });

  it("waits for every answer when there are several", async () => {
    await open();
    await ask("Which database?\n- SQLite\n- Postgres\n\nExtras?\n- [ ] Backups\n- [ ] Metrics");
    const send = await option(/Send answers/);
    fireEvent.click(await option(/SQLite/));
    expect(send.disabled).toBe(true);
    fireEvent.click(await option(/Metrics/));
    fireEvent.click(await option(/Backups/));
    fireEvent.click(send);
    await waitFor(() => expect(tauri.run).toHaveBeenCalledTimes(1));
    expect(tauri.run.mock.calls[0][1]).toBe("> Which database?\nSQLite\n\n> Extras?\nBackups, Metrics");
  });

  it("is closed once answered, showing the choice", async () => {
    await open();
    await ask("Which database?\n- SQLite\n- Postgres");
    await act(async () => useSessionStore.getState().addMessage(id, { role: "user", content: "> Which database?\nSQLite" }));
    const sqlite = await option(/SQLite/);
    expect(sqlite.closest("fieldset")?.disabled).toBe(true);
    expect(sqlite.getAttribute("aria-pressed")).toBe("true");
    expect((await option(/Postgres/)).getAttribute("aria-pressed")).toBe("false");
  });
});

describe("a suggested message", () => {
  it("is taken with Tab, only into an empty box", async () => {
    tauri.suggestion = "Run the tests";
    await open();
    expect(box().placeholder).toContain("Run the tests");
    fireEvent.keyDown(box(), { key: "Tab" });
    expect(box().value).toBe("Run the tests");
    fireEvent.change(box(), { target: { value: "my own" } });
    fireEvent.keyDown(box(), { key: "Tab" });
    expect(box().value).toBe("my own");
    expect(tauri.run).not.toHaveBeenCalled();
  });
});
