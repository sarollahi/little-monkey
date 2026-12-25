// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

import type { KeepAwakeStatus } from "../../lib/keepAwake";
import { KeepAwakeCard } from "./KeepAwakeCard";

const OFF: KeepAwakeStatus = { mode: "off", active: false, error: null };
const ACTIVE = "Keeping this computer awake now.";

function selected(): string | null | undefined {
  const checked = screen.getAllByRole<HTMLInputElement>("radio").find((radio) => radio.checked);
  return checked?.closest("label")?.textContent;
}

beforeEach(() => {
  invoke.mockReset();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("KeepAwakeCard", () => {
  it("shows the saved choice and saves a new one", async () => {
    invoke.mockImplementation((command: string, args?: { mode: KeepAwakeStatus["mode"] }) =>
      Promise.resolve(command === "keep_awake_set_mode" ? { mode: args!.mode, active: true, error: null } : OFF),
    );
    render(<KeepAwakeCard />);
    await waitFor(() => expect(selected()).toBe("Off"));
    expect(screen.queryByText(ACTIVE)).toBeNull();

    fireEvent.click(screen.getByRole("radio", { name: "Always" }));

    await waitFor(() => expect(selected()).toBe("Always"));
    expect(invoke).toHaveBeenCalledWith("keep_awake_set_mode", { mode: "always" });
    expect(screen.getByText(ACTIVE)).toBeTruthy();
  });

  it("says why the computer is not kept awake", async () => {
    invoke.mockResolvedValue({ mode: "always", active: false, error: "no power service" });
    render(<KeepAwakeCard />);
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("no power service"));
    expect(screen.queryByText(ACTIVE)).toBeNull();
  });

  it("keeps the choice that is in effect when a new one cannot be saved", async () => {
    invoke.mockImplementation((command: string) =>
      command === "keep_awake_set_mode" ? Promise.reject(new Error("disk full")) : Promise.resolve(OFF),
    );
    render(<KeepAwakeCard />);
    await waitFor(() => expect(selected()).toBe("Off"));

    fireEvent.click(screen.getByRole("radio", { name: "Always" }));

    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("disk full"));
    expect(selected()).toBe("Off");
  });

  it("does not let a slow status answer undo a newer choice", async () => {
    vi.useFakeTimers();
    let answerSlowly: (status: KeepAwakeStatus) => void = () => undefined;
    invoke.mockResolvedValueOnce(OFF);
    render(<KeepAwakeCard />);
    await act(async () => undefined);

    invoke.mockImplementationOnce(() => new Promise((resolve) => (answerSlowly = resolve)));
    await act(async () => vi.advanceTimersByTime(5_000));

    invoke.mockResolvedValueOnce({ mode: "whileWorking", active: false, error: null });
    await act(async () => fireEvent.click(screen.getByRole("radio", { name: "While working" })));
    await act(async () => answerSlowly(OFF));

    expect(selected()).toBe("While working");
  });
});
