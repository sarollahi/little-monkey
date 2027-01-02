/**
 * A chat beside the page. The app has it and does all the work; this shows
 * what the app tells, and passes on what the user writes.
 */
import { mountApproval } from "./approval.js";
import { forgetChat, lastChat, rememberChat } from "./last-chat.js";
import { markdown } from "./markdown.js";
import { mountChoice } from "./model-choice.js";
import { pageForQuestion } from "./page.js";
import { mountBinding } from "./tab-session.js";
import { mountWorkflow } from "./workflow.js";

/** The app may be starting, and then has not heard of this panel yet. */
const ASK_AGAIN = 3000;

const text = (key, ...values) => chrome.i18n.getMessage(key, values);
const find = (id) => document.getElementById(id);

document.documentElement.lang = chrome.i18n.getUILanguage();
for (const element of document.querySelectorAll("[data-text]")) element.textContent = text(element.dataset.text);
find("text").placeholder = text("write");
find("text").setAttribute("aria-label", text("write"));

/** The window with the page. This may be a window of its own; see popup.js. */
const windowId = Number(new URLSearchParams(location.search).get("beside")) || (await chrome.windows.getCurrent()).id;
/** Set once there is something to show it in. */
let showWorkflow = () => {};
const binding = await mountBinding(windowId, text, () => showWorkflow());
const kept = `chat${windowId}`;
const panel = crypto.randomUUID();
let chat = (await chrome.storage.session.get(kept))[kept] ?? null;
/** The app has told about `chat`, so it follows it. */
let followed = false;
let port = null;

/** The app takes steps that arrive together in any order, and a message must not
 * overtake the choice of the model for it. So each step waits until the app has
 * taken the one before. */
let taken = Promise.resolve();

function tell(op, more = {}) {
  const message = { type: "panel", step: { panel, op, chat, ...more } };
  const answer = taken.then(() => chrome.runtime.sendMessage(message)).then(({ error }) => error);
  taken = answer.catch(() => {});
  return answer;
}

const showChoice = mountChoice(text, async (op, more) => {
  find("wrong").textContent = await tell(op, more) ? text("askFailed") : "";
});

showWorkflow = mountWorkflow(binding, text, tell);
const showApproval = await mountApproval(text, (message) => chrome.runtime.sendMessage(message));

async function change(next) {
  chat = next;
  followed = false;
  await (next ? chrome.storage.session.set({ [kept]: next }) : chrome.storage.session.remove(kept));
}

// ------------------------------------------------------------- what is shown

/** What each message on screen was made from, so that only a new one is made. */
let drawn = [];

/** What the agent does in a page, in words of the panel. */
const ACTIONS = {
  tabs: text("stepTabs"),
  open: text("stepOpen"),
  read: text("stepRead"),
  click: text("stepClick"),
  type: text("stepType"),
  scroll: text("stepScroll"),
  upload: text("stepUpload"),
  look: text("stepLook"),
  download: text("stepDownload"),
  screenshot: text("stepScreenshot"),
  hover: text("stepHover"),
  drag: text("stepDrag"),
  press: text("stepPress"),
  console: text("stepConsole"),
  network: text("stepNetwork"),
};
const STATES = { running: text("stepRunning"), done: text("stepDone"), failed: text("stepFailed") };

function stepList(steps) {
  const list = document.createElement("ul");
  for (const step of steps) {
    const item = document.createElement("li");
    item.className = step.state;
    const state = document.createElement("span");
    state.className = "state";
    state.setAttribute("role", "img");
    state.setAttribute("aria-label", STATES[step.state] ?? "");
    item.append(state, (Object.hasOwn(ACTIONS, step.action) && ACTIONS[step.action]) || step.text);
    list.append(item);
  }
  return list;
}

function draw(messages) {
  const list = find("messages");
  const atEnd = list.scrollHeight - list.scrollTop - list.clientHeight < 40;
  const next = messages.map(({ role, text, steps }) => `${role} ${steps ? JSON.stringify(steps) : text}`);
  find("empty").hidden = next.length > 0;
  if (next.length) find("goOn").hidden = true;
  let same = 0;
  while (same < next.length && next[same] === drawn[same]) same += 1;
  if (same === next.length && same === drawn.length) return;
  const shown = list.querySelectorAll(".message");
  for (const old of [...shown].slice(same)) old.remove();
  for (const { role, text, steps } of messages.slice(same)) {
    const message = document.createElement("article");
    message.className = `message ${role}`;
    if (role === "steps") message.append(stepList(steps));
    else if (role === "user") message.textContent = text;
    else message.append(...markdown(text));
    list.append(message);
  }
  drawn = next;
  if (atEnd) list.scrollTop = list.scrollHeight;
}

function show(view) {
  find("title").textContent = view?.title || "Little Monkey";
  find("newChat").hidden = !chat;
  find("show").hidden = !view || view.asks;
  showApproval(view);
  find("stop").hidden = !view?.working;
  find("working").textContent = view?.working ? text("working") : "";
  if (view?.failed) find("wrong").textContent = view.failed;
  draw(view?.messages ?? []);
}

async function receive({ view, connected }) {
  find("missing").hidden = connected;
  if (!view) {
    followed = false;
    return;
  }
  showChoice(view.choice);
  // Before there is a chat, only what would answer.
  if (view.chat === null) {
    if (chat === null) {
      followed = true;
      find("wrong").textContent = view.failed ?? "";
    }
    return;
  }
  // It was deleted in the app.
  if (view.gone) {
    if (view.chat !== chat) return;
    await forgetChat(chat);
    await change(null);
    await tell("close");
    show(null);
    return;
  }
  if (view.chat !== chat) {
    // Told before the app heard that the user turned to another chat.
    if (!expecting || view.chat === left) return;
    await change(view.chat);
  }
  expecting = false;
  followed = true;
  show(view);
  await rememberChat(chat, view.title, binding.tabs());
}

/** Something was sent, and the app may have begun a chat with it. */
let expecting = false;
/** The chat that the user turned away from last. */
let left = null;

function connect() {
  port = chrome.runtime.connect({ name: `panel ${panel}` });
  port.onMessage.addListener((message) => void receive(message));
  // Chrome ended the extension's worker, and starts it again for this.
  port.onDisconnect.addListener(() => setTimeout(connect, 500));
}

async function follow() {
  if (!followed) await tell("open");
}

// ----------------------------------------------------------- the page beside it

/** The address whose text went along already. */
let sent = "";
let page = null;

/** Chrome lets the extension read a page after a click on its icon, or on a
 * site that the user allowed. */
async function lookAtPage() {
  if (binding.connected()) return;
  const [tab] = await chrome.tabs.query({ active: true, windowId }).catch(() => []);
  const [found] = tab
    ? await chrome.scripting.executeScript({ target: { tabId: tab.id }, func: () => ({ url: location.href, title: document.title }) }).catch(() => [])
    : [];
  const before = page?.url;
  page = found?.result ? { tab: tab.id, ...found.result } : null;
  find("withPage").disabled = !page;
  if (!page) find("withPage").checked = false;
  else if (page.url !== before) find("withPage").checked = page.url !== sent;
  find("pageText").textContent = page ? text("withPage", page.title.trim() || page.url) : text("noPage");
  find("pageText").title = page?.url ?? "";
}

async function readPage() {
  if (!page || !find("withPage").checked) return null;
  const [found] = await chrome.scripting.executeScript({ target: { tabId: page.tab }, func: pageForQuestion }).catch(() => []);
  // It may show another page by now than the one that is named here.
  return found?.result?.url === page.url ? found.result : undefined;
}

// ---------------------------------------------------------- what the user does

let sending = false;

find("text").addEventListener("keydown", (event) => {
  if (event.key !== "Enter" || event.shiftKey || event.isComposing) return;
  event.preventDefault();
  find("write").requestSubmit();
});

find("write").addEventListener("submit", async (event) => {
  event.preventDefault();
  const written = find("text").value.trim();
  if (!written || sending) return;
  sending = true;
  find("send").disabled = true;
  find("wrong").textContent = "";
  try {
    if (!chat) await binding.connectAllowed();
    const scope = await binding.scope();
    const along = scope ? null : await readPage();
    if (along === undefined) {
      await lookAtPage();
      find("wrong").textContent = text("pageChanged");
      return;
    }
    expecting = true;
    if (await tell("send", { text: written, page: along, scope })) {
      expecting = false;
      find("wrong").textContent = text("askFailed");
      return;
    }
    find("text").value = "";
    if (along) {
      sent = along.url;
      find("withPage").checked = false;
    }
  } catch (error) {
    find("wrong").textContent = error.message;
  } finally {
    sending = false;
    find("send").disabled = false;
  }
});

const pass = (op) => async () => {
  find("wrong").textContent = await tell(op) ? text("askFailed") : "";
};
find("stop").addEventListener("click", pass("stop"));
find("show").addEventListener("click", pass("show"));
find("answerInApp").addEventListener("click", pass("show"));
find("detach").addEventListener("click", async () => {
  await binding.detach();
  await tell("detach");
  await lookAtPage();
});
find("newChat").addEventListener("click", async () => {
  await binding.detach();
  await tell("detach");
  await lookAtPage();
  left = chat;
  expecting = false;
  await tell("close");
  await change(null);
  sent = "";
  find("wrong").textContent = "";
  show(null);
  find("withPage").checked = page !== null;
  find("text").focus();
});

connect();
const { connected } = await chrome.runtime.sendMessage({ type: "status" });
find("missing").hidden = connected;
show(null);
// The browser was closed in between, or the extension updated itself.
const last = !chat && !binding.connected() ? await lastChat() : null;
if (last) {
  find("goOn").textContent = text("goOn", last.title);
  find("goOn").hidden = false;
  find("goOn").addEventListener("click", async () => {
    find("goOn").hidden = true;
    await binding.restore(last.urls);
    await change(last.chat);
    await follow();
  });
}
await lookAtPage();
await follow();
setInterval(() => void follow(), ASK_AGAIN);
chrome.tabs.onActivated.addListener((info) => info.windowId === windowId && void lookAtPage());
chrome.tabs.onUpdated.addListener((_, info, tab) => tab.active && tab.windowId === windowId && info.status === "complete" && void lookAtPage());
chrome.permissions.onAdded.addListener(() => void lookAtPage());
chrome.permissions.onRemoved.addListener(() => void lookAtPage());
// The popup asks this when it opens, and a click on the icon is what lets the
// extension read the page in front.
chrome.runtime.onMessage.addListener((message, sender) => {
  if (sender.id === chrome.runtime.id && message.type === "status") void lookAtPage();
});
