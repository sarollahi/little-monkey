import { describe, expect, it } from "vitest";

import { toolResultOutcome } from "./toolOutcome";

describe("toolResultOutcome", () => {
  it("tells a refusal from a failure by the error text", () => {
    expect(toolResultOutcome(JSON.stringify({ error: "Permission denied by the user" }), false)).toBe("denied");
    expect(toolResultOutcome(JSON.stringify({ error: "No such file" }), false)).toBe("failed");
  });

  it("reads the message of an error sent as an object, as MCP servers do", () => {
    const refused = { error: { code: 403, message: "Insufficient permission for this repository" } };
    expect(toolResultOutcome(JSON.stringify(refused), false)).toBe("denied");
    const failed = { error: { code: 404, message: "Not found" } };
    expect(toolResultOutcome(JSON.stringify(failed), false)).toBe("failed");
  });

  it("treats plain text and error-free JSON as success, and cancellation first", () => {
    expect(toolResultOutcome("done", false)).toBe("succeeded");
    expect(toolResultOutcome(JSON.stringify({ ok: true }), false)).toBe("succeeded");
    expect(toolResultOutcome(JSON.stringify({ error: "x" }), true)).toBe("cancelled");
  });
});
