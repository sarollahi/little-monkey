import { Suspense, useEffect, useMemo, useState } from "react";
import { lazy } from "../../app/lazy";
import { open, save } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Activity, Ban, Cloud, FolderPlus, KeyRound, Loader2, Play, Power, RefreshCw, RotateCw, ShieldAlert, Smartphone, Square, Trash2, Wrench } from "lucide-react";
import { confirmAction } from "../../lib/confirmAction";
import {
  backpressureGate,
  backpressureMessage,
  backpressureOf,
  type BackpressureState,
  daemonEnsure,
  daemonInstall,
  daemonKillSwitch,
  daemonQueue,
  daemonStart,
  daemonStatus,
  daemonStop,
  daemonTriggers,
  daemonUninstall,
  MAX_REMOTE_ARTIFACT_BYTES,
  DEVICE_CAPABILITIES,
  remoteAudit,
  remoteDeviceCancel,
  remoteDeviceGrant,
  remoteDeviceList,
  type RemoteDeviceCommandRow,
  type RemoteDeviceRow,
  remoteHostConfigure,
  remoteHostDisable,
  remoteHostStatus,
  remotePairCreate,
  remoteWorkspaceId,
  type RemotePairCreated,
  remotePairList,
  remotePairRevoke,
  remotePairRotate,
  remotePushConfigure,
  remotePushDisable,
  remotePushStatus,
  type RemotePushStatus,
  remotePushTest,
  type DaemonQueueRequest,
  type DaemonStatus,
  validateDaemonQueuePolicy,
  validateRemotePairRequest,
} from "../../lib/daemonClient";
import { useRecipeStore } from "../../store/recipeStore";
import { useRunStore } from "../../store/runStore";
import { Button, Tabs, Phrase } from "../ui";
// The dedicated swarm and MCP management surface is intentionally split out
// of the SettingsModal chunk to respect the production bundle budget.
const SwarmPanel = lazy(() => import("./SwarmPanel").then(mod => ({ default: mod.SwarmPanel })));
import { errorMessage } from "../../lib/errors";
import { translate, useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";
import { wordFor } from "../../lib/i18n/words";

function errorText(error: unknown) { return errorMessage(error); }

// The wire tokens in the operator's words. Kept as a lookup rather than
// prettified from the token, because "promptable" reads as jargon and
// "not_required" reads as a bug.
const PERMISSION_WORD_KEYS: Record<string, string> = {
  granted: "BackgroundAgentsPanel.granted",
  denied: "BackgroundAgentsPanel.denied",
  promptable: "BackgroundAgentsPanel.needsPermission",
  undetermined: "BackgroundAgentsPanel.needsPermission",
  not_required: "BackgroundAgentsPanel.notRequired",
  unsupported: "BackgroundAgentsPanel.unsupported",
};

const READINESS_WORD_KEYS: Record<string, string> = {
  ready: "BackgroundAgentsPanel.ready",
  foreground_required: "BackgroundAgentsPanel.needsTheDeviceInFront",
  interaction_required: "BackgroundAgentsPanel.needsUserInteraction",
  armed_required: "BackgroundAgentsPanel.needsScreenSharingArmed",
  unavailable: "BackgroundAgentsPanel.unavailable",
};

/** A token this list does not know yet is shown as it came. */
function worded(keys: Record<string, string>, token: string | null | undefined): string {
  if (!token) return translate("BackgroundAgentsPanel.notReported");
  return keys[token] ? translate(keys[token]) : token;
}

/** What a command is actually doing, in words that do not overclaim.
 *
 * `running` with a cancellation asked for is not "cancelled" — the effect may
 * already have happened — and a command whose device started it and never
 * reported is not a plain failure, it is an outcome nobody can prove. */
function commandStateWord(command: RemoteDeviceCommandRow): string {
  if (command.state === "running" && command.cancel_requested) return "running — cancellation asked for";
  if (command.state === "running" && command.execution_id) return "running on the device";
  if (command.state === "failed" && command.error?.includes("execution_outcome_unknown_after_restart")) {
    return "outcome unknown — the action was not repeated";
  }
  if (command.state === "failed" && command.error?.includes("unproven")) {
    return "outcome unknown — the action was not repeated";
  }
  return command.state;
}

function backpressureStateLabel(t: ReturnType<typeof useT>["t"], state: BackpressureState): string {
  if (state === "closed") return t("BackgroundAgentsPanel.backpressureClosed");
  if (state === "slow") return t("BackgroundAgentsPanel.backpressureSlow");
  return t("BackgroundAgentsPanel.backpressureAccepting");
}

/** Four pixels for each module, with the quiet zone of four modules on either
 * side. Squeezed to a fixed size, a dense code had modules of two and of three
 * pixels, and a scanner could fail on it. Four stay whole at the display
 * scales of 125 % and 150 % as well. */
function pairingCodeSize(modules: number) {
  return (modules + 8) * 4;
}

/** As a ref: once, when the element appears, and only as far as needed. */
function bringIntoView(element: HTMLElement | null) {
  element?.scrollIntoView?.({ block: "nearest" });
}

export function BackgroundAgentsPanel() {
  const { t } = useT();
  const [tab, setTab] = useState<"daemon" | "queue" | "remote" | "swarm">("daemon");
  const [status, setStatus] = useState<DaemonStatus | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [errorOf, setErrorOf] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const recipes = useRecipeStore((state) => state.recipes);
  const refreshRecipes = useRecipeStore((state) => state.refresh);
  // Reuse the shared durable-run store (same source the Runs view uses) rather
  // than a bespoke listing mechanism; filter it down to control sessions.
  const runs = useRunStore((state) => state.runs);
  const eventsByRun = useRunStore((state) => state.eventsByRun);
  const selectedRunId = useRunStore((state) => state.selectedRunId);
  const refreshRuns = useRunStore((state) => state.refresh);
  const selectRun = useRunStore((state) => state.selectRun);
  const controlSessions = useMemo(
    () => runs.filter((run) => run.spec.kind === "remote_desktop_control").slice(0, 25),
    [runs],
  );
  const [install, setInstall] = useState({ concurrency: 2, maxQueue: 100, retentionDays: 30, webhookPort: "", notifications: true });
  const [queue, setQueue] = useState<DaemonQueueRequest>({ recipe: "", runKey: null, priority: 0, maxAttempts: 1, maxRuntimeSeconds: 3600, maxMemoryMb: null, ownedWorktree: false, repository: null, branchPrefix: "codex/background/", allowedRemotes: ["origin"], allowCommit: true, allowPush: false, allowCreatePullRequest: false, allowReviewComment: false });
  const [triggers, setTriggers] = useState<unknown>(null);
  const [remote, setRemote] = useState({ listen: "127.0.0.1:48321", advertiseUrl: "https://127.0.0.1:48321", tlsCertificate: "", tlsPrivateKey: "" });
  const [remoteStatus, setRemoteStatus] = useState<Record<string, unknown> | null>(null);
  const [devices, setDevices] = useState("");
  const [pair, setPair] = useState({ expiresMinutes: 15, actions: ["view-runs", "view-events", "read-artifacts"], mobileCapabilities: [] as string[], deviceCapabilities: [] as string[], runIds: "", workspaceIds: "", maxArtifactBytes: 8 * 1024 * 1024 });
  const [audit, setAudit] = useState<unknown>(null);
  const [deviceId, setDeviceId] = useState("");
  const [deviceRows, setDeviceRows] = useState<RemoteDeviceRow[] | null>(null);
  // The last invitation created in this session, so its compact code can be
  // scanned. Held in memory only and cleared by hand: it carries a one-time
  // token, and persisting it would leave a live pairing secret in app state.
  const [created, setCreated] = useState<RemotePairCreated | null>(null);
  const [push, setPush] = useState<RemotePushStatus | null>(null);
  const [pushForm, setPushForm] = useState({ webPush: true, vapidSubject: "", projectId: "", serviceAccount: "", includeDetail: false });
  // Edits in progress, keyed by device. Applied only on Save, so a mis-click
  // on a checkbox never grants a camera.
  const [grantDraft, setGrantDraft] = useState<Record<string, string[]>>({});

  // Absent on an older daemon, which `backpressureOf` reads as accepting — a
  // signal this build cannot see must never become a refusal.
  const backpressure = useMemo(() => backpressureOf(status), [status]);
  const queueGate = useMemo(() => backpressureGate(backpressure, "batch"), [backpressure]);
  const queueBackpressureMessage = useMemo(
    () => backpressureMessage(
      backpressure,
      t("BackgroundAgentsPanel.backpressureFallbackDetail"),
      (retryAfterMs) => t("BackgroundAgentsPanel.backpressureRetryHint", { seconds: Math.round(retryAfterMs / 1_000) }),
    ),
    [backpressure, t],
  );

  const queueWarnings = useMemo(() => validateDaemonQueuePolicy(queue), [queue]);
  const pairRequest = useMemo(() => ({
    expiresMinutes: pair.expiresMinutes,
    actions: pair.actions,
    runIds: [...new Set(pair.runIds.split(",").map((value) => value.trim()).filter(Boolean))],
    workspaceIds: [...new Set(pair.workspaceIds.split(",").map((value) => value.trim()).filter(Boolean))],
    maxArtifactBytes: pair.maxArtifactBytes,
    mobileCapabilities: pair.mobileCapabilities,
    deviceCapabilities: pair.deviceCapabilities,
  }), [pair]);
  const pairWarnings = useMemo(() => validateRemotePairRequest(pairRequest), [pairRequest]);

  async function refresh() {
    try { setStatus(await daemonStatus()); } catch (cause) { setError(errorText(cause)); }
  }

  useEffect(() => { void refresh(); void refreshRecipes(); }, [refreshRecipes]);
  useEffect(() => { if (tab === "remote") void refreshRuns(); }, [tab, refreshRuns]);
  useEffect(() => {
    if (!status?.serviceRunning) return;
    const timer = window.setInterval(() => void refresh(), 2_000);
    return () => window.clearInterval(timer);
  }, [status?.serviceRunning]);

  async function act(name: string, action: () => Promise<unknown>, after?: (value: unknown) => void) {
    setBusy(name); setError(null); setErrorOf(name); setNotice(null);
    try { const value = await action(); setNotice(typeof value === "string" ? value : t("BackgroundAgentsPanel.completed", { name })); after?.(value); await refresh(); }
    catch (cause) { setError(errorText(cause)); }
    finally { setBusy(null); }
  }

  async function chooseFile(kind: "certificate" | "key") {
    const path = await open({ multiple: false, directory: false, filters: [{ name: "PEM", extensions: ["pem", "crt", "cer", "key"] }] });
    if (typeof path === "string") setRemote((value) => ({ ...value, [kind === "certificate" ? "tlsCertificate" : "tlsPrivateKey"]: path }));
  }

  // This page is long. A refused invitation has to say so where it was asked
  // for: at the end of the page it looked as if nothing had happened.
  const pairError = errorOf === "pair invitation" || errorOf === "pair workspace" ? error : null;

  // A phone scans the code. Only `pair-accept` on another computer reads a file.
  async function createInvitation(asFile: boolean) {
    const output = asFile ? await save({ defaultPath: "little-monkey-pairing.json", filters: [{ name: "JSON", extensions: ["json"] }] }) : undefined;
    if (output === null) return;
    await act("pair invitation", () => remotePairCreate({ ...pairRequest, output }), (value) => setCreated(value as RemotePairCreated));
  }

  // An invitation names a workspace by an id that is derived from its path.
  async function addPairWorkspace() {
    const folder = await open({ multiple: false, directory: true });
    if (typeof folder !== "string") return;
    await act("pair workspace", () => remoteWorkspaceId(folder), (value) => {
      setNotice(null);
      setPair((current) => ({ ...current, workspaceIds: [...new Set([...current.workspaceIds.split(",").map((id) => id.trim()).filter(Boolean), String(value)])].join(", ") }));
    });
  }

  const enabledActions = ["view-runs", "view-events", "read-artifacts", "approve", "cancel", "kill", "control-desktop"];
  async function refreshDevices() {
    await act("devices", remoteDeviceList, (value) => {
      const rows = (value as { devices?: RemoteDeviceRow[] })?.devices ?? [];
      setDeviceRows(rows);
      setGrantDraft(Object.fromEntries(rows.map((row) => [row.device_id, row.granted.filter((capability) => (DEVICE_CAPABILITIES as readonly string[]).includes(capability))])));
    });
  }
  async function refreshPush() {
    await act("push status", remotePushStatus, (value) => setPush(value as RemotePushStatus));
  }
  // Must stay in sync with `daemon_commands.rs`'s `allowed_mobile` list and
  // the CLI's `PairMobileCapability`.
  const MOBILE_CAPABILITIES = ["view-sessions", "chat", "view-tasks", "run-workflows", "capture"];
  const controller = typeof remoteStatus?.advertise_url === "string" ? `${remoteStatus.advertise_url.replace(/\/$/, "")}/remote` : null;

  return (
    <section className="flex flex-col gap-4">
      <div><h3 className="text-sm font-semibold text-foreground">{t("BackgroundAgentsPanel.backgroundAgentsUserOwnedHandoff")}</h3><p className="mt-1 text-xs leading-5 text-muted">{t("BackgroundAgentsPanel.residentExecutionServicePartLittle")}</p></div>
      <Tabs tabs={[{ id: "daemon", label: t("BackgroundAgentsPanel.service") }, { id: "queue", label: t("BackgroundAgentsPanel.queueRun") }, { id: "remote", label: t("BackgroundAgentsPanel.remoteHandoff") }, { id: "swarm", label: t("BackgroundAgentsPanel.agentSwarms") }]} active={tab} onChange={(id) => setTab(id as typeof tab)} />

      {tab === "swarm" && <Suspense fallback={<p className="text-xs text-muted">{t("BackgroundAgentsPanel.loadingSwarmSettings")}</p>}><SwarmPanel /></Suspense>}

      {tab === "daemon" && <>
        <div className="grid grid-cols-2 gap-2 md:grid-cols-4">
          {[[t("BackgroundAgentsPanel.service"), status?.serviceRunning ? t("BackgroundAgentsPanel.running") : status?.installed ? t("BackgroundAgentsPanel.stopped") : t("BackgroundAgentsPanel.notInstalled")], [t("BackgroundAgentsPanel.heartbeat"), status?.heartbeatFresh ? t("BackgroundAgentsPanel.healthy") : t("BackgroundAgentsPanel.offline")], [t("BackgroundAgentsPanel.active"), status?.active ?? 0], [t("BackgroundAgentsPanel.waitingApproval"), status?.waitingApproval ?? 0], [t("BackgroundAgentsPanel.queued"), status?.queued ?? 0], [t("BackgroundAgentsPanel.paused"), status?.paused ?? 0], ["PID", status?.pid ?? "—"], [t("BackgroundAgentsPanel.killSwitch"), status?.killSwitch ? t("BackgroundAgentsPanel.engaged") : t("BackgroundAgentsPanel.released")], [t("BackgroundAgentsPanel.backpressureLabel"), backpressureStateLabel(t, backpressure.state)], [t("BackgroundAgentsPanel.backpressureQueueLabel"), `${backpressure.queueDepth}/${backpressure.queueCapacity || "—"}`]].map(([label, value]) => <div key={String(label)} className="rounded-lg border border-border bg-surface p-3"><p className="text-[11px] text-faint">{label}</p><p className="mt-1 text-sm font-medium text-foreground">{value}</p></div>)}
        </div>
        {/* The same repair the app runs at launch and chat offers when a turn
            cannot be routed: install if missing, republish and restart if the
            service was left behind by a previous app version, start if
            stopped, nothing if healthy. Always available, because "it is
            installed and running" is exactly what an operator comes here to
            re-establish. */}
        <div className="flex flex-wrap items-center gap-2 rounded-lg border border-border bg-surface p-3">
          <Button variant="primary" disabled={busy !== null} onClick={() => void act("repair", daemonEnsure)}><Wrench size={14} /> {t("BackgroundAgentsPanel.repairService")}</Button>
          <p className="text-[11px] leading-4 text-muted">{t("BackgroundAgentsPanel.restoresServiceVersionAppShips")}</p>
        </div>
        {!status?.installed ? <div className="rounded-lg border border-border bg-surface p-3">
          <h4 className="text-xs font-semibold text-foreground">{t("BackgroundAgentsPanel.installCustomLimits")}</h4>
          <p className="mt-1 text-[11px] leading-4 text-muted">{t("BackgroundAgentsPanel.repairAboveInstallsDefaultsUse")}</p>
          <div className="mt-3 grid gap-2 sm:grid-cols-2"><label className="text-xs text-muted">{t("BackgroundAgentsPanel.concurrency")}<input type="number" min={1} max={32} value={install.concurrency} onChange={(event) => setInstall({ ...install, concurrency: Number(event.target.value) })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label><label className="text-xs text-muted">{t("BackgroundAgentsPanel.maxQueue")}<input type="number" min={1} value={install.maxQueue} onChange={(event) => setInstall({ ...install, maxQueue: Number(event.target.value) })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label><label className="text-xs text-muted">{t("BackgroundAgentsPanel.retentionDays")}<input type="number" min={1} value={install.retentionDays} onChange={(event) => setInstall({ ...install, retentionDays: Number(event.target.value) })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label><label className="text-xs text-muted">{t("BackgroundAgentsPanel.loopbackWebhookPortOptional")}<input value={install.webhookPort} onChange={(event) => setInstall({ ...install, webhookPort: event.target.value })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label></div>
          <label className="mt-3 flex gap-2 text-xs text-muted"><input type="checkbox" checked={install.notifications} onChange={(event) => setInstall({ ...install, notifications: event.target.checked })} /> {t("BackgroundAgentsPanel.notifications")}</label>
          <Button className="mt-3" variant="primary" disabled={busy !== null} onClick={() => void act("install", () => daemonInstall({ concurrency: install.concurrency, maxQueue: install.maxQueue, retentionDays: install.retentionDays, webhookPort: install.webhookPort ? Number(install.webhookPort) : null, notifications: install.notifications }))}><Power size={14} /> {t("BackgroundAgentsPanel.installService")}</Button>
        </div> : <div className="flex flex-wrap gap-2"><Button disabled={busy !== null || Boolean(status.serviceRunning)} onClick={() => void act("start", daemonStart)}><Play size={14} /> {t("BackgroundAgentsPanel.start")}</Button><Button disabled={busy !== null || !status.serviceRunning} onClick={() => void act("stop", daemonStop)}><Square size={14} /> {t("BackgroundAgentsPanel.stopSafely")}</Button><Button variant={status.killSwitch ? "secondary" : "danger"} disabled={busy !== null} onClick={() => void act("kill switch", () => daemonKillSwitch(!status.killSwitch))}><ShieldAlert size={14} /> {status.killSwitch ? t("BackgroundAgentsPanel.releaseKillSwitch") : t("BackgroundAgentsPanel.engageKillSwitch")}</Button><Button variant="danger" disabled={busy !== null || status.serviceRunning} onClick={async () => { if (await confirmAction(t("BackgroundAgentsPanel.uninstallCurrentUserDaemonService"))) void act("uninstall", () => daemonUninstall(false)); }}><Trash2 size={14} /> {t("BackgroundAgentsPanel.uninstallService")}</Button><Button disabled={busy !== null} onClick={() => void act("triggers", daemonTriggers, setTriggers)}><RefreshCw size={14} /> {t("BackgroundAgentsPanel.inspectTriggers")}</Button></div>}
        {status?.installed && <p className="text-[11px] leading-4 text-muted">{t("BackgroundAgentsPanel.stoppingServiceAlsoStopsDesktop")}</p>}
        {triggers !== null && <pre className="max-h-64 overflow-auto rounded-lg border border-border bg-surface p-3 text-[10px] text-muted">{JSON.stringify(triggers, null, 2)}</pre>}
      </>}

      {tab === "queue" && <div className="rounded-lg border border-border bg-surface p-3">
        <label className="text-xs text-muted">{t("BackgroundAgentsPanel.immutableRecipe")}<select value={queue.recipe} onChange={(event) => setQueue({ ...queue, recipe: event.target.value })} className="mt-1 w-full rounded-md border border-border bg-background p-2 text-foreground"><option value="">{t("BackgroundAgentsPanel.selectValidRecipe")}</option>{recipes.filter((entry) => entry.recipe && !entry.error).map((entry) => <option key={entry.path} value={entry.path}>{entry.recipe?.name} · {wordFor(entry.source)}</option>)}</select></label>
        <div className="mt-3 grid gap-2 sm:grid-cols-3"><label className="text-xs text-muted">{t("BackgroundAgentsPanel.maxAttempts")}<input type="number" min={1} max={100} value={queue.maxAttempts} onChange={(event) => setQueue({ ...queue, maxAttempts: Number(event.target.value) })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label><label className="text-xs text-muted">{t("BackgroundAgentsPanel.maxRuntimeSeconds")}<input type="number" min={1} value={queue.maxRuntimeSeconds} onChange={(event) => setQueue({ ...queue, maxRuntimeSeconds: Number(event.target.value) })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label><label className="text-xs text-muted">{t("BackgroundAgentsPanel.maxMemoryMib")}<input value={queue.maxMemoryMb ?? ""} onChange={(event) => setQueue({ ...queue, maxMemoryMb: event.target.value ? Number(event.target.value) : null })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label></div>
        <label className="mt-3 flex gap-2 text-xs text-muted"><input type="checkbox" checked={queue.ownedWorktree} onChange={(event) => setQueue({ ...queue, ownedWorktree: event.target.checked })} /> {t("BackgroundAgentsPanel.requireDaemonOwnedIsolatedWorktree")}</label>
        {queue.ownedWorktree && <div className="mt-2 grid gap-2 sm:grid-cols-2"><label className="text-xs text-muted">{t("BackgroundAgentsPanel.repository")}<input value={queue.repository ?? ""} onChange={(event) => setQueue({ ...queue, repository: event.target.value || null })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label><label className="text-xs text-muted">{t("BackgroundAgentsPanel.protectedBranchPrefix")}<input value={queue.branchPrefix} onChange={(event) => setQueue({ ...queue, branchPrefix: event.target.value })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label></div>}
        <div className="mt-3 flex flex-wrap gap-4 text-xs text-muted">{[["allowPush", t("BackgroundAgentsPanel.pushOwnedBranch")], ["allowCreatePullRequest", t("BackgroundAgentsPanel.createDraftPr")], ["allowReviewComment", t("BackgroundAgentsPanel.publishReviewComments")]].map(([key, label]) => <label key={key} className="flex gap-2"><input type="checkbox" checked={Boolean(queue[key as keyof DaemonQueueRequest])} onChange={(event) => setQueue({ ...queue, [key]: event.target.checked })} /> {label}</label>)}</div>
        {queueWarnings.map((warning) => <p key={warning} role="alert" className="mt-2 text-xs text-warning">{warning}</p>)}
        {/* K8 backpressure, as a BATCH producer. Nobody is watching a queued
            job, so `slow` — the state that exists precisely for a producer with
            a choice — defers it behind an explicit override instead of adding
            to a queue the daemon just asked us to stop feeding. `closed`
            disables the button outright: the daemon's `enqueue` refuses there,
            and attempting it would replace this actionable sentence with a
            generic error. The sentence itself is the daemon's own `detail`,
            shown verbatim — never parsed, never paraphrased. */}
        {!queueGate.proceed && <p role="alert" className="mt-2 text-xs text-warning">{queueBackpressureMessage}</p>}
        <Button className="mt-3" variant="primary" disabled={!status?.serviceRunning || !queue.recipe || queueWarnings.length > 0 || busy !== null || (!queueGate.proceed && !queueGate.deferrable)} onClick={async () => { if (queueGate.deferrable && !(await confirmAction(t("BackgroundAgentsPanel.backpressureQueueAnywayConfirm", { detail: queueBackpressureMessage })))) return; const writes = queue.allowPush || queue.allowCreatePullRequest || queue.allowReviewComment; if (!writes || await confirmAction(t("BackgroundAgentsPanel.queueBackgroundJobDisplayedGit"))) void act("queue", () => daemonQueue(queue)); }}><Activity size={14} /> {t("BackgroundAgentsPanel.queueDurableRun")}</Button>
      </div>}

      {tab === "remote" && <>
        <div className="rounded-lg border border-border bg-surface p-3"><h4 className="text-xs font-semibold text-foreground">{t("BackgroundAgentsPanel.runnerOwnedTlsHost")}</h4><p className="mt-1 text-xs text-muted">{t("BackgroundAgentsPanel.useCertificateValidAdvertisedTailscale")}</p>
          <div className="mt-3 grid gap-2 sm:grid-cols-2"><label className="text-xs text-muted">{t("BackgroundAgentsPanel.listenAddress")}<input value={remote.listen} onChange={(event) => setRemote({ ...remote, listen: event.target.value })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label><label className="text-xs text-muted">{t("BackgroundAgentsPanel.advertisedHttpsUrl")}<input value={remote.advertiseUrl} onChange={(event) => setRemote({ ...remote, advertiseUrl: event.target.value })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label></div>
          <div className="mt-2 flex flex-wrap gap-2"><Button size="sm" onClick={() => void chooseFile("certificate")}>{t("BackgroundAgentsPanel.certificate")}</Button><span className="max-w-xs truncate text-[10px] text-faint">{remote.tlsCertificate || t("BackgroundAgentsPanel.none")}</span><Button size="sm" onClick={() => void chooseFile("key")}>{t("BackgroundAgentsPanel.privateKey")}</Button><span className="max-w-xs truncate text-[10px] text-faint">{remote.tlsPrivateKey || t("BackgroundAgentsPanel.none")}</span></div>
          <div className="mt-3 flex flex-wrap gap-2"><Button variant="primary" disabled={!remote.tlsCertificate || !remote.tlsPrivateKey || busy !== null} onClick={async () => { if (await confirmAction(t("BackgroundAgentsPanel.enableUserOwnedRemoteTls"))) void act("configure remote", () => remoteHostConfigure(remote), () => void remoteHostStatus().then(setRemoteStatus)); }}>{t("BackgroundAgentsPanel.configureHost")}</Button><Button disabled={busy !== null} onClick={() => void act("remote status", remoteHostStatus, (value) => setRemoteStatus(value as Record<string, unknown> | null))}>{t("BackgroundAgentsPanel.refreshStatus")}</Button><Button variant="danger" disabled={busy !== null} onClick={() => void act("disable remote", remoteHostDisable)}>{t("BackgroundAgentsPanel.disable")}</Button>{controller && <Button onClick={() => void openUrl(controller)}><Cloud size={14} /> {t("BackgroundAgentsPanel.openResponsiveController")}</Button>}</div>
          {remoteStatus && <pre className="mt-3 max-h-52 overflow-auto rounded-md bg-background p-2 text-[10px] text-muted">{JSON.stringify(remoteStatus, null, 2)}</pre>}
        </div>
        <div className="rounded-lg border border-border bg-surface p-3">
          <h4 className="text-xs font-semibold text-foreground">{t("BackgroundAgentsPanel.oneTimeScopedInvitation")}</h4>
          <p className="mt-1 text-[11px] leading-4 text-muted">{t("BackgroundAgentsPanel.everyInvitationMustNameExact")}</p>
          <div className="mt-2 flex flex-wrap gap-3">{enabledActions.map((action) => <label key={action} className="flex gap-1 text-xs text-muted"><input type="checkbox" checked={pair.actions.includes(action)} onChange={(event) => setPair({ ...pair, actions: event.target.checked ? [...pair.actions, action] : pair.actions.filter((value) => value !== action) })} /> {action}</label>)}</div>
          <div className="mt-2 grid gap-2 sm:grid-cols-2">
            <label className="text-xs text-muted">{t("BackgroundAgentsPanel.allowedRunIdsCommaSeparated")}<input value={pair.runIds} onChange={(event) => setPair({ ...pair, runIds: event.target.value })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label>
            <div><label className="block text-xs text-muted">{t("BackgroundAgentsPanel.allowedWorkspaceIds")}<input value={pair.workspaceIds} onChange={(event) => setPair({ ...pair, workspaceIds: event.target.value })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label><Button size="sm" className="mt-1" disabled={busy !== null} onClick={() => void addPairWorkspace()}><FolderPlus size={12} /> {t("KnowledgePanel.addFolderButton")}</Button></div>
            <label className="text-xs text-muted">{t("BackgroundAgentsPanel.expiresMinutes")}<input type="number" min={1} max={1440} value={pair.expiresMinutes} onChange={(event) => setPair({ ...pair, expiresMinutes: Number(event.target.value) })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label>
            <label className="text-xs text-muted">{t("BackgroundAgentsPanel.artifactLimitMib")}<input type="number" min={1} max={MAX_REMOTE_ARTIFACT_BYTES / (1024 * 1024)} value={pair.maxArtifactBytes / (1024 * 1024)} onChange={(event) => setPair({ ...pair, maxArtifactBytes: Number(event.target.value) * 1024 * 1024 })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label>
          </div>
          <div className="mt-3 rounded-md border border-border bg-background/40 p-2">
            <p className="text-[11px] font-medium text-foreground">{t("BackgroundAgentsPanel.mobileCompanionGrants")}</p>
            <p className="mt-0.5 text-[10px] leading-4 text-faint">{t("BackgroundAgentsPanel.additiveActionsAboveNeverWidening")}</p>
            <div className="mt-2 flex flex-wrap gap-3">
              {MOBILE_CAPABILITIES.map((capability) => (
                <label key={capability} className="flex gap-1 text-xs text-muted">
                  <input
                    type="checkbox"
                    checked={pair.mobileCapabilities.includes(capability)}
                    onChange={(event) => {
                      const next = new Set(pair.mobileCapabilities);
                      if (event.target.checked) {
                        next.add(capability);
                        // Mirror the node-side dependency rules so the
                        // invitation can never be rejected at create time.
                        if (capability === "chat") next.add("view-sessions");
                        if (capability === "run-workflows") next.add("view-tasks");
                      } else {
                        next.delete(capability);
                        if (capability === "view-sessions") next.delete("chat");
                        if (capability === "view-tasks") next.delete("run-workflows");
                      }
                      setPair({ ...pair, mobileCapabilities: [...next] });
                    }}
                  /> {capability}
                </label>
              ))}
            </div>
          </div>
          <div className="mt-3 rounded-md border border-border bg-background/40 p-2">
            <p className="text-[11px] font-medium text-foreground">{t("BackgroundAgentsPanel.deviceHardwareGrants")}</p>
            <p className="mt-0.5 text-[10px] leading-4 text-faint">{t("BackgroundAgentsPanel.whatRunnerMayAskDevices")}</p>
            <div className="mt-2 flex flex-wrap gap-3">
              {DEVICE_CAPABILITIES.map((capability) => (
                <label key={capability} className="flex gap-1 text-xs text-muted">
                  <input
                    type="checkbox"
                    checked={pair.deviceCapabilities.includes(capability)}
                    onChange={(event) => {
                      const next = new Set(pair.deviceCapabilities);
                      if (event.target.checked) {
                        next.add(capability);
                        // Mirrors the node's own rule: a continuous stream
                        // cannot be the only microphone grant, or revoking
                        // microphone capture would leave the microphone open.
                        if (capability === "voice_stream") next.add("microphone_capture");
                      } else {
                        next.delete(capability);
                        if (capability === "microphone_capture") next.delete("voice_stream");
                      }
                      setPair({ ...pair, deviceCapabilities: [...next] });
                    }}
                  /> {wordFor(capability)}
                </label>
              ))}
            </div>
          </div>
          {pairWarnings.map((warning) => <p key={warning} role="alert" className="mt-2 text-xs text-warning">{warning}</p>)}
          <div className="mt-3 flex flex-wrap gap-2">
            <Button disabled={pairWarnings.length > 0 || busy !== null} onClick={() => void createInvitation(false)}><KeyRound size={14} /> {t("BackgroundAgentsPanel.createInvitation")}</Button>
            <Button variant="ghost" disabled={pairWarnings.length > 0 || busy !== null} onClick={() => void createInvitation(true)}>{t("BackgroundAgentsPanel.saveInvitationFile")}</Button>
          </div>
          {pairError && <p ref={bringIntoView} role="alert" className="mt-2 rounded-md border border-danger/40 bg-danger/10 p-2 text-xs text-danger">{shownError(pairError)}</p>}
          {/* The same one-time token in three forms, because the three ways to
              get it onto a device are all legitimate: scan the code with a
              camera, paste the short URI, or transfer the JSON file. The code
              pins the certificate by SHA-256 fingerprint rather than carrying
              the PEM — that is what makes it small enough to scan, and it is
              the same value the full invitation is checked against. */}
          {created && <div ref={bringIntoView} className="mt-3 rounded-md border border-border bg-background/40 p-3">
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div>
                <p className="text-[11px] font-medium text-foreground">{t("BackgroundAgentsPanel.scanDevice")}</p>
                <p className="mt-0.5 text-[10px] leading-4 text-faint">{created.invitation_path ? t("BackgroundAgentsPanel.oneTimeExpiringStopsWorking", { value: new Date(created.expires_at_ms).toLocaleString(), invitationPath: created.invitation_path }) : t("BackgroundAgentsPanel.oneTimeExpiring", { value: new Date(created.expires_at_ms).toLocaleString() })}</p>
              </div>
              <Button size="sm" variant="ghost" onClick={() => setCreated(null)}>{t("BackgroundAgentsPanel.hideCode")}</Button>
            </div>
            <div className="mt-2 flex flex-wrap items-center gap-3">
              {/* A data-URI image rather than injected markup: this SVG is
                  rendered by the node, and an <img> cannot execute anything a
                  future change might put inside it. */}
              <img
                src={`data:image/svg+xml;base64,${btoa(created.qr_svg)}`}
                alt={t("BackgroundAgentsPanel.pairingCodeModulesSquare", { controllerUrl: created.controller_url, qrModules: created.qr_modules })}
                width={pairingCodeSize(created.qr_modules)}
                height={pairingCodeSize(created.qr_modules)}
                className="shrink-0 rounded bg-white"
              />
              <div className="min-w-48 flex-1">
                <p className="text-[10px] text-faint">{t("BackgroundAgentsPanel.pasteIntoControllersPairingField", { bootstrapBytes: created.bootstrap_bytes })}</p>
                <p className="mt-1 break-all font-mono text-[10px] text-muted">{created.bootstrap_uri}</p>
                <div className="mt-2 flex flex-wrap gap-2">
                  <Button size="sm" onClick={() => void navigator.clipboard.writeText(created.bootstrap_uri).then(() => setNotice(t("BackgroundAgentsPanel.pairingCodeCopiedOneTime")))}>{t("BackgroundAgentsPanel.copyCode")}</Button>
                  <Button size="sm" variant="ghost" onClick={() => void openUrl(created.controller_url)}>{t("BackgroundAgentsPanel.openController")}</Button>
                </div>
              </div>
            </div>
          </div>}
        </div>
        <div className="rounded-lg border border-border bg-surface p-3">
          <div className="flex items-center justify-between"><h4 className="text-xs font-semibold text-foreground">{t("BackgroundAgentsPanel.notificationsPairedDevices")}</h4><Button size="sm" disabled={busy !== null} onClick={() => void refreshPush()}><RefreshCw size={12} /> {t("BackgroundAgentsPanel.refresh")}</Button></div>
          {/* Everything here is the operator's own configuration. Little Monkey
              ships no push project, no key and no relay, and there is nowhere
              for a notification to go that this machine did not choose. */}
          <p className="mt-1 text-[11px] leading-4 text-muted">{t("BackgroundAgentsPanel.pushWakesDeviceSoCan")} <strong>{t("BackgroundAgentsPanel.webPushNeedsNoAccount")}</strong><Phrase text={t("BackgroundAgentsPanel.runnerMintsOwnVapidIdentity")} parts={{ your: <em>{t("BackgroundAgentsPanel.your")}</em> }} /></p>
          {push === null ? <p className="mt-2 text-[11px] text-faint">{t("BackgroundAgentsPanel.refreshReadRunnersPushConfiguration")}</p> : <>
            <dl className="mt-2 grid gap-1 text-[11px] sm:grid-cols-2">
              <div><dt className="text-faint">{t("BackgroundAgentsPanel.state")}</dt><dd className={push.enabled ? "text-foreground" : "text-muted"}>{!push.configured ? t("BackgroundAgentsPanel.notConfigured") : push.enabled ? t("BackgroundAgentsPanel.enabled", { backend: push.backend ?? "" }) : t("BackgroundAgentsPanel.configuredButOff", { backend: push.backend ?? "" })}</dd></div>
              <div><dt className="text-faint">{t("BackgroundAgentsPanel.contentLockScreen")}</dt><dd className={push.include_detail ? "text-warning" : "text-muted"}>{push.include_detail ? t("BackgroundAgentsPanel.specificsIncluded") : t("BackgroundAgentsPanel.withheldKindIdOnly")}</dd></div>
              <div><dt className="text-faint">{t("BackgroundAgentsPanel.registeredDevices")}</dt><dd className="text-muted">{push.registered_devices.length === 0 ? t("BackgroundAgentsPanel.none2") : push.registered_devices.map((entry) => `${entry.device_id} (${entry.backend})`).join(", ")}</dd></div>
              <div><dt className="text-faint">{t("BackgroundAgentsPanel.applicationServerKey")}</dt><dd className="break-all font-mono text-[10px] text-faint">{push.application_server_key ? `${push.application_server_key.slice(0, 24)}…` : t("BackgroundAgentsPanel.noneBrowserOfferedNoKey")}</dd></div>
            </dl>
            {push.registered_devices.length > 0 && <div className="mt-2 flex flex-wrap gap-2">
              {push.registered_devices.map((entry) => <Button key={entry.device_id} size="sm" disabled={busy !== null || !push.enabled} onClick={() => void act("push test", () => remotePushTest(entry.device_id))}>{t("BackgroundAgentsPanel.testPush", { deviceId: entry.device_id })}</Button>)}
            </div>}
          </>}
          <div className="mt-3 rounded-md border border-border bg-background/40 p-2">
            <div className="flex flex-wrap gap-4 text-xs text-muted">
              <label className="flex gap-2"><input type="radio" name="pushBackend" checked={pushForm.webPush} onChange={() => setPushForm({ ...pushForm, webPush: true })} /> {t("BackgroundAgentsPanel.webPushNoAccount")}</label>
              <label className="flex gap-2"><input type="radio" name="pushBackend" checked={!pushForm.webPush} onChange={() => setPushForm({ ...pushForm, webPush: false })} /> {t("BackgroundAgentsPanel.ownFirebaseProject")}</label>
            </div>
            {pushForm.webPush
              ? <label className="mt-2 block text-xs text-muted">{t("BackgroundAgentsPanel.contactPushServiceOptional")}<input value={pushForm.vapidSubject} placeholder={t("BackgroundAgentsPanel.mailtoExampleComDefaultsRunners")} onChange={(event) => setPushForm({ ...pushForm, vapidSubject: event.target.value })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label>
              : <div className="mt-2 grid gap-2 sm:grid-cols-2">
                <label className="text-xs text-muted">{t("BackgroundAgentsPanel.firebaseProjectId")}<input value={pushForm.projectId} onChange={(event) => setPushForm({ ...pushForm, projectId: event.target.value })} className="mt-1 w-full rounded-md border border-border bg-background p-2" /></label>
                <div className="flex items-end gap-2"><Button size="sm" onClick={async () => { const path = await open({ multiple: false, directory: false, filters: [{ name: "JSON", extensions: ["json"] }] }); if (typeof path === "string") setPushForm({ ...pushForm, serviceAccount: path }); }}>{t("BackgroundAgentsPanel.serviceAccountKey")}</Button><span className="max-w-[12rem] truncate text-[10px] text-faint">{pushForm.serviceAccount || t("BackgroundAgentsPanel.none")}</span></div>
              </div>}
            <label className="mt-2 flex gap-2 text-xs text-muted"><input type="checkbox" checked={pushForm.includeDetail} onChange={(event) => setPushForm({ ...pushForm, includeDetail: event.target.checked })} /> {t("BackgroundAgentsPanel.letNotificationsCarryRunMessage")}</label>
            <div className="mt-2 flex flex-wrap gap-2">
              <Button size="sm" variant="primary" disabled={busy !== null || (!pushForm.webPush && (!pushForm.projectId || !pushForm.serviceAccount))} onClick={async () => { if (await confirmAction(pushForm.includeDetail ? t("BackgroundAgentsPanel.turnPushSpecificsLockScreen") : t("BackgroundAgentsPanel.turnPushNotificationsWillSay"))) void act("push configure", () => remotePushConfigure({ webPush: pushForm.webPush, vapidSubject: pushForm.vapidSubject || null, projectId: pushForm.projectId || null, serviceAccount: pushForm.serviceAccount || null, includeDetail: pushForm.includeDetail }), () => void refreshPush()); }}>{t("BackgroundAgentsPanel.savePushSettings")}</Button>
              <Button size="sm" variant="danger" disabled={busy !== null || !push?.enabled} onClick={async () => { if (await confirmAction(t("BackgroundAgentsPanel.stopSendingNotificationsDevicesWill"))) void act("push disable", remotePushDisable, () => void refreshPush()); }}>{t("BackgroundAgentsPanel.turnOff")}</Button>
            </div>
          </div>
        </div>
        <div className="rounded-lg border border-border bg-surface p-3"><div className="flex flex-wrap gap-2"><Button size="sm" onClick={() => void act("devices", remotePairList, (value) => setDevices(String(value)))}>{t("BackgroundAgentsPanel.listDevices")}</Button><input placeholder={t("BackgroundAgentsPanel.deviceId")} value={deviceId} onChange={(event) => setDeviceId(event.target.value)} className="rounded-md border border-border bg-background px-2 text-xs" /><Button size="sm" variant="danger" disabled={!deviceId} onClick={async () => { if (await confirmAction(t("BackgroundAgentsPanel.revokeImmediately", { deviceId }))) void act("revoke", () => remotePairRevoke(deviceId, "revoked from desktop")); }}><Ban size={12} /> {t("BackgroundAgentsPanel.revoke")}</Button><Button size="sm" disabled={!deviceId} onClick={async () => { const output = await save({ defaultPath: `${deviceId}-rotation.json`, filters: [{ name: "JSON", extensions: ["json"] }] }); if (output) void act("rotate", () => remotePairRotate(deviceId, output)); }}><RotateCw size={12} /> {t("BackgroundAgentsPanel.rotateKey")}</Button><Button size="sm" onClick={() => void act("audit", () => remoteAudit(100), setAudit)}>{t("BackgroundAgentsPanel.audit")}</Button></div>{devices && <pre className="mt-2 whitespace-pre-wrap rounded-md bg-background p-2 text-[10px] text-muted">{devices}</pre>}{audit !== null && <pre className="mt-2 max-h-52 overflow-auto rounded-md bg-background p-2 text-[10px] text-muted">{JSON.stringify(audit, null, 2)}</pre>}</div>
        <div className="rounded-lg border border-border bg-surface p-3">
          <div className="flex items-center justify-between"><h4 className="flex items-center gap-1 text-xs font-semibold text-foreground"><Smartphone size={13} /> {t("BackgroundAgentsPanel.pairedDevices")}</h4><Button size="sm" disabled={busy !== null} onClick={() => void refreshDevices()}><RefreshCw size={12} /> {t("BackgroundAgentsPanel.refresh")}</Button></div>
          <p className="mt-1 text-[11px] leading-4 text-muted"><Phrase text={t("BackgroundAgentsPanel.actionNeedsAllFourLittle")} parts={{ effective: <em>{t("BackgroundAgentsPanel.effective")}</em>, supported: <em>{t("BackgroundAgentsPanel.supported")}</em> }} /></p>
          {deviceRows === null ? <p className="mt-2 text-[11px] text-faint">{t("BackgroundAgentsPanel.refreshListPairedDevices")}</p>
            : deviceRows.length === 0 ? <p className="mt-2 text-[11px] text-faint">{t("BackgroundAgentsPanel.noDevicesPairedRunner")}</p>
            : <ul className="mt-2 space-y-2">
              {deviceRows.map((row) => {
                const draft = grantDraft[row.device_id] ?? [];
                const changed = [...draft].sort().join(",") !== [...row.granted.filter((capability) => (DEVICE_CAPABILITIES as readonly string[]).includes(capability))].sort().join(",");
                // "Online" is a claim with a shelf life: a surface report older
                // than five minutes is reported as a last-seen time rather than
                // as presence, measured against the daemon's clock.
                const seenAgoMs = row.last_seen_at_ms === null ? null : row.now_ms - row.last_seen_at_ms;
                const online = seenAgoMs !== null && seenAgoMs < 5 * 60_000;
                const pending = row.recent_commands.filter((command) => ["queued", "leased", "running"].includes(command.state));
                return <li key={row.device_id} className="rounded-md border border-border bg-background p-2">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="text-xs font-medium text-foreground">{row.device_name}{row.revoked && <span className="ml-2 text-danger">{t("BackgroundAgentsPanel.revoked")}</span>}</span>
                    <span className="text-[10px] text-faint">{online ? t("BackgroundAgentsPanel.online") : row.last_seen_at_ms === null ? t("BackgroundAgentsPanel.neverReported") : t("BackgroundAgentsPanel.lastSeen", { value: new Date(row.last_seen_at_ms).toLocaleString() })}</span>
                  </div>
                  <p className="mt-0.5 font-mono text-[10px] text-faint">{row.device_id} · {row.platform ?? t("BackgroundAgentsPanel.unknownPlatform")} {row.platform_version ?? ""} · {t("BackgroundAgentsPanel.app", { appVersion: row.app_version ?? "?" })} · {t("BackgroundAgentsPanel.keyGeneration", { secretGeneration: row.secret_generation })}</p>
                  <dl className="mt-2 grid gap-1 text-[11px] sm:grid-cols-2">
                    <div><dt className="text-faint">{t("BackgroundAgentsPanel.littleMonkeyGranted")}</dt><dd className="text-muted">{row.granted.join(", ") || t("BackgroundAgentsPanel.none2")}</dd></div>
                    <div><dt className="text-faint">{t("BackgroundAgentsPanel.deviceSupports")}</dt><dd className="text-muted">{row.advertised === null ? t("BackgroundAgentsPanel.notReportedYet") : row.advertised.join(", ") || t("BackgroundAgentsPanel.none2")}</dd></div>
                    <div><dt className="text-faint">{t("BackgroundAgentsPanel.osPermits")}</dt><dd className="text-muted">{row.os_permissions === null ? t("BackgroundAgentsPanel.notReportedYet") : Object.entries(row.os_permissions).map(([capability, permission]) => `${capability}=${permission}`).join(", ") || t("BackgroundAgentsPanel.none2")}</dd></div>
                    <div><dt className="text-faint">{t("BackgroundAgentsPanel.effective")}</dt><dd className="text-foreground">{row.effective.join(", ") || t("BackgroundAgentsPanel.none2")}</dd></div>
                  </dl>
                  {/* The four axes per capability, never collapsed: a camera
                      that is granted, supported and denied by the OS needs a
                      different action from one waiting to be brought to the
                      foreground, and one line cannot say which. */}
                  {row.physical.filter((entry) => entry.granted).length > 0 && <ul className="mt-2 space-y-1">
                    {row.physical.filter((entry) => entry.granted).map((entry) => <li key={entry.capability} className="rounded-md border border-border px-2 py-1 text-[11px]">
                      <span className="text-foreground">{wordFor(entry.capability)}</span>
                      <span className="ml-2 text-muted">{t("BackgroundAgentsPanel.grantedYes")} · {t(entry.supported ? "BackgroundAgentsPanel.supportedYes" : "BackgroundAgentsPanel.supportedNo")} · {t("BackgroundAgentsPanel.permission", { permission: worded(PERMISSION_WORD_KEYS, entry.permission) })} · {t("BackgroundAgentsPanel.readiness", { readiness: worded(READINESS_WORD_KEYS, entry.readiness) })} · {t(entry.effective ? "BackgroundAgentsPanel.effectiveYes" : "BackgroundAgentsPanel.effectiveNo")}</span>
                      {entry.reason && <p className="mt-0.5 text-[10px] leading-4 text-faint">{entry.reason}</p>}
                    </li>)}
                  </ul>}
                  {!row.revoked && <div className="mt-2 rounded-md border border-border p-2">
                    <p className="text-[10px] text-faint">{t("BackgroundAgentsPanel.hardwareGrantsRunAccessStays")}</p>
                    <div className="mt-1 flex flex-wrap gap-3">
                      {DEVICE_CAPABILITIES.map((capability) => <label key={capability} className="flex gap-1 text-[11px] text-muted">
                        <input type="checkbox" checked={draft.includes(capability)} onChange={(event) => {
                          const next = new Set(draft);
                          if (event.target.checked) { next.add(capability); if (capability === "voice_stream") next.add("microphone_capture"); }
                          else { next.delete(capability); if (capability === "microphone_capture") next.delete("voice_stream"); }
                          setGrantDraft({ ...grantDraft, [row.device_id]: [...next] });
                        }} /> {wordFor(capability)}
                      </label>)}
                    </div>
                    <div className="mt-2 flex flex-wrap gap-2">
                      <Button size="sm" disabled={!changed || busy !== null} onClick={async () => { if (await confirmAction(t("BackgroundAgentsPanel.setSHardwareGrants", { deviceName: row.device_name, draft: draft.join(", ") || t("BackgroundAgentsPanel.none2") }))) void act("grant", () => remoteDeviceGrant(row.device_id, draft), () => void refreshDevices()); }}>{t("BackgroundAgentsPanel.saveGrants")}</Button>
                      <Button size="sm" variant="danger" disabled={busy !== null} onClick={async () => { if (await confirmAction(t("BackgroundAgentsPanel.revokeImmediatelyKeyStopsWorking", { deviceName: row.device_name }))) void act("revoke", () => remotePairRevoke(row.device_id, "revoked from desktop"), () => void refreshDevices()); }}><Ban size={12} /> {t("BackgroundAgentsPanel.revokeDevice")}</Button>
                      <Button size="sm" disabled={busy !== null} onClick={async () => { const output = await save({ defaultPath: `${row.device_id}-rotation.json`, filters: [{ name: "JSON", extensions: ["json"] }] }); if (output) void act("rotate", () => remotePairRotate(row.device_id, output)); }}><RotateCw size={12} /> {t("BackgroundAgentsPanel.rotateKey")}</Button>
                    </div>
                  </div>}
                  {row.recent_commands.length > 0 && <ul className="mt-2 space-y-1">
                    {row.recent_commands.map((command) => <li key={command.command_id} className="flex flex-wrap items-center justify-between gap-2 text-[11px]">
                      <span className="text-muted">{wordFor(command.capability)} · <span className="text-foreground">{commandStateWord(command)}</span>{command.error && <span className="text-faint"> — {shownError(command.error)}</span>}</span>
                      {["queued", "leased", "running"].includes(command.state) && <Button size="sm" variant="danger" disabled={busy !== null} onClick={async () => { if (await confirmAction(command.state === "running" ? t("BackgroundAgentsPanel.commandHasAlreadyStartedDevice") : t("BackgroundAgentsPanel.cancelQueuedCommand"))) void act("cancel command", () => remoteDeviceCancel(command.command_id), () => void refreshDevices()); }}>{t("BackgroundAgentsPanel.cancel")}</Button>}
                    </li>)}
                  </ul>}
                  {pending.length > 0 && <p className="mt-1 text-[10px] text-warning">{t("BackgroundAgentsPanel.commandSWaitingDevice", { count: pending.length })}</p>}
                </li>;
              })}
            </ul>}
        </div>
        <div className="rounded-lg border border-border bg-surface p-3">
          <div className="flex items-center justify-between"><h4 className="text-xs font-semibold text-foreground">{t("BackgroundAgentsPanel.remoteDesktopControlSessions")}</h4><Button size="sm" onClick={() => void refreshRuns()}><RefreshCw size={12} /> {t("BackgroundAgentsPanel.refresh")}</Button></div>
          <p className="mt-1 text-[11px] leading-4 text-muted"><Phrase text={t("BackgroundAgentsPanel.everyRemoteDesktopControlSession")} parts={{ command: <code>monkey daemon desktop-control emergency-stop</code> }} /></p>
          {controlSessions.length === 0 ? <p className="mt-2 text-[11px] text-faint">{t("BackgroundAgentsPanel.noRemoteDesktopControlSessions")}</p> : <ul className="mt-2 space-y-1">
            {controlSessions.map((run) => {
              const screenshots = (eventsByRun[run.spec.run_id] ?? []).filter((envelope) => envelope.event.type === "artifact_added");
              const expanded = selectedRunId === run.spec.run_id;
              return <li key={run.spec.run_id} className="rounded-md border border-border bg-background">
                <button type="button" className="flex w-full flex-wrap items-center justify-between gap-2 p-2 text-left text-[11px]" onClick={() => void selectRun(run.spec.run_id)}>
                  <span className="truncate font-mono text-foreground" title={run.spec.run_id}>{run.spec.run_id}</span>
                  <span className="text-muted">{wordFor(run.status)}</span>
                  <span className="text-faint">{new Date(run.spec.created_at_ms).toLocaleString()}</span>
                </button>
                {expanded && <div className="border-t border-border p-2">
                  {screenshots.length === 0 ? <p className="text-[11px] text-faint">{t("BackgroundAgentsPanel.noScreenshotsRecordedSessionYet")}</p> : <ol className="space-y-1">
                    {screenshots.map((envelope) => envelope.event.type === "artifact_added" ? <li key={envelope.event_id} className="flex items-center justify-between gap-2 text-[11px] text-muted"><span className="truncate" title={envelope.event.payload.content_sha256}>{envelope.event.payload.name}</span><span className="text-faint">{new Date(envelope.occurred_at_ms).toLocaleTimeString()} · {t("BackgroundAgentsPanel.kib", { sizeBytes: (envelope.event.payload.size_bytes / 1024).toFixed(0) })}</span></li> : null)}
                  </ol>}
                </div>}
              </li>;
            })}
          </ul>}
        </div>
      </>}

      {busy && <p role="status" className="flex items-center gap-2 text-xs text-muted"><Loader2 size={13} className="animate-spin" /> {busy}…</p>}
      {notice && <p className="rounded-md border border-success/40 bg-success/10 p-2 text-xs text-success">{notice}</p>}
      {error && !pairError && <p role="alert" className="rounded-md border border-danger/40 bg-danger/10 p-2 text-xs text-danger">{shownError(error)}</p>}
    </section>
  );
}
