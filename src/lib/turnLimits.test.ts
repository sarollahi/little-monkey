import { describe, expect, it } from 'vitest';
import { REPEAT_MESSAGE, RepeatGuard, canContinue, roundLimitMessage, stoppedEarly, turnTimeoutSeconds } from './turnLimits';

const read = (path: string, result = 'same') => [{ name: 'read_file', arguments: `{"path":"${path}"}`, result }];

describe('RepeatGuard', () => {
  it('warns once about an identical round, then stops the turn', () => {
    const guard = new RepeatGuard();
    expect(Array.from({ length: 6 }, () => guard.observe(read('a')))).toEqual([
      'none', 'none', 'warn', 'none', 'none', 'stop',
    ]);
  });

  it('recognises a short cycle', () => {
    const guard = new RepeatGuard();
    const seen = Array.from({ length: 18 }, (_, index) => guard.observe(read(['a', 'b', 'c'][index % 3])));
    expect(seen.indexOf('stop')).toBe(17);
  });

  it('starts again whenever a call or its result changes', () => {
    const guard = new RepeatGuard();
    for (let index = 0; index < 200; index += 1) expect(guard.observe(read(String(index)))).toBe('none');
    for (let index = 0; index < 60; index += 1) {
      expect(guard.observe(read('a', ['x', 'y', 'z', 'w'][Math.floor(index / 2) % 4]))).not.toBe('stop');
    }
  });

  it.each([
    ['shell_output', '{"id":"1"}'],
    ['mcp__ci__status', '{}'],
    ['run_shell', '{"command":"sleep 30; gh run view"}'],
  ])('never counts waiting with %s', (name, args) => {
    const guard = new RepeatGuard();
    for (let index = 0; index < 50; index += 1) {
      expect(guard.observe([{ name, arguments: args, result: 'pending' }])).toBe('none');
    }
  });
});

describe('stoppedEarly', () => {
  it('finds the notice alone, after earlier text, and before a progress report', () => {
    expect(stoppedEarly(roundLimitMessage(100))).toBe(true);
    expect(stoppedEarly(`Looking at the parser.\n\n${REPEAT_MESSAGE}\n\nDone so far: nothing.`)).toBe(true);
  });

  it('knows the runner\'s notice about a cut-off turn', () => {
    expect(stoppedEarly('Text.\n\nStopped because the background runner was interrupted during a step that may be half done (run_shell).')).toBe(true);
    expect(stoppedEarly('The background runner was interrupted. The turn goes on in a new run.')).toBe(false);
  });

  it('knows the runner\'s notice about text without an end', () => {
    expect(stoppedEarly('Opening it.\n\nStopped because the model kept writing the same text and did not come to an end.')).toBe(true);
  });

  it('ignores answers that merely talk about stopping', () => {
    expect(stoppedEarly('I stopped the server. It had Stopped after reaching the safety limit of its queue.')).toBe(false);
    expect(stoppedEarly('')).toBe(false);
  });
});

describe('canContinue', () => {
  const stopped = { role: 'assistant' as const, content: `${roundLimitMessage(100)}\n\nNext: the tests.` };

  it('offers to continue a stopped turn, whatever notices follow it', () => {
    expect(canContinue([{ role: 'user', content: 'go' }, stopped])).toBe(true);
    expect(canContinue([{ role: 'user', content: 'go' }, stopped, { role: 'system', content: '[Checkpoint]{}' }])).toBe(true);
  });

  it('stops offering once the conversation has moved on', () => {
    expect(canContinue([])).toBe(false);
    expect(canContinue([stopped, { role: 'user', content: 'never mind' }])).toBe(false);
    expect(canContinue([stopped, { role: 'user', content: 'go on' }, { role: 'assistant', content: 'Done.' }])).toBe(false);
  });
});

it('gives a resident turn time in proportion to its rounds, never less than before', () => {
  expect(turnTimeoutSeconds(5)).toBe(30 * 60);
  expect(turnTimeoutSeconds(25)).toBe(30 * 60);
  expect(turnTimeoutSeconds(100)).toBe(2 * 60 * 60);
  expect(turnTimeoutSeconds(500)).toBeLessThanOrEqual(7 * 24 * 60 * 60);
});
