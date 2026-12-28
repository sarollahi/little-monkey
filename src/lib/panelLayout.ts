/**
 * Which panels the right sidebar has open and where they are: a row of tabs
 * with one on screen, and at most one more shown next to it. Every change goes
 * through these functions, so no panel is ever in two places, and one is on
 * screen whenever any is open.
 */
export type PanelSide = "below" | "beside";

export interface PanelLayout<K extends string> {
  /** Every open panel in the order of the tabs, the second one included. */
  tabs: readonly K[];
  active: K | null;
  second: { kind: K; side: PanelSide } | null;
}

export const NO_PANELS: PanelLayout<never> = { tabs: [], active: null, second: null };

export function isShowing<K extends string>(layout: PanelLayout<K>, kind: K): boolean {
  return layout.active === kind || layout.second?.kind === kind;
}

/** The tabs of the strip. The second panel has a heading of its own instead. */
export function stripTabs<K extends string>({ tabs, second }: PanelLayout<K>): K[] {
  return tabs.filter((kind) => kind !== second?.kind);
}

export function openPanel<K extends string>(layout: PanelLayout<K>, kind: K): PanelLayout<K> {
  if (isShowing(layout, kind)) return layout;
  return { ...layout, tabs: layout.tabs.includes(kind) ? layout.tabs : [...layout.tabs, kind], active: kind };
}

export function closePanel<K extends string>(layout: PanelLayout<K>, kind: K): PanelLayout<K> {
  if (!layout.tabs.includes(kind)) return layout;
  const tabs = layout.tabs.filter((tab) => tab !== kind);
  if (layout.second?.kind === kind) return { ...layout, tabs, second: null };
  if (layout.active !== kind) return { ...layout, tabs };
  const next = stripTabs({ ...layout, tabs });
  // The last one left takes the whole sidebar, wherever it was.
  if (next.length === 0) return { tabs, active: layout.second?.kind ?? null, second: null };
  return { ...layout, tabs, active: next[next.length - 1] };
}

/** Puts a panel among the tabs, in front of `before` or at the end. */
export function movePanel<K extends string>(layout: PanelLayout<K>, kind: K, before: K | null): PanelLayout<K> {
  if (!layout.tabs.includes(kind) || kind === before) return layout;
  const tabs = layout.tabs.filter((tab) => tab !== kind);
  const at = before === null ? -1 : tabs.indexOf(before);
  tabs.splice(at < 0 ? tabs.length : at, 0, kind);
  return layout.second?.kind === kind ? { tabs, active: kind, second: null } : { ...layout, tabs };
}

/** Shows a panel next to the one on screen. Needs another to be next to. */
export function placePanel<K extends string>(layout: PanelLayout<K>, kind: K, side: PanelSide): PanelLayout<K> {
  const others = layout.tabs.filter((tab) => tab !== kind);
  if (!layout.tabs.includes(kind) || others.length === 0) return layout;
  const active = layout.active !== kind && layout.active !== null ? layout.active : others[others.length - 1];
  return { ...layout, active, second: { kind, side } };
}

export type DropTarget<K extends string> = { before: K | null } | { side: PanelSide };

interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/** Below this, two panels side by side are too narrow to use. */
export const MIN_BESIDE_WIDTH = 560;

/** What letting go of a tab at this point does, or `null` for nothing. */
export function dropTarget<K extends string>(
  strip: Box,
  tabs: ReadonlyArray<{ kind: K; box: Box }>,
  body: Box,
  x: number,
  y: number,
): DropTarget<K> | null {
  const inside = (box: Box) => x >= box.left && x <= box.right && y >= box.top && y <= box.bottom;
  if (inside(strip)) {
    return { before: tabs.find(({ box }) => x < (box.left + box.right) / 2)?.kind ?? null };
  }
  if (!inside(body)) return null;
  const width = body.right - body.left;
  if (width >= MIN_BESIDE_WIDTH && x > body.left + width * 0.6) return { side: "beside" };
  return y > (body.top + body.bottom) / 2 ? { side: "below" } : null;
}
