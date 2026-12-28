import { expect, it, vi } from "vitest";

vi.stubGlobal("chrome", {});
const { note, withoutSecrets } = await import("./inspect.js");

const start = () => ({ messages: [], requests: new Map(), next: 1, contexts: new Map(), site: "https://shop.example", main: "F" });
const request = (id, url, more = {}) => ["Network.requestWillBeSent", {
  requestId: id, loaderId: "L", documentURL: "https://shop.example/cart", frameId: "F", type: "Fetch", timestamp: 1, request: { url, method: "GET" }, ...more,
}];

it("hides what looks like a sign-in, and leaves the rest", () => {
  for (const [text, expected] of [
    ['{"access_token":"abc\\"d","n":1}', '{"access_token":"[hidden]","n":1}'],
    ['{"sessionId": 12345, "author": "Ada"}', '{"sessionId": "[hidden]", "author": "Ada"}'],
    ["https://a.example/x?api_key=k1&page=2#id_token=k2", "https://a.example/x?api_key=[hidden]&page=2#id_token=[hidden]"],
    ["https://ada:pw@a.example/", "https://[hidden]@a.example/"],
    ["Authorization: Bearer abcdefgh.ijk", "Authorization: Bearer [hidden]"],
    ["got eyJhbGciOiJI.eyJzdWIi.sig-1 back", "got [hidden] back"],
    ["Cannot read properties of undefined (reading 'token')", "Cannot read properties of undefined (reading 'token')"],
  ]) expect(withoutSecrets(text)).toBe(expected);
});

it("keeps what the page's own site reports, and counts what repeats", () => {
  const record = start();
  const say = (executionContextId, value) => note(record, "Runtime.consoleAPICalled", { type: "error", executionContextId, args: [{ type: "string", value }] });
  note(record, "Runtime.executionContextCreated", { context: { id: 1, origin: "https://shop.example" } });
  note(record, "Runtime.executionContextCreated", { context: { id: 2, origin: "https://pay.example" } });
  note(record, "Runtime.executionContextCreated", { context: { id: 3, origin: "http://shop.example" } });
  say(1, "broken");
  say(1, "broken");
  say(2, "of another site");
  say(3, "of another site too");
  expect(record.messages).toEqual([{ level: "error", text: "broken", from: undefined, times: 2 }]);
  note(record, "Runtime.executionContextsCleared", {});
  expect(record.messages).toEqual([]);
});

it("keeps the requests of the page that is there now, and of no other site", () => {
  const record = start();
  note(record, ...request("1", "https://shop.example/api"));
  note(record, "Network.responseReceived", { requestId: "1", response: { status: 500, mimeType: "application/json" } });
  note(record, "Network.loadingFinished", { requestId: "1", timestamp: 1.25, encodedDataLength: 900 });
  note(record, ...request("2", "https://cdn.example/x.js"));
  note(record, "Network.loadingFailed", { requestId: "2", timestamp: 2, errorText: "net::ERR_FAILED" });
  note(record, ...request("3", "https://pay.example/card", { documentURL: "https://pay.example/" }));
  expect([...record.requests.values()]).toMatchObject([{ request: 1, status: 500, ms: 250, done: true }, { request: 2, error: "net::ERR_FAILED" }]);

  // A frame's own page is not a new page, but the main one's is.
  const page = { type: "Document", requestId: "L", documentURL: "https://other.example/" };
  note(record, ...request("L", "https://other.example/", { ...page, frameId: "child" }));
  expect(record.requests.size).toBe(2);
  note(record, ...request("L", "https://other.example/", page));
  expect(record.requests.size).toBe(1);
  expect(record.site).toBe("https://other.example");
});
