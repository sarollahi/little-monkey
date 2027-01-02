import { openPanel } from "./open-panel.js";
import { pageForQuestion } from "./page.js";
import { siteOf } from "./site.js";

const text = (key, ...values) => chrome.i18n.getMessage(key, values);
const find = (id) => document.getElementById(id);
const tell = (message) => chrome.runtime.sendMessage(message);

document.documentElement.lang = chrome.i18n.getUILanguage();
for (const element of document.querySelectorAll("[data-text]")) element.textContent = text(element.dataset.text);

/** In a window of its own there is only the question, and no page beside it. */
const asks = location.search === "?asks";
document.documentElement.classList.toggle("asks", asks);
const [tab] = asks ? [] : await chrome.tabs.query({ active: true, currentWindow: true });
const site = tab?.url ? siteOf(tab.url) : null;

// All of this is asked for before anything is shown, and then shown at once. What
// came later would push the rest down, under the pointer of somebody who clicks.
const everywhere = { origins: ["http://*/*", "https://*/*"] };
const allowed = site !== null && await chrome.permissions.contains({ origins: [site.pattern] });
const allAllowed = await chrome.permissions.contains(everywhere);
// Undefined while the page still loads, because it is not read before that. Null
// for one that no extension may read, which the browser says right away.
let page = site ? undefined : null;
const reading = site && chrome.scripting.executeScript({ target: { tabId: tab.id }, func: pageForQuestion })
  .then(([found]) => found?.result, () => null)
  .then((result) => { page = result ?? null; });
const state = await tell({ type: "status" }).catch(() => ({ connected: false }));

if (site) {
  find("site").hidden = false;
  find("siteText").textContent = text("allowSite", site.host);
  find("allowed").checked = allowed;
  find("allowed").addEventListener("change", async ({ target }) => {
    const change = { origins: [site.pattern] };
    // Chrome asks the user once more, and may close this popup for it.
    if (target.checked) target.checked = await chrome.permissions.request(change);
    else await chrome.permissions.remove(change);
  });
}

if (!asks) {
  find("everywhere").hidden = false;
  const all = find("allAllowed");
  all.checked = allAllowed;
  // One site cannot be taken out of all of them.
  find("allowed").disabled = all.checked;
  all.addEventListener("change", async () => {
    if (all.checked) all.checked = await chrome.permissions.request(everywhere);
    else await chrome.permissions.remove(everywhere);
    find("allowed").disabled = all.checked;
    if (site) find("allowed").checked = await chrome.permissions.contains({ origins: [site.pattern] });
  });
}

find("state").textContent = text(state.connected ? "connected" : "notConnected");
find("missing").hidden = state.connected;

if (state.connected && tab) {
  const { windowId } = tab;
  find("beside").hidden = false;
  find("besideHint").hidden = false;
  find("beside").addEventListener("click", async () => {
    await openPanel(windowId);
    window.close();
  });
}

if (state.wanted) {
  const { host, pattern } = state.wanted;
  find("wanted").hidden = false;
  find("wantedText").textContent = text("wanted", host);
  find("allowWanted").addEventListener("click", async () => {
    if (await chrome.permissions.request({ origins: [pattern] })) window.close();
  });
  find("refuse").addEventListener("click", async () => {
    await tell({ type: "refuse" });
    find("wanted").hidden = true;
  });
}

if (page !== null && state.connected) {
  const form = find("ask");
  const question = find("question");
  const button = form.querySelector("button");
  form.hidden = false;
  const showPage = () => {
    button.disabled = !page;
    find("scope").textContent = text(page?.selection ? "scopeSelection" : "scopePage");
  };
  showPage();
  question.focus();
  question.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || event.shiftKey || event.isComposing) return;
    event.preventDefault();
    form.requestSubmit();
  });
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (!page || !question.value.trim()) return;
    button.disabled = true;
    const { error } = await tell({ type: "ask", question: { question: question.value.trim(), page } });
    button.disabled = false;
    const answer = find("answer");
    answer.classList.toggle("bad", Boolean(error));
    answer.textContent = text(error ? "askFailed" : "asked");
    if (!error) question.value = "";
  });
  void reading.then(showPage);
}
