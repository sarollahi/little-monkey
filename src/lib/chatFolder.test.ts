import { beforeEach, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async (original) => ({ ...(await original<object>()), invoke }));

import { lookInFolder } from "./chatFolder";

const box = { computer: "ssh:box", label: "The box", path: "~/project" };

beforeEach(() => {
  invoke.mockReset().mockResolvedValue("answer");
});

it("asks this computer the way it always did", async () => {
  await lookInFolder(null, "tool_list_dir", ".");
  await lookInFolder(null, "git_review", "branch");
  await lookInFolder(null, "git_changed_files");
  expect(invoke.mock.calls).toEqual([
    ["tool_list_dir", { path: "." }],
    ["git_review", { mode: "branch" }],
    ["git_changed_files", undefined],
  ]);
});

it("asks the other computer for the same", async () => {
  expect(await lookInFolder(box, "git_file_diff", "a.ts")).toBe("answer");
  expect(invoke).toHaveBeenCalledWith("remote_folder_look", { view: "diff", computer: "ssh:box", path: "~/project", of: "a.ts" });
});

it("opens few connections at once, and goes on after one that failed", async () => {
  const pending: { resolve: (value: string) => void; reject: (reason: string) => void }[] = [];
  invoke.mockImplementation(() => new Promise((resolve, reject) => pending.push({ resolve, reject })));
  const looks = Array.from({ length: 5 }, (_, i) => lookInFolder<string>(box, "tool_read_file", `${i}`).catch((reason) => reason));
  await vi.waitFor(() => expect(pending).toHaveLength(3));
  pending[0].reject("refused");
  await vi.waitFor(() => expect(pending).toHaveLength(4));
  pending[1].resolve("1");
  await vi.waitFor(() => expect(pending).toHaveLength(5));
  for (const { resolve } of pending.slice(2)) resolve("later");
  expect(await Promise.all(looks)).toEqual(["refused", "1", "later", "later", "later"]);
  expect(await Promise.race([lookInFolder(box, "tool_list_dir", "."), Promise.resolve("waits")])).toBe("waits");
  expect(pending).toHaveLength(6);
  pending[5].resolve("done");
});
