// @vitest-environment jsdom
import { readdirSync, readFileSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const native = vi.hoisted(() => ({ inApp: true, confirm: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => native.inApp }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ confirm: native.confirm }));

import { confirmAction } from "./confirmAction";

describe("confirmAction", () => {
  beforeEach(() => {
    native.inApp = true;
    native.confirm.mockReset();
  });
  afterEach(() => vi.restoreAllMocks());

  it("asks with the app's own dialog and returns the answer", async () => {
    // What the dialog plugin puts in place of the browser's function.
    const replaced = vi.spyOn(window, "confirm").mockImplementation((() => Promise.reject(new Error("no such command"))) as never);
    native.confirm.mockResolvedValueOnce(false).mockResolvedValueOnce(true);

    await expect(confirmAction("Delete it?")).resolves.toBe(false);
    await expect(confirmAction("Delete it?")).resolves.toBe(true);

    expect(native.confirm).toHaveBeenCalledWith("Delete it?", { title: "Little Monkey", kind: "warning" });
    expect(replaced).not.toHaveBeenCalled();
  });

  it("takes a dialog that cannot be shown for a no", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    native.confirm.mockRejectedValue(new Error("not allowed"));
    await expect(confirmAction("Delete it?")).resolves.toBe(false);
  });

  it("uses the browser's own question outside the app", async () => {
    native.inApp = false;
    vi.spyOn(window, "confirm").mockReturnValue(true);
    await expect(confirmAction("Delete it?")).resolves.toBe(true);
    expect(native.confirm).not.toHaveBeenCalled();
  });
});

describe("questions in the app", () => {
  it("never go through window.confirm, which answers yes in the desktop app", () => {
    const src = resolve(process.cwd(), "src");
    const offenders = readdirSync(src, { recursive: true, withFileTypes: true })
      .filter((entry) => entry.isFile() && /\.tsx?$/.test(entry.name) && !/\.test\.tsx?$/.test(entry.name))
      .map((entry) => join(entry.parentPath, entry.name))
      .filter((file) => !file.endsWith(join("lib", "confirmAction.ts")))
      .filter((file) => /\b(?:window|globalThis)\s*\.\s*confirm\s*\(/.test(readFileSync(file, "utf8")))
      .map((file) => relative(src, file));

    expect(offenders).toEqual([]);
  });
});
