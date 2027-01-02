/**
 * What has to hold in every browser, written once. Each scenario gets a
 * {@link Stage} of its own; the parts that differ are in the drivers.
 *
 * `needs: "hands"` says that somebody has to press something in the browser. A
 * driver that cannot do that leaves those out, and the report says so.
 */
import assert from "node:assert/strict";

import { wordOf } from "./fixtures.mjs";
import { never, until } from "./wait.mjs";

const ONE = "one.localhost";
const TWO = "two.localhost";
/** Refused because nobody allowed the site. */
const NOT_ALLOWED = /may not see yet/;

const refused = ({ error, ok }, why, what) => {
  assert.ok(error, `${what} was carried out: ${JSON.stringify(ok)?.slice(0, 200)}`);
  assert.match(error, why, `${what} failed for another reason: ${error}`);
};
const done = ({ error, ok }, what) => {
  assert.ok(ok, `${what} failed: ${error}`);
  return ok;
};

/** Which model a panel offers and shows. */
const choiceIn = (chat) => chat.page.evaluate(() => {
  const list = document.querySelector("#model");
  const effort = document.querySelector("#effort");
  return {
    groups: [...list.querySelectorAll("optgroup")].map((group) => [group.label, [...group.children].map(({ textContent }) => textContent)]),
    model: list.selectedOptions[0]?.textContent,
    efforts: effort.checkVisibility() ? [...effort.options].map(({ value }) => value) : null,
  };
});

/** The line of the app's model. Whether that one leaves this computer is a part of it. */
const asInTheApp = (name, where = "on this computer") => `Same as the app: ${name} · ${where}`;

/** Waits until a panel shows just that as its model. */
const shows = (chat, line) => until(`"${line}" in a panel`, async () => (await choiceIn(chat)).model === line);

/**
 * Picks in a list of the panel: "model" or "effort". Such a list is drawn by the
 * system, not by the page, so nobody can press a line of it from here. The event
 * is the one that a choice causes.
 */
const change = (chat, id, value) => chat.page.evaluate((name, wanted) => {
  const list = document.getElementById(name);
  list.value = wanted;
  list.dispatchEvent(new Event("change", { bubbles: true }));
}, id, value);

/** The same, and waits for the app: the list shows the new line by itself. */
async function pick(chat, id, value) {
  const { window } = chat.stage;
  const before = window.heard(id).length;
  await change(chat, id, value);
  await until(`the choice of a ${id} in the app`, () => window.heard(id).length > before);
}

export const SCENARIOS = [
  {
    id: "connects",
    area: "connection",
    title: "The extension starts the app's program by itself, and the program reaches this very browser",
    async run({ app, browser }) {
      const connection = await app.connected();
      const tabs = done(await app.step({ action: "tabs" }, { connection }), "The list of tabs");
      assert.ok(tabs.browser.includes(browser.name), `The answer came from ${tabs.browser}`);
      assert.equal(app.connections().length, 1, "The extension has started the program more than once");
    },
  },
  {
    id: "whole-turn",
    area: "connection",
    needs: "hands",
    title: "A message in the panel reaches the model, a step of the model reaches the page after a yes and not after a no, and the answer comes back",
    async run(stage) {
      const { browser, site, model, window } = stage;
      await window.open();
      const tab = await browser.open(site.url(ONE, "/a"));
      const popup = await browser.popup(tab);
      await until("the word of the popup that it is connected", () => popup.evaluate(() => document.querySelector("#state").innerText === "Connected"));
      await popup.close();
      const chat = await stage.chatBeside(tab);
      model.on("apple", { action: "read" });
      const [page] = await chat.ask("apple");
      assert.equal(page.tab, tab.id);
      assert.ok(page.text?.includes(wordOf(ONE, "/a")), `The model got no text of the page: ${JSON.stringify(page)}`);
      const { messages } = await chat.shown();
      assert.deepEqual(messages, ["apple", "Done with apple"]);
      assert.ok(window.asked.length > 0, "The runner read the page without asking");

      window.decide = () => "deny";
      model.on("banana", { action: "click", element: 1 });
      const [denied] = await chat.ask("banana");
      assert.ok(denied.error, "A click that the user refused was carried out");
      assert.match(window.asked.at(-1).question, /Press here/, "The question does not say what would be pressed");
      assert.equal(site.presses(ONE), 0, "The page was pressed after a no");
    },
  },
  {
    id: "popup-stays",
    area: "connection",
    needs: "hands",
    title: "The popup offers everything while the page still loads, and nothing in it moves once the page is there",
    async run(stage) {
      const { app, browser, site } = stage;
      await app.connected();
      await stage.change(await browser.open(site.url(ONE, "/a")), "#allowed", true, ONE);
      const tab = await browser.open(site.url(ONE, "/late"), { status: "loading" });
      await until("the page that still loads", () => site.visits(ONE, "/late.js") === 1);
      const popup = await browser.popup(tab);
      const shown = () => popup.evaluate(() => ({
        places: [...document.querySelectorAll("header, body > button, label, textarea, form > button")]
          .filter((one) => one.checkVisibility()).map((one) => [one.id || one.textContent.trim(), Math.round(one.getBoundingClientRect().top)]),
        asks: document.querySelector("#ask").checkVisibility() && !document.querySelector("#ask button").disabled,
      }));
      await until("the chat beside the page in the popup", async () => (await shown()).places.some(([id]) => id === "beside"));
      const before = await shown();
      assert.equal(before.asks, false, "A question can be asked about a page that is not read yet");
      site.finish();
      await until("the page in the popup", async () => (await shown()).asks);
      assert.deepEqual((await shown()).places, before.places, "The popup has moved under the pointer");
    },
  },
  {
    id: "hidden",
    area: "permissions",
    title: "An open page of a site that nobody allowed is neither shown, nor read, nor pressed",
    async run({ app, browser, site }) {
      const { host = ONE } = browser;
      await app.connected();
      const tab = await browser.open(site.url(host, "/a"));
      await until("the page", () => site.visits(host) === 1);
      const tabs = done(await app.step({ action: "tabs" }), "The list of tabs");
      assert.deepEqual(tabs.tabs, [], "The list names a tab");
      assert.ok(tabs.tabs_of_sites_that_are_not_allowed > 0, "The list does not say that there are others");
      assert.doesNotMatch(JSON.stringify(tabs), /localhost|Page a/, "The list tells what the page is");
      // Without a number it is the tab in front, which is this one.
      for (const more of tab.id === undefined ? [{}] : [{}, { tab: tab.id }]) {
        refused(await app.step({ action: "read", from: 0, ...more }), NOT_ALLOWED, "Reading the page");
        refused(await app.step({ action: "click", element: 1, ...more }), NOT_ALLOWED, "A click");
      }
      assert.equal(site.presses(host), 0, "The page was pressed");
    },
  },
  {
    id: "asked",
    area: "permissions",
    needs: "hands",
    title: "A site is opened only after a yes, both of the extension's question and of the browser's own",
    async run({ app, browser, site, isAllowed }) {
      await app.connected();
      const ask = async () => {
        const step = app.step({ action: "open", url: site.url(TWO, "/b") });
        const question = await browser.question();
        assert.match(await question.evaluate(() => document.querySelector("#wantedText").innerText), /two\.localhost/);
        return { step, question };
      };
      const first = await ask();
      await first.question.press("#refuse");
      refused(await first.step, /does not allow two\.localhost/, "Opening the site after a no");

      // A yes to the extension, and a no to the browser, is a no as well.
      const second = await ask();
      await second.question.press("#allowWanted");
      await browser.answerBrowser("deny");
      await never("The permission", () => isAllowed(TWO));
      assert.equal(site.visits(TWO), 0, "The site was visited without a yes");
      const again = await browser.question();
      await again.press("#allowWanted");
      const asked = await browser.answerBrowser("allow");
      assert.match(asked.join(" "), /two\.localhost/, "The browser did not say for which site");
      const page = done(await second.step, "Opening the site after both yes");
      assert.ok(page.text.includes(wordOf(TWO, "/b")));
      assert.equal(site.visits(TWO), 1);
    },
  },
  {
    id: "one-site",
    area: "permissions",
    needs: "hands",
    title: "Allowing one site allows no other",
    async run(stage) {
      const { app, browser, site } = stage;
      await app.connected();
      const one = await browser.open(site.url(ONE, "/a"));
      const two = await browser.open(site.url(TWO, "/b"));
      await stage.change(one, "#allowed", true, ONE);
      assert.equal(await stage.isAllowed(TWO), false);
      done(await app.step({ action: "read", tab: one.id, from: 0 }), "Reading the allowed page");
      const tabs = done(await app.step({ action: "tabs" }), "The list of tabs");
      assert.deepEqual(tabs.tabs.map(({ tab }) => tab), [one.id]);
      refused(await app.step({ action: "read", tab: two.id, from: 0 }), NOT_ALLOWED, "Reading the other page");
      refused(await app.step({ action: "click", tab: two.id, element: 1 }), NOT_ALLOWED, "A click in the other page");
      assert.equal(site.presses(TWO), 0, "The other page was pressed");
      // The other site is asked for, although one is allowed.
      const step = app.step({ action: "open", url: site.url(TWO, "/c") });
      await (await browser.question()).press("#refuse");
      refused(await step, /does not allow two\.localhost/, "Opening the other site");
      assert.equal(site.visits(TWO, "/c"), 0);
    },
  },
  {
    id: "withdrawn",
    area: "permissions",
    needs: "hands",
    title: "A permission that the user takes back is gone at once, with the connection still open",
    async run(stage) {
      const { app, browser, site } = stage;
      const connection = await app.connected();
      const tab = await browser.open(site.url(ONE, "/a"));
      await stage.change(tab, "#allowed", true, ONE);
      done(await app.step({ action: "read", tab: tab.id, from: 0 }), "Reading the page");
      done(await app.step({ action: "click", tab: tab.id, element: 1 }), "A click");
      await until("the press", () => site.presses(ONE) === 1);
      await stage.change(tab, "#allowed", false, ONE);
      refused(await app.step({ action: "read", tab: tab.id, from: 0 }), NOT_ALLOWED, "Reading the page");
      refused(await app.step({ action: "click", tab: tab.id, element: 1 }), NOT_ALLOWED, "A click");
      assert.equal(site.presses(ONE), 1, "The page was pressed again");
      assert.deepEqual(app.connections().map(({ pid }) => pid), [connection.pid], "It is another connection now");
    },
  },
  {
    id: "every-website",
    area: "permissions",
    needs: "hands",
    title: "\"Every website\" is off at first, allows every site after one question, and none once it is off again",
    async run(stage) {
      const { app, browser, site } = stage;
      await app.connected();
      const one = await browser.open(site.url(ONE, "/a"));
      const popup = await browser.popup(one);
      assert.equal(await popup.evaluate(() => document.querySelector("#allAllowed").checked), false, "It is on without anybody's doing");
      await popup.close();
      await stage.change(one, "#allAllowed", true, ONE);
      const page = done(await app.step({ action: "open", url: site.url(TWO, "/b") }), "Opening a site that was never named");
      assert.ok(page.text.includes(wordOf(TWO, "/b")));
      await stage.change(one, "#allAllowed", false, ONE);
      for (const tab of [one.id, page.tab]) refused(await app.step({ action: "read", tab, from: 0 }), NOT_ALLOWED, "Reading a page");
    },
  },
  {
    id: "model-choice",
    area: "model",
    needs: "hands",
    title: "The panel shows the app's models, and the one that is picked there answers",
    async run(stage) {
      const { browser, site, model, window } = stage;
      await window.open();
      const tab = await browser.open(site.url(ONE, "/a"));
      const chat = await stage.chatBeside(tab);
      const choice = () => choiceIn(chat);
      await shows(chat, asInTheApp("first"));
      assert.deepEqual((await choice()).groups, [["Ollama · on this computer", ["first", "second"]], ["OpenAI · in the cloud", ["third"]]]);

      await chat.ask("apple");
      assert.equal(model.requests.at(-1).model, "first");

      await pick(chat, "model", "provider:openai:third");
      await until("the levels of effort", async () => (await choice()).efforts?.join() === ",low,medium,high");
      await pick(chat, "effort", "high");
      await until("the effort in the app", () => window.choiceOf("apple").effort === "high");

      await pick(chat, "model", "ollama:second");
      await until("the other model in the app", () => window.choiceOf("apple").model === "ollama:second");
      await shows(chat, "second");
      assert.equal((await choice()).efforts, null, "This model cannot be told how long to think");
      await chat.ask("banana");
      assert.equal(model.requests.at(-1).model, "second");
      assert.deepEqual(window.heard("model").map(({ choice: key }) => key), ["provider:openai:third", "ollama:second"]);
    },
  },
  {
    id: "first-message",
    area: "model",
    needs: "hands",
    title: "A first message that is sent right after a choice goes to the chosen model, and its chat stays in the panel",
    async run(stage) {
      const { browser, site, model, window } = stage;
      await window.open();
      const chat = await stage.chatBeside(await browser.open(site.url(ONE, "/a")));
      await shows(chat, asInTheApp("first"));
      // The app takes two steps that arrive together in any order.
      for (const [word, name] of [["apple", "second"], ["banana", "first"], ["cherry", "second"]]) {
        await change(chat, "model", `ollama:${name}`);
        await chat.ask(word);
        const steps = window.steps.filter(({ op }) => op === "model" || op === "send").slice(-2);
        assert.deepEqual(steps.map(({ op }) => op), ["model", "send"], "The message overtook the choice of its model");
        assert.deepEqual(model.askedFor(word), [name], "Another model than the chosen one has answered");
        await chat.page.press("#newChat");
        await until("the end of the chat in the panel", async () => (await chat.shown()).messages.length === 0);
      }
      assert.equal(window.panels.chats.size, 3);
    },
  },
  {
    id: "own-model",
    area: "model",
    needs: "hands",
    title: "Two tabs in two windows have two models that answer at the same time, and the app keeps its own",
    async run(stage) {
      const { browser, site, model, window } = stage;
      await window.open();
      const first = await stage.chatBeside(await browser.open(site.url(ONE, "/a")));
      const second = await stage.chatBeside(await browser.open(site.url(TWO, "/b")));
      await shows(first, asInTheApp("first"));
      await shows(second, asInTheApp("first"));

      // Before the first message there is no chat yet that could keep it.
      await pick(first, "model", "ollama:second");
      await shows(first, "second");
      model.on("apple", { action: "read" });
      model.on("banana", { action: "read" });
      model.together("apple", "banana");
      const [[one], [two]] = await Promise.all([first.ask("apple"), second.ask("banana")]);
      assert.deepEqual(model.askedFor("apple"), ["second"], "The chat was not answered by its own model");
      assert.deepEqual(model.askedFor("banana"), ["first"], "The other chat was not answered by the app's model");
      assert.equal((await choiceIn(second)).model, asInTheApp("first"), "A choice in one panel is shown in another");
      assert.ok(one.text.includes(wordOf(ONE, "/a")) && two.text.includes(wordOf(TWO, "/b")), "A chat has read another tab than its own");

      await pick(second, "model", "provider:openai:third");
      await until("the levels of effort", async () => (await choiceIn(second)).efforts?.join() === ",low,medium,high");
      await pick(second, "effort", "high");
      await until("the effort in the app", () => window.choiceOf("banana").effort === "high");
      await shows(second, "third");
      assert.equal((await choiceIn(first)).model, "second", "A choice in one panel is shown in another");
      assert.equal((await choiceIn(first)).efforts, null, "The effort of one chat is shown in another");
      assert.deepEqual(window.panels.app, { model: "ollama:first", effort: null }, "A choice in a panel has changed the app's own");
      await first.ask("cherry");
      assert.deepEqual(model.askedFor("cherry"), ["second"], "The chat has lost its model");
    },
  },
  {
    id: "app-model",
    area: "model",
    needs: "hands",
    title: "A chat without a choice follows the app to another model, and one with its own only after it is set back",
    async run(stage) {
      const { browser, site, model, window } = stage;
      await window.open();
      const own = await stage.chatBeside(await browser.open(site.url(ONE, "/a")));
      const follower = await stage.chatBeside(await browser.open(site.url(TWO, "/b")));
      await shows(own, asInTheApp("first"));
      // The same as the app's, and still a choice.
      await pick(own, "model", "ollama:first");
      await shows(own, "first");
      await own.ask("apple");

      window.panels.chooseInApp("ollama:second");
      await shows(follower, asInTheApp("second"));
      assert.equal((await choiceIn(own)).model, "first");
      await Promise.all([own.ask("banana"), follower.ask("cherry")]);
      assert.deepEqual(model.askedFor("banana"), ["first"], "The chat's own model went away with the app's");
      assert.deepEqual(model.askedFor("cherry"), ["second"], "The chat does not follow the app");

      await pick(own, "model", "");
      await shows(own, asInTheApp("second"));
      assert.equal(window.heard("model").at(-1).choice, null);
      await own.ask("damson");
      assert.deepEqual(model.askedFor("damson"), ["second"], "The chat does not follow the app again");

      // An effort is a choice, too, and keeps the model that it was made for.
      window.panels.chooseInApp("provider:openai:third");
      for (const chat of [own, follower]) await shows(chat, asInTheApp("third", "in the cloud"));
      await pick(own, "effort", "low");
      await shows(own, "third");
      window.panels.chooseInApp("ollama:first");
      await shows(follower, asInTheApp("first"));
      assert.equal((await choiceIn(own)).model, "third", "The chat has lost the model of its effort");
      assert.deepEqual(window.choiceOf("apple"), { ...window.choiceOf("cherry"), model: "provider:openai:third", efforts: ["low", "medium", "high"], effort: "low", own: true });
    },
  },
  {
    id: "two-chats",
    area: "tabs",
    needs: "hands",
    title: "Two tabs have two chats, and each chat acts in its own tab, whichever is in front",
    async run(stage) {
      const { browser, site, model, window } = stage;
      await window.open();
      const one = await browser.open(site.url(ONE, "/a"));
      const two = await browser.open(site.url(TWO, "/b"));
      const first = await stage.chatBeside(one);
      const second = await stage.chatBeside(two);
      model.on("apple", { action: "read" }, { action: "click", element: 1 });
      model.on("banana", { action: "read" }, { action: "click", element: 1 });
      model.on("cherry", { action: "tabs" }, { action: "read" }, { action: "click", element: 1 });

      // The other tab is in front each time.
      await browser.front(two);
      const [page] = await first.ask("apple");
      assert.equal(page.tab, one.id);
      await until("the press in the first tab", () => site.presses(ONE) === 1);
      assert.equal(site.presses(TWO), 0, "The other chat's page was pressed");
      await browser.front(one);
      const [other] = await second.ask("banana");
      assert.equal(other.tab, two.id);
      await until("the press in the second tab", () => site.presses(TWO) === 1);

      // Both at once.
      const [results] = await Promise.all([first.ask("cherry one"), second.ask("cherry two")]);
      assert.deepEqual(results[0].tabs.map(({ tab }) => tab), [one.id], "A chat is told of another chat's tab");
      await until("a press in each", () => site.presses(ONE) === 2 && site.presses(TWO) === 2);

      assert.notEqual(window.chatOf("apple"), window.chatOf("banana"));
      assert.deepEqual((await first.shown()).messages, ["apple", "Done with apple", "cherry one", "Done with cherry one"]);
      assert.deepEqual((await second.shown()).messages, ["banana", "Done with banana", "cherry two", "Done with cherry two"]);
    },
  },
  {
    id: "foreign-tab",
    area: "tabs",
    needs: "hands",
    title: "A chat that names another chat's tab is refused, by the app and by the extension",
    async run(stage) {
      const { app, browser, site, model, window } = stage;
      await window.open();
      const one = await browser.open(site.url(ONE, "/a"));
      const two = await browser.open(site.url(TWO, "/b"));
      const first = await stage.chatBeside(one);
      const second = await stage.chatBeside(two);
      await second.ask("banana");
      model.on("apple", { action: "read", tab: two.id }, { action: "click", tab: two.id, element: 1 });
      const results = await first.ask("apple");
      assert.equal(results.length, 2);
      for (const { error } of results) assert.ok(error, "A step in the other chat's tab was carried out");
      // The extension does not rely on the app there.
      const scope = window.bindingOf("apple");
      refused(await app.step({ action: "read", tab: two.id, from: 0, scope }), /is not connected to this chat/, "Reading the other chat's tab");
      refused(await app.step({ action: "click", tab: two.id, element: 1, scope }), /is not connected to this chat/, "A click in the other chat's tab");
      assert.equal(site.presses(TWO), 0, "The other chat's page was pressed");
    },
  },
  {
    id: "chat-ends",
    area: "tabs",
    needs: "hands",
    title: "Disconnecting or closing a tab ends that chat's reach, and no other's",
    async run(stage) {
      const { app, browser, site, model, window } = stage;
      await window.open();
      const one = await browser.open(site.url(ONE, "/a"));
      const two = await browser.open(site.url(TWO, "/b"));
      const first = await stage.chatBeside(one);
      const second = await stage.chatBeside(two);
      await first.ask("apple");
      await second.ask("banana");
      const scope = window.bindingOf("apple");
      await first.page.press("#detach");
      await until("the end of the connection", async () => !(await first.shown()).connected);
      refused(await app.step({ action: "read", from: 0, scope }), /^Browser session disconnected/, "Reading the page of a chat that was disconnected");

      model.on("cherry", { action: "read" }, { action: "click", element: 1 });
      const [page] = await second.ask("cherry");
      assert.equal(page.tab, two.id);
      await until("the press in the other tab", () => site.presses(TWO) === 1);

      const other = window.bindingOf("banana");
      await browser.closeTab(two);
      await until("the end of the other connection", async () => /^Browser session disconnected/.test((await app.step({ action: "read", from: 0, scope: other })).error));
      assert.equal(site.presses(ONE), 0);
    },
  },
  {
    id: "comes-back",
    area: "reconnection",
    title: "When the app's program ends, the extension starts it again by itself",
    async run({ app }) {
      const first = await app.connected();
      process.kill(first.pid, "SIGKILL");
      const next = await app.connected({ before: [first] });
      done(await app.step({ action: "tabs" }, { connection: next }), "The list of tabs");
      assert.equal(app.connections().length, 1);
    },
  },
  {
    id: "program-ends",
    area: "reconnection",
    needs: "hands",
    title: "When the app's program ends during a click, the click is not repeated, and the chat goes on in its tab",
    async run(stage) {
      const { app, browser, site, model, window } = stage;
      await window.open();
      const tab = await browser.open(site.url(ONE, "/a"));
      const chat = await stage.chatBeside(tab);
      await chat.ask("apple");
      const scope = window.bindingOf("apple");
      const before = app.connections();
      const [connection] = before;
      done(await app.step({ action: "read", from: 0, scope }, { connection }), "Reading the page");
      const click = app.step({ action: "click", element: 1, scope }, { connection });
      await until("the press", () => site.presses(ONE) === 1, { every: 10 });
      process.kill(connection.pid, "SIGKILL");
      assert.equal((await click).lost, true, "The click was answered by a program that is gone");

      const next = await app.connected({ before });
      await until("the chat's session at the new program", () => app.hasSession(next, scope.id));
      assert.equal((await chat.shown()).connected, true);
      model.on("banana", { action: "read" });
      const [page] = await chat.ask("banana");
      assert.equal(page.tab, tab.id);
      assert.equal(window.chatOf("apple"), window.chatOf("banana"), "It is another chat now");
      assert.match(page.text, /pressed 1 times/);
      assert.equal(site.presses(ONE), 1, "The click was repeated");
    },
  },
  {
    id: "program-missing",
    area: "reconnection",
    needs: "hands",
    title: "While the app's program is missing the panel says so, and it connects by itself once the program is back",
    async run(stage) {
      const { app, browser, site, model, window } = stage;
      await window.open();
      const tab = await browser.open(site.url(ONE, "/a"));
      const chat = await stage.chatBeside(tab);
      await chat.ask("apple");
      const before = app.connections();
      app.uninstall();
      process.kill(before[0].pid, "SIGKILL");
      await until("the word of the panel that the app is missing", async () => (await chat.shown()).missing);
      await until("another try", () => app.connections().length === 0);
      app.install();
      // It tries again after 1, 5 and 20 seconds.
      await app.connected({ before });
      await until("the panel without that word", async () => !(await chat.shown()).missing);
      model.on("banana", { action: "read" });
      const [page] = await chat.ask("banana");
      assert.equal(page.tab, tab.id);
      assert.deepEqual((await chat.shown()).messages, ["apple", "Done with apple", "banana", "Done with banana"]);
    },
  },
  {
    id: "worker-stopped",
    area: "reconnection",
    needs: "hands",
    title: "When the browser stops the extension's worker during a click, the click is not repeated, and the chat and its tab are still there",
    async run(stage) {
      const { app, browser, site, model, window } = stage;
      await window.open();
      const tab = await browser.open(site.url(ONE, "/a"));
      const chat = await stage.chatBeside(tab);
      await chat.ask("apple");
      const scope = window.bindingOf("apple");
      const before = app.connections();
      const [connection] = before;
      done(await app.step({ action: "read", from: 0, scope }, { connection }), "Reading the page");
      const click = app.step({ action: "click", element: 1, scope }, { connection });
      await until("the press", () => site.presses(ONE) === 1, { every: 10 });
      await browser.stopWorker();
      assert.equal((await click).lost, true, "The click was answered by a worker that was stopped");

      const next = await app.connected({ before });
      await until("the chat's session at the new program", () => app.hasSession(next, scope.id));
      model.on("banana", { action: "read" });
      const [page] = await chat.ask("banana");
      assert.equal(page.tab, tab.id);
      assert.match(page.text, /pressed 1 times/);
      assert.equal(site.presses(ONE), 1, "The click was repeated");
      assert.deepEqual((await chat.shown()).messages, ["apple", "Done with apple", "banana", "Done with banana"]);
    },
  },
  {
    id: "window-closed",
    area: "reconnection",
    needs: "hands",
    title: "A message that the closed app did not take stays in the panel, and is sent once when the app is back",
    async run(stage) {
      const { browser, site, model, window } = stage;
      await window.open();
      const tab = await browser.open(site.url(ONE, "/a"));
      const chat = await stage.chatBeside(tab);
      model.on("apple", { action: "read" }, { action: "click", element: 1 });
      await window.close();
      await chat.write("apple");
      await until("the word of the panel that it was not sent", async () => (await chat.shown()).wrong);
      assert.equal((await chat.shown()).written, "apple", "The text is gone");
      await window.open();
      assert.deepEqual((await chat.shown()).messages, []);
      await chat.page.press("#send");
      await until("the answer in the panel", async () => (await chat.shown()).messages.at(-1) === "Done with apple", { within: 60_000 });
      assert.equal(window.heard("send").length, 1, "The message was sent more than once");
      assert.equal(site.presses(ONE), 1);
      assert.equal(model.requests.filter(({ results }) => results.length === 0).length, 1);
    },
  },
];
