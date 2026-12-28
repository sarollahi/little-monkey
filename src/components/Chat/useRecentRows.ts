import { startTransition, useCallback, useLayoutEffect, useRef, useState, type RefObject } from "react";

/** Rows a chat opens with, and rows added each time the reader nears the top. */
export const INITIAL_ROWS = 20;
export const MORE_ROWS = 10;
/** How far ahead of the reader older rows are added. */
const LOAD_AHEAD_PX = 1_500;

/**
 * Draws a long chat from its end: only the most recent rows at first, older
 * ones as the reader scrolls up to them. Without this, opening a chat parses
 * and lays out every message it ever had before showing the last one.
 *
 * Rows that have been drawn stay, so nothing is lost or rebuilt on the way back
 * down.
 */
export function useRecentRows({ containerRef, contentRef, stickToBottomRef, total }: {
  containerRef: RefObject<HTMLElement | null>;
  contentRef: RefObject<HTMLElement | null>;
  stickToBottomRef: RefObject<boolean>;
  total: number;
}): { firstRow: number; onScrolled: () => void } {
  const newest = Math.max(0, total - INITIAL_ROWS);
  const [start, setStart] = useState(newest);
  const [lastTotal, setLastTotal] = useState(total);
  // A history that fills an empty list counts as opening it. Otherwise the
  // first drawn row stays put, unless an edit or a revert cut the chat off
  // above it.
  const firstRow = lastTotal === 0 ? newest : Math.min(start, newest);
  if (firstRow !== start) setStart(firstRow);
  if (total !== lastTotal) setLastTotal(total);

  const reading = useRef<{ row: Element; top: number } | null>(null);
  /** The first row already asked for. Asking again on every scroll event would
   * restart the drawing each time, and it would never finish. */
  const requested = useRef<number | null>(null);

  const onScrolled = useCallback(() => {
    const container = containerRef.current;
    const row = contentRef.current?.firstElementChild;
    if (!container || !row || firstRow === 0) return;
    reading.current = { row, top: row.getBoundingClientRect().top };
    const older = Math.max(0, firstRow - MORE_ROWS);
    if (container.scrollTop < LOAD_AHEAD_PX && requested.current !== older) {
      requested.current = older;
      // Interruptible: typing and scrolling go before drawing old messages.
      startTransition(() => setStart(older));
    }
  }, [containerRef, contentRef, firstRow]);

  useLayoutEffect(() => {
    requested.current = null;
    const container = containerRef.current;
    if (!container) return;

    if (stickToBottomRef.current) {
      container.scrollTop = container.scrollHeight;
    } else if (reading.current?.row.isConnected) {
      // Put what the reader was looking at back where it was. Measured rather
      // than computed from heights, so it is also right in a webview that
      // already made up for the added rows itself.
      container.scrollTop += reading.current.row.getBoundingClientRect().top - reading.current.top;
    }

    // Short rows may not fill the window, and then no scroll event ever comes.
    // Doubling keeps the number of passes small.
    if (firstRow > 0 && container.scrollHeight - container.clientHeight < LOAD_AHEAD_PX) {
      setStart(Math.max(0, firstRow - Math.max(MORE_ROWS, total - firstRow)));
    }
    // Only for rows added above; new messages are the caller's to follow.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [firstRow]);

  return { firstRow, onScrolled };
}
