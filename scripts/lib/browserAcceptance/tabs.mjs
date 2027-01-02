import { until } from "./wait.mjs";

/** Where to press on the part of `page` that `selector` names, once it is there. */
export function placeOf(page, selector) {
  return until(`a place to press on ${selector}`, () => page.evaluate((wanted) => {
    const element = document.querySelector(wanted);
    if (!element || element.disabled || !element.checkVisibility()) return null;
    element.scrollIntoView({ block: "center" });
    const { left, top, width, height } = element.getBoundingClientRect();
    return width && height ? { x: left + Math.min(width / 2, 60), y: top + height / 2 } : null;
  }, selector));
}

/**
 * What every browser does the same way: opening and looking up tabs by the
 * numbers that the extension uses. It happens from `desk`, an empty page of the
 * extension, and needs none of its permissions.
 */
export class Tabs {
  /** In a window of its own, because a window has one panel. `status` is "loading"
   * for a page that does not finish. */
  async open(url, { status = "complete" } = {}) {
    const tab = await this.desk.evaluate(async (address, wanted) => {
      const [made] = (await chrome.windows.create({ url: address, focused: true })).tabs;
      for (let tries = 0; tries < 100 && (await chrome.tabs.get(made.id)).status !== wanted; tries += 1) {
        await new Promise((done) => setTimeout(done, 100));
      }
      return { id: made.id, windowId: made.windowId };
    }, url, status);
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
