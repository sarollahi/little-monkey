import type { ChatMessage } from "./llamaClient";
import { translate } from "./i18n";
import "./i18n/settingsTexts";

export type BuiltInSlashCommandName =
  | "status"
  | "tools"
  | "skills"
  | "plugins"
  | "model"
  | "new"
  | "clear"
  | "compact"
  | "stop"
  | "usage"
  | "learn"
  | "btw"
  | "init"
  | "pm-plan";

export interface BuiltInSlashCommand {
  command: BuiltInSlashCommandName;
  name: string;
  description: string;
  usage: string;
}

export const BUILT_IN_SLASH_COMMANDS: readonly BuiltInSlashCommand[] = [
  { command: "status", get name() { return translate("SlashCommands.status"); }, get description() { return translate("SlashCommands.showActiveRuntimeWorkspaceConnections"); }, usage: "/status" },
  { command: "tools", get name() { return translate("SlashCommands.tools"); }, get description() { return translate("SlashCommands.listToolsCurrentlyAvailableModel"); }, usage: "/tools" },
  { command: "skills", get name() { return translate("SlashCommands.skills"); }, get description() { return translate("SlashCommands.listEnabledSkillsTheirInvocation"); }, usage: "/skills" },
  { command: "plugins", get name() { return translate("SlashCommands.plugins"); }, get description() { return translate("SlashCommands.listInstalledDeclarativePluginsHealth"); }, usage: "/plugins" },
  { command: "model", get name() { return translate("SlashCommands.model"); }, get description() { return translate("SlashCommands.showSwitchActiveModel"); }, usage: "/model [provider:model-or-name]" },
  { command: "new", get name() { return translate("SlashCommands.newChat"); }, get description() { return translate("SlashCommands.startFreshChatWithoutContacting"); }, usage: "/new" },
  { command: "clear", get name() { return translate("SlashCommands.clearChat"); }, get description() { return translate("SlashCommands.emptyChatKeepFolderSettings"); }, usage: "/clear" },
  { command: "compact", get name() { return translate("SlashCommands.compact"); }, get description() { return translate("SlashCommands.compactOlderCompleteTurnsNow"); }, usage: "/compact" },
  { command: "stop", get name() { return translate("SlashCommands.stop"); }, get description() { return translate("SlashCommands.cancelActiveTurn"); }, usage: "/stop" },
  { command: "usage", get name() { return translate("SlashCommands.usage"); }, get description() { return translate("SlashCommands.showRealTokenUsageReported"); }, usage: "/usage" },
  { command: "learn", get name() { return translate("SlashCommands.learnSkill"); }, get description() { return translate("SlashCommands.createQuarantinedSkillProposalReview"); }, usage: "/learn command | instructions" },
  { command: "btw", get name() { return translate("SlashCommands.sideQuestion"); }, get description() { return translate("SlashCommands.openSideChatPanelAsk"); }, usage: "/btw [question]" },
  { command: "init", get name() { return translate("SlashCommands.projectInstructions"); }, get description() { return translate("SlashCommands.haveAgentWriteImproveProjects"); }, usage: "/init" },
  { command: "pm-plan", get name() { return translate("SlashCommands.productPlan"); }, get description() { return translate("SlashCommands.draftScopedTestableProductPlan"); }, usage: "/pm-plan <product goal>" },
] as const;

const BUILT_IN_BY_NAME = new Map(BUILT_IN_SLASH_COMMANDS.map((entry) => [entry.command, entry]));

export interface ParsedBuiltInSlashCommand {
  definition: BuiltInSlashCommand;
  arguments: string;
}

/** Built-ins are deterministic and owner-local: only an exact first token is
 * consumed. Unknown slash text remains ordinary chat/skill input. */
export function parseBuiltInSlashCommand(text: string): ParsedBuiltInSlashCommand | null {
  const trimmed = text.trim();
  const match = /^\/([a-z0-9-]+)(?:\s+([\s\S]*))?$/.exec(trimmed);
  if (!match) return null;
  const definition = BUILT_IN_BY_NAME.get(match[1] as BuiltInSlashCommandName);
  if (!definition) return null;
  return { definition, arguments: (match[2] ?? "").trim() };
}

export const COMMAND_NOTICE_PREFIX = "[Command]";

export interface CommandNotice {
  command: BuiltInSlashCommandName;
  text: string;
  ok: boolean;
}

export function formatCommandNotice(notice: CommandNotice): string {
  return `${COMMAND_NOTICE_PREFIX}${JSON.stringify(notice)}`;
}

export function parseCommandNotice(message: ChatMessage): CommandNotice | null {
  if (message.role !== "system" || typeof message.content !== "string" || !message.content.startsWith(COMMAND_NOTICE_PREFIX)) {
    return null;
  }
  try {
    const candidate = JSON.parse(message.content.slice(COMMAND_NOTICE_PREFIX.length)) as Partial<CommandNotice>;
    if (
      typeof candidate.command !== "string" ||
      !BUILT_IN_BY_NAME.has(candidate.command as BuiltInSlashCommandName) ||
      typeof candidate.text !== "string" ||
      typeof candidate.ok !== "boolean"
    ) {
      return null;
    }
    return candidate as CommandNotice;
  } catch {
    return null;
  }
}

export function isCommandNotice(message: ChatMessage): boolean {
  return parseCommandNotice(message) !== null;
}

export const BTW_NOTICE_PREFIX = "[Btw]";

/** One `/btw` side-question exchange, persisted in the transcript for display
 * only. Every wire builder (agentLoop, compareRunner, crewRunner) strips these
 * with `isBtwNotice` before contacting a model — the whole point of `/btw` is
 * that the exchange never joins the conversation the model sees. */
export interface BtwNotice {
  question: string;
  answer: string;
  ok: boolean;
  /** False while the answer is still streaming in, so the renderer can show a
   * progress affordance that survives re-renders mid-stream. */
  done: boolean;
}

export function formatBtwNotice(notice: BtwNotice): string {
  return `${BTW_NOTICE_PREFIX}${JSON.stringify(notice)}`;
}

export function parseBtwNotice(message: ChatMessage): BtwNotice | null {
  if (message.role !== "system" || typeof message.content !== "string" || !message.content.startsWith(BTW_NOTICE_PREFIX)) {
    return null;
  }
  try {
    const candidate = JSON.parse(message.content.slice(BTW_NOTICE_PREFIX.length)) as Partial<BtwNotice>;
    if (
      typeof candidate.question !== "string" ||
      typeof candidate.answer !== "string" ||
      typeof candidate.ok !== "boolean" ||
      typeof candidate.done !== "boolean"
    ) {
      return null;
    }
    return candidate as BtwNotice;
  } catch {
    return null;
  }
}

export function isBtwNotice(message: ChatMessage): boolean {
  return parseBtwNotice(message) !== null;
}

export const SIDE_QUESTION_SYSTEM_PROMPT =
  "The user paused the conversation to ask a quick side question. Answer it directly and concisely, using the conversation so far as context where relevant. This exchange is shown to the user but will NOT be added to the conversation, so do not reference this answer in future turns and do not ask follow-up questions.";

/** The one-shot wire for a `/btw` call: a side-question system prompt, the
 * conversation so far (minus earlier side questions — they never accumulate),
 * and the question as the final user message. Pure so tests can pin it. */
export function buildSideQuestionWire(history: readonly ChatMessage[], question: string): ChatMessage[] {
  return [
    { role: "system", content: SIDE_QUESTION_SYSTEM_PROMPT },
    ...history.filter((message) => !isBtwNotice(message)),
    { role: "user", content: question },
  ];
}
