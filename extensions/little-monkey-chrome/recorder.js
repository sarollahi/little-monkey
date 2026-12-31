/**
 * Writes down what the user does in the connected tabs, as steps that the agent
 * can repeat later. A step names what was clicked and not where it was, because
 * a page looks different the next time. What is typed into a field for a
 * password, a code or a card is never read.
 */
import { siteOf } from "./site.js";

const MOST_STEPS = 60;

/** Runs in the page, until it is left. Only what the user does counts: a script
 * of the page can click as well, but the browser tells the two apart. */
export function watchPage() {
  if (globalThis.littleMonkeyWatches) return;
  globalThis.littleMonkeyWatches = true;
  const tidy = (text) => (text || "").replace(/\s+/g, " ").trim().slice(0, 80);
  const isSecret = (field) => field.type === "password" || /\bcc-|one-time-code/.test(field.autocomplete || "");
  const isText = (field) => field?.localName === "textarea" || field?.localName === "input"
    && !["checkbox", "radio", "button", "submit", "reset", "file", "image", "range", "color", "hidden"].includes(field.type);
  const nameOf = (element) => {
    const byId = (element.getAttribute("aria-labelledby") || "").split(/\s+/).map((id) => document.getElementById(id)?.textContent).join(" ");
    const isField = ["input", "select", "textarea"].includes(element.localName);
    return tidy(element.getAttribute("aria-label")) || tidy(byId) || tidy(element.labels?.[0]?.textContent)
      || tidy(isField ? element.placeholder || (isText(element) ? "" : element.value) : element.innerText)
      || tidy(element.title || element.alt || element.querySelector?.("img[alt]")?.alt || element.name || "");
  };
  const kindOf = (element) => element.getAttribute("role") || { a: "link", select: "list", textarea: "field" }[element.localName]
    || (element.localName === "input" ? { checkbox: "checkbox", radio: "option", submit: "button", button: "button" }[element.type] || "field" : element.localName);
  const tell = (step) => {
    try {
      void chrome.runtime.sendMessage({ type: "recorded", step }).catch(() => undefined);
    } catch {
      // The extension was updated, and this page still has the old one.
    }
  };
  document.addEventListener("click", ({ isTrusted, target }) => {
    if (!isTrusted || !(target instanceof Element)) return;
    const element = target.closest("a[href], button, input, select, summary, label, [role], [onclick]") ?? target;
    // What is written or chosen there says more.
    if (isText(element) || ["select", "option"].includes(element.localName) || element.type === "file") return;
    // A click on a label clicks its field, too.
    if (element.localName === "label" && element.control) return;
    tell({ do: "click", name: nameOf(element), kind: kindOf(element) });
  }, true);
  document.addEventListener("change", ({ isTrusted, target }) => {
    if (!isTrusted) return;
    if (target.localName === "select") tell({ do: "choose", name: nameOf(target), text: tidy(target.selectedOptions[0]?.text) });
    else if (isText(target)) tell(isSecret(target) ? { do: "secret", name: nameOf(target) } : { do: "type", name: nameOf(target), text: target.value.slice(0, 2000) });
  }, true);
  document.addEventListener("keydown", ({ isTrusted, key, target }) => {
    if (!isTrusted || key !== "Enter" || target.localName !== "input" || !isText(target)) return;
    // The change is told only when the field is left, which may be never.
    if (!isSecret(target)) tell({ do: "type", name: nameOf(target), text: target.value.slice(0, 2000) });
    tell({ do: "enter", name: nameOf(target) });
  }, true);
}

/** `steps` with one more, as a person would tell them. */
export function withStep(steps, step) {
  const last = steps[steps.length - 1];
  const same = last && ["type", "secret", "choose"].includes(step.do) && last.do === step.do && last.name === step.name;
  if (same) return [...steps.slice(0, -1), step];
  // After Enter, the field tells once more what is in it.
  if (step.do === "type" && last?.do === "enter" && steps[steps.length - 2]?.text === step.text) return steps;
  return steps.length < MOST_STEPS ? [...steps, step] : steps;
}

/** Records in the tabs that `tabs` names. `changed` hears of each new step. */
export function mountRecorder(tabs, changed) {
  let steps = null;
  const sites = new Set();
  let busy = 0;

  const watch = async (tab) => {
    const site = siteOf(tab.url);
    if (!steps || !site) return;
    sites.add(site.host);
    await chrome.scripting.executeScript({ target: { tabId: tab.id }, func: watchPage }).catch(() => undefined);
  };
  const add = (step) => {
    steps = withStep(steps, step);
    changed(steps);
  };
  const isOurs = (id) => tabs().some((tab) => tab.id === id);

  chrome.runtime.onMessage.addListener((message, sender) => {
    if (message.type !== "recorded" || sender.id !== chrome.runtime.id || !steps || !isOurs(sender.tab?.id)) return;
    busy = Date.now();
    add(message.step);
  });
  chrome.tabs.onUpdated.addListener(async (id, info, tab) => {
    if (!steps || !isOurs(id)) return;
    // A page that a step led to needs no step of its own.
    if (info.url && Date.now() - busy > 3000) add({ do: "open", text: info.url });
    if (info.status === "complete") await watch(tab);
  });

  return {
    recording: () => steps !== null,
    async start() {
      const [first] = tabs();
      steps = first ? [{ do: "open", text: first.url }] : [];
      sites.clear();
      busy = 0;
      changed(steps);
      for (const tab of tabs()) await watch(tab);
    },
    stop() {
      const recorded = { steps: steps ?? [], sites: [...sites] };
      steps = null;
      return recorded;
    },
  };
}
