// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const invokeMock = vi.fn();
vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

import { usePermissionStore, type PermissionRequest } from "../../store/permissionStore";
import { canRememberForSession, PermissionModal } from "./PermissionModal";

function prompt(overrides: Partial<PermissionRequest> = {}): PermissionRequest {
  return { id: "req-1", tool: "edit_file", detail: "edit src/util.ts", ...overrides };
}

describe("canRememberForSession", () => {
  it("offers the grant for an ordinary file edit", () => {
    expect(canRememberForSession(prompt())).toBe(true);
  });

  it("withholds it for run_shell", () => {
    expect(canRememberForSession(prompt({ tool: "run_shell", detail: "npm test" }))).toBe(false);
  });

  it("withholds it for a floored path", () => {
    // Backend side this is enforced twice over — `respond_if_pending` stores
    // no grant for a floored prompt and `evaluate_gate` refuses to honour a
    // pre-existing one (permissions.rs). Hiding the button keeps the modal
    // from offering something that would silently do nothing.
    const floored = prompt({
      detail: "edit pyproject.toml",
      risk_level: "high",
      risk_reason: "package manifest/lockfile that can execute scripts on install/build",
      risk_floored: true,
    });
    expect(canRememberForSession(floored)).toBe(false);
  });

  it("still offers it for a high-risk edit the judge — not the floor — flagged", () => {
    // Only the deterministic floor withholds the grant. A judge-supplied
    // "high" is advisory and must not change what the modal offers, or a
    // mis-classification would start silently removing an affordance.
    const judged = prompt({ risk_level: "high", risk_reason: "looks risky", risk_floored: false });
    expect(canRememberForSession(judged)).toBe(true);
  });
});

describe("PermissionModal when the backend refuses the answer", () => {
  const ROLE_REFUSAL =
    "Your active team member role cannot respond to permission requests — switch to an Approver or Owner profile, or ask one to respond.";
  const button = (name: string) => screen.getByRole("button", { name });

  beforeEach(() => {
    invokeMock.mockReset();
    invokeMock.mockResolvedValue(undefined);
    usePermissionStore.setState({ pending: prompt(), queue: [prompt()], sessionGrants: [], setAsideId: null });
  });
  afterEach(cleanup);

  it("shows the backend's message and keeps the prompt open", async () => {
    invokeMock.mockRejectedValueOnce(ROLE_REFUSAL);
    render(<PermissionModal />);
    expect(screen.queryByRole("button", { name: "Decide later" })).toBeNull();

    fireEvent.click(button("Allow Once"));

    expect((await screen.findByRole("alert")).textContent).toBe(ROLE_REFUSAL);
    expect(screen.getByRole("dialog")).toBeTruthy();
    expect(button("Allow Once")).toBeTruthy();
  });

  it("reports a refused Escape the same way as a refused click", async () => {
    invokeMock.mockRejectedValueOnce(ROLE_REFUSAL);
    render(<PermissionModal />);

    fireEvent.keyDown(window, { key: "Escape" });

    expect((await screen.findByRole("alert")).textContent).toBe(ROLE_REFUSAL);
    expect(invokeMock).toHaveBeenCalledWith("permission_respond", { id: "req-1", allow: false, remember: false });
  });

  it("can be put aside and answered later", async () => {
    invokeMock.mockRejectedValueOnce(ROLE_REFUSAL);
    render(<PermissionModal />);
    fireEvent.click(button("Allow Once"));
    fireEvent.click(await screen.findByRole("button", { name: "Decide later" }));

    // Out of the way: nothing covers the window, and Escape belongs to
    // whatever is open now (Settings) instead of denying an unseen request.
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(invokeMock).toHaveBeenCalledTimes(1);

    fireEvent.click(button("Answer the waiting permission request"));
    expect(screen.getByRole("dialog")).toBeTruthy();
    // The message described the previous attempt, not the role active now.
    expect(screen.queryByRole("alert")).toBeNull();

    fireEvent.click(button("Allow Once"));
    await waitFor(() => expect(usePermissionStore.getState().pending).toBeNull());
    expect(invokeMock).toHaveBeenLastCalledWith("permission_respond", { id: "req-1", allow: true, remember: false });
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("closes when the backend no longer has the request", async () => {
    invokeMock.mockRejectedValueOnce("No pending permission request with id req-1");
    render(<PermissionModal />);

    fireEvent.click(button("Deny"));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(usePermissionStore.getState().queue).toEqual([]);
  });

  it("does not pin one request's refusal on the next request", async () => {
    const next = prompt({ id: "req-2", detail: "edit src/next.ts" });
    usePermissionStore.setState({ queue: [prompt(), next] });
    invokeMock.mockRejectedValueOnce("No pending permission request with id req-1");
    render(<PermissionModal />);

    fireEvent.click(button("Deny"));

    expect(await screen.findByText("edit src/next.ts")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });
});
