import { beforeEach, describe, expect, it, vi } from 'vitest';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke, isTauri: () => true }));

import { accountToolDefs } from './accountTools';

beforeEach(() => invoke.mockReset());

describe('accountToolDefs', () => {
  it('offers what the backend offers, which names the accounts', async () => {
    const def = { type: 'function', function: { name: 'search_accounts', description: 'Connected: Work (Notion).', parameters: {} } };
    invoke.mockResolvedValue([def]);
    expect(await accountToolDefs()).toEqual([def]);
    expect(invoke).toHaveBeenCalledWith('account_tools');
  });

  it('offers nothing when the accounts cannot be asked for', async () => {
    invoke.mockRejectedValue(new Error('no such command'));
    expect(await accountToolDefs()).toEqual([]);
    invoke.mockResolvedValue(undefined);
    expect(await accountToolDefs()).toEqual([]);
  });
});
