import { beforeEach, describe, expect, it, vi } from "vitest";

const model = vi.hoisted(() => ({ attemptStream: vi.fn() }));
vi.mock("./turnEngine", async (original) => ({ ...(await original<object>()), attemptStream: model.attemptStream }));
vi.mock("./targetRouting", async (original) => ({
  ...(await original<object>()),
  resolveTarget: async () => ({ kind: "ollama", baseUrl: "http://localhost", model: "m" }),
}));

import { useModelStore } from "../store/modelStore";
import { useUsageStore } from "../store/usageStore";
import { batches, readFindings, reviewDiff, type Finding } from "./diffReview";

const numbered = (count: number) => Array.from({ length: count }, (_, i) => `line ${i + 1}`);
const file = (path: string, count = 40) => {
  const old = numbered(count);
  return { path, old: old.join("\n"), new: [...old.slice(0, 19), "changed", ...old.slice(20)].join("\n") };
};
const reply = (findings: unknown) => ({ content: JSON.stringify({ findings }), toolCalls: [], streamError: null, contentStarted: true });
const sent = (call: number) => model.attemptStream.mock.calls[call][1][1].content as string;

async function run(files = [file("src/a.ts")], signal = new AbortController().signal) {
  const findings: Finding[] = [];
  const parts: string[] = [];
  const skipped = await reviewDiff(files, signal, {
    onPart: (part, of) => parts.push(`${part}/${of}`),
    onFindings: (found) => findings.push(...found),
  });
  return { findings, parts, skipped };
}

beforeEach(() => {
  model.attemptStream.mockReset().mockResolvedValue(reply([]));
  useUsageStore.setState({ contextLimit: null });
  useModelStore.setState({ activeProvider: "ollama", activeOllamaModel: "m" });
});

describe("reviewing changes", () => {
  it("sends the changed lines with marks and a little around them", async () => {
    model.attemptStream.mockResolvedValue(reply([{ path: "src/a.ts", line: "+20", problem: " Breaks. " }]));
    expect(await run()).toEqual({
      findings: [{ path: "src/a.ts", side: "new", line: 20, code: "changed", text: "Breaks." }], parts: ["1/1"], skipped: [],
    });
    expect(sent(0)).toContain("FILE src/a.ts\n=12| line 12\n");
    expect(sent(0)).toContain("=19| line 19\n-20| line 20\n+20| changed\n=21| line 21\n");
    expect(sent(0)).not.toContain("line 11\n");
    expect(sent(0)).not.toContain("line 29");
  });

  it("splits what does not fit and says what it left out", async () => {
    useUsageStore.setState({ contextLimit: 1 });
    const files = Array.from({ length: 200 }, (_, i) => file(`src/${i}.ts`));
    const { parts, skipped } = await run(files);
    expect(parts[parts.length - 1]).toBe("12/12");
    expect(model.attemptStream).toHaveBeenCalledTimes(12);
    const reviewed = files.filter(({ path }) => model.attemptStream.mock.calls.some((_, call) => sent(call).includes(`FILE ${path}\n`)));
    expect(reviewed.length + skipped.length).toBe(200);
    for (let call = 0; call < 12; call += 1) expect(sent(call).length).toBeLessThan(4_000);
  });

  it("cuts one large file without losing a line", () => {
    const large = { path: "big.ts", old: "", new: numbered(2_000).join("\n") };
    const parts = batches([large], 3_000);
    expect(parts.length).toBeGreaterThan(5);
    expect(parts.flat().map(({ line }) => line.text)).toEqual(numbered(2_000));
  });

  it("stops and fails visibly", async () => {
    model.attemptStream.mockResolvedValue({ ...reply([]), streamError: "Out of credit" });
    await expect(run()).rejects.toThrow("Out of credit");
    model.attemptStream.mockResolvedValue({ ...reply([]), content: "Looks good to me!" });
    await expect(run()).rejects.toThrow("not a list of findings");

    const abort = new AbortController();
    model.attemptStream.mockReset().mockImplementation(async () => { abort.abort(); return reply([{ path: "src/a.ts", line: "+20", problem: "Late" }]); });
    expect((await run([file("src/a.ts")], abort.signal)).findings).toEqual([]);
  });
});

describe("readFindings", () => {
  const [batch] = batches([file("src/a.ts")], 30_000);
  const read = (entry: unknown) => readFindings(`Sure!\n\`\`\`json\n${JSON.stringify({ findings: [entry] })}\n\`\`\``, batch);
  it.each([
    ["an added line", { path: "src/a.ts", line: "+20", problem: "x" }, ["new", 20]],
    ["a removed line", { path: "src/a.ts", line: "-20", problem: "x" }, ["old", 20]],
    ["a line without its sign", { path: "src/a.ts", line: 20, problem: "x" }, ["new", 20]],
    ["a line that is not there", { path: "src/a.ts", line: "+99", problem: "x" }, null],
    ["a file that is not there", { path: "src/b.ts", line: "+20", problem: "x" }, null],
    ["no problem", { path: "src/a.ts", line: "+20", problem: " " }, null],
    ["nothing", null, null],
  ])("handles %s", (_, entry, place) => {
    expect(read(entry)?.map(({ side, line }) => [side, line])).toEqual(place ? [place] : []);
  });
  it("tells an empty list from no list", () => {
    expect(readFindings('{"findings":[]}', batch)).toEqual([]);
    expect([readFindings("fine", batch), readFindings("{}", batch), readFindings("{oops}", batch)]).toEqual([null, null, null]);
  });
});
