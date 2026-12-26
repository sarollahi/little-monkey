import type { ChatSession } from "../store/sessionStore";
import type { NewPullRequest } from "../store/pullRequestStore";

/** Tools that leave files changed. A shell command may, or may not. */
const EDITING = new Set(["write_file", "edit_file"]);

/**
 * Whether to offer a pull request. On a branch of its own always. On the main
 * branch only if this chat changed files: many people commit there directly,
 * and nobody wants a bar about that in every chat.
 */
export function offersPullRequest(work: NewPullRequest, session: Pick<ChatSession, "messages"> | undefined): boolean {
  return work.branch !== work.base
    || Boolean(session?.messages.some((message) => message.tool_calls?.some((call) => EDITING.has(call.function.name))));
}

/** Title and description to start from. */
export function suggestText(work: NewPullRequest, chatTitle: string | null): { title: string; body: string } {
  const [first] = work.commits;
  if (work.commits.length === 1) return { title: first.subject, body: work.template ?? first.body };
  return {
    title: chatTitle ?? first?.subject ?? "",
    body: work.template ?? work.commits.map(({ subject }) => `- ${subject}`).join("\n"),
  };
}

/** A branch name made of a title: `Lägg till summor!` becomes `lagg-till-summor`. */
export function branchName(title: string): string {
  const words = title
    .normalize("NFKD")
    .replace(/\p{Mark}/gu, "")
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter(Boolean);
  let name = "";
  for (const word of words) {
    if (name && name.length + word.length >= 50) break;
    name += (name && "-") + word.slice(0, 50);
  }
  return name || "changes";
}
