import { expect, it } from "vitest";
import type { ChatMessage } from "./llamaClient";
import { branchName, offersPullRequest, suggestText } from "./newPullRequest";
import type { NewPullRequest } from "../store/pullRequestStore";

const work: NewPullRequest = {
  branch: "feat/totals", base: "main", commits: [], changed_files: ["a.ts"], bases: ["main"], template: null,
};
const calling = (name: string) => ({
  messages: [{ role: "assistant", content: "", tool_calls: [{ id: "1", type: "function", function: { name, arguments: "{}" } }] } as ChatMessage],
});

it("is offered on the main branch only by a chat that changed files", () => {
  expect(offersPullRequest(work, undefined)).toBe(true);
  const onMain = { ...work, branch: "main" };
  expect(offersPullRequest(onMain, undefined)).toBe(false);
  expect(offersPullRequest(onMain, calling("read_file"))).toBe(false);
  expect(offersPullRequest(onMain, calling("edit_file"))).toBe(true);
});

it("starts from the commits, the chat or the template of the repository", () => {
  const one = { subject: "Add totals", body: "They were missing." };
  const two = { subject: "Fix rounding", body: "" };
  expect(suggestText({ ...work, commits: [one] }, "Chat")).toEqual({ title: "Add totals", body: "They were missing." });
  expect(suggestText({ ...work, commits: [one, two] }, "Chat")).toEqual({ title: "Chat", body: "- Add totals\n- Fix rounding" });
  expect(suggestText({ ...work, commits: [one, two] }, null).title).toBe("Add totals");
  expect(suggestText(work, null)).toEqual({ title: "", body: "" });
  expect(suggestText({ ...work, commits: [one], template: "## Why" }, null)).toEqual({ title: "Add totals", body: "## Why" });
});

it("makes a branch name of any title", () => {
  expect(branchName("Lägg till summor!")).toBe("lagg-till-summor");
  expect(branchName("  --Fix: a/b.. @{-1}  ")).toBe("fix-a-b-1");
  expect(branchName("合計を追加")).toBe("changes");
  expect(branchName("word ".repeat(40)).length).toBeLessThanOrEqual(50);
  expect(branchName("x".repeat(300))).toHaveLength(50);
});
