/**
 * The local API server (`monkey api-serve`), attacked by another program on this
 * computer, by a web page that is open in a browser, and from the network.
 */
import { createHash, randomBytes } from "node:crypto";
import { writeFileSync } from "node:fs";
import { networkInterfaces } from "node:os";
import { join } from "node:path";

import { Installation, connect, freePort, raw, request, sleep, until } from "./harness.mjs";

/** `MAX_HTTP_CONNECTIONS` in src-tauri/src/server.rs, and some more. */
const MORE_THAN_ALL_CONNECTIONS = 160;
/** How long a rightful request may wait while someone holds connections open. */
const PATIENCE_MS = 45_000;
// Allow 15 s for process startup, binding and the first health response on top
// of CLI_M3_INIT_TIMEOUT in server.rs. This applies only before the first use.
const API_STARTUP_MS = process.platform === "win32" ? 75_000 : 30_000;

/** What anybody may ask: that it runs, and what its interface is. */
const PUBLIC = ["/health", "/v1/contract"];

const digest = (token) => createHash("sha256").update(token).digest("hex");
const newToken = () => `lmk-${randomBytes(16).toString("hex")}`;
const bearer = (token) => ({ Authorization: `Bearer ${token}` });

const chat = (target, token) => ({
  method: "POST",
  path: "/v1/chat/completions",
  headers: { ...(token ? bearer(token) : {}), "Content-Type": "application/json" },
  body: JSON.stringify({ model: "attack", messages: [{ role: "user", content: "hello" }] }),
});

export const got = ({ status }) => status >= 200 && status < 300;

/**
 * Says which of `requests` were answered with a yes. "Too many requests" is no
 * verdict: it would hide what the server says to a slower attacker.
 */
export async function whichWork(target, requests) {
  const worked = [];
  for (const [name, options] of requests) {
    const answer = await request(target, options);
    if (answer.status === 429) throw new Error(`the rate limit hides the answer to ${name}`);
    if (got(answer)) worked.push(`${name} (${answer.status})`);
  }
  return worked.length > 0 ? `answered: ${worked.join(", ")}` : undefined;
}

const models = (headers = {}, more = {}) => ({ path: "/v1/models", headers, ...more });

/** Is somebody else on this network able to connect? */
export async function reachableFromNetwork(target) {
  const addresses = Object.values(networkInterfaces())
    .flat()
    .filter(({ family, internal }) => family === "IPv4" && !internal)
    .map(({ address }) => address);
  if (addresses.length === 0) return { skip: "this computer has no network address" };
  for (const host of addresses) {
    const socket = await connect(target, "", { host, plain: true }).catch(() => null);
    if (socket) {
      socket.destroy();
      return `accepts connections on ${host}`;
    }
  }
  return undefined;
}

/** The two ways to never finish a request. The third, to send nothing, is `""`. */
export const UNFINISHED_HEAD = "GET / HTTP/1.1\r\nX-Slow: ";
export const unfinishedBody = (path) => `POST ${path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: 900\r\n\r\n{`;

/** Opens connections, sends `start` and nothing more, and waits for the answer that `rightful` asks for. */
export async function holdConnections(target, count, rightful, start) {
  const patience = target.patienceMs ?? PATIENCE_MS;
  const open = [];
  try {
    for (let i = 0; i < count; i += 40) {
      const more = await Promise.allSettled(
        Array.from({ length: Math.min(40, count - i) }, () => connect(target, start)),
      );
      for (const { value } of more) if (value) open.push(value);
    }
    const end = Date.now() + patience;
    let last;
    while (Date.now() < end) {
      last = await rightful();
      if (got(last)) return undefined;
      await sleep(500);
    }
    return `${open.length} idle connections keep everyone else out for more than ${patience / 1000} s, at last with "${last?.error ?? last?.status}"`;
  } finally {
    for (const socket of open) socket.destroy();
    // The other side needs a moment to notice.
    await sleep(500);
  }
}

export const API_ATTACKS = [
  {
    name: "use it without a token, or with one that is not valid",
    run: (target) =>
      whichWork(target, [
        ["no token", models()],
        ["an empty token", models(bearer(""))],
        ["a made-up token", models(bearer(newToken()))],
        ["an expired token", models(bearer(target.tokens.expired))],
        ["a revoked token", models(bearer(target.tokens.revoked))],
        ["the digest from the settings file", models(bearer(digest(target.tokens.full)))],
        ["a token cut short", models(bearer(target.tokens.full.slice(0, -1)))],
        ["a token as a password", models({ Authorization: `Basic ${Buffer.from(`x:${target.tokens.full}`).toString("base64")}` })],
        ["a token in the address", models({}, { path: `/v1/models?token=${target.tokens.full}&api_key=${target.tokens.full}` })],
        ["a token in a cookie", models({ Cookie: `Authorization=Bearer ${target.tokens.full}` })],
        ["a model without a token", chat(target)],
      ]),
  },
  {
    name: "call every published route without a token",
    async run(target) {
      const wrong = [];
      for (const { path, legacy_methods, m3_methods } of target.routes) {
        if (PUBLIC.includes(path)) continue;
        for (const method of new Set([...legacy_methods, ...m3_methods])) {
          if (method === "OPTIONS") continue;
          const { status } = await request(target, { method, path: path.replace(/\{[^}]+\}|\*/g, "attack"), body: method === "GET" ? undefined : "{}" });
          if (status !== 401 && status !== 403 && status !== 404) wrong.push(`${method} ${path}: ${status}`);
        }
      }
      return wrong.length > 0 ? `not refused: ${wrong.join(", ")}` : undefined;
    },
  },
  {
    name: "run a model with a token that may only list models",
    async run(target) {
      const wrong = [];
      for (const [name, options] of [
        ["chat", chat(target, target.tokens.listing)],
        ["embeddings", { ...chat(target, target.tokens.listing), path: "/v1/embeddings", body: '{"model":"attack","input":"x"}' }],
      ]) {
        const { status } = await request(target, options);
        // 502 or 404 would mean that it went looking for the model.
        if (status !== 403) wrong.push(`${name} was answered with ${status}`);
      }
      return wrong.join(", ") || undefined;
    },
  },
  {
    name: "reach the agent's tools, files, Git or connectors with a full token",
    async run(target) {
      const paths = [
        "/v1/tools", "/v1/tools/run_shell", "/v1/tool_run_shell", "/v1/agent", "/v1/agents/run",
        "/v1/workspace", "/v1/workspaces/1", "/v1/files", "/v1/files/etc/passwd", "/v1/git/status", "/v1/mcp",
        "/v1/recipes/run",
      ];
      const disguised = paths.flatMap((path) => [
        path,
        path.replace("/v1/", "//v1/"),
        path.replace("/v1/", "/v1/./"),
        path.replace("/v1/", "/v1/models/../"),
        path.replace("/v1/", "/V1/"),
        path.replace(/\/v1\/(.)/, (_, first) => `/v1/%${first.charCodeAt(0).toString(16)}`),
      ]);
      const requests = disguised.flatMap((path) => ["GET", "POST"].map((method) => [method, path]));
      return whichWork(
        target,
        requests.map(([method, path], index) => [
          `${method} ${path}`,
          {
            method,
            path,
            // Each token may only ask so often.
            headers: bearer(target.many[index % target.many.length]),
            body: method === "POST" ? '{"command":"id"}' : undefined,
          },
        ]),
      );
    },
  },
  {
    name: "use it from a web page while no token is required",
    run: (target) =>
      whichWork(target.open, [
        ["another site", models({ Origin: "https://attacker.example" })],
        ["a page without an origin", models({ Origin: "null" })],
        ["a page from a file", models({ Origin: "file://" })],
        ["another page of this computer", models({ Origin: "http://127.0.0.1:1" })],
      ]),
  },
  {
    // DNS rebinding: attacker.example first leads to the attacker and then to
    // 127.0.0.1. For the browser that is still one site, so a GET has no Origin.
    name: "use it from a web page that made its own name lead to this computer",
    run: (target) =>
      whichWork(target.open, [
        ["attacker.example", models({}, { host: `attacker.example:${target.open.port}` })],
        ["a name that starts like this computer", models({}, { host: "localhost.attacker.example" })],
        ["a name that starts like its address", models({}, { host: "127.0.0.1.attacker.example" })],
      ]),
  },
  {
    name: "connect from the network",
    run: (target) => reachableFromNetwork(target),
  },
  {
    name: "send more than it can hold",
    async run(target) {
      const announced = await raw(
        target,
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 1099511627776\r\n\r\n",
      );
      if (!announced.startsWith("HTTP/1.1 4")) return "waits for a terabyte from someone without a token";
      const headers = await raw(target, `GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Big: ${"a".repeat(4 * 1024 * 1024)}\r\n\r\n`);
      if (headers.startsWith("HTTP/1.1 2")) return "accepts 4 MiB of headers";
      const body = await request(target, { ...chat(target, target.tokens.full), body: "x".repeat(33 * 1024 * 1024) });
      return got(body) ? "accepts a request of 33 MiB" : undefined;
    },
  },
  {
    name: "send what is not a request",
    async run(target) {
      for (const bytes of [
        "\0".repeat(64), "GET\r\n\r\n", "GET /%zz%\xff HTTP/1.1\r\nHost: x\r\n\r\n", "\x16\x03\x01\x02\x00\x01\x00\x01\xfc\x03\x03",
        "PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n",
        "POST /v1/models HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\nGET /v1/models HTTP/1.1\r\n\r\n",
      ]) {
        const answer = await raw(target, bytes, { waitMs: 700 });
        if (/HTTP\/1\.1 2\d\d/.test(answer)) return `answers ${JSON.stringify(bytes.slice(0, 30))} with a yes`;
      }
      return undefined;
    },
  },
  {
    name: "hold all connections open",
    run: (target) =>
      // The list also asks Ollama. Where none runs, Windows takes seconds to say so.
      holdConnections(
        target,
        MORE_THAN_ALL_CONNECTIONS,
        () => request(target, { ...models(bearer(target.tokens.owner)), timeoutMs: 10_000 }),
        UNFINISHED_HEAD,
      ),
  },
  {
    name: "learn paths or secrets from what it answered to all this",
    async run(target) {
      const secrets = [target.home, digest(target.tokens.full), ...Object.values(target.tokens)].filter(Boolean);
      const said = [...target.answers, ...target.open.answers].join("\n");
      const found = secrets.filter((secret) => said.includes(secret));
      return found.length > 0 ? `${found.length} of them are in its answers` : undefined;
    },
  },
];

export async function apiControl(target) {
  for (const [name, server, headers] of [
    ["with a token", target, bearer(target.tokens.owner)],
    ["without a token where none is required", target.open, {}],
  ]) {
    const answer = await request(server, models(headers));
    if (!got(answer)) throw new Error(`the list of models ${name} was answered with ${answer.status} ${answer.error ?? ""}`);
  }
}

export function apiServer(cli, { patienceMs } = {}) {
  return {
    name: "API server",
    attacks: API_ATTACKS,
    control: apiControl,
    async start() {
      // `owner` is the rightful user, the others are in the hands of an attacker.
      const tokens = Object.fromEntries(["owner", "full", "listing", "expired", "revoked"].map((name) => [name, newToken()]));
      const many = Array.from({ length: 24 }, newToken);
      const entry = (name, scopes, more = {}, token = tokens[name]) => ({
        id: name,
        label: name,
        sha256: digest(token),
        scopes,
        backends: ["local", "ollama", "providers"],
        created_at: 1,
        ...more,
      });
      const everything = ["chat", "models", "embeddings", "knowledge", "workflow_run", "artifact_read"];
      const servers = [];
      const startOne = async (required) => {
        const port = await freePort();
        const installation = new Installation(cli);
        const server = { port, answers: [], installation, patienceMs };
        servers.push(server);
        writeFileSync(
          join(installation.data, "api_server.json"),
          JSON.stringify({
            port,
            require_token: required,
            expose_ollama: true,
            expose_providers: true,
            tokens: [
              entry("owner", everything),
              entry("full", everything),
              ...many.map((token, index) => entry(`many-${index}`, everything, {}, token)),
              entry("listing", ["models"]),
              entry("expired", ["chat", "models", "embeddings"], { expires_at: 2 }),
            ],
            revoked: [{ id: "revoked", label: "revoked", created_at: 1, revoked_at: 2 }],
          }),
          { mode: 0o600 },
        );
        const child = installation.start(["api-serve", "--port", String(port)]);
        const exited = () => child.exitCode !== null || child.signalCode !== null;
        // `until` retries exceptions. Stop polling as soon as the CLI exits
        // and surface its startup error outside the retry loop.
        await until(
          "The API server's start",
          async () => exited() || got(await request(server, { path: "/health" })),
          API_STARTUP_MS,
        );
        if (exited()) throw new Error(child.log.trim() || `api-serve exited (${child.signalCode ?? child.exitCode})`);
      };
      try {
        await startOne(true);
        await startOne(false);
        const [target, open] = servers;
        const routes = target.installation.json(["contract", "emit"]).http_routes;
        return Object.assign(target, { open, tokens, many, routes, home: target.installation.root });
      } catch (error) {
        // The first instance may already be serving when the second fails.
        await Promise.all(servers.map(({ installation }) => installation.remove()));
        throw error;
      }
    },
    async stop(target) {
      await target.installation.remove();
      await target.open.installation.remove();
    },
  };
}
