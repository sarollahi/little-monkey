// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
const open = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open }));

import { deviceToShow, touchBetween } from "../../lib/iosSimulator";
import { useBrowserWorkbenchStore } from "../../store/browserWorkbenchStore";
import { SimulatorPanel } from "./SimulatorPanel";

const OLD = { udid: "OLD", name: "iPhone 16", system: "iOS 18.0", running: false };
const NEW = { udid: "NEW", name: "iPhone 17", system: "iOS 26.2", running: false };
const PAD = { udid: "PAD", name: "iPad Air", system: "iOS 26.2", running: false };

let view: { devices: (typeof NEW)[]; can_touch: boolean; install_axe: string };

const calls = (command: string) => invoke.mock.calls.filter(([name]) => name === command).map(([, args]) => args);

beforeEach(() => {
  view = { devices: [OLD, NEW, PAD], can_touch: true, install_axe: "brew install axe" };
  URL.createObjectURL = vi.fn(() => "blob:picture");
  URL.revokeObjectURL = vi.fn();
  Element.prototype.setPointerCapture = vi.fn();
  invoke.mockReset().mockImplementation(async (command: string, args?: { on?: boolean }) => {
    if (command === "ios_simulator_view") return view;
    if (command === "ios_simulator_picture") return new TextEncoder().encode("JPEG").buffer;
    if (command === "ios_simulator_run") {
      view = { ...view, devices: view.devices.map((device) => (device.udid === "NEW" ? { ...device, running: args?.on === true } : device)) };
    }
    return undefined;
  });
});

afterEach(cleanup);

async function shown() {
  render(<SimulatorPanel sessionId="chat" onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Start iPhone 17" }));
  const picture = await screen.findByRole("img", { name: "Screen of iPhone 17" });
  picture.getBoundingClientRect = () => ({ left: 100, top: 50, width: 200, height: 400 }) as DOMRect;
  return picture;
}

describe("SimulatorPanel", () => {
  it("starts the newest iPhone and passes touches on to the same place", async () => {
    const picture = await shown();
    fireEvent.pointerDown(picture, { button: 0, clientX: 200, clientY: 150 });
    fireEvent.pointerUp(picture, { clientX: 201, clientY: 150 });
    fireEvent.pointerDown(picture, { button: 0, clientX: 200, clientY: 410 });
    fireEvent.pointerUp(picture, { clientX: 200, clientY: 90 });
    const field = screen.getByRole("textbox", { name: "Type into the app" });
    fireEvent.change(field, { target: { value: "hello" } });
    fireEvent.submit(field);
    await waitFor(() => expect(calls("ios_simulator_touch")).toEqual([
      { udid: "NEW", landscape: false, touch: { kind: "tap", x: 0.5, y: 0.25 } },
      { udid: "NEW", landscape: false, touch: { kind: "swipe", from: [0.5, 0.9], to: [0.5, 0.1] } },
      { udid: "NEW", landscape: false, touch: { kind: "type", text: "hello", submit: true } },
    ]));
    expect((field as HTMLInputElement).value).toBe("");
  });

  it("installs an app, and puts the picture into the chat", async () => {
    await shown();
    open.mockResolvedValue("/build/Shop.app");
    fireEvent.click(screen.getByRole("button", { name: "Install an app…" }));
    await waitFor(() => expect(calls("ios_simulator_install")).toEqual([{ udid: "NEW", path: "/build/Shop.app" }]));
    fireEvent.click(screen.getByRole("button", { name: "Add the picture to the chat" }));
    await waitFor(() => {
      const queued = useBrowserWorkbenchStore.getState().pendingBySession.chat;
      expect(queued?.screenshot?.dataUrl).toBe(`data:image/jpeg;base64,${btoa("JPEG")}`);
      expect(queued?.screenshot?.path).toMatch(/^iPhone 17 .*\.jpg$/);
    });
  });

  it("only shows the screen without AXe, and says how to get it", async () => {
    view.can_touch = false;
    const picture = await shown();
    fireEvent.pointerDown(picture, { button: 0, clientX: 200, clientY: 150 });
    fireEvent.pointerUp(picture, { clientX: 200, clientY: 150 });
    expect(screen.getByText("brew install axe")).toBeTruthy();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.queryByRole("button", { name: "Home screen" })).toBeNull();
    expect(calls("ios_simulator_touch")).toEqual([]);
  });

  it("stops taking pictures once it is closed or the device is off", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const picture = await shown();
      fireEvent.click(screen.getByRole("button", { name: "Shut down" }));
      await waitFor(() => expect(picture.isConnected).toBe(false));
      const taken = calls("ios_simulator_picture").length;
      await act(() => vi.advanceTimersByTimeAsync(5000));
      expect(calls("ios_simulator_picture").length).toBe(taken);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("what to show", () => {
  it("prefers the chosen device, then the running one, then the newest iPhone", () => {
    const running = { ...PAD, running: true };
    expect(deviceToShow([OLD, NEW, running], "OLD")).toBe(OLD);
    expect(deviceToShow([OLD, NEW, running], "gone")).toBe(running);
    expect(deviceToShow([OLD, NEW, PAD], null)).toBe(NEW);
    expect(deviceToShow([], null)).toBeNull();
  });

  it("tells a tap from a swipe", () => {
    expect(touchBetween([0.5, 0.5], [0.51, 0.5]).kind).toBe("tap");
    expect(touchBetween([0.5, 0.5], [0.5, 0.6]).kind).toBe("swipe");
  });
});
