// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { useArtifactStore } from "../../store/artifactStore";
import { useSessionStore, type ChatSession } from "../../store/sessionStore";
import { ArtifactLibrary } from "./ArtifactLibrary";

vi.mock("../../lib/artifacts", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/artifacts")>()),
  renderMermaidToSvg: vi.fn(async () => "<svg id='drawn'></svg>"),
}));

const fence = (lang: string, body: string) => `\`\`\`${lang}\n${body}\n\`\`\``;

const watching = new Set<(entries: { isIntersecting: boolean }[]) => void>();
const see = (visible: boolean) => watching.forEach((callback) => callback([{ isIntersecting: visible }]));

function chats() {
  const { sessions } = useSessionStore.getState();
  const make = (id: string, title: string, content: string, at: number, archived = false): ChatSession => ({
    ...sessions[0],
    id,
    title,
    archived,
    updatedAt: at,
    messages: [{ role: "assistant", content, at }],
  });
  return [
    make("one", "Kitchen timer", `# Clock\n${fence("html", "<p>tick</p>")}`, 30),
    make("two", "Team chart", `# Who does what\n${fence("mermaid", "graph TD; A-->B")}`, 20),
    make("three", "Game", `# Snake\n${fence("html", "<script>play()</script>")}`, 10),
    make("old", "Put away", `# Old logo\n${fence("svg", "<svg></svg>")}`, 5, true),
  ];
}

const names = () => screen.queryAllByRole("listitem").map((item) => item.querySelector("button")?.textContent);

describe("artifact library", () => {
  beforeEach(() => {
    watching.clear();
    vi.stubGlobal(
      "IntersectionObserver",
      class {
        constructor(private callback: (entries: { isIntersecting: boolean }[]) => void) {}
        observe() {
          watching.add(this.callback);
        }
        disconnect() {
          watching.delete(this.callback);
        }
      },
    );
    useSessionStore.setState({ sessions: chats(), activeSessionId: "two" });
    useArtifactStore.setState({ active: null });
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("lists what the chats made and narrows it down", async () => {
    render(<ArtifactLibrary onClose={() => {}} />);
    await waitFor(() => expect(names()).toEqual(["Clock", "Who does what", "Snake"]));

    fireEvent.click(screen.getByRole("tab", { name: "Diagrams" }));
    expect(names()).toEqual(["Who does what"]);
    fireEvent.click(screen.getByRole("tab", { name: "All" }));

    // The name of the chat counts too.
    fireEvent.change(screen.getByLabelText("Search artifacts"), { target: { value: "kitchen" } });
    expect(names()).toEqual(["Clock"]);
    fireEvent.change(screen.getByLabelText("Search artifacts"), { target: { value: "nothing like it" } });
    expect(screen.getByText("No artifact matches.")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Search artifacts"), { target: { value: "" } });

    fireEvent.click(screen.getByRole("checkbox", { name: "Archived chats too" }));
    expect(names()).toEqual(["Clock", "Who does what", "Snake", "Old logo"]);
  });

  it("opens an artifact in its chat", async () => {
    const onClose = vi.fn();
    render(<ArtifactLibrary onClose={onClose} />);
    fireEvent.click(await screen.findByRole("button", { name: "Clock" }));

    expect(useSessionStore.getState().activeSessionId).toBe("one");
    expect(useArtifactStore.getState().active).toMatchObject({
      sessionId: "one",
      ref: { messageIndex: 0, blockIndex: 0 },
    });
    expect(onClose).toHaveBeenCalled();
  });

  it("draws only what is near the visible part, without running scripts", async () => {
    const { container } = render(<ArtifactLibrary onClose={() => {}} />);
    await screen.findByRole("button", { name: "Clock" });
    const frames = () => [...container.querySelectorAll("iframe")];
    expect(frames()).toHaveLength(0);

    // The names are there before the pictures start to watch.
    await waitFor(() => expect(watching.size).toBe(3));
    see(true);
    await waitFor(() => expect(frames()).toHaveLength(2));
    expect(frames().map((frame) => frame.getAttribute("sandbox"))).toEqual(["", ""]);
    expect(frames()[1].getAttribute("srcdoc")).toContain("drawn");
    expect(screen.getByText("<script>play()</script>").tagName).toBe("PRE");

    see(false);
    await waitFor(() => expect(frames()).toHaveLength(0));
  });

  it("says what will be listed while there is nothing", async () => {
    useSessionStore.setState((state) => ({ sessions: state.sessions.map((s) => ({ ...s, messages: [] })) }));
    render(<ArtifactLibrary onClose={() => {}} />);
    expect(await screen.findByText(/Nothing here yet/)).toBeTruthy();
  });
});
