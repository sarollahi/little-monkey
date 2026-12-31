/**
 * Ties a chat beside a page to one tab, so that the agent works in the page the
 * user pointed at, whatever tab is in front later. The panel writes down which
 * tab that is; what arrives from the app can only name it, never choose it.
 */
import { siteOf } from "./site.js";

const recordOf = (id) => `binding:${id}`;
const slotOf = (windowId) => `boundWindow:${windowId}`;

/** What the agent is told once the user has ended the connection. The app knows
 * it by this, see `SESSION_GONE` in chrome_bridge.rs. */
const GONE = "Browser session disconnected";

async function recorded(id) {
  const key = recordOf(id);
  return (await chrome.storage.session.get(key))[key] ?? null;
}

/** The tab while it shows a site that the user allowed, or null. It may have
 * moved to another one: each site has its own permission, and that decides. */
async function reachable(id) {
  const tab = await chrome.tabs.get(id).catch(() => null);
  const site = siteOf(tab?.url);
  return site && await chrome.permissions.contains({ origins: [site.pattern] }) ? tab : null;
}

/** A tab that is closed never comes back, so nothing stays connected to it. */
export async function forgetTab(tab) {
  const all = await chrome.storage.session.get(null);
  const records = Object.keys(all).filter((key) => key.startsWith(recordOf("")) && all[key].tab === tab);
  if (records.length) await chrome.storage.session.remove(records);
}

/** `action` on the connected tab, or the list of tabs that `action` asks for. */
export async function resolveSession(scope, action) {
  const record = await recorded(scope.id);
  if (!record || record.tab !== scope.tab) throw new Error(GONE);
  if (action.tab != null && action.tab !== record.tab) {
    throw new Error(`Tab ${action.tab} is not connected to this chat. Use tab ${record.tab}.`);
  }
  if (action.action !== "tabs") return { ...action, tab: record.tab };
  const tab = await reachable(record.tab);
  return { tabs: tab ? [{ tab: tab.id, title: tab.title, url: tab.url }] : [] };
}

export async function mountBinding(windowId, text) {
  const slot = slotOf(windowId);
  const store = chrome.storage.session;
  const find = (name) => document.getElementById(name);
  let id = (await store.get(slot))[slot] ?? null;
  let connected = null;
  /** The tab in front, known before the click: asking for a site has to follow
   * a click at once, or the browser refuses. */
  let candidate = null;
  let problem = "";
  /** The user disconnected, so a new chat does not connect by itself. */
  let declined = false;

  async function connect(tab) {
    // Written down first: a look at it in between must not find it missing.
    const next = crypto.randomUUID();
    await store.set({ [slot]: next, [recordOf(next)]: { tab: tab.id } });
    id = next;
    declined = false;
  }

  async function refresh() {
    [candidate] = await chrome.tabs.query({ active: true, windowId });
    const record = id && await recorded(id);
    if (!record) id = null;
    connected = record ? await reachable(record.tab) : null;
    const can = Boolean(siteOf(candidate?.url));
    find("withPage").closest("label").hidden = Boolean(id);
    find("attach").hidden = Boolean(id);
    find("attach").disabled = !can;
    find("detach").hidden = !id;
    find("sessionStatus").textContent = connected ? text("tabConnected", connected.title || connected.url)
      : id ? text("tabLost")
      : problem || text(can ? "noTab" : "connectHint");
    find("sessionStatus").title = connected?.url ?? "";
  }

  async function detach() {
    if (id) await store.remove([recordOf(id), slot]);
    id = null;
    problem = "";
    await refresh();
  }

  find("attach").addEventListener("click", async () => {
    const tab = candidate;
    const site = siteOf(tab?.url);
    if (!site) return;
    const allowed = await chrome.permissions.request({ origins: [site.pattern] }).catch(() => false);
    problem = allowed ? "" : text("siteDeclined");
    if (allowed) await connect(tab);
    await refresh();
  });
  find("detach").addEventListener("click", () => { declined = true; });

  const update = () => void refresh();
  chrome.tabs.onActivated.addListener(update);
  chrome.tabs.onRemoved.addListener(update);
  chrome.tabs.onUpdated.addListener((_, info) => {
    if (info.url || info.title || info.status === "complete") update();
  });
  chrome.permissions.onAdded.addListener(update);
  chrome.permissions.onRemoved.addListener(update);
  // The popup asks this when it opens: a click on the icon tells the address of
  // the page in front.
  chrome.runtime.onMessage.addListener((message, sender) => {
    if (sender.id === chrome.runtime.id && message.type === "status") update();
  });
  await refresh();

  return {
    connected: () => Boolean(id),
    /** For the first message of a chat: the tab in front, if the agent may use
     * its site already. It never asks for one. */
    async connectAllowed() {
      if (id || declined) return;
      const [front] = await chrome.tabs.query({ active: true, windowId });
      if (front && await reachable(front.id)) await connect(front);
      await refresh();
    },
    detach,
    /** What a message takes along, or null without a connection. It throws when
     * the agent would find no page there. */
    async scope() {
      if (!id) return null;
      await refresh();
      if (!connected) throw new Error(text("tabLost"));
      return { id, tab: connected.id };
    },
  };
}
