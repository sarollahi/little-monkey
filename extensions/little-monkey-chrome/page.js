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
  const tidy = (text) => (text || "").replace(/\s+/g, " ").trim().slice(0, 100);
  const name = (element) => tidy(element.getAttribute("aria-label")) || tidy(element.labels?.[0]?.innerText)
    || tidy(element.innerText) || tidy(element.placeholder) || tidy(element.title) || tidy(element.name)
    || tidy(element.querySelector("img[alt]")?.alt);
  for (const element of document.querySelectorAll("[data-little-monkey]")) element.removeAttribute("data-little-monkey");
  const usable = [...document.querySelectorAll(
    'a[href],button,input:not([type=hidden]),select,textarea,summary,[role=button],[role=link],[role=tab],[role=checkbox],[role=switch],[role=menuitem],[role=option],[contenteditable=""],[contenteditable=true]',
  )].filter(visible);
  const elements = usable.slice(0, ELEMENTS).map((element, index) => {
    element.setAttribute("data-little-monkey", index + 1);
    const tag = element.tagName.toLowerCase();
    const kind = element.getAttribute("role") || (tag === "input" ? element.type : tag === "a" ? "link" : tag);
    const entry = { element: index + 1, kind, name: name(element) };
    if (element.disabled) entry.disabled = true;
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

/** Moves one screen on, for pages that load more as one scrolls. */
export function scrollPage(up) {
  window.scrollBy({ top: (up ? -0.9 : 0.9) * window.innerHeight, behavior: "instant" });
  return "";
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
