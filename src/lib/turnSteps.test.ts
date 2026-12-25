import { describe, expect, it } from "vitest";
import type { RunEventWire } from "./runProtocol";
import { closeSteps, splitAtSteps, withStep, type TurnStep } from "./turnSteps";

const proposed = (id: string, name: string, value: unknown) => ({
  type: "tool_proposed",
  payload: { tool_call_id: id, tool_name: name, arguments: { value, redaction: "applied" }, arguments_sha256: "", mutation: false },
}) as RunEventWire;
const finished = (id: string, outcome: string) => ({
  type: "tool_finished",
  payload: { tool_call_id: id, outcome, output_excerpt: null, output_sha256: null, duration_ms: 1 },
}) as RunEventWire;
const step = (id: string, at: number): TurnStep => ({ id, name: "read_file", args: "{}", at, outcome: "succeeded" });

describe("withStep", () => {
  it("records what ran, where in the reply, and how it went", () => {
    let steps: readonly TurnStep[] = [];
    steps = withStep(steps, proposed("a", "edit_file", { path: "src/a.ts", old_string: "[REDACTED]", new_string: "[REDACTED]" }), 12);
    steps = withStep(steps, finished("a", "failed"), 12);
    expect(steps).toEqual([{ id: "a", name: "edit_file", args: '{"path":"src/a.ts"}', at: 12, outcome: "failed" }]);
  });

  it("keeps neither long arguments nor the runner's notes about left-out ones", () => {
    const [long, noted] = [{ query: "x".repeat(5_000) }, { summary: "arguments omitted", sha256: "00" }]
      .map((value) => withStep([], proposed("a", "web_search", value), 0)[0].args);
    expect(long.length).toBeLessThan(400);
    expect(noted).toBe("{}");
  });

  it("returns the same list for other events", () => {
    const steps = [step("a", 0)];
    expect(withStep(steps, { type: "started", payload: { engine_id: "x" } } as RunEventWire, 0)).toBe(steps);
  });

  it("closes only calls that never finished", () => {
    const open = { ...step("b", 0), outcome: undefined };
    expect(closeSteps([step("a", 0), open]).map(({ outcome }) => outcome)).toEqual(["succeeded", "cancelled"]);
  });
});

describe("splitAtSteps", () => {
  const cut = (content: string, steps: TurnStep[]) =>
    splitAtSteps(content, steps).map((part) => [part.text, part.steps.map(({ id }) => id).join("")]);

  it("cuts a reply where the tools ran", () => {
    expect(cut("Looking.Fixed it.", [step("a", 0), step("b", 8), step("c", 8)])).toEqual([
      ["", "a"], ["Looking.", "bc"], ["Fixed it.", ""],
    ]);
  });

  it("keeps calls together when only blank space separates them", () => {
    expect(cut("One.\n\nTwo.", [step("a", 4), step("b", 6)])).toEqual([["One.", "ab"], ["Two.", ""]]);
  });

  it("copes with a reply that was replaced by a shorter text", () => {
    expect(cut("Short.", [step("a", 90), step("b", 95)])).toEqual([["Short.", "ab"]]);
  });

  it("leaves a reply without tools whole", () => {
    expect(cut("Hi.", [])).toEqual([["Hi.", ""]]);
    expect(cut("", [])).toEqual([["", ""]]);
  });
});
