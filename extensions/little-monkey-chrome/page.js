/**
 * What runs inside a web page. Chrome copies each function into the page, so
 * none of them may use anything outside itself.
 */

/** The page as the agent sees it: its text, and what can be used, numbered. */
export function readPage(from = 0) {
  const TEXT = 12000;
  const ELEMENTS = 150;
  const visible = (element) => {
    const box = element.getBoundingClientRect();
    const style = getComputedStyle(element);
    return box.width > 0 && box.height > 0 && style.visibility !== "hidden" && style.display !== "none";
  };
  // Pages hide these behind a button of their own.
  const isFile = (element) => element.localName === "input" && element.type === "file";
  const tidy = (text) => (text || "").replace(/\s+/g, " ").trim().slice(0, 100);
  const name = (element) => tidy(element.getAttribute("aria-label")) || tidy(element.labels?.[0]?.innerText)
    || tidy(element.innerText) || tidy(element.placeholder) || tidy(element.title) || tidy(element.name)
    || tidy(element.querySelector("img[alt]")?.alt);
  for (const element of document.querySelectorAll("[data-little-monkey]")) element.removeAttribute("data-little-monkey");
  const usable = [...document.querySelectorAll(
    'a[href],button,input:not([type=hidden]),select,textarea,summary,[role=button],[role=link],[role=tab],[role=checkbox],[role=switch],[role=menuitem],[role=option],[contenteditable=""],[contenteditable=true]',
  )].filter((element) => visible(element) || isFile(element));
  const elements = usable.slice(0, ELEMENTS).map((element, index) => {
    element.setAttribute("data-little-monkey", index + 1);
    const tag = element.tagName.toLowerCase();
    const kind = element.getAttribute("role") || (tag === "input" ? element.type : tag === "a" ? "link" : tag);
    const entry = { element: index + 1, kind, name: name(element) };
    if (element.disabled) entry.disabled = true;
    if (isFile(element) && element.accept) entry.takes = tidy(element.accept);
    if (element.type === "checkbox" || element.type === "radio") entry.checked = element.checked;
    // Passwords, codes and cards stay between the user and the site.
    else if (element.type !== "password" && !/\bcc-|one-time-code/.test(element.autocomplete || "")
      && ["input", "select", "textarea"].includes(tag) && element.value) entry.value = tidy(element.value);
    return entry;
  });
  const text = (document.body?.innerText || "").replace(/\n{3,}/g, "\n\n").trim();
  const page = { url: location.href, title: document.title, text: text.slice(from, from + TEXT), elements };
  if (text.length > from + TEXT) page.text_goes_on_at = from + TEXT;
  if (usable.length > ELEMENTS) page.elements_not_listed = usable.length - ELEMENTS;
  return page;
}

/** Returns what is wrong, or an empty text. */
export function clickElement(number) {
  const element = document.querySelector(`[data-little-monkey="${number}"]`);
  if (!element) return `There is no element ${number} any more. Read the page again.`;
  if (element.disabled) return `Element ${number} is disabled.`;
  element.scrollIntoView({ block: "center" });
  element.focus?.();
  element.click();
  return "";
}

/** Returns what is wrong, or an empty text. */
export function typeText(number, text, submit) {
  const element = document.querySelector(`[data-little-monkey="${number}"]`);
  if (!element) return `There is no element ${number} any more. Read the page again.`;
  if (element.disabled || element.readOnly) return `Element ${number} cannot be changed.`;
  if (element.type === "password" || /\bcc-|one-time-code/.test(element.autocomplete || "")) {
    return `Element ${number} is for a password, a code or a payment card. Ask the user to fill it in.`;
  }
  element.scrollIntoView({ block: "center" });
  element.focus();
  if (element instanceof HTMLSelectElement) {
    const option = [...element.options].find((entry) => entry.text.trim() === text.trim() || entry.value === text);
    if (!option) return `Element ${number} has no option "${text}". It has: ${[...element.options].map((entry) => entry.text.trim()).join(", ")}`;
    element.value = option.value;
  } else if (element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement) {
    if (["checkbox", "radio", "file", "button", "submit"].includes(element.type)) return `Element ${number} does not take text.`;
    // Past the page's own setter, or a framework would not notice the change.
    const base = element instanceof HTMLInputElement ? HTMLInputElement : HTMLTextAreaElement;
    Object.getOwnPropertyDescriptor(base.prototype, "value").set.call(element, text);
  } else if (element.isContentEditable) {
    element.textContent = text;
  } else return `Element ${number} does not take text.`;
  element.dispatchEvent(new Event("input", { bubbles: true }));
  element.dispatchEvent(new Event("change", { bubbles: true }));
  if (submit) {
    const enter = { key: "Enter", code: "Enter", keyCode: 13, bubbles: true, cancelable: true };
    const go = element.dispatchEvent(new KeyboardEvent("keydown", enter));
    element.dispatchEvent(new KeyboardEvent("keyup", enter));
    if (go) element.form?.requestSubmit();
  }
  return "";
}

/**
 * Puts files, as `{ name, type, data }` with the data in base64, into a file
 * field, or drops them on an element that takes them. Returns what is wrong.
 */
export function putFiles(number, files, drops = true) {
  const element = document.querySelector(`[data-little-monkey="${number}"]`);
  if (!element) return `There is no element ${number} any more. Read the page again.`;
  const isFile = (one) => one?.localName === "input" && one.type === "file";
  const field = [element, element.control, element.querySelector('input[type="file"]')].find(isFile);
  if (field?.disabled) return `Element ${number} is disabled.`;
  if (field && !field.multiple && files.length > 1) return `Element ${number} takes only one file.`;
  const transfer = new DataTransfer();
  for (const { name, type, data } of files) {
    transfer.items.add(new File([Uint8Array.from(atob(data), (letter) => letter.charCodeAt(0))], name, { type }));
  }
  if (field) {
    field.files = transfer.files;
    field.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
    field.dispatchEvent(new Event("change", { bubbles: true, composed: true }));
    return "";
  }
  if (!drops) return "drop";
  element.scrollIntoView({ block: "center" });
  const box = element.getBoundingClientRect();
  const drop = (type) => element.dispatchEvent(new DragEvent(type, {
    dataTransfer: transfer, bubbles: true, cancelable: true, composed: true,
    clientX: box.left + box.width / 2, clientY: box.top + box.height / 2,
  }));
  drop("dragenter");
  // A page says that it takes something by cancelling this event.
  if (drop("dragover")) {
    drop("dragleave");
    return `Element ${number} takes no files.`;
  }
  drop("drop");
  return "";
}

/** Moves one screen on, for pages that load more as one scrolls. */
export function scrollPage(up) {
  window.scrollBy({ top: (up ? -0.9 : 0.9) * window.innerHeight, behavior: "instant" });
  return "";
}

/**
 * What a picture must not show, in the page's own pixels: fields for passwords,
 * codes and cards, and frames from other sites, which the user has not allowed.
 */
export function coveredParts() {
  const parts = [];
  const add = (element, left, top) => {
    const box = element.getBoundingClientRect();
    if (box.width > 0 && box.height > 0) parts.push({ x: left + box.left, y: top + box.top, width: box.width, height: box.height });
  };
  const search = (root, left, top) => {
    for (const element of root.querySelectorAll("*")) {
      if (element.localName === "input" && (element.type === "password" || /\bcc-|one-time-code/.test(element.autocomplete || ""))) add(element, left, top);
      if (["iframe", "frame", "object", "embed", "fencedframe"].includes(element.localName)) {
        let inside = null;
        try {
          inside = element.contentDocument;
        } catch {
          // Another site's.
        }
        const box = element.getBoundingClientRect();
        if (inside) search(inside, left + box.left + element.clientLeft, top + box.top + element.clientTop);
        else if (element.localName !== "object" || element.data) add(element, left, top);
      }
      const shadow = element.namespaceURI === "http://www.w3.org/1999/xhtml"
        && (globalThis.chrome?.dom?.openOrClosedShadowRoot(element) ?? element.shadowRoot);
      if (shadow) search(shadow, left, top);
    }
  };
  search(document, 0, 0);
  const { clientWidth, clientHeight } = document.documentElement;
  // Without a doctype the page's height is there instead of the window's.
  return { parts, width: Math.min(clientWidth, innerWidth), height: Math.min(clientHeight, innerHeight), whole: innerWidth, scrolled: `${scrollX} ${scrollY}` };
}

/**
 * What is at a numbered element, at a point, or where the cursor is, and the
 * point to send the mouse to. `wrong` says why nothing may happen there.
 */
export function targetAt(number, point) {
  const tidy = (text) => (text || "").replace(/\s+/g, " ").trim().slice(0, 100);
  const isFrame = (element) => ["iframe", "frame", "object", "embed", "fencedframe"].includes(element.localName);
  const insideOf = (element) => {
    try {
      return element.contentDocument;
    } catch {
      return null;
    }
  };
  const shadowOf = (element) => (element.namespaceURI === "http://www.w3.org/1999/xhtml"
    && globalThis.chrome?.dom?.openOrClosedShadowRoot(element)) || element.shadowRoot;
  const otherSite = { wrong: "This part of the page belongs to another site. Only the user can use it." };
  const describe = (element, place) => {
    const usable = element.closest('a[href],button,input,select,textarea,summary,label,[role],[contenteditable=""],[contenteditable=true]') ?? element;
    const tag = usable.localName;
    const kind = usable.getAttribute("role") || (tag === "input" ? usable.type : tag === "a" ? "link" : tag);
    const name = tidy(usable.getAttribute("aria-label")) || tidy(usable.labels?.[0]?.innerText) || tidy(usable.innerText)
      || tidy(usable.placeholder) || tidy(usable.title) || tidy(usable.name) || tidy(usable.alt || usable.querySelector("img[alt]")?.alt);
    const secret = usable.type === "password" || /\bcc-|one-time-code/.test(usable.autocomplete || "");
    return { kind, name, ...(secret ? { secret } : {}), ...place };
  };

  if (number === null && !point) {
    let element = document.activeElement;
    while (element) {
      const inside = isFrame(element) ? insideOf(element) : shadowOf(element);
      if (isFrame(element) && !inside) return otherSite;
      if (!inside?.activeElement || inside.activeElement === inside.body) break;
      element = inside.activeElement;
    }
    return !element || element === document.body ? { kind: "page", name: "" } : describe(element, {});
  }

  let wanted = null;
  let place = point;
  if (number !== null) {
    wanted = document.querySelector(`[data-little-monkey="${number}"]`);
    if (!wanted) return { wrong: `There is no element ${number} any more. Read the page again.` };
    const seen = wanted.getBoundingClientRect();
    if (seen.top < 0 || seen.left < 0 || seen.bottom > innerHeight || seen.right > innerWidth) {
      wanted.scrollIntoView({ block: "center", inline: "nearest", behavior: "instant" });
    }
    const box = wanted.getBoundingClientRect();
    const middle = (from, to, most) => (Math.max(from, 0) + Math.min(to, most)) / 2;
    place = { x: middle(box.left, box.right, innerWidth), y: middle(box.top, box.bottom, innerHeight) };
  }
  if (place.x < 0 || place.y < 0 || place.x >= innerWidth || place.y >= innerHeight) {
    return { wrong: "This is outside the part of the page in view" };
  }
  let { x, y } = place;
  let element = document.elementFromPoint(x, y);
  while (element) {
    const isOther = isFrame(element);
    const inside = isOther ? insideOf(element) : shadowOf(element);
    if (isOther && !inside) return otherSite;
    if (isOther) {
      const box = element.getBoundingClientRect();
      x -= box.left + element.clientLeft;
      y -= box.top + element.clientTop;
    }
    const next = inside?.elementFromPoint(x, y);
    if (!next || next === element) break;
    element = next;
  }
  if (!element) return { wrong: "There is nothing at this place" };
  // What lies over an element gets the click instead of it.
  if (wanted && wanted !== element && !wanted.contains(element) && !element.contains(wanted) && !shadowOf(wanted)?.contains(element)) {
    return { wrong: `Element ${number} is covered by something else: "${describe(element, {}).name || element.localName}"` };
  }
  return describe(wanted ?? element, { ...place, scrolled: `${scrollX} ${scrollY}` });
}

/** What a question about the page is asked with. */
export function pageForQuestion() {
  const TEXT = 30000;
  const selection = String(getSelection() ?? "").trim();
  return {
    url: location.href,
    title: document.title,
    selection: selection.slice(0, TEXT),
    text: selection ? "" : (document.body?.innerText || "").replace(/\n{3,}/g, "\n\n").trim().slice(0, TEXT),
  };
}
