import { invoke, isTauri } from '@tauri-apps/api/core';
import type { ToolDef } from './llamaClient';

/**
 * `search_accounts` and `read_account_item`, which look into the services the
 * user has connected, and `read_calendar` if one of them is a calendar. The backend writes them, because their description names
 * the accounts there are; without one that can be read there are none.
 */
export async function accountToolDefs(): Promise<ToolDef[]> {
  if (!isTauri()) return [];
  try {
    const defs = await invoke<ToolDef[]>('account_tools');
    return Array.isArray(defs) ? defs : [];
  } catch {
    return [];
  }
}
