/**
 * What happens when a model request fails before any of its answer arrived.
 *
 * Two users in this window. The chat loop (`agentLoop.ts`) takes its attempt order from
 * {@link attemptSequence} and keeps its own notices and run records.
 * Background agents (`headlessAgentRunner.ts`, `sideTaskRunner.ts`) send every
 * request through a {@link RecoverableTarget}, which allows one recovery for the
 * whole run: one other provider, or one wait for a local model to be ready.
 *
 * Once anything of an answer arrived, a failure is final. A model may have
 * asked for a tool by then, and asking again could run it twice.
 *
 * Installed chat runs in the resident runner, which keeps the same rules in
 * `target_recovery.rs`. It cannot see the settings and the providers' models, so
 * {@link standInsForRunner} goes with every turn.
 */
import { invoke } from '@tauri-apps/api/core';

import { effortForTarget, useModelStore } from '../store/modelStore';
import { useSettingsStore } from '../store/settingsStore';
import { errorMessage } from './errors';
import type { RoutingTaskClass } from './modelRouting';
import type { ModelTargetSnapshot } from './modelTargets';
import {
  assertRoutingSensitivity,
  describeMissingTargetSnapshot,
  resolveLoadedLocalEndpoint,
  snapshotForBackgroundRun,
  snapshotForResolvedTarget,
  targetLabel,
} from './targetRouting';
import type { AttemptResult, ResolvedTarget } from './turnEngine';
import { isVisionCapableProviderModel } from './visionModels';

/** Nothing of an answer arrived, so asking again repeats nothing. */
export function failedBeforeContent(attempt: AttemptResult): boolean {
  return attempt.streamError !== null && !attempt.contentStarted;
}

/**
 * Builds the cloud-provider failover/vision-switch chain: the provider target of
 * the chat and then the one selected in the app (if they qualify), then every other
 * has-key provider with a cached model list, each represented by its
 * `lastModelForProvider` pick (or first cached model) — filtered to a
 * vision-capable model of that provider when `requireVision` is set.
 * Local llama.cpp and Ollama deliberately never appear here: "try another
 * free-tier provider" doesn't apply to a single local machine, so only
 * cloud providers participate in this chain (Ollama can still be the
 * *primary* target, and still participates in vision-switch search — see
 * `findVisionCandidate` in `agentLoop.ts` — just not in this error-driven chain).
 */
export function buildFailoverChain(requireVision: boolean, current: ResolvedTarget | null = null): ResolvedTarget[] {
  const state = useModelStore.getState();
  const chain: ResolvedTarget[] = [];

  const selected: ResolvedTarget | null = state.activeProvider === 'provider' && state.activeProviderId && state.activeProviderModel
    ? { kind: 'provider', providerId: state.activeProviderId, model: state.activeProviderModel }
    : null;
  for (const first of [current, selected]) {
    if (first?.kind !== 'provider' || chain.some((c) => c.kind === 'provider' && c.providerId === first.providerId)) continue;
    if (!requireVision || isVisionCapableProviderModel(first.providerId, first.model)) chain.push(first);
  }

  for (const provider of state.providers) {
    if (!provider.has_key) continue;
    if (chain.some((c) => c.kind === 'provider' && c.providerId === provider.id)) continue;

    const models = state.providerModels[provider.id] ?? [];
    if (models.length === 0) continue;

    if (!requireVision) {
      const preferred = state.lastModelForProvider[provider.id];
      const modelId = preferred && models.some((m) => m.id === preferred) ? preferred : models[0].id;
      chain.push({ kind: 'provider', providerId: provider.id, model: modelId });
      continue;
    }

    const preferred = state.lastModelForProvider[provider.id];
    const preferredIsVision = preferred && isVisionCapableProviderModel(provider.id, preferred);
    const visionModel = preferredIsVision ? preferred : models.find((m) => isVisionCapableProviderModel(provider.id, m.id))?.id;
    if (visionModel) chain.push({ kind: 'provider', providerId: provider.id, model: visionModel });
  }

  return chain;
}

/** The targets a chat turn tries, in order. A matched dispatch policy replaces
 * the provider chain. A local model has no stand-in: what it was given may be
 * there because it must not leave this computer. */
export function attemptSequence({ primary, policySequence, requireVision, failoverEnabled }: {
  primary: ResolvedTarget;
  policySequence: ResolvedTarget[] | null;
  requireVision: boolean;
  failoverEnabled: boolean;
}): ResolvedTarget[] {
  if (!failoverEnabled) return [primary];
  if (policySequence) return policySequence;
  if (primary.kind !== 'provider') return [primary];
  return [
    primary,
    ...buildFailoverChain(requireVision, primary).filter(
      (candidate) =>
        !(
          candidate.kind === 'provider'
          && candidate.providerId === primary.providerId
          && candidate.model === primary.model
        ),
    ),
  ];
}

/** Whether `candidate` may go on with the work of a provider that failed: another
 * model of that provider would most likely fail the same way. */
function canStandIn(candidate: ResolvedTarget, failedProviderId: string, taskClass: RoutingTaskClass): boolean {
  if (candidate.kind !== 'provider' || candidate.providerId === failedProviderId) return false;
  if (snapshotForResolvedTarget(candidate)?.capabilities.toolCalling.state === 'no') return false;
  try {
    assertRoutingSensitivity(candidate, taskClass);
    return true;
  } catch {
    return false;
  }
}

/** A provider that the resident runner may go on with. */
export interface StandIn {
  snapshot: ModelTargetSnapshot;
  pictures: boolean;
  effort: string | null;
  limitTokens: number | null;
}

/** Who may take over a chat turn in the resident runner, in the order in which
 * they are asked for. The runner takes the first that can go on with what the
 * turn has become by then: only it knows whether a tool has added a picture, so
 * a provider whose usual model sees none is also listed with one that does. */
export function standInsForRunner({ primary, policySequence }: {
  primary: ResolvedTarget;
  /** The order of a matched dispatch policy, which replaces the usual one. */
  policySequence: ResolvedTarget[] | null;
}): StandIn[] {
  if (primary.kind !== 'provider' || !useSettingsStore.getState().autoFailoverEnabled) return [];
  const candidates = policySequence ?? [...buildFailoverChain(false), ...buildFailoverChain(true)];
  const standIns = new Map<string, StandIn>();
  for (const candidate of candidates) {
    if (candidate.kind !== 'provider' || !canStandIn(candidate, primary.providerId, 'chat')) continue;
    const snapshot = snapshotForResolvedTarget(candidate);
    if (!snapshot || standIns.has(snapshot.key)) continue;
    const model = useModelStore.getState().providerModels[candidate.providerId]
      ?.find((entry) => entry.id === candidate.model);
    standIns.set(snapshot.key, {
      snapshot,
      pictures: isVisionCapableProviderModel(candidate.providerId, candidate.model),
      effort: effortForTarget(candidate) ?? null,
      limitTokens: model?.context_length || null,
    });
  }
  return [...standIns.values()].slice(0, MAX_STAND_INS);
}

/** One recovery, as the run's record names it. `from` and `to` are the same for
 * `local_readiness`. */
export interface RecoveryAttempt {
  kind: 'alternate_target' | 'local_readiness';
  from: string;
  to: string;
  reason: string;
}

export interface RecoverableTargetOptions {
  /** The run sends images, so a stand-in has to see them. */
  requireVision: boolean;
  /** No stand-in, only a wait for the same local model. */
  sameModelOnly?: boolean;
  /** The dispatch class whose local-only policy the run has to keep. */
  taskClass: RoutingTaskClass;
  signal: AbortSignal;
  /** Called before the second request goes out. */
  onRecovery: (recovery: RecoveryAttempt, target: ResolvedTarget) => void;
}

/** The runner refuses a turn with more. */
const MAX_STAND_INS = 64;

/** A managed start reports its own failure after a minute. This is only for one
 * that never reports, such as a first MLX start that downloads its runtime. */
const LOCAL_START_LIMIT_MS = 5 * 60_000;
const OLLAMA_START_LIMIT_MS = 15_000;
const OLLAMA_POLL_MS = 500;

/** How a server that is not up yet fails: no connection in any of the webviews,
 * or llama-server's 503 while it loads the model. */
const NOT_UP_PATTERN =
  /failed to fetch|load failed|networkerror|fetch failed|network connection was lost|could not connect|connection refused|request failed \(503\b/i;

const STOPPED: AttemptResult = { content: '', toolCalls: [], streamError: null, contentStarted: false };

/** The target of one background run. It never changes the model that is selected
 * in the app, and after a recovery the run stays on the new target. */
export class RecoverableTarget {
  current: ResolvedTarget;
  private recovered = false;
  private readonly local: { path: string; name: string } | null;

  constructor(target: ResolvedTarget, private readonly options: RecoverableTargetOptions) {
    this.current = target;
    const snapshot = target.kind === 'local' ? snapshotForBackgroundRun(target) : null;
    this.local = snapshot?.kind === 'local' ? { path: snapshot.modelPath, name: snapshot.displayName } : null;
  }

  /** Sends one request, and once per run a second one if the first failed before
   * content. Throws if a local-only policy forbids the run's model.
   * `beforeRetry` may throw to forbid the second request; `sent` is false if the first
   * request never went out because the local model was still starting. */
  async request(
    send: (target: ResolvedTarget) => Promise<AttemptResult>,
    beforeRetry?: (failed: AttemptResult, sent: boolean) => Promise<void>,
  ): Promise<AttemptResult> {
    const { signal } = this.options;
    // Before every request: the policy may have been turned on during the run.
    assertRoutingSensitivity(this.current, this.options.taskClass);
    const starting = !this.recovered && this.localStatus() === 'starting';
    const first: AttemptResult = starting
      ? { ...STOPPED, streamError: `${this.local?.name} was still starting.` }
      : await send(this.current);
    if (signal.aborted) return starting ? STOPPED : first;
    // A refusal is this app's own decision. Another provider would be a way around it.
    if (this.recovered || first.refused || !failedBeforeContent(first)) return first;
    const reason = first.streamError ?? '';
    const next = this.nextTarget(reason);
    if (!next) return first;

    this.recovered = true;
    await beforeRetry?.(first, !starting);
    if (signal.aborted) return STOPPED;
    this.options.onRecovery(
      { kind: next.kind, from: recordedLabel(this.current), to: recordedLabel(next.target), reason },
      next.target,
    );
    try {
      this.current = next.ready ? await next.ready() : next.target;
    } catch (error) {
      if (signal.aborted) return STOPPED;
      const notReady = errorMessage(error);
      // Without `usage`: `beforeRetry` has counted it.
      return { ...STOPPED, streamError: starting ? notReady : `${reason} ${notReady}` };
    }
    return signal.aborted ? STOPPED : send(this.current);
  }

  private nextTarget(error: string): {
    kind: RecoveryAttempt['kind'];
    target: ResolvedTarget;
    ready?: () => Promise<ResolvedTarget>;
  } | null {
    const target = this.current;
    if (target.kind === 'provider') {
      const alternate = this.alternateProvider(target.providerId);
      return alternate && { kind: 'alternate_target', target: alternate };
    }
    if (target.kind === 'ollama') {
      if (!NOT_UP_PATTERN.test(error)) return null;
      return {
        kind: 'local_readiness',
        target,
        ready: async () => {
          await ollamaReachable(this.options.signal);
          return target;
        },
      };
    }
    const { local } = this;
    const status = this.localStatus();
    if (!local || (status !== 'starting' && !(status === 'ready' && NOT_UP_PATTERN.test(error)))) return null;
    return {
      kind: 'local_readiness',
      target,
      ready: async () => {
        await this.localStartEnded();
        const ended = this.localStatus();
        if (ended === 'replaced') throw new Error(`Another local model was started instead of ${local.name}.`);
        if (ended !== 'ready') throw new Error(describeMissingTargetSnapshot(target));
        // "Ready" may have been said of an earlier start, so the runtime itself
        // has to name this model. The port may also be another one now.
        return { ...target, baseUrl: await resolveLoadedLocalEndpoint(local.path, local.name) };
      },
    };
  }

  /** The first other provider that can do this run's work. */
  private alternateProvider(failedProviderId: string): ResolvedTarget | null {
    if (!useSettingsStore.getState().autoFailoverEnabled) return null;
    const { requireVision, sameModelOnly, taskClass } = this.options;
    if (sameModelOnly) return null;
    return buildFailoverChain(requireVision)
      .find((candidate) => canStandIn(candidate, failedProviderId, taskClass)) ?? null;
  }

  private localStatus() {
    if (!this.local) return null;
    const { active, llamaStatus, servedLocal } = useModelStore.getState();
    // The model of a chat, which runs next to the one selected in the app.
    const served = servedLocal[this.local.path];
    if (served && active?.path !== this.local.path) return served.status;
    // Without a selection, the model is one that Runtime Hub holds ready.
    if (!active) return 'ready';
    return active.path === this.local.path ? llamaStatus : 'replaced';
  }

  /** Resolves when the model is no longer starting, whatever became of it. */
  private async localStartEnded(): Promise<void> {
    const { signal } = this.options;
    if (this.localStatus() !== 'starting') return;
    await new Promise<void>((resolve) => {
      const end = () => {
        unsubscribe();
        clearTimeout(limit);
        signal.removeEventListener('abort', end);
        resolve();
      };
      const unsubscribe = useModelStore.subscribe(() => {
        if (this.localStatus() !== 'starting') end();
      });
      const limit = setTimeout(end, LOCAL_START_LIMIT_MS);
      signal.addEventListener('abort', end, { once: true });
    });
  }
}

/** The name a run's record gives this target, see `modelTargetToRunWire`. */
function recordedLabel(target: ResolvedTarget): string {
  const snapshot = snapshotForBackgroundRun(target);
  return snapshot ? `${snapshot.label} · ${snapshot.displayName}` : targetLabel(target);
}

async function ollamaReachable(signal: AbortSignal): Promise<void> {
  const deadline = Date.now() + OLLAMA_START_LIMIT_MS;
  while (!signal.aborted) {
    const status = await invoke<{ reachable: boolean }>('ollama_status').catch(() => null);
    if (status?.reachable) return;
    if (Date.now() >= deadline) break;
    await new Promise((resolve) => setTimeout(resolve, OLLAMA_POLL_MS));
  }
  throw new Error('Ollama is not running.');
}
