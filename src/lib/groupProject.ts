import type { ChatSession, SessionGroup } from "../store/sessionStore";

/** What the chats of a group share, which makes the group a project. */
export interface GroupProject {
  /** Part of the system prompt of every chat in the group. */
  instructions: string;
  /** The folder a chat started in the group opens. */
  workspacePath: string | null;
  /** Knowledge attached to a chat when it starts in the group or joins it. */
  stackIds: string[];
}

export const MAX_GROUP_INSTRUCTIONS = 20_000;

export const EMPTY_PROJECT: GroupProject = { instructions: "", workspacePath: null, stackIds: [] };

/** Reads a stored or edited project; `undefined` when there is nothing in it. */
export function asGroupProject(value: unknown): GroupProject | undefined {
  if (!value || typeof value !== "object") return undefined;
  const raw = value as Partial<Record<keyof GroupProject, unknown>>;
  const text = (part: unknown) => (typeof part === "string" ? part.trim() : "");
  const project: GroupProject = {
    instructions: text(raw.instructions).slice(0, MAX_GROUP_INSTRUCTIONS),
    workspacePath: text(raw.workspacePath) || null,
    stackIds: Array.isArray(raw.stackIds)
      ? [...new Set(raw.stackIds.filter((id): id is string => typeof id === "string" && id !== ""))]
      : [],
  };
  return project.instructions || project.workspacePath || project.stackIds.length > 0 ? project : undefined;
}

export interface GroupInstructions {
  group: string;
  instructions: string;
}

/** The instructions that apply to a chat through its group. */
export function groupInstructions(
  groups: readonly SessionGroup[],
  session: Pick<ChatSession, "groupId"> | null | undefined,
): GroupInstructions | null {
  const group = session?.groupId ? groups.find((each) => each.id === session.groupId) : undefined;
  return group?.project?.instructions ? { group: group.name, instructions: group.project.instructions } : null;
}

/** The section of the system prompt for them. */
export function groupInstructionsSection({ group, instructions }: GroupInstructions): string {
  return [
    `## Instructions for the chats in "${group}"`,
    "The user keeps this chat in a group and wrote these instructions for all chats in it.",
    instructions,
  ].join("\n");
}

/** A chat's knowledge after it joined a group: its own and the group's. */
export function withGroupKnowledge(stackIds: string[], group: SessionGroup | undefined): string[] {
  const added = group?.project?.stackIds.filter((id) => !stackIds.includes(id)) ?? [];
  return added.length > 0 ? [...stackIds, ...added] : stackIds;
}
