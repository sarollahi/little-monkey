// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", () => ({ invoke: () => Promise.resolve([]), isTauri: () => false }));

import MessageList from "./MessageList";

afterEach(cleanup);

describe("jump to latest", () => {
  it("shows while reading further up, and goes back to the end", () => {
    const { container } = render(<MessageList sessionId="s" messages={[{ role: "user", content: "hi" }]} onEditUserMessage={() => {}} editingDisabled={false} />);
    const list = container.querySelector<HTMLElement>(".overflow-y-auto")!;
    Object.defineProperties(list, { scrollHeight: { value: 3000 }, clientHeight: { value: 500 } });

    list.scrollTop = 2450;
    fireEvent.scroll(list);
    expect(screen.queryByRole("button", { name: "Jump to latest" })).toBeNull();

    list.scrollTop = 1000;
    fireEvent.scroll(list);
    fireEvent.click(screen.getByRole("button", { name: "Jump to latest" }));
    expect(list.scrollTop).toBe(3000);
    expect(screen.queryByRole("button", { name: "Jump to latest" })).toBeNull();
  });
});
