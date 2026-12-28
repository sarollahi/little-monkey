import { useEffect, useState } from "react";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { openUrl } from "@tauri-apps/plugin-opener";

import { Button, Tabs } from "../ui";
import {
  columnName,
  loadOfficePreview,
  loadViewUrl,
  previewKind,
  type DocumentBlock,
  type OfficePreview,
  type PreviewSheet,
  type PreviewSlide,
} from "../../lib/documentPreview";
import { errorMessage } from "../../lib/errors";
import { useT, shownError } from "../../lib/i18n";

type Loaded = { url: string } | { office: OfficePreview };

/** A PDF, a picture or an Office file of the workspace. The web view draws PDFs
 * and pictures itself. Of an Office file this shows what is written in it. */
export function DocumentPreview({ path }: { path: string }) {
  const { t } = useT();
  const kind = previewKind(path);
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    let url: string | null = null;
    setLoaded(null);
    setError(null);
    const load = async (): Promise<Loaded> =>
      kind === "office" ? { office: await loadOfficePreview(path) } : { url: await loadViewUrl(path) };
    load().then(
      (result) => {
        if ("url" in result) {
          if (!current) URL.revokeObjectURL(result.url);
          url = result.url;
        }
        if (current) setLoaded(result);
      },
      (cause) => current && setError(errorMessage(cause)),
    );
    return () => {
      current = false;
      if (url) URL.revokeObjectURL(url);
    };
  }, [path, kind]);

  if (error) return <p className="p-3 text-xs text-danger">{shownError(error)}</p>;
  if (!loaded) return <p className="p-3 text-xs text-faint">{t("FileTree.loadingPreview")}</p>;
  if ("office" in loaded) return <Office preview={loaded.office} />;
  if (kind === "pdf") return <Pdf url={loaded.url} title={path} />;
  return (
    <div className="flex h-full items-center justify-center overflow-auto p-3">
      <img
        src={loaded.url}
        alt={path}
        onError={() => setError(t("DocumentPreview.cannotShow"))}
        className="max-h-full max-w-full object-contain"
      />
    </div>
  );
}

function Pdf({ url, title }: { url: string; title: string }) {
  const { t } = useT();
  const [link, setLink] = useState<string | null>(null);

  // A link in a PDF would replace the whole app. `navigation_guard.rs` refuses
  // that and says where it would have gone.
  useEffect(() => {
    const listening = getCurrentWebviewWindow().listen<string>("navigation-refused", ({ payload }) => {
      if (/^https?:\/\//i.test(payload)) setLink(payload);
    });
    return () => void listening.then((stop) => stop());
  }, []);

  return (
    <div className="flex h-full min-h-0 flex-col">
      {link && (
        <div role="alert" className="flex flex-wrap items-center gap-2 border-b border-border bg-surface-2 px-3 py-2">
          <p className="min-w-0 flex-1 basis-48 text-xs text-foreground">
            {t("DocumentPreview.openLink")} <span className="break-all font-mono text-muted">{link}</span>
          </p>
          <Button size="sm" onClick={() => setLink(null)}>
            {t("DocumentPreview.dismissLink")}
          </Button>
          <Button
            size="sm"
            variant="primary"
            onClick={() => {
              setLink(null);
              void openUrl(link);
            }}
          >
            {t("DocumentPreview.openInBrowser")}
          </Button>
        </div>
      )}
      <iframe src={url} title={title} className="min-h-0 w-full flex-1 border-0" />
    </div>
  );
}

function Office({ preview }: { preview: OfficePreview }) {
  const { t } = useT();
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="min-h-0 flex-1 overflow-auto">
        {preview.kind === "text" && (
          <article className="mx-auto flex max-w-3xl flex-col gap-2 p-4 text-sm leading-6 text-foreground">
            {preview.blocks.map((block, index) => (
              <TextBlock key={index} block={block} />
            ))}
          </article>
        )}
        {preview.kind === "sheets" && <Sheets sheets={preview.sheets} />}
        {preview.kind === "slides" && (
          <ol className="mx-auto flex max-w-3xl flex-col gap-3 p-4">
            {preview.slides.map((slide, index) => (
              <Slide key={index} slide={slide} number={index + 1} />
            ))}
          </ol>
        )}
      </div>
      <p className="shrink-0 border-t border-border px-3 py-1.5 text-[11px] text-faint">
        {t("DocumentPreview.textOnly")}
        {preview.truncated && ` ${t("DocumentPreview.truncated")}`}
      </p>
    </div>
  );
}

const HEADING_SIZE = ["text-xl", "text-lg", "text-base"];

function TextBlock({ block }: { block: DocumentBlock }) {
  switch (block.type) {
    case "heading":
      return (
        <p
          role="heading"
          aria-level={block.level}
          className={`mt-2 whitespace-pre-wrap break-words font-semibold ${HEADING_SIZE[block.level - 1] ?? "text-sm"}`}
        >
          {block.text}
        </p>
      );
    case "listItem":
      return (
        <p className="flex gap-2" style={{ paddingLeft: `${block.level * 1.25}rem` }}>
          <span aria-hidden className="text-faint">
            •
          </span>
          <span className="min-w-0 whitespace-pre-wrap break-words">{block.text}</span>
        </p>
      );
    case "table":
      return (
        <div className="overflow-x-auto">
          <table className="border-collapse text-xs">
            <tbody>
              {block.rows.map((row, index) => (
                <tr key={index}>
                  {row.map((cell, column) => (
                    <td key={column} className="whitespace-pre-wrap border border-border px-2 py-1 align-top">
                      {cell}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
    default:
      return <p className="whitespace-pre-wrap break-words">{block.text}</p>;
  }
}

const HEADER_CELL = "sticky border border-border bg-surface-2 px-2 py-1 font-normal text-faint";

function Sheets({ sheets }: { sheets: PreviewSheet[] }) {
  const { t } = useT();
  const [active, setActive] = useState(0);
  const sheet = sheets[active];
  if (!sheet) return <p className="p-3 text-xs text-faint">{t("DocumentPreview.empty")}</p>;
  return (
    <>
      {sheets.length > 1 && (
        <div className="sticky left-0 overflow-x-auto">
          <Tabs
            tabs={sheets.map(({ name }, index) => ({ id: String(index), label: name }))}
            active={String(active)}
            onChange={(id) => setActive(Number(id))}
          />
        </div>
      )}
      {sheet.rows.length === 0 ? (
        <p className="p-3 text-xs text-faint">{t("DocumentPreview.empty")}</p>
      ) : (
        <table className="border-collapse text-xs text-foreground">
          <thead>
            <tr>
              <th className={`${HEADER_CELL} left-0 top-0 z-20`} />
              {sheet.rows[0].map((_, column) => (
                <th key={column} scope="col" className={`${HEADER_CELL} top-0 z-10`}>
                  {columnName(column)}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {sheet.rows.map((row, index) => (
              <tr key={index}>
                <th scope="row" className={`${HEADER_CELL} left-0 z-10 text-right`}>
                  {index + 1}
                </th>
                {row.map((cell, column) => (
                  <td key={column} className="max-w-80 truncate border border-border px-2 py-1" title={cell}>
                    {cell}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {sheet.truncated && <p className="p-3 text-xs text-faint">{t("DocumentPreview.truncated")}</p>}
    </>
  );
}

function Slide({ slide, number }: { slide: PreviewSlide; number: number }) {
  const { t } = useT();
  return (
    <li className="rounded-lg border border-border bg-surface p-4">
      <p className="text-[11px] text-faint">{t("DocumentPreview.slide", { number })}</p>
      {slide.title && <h3 className="whitespace-pre-wrap text-base font-semibold text-foreground">{slide.title}</h3>}
      {slide.lines.map((line, index) => (
        <p key={index} className="mt-1 whitespace-pre-wrap break-words text-sm text-foreground">
          {line}
        </p>
      ))}
      {slide.notes.length > 0 && (
        <div className="mt-3 border-t border-border pt-2 text-xs leading-5 text-muted">
          <p className="font-medium">{t("DocumentPreview.notes")}</p>
          {slide.notes.map((line, index) => (
            <p key={index} className="whitespace-pre-wrap break-words">
              {line}
            </p>
          ))}
        </div>
      )}
    </li>
  );
}
