import { useMemo, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { FileText, X } from "lucide-react";

import { formatBytes } from "../../../../lib/format";
import { useT } from "../../../../lib/i18n";
import "../../../../lib/i18n/settingsTexts";
import { wordFor } from "../../../../lib/i18n/words";
import type { DatasetSummary, DatasetView, Example, Problem, SourceRequest } from "../../../../lib/loraTraining";
import { useSessionStore } from "../../../../store/sessionStore";
import { Button } from "../../../ui";
import { CONTROL_CLASS, ErrorNotice } from "../RuntimeHubShared";
import { ProblemNotice } from "./ProblemNotice";

const fileName = (path: string) => path.split(/[\\/]/).pop() || path;

function ChatChoice({ chosen, onToggle }: { chosen: ReadonlySet<string>; onToggle: (id: string) => void }) {
  const { t } = useT();
  const sessions = useSessionStore((state) => state.sessions);
  const [search, setSearch] = useState("");
  const chats = useMemo(() => {
    const wanted = search.trim().toLocaleLowerCase();
    return sessions
      .filter((session) => !session.recoveryOnly && session.title.toLocaleLowerCase().includes(wanted))
      .sort((a, b) => b.updatedAt - a.updatedAt);
  }, [sessions, search]);

  return (
    <details className="rounded-lg border border-border bg-surface-2">
      <summary className="min-h-11 cursor-pointer px-3 py-3 text-sm font-medium text-foreground sm:min-h-9 sm:py-2">
        {t("LoraTraining.chooseChats")}
        <span className="ml-2 text-xs font-normal text-muted">{t("LoraTraining.chosenChats", { count: chosen.size })}</span>
      </summary>
      <div className="flex flex-col gap-2 border-t border-border p-3">
        <input
          type="search"
          value={search}
          onChange={(event) => setSearch(event.target.value)}
          aria-label={t("LoraTraining.searchChats")}
          placeholder={t("LoraTraining.searchChats")}
          className={CONTROL_CLASS}
        />
        <ul className="max-h-56 overflow-y-auto">
          {chats.map((chat) => (
            <li key={chat.id}>
              <label className="flex min-h-9 cursor-pointer items-center gap-2 rounded-md px-1 text-sm text-foreground hover:bg-surface">
                <input
                  type="checkbox"
                  checked={chosen.has(chat.id)}
                  onChange={() => onToggle(chat.id)}
                  className="h-4 w-4 shrink-0 accent-[var(--color-accent)]"
                />
                <span className="min-w-0 flex-1 truncate">{chat.title}</span>
                <span className="shrink-0 text-xs text-muted">{new Date(chat.updatedAt).toLocaleDateString()}</span>
              </label>
            </li>
          ))}
        </ul>
        {!chats.length && <p className="text-xs text-muted">{t("LoraTraining.noChats")}</p>}
      </div>
    </details>
  );
}

function ExampleView({ example }: { example: Example }) {
  if ("text" in example) return <p className="whitespace-pre-wrap break-words">{example.text}</p>;
  return (
    <dl className="space-y-1">
      {example.messages.map((message, index) => (
        <div key={index}>
          <dt className="font-medium text-foreground">{wordFor(message.role)}</dt>
          <dd className="whitespace-pre-wrap break-words">{message.content}</dd>
        </div>
      ))}
    </dl>
  );
}

/** What the files and chats became, before anything is trained. */
export function DatasetFacts({ summary }: { summary: DatasetSummary }) {
  const { t } = useT();
  const skipped = Object.entries(summary.skipped);
  const facts = [
    [t("LoraTraining.trainExamples"), summary.trainExamples.toLocaleString()],
    [t("LoraTraining.validationExamples"), summary.validationExamples.toLocaleString()],
    [t("LoraTraining.datasetSize"), formatBytes(summary.bytes)],
    [t("LoraTraining.longestExample"), t("LoraTraining.tokensEstimated", { count: summary.longestExampleTokens.toLocaleString() })],
  ];
  return (
    <div className="flex flex-col gap-3 text-xs text-muted">
      <dl className="grid gap-x-4 gap-y-2 sm:grid-cols-4">
        {facts.map(([label, value]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd className="text-sm font-medium tabular-nums text-foreground">{value}</dd>
          </div>
        ))}
      </dl>
      <ul className="space-y-1">
        {summary.sources.map((source) => (
          <li key={`${source.kind}:${source.reference}`} className="break-words">
            {source.kind === "chat" ? t("LoraTraining.chatSource", { name: source.label }) : source.label}
            {" · "}
            {t("LoraTraining.examples", { count: source.examples.toLocaleString() })}
          </li>
        ))}
      </ul>
      {skipped.length > 0 && (
        <p>
          {t("LoraTraining.leftOut")}{" "}
          {skipped.map(([reason, count]) => `${t(`LoraTraining.skip.${reason}`)} (${count.toLocaleString()})`).join(", ")}
        </p>
      )}
    </div>
  );
}

export function DatasetPicker({
  sources,
  onChange,
  view,
  problem,
  reading,
}: {
  sources: SourceRequest[];
  onChange: (sources: SourceRequest[]) => void;
  view: DatasetView | null;
  problem: Problem | null;
  reading: boolean;
}) {
  const { t } = useT();
  const [pickerError, setPickerError] = useState<string | null>(null);
  const files = sources.flatMap((source) => (source.kind === "file" ? [source.path] : []));
  const chats = new Set(sources.flatMap((source) => (source.kind === "chat" ? [source.id] : [])));

  async function addFiles() {
    try {
      const selected = await open({
        multiple: true,
        filters: [{ name: t("LoraTraining.trainingData"), extensions: ["jsonl", "json", "txt", "md"] }],
      });
      setPickerError(null);
      const added = [selected ?? []].flat().filter((path) => !files.includes(path));
      if (added.length) onChange([...sources, ...added.map((path) => ({ kind: "file" as const, path }))]);
    } catch {
      setPickerError(t("RuntimeHubQuantization.couldNotOpenSourcePicker"));
    }
  }

  function toggleChat(id: string) {
    onChange(chats.has(id)
      ? sources.filter((source) => source.kind !== "chat" || source.id !== id)
      : [...sources, { kind: "chat", id }]);
  }

  return (
    <section className="flex flex-col gap-3" aria-labelledby="training-data-heading">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h4 id="training-data-heading" className="text-sm font-medium text-foreground">{t("LoraTraining.data")}</h4>
          <p className="mt-1 text-xs leading-5 text-muted">{t("LoraTraining.dataHint")}</p>
        </div>
        <Button type="button" size="sm" className="min-h-11 sm:min-h-9" onClick={() => void addFiles()}>
          <FileText size={14} aria-hidden="true" /> {t("LoraTraining.addFiles")}
        </Button>
      </div>
      <ErrorNotice message={pickerError} />
      {files.length > 0 && (
        <ul className="flex flex-wrap gap-2">
          {files.map((path) => (
            <li key={path} className="flex max-w-full items-center gap-1 rounded-md border border-border bg-surface-2 pl-2.5 text-xs text-foreground" title={path}>
              <span className="truncate">{fileName(path)}</span>
              <Button
                type="button"
                size="sm"
                variant="ghost"
                aria-label={t("LoraTraining.removeFile", { name: fileName(path) })}
                onClick={() => onChange(sources.filter((source) => source.kind !== "file" || source.path !== path))}
              >
                <X size={13} aria-hidden="true" />
              </Button>
            </li>
          ))}
        </ul>
      )}
      <ChatChoice chosen={chats} onToggle={toggleChat} />
      {reading && <p role="status" className="text-xs text-muted">{t("LoraTraining.readingData")}</p>}
      <ProblemNotice problem={problem} />
      {view && (
        <div className={`flex flex-col gap-3 ${reading ? "opacity-60" : ""}`}>
          <DatasetFacts summary={view.summary} />
          <details className="text-xs text-muted">
            <summary className="cursor-pointer">{t("LoraTraining.preview")}</summary>
            <ol className="mt-2 max-h-72 space-y-3 overflow-y-auto rounded-md border border-border bg-surface-2 p-3">
              {view.preview.map((example, index) => (
                <li key={index}><ExampleView example={example} /></li>
              ))}
            </ol>
          </details>
          <p className="text-xs leading-5 text-muted">{t("LoraTraining.copyNote")}</p>
        </div>
      )}
    </section>
  );
}
