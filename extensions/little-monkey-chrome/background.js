/**
 * Connects Chrome with the Little Monkey app on this computer. Chrome starts the
 * app's own small program for it (native messaging), so nothing listens on the
 * network. The agent only gets to sites that the user allowed in the popup:
 * Chrome itself refuses this extension every other page, and hides its address.
 * Only control.js could get past that, and checks for it itself.
 */
import {
  clickAt, drag, hasControl, hover, pressKeys, readConsole, readNetwork, release, takePicture, target, typeAtCursor,
} from "./tools.js";
import { clickElement, putFiles, readPage, scrollPage, typeText } from "./page.js";
import { connectInSafari, IN_SAFARI } from "./safari.js";
import { pictureInFront } from "./picture.js";
import { loadFile, sendFile } from "./save.js";
import { siteOf } from "./site.js";
import { forgetTab, joinSession, resolveSession, sessions } from "./tab-session.js";

const HOST = "com.littlemonkey.browser";
const LOAD_TIMEOUT = 15000;
/** How long a page gets to react to a click before it is read again. */
const SETTLE = 600;
/** How long the user has to allow a site that the agent asks for. */
const ALLOW_TIMEOUT = 60000;

/** How long the parts of a file wait for the step that they belong to. */
const FILE_TIMEOUT = 60000;

let port = null;
let problem = "";
/** The site the agent waits for: `{ host, pattern }`. */
let wanted = null;
const questions = new Map();
/** Files on their way into a page: the parts of each, in base64. */
const files = new Map();
/** The open panels beside a page, by the id that each has given itself. */
const panels = new Map();
/** What the app shows in them, by the same ids. */
let views = {};

const IN_FIREFOX = chrome.runtime.getURL("").startsWith("moz-extension:");

/** How long to wait before connecting again, one after the other. Then it is
 * tried once a minute. */
const AGAIN = [1000, 5000, 20000];
let tries = 0;

const pause = (ms) => new Promise((done) => setTimeout(done, ms));

// ------------------------------------------------------------ the connection

function connect() {
  if (port) return;
  const opened = IN_SAFARI ? connectInSafari(HOST) : chrome.runtime.connectNative(HOST);
  port = opened;
  problem = "";
  opened.onMessage.addListener((message) => void receive(message));
  opened.onDisconnect.addListener(() => {
    problem = chrome.runtime.lastError?.message ?? opened.problem ?? "";
    if (port === opened) port = null;
    for (const answer of questions.values()) answer({ error: "disconnected" });
    questions.clear();
    tellPanels();
    if (tries < AGAIN.length) setTimeout(connect, AGAIN[tries]);
    tries += 1;
  });
  opened.postMessage({ type: "hello", version: chrome.runtime.getManifest().version, control: hasControl });
  // The app's program is a new one, and does not know which chats are at home here.
  void sessions().then((ids) => ids.length && opened.postMessage({ type: "sessions", ids }));
}

/** Whether the app is there, and what each panel shows. */
function tellPanels() {
  for (const [id, panel] of panels) panel.postMessage({ connected: port !== null, view: views[id] });
}

async function receive(message) {
  // It talks, so the program is there.
  if (tries) {
    tries = 0;
    tellPanels();
  }
  if (message.type === "asked") {
    questions.get(message.id)?.(message);
    questions.delete(message.id);
    return;
  }
  if (message.type === "file") return keepPart(message);
  if (message.type === "panels") {
    views = message.views;
    return tellPanels();
  }
  // The app brought a newer version of this extension along.
  if (message.type === "reload") return reload(message.version);
  let answer;
  try {
    answer = { id: message.id, ok: await carryOut(message.action) };
  } catch (error) {
    answer = { id: message.id, error: error?.message ?? String(error) };
  }
  port?.postMessage(answer);
}

/** One message is too small for a file, so it arrives in parts, before its step. */
function keepPart({ file, data }) {
  if (!files.has(file)) {
    files.set(file, []);
    setTimeout(() => files.delete(file), FILE_TIMEOUT);
  }
  files.get(file).push(data);
}

function takeFile({ file, name, type }) {
  const parts = files.get(file);
  files.delete(file);
  if (!parts) throw new Error(`${name} did not arrive. Try again.`);
  return { name, type, data: parts.join("") };
}

/** As the app names it: with and without the permission are two. */
const EDITION = `${chrome.runtime.getManifest().version}${hasControl ? " with control" : ""}`;

/** Once per edition: a copy from another folder never becomes the app's one. */
async function reload(version) {
  const { reloadedFor } = await chrome.storage.local.get("reloadedFor");
  if (reloadedFor === version || version === EDITION) return;
  await chrome.storage.local.set({ reloadedFor: version });
  chrome.runtime.reload();
}

// ------------------------------------------------------------- what is allowed

const isAllowed = (pattern) => chrome.permissions.contains({ origins: [pattern] });

/** Returns once the user has allowed the site, and fails when they do not. */
async function requireSite(address) {
  const site = siteOf(address);
  if (!site) throw new Error("Only web addresses that start with http:// or https:// can be opened");
  if (await isAllowed(site.pattern)) return;
  wanted = site;
  await chrome.action.setBadgeText({ text: "!" });
  // Not every Chrome lets an extension open its popup; the mark is there then.
  await chrome.action.openPopup?.().catch(() => undefined);
  const deadline = Date.now() + ALLOW_TIMEOUT;
  while (wanted === site && Date.now() < deadline) {
    if (await isAllowed(site.pattern)) return stopWaiting(site);
    await pause(300);
  }
  await stopWaiting(site);
  if (await isAllowed(site.pattern)) return;
  throw new Error(`The user has not allowed ${site.host}. They can allow it by clicking the Little Monkey icon in Chrome.`);
}

async function stopWaiting(site) {
  if (wanted === site) wanted = null;
  if (!wanted) await chrome.action.setBadgeText({ text: "" });
}

// ------------------------------------------------------------ the agent's steps

async function carryOut(action) {
  if (!action.scope) return doStep(action);
  const scoped = await resolveSession(action.scope, action);
  if (action.action === "tabs") return scoped;
  const result = await doStep(scoped);
  if (result?.opened_tabs) await joinSession(action.scope, result.opened_tabs);
  return result;
}

async function doStep(action) {
  switch (action.action) {
    case "tabs": return tabs();
    case "open": return open(action);
    case "read": return page(await usable(action.tab), action.from);
    case "click": return step(await usable(action.tab), action.how || action.x !== undefined
      ? (tab) => clickAt(tab, action)
      : inPage(clickElement, action.element));
    case "type": return step(await usable(action.tab), action.element === undefined
      ? (tab) => typeAtCursor(tab, action)
      : inPage(typeText, action.element, action.text, action.submit === true));
    case "upload": {
      const taken = action.files.map(takeFile);
      return step(await usable(action.tab), (tab) => upload(tab, action.element, taken));
    }
    case "scroll": return step(await usable(action.tab), inPage(scrollPage, action.up === true));
    case "console": return readConsole(await settled(action.tab), action);
    case "network": return readNetwork(await settled(action.tab), action);
    case "look": return look(await usable(action.tab));
    case "download": {
      const tab = await usable(action.tab);
      return handOver(tab, await loadFile(tab, action, run, isAllowed));
    }
    case "screenshot": {
      const tab = await settled(action.tab);
      const data = hasControl ? (await takePicture(tab)).picture : await pictureInFront(tab);
      return handOver(tab, { data, name: "screenshot.png", type: "image/png", size: Math.floor(data.length * 0.75) });
    }
    case "target": return target(await usable(action.tab), action);
    case "hover": return step(await usable(action.tab), (tab) => hover(tab, action));
    case "drag": return step(await usable(action.tab), (tab) => drag(tab, action));
    case "press": return step(await usable(action.tab), (tab) => pressKeys(tab, action));
    default: throw new Error(`This version of the extension does not know "${action.action}"`);
  }
}

/** Gives the app a file that belongs to the page that is in the tab now. */
async function handOver(tab, file) {
  await usable(tab);
  const { title, url } = await chrome.tabs.get(tab);
  return { tab, title, url, file: sendFile((part) => port.postMessage(part), file) };
}

/** Chrome tells the address only of tabs whose site is allowed. */
async function tabs() {
  const all = await chrome.tabs.query({});
  const known = all.filter((tab) => tab.url && siteOf(tab.url));
  return {
    tabs: known.map((tab) => ({ tab: tab.id, title: tab.title, url: tab.url, ...(tab.active ? { in_front: true } : {}) })),
    tabs_of_sites_that_are_not_allowed: all.length - known.length,
  };
}

async function open({ url, tab }) {
  await requireSite(url);
  const opened = tab
    ? await chrome.tabs.update(await usable(tab), { url })
    : await chrome.tabs.create({ url, active: false });
  if (!tab) await intoGroup(opened.id);
  return page(opened.id);
}

/** The agent's tabs stay together, so that the user sees which ones they are. */
async function intoGroup(tab) {
  try {
    const { group } = await chrome.storage.session.get("group");
    const known = group !== undefined && await chrome.tabGroups.get(group).then(() => true, () => false);
    const groupId = await chrome.tabs.group(known ? { tabIds: [tab], groupId: group } : { tabIds: [tab] });
    if (!known) {
      await chrome.tabGroups.update(groupId, { title: "Little Monkey", color: "purple" });
      await chrome.storage.session.set({ group: groupId });
    }
  } catch {
    // A window that has no groups, such as an app's own.
  }
}

/** The tab, or the one used last, if the agent may use the site it shows. */
async function usable(tab) {
  const id = tab ?? (await chrome.storage.session.get("tab")).tab;
  if (id === undefined) throw new Error("Open a page first, or list the tabs and name one");
  const found = await chrome.tabs.get(id).catch(() => {
    throw new Error(`There is no tab ${id} any more`);
  });
  const site = found.url && siteOf(found.url);
  if (!site || !await isAllowed(site.pattern)) {
    await release(id);
    throw new Error(`Tab ${id} shows a site that the user has not allowed. They can allow it by clicking the Little Monkey icon while that tab is in front.`);
  }
  await chrome.storage.session.set({ tab: id });
  return id;
}

async function loaded(tab) {
  const deadline = Date.now() + LOAD_TIMEOUT;
  while (Date.now() < deadline) {
    if ((await chrome.tabs.get(tab)).status === "complete") return;
    await pause(150);
  }
}

async function run(tab, func, args, world = "ISOLATED") {
  const [answer] = await chrome.scripting.executeScript({ target: { tabId: tab }, func, args, world });
  return answer?.result;
}

async function upload(tab, element, files) {
  let wrong = await run(tab, putFiles, [element, files, !IN_FIREFOX]);
  if (wrong === "drop") {
    // Firefox shows a page only the dropped files that come from its own side.
    // What is said there is the page's word, so it is not passed on.
    wrong = await run(tab, putFiles, [element, files], "MAIN") && `Element ${element} takes no files.`;
  }
  if (wrong) throw new Error(wrong);
}

/** The page of `tab` once it has loaded. It may have led to another site. */
async function page(tab, from = 0) {
  await loaded(tab);
  await usable(tab);
  return { tab, ...await run(tab, readPage, [from]) };
}

async function settled(wanted) {
  const tab = await usable(wanted);
  await loaded(tab);
  return usable(tab);
}

async function look(tab) {
  await loaded(tab);
  const picture = await takePicture(tab);
  return { ...await page(tab), ...picture };
}

/** A step that `func` takes inside the page. It returns what is wrong. */
const inPage = (func, ...args) => async (tab) => {
  const wrong = await run(tab, func, args);
  if (wrong) throw new Error(wrong);
};

async function step(tab, act) {
  const opened = [];
  // For a link that is cut off from its page, as target="_blank" is, Chrome
  // names the tab in front instead. Safari never names one, so there every new
  // tab in the same window counts.
  const { windowId } = await chrome.tabs.get(tab);
  const [front] = await chrome.tabs.query({ active: true, windowId });
  const note = (created) => {
    const ours = IN_SAFARI ? created.windowId === windowId : [tab, front?.id].includes(created.openerTabId);
    if (ours) opened.push(created.id);
  };
  chrome.tabs.onCreated.addListener(note);
  try {
    await act(tab);
    await pause(SETTLE);
    const result = await page(tab);
    return opened.length ? { opened_tabs: opened, ...result } : result;
  } finally {
    chrome.tabs.onCreated.removeListener(note);
  }
}

// ------------------------------------------------------- the popup and the panel

/** Passes on what the user did, and returns once the app has taken it. */
function tellApp(message) {
  connect();
  return new Promise((answer) => {
    const id = crypto.randomUUID();
    questions.set(id, answer);
    port.postMessage({ ...message, id });
    setTimeout(() => {
      if (questions.delete(id)) answer({ error: "timeout" });
    }, 10000);
  });
}

async function answerUser(message) {
  if (message.type === "ask") return tellApp({ type: "ask", ...message.question });
  if (message.type === "panel") return tellApp({ type: "panel", ...message.step });
  if (message.type === "pair") return tellApp({ type: "pair", ...message.pairing });
  if (message.type === "answer") return tellApp({ type: "answer", ...message.answer });
  if (message.type === "refuse") {
    if (wanted) await stopWaiting(wanted);
    return {};
  }
  connect();
  // A program that is missing says so within moments.
  await pause(250);
  return { connected: port !== null, problem, wanted };
}

chrome.runtime.onMessage.addListener((message, sender, answer) => {
  // A page in which steps are recorded can send messages as well, but it is not
  // the panel or the popup, whatever it says.
  const ours = sender.id === chrome.runtime.id && (!sender.tab || sender.url?.startsWith(chrome.runtime.getURL("")));
  if (!ours || message.type === "recorded") return false;
  answerUser(message).then(answer, (error) => answer({ error: error?.message ?? String(error) }));
  return true;
});

// Each panel keeps a connection open, which ends with it.
chrome.runtime.onConnect.addListener((panel) => {
  const id = /^panel (\S+)$/.exec(panel.name)?.[1];
  if (!id) return;
  panels.set(id, panel);
  panel.postMessage({ connected: port !== null, view: views[id] });
  panel.onDisconnect.addListener(() => {
    panels.delete(id);
    void tellApp({ type: "panel", panel: id, op: "close" });
  });
});

chrome.tabs.onRemoved.addListener((tab) => void forgetTab(tab));

// It worked, so the same change counts again another time.
chrome.storage.local.get("reloadedFor").then(({ reloadedFor }) => reloadedFor === EDITION && chrome.storage.local.remove("reloadedFor"));

// An open connection keeps this worker alive. The app may be installed, or
// updated, while Chrome runs, so it is tried again now and then.
chrome.alarms.create("connect", { periodInMinutes: 1 });
chrome.alarms.onAlarm.addListener(connect);
chrome.runtime.onStartup.addListener(connect);
chrome.runtime.onInstalled.addListener(connect);
connect();
