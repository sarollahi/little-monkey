// @vitest-environment jsdom
/**
 * A reply is drawn in pieces so that only the growing one is parsed again.
 * Two things must not notice: which artifact a Preview button opens, and a code
 * block above the growing text, which keeps its own state (the output of a
 * command run from it).
 */
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

const mounts = vi.hoisted(() => ({ count: 0 }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => Promise.resolve(null)), isTauri: () => false }));
vi.mock("./CodeBlock", async () => {
  const { useEffect } = await import("react");
  return {
    default: ({ body, headerExtra }: { body: string; headerExtra?: React.ReactNode }) => {
      useEffect(() => { mounts.count += 1; }, []);
      return <div data-testid="code">{headerExtra}{body}</div>;
    },
  };
});

import MessageBubble from "./MessageBubble";
import { extractArtifacts } from "../../lib/artifacts";
import { useArtifactStore } from "../../store/artifactStore";
import type { ChatMessage } from "../../lib/llamaClient";

const REPLY = [
  "# First",
  "```html\n<p>one</p>\n\n<p>still one</p>\n```",
  "Some text.",
  "```ts\nconst notPreviewable = 1;\n```",
  "- a list\n\n- with a drawing\n\n```svg\n<svg/>\n```",
  "```html\n<p>one</p>\n\n<p>still one</p>\n```",
  "```mermaid\ngraph TD;\n```",
].join("\n\n");

const bubble = (content: string) => (
  <MessageBubble message={{ role: "assistant", content } as ChatMessage} index={3} sessionId="s" />
);

afterEach(() => {
  cleanup();
  mounts.count = 0;
  vi.restoreAllMocks();
});

describe("a reply drawn in pieces", () => {
  // The definition at the end keeps the whole reply in one piece, which has to
  // number its fences the same way.
  it.each([["cut", REPLY], ["uncut", `${REPLY}\n\n[x]: https://e.x`]])("opens the right artifact when %s", async (_name, content) => {
    const open = vi.fn();
    vi.spyOn(useArtifactStore, "getState").mockReturnValue({ ...useArtifactStore.getState(), open });
    render(bubble(content));
    const buttons = await screen.findAllByRole("button", { name: /preview/i });
    for (const button of buttons) fireEvent.click(button);

    const messages = [{ role: "user", content: "" }, { role: "user", content: "" }, { role: "user", content: "" }, { role: "assistant", content }];
    const expected = extractArtifacts(messages as ChatMessage[]).map((artifact) => ["s", artifact.ref]);
    expect(expected).toHaveLength(4);
    expect(open.mock.calls).toEqual(expected);
  });

  it("keeps finished code blocks in place while text is added", async () => {
    const { rerender } = render(bubble(`${REPLY}\n\nAnd`));
    await screen.findAllByTestId("code");
    const before = mounts.count;
    const first = screen.getAllByTestId("code")[0];
    for (const more of [" so", " so on", " so on\n\n```ts\nx\n```"]) rerender(bubble(`${REPLY}\n\nAnd${more}`));
    expect(screen.getAllByTestId("code")[0]).toBe(first);
    expect(mounts.count).toBe(before + 1);
  });
});
