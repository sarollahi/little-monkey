/**
 * The tool calls of a turn that ran in the resident runner, as its reply shows
 * them. The runner's events say which tool ran, on what, and how it went; they
 * leave out file contents, shell commands and output, so these do too.
 */
import type { RunEventWire } from "./runProtocol";

export interface TurnStep {
  id: string;
  name: string;
  /** JSON of the short arguments, such as the path. */
  args: string;
  /** How much of the reply had been written when the call was made. */
  at: number;
  /** Absent while the call is running. */
  outcome?: string;
}

const MAX_ARGUMENT_CHARS = 300;

function shortArguments(value: unknown): string {
  if (typeof value !== "object" || value === null) return "{}";
  // The runner's own notes ("arguments omitted…") are not arguments.
  if ("sha256" in value) return "{}";
  return JSON.stringify(Object.fromEntries(
    Object.entries(value)
      .filter((entry): entry is [string, string] => typeof entry[1] === "string" && entry[1] !== "[REDACTED]")
      .map(([key, text]) => [key, text.slice(0, MAX_ARGUMENT_CHARS)]),
  ));
}

/** The steps after one more event. Returns the same array if it changes nothing. */
export function withStep(steps: readonly TurnStep[], event: RunEventWire, written: number): readonly TurnStep[] {
  if (event.type === "tool_proposed") {
    const { tool_call_id: id, tool_name: name, arguments: args } = event.payload;
    return [...steps, { id, name, args: shortArguments(args.value), at: written }];
  }
  if (event.type === "tool_finished") {
    const { tool_call_id: id, outcome } = event.payload;
    return steps.map((step) => (step.id === id ? { ...step, outcome } : step));
  }
  return steps;
}

/** Closes calls that were still running when the turn ended. */
export function closeSteps(steps: readonly TurnStep[]): readonly TurnStep[] {
  return steps.some(({ outcome }) => outcome === undefined)
    ? steps.map((step) => ({ ...step, outcome: step.outcome ?? "cancelled" }))
    : steps;
}

/** A reply cut where tools ran: the text up to there, then those calls. */
export function splitAtSteps(
  content: string,
  steps: readonly TurnStep[],
): { text: string; steps: TurnStep[] }[] {
  const parts: { text: string; steps: TurnStep[] }[] = [];
  let from = 0;
  for (const step of steps) {
    const at = Math.min(step.at, content.length);
    const text = content.slice(from, at);
    const last = parts[parts.length - 1];
    if (last && !text.trim()) last.steps.push(step);
    else parts.push({ text, steps: [step] });
    from = Math.max(from, at);
  }
  const rest = content.slice(from);
  if (rest.trim() || parts.length === 0) parts.push({ text: rest, steps: [] });
  return parts;
}
