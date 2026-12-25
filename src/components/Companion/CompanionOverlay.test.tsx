// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const client = vi.hoisted(() => ({
  grants: vi.fn(),
  grant: vi.fn(),
  captureText: vi.fn(),
  submitOverlay: vi.fn(),
  hideOverlay: vi.fn(),
  onEmergencyStop: vi.fn(),
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));
const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true }));
vi.mock("../../lib/companionClient", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/companionClient")>()),
  companionClient: client,
}));

import { CompanionOverlay } from "./CompanionOverlay";

const box = () => screen.getByPlaceholderText<HTMLTextAreaElement>("Ask anything…");
const press = (init: object) => act(async () => { fireEvent.keyDown(box(), init); });

beforeEach(async () => {
  for (const mock of Object.values(client)) mock.mockReset().mockResolvedValue(undefined);
  invoke.mockReset().mockResolvedValue([]);
  client.grants.mockResolvedValue([]);
  client.grant.mockResolvedValue({ grantId: "g", kind: "text", active: true, expiresAtMs: Date.now() + 60_000 });
  client.onEmergencyStop.mockResolvedValue(() => {});
  render(<CompanionOverlay />);
  await act(async () => {});
});
afterEach(cleanup);

describe("quick entry", () => {
  it("sends with Enter to a new chat and is empty the next time", async () => {
    await press({ key: "Enter" });
    expect(client.submitOverlay).not.toHaveBeenCalled();
    fireEvent.change(box(), { target: { value: " What is new? " } });
    await press({ key: "Enter", shiftKey: true });
    await press({ key: "Enter", isComposing: true });
    expect(client.submitOverlay).not.toHaveBeenCalled();
    await press({ key: "Enter" });
    expect(client.submitOverlay.mock.calls).toEqual([["What is new?", "text", null, null, true]]);
    await waitFor(() => expect(box().value).toBe(""));
  });

  it("still puts the text into the current chat on request", async () => {
    fireEvent.change(box(), { target: { value: "for later" } });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Use in current chat" })); });
    expect(client.submitOverlay.mock.calls).toEqual([["for later", "text", null, null, false]]);
  });

  it("keeps the text when it could not be handed over", async () => {
    client.submitOverlay.mockRejectedValue(new Error("no window"));
    fireEvent.change(box(), { target: { value: "important" } });
    await press({ key: "Enter" });
    expect((await screen.findByRole("alert")).textContent).toContain("no window");
    expect(box().value).toBe("important");
  });

  it("closes with Escape without raising the main window", async () => {
    await press({ key: "Escape" });
    expect(client.hideOverlay.mock.calls).toEqual([[false]]);
  });

  it("stays on screen while an agent controls the desktop", async () => {
    cleanup();
    invoke.mockResolvedValue([{ sessionId: "s", allowedApplications: ["Notes"], active: true, paused: false }]);
    render(<CompanionOverlay />);
    await act(async () => {});
    await press({ key: "Escape" });
    expect(client.hideOverlay).not.toHaveBeenCalled();
  });

  it("is ready to type when it comes back", () => {
    box().blur();
    fireEvent.focus(window);
    expect(document.activeElement).toBe(box());
  });
});
