import { createContext, Fragment, lazy, memo, Suspense, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { Components } from "react-markdown";
import { Eye, FileText, Languages, LoaderCircle, PanelRight, Pencil, Split, X } from "lucide-react";

import { textContent, type ChatContentPart, type ChatMessage } from "../../lib/llamaClient";
import { parseQuestions, QUESTION_FENCE } from "../../lib/questions";
import { countPreviewableFences, detectFenceKind, fingerprintArtifact, type ArtifactRef } from "../../lib/artifacts";
import { isWorkspaceImageSrc } from "../../lib/imageGeneration";
import { formatEstimatedTokens, formatPastedTextSize, shouldCollapsePastedText } from "../../lib/pastedText";
import WorkspaceImagePreview from "./WorkspaceImagePreview";
import Markdown, { codeInside, flattenToString, markdownComponents, mathBlock } from "./Markdown";
import MessageActions, { Tooltip } from "./MessageActions";
// Not lazy: a card that appears late is not scrolled into view.
import QuestionCard from "./QuestionCard";
import { useArtifactStore } from "../../store/artifactStore";
import { useSessionStore } from "../../store/sessionStore";
// Lazy: `CodeBlock` pulls in `react-syntax-highlighter`'s Prism bundle, the
// same heavy dependency `ArtifactPane.tsx` keeps out of the main entry chunk
// via `lazyComponents.tsx` — see `CodeBlock.tsx`'s doc comment.
const CodeBlock = lazy(() => import("./CodeBlock"));
import { useT } from "../../lib/i18n";
import { splitAtSteps, type TurnStep } from "../../lib/turnSteps";
import { useSettingsStore } from "../../store/settingsStore";
import { ActivityRow } from "./ActivityRow";
import { recordedCalls } from "./activityTimeline";
import { splitMarkdownBlocks } from "./markdownBlocks";
import { textToolCallFence } from "./textToolCallFence";
import {
  cancelTranslation,
  defaultTranslationLocale,
  messageTranslationKey,
  TRANSLATION_LOCALES,
  translateMessage,
} from "../../lib/translation";
import type { MessageTranslation } from "../../store/sessionStore";
import { errorMessage } from "../../lib/errors";

export interface MessageBubbleProps {
  liveStatus?: ReactNode;
  message: ChatMessage;
  /** This message's index in the transcript, passed back to `onEditMessage`
   * and used to build an assistant message's fenced-code-block `ArtifactRef`s
   * (see `AssistantCodeBlock` below) — must be the message's
   * real position in `sessionMessages(sessionId)`, not its position among
   * assistant messages only, since `extractArtifacts` indexes the same way. */
  index: number;
  /** Which session this bubble belongs to — threaded through only so the
   * `pre` override's Preview button can call
   * `useArtifactStore.getState().open(sessionId, ref)`; with the split pane,
   * two panes render bubbles from two different sessions at once. */
  sessionId: string;
  /** Present only when user messages can be edited-and-resubmitted;
   * omitted entirely hides the edit affordance. Kept as a stable
   * `(index, text)` callback (rather than a per-row closure) so the
   * `memo()` wrapper below actually prevents re-renders. */
  onEditMessage?: (index: number, newText: string) => void;
  /** Disables the edit affordance while a turn is in flight. */
  editDisabled?: boolean;
  /** Present to show a "Start side task" hover action on both user and
   * assistant bubbles (ROADMAP.md's "Side Tasks" acceptance: start a side
   * task "from selected chat context") — omitted entirely hides the
   * affordance, same convention as `onEditMessage`. Called with this
   * message's own transcript `index`; the handler (`ChatWindow.tsx`) reads
   * the message back out to build the side task's seed. */
  onStartSideTask?: (index: number) => void;
  /** Original-preserving translations already saved for this message. */
  translations?: readonly MessageTranslation[];
  /** Thread-level locale preference. Individual controls can still switch
   * back to the original without mutating that preference. */
  preferredTranslationLocale?: string | null;
}

// Exported so `PlanCard.tsx` can render a plan's Markdown body with the exact
// same typography as an assistant message — see this app's Plan/Act design
// doc's explicit instruction to match `MessageBubble`'s prose classes.
// The colors that every other element inherits (list items, table cells,
// formulas) follow the theme too; the plugin's own are for a white page.
export const PROSE_CLASSES =
  "prose prose-sm max-w-none [--tw-prose-body:var(--color-foreground)] [--tw-prose-bullets:var(--color-faint)] [--tw-prose-counters:var(--color-muted)] [--tw-prose-hr:var(--color-border)] [--tw-prose-th-borders:var(--color-border)] [--tw-prose-td-borders:var(--color-border)] prose-headings:font-sans prose-p:text-foreground prose-headings:text-foreground prose-strong:text-foreground prose-code:font-mono prose-code:text-foreground prose-code:before:content-none prose-code:after:content-none prose-pre:bg-surface-2 prose-pre:border prose-pre:border-border prose-pre:rounded-lg prose-a:text-accent prose-blockquote:border-l-border prose-blockquote:text-muted [&_.contains-task-list]:list-none [&_.contains-task-list]:pl-1";

/** Where a piece of a reply sits, for the overrides below. Context rather
 * than a closure: an override built per render is a new component type each
 * time, which makes React throw away and rebuild every code block (its
 * highlighting, and the output of a command run from it) for each chunk. */
interface MarkdownBlockPlace {
  sessionId: string;
  messageIndex: number;
  /** The piece's own Markdown, which `node.position` is relative to. */
  text: string;
  /** Previewable fences in the pieces before this one. */
  previewableBefore: number;
}
const MarkdownBlockContext = createContext<MarkdownBlockPlace | null>(null);

/**
 * Workspace-relative image references (`![chart](out/chart.png)`) can't load
 * through a plain `<img>` — the webview has no filesystem origin to resolve
 * them against — so they're rendered via `WorkspaceImagePreview`, which reads
 * the file through the sandboxed `workspace_read_image` command into a data
 * URL. This is how an image produced by a plotting script (or by the legacy
 * workspace-writing image tool) previews inline when the model references it
 * in prose. Absolute/URL/data srcs keep the default `<img>` untouched.
 */
const AssistantImage: NonNullable<Exclude<Components["img"], string>> = ({ src, alt }) => {
  const srcString = typeof src === "string" ? src : undefined;
  if (isWorkspaceImageSrc(srcString)) {
    return <WorkspaceImagePreview path={srcString} alt={alt} />;
  }
  return <img src={srcString} alt={alt} />;
};

/**
 * A fenced code block, with a button on those the side panel can show — see
 * the design doc's "UI SURFACE" section.
 *
 * The button's `ArtifactRef` MUST be numbered like `extractArtifacts`
 * (previewable fences only, in document order) so a click resolves to the same
 * block that module extracts. `countPreviewableFences` is that module's own
 * scanner, asked how many come before the line this fence opens on. The ref
 * also carries a `fingerprint` of the fence's kind and body, so a transcript
 * change that reuses this `{messageIndex, blockIndex}` slot for different
 * content makes `findArtifact` report "no longer available" instead of
 * resolving to the wrong artifact (see `ArtifactRef`'s doc comment).
 */
const AssistantCodeBlock: NonNullable<Exclude<Components["pre"], string>> = ({ children, node }) => {
  const { t } = useT();
  const place = useContext(MarkdownBlockContext);
  const codeProps = codeInside(children);
  if (!codeProps || !place) return <pre>{children}</pre>;
  const formula = mathBlock(children);
  if (formula) return formula;

  const rawLang = /language-(\S+)/.exec(codeProps.className ?? "")?.[1] ?? "";
  const rawBody = flattenToString(codeProps.children).replace(/\n$/, "");
  const questions = rawLang === QUESTION_FENCE ? parseQuestions(rawBody) : null;
  if (questions) {
    return <QuestionCard questions={questions} sessionId={place.sessionId} messageIndex={place.messageIndex} />;
  }
  // A tool call the model wrote as prose is displayed as what it meant — the
  // shell command, the written file's content, the edit as a diff — rather
  // than as the wire JSON it came out as. See `textToolCallFence.ts`.
  const emitted = textToolCallFence(rawLang, rawBody);
  const lang = emitted?.lang ?? rawLang;
  const body = emitted?.body ?? rawBody;
  // A file the model wrote as text is not in the transcript as its own block,
  // so the panel could not find it.
  const kind = emitted ? null : detectFenceKind(lang, body);

  if (!kind) {
    return (
      <Suspense fallback={<pre>{children}</pre>}>
        <CodeBlock lang={lang} body={body} label={emitted?.label} />
      </Suspense>
    );
  }

  const ref: ArtifactRef = {
    messageIndex: place.messageIndex,
    blockIndex: place.previewableBefore + countPreviewableFences(place.text, node?.position?.start.line),
    fingerprint: fingerprintArtifact(kind, body),
  };

  return (
    <Suspense fallback={<pre>{children}</pre>}>
      <CodeBlock
        lang={lang}
        body={body}
        headerExtra={
          <button
            type="button"
            onClick={() => useArtifactStore.getState().open(place.sessionId, ref)}
            className="flex cursor-pointer items-center gap-1 rounded-md px-2 py-0.5 text-xs text-muted transition-colors hover:bg-foreground/10 hover:text-foreground"
          >
            {kind === "code" ? <PanelRight size={12} /> : <Eye size={12} />}
            {t(kind === "code" ? "MessageBubble.openButton" : "MessageBubble.previewButton")}
          </button>
        }
      />
    </Suspense>
  );
};

/** Deliberately NOT merged into the shared `markdownComponents`: `PlanCard.tsx`
 * uses that one for plan bodies, and a proposed plan isn't an artifact. */
const assistantMarkdownComponents: Components = {
  ...markdownComponents,
  img: AssistantImage,
  pre: AssistantCodeBlock,
};

/** One piece of a reply. Memoized, so while a reply is being written only the
 * piece that is still growing gets parsed again. */
const MarkdownBlock = memo(function MarkdownBlock(place: MarkdownBlockPlace) {
  return (
    <MarkdownBlockContext.Provider value={place}>
      <Markdown components={assistantMarkdownComponents}>{place.text}</Markdown>
    </MarkdownBlockContext.Provider>
  );
});

function AssistantMarkdown({ content, sessionId, messageIndex, fencesBefore }: {
  content: string;
  sessionId: string;
  messageIndex: number;
  /** Previewable fences earlier in the same message. */
  fencesBefore: number;
}) {
  const blocks = useMemo(() => {
    let previewableBefore = fencesBefore;
    return splitMarkdownBlocks(content).map((text) => {
      const block = { text, previewableBefore };
      previewableBefore += countPreviewableFences(text);
      return block;
    });
  }, [content, fencesBefore]);
  // Keyed by position: a reply only grows at its end, so the pieces before the
  // last one keep their place.
  return blocks.map((block, position) => (
    <MarkdownBlock key={position} sessionId={sessionId} messageIndex={messageIndex} {...block} />
  ));
}

const NO_STEPS: readonly TurnStep[] = [];

/** A reply with the tools it used shown where it used them. */
function AssistantReply({ content, steps, sessionId, messageIndex }: {
  content: string;
  steps: readonly TurnStep[];
  sessionId: string;
  messageIndex: number;
}) {
  const answerOnly = useSettingsStore((state) => state.transcriptView === "summary");
  const parts = useMemo(() => {
    let fencesBefore = 0;
    // Known by its place in the whole reply, so that a question card in it keeps
    // the choices made so far when another view leaves the other parts out.
    const all = splitAtSteps(content, steps).map((part, position) => {
      const placed = { position, text: part.text, calls: recordedCalls(part.steps), fencesBefore };
      fencesBefore += countPreviewableFences(part.text);
      return placed;
    });
    if (!answerOnly) return all;
    const answer = all.filter(({ text }) => text.trim()).pop();
    return answer ? [{ ...answer, calls: [] }] : [];
  }, [answerOnly, content, steps]);

  return parts.map(({ position, text, calls, fencesBefore }) => (
    <Fragment key={position}>
      {text.trim() && (
        <div className={PROSE_CLASSES}>
          <AssistantMarkdown content={text} sessionId={sessionId} messageIndex={messageIndex} fencesBefore={fencesBefore} />
        </div>
      )}
      {calls.length > 0 && (
        <div className="my-2">
          <ActivityRow calls={calls} />
        </div>
      )}
    </Fragment>
  ));
}

function UserBubble({
  content,
  onEdit,
  editDisabled,
  displayText,
  translationControls,
  onStartSideTask,
}: {
  content: string | ChatContentPart[];
  onEdit?: (newText: string) => void;
  editDisabled?: boolean;
  displayText?: string;
  translationControls?: ReactNode;
  onStartSideTask?: () => void;
}) {
  const text = textContent(content);
  const images = typeof content === "string" ? [] : content.filter((part) => part.type === "image_url");

  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(text);
  const [largeTextOpen, setLargeTextOpen] = useState(false);
  const { t } = useT();

  const commit = () => {
    const trimmed = draft.trim();
    if (!trimmed) return;
    onEdit?.(trimmed);
    setEditing(false);
  };

  const cancel = () => {
    setDraft(text);
    setEditing(false);
  };

  if (editing) {
    return (
      <div className="flex justify-end">
        <div className="w-full max-w-[75%] rounded-2xl border border-accent bg-surface-2 px-3 py-2">
          <textarea
            aria-label={t("MessageBubble.editMessageAriaLabel")}
            autoFocus
            value={draft}
            onChange={(event) => setDraft(event.target.value)}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing) return;
              if (event.key === "Enter" && !event.shiftKey) {
                event.preventDefault();
                commit();
              } else if (event.key === "Escape") {
                event.preventDefault();
                cancel();
              }
            }}
            rows={Math.min(8, draft.split("\n").length)}
            className="max-h-[60vh] w-full resize-y bg-transparent font-mono text-sm leading-relaxed text-foreground outline-none"
          />
          <div className="mt-1.5 flex justify-end gap-1.5">
            <button
              type="button"
              onClick={cancel}
              className="cursor-pointer rounded-md px-2 py-1 text-xs text-muted transition-colors hover:text-foreground"
            >
              {t("MessageBubble.cancelButton")}
            </button>
            <button
              type="button"
              onClick={commit}
              disabled={!draft.trim()}
              className="cursor-pointer rounded-md bg-accent px-2.5 py-1 text-xs text-accent-foreground transition-colors hover:bg-accent-hover disabled:cursor-not-allowed disabled:opacity-50"
            >
              {t("MessageBubble.saveAndSubmitButton")}
            </button>
          </div>
        </div>
      </div>
    );
  }

  const renderedText = displayText ?? text;
  const collapseAsPaste = displayText === undefined && shouldCollapsePastedText(text);

  return (
    <div className="group flex justify-end">
      <div className="flex max-w-[75%] items-start gap-1.5">
        {(translationControls || onEdit || onStartSideTask) && (
          <div className="mt-1.5 flex shrink-0 items-center gap-0.5">
            {translationControls}
            {onStartSideTask && (
              <span className="group/action relative">
                <button
                  type="button"
                  onClick={onStartSideTask}
                  aria-label={t("MessageBubble.startSideTask")}
                  className="flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-faint opacity-0 transition-all duration-150 hover:bg-surface-2 hover:text-foreground group-hover:opacity-100 focus-visible:opacity-100"
                >
                  <Split size={13} />
                </button>
                <Tooltip text={t("MessageBubble.startSideTask")} hint={t("MessageBubble.startSideTaskHint")} />
              </span>
            )}
            {onEdit && (
              <span className="group/action relative">
                <button
                  type="button"
                  onClick={() => setEditing(true)}
                  disabled={editDisabled}
                  aria-label={t("MessageBubble.editMessageAriaLabel")}
                  className="flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-faint opacity-0 transition-all duration-150 hover:bg-surface-2 hover:text-foreground group-hover:opacity-100 focus-visible:opacity-100 disabled:cursor-not-allowed disabled:opacity-0"
                >
                  <Pencil size={13} />
                </button>
                <Tooltip text={t("MessageBubble.editMessageAriaLabel")} hint={t("MessageBubble.editMessageHint")} />
              </span>
            )}
          </div>
        )}
        <div className="flex min-w-0 flex-col gap-2 rounded-2xl border border-border bg-surface-2 px-4 py-2 text-sm text-foreground">
          {images.length > 0 && (
            <div className="flex flex-wrap gap-1.5">
              {images.map((part, index) => (
                <img
                  key={index}
                  src={part.image_url.url}
                  alt={t("MessageBubble.attachedImageAlt")}
                  className="h-24 w-24 rounded-lg border border-border object-cover"
                />
              ))}
            </div>
          )}
          {renderedText && collapseAsPaste ? (
            <div className="min-w-[15rem] max-w-[28rem]">
              <button
                type="button"
                onClick={() => setLargeTextOpen((open) => !open)}
                className="flex w-full cursor-pointer items-center gap-2 rounded-lg border border-border bg-background px-3 py-2 text-left hover:bg-surface"
              >
                <FileText size={16} className="shrink-0 text-accent" />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-xs font-medium text-foreground">{t("MessageBubble.pastedTextMd")}</span>
                  <span className="block text-[10px] text-faint">
                    {formatPastedTextSize(text)} · {formatEstimatedTokens(text)}
                  </span>
                </span>
                <span className="text-[10px] text-faint">{largeTextOpen ? t("MessageBubble.hide") : t("MessageBubble.view")}</span>
              </button>
              {largeTextOpen && (
                <pre className="mt-2 max-h-72 overflow-auto whitespace-pre-wrap break-words rounded-lg border border-border bg-background p-3 font-mono text-xs leading-relaxed text-foreground">
                  {text}
                </pre>
              )}
            </div>
          ) : renderedText ? (
            // `break-words` as well as `pre-wrap`: pasted terminal output and
            // shell scripts carry long unbroken paths (`WINE="/Applications/
            // CrossOver.app/…/bin/wine"`) with no space to wrap at, and those
            // painted straight through the bubble's right edge.
            <div className="whitespace-pre-wrap break-words">{renderedText}</div>
          ) : null}
        </div>
      </div>
    </div>
  );
}

function AssistantMessage({
  liveStatus,
  content,
  steps,
  sessionId,
  index,
  at,
  chapter,
  translationControls,
  onStartSideTask,
}: {
  liveStatus?: ReactNode;
  content: string;
  steps: readonly TurnStep[];
  sessionId: string;
  index: number;
  at?: number;
  chapter?: string;
  translationControls?: ReactNode;
  onStartSideTask?: () => void;
}) {
  const { t } = useT();
  const pinned = chapter !== undefined;
  return (
    <div className="group w-full min-w-0">
      <AssistantReply content={content} steps={steps} sessionId={sessionId} messageIndex={index} />
      <div className="mt-1 flex flex-wrap items-center gap-x-2">
        {liveStatus}
        <div className="flex items-center gap-0.5">
          {translationControls}
          <div
            className={`flex items-center gap-0.5 transition-opacity duration-150 ${pinned ? "opacity-100" : "opacity-0 group-hover:opacity-100 group-focus-within:opacity-100"}`}
          >
            <MessageActions
              text={content}
              at={at}
              chapter={chapter}
              onToggleChapter={(title) =>
                useSessionStore.getState().updateMessageAt(sessionId, index, { chapter: title })
              }
            />
          </div>
          {onStartSideTask && (
            <span className="group/action relative">
              <button
                type="button"
                onClick={onStartSideTask}
                aria-label={t("MessageBubble.startSideTask")}
                className="flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-faint opacity-0 transition-all duration-150 hover:bg-surface-2 hover:text-foreground group-hover:opacity-100 group-focus-within:opacity-100"
              >
                <Split size={13} />
              </button>
              <Tooltip text={t("MessageBubble.startSideTask")} hint={t("MessageBubble.startSideTaskHint")} />
            </span>
          )}
        </div>
      </div>
    </div>
  );
}

function sameContent(left: ChatMessage["content"], right: ChatMessage["content"]): boolean {
  return JSON.stringify(left) === JSON.stringify(right);
}

function TranslationControls({
  sessionId,
  index,
  message,
  translations,
  preferredLocale,
  disabled,
  onDisplay,
  align,
}: {
  sessionId: string;
  index: number;
  message: ChatMessage;
  translations: readonly MessageTranslation[];
  preferredLocale: string | null;
  disabled: boolean;
  onDisplay: (translation: MessageTranslation | null) => void;
  align: "start" | "end";
}) {
  const { t } = useT();
  const [locale, setLocale] = useState(preferredLocale ?? defaultTranslationLocale());
  const [running, setRunning] = useState(false);
  const [showTranslation, setShowTranslation] = useState(Boolean(preferredLocale));
  const [latest, setLatest] = useState<MessageTranslation | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [menuOpen, setMenuOpen] = useState(false);
  const containerRef = useRef<HTMLDivElement>(null);
  const saved = [...translations].reverse().find((translation) =>
    translation.messageIndex === index &&
    translation.locale.toLowerCase() === locale.toLowerCase() &&
    sameContent(translation.originalContent, message.content),
  ) ?? null;
  const available = latest && latest.locale.toLowerCase() === locale.toLowerCase() && sameContent(latest.originalContent, message.content)
    ? latest
    : saved;

  useEffect(() => {
    if (preferredLocale) {
      setLocale(preferredLocale);
      setShowTranslation(true);
    } else {
      setShowTranslation(false);
    }
  }, [preferredLocale]);

  useEffect(() => {
    onDisplay(showTranslation ? available : null);
  }, [available, onDisplay, showTranslation]);

  useEffect(() => {
    if (!menuOpen) return;
    const handlePointerDown = (event: PointerEvent) => {
      if (!containerRef.current?.contains(event.target as Node)) setMenuOpen(false);
    };
    document.addEventListener("pointerdown", handlePointerDown);
    return () => document.removeEventListener("pointerdown", handlePointerDown);
  }, [menuOpen]);

  const start = async () => {
    setRunning(true);
    setError(null);
    try {
      const translation = await translateMessage(sessionId, index, locale);
      setLatest(translation);
      setShowTranslation(true);
      setMenuOpen(false);
      onDisplay(translation);
    } catch (caught) {
      if (!(caught instanceof DOMException && caught.name === "AbortError")) {
        setError(errorMessage(caught));
      }
    } finally {
      setRunning(false);
    }
  };

  const controlVisible = menuOpen || running || available !== null || preferredLocale !== null;

  return (
    <div
      ref={containerRef}
      className={`relative flex items-center gap-0.5 text-xs text-muted transition-opacity duration-150 ${controlVisible ? "opacity-100" : "opacity-0 group-hover:opacity-100 group-focus-within:opacity-100"}`}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.stopPropagation();
          setMenuOpen(false);
        }
      }}
    >
      <span className="group/action relative">
        <button
          type="button"
          aria-label={running ? t("Translation.cancel") : t("Translation.translate")}
          aria-haspopup="dialog"
          aria-expanded={menuOpen}
          disabled={disabled && !running}
          onClick={() => {
            if (running) cancelTranslation(messageTranslationKey(sessionId, index));
            else setMenuOpen((value) => !value);
          }}
          className="flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-faint transition-colors hover:bg-surface-2 hover:text-foreground focus-visible:text-foreground disabled:cursor-not-allowed disabled:opacity-40"
        >
          {running ? <LoaderCircle size={13} className="animate-spin" /> : <Languages size={13} />}
        </button>
        {!menuOpen && <Tooltip text={running ? t("Translation.cancel") : t("Translation.translate")} />}
      </span>

      {available && (
        <button
          type="button"
          onClick={() => setShowTranslation((value) => !value)}
          className="flex h-7 cursor-pointer items-center gap-1 rounded-md px-1.5 text-faint transition-colors hover:bg-surface-2 hover:text-foreground focus-visible:text-foreground"
          title={showTranslation ? t("Translation.showOriginal") : t("Translation.showTranslation")}
        >
          <Eye size={12} />
          <span>{showTranslation ? t("Translation.showOriginal") : t("Translation.showTranslation")}</span>
        </button>
      )}

      {menuOpen && (
        <div
          role="dialog"
          aria-label={t("Translation.translate")}
          className={`absolute top-full z-30 mt-1 w-64 rounded-xl border border-border bg-background p-3 text-left shadow-lg ${align === "end" ? "right-0" : "left-0"}`}
        >
          <label className="block text-[11px] font-medium text-muted">
            {t("Translation.languageLabel")}
            <select
              autoFocus
              value={locale}
              disabled={running}
              onChange={(event) => {
                setLocale(event.target.value);
                setShowTranslation(false);
                setError(null);
              }}
              className="mt-1.5 w-full cursor-pointer rounded-md border border-border bg-background px-2.5 py-2 text-xs text-foreground outline-none focus-visible:border-accent focus-visible:ring-2 focus-visible:ring-accent/20"
            >
              {TRANSLATION_LOCALES.map(({ code, label }) => <option key={code} value={code}>{label}</option>)}
            </select>
          </label>

          <div className="mt-2.5 flex items-center justify-between gap-2">
            {available ? <span className="text-[10px] text-faint">{t("Translation.preserved")}</span> : <span />}
            {running ? (
              <button
                type="button"
                onClick={() => cancelTranslation(messageTranslationKey(sessionId, index))}
                className="flex min-h-8 cursor-pointer items-center gap-1.5 rounded-md px-2.5 text-xs text-muted hover:bg-surface-2 hover:text-foreground"
              >
                <LoaderCircle size={12} className="animate-spin" />
                {t("Translation.cancel")}
              </button>
            ) : (
              <button
                type="button"
                onClick={() => void start()}
                disabled={disabled}
                className="flex min-h-8 cursor-pointer items-center gap-1.5 rounded-md bg-accent px-3 text-xs font-medium text-accent-foreground hover:bg-accent-hover disabled:cursor-not-allowed disabled:opacity-50"
              >
                <Languages size={12} />
                {t("Translation.translate")}
              </button>
            )}
          </div>

          {error && (
            <div className="mt-2 flex items-start justify-between gap-2 rounded-md bg-danger-soft px-2 py-1.5 text-[11px] leading-relaxed text-danger" role="alert">
              <span>{t("Translation.error", { error })}</span>
              <button type="button" onClick={() => setError(null)} aria-label={t("MessageBubble.dismissTranslationError")} className="shrink-0 cursor-pointer rounded p-0.5 hover:bg-danger/10">
                <X size={12} />
              </button>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

/**
 * Renders a single user or assistant chat message. Tool-call and tool-result
 * messages are handled separately by `MessageList` (see `ToolCallRow`),
 * since rendering them well requires correlating multiple `ChatMessage`
 * entries; system messages are never shown in the transcript.
 *
 * Wrapped in `memo` because the agent loop mutates the LAST message on every
 * streamed token: message object identities for all earlier messages are
 * stable across those store updates, so with shallow-equal props only the
 * actively-streaming bubble re-renders (markdown + syntax highlighting are
 * expensive enough that re-rendering the whole transcript per token visibly
 * stutters on long conversations).
 */
/** One shared array: a fresh default per render would look like a change. */
const NO_TRANSLATIONS: readonly MessageTranslation[] = [];

function MessageBubble({
  liveStatus,
  message,
  index,
  sessionId,
  onEditMessage,
  editDisabled,
  translations = NO_TRANSLATIONS,
  preferredTranslationLocale = null,
  onStartSideTask,
}: MessageBubbleProps) {
  const [displayedTranslation, setDisplayedTranslation] = useState<MessageTranslation | null>(null);
  const controls = textContent(message.content).trim() ? (
    <TranslationControls
      sessionId={sessionId}
      index={index}
      message={message}
      translations={translations}
      preferredLocale={preferredTranslationLocale}
      disabled={editDisabled === true}
      onDisplay={setDisplayedTranslation}
      align={message.role === "user" ? "end" : "start"}
    />
  ) : null;
  const startSideTask = onStartSideTask ? () => onStartSideTask(index) : undefined;
  if (message.role === "user") {
    return (
      <UserBubble
        content={message.content}
        displayText={displayedTranslation?.translatedText}
        translationControls={controls}
        onEdit={onEditMessage ? (text) => onEditMessage(index, text) : undefined}
        editDisabled={editDisabled}
        onStartSideTask={startSideTask}
      />
    );
  }

  if (message.role === "assistant") {
    return (
      <AssistantMessage
        liveStatus={liveStatus}
        content={displayedTranslation?.translatedText ?? textContent(message.content)}
        // Their places are in the original text, not in a translation.
        steps={(!displayedTranslation && message.steps) || NO_STEPS}
        sessionId={sessionId}
        index={index}
        at={message.at}
        chapter={message.chapter}
        translationControls={controls}
        onStartSideTask={startSideTask}
      />
    );
  }

  return null;
}

export default memo(MessageBubble);
