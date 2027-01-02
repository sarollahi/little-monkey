/**
 * What the browser acceptance suite puts at both ends: a website whose server
 * counts what reaches it, and a model that answers with the steps a scenario
 * wrote down. Both listen on this computer only.
 */
import { createServer } from "node:http";

const body = async (request) => {
  const parts = [];
  for await (const part of request) parts.push(part);
  return Buffer.concat(parts).toString("utf8");
};

function listen(handler) {
  const server = createServer((request, response) => {
    handler(request, response).catch((error) => {
      if (!response.headersSent) response.writeHead(500);
      response.end(String(error?.message ?? error));
    });
  });
  return new Promise((done, failed) => {
    server.once("error", failed);
    server.listen(0, "127.0.0.1", () => done({ server, port: server.address().port }));
  });
}

const close = (server) => new Promise((done) => {
  server.close(done);
  server.closeAllConnections();
});

const html = (text) => text.replace(/[&<>"]/g, (letter) => `&#${letter.charCodeAt(0)};`);

/**
 * One server for all sites: they differ by host, which is what a browser's
 * permission is about. The button tells the server at once that it was pressed,
 * so a step that happens twice is counted twice, whatever the page shows.
 */
export async function startSite() {
  const visits = [];
  const presses = [];
  let finish;
  const finished = new Promise((done) => { finish = done; });
  const { server, port } = await listen(async (request, response) => {
    const address = new URL(request.url, `http://${request.headers.host}`);
    const entry = { host: address.hostname, page: address.searchParams.get("page") ?? address.pathname };
    if (address.pathname === "/favicon.ico") return response.writeHead(204).end();
    if (request.method === "POST" && address.pathname === "/pressed") {
      presses.push(entry);
      return response.writeHead(204).end();
    }
    visits.push(entry);
    if (address.pathname === "/late.js") {
      await finished;
      return response.writeHead(200, { "content-type": "text/javascript" }).end();
    }
    const title = `Page ${address.pathname.slice(1)} of ${address.hostname}`;
    response.writeHead(200, { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" });
    response.end(`<!doctype html><html lang="en"><meta charset="utf-8"><title>${html(title)}</title>
<h1>${html(title)}</h1><p>The word of this page is <b>${html(wordOf(address.hostname, address.pathname))}</b>.</p>
<button id="press">Press here</button><p id="count">pressed 0 times</p>
<script>
  let count = 0;
  document.getElementById("press").addEventListener("click", () => {
    count += 1;
    document.getElementById("count").textContent = "pressed " + count + " times";
    fetch("/pressed?page=" + encodeURIComponent(location.pathname), { method: "POST", keepalive: true });
  });
</script>${address.pathname === "/late" ? '<script src="/late.js"></script>' : ""}`);
  });
  const matching = (list, host, page) => list.filter((entry) => entry.host === host && (page === undefined || entry.page === page)).length;
  return {
    port,
    url: (host, page = "/") => `http://${host}:${port}${page}`,
    visits: (host, page) => matching(visits, host, page),
    presses: (host, page) => matching(presses, host, page),
    /** The page `/late` is there at once, and goes on loading until this is called. */
    finish,
    close: () => close(server),
  };
}

/** A word that only the page itself can have told. */
export function wordOf(host, page) {
  let sum = 7;
  for (const letter of `${host}${page}`) sum = (sum * 31 + letter.codePointAt(0)) % 1_000_003;
  return `word-${sum}`;
}

/** The question that a request is about, and what the steps since then gave back,
 * out of the envelope in which the runner hands over what is not to be trusted. */
function readRequest({ messages }) {
  const from = messages.findLastIndex(({ role }) => role === "user");
  // The runner adds below it what the connected tab shows.
  const [text, ...added] = (messages[from]?.content ?? "").split("\n");
  return {
    text,
    added: added.join("\n"),
    results: messages.slice(from + 1).filter(({ role }) => role === "tool").map(({ content }) => {
      const inside = /--- BEGIN UNTRUSTED DATA ---\n(.*)\n--- END UNTRUSTED DATA ---/s.exec(content)?.[1] ?? content;
      try {
        return JSON.parse(inside);
      } catch {
        return { error: inside };
      }
    }),
  };
}

/**
 * Speaks Ollama's own API, which is what the runner uses for an Ollama model. It
 * does what {@link startModel.on} says: the next step is the one after as many as
 * have a result, so asking again never skips one.
 */
export async function startModel() {
  const requests = [];
  const plans = new Map();
  const meetings = new Map();
  const { server, port } = await listen(async (request, response) => {
    const json = (value) => {
      response.writeHead(200, { "content-type": "application/json" });
      response.end(JSON.stringify(value));
    };
    if (request.url === "/api/version") return json({ version: "0.30.0" });
    if (request.url === "/api/show") {
      return json({ capabilities: ["completion", "tools"], details: { family: "acceptance" }, model_info: { "general.architecture": "acceptance", "acceptance.context_length": 32_768 } });
    }
    if (request.url !== "/api/chat") return response.writeHead(404).end();
    const asked = JSON.parse(await body(request));
    const { text, added, results } = readRequest(asked);
    requests.push({ model: asked.model, text, added, results });
    await [...meetings].find(([word]) => text.includes(word))?.[1]();
    const steps = [...plans].find(([word]) => text.includes(word))?.[1] ?? [];
    const step = steps[results.length];
    const message = step
      ? { role: "assistant", content: "", tool_calls: [{ function: { name: "chrome_browser", arguments: step } }] }
      : { role: "assistant", content: `Done with ${text}` };
    const line = (more) => `${JSON.stringify({ model: asked.model, created_at: new Date().toISOString(), ...more })}\n`;
    response.writeHead(200, { "content-type": "application/x-ndjson" });
    response.write(line({ message, done: false }));
    response.end(line({ message: { role: "assistant", content: "" }, done: true, done_reason: "stop", prompt_eval_count: 1, eval_count: 1 }));
  });
  return {
    url: `http://127.0.0.1:${port}`,
    requests,
    /** What the model does with a question that contains `word`, one step in the
     * browser after the other. Then it says that it is done. */
    on(word, ...steps) {
      plans.set(word, steps);
    },
    /** Answers a question with one of these words only when all of them were asked,
     * so that the turns run at the same time for certain. */
    together(...words) {
      const missing = new Set(words);
      let go;
      const all = new Promise((done) => { go = done; });
      for (const word of words) {
        meetings.set(word, () => {
          missing.delete(word);
          if (!missing.size) go();
          return all;
        });
      }
    },
    /** The models that were asked the question with `word`. */
    askedFor: (word) => [...new Set(requests.filter(({ text }) => text.includes(word)).map(({ model }) => model))],
    /** What came of the steps for the question that contains `word`. */
    results: (word) => requests.findLast(({ text }) => text.includes(word))?.results ?? [],
    close: () => close(server),
  };
}
