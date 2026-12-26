import { describe, expect, it } from "vitest";
import { sharePercent, toggleCard, withShares, type GraphicsCardsStatus } from "./graphicsCards";

const card = (name: string, description: string) => ({
  name,
  description,
  totalMemoryBytes: 8,
  freeMemoryBytes: 6,
});

const status = (cards: GraphicsCardsStatus["choice"]["cards"]): GraphicsCardsStatus => ({
  cards: [card("Vulkan0", "First"), card("Vulkan1", "Second"), card("Vulkan2", "Third")],
  choice: { cards },
  usedWithoutChoice: false,
  problem: null,
});

describe("choosing graphics cards", () => {
  it("keeps the order of the list, whatever order the cards were ticked in", () => {
    const chosen = toggleCard(status([{ name: "Vulkan2", description: "Third" }]), card("Vulkan0", "First"));
    expect(chosen.map((entry) => entry.name)).toEqual(["Vulkan0", "Vulkan2"]);
    expect(chosen.every((entry) => !("share" in entry))).toBe(true);
  });

  it("gives a new card a share when the others have one, and drops it from the last card", () => {
    const two = status([
      { name: "Vulkan0", description: "First", share: 3 },
      { name: "Vulkan1", description: "Second", share: 1 },
    ]);
    expect(toggleCard(two, card("Vulkan2", "Third")).map((entry) => entry.share)).toEqual([3, 1, 1]);
    // The backend refuses a mix, and one card takes everything anyway.
    expect(toggleCard(two, card("Vulkan1", "Second"))).toEqual([
      { name: "Vulkan0", description: "First" },
    ]);
  });

  it("switches between own shares and the engine's", () => {
    const own = withShares(
      [
        { name: "Vulkan0", description: "First" },
        { name: "Vulkan1", description: "Second", share: 3 },
      ],
      true,
    );
    expect(own.map((entry) => entry.share)).toEqual([1, 3]);
    expect([sharePercent(own, "Vulkan0"), sharePercent(own, "Vulkan1")]).toEqual([25, 75]);
    expect(withShares(own, false).some((entry) => "share" in entry)).toBe(false);
  });
});
