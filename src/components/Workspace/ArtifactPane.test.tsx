// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const calls = vi.hoisted(() => ({ invoke: vi.fn(), makePage: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: calls.invoke, isTauri: () => false }));
vi.mock("../../lib/previewPage", () => ({
  readyPage: (kind: string, content: string) => (kind === "html" ? content : null),
  makePage: calls.makePage,
}));

import { ArtifactPane } from "./ArtifactPane";
import { extractArtifacts } from "../../lib/artifacts";
import type { ChatMessage } from "../../lib/llamaClient";
import { useArtifactStore } from "../../store/artifactStore";
import { useSessionStore } from "../../store/sessionStore";
import { useSettingsStore } from "../../store/settingsStore";

const COMPONENT = "```jsx\nexport default function Card() {\n  return <p>Hi</p>;\n}\n```";

function show(content: string, scripts = true) {
  const messages = [{ role: "assistant", content }] as ChatMessage[];
  const session = { ...useSessionStore.getState().sessions[0], id: "s", messages };
  act(() => {
    useSettingsStore.setState({ artifactScriptsEnabled: scripts });
    useSessionStore.setState({ sessions: [session], activeSessionId: "s" });
    useArtifactStore.getState().open("s", extractArtifacts(messages)[0].ref);
  });
  return render(<ArtifactPane />);
}
const frame = () => document.querySelector("iframe");
const published = () => calls.invoke.mock.calls.filter(([command]) => command === "artifact_publish");

beforeEach(() => {
  calls.makePage.mockResolvedValue("<p>made</p>");
  calls.invoke.mockImplementation((command: string) =>
    Promise.resolve(command === "artifact_publish" ? { id: "one", url: "http://127.0.0.1:5000/one" } : null));
});
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("a page", () => {
  it("runs its scripts at an address of its own, with nothing but scripts allowed", async () => {
    const { unmount } = show("```html\n<script>1</script>\n```");
    await waitFor(() => expect(frame()?.getAttribute("src")).toBe("http://127.0.0.1:5000/one"));
    expect(frame()?.getAttribute("sandbox")).toBe("allow-scripts");
    expect(published()[0][1]).toEqual({ content: "<script>1</script>", kind: "html" });
    unmount();
    expect(calls.invoke).toHaveBeenCalledWith("artifact_remove", { id: "one" });
  });

  it("stays still without scripts, or when they are switched off", async () => {
    show("```html\n<p>plain</p>\n```");
    expect(frame()?.getAttribute("sandbox")).toBe("");
    cleanup();
    show("```html\n<script>1</script>\n```", false);
    expect(frame()?.getAttribute("sandbox")).toBe("");
    expect(frame()?.getAttribute("srcdoc")).toContain("<script>1</script>");
    expect(published()).toHaveLength(0);
  });

  it("says why when it cannot run", async () => {
    calls.invoke.mockRejectedValue("no address left");
    show("```html\n<script>1</script>\n```");
    expect(await screen.findByText(/no address left/)).toBeTruthy();
    expect(frame()?.getAttribute("sandbox")).toBe("");
  });
});

describe("a component", () => {
  it("is made into a page, then runs", async () => {
    show(COMPONENT);
    await waitFor(() => expect(frame()?.getAttribute("src")).toBe("http://127.0.0.1:5000/one"));
    expect(published()[0][1].content).toBe("<p>made</p>");
  });

  it("shows its code when scripts are off or it does not compile", async () => {
    show(COMPONENT, false);
    await waitFor(() => expect(document.querySelector("code")?.textContent).toContain("Card"));
    expect(frame()).toBeNull();
    cleanup();
    calls.makePage.mockRejectedValue(new Error("Unexpected token (2:9)"));
    show(COMPONENT);
    expect(await screen.findByText(/Unexpected token \(2:9\)/)).toBeTruthy();
    expect(document.querySelector("code")?.textContent).toContain("Card");
  });
});

describe("what needs no frame", () => {
  it("draws a table, with its numbers to the right", () => {
    show('```csv\nCountry,Revenue\nSweden,"98,200.50"\n"Best, ever",12%\n```');
    expect(screen.getAllByRole("columnheader").map((cell) => cell.textContent)).toEqual(["Country", "Revenue"]);
    const cells = screen.getAllByRole("cell");
    expect(cells.map((cell) => cell.textContent)).toEqual(["Sweden", "98,200.50", "Best, ever", "12%"]);
    expect(cells[0].className).toContain("text-left");
    expect(cells[1].className).toContain("text-right");
  });

  it("leaves out the end of a very long table and says so", () => {
    show(`\`\`\`csv\nn\n${Array.from({ length: 620 }, (_, i) => i).join("\n")}\n\`\`\``);
    // Not by role: working that out for every cell takes seconds.
    expect(document.querySelectorAll("td")).toHaveLength(500);
    expect(screen.getByText(/120 more/)).toBeTruthy();
  });

  it("offers a document as Markdown, Word and PDF", async () => {
    show("```markdown\n# The plan\n\nText\n```");
    expect(await screen.findByRole("heading", { name: "The plan" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /browser/i })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /save/i }));
    for (const name of [/Markdown/, /Word/, /PDF/]) expect(screen.getByRole("button", { name })).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("button", { name: /Word/ })).toBeNull();
  });

  it("shows long code without a preview tab", () => {
    show(`\`\`\`python\n${Array.from({ length: 30 }, (_, i) => `a${i} = ${i}`).join("\n")}\n\`\`\``);
    expect(screen.queryByRole("tablist")).toBeNull();
    expect(document.querySelector("code")?.textContent).toContain("a29");
  });
});
