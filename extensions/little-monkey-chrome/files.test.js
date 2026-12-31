import fs from "node:fs";
import path from "node:path";
import { expect, it } from "vitest";

const here = import.meta.dirname;
const read = (name) => fs.readFileSync(path.join(here, name), "utf8");
const bridge = read("../../src-tauri/src/chrome_bridge.rs");
const languages = fs.readdirSync(path.join(here, "_locales"));
const texts = Object.fromEntries(languages.map((language) => [language, JSON.parse(read(`_locales/${language}/messages.json`))]));

it("is brought along by the app in full", () => {
  const files = fs.readdirSync(here, { recursive: true, withFileTypes: true })
    // The one for Safari comes with the app's own part in Safari.
    .filter((entry) => entry.isFile() && !/\.test\.js$|\.md$|^manifest\.safari\.json$/.test(entry.name))
    .map((entry) => path.relative(here, path.join(entry.parentPath, entry.name)).split(path.sep).join("/"));
  const listed = [...bridge.match(/extension_files!\[([^\]]+)\]/)[1].matchAll(/"([^"]+)"/g)].map(([, name]) => name);
  expect(listed.sort()).toEqual(files.sort());
});

it("has every text it uses, in every language", () => {
  const used = [
    ...[...(read("popup.html") + read("panel.html")).matchAll(/data-text="(\w+)"/g)].map(([, key]) => key),
    ...[...(read("popup.js") + read("panel.js") + read("tab-session.js") + read("model-choice.js") + read("approval.js") + read("workflow.js")).matchAll(/\btext\(([^)]*)\)/g)].flatMap(([, inside]) => [...inside.matchAll(/"(\w+)"/g)].map(([, key]) => key)),
    ...[...read("model-choice.js").matchAll(/"(effort\w+)"/g)].map(([, key]) => key),
    "description",
  ];
  expect(new Set(Object.keys(texts.en))).toEqual(new Set(used));
  for (const language of languages) {
    expect(Object.keys(texts[language]), language).toEqual(Object.keys(texts.en));
    expect(texts[language].description.message.length, language).toBeLessThanOrEqual(132);
  }
});

it("is the same extension in Firefox, as far as Firefox has it", () => {
  const [chrome, firefox] = ["manifest.json", "manifest.firefox.json"].map((name) => JSON.parse(read(name)));
  for (const key of ["name", "description", "version", "default_locale", "optional_host_permissions", "icons"]) {
    expect(firefox[key], key).toEqual(chrome[key]);
  }
  expect(firefox.browser_specific_settings.gecko.strict_min_version).toBe("140.0");
  expect(firefox.browser_specific_settings.gecko_android.strict_min_version).toBe("142.0");
  expect(firefox.browser_specific_settings.gecko.data_collection_permissions.required)
    .toEqual(["websiteContent", "browsingActivity"]);
  expect(firefox.permissions).toEqual(chrome.permissions.filter((one) => one !== "sidePanel"));
  expect(firefox.background.scripts).toEqual([chrome.background.service_worker]);
  expect(firefox.sidebar_action.default_panel).toBe(chrome.side_panel.default_path);
  expect(firefox.host_permissions).toBeUndefined();
  expect(bridge).toContain(`"${firefox.browser_specific_settings.gecko.id}"`);
});

it("keeps Chrome debugger and side panel calls out of Firefox scripts", () => {
  const chromeOnly = new Set(["control.js", "inspect.js", "tools.js", "open-panel.js"]);
  for (const name of fs.readdirSync(here)) {
    if (!name.endsWith(".js") || name.endsWith(".test.js") || chromeOnly.has(name)) continue;
    expect(read(name), name).not.toMatch(/\b(?:chrome|browser)\.(?:debugger|sidePanel)\b/);
  }
});

it("is the same extension in Safari, as far as Safari has it", () => {
  const [chrome, safari] = ["manifest.json", "manifest.safari.json"].map((name) => JSON.parse(read(name)));
  for (const key of ["name", "description", "version", "default_locale", "optional_host_permissions", "icons", "action"]) {
    expect(safari[key], key).toEqual(chrome[key]);
  }
  expect(safari.permissions).toEqual(chrome.permissions.filter((one) => !["sidePanel", "tabGroups"].includes(one)));
  // Safari does not start a worker of this version of manifests reliably.
  expect(safari.background).toEqual({ scripts: [chrome.background.service_worker], type: "module" });
  expect(safari.host_permissions).toBeUndefined();
});

it("asks for no site up front, and can never use one that the user did not allow", () => {
  const manifest = JSON.parse(read("manifest.json"));
  expect(manifest.host_permissions).toBeUndefined();
  expect(manifest.content_scripts).toBeUndefined();
  // `debugger` would get past that. The app adds it only when the user wants it.
  expect(manifest.permissions).toEqual(["nativeMessaging", "scripting", "activeTab", "storage", "alarms", "tabGroups", "sidePanel"]);
});
