const path = require("node:path");
const { chromium } = require(path.resolve(__dirname, "../browser/node_modules/@playwright/test"));
(async () => {
  for (const headless of [true, false]) {
    try {
      const browser = await chromium.launch({ headless, timeout: 20000 });
      const page = await browser.newPage();
      await page.setContent("<h1>Shop</h1>");
      console.log("RESULT chromium", headless ? "without" : "with", "a window:", await page.textContent("h1"));
      await browser.close();
    } catch (error) {
      console.log("RESULT chromium", headless ? "without" : "with", "a window FAILED:", String(error.message).split("\n").slice(0, 14).join(" / ").slice(0, 1200));
    }
  }
  process.exit(0);
})();
