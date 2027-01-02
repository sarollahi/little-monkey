import { useEffect, useRef, useState } from "react";
import { ArchiveRestore, CloudDownload, Download, Info, PackagePlus, RefreshCw, ShieldCheck, Trash2 } from "lucide-react";
import { Button, StatusPill, type PillTone } from "../../ui";
import {
  activeFileState,
  type M3ComponentCatalogEntry,
  type M3ComponentChannel,
  type M3ComponentUpdateCheck,
  type M3InstalledComponent,
  type M3InstalledComponentVersion,
} from "../../../lib/runtimeHubClient";
import { useRuntimeHubStore } from "../../../store/runtimeHubStore";
import { BusyButton, ErrorNotice, FileStatePill, formatBytes, formatDate, labelize, SectionHeading } from "./RuntimeHubShared";
import { translate, useT } from "../../../lib/i18n";
import "../../../lib/i18n/settingsTexts";

/** What a registry entry's "Install"/"Update" button should say and do,
 * given what (if anything) is already installed for that component id. */
export type ComponentRegistryAction = "install" | "update" | "reinstall" | "current";

export function describeRegistryAction(
  entry: M3ComponentCatalogEntry,
  installedComponents: M3InstalledComponent[],
): ComponentRegistryAction {
  const installed = installedComponents.find((component) => component.componentId === entry.componentId);
  if (!installed) return "install";
  const active = installed.versions.find((version) => version.active);
  if (active && active.version === entry.version && active.sha256 === entry.sha256) {
    return active.fileState === "ready" ? "current" : "reinstall";
  }
  return "update";
}

const CHANNEL_TONE: Record<M3ComponentChannel, PillTone> = {
  stable: "success",
  beta: "neutral",
  pinned: "warning",
};

function ChannelPill({ channel }: { channel: M3ComponentChannel }) {
  return <StatusPill tone={CHANNEL_TONE[channel]}>{labelize(channel)}</StatusPill>;
}

function CompatibilityNote({ note }: { note: string | null }) {
  if (!note) return null;
  return (
    <p className="mt-2 flex items-start gap-1.5 rounded-md border border-border bg-surface-2 p-2 text-xs leading-5 text-muted">
      <Info size={13} className="mt-0.5 shrink-0" aria-hidden="true" />
      <span className="min-w-0 break-words">{note}</span>
    </p>
  );
}

/** What is left to do with a version whose file is missing or damaged. */
function BrokenComponentVersion({
  componentId,
  version,
}: {
  componentId: string;
  version: M3InstalledComponentVersion;
}) {
  const { t } = useT();
  const installComponent = useRuntimeHubStore((state) => state.installComponent);
  const removeVersion = useRuntimeHubStore((state) => state.removeComponentVersion);
  const installing = useRuntimeHubStore((state) => state.busy[`component-install:${componentId}`]);
  const removing = useRuntimeHubStore((state) => state.busy[`component-remove:${componentId}`]);
  const { reinstall } = version;

  return (
    <div className="flex w-full flex-wrap items-center justify-between gap-3">
      <p className="min-w-0 text-xs leading-5 text-danger">
        {version.fileState === "missing"
          ? t("RuntimeHubComponents.fileMissing")
          : t("RuntimeHubComponents.fileDamaged")}
      </p>
      <div className="flex flex-wrap gap-2">
        {reinstall && (
          <BusyButton
            type="button"
            variant="primary"
            busy={installing}
            disabled={removing}
            onClick={() => void installComponent(reinstall).catch(() => {})}
          >
            <Download size={15} aria-hidden="true" /> {t("RuntimeHubComponents.installAgain")}
          </BusyButton>
        )}
        <BusyButton
          type="button"
          busy={removing}
          disabled={installing}
          onClick={() => void removeVersion(componentId, version.versionKey).catch(() => {})}
        >
          <Trash2 size={15} aria-hidden="true" /> {t("RuntimeHubComponents.remove")}
        </BusyButton>
      </div>
    </div>
  );
}

function InstalledComponentCard({
  component,
  updateCheck,
}: {
  component: M3InstalledComponent;
  updateCheck?: M3ComponentUpdateCheck;
}) {
  const { t } = useT();
  const activateVersion = useRuntimeHubStore((state) => state.activateComponentVersion);
  const installComponent = useRuntimeHubStore((state) => state.installComponent);
  const busy = useRuntimeHubStore((state) => state.busy);
  const errors = useRuntimeHubStore((state) => state.errors);
  const active = component.versions.find((version) => version.active);
  const fileState = activeFileState(component);
  const activateKey = `component-activate:${component.componentId}`;
  const installKey = `component-install:${component.componentId}`;

  return (
    <article className="rounded-lg border border-border bg-background p-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <h4 className="break-words text-sm font-semibold text-foreground">{component.displayName}</h4>
            <ChannelPill channel={component.channel} />
            {component.accelerator && (
              <span className="rounded-md border border-border px-2 py-0.5 font-mono text-xs text-muted">
                {labelize(component.accelerator)}
              </span>
            )}
          </div>
          <p className="mt-1 break-all font-mono text-xs text-muted">
            {component.componentId} · {labelize(component.kind)}
          </p>
        </div>
        {fileState === "ready" ? (
          <StatusPill tone="success">{t("RuntimeHubComponents.verified")}</StatusPill>
        ) : (
          <FileStatePill state={fileState} />
        )}
      </div>

      <div className="mt-3 grid gap-2 text-xs text-muted sm:grid-cols-2">
        <span>{t(component.versions.length === 1 ? "RuntimeHubComponents.installedVersion" : "RuntimeHubComponents.installedVersions", { count: component.versions.length })}</span>
        <span>{t("RuntimeHubComponents.version", { version: active?.version ?? t("RuntimeHubComponents.unknown") })}</span>
        <span>{formatBytes(active?.sizeBytes)}</span>
        <span>{t("RuntimeHubComponents.installed", { installedAtMs: formatDate(active?.installedAtMs) })}</span>
      </div>

      <CompatibilityNote note={active?.compatibilityNote ?? null} />

      {updateCheck?.updateAvailable && updateCheck.latestAvailable && (
        <div className="mt-3 rounded-md border border-warning/30 bg-warning-soft p-3">
          <p className="text-xs leading-5 text-warning">
            {t("RuntimeHubComponents.versionAvailableChannel", { version: updateCheck.latestAvailable.version, channel: labelize(updateCheck.channel) })}
          </p>
          <div className="mt-2 flex justify-end">
            <BusyButton
              type="button"
              variant="primary"
              busy={busy[installKey]}
              onClick={() => void installComponent(updateCheck.latestAvailable!).catch(() => {})}
            >
              <Download size={15} aria-hidden="true" /> {t("RuntimeHubComponents.installUpdate")}
            </BusyButton>
          </div>
        </div>
      )}
      {component.channel === "pinned" && (
        <p className="mt-3 text-xs text-muted">{t("RuntimeHubComponents.pinnedComponentsNeverAutoUpgrade")}</p>
      )}

      <div className="mt-4 flex flex-col gap-2" aria-label={t("RuntimeHubComponents.installedVersions2", { displayName: component.displayName })}>
        {component.versions
          .slice()
          .sort((left, right) => right.installedAtMs - left.installedAtMs)
          .map((version) => (
            <div key={version.versionKey} className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-border bg-surface-2 p-3">
              <div className="min-w-0">
                <div className="flex flex-wrap items-center gap-2">
                  <p className="text-xs font-medium text-foreground">{t("RuntimeHubComponents.version", { version: version.version })}</p>
                  {version.active && <StatusPill tone="success">{t("RuntimeHubComponents.active")}</StatusPill>}
                  {version.fileState !== "ready" && <FileStatePill state={version.fileState} />}
                </div>
                <p className="mt-1 break-all font-mono text-[11px] text-muted">
                  {version.versionKey.slice(0, 16)}… · {formatBytes(version.sizeBytes)} · {formatDate(version.installedAtMs)}
                </p>
              </div>
              {version.fileState !== "ready" ? (
                <BrokenComponentVersion componentId={component.componentId} version={version} />
              ) : !version.active && (
                <BusyButton
                  type="button"
                  busy={busy[activateKey]}
                  onClick={() => void activateVersion(component.componentId, version.versionKey).catch(() => {})}
                >
                  <ArchiveRestore size={15} aria-hidden="true" /> {t("RuntimeHubComponents.rollBackVersion")}
                </BusyButton>
              )}
            </div>
          ))}
      </div>
      <ErrorNotice message={errors[activateKey]} />
      <ErrorNotice message={errors[installKey]} />
      <ErrorNotice message={errors[`component-remove:${component.componentId}`]} />
    </article>
  );
}

/**
 * Every known version of one component, newest first.
 *
 * Grouped rather than one card per row because a component with three known
 * versions is one thing a user can install, not three things — and the choice
 * between them (take the new one, go back to the one that worked) only reads as
 * a choice when they sit together. The registry is keyed per row, so the
 * grouping happens here rather than in the store.
 */
export function groupRegistryByComponent(
  entries: M3ComponentCatalogEntry[],
): M3ComponentCatalogEntry[][] {
  const groups = new Map<string, M3ComponentCatalogEntry[]>();
  for (const entry of entries) {
    const group = groups.get(entry.componentId);
    if (group) group.push(entry);
    else groups.set(entry.componentId, [entry]);
  }
  return [...groups.values()].map((group) =>
    [...group].sort((left, right) => right.publishedAtMs - left.publishedAtMs),
  );
}

function RegistryComponentCard({ entries }: { entries: M3ComponentCatalogEntry[] }) {
  const { t } = useT();
  const installedComponents = useRuntimeHubStore((state) => state.installedComponents);
  const installComponent = useRuntimeHubStore((state) => state.installComponent);
  const busy = useRuntimeHubStore((state) => state.busy);
  const errors = useRuntimeHubStore((state) => state.errors);
  // Newest first, and the newest is the default selection: the common case is
  // taking the update, and choosing an older one should be deliberate.
  const [selectedKey, setSelectedKey] = useState(entryKey(entries[0]));
  const entry = entries.find((candidate) => entryKey(candidate) === selectedKey) ?? entries[0];
  const action = describeRegistryAction(entry, installedComponents);
  const installedVersion = installedComponents
    .find((component) => component.componentId === entry.componentId)
    ?.versions.find((version) => version.active)?.version;
  // Published before what is running: the honest word for this is a rollback,
  // not an update, and the button should say which one the user is about to do.
  const older =
    installedVersion !== undefined &&
    entries.some(
      (candidate) =>
        candidate.version === installedVersion && candidate.publishedAtMs > entry.publishedAtMs,
    );
  const key = `component-install:${entry.componentId}`;
  const selectId = `component-version-${entry.componentId}`;

  return (
    <article className="rounded-lg border border-border bg-background p-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <h4 className="break-words text-sm font-semibold text-foreground">{entry.displayName}</h4>
            <ChannelPill channel={entry.channel} />
          </div>
          <p className="mt-1 break-all font-mono text-xs text-muted">
            {entry.componentId} · {labelize(entry.kind)}
          </p>
        </div>
        <span className="rounded-md border border-border px-2 py-1 font-mono text-xs text-muted">
          {formatBytes(entry.sizeBytes)}
        </span>
      </div>

      <label className="mt-3 block text-xs text-muted" htmlFor={selectId}>
        {entries.length > 1 ? t("RuntimeHubComponents.versionKnown", { count: entries.length }) : t("RuntimeHubComponents.version2")}
      </label>
      <select
        id={selectId}
        value={selectedKey}
        onChange={(event) => setSelectedKey(event.target.value)}
        className="mt-1 min-h-11 w-full rounded-md border border-border bg-surface-2 px-2 font-mono text-xs text-foreground"
      >
        {entries.map((candidate) => (
          <option key={entryKey(candidate)} value={entryKey(candidate)}>
            {candidate.version}
            {candidate.version === installedVersion ? t("RuntimeHubComponents.installed2") : ""}
          </option>
        ))}
      </select>

      <CompatibilityNote note={entry.compatibilityNote} />
      <ErrorNotice message={errors[key]} />
      <div className="mt-4 flex justify-end">
        {action === "current" ? (
          <Button type="button" className="min-h-11" disabled>
            <ShieldCheck size={15} aria-hidden="true" /> {t("RuntimeHubComponents.installed3")}
          </Button>
        ) : (
          <BusyButton
            type="button"
            variant="primary"
            busy={busy[key]}
            onClick={() => void installComponent(entry).catch(() => {})}
          >
            {older ? (
              <>
                <ArchiveRestore size={15} aria-hidden="true" /> {t("RuntimeHubComponents.goBackVersion")}
              </>
            ) : (
              <>
                <PackagePlus size={15} aria-hidden="true" />{" "}
                {action === "update"
                  ? t("RuntimeHubComponents.installVersion")
                  : action === "reinstall"
                    ? t("RuntimeHubComponents.installAgain")
                    : t("RuntimeHubComponents.install")}
              </>
            )}
          </BusyButton>
        )}
      </div>
    </article>
  );
}

/**
 * One registry row's React key.
 *
 * The four fields are the backend's `M3ComponentCatalogEntry::registry_key` —
 * component, version, digest and download URL — mirrored here so a list key and a
 * registry row mean the same thing. The URL is in it for the same reason it is
 * there: without it, two entries that differ only in where their bytes come from
 * collide, and a React key that collides renders one row for two things.
 *
 * The backend remains the authority. Nothing in this file merges or dedupes on
 * this any more — that moved behind `m3_component_merge_registry_entries` — so a
 * drift between the two definitions can cost a duplicate React key and nothing
 * else. `entryKeyFieldsMatchTheBackend` in the tests pins the four fields.
 */
export function entryKey(entry: M3ComponentCatalogEntry): string {
  return [entry.componentId, entry.version, entry.sha256, entry.downloadUrl].join("\n");
}

/**
 * Reads a published catalog file into entries.
 *
 * Only the shape is checked here, and only enough to tell "this is not a
 * catalog" from "this catalog is invalid": the backend re-validates every field
 * and is the authority on digests, URLs and channels. Duplicating that would be
 * two rulesets to keep in step.
 */
export function parseCatalogText(text: string): M3ComponentCatalogEntry[] {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    return raise(translate("RuntimeHubComponents.fileNotValidJson"));
  }
  // A catalog is a bare array. The registry file the app writes wraps entries in
  // `{schemaVersion, entries}`, so accept that shape too — it is what someone
  // re-importing a backup of their own registry will have.
  const entries = Array.isArray(parsed)
    ? parsed
    : (parsed as { entries?: unknown })?.entries;
  if (!Array.isArray(entries)) {
    return raise(translate("RuntimeHubComponents.fileHasNoCatalogEntries"));
  }
  if (
    !entries.every(
      (entry) =>
        !!entry &&
        typeof entry === "object" &&
        typeof (entry as M3ComponentCatalogEntry).componentId === "string" &&
        typeof (entry as M3ComponentCatalogEntry).version === "string" &&
        typeof (entry as M3ComponentCatalogEntry).sha256 === "string",
    )
  ) {
    return raise(translate("RuntimeHubComponents.fileNotComponentCatalog"));
  }
  return entries as M3ComponentCatalogEntry[];
}

function raise(message: string): never {
  throw new Error(message);
}

/**
 * The backend's own budget for a catalog sync, plus room for the adoption it
 * does after the fetch.
 *
 * The button is disabled while a sync runs, so a call that never settles takes
 * the only way to retry with it: the panel then sits on a spinner with no
 * notice, and every later click is silently swallowed. That is what a sync
 * starved by a busy main thread looked like — indistinguishable, from the
 * outside, from a button that does nothing. Failing loudly keeps the retry.
 */
const CATALOG_SYNC_DEADLINE_MS = 45_000;

/** Rejects if `work` has not settled within `ms`. */
export async function withDeadline<T>(
  work: Promise<T>,
  ms: number = CATALOG_SYNC_DEADLINE_MS,
): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      work,
      new Promise<never>((_, reject) => {
        timer = setTimeout(
          () =>
            reject(
              new Error(
                translate("RuntimeHubComponents.catalogCheckDidNotFinish", { ms: Math.round(
                  ms / 1000,
                ) }),
              ),
            ),
          ms,
        );
      }),
    ]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

export function RuntimeHubComponents() {
  const { t } = useT();
  const installedComponents = useRuntimeHubStore((state) => state.installedComponents);
  const componentRegistry = useRuntimeHubStore((state) => state.componentRegistry);
  const componentUpdateChecks = useRuntimeHubStore((state) => state.componentUpdateChecks);
  const refreshComponents = useRuntimeHubStore((state) => state.refreshComponents);
  const refreshing = useRuntimeHubStore((state) => state.busy.components);
  const error = useRuntimeHubStore((state) => state.errors.components);
  const mergeComponentRegistry = useRuntimeHubStore((state) => state.mergeComponentRegistry);
  const syncComponentCatalog = useRuntimeHubStore((state) => state.syncComponentCatalog);
  const [showInstalledOnly, setShowInstalledOnly] = useState(false);
  const [importError, setImportError] = useState<string | null>(null);
  const [importing, setImporting] = useState(false);
  const [catalogNotice, setCatalogNotice] = useState<string | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [importOpen, setImportOpen] = useState(false);
  const [importUrl, setImportUrl] = useState("");
  const [importText, setImportText] = useState("");
  const syncedThisMount = useRef(false);

  /**
   * Adopts a catalog the user names, without a native file dialog.
   *
   * The dialog is why this changed: a webview file input hands the open panel
   * to AppKit, and a panel that fails to vend takes the whole process with it —
   * `unexpected NULL returned from +[NSOpenPanel openPanel]`, an abort that no
   * Rust code here can catch. A URL and a paste box cover the same two cases a
   * file did (a catalog published beside a component, a registry someone
   * exported) and neither can end the app.
   */
  const importCatalog = async (source: { url?: string; text?: string }) => {
    setImportError(null);
    setImporting(true);
    try {
      if (source.url) {
        // The same backend fetch-and-merge the published catalog goes through,
        // pointed at the URL the user gave.
        await withDeadline(syncComponentCatalog(source.url.trim()));
      } else {
        // Parsed here, merged in the backend. The panel does not hold the
        // registry it is adding to, which is what stops an import from writing
        // back a state that was current when this component rendered and stale
        // by now.
        await mergeComponentRegistry(parseCatalogText(source.text ?? ""));
      }
      setImportOpen(false);
      setImportUrl("");
      setImportText("");
    } catch (reason) {
      setImportError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setImporting(false);
    }
  };

  /** Fetches the published catalog and adopts it, through the same backend merge
   *  an imported file goes through — the fetch replaces the file picker, not the
   *  rules. */
  const syncPublishedCatalog = async () => {
    // Two clicks on Check for new versions, or a click landing on top of the
    // mount refresh, must not both run: each would fetch and adopt, and the
    // second's notice would overwrite the first's.
    if (syncing) return;
    setCatalogNotice(null);
    setSyncing(true);
    try {
      await withDeadline(syncComponentCatalog());
    } catch (reason) {
      // Deliberately a notice rather than an error: the registry on disk is
      // what the list is rendered from, so an unreachable catalog costs the
      // newest versions, not the panel. Offline is a normal state here.
      setCatalogNotice(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setSyncing(false);
    }
  };

  // Once per mount, so opening the panel is enough to see a newly published
  // component. Guarded by a ref because React 18's strict mode mounts twice, and
  // by `syncing` above for the same reason a second click is.
  useEffect(() => {
    if (syncedThisMount.current) return;
    syncedThisMount.current = true;
    void syncPublishedCatalog();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const checksByComponentId = new Map(componentUpdateChecks.map((check) => [check.componentId, check]));
  const notYetInstalled = componentRegistry.filter(
    (entry) => describeRegistryAction(entry, installedComponents) !== "current",
  );

  return (
    <div role="tabpanel" id="runtime-hub-panel-components" aria-labelledby="runtime-hub-tab-components" className="flex flex-col gap-6">
      <section className="flex flex-col gap-3" aria-labelledby="installed-components-heading">
        <SectionHeading
          title={t("RuntimeHubComponents.runtimeComponents")}
          description={t("RuntimeHubComponents.versionedLlamaCppMlxTokenizer")}
          action={
            <BusyButton type="button" busy={refreshing} onClick={() => void refreshComponents().catch(() => {})}>
              <RefreshCw size={15} aria-hidden="true" /> {t("RuntimeHubComponents.refresh")}
            </BusyButton>
          }
        />
        <ErrorNotice message={error} />
        <div id="installed-components-heading" className="grid gap-3 lg:grid-cols-2">
          {installedComponents.length ? (
            installedComponents.map((component) => (
              <InstalledComponentCard
                key={component.componentId}
                component={component}
                updateCheck={checksByComponentId.get(component.componentId)}
              />
            ))
          ) : (
            <div className="rounded-lg border border-dashed border-border p-6 text-center text-sm text-muted lg:col-span-2">
              {t("RuntimeHubComponents.noRuntimeComponentsInstalledYet")}
            </div>
          )}
        </div>
      </section>

      <section className="flex flex-col gap-3" aria-labelledby="component-registry-heading">
        <SectionHeading
          title={t("RuntimeHubComponents.knownComponentVersions")}
          description={t("RuntimeHubComponents.versionsAppKnowsHowInstall")}
          action={
            <>
              <BusyButton
                type="button"
                busy={syncing}
                onClick={() => void syncPublishedCatalog()}
              >
                <CloudDownload size={15} aria-hidden="true" /> {t("RuntimeHubComponents.checkNewVersions")}
              </BusyButton>
              <BusyButton type="button" busy={importing} onClick={() => setImportOpen((open) => !open)}>
                <PackagePlus size={15} aria-hidden="true" /> {t("RuntimeHubComponents.importCatalog")}
              </BusyButton>
            </>
          }
        />
        <ErrorNotice message={importError} />
        {importOpen ? (
          <div className="flex flex-col gap-3 rounded-lg border border-border bg-surface-2 p-3">
            <div>
              <label className="text-xs text-muted" htmlFor="component-catalog-url">
                {t("RuntimeHubComponents.catalogUrl")}
              </label>
              <div className="mt-1 flex flex-wrap gap-2">
                <input
                  id="component-catalog-url"
                  type="url"
                  inputMode="url"
                  placeholder="https://example.com/component-catalog.json"
                  value={importUrl}
                  onChange={(event) => setImportUrl(event.target.value)}
                  className="min-h-11 min-w-0 flex-1 rounded-md border border-border bg-background px-2 text-xs text-foreground"
                />
                <BusyButton
                  type="button"
                  busy={importing}
                  disabled={!importUrl.trim()}
                  onClick={() => void importCatalog({ url: importUrl })}
                >
                  <CloudDownload size={15} aria-hidden="true" /> {t("RuntimeHubComponents.fetchAdd")}
                </BusyButton>
              </div>
            </div>
            <div>
              <label className="text-xs text-muted" htmlFor="component-catalog-json">
                {t("RuntimeHubComponents.pasteCatalogJson")}
              </label>
              <textarea
                id="component-catalog-json"
                rows={4}
                placeholder={t("RuntimeHubComponents.schemaversion1Componentid")}
                value={importText}
                onChange={(event) => setImportText(event.target.value)}
                className="mt-1 w-full rounded-md border border-border bg-background p-2 font-mono text-[11px] text-foreground"
              />
              <div className="mt-2 flex justify-end">
                <BusyButton
                  type="button"
                  busy={importing}
                  disabled={!importText.trim()}
                  onClick={() => void importCatalog({ text: importText })}
                >
                  <PackagePlus size={15} aria-hidden="true" /> {t("RuntimeHubComponents.addTheseVersions")}
                </BusyButton>
              </div>
            </div>
          </div>
        ) : null}
        {catalogNotice ? (
          <p className="text-xs text-muted" role="status">
            {t("RuntimeHubComponents.showingVersionsAlreadyKnownMachine", { catalogNotice })}
          </p>
        ) : null}
        <p className="text-xs text-muted">
          {t("RuntimeHubComponents.addingCatalogsVersionsRegistryDownloads")}
        </p>
        <label className="flex min-h-11 w-fit cursor-pointer items-center gap-2 text-xs text-muted">
          <input
            type="checkbox"
            checked={showInstalledOnly}
            onChange={(event) => setShowInstalledOnly(event.target.checked)}
            className="h-4 w-4 rounded border-border accent-[var(--color-accent)]"
          />
          {t("RuntimeHubComponents.showOnlyVersionsNotYet")}
        </label>
        <div id="component-registry-heading" className="grid gap-3 lg:grid-cols-2" aria-live="polite">
          {(showInstalledOnly ? notYetInstalled : componentRegistry).length ? (
            groupRegistryByComponent(showInstalledOnly ? notYetInstalled : componentRegistry).map(
              (group) => <RegistryComponentCard key={group[0].componentId} entries={group} />,
            )
          ) : (
            <div className="rounded-lg border border-dashed border-border p-6 text-center text-sm text-muted lg:col-span-2">
              {componentRegistry.length
                ? t("RuntimeHubComponents.everyKnownVersionAlreadyInstalled")
                : t("RuntimeHubComponents.noComponentVersionsRegisteredYet")}
            </div>
          )}
        </div>
      </section>
    </div>
  );
}

export default RuntimeHubComponents;
