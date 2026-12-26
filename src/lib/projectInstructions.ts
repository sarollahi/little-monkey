import { useSessionStore } from "../store/sessionStore";
import { sendFirst } from "./messageQueue";

/** What the agent is asked for. `MONKEY.md` wins over `AGENTS.md` in the same
 * folder, so a new one next to it would silence what is already there. */
export function draftRequest(file: string): string {
  const agents = file.replace(/MONKEY\.md$/, "AGENTS.md");
  return `Write the instructions file for this project: \`${file}\`. Every chat in this folder starts with it, so it should hold what an agent has to know to work here and can't see at a glance.

First look around: the README, build files and scripts, the CI configuration, the main folders, and instructions for other tools, such as CLAUDE.md, .cursorrules or .github/copilot-instructions.md. Only read; don't install, build or run anything.

Which file:
- If \`${file}\` exists, improve it. Keep what is still true and what somebody clearly wrote on purpose.
- If only \`${agents}\` exists, improve that one and don't create \`${file}\`, because \`${agents}\` would no longer be read.
- Otherwise create \`${file}\`.

What belongs in it:
- the commands to set up, build, check and test, and how to run a single test
- how the main parts fit together, where that takes more than one file to understand
- rules and traps of this project that differ from what is usual

Write only what you found in the files, and leave out what you would have to guess, general advice, and lists of files. Stay under 100 lines, in the language of the project's own documentation.

Then tell me in a few sentences what is in it and what I should check.`;
}

/** Has the agent write a project's instructions, in the given chat or a new one. */
export function draftProjectInstructions(file = "MONKEY.md", sessionId?: string): void {
  if (sessionId === undefined) useSessionStore.getState().newSession();
  sendFirst(sessionId ?? useSessionStore.getState().activeSessionId, draftRequest(file));
}
