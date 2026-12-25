import { useEffect, useRef, useState, type RefObject } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { detectShortcutPlatform } from "../../lib/shortcuts";
import { useSessionStore } from "../../store/sessionStore";

/** Tauri calls this position physical everywhere, but only Windows reports it
 * that way; macOS and GTK already give CSS pixels. */
export function cssPoint(position: { x: number; y: number }, platform = detectShortcutPlatform()) {
  const scale = platform === "windows" ? window.devicePixelRatio || 1 : 1;
  return { x: position.x / scale, y: position.y / scale };
}

function contains(element: Element | null, position: { x: number; y: number }): boolean {
  if (!element) return false;
  const { x, y } = cssPoint(position);
  const box = element.getBoundingClientRect();
  return x >= box.left && x < box.right && y >= box.top && y < box.bottom;
}

/**
 * Files and folders dropped on the window. With one chat open they go there
 * wherever they land; with two side by side, to the one under the pointer.
 *
 * Uses Tauri's event because a web drop event carries no file paths.
 */
export function useFileDrop(chatRef: RefObject<Element | null>, onDrop: (paths: string[]) => void, enabled: boolean): boolean {
  const [over, setOver] = useState(false);
  const onDropRef = useRef(onDrop);
  useEffect(() => { onDropRef.current = onDrop; }, [onDrop]);

  useEffect(() => {
    if (!enabled || !isTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | null = null;
    /** Text dragged within the window arrives here too, without paths. */
    let hasFiles = false;
    void getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type === "leave") {
        hasFiles = false;
        setOver(false);
        return;
      }
      if (payload.type === "enter") hasFiles = payload.paths.length > 0;
      const here = useSessionStore.getState().splitSessionId === null || contains(chatRef.current, payload.position);
      if (payload.type === "drop") {
        hasFiles = false;
        setOver(false);
        if (here && payload.paths.length > 0) onDropRef.current(payload.paths);
      } else {
        setOver(hasFiles && here);
      }
    }).then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    }).catch((error: unknown) => console.error("File drops are not available:", error));
    return () => {
      disposed = true;
      setOver(false);
      unlisten?.();
    };
  }, [chatRef, enabled]);

  return over;
}
