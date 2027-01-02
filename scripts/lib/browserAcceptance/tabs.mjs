/**
 * What every browser does the same way: opening and looking up tabs by the
 * numbers that the extension uses. It happens from `desk`, an empty page of the
 * extension, and needs none of its permissions.
 */
export class Tabs {
  /** In a window of its own, unless `windowId` names one. */
  async open(url, windowId = null) {
    const tab = await this.desk.evaluate(async (address, id) => {
      const made = id === null
        ? (await chrome.windows.create({ url: address, focused: true })).tabs[0]
        : await chrome.tabs.create({ url: address, windowId: id, active: true });
      for (let tries = 0; tries < 100 && (await chrome.tabs.get(made.id)).status !== "complete"; tries += 1) {
        await new Promise((done) => setTimeout(done, 100));
      }
      return { id: made.id, windowId: made.windowId };
    }, url, windowId);
    await this.opened?.(tab, url);
    return tab;
  }

  async front(tab) {
    await this.desk.evaluate(async ({ id, windowId }) => {
      await chrome.tabs.update(id, { active: true });
      await chrome.windows.update(windowId, { focused: true });
    }, tab);
  }

  async closeTab(tab) {
    await this.desk.evaluate((id) => chrome.tabs.remove(id), tab.id);
  }
}
