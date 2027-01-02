import { demoteInlineSystemMessages } from "./llamaClient";
import type { RemoteWorkspace } from "./remoteWorkspace";
import type { ChatContentPart, ChatMessage } from "./llamaClient";
import { isTauri } from "@tauri-apps/api/core";
import type { ResolvedTarget } from "./turnEngine";
import {
  backpressureGate,
  backpressureMessage,
  backpressureOf,
  daemonCancel,
  daemonDecisions,
  daemonDesktopTurnSubmit,
  daemonStatus,
  type DaemonStatus,
  type DaemonTurnSubmitResponse,
} from "./daemonClient";
import {
  getRun,
  loadRunEvents,
  type ContextSnapshotWire,
  type ModelTargetSnapshotWire,
  type PermissionPolicySnapshotWire,
  type RunEventEnvelopeWire,
  type RunRecord,
  type UsageSnapshotWire,
  type WorkspaceContextWire,
} from "./runProtocol";
import {
  modelTargetToRunWire,
  permissionPolicyForRun,
  protocolRootId,
  workspaceToRunWire,
} from "./durableRun";
import { ingressTurnResume, ingressTurnShow, isRefusedResume } from "./ingressClient";
import { turnTimeoutSeconds } from "./turnLimits";
import type { StandIn } from "./targetRecovery";
import type { ModelTargetSnapshot } from "./modelTargets";
import type { PermissionMode } from "../store/permissionStore";
import type { WorkspaceRootInfo } from "../store/workspaceStore";
import type { McpServerInfo } from "../store/mcpStore";
import { stillOpen, withApproval, type RunApproval } from "./runApproval";
import { closeSteps, withStep, type TurnStep } from "./turnSteps";

export const DAEMON_DESKTOP_TURN_SCHEMA_VERSION = 4 as const;
const ACTIVE_TURNS_KEY = "little-monkey-daemon-desktop-turns-v1";
const POLL_INTERVAL_MS = 150;
/** How often a still-queued turn asks the daemon why it is still queued. Far
 * slower than the poll: the answer changes when the machine's free memory does,
 * not four times a second, and the decision log is a shell-out. */
const HOLD_REASON_INTERVAL_MS = 3_000;
/** Newest-first rows scanned for this job's latest decision. */
const MAX_DECISIONS_SCANNED = 64;

export interface FrozenAttachmentInput {
  path: string;
  kind: "file" | "directory" | "image";
  mediaType: string;
  content: string;
}

interface FrozenAttachmentWire {
  path: string;
  kind: string;
  media_type: string;
  content: string;
  content_sha256: string;
  size_bytes: number;
}

interface FrozenGenerationSettingsWire {
  temperature: number | null;
  top_p: number | null;
  seed: number | null;
  stop: string[];
  num_ctx: number | null;
  num_predict: number | null;
  format: unknown | null;
  think: boolean | "low" | "medium" | "high" | null;
  hide_thinking: boolean;
  keep_alive: string | null;
  effort: "low" | "medium" | "high" | "xhigh" | "max" | null;
}

interface FrozenToolProfileWire {
  memory_enabled: boolean;
  web_tools_enabled: boolean;
  verify_enabled: boolean;
  verify_max_rounds: number;
  standards_checker_command_ids: string[];
  subagents_enabled: boolean;
  /** Only written when on: the runner takes a missing one as off. */
  chat_search_enabled?: true;
  /** Likewise. */
  pictures_enabled?: true;
  /** Likewise. */
  page_check_enabled?: true;
}

/** The context settings the runner follows for this turn. */
export interface FrozenContextPolicyWire {
  enabled: boolean;
  threshold_percent: number;
  summarize: boolean;
  /** What the app believes the model's window to be. The runner prefers what
   * the model's own runtime reports. */
  limit_tokens: number | null;
}

/** Where the turn stands in its chat, so that what it changes can be reverted there. */
export interface FrozenCheckpointWire {
  anchor_index: number;
  label: string;
  max_keep: number;
}

interface FrozenMcpServerWire {
  id: string;
  config_sha256: string;
  tool_allowlist: string[] | null;
}

/** Who may go on with the turn if its provider fails before it answers. */
interface FrozenStandInWire {
  target: ModelTargetSnapshotWire;
  pictures: boolean;
  effort: string | null;
  limit_tokens: number | null;
}

interface DesktopTurnRecipe {
  version: 1;
  name: string;
  description: string;
  target: {
    provider: string | null;
    model: string | null;
    ollama: string | null;
    local_url: string | null;
  };
  workspace: string | null;
  permission_mode: PermissionMode;
  system: string;
  prompt: string;
  params: Record<string, never>;
  max_iterations: number;
  timeout_seconds: number;
  output: { json: true };
  desktop_turn: {
    schema_version: typeof DAEMON_DESKTOP_TURN_SCHEMA_VERSION;
    session_id: string;
    turn_id: string;
    submitted_at_ms: number;
    execution_base_url: string | null;
    history: unknown[];
    target: ModelTargetSnapshotWire;
    workspace: WorkspaceContextWire | null;
    execution_roots: Array<{
      root_id: string;
      canonical_path: string;
      label: string;
      is_primary: boolean;
    }>;
    permission_policy: PermissionPolicySnapshotWire;
    generation: FrozenGenerationSettingsWire;
    tool_profile: FrozenToolProfileWire;
    mcp_servers: FrozenMcpServerWire[];
    attached_stack_ids: string[];
    attached_stack_names: string[];
    attachments: FrozenAttachmentWire[];
    /** Whether this turn promised the workspace would be different afterwards.
     * Frozen here so the runtime checks the promise the turn was accepted with
     * — not one re-derived from the prompt at execution time — and so the
     * durable policy, not this process, owns what happens when it is unmet. */
    workspace_mutation_required: boolean;
    context_policy: FrozenContextPolicyWire;
    checkpoint?: FrozenCheckpointWire;
    /** Set instead of `workspace` when the chat works on another computer. */
    remote_workspace?: RemoteWorkspace;
    /** Left out if there are none, like the two above: an older runner refuses a
     * turn with a field that it does not know. */
    stand_ins?: FrozenStandInWire[];
  };
}

export interface BuildDaemonDesktopRecipeOptions {
  sessionId: string;
  turnId: string;
  submittedAtMs?: number;
  userText: string;
  systemPrompt: string;
  history: ChatMessage[];
  resolvedTarget: ResolvedTarget;
  targetSnapshot: ModelTargetSnapshot;
  roots: readonly WorkspaceRootInfo[];
  /** With this, `roots` must be empty. */
  remoteWorkspace?: RemoteWorkspace | null;
  permissionMode: PermissionMode;
  allowNetwork: boolean;
  memoryEnabled: boolean;
  verifyEnabled: boolean;
  verifyMaxRounds: number;
  /** Rounds of tool calls before the turn stops with a progress report. */
  maxToolRounds: number;
  contextPolicy: FrozenContextPolicyWire;
  checkpoint?: FrozenCheckpointWire;
  standardsCheckerCommandIds?: readonly string[];
  subagentsEnabled: boolean;
  chatSearchEnabled: boolean;
  /** Whether the target sees pictures, so that a tool may show it one. */
  picturesEnabled?: boolean;
  /** Whether the project's page is loaded again after the turn changed files. */
  pageCheckEnabled?: boolean;
  effort: FrozenGenerationSettingsWire["effort"];
  generation?: Partial<Omit<FrozenGenerationSettingsWire, "effort">>;
  mcpServers: readonly McpServerInfo[];
  attachedStackIds: readonly string[];
  attachedStackNames: readonly string[];
  attachments: FrozenAttachmentInput[];
  workspaceMutationRequired: boolean;
  standIns?: readonly StandIn[];
}

export interface ActiveDaemonDesktopTurn {
  sessionId: string;
  turnId: string;
  runId: string;
  assistantIndex: number;
  lastSequence: number;
  output: string;
  /** What `output` belongs with, from the same events. */
  steps?: readonly TurnStep[];
  /** The checkpoints of the turn's runs, from the same events. */
  checkpoints?: readonly string[];
  /** What the run waits for, whose event is before `lastSequence` too. */
  approval?: RunApproval;
  /** Who went on with the run, from the same events. */
  takeover?: RunTakeover;
  /** Which of the operator's own surfaces submitted the turn — the origin half
   * of its durable identity, needed to ask the backend about it. Absent on a
   * link stored by an older build, which was always the composer. */
  source?: DesktopTurnSource;
  /** The daemon's own id for this job, which is what the scheduling decision
   * log is keyed by — the run id is not. Absent on a link stored by an older
   * build, and the hold reason is simply not shown for those. */
  jobId?: string;
  /** The managed local model that the turn runs on, which must stay loaded. */
  localModelPath?: string;
}

/** All tokens a run has used so far, and when that was last measured. */
interface RunUsage { total: UsageSnapshotWire; atMs: number }

/** Another provider went on with a run after its own one had failed. */
export interface RunTakeover {
  /** As the run's record names it. */
  to: string;
  /** What the run had used by then, so at the price of its own model. */
  before?: RunUsage;
}

export interface DaemonTurnProjection {
  output: string;
  steps: readonly TurnStep[];
  /** What the turn changed is recorded in these, one for each of its runs. */
  checkpoints: readonly string[];
  status: string;
  terminal: boolean;
  terminalStatus: RunRecord["status"] | null;
  error: string | null;
  summary: string | null;
  lastSequence: number;
  usage?: RunUsage;
  takeover?: RunTakeover;
  /** What the run's latest prompt was made of. */
  context?: ContextSnapshotWire;
  /** What the run waits for, as long as it can be answered. */
  approval?: RunApproval;
}

export interface WatchDaemonTurnCallbacks {
  onProjection: (projection: DaemonTurnProjection) => void;
  /** The run used more tokens. `total` counts from the run's start, and a
   * replay after a restart reports it again. `takenOverBy` is who used what is
   * new, if that was not the run's own target. */
  onUsage?: (run: RunRecord, total: UsageSnapshotWire, atMs: number, takenOverBy?: string) => void;
  onContext?: (context: ContextSnapshotWire) => void;
  onLinkChanged?: (link: ActiveDaemonDesktopTurn) => void;
}

function textParts(content: ChatMessage["content"]): { text: string; images: string[] } {
  if (typeof content === "string") return { text: content, images: [] };
  const text = content
    .filter((part): part is Extract<ChatContentPart, { type: "text" }> => part.type === "text")
    .map((part) => part.text)
    .join("\n");
  const images = content
    .filter((part): part is Extract<ChatContentPart, { type: "image_url" }> => part.type === "image_url")
    .map((part) => part.image_url.url);
  return { text, images };
}

function base64FromDataUrl(value: string): string {
  const comma = value.indexOf(",");
  return comma >= 0 ? value.slice(comma + 1) : value;
}

/** Converts the persisted OpenAI-style transcript to the exact message
 * shape accepted by the frozen target. In particular, native Ollama expects
 * top-level `images` and object-valued tool arguments. */
export function historyForDaemonTarget(history: readonly ChatMessage[], target: ResolvedTarget): unknown[] {
  // The envelope carries the system prompt in its own `system` field, so every
  // `system` message in this history is one of the app's own mid-conversation
  // notices — `keepLeading: false`. See `demoteInlineSystemMessages`.
  const wire = demoteInlineSystemMessages([...history], { keepLeading: false });
  if (target.kind !== "ollama") return wire.map((message) => structuredClone(message));
  const toolNames = new Map<string, string>();
  return wire.map((message) => {
    const { text, images } = textParts(message.content);
    if (message.role === "assistant" && message.tool_calls) {
      const tool_calls = message.tool_calls.map((call) => {
        toolNames.set(call.id, call.function.name);
        let args: unknown = {};
        try {
          args = JSON.parse(call.function.arguments || "{}");
        } catch {
          args = {};
        }
        return { function: { name: call.function.name, arguments: args } };
      });
      return { role: "assistant", content: text, tool_calls };
    }
    if (message.role === "tool") {
      return {
        role: "tool",
        tool_name: message.tool_call_id ? toolNames.get(message.tool_call_id) ?? "tool" : "tool",
        content: text,
      };
    }
    if (message.role === "user" && images.length > 0) {
      return { role: "user", content: text, images: images.map(base64FromDataUrl) };
    }
    return { role: message.role, content: text };
  });
}

function recipeTarget(target: ResolvedTarget, snapshot: ModelTargetSnapshot): DesktopTurnRecipe["target"] {
  if (target.kind === "provider") {
    return { provider: target.providerId, model: target.model, ollama: null, local_url: null };
  }
  if (target.kind === "ollama") {
    return { provider: null, model: null, ollama: target.model, local_url: null };
  }
  if (!target.baseUrl) throw new Error("The managed runtime did not expose an execution origin.");
  return {
    provider: null,
    model: snapshot.kind === "local" ? snapshot.modelId : (target.modelLabel ?? "local"),
    ollama: null,
    local_url: target.baseUrl,
  };
}

async function sha256(value: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(value));
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function stableJson(value: unknown): string {
  if (value === null || typeof value !== "object") return JSON.stringify(value) ?? "null";
  if (Array.isArray(value)) return `[${value.map(stableJson).join(",")}]`;
  const record = value as Record<string, unknown>;
  return `{${Object.keys(record).sort().map((key) => `${JSON.stringify(key)}:${stableJson(record[key])}`).join(",")}}`;
}

function normalizedAllowlist(value: readonly string[] | null): string[] | null {
  return value ? [...new Set(value)].sort() : null;
}

async function frozenMcpServers(servers: readonly McpServerInfo[]): Promise<FrozenMcpServerWire[]> {
  return Promise.all(servers
    .filter((server) => server.enabled && server.status === "connected")
    .map(async (server) => {
      const toolAllowlist = normalizedAllowlist(server.toolAllowlist);
      const normalizedEntry = {
        id: server.id,
        label: server.label,
        transport: server.transport,
        enabled: server.enabled,
        tool_allowlist: toolAllowlist,
        timeout_secs: server.timeoutSecs,
      };
      return {
        id: server.id,
        config_sha256: await sha256(stableJson(normalizedEntry)),
        tool_allowlist: toolAllowlist,
      };
    }));
}

function safeRecipeName(turnId: string): string {
  const suffix = turnId.toLowerCase().replace(/[^a-z0-9-]+/g, "-").replace(/^-+|-+$/g, "");
  return `desktop-${suffix || "turn"}`.slice(0, 120).replace(/-+$/g, "") || "desktop-turn";
}

export async function buildDaemonDesktopRecipe(
  options: BuildDaemonDesktopRecipeOptions,
): Promise<DesktopTurnRecipe> {
  const workspace = workspaceToRunWire(options.roots);
  const primary = options.roots.find((root) => root.is_primary);
  const attachments: FrozenAttachmentWire[] = await Promise.all(options.attachments.map(async (attachment) => ({
    path: attachment.path,
    kind: attachment.kind,
    media_type: attachment.mediaType,
    content: attachment.content,
    content_sha256: await sha256(attachment.content),
    size_bytes: new TextEncoder().encode(attachment.content).byteLength,
  })));
  const permission = permissionPolicyForRun(options.permissionMode, {
    unattended: true,
    allowNetwork: options.allowNetwork,
    allowExternalMutations: false,
  });
  const generation: FrozenGenerationSettingsWire = {
    temperature: options.generation?.temperature ?? null,
    top_p: options.generation?.top_p ?? null,
    seed: options.generation?.seed ?? null,
    stop: options.generation?.stop ? [...options.generation.stop] : [],
    num_ctx: options.generation?.num_ctx ?? null,
    num_predict: options.generation?.num_predict ?? null,
    format: options.generation?.format ?? null,
    think: options.generation?.think ?? null,
    hide_thinking: options.generation?.hide_thinking ?? false,
    keep_alive: options.generation?.keep_alive ?? null,
    effort: options.effort,
  };
  return {
    version: 1,
    name: safeRecipeName(options.turnId),
    description: `Immutable desktop turn for session ${options.sessionId}`,
    target: recipeTarget(options.resolvedTarget, options.targetSnapshot),
    workspace: primary?.path ?? null,
    permission_mode: options.permissionMode,
    system: options.systemPrompt,
    prompt: options.userText.trim() || "Attachment turn",
    params: {},
    max_iterations: options.maxToolRounds,
    timeout_seconds: turnTimeoutSeconds(options.maxToolRounds),
    output: { json: true },
    desktop_turn: {
      schema_version: DAEMON_DESKTOP_TURN_SCHEMA_VERSION,
      session_id: options.sessionId,
      turn_id: options.turnId,
      submitted_at_ms: options.submittedAtMs ?? Date.now(),
      execution_base_url: options.resolvedTarget.kind === "provider" ? null : options.resolvedTarget.baseUrl,
      history: historyForDaemonTarget(options.history, options.resolvedTarget),
      target: modelTargetToRunWire(options.targetSnapshot),
      workspace,
      execution_roots: options.roots.map((root) => ({
        root_id: protocolRootId(root),
        canonical_path: root.path,
        label: root.label,
        is_primary: root.is_primary,
      })),
      permission_policy: permission,
      generation,
      tool_profile: {
        memory_enabled: options.memoryEnabled,
        web_tools_enabled: options.allowNetwork,
        verify_enabled: options.verifyEnabled,
        verify_max_rounds: options.verifyMaxRounds,
        standards_checker_command_ids: [...new Set(options.standardsCheckerCommandIds ?? [])].sort(),
        subagents_enabled: options.subagentsEnabled,
        ...(options.chatSearchEnabled ? { chat_search_enabled: true } : {}),
        ...(options.picturesEnabled ? { pictures_enabled: true } : {}),
        ...(options.pageCheckEnabled ? { page_check_enabled: true } : {}),
      },
      mcp_servers: await frozenMcpServers(options.mcpServers),
      attached_stack_ids: [...options.attachedStackIds],
      attached_stack_names: [...options.attachedStackNames],
      attachments,
      workspace_mutation_required: options.workspaceMutationRequired,
      context_policy: options.contextPolicy,
      ...(options.checkpoint ? { checkpoint: options.checkpoint } : {}),
      ...(options.remoteWorkspace ? { remote_workspace: options.remoteWorkspace } : {}),
      ...(options.standIns?.length ? {
        stand_ins: options.standIns.map(({ snapshot, pictures, effort, limitTokens }) => ({
          target: modelTargetToRunWire(snapshot), pictures, effort, limit_tokens: limitTokens,
        })),
      } : {}),
    },
  };
}

/**
 * Where a conversational turn is allowed to execute.
 *
 * `browser` is a profile with no Tauri bridge at all — a dev server in a plain
 * browser tab, where no durable execution authority exists on the machine and
 * the in-process loop is the only thing there is. `daemon` is the resident
 * runner. The packaged desktop app is always the second one: there is no third
 * value for "desktop without a runner", because that state is a refusal rather
 * than a different place to run.
 */
export type ConversationRoute = "browser" | "daemon";

/**
 * The execution service is missing or unhealthy — a repairable fault in the
 * app's own runtime, not something the operator chose.
 *
 * Typed rather than a plain `Error` so a surface can offer to fix it in place.
 * That distinction is the whole point: the service is infrastructure every chat
 * turn runs on, installed and started by the app itself, so the answer to "it
 * isn't there" is a Repair button — never a sentence sending someone who wanted
 * to send a message off to install a background-agents feature.
 *
 * Deliberately NOT used for the kill switch or backpressure below: those are
 * states an operator or the scheduler chose, and repairing the service would be
 * the wrong response to both.
 */
export class ExecutionServiceUnavailable extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ExecutionServiceUnavailable";
  }
}

/** Whether a caught value is a repairable execution-service fault. */
export function isExecutionServiceUnavailable(error: unknown): error is ExecutionServiceUnavailable {
  return error instanceof ExecutionServiceUnavailable;
}

/**
 * The route for a machine that HAS the bridge — so, only ever `daemon`.
 *
 * Every unhealthy state throws instead of returning, and the return type says so:
 * a caller cannot accidentally treat a stopped, stale, kill-switched or missing
 * runner as permission to execute somewhere else. Execution authority is not a
 * thing this app silently changes.
 */
export function daemonRouteFromStatus(status: DaemonStatus): "daemon" {
  if (!status.installed) {
    throw new ExecutionServiceUnavailable("Little Monkey's execution service isn't installed yet, so this turn has nowhere to run.");
  }
  if (!status.serviceRunning || !status.heartbeatFresh) {
    throw new ExecutionServiceUnavailable("Little Monkey's execution service is not healthy, so this turn has nowhere to run.");
  }
  if (status.killSwitch) throw new Error("The M6A global kill switch is engaged.");
  // K8 backpressure, as an INTERACTIVE producer: a user is waiting on this turn.
  //
  // `closed` refuses before anything is created — the daemon's own `enqueue`
  // would refuse anyway, so attempting it just trades a sentence the user can
  // act on ("cancel a run", "release the kill switch") for a generic error.
  // `slow` proceeds: it is a request to defer, and there is nothing to defer
  // *to* here — the person is sitting in front of the turn. Deferring an
  // interactive turn is a refusal they did not ask for.
  //
  // An absent `backpressure` field (older daemon) reads as accepting, so this
  // adds no new way for the app to stop working.
  const gate = backpressureGate(backpressureOf(status), "interactive");
  if (!gate.proceed) {
    throw new Error(backpressureMessage(
      gate.signal,
      "The resident runner is not accepting work right now.",
      (retryAfterMs) => `Try again in about ${Math.round(retryAfterMs / 1_000)}s.`,
    ));
  }
  return "daemon";
}

/** The only place `browser` can come from: no Tauri bridge, so no resident
 * runner can exist. Once the bridge is there, the turn belongs to the durable
 * backend or it does not run at all. */
export async function daemonDesktopRoute(): Promise<ConversationRoute> {
  if (!isTauri()) return "browser";
  return daemonRouteFromStatus(await daemonStatus());
}

/** Which of the operator's own surfaces a turn was spoken or typed on. */
export type DesktopTurnSource = "desktop" | "voice";

/** How many times one send may reach the bridge. */
const SUBMIT_ATTEMPTS = 3;

/**
 * Hands one turn to the resident runner, retrying a transport failure under
 * the SAME turn id.
 *
 * The id is what makes the retry safe. A bridge call can time out after the
 * daemon has already accepted the turn, so a second attempt has to be able to
 * land on the run the first one created — which it does, because the turn id
 * is the ingress dedupe identity and the daemon answers a repeat with the job
 * it already has. Minting a fresh id per attempt is the bug this exists to
 * prevent: it would turn one send into two runs.
 */
export async function submitDaemonDesktopTurn(
  turnId: string,
  recipe: DesktopTurnRecipe,
  source: DesktopTurnSource = "desktop",
): Promise<DaemonTurnSubmitResponse> {
  let lastError: unknown;
  for (let attempt = 0; attempt < SUBMIT_ATTEMPTS; attempt += 1) {
    try {
      return await daemonDesktopTurnSubmit({ turnId, recipe, source });
    } catch (error) {
      lastError = error;
      if (attempt + 1 < SUBMIT_ATTEMPTS) await wait(POLL_INTERVAL_MS * (attempt + 1));
    }
  }
  throw lastError;
}

/** The durable continuation one Resume produced, once the backend has it. */
export interface AcceptedResume {
  /** The continuation's own accepted-turn id. */
  ingressId: string;
  /** The accepted turn it continues. */
  parentIngressId: string;
  jobId: string;
  runId: string;
}

/** What a Resume submission settled on, from the caller's point of view.
 *
 * `pending` is the answer that matters: nothing here can say whether the backend
 * took the request, so nothing downstream may act as though it did — the frozen
 * image stays, the suspended process stays, and the same request id is sent
 * again later. */
export type ResumeSubmissionOutcome =
  | { state: "accepted"; accepted: AcceptedResume }
  | { state: "refused"; reason: string }
  | { state: "pending"; error: unknown };

/**
 * Asks the durable backend to continue a frozen turn, retrying the transport
 * under the SAME request id.
 *
 * The retry is safe for the reason {@link submitDaemonDesktopTurn}'s is: the id
 * is the continuation's identity, so a bridge call that timed out *after* the
 * backend accepted is answered on the next attempt with the continuation that
 * already exists rather than a second one. Minting an id per attempt would turn
 * one Resume into several runs of the same work, which is the one outcome
 * nothing downstream can undo.
 *
 * Every failure that survives the retries is reported as `pending`, never as a
 * failure: this side cannot distinguish "never arrived" from "arrived, answer
 * lost", and only the backend's own refusal — which comes back as a value —
 * settles anything. A caller therefore keeps everything it would need to ask
 * again.
 */
export async function submitDurableResume(
  source: DesktopTurnSource,
  sessionKey: string,
  parentTurnId: string,
  requestId: string,
): Promise<ResumeSubmissionOutcome> {
  let lastError: unknown;
  for (let attempt = 0; attempt < SUBMIT_ATTEMPTS; attempt += 1) {
    try {
      const submission = await ingressTurnResume(source, sessionKey, parentTurnId, requestId);
      return isRefusedResume(submission)
        ? { state: "refused", reason: submission.refused }
        : {
          state: "accepted",
          accepted: {
            ingressId: submission.ingress_id,
            parentIngressId: submission.parent_ingress_id,
            jobId: submission.job_id,
            runId: submission.run_id,
          },
        };
    } catch (error) {
      lastError = error;
      if (attempt + 1 < SUBMIT_ATTEMPTS) await wait(POLL_INTERVAL_MS * (attempt + 1));
    }
  }
  return { state: "pending", error: lastError };
}

function emptyProjection(link: ActiveDaemonDesktopTurn): DaemonTurnProjection {
  return {
    output: link.output,
    steps: link.lastSequence > 0 ? link.steps ?? [] : [],
    checkpoints: link.checkpoints ?? [],
    approval: stillOpen(link.approval),
    takeover: link.takeover,
    status: "Queued in the resident runner…",
    terminal: false,
    terminalStatus: null,
    error: null,
    summary: null,
    lastSequence: link.lastSequence,
  };
}

export function projectDaemonTurnEvents(
  previous: DaemonTurnProjection,
  events: readonly RunEventEnvelopeWire[],
  run: RunRecord | null,
): DaemonTurnProjection {
  let next = { ...previous };
  for (const envelope of events) {
    if (envelope.sequence <= next.lastSequence) continue;
    next.lastSequence = envelope.sequence;
    const event = envelope.event;
    if ((event.type === "usage_recorded" || event.type === "completed") && event.payload.usage) {
      next.usage = { total: event.payload.usage, atMs: envelope.occurred_at_ms };
    }
    if (event.type === "usage_recorded" && event.payload.context) next.context = event.payload.context;
    next.steps = withStep(next.steps, event, next.output.length);
    next.approval = withApproval(next.approval, envelope, next.steps);
    switch (event.type) {
      case "queued": next.status = "Queued in the resident runner…"; break;
      case "started": next.status = "Resident agent is working…"; break;
      case "model_delta":
        if (event.payload.channel === "assistant") next.output += event.payload.text;
        else next.status = event.payload.text;
        break;
      case "recovery_attempted":
        if (event.payload.kind === "alternate_target") {
          next.takeover = { to: event.payload.to, before: next.usage };
          next.status = `Going on with ${event.payload.to}…`;
        } else {
          next.status = `Waiting until ${event.payload.to} is ready…`;
        }
        break;
      case "tool_proposed": next.status = `Preparing ${event.payload.tool_name}…`; break;
      case "tool_started": next.status = "Running an approved tool…"; break;
      case "permission_requested": next.status = `Waiting for approval: ${event.payload.tool_name}`; break;
      case "permission_decided":
        next.status = "Permission decision recorded; resident agent continuing…"; break;
      case "verification_finished":
        next.status = event.payload.passed
          ? `Verification passed: ${event.payload.name}`
          : `Verification failed: ${event.payload.name}`;
        break;
      case "external_mutation_prepared":
        next.status = "External operation prepared; awaiting confirmed outcome."; break;
      case "checkpoint_linked":
        if (event.payload.kind === "workspace" && !next.checkpoints.includes(event.payload.checkpoint_id)) {
          next.checkpoints = [...next.checkpoints, event.payload.checkpoint_id];
        }
        break;
      case "external_mutation_confirmed":
        next.status = "External operation confirmed in durable ledger."; break;
      case "paused": next.status = "Background turn paused."; break;
      case "cancelling": next.status = "Stopping background turn…"; break;
      case "completed": next.summary = event.payload.summary; break;
      case "failed": next.error = event.payload.message; break;
      case "cancelled": next.status = event.payload.reason || "Background turn stopped."; break;
      case "needs_reconciliation": next.error = event.payload.reason; break;
      default: break;
    }
  }
  if (run?.status === "waiting_for_permission" && !next.status.includes("approval")) {
    next.status = "Waiting for approval from the authorized operator.";
  } else if (run?.status === "paused") {
    next.status = "Resident agent paused.";
  } else if (run?.status === "cancelling") {
    next.status = "Resident agent cancellation requested.";
  }
  next.approval = run?.status === "cancelling" ? undefined : stillOpen(next.approval);
  if (run?.status && ["succeeded", "failed", "cancelled", "needs_reconciliation"].includes(run.status)) {
    next.terminal = true;
    next.approval = undefined;
    next.steps = closeSteps(next.steps);
    next.terminalStatus = run.status;
    if (run.status === "needs_reconciliation" && !next.error) {
      next.error = "A prior external operation has an ambiguous outcome; inspection is required.";
    }
  }
  return next;
}

function storage(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

export function loadActiveDaemonTurns(): ActiveDaemonDesktopTurn[] {
  const raw = storage()?.getItem(ACTIVE_TURNS_KEY);
  if (!raw) return [];
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((entry): entry is ActiveDaemonDesktopTurn => {
      if (!entry || typeof entry !== "object") return false;
      const value = entry as Record<string, unknown>;
      return typeof value.sessionId === "string"
        && typeof value.turnId === "string"
        && typeof value.runId === "string"
        && Number.isSafeInteger(value.assistantIndex)
        && Number.isSafeInteger(value.lastSequence)
        && typeof value.output === "string";
    });
  } catch {
    return [];
  }
}

export function saveActiveDaemonTurn(link: ActiveDaemonDesktopTurn): void {
  // One local pointer per session; older generations remain readable from
  // authoritative ingress/RunLedger, never through conflicting cache entries.
  const entries = loadActiveDaemonTurns().filter(
    (entry) => entry.runId !== link.runId && entry.sessionId !== link.sessionId,
  );
  entries.push(link);
  storage()?.setItem(ACTIVE_TURNS_KEY, JSON.stringify(entries));
}

export function removeActiveDaemonTurn(runId: string): void {
  storage()?.setItem(ACTIVE_TURNS_KEY, JSON.stringify(loadActiveDaemonTurns().filter((entry) => entry.runId !== runId)));
}

function wait(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

/**
 * How long the UI waits for the durable policy to settle a turn's
 * workspace-mutation contract before showing what it already has.
 *
 * The daemon settles a contract on its own tick, so the decision arrives shortly
 * after the run ends rather than with it. Bounded because this is a wait for a
 * *display* — the contract is settled and any correction is submitted whether or
 * not anything is watching, so timing out here loses nothing but the live view.
 */
const CONTRACT_SETTLE_TIMEOUT_MS = 60_000;

/** What the durable backend says should happen after one attempt ends. */
interface DurableFollowUp {
  /** A continuation the backend submitted. The UI watches it; it never starts
   * it — see the ownership boundary in `agentLoop.ts`. */
  runId?: string;
  /** The continuation goes on where a cut-off run ended, instead of replacing
   * its answer. */
  goesOn?: boolean;
  /** The contract's own verdict, to be shown in place of an answer that claimed
   * a change it did not make. */
  failure?: string;
}

/**
 * Ask the durable backend what became of this turn once an attempt ended.
 *
 * This is the whole of the UI's part in the workspace-mutation contract: it
 * reads. Whether a correction was needed, whether one was submitted, and what it
 * runs under were all decided by the policy against durable state.
 */
async function durableFollowUp(
  link: ActiveDaemonDesktopTurn,
  watched: ReadonlySet<string>,
  failed: boolean,
): Promise<DurableFollowUp | null> {
  const deadline = Date.now() + CONTRACT_SETTLE_TIMEOUT_MS;
  for (;;) {
    const detail = await ingressTurnShow(link.source ?? "desktop", link.sessionId, link.turnId)
      .catch(() => null);
    const turn = detail?.turn ?? null;
    // No durable row: an older daemon, or a turn that never reached ingress.
    if (!turn) return null;
    const continuations = detail?.continuations ?? [];
    // Oldest first, so what follows this run stands behind it.
    const next = continuations
      .slice(continuations.findIndex((child) => child.run_id === link.runId) + 1)
      .find((child) => child.run_id !== null && !watched.has(child.run_id)
        // The runner queues the rest of a cut-off turn before its run fails. A
        // turn the person froze and resumed is not that.
        && (child.continuation_kind === "resume" ? failed : turn.mutation_required));
    if (next?.run_id) return { runId: next.run_id, goesOn: next.continuation_kind === "resume" };
    // Nothing that promised a change: there is nothing more to follow.
    if (!turn.mutation_required) return null;
    if (turn.mutation_state === "unmet" || turn.mutation_state === "interrupted") {
      return { failure: turn.mutation_detail ?? undefined };
    }
    if (turn.mutation_state !== null) return null;
    if (Date.now() >= deadline) return null;
    await wait(POLL_INTERVAL_MS);
  }
}

export async function watchDaemonDesktopTurn(
  initialLink: ActiveDaemonDesktopTurn,
  signal: AbortSignal,
  callbacks: WatchDaemonTurnCallbacks,
  /** A reattached observer must never be able to cancel its daemon by merely
   * disconnecting. Only a new original turn owns abort-to-cancel semantics. */
  cancelOnAbort = true,
): Promise<DaemonTurnProjection> {
  let link = { ...initialLink };
  let projection = emptyProjection(link);
  const watched = new Set<string>([link.runId]);
  let lastHoldLookupMs = 0;
  let heldDetail: string | null = null;
  let consecutiveReadFailures = 0;
  let cancelAcknowledged = false;
  let cancelInFlight = false;
  let lastCancelAttemptMs = 0;
  const requestCancel = () => {
    if (cancelAcknowledged || cancelInFlight) return;
    cancelInFlight = true;
    lastCancelAttemptMs = Date.now();
    void daemonCancel(link.runId, "Stopped from desktop chat")
      .then(() => { cancelAcknowledged = true; })
      .catch(() => undefined)
      .finally(() => { cancelInFlight = false; });
  };
  if (cancelOnAbort) {
    signal.addEventListener("abort", requestCancel, { once: true });
    if (signal.aborted) requestCancel();
  }
  try {
    for (;;) {
      if (signal.aborted && !cancelOnAbort) return projection;
      // Stop intent is an idempotent daemon control. A lost IPC response does
      // not prove the cancellation was accepted; retry under the same run ID.
      if (signal.aborted && cancelOnAbort && !cancelAcknowledged &&
          Date.now() - lastCancelAttemptMs >= 2_000) requestCancel();
      let events: RunEventEnvelopeWire[];
      let run: RunRecord | null;
      try {
        [events, run] = await Promise.all([
          loadRunEvents(link.runId, link.lastSequence, 1_000),
          getRun(link.runId),
        ]);
        consecutiveReadFailures = 0;
      } catch (error) {
        // No new turn, no cursor advance, no tool replay. A daemon restart or
        // SQLite lock is a transient observation failure, not a failed run.
        consecutiveReadFailures++;
        projection = {
          ...projection,
          approval: stillOpen(projection.approval),
          status: `Reconnecting to resident runner (attempt ${consecutiveReadFailures}): ${String(error)}`,
        };
        callbacks.onProjection(projection);
        await wait(Math.min(5_000, 250 * 2 ** Math.min(consecutiveReadFailures, 5)));
        continue;
      }
      if (run === null) {
        // A purged/missing run cannot be reconstructed from an old client
        // cursor. Never treat this as a request to execute a new copy.
        projection = {
          ...projection,
          terminal: true,
          terminalStatus: "needs_reconciliation",
          status: "Resident run unavailable after reconnect.",
          error: "Run record is missing or outside retention; automatic recovery is impossible.",
        };
        callbacks.onProjection(projection);
        return projection;
      }
      // The RunLedger status read and the events read happen concurrently.
      // A new event may commit between them; when status claims there are
      // unread events but the first read returned empty, read the page again
      // before declaring corruption. Observing never resubmits a model call.
      if (events.length === 0 && typeof run.lastSequence === "number" &&
          run.lastSequence > link.lastSequence) {
        try {
          events = await loadRunEvents(link.runId, link.lastSequence, 1_000);
        } catch (error) {
          consecutiveReadFailures++;
          projection = {
            ...projection,
            status: `Reconnecting to resident run events: ${String(error)}`,
          };
          callbacks.onProjection(projection);
          await wait(Math.min(5_000, 250 * 2 ** Math.min(consecutiveReadFailures, 5)));
          continue;
        }
      }
      // Validate every envelope, not just the first in a page. Otherwise
      // 1,2,4 silently concatenates fragments across a missing tool outcome.
      let expectedSequence = link.lastSequence + 1;
      for (const envelope of events) {
        if (envelope.sequence === expectedSequence) {
          expectedSequence++;
          continue;
        }
        break;
      }
      if (events.length === 0 && typeof run.lastSequence === "number" &&
          run.lastSequence > link.lastSequence ||
          events.some((envelope, index) =>
            envelope.sequence !== link.lastSequence + index + 1)) {
        const firstGap = events.findIndex((envelope, index) =>
          envelope.sequence !== link.lastSequence + index + 1);
        const expected = firstGap < 0 ? link.lastSequence + 1
          : link.lastSequence + firstGap + 1;
        const received = firstGap < 0 ? "no events" : events[firstGap].sequence;
        projection = {
          ...projection,
          terminal: true,
          terminalStatus: "needs_reconciliation",
          status: "Durable event history is incomplete.",
          error: `Run event cursor gap: expected ${expected}, received ${received}. Review the run ledger; no tools were restarted.`,
        };
        callbacks.onProjection(projection);
        return projection;
      }
      // A terminal run may have thousands of events while each page is capped
      // at 1000. Terminal metadata is NOT evidence that the observer has
      // consumed the whole journal: finalizing now would truncate the answer
      // and discard the only replay cursor. Keep paging until caught up.
      const pageEnd = events.length > 0
        ? events[events.length - 1].sequence : link.lastSequence;
      const caughtUp = typeof run.lastSequence !== "number" ||
        pageEnd >= run.lastSequence;
      const observableRun = caughtUp ? run : { ...run, status: "running" as const };
      const { usage: usedBefore, context: contextBefore } = projection;
      projection = projectDaemonTurnEvents(projection, events, observableRun);
      if (projection.usage && projection.usage !== usedBefore) {
        const { usage, takeover } = projection;
        // Both can be new in the same page of events.
        if (takeover?.before) callbacks.onUsage?.(run, takeover.before.total, takeover.before.atMs);
        if (usage !== takeover?.before) callbacks.onUsage?.(run, usage.total, usage.atMs, takeover?.to);
      }
      if (projection.context && projection.context !== contextBefore) callbacks.onContext?.(projection.context);
      link = {
        ...link,
        lastSequence: projection.lastSequence,
        output: projection.output,
        steps: projection.steps,
        checkpoints: projection.checkpoints,
        approval: projection.approval,
        takeover: projection.takeover,
      };
      saveActiveDaemonTurn(link);
      callbacks.onLinkChanged?.(link);
      callbacks.onProjection(projection);
      if (projection.terminal) {
        // The operator asked to stop; a stopped turn is not corrected.
        if (signal.aborted) return projection;
        const followUp = await durableFollowUp(link, watched, projection.terminalStatus === "failed");
        if (followUp?.runId) {
          // The durable backend is running a continuation of this same accepted
          // turn. Its answer replaces the one that claimed a change it did not
          // make, exactly as the in-process loop used to discard that answer —
          // except that the attempt is a durable run this only watches. The rest
          // of a cut-off turn is added to what the turn had shown until then.
          const finished = link.runId;
          const before = followUp.goesOn
            // Every run numbers its steps from the start again.
            ? projection.steps.map((step) => ({ ...step, id: `${finished}/${step.id}` }))
            : [];
          const output = followUp.goesOn && projection.output ? `${projection.output.trimEnd()}\n\n` : "";
          watched.add(followUp.runId);
          link = { ...link, runId: followUp.runId, lastSequence: 0, output, steps: before, takeover: undefined };
          removeActiveDaemonTurn(finished);
          projection = {
            ...emptyProjection(link),
            steps: before,
            status: followUp.goesOn
              ? "Going on after an interruption…"
              : "Making the requested workspace change…",
          };
          saveActiveDaemonTurn(link);
          callbacks.onLinkChanged?.(link);
          callbacks.onProjection(projection);
          continue;
        }
        if (followUp?.failure) {
          projection = {
            ...projection,
            output: "",
            steps: projection.steps.map((step) => ({ ...step, at: 0 })),
            error: followUp.failure,
            terminalStatus: "failed",
          };
          callbacks.onProjection(projection);
        }
        return projection;
      }
      if (!caughtUp) continue; // Drain the rest of the durable page immediately.
      // A queued run says "Queued in the resident runner…" and nothing else,
      // which is the same sentence whether it is next in line or waiting for
      // 13 GiB that will not appear. The daemon already writes down why it held
      // the job; read that and say it, so waiting is legible instead of
      // indistinguishable from hanging. Only while it is still waiting, at a
      // fraction of the poll rate, and never fatally: a decision log that
      // cannot be read is not a reason to lose the turn.
      if (!projection.terminal && !projection.output && link.jobId) {
        const now = Date.now();
        if (now - lastHoldLookupMs >= HOLD_REASON_INTERVAL_MS) {
          lastHoldLookupMs = now;
          const held = await heldReason(link.jobId);
          if (held && held !== heldDetail) {
            heldDetail = held;
            projection = { ...projection, status: held };
            callbacks.onProjection(projection);
          }
        }
      }
      await wait(POLL_INTERVAL_MS);
    }
  } finally {
    if (cancelOnAbort) signal.removeEventListener("abort", requestCancel);
  }
}

/**
 * The daemon's own explanation for a job that is still queued, or null.
 *
 * `held` is the outcome the scheduler records when it leaves a job in the queue
 * on purpose; anything newer for the same job means it is no longer waiting for
 * that, so only the newest row counts.
 */
async function heldReason(jobId: string): Promise<string | null> {
  try {
    const decisions = await daemonDecisions(MAX_DECISIONS_SCANNED);
    const newest = decisions.find((decision) => decision.jobId === jobId);
    return newest?.outcome === "held" && newest.detail ? newest.detail : null;
  } catch {
    return null;
  }
}
