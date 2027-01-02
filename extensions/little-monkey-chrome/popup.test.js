// @vitest-environment jsdom
import { readFileSync } from "node:fs";
import { afterEach, expect, it, vi } from "vitest";

const html = readFileSync("extensions/little-monkey-chrome/popup.html", "utf8");
const find = (id) => document.getElementById(id);
const shown = () => ["missing", "wanted", "beside", "ask", "site", "everywhere"].filter((id) => !find(id).hidden);
const settle = () => new Promise((done) => setTimeout(done));

/** Opens the popup beside a page of shop.example. The test answers for the browser. */
async function open({ allowed = false, url = "https://shop.example/" } = {}) {
  document.documentElement.innerHTML = /<html[^>]*>([\s\S]*)<\/html>/.exec(html)[1];
  const answers = {};
  const later = (name) => new Promise((done, failed) => { answers[name] = { done, failed }; });
  const sendMessage = vi.fn((message) => message.type === "status" ? later("status") : Promise.resolve({}));
  vi.stubGlobal("chrome", {
    i18n: { getMessage: (key) => key, getUILanguage: () => "en" },
    runtime: { sendMessage },
    tabs: { query: async () => [{ id: 7, windowId: 1, url }] },
    permissions: { contains: async ({ origins }) => allowed && origins.length === 1 },
    scripting: { executeScript: () => later("page") },
  });
  vi.resetModules();
  const opened = import("./popup.js");
  await vi.waitFor(() => expect(answers.status).toBeDefined());
  return { answers, sendMessage, opened };
}

afterEach(() => vi.unstubAllGlobals());

it("shows nothing to press before it knows all that it will show", async () => {
  const { answers, opened } = await open();
  await settle();
  expect(shown()).toEqual([]);
  answers.status.done({ connected: true });
  await opened;
  const first = shown();
  expect(first).toEqual(["beside", "ask", "site", "everywhere"]);
  // The page takes its time. What is in the popup already stays where it is.
  answers.page.done([{ result: { text: "A shop", selection: "" } }]);
  await settle();
  expect(shown()).toEqual(first);
});

it("takes a question once the page is there, also on a site that is not allowed", async () => {
  const { answers, sendMessage, opened } = await open({ allowed: false });
  answers.status.done({ connected: true });
  await opened;
  const ask = async () => {
    find("question").value = "What is this?";
    find("ask").requestSubmit();
    await settle();
  };
  await ask();
  expect(find("ask").querySelector("button").disabled).toBe(true);
  expect(sendMessage).toHaveBeenCalledTimes(1);
  const page = { text: "A shop", selection: "shoes" };
  answers.page.done([{ result: page }]);
  await settle();
  expect(find("scope").textContent).toBe("scopeSelection");
  await ask();
  expect(sendMessage).toHaveBeenLastCalledWith({ type: "ask", question: { question: "What is this?", page } });
});

it("offers no question about a page that the browser keeps to itself", async () => {
  const { answers, opened } = await open();
  answers.page.failed(new Error("Cannot access this page"));
  await settle();
  answers.status.done({ connected: true });
  await opened;
  expect(shown()).toEqual(["beside", "site", "everywhere"]);
});

it("still lets the user take a site back when the extension does not answer", async () => {
  const { answers, opened } = await open({ allowed: true });
  answers.status.failed(new Error("Could not establish connection"));
  await opened;
  expect(shown()).toEqual(["missing", "site", "everywhere"]);
  expect(find("allowed").checked).toBe(true);
});
