/**
 * What makes a turn stop before the model has answered: too many rounds, or the
 * same round over and over.
 *
 * The resident runner has the same rules in
 * `src-tauri/src/bin/monkey-cli/turn_limits.rs` — keep the two in step. Its
 * notices reach the chat as ordinary text, and `stoppedEarly` is how the window
 * knows to offer "Continue" under them.
 */

import { textContent, type ChatMessage } from './llamaClient';

/** Rounds of tool calls one turn may take, unless the setting says otherwise. */
export const DEFAULT_MAX_TOOL_ROUNDS = 100;
export const MIN_MAX_TOOL_ROUNDS = 5;
export const MAX_MAX_TOOL_ROUNDS = 500;

const ROUND_LIMIT_PREFIX = 'Stopped after reaching the safety limit of';
const REPEAT_PREFIX = 'Stopped because the model kept repeating the same tool calls';
/** The next two are from the resident runner only: `turn_limits.rs`, which also
 * knows the browser tools that only it has, and `daemon/interrupted_turns.rs`. */
const REPEATED_TEXT_PREFIX = 'Stopped because the model kept writing the same text';
const INTERRUPTED_PREFIX = 'Stopped because the background runner was interrupted';

export function roundLimitMessage(rounds: number): string {
  return `${ROUND_LIMIT_PREFIX} ${rounds} tool-calling iterations without a final answer.`;
}

export const REPEAT_MESSAGE = `${REPEAT_PREFIX} and getting the same results.`;

/** Sent to the model, not the user, once a repetition is noticed. */
export const REPEAT_WARNING =
  '[Little Monkey] You have now made the same tool calls several times and got the same results each time. Repeating them again will not change anything, and this turn will be stopped if you do. Try a different approach, or tell the user what is blocking you.';

/** Whether an assistant message carries the loop's own notice that it stopped
 * without an answer. The notice starts a paragraph: a daemon turn streams it
 * after whatever the model had said by then. */
export function stoppedEarly(text: string): boolean {
  return text
    .split('\n')
    .some((line) => [ROUND_LIMIT_PREFIX, REPEAT_PREFIX, REPEATED_TEXT_PREFIX, INTERRUPTED_PREFIX].some((prefix) => line.startsWith(prefix)));
}

/** Whether the conversation ends in a turn that stopped early. Notices added
 * after the turn (a checkpoint, a warning) do not change that. */
export function canContinue(messages: readonly ChatMessage[]): boolean {
  const spoken = messages.filter((message) => message.role !== 'system');
  const last = spoken[spoken.length - 1];
  return last?.role === 'assistant' && stoppedEarly(textContent(last.content));
}

/** Seconds a resident turn may run. The old fixed 30 minutes went with a limit
 * of 25 rounds, so a higher limit gets proportionally longer — otherwise the
 * clock would silently become the real limit. */
export function turnTimeoutSeconds(maxRounds: number): number {
  return Math.max(30 * 60, Math.ceil(maxRounds * ((30 * 60) / 25)));
}

/** Identical rounds in a row (or identical short cycles) before the model is
 * told, and before the turn is stopped. */
const WARN_AFTER = 3;
const STOP_AFTER = 6;
/** Longest cycle looked for: A, A, A; A, B, A, B; or A, B, C, A, B, C. */
const MAX_PERIOD = 3;

/** Tools for which "same call, same result" means nothing was learned. Any
 * other tool — a background shell's output, a device, an MCP server — may be
 * being polled on purpose, so a round containing one never counts. */
const COMPARABLE_TOOLS = new Set([
  'read_file', 'list_dir', 'glob', 'grep', 'write_file', 'edit_file', 'run_shell', 'search_docs', 'search_chats', 'read_chat', 'remember',
]);

export interface FinishedToolCall {
  name: string;
  arguments: string;
  result: string;
}

/** A shell command that sleeps or watches is waiting for something outside, and
 * an unchanged answer is what waiting looks like. */
function isWaiting(call: FinishedToolCall): boolean {
  if (!COMPARABLE_TOOLS.has(call.name)) return true;
  return call.name === 'run_shell' && /\b(?:sleep|wait|watch|timeout)\b/.test(call.arguments);
}

/** Notices a turn that has stopped getting anywhere. */
export class RepeatGuard {
  private recent: string[] = [];
  private warned = false;

  /** Records one finished round. `warn` is reported once per streak. */
  observe(round: readonly FinishedToolCall[]): 'none' | 'warn' | 'stop' {
    if (round.some(isWaiting)) {
      this.recent = [];
      this.warned = false;
      return 'none';
    }
    this.recent.push(JSON.stringify(round.map((call) => [call.name, call.arguments.trim(), call.result])));
    if (this.recent.length > MAX_PERIOD * STOP_AFTER) this.recent.shift();

    const repeats = Math.max(...Array.from({ length: MAX_PERIOD }, (_, index) => this.repeatsWithPeriod(index + 1)));
    if (repeats >= STOP_AFTER) return 'stop';
    if (repeats < WARN_AFTER) {
      this.warned = false;
      return 'none';
    }
    if (this.warned) return 'none';
    this.warned = true;
    return 'warn';
  }

  /** How many times in a row the last `period` rounds have now happened. */
  private repeatsWithPeriod(period: number): number {
    let matching = 0;
    for (let index = this.recent.length - 1; index >= period; index -= 1) {
      if (this.recent[index] !== this.recent[index - period]) break;
      matching += 1;
    }
    return Math.floor(matching / period) + 1;
  }
}
