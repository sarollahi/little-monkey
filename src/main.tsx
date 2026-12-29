import React from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import ReactDOM from "react-dom/client";
import { ErrorBoundary } from "./components/ErrorBoundary";
import "./index.css";
import { applyAppearance, subscribeToSystemTheme } from "./lib/theme";
import { resolveAppearanceSettings } from "./lib/appearanceProfiles";
import { startExtensionMarketplaceUpdateCoordinator } from "./lib/extensionMarketplaceUpdateCoordinator";

import { useSettingsStore } from "./store/settingsStore";
import { primaryRoot, useWorkspaceStore } from "./store/workspaceStore";
import { hydrateSessions, useSessionStore } from "./store/sessionStore";
import { hydratePrompts } from "./store/promptStore";
import { loadLocaleTranslations } from "./lib/i18n";
import { installModalFocus } from "./lib/modalFocus";
import { installStatusAnnouncer } from "./lib/statusAnnouncer";
import { useLocaleStore } from "./store/localeStore";
import { useSkillActivationPolicyStore } from "./store/skillActivationPolicyStore";

function committedAppearance() {
  const settings = useSettingsStore.getState();
  const workspaceKey = primaryRoot(useWorkspaceStore.getState().roots)?.path ?? null;
  return resolveAppearanceSettings(
    settings.deviceAppearance,
    settings.appearanceWorkspaceOverrides,
    workspaceKey,
  );
}

function applyCommittedAppearance(): void {
  applyAppearance(committedAppearance());
}

applyCommittedAppearance();
useSettingsStore.subscribe((settings, previous) => {
  if (
    settings.deviceAppearance !== previous.deviceAppearance
    || settings.appearanceWorkspaceOverrides !== previous.appearanceWorkspaceOverrides
  ) {
    applyCommittedAppearance();
  }
});
useWorkspaceStore.subscribe((workspace, previous) => {
  if (workspace.roots !== previous.roots) applyCommittedAppearance();
});
subscribeToSystemTheme(() => {
  const appearance = committedAppearance();
  if (appearance.themePreference === "system") applyAppearance(appearance);
});

// Sessions (and the prompt/persona library, same file-based pattern — see
// src-tauri/src/prompts.rs) are persisted in files in the app data dir and
// loaded asynchronously — render only after both hydrate so nothing a user
// does can race them and get overwritten. Design doc note: the doc places
// this "hydratePrompts() at boot in App.tsx" — `hydrateSessions()` itself
// actually lives here in main.tsx (pre-render, not an App.tsx effect), so
// `hydratePrompts()` follows suit for the same "no user action can race
// hydration" reason.
// The webview's native right-click menu ("Inspect Element", "AutoFill", ...)
// is a browser affordance, not an app one — suppress it everywhere in release
// builds. Kept in dev so the inspector stays one right-click away.
if (!import.meta.env.DEV) {
  document.addEventListener("contextmenu", (event) => event.preventDefault());
}

installModalFocus();
installStatusAnnouncer();

const page = new URLSearchParams(window.location.search);
const isDictation = page.get("dictate") === "1";
const isSmallWindow = page.get("overlay") === "1" || isDictation;
// The small windows do without it. Asked for here, so that it loads while the
// stores below hydrate.
const appReady = isSmallWindow ? null : import("./App");
const localeReady = loadLocaleTranslations(useLocaleStore.getState().locale);
const isFullProductE2e = !isSmallWindow && import.meta.env.VITE_COMPUTER_USE_FULL_PRODUCT_E2E === "1";
// The realtime-voice acceptance run needs a hydrated session store and a live
// microphone, so unlike the product golden above it starts after hydration —
// see the `isRealtimeAcceptance` block further down.
const isRealtimeAcceptance = !isSmallWindow && import.meta.env.VITE_LITTLE_MONKEY_REALTIME_ACCEPTANCE === "1";

// The product golden is itself the boot-time health check. Start it as soon as
// the webview module loads rather than making it wait behind optional store
// hydration; a stuck unrelated hydration promise must not turn a live Tauri
// process into an acceptance timeout with no evidence.
if (isFullProductE2e) {
  const reportBootstrapFailure = (error: unknown) => invoke("computer_use_full_product_report", {
    report: {
      status: "failed",
      error: error instanceof Error ? error.message : String(error),
      real_frontend_dispatcher: false,
      real_tauri_ipc: false,
    },
  }).catch(() => undefined);
  void import("./lib/computerUseFullProductE2e")
    .then(({ runComputerUseFullProductE2e }) => {
      window.setTimeout(() => {
        void runComputerUseFullProductE2e().catch(reportBootstrapFailure);
      }, 1_500);
    })
    .catch(reportBootstrapFailure);
}

if (isSmallWindow) {
  // Loaded only in its own window, so the main one does not start with it.
  const loaded = isDictation
    ? import("./components/Dictation/DictationWindow").then((module) => module.DictationWindow)
    : import("./components/Companion/CompanionOverlay").then((module) => module.CompanionOverlay);
  void Promise.all([loaded, localeReady]).then(([SmallWindow]) => {
    ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
      <React.StrictMode>
        <ErrorBoundary>
          <SmallWindow />
        </ErrorBoundary>
      </React.StrictMode>,
    );
  });
} else void Promise.all([hydrateSessions(), hydratePrompts(), useSkillActivationPolicyStore.getState().hydrate(), localeReady]).finally(async () => {
  // Secondary windows opened by the session menu's "Open in > Split view/New
  // window" (see src-tauri/src/system.rs `open_session_window`) load this
  // same entry point with `?session=<id>` — switch to it before the first
  // render. No-ops if the id doesn't exist.
  const preselectedSessionId = new URLSearchParams(window.location.search).get("session");
  if (preselectedSessionId) {
    useSessionStore.getState().switchSession(preselectedSessionId);
  }
  if (isRealtimeAcceptance) {
    void import("./lib/realtimeAcceptance")
      .then(({ reportRealtimeAcceptanceFromEnvironment }) => reportRealtimeAcceptanceFromEnvironment());
  }

  // Not needed for the first paint. Every window reports its own chats.
  void import("./lib/turnNotifications")
    .then(({ startTurnNotifications }) => startTurnNotifications())
    .catch((error: unknown) => console.error("Chat notifications could not start", error));
  // Marketplace update policy belongs to the application lifecycle, not to
  // whether Settings happens to be open. Only the primary window owns the
  // coordinator; secondary session windows load this entry point too.
  if (getCurrentWindow().label === "main") {
    startExtensionMarketplaceUpdateCoordinator();
    // Durable Issue-to-PR CI observations must resume at application boot,
    // not only when the Issue-to-PR panel is opened by a user.
    void import("./store/issueToPrStore")
      .then(({ useIssueToPrStore }) => useIssueToPrStore.getState().init())
      .catch((error: unknown) => console.error("Issue-to-PR recovery failed", error));
    // Operator-opted independent quality evidence is refreshed whether
    // Settings is open or not. Stale or failed receipts revoke auto-routing.
    // Readers run in the main-window lifecycle but are not a dependency of
    // the first paint. Loading them asynchronously avoids retaining their
    // ledger/quality implementation in the entry bundle.
    void Promise.all([
      import("./lib/swarmContinuousEvidence"),
      import("./lib/swarmBillingEvidence"),
    ]).then(([quality, billing]) => {
      quality.startContinuousSwarmQualityReader();
      billing.startSwarmBillingLedgerAndReceiptReader();
    }).catch((error: unknown) => {
      console.error("Failed to initialize swarm quality/billing readers", error);
    });
  }

  const { default: App } = await appReady!;
  // Top-level boundary: without it a render error anywhere unmounts the
  // entire tree and the window goes blank with no way back but a restart.
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
      <ErrorBoundary>
        <App />
      </ErrorBoundary>
    </React.StrictMode>,
  );
});
