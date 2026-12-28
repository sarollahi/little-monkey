/**
 * Keeps the keyboard inside a modal window, for every one of them.
 *
 * `aria-modal="true"` tells a screen reader that nothing outside the window can
 * be used. It moves nothing: without this, Tab went on through the app behind
 * the window, and a window that asks for an approval opened without the
 * keyboard ever reaching it. One place does it for all windows, so a new one
 * cannot forget to.
 *
 * What a window does itself comes first: a field that it focuses keeps the
 * focus, and a key that it handled is left alone.
 */

const MODAL = '[aria-modal="true"]';

const FOCUSABLE = [
  "a[href]",
  "button:not(:disabled)",
  'input:not([type="hidden"]):not(:disabled)',
  "select:not(:disabled)",
  "textarea:not(:disabled)",
  "summary",
  '[contenteditable="true"]',
  "[tabindex]",
].join(",");

/** How many earlier places to remember, for windows opened from windows. */
const REMEMBERED = 12;

/** The content of a closed `<details>` has a size and still cannot be reached. */
function isShown(element: Element): boolean {
  if (typeof element.checkVisibility === "function") return element.checkVisibility({ visibilityProperty: true });
  return element.getClientRects().length > 0;
}

/** A menu that a window opened may stand outside of it in the document. */
function isInMenu(element: Element): boolean {
  return element.closest('[role="menu"], [role="listbox"]') !== null;
}

function shownModals(doc: Document): HTMLElement[] {
  return Array.from(doc.querySelectorAll<HTMLElement>(MODAL)).filter(isShown);
}

/** The window on top. Several can be open: an approval lies over the settings. */
function topModal(doc: Document): HTMLElement | null {
  const modals = shownModals(doc);
  if (modals.length < 2 || typeof doc.elementFromPoint !== "function") {
    return modals[modals.length - 1] ?? null;
  }
  const onTop = modals.filter((modal) => {
    const box = modal.getBoundingClientRect();
    const hit = doc.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
    return hit?.closest(MODAL) === modal;
  });
  return onTop[onTop.length - 1] ?? modals[modals.length - 1];
}

function focusables(modal: HTMLElement): HTMLElement[] {
  return Array.from(modal.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
    (element) => element.tabIndex >= 0 && isShown(element),
  );
}

/** Starts it for one document; the result stops it again. */
export function installModalFocus(doc: Document = document): () => void {
  const view = doc.defaultView;
  if (!view) return () => {};
  const recent: HTMLElement[] = [];
  const returnTo = new Map<HTMLElement, HTMLElement | null>();
  let frame = 0;
  /** Which way the browser is moving the focus by itself right now. */
  let moving: "forward" | "back" | null = null;

  const onFocusIn = (event: FocusEvent) => {
    if (!(event.target instanceof view.HTMLElement)) return;
    const target = event.target as HTMLElement;
    const modal = moving ? topModal(doc) : null;
    // The browser knows stops that are not in the list, such as a box that
    // scrolls. Should one of them lead out of the window, this brings it back.
    if (modal && !modal.contains(target) && !isInMenu(target)) {
      const stops = focusables(modal);
      const stop = moving === "back" ? stops[stops.length - 1] : stops[0];
      moving = null;
      (stop ?? modal).focus();
      return;
    }
    recent.push(target);
    if (recent.length > REMEMBERED) recent.shift();
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== "Tab" || event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
    const modal = topModal(doc);
    if (!modal) return;
    const active = doc.activeElement;
    if (active && !modal.contains(active) && isInMenu(active)) return;
    const stops = focusables(modal);
    if (stops.length === 0) {
      event.preventDefault();
      modal.focus({ preventScroll: true });
      return;
    }
    const first = stops[0];
    const last = stops[stops.length - 1];
    const isOutside = !active || active === modal || !modal.contains(active);
    if (event.shiftKey && (isOutside || active === first)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && (isOutside || active === last)) {
      event.preventDefault();
      first.focus();
    } else {
      moving = event.shiftKey ? "back" : "forward";
      view.setTimeout(() => {
        moving = null;
      });
    }
  };

  const update = () => {
    frame = 0;
    for (const [modal, origin] of returnTo) {
      if (modal.isConnected && isShown(modal)) continue;
      returnTo.delete(modal);
      const isLost = !doc.activeElement || doc.activeElement === doc.body;
      if (isLost && origin?.isConnected) origin.focus({ preventScroll: true });
    }
    for (const modal of shownModals(doc)) {
      if (returnTo.has(modal)) continue;
      let origin: HTMLElement | null = null;
      for (const element of recent) if (!modal.contains(element)) origin = element;
      returnTo.set(modal, origin);
      if (modal.contains(doc.activeElement) || topModal(doc) !== modal) continue;
      // The window itself and not its first button: a key that was meant for
      // what is behind it must not answer a question nobody has read.
      if (!modal.hasAttribute("tabindex")) modal.setAttribute("tabindex", "-1");
      modal.focus({ preventScroll: true });
    }
  };

  // After a frame, so that a window's own choice of a field comes first.
  const observer = new view.MutationObserver(() => {
    if (!frame) frame = view.requestAnimationFrame(update);
  });
  observer.observe(doc.documentElement, { childList: true, subtree: true });
  doc.addEventListener("focusin", onFocusIn);
  view.addEventListener("keydown", onKeyDown);
  return () => {
    observer.disconnect();
    if (frame) view.cancelAnimationFrame(frame);
    doc.removeEventListener("focusin", onFocusIn);
    view.removeEventListener("keydown", onKeyDown);
  };
}
