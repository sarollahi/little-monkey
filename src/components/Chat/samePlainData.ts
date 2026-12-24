/**
 * Whether two values hold the same plain data (objects and arrays compared by
 * content, everything else by identity). Values that are the same object are
 * not looked into, which is what keeps this cheap for a transcript: a chunk
 * replaces one message and leaves the others as they were.
 */
export function samePlainData(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) return false;
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  const left = a as Record<string, unknown>;
  const right = b as Record<string, unknown>;
  const keys = Object.keys(left);
  return (
    keys.length === Object.keys(right).length &&
    keys.every((key) => key in right && samePlainData(left[key], right[key]))
  );
}
