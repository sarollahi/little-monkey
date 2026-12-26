import { describe, expect, it } from 'vitest';

import {
  COMPACTION_MARKER_PREFIX,
  applyContextCompaction,
  estimateHistoryTokens,
  isCompactionMarker,
  isContextOverflowError,
  renderForSummary,
  shouldTrim,
} from './contextTrimmer';
import type { ChatMessage } from './llamaClient';

function userMsg(text: string): ChatMessage {
  return { role: 'user', content: text };
}

function assistantMsg(text: string): ChatMessage {
  return { role: 'assistant', content: text };
}

/** A multi-turn history whose token estimate is comfortably non-zero. */
function sampleHistory(): ChatMessage[] {
  return [
    userMsg('a'.repeat(400)),
    assistantMsg('b'.repeat(400)),
    userMsg('c'.repeat(400)),
    assistantMsg('d'.repeat(400)),
    userMsg('e'.repeat(400)),
    assistantMsg('f'.repeat(400)),
  ];
}

describe('estimateHistoryTokens', () => {
  it('estimates ~1 token per 4 chars of string content', () => {
    expect(estimateHistoryTokens([userMsg('x'.repeat(400))])).toBe(100);
  });

  it('counts image parts with a flat estimate', () => {
    const withImage: ChatMessage = {
      role: 'user',
      content: [
        { type: 'text', text: 'x'.repeat(40) },
        { type: 'image_url', image_url: { url: 'data:image/png;base64,AAAA' } },
      ],
    };
    expect(estimateHistoryTokens([withImage])).toBe(10 + 500);
  });
});

it('counts the arguments of tool calls', () => {
  const call: ChatMessage = {
    role: 'assistant',
    content: '',
    tool_calls: [{ id: '1', type: 'function', function: { name: 'edit', arguments: 'x'.repeat(396) } }],
  };
  expect(estimateHistoryTokens([call])).toBe(100);
});

it('tells a context overflow from other failures', () => {
  expect(isContextOverflowError('HTTP 400: {"code":"context_length_exceeded"}')).toBe(true);
  expect(isContextOverflowError('the request exceeds the available context size')).toBe(true);
  expect(isContextOverflowError('prompt with 9000 tokens is too long')).toBe(true);
  expect(isContextOverflowError("the request exceeds this model's context")).toBe(true);
  expect(isContextOverflowError('HTTP 401: invalid key')).toBe(false);
  expect(isContextOverflowError('fetch failed')).toBe(false);
});

describe('shouldTrim', () => {
  it('never trims with an unknown context limit', () => {
    expect(shouldTrim(sampleHistory(), null, 50)).toBe(false);
    expect(shouldTrim(sampleHistory(), 0, 50)).toBe(false);
  });

  it('trims once the estimate crosses the threshold percent', () => {
    const history = sampleHistory(); // ~600 estimated tokens
    expect(shouldTrim(history, 1000, 50)).toBe(true);
    expect(shouldTrim(history, 10000, 50)).toBe(false);
  });
});

describe('applyContextCompaction', () => {
  const failingSummary = () => Promise.reject(new Error('should not be called'));

  it('does nothing with fewer than two user turns', async () => {
    const history = [userMsg('only turn'), assistantMsg('reply')];
    const result = await applyContextCompaction(history, {
      strategy: 'trim',
      contextLimit: 10,
      thresholdPercent: 1,
      sendForSummary: failingSummary,
    });
    expect(result.changed).toBe(false);
    expect(result.messages).toBe(history);
  });

  /** One user request followed by `rounds` finished tool exchanges. */
  function longTurn(rounds: number): ChatMessage[] {
    return [userMsg('THE TASK'), ...Array.from({ length: rounds }, (_, index): ChatMessage[] => [
      {
        role: 'assistant',
        content: '',
        tool_calls: ['a', 'b'].map((side) => ({
          id: `${index}-${side}`, type: 'function' as const, function: { name: 'read_file', arguments: '{"path":"x"}' },
        })),
      },
      { role: 'tool', tool_call_id: `${index}-a`, content: 'r'.repeat(400) },
      { role: 'tool', tool_call_id: `${index}-b`, content: `result ${index}` },
    ]).flat()];
  }

  function expectPairedToolCalls(messages: ChatMessage[]) {
    const open = new Set<string>();
    for (const message of messages) {
      if (message.role === 'tool') expect(open.delete(message.tool_call_id!)).toBe(true);
      else expect(open.size).toBe(0);
      for (const call of message.tool_calls ?? []) open.add(call.id);
    }
    expect(open.size).toBe(0);
  }

  it.each([200, 600, 1200])('compacts inside one long turn without splitting an exchange (limit %i)', async (contextLimit) => {
    const history = longTurn(12);
    const result = await applyContextCompaction(history, {
      strategy: 'trim', contextLimit, thresholdPercent: 85, sendForSummary: failingSummary,
    });
    expect(result.changed).toBe(true);
    expect(isCompactionMarker(result.messages[0])).toBe(true);
    // The very object, not a copy: the loop recognises its own request by it.
    expect(result.messages[1]).toBe(history[0]);
    expect(result.messages[result.messages.length - 1].content).toBe('result 11');
    expectPairedToolCalls(result.messages);
  });

  it('leaves a turn alone while its only exchange is the latest one', async () => {
    const history = longTurn(1);
    const result = await applyContextCompaction(history, {
      strategy: 'trim', contextLimit: 10, thresholdPercent: 85, sendForSummary: failingSummary,
    });
    expect(result).toEqual({ messages: history, changed: false });
  });

  it('folds an earlier summary into the next one instead of stacking them', async () => {
    const options = { strategy: 'summarize' as const, contextLimit: 600, thresholdPercent: 85 };
    const first = await applyContextCompaction(longTurn(12), { ...options, sendForSummary: async () => 'FIRST' });
    let source: ChatMessage[] = [];
    const second = await applyContextCompaction([...first.messages, ...longTurn(12).slice(1)], {
      ...options,
      sendForSummary: async (dropped) => { source = dropped; return 'SECOND'; },
    });
    expect(second.messages.filter(isCompactionMarker)).toHaveLength(1);
    expect(second.messages[0].content).toContain('SECOND');
    expect(renderForSummary(source)).toContain('FIRST');
  });

  it('trims the oldest turns and inserts a visible marker', async () => {
    const history = sampleHistory();
    const result = await applyContextCompaction(history, {
      strategy: 'trim',
      contextLimit: 700,
      thresholdPercent: 85,
      sendForSummary: failingSummary,
    });
    expect(result.changed).toBe(true);
    expect(result.messages.length).toBeLessThan(history.length);
    const marker = result.messages.find(isCompactionMarker);
    expect(marker).toBeDefined();
    expect(marker!.content).toContain(COMPACTION_MARKER_PREFIX);
    // The most recent messages must survive.
    expect(result.messages[result.messages.length - 1]).toBe(history[history.length - 1]);
  });

  it('compacts completed exchanges within one turn while preserving its task and recent pairs', async () => {
    const task = userMsg('Fix the failing tests');
    const history: ChatMessage[] = [task];
    for (let i = 0; i < 8; i++) {
      history.push({ role: 'assistant', content: '', tool_calls: [{
        id: `c${i}`, type: 'function', function: { name: 'read_file', arguments: '{}'},
      }] });
      history.push({ role: 'tool', tool_call_id: `c${i}`, content: 'x'.repeat(800) });
    }
    const result = await applyContextCompaction(history, {
      strategy: 'summarize', contextLimit: 1000, thresholdPercent: 80,
      sendForSummary: async () => 'Read files and found the bug. No edits yet.',
    });
    expect(result.changed).toBe(true);
    // After the summary: some chat templates accept system messages only at the start.
    expect(result.messages[1]).toBe(task);
    expect(result.messages[result.messages.length - 1]).toBe(history[history.length - 1]);
    const calls = new Set(result.messages.flatMap(m => (m.tool_calls ?? []).map(c => c.id)));
    for (const message of result.messages) {
      if (message.role === 'tool') expect(calls.has(message.tool_call_id!)).toBe(true);
    }
  });

  it('never cuts inside a batch with an unresolved tool call', async () => {
    const history: ChatMessage[] = [userMsg('task'), {
      role: 'assistant', content: '', tool_calls: [
        { id: 'a', type: 'function', function: { name: 'read_file', arguments: '{}' } },
        { id: 'b', type: 'function', function: { name: 'read_file', arguments: '{}' } },
      ],
    }, { role: 'tool', tool_call_id: 'a', content: 'x'.repeat(5000) }];
    const result = await applyContextCompaction(history, {
      strategy: 'trim', contextLimit: 100, thresholdPercent: 50, sendForSummary: failingSummary,
    });
    expect(result.changed).toBe(false);
  });

  it('bounds the whole summary request including tool arguments', () => {
    const messages: ChatMessage[] = Array.from({ length: 100 }, () => ({
      role: 'assistant', content: 'x'.repeat(5000), tool_calls: [{
        id: 'a', type: 'function', function: { name: 'write_file', arguments: 'x'.repeat(5000) },
      }],
    }));
    expect(renderForSummary(messages).length).toBeLessThanOrEqual(16000);
  });

  it('keeps an earlier summary and the newest messages when a summary request is cut short', () => {
    const rendered = renderForSummary([
      { role: 'system', content: `${COMPACTION_MARKER_PREFIX} ${'x'.repeat(5900)} EARLIER SUMMARY` },
      ...Array.from({ length: 100 }, (_, index) => assistantMsg(`message ${index} ${'x'.repeat(1000)}`)),
    ]);
    expect(rendered.length).toBeLessThanOrEqual(16000);
    expect(rendered).toContain('EARLIER SUMMARY');
    expect(rendered).toContain('message 99 ');
    expect(rendered).not.toContain('message 0 ');
  });

  it('counts tool arguments in the context budget', () => {
    expect(estimateHistoryTokens([{ role: 'assistant', content: '', tool_calls: [{
      id: 'large', type: 'function', function: { name: 'write_file', arguments: 'x'.repeat(4000) },
    }] }])).toBeGreaterThanOrEqual(1000);
  });

  it('uses the model summary for the summarize strategy', async () => {
    const history = sampleHistory();
    const result = await applyContextCompaction(history, {
      strategy: 'summarize',
      contextLimit: 700,
      thresholdPercent: 85,
      sendForSummary: async () => 'the earlier chat set up variables a-d',
    });
    expect(result.changed).toBe(true);
    const marker = result.messages.find(isCompactionMarker);
    expect(marker!.content).toContain('the earlier chat set up variables a-d');
  });

  it('falls back to a plain trim marker when summarization fails', async () => {
    const history = sampleHistory();
    const result = await applyContextCompaction(history, {
      strategy: 'summarize',
      contextLimit: 700,
      thresholdPercent: 85,
      sendForSummary: () => Promise.reject(new Error('provider down')),
    });
    expect(result.changed).toBe(true);
    const marker = result.messages.find(isCompactionMarker);
    expect(marker!.content).toContain('summarization failed');
  });

  it('drops or summarizes a synthetic notice (e.g. [Verify]/[Checkpoint]) sitting mid-history exactly like any other message', async () => {
    // `applyContextCompaction` never special-cases notice prefixes — it cuts
    // by user-turn boundaries over the raw message array, so a `[Verify]`
    // (or `[Checkpoint]`/`[Memory]`) system notice inside the oldest run of
    // turns is dropped/summarized right along with everything else in that
    // span. This is what makes verify notices interact safely with
    // compaction without any dedicated handling in contextTrimmer.ts.
    const verifyNotice: ChatMessage = { role: 'system', content: `[Verify]${JSON.stringify({ label: 'Lint', kind: 'lint', ok: false, code: 1, output: 'e'.repeat(400), durationMs: 10 })}` };
    const history = [
      userMsg('a'.repeat(400)),
      assistantMsg('b'.repeat(400)),
      verifyNotice,
      userMsg('c'.repeat(400)),
      assistantMsg('d'.repeat(400)),
      userMsg('e'.repeat(400)),
      assistantMsg('f'.repeat(400)),
    ];

    const trimmed = await applyContextCompaction(history, {
      strategy: 'trim',
      contextLimit: 700,
      thresholdPercent: 85,
      sendForSummary: failingSummary,
    });
    expect(trimmed.changed).toBe(true);
    expect(trimmed.messages).not.toContain(verifyNotice);

    const summarized = await applyContextCompaction(history, {
      strategy: 'summarize',
      contextLimit: 700,
      thresholdPercent: 85,
      sendForSummary: async (dropped) => {
        expect(dropped).toContain(verifyNotice);
        return 'summary covering the verify notice';
      },
    });
    expect(summarized.changed).toBe(true);
    expect(summarized.messages).not.toContain(verifyNotice);
    const marker = summarized.messages.find(isCompactionMarker);
    expect(marker!.content).toContain('summary covering the verify notice');
  });

  it('preserves a leading system prefix', async () => {
    const system: ChatMessage = { role: 'system', content: 'pinned' };
    const history = [system, ...sampleHistory()];
    const result = await applyContextCompaction(history, {
      strategy: 'trim',
      contextLimit: 700,
      thresholdPercent: 85,
      sendForSummary: failingSummary,
    });
    expect(result.changed).toBe(true);
    expect(result.messages[0]).toBe(system);
  });
});
