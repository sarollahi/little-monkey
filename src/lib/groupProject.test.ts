import { describe, expect, it } from "vitest";

import type { SessionGroup } from "../store/sessionStore";
import {
  asGroupProject,
  EMPTY_PROJECT,
  groupInstructions,
  MAX_GROUP_INSTRUCTIONS,
  withGroupKnowledge,
} from "./groupProject";
import { composeSystemPrompt } from "./systemPrompt";

const shop: SessionGroup = {
  id: "shop",
  name: "Web shop",
  kind: "folder",
  createdAt: 1,
  project: { instructions: "Prices are in cents.", workspacePath: "/work/shop", stackIds: ["docs", "api"] },
};

describe("asGroupProject", () => {
  it("is nothing when nothing was set", () => {
    expect(asGroupProject(undefined)).toBeUndefined();
    expect(asGroupProject("text")).toBeUndefined();
    expect(asGroupProject({ ...EMPTY_PROJECT, instructions: "  \n" })).toBeUndefined();
  });

  it("keeps only what can be used", () => {
    expect(
      asGroupProject({ instructions: " Be brief. ", workspacePath: 7, stackIds: ["a", "", 3, "a"], tools: ["run_shell"] }),
    ).toEqual({ instructions: "Be brief.", workspacePath: null, stackIds: ["a"] });
    expect(asGroupProject({ instructions: "x".repeat(MAX_GROUP_INSTRUCTIONS + 5) })?.instructions).toHaveLength(
      MAX_GROUP_INSTRUCTIONS,
    );
  });
});

describe("group instructions", () => {
  it("apply to the chats of the group only", () => {
    expect(groupInstructions([shop], { groupId: "shop" })).toEqual({
      group: "Web shop",
      instructions: "Prices are in cents.",
    });
    expect(groupInstructions([shop], { groupId: null })).toBeNull();
    expect(groupInstructions([shop], { groupId: "gone" })).toBeNull();
    expect(groupInstructions([{ ...shop, project: undefined }], { groupId: "shop" })).toBeNull();
  });

  it("come before what was chosen for the chat itself", () => {
    const prompt = composeSystemPrompt(
      "Base.",
      { name: "Pirate", content: "Arr." },
      "concise",
      groupInstructions([shop], { groupId: "shop" }),
    );
    const places = ["Base.", "Prices are in cents.", "## Answer style", "## Active persona"].map((part) => prompt.indexOf(part));
    expect(places).toEqual([...places].sort((a, b) => a - b));
    expect(places).not.toContain(-1);
    expect(composeSystemPrompt("Base.", null, null, null)).toBe("Base.");
  });
});

it("adds a group's knowledge to a chat's own", () => {
  expect(withGroupKnowledge(["api", "mine"], shop)).toEqual(["api", "mine", "docs"]);
  const own = ["mine"];
  expect(withGroupKnowledge(own, undefined)).toBe(own);
});
