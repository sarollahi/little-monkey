/**
 * One small question about a chat that nobody is waiting for, such as a
 * suggestion for the next message.
 *
 * It goes to the model that just answered, never to the one selected by now:
 * that could be a cloud model the chat was never sent to. It passes the same
 * privacy checks and cost limit as every call, but gives up instead of asking
 * the user something, and gives way to the chat's next turn.
 */
import { effortForTarget } from "../store/modelStore";
import { useSessionStore } from "../store/sessionStore";
import { useUsageHistoryStore } from "../store/usageHistoryStore";
import { attemptStream, describeUsageTarget, type ResolvedTarget } from "./turnEngine";

const TIMEOUT_MS = 20_000;
const MAX_TOKENS = 512;

/** The reply, or null if there is none to use. Never throws. */
export async function askAside(
  sessionId: string,
  target: ResolvedTarget,
  instructions: string,
  question: string,
): Promise<string | null> {
  if (useSessionStore.getState().runningTurns[sessionId]) return null;
  const abort = new AbortController();
  const timeout = setTimeout(() => abort.abort(), TIMEOUT_MS);
  const unsubscribe = useSessionStore.subscribe((state) => {
    if (state.runningTurns[sessionId]) abort.abort();
  });
  try {
    const reply = await attemptStream(
      target,
      [{ role: "system", content: instructions }, { role: "user", content: question }],
      [], abort.signal, effortForTarget(target), sessionId, undefined, false, MAX_TOKENS, undefined, false,
      { unattended: true },
    );
    if (reply.usage) useUsageHistoryStore.getState().recordUsage(describeUsageTarget(target), reply.usage);
    return abort.signal.aborted || reply.streamError !== null ? null : reply.content;
  } catch (error) {
    // Only a convenience: the chat itself is unaffected.
    console.warn("A side question about the chat failed:", error);
    return null;
  } finally {
    clearTimeout(timeout);
    unsubscribe();
  }
}
