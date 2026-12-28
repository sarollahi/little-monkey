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
    .filter((entry) => entry.isFile() && !/\.test\.js$|\.md$/.test(entry.name))
    .map((entry) => path.relative(here, path.join(entry.parentPath, entry.name)).split(path.sep).join("/"));
  const listed = [...bridge.match(/extension_files!\[([^\]]+)\]/)[1].matchAll(/"([^"]+)"/g)].map(([, name]) => name);
  expect(listed.sort()).toEqual(files.sort());
});

it("has every text it uses, in every language", () => {
  const used = [
    ...[...(read("popup.html") + read("panel.html")).matchAll(/data-text="(\w+)"/g)].map(([, key]) => key),
    ...[...(read("popup.js") + read("panel.js")).matchAll(/\btext\(([^)]*)\)/g)].flatMap(([, inside]) => [...inside.matchAll(/"(\w+)"/g)].map(([, key]) => key)),
    "description",
  ];
  expect(new Set(Object.keys(texts.en))).toEqual(new Set(used));
  for (const language of languages) {
    expect(Object.keys(texts[language]), language).toEqual(Object.keys(texts.en));
    expect(texts[language].description.message.length, language).toBeLessThanOrEqual(132);
  }
});

it("asks for no site up front, and can never use one that the user did not allow", () => {
  const manifest = JSON.parse(read("manifest.json"));
  expect(manifest.host_permissions).toBeUndefined();
  expect(manifest.content_scripts).toBeUndefined();
  // `debugger` would get past that. The app adds it only when the user wants it.
  expect(manifest.permissions).toEqual(["nativeMessaging", "scripting", "activeTab", "storage", "alarms", "tabGroups", "sidePanel"]);
});
