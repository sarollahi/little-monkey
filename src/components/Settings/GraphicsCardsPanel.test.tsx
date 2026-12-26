// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import type { GraphicsCardsStatus } from "../../lib/graphicsCards";
import { GraphicsCardsPanel } from "./GraphicsCardsPanel";

const GIB = 1024 ** 3;
const cards = [
  { name: "Vulkan0", description: "First card", totalMemoryBytes: 24 * GIB, freeMemoryBytes: 20 * GIB },
  { name: "Vulkan1", description: "Second card", totalMemoryBytes: 8 * GIB, freeMemoryBytes: 7 * GIB },
];

/** Stands in for the backend: keeps the choice and answers with it. */
function backend(initial: Partial<GraphicsCardsStatus> = {}) {
  const status: GraphicsCardsStatus = {
    cards,
    choice: { cards: [] },
    usedWithoutChoice: false,
    problem: null,
    ...initial,
  };
  invoke.mockImplementation(async (command: string, args: Record<string, unknown>) => {
    if (command === "graphics_cards_choose") {
      status.choice = args.choice as GraphicsCardsStatus["choice"];
      status.problem = null;
    }
    return structuredClone(status);
  });
  return status;
}

beforeEach(() => invoke.mockReset());
afterEach(cleanup);

describe("GraphicsCardsPanel", () => {
  it("spreads a model over two cards with shares of its own", async () => {
    const status = backend();
    render(<GraphicsCardsPanel />);
    fireEvent.click(await screen.findByRole("checkbox", { name: /First card/ }));
    await waitFor(() => expect(status.choice.cards).toHaveLength(1));
    expect(screen.queryByRole("checkbox", { name: /Set the shares myself/ })).toBeNull();

    await waitFor(() =>
      expect(screen.getByRole<HTMLInputElement>("checkbox", { name: /Second card/ }).disabled).toBe(false),
    );
    fireEvent.click(screen.getByRole("checkbox", { name: /Second card/ }));
    fireEvent.click(await screen.findByRole("checkbox", { name: /Set the shares myself/ }));
    const share = await screen.findByRole("spinbutton", { name: "Share of First card" });
    fireEvent.change(share, { target: { value: "3" } });
    fireEvent.blur(share);
    await waitFor(() => expect(status.choice.cards.map((card) => card.share)).toEqual([3, 1]));
    expect(await screen.findByText("75% of the model")).toBeTruthy();
    expect(screen.queryByText(/The engine fits each model/), "not with shares of one's own").toBeNull();
  });

  it("keeps a share that makes no sense away from the backend", async () => {
    backend({
      choice: {
        cards: cards.map(({ name, description }) => ({ name, description, share: 1 })),
      },
    });
    render(<GraphicsCardsPanel />);
    const share = await screen.findByRole("spinbutton", { name: "Share of First card" });
    for (const value of ["", "0", "1.5", "101", "1"]) {
      fireEvent.change(share, { target: { value } });
      fireEvent.blur(share);
    }
    expect(invoke.mock.calls.every(([command]) => command === "graphics_cards_status")).toBe(true);
  });

  it("says why a chosen card cannot be used and lets it be given up", async () => {
    const status = backend({
      cards: [],
      choice: { cards: [{ name: "Vulkan0", description: "Gone" }] },
      problem: "The graphics card \"Gone\" is not available.",
    });
    render(<GraphicsCardsPanel />);
    expect((await screen.findByRole("alert")).textContent).toContain("Gone");
    fireEvent.click(screen.getByRole("button", { name: "Use no cards" }));
    await waitFor(() => expect(status.choice.cards).toEqual([]));
  });

  it("shows nothing where there is nothing to choose", async () => {
    backend({ usedWithoutChoice: true, cards: cards.slice(0, 1) });
    const { container } = render(<GraphicsCardsPanel />);
    await waitFor(() => expect(invoke).toHaveBeenCalled());
    await Promise.resolve();
    expect(container.innerHTML).toBe("");
  });

  it("tells that models run on the processor until a card is chosen", async () => {
    backend({ cards: cards.slice(0, 1) });
    render(<GraphicsCardsPanel />);
    expect(await screen.findByText(/models run on the processor/)).toBeTruthy();
  });
});
