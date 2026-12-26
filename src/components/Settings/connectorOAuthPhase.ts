import type { PillTone } from "../ui";
import { CONNECTOR_OAUTH_TERMINAL, type ConnectorOAuthPhase } from "../../store/connectorsStore";

/** Separate from `ConnectorsPanel`'s `APP_OAUTH_PHASE_TONE` because `verifying`
 * is not an `McpOAuthPhase` — the catalog flow proves the account with a live
 * identity call the MCP flow has no equivalent of. */
export const CONNECTOR_OAUTH_PHASE_TONE: Partial<Record<ConnectorOAuthPhase, PillTone>> = {
  needs_client_id: "warning",
  opening_browser: "warning",
  waiting_for_browser: "warning",
  exchanging_token: "warning",
  verifying: "warning",
  connected: "success",
  error: "danger",
  cancelled: "neutral",
};

/** Terminal phases: the Connect button is usable again and Cancel is not.
 * `idle` plus the store's own terminal set, so the two cannot drift. */
export const CONNECTOR_OAUTH_DONE: ConnectorOAuthPhase[] = ["idle", ...CONNECTOR_OAUTH_TERMINAL];
