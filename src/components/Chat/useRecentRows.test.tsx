// @vitest-environment jsdom
import { act, cleanup, render, screen } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { INITIAL_ROWS, MORE_ROWS, useRecentRows } from "./useRecentRows";

const ROW_PX = 200;
const VIEW_PX = 600;

let scroll: () => void;
function List({ total, atBottom = true }: { total: number; atBottom?: boolean }) {
  const containerRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const stickToBottomRef = useRef(atBottom);
  stickToBottomRef.current = atBottom;
  const { firstRow, onScrolled } = useRecentRows({ containerRef, contentRef, stickToBottomRef, total });
  scroll = onScrolled;
  return (
    <div ref={containerRef} data-testid="list">
      <div ref={contentRef}>
        {Array.from({ length: total - firstRow }, (_, i) => <p key={firstRow + i}>{`row ${firstRow + i}`}</p>)}
      </div>
    </div>
  );
}

const rows = () => screen.queryAllByText(/^row /);

describe("useRecentRows", () => {
  let rowHeight = ROW_PX;
  beforeEach(() => {
    rowHeight = ROW_PX;
    // jsdom has no layout, so give rows a height.
    const heightOf = (el: Element) => el.querySelectorAll("p").length * rowHeight;
    vi.spyOn(Element.prototype, "scrollHeight", "get").mockImplementation(function (this: Element) { return heightOf(this); });
    vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(VIEW_PX);
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
      const list = screen.getByTestId("list");
      const index = Math.max(0, [...list.querySelectorAll("p")].indexOf(this as HTMLParagraphElement));
      return { top: index * rowHeight - list.scrollTop } as DOMRect;
    });
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("opens a long chat at its end", () => {
    render(<List total={500} />);
    expect(rows()).toHaveLength(INITIAL_ROWS);
    expect(rows()[INITIAL_ROWS - 1].textContent).toBe("row 499");
    expect(screen.getByTestId("list").scrollTop).toBe(INITIAL_ROWS * ROW_PX);
  });

  it("draws a short chat whole", () => {
    render(<List total={INITIAL_ROWS} />);
    expect(rows()).toHaveLength(INITIAL_ROWS);
  });

  it("adds older rows near the top without moving what is being read", () => {
    render(<List total={500} atBottom={false} />);
    const list = screen.getByTestId("list");
    list.scrollTop = 1_000;
    const reading = screen.getByText(`row ${500 - INITIAL_ROWS + 10}`);
    const top = reading.getBoundingClientRect().top;
    act(() => { scroll(); scroll(); });
    expect(rows()).toHaveLength(INITIAL_ROWS + MORE_ROWS);
    expect(reading.getBoundingClientRect().top).toBe(top);
  });

  it("reaches the first message", () => {
    render(<List total={200} atBottom={false} />);
    const list = screen.getByTestId("list");
    for (let i = 0; i < 20; i += 1) { list.scrollTop = 0; act(() => scroll()); }
    expect(rows()[0].textContent).toBe("row 0");
    expect(rows()).toHaveLength(200);
  });

  it("fills the window when rows are short", () => {
    rowHeight = 10;
    render(<List total={500} />);
    expect(rows().length * rowHeight).toBeGreaterThanOrEqual(VIEW_PX + 1_500);
  });

  it("keeps drawn rows as new ones arrive", () => {
    const { rerender } = render(<List total={100} />);
    rerender(<List total={101} />);
    expect(rows()).toHaveLength(INITIAL_ROWS + 1);
  });

  it("does not take away what is being read when many rows arrive together", () => {
    const { rerender } = render(<List total={100} atBottom={false} />);
    rerender(<List total={200} atBottom={false} />);
    expect(rows()[0].textContent).toBe(`row ${100 - INITIAL_ROWS}`);
  });

  it("still shows a chat that was cut off above the first drawn row", () => {
    const { rerender } = render(<List total={500} />);
    rerender(<List total={INITIAL_ROWS - 5} />);
    expect(rows()).toHaveLength(INITIAL_ROWS - 5);
  });

  it("treats a history that arrives at once like opening the chat", () => {
    const { rerender } = render(<List total={0} />);
    rerender(<List total={500} />);
    expect(rows()).toHaveLength(INITIAL_ROWS);
  });
});
