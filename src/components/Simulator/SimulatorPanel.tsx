import { useCallback, useEffect, useRef, useState, type PointerEvent } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Copy, House, ImagePlus, PackagePlus, Power, X } from "lucide-react";

import { errorMessage } from "../../lib/errors";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";
import { deviceToShow, iosSimulator, touchBetween, type SimulatorTouch, type SimulatorView } from "../../lib/iosSimulator";
import { useBrowserWorkbenchStore } from "../../store/browserWorkbenchStore";
import { Button, IconButton, Listbox } from "../ui";

/** The agent and Xcode start devices too. */
const LOOK_AGAIN = 3000;
/** Between two pictures. Taking one is what costs time. */
const NEXT_PICTURE = 400;

function dataUrl(picture: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(picture);
  });
}

/** A simulated iPhone or iPad: its screen, which can be touched, and its apps. */
export function SimulatorPanel({ sessionId, onClose }: { sessionId: string; onClose: () => void }) {
  const { t } = useT();
  const [view, setView] = useState<SimulatorView | null>(null);
  const [chosen, setChosen] = useState<string | null>(null);
  const [picture, setPicture] = useState<{ udid: string; blob: Blob; url: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [text, setText] = useState("");
  const [copied, setCopied] = useState(false);
  const pressed = useRef<[number, number] | null>(null);
  const image = useRef<HTMLImageElement>(null);
  const nextPicture = useRef<() => void>(() => undefined);

  const device = view ? deviceToShow(view.devices, chosen) : null;
  const running = device?.running ? device.udid : null;

  const look = useCallback(async () => {
    try {
      setView(await iosSimulator.view());
    } catch (reason) {
      setError(errorMessage(reason));
    }
  }, []);

  useEffect(() => {
    void look();
    const timer = window.setInterval(() => { if (!document.hidden) void look(); }, LOOK_AGAIN);
    return () => window.clearInterval(timer);
  }, [look]);

  useEffect(() => {
    if (!running) return;
    let active = true;
    let url = "";
    void (async () => {
      while (active) {
        if (!document.hidden) {
          try {
            const blob = await iosSimulator.picture(running);
            if (!active) return;
            const before = url;
            url = URL.createObjectURL(blob);
            setPicture({ udid: running, blob, url });
            URL.revokeObjectURL(before);
          } catch {
            // Not ready yet, or just shut down. The list of devices tells.
          }
        }
        // A touch does not wait for the pause to end.
        await new Promise<void>((resolve) => {
          const timer = window.setTimeout(resolve, NEXT_PICTURE);
          nextPicture.current = () => { window.clearTimeout(timer); resolve(); };
        });
      }
    })();
    return () => {
      active = false;
      nextPicture.current();
      URL.revokeObjectURL(url);
      setPicture(null);
    };
  }, [running]);

  const change = async (action: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (reason) {
      setError(errorMessage(reason));
    }
    await look();
    setBusy(false);
  };

  const touch = async (what: SimulatorTouch) => {
    if (!running) return;
    const screen = image.current;
    setError(null);
    try {
      await iosSimulator.touch(running, what, !!screen && screen.naturalWidth > screen.naturalHeight);
      nextPicture.current();
    } catch (reason) {
      setError(errorMessage(reason));
    }
  };

  const place = (event: PointerEvent): [number, number] => {
    const frame = event.currentTarget.getBoundingClientRect();
    return [(event.clientX - frame.left) / frame.width, (event.clientY - frame.top) / frame.height];
  };

  const install = async () => {
    // An app is a folder, which macOS shows as one file.
    const path = await open({ filters: [{ name: t("SimulatorPanel.app"), extensions: ["app"] }] });
    if (typeof path === "string" && running) await change(() => iosSimulator.install(running, path));
  };

  const attach = async () => {
    if (!picture || !device) return;
    const id = crypto.randomUUID();
    useBrowserWorkbenchStore.getState().queueForChat(sessionId, {
      id,
      summary: "",
      screenshot: { path: `${device.name} ${id.slice(0, 8)}.jpg`, dataUrl: await dataUrl(picture.blob) },
    });
  };

  const shown = picture && picture.udid === running ? picture : null;
  return (
    <aside className="flex h-full min-h-0 w-full flex-col bg-surface">
      <div className="flex h-11 shrink-0 items-center gap-1 border-b border-border px-3">
        <div className="min-w-0 flex-1">
          <Listbox
            value={device?.udid ?? ""}
            options={(view?.devices ?? []).map(({ udid, name, system }) => ({ value: udid, label: name, detail: system }))}
            onChange={setChosen}
            placeholder={t("SimulatorPanel.device")}
            ariaLabel={t("SimulatorPanel.device")}
          />
        </div>
        {device && running && (
          <>
            {view?.can_touch && (
              <IconButton size="sm" onClick={() => void touch({ kind: "home" })} aria-label={t("SimulatorPanel.home")} title={t("SimulatorPanel.home")}>
                <House size={14} />
              </IconButton>
            )}
            <IconButton size="sm" disabled={busy} onClick={() => void install()} aria-label={t("SimulatorPanel.install")} title={t("SimulatorPanel.install")}>
              <PackagePlus size={14} />
            </IconButton>
            <IconButton size="sm" disabled={!shown} onClick={() => void attach()} aria-label={t("SimulatorPanel.attach")} title={t("SimulatorPanel.attach")}>
              <ImagePlus size={14} />
            </IconButton>
            <IconButton size="sm" disabled={busy} onClick={() => void change(() => iosSimulator.run(device.udid, false))} aria-label={t("SimulatorPanel.stop")} title={t("SimulatorPanel.stop")}>
              <Power size={14} />
            </IconButton>
          </>
        )}
        <IconButton size="sm" onClick={onClose} aria-label={t("App.closeRightTab")} title={t("App.closeRightTab")}>
          <X size={16} />
        </IconButton>
      </div>

      {error && <p role="alert" className="shrink-0 px-3 pt-2 text-xs text-danger">{shownError(error)}</p>}

      <div className="flex min-h-0 flex-1 items-center justify-center p-3">
        {shown && device ? (
          <img
            ref={image}
            src={shown.url}
            alt={t("SimulatorPanel.screenOf", { device: device.name })}
            draggable={false}
            className={`max-h-full max-w-full touch-none select-none rounded-2xl border border-border ${view?.can_touch ? "cursor-pointer" : ""}`}
            onPointerDown={(event) => {
              if (!view?.can_touch || event.button !== 0) return;
              event.currentTarget.setPointerCapture(event.pointerId);
              pressed.current = place(event);
            }}
            onPointerUp={(event) => {
              const from = pressed.current;
              pressed.current = null;
              if (from) void touch(touchBetween(from, place(event)));
            }}
            onPointerCancel={() => { pressed.current = null; }}
          />
        ) : (
          <div className="flex flex-col items-center gap-3 text-center text-xs text-faint">
            {view && !device && <p>{t("SimulatorPanel.noDevice")}</p>}
            {(busy || running) && <p role="status">{t("SimulatorPanel.starting")}</p>}
            {device && !running && !busy && (
              <Button size="sm" variant="primary" onClick={() => void change(() => iosSimulator.run(device.udid, true))}>
                {t("SimulatorPanel.start", { device: device.name })}
              </Button>
            )}
          </div>
        )}
      </div>

      {shown && view?.can_touch && (
        <form
          className="shrink-0 border-t border-border p-2"
          onSubmit={(event) => {
            event.preventDefault();
            void touch({ kind: "type", text, submit: true });
            setText("");
          }}
        >
          <input
            value={text}
            onChange={(event) => setText(event.target.value)}
            placeholder={t("SimulatorPanel.type")}
            aria-label={t("SimulatorPanel.type")}
            className="w-full rounded-md border border-border bg-background px-2.5 py-1.5 text-sm text-foreground placeholder:text-faint focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-accent"
          />
        </form>
      )}
      {view && !view.can_touch && (
        <div className="shrink-0 border-t border-border p-3 text-xs text-muted">
          <p>{t("SimulatorPanel.needsAxe")}</p>
          <div className="mt-1.5 flex items-center gap-1">
            <code className="min-w-0 flex-1 select-all break-all rounded bg-surface-2 px-2 py-1 font-mono text-[11px]">{view.install_axe}</code>
            <Button
              size="sm"
              variant="ghost"
              onClick={() => void navigator.clipboard.writeText(view.install_axe).then(() => setCopied(true), () => undefined)}
            >
              <Copy size={13} aria-hidden="true" />
              {copied ? t("SimulatorPanel.copied") : t("SimulatorPanel.copy")}
            </Button>
          </div>
        </div>
      )}
    </aside>
  );
}
