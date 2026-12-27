import { useState } from "react";
import { importCodingSessionFiles } from "../../lib/codingSessionImport";
import { errorMessage } from "../../lib/errors";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";

/** Separate from Knowledge 2.0 ingestion: these become resumable chat sessions. */
export function CodingSessionImportCard() {
  const { t } = useT();
  const [busy,setBusy] = useState(false);
  const [success,setSuccess] = useState("");
  const [error,setError] = useState("");
  return <section className="rounded-xl border border-border bg-surface p-4">
    <h4 className="text-sm font-semibold text-foreground">{t("CodingSessionImportCard.importCodingAgentSessions")}</h4>
    <p className="mt-1 text-xs leading-relaxed text-muted">
      {t("CodingSessionImportCard.migrateClaudeCodeCodexCli")}
    </p>
    <button type="button" disabled={busy}
      className="mt-3 rounded-lg border border-border bg-surface-2 px-3 py-2 text-sm text-foreground disabled:opacity-50"
      onClick={async () => {
        setBusy(true); setError(""); setSuccess("");
        try {
          const count = await importCodingSessionFiles();
          setSuccess(count ? t("CodingSessionImportCard.importedSessionsOpenThemChat", { count }) : t("CodingSessionImportCard.noNewSessionsImported"));
        } catch (cause) {
          setError(errorMessage(cause));
        } finally { setBusy(false); }
      }}>
      {busy ? t("CodingSessionImportCard.importing") : t("CodingSessionImportCard.selectCodingSessionFiles")}
    </button>
    {success && <p role="status" className="mt-2 text-xs text-success">{success}</p>}
    {error && <p role="alert" className="mt-2 text-xs text-danger">{shownError(error)}</p>}
  </section>;
}
