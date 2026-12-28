import { beforeEach, describe, expect, it, vi } from "vitest";

const calls = vi.hoisted(() => ({ save: vi.fn(), invoke: vi.fn(), writeFile: vi.fn(), writeTextFile: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: calls.invoke }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: calls.save }));
vi.mock("@tauri-apps/plugin-fs", () => ({ writeFile: calls.writeFile, writeTextFile: calls.writeTextFile }));

import { fileFormats, fileName, saveArtifact } from "./artifactFiles";

beforeEach(() => vi.resetAllMocks());

describe("the files an artifact can become", () => {
  it.each([
    ["markdown", "markdown", ["md", "docx", "pdf"]],
    ["table", "csv", ["csv", "xlsx"]],
    ["table", "tsv", ["tsv"]],
    ["react", "tsx", ["tsx"]],
    ["code", "python", ["py"]],
    ["code", "zig", ["zig"]],
    ["code", "some/thing", ["txt"]],
  ] as const)("%s in %s", (kind, lang, extensions) => {
    expect(fileFormats({ kind, lang }).map((format) => format.extension)).toEqual(extensions);
  });

  it("makes a name every system takes", () => {
    expect(fileName('Sales: "Q3" / Europe?')).toBe("Sales-Q3-Europe");
    expect(fileName("売上 2026")).toBe("売上-2026");
    expect(fileName("../..")).toBe("artifact");
  });
});

describe("saving", () => {
  const plan = { title: "The plan", content: "# The plan" };
  const [markdown, word] = fileFormats({ kind: "markdown", lang: "markdown" });

  it("writes the text as it is", async () => {
    calls.save.mockResolvedValue("/home/a/plan.md");
    expect(await saveArtifact(plan, markdown)).toBe(true);
    expect(calls.save.mock.calls[0][0].defaultPath).toBe("The-plan.md");
    expect(calls.writeTextFile).toHaveBeenCalledWith("/home/a/plan.md", "# The plan");
    expect(calls.invoke).not.toHaveBeenCalled();
  });

  it("lets the app make a Word file", async () => {
    calls.save.mockResolvedValue("/home/a/plan.docx");
    calls.invoke.mockResolvedValue(new Uint8Array([80, 75]).buffer);
    await saveArtifact(plan, word);
    expect(calls.invoke).toHaveBeenCalledWith("document_from_text", { format: "docx", text: "# The plan" });
    expect(calls.writeFile).toHaveBeenCalledWith("/home/a/plan.docx", new Uint8Array([80, 75]));
  });

  it("does nothing when the person cancels", async () => {
    calls.save.mockResolvedValue(null);
    expect(await saveArtifact(plan, word)).toBe(false);
    expect(calls.invoke).not.toHaveBeenCalled();
  });
});
