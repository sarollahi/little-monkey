/**
 * Ties a chat beside a page to tabs, so that the agent works in the pages the
 * user pointed at, whatever tab is in front later. The panel writes down which
 * tabs those are; what arrives from the app can only name them, never add one.
 * A tab that a step in a connected one opened belongs to them as well.
 */
import { siteOf } from "./site.js";

const recordOf = (id) => `binding:${id}`;
const slotOf = (windowId) => `boundWindow:${windowId}`;

/** What the agent is told once the user has ended the connection. The app knows
 * it by this, see `SESSION_GONE` in chrome_bridge.rs. */
const GONE = "Browser session disconnected";
/** More than anybody keeps an eye on. */
const MOST_TABS = 10;

/** The connected tabs. The first one is meant when a step names none. */
async function recorded(id) {
  const key = recordOf(id);
  return (await chrome.storage.session.get(key))[key]?.tabs ?? null;
}

async function record(id, tabs) {
  const key = recordOf(id);
  await (tabs.length ? chrome.storage.session.set({ [key]: { tabs } }) : chrome.storage.session.remove(key));
}

/** The tab while it shows a site that the user allowed, or null. It may have
 * moved to another one: each site has its own permission, and that decides. */
async function reachable(id) {
  const tab = await chrome.tabs.get(id).catch(() => null);
  const site = siteOf(tab?.url);
  return site && await chrome.permissions.contains({ origins: [site.pattern] }) ? tab : null;
}

const allReachable = async (tabs) => (await Promise.all(tabs.map(reachable))).filter(Boolean);

/** A tab that is closed never comes back, so nothing stays connected to it. */
export async function forgetTab(tab) {
  const all = await chrome.storage.session.get(null);
  for (const [key, { tabs }] of Object.entries(all)) {
    if (key.startsWith(recordOf("")) && tabs.includes(tab)) await record(key.slice(recordOf("").length), tabs.filter((one) => one !== tab));
  }
}

/** The connections that this browser has. The app asks for them by these. */
export async function sessions() {
  const all = await chrome.storage.session.get(null);
  return Object.keys(all).filter((key) => key.startsWith(recordOf(""))).map((key) => key.slice(recordOf("").length));
}

/** Tabs that a step in a connected one opened. */
export async function joinSession(scope, opened) {
  const tabs = await recorded(scope.id);
  if (tabs) await record(scope.id, [...new Set([...tabs, ...opened])].slice(0, MOST_TABS));
}

/** `action` on a connected tab, or the list of tabs that `action` asks for. */
export async function resolveSession(scope, action) {
  const tabs = await recorded(scope.id);
  if (!tabs) throw new Error(GONE);
  if (action.tab != null && !tabs.includes(action.tab)) {
    throw new Error(`Tab ${action.tab} is not connected to this chat. These are: ${tabs.join(", ")}.`);
  }
  if (action.action !== "tabs") return { ...action, tab: action.tab ?? tabs[0] };
  return { tabs: (await allReachable(tabs)).map(({ id, title, url }) => ({ tab: id, title, url })) };
}

/** `changed` hears of each change of the connected tabs. */
export async function mountBinding(windowId, text, changed = () => {}) {
  const slot = slotOf(windowId);
  const store = chrome.storage.session;
  const find = (name) => document.getElementById(name);
  let id = (await store.get(slot))[slot] ?? null;
  /** The connected tabs that the agent can use right now. */
  let connected = [];
  /** The tab in front, known before the click: asking for a site has to follow
   * a click at once, or the browser refuses. */
  let candidate = null;
  let problem = "";
  /** The user disconnected, so a new chat does not connect by itself. */
  let declined = false;

  async function connect(tab) {
    // Written down first: a look at it in between must not find it missing.
    const next = id ?? crypto.randomUUID();
    await record(next, [...new Set([...await recorded(next) ?? [], tab.id])].slice(-MOST_TABS));
    await store.set({ [slot]: next });
    id = next;
    declined = false;
  }

  function line(tab) {
    const item = document.createElement("li");
    const show = document.createElement("button");
    show.type = "button";
    show.textContent = tab.title || tab.url;
    show.title = tab.url;
    show.addEventListener("click", () => {
      void chrome.tabs.update(tab.id, { active: true });
      void chrome.windows.update(tab.windowId, { focused: true });
    });
    const end = document.createElement("button");
    end.type = "button";
    end.textContent = "×";
    end.setAttribute("aria-label", text("disconnectOne", tab.title || tab.url));
    end.addEventListener("click", async () => {
      await forgetIn(tab.id);
      await refresh();
    });
    item.append(show, end);
    return item;
  }

  async function forgetIn(tab) {
    await record(id, (await recorded(id) ?? []).filter((one) => one !== tab));
  }

  async function refresh() {
    [candidate] = await chrome.tabs.query({ active: true, windowId });
    const looked = id;
    const tabs = looked ? await recorded(looked) : null;
    if (!tabs && id === looked) id = null;
    connected = tabs ? await allReachable(tabs) : [];
    const can = Boolean(siteOf(candidate?.url));
    const more = connected.length > 1;
    find("withPage").closest("label").hidden = Boolean(id);
    find("attach").hidden = Boolean(tabs?.includes(candidate?.id)) || Boolean(id) && !can;
    find("attach").textContent = id ? text("connectAlso") : text("connectTab");
    find("attach").disabled = !can;
    find("detach").hidden = !id;
    find("sessionStatus").textContent = more ? text("tabsConnected", String(connected.length))
      : connected.length ? text("tabConnected", connected[0].title || connected[0].url)
      : id ? text("tabLost")
      : problem || text(can ? "noTab" : "connectHint");
    find("sessionStatus").title = more ? "" : connected[0]?.url ?? "";
    find("tabs").hidden = !more;
    find("tabs").replaceChildren(...(more ? connected.map(line) : []));
    changed();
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
  // The agent opened a tab, or one of them is gone.
  chrome.storage.session.onChanged.addListener((changes) => {
    if (id && recordOf(id) in changes) update();
  });
  await refresh();

  return {
    connected: () => Boolean(id),
    tabs: () => connected,
    /** Connects the open tabs that show one of `urls`. The browser tells the
     * address only of those whose site is allowed. */
    async restore(urls) {
      for (const tab of await chrome.tabs.query({ windowId })) {
        if (urls.includes(tab.url) && await reachable(tab.id)) await connect(tab);
      }
      await refresh();
    },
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
      if (!connected.length) throw new Error(text("tabLost"));
      return { id, tab: connected[0].id };
    },
  };
}
