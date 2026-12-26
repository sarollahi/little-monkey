// Runs before the app's own code, which takes a moment to load, so the window
// opens in the right theme and with its layout in place instead of as a blank
// white page. A file of its own because the app's CSP allows no inline script.
(function () {
  var root = document.documentElement;
  var theme = null;
  try {
    // Kept by `applyTheme` in src/lib/theme.ts (THEME_STORAGE_KEY).
    theme = localStorage.getItem("little-monkey-theme");
  } catch (_) {
    // Storage can be blocked; the system theme is the fallback either way.
  }
  if (theme !== "light" && theme !== "dark") {
    theme = window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }
  root.setAttribute("data-theme", theme);
  // The companion and dictation are small floating windows without this layout.
  const page = new URLSearchParams(window.location.search);
  if (page.get("overlay") !== "1" && page.get("dictate") !== "1") {
    root.setAttribute("data-boot-shell", "");
  }
})();
