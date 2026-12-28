import { describe, expect, it } from "vitest";
import {
  closePanel,
  dropTarget,
  isShowing,
  movePanel,
  NO_PANELS,
  openPanel,
  placePanel,
  stripTabs,
  type PanelLayout,
} from "./panelLayout";

type Kind = "a" | "b" | "c";
const open = (...kinds: Kind[]) => kinds.reduce<PanelLayout<Kind>>(openPanel, NO_PANELS);

describe("panel layout", () => {
  it("opens, shows and closes tabs", () => {
    const layout = open("a", "b", "a");
    expect(layout).toEqual({ tabs: ["a", "b"], active: "a", second: null });
    expect(closePanel(layout, "a").active).toBe("b");
    expect(closePanel(open("a"), "a")).toEqual(NO_PANELS);
  });

  it("shows two at once, and leaves both where they are when either is asked for", () => {
    const layout = placePanel(open("a", "b", "c"), "c", "below");
    expect(layout).toMatchObject({ active: "b", second: { kind: "c", side: "below" } });
    expect(stripTabs(layout)).toEqual(["a", "b"]);
    expect([isShowing(layout, "b"), isShowing(layout, "c"), isShowing(layout, "a")]).toEqual([true, true, false]);
    expect(openPanel(layout, "c")).toBe(layout);
    expect(openPanel(layout, "a")).toMatchObject({ active: "a", second: { kind: "c" } });
    expect(placePanel(layout, "c", "beside").second).toEqual({ kind: "c", side: "beside" });
    // A new second panel sends the old one back to the tabs.
    expect(stripTabs(placePanel(layout, "a", "below"))).toEqual(["b", "c"]);
  });

  it("never leaves a gap", () => {
    const layout = placePanel(open("a", "b"), "a", "below");
    expect(closePanel(layout, "b")).toEqual({ tabs: ["a"], active: "a", second: null });
    expect(closePanel(layout, "a")).toEqual({ tabs: ["b"], active: "b", second: null });
    const alone = open("a");
    expect(placePanel(alone, "a", "below")).toBe(alone);
  });

  it("reorders tabs, and takes the second panel back among them", () => {
    expect(movePanel(open("a", "b", "c"), "c", "a").tabs).toEqual(["c", "a", "b"]);
    expect(movePanel(open("a", "b", "c"), "a", null)).toMatchObject({ tabs: ["b", "c", "a"], active: "c" });
    const layout = placePanel(open("a", "b", "c"), "c", "below");
    expect(movePanel(layout, "c", "a")).toEqual({ tabs: ["c", "a", "b"], active: "c", second: null });
  });
});

it("reads a drop from where the pointer is", () => {
  const box = (left: number, top: number, right: number, bottom: number) => ({ left, top, right, bottom });
  const tabs = [{ kind: "a", box: box(0, 0, 100, 40) }, { kind: "b", box: box(100, 0, 200, 40) }];
  const at = (x: number, y: number, width = 400) => dropTarget(box(0, 0, width, 40), tabs, box(0, 40, width, 640), x, y);
  expect(at(20, 20)).toEqual({ before: "a" });
  expect(at(80, 20)).toEqual({ before: "b" });
  expect(at(300, 20)).toEqual({ before: null });
  expect(at(200, 500)).toEqual({ side: "below" });
  expect(at(200, 100)).toBeNull();
  expect(at(900, 100)).toBeNull();
  // Side by side only where there is room for it.
  expect(at(380, 100)).toBeNull();
  expect(at(700, 100, 800)).toEqual({ side: "beside" });
});
