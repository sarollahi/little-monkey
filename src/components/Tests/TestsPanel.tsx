import { Fragment, useEffect, useMemo, useState, type ReactNode } from "react";
import { Check, ChevronRight, Circle, CircleSlash, FileText, ListRestart, Loader2, Minus, Play, RefreshCw, Square, Wrench, X } from "lucide-react";

import { useRemoteFolder } from "../../lib/chatFolder";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";
import { TOOL_NAMES, type Failure, type FileReport, type Outcome, type TestCase, type TestFile, type TestGroup } from "../../lib/testList";
import { useFilePlaceStore } from "../../store/filePlaceStore";
import { useSessionStore } from "../../store/sessionStore";
import { fileKey, useTestListStore, type GroupProblem, type RunTarget } from "../../store/testListStore";
import { primaryRoot, useWorkspaceStore } from "../../store/workspaceStore";
import { sendFirst } from "../../lib/messageQueue";
import { Button, IconButton } from "../ui";

/** A search that finds more tests than this leaves the files closed. */
const MOST_OPENED = 200;

type Shown = Outcome | "running";

const NAME_BETWEEN = " › ";
const nameOf = (test: TestCase) => test.name.join(NAME_BETWEEN);

const ICONS: Record<Shown, { icon: typeof Check; color: string }> = {
  passed: { icon: Check, color: "text-success" },
  failed: { icon: X, color: "text-danger" },
  skipped: { icon: Minus, color: "text-faint" },
  notRun: { icon: CircleSlash, color: "text-faint" },
  running: { icon: Loader2, color: "animate-spin text-accent" },
};

function State({ state }: { state: Shown | null }) {
  const { t } = useT();
  if (!state) return <Circle size={13} aria-hidden="true" className="shrink-0 text-faint opacity-50" />;
  const { icon: Icon, color } = ICONS[state];
  return <Icon size={13} role="img" aria-label={t(`TestsPanel.${state}`)} className={`shrink-0 ${color}`} />;
}

/** What a file shows for all of its tests. */
function stateOfFile(file: TestFile, report: FileReport | undefined): Outcome | null {
  if (!report) return null;
  if (report.failure) return "failed";
  const outcomes = file.tests.map((test) => report.tests[test.id]?.outcome);
  for (const outcome of ["failed", "passed", "skipped", "notRun"] as const) {
    if (outcomes.includes(outcome)) return outcome;
  }
  return null;
}

/** A block that no line of `text` ends early. */
function fenced(text: string): string {
  const longest = Math.max(2, ...[...text.matchAll(/`{3,}/g)].map(([ticks]) => ticks.length));
  const fence = "`".repeat(longest + 1);
  return `${fence}\n${text}\n${fence}`;
}

function FailureBox({ failure, place, subject }: {
  failure: Failure;
  /** Where to look, if the message does not say it. */
  place: { path: string; line: number } | null;
  subject: string;
}) {
  const { t } = useT();
  const session = useSessionStore((s) => {
    const open = s.sessions.find(({ id }) => id === s.activeSessionId);
    return open && !open.recoveryOnly ? open.id : null;
  });
  const where = failure.place ?? place;
  return (
    <div className="mb-1 ml-6 mr-2 rounded-md border border-border bg-background">
      {failure.message && (
        <pre tabIndex={0} aria-label={t("TestsPanel.messageOf", { test: subject })} className="max-h-56 overflow-auto whitespace-pre-wrap break-words p-2 font-mono text-[11px] leading-relaxed text-foreground outline-none focus-visible:ring-1 focus-visible:ring-accent">
          {failure.message}
        </pre>
      )}
      <div className="flex flex-wrap items-center gap-1 px-1 pb-1">
        {where && (
          <Button size="sm" variant="ghost" className="min-w-0" onClick={() => useFilePlaceStore.getState().show(where)}>
            <FileText size={12} className="shrink-0" />
            <span className="truncate font-mono text-[11px]">{where.path}:{where.line}</span>
          </Button>
        )}
        <Button
          size="sm"
          variant="secondary"
          className="ml-auto"
          disabled={!session}
          onClick={() => {
            if (session) sendFirst(session, `${t("TestsPanel.fixMessage", { test: subject })}\n\n${fenced(failure.message)}`, true);
          }}
        >
          <Wrench size={12} /> {t("TestsPanel.fix")}
        </Button>
      </div>
    </div>
  );
}

function RunButton({ name, disabled, onRun }: { name: string; disabled: boolean; onRun: () => void }) {
  const { t } = useT();
  const label = t("TestsPanel.runOne", { name });
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onRun}
      aria-label={label}
      title={label}
      className="flex h-6 w-6 shrink-0 cursor-pointer items-center justify-center rounded text-faint opacity-0 transition-opacity hover:bg-surface hover:text-foreground focus-visible:opacity-100 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-accent disabled:cursor-not-allowed disabled:opacity-0 group-focus-within:opacity-100 group-hover:opacity-100"
    >
      <Play size={12} />
    </button>
  );
}

const ROW = "group flex min-w-0 items-center gap-1.5 rounded pr-1 hover:bg-surface-2";
const ROW_BUTTON = "flex min-w-0 flex-1 cursor-pointer items-center gap-1.5 rounded py-1 text-left outline-none focus-visible:ring-1 focus-visible:ring-accent";

function TestRow({ file, test, report, running, busy, onRun }: {
  file: TestFile;
  test: TestCase;
  report: FileReport | undefined;
  running: boolean;
  busy: boolean;
  onRun: () => void;
}) {
  const { t } = useT();
  const result = report?.tests[test.id];
  const place = test.line === null ? null : { path: file.path, line: test.line };
  const where = (result?.outcome === "failed" && result.failure?.place) || place;
  const name = nameOf(test);
  const duration = result?.durationMs;
  return (
    <li>
      <div className={`${ROW} pl-6`}>
        <button
          type="button"
          disabled={!where}
          onClick={() => { if (where) useFilePlaceStore.getState().show(where); }}
          title={where ? t("TestsPanel.open", { place: `${where.path}:${where.line}` }) : name}
          className={`${ROW_BUTTON} disabled:cursor-default`}
        >
          <State state={running ? "running" : (result?.outcome ?? null)} />
          <span className="min-w-0 truncate text-xs text-foreground">
            {test.name.length > 1 && <span className="text-faint">{test.name.slice(0, -1).join(NAME_BETWEEN)}{NAME_BETWEEN}</span>}
            {test.name[test.name.length - 1]}
          </span>
          {!running && typeof duration === "number" && duration >= 1 && (
            <span className="ml-auto shrink-0 pl-2 font-mono text-[10px] text-faint">
              {duration < 1000 ? `${Math.round(duration)} ms` : `${(duration / 1000).toFixed(1)} s`}
            </span>
          )}
        </button>
        <RunButton name={name} disabled={busy} onRun={onRun} />
      </div>
      {!running && result?.failure && (
        <FailureBox failure={result.failure} place={place} subject={`${file.path}${NAME_BETWEEN}${name}`} />
      )}
    </li>
  );
}

function FileRows({ group, file, tests, open, onToggle, report, isRunning, busy, onRun }: {
  group: TestGroup;
  file: TestFile;
  /** The ones to show. */
  tests: TestCase[];
  open: boolean;
  onToggle: () => void;
  report: FileReport | undefined;
  isRunning: (test?: TestCase) => boolean;
  busy: boolean;
  onRun: (tests?: string[]) => void;
}) {
  const { t } = useT();
  const shownPath = group.folder ? file.path.slice(group.folder.length + 1) : file.path;
  const failed = file.tests.filter((test) => report?.tests[test.id]?.outcome === "failed").length;
  return (
    <li>
      <div className={`${ROW} pl-1`}>
        <button type="button" aria-expanded={open} onClick={onToggle} title={file.path} className={ROW_BUTTON}>
          <ChevronRight size={14} className={`shrink-0 text-faint transition-transform duration-150 ${open ? "rotate-90" : ""}`} />
          <State state={isRunning() ? "running" : stateOfFile(file, report)} />
          {/* The end of a long path says more than its start. */}
          <span dir="rtl" className="min-w-0 truncate font-mono text-xs text-foreground"><bdi>{shownPath}</bdi></span>
          <span className="ml-auto shrink-0 pl-2 text-[10px] text-faint">
            {failed > 0 ? t("TestsPanel.failedOf", { failed, count: file.tests.length }) : file.tests.length}
          </span>
        </button>
        <RunButton name={file.path} disabled={busy} onRun={() => onRun()} />
      </div>
      {open && (
        <ul>
          {report?.failure && !isRunning() && (
            <li><FailureBox failure={report.failure} place={{ path: file.path, line: 1 }} subject={file.path} /></li>
          )}
          {tests.map((test) => (
            <TestRow
              key={test.id}
              file={file}
              test={test}
              report={report}
              running={isRunning(test)}
              busy={busy}
              onRun={() => onRun([test.id])}
            />
          ))}
          {file.tests.length === 0 && <li className="py-1 pl-6 text-xs text-faint">{t("TestsPanel.noneReadable")}</li>}
        </ul>
      )}
    </li>
  );
}

function Problem({ group, problem }: { group: TestGroup; problem: GroupProblem }) {
  const { t } = useT();
  const tool = TOOL_NAMES[group.tool];
  // What is missing is a module of Python, and that is all Python says about it.
  const missing = problem.ended === "failed" && /No module named '?pytest/.test(problem.detail ?? "");
  const ended = missing ? "notInstalled" : problem.ended;
  return (
    <div role="alert" className="mx-2 mb-1 text-xs text-danger">
      <p>{t(`TestsPanel.ended.${ended}`, { tool, program: problem.detail ?? tool, command: problem.detail ?? "" })}</p>
      {ended === "failed" && problem.detail && (
        <pre tabIndex={0} aria-label={t("TestsPanel.messageOf", { test: tool })} className="mt-1 max-h-56 overflow-auto whitespace-pre-wrap break-words rounded-md border border-border bg-background p-2 font-mono text-[11px] leading-relaxed text-foreground outline-none focus-visible:ring-1 focus-visible:ring-accent">
          {problem.detail}
        </pre>
      )}
    </div>
  );
}

function Notice({ children }: { children: ReactNode }) {
  return <p className="px-3 py-2 text-xs text-faint">{children}</p>;
}

/** The tests of the open folder: what there is, running them, and what failed. */
export function TestsPanel({ sessionId, onClose }: { sessionId: string; onClose: () => void }) {
  const { t } = useT();
  const remote = useRemoteFolder();
  const folder = useWorkspaceStore((s) => primaryRoot(s.roots)?.path ?? null);
  const filesVersion = useWorkspaceStore((s) => s.filesVersion);
  const working = useSessionStore((s) => Boolean(s.runningTurns[sessionId]));
  const { list, looking, error, results, problems, run, look, start, stop } = useTestListStore();
  const [search, setSearch] = useState("");
  const [onlyFailed, setOnlyFailed] = useState(false);
  /** What the user opened or closed. The others are open when something failed. */
  const [toggled, setToggled] = useState<Readonly<Record<string, boolean>>>({});
  const usable = folder !== null && !remote;

  useEffect(() => {
    // After a turn of the agent and after saving a file here there can be others.
    if (usable && !working) void look();
  }, [usable, folder, filesVersion, working, look]);

  const counts = useMemo(() => {
    const counts = { passed: 0, failed: 0, skipped: 0, notRun: 0, brokenFiles: 0, all: 0 };
    for (const group of list?.groups ?? []) {
      for (const file of group.files) {
        const report = results[fileKey(group.id, file.path)];
        if (report?.failure) counts.brokenFiles += 1;
        counts.all += file.tests.length;
        for (const test of file.tests) {
          const outcome = report?.tests[test.id]?.outcome;
          if (outcome) counts[outcome] += 1;
        }
      }
    }
    return counts;
  }, [list, results]);
  const anyFailed = counts.failed + counts.brokenFiles > 0;
  const hasResults = counts.passed + counts.failed + counts.skipped + counts.notRun + counts.brokenFiles > 0;
  const showsOnlyFailed = onlyFailed && anyFailed;

  const shown = useMemo(() => {
    const wanted = search.trim().toLowerCase();
    return (list?.groups ?? []).map((group) => ({
      group,
      files: group.files.flatMap((file) => {
        const report = results[fileKey(group.id, file.path)];
        if (showsOnlyFailed && stateOfFile(file, report) !== "failed") return [];
        const inPath = file.path.toLowerCase().includes(wanted);
        const tests = file.tests.filter((test) =>
          (inPath || nameOf(test).toLowerCase().includes(wanted))
          && (!showsOnlyFailed || report?.tests[test.id]?.outcome === "failed"));
        return tests.length > 0 || inPath ? [{ file, tests, inPath }] : [];
      }),
    })).filter(({ files }) => files.length > 0);
  }, [list, results, search, showsOnlyFailed]);
  const opensFound = search.trim() !== ""
    && shown.reduce((sum, { files }) => sum + files.reduce((inner, { tests }) => inner + tests.length, 0), 0) <= MOST_OPENED;

  const failedTargets = (): RunTarget[] => (list?.groups ?? []).flatMap((group) => {
    const chosen = group.files.flatMap((file) => {
      const report = results[fileKey(group.id, file.path)];
      if (report?.failure) return [{ path: file.path }];
      const tests = file.tests.filter((test) => report?.tests[test.id]?.outcome === "failed").map((test) => test.id);
      return tests.length > 0 ? [{ path: file.path, tests }] : [];
    });
    return chosen.length > 0 ? [{ group: group.id, chosen }] : [];
  });

  const busy = run !== null;
  const isRunning = (group: string, path: string) => (test?: TestCase) => {
    const target = run?.targets.find((candidate) => candidate.group === group);
    if (!target) return false;
    if (!target.chosen) return true;
    const chosen = target.chosen.find((candidate) => candidate.path === path);
    if (!chosen) return false;
    return !chosen.tests || !test || chosen.tests.includes(test.id);
  };

  const summary = run
    ? [t(run.stopping ? "TestsPanel.stopping" : "TestsPanel.runningNow")]
    : hasResults
      ? [
          counts.failed > 0 && t("TestsPanel.countFailed", { count: counts.failed }),
          counts.brokenFiles > 0 && t("TestsPanel.countBroken", { count: counts.brokenFiles }),
          t("TestsPanel.countPassed", { count: counts.passed }),
          counts.skipped > 0 && t("TestsPanel.countSkipped", { count: counts.skipped }),
          counts.notRun > 0 && t("TestsPanel.countNotRun", { count: counts.notRun }),
        ].filter((part) => part !== false)
      : list ? [t("TestsPanel.countAll", { count: counts.all })] : [];

  return (
    <aside className="flex h-full min-h-0 w-full flex-col bg-surface">
      <div className="flex h-11 shrink-0 items-center gap-1 border-b border-border px-3">
        <input
          type="search"
          value={search}
          onChange={(event) => setSearch(event.target.value)}
          placeholder={t("TestsPanel.search")}
          aria-label={t("TestsPanel.search")}
          className="min-w-0 flex-1 rounded-md border border-border bg-background px-2 py-1 text-xs text-foreground placeholder:text-faint focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-accent"
        />
        {run ? (
          <IconButton size="sm" disabled={run.stopping} onClick={stop} aria-label={t("TestsPanel.stop")} title={t("TestsPanel.stop")}>
            <Square size={14} />
          </IconButton>
        ) : (
          <IconButton
            size="sm"
            disabled={!usable || !list?.groups.length}
            onClick={() => void start((list?.groups ?? []).map((group) => ({ group: group.id, chosen: null })))}
            aria-label={t("TestsPanel.runAll")}
            title={t("TestsPanel.runAll")}
          >
            <Play size={14} />
          </IconButton>
        )}
        <IconButton size="sm" disabled={busy || !anyFailed} onClick={() => void start(failedTargets())} aria-label={t("TestsPanel.runFailed")} title={t("TestsPanel.runFailed")}>
          <ListRestart size={14} />
        </IconButton>
        <IconButton size="sm" disabled={!usable || looking || busy} onClick={() => void look()} aria-label={t("TestsPanel.refresh")} title={t("TestsPanel.refresh")}>
          <RefreshCw size={14} className={looking ? "animate-spin" : ""} />
        </IconButton>
        <IconButton size="sm" onClick={onClose} aria-label={t("App.closeRightTab")} title={t("App.closeRightTab")}>
          <X size={16} />
        </IconButton>
      </div>

      {usable && (
        <div className="flex min-h-8 shrink-0 items-center gap-2 border-b border-border px-3 py-1 text-xs text-muted">
          <span role="status" className="min-w-0 flex-1">
            {summary.map((part, index) => (
              <Fragment key={index}>{index > 0 && " · "}<span className="inline-block">{part}</span></Fragment>
            ))}
          </span>
          {anyFailed && (
            <label className="flex shrink-0 cursor-pointer items-center gap-1.5">
              <input type="checkbox" checked={onlyFailed} onChange={(event) => setOnlyFailed(event.target.checked)} className="accent-accent" />
              {t("TestsPanel.onlyFailed")}
            </label>
          )}
        </div>
      )}
      {usable && error && <p role="alert" className="shrink-0 px-3 pt-2 text-xs text-danger">{shownError(error)}</p>}

      <div className="min-h-0 flex-1 overflow-y-auto px-1 py-2">
        {remote && <Notice>{t("TestsPanel.notElsewhere")}</Notice>}
        {!remote && !folder && <Notice>{t("FileTree.noWorkspaceOpen")}</Notice>}
        {usable && !list && looking && <Notice>{t("TestsPanel.looking")}</Notice>}
        {usable && list?.groups.length === 0 && (
          <Notice>{t("TestsPanel.none", { tools: Object.values(TOOL_NAMES).join(", ") })}</Notice>
        )}
        {usable && list && list.groups.length > 0 && shown.length === 0 && <Notice>{t("TestsPanel.noneFound")}</Notice>}
        {usable && shown.map(({ group, files }) => {
          const label = group.folder ? `${TOOL_NAMES[group.tool]} · ${group.folder}` : TOOL_NAMES[group.tool];
          const problem = problems[group.id];
          return (
            <section key={group.id} aria-label={label} className="mb-3">
              <div className={`${ROW} pl-2`}>
                <h3 className="min-w-0 flex-1 truncate py-1 text-xs font-semibold text-muted" title={label}>{label}</h3>
                <RunButton name={label} disabled={busy} onRun={() => void start([{ group: group.id, chosen: null }])} />
              </div>
              {problem && !isRunning(group.id, "")() && <Problem group={group} problem={problem} />}
              <ul>
                {files.map(({ file, tests, inPath }) => {
                  const key = fileKey(group.id, file.path);
                  const report = results[key];
                  const open = toggled[key] ?? (stateOfFile(file, report) === "failed" || (opensFound && !inPath));
                  return (
                    <FileRows
                      key={key}
                      group={group}
                      file={file}
                      tests={tests}
                      open={open}
                      onToggle={() => setToggled((before) => ({ ...before, [key]: !open }))}
                      report={report}
                      isRunning={isRunning(group.id, file.path)}
                      busy={busy}
                      onRun={(ids) => void start([{ group: group.id, chosen: [ids ? { path: file.path, tests: ids } : { path: file.path }] }])}
                    />
                  );
                })}
              </ul>
            </section>
          );
        })}
        {usable && list?.cut && <Notice>{t("TestsPanel.cut")}</Notice>}
      </div>
    </aside>
  );
}
