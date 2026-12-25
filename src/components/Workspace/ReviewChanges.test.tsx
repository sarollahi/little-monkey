// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const mocks = vi.hoisted(() => ({ sendFirst: vi.fn(), reviewDiff: vi.fn(), invoke: vi.fn() }));
vi.mock("../../lib/messageQueue", async (original) => ({ ...(await original<object>()), sendFirst: mocks.sendFirst }));
vi.mock("../../lib/diffReview", () => ({ reviewDiff: mocks.reviewDiff }));
vi.mock("@tauri-apps/api/core", async (original) => ({ ...(await original<object>()), isTauri: () => true, invoke: mocks.invoke }));
vi.mock("./CriteriaCoverageSection", () => ({ CriteriaCoverageSection: () => null }));

import { useDiffCommentStore } from "../../store/diffCommentStore";
import type { ReviewProgress } from "../../lib/diffReview";
import { ReviewPanel } from "./ReviewPanel";

const finding = { path: "src/a.ts", side: "new" as const, line: 2, code: "2", text: "Breaks the count" };
const button = (name: string) => screen.getByRole("button", { name });

beforeEach(async () => {
  cleanup();
  mocks.sendFirst.mockReset();
  mocks.reviewDiff.mockReset();
  mocks.invoke.mockReset().mockResolvedValue({
    is_repo: true, branch: "b", target: "main", total_added: 1, total_deleted: 1, pr_url: null,
    files: [
      { path: "src/a.ts", old_content: "one\ntwo", new_content: "one\n2", added: 1, deleted: 1, binary: false },
      { path: "logo.png", old_content: "", new_content: "", added: 0, deleted: 0, binary: true },
    ],
  });
  useDiffCommentStore.setState({ comments: [] });
  render(<ReviewPanel />);
  await waitFor(() => expect((button("Review") as HTMLButtonElement).disabled).toBe(false));
});

it("shows findings next to their lines and has one fixed", async () => {
  mocks.reviewDiff.mockImplementation(async (_files, _signal, progress: ReviewProgress) => {
    progress.onFindings([finding]);
    return [];
  });
  fireEvent.click(button("Review"));
  await screen.findByText(/Problems found: 1/);
  expect(mocks.reviewDiff.mock.calls[0][0]).toEqual([{ path: "src/a.ts", old: "one\ntwo", new: "one\n2" }]);
  screen.getByText("Not reviewed: logo.png");
  screen.getByText("Found by the review");

  fireEvent.click(button("Fix"));
  expect(mocks.sendFirst.mock.calls[0][1]).toMatch(/^Please fix this problem[^]*src\/a\.ts:2[^]*Breaks the count$/);
  // "It is not a real problem" must be a possible answer.
  expect(mocks.sendFirst.mock.calls[0][2]).toBe(true);
  expect(screen.queryByText("Breaks the count")).toBeNull();
});

it("replaces old findings on a new review, not the user's comments", async () => {
  const { add } = useDiffCommentStore.getState();
  add({ root: "", by: "review", ...finding });
  add({ root: "", ...finding, text: "Mine" });
  mocks.reviewDiff.mockResolvedValue([]);
  fireEvent.click(button("Review"));
  await screen.findByText(/No problems found/);
  expect(useDiffCommentStore.getState().comments.map(({ text }) => text)).toEqual(["Mine"]);
});

it("can be stopped, and says why it failed", async () => {
  let signal: AbortSignal | undefined;
  mocks.reviewDiff.mockImplementation((_files, given: AbortSignal, progress: ReviewProgress) => {
    signal = given;
    progress.onPart(2, 5);
    return new Promise(() => undefined);
  });
  fireEvent.click(button("Review"));
  await screen.findByText("Reviewing the changes, part 2 of 5…");
  fireEvent.click(button("Stop review"));
  expect(signal?.aborted).toBe(true);

  mocks.reviewDiff.mockRejectedValue(new Error("No model"));
  fireEvent.click(button("Review"));
  await screen.findByText("The review failed: No model");
});
