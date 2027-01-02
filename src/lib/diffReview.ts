/**
 * Has the chat's model look for bugs in the changes shown in the review panel.
 *
 * Every line goes to the model with a mark it has to cite, and a finding that
 * cites no line of the diff is dropped: the panel can only show it next to one,
 * and a made-up place is a sign of a made-up problem.
 */
import { computeDiff, type DiffLine } from "../components/Workspace/DiffViewer";
import { anchorOf, type DiffComment } from "../store/diffCommentStore";
import { useUsageHistoryStore } from "../store/usageHistoryStore";
import { chatEffort } from "./sessionModel";
import { contextLimitFor, resolveTarget } from "./targetRouting";
import { attemptStream, describeUsageTarget } from "./turnEngine";
import { wrapUntrustedContent } from "./untrustedContent";

export interface ReviewedFile {
  path: string;
  old: string;
  new: string;
}

export type Finding = Pick<DiffComment, "path" | "side" | "line" | "code" | "text">;

const CONTEXT_LINES = 8;
const MAX_LINE_CHARS = 400;
const DEFAULT_BATCH_CHARS = 30_000;
/** Half the context window, at a cautious three characters per token. */
const batchChars = (contextLimit: number | null) =>
  contextLimit ? Math.min(60_000, Math.max(3_000, Math.floor(contextLimit * 1.5))) : DEFAULT_BATCH_CHARS;
const MAX_BATCHES = 12;
const MAX_FINDING_CHARS = 1_000;

const INSTRUCTIONS = [
  "You review code changes. Find real defects the changes bring in: bugs, crashes, security holes, lost data, wrong edge cases, broken callers. Do not report style, naming, missing comments or tests, or anything you are not sure about.",
  "Each line of the diff starts with its mark: +12 is line 12 after the change and was added, -12 is line 12 before the change and was removed, =12 is an unchanged line 12.",
  'Reply with one JSON object and nothing else: {"findings":[{"path":"src/a.ts","line":"+12","problem":"what goes wrong, and when"}]}',
  "Copy path and mark exactly from the diff, and cite the line to fix. Use one or two sentences per problem. An empty list is a good answer when the changes are fine.",
].join("\n");

/** A line as the model sees it, and what its mark stands for. */
interface MarkedLine {
  path: string;
  mark: string;
  line: DiffLine;
}

const SIGNS = { added: "+", removed: "-", unchanged: "=" } as const;

function markedLines({ path, old, new: current }: ReviewedFile): MarkedLine[] {
  const lines = computeDiff(old, current);
  const shown = new Set<number>();
  lines.forEach((line, index) => {
    if (line.type === "unchanged") return;
    for (let near = index - CONTEXT_LINES; near <= index + CONTEXT_LINES; near += 1) shown.add(near);
  });
  return lines.flatMap((line, index) =>
    shown.has(index) ? [{ path, line, mark: `${SIGNS[line.type]}${anchorOf(line).line}` }] : []);
}

const written = ({ mark, line }: MarkedLine) => `${mark}| ${line.text.slice(0, MAX_LINE_CHARS)}\n`;

/** Splits the changes into parts the model can take in one request. */
export function batches(files: readonly ReviewedFile[], limit: number): MarkedLine[][] {
  const result: MarkedLine[][] = [];
  let size = Infinity;
  for (const file of files) {
    const lines = markedLines(file);
    const length = lines.reduce((sum, line) => sum + written(line).length, 0);
    // A file stays whole if it fits at all.
    if (lines.length > 0 && size + length > limit) size = Infinity;
    for (const line of lines) {
      const cost = written(line).length;
      if (size + cost > limit) {
        result.push([]);
        size = 0;
      }
      result[result.length - 1].push(line);
      size += cost;
    }
  }
  return result;
}

function writeBatch(batch: readonly MarkedLine[]): string {
  return batch.map((line, index) => {
    const before = batch[index - 1];
    const heading = line.path === before?.path ? "" : `\nFILE ${line.path}\n`;
    return heading + written(line);
  }).join("");
}

/** The findings in a reply, without those about lines that are not there.
 * Null if the reply is not in the asked form. */
export function readFindings(reply: string, batch: readonly MarkedLine[]): Finding[] | null {
  const json = /\{[\s\S]*\}/.exec(reply)?.[0];
  let parsed: unknown;
  try {
    parsed = JSON.parse(json ?? "");
  } catch {
    return null;
  }
  const findings = (parsed as { findings?: unknown }).findings;
  if (!Array.isArray(findings)) return null;
  return findings.flatMap((entry: { path?: unknown; line?: unknown; problem?: unknown } | null) => {
    if (typeof entry?.problem !== "string" || !entry.problem.trim()) return [];
    const mark = String(entry.line);
    // Some models leave the sign out; the new version is what they mean then.
    const place = batch.find((line) => line.path === entry.path && line.mark === mark)
      ?? batch.find((line) => line.path === entry.path && line.line.type !== "removed" && line.mark.slice(1) === mark);
    return place ? [{ path: place.path, ...anchorOf(place.line), text: entry.problem.trim().slice(0, MAX_FINDING_CHARS) }] : [];
  });
}

export interface ReviewProgress {
  onPart: (part: number, of: number) => void;
  onFindings: (findings: Finding[]) => void;
}

/** Reviews the files part by part. Returns the paths it did not get to. */
export async function reviewDiff(
  files: readonly ReviewedFile[],
  signal: AbortSignal,
  { onPart, onFindings }: ReviewProgress,
  /** The chat next to the changes, whose model reviews them. */
  sessionId?: string,
): Promise<string[]> {
  const target = await resolveTarget(sessionId);
  const all = batches(files, batchChars(contextLimitFor(target)));
  const parts = all.slice(0, MAX_BATCHES);
  for (const [index, batch] of parts.entries()) {
    if (signal.aborted) return [];
    onPart(index + 1, parts.length);
    const reply = await attemptStream(
      target,
      [
        { role: "system", content: INSTRUCTIONS },
        { role: "user", content: wrapUntrustedContent("the diff to review", writeBatch(batch)) },
      ],
      [], signal, chatEffort(sessionId, target), `diff-review:${crypto.randomUUID()}`, undefined, false,
    );
    if (reply.usage) useUsageHistoryStore.getState().recordUsage(describeUsageTarget(target), reply.usage);
    if (signal.aborted) return [];
    if (reply.streamError !== null) throw new Error(reply.streamError);
    const findings = readFindings(reply.content, batch);
    if (findings === null) throw new Error("The model's reply was not a list of findings. Try again, or pick another model.");
    onFindings(findings);
  }
  return [...new Set(all.slice(MAX_BATCHES).flat().map(({ path }) => path))];
}
