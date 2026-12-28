import { describe, expect, it } from "vitest";
import memory from "../../src-tauri/src/memory.rs?raw";
import { revisionLabel } from "./revisionLabels";

const t = (key: string, vars?: Record<string, string | number>) =>
  key.replace("RevisionLabels.", "") + (vars ? `(${Object.values(vars).join()})` : "");

describe("the labels of recorded changes", () => {
  it("are shown in the reader's language, with what they were about", () => {
    expect(revisionLabel(t, "Saved")).toBe("saved");
    expect(revisionLabel(t, "Saved v12")).toBe("savedVersion(12)");
    expect(revisionLabel(t, "Branched from r3")).toBe("branchedFrom(3)");
    expect(revisionLabel(t, "Edited Code reviewer")).toBe("edited: Code reviewer");
    expect(revisionLabel(t, "Forgotten: likes tea: green")).toBe("forgotten: likes tea: green");
  });

  it("stay as they are when nobody knows them", () => {
    for (const label of ["Before launch", "Note: remember", "constructor", ""]) expect(revisionLabel(t, label)).toBe(label);
  });

  it("know every label the memory store writes", () => {
    const code = memory.slice(0, memory.lastIndexOf("#[cfg(test)]"));
    const written = [
      ...code.matchAll(/label_for\("([^"]+)"/g),
      ...code.matchAll(/save_change\([^;"]*"([^"]+)"\)/g),
      ...code.matchAll(/record(?:_change)?\([^;"]*"([^"]+)"[,)]/g),
      ...code.matchAll(/let action = if \w+ \{ "([^"]+)" \}/g),
      ...code.matchAll(/let action = if \w+ \{ "[^"]+" \} else \{ "([^"]+)" \}/g),
    ].map((match) => match[1]);
    expect(written.length).toBeGreaterThanOrEqual(15);
    for (const label of written) expect(revisionLabel(t, label), label).not.toBe(label);
  });
});
