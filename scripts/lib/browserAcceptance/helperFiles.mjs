/** How the app's programs ask each other, in files: see helper_requests.rs. */
import { randomUUID } from "node:crypto";
import { readFileSync, renameSync, writeFileSync } from "node:fs";

export const REQUEST = ".request.json";
export const ANSWER = ".answer.json";

/** At once or not at all, so that nobody reads half of it. */
export function write(path, content) {
  const draft = `${path}.${randomUUID()}.tmp`;
  writeFileSync(draft, content, { mode: 0o600 });
  renameSync(draft, path);
}

/** The JSON in a file, or null while there is none. */
export function read(path) {
  try {
    return JSON.parse(readFileSync(path, "utf8"));
  } catch {
    return null;
  }
}
