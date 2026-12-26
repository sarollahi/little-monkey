import { useEffect, useMemo, useState, type ReactNode } from "react";
import { Prism as SyntaxHighlighter } from "react-syntax-highlighter";
import oneDark from "react-syntax-highlighter/dist/esm/styles/prism/one-dark";
import oneLight from "react-syntax-highlighter/dist/esm/styles/prism/one-light";

import { containsScriptTag, type ArtifactBlock } from "../../lib/artifacts";
import { errorMessage } from "../../lib/errors";
import { useT } from "../../lib/i18n";
import { makePage, readyPage } from "../../lib/previewPage";
import { parseCsv } from "../../lib/spreadsheetCopilot";
import { useAppliedTheme } from "../../lib/theme";
import { usePublishedPage } from "../../lib/usePublishedPage";
import { useSettingsStore } from "../../store/settingsStore";
import Markdown from "../Chat/Markdown";
import { PROSE_CLASSES } from "../Chat/MessageBubble";

export function ArtifactCode({ block }: { block: Pick<ArtifactBlock, "lang" | "content"> }) {
  const theme = useAppliedTheme();
  return (
    <SyntaxHighlighter
      language={block.lang === "mermaid" ? "text" : block.lang}
      style={theme === "dark" ? oneDark : oneLight}
      customStyle={{ margin: 0, minHeight: "100%", fontSize: "12px" }}
      showLineNumbers
    >
      {block.content}
    </SyntaxHighlighter>
  );
}

function Notice({ children, danger = false }: { children: ReactNode; danger?: boolean }) {
  return (
    <p className={`shrink-0 border-b border-border bg-surface-2 px-3 py-1.5 text-xs ${danger ? "text-danger" : "text-faint"}`}>
      {children}
    </p>
  );
}

const Waiting = ({ children }: { children: ReactNode }) => (
  <div className="flex h-full items-center justify-center p-6 text-center">
    <p className="text-sm text-faint">{children}</p>
  </div>
);

/** The finished page of an artifact, made first where that takes a moment. */
function usePage(kind: string, content: string): { page: string | null; error: string | null } {
  const ready = useMemo(() => readyPage(kind, content), [kind, content]);
  const [made, setMade] = useState<{ page: string | null; error: string | null }>({ page: null, error: null });
  useEffect(() => {
    if (ready !== null) return;
    let gone = false;
    makePage(kind, content).then(
      (page) => !gone && setMade({ page, error: null }),
      (error: unknown) => !gone && setMade({ page: null, error: errorMessage(error) }),
    );
    return () => {
      gone = true;
    };
  }, [ready, kind, content]);
  return ready !== null ? { page: ready, error: null } : made;
}

/**
 * A page, drawing, diagram or component in a frame of its own. See
 * `docs/roadmap/p2-artifacts-rendering.md`'s SANDBOX MODEL section.
 *
 * Without scripts it is `<iframe sandbox="" srcdoc>`: the empty `sandbox`
 * attribute makes any script in the content inert.
 *
 * With scripts, and only while `artifactScriptsEnabled`, it is
 * `<iframe sandbox="allow-scripts" src="http://127.0.0.1:…">`, a page the backend
 * serves with a policy of its own (`src-tauri/src/artifacts.rs`, which also says
 * why it cannot come from anywhere else). `sandbox` is `allow-scripts` and
 * NOTHING else. `allow-same-origin` would give the page cookies, storage and
 * the other previews; never add it.
 */
export function PagePreview({ block }: { block: ArtifactBlock }) {
  const { t } = useT();
  const scriptsAllowed = useSettingsStore((state) => state.artifactScriptsEnabled);
  const { page, error } = usePage(block.kind, block.content);
  const component = block.kind === "react";
  const hasScript = page !== null && (component || containsScriptTag(page));
  const wantsToRun = hasScript && scriptsAllowed && (component || block.kind === "html");
  const live = usePublishedPage(wantsToRun ? page : null);

  if (error !== null) {
    // The code says more than an empty frame.
    return (
      <div className="flex h-full flex-col overflow-auto">
        <Notice danger>{t(component ? "ArtifactPane.componentError" : "ArtifactPane.mermaidRenderError", { error })}</Notice>
        <ArtifactCode block={block} />
      </div>
    );
  }
  if (page === null) return <Waiting>{t(block.kind === "mermaid" ? "ArtifactPane.mermaidRendering" : "ArtifactPane.preparing")}</Waiting>;
  if (block.content.trim() === "") return <Waiting>{t("ArtifactPane.renderError")}</Waiting>;
  if (wantsToRun && live.url === null && live.error === null) return <Waiting>{t("ArtifactPane.preparing")}</Waiting>;

  return (
    <div className="flex h-full flex-col">
      {hasScript && live.url === null && (
        <Notice>
          {live.error !== null
            ? t("ArtifactPane.interactivePreviewUnavailable", { error: live.error })
            : t("ArtifactPane.scriptsDisabledNotice")}
        </Notice>
      )}
      {live.url !== null ? (
        <iframe title={block.title} sandbox="allow-scripts" src={live.url} className="min-h-0 flex-1 border-0 bg-white" />
      ) : component ? (
        <div className="min-h-0 flex-1 overflow-auto"><ArtifactCode block={block} /></div>
      ) : (
        <iframe title={block.title} sandbox="" srcDoc={page} className="min-h-0 flex-1 border-0 bg-white" />
      )}
    </div>
  );
}

export function DocumentText({ content }: { content: string }) {
  return (
    <article className={`${PROSE_CLASSES} mx-auto max-w-3xl px-6 py-5`}>
      <Markdown>{content}</Markdown>
    </article>
  );
}

/** More rows than anyone reads, few enough to draw at once. */
const SHOWN_ROWS = 500;
const NUMBER = /^[-+]?[$€£¥]?\s?\d[\d\s.,]*\s?%?$/;

export function TableOfData({ content, lang }: { content: string; lang: string }) {
  const { t } = useT();
  const { headers, rows } = useMemo(() => parseCsv(content, lang === "tsv" ? "\t" : ","), [content, lang]);
  const numeric = useMemo(
    () => headers.map((_, column) => rows.some((row) => row[column] !== "") && rows.every((row) => row[column] === "" || NUMBER.test(row[column].trim()))),
    [headers, rows],
  );
  const cell = (column: number) => `border-b border-border px-3 py-1.5 ${numeric[column] ? "text-right tabular-nums" : "text-left"}`;
  return (
    <div className="h-full overflow-auto">
      <table className="min-w-full border-separate border-spacing-0 text-sm text-foreground">
        <thead>
          <tr>
            {headers.map((header, column) => (
              <th key={column} scope="col" className={`sticky top-0 whitespace-nowrap bg-surface-2 text-xs font-medium text-muted ${cell(column)}`}>
                {header}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.slice(0, SHOWN_ROWS).map((row, index) => (
            <tr key={index} className="hover:bg-surface-2/60">
              {row.map((value, column) => <td key={column} className={cell(column)}>{value}</td>)}
            </tr>
          ))}
        </tbody>
      </table>
      {rows.length > SHOWN_ROWS && (
        <p className="px-3 py-2 text-xs text-faint">{t("ArtifactPane.moreRows", { count: rows.length - SHOWN_ROWS })}</p>
      )}
    </div>
  );
}
