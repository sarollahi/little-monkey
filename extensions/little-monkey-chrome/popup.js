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

if (site) {
  find("site").hidden = false;
  find("siteText").textContent = text("allowSite", site.host);
  find("allowed").checked = await chrome.permissions.contains({ origins: [site.pattern] });
  find("allowed").addEventListener("change", async ({ target }) => {
    const change = { origins: [site.pattern] };
    // Chrome asks the user once more, and may close this popup for it.
    if (target.checked) target.checked = await chrome.permissions.request(change);
    else await chrome.permissions.remove(change);
  });
}

const everywhere = { origins: ["http://*/*", "https://*/*"] };
if (!asks) {
  find("everywhere").hidden = false;
  const all = find("allAllowed");
  const { origins } = everywhere;
  all.checked = await chrome.permissions.contains({ origins });
  // One site cannot be taken out of all of them.
  find("allowed").disabled = all.checked;
  all.addEventListener("change", async () => {
    if (all.checked) all.checked = await chrome.permissions.request(everywhere);
    else await chrome.permissions.remove(everywhere);
    find("allowed").disabled = all.checked;
    if (site) find("allowed").checked = await chrome.permissions.contains({ origins: [site.pattern] });
  });
}

const [page] = site
  ? await chrome.scripting.executeScript({ target: { tabId: tab.id }, func: pageForQuestion }).catch(() => [])
  : [];

const state = await tell({ type: "status" });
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

if (page?.result && state.connected) {
  const form = find("ask");
  const question = find("question");
  form.hidden = false;
  find("scope").textContent = text(page.result.selection ? "scopeSelection" : "scopePage");
  question.focus();
  question.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || event.shiftKey || event.isComposing) return;
    event.preventDefault();
    form.requestSubmit();
  });
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (!question.value.trim()) return;
    const button = form.querySelector("button");
    button.disabled = true;
    const { error } = await tell({ type: "ask", question: { question: question.value.trim(), page: page.result } });
    button.disabled = false;
    const answer = find("answer");
    answer.classList.toggle("bad", Boolean(error));
    answer.textContent = text(error ? "askFailed" : "asked");
    if (!error) question.value = "";
  });
}
