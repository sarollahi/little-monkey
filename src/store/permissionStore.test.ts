import { beforeEach, describe, expect, it, vi } from "vitest";

const invokeMock = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invokeMock(...args), isTauri: () => true }));

import { selectPermissionPrompting, usePermissionStore, type PermissionRequest } from "./permissionStore";

describe("permissionStore.lastActMode", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    invokeMock.mockResolvedValue(undefined);
    usePermissionStore.setState({ lastActMode: "acceptEdits" });
    if (typeof localStorage !== "undefined") {
      localStorage.removeItem("little-monkey-last-act-mode");
    }
  });

  it("defaults to acceptEdits when nothing is persisted", async () => {
    // Same "exercise the real hydration path via a fresh module instance"
    // rationale as settingsStore.test.ts's checkpointRetention default test
    // — this repo's vitest config runs under `node`, which has no
    // `localStorage` global at all (guarded, not assumed).
    if (typeof localStorage !== "undefined") {
      localStorage.removeItem("little-monkey-last-act-mode");
    }
    vi.resetModules();
    const fresh = await import("./permissionStore");
    expect(fresh.usePermissionStore.getState().lastActMode).toBe("acceptEdits");
  });

  it("setLastActMode accepts manual/acceptEdits/smart/auto", () => {
    for (const mode of ["manual", "acceptEdits", "smart", "auto"] as const) {
      usePermissionStore.getState().setLastActMode(mode);
      expect(usePermissionStore.getState().lastActMode).toBe(mode);
    }
  });

  it("setLastActMode accepts smart — it is a legitimate act mode, unlike plan/bypass", () => {
    // Phase 3: "smart" must behave exactly like "manual"/"acceptEdits"/"auto"
    // here — it still enforces every prompt except pre-vetted low-risk file
    // edits, so PlanCard's "Approve & start acting" may legitimately switch
    // into it and it must be recordable as lastActMode.
    usePermissionStore.getState().setLastActMode("manual");
    usePermissionStore.getState().setLastActMode("smart");
    expect(usePermissionStore.getState().lastActMode).toBe("smart");
  });

  it("setLastActMode is a no-op for plan — lastActMode never becomes 'plan'", () => {
    usePermissionStore.getState().setLastActMode("auto");
    usePermissionStore.getState().setLastActMode("plan");
    expect(usePermissionStore.getState().lastActMode).toBe("auto");
  });

  it("setLastActMode is a no-op for bypass — lastActMode never becomes 'bypass'", () => {
    usePermissionStore.getState().setLastActMode("manual");
    usePermissionStore.getState().setLastActMode("bypass");
    expect(usePermissionStore.getState().lastActMode).toBe("manual");
  });

  it("persists a valid act mode to localStorage, but never persists plan/bypass", () => {
    if (typeof localStorage === "undefined") return;
    usePermissionStore.getState().setLastActMode("auto");
    expect(localStorage.getItem("little-monkey-last-act-mode")).toBe("auto");

    usePermissionStore.getState().setLastActMode("bypass");
    expect(localStorage.getItem("little-monkey-last-act-mode")).toBe("auto");

    usePermissionStore.getState().setLastActMode("plan");
    expect(localStorage.getItem("little-monkey-last-act-mode")).toBe("auto");
  });

  it("restores a previously persisted valid act mode on a fresh module load", async () => {
    if (typeof localStorage === "undefined") return;
    localStorage.setItem("little-monkey-last-act-mode", "manual");
    vi.resetModules();
    const fresh = await import("./permissionStore");
    expect(fresh.usePermissionStore.getState().lastActMode).toBe("manual");
  });

  it("never restores a persisted 'bypass' or 'plan' value (falls back to the default)", async () => {
    if (typeof localStorage === "undefined") return;
    localStorage.setItem("little-monkey-last-act-mode", "bypass");
    vi.resetModules();
    const fresh = await import("./permissionStore");
    expect(fresh.usePermissionStore.getState().lastActMode).toBe("acceptEdits");
  });
});

describe("permissionStore.respond", () => {
  const first: PermissionRequest = { id: "req-1", tool: "write_file", detail: "write a.md" };
  const second: PermissionRequest = { id: "req-2", tool: "edit_file", detail: "edit b.md" };
  // Verbatim from src-tauri/src/team_mode.rs::require_approver. Tauri rejects
  // with the command's bare `Err(String)`, not with an `Error`.
  const ROLE_REFUSAL =
    "Your active team member role cannot respond to permission requests — switch to an Approver or Owner profile, or ask one to respond.";

  beforeEach(() => {
    invokeMock.mockReset();
    invokeMock.mockResolvedValue(undefined);
    usePermissionStore.setState({ pending: first, queue: [first, second], sessionGrants: [], setAsideId: null });
  });

  it("moves on to the next queued request once an answer is accepted", async () => {
    await usePermissionStore.getState().respond(true, true);

    expect(invokeMock).toHaveBeenCalledWith("permission_respond", { id: "req-1", allow: true, remember: true });
    expect(usePermissionStore.getState()).toMatchObject({
      pending: second,
      queue: [second],
      sessionGrants: ["write_file"],
    });
  });

  it("keeps a refused request answerable, and passes the backend's message on", async () => {
    invokeMock.mockRejectedValueOnce(ROLE_REFUSAL);
    await expect(usePermissionStore.getState().respond(true, true)).rejects.toBe(ROLE_REFUSAL);

    // Still at the head of the queue, so the modal, the inbox (which only
    // offers buttons for `queue[0]`) and `respond` all mean the same request.
    expect(usePermissionStore.getState()).toMatchObject({ pending: first, queue: [first, second] });
    // A refused "allow for session" must not be displayed as a grant.
    expect(usePermissionStore.getState().sessionGrants).toEqual([]);

    await usePermissionStore.getState().respond(false, false);
    expect(invokeMock).toHaveBeenLastCalledWith("permission_respond", { id: "req-1", allow: false, remember: false });
    expect(usePermissionStore.getState()).toMatchObject({ pending: second, queue: [second] });
  });

  it("drops a request the backend no longer has, without recording a grant", async () => {
    const gone = "No pending permission request with id req-1";
    invokeMock.mockRejectedValueOnce(gone);
    await expect(usePermissionStore.getState().respond(true, true)).rejects.toBe(gone);

    expect(usePermissionStore.getState()).toMatchObject({ pending: second, queue: [second], sessionGrants: [] });
  });

  it("answers the request that was set aside, then prompts for the one behind it", async () => {
    usePermissionStore.getState().setAside(true);
    expect(selectPermissionPrompting(usePermissionStore.getState())).toBe(false);
    expect(usePermissionStore.getState()).toMatchObject({ pending: first, queue: [first, second] });

    await usePermissionStore.getState().respond(true, false);
    expect(invokeMock).toHaveBeenCalledWith("permission_respond", { id: "req-1", allow: true, remember: false });
    expect(usePermissionStore.getState().pending).toEqual(second);
    expect(selectPermissionPrompting(usePermissionStore.getState())).toBe(true);
  });
});
