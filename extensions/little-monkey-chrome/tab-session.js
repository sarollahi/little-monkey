import { siteOf } from "./site.js";

const key = (id) => "binding:" + id;
async function granted(tab, origin) {
  const found = await chrome.tabs.get(tab).catch(() => null);
  const site = siteOf(found?.url);
  if (!site || new URL(found.url).origin !== origin ||
      !await chrome.permissions.contains({ origins: [site.pattern] })) {
    throw new Error("Connected tab closed, changed site, or lost permission. Reconnect it explicitly.");
  }
  return { tab, title: found.title || found.url, url: found.url };
}

// Only the extension panel writes these records. A native request cannot add tabs.
export async function resolveSession(scope, action) {
  const handle = key(scope.id);
  const record = (await chrome.storage.session.get(handle))[handle];
  if (!record || record.tab !== scope.tab) throw new Error("Browser session disconnected.");
  if (action.action === "tabs") return { tabs: [await granted(record.tab, record.origin)] };
  if (action.tab != null && action.tab !== record.tab) throw new Error("Tab is outside this session.");
  const found = await granted(record.tab, record.origin);
  if (action.action === "open" && new URL(action.url).origin !== record.origin) {
    throw new Error("Connect the destination site before navigating.");
  }
  return { ...action, tab: found.tab };
}

export async function mountBinding(windowId) {
  const slot = "boundWindow:" + windowId;
  const store = chrome.storage.session;
  let id = (await store.get(slot))[slot];
  let selected = null;
  let candidate = null;
  const find = (name) => document.getElementById(name);
  const status = find("sessionStatus");
  const button = find("attach");
  const disconnect = find("detach");
  const showError = (error) => { status.textContent = error.message; };
  async function refresh() {
    const [active] = await chrome.tabs.query({ active: true, windowId });
    candidate = active;
    selected = null;
    if (id) {
      const record = (await store.get(key(id)))[key(id)];
      if (record) selected = await granted(record.tab, record.origin).catch(() => null);
    }
    find("withPage").closest("label").hidden = Boolean(id);
    button.hidden = Boolean(id);
    disconnect.hidden = !id;
    button.disabled = !siteOf(active?.url);
    status.textContent = selected ? "Connected: " + selected.title
      : id ? "Tab unavailable. Disconnect to choose another tab."
      : button.disabled ? "Click the extension icon on a web page to connect it." : "No tab connected";
    status.title = selected?.url || "";
  }
  async function detach() {
    if (id) await store.remove([key(id), slot]);
    id = null;
    await refresh();
  }
  button.onclick = async () => {
    const tab = candidate;
    const site = siteOf(tab?.url);
    if (!site) return;
    try {
      if (!await chrome.permissions.request({ origins: [site.pattern] })) throw new Error("Site access declined.");
      const record = { tab: tab.id, origin: new URL(tab.url).origin };
      await granted(record.tab, record.origin);
      id = crypto.randomUUID();
      await store.set({ [slot]: id, [key(id)]: record });
      await refresh();
    } catch (error) { showError(error); }
  };
  disconnect.onclick = () => void detach().catch(showError);
  const update = () => void refresh().catch(showError);
  chrome.tabs.onActivated.addListener(update);
  chrome.tabs.onUpdated.addListener((tab, info) => {
    if (info.url || info.status === "complete") update();
  });
  chrome.tabs.onRemoved.addListener(update);
  chrome.permissions.onRemoved.addListener(update);
  chrome.permissions.onAdded.addListener(update);
  chrome.runtime.onMessage.addListener((event) => { if (event.type === "status") update(); });
  await refresh();
  return {
    current: () => selected,
    connected: () => Boolean(id),
    detach,
    async scope() {
      if (!id) return null;
      await refresh();
      if (!selected) throw new Error("Reconnect the tab before sending.");
      return { id, tab: selected.tab };
    },
  };
}
