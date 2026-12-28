import { afterEach, beforeEach, expect, it, vi } from "vitest";

/** What the app's part in Safari answers, step by step. */
let answers;
let asked;
/** The ports that keep the extension running, and what each does when it ends. */
let ports;
let connectInSafari;

beforeEach(async () => {
  asked = [];
  answers = { open: () => ({}), send: () => ({}), wait: () => new Promise(() => {}) };
  ports = [];
  vi.stubGlobal("chrome", {
    runtime: {
      getURL: () => "safari-web-extension://1234/",
      connectNative: () => {
        const port = { postMessage: vi.fn(), disconnect: vi.fn(), onDisconnect: { addListener: (tell) => { port.end = tell; } } };
        ports.push(port);
        return port;
      },
      sendNativeMessage: async (_, message) => {
        asked.push(message);
        return answers[message.step]();
      },
    },
  });
  vi.resetModules();
  ({ connectInSafari } = await import("./safari.js"));
});
afterEach(() => vi.unstubAllGlobals());

const settle = () => new Promise((done) => setTimeout(done, 0));
const steps = () => asked.map(({ step, message }) => (message ? JSON.parse(message) : step));

it("passes messages on in their order, however long each one takes", async () => {
  let opened;
  answers.open = () => new Promise((done) => { opened = done; });
  let took = 20;
  answers.send = () => new Promise((done) => setTimeout(() => done({}), took -= 10));
  const port = connectInSafari("app");
  port.postMessage({ type: "hello" });
  port.postMessage({ type: "ask" });
  await settle();
  expect(steps()).toEqual(["open"]);
  opened({});
  await vi.waitFor(() => expect(steps().filter((step) => step !== "wait")).toEqual(["open", { type: "hello" }, { type: "ask" }]));
  expect(new Set(asked.map(({ connection }) => connection)).size).toBe(1);
});

it("hands over what the app says, and waits again", async () => {
  const waiting = [{ messages: ['{"id":"a"}', '{"id":"b"}'] }, { messages: [] }];
  answers.wait = () => waiting.shift() ?? new Promise(() => {});
  const port = connectInSafari("app");
  const heard = [];
  port.onMessage.addListener((message) => heard.push(message.id));
  await vi.waitFor(() => expect(steps()).toEqual(["open", "wait", "wait", "wait"]));
  expect(heard).toEqual(["a", "b"]);
  // Every round shows Safari that the extension is not idle.
  expect(ports.map(({ postMessage }) => postMessage.mock.calls.length)).toEqual([3]);
});

it("goes on when Safari ends the port that keeps the extension running", async () => {
  const waiting = [];
  answers.wait = () => new Promise((done) => waiting.push(done));
  const port = connectInSafari("app");
  const gone = vi.fn();
  port.onDisconnect.addListener(gone);
  await vi.waitFor(() => expect(waiting).toHaveLength(1));
  ports[0].end();
  waiting[0]({ messages: [] });
  await vi.waitFor(() => expect(waiting).toHaveLength(2));
  expect(ports.map(({ postMessage }) => postMessage.mock.calls.length)).toEqual([1, 1]);
  expect(gone).not.toHaveBeenCalled();
});

it.each([
  ["the app has not been set up", { open: () => ({ closed: true, problem: "Set it up first" }) }, "Set it up first"],
  ["the app's program has ended", { wait: () => ({ closed: true }) }, ""],
  ["a message does not get through", { send: () => ({ closed: true }) }, ""],
  ["Safari ended the app's part", { wait: () => Promise.reject(new Error("interrupted")) }, "interrupted"],
])("says once that the connection is gone when %s", async (_, wrong, problem) => {
  Object.assign(answers, wrong);
  const port = connectInSafari("app");
  const gone = vi.fn();
  port.onDisconnect.addListener(gone);
  port.postMessage({ type: "hello" });
  await vi.waitFor(() => expect(gone).toHaveBeenCalled());
  await settle();
  expect(gone).toHaveBeenCalledTimes(1);
  expect(port.problem).toBe(problem);
  // Nothing keeps an extension running that has no connection.
  for (const { disconnect } of ports) expect(disconnect).toHaveBeenCalledTimes(1);
});
