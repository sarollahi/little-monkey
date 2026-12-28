import { useId, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { AlertTriangle, FolderOpen, Package, X } from "lucide-react";

import { Button } from "../ui";
import { errorMessage } from "../../lib/errors";
import { useT, shownError } from "../../lib/i18n";
import {
  firstValues,
  installMcpBundle,
  isComplete,
  openMcpBundle,
  type BundleField,
  type BundlePreview,
  type BundleValue,
} from "../../lib/mcpBundle";
import { useMcpStore } from "../../store/mcpStore";

const INPUT =
  "h-8 w-full min-w-0 shrink-0 rounded-md border border-border bg-surface px-2.5 text-sm text-foreground placeholder:text-faint focus:outline-none focus:ring-2 focus:ring-accent";

function PathField({ field, value, onChange }: FieldProps) {
  const { t } = useT();
  const paths = Array.isArray(value) ? value : typeof value === "string" && value ? [value] : [];
  const choose = async () => {
    const chosen = await open({ directory: field.kind === "directory", multiple: field.multiple, title: field.title });
    if (chosen === null) return;
    const added = Array.isArray(chosen) ? chosen : [chosen];
    onChange(field.multiple ? [...new Set([...paths, ...added])] : added[0]);
  };
  return (
    <div className="flex flex-col items-start gap-1.5">
      {paths.map((path) => (
        <span key={path} className="flex max-w-full items-center gap-1 rounded-md bg-surface-2 py-0.5 pl-2 pr-1 text-xs">
          <span className="min-w-0 break-all font-mono text-foreground">{path}</span>
          <button
            type="button"
            aria-label={t("McpBundle.removePath", { path })}
            onClick={() => onChange(field.multiple ? paths.filter((other) => other !== path) : null)}
            className="shrink-0 cursor-pointer rounded p-1 text-faint hover:text-danger"
          >
            <X size={12} />
          </button>
        </span>
      ))}
      <Button size="sm" onClick={() => void choose()}>
        <FolderOpen size={13} />
        {t(field.kind === "directory" ? "McpBundle.chooseFolder" : "McpBundle.chooseFile")}
      </Button>
    </div>
  );
}

interface FieldProps {
  field: BundleField;
  value: BundleValue;
  onChange: (value: BundleValue) => void;
}

function Field({ field, value, onChange }: FieldProps) {
  const { t } = useT();
  const id = useId();
  const title = (
    <span className="text-xs font-medium text-foreground">
      {field.title}
      {field.required && <span className="font-normal text-muted"> · {t("McpBundle.required")}</span>}
    </span>
  );
  const about = field.description && <span className="text-xs leading-5 text-muted">{field.description}</span>;

  if (field.kind === "boolean") {
    return (
      <label className="flex cursor-pointer items-start gap-2">
        <input
          type="checkbox"
          checked={value === true}
          onChange={(event) => onChange(event.target.checked)}
          className="mt-0.5 accent-accent"
        />
        <span className="flex min-w-0 flex-col">
          {title}
          {about}
        </span>
      </label>
    );
  }
  if (field.kind === "directory" || field.kind === "file") {
    return (
      <div role="group" aria-labelledby={id} className="flex flex-col gap-1">
        <span id={id} className="flex flex-col">
          {title}
          {about}
        </span>
        <PathField field={field} value={value} onChange={onChange} />
      </div>
    );
  }
  const change = (text: string) => {
    if (field.kind === "number") onChange(text === "" || Number.isNaN(Number(text)) ? null : Number(text));
    else onChange(field.multiple ? text.split("\n") : text);
  };
  return (
    <div className="flex flex-col gap-1">
      <label htmlFor={id} className="flex flex-col">
        {title}
        {about}
      </label>
      {field.multiple ? (
        <textarea
          id={id}
          rows={3}
          value={Array.isArray(value) ? value.join("\n") : ""}
          onChange={(event) => change(event.target.value)}
          placeholder={t("McpBundle.onePerLine")}
          className={`${INPUT.replace("h-8 ", "")} py-1.5`}
        />
      ) : (
        <input
          id={id}
          type={field.secret ? "password" : field.kind === "number" ? "number" : "text"}
          autoComplete="off"
          step="any"
          min={field.min ?? undefined}
          max={field.max ?? undefined}
          value={value === null ? "" : String(value)}
          onChange={(event) => change(event.target.value)}
          placeholder={field.saved ? t("McpBundle.secretSaved") : undefined}
          className={INPUT}
        />
      )}
    </div>
  );
}

/** Installs an MCP server from one `.mcpb` file: choose it, read what it is and
 * what it will run, fill in its settings, and only then unpack and start it. */
export function McpBundleInstall() {
  const { t } = useT();
  const refresh = useMcpStore((s) => s.refresh);
  const connect = useMcpStore((s) => s.connect);
  const [bundle, setBundle] = useState<BundlePreview | null>(null);
  const [values, setValues] = useState<Record<string, BundleValue>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [outcome, setOutcome] = useState<{ id: string; connected: boolean; text: string } | null>(null);
  // Only as long as it is true: the server can be stopped or removed further down.
  const status = useMcpStore((s) => s.servers.find((server) => server.id === outcome?.id)?.status);
  const shown = outcome && status && (status === "connected") === outcome.connected ? outcome : null;

  const attempt = async (work: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    setOutcome(null);
    try {
      await work();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  };

  const choose = () =>
    attempt(async () => {
      const path = await open({ filters: [{ name: "MCP", extensions: ["mcpb", "dxt"] }] });
      if (path === null) return;
      setBundle(null);
      const preview = await openMcpBundle(path);
      setValues(firstValues(preview.fields));
      setBundle(preview);
    });

  const install = (preview: BundlePreview) =>
    attempt(async () => {
      const server = await installMcpBundle(preview, values);
      setBundle(null);
      setValues({});
      await refresh();
      const { id, label: name } = server;
      try {
        await connect(id);
        setOutcome({ id, connected: true, text: t("McpBundle.installed", { name }) });
      } catch (cause) {
        setOutcome({ id, connected: false, text: t("McpBundle.notStarted", { name, error: errorMessage(cause) }) });
      }
    });

  return (
    <section className="rounded-lg border border-border bg-surface p-3">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1 basis-60">
          <h3 className="text-sm font-semibold text-foreground">{t("McpBundle.heading")}</h3>
          <p className="mt-1 text-xs leading-5 text-muted">{t("McpBundle.description")}</p>
        </div>
        <Button size="sm" disabled={busy} onClick={() => void choose()}>
          <Package size={13} />
          {t("McpBundle.choose")}
        </Button>
      </div>

      {bundle && (
        <div className="mt-3 flex flex-col gap-3 rounded-lg border border-border bg-background p-3">
          <div>
            <h4 className="break-words text-sm font-semibold text-foreground">
              {bundle.title} <span className="font-normal text-muted">{bundle.version}</span>
            </h4>
            <p className="text-xs leading-5 text-muted">
              {t("McpBundle.author", { author: bundle.author })}
              {bundle.license && ` · ${bundle.license}`}
              {bundle.installedVersion && ` · ${t("McpBundle.replaces", { version: bundle.installedVersion })}`}
            </p>
            {bundle.description && <p className="mt-1 text-xs leading-5 text-foreground">{bundle.description}</p>}
          </div>

          <div className="rounded-md bg-warning-soft px-2.5 py-2 text-xs leading-5 text-warning">
            <p className="flex items-start gap-1.5">
              <AlertTriangle size={13} className="mt-1 shrink-0" />
              {t("McpBundle.warning")}
            </p>
            <code className="mt-1 block break-all font-mono text-foreground">{bundle.command}</code>
          </div>
          {bundle.missingProgram && (
            <p className="text-xs leading-5 text-danger">
              {t("McpBundle.missingProgram", { program: bundle.missingProgram })}
            </p>
          )}

          {bundle.tools.length > 0 && (
            <details className="text-xs">
              <summary className="cursor-pointer text-muted">
                {t(bundle.moreTools ? "McpBundle.toolsAndMore" : "McpBundle.tools", { count: bundle.tools.length })}
              </summary>
              <ul className="mt-1 flex flex-col gap-1 pl-4">
                {bundle.tools.map((tool) => (
                  <li key={tool.name} className="leading-5">
                    <span className="font-mono text-foreground">{tool.name}</span>{" "}
                    <span className="text-muted">{tool.description}</span>
                  </li>
                ))}
              </ul>
            </details>
          )}
          {bundle.privacyPolicies.length > 0 && (
            <p className="break-all text-xs leading-5 text-muted">
              {t("McpBundle.privacy")} {bundle.privacyPolicies.join(", ")}
            </p>
          )}

          {bundle.fields.map((field) => (
            <Field
              key={field.key}
              field={field}
              value={values[field.key] ?? null}
              onChange={(value) => setValues((current) => ({ ...current, [field.key]: value }))}
            />
          ))}

          <div className="flex justify-end gap-2">
            <Button size="sm" disabled={busy} onClick={() => setBundle(null)}>
              {t("McpBundle.cancel")}
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={busy || !isComplete(bundle.fields, values)}
              onClick={() => void install(bundle)}
            >
              {t(busy ? "McpBundle.installing" : bundle.installedVersion ? "McpBundle.update" : "McpBundle.install")}
            </Button>
          </div>
        </div>
      )}
      {error && (
        <p role="alert" className="mt-2 break-words text-xs leading-5 text-danger">
          {shownError(error)}
        </p>
      )}
      {shown && (
        <p
          role={shown.connected ? "status" : "alert"}
          className={`mt-2 break-words text-xs leading-5 ${shown.connected ? "text-success" : "text-danger"}`}
        >
          {shown.text}
        </p>
      )}
    </section>
  );
}
