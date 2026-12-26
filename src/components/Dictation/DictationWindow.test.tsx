// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const listeners = vi.hoisted(() => new Set<() => void>());
vi.mock("@tauri-apps/api/event", () => ({
  listen: (_: string, listener: () => void) => {
    listeners.add(listener);
    return Promise.resolve(() => { listeners.delete(listener); });
  },
}));
const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true }));
const openMicrophone = vi.hoisted(() => vi.fn());
vi.mock("../../lib/microphoneAccess", () => ({ openMicrophone }));

import { DictationWindow } from "./DictationWindow";

/** What the backend says, and what it answers to a recording. */
let view = { phase: "idle", number: 0 };
let written: unknown = { outcome: "typed" };
const calls = (name: string) => invoke.mock.calls.filter(([command]) => command === name);
const track = { stop: vi.fn() };

class Recorder {
  static isTypeSupported = () => true;
  state = "inactive";
  mimeType = "audio/webm";
  ondataavailable?: (event: { data: Blob }) => void;
  onstop?: () => void;
  start() { this.state = "recording"; }
  stop() {
    this.state = "inactive";
    this.ondataavailable?.({ data: new Blob(["sound"]) });
    this.onstop?.();
  }
}

const become = (phase: string, number = view.number) => act(async () => {
  view = { phase, number };
  for (const listener of listeners) listener();
  await vi.waitFor(() => {});
});

beforeEach(async () => {
  view = { phase: "idle", number: 0 };
  written = { outcome: "typed" };
  track.stop.mockReset();
  vi.stubGlobal("MediaRecorder", Recorder);
  openMicrophone.mockReset().mockResolvedValue({ getTracks: () => [track] });
  invoke.mockReset().mockImplementation(async (command: string) => {
    if (command === "dictate_anywhere_view") return view;
    if (command === "dictate_anywhere_write") return written;
    return null;
  });
  render(<DictationWindow />);
  await act(async () => {});
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("dictation into another app", () => {
  it("records while the key says so and hands the recording over once", async () => {
    expect(openMicrophone).not.toHaveBeenCalled();
    await become("listening", 1);
    expect(screen.getByRole("status").textContent).toBe("Listening…");
    await become("listening", 1);
    expect(openMicrophone).toHaveBeenCalledTimes(1);
    await become("writing");
    await vi.waitFor(() => expect(calls("dictate_anywhere_write")).toHaveLength(1));
    expect(calls("dictate_anywhere_write")[0][1]).toEqual({ number: 1, audioBase64: btoa("sound"), mediaType: "audio/webm" });
    expect(track.stop).toHaveBeenCalled();
    expect(calls("dictate_anywhere_show")).toHaveLength(0);
  });

  it("drops the recording when it is closed", async () => {
    await become("listening", 1);
    await become("idle", 2);
    expect(track.stop).toHaveBeenCalled();
    expect(calls("dictate_anywhere_write")).toHaveLength(0);
    await become("listening", 3);
    expect(openMicrophone).toHaveBeenCalledTimes(2);
  });

  it("shows what could not be typed, to be copied", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    written = { outcome: "notTyped", text: "Hello there.", problem: "no access" };
    await become("listening", 1);
    await become("writing");
    expect((await screen.findByRole("alert")).textContent).toContain("no access");
    expect(calls("dictate_anywhere_show")).toHaveLength(1);
    expect(screen.getByLabelText<HTMLTextAreaElement>("Dictated text").value).toBe("Hello there.");
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Copy" })); });
    expect(writeText).toHaveBeenCalledWith("Hello there.");
    screen.getByRole("button", { name: "Copied" });
  });

  it("says when there is no microphone, and when nobody spoke", async () => {
    openMicrophone.mockRejectedValueOnce(new Error("no device"));
    await become("listening", 1);
    expect((await screen.findByRole("alert")).textContent).toContain("no device");
    written = { outcome: "silence" };
    await become("listening", 2);
    await become("writing");
    await screen.findByText("Nothing was heard.");
    await vi.waitFor(() => expect(calls("dictate_anywhere_close")).toHaveLength(1), { timeout: 3000 });
  });
});
