import type { ChatSession } from "../store/sessionStore";
import { extractArtifacts, type ArtifactBlock, type ArtifactKind, type ArtifactRef } from "./artifacts";
import type { ChatMessage } from "./llamaClient";

/** The newest version of one artifact, and the chat it was made in. */
export interface LibraryArtifact {
  key: string;
  sessionId: string;
  ref: ArtifactRef;
  kind: ArtifactKind;
  /** `null` when the code came without a heading or a page title. */
  title: string | null;
  content: string;
  /** How many versions the chat holds, this one included. */
  versions: number;
  /** When the answer that holds it was written. */
  at: number;
}

type Found = Omit<LibraryArtifact, "key" | "sessionId" | "at"> & { at: number | null };

/** A transcript is replaced, never changed in place, so its artifacts are
 * looked for once however often the list is built. */
const known = new WeakMap<ChatMessage[], Found[]>();

function artifactsIn(messages: ChatMessage[]): Found[] {
  const before = known.get(messages);
  if (before) return before;
  const untitled = new Set<string>();
  const blocks = extractArtifacts(messages, (n) => {
    const name = `\u0000${n}`;
    untitled.add(name);
    return name;
  });
  const byTitle = new Map<string, ArtifactBlock[]>();
  for (const block of blocks) byTitle.set(block.title, [...(byTitle.get(block.title) ?? []), block]);
  const found = [...byTitle.values()]
    .map((versions) => {
      const newest = versions[versions.length - 1];
      return {
        ref: newest.ref,
        kind: newest.kind,
        title: untitled.has(newest.title) ? null : newest.title,
        content: newest.content,
        versions: versions.length,
        at: messages[newest.ref.messageIndex]?.at ?? null,
      };
    })
    .filter((artifact) => artifact.content.trim() !== "")
    .reverse();
  known.set(messages, found);
  return found;
}

export function sessionArtifacts(session: Pick<ChatSession, "id" | "messages" | "updatedAt">): LibraryArtifact[] {
  return artifactsIn(session.messages).map((artifact) => ({
    ...artifact,
    key: `${session.id}:${artifact.ref.messageIndex}:${artifact.ref.blockIndex}`,
    sessionId: session.id,
    at: artifact.at ?? session.updatedAt,
  }));
}

/** Goes through all chats a little at a time, so that the window keeps
 * responding however much has been written in them. Returns how to stop. */
export function collectArtifacts(
  sessions: readonly ChatSession[],
  done: (artifacts: LibraryArtifact[]) => void,
  sliceMs = 8,
): () => void {
  const found: LibraryArtifact[] = [];
  let next = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const slice = () => {
    const end = performance.now() + sliceMs;
    do {
      if (next >= sessions.length) {
        done(found.sort((a, b) => b.at - a.at));
        return;
      }
      found.push(...sessionArtifacts(sessions[next]));
      next += 1;
    } while (performance.now() < end);
    timer = setTimeout(slice, 0);
  };
  timer = setTimeout(slice, 0);
  return () => clearTimeout(timer);
}
