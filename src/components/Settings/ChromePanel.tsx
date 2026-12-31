import { useEffect, useRef, useState } from "react";
import { CheckCircle2, CircleDashed, Copy, FolderOpen, Globe, ShieldQuestion } from "lucide-react";

import { chromeExtension, type ChromeExtensionView, type PairedBrowser } from "../../lib/chromeExtension";
import { errorMessage } from "../../lib/errors";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";
import { revealInFileManager } from "../../lib/storageUsage";
import { Button } from "../ui";

const CHECK_AGAIN = 2000;
/** By the extension's own ID: the store forwards that to its page. Not a link,
 * because the browser that opens links may be another one than Firefox. */
const FIREFOX_STORE = "https://addons.mozilla.org/firefox/addon/browser@little-monkey/";

/** A folder that the user has to pick in the browser. */
function Folder({ path, onError }: { path: string; onError: (error: string) => void }) {
  const { t } = useT();
  const [copied, setCopied] = useState(false);
  const failed = (reason: unknown) => onError(errorMessage(reason));
  return (
    <>
      <code className="mt-1 block select-all break-all rounded bg-background px-2 py-1.5">{path}</code>
      <div className="mt-2 flex flex-wrap gap-2">
        <Button size="sm" onClick={() => void navigator.clipboard.writeText(path).then(() => setCopied(true), failed)}>
          <Copy size={14} />{t(copied ? "ChromeSettings.copied" : "ChromeSettings.copyPath")}
        </Button>
        <Button size="sm" onClick={() => void revealInFileManager(path).catch(failed)}>
          <FolderOpen size={14} />{t("ChromeSettings.showFolder")}
        </Button>
      </div>
    </>
  );
}

/** As long as the backend takes it, see `CODE_TIME` in chrome_approvals.rs. */
const CODE_TIME = 3 * 60_000;

/** Pairs a browser, so that the panel there may answer the agent's questions. */
function Answers() {
  const { t } = useT();
  const [browsers, setBrowsers] = useState<PairedBrowser[]>([]);
  const [code, setCode] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const failed = (reason: unknown) => setError(errorMessage(reason));

  // Reading them can make the system ask for its password, so it is not repeated
  // without a reason: only while a code waits to be used.
  useEffect(() => {
    let active = true;
    let before: string | null = null;
    const look = () => chromeExtension.pairedBrowsers().then((next) => {
      if (!active) return;
      setBrowsers(next);
      const now = JSON.stringify(next);
      if (before !== null && before !== now) setCode(null);
      before = now;
    }, (reason) => { if (active) failed(reason); });
    void look();
    if (!code) return () => { active = false; };
    const timer = window.setInterval(look, CHECK_AGAIN);
    const end = window.setTimeout(() => setCode(null), CODE_TIME);
    return () => {
      active = false;
      window.clearInterval(timer);
      window.clearTimeout(end);
    };
  }, [code]);

  const names = [...new Set(browsers.map(({ name }) => name))].join(", ");
  return (
    <section className="flex flex-col gap-3 rounded-lg border border-border bg-surface p-4">
      <h3 className="flex items-center gap-2 text-sm font-semibold"><ShieldQuestion size={16} />{t("ChromeSettings.answerTitle")}</h3>
      <p className="text-xs leading-relaxed text-muted">{t("ChromeSettings.answerIntro")}</p>
      {code && (
        <div role="status" className="flex flex-col gap-1">
          <code className="select-all text-lg font-semibold tracking-widest text-foreground">{`${code.slice(0, 4)}-${code.slice(4)}`}</code>
          <span className="text-xs leading-relaxed text-muted">{t("ChromeSettings.codeHint")}</span>
        </div>
      )}
      <div className="flex flex-wrap items-center gap-3">
        <Button size="sm" onClick={() => { setError(null); void chromeExtension.pairingCode().then(setCode, failed); }}>{t("ChromeSettings.showCode")}</Button>
        {browsers.length > 0 && (
          <>
            <span className="text-xs text-muted">{t("ChromeSettings.paired", { browsers: names })}</span>
            <Button size="sm" onClick={() => void chromeExtension.unpairBrowsers().then(() => setBrowsers([]), failed)}>{t("ChromeSettings.unpair")}</Button>
          </>
        )}
      </div>
      {error && <p role="alert" className="text-xs text-danger">{shownError(error)}</p>}
    </section>
  );
}

/** Connects the user's own browser, and says how to add the extension to it. */
export function ChromePanel() {
  const { t } = useT();
  const [view, setView] = useState<ChromeExtensionView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);

  // The extension connects while this page is open, right after it was added.
  useEffect(() => {
    let active = true;
    const look = () => chromeExtension.view().then(
      (next) => { if (active && !busyRef.current) setView(next); },
      (reason) => { if (active) setError(errorMessage(reason)); },
    );
    void look();
    const timer = window.setInterval(look, CHECK_AGAIN);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, []);

  const change = async (action: () => Promise<ChromeExtensionView>) => {
    busyRef.current = true;
    setBusy(true);
    setError(null);
    try {
      setView(await action());
    } catch (reason) {
      setError(errorMessage(reason));
    }
    busyRef.current = false;
    setBusy(false);
  };

  const folder = view?.folder;
  const firefoxFolder = view?.firefox_folder;
  const isSetUp = Boolean(folder || firefoxFolder || view?.safari);
  return (
    <div className="flex flex-col gap-4">
      <section className="flex flex-col gap-3 rounded-lg border border-border bg-surface p-4">
        <h3 className="flex items-center gap-2 text-sm font-semibold"><Globe size={16} />{t("ChromeSettings.title")}</h3>
        <p className="text-xs leading-relaxed text-muted">{t("ChromeSettings.intro")}</p>
        {view && (
          <p role="status" className="flex items-center gap-1.5 text-xs text-foreground">
            {view.connected
              ? <CheckCircle2 size={14} className="text-success" />
              : <CircleDashed size={14} className="text-muted" />}
            {t(view.connected ? "ChromeSettings.connected" : "ChromeSettings.notConnected")}
          </p>
        )}
        {view && !isSetUp && (view.browsers.length > 0
          ? (
            <div className="flex flex-wrap items-center gap-3">
              <Button size="sm" variant="primary" disabled={busy} onClick={() => void change(chromeExtension.setUp)}>{t("ChromeSettings.setUp")}</Button>
              <span className="text-xs text-muted">{t("ChromeSettings.found", { browsers: view.browsers.join(", ") })}</span>
            </div>
          )
          : <p className="text-xs text-muted">{t("ChromeSettings.noBrowser")}</p>)}
        {error && <p role="alert" className="text-xs text-danger">{shownError(error)}</p>}
      </section>

      {view && folder && (
        <section className="flex flex-col gap-3 rounded-lg border border-border bg-surface p-4">
          <h3 className="text-sm font-semibold">{t("ChromeSettings.addTitle")}</h3>
          <ol className="flex list-decimal flex-col gap-2 pl-4 text-xs leading-relaxed text-foreground">
            <li>{t("ChromeSettings.developerMode")} <code className="select-all rounded bg-background px-1 py-0.5">chrome://extensions</code></li>
            <li>
              {t("ChromeSettings.load")}
              <Folder path={folder} onError={setError} />
            </li>
            <li>{t("ChromeSettings.allow")}</li>
          </ol>
          <label className="flex items-start gap-2 border-t border-border pt-3 text-xs text-foreground">
            <input
              type="checkbox"
              className="mt-0.5"
              checked={view.control}
              disabled={busy}
              aria-describedby="chrome-control-hint"
              onChange={(event) => {
                const on = event.target.checked;
                void change(() => chromeExtension.setControl(on));
              }}
            />
            <span className="flex flex-col gap-1">
              {t("ChromeSettings.control")}
              <span id="chrome-control-hint" className="leading-relaxed text-muted">{t("ChromeSettings.controlHint")}</span>
            </span>
          </label>
        </section>
      )}

      {firefoxFolder && (
        <section className="flex flex-col gap-3 rounded-lg border border-border bg-surface p-4">
          <h3 className="text-sm font-semibold">{t("ChromeSettings.firefoxTitle")}</h3>
          <ol className="flex list-decimal flex-col gap-2 pl-4 text-xs leading-relaxed text-foreground">
            <li>{t("ChromeSettings.firefoxPage")} <code className="mt-1 block select-all break-all rounded bg-background px-2 py-1.5">{FIREFOX_STORE}</code></li>
            <li>{t("ChromeSettings.firefoxAdd")}</li>
            <li>{t("ChromeSettings.allow")}</li>
          </ol>
          <p className="text-xs leading-relaxed text-muted">{t("ChromeSettings.firefoxHint")}</p>
          <details className="border-t border-border pt-3 text-xs text-muted">
            <summary className="cursor-pointer">{t("ChromeSettings.firefoxByHand")}</summary>
            <ol className="mt-3 flex list-decimal flex-col gap-2 pl-4 leading-relaxed text-foreground">
              <li>{t("ChromeSettings.firefoxPage")} <code className="select-all rounded bg-background px-1 py-0.5">about:debugging#/runtime/this-firefox</code></li>
              <li>
                {t("ChromeSettings.firefoxLoad")}
                <Folder path={firefoxFolder} onError={setError} />
              </li>
            </ol>
            <p className="mt-3 leading-relaxed">{t("ChromeSettings.firefoxByHandHint")}</p>
          </details>
        </section>
      )}

      {view?.safari && (
        <section className="flex flex-col gap-3 rounded-lg border border-border bg-surface p-4">
          <h3 className="text-sm font-semibold">{t("ChromeSettings.safariTitle")}</h3>
          <ol className="flex list-decimal flex-col gap-2 pl-4 text-xs leading-relaxed text-foreground">
            <li>
              {t("ChromeSettings.safariTurnOn")}
              <div className="mt-2">
                <Button size="sm" onClick={() => void chromeExtension.showInSafari().catch((reason: unknown) => setError(errorMessage(reason)))}>
                  {t("ChromeSettings.safariOpen")}
                </Button>
              </div>
            </li>
            <li>{t("ChromeSettings.allow")}</li>
          </ol>
          <p className="text-xs leading-relaxed text-muted">{t("ChromeSettings.safariHint")}</p>
        </section>
      )}

      {isSetUp && <Answers />}

      {isSetUp && (
        <section className="flex flex-wrap items-center gap-3 rounded-lg border border-border bg-surface p-4">
          <Button size="sm" disabled={busy} onClick={() => void change(chromeExtension.remove)}>{t("ChromeSettings.remove")}</Button>
          <span className="text-xs text-muted">{t("ChromeSettings.removeHint")}</span>
        </section>
      )}
    </div>
  );
}
