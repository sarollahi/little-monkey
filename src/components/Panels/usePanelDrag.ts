import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent, type RefObject } from "react";
import { dropTarget, type DropTarget } from "../../lib/panelLayout";

/** Less than this is a click that slipped. */
const DRAG_START_PX = 6;

/**
 * Dragging a tab of the right sidebar. Uses pointer events, because the
 * webview's own drag and drop is taken by files dropped on the window.
 */
export function usePanelDrag<K extends string>(
  region: RefObject<HTMLElement | null>,
  onDrop: (kind: K, target: DropTarget<K>) => void,
) {
  const [drag, setDrag] = useState<{ kind: K; target: DropTarget<K> | null } | null>(null);
  const stop = useRef<(() => void) | null>(null);
  useEffect(() => () => stop.current?.(), []);

  const start = useCallback(
    (event: ReactPointerEvent, kind: K) => {
      if (event.button !== 0) return;
      stop.current?.();
      const { clientX, clientY } = event;
      let target: DropTarget<K> | null = null;
      let dragging = false;
      const move = (moved: PointerEvent) => {
        dragging ||= Math.hypot(moved.clientX - clientX, moved.clientY - clientY) >= DRAG_START_PX;
        if (!dragging) return;
        target = targetAt<K>(region.current, moved.clientX, moved.clientY);
        setDrag({ kind, target });
      };
      const up = () => {
        end();
        if (dragging && target) onDrop(kind, target);
      };
      const key = (pressed: KeyboardEvent) => {
        if (pressed.key === "Escape") end();
      };
      const end = () => {
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
        window.removeEventListener("pointercancel", end);
        window.removeEventListener("keydown", key, true);
        stop.current = null;
        setDrag(null);
      };
      stop.current = end;
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
      window.addEventListener("pointercancel", end);
      window.addEventListener("keydown", key, true);
    },
    [region, onDrop],
  );

  return { drag, start };
}

function targetAt<K extends string>(region: HTMLElement | null, x: number, y: number): DropTarget<K> | null {
  const strip = region?.querySelector("[data-panel-strip]");
  const body = region?.querySelector("[data-panel-body]");
  if (!strip || !body) return null;
  const tabs = [...strip.querySelectorAll<HTMLElement>("[data-right-tab]")].map((tab) => ({
    kind: tab.dataset.rightTab as K,
    box: tab.getBoundingClientRect(),
  }));
  return dropTarget(strip.getBoundingClientRect(), tabs, body.getBoundingClientRect(), x, y);
}
