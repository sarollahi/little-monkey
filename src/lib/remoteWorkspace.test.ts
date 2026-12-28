import { describe, expect, it } from "vitest";

import { asRemoteWorkspace } from "./remoteWorkspace";
import { buildSystemPrompt } from "./systemPrompt";

describe("a chat on another computer", () => {
  it("keeps only a complete stored folder", () => {
    const folder = { computer: "wsl:Ubuntu", label: "Ubuntu (WSL)", path: "/home/me/app" };
    expect(asRemoteWorkspace({ ...folder, extra: 1 })).toEqual(folder);
    for (const damaged of [null, undefined, "x", {}, { ...folder, path: 3 }]) {
      expect(asRemoteWorkspace(damaged)).toBeNull();
    }
  });

  it("does not tell the model that no folder is open", () => {
    expect(buildSystemPrompt([], "Linux")).toContain("No workspace folder is open yet");
    expect(buildSystemPrompt([], "Linux", { remote: true })).not.toContain("No workspace folder is open yet");
  });
});
