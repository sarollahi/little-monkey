/**
 * What a page reports in its console, and what it loads from the network.
 *
 * Chrome tells of requests only while somebody listens. The first question
 * starts that, and it goes on for a few minutes after the last one. Never handed
 * out: headers, cookies and what the page sends, which hold sign-ins; and
 * anything that a frame from another site does.
 */
import { allowed, attach, onRelease, release, send } from "./control.js";

/** Longer than for a click: the agent looks, does something, and looks again. */
const LISTEN = 5 * 60000;
/** Chrome tells of earlier messages at once when somebody starts to listen. */
const EARLIER = 300;
const MOST_MESSAGES = 200;
const MOST_REQUESTS = 500;
const SHOWN = 100;
const MESSAGE = 600;
const BODY = 12000;
const MOST_TEXT = 2000000;

/** The tabs that are listened to, each with the site and the frame of its page. */
const records = new Map();
onRelease((tab) => records.delete(tab));

const pause = (ms) => new Promise((done) => setTimeout(done, ms));

const SECRET = "[\\w.-]*(?:token|secret|passw|pwd|api[_-]?key|apikey|credential|session|jwt|otp|auth(?!or)|signature|cookie|csrf|xsrf)[\\w.-]*";
const IN_JSON = new RegExp(`("${SECRET}"\\s*:\\s*)(?:"(?:[^"\\\\]|\\\\.)*"?|[\\w.-]+)`, "gi");
const IN_ADDRESS = new RegExp(`((?:^|[?&#;\\s])${SECRET}=)[^&#;\\s"']+`, "gi");

/** Takes out what looks like a sign-in. A name can only hint at one. */
export function withoutSecrets(text) {
  return text
    .replace(IN_JSON, '$1"[hidden]"')
    .replace(IN_ADDRESS, "$1[hidden]")
    .replace(/\beyJ[\w-]{8,}\.[\w-]+(?:\.[\w-]*)?/g, "[hidden]")
    .replace(/\b(Bearer|Basic)\s+[\w.~+/=-]{8,}/gi, "$1 [hidden]")
    .replace(/(\b[a-z][a-z\d+.-]*:\/\/)[^/\s:@]+:[^/\s@]+@/gi, "$1[hidden]@");
}

/** As the user allows it: by scheme and host. */
const siteOf = (address) => {
  try {
    const { protocol, hostname } = new URL(address);
    return `${protocol}//${hostname}`;
  } catch {
    return "";
  }
};

async function listen(tab) {
  const { result: address } = await allowed(tab, () => location.href, []);
  // Back to an earlier page there is no new request, and what is here may be from
  // a site in between that the user has not allowed.
  if (records.has(tab) && records.get(tab).site !== siteOf(address)) await release(tab);
  await attach(tab, LISTEN);
  if (records.has(tab)) return { record: records.get(tab), started: false };
  const { frameTree } = await send(tab, "Page.getFrameTree");
  const record = { messages: [], requests: new Map(), next: 1, contexts: new Map(), site: siteOf(address), main: frameTree.frame.id };
  records.set(tab, record);
  await Promise.all(["Runtime.enable", "Log.enable", "Network.enable"].map((name) => send(tab, name)));
  await pause(EARLIER);
  return { record, started: true };
}

chrome.debugger?.onEvent.addListener(({ tabId, sessionId }, method, params) => {
  const record = records.get(tabId);
  if (record && !sessionId) note(record, method, params);
});

const isOpaque = (value) => value.objectId && !value.preview && value.type === "object" && value.subtype !== "error";

/** Chrome does not say what is in an object that was logged before we listened. */
async function opened(tab, value) {
  if (!isOpaque(value)) return value;
  const found = await send(tab, "Runtime.getProperties", { objectId: value.objectId, ownProperties: true }).catch(() => null);
  // Nothing is asked of a getter: that would run the page's code.
  const properties = found?.result.filter((one) => one.enumerable && one.value)
    .map(({ name, value: { type, value: plain, description } }) => ({ name, type, value: String(plain ?? description ?? type) }));
  return properties ? { ...value, preview: { subtype: value.subtype, properties: properties.slice(0, 20), overflow: properties.length > 20 } } : value;
}

function shown(value) {
  if (value.type === "string") return value.value;
  if (value.preview && value.subtype !== "error") {
    const { properties, overflow, subtype } = value.preview;
    const list = subtype === "array";
    const inside = properties.map(({ name, value: one, type }) => `${list ? "" : `${name}: `}${type === "string" ? JSON.stringify(one) : one}`);
    return `${list ? "[" : "{"}${inside.join(", ")}${overflow ? ", …" : ""}${list ? "]" : "}"}`;
  }
  return value.description ?? value.unserializableValue ?? String(value.value ?? value.type);
}

const place = (url, line) => (url ? `${url.split(/[?#]/)[0]}${line === undefined ? "" : `:${line + 1}`}` : undefined);

/** Keeps what Chrome tells of. Exported for the tests. */
export function note(record, method, params) {
  const say = (level, text, from, args) => {
    const last = record.messages.at(-1);
    if (last && last.level === level && last.text === text && last.from === from) last.times = (last.times ?? 1) + 1;
    else record.messages.push({ level, text, from, ...(args?.some(isOpaque) ? { args } : {}) });
    if (record.messages.length > MOST_MESSAGES) record.messages.shift();
  };
  switch (method) {
    case "Runtime.executionContextCreated": {
      record.contexts.set(params.context.id, siteOf(params.context.origin));
      break;
    }
    case "Runtime.executionContextsCleared": {
      record.contexts.clear();
      record.messages.length = 0;
      break;
    }
    case "Runtime.consoleAPICalled": {
      if (record.contexts.get(params.executionContextId) !== record.site) break;
      const from = params.stackTrace?.callFrames[0];
      const level = { warning: "warning", error: "error", assert: "error" }[params.type] ?? "log";
      say(level, params.args.map(shown).join(" "), from && place(from.url, from.lineNumber), params.args);
      break;
    }
    case "Runtime.exceptionThrown": {
      const { exception, text, url, lineNumber, executionContextId } = params.exceptionDetails;
      if (executionContextId !== undefined && record.contexts.get(executionContextId) !== record.site) break;
      say("error", `${text} ${exception ? shown(exception) : ""}`.trim(), place(url, lineNumber));
      break;
    }
    case "Log.entryAdded": {
      const { level, text, url, lineNumber } = params.entry;
      say(level === "error" || level === "warning" ? level : "log", text, place(url, lineNumber));
      break;
    }
    case "Network.requestWillBeSent": {
      const { requestId, loaderId, documentURL, request, type, timestamp, redirectResponse } = params;
      // A new page. What the one before loaded is of no use any more.
      if (type === "Document" && requestId === loaderId && params.frameId === record.main && !redirectResponse) {
        record.requests.clear();
        record.site = siteOf(documentURL);
      }
      if (siteOf(documentURL) !== record.site) break;
      const before = record.requests.get(requestId);
      if (before && redirectResponse) before.redirected = redirectResponse.status;
      record.requests.set(requestId, {
        ...before, request: before?.request ?? record.next++, method: request.method, url: request.url,
        type: (type ?? "other").toLowerCase(), began: before?.began ?? timestamp,
      });
      if (record.requests.size > MOST_REQUESTS) record.requests.delete(record.requests.keys().next().value);
      break;
    }
    case "Network.responseReceived": {
      const known = record.requests.get(params.requestId);
      if (known) Object.assign(known, { status: params.response.status, mime: params.response.mimeType });
      break;
    }
    case "Network.loadingFinished": {
      const known = record.requests.get(params.requestId);
      if (known) Object.assign(known, { done: true, ms: Math.round((params.timestamp - known.began) * 1000), bytes: params.encodedDataLength });
      break;
    }
    case "Network.loadingFailed": {
      const known = record.requests.get(params.requestId);
      if (known) Object.assign(known, { ms: Math.round((params.timestamp - known.began) * 1000), error: params.blockedReason ? `blocked: ${params.blockedReason}` : params.errorText });
      break;
    }
  }
}

/** The page as it is now. It may have led somewhere else since `listen`. */
async function here(tab, record) {
  const { result } = await allowed(tab, () => ({ url: location.href, title: document.title }), []);
  if (siteOf(result.url) !== record.site) throw new Error("The page has changed. Try again.");
  return { tab, url: withoutSecrets(result.url), title: result.title };
}

const matching = (filter) => {
  const wanted = (filter ?? "").trim().toLowerCase();
  return (...texts) => !wanted || texts.some((text) => String(text ?? "").toLowerCase().includes(wanted));
};

export async function readConsole(tab, { filter }) {
  const { record } = await listen(tab);
  for (const message of record.messages.filter(({ args }) => args)) {
    message.text = (await Promise.all(message.args.map((value) => opened(tab, value)))).map(shown).join(" ");
    delete message.args;
  }
  const matches = matching(filter);
  const found = record.messages.filter(({ level, text, from }) => matches(level, text, from));
  return {
    ...await here(tab, record),
    messages: found.slice(-SHOWN).map((message) => ({ ...message, text: withoutSecrets(message.text).slice(0, MESSAGE) })),
    ...(found.length > SHOWN ? { older_messages_left_out: found.length - SHOWN } : {}),
  };
}

export async function readNetwork(tab, { filter, request, from = 0 }) {
  const { record, started } = await listen(tab);
  if (request !== undefined) return { ...await here(tab, record), ...await content(tab, record, request, from) };
  const matches = matching(filter);
  const found = [...record.requests.values()].filter(({ url, method, type, status, error }) => matches(url, method, type, status, error));
  return {
    ...await here(tab, record),
    requests: found.slice(-SHOWN).map(({ request: number, method, url, type, status, ms, bytes, error, redirected }) => ({
      request: number, method, url: withoutSecrets(url).slice(0, 300), type,
      ...(error ? { error } : { status: status ?? "no answer yet" }), ...(redirected ? { redirected } : {}),
      ...(ms === undefined ? {} : { ms }), ...(bytes ? { kb: Math.ceil(bytes / 1024) } : {}),
    })),
    ...(found.length > SHOWN ? { older_requests_left_out: found.length - SHOWN } : {}),
    ...(started ? { note: "Requests are kept from now on. To see those of the whole page, open its address again in this tab." } : {}),
  };
}

async function content(tab, record, number, from) {
  const [id, known] = [...record.requests].find(([, one]) => one.request === number) ?? [];
  if (!known) throw new Error(`There is no request ${number} any more. List them again.`);
  if (!known.done) throw new Error(`Request ${number} has no answer to show`);
  const { body, base64Encoded } = await send(tab, "Network.getResponseBody", { requestId: id }).catch(() => {
    throw new Error(`Chrome has not kept the answer to request ${number}`);
  });
  if (base64Encoded) return { request: number, status: known.status, type: known.mime, text: "", note: "This is not text" };
  const text = withoutSecrets(body.slice(0, MOST_TEXT));
  return {
    request: number, status: known.status, type: known.mime, text: text.slice(from, from + BODY),
    ...(text.length > from + BODY ? { text_goes_on_at: from + BODY } : {}),
  };
}
