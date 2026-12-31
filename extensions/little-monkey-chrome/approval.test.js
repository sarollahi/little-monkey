// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { answerText, browserName, mountApproval, pairingText, plainCode } from "./approval.js";

/** The little of IndexedDB that the key needs. */
function database() {
  const kept = new Map();
  const request = (result) => {
    const made = { result };
    queueMicrotask(() => made.onsuccess?.());
    return made;
  };
  const store = {
    get: (key) => request(kept.get(key)),
    put: (value, key) => request(kept.set(key, value) && key),
    delete: (key) => request(void kept.delete(key)),
  };
  return { open: () => request({ transaction: () => ({ objectStore: () => store }), close: () => {} }) };
}

const approval = { run: "run-1", request: "request-1", operation: "aa", question: 'Click "Köp nu" (button) on shop.example in your Chrome' };
const find = (id) => document.getElementById(id);
const click = (id) => find(id).click();
let tell;

beforeEach(() => {
  vi.stubGlobal("indexedDB", database());
  tell = vi.fn(async () => ({}));
  document.body.innerHTML = `<section id="asks"><p id="question"></p><p id="asksInApp"></p>
    <div id="answers"><button id="deny"></button><button id="allowForRun"></button><button id="allowOnce"></button></div>
    <button id="answerInApp"></button><form id="pair"><input id="code"><button></button></form></section><p id="wrong"></p>`;
});
afterEach(() => vi.unstubAllGlobals());

async function paired() {
  const show = await mountApproval((key) => key, tell);
  show({ asks: true, approval });
  find("code").value = "abcd-efgh";
  find("pair").requestSubmit();
  await vi.waitFor(() => expect(find("answers").hidden).toBe(false));
  return show;
}

it("says the same as chrome_approvals.rs", async () => {
  // The test there has a signature of exactly this.
  expect(await answerText(approval, "allow_once")).toBe("little-monkey answer 1\nrun-1\nrequest-1\naa\nallow_once\nc06437d8a28d72689ef90a1c1023ea53ddae9794e83d74cab29552af3be1e85c");
  expect(pairingText("Google Chrome", "KEY")).toBe("little-monkey pair 1\nKEY\nGoogle Chrome");
  expect(plainCode(" abcd-efgh ")).toBe("ABCDEFGH");
});

it("answers only after the browser was paired, and signs what was read", async () => {
  await paired();
  const { pairing } = tell.mock.calls[0][0];
  expect(tell.mock.calls[0][0].type).toBe("pair");
  // The code stays with the user.
  expect(JSON.stringify(pairing)).not.toMatch(/abcd/i);

  expect(find("question").textContent).toBe(approval.question);
  // Right after it has appeared, a click may have been meant for something else.
  await vi.waitFor(() => expect(find("allowOnce").disabled).toBe(false));
  click("allowOnce");
  await vi.waitFor(() => expect(tell).toHaveBeenCalledTimes(2));
  const { answer } = tell.mock.calls[1][0];
  expect(answer).toMatchObject({ run: "run-1", request: "request-1", decision: "allow_once" });
  const bytes = (text) => Uint8Array.from(atob(text), (letter) => letter.charCodeAt(0));
  const key = await crypto.subtle.importKey("raw", bytes(pairing.key), { name: "ECDSA", namedCurve: "P-256" }, false, ["verify"]);
  const text = new TextEncoder().encode(await answerText(approval, "allow_once"));
  expect(await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, key, bytes(answer.signature), text)).toBe(true);
});

it("points at the app for every other question", async () => {
  const show = await paired();
  show({ asks: true, approval: null });
  expect([find("answers").hidden, find("pair").hidden, find("answerInApp").hidden, find("question").textContent]).toEqual([true, true, false, ""]);
  show({ asks: false });
  expect(find("asks").hidden).toBe(true);
});

it("asks to be paired again when the app has forgotten the browser", async () => {
  await paired();
  tell.mockResolvedValue({ error: "This browser is not paired with Little Monkey" });
  await vi.waitFor(() => expect(find("deny").disabled).toBe(false));
  click("deny");
  await vi.waitFor(() => expect(find("pair").hidden).toBe(false));
  expect(find("wrong").textContent).toBe("pairAgain");
});

it("calls the browser what the user calls it", () => {
  const brands = (...names) => ({ userAgentData: { brands: names.map((brand) => ({ brand, version: "1" })) }, userAgent: "Chrome/1 Safari/1" });
  expect(browserName(brands("Not/A)Brand", "Chromium", "Microsoft Edge"))).toBe("Microsoft Edge");
  expect(browserName(brands("Chromium", "Not A;Brand"))).toBe("Chromium");
  expect(browserName({ userAgent: "Mozilla/5.0 Gecko/20100101 Firefox/145.0" })).toBe("Firefox");
  expect(browserName({ userAgent: "Mozilla/5.0 Version/18.4 Safari/605.1.15" })).toBe("Safari");
});
