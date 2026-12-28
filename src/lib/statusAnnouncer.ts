/**
 * Lets a screen reader say the status messages that appear on the screen.
 *
 * A live region is announced when its content changes. Most messages here are
 * drawn as `{notice && <p role="status">…</p>}`: the region arrives together
 * with its text, nothing in it has changed, and most screen readers stay
 * silent. So one region is there from the start, and every message that
 * arrives that way is repeated in it.
 *
 * `role="alert"` needs none of this: it is announced on arrival.
 */

const POLITE = '[role="status"], [aria-live="polite"]';
const LIVE = `${POLITE}, [role="alert"], [role="log"], [aria-live="assertive"]`;

/** Long enough for the region to count as changed when a message is repeated. */
const PAUSE_MS = 50;
/** Read by then; an old message must not be found when moving through the page. */
const KEEP_MS = 4_000;

function messageOf(element: Element): string {
  return (element.textContent ?? "").replace(/\s+/g, " ").trim();
}

/**
 * The message, when what was just added is a status region with text in it.
 *
 * Only the region itself: one that arrives inside a whole panel is part of what
 * was opened, and reading all of those out would bury the message.
 */
function arrivedMessage(node: Node): string {
  if (!(node instanceof Element) || !node.matches(POLITE)) return "";
  if (node.parentElement?.closest(LIVE) || node.closest('[aria-hidden="true"]')) return "";
  return messageOf(node);
}

/** Starts it for one document; the result stops it again. */
export function installStatusAnnouncer(doc: Document = document): () => void {
  const region = doc.createElement("div");
  region.setAttribute("aria-live", "polite");
  region.setAttribute("aria-atomic", "true");
  region.className = "sr-only";
  doc.body.append(region);

  let waiting: string[] = [];
  let speak: ReturnType<typeof setTimeout> | undefined;
  let clear: ReturnType<typeof setTimeout> | undefined;

  const observer = new MutationObserver((records) => {
    const messages = records
      .flatMap((record) => Array.from(record.addedNodes, arrivedMessage))
      .filter(Boolean);
    if (messages.length === 0) return;
    waiting.push(...messages);
    region.textContent = "";
    clearTimeout(speak);
    clearTimeout(clear);
    speak = setTimeout(() => {
      region.textContent = Array.from(new Set(waiting)).join(" ");
      waiting = [];
      clear = setTimeout(() => {
        region.textContent = "";
      }, KEEP_MS);
    }, PAUSE_MS);
  });
  observer.observe(doc.body, { childList: true, subtree: true });
  return () => {
    observer.disconnect();
    clearTimeout(speak);
    clearTimeout(clear);
    region.remove();
  };
}
