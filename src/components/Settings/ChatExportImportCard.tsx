import { useState } from "react";
import { Upload } from "lucide-react";
import { Button } from "../ui";
import { chooseAndParseChatExport, writeChatImport } from "../../lib/chatExportImport";
import { useKnowledgeV2Store } from "../../store/knowledgeV2Store";
import { errorMessage } from "../../lib/errors";
import { chooseAndContinueHarnessSession } from "../../lib/harnessSessionContinue";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";

export function ChatExportImportCard({ stackId }: { stackId: string }) {
  const { t } = useT();
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [continuing,setContinuing]=useState(false);
  const [continueStatus,setContinueStatus]=useState<string | null>(null);
  const [continueError,setContinueError]=useState<string | null>(null);
  const continueHarness = async () => {
    setContinuing(true);setContinueStatus(null);setContinueError(null);
    try {
      const created=await chooseAndContinueHarnessSession();
      if(created) setContinueStatus(t(created.truncated ? "ChatExportImportCard.openedNewSavedChatHistorical" : "ChatExportImportCard.openedNewSavedChatHistorical2", { harness: created.harness, count: created.messages.length }));
    }catch(e){setContinueError(errorMessage(e));}
    finally{setContinuing(false);}
  };
  const addSource = useKnowledgeV2Store((state) => state.addSource);
  const refreshStack = useKnowledgeV2Store((state) => state.refreshStack);
  const run = async () => {
    if (!stackId) return;
    setBusy(true); setError(null); setStatus(null);
    try {
      const selected = await chooseAndParseChatExport();
      if (!selected) return;
      const written = await writeChatImport(selected.sourceName, selected.conversations);
      await addSource(stackId, `${selected.sourceName} (${written.documentCount} chats)`, { kind: "local_folder", path: written.path });
      await refreshStack(stackId);
      setStatus(t("ChatExportImportCard.importedIndexedConversations", { documentCount: written.documentCount }));
    } catch (cause) { setError(errorMessage(cause)); }
    finally { setBusy(false); }
  };
  return <div className="mt-3 rounded-md border border-border bg-surface p-3">
    <div className="flex items-start justify-between gap-3">
      <div className="flex min-w-0 gap-2"><Upload size={15} className="mt-0.5 shrink-0 text-accent"/><div>
        <p className="text-xs font-medium text-foreground">{t("ChatExportImportCard.importAiConversationHistory")}</p>
        <p className="mt-1 text-[11px] leading-4 text-muted">{t("ChatExportImportCard.importOfficialChatgptClaudeGemini")}</p>
      </div></div>
      <Button size="sm" variant="secondary" disabled={!stackId || busy} onClick={() => void run()}>{busy ? t("ChatExportImportCard.importing") : t("ChatExportImportCard.importExport")}</Button>
    </div>
    {status && <p className="mt-2 text-[11px] text-success">{status}</p>}
    {error && <p role="alert" className="mt-2 text-[11px] text-danger">{shownError(error)}</p>}
    <div className="mt-3 border-t border-border pt-3">
      <p className="text-xs font-medium text-foreground">{t("ChatExportImportCard.continueCodingAgentSession")}</p>
      <p className="mt-1 text-[11px] leading-4 text-muted">
        {t("ChatExportImportCard.importSingleClaudeCodeCodex")}
      </p>
      <Button size="sm" variant="secondary" disabled={continuing}
        onClick={() => void continueHarness()}>{continuing?t("ChatExportImportCard.importing"):t("ChatExportImportCard.importCodingSession")}</Button>
      {continueStatus && <p className="mt-2 text-[11px] text-success">{continueStatus}</p>}
      {continueError && <p role="alert" className="mt-2 text-[11px] text-danger">{shownError(continueError)}</p>}
    </div>
  </div>;
}
