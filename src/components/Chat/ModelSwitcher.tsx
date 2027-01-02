import { Suspense, useEffect, useRef, useState } from "react";
import { lazy } from "../../app/lazy";
import { Check, ChevronDown, Loader2, MessagesSquare, Plus, Search, TriangleAlert } from "lucide-react";

import { providerIsConnected, useModelStore, type CloudModelRetirementWarning } from "../../store/modelStore";
import { useSettingsStore, DEFAULT_PROVIDER_MODEL_FILTER } from "../../store/settingsStore";
import { cloudModelRetirementWarning } from "../../lib/modelRetirement";
import { shownError, useT } from "../../lib/i18n";
import { localModelTargetKey, ollamaModelTargetKey, providerModelTargetKey } from "../../lib/modelTargets";
import {
  appModelKey,
  appModelName,
  chooseModel,
  followApp,
  isAppChoice,
  localModelState,
  shownModelProblem,
  makeAppModel,
  useOwnModel,
  type ModelChoice,
} from "../../lib/sessionModel";
import { visibleProviderModelsForProvider } from "../../lib/providerModelSelection";

const AddModelDialog = lazy(() =>
  import("./AddModelDialog").then((module) => ({ default: module.AddModelDialog })),
);

/** Shared search predicate kept pure so picker filtering remains cheap/testable. */
export function modelMatchesQuery(query: string, ...values: Array<string | null | undefined>): boolean {
  const needle = query.trim().toLowerCase();
  if (!needle) return true;
  return values.some((value) => value?.toLowerCase().includes(needle));
}

/** Model Retirement and Compatibility Warnings (ROADMAP.md Phase 8, item 14): a plain-language tooltip for a flagged cloud model, favoring a concrete "switch to this" suggestion when one is available. */
function retirementTooltip(
  t: (key: string, vars?: Record<string, string | number>) => string,
  warning: CloudModelRetirementWarning,
): string {
  return warning.suggested_replacement_model_id
    ? t("ModelSwitcher.retiredTooltipWithReplacement", {
        reason: warning.reason,
        replacement: warning.suggested_replacement_model_id,
      })
    : t("ModelSwitcher.retiredTooltipNoReplacement", { reason: warning.reason, note: warning.replacement_note });
}

/**
 * Point-of-use chat model picker. With a `sessionId` it picks the model of that
 * chat and can let the chat follow the app again. Without one it picks the app's
 * model. In addition to switching already available
 * targets, it owns discovery/search and opens a lazy-loaded setup dialog, so a
 * user who reaches "No model" never has to know which Settings subsection
 * configures which runtime/provider.
 *
 * `placement` defaults to "up" for ChatWindow's bottom composer; panels near
 * the top of a scroll container pass "down" so the dropdown is not clipped.
 */
export function ModelSwitcher(
  { sessionId = null, placement = "up" }: { sessionId?: string | null; placement?: "up" | "down" } = {},
) {
  const installed = useModelStore((s) => s.installed);
  const ollamaModels = useModelStore((s) => s.ollamaModels);
  const own = useOwnModel(sessionId);
  const appKey = useModelStore(appModelKey);
  const appName = useModelStore(appModelName);
  const current = own?.key ?? appKey;
  const localPath = useModelStore((s) =>
    own ? (own.kind === "local" ? own.modelPath : null) : s.activeProvider === "local" ? s.active?.path ?? null : null);
  const localStatus = useModelStore((s) => (localPath ? localModelState(localPath, s).status : null));
  const loadError = useModelStore((s) => (own && localPath ? localModelState(localPath, s).error : null));
  const problem = useModelStore((s) => (own ? shownModelProblem(own, s) : null));
  const starting = localStatus === "starting";
  const providers = useModelStore((s) => s.providers);
  const providerModels = useModelStore((s) => s.providerModels);
  // Subscribe so retirement badges update when the async check resolves.
  useModelStore((s) => s.providerModelRetirements);
  const isNewChatModel = useModelStore((s) => own !== null && isAppChoice(own, s));
  const appProviderId = useModelStore((s) => (s.activeProvider === "provider" ? s.activeProviderId : null));
  const appProviderModel = useModelStore((s) => (s.activeProvider === "provider" ? s.activeProviderModel : null));
  const activeProviderId = own ? (own.kind === "provider" ? own.providerId : null) : appProviderId;
  const activeProviderModel = own ? (own.kind === "provider" ? own.model : null) : appProviderModel;
  const providerModelFilters = useSettingsStore((s) => s.providerModelFilters);
  const { t } = useT();

  const connectedProviders = providers.filter(providerIsConnected);
  // Embedding-only GGUFs can be installed for Knowledge Stacks, but they
  // cannot answer chat requests and must never appear as chat targets.
  const installedChatModels = installed.filter((model) => model.kind === "chat");

  // A chat that follows the app has its tick at that row.
  const ticked = sessionId && !own ? null : current;

  const [open, setOpen] = useState(false);
  const [addModelOpen, setAddModelOpen] = useState(false);
  const [query, setQuery] = useState("");
  const containerRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!open) return;
    function handlePointerDown(event: PointerEvent) {
      if (containerRef.current && !containerRef.current.contains(event.target as Node)) {
        setOpen(false);
      }
    }
    window.addEventListener("pointerdown", handlePointerDown);
    function handleKeyDown(event: KeyboardEvent) {
      if (event.key === "Escape") closePicker();
    }
    window.addEventListener("keydown", handleKeyDown, true);
    return () => {
      window.removeEventListener("pointerdown", handlePointerDown);
      window.removeEventListener("keydown", handleKeyDown, true);
    };
  }, [open]);

  useEffect(() => {
    if (!open) setQuery("");
  }, [open]);

  const label = own ? own.displayName : appName;
  const warning = own && (problem
    ? t(`SessionModel.${problem}`, { model: own.displayName, provider: own.label })
    : loadError && t("SessionModel.notLoaded", { model: own.displayName, reason: shownError(loadError) }));

  const activeRetirement =
    activeProviderId && activeProviderModel
      ? cloudModelRetirementWarning(activeProviderId, activeProviderModel)
      : null;

  // Section labels are searchable alongside model names, so "ollama" or the
  // localized "Local" narrows to that section the way a provider name does.
  const localSectionLabel = t("ModelSwitcher.localSectionLabel");
  const ollamaSectionLabel = t("ModelSwitcher.ollamaSectionLabel");

  // Resolved once and reused for both the count and the filtered groups —
  // this runs on every render of a component subscribed to a dozen store
  // slices, so sweeping the provider inventory twice is worth avoiding.
  const providerInventory = connectedProviders.map((provider) => ({
    provider,
    models: visibleProviderModelsForProvider(
      provider.id,
      providerModels[provider.id] ?? [],
      providerModelFilters[provider.id] ?? DEFAULT_PROVIDER_MODEL_FILTER,
      { activeProvider: activeProviderId ? "provider" : "local", activeProviderId, activeProviderModel },
    ),
  }));

  const filteredLocalModels = installedChatModels.filter((model) =>
    modelMatchesQuery(query, localSectionLabel, model.id, model.name),
  );
  const providerGroups = providerInventory
    .map(({ provider, models }) => ({
      provider,
      models: models.filter((model) => modelMatchesQuery(query, provider.label, model.id)),
    }))
    .filter((group) => group.models.length > 0);
  const filteredOllamaModels = ollamaModels.filter((model) =>
    modelMatchesQuery(query, ollamaSectionLabel, model.name),
  );
  const hasAnyVisibleModel =
    filteredLocalModels.length > 0 || providerGroups.length > 0 || filteredOllamaModels.length > 0;
  const totalAvailableModelCount =
    installedChatModels.length +
    ollamaModels.length +
    providerInventory.reduce((count, group) => count + group.models.length, 0);

  /** Close and return focus to the trigger. Used by every close the user
   * drives from the keyboard or from a row — not by outside-click, which has
   * its own new focus target already. */
  function closePicker() {
    setOpen(false);
    triggerRef.current?.focus();
  }

  function choose(choice: ModelChoice) {
    chooseModel(sessionId, choice).catch((error: unknown) => {
      console.error("Failed to choose the model", error);
    });
    closePicker();
  }

  function openAddModel() {
    setOpen(false);
    setAddModelOpen(true);
  }

  return (
    <>
      <div ref={containerRef} className="relative inline-block min-w-0 max-w-[10rem]">
        <button
          ref={triggerRef}
          type="button"
          onClick={() => setOpen((prev) => !prev)}
          aria-haspopup="true"
          aria-expanded={open}
          aria-busy={starting}
          className="flex w-full cursor-pointer items-center gap-1 text-xs font-mono text-muted hover:text-foreground"
        >
          {starting && <Loader2 size={12} className="shrink-0 animate-spin" aria-label={t("ModelCard.statusStarting")} />}
          {label ? <span className="truncate">{label}</span> : <span className="truncate text-faint">{t("ModelSwitcher.noModel")}</span>}
          {warning && (
            <span className="shrink-0" title={warning}>
              <TriangleAlert size={12} className="text-danger" aria-label={warning} />
            </span>
          )}
          {activeRetirement && (
            <span className="shrink-0" title={retirementTooltip(t, activeRetirement)}>
              <TriangleAlert size={12} className="text-warning" aria-label={t("ModelSwitcher.retiredBadge")} />
            </span>
          )}
          <ChevronDown size={12} className="shrink-0" />
        </button>

        {open && (
          <div
            // 16rem, not the 20rem this panel first shipped at: it also renders
            // inside the right sidebar (PmCopilotPanel, EvidenceBoardPanel),
            // which is 288px by default, and a 320px panel overflowed left into
            // a scroll container whose overflow-x is not visible.
            className={`absolute right-0 z-20 flex max-h-[70vh] w-64 flex-col overflow-hidden rounded-lg border border-border bg-background shadow-lg ${
              placement === "down" ? "top-full mt-1" : "bottom-full mb-1"
            }`}
          >
            {totalAvailableModelCount > 0 && (
              <div className="shrink-0 border-b border-border p-2">
                <div className="relative">
                  <Search size={14} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-faint" />
                  <input
                    type="text"
                    value={query}
                    onChange={(event) => setQuery(event.target.value)}
                    onKeyDown={(event) => event.stopPropagation()}
                    placeholder={t("ComparePicker.searchPlaceholder")}
                    autoFocus
                    className="h-8 w-full rounded-md border border-border bg-surface py-1.5 pl-8 pr-3 text-sm text-foreground placeholder:text-faint focus:outline-none focus:ring-2 focus:ring-accent"
                  />
                </div>
              </div>
            )}

            {warning && <p role="alert" className="shrink-0 border-b border-border px-3 py-2 text-xs text-danger">{warning}</p>}

            <div className="min-h-0 flex-1 overflow-y-auto py-1 [overscroll-behavior:contain]">
              {sessionId && !query.trim() && (appName || own) && (
                <button
                  type="button"
                  onClick={() => {
                    followApp(sessionId);
                    closePicker();
                  }}
                  title={t("ModelSwitcher.appModelHint")}
                  className="flex w-full cursor-pointer items-center justify-between gap-2 px-3 py-2 text-left text-sm hover:bg-surface-2"
                >
                  <span className="min-w-0">
                    <span className="block truncate">{t("ModelSwitcher.appModel")}</span>
                    <span className="block truncate text-xs text-faint">{appName ?? t("ModelSwitcher.noModel")}</span>
                  </span>
                  {!own && <Check size={14} className="shrink-0 text-accent" />}
                </button>
              )}
              {filteredLocalModels.length > 0 && (
                <>
                  <p className="px-3 pb-1 pt-2 text-[11px] font-semibold uppercase tracking-wider text-faint">{t("ModelSwitcher.localSectionLabel")}</p>
                  {filteredLocalModels.map((model) => {
                    const isActive = ticked === localModelTargetKey(model.id);
                    return (
                      <button
                        key={model.id}
                        type="button"
                        onClick={() => choose({ kind: "local", model })}
                        className="flex w-full cursor-pointer items-center justify-between px-3 py-2 text-left text-sm hover:bg-surface-2"
                      >
                        <span className="truncate">{model.name}</span>
                        {isActive && <Check size={14} className="shrink-0 text-accent" />}
                      </button>
                    );
                  })}
                </>
              )}

              {providerGroups.map(({ provider, models }) => (
                <div key={provider.id}>
                  <p className="px-3 pb-1 pt-2 text-[11px] font-semibold uppercase tracking-wider text-faint">{provider.label}</p>
                  {models.map((model) => {
                    const isActive = ticked === providerModelTargetKey(provider.id, model.id);
                    const retirement = cloudModelRetirementWarning(provider.id, model.id);
                    return (
                      <button
                        key={`${provider.id}/${model.id}`}
                        type="button"
                        onClick={() => choose({ kind: "provider", providerId: provider.id, model: model.id })}
                        className="flex w-full cursor-pointer items-center justify-between gap-1.5 px-3 py-2 text-left text-sm hover:bg-surface-2"
                      >
                        <span className="truncate">{model.id}</span>
                        <span className="flex shrink-0 items-center gap-1.5">
                          {retirement && (
                            <span title={retirementTooltip(t, retirement)}>
                              <TriangleAlert size={13} className="text-warning" aria-label={t("ModelSwitcher.retiredBadge")} />
                            </span>
                          )}
                          {isActive && <Check size={14} className="text-accent" />}
                        </span>
                      </button>
                    );
                  })}
                </div>
              ))}

              {filteredOllamaModels.length > 0 && (
                <>
                  <p className="px-3 pb-1 pt-2 text-[11px] font-semibold uppercase tracking-wider text-faint">{t("ModelSwitcher.ollamaSectionLabel")}</p>
                  {filteredOllamaModels.map((model) => {
                    const isActive = ticked === ollamaModelTargetKey(model.name);
                    return (
                      <button
                        key={model.name}
                        type="button"
                        onClick={() => choose({ kind: "ollama", model: model.name })}
                        className="flex w-full cursor-pointer items-center justify-between px-3 py-2 text-left text-sm hover:bg-surface-2"
                      >
                        <span className="flex min-w-0 items-center gap-1.5">
                          <span className="truncate">{model.name}</span>
                          {model.is_cloud && <span className="shrink-0 text-[10px] text-faint">{t("ModelSwitcher.cloudBadge")}</span>}
                        </span>
                        {isActive && <Check size={14} className="shrink-0 text-accent" />}
                      </button>
                    );
                  })}
                </>
              )}

              {!hasAnyVisibleModel && (
                <div className="px-4 py-6 text-center">
                  <p className="text-sm font-medium text-foreground">
                    {query.trim() ? t("ComparePicker.noResultsTitle") : t("ModelSwitcher.noModel")}
                  </p>
                  {!query.trim() && (
                    <p className="mt-1 text-xs text-faint">{t("ModelSwitcher.addModelHint")}</p>
                  )}
                </div>
              )}
            </div>

            <div className="shrink-0 border-t border-border p-1.5">
              {sessionId && own && !problem && !isNewChatModel && (
                <button
                  type="button"
                  onClick={() => {
                    makeAppModel(sessionId).catch((error: unknown) => console.error("Failed to choose the model", error));
                    closePicker();
                  }}
                  title={t("ModelSwitcher.useForNewChatsHint", { model: own.displayName })}
                  className="flex w-full items-center gap-2 rounded-md px-2.5 py-2 text-left text-sm text-foreground hover:bg-surface-2"
                >
                  <MessagesSquare size={15} className="shrink-0 text-accent" />
                  {t("ModelSwitcher.useForNewChats")}
                </button>
              )}
              <button
                type="button"
                onClick={openAddModel}
                className="flex w-full items-center gap-2 rounded-md px-2.5 py-2 text-left text-sm font-medium text-foreground hover:bg-surface-2"
              >
                <Plus size={15} className="text-accent" />
                {t("OllamaPanel.addModelLabel")}
              </button>
            </div>
          </div>
        )}
      </div>

      {addModelOpen && (
        <Suspense
          fallback={
            <div className="fixed inset-0 z-[80] flex items-center justify-center bg-black/45 backdrop-blur-[2px]">
              <div className="h-5 w-5 animate-spin rounded-full border-2 border-border border-t-accent" />
            </div>
          }
        >
          <AddModelDialog sessionId={sessionId} open onClose={() => setAddModelOpen(false)} />
        </Suspense>
      )}
    </>
  );
}

export default ModelSwitcher;
