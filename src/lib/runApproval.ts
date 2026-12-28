/**
 * The approval that a turn in the background service waits for, read from the
 * events of its run. The turn waits there for a decision in the run's log, and
 * not for the dialog in this window, which knows nothing of it.
 */
import type { RunEventEnvelopeWire } from "./runProtocol";
import type { TurnStep } from "./turnSteps";

export interface RunApproval {
  runId: string;
  requestId: string;
  /** The answer names it, so that a yes is only for what was asked. */
  operationSha256: string;
  expiresAtMs: number;
  tool: string;
  /** JSON of the short arguments, as in `TurnStep`. */
  args: string;
  /** What the runner asks, for a step whose question says nothing secret. */
  question?: string;
  /** A place such as `.env`, where a yes must not cover later steps too. */
  sensitive: boolean;
}

/** Stands in the place of the question for every other step: see
 * `emit_permission_request` in the runner. It only says that nothing is said. */
const NO_QUESTION = "the exact operation is redacted";

/** What a run waits for after one more event. A run asks one thing at a time. */
export function withApproval(
  approval: RunApproval | undefined,
  { run_id: runId, event }: RunEventEnvelopeWire,
  steps: readonly TurnStep[],
): RunApproval | undefined {
  if (event.type === "permission_requested") {
    const { payload } = event;
    return {
      runId,
      requestId: payload.request_id,
      operationSha256: payload.operation_sha256,
      expiresAtMs: payload.expires_at_ms,
      tool: payload.tool_name,
      args: steps.find(({ id }) => id === payload.tool_call_id)?.args ?? "{}",
      question: payload.detail.includes(NO_QUESTION) ? undefined : payload.detail,
      sensitive: payload.risk_level === "high",
    };
  }
  if (event.type === "permission_decided" && event.payload.request_id === approval?.requestId) return undefined;
  return approval;
}

/** The approval while it can still be given. A runner that has died does not
 * write down that its question expired. */
export function stillOpen(approval: RunApproval | undefined): RunApproval | undefined {
  return approval && approval.expiresAtMs > Date.now() ? approval : undefined;
}
