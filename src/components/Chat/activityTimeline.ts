import type { ToolCall } from "../../lib/llamaClient";
import type { TurnStep } from "../../lib/turnSteps";
import { unwrapUntrustedContent } from "../../lib/untrustedContent";
import { parseProgrammaticExecutionResult } from "../../lib/programmaticExecution";
import { translate } from "../../lib/i18n";
import { useLocaleStore } from "../../store/localeStore";

/** A concrete, transcript-backed tool invocation rendered in an activity row. */
export interface ActivityCall {
  id: string;
  name: string;
  args: string;
  result?: string;
  /** Known from the runner's record, which leaves out commands and output. */
  recorded?: true;
}

/** The calls of a turn that ran in the resident runner. */
export function recordedCalls(steps: readonly TurnStep[]): ActivityCall[] {
  return steps.map(({ id, name, args, outcome }) => ({
    id,
    name,
    args,
    result: outcome === undefined || outcome === "succeeded" ? outcome : JSON.stringify({ error: outcome }),
    recorded: true,
  }));
}

/** At most two entries are produced for one assistant round: the round's
 * normal activity and its delegated tasks. Their position is determined by
 * whichever kind appeared first, while calls within each entry retain their
 * original order. */
export type AssistantRoundEntry =
  | { kind: "activity"; calls: ActivityCall[] }
  | { kind: "tasks"; calls: ActivityCall[] }
  | { kind: "workflows"; calls: ActivityCall[] };

export function groupAssistantRound(
  toolCalls: ToolCall[],
  resultByCallId: ReadonlyMap<string, string>,
): AssistantRoundEntry[] {
  const activityCalls = toolCalls.filter((call) => call.function.name !== "task" && call.function.name !== "workflow");
  const taskCalls = toolCalls.filter((call) => call.function.name === "task");
  const workflowCalls = toolCalls.filter((call) => call.function.name === "workflow");
  const entries: AssistantRoundEntry[] = [];
  let emittedActivity = false;
  let emittedTasks = false;
  let emittedWorkflows = false;

  const toActivityCall = (call: ToolCall): ActivityCall => ({
    id: call.id,
    name: call.function.name,
    args: call.function.arguments,
    result: resultByCallId.get(call.id),
  });

  for (const call of toolCalls) {
    if (call.function.name === "task") {
      if (!emittedTasks) {
        emittedTasks = true;
        entries.push({ kind: "tasks", calls: taskCalls.map(toActivityCall) });
      }
    } else if (call.function.name === "workflow") {
      if (!emittedWorkflows) {
        emittedWorkflows = true;
        entries.push({ kind: "workflows", calls: workflowCalls.map(toActivityCall) });
      }
    } else if (!emittedActivity) {
      emittedActivity = true;
      entries.push({ kind: "activity", calls: activityCalls.map(toActivityCall) });
    }
  }

  return entries;
}

export function resultLooksLikeError(raw: string): boolean {
  try {
    const parsed: unknown = JSON.parse(unwrapUntrustedContent(raw));
    const program = parseProgrammaticExecutionResult(unwrapUntrustedContent(raw));
    if (program) return program.status !== "succeeded";
    return typeof parsed === "object" && parsed !== null && "error" in parsed;
  } catch {
    return false;
  }
}

type SummaryKind =
  | "read-file"
  | "edit-file"
  | "attempted-file-edit"
  | "proposed-file-edit"
  | "run-command"
  | "list-folder"
  | "search-files"
  | "search-web"
  | "read-web"
  | "search-docs"
  | "search-chats"
  | "check-app"
  | "cancel-run"
  | "change-chat"
  | "look-at-tests"
  | "run-tests"
  | "search-accounts"
  | "read-account"
  | "read-calendar"
  | "save-memory"
  | "load-skill"
  | "read-skill-file"
  | "generate-image"
  | "prepare-plan"
  | "run-program"
  | `tool:${string}`;

function summaryKind(call: ActivityCall): SummaryKind {
  const { name } = call;
  switch (name) {
    case "read_file":
      return "read-file";
    case "write_file":
    case "edit_file":
      if (call.result === undefined) return "proposed-file-edit";
      if (resultLooksLikeError(call.result)) return "attempted-file-edit";
      return "edit-file";
    case "run_shell":
      return "run-command";
    case "list_dir":
      return "list-folder";
    case "glob":
    case "grep":
      return "search-files";
    case "web_search":
      return "search-web";
    case "web_fetch":
      return "read-web";
    case "search_docs":
      return "search-docs";
    case "search_chats":
    case "read_chat":
      return "search-chats";
    case "list_runs":
    case "read_run":
    case "list_mcp_servers":
    case "wait_for_run":
    case "read_run_artifact":
      return "check-app";
    // Refused, failed or not needed any more, neither of them changed something.
    case "cancel_run":
      return call.result?.includes('"stop_requested":true') ? "cancel-run" : `tool:${name}`;
    case "change_chat":
      return call.result?.includes('"done":') ? "change-chat" : `tool:${name}`;
    case "list_tests":
    case "read_test_run":
      return "look-at-tests";
    case "run_tests":
      return "run-tests";
    case "search_accounts":
      return "search-accounts";
    case "read_account_item":
      return "read-account";
    case "read_calendar":
      return "read-calendar";
    case "remember":
      return "save-memory";
    case "skill":
      return "load-skill";
    case "read_skill_resource":
      return "read-skill-file";
    case "generate_image":
      return "generate-image";
    case "present_plan":
      return "prepare-plan";
    case "run_program":
      return "run-program";
    default:
      return `tool:${name}`;
  }
}

function humanizeToolName(name: string): string {
  if (name.startsWith("mcp__")) {
    const [, server = "MCP", ...toolParts] = name.split("__");
    const tool = toolParts.join(" ");
    return `${server.split("_").join(" ")} ${tool.split("_").join(" ")}`.trim();
  }
  return name.split("_").join(" ");
}

function formatSummaryRun(kind: SummaryKind, count: number): string {
  switch (kind) {
    case "read-file":
      return count === 1 ? translate("ActivityTimeline.readFile") : translate("ActivityTimeline.readFiles", { count });
    case "edit-file":
      return count === 1 ? translate("ActivityTimeline.editedFile") : translate("ActivityTimeline.editedFiles", { count });
    case "attempted-file-edit":
      return count === 1 ? translate("ActivityTimeline.attemptedFileEdit") : translate("ActivityTimeline.attemptedFileEdits", { count });
    case "proposed-file-edit":
      return count === 1 ? translate("ActivityTimeline.proposedFileEdit") : translate("ActivityTimeline.proposedFileEdits", { count });
    case "run-command":
      return count === 1 ? translate("ActivityTimeline.ranCommand") : translate("ActivityTimeline.ranCommands", { count });
    case "list-folder":
      return count === 1 ? translate("ActivityTimeline.listedFolder") : translate("ActivityTimeline.listedFolders", { count });
    case "search-files":
      return count === 1 ? translate("ActivityTimeline.searchedFiles") : translate("ActivityTimeline.searchedFilesTimes", { count });
    case "search-web":
      return count === 1 ? translate("ActivityTimeline.searchedWeb") : translate("ActivityTimeline.searchedWebTimes", { count });
    case "read-web":
      return count === 1 ? translate("ActivityTimeline.readWebPage") : translate("ActivityTimeline.readWebPages", { count });
    case "search-docs":
      return count === 1 ? translate("ActivityTimeline.searchedProjectDocs") : translate("ActivityTimeline.searchedProjectDocsTimes", { count });
    case "search-chats":
      return translate("ActivityTimeline.lookedIntoOlderChats");
    case "check-app":
      return translate("ActivityTimeline.checkedAppStatus");
    case "cancel-run":
      return translate("ActivityTimeline.askedRunStop");
    case "change-chat":
      return translate("ActivityTimeline.changedChat");
    case "look-at-tests":
      return translate("ActivityTimeline.lookedAtTests");
    case "run-tests":
      return translate("ActivityTimeline.ranTests");
    case "search-accounts":
      return translate("ActivityTimeline.searchedConnectedAccounts");
    case "read-calendar":
      return count === 1 ? translate("ActivityTimeline.readCalendar") : translate("ActivityTimeline.readCalendarTimes", { count });
    case "read-account":
      return count === 1 ? translate("ActivityTimeline.readAccount") : translate("ActivityTimeline.readThingsAccounts", { count });
    case "save-memory":
      return count === 1 ? translate("ActivityTimeline.savedMemory") : translate("ActivityTimeline.savedMemories", { count });
    case "load-skill":
      return count === 1 ? translate("ActivityTimeline.loadedSkill") : translate("ActivityTimeline.loadedSkills", { count });
    case "read-skill-file":
      return count === 1 ? translate("ActivityTimeline.readSkillFile") : translate("ActivityTimeline.readSkillFiles", { count });
    case "generate-image":
      return count === 1 ? translate("ActivityTimeline.generatedImage") : translate("ActivityTimeline.generatedImages", { count });
    case "prepare-plan":
      return count === 1 ? translate("ActivityTimeline.preparedPlan") : translate("ActivityTimeline.preparedPlans", { count });
    case "run-program":
      return count === 1 ? translate("ActivityTimeline.ranProgram") : translate("ActivityTimeline.ranPrograms", { count });
    default: {
      const name = humanizeToolName(kind.slice("tool:".length));
      return count === 1 ? translate("ActivityTimeline.used", { name }) : translate("ActivityTimeline.usedTimes", { name, count });
    }
  }
}

/** Verbs for the actions that name their file instead of counting files. */
const FILE_VERB_KEYS: Partial<Record<SummaryKind, string>> = {
  "read-file": "ActivityTimeline.verbRead",
  "edit-file": "ActivityTimeline.verbEdited",
  "attempted-file-edit": "ActivityTimeline.verbTriedToEdit",
  "proposed-file-edit": "ActivityTimeline.verbProposedEdits",
};

/** Languages whose phrases may start with a noun or a file name, so the first
 * letter stays as it is written. The others start with a verb. */
const KEEPS_FIRST_LETTER = /^(?:de|hi|ja|ko)/;

/** How many named files a summary will list before it falls back to counts —
 * past this the line is longer than the row can show anyway. */
const MAX_NAMED_FILES = 3;

function fileName(call: ActivityCall): string {
  const path = stringArg(parseArgs(call.args), "path");
  return path.split(/[\\/]/).pop() ?? "";
}

function joinVerbs(verbs: string[]): string {
  if (verbs.length < 2) return verbs[0] ?? "";
  return translate("ActivityTimeline.and", { verbs: verbs.slice(0, -1).join(", "), verbs2: verbs[verbs.length - 1] });
}

type SummaryRun =
  | { key: string; file: string; verbs: string[] }
  | { key: string; kind: SummaryKind; count: number };

function sentence(phrases: string[]): string {
  if (KEEPS_FIRST_LETTER.test(useLocaleStore.getState().locale)) return phrases.join(", ");
  return phrases
    .map((phrase, index) => (index === 0
      ? `${phrase.charAt(0).toUpperCase()}${phrase.slice(1)}`
      : `${phrase.charAt(0).toLowerCase()}${phrase.slice(1)}`))
    .join(", ");
}

/** Folds a round into "edited and read process_table.rs, ran 3 commands":
 * calls on the same file collapse into one named phrase however far apart
 * they were, other actions collapse into counts, and groups appear in order
 * of first occurrence. */
export function summarizeActivity(calls: ActivityCall[]): string {
  if (calls.length === 0) return translate("ActivityTimeline.workedTask");

  const runs: SummaryRun[] = [];
  const runByKey = new Map<string, SummaryRun>();
  const namedFiles = new Set<string>();

  for (const call of calls) {
    const kind = summaryKind(call);
    const verbKey = FILE_VERB_KEYS[kind];
    const verb = verbKey ? translate(verbKey) : "";
    const file = verb ? fileName(call) : "";
    const named = verb && file ? { verb, file } : null;
    const key = named ? `file:${named.file}` : `kind:${kind}`;
    if (named) namedFiles.add(named.file);

    const existing = runByKey.get(key);
    if (!existing) {
      const run: SummaryRun = named
        ? { key, file: named.file, verbs: [named.verb] }
        : { key, kind, count: 1 };
      runByKey.set(key, run);
      runs.push(run);
    } else if ("file" in existing) {
      if (named && !existing.verbs.includes(named.verb)) existing.verbs.push(named.verb);
    } else {
      existing.count += 1;
    }
  }

  if (namedFiles.size > MAX_NAMED_FILES) return summarizeByCount(calls);

  return sentence(runs.map((run) => (
    "file" in run
      ? translate("ActivityTimeline.verbsFile", { verbs: joinVerbs(run.verbs), file: run.file })
      : formatSummaryRun(run.kind, run.count)
  )));
}

/** Count-only fallback for rounds touching too many files to name. Adjacent
 * calls sharing an action fold together, so the order of work still shows. */
function summarizeByCount(calls: ActivityCall[]): string {
  const runs: Array<{ kind: SummaryKind; count: number }> = [];
  for (const call of calls) {
    const kind = summaryKind(call);
    const previous = runs[runs.length - 1];
    if (previous?.kind === kind) previous.count += 1;
    else runs.push({ kind, count: 1 });
  }
  return sentence(runs.map(({ kind, count }) => formatSummaryRun(kind, count)));
}

export type ActivityProgressStatus = "running" | "failed" | "completed";

export interface ActivityProgress {
  status: ActivityProgressStatus;
  label: string;
  pendingCount: number;
  failedCount: number;
  completedCount: number;
}

export function activityProgress(calls: ActivityCall[]): ActivityProgress {
  let pendingCount = 0;
  let failedCount = 0;
  let completedCount = 0;

  for (const call of calls) {
    if (call.result === undefined) pendingCount += 1;
    else if (resultLooksLikeError(call.result)) failedCount += 1;
    else completedCount += 1;
  }

  if (pendingCount > 0) {
    return {
      status: "running",
      label: failedCount > 0 ? translate("ActivityTimeline.runningFailed", { failedCount }) : translate("ActivityTimeline.running"),
      pendingCount,
      failedCount,
      completedCount,
    };
  }
  if (failedCount > 0) {
    return {
      status: "failed",
      label: failedCount === 1 ? translate("ActivityTimeline.failed") : translate("ActivityTimeline.failed2", { failedCount }),
      pendingCount,
      failedCount,
      completedCount,
    };
  }
  return {
    status: "completed",
    label: translate("ActivityTimeline.completed"),
    pendingCount,
    failedCount,
    completedCount,
  };
}

function parseArgs(raw: string): Record<string, unknown> {
  try {
    const parsed: unknown = JSON.parse(raw || "{}");
    return parsed && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : {};
  } catch {
    return {};
  }
}

function stringArg(args: Record<string, unknown>, key: string): string {
  const value = args[key];
  return typeof value === "string" ? value : "";
}

export interface CappedActivityText {
  text: string;
  truncated: boolean;
}

export function capActivityText(
  raw: string,
  maxChars = 4_000,
  maxLines = 80,
): CappedActivityText {
  const normalized = raw.replace(/\r\n?/g, "\n");
  const lines = normalized.split("\n");
  let text = lines.slice(0, maxLines).join("\n");
  let truncated = lines.length > maxLines;
  if (text.length > maxChars) {
    text = text.slice(0, maxChars);
    truncated = true;
  }
  if (truncated) text = translate("ActivityTimeline.truncated", { text: text.replace(/\s+$/u, "") });
  return { text, truncated };
}

function compactSubject(raw: string): string {
  return capActivityText(raw, 480, 8).text;
}

/** Path, command, URL, query, or other primary target shown for a concrete
 * call. Large write/edit payloads are intentionally excluded here and are
 * rendered through the separately capped diff preview instead. */
export function activityCallSubject(call: ActivityCall): string {
  const args = parseArgs(call.args);
  const path = stringArg(args, "path");
  switch (call.name) {
    case "read_file":
    case "write_file":
    case "edit_file":
      return compactSubject(path || translate("ActivityTimeline.pathUnavailable"));
    case "list_dir":
      return compactSubject(path || translate("ActivityTimeline.workspaceRoot"));
    case "glob": {
      const pattern = stringArg(args, "pattern");
      return compactSubject(translate("ActivityTimeline.in", { pattern: pattern || translate("ActivityTimeline.files"), path: path || translate("ActivityTimeline.workspace") }));
    }
    case "grep": {
      const pattern = stringArg(args, "pattern");
      return compactSubject(translate("ActivityTimeline.in", { pattern: pattern || translate("ActivityTimeline.text"), path: path || translate("ActivityTimeline.workspace") }));
    }
    case "run_shell": {
      const command = stringArg(args, "command");
      const cwd = stringArg(args, "cwd");
      return compactSubject(cwd ? translate("ActivityTimeline.workingDirectory", { command: command || translate("ActivityTimeline.command"), cwd }) : command || translate("ActivityTimeline.commandUnavailable"));
    }
    case "web_fetch":
      return compactSubject(stringArg(args, "url") || translate("ActivityTimeline.urlUnavailable"));
    case "browser_panel":
    case "chrome_browser":
    case "ios_simulator":
      return compactSubject([stringArg(args, "action"), stringArg(args, "url") || args.element].filter(Boolean).join(" "));
    case "web_search":
    case "search_docs":
      return compactSubject(stringArg(args, "query") || translate("ActivityTimeline.queryUnavailable"));
    case "search_chats":
      return compactSubject(stringArg(args, "query") || translate("ActivityTimeline.latestChats"));
    case "search_accounts":
      return compactSubject(stringArg(args, "query") || translate("ActivityTimeline.latestChanges"));
    case "read_account_item":
      return compactSubject(stringArg(args, "account") || translate("ActivityTimeline.connectedAccount"));
    case "change_chat":
      return compactSubject([stringArg(args, "change"), stringArg(args, "title")].filter(Boolean).join(" "));
    case "read_calendar": {
      const days = [stringArg(args, "from"), stringArg(args, "to")].filter(Boolean).join(" to ");
      return compactSubject(stringArg(args, "query") || days || translate("ActivityTimeline.nextSevenDays"));
    }
    case "read_chat": {
      const from = Number(args.from_message) || 0;
      return from ? translate("ActivityTimeline.message", { from }) : translate("ActivityTimeline.beginning");
    }
    case "remember":
      return compactSubject(stringArg(args, "text") || translate("ActivityTimeline.memoryTextUnavailable"));
    case "skill":
      return compactSubject(`/${stringArg(args, "command") || "skill"}`);
    case "read_skill_resource": {
      const command = stringArg(args, "command");
      return compactSubject([command ? `/${command}` : "", path].filter(Boolean).join(" · ") || translate("ActivityTimeline.skillFileUnavailable"));
    }
    case "generate_image":
      return compactSubject(
        stringArg(args, "filename")
          || path
          || stringArg(args, "prompt")
          || translate("ActivityTimeline.imageOutput"),
      );
    case "run_program":
      return translate("ActivityTimeline.boundedToolProgram");
    case "list_tests":
      return compactSubject(stringArg(args, "query") || path || translate("ActivityTimeline.allTests"));
    case "run_tests": {
      const ids = Array.isArray(args.ids) ? args.ids : [];
      return ids.includes("all")
        ? translate("ActivityTimeline.allTests")
        : translate("ActivityTimeline.chosenTests", { count: ids.length });
    }
    case "read_test_run":
      return compactSubject(stringArg(args, "run_id"));
    default: {
      for (const key of ["command", "path", "file", "filename", "url", "query", "model", "repo", "title"]) {
        const value = stringArg(args, key);
        if (value) return compactSubject(value);
      }
      return translate("ActivityTimeline.noPathCommandProvided");
    }
  }
}

export function activityCallLabel(name: string): string {
  switch (name) {
    case "read_file":
      return translate("ActivityTimeline.readFile2");
    case "write_file":
      return translate("ActivityTimeline.writeFile");
    case "edit_file":
      return translate("ActivityTimeline.editFile");
    case "list_dir":
      return translate("ActivityTimeline.listFolder");
    case "glob":
      return translate("ActivityTimeline.findFiles");
    case "grep":
      return translate("ActivityTimeline.searchFiles");
    case "run_shell":
      return translate("ActivityTimeline.runCommand");
    case "remember":
      return translate("ActivityTimeline.saveMemory");
    case "web_fetch":
      return translate("ActivityTimeline.readWebPage2");
    case "browser_panel":
      return translate("ActivityTimeline.useBrowserPanel");
    case "chrome_browser":
      return translate("ActivityTimeline.useChrome");
    case "ios_simulator":
      return translate("ActivityTimeline.useIosSimulator");
    case "web_search":
      return translate("ActivityTimeline.searchWeb");
    case "search_docs":
      return translate("ActivityTimeline.searchProjectDocs");
    case "search_chats":
      return translate("ActivityTimeline.searchOlderChats");
    case "read_chat":
      return translate("ActivityTimeline.readOlderChat");
    case "list_runs":
    case "read_run":
    case "list_mcp_servers":
      return translate("ActivityTimeline.checkAppStatus");
    case "wait_for_run":
      return translate("ActivityTimeline.waitForRun");
    case "read_run_artifact":
      return translate("ActivityTimeline.readRunArtifact");
    case "cancel_run":
      return translate("ActivityTimeline.stopRun");
    case "change_chat":
      return translate("ActivityTimeline.changeChat");
    case "list_tests":
    case "read_test_run":
      return translate("ActivityTimeline.lookAtTests");
    case "run_tests":
      return translate("ActivityTimeline.runTests");
    case "search_accounts":
      return translate("ActivityTimeline.searchConnectedAccounts");
    case "read_account_item":
      return translate("ActivityTimeline.readAccount2");
    case "read_calendar":
      return translate("ActivityTimeline.readCalendar2");
    case "skill":
      return translate("ActivityTimeline.loadSkill");
    case "read_skill_resource":
      return translate("ActivityTimeline.readSkillFile2");
    case "generate_image":
      return translate("ActivityTimeline.generateImage");
    case "present_plan":
      return translate("ActivityTimeline.preparePlan");
    case "run_program":
      return translate("ActivityTimeline.runProgram");
    default:
      return translate("ActivityTimeline.use", { name: humanizeToolName(name) });
  }
}

/** The one-line command a call is shown as inside an expanded step — a shell
 * call reads as the command itself (`$ …`), anything else as its human label
 * plus subject. */
export function activityCallCommandLine(call: ActivityCall): string {
  if (call.recorded && (call.name === "run_shell" || call.args === "{}")) return activityCallLabel(call.name);
  const subject = activityCallSubject(call);
  return call.name === "run_shell" ? `$ ${subject}` : `${activityCallLabel(call.name)} ${subject}`;
}

/** Plain text a step's copy button puts on the clipboard: the command line,
 * then whatever the call returned. */
export function activityCallCopyText(call: ActivityCall): string {
  const command = activityCallCommandLine(call);
  return call.result === undefined ? command : `${command}\n\n${formatActivityResult(call.result).text}`;
}

export interface ActivityDiff {
  kind: "edit" | "write";
  state: "applied" | "attempted" | "proposed";
  before?: CappedActivityText;
  after: CappedActivityText;
}

const DIFF_MAX_CHARS = 2_400;
const DIFF_MAX_LINES = 40;

/** Builds a bounded preview solely from the model-provided mutation args.
 * It never re-reads the workspace, so rendering old transcripts cannot touch
 * the filesystem or accidentally show unrelated current file content. */
export function activityCallDiff(call: ActivityCall): ActivityDiff | null {
  if (call.name !== "edit_file" && call.name !== "write_file") return null;
  const args = parseArgs(call.args);
  const state = call.result === undefined
    ? "proposed"
    : resultLooksLikeError(call.result)
      ? "attempted"
      : "applied";

  if (call.name === "write_file") {
    const content = args.content;
    if (typeof content !== "string") return null;
    return {
      kind: "write",
      state,
      after: capActivityText(content, DIFF_MAX_CHARS, DIFF_MAX_LINES),
    };
  }

  const replacements = editReplacements(args);
  if (replacements.length === 0) return null;
  return {
    kind: "edit",
    state,
    before: capActivityText(replacements.map((entry) => entry.before).join(REPLACEMENT_SEPARATOR), DIFF_MAX_CHARS, DIFF_MAX_LINES),
    after: capActivityText(replacements.map((entry) => entry.after).join(REPLACEMENT_SEPARATOR), DIFF_MAX_CHARS, DIFF_MAX_LINES),
  };
}

/** Marks the gap between one call's separate replacements in its preview. */
const REPLACEMENT_SEPARATOR = "\n⋯\n";

/** Every replacement an `edit_file` call asked for: its own, then each of its
 * `additional_edits`. Empty when the call has no usable first replacement. */
export function editReplacements(args: Record<string, unknown>): { before: string; after: string }[] {
  const further = Array.isArray(args.additional_edits) ? args.additional_edits : [];
  const replacements: { before: string; after: string }[] = [];
  for (const entry of [args, ...further]) {
    if (!entry || typeof entry !== "object") continue;
    const { old_string: before, new_string: after } = entry as Record<string, unknown>;
    if (typeof before === "string" && typeof after === "string") replacements.push({ before, after });
    else if (entry === args) return [];
  }
  return replacements;
}

export interface ActivityDiffStat {
  added: number;
  removed: number;
}

function countLines(text: string): number {
  if (text === "") return 0;
  return text.replace(/\n$/, "").split("\n").length;
}

/** Added/removed line counts for a round's applied mutations, read straight
 * from the call args (never the workspace) so old transcripts stay stable.
 * Failed and still-pending calls changed nothing, so they don't count. */
export function activityDiffStat(calls: ActivityCall[]): ActivityDiffStat {
  let added = 0;
  let removed = 0;
  for (const call of calls) {
    if (call.result === undefined || resultLooksLikeError(call.result)) continue;
    const args = parseArgs(call.args);
    if (call.name === "write_file") {
      added += countLines(stringArg(args, "content"));
    } else if (call.name === "edit_file") {
      for (const { before, after } of editReplacements(args)) {
        added += countLines(after);
        removed += countLines(before);
      }
    }
  }
  return { added, removed };
}

export function formatActivityResult(raw: string): CappedActivityText {
  let formatted = unwrapUntrustedContent(raw);
  try {
    formatted = JSON.stringify(JSON.parse(formatted), null, 2);
  } catch {
    // Plain-text output is already presentation-ready.
  }
  return capActivityText(formatted);
}

/** A generic operational status for the live footer. This reports only the
 * visible tool boundary and never fabricates or exposes model reasoning. */
export function liveActivityLabel(name: string): string {
  switch (name) {
    case "read_file":
    case "list_dir":
      return translate("ActivityTimeline.readingFiles");
    case "glob":
    case "grep":
      return translate("ActivityTimeline.searchingFiles");
    case "write_file":
    case "edit_file":
      return translate("ActivityTimeline.editingFiles");
    case "run_shell":
      return translate("ActivityTimeline.runningCommand");
    case "web_fetch":
      return translate("ActivityTimeline.readingWebPage");
    case "web_search":
      return translate("ActivityTimeline.searchingWeb");
    case "search_docs":
      return translate("ActivityTimeline.searchingProjectDocs");
    case "search_chats":
      return translate("ActivityTimeline.searchingOlderChats");
    case "read_chat":
      return translate("ActivityTimeline.readingOlderChat");
    case "list_runs":
    case "read_run":
    case "list_mcp_servers":
      return translate("ActivityTimeline.checkingAppStatus");
    case "wait_for_run":
      return translate("ActivityTimeline.waitingForRun");
    case "read_run_artifact":
      return translate("ActivityTimeline.readingRunArtifact");
    case "cancel_run":
      return translate("ActivityTimeline.stoppingRun");
    case "change_chat":
      return translate("ActivityTimeline.changingChat");
    case "list_tests":
    case "read_test_run":
      return translate("ActivityTimeline.lookingAtTests");
    case "run_tests":
      return translate("ActivityTimeline.runningTests");
    case "search_accounts":
      return translate("ActivityTimeline.searchingConnectedAccounts");
    case "read_account_item":
      return translate("ActivityTimeline.readingAccount");
    case "read_calendar":
      return translate("ActivityTimeline.readingCalendar");
    case "task":
      return translate("ActivityTimeline.runningSubagent");
    case "generate_image":
      return translate("ActivityTimeline.generatingImage");
    case "run_program":
      return translate("ActivityTimeline.runningBoundedProgram");
    case "load_model":
      return translate("ActivityTimeline.loadingModel");
    default:
      return translate("ActivityTimeline.using", { name: humanizeToolName(name) });
  }
}
