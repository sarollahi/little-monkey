/**
 * Studio's tool section: install a sidecar tool, then run it.
 *
 * Nothing in this file knows what any tool does. The form in the rail is drawn
 * entirely from the manifest the running tool served — that indirection is the
 * point, and it is what lets a new tool arrive as a download rather than as a
 * release of this app. See `src-tauri/src/studio_tools.rs` for the contract and
 * for why a tool is a process rather than a plugin.
 *
 * Installing goes through the Runtime Hub's component path, unchanged: it
 * already downloads, checks a published SHA-256, keeps versions and can roll
 * back, so a tool is never less verified than a runtime is.
 */
import { useCallback, useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import { open } from "@tauri-apps/plugin-dialog";
import { Trash2 } from "lucide-react";

import { Button, IconButton, Listbox, StatusPill } from "../ui";
import { SettingsCard } from "./SettingsCard";
import { pickImageBase64 } from "../../lib/imageAttachment";
import { useT, shownError } from "../../lib/i18n";
import { formatBytes, studioClient, type GenerationEntry } from "../../lib/studioClient";
import { CreatorHubPanel } from "./CreatorHubPanel";
import {
  clampToolNumber,
  isToolNoRoom,
  missingRequired,
  shortToolVersion,
  toolDefaults,
  toolFile,
  toolsClient,
  DEFAULT_STUDIO_TOOL_CATALOG_URL,
  type StudioTool,
  type StudioToolOffer,
  type ToolInput,
  type ToolInputs,
  type ToolManifest,
  type ToolNoRoom,
} from "../../lib/studioTools";
import {
  createM3OperationId,
  runtimeHubClient,
  type M3ComponentCatalogEntry,
  type M3InstalledComponent,
} from "../../lib/runtimeHubClient";
import { formatDate } from "../../lib/format";
import "../../lib/i18n/settingsTexts";

interface Props {
  /** Sidebar node to render this tool's settings into, shared with the
   *  generation form so both sections use the same column. */
  railSlot: HTMLElement | null;
}

export function ToolPanel({ railSlot }: Props) {
  const { t } = useT();
  const [tools, setTools] = useState<StudioTool[]>([]);
  const [available, setAvailable] = useState<StudioToolOffer[]>([]);
  /** What the Runtime Hub has installed, or null while that is not known. */
  const [components, setComponents] = useState<M3InstalledComponent[] | null>(null);
  const [selectedId, setSelectedId] = useState<string>("");
  /** Counts up to start the selected tool again: after its update, and when it
   *  did not start and is clicked once more. */
  const [starts, setStarts] = useState(0);
  const [manifest, setManifest] = useState<ToolManifest | null>(null);
  const [values, setValues] = useState<ToolInputs>({});
  const [results, setResults] = useState<GenerationEntry[]>([]);
  const [previews, setPreviews] = useState<Record<string, string>>({});
  const [running, setRunningTools] = useState<string[]>([]);
  const [installing, setInstalling] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | ToolNoRoom | null>(null);

  const refresh = useCallback(async () => {
    try {
      const [library, resident] = await Promise.all([
        toolsClient.list(),
        toolsClient.running(),
      ]);
      setTools(library);
      setRunningTools(resident);
    } catch (cause) {
      setError(String(cause));
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const loadComponents = useCallback(async () => {
    const installed = await runtimeHubClient.componentInstalled().catch(() => null);
    setComponents(installed);
    return installed;
  }, []);

  useEffect(() => {
    void loadComponents();
  }, [loadComponents]);

  const loadOffers = useCallback(async () => {
    try {
      setAvailable(await toolsClient.offers());
    } catch {
      setAvailable([]);
    }
  }, []);

  /** Whether a tool failed for want of its file. Its row says so then, and what
   *  to do about it. */
  const lostItsFile = useCallback(
    async (toolId: string) => {
      const [library, installed] = await Promise.all([
        toolsClient.list().catch(() => []),
        loadComponents(),
      ]);
      const tool = library.find((candidate) => candidate.id === toolId);
      const lost = !!tool && !!installed && toolFile(tool, installed).state !== "ready";
      // The list of available tools called this version installed until now.
      if (lost) void loadOffers();
      return lost;
    },
    [loadComponents, loadOffers],
  );

  // Refresh the publisher's signed Studio-tool catalog in the background. A
  // failure is not worth an error banner: offline users can still see tools
  // already imported or installed, and the catalog can be retried next launch.
  const loadAvailable = useCallback(async () => {
    try {
      await runtimeHubClient.componentSyncCatalog({
        operationId: createM3OperationId("studio-tools-catalog"),
        url: DEFAULT_STUDIO_TOOL_CATALOG_URL,
      });
    } catch {
      // Catalog discovery is best-effort; install still verifies the artifact.
    }
    await loadOffers();
  }, [loadOffers]);

  useEffect(() => {
    void loadAvailable();
  }, [loadAvailable]);

  /** Manual import remains the air-gapped/self-hosted fallback. */
  const importCatalog = async () => {
    const picked = await open({
      directory: false,
      multiple: false,
      filters: [{ name: t("ToolPanel.toolCatalog"), extensions: ["json"] }],
    });
    if (typeof picked !== "string") return;
    setError(null);
    try {
      await toolsClient.importCatalog(picked);
      await loadOffers();
    } catch (cause) {
      setError(String(cause));
    }
  };

  const selected = useMemo(
    () => tools.find((tool) => tool.id === selectedId) ?? null,
    [tools, selectedId],
  );

  // Selecting a tool starts it: the manifest is the only way to know what to
  // draw, and it is served by the running process. The tool is left running
  // afterwards so a second run does not reload its model — "Release memory"
  // is how the user takes that back, exactly as the engine works.
  useEffect(() => {
    if (!selectedId) {
      setManifest(null);
      return;
    }
    let cancelled = false;
    setStarting(true);
    setError(null);
    setManifest(null);
    void (async () => {
      try {
        const served = await toolsClient.manifest(selectedId);
        if (cancelled) return;
        setManifest(served);
        setValues(toolDefaults(served));
        // Starting it changed what is resident, and that drives whether the
        // release buttons are offered at all.
        setRunningTools(await toolsClient.running());
      } catch (cause) {
        if (!(await lostItsFile(selectedId)) && !cancelled) {
          setError(isToolNoRoom(cause) ? cause : String(cause));
        }
      } finally {
        if (!cancelled) setStarting(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [selectedId, starts, lostItsFile]);

  const select = (toolId: string) => {
    if (toolId === selectedId && !manifest && !starting) setStarts((count) => count + 1);
    setSelectedId(toolId);
  };

  const install = async (entry: M3ComponentCatalogEntry) => {
    setInstalling(entry.downloadUrl);
    setError(null);
    try {
      const component = await runtimeHubClient.componentInstall({
        operationId: createM3OperationId("studio-tool-install"),
        request: { entry },
      });
      // The hub owns the bytes and their versions; the library entry only
      // points at whichever version is active, so an upgrade is the same call
      // again with the new path. It waits for a run of the old version and
      // then stops it.
      const active = component.versions.find(
        (version) => version.versionKey === component.activeVersionKey,
      );
      if (!active) throw new Error(t("ToolPanel.installedToolHasNoActive"));
      setTools(
        await toolsClient.add({
          id: component.componentId,
          name: component.displayName,
          path: active.artifactPath,
          version: active.version,
          managed: true,
        }),
      );
      await Promise.all([loadComponents(), loadOffers()]);
      setSelectedId(component.componentId);
      setStarts((count) => count + 1);
    } catch (cause) {
      setError(String(cause));
    } finally {
      setInstalling(null);
    }
  };

  const addLocal = async () => {
    const picked = await open({ directory: false, multiple: false });
    if (typeof picked !== "string") return;
    setError(null);
    try {
      const name = picked.split(/[/\\]/).pop() ?? picked;
      const id = `local-${name.replace(/[^A-Za-z0-9._-]/g, "-")}`;
      setTools(
        await toolsClient.add({
          // Derived from the path so re-adding the same binary replaces its
          // entry instead of stacking duplicates.
          id,
          name,
          path: picked,
          version: null,
          managed: false,
        }),
      );
      setSelectedId(id);
    } catch (cause) {
      setError(String(cause));
    }
  };

  const remove = async (toolId: string) => {
    setError(null);
    try {
      setTools(await toolsClient.remove(toolId));
      if (selectedId === toolId) setSelectedId("");
      await Promise.all([loadComponents(), loadOffers()]);
    } catch (cause) {
      setError(String(cause));
    }
  };

  const setValue = (key: string, value: ToolInputs[string] | undefined) =>
    setValues((current) => {
      if (value === undefined) {
        const { [key]: _dropped, ...rest } = current;
        return rest;
      }
      return { ...current, [key]: value };
    });

  /** The same native picker the generation form uses for its init and
   *  conditioning images: the tool contract wants bare base64, which is what it
   *  hands back. */
  const readImageInto = async (key: string) => {
    try {
      const base64 = await pickImageBase64();
      if (base64) setValue(key, base64);
    } catch (cause) {
      setError(String(cause));
    }
  };

  const useNewestResult = async (key: string) => {
    setError(null);
    try {
      // The gallery is stored oldest-first, so the newest run is the last row.
      const gallery = await studioClient.gallery();
      const newest = gallery[gallery.length - 1];
      if (!newest) return;
      const dataUrl = await studioClient.mediaDataUrl(newest.artifactId);
      setValue(key, dataUrl.slice(dataUrl.indexOf(",") + 1));
    } catch (cause) {
      setError(String(cause));
    }
  };

  const missing = manifest ? missingRequired(manifest, values) : [];

  const run = async () => {
    if (!manifest || missing.length > 0) return;
    setBusy(true);
    setError(null);
    try {
      const entries = await toolsClient.run(selectedId, values);
      setResults(entries);
      const shown: Record<string, string> = {};
      for (const entry of entries) {
        shown[entry.artifactId] = await studioClient.mediaDataUrl(entry.artifactId);
      }
      setPreviews(shown);
    } catch (cause) {
      if (!(await lostItsFile(selectedId))) {
        setError(isToolNoRoom(cause) ? cause : String(cause));
      }
    } finally {
      setBusy(false);
    }
  };

  const library = tools.map((tool) => {
    const file = components && toolFile(tool, components);
    return { tool, state: file?.state ?? "ready", reinstall: file?.reinstall };
  });

  const offerLabel = ({ entry, state }: StudioToolOffer) => {
    const busyWithIt = installing === entry.downloadUrl;
    if (state === "installed") return t("Studio.tools.installed");
    if (state === "update") return busyWithIt ? t("Studio.tools.updating") : t("Studio.tools.update");
    if (busyWithIt) return t("Studio.tools.installing");
    return state === "reinstall"
      ? t("RuntimeHubComponents.installAgain")
      : t("Studio.tools.install");
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-y-auto p-4">
      <header className="mb-4">
        <h1 className="text-sm font-medium">{t("Studio.tools.title")}</h1>
        <p className="mt-1 text-xs text-muted">{t("Studio.tools.subtitle")}</p>
      </header>

      {error && (
        <p className="mb-3 rounded border border-danger/40 bg-danger/10 px-3 py-2 text-xs text-danger">
          {isToolNoRoom(error)
            ? t("Studio.tools.noRoom", {
                tool: error.noRoom.tool,
                folder: error.noRoom.folder,
                free: formatBytes(error.noRoom.freeBytes),
              })
            : shownError(error)}
        </p>
      )}

      <section className="mb-4">
        <div className="mb-2 flex items-center justify-between">
          <h2 className="text-xs font-medium text-muted">{t("Studio.tools.library")}</h2>
          <Button size="sm" variant="secondary" onClick={() => void addLocal()}>
            {t("Studio.tools.addLocal")}
          </Button>
        </div>
        {tools.length === 0 ? (
          <p className="text-xs text-faint">{t("Studio.tools.empty")}</p>
        ) : (
          <div className="grid gap-2">
            {library.map(({ tool, state, reinstall }) => (
              <div
                key={tool.id}
                className={`flex items-center justify-between gap-2 rounded-lg border p-2.5 ${
                  tool.id === selectedId ? "border-accent bg-accent/5" : "border-border bg-surface"
                }`}
              >
                <button
                  type="button"
                  className="min-w-0 flex-1 text-left"
                  onClick={() => select(tool.id)}
                >
                  <span className="flex items-center gap-2">
                    <span className="truncate text-xs font-medium">{tool.name}</span>
                    {/* The pill carries no tooltip of its own, and the
                        difference between a digest-checked download and a
                        binary the user pointed at is worth explaining rather
                        than leaving to one word. */}
                    {state !== "ready" ? (
                      <StatusPill tone="danger">
                        {state === "missing"
                          ? t("RuntimeHubShared.fileMissing")
                          : t("RuntimeHubShared.fileDamaged")}
                      </StatusPill>
                    ) : (
                      <span
                        title={
                          tool.managed
                            ? t("Studio.tools.managedHint")
                            : t("Studio.tools.unmanagedHint")
                        }
                      >
                        <StatusPill tone={tool.managed ? "success" : "warning"}>
                          {tool.managed ? t("Studio.tools.managed") : t("Studio.tools.unmanaged")}
                        </StatusPill>
                      </span>
                    )}
                  </span>
                  {tool.version && (
                    <span
                      className="mt-0.5 block text-[11px] text-faint"
                      title={tool.version}
                    >
                      {t("Studio.tools.version", { version: shortToolVersion(tool.version) })}
                    </span>
                  )}
                  {state !== "ready" && (
                    <span className="mt-0.5 block text-[11px] text-danger">
                      {state === "missing"
                        ? t("Studio.tools.fileMissing")
                        : t("Studio.tools.fileDamaged")}
                    </span>
                  )}
                </button>
                {reinstall && (
                  <Button
                    size="sm"
                    disabled={installing !== null}
                    onClick={() => void install(reinstall)}
                  >
                    {installing === reinstall.downloadUrl
                      ? t("Studio.tools.installing")
                      : t("RuntimeHubComponents.installAgain")}
                  </Button>
                )}
                <IconButton
                  aria-label={t("Studio.tools.remove")}
                  title={t("Studio.tools.remove")}
                  onClick={() => void remove(tool.id)}
                >
                  <Trash2 size={14} />
                </IconButton>
              </div>
            ))}
          </div>
        )}
      </section>

      <section className="mb-4">
        <div className="mb-2 flex items-center justify-between">
          <h2 className="text-xs font-medium text-muted">{t("Studio.tools.available")}</h2>
          <Button size="sm" variant="secondary" onClick={() => void importCatalog()}>
            {t("Studio.tools.importCatalog")}
          </Button>
        </div>
        {available.length === 0 ? (
          <p className="text-xs text-faint">{t("Studio.tools.noneAvailable")}</p>
        ) : (
          <div className="grid gap-2">
            {available.map((offer) => (
              <div
                key={offer.entry.downloadUrl}
                className="flex items-center justify-between gap-2 rounded-lg border border-border bg-surface p-2.5"
              >
                <span className="min-w-0">
                  <span className="block truncate text-xs font-medium">
                    {offer.entry.displayName}
                  </span>
                  <span className="block text-[11px] text-faint" title={offer.entry.version}>
                    {[
                      shortToolVersion(offer.entry.version),
                      formatDate(offer.publishedAtMs),
                      formatBytes(offer.entry.sizeBytes),
                      offer.publisher,
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </span>
                  {offer.entry.compatibilityNote && (
                    <span className="block text-[11px] text-warning">
                      {offer.entry.compatibilityNote}
                    </span>
                  )}
                </span>
                <Button
                  size="sm"
                  variant={offer.state === "update" ? "primary" : "secondary"}
                  disabled={installing !== null || offer.state === "installed"}
                  onClick={() => void install(offer.entry)}
                >
                  {offerLabel(offer)}
                </Button>
              </div>
            ))}
          </div>
        )}
      </section>

      {results.length > 0 && (
        <section>
          <h2 className="mb-2 text-xs font-medium text-muted">{t("Studio.tools.results")}</h2>
          <div className="grid grid-cols-2 gap-2">
            {results.map((entry) => (
              <figure key={entry.entryId} className="overflow-hidden rounded-lg border border-border">
                {previews[entry.artifactId] && entry.mediaType.startsWith("image/") ? (
                  <img
                    src={previews[entry.artifactId]}
                    alt={entry.prompt}
                    className="block w-full"
                  />
                ) : (
                  <figcaption className="p-2 text-[11px] text-faint">{entry.mediaType}</figcaption>
                )}
              </figure>
            ))}
          </div>
        </section>
      )}

      <CreatorHubPanel />

      {railSlot
        ? createPortal(
            <div className="grid content-start gap-3 [&>*]:min-w-0">
              {!selected ? (
                <p className="text-xs text-faint">{t("Studio.tools.select")}</p>
              ) : starting ? (
                <p className="text-xs text-faint">{t("Studio.tools.starting")}</p>
              ) : manifest ? (
                <>
                  {manifest.licenseNotice && !manifest.licenseNotice.commercialUseAllowed && (
                    <div
                      role="alert"
                      className="rounded-lg border border-warning/50 bg-warning/10 p-3 text-xs"
                    >
                      <p className="font-medium text-warning">{manifest.licenseNotice.title}</p>
                      <p className="mt-1 text-muted">{manifest.licenseNotice.message}</p>
                      {manifest.licenseNotice.url && (
                        <a
                          className="mt-2 inline-block text-accent underline"
                          href={manifest.licenseNotice.url}
                          target="_blank"
                          rel="noreferrer"
                        >
                          {t("Studio.tools.licenseDetails")}
                        </a>
                      )}
                    </div>
                  )}
                  <SettingsCard
                    title={manifest.name}
                    hint={manifest.description ?? undefined}
                  >
                    <div className="grid gap-3">
                      {manifest.inputs.map((input) => (
                        <ToolField
                          key={input.key}
                          input={input}
                          value={values[input.key]}
                          onChange={(next) => setValue(input.key, next)}
                          onPickImage={() => void readImageInto(input.key)}
                          onUseNewest={() => void useNewestResult(input.key)}
                        />
                      ))}
                    </div>
                  </SettingsCard>
                  <Button
                    disabled={busy || missing.length > 0}
                    onClick={() => void run()}
                    title={
                      missing.length > 0
                        ? t("Studio.tools.missing", { fields: missing.join(", ") })
                        : undefined
                    }
                  >
                    {busy ? t("Studio.tools.running") : t("Studio.tools.run")}
                  </Button>
                  {/* Only offered for tools actually holding memory, and
                      scoped to the selected one — several stay warm at once, so
                      an unconditional "release everything" would throw away a
                      tool the user is mid-way through using. */}
                  {running.includes(selectedId) && (
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => {
                        void toolsClient.stop(selectedId).then(refresh);
                      }}
                    >
                      {t("Studio.tools.stop")}
                    </Button>
                  )}
                  {running.length > 1 && (
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => {
                        void toolsClient.stop().then(refresh);
                      }}
                    >
                      {t("Studio.tools.stopAll", { count: String(running.length) })}
                    </Button>
                  )}
                </>
              ) : null}
            </div>,
            railSlot,
          )
        : null}
    </div>
  );
}

interface FieldProps {
  input: ToolInput;
  value: ToolInputs[string] | undefined;
  onChange: (value: ToolInputs[string] | undefined) => void;
  onPickImage: () => void;
  onUseNewest: () => void;
}

/**
 * One control, chosen by the kind the manifest declared.
 *
 * The `default` case is deliberate rather than exhaustive-by-type: a tool is
 * untrusted input, and although the backend refuses a manifest with an unknown
 * kind, a control that renders nothing is a better failure here than one that
 * throws inside the form.
 */
function ToolField({ input, value, onChange, onPickImage, onUseNewest }: FieldProps) {
  const { t } = useT();
  const label = (
    <span className="flex items-baseline justify-between gap-2">
      <span className="text-[11px] font-medium text-muted">{input.label}</span>
      {input.required && <span className="text-[11px] text-faint">*</span>}
    </span>
  );

  switch (input.kind) {
    case "image":
      return (
        <label className="grid gap-1" title={input.hint ?? undefined}>
          {label}
          {typeof value === "string" && value.length > 0 ? (
            <span className="grid gap-1">
              <img
                src={`data:image/png;base64,${value}`}
                alt={input.label}
                className="max-h-32 w-full rounded border border-border object-contain"
              />
              <Button size="sm" variant="secondary" onClick={() => onChange(undefined)}>
                {t("Studio.tools.clearImage")}
              </Button>
            </span>
          ) : (
            <span className="grid gap-1">
              <Button size="sm" variant="secondary" onClick={onPickImage}>
                {t("Studio.tools.pickImage")}
              </Button>
              <Button size="sm" variant="secondary" onClick={onUseNewest}>
                {t("Studio.tools.fromGallery")}
              </Button>
            </span>
          )}
        </label>
      );
    case "text":
      return (
        <label className="grid gap-1" title={input.hint ?? undefined}>
          {label}
          <input
            type="text"
            className="w-full rounded border border-border bg-surface px-2 py-1 text-xs"
            value={typeof value === "string" ? value : ""}
            onChange={(event) => onChange(event.target.value)}
          />
        </label>
      );
    case "number":
      return (
        <label className="grid gap-1" title={input.hint ?? undefined}>
          {label}
          <input
            type="number"
            className="w-full rounded border border-border bg-surface px-2 py-1 text-xs"
            value={typeof value === "number" ? value : ""}
            min={input.min ?? undefined}
            max={input.max ?? undefined}
            step={input.step ?? undefined}
            onChange={(event) => onChange(clampToolNumber(input, event.target.value))}
          />
        </label>
      );
    case "toggle":
      return (
        <label className="flex items-center gap-2" title={input.hint ?? undefined}>
          <input
            type="checkbox"
            checked={value === true}
            onChange={(event) => onChange(event.target.checked)}
          />
          <span className="text-[11px] font-medium text-muted">{input.label}</span>
        </label>
      );
    case "choice":
      return (
        <label className="grid gap-1" title={input.hint ?? undefined}>
          {label}
          <Listbox
            ariaLabel={input.label}
            value={typeof value === "string" ? value : ""}
            options={input.options.map((option) => ({
              value: option.value,
              label: option.label,
            }))}
            onChange={onChange}
          />
        </label>
      );
    default:
      return null;
  }
}
