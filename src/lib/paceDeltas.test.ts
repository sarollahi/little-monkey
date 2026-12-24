import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => null), isTauri: () => true }));

import { paceDeltas } from "./turnEngine";

describe("paceDeltas", () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => { vi.useRealTimers(); });

  it("writes the first fragment at once and merges a burst after it", () => {
    const onDelta = vi.fn();
    const deltas = paceDeltas(onDelta);
    let text = "";
    for (let i = 0; i < 200; i += 1) {
      text += `${i} `;
      deltas.push(text);
      vi.advanceTimersByTime(1);
    }
    deltas.flush();
    expect(onDelta.mock.calls[0]).toEqual(["0 "]);
    // 200 fragments in 200 ms, one write per 40 ms.
    expect(onDelta.mock.calls.length).toBeLessThanOrEqual(7);
    expect(onDelta.mock.calls.length).toBeGreaterThanOrEqual(5);
    expect(onDelta.mock.lastCall).toEqual([text]);
  });

  it("does not hold back a slow model", () => {
    const onDelta = vi.fn();
    const deltas = paceDeltas(onDelta);
    for (const text of ["a", "ab", "abc"]) {
      deltas.push(text);
      expect(onDelta).toHaveBeenLastCalledWith(text);
      vi.advanceTimersByTime(100);
    }
  });

  it("writes nothing after flush, so the next message is never touched", () => {
    const onDelta = vi.fn();
    const deltas = paceDeltas(onDelta);
    deltas.push("a");
    deltas.push("ab");
    deltas.flush();
    expect(onDelta).toHaveBeenLastCalledWith("ab");
    vi.advanceTimersByTime(5_000);
    deltas.flush();
    expect(onDelta).toHaveBeenCalledTimes(2);
  });
});
