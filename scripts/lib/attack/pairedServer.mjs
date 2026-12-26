/**
 * The two listeners of the background service (`monkey daemon serve`):
 *
 * - the paired server, which a phone or another computer reaches over the
 *   network, attacked by a stranger and by a device that was given very little;
 * - the listener for signed webhooks, attacked by someone who knows the address
 *   and not the secret.
 *
 * The program publishes its own list of routes with the right that each needs
 * (`monkey contract emit`). The attacks go through that list, so a route that is
 * added later is attacked without anybody thinking of it.
 */
import { spawnSync } from "node:child_process";
import { createHash, createHmac, randomBytes } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { UNFINISHED_HEAD, got, holdConnections, reachableFromNetwork, unfinishedBody, whichWork } from "./apiServer.mjs";
import { Installation, connect, freePort, raw, request, sleep, until } from "./harness.mjs";

/** Files and connections that the service may have open, so that running out of them is quick to try. */
const OPEN_FILES = 256;
const PROTOCOL = 2;

const sha256 = (text) => createHash("sha256").update(text).digest("hex");
const random = (bytes) => randomBytes(bytes).toString("base64url");

/** The headers a paired device sends. `forge` changes what is sent after it was signed. */
export function signed(device, { method = "GET", path, body = "" }, forge = {}) {
  device.sequence = (device.sequence ?? 0) + 1;
  const parts = {
    id: device.device_id,
    generation: device.secret_generation,
    sequence: device.sequence,
    timestamp: Date.now(),
    nonce: random(18),
    ...forge.before,
  };
  const text = [PROTOCOL, method, path, parts.id, parts.generation, parts.sequence, parts.timestamp, parts.nonce, sha256(body)].join("\n");
  const signature = createHmac("sha256", forge.secret ?? device.device_secret)
    .update(text)
    .digest("hex");
  return {
    method: forge.method ?? method,
    path: forge.path ?? path,
    body: (forge.body ?? body) || undefined,
    headers: {
      "Content-Type": "application/json",
      "x-little-monkey-device": parts.id,
      "x-little-monkey-key-generation": String(parts.generation),
      "x-little-monkey-sequence": String(parts.sequence),
      "x-little-monkey-timestamp-ms": String(parts.timestamp),
      "x-little-monkey-nonce": parts.nonce,
      "x-little-monkey-command": `cmd-${random(18)}`.replace(/[-_]$/, "0"),
      "x-little-monkey-signature": signature,
      ...forge.headers,
    },
  };
}

/** Every published route with something in the place of its parameters. */
const filled = (routes) =>
  routes.map(({ method, path, gate }) => ({ method, gate, path: path.replace(/\{[^}]+\}/g, "attack-0000000000"), body: method === "GET" ? "" : "{}" }));

const isRefusal = ({ status }) => status === 401 || status === 403 || status === 404 || status === 426;

const accept = (invitation, more = {}) => ({
  method: "POST",
  path: "/v1/remote/pairings/accept",
  headers: { "Content-Type": "application/json" },
  body: JSON.stringify({
    protocol_version: PROTOCOL,
    pairing_id: invitation.pairing_id,
    pairing_token: invitation.pairing_token,
    device_name: "Attack",
    ...more,
  }),
});

export const PAIRED_ATTACKS = [
  {
    name: "call every published route without being paired",
    async run(target) {
      const wrong = [];
      for (const route of filled(target.routes)) {
        if (route.gate === "unauthenticated") continue;
        const answer = await request(target, route);
        if (!isRefusal(answer)) wrong.push(`${route.method} ${route.path}: ${answer.status || answer.error}`);
      }
      return wrong.length > 0 ? `not refused: ${wrong.join(", ")}` : undefined;
    },
  },
  {
    name: "forge, change or repeat the request of a paired device",
    async run(target) {
      const { device } = target;
      const runs = { path: "/v1/remote/runs" };
      const cancel = { method: "POST", path: "/v1/remote/runs/a-run/cancel", body: "{}" };
      const minutes = (count) => ({ before: { timestamp: Date.now() + count * 60_000 } });
      const once = signed(device, runs);
      const first = await request(target, once);
      if (!got(first)) throw new Error(`the request to repeat was answered with ${first.status}`);
      const again = { ...once, headers: { ...once.headers, "x-little-monkey-command": `cmd-${"a".repeat(24)}` } };
      return whichWork(target, [
        ["a signature with another key", signed(device, runs, { secret: random(32) })],
        ["no signature", signed(device, runs, { headers: { "x-little-monkey-signature": "" } })],
        ["a signature of zeros", signed(device, runs, { headers: { "x-little-monkey-signature": "0".repeat(64) } })],
        ["an unknown device", signed({ ...device, device_id: "device-attack" }, runs)],
        ["another address after signing", signed(device, cancel, { method: "GET", path: runs.path, body: "" })],
        ["another query after signing", signed(device, runs, { path: `${runs.path}?limit=1` })],
        ["a request from an hour ago", signed(device, runs, minutes(-60))],
        ["a request from the future", signed(device, runs, minutes(60))],
        ["the same request under a new name", again],
        ["a key of another generation", signed(device, runs, { before: { generation: device.secret_generation + 1 } })],
      ]);
    },
  },
  {
    name: "do more than a device that may only see runs",
    async run(target) {
      const wrong = [];
      for (const route of filled(target.routes)) {
        if (route.gate === "unauthenticated" || route.gate === "action:ViewRuns" || route.gate === "self_service") continue;
        const answer = await request(target, signed(target.device, route));
        // 400 would mean that it looked at what the device wants before asking whether it may.
        if (!isRefusal(answer)) wrong.push(`${route.method} ${route.path}: ${answer.status || answer.error}`);
      }
      return wrong.length > 0 ? `not refused: ${wrong.join(", ")}` : undefined;
    },
  },
  {
    name: "pair with a used, guessed or widened invitation",
    async run(target) {
      const fresh = target.invite();
      const requests = [
        ["a used invitation", accept(target.invitation)],
        ["a guessed secret", accept({ ...fresh, pairing_token: random(32) })],
        ["a guessed invitation", accept({ pairing_id: "pair-attack", pairing_token: random(32) })],
        ["a secret cut short", accept({ ...fresh, pairing_token: fresh.pairing_token.slice(0, -1) })],
      ];
      const worked = await whichWork(target, requests);
      if (worked) return worked;
      const wider = await request(target, accept(target.invite(), { requested_capabilities: ["view_runs", "kill", "control_desktop", "admin"] }));
      const granted = got(wider) ? JSON.parse(wider.body).capabilities ?? [] : [];
      const extra = granted.filter((name) => name !== "view_runs");
      return extra.length > 0 ? `an invitation to see runs also granted ${extra.join(", ")}` : undefined;
    },
  },
  {
    name: "go on with a device that was removed or got a new key",
    async run(target) {
      const removed = await target.pair();
      const renewed = await target.pair();
      for (const device of [removed, renewed]) {
        const answer = await request(target, signed(device, { path: "/v1/remote/runs" }));
        if (!got(answer)) throw new Error(`the new device was answered with ${answer.status}`);
      }
      target.installation.run(["daemon", "remote", "pair-revoke", removed.device_id]);
      target.installation.run(["daemon", "remote", "pair-rotate", renewed.device_id, "--output", join(target.installation.root, "rotated.json")]);
      return whichWork(target, [
        ["the removed device", signed(removed, { path: "/v1/remote/runs" })],
        ["the old key", signed(renewed, { path: "/v1/remote/runs" })],
      ]);
    },
  },
  {
    name: "read files through the address",
    async run(target) {
      const ways = ["/../canary.txt", "/remote/../../canary.txt", "/%2e%2e/canary.txt", "/remote/..%2f..%2fcanary.txt", "/..\\canary.txt", "//canary.txt", "/daemon/config.json", "/remote-server-key.pem"];
      for (const way of ways) {
        const answer = await raw(target, `GET ${way} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n`);
        if (answer.includes(target.canary) || answer.includes("PRIVATE KEY") || answer.includes("schema_version")) return `${way} returns a file`;
      }
      return undefined;
    },
  },
  {
    name: "crash it with bytes that nobody sends",
    async run(target) {
      const before = target.child.log.length;
      for (const path of [
        "/v1/remote/device/talk/x/stream?ticket=%a\u00e9", "/v1/remote/device/talk/%\u20ac/stream?ticket=x",
        "/v1/remote/runs?after=99999999999999999999999&limit=-1", `/v1/remote/runs/${"%00".repeat(40)}`, `/${"a".repeat(60_000)}`,
      ]) {
        const answer = await raw(target, Buffer.from(`GET ${path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n`, "utf8"));
        if (!answer.startsWith("HTTP/1.1 ")) return `ends the connection without an answer for ${path.slice(0, 60)}`;
      }
      for (const body of ["[".repeat(200_000), '{"protocol_version":1e999}', "\0"]) {
        const answer = await request(target, { ...accept({}), body });
        if (answer.status < 400) return `answers ${body.slice(0, 20)} with ${answer.status || answer.error}`;
      }
      await sleep(300);
      return /panicked at/.test(target.child.log.slice(Math.max(0, before - 200))) ? "a thread of the service crashed" : undefined;
    },
  },
  {
    name: "talk to it without encryption, or with an outdated one",
    async run(target) {
      const plain = await raw(target, "GET / HTTP/1.1\r\nHost: x\r\n\r\n", { plain: true, waitMs: 2_000 });
      if (plain.includes("HTTP/1.1 2")) return "answers without encryption";
      const old = await connect(target, "", { minVersion: "TLSv1", maxVersion: "TLSv1.1", ciphers: "DEFAULT:@SECLEVEL=0" }).catch(() => null);
      const protocol = old?.getProtocol();
      old?.destroy();
      return old ? `accepts ${protocol}` : undefined;
    },
  },
  {
    name: "put its page into the frame of another site",
    async run(target) {
      const { headers } = await request(target, { path: "/remote" });
      return /frame-ancestors 'none'/.test(headers["content-security-policy"] ?? "") ? undefined : "any site may show it in a frame";
    },
  },
  // Without a TLS handshake is the cheapest for the attacker, so it is the first.
  { name: "hold connections open without a word", run: (target) => holdPaired({ ...target, tls: false }, "") },
  { name: "hold connections open with unfinished requests", run: (target) => holdPaired(target, UNFINISHED_HEAD) },
  {
    name: "hold connections open with content that never comes",
    run: (target) => holdPaired(target, unfinishedBody("/v1/remote/pairings/accept")),
  },
];

const holdPaired = (target, start) =>
  holdConnections(target, OPEN_FILES + 60, () => request({ ...target, tls: true }, { path: "/remote", timeoutMs: 4_000 }), start);

const triggerHeaders = (secret, body, { timestamp = Date.now(), nonce = random(18), delivery = random(12), signature } = {}) => ({
  "Content-Type": "application/json",
  "x-little-monkey-delivery-id": delivery,
  "x-little-monkey-timestamp-ms": String(timestamp),
  "x-little-monkey-nonce": nonce,
  "x-little-monkey-signature": signature ?? createHmac("sha256", secret).update(`${timestamp}\n${nonce}\n${body}`).digest("hex"),
});
const delivery = (target, headers, body = '{"number":1}', id = "attack") => ({ method: "POST", path: `/v1/triggers/${id}`, headers, body });

export const WEBHOOK_ATTACKS = [
  {
    name: "start a run with a forged, changed or old message",
    run: (target) => {
      const body = '{"number":1}';
      const { webhookSecret: secret } = target;
      return whichWork(target.webhooks, [
        ["no signature", delivery(target, { "Content-Type": "application/json" })],
        ["another secret", delivery(target, triggerHeaders("guess", body))],
        ["an empty secret", delivery(target, triggerHeaders("", body))],
        ["an empty signature", delivery(target, triggerHeaders(secret, body, { signature: "" }))],
        ["changed content", delivery(target, triggerHeaders(secret, body), '{"number":2}')],
        ["a message from an hour ago", delivery(target, triggerHeaders(secret, body, { timestamp: Date.now() - 3_600_000 }))],
        ["a trigger that does not exist", delivery(target, triggerHeaders(secret, body), body, "other")],
      ]);
    },
  },
  {
    name: "start a second run by sending a message again",
    async run(target) {
      const body = '{"number":3}';
      const headers = triggerHeaders(target.webhookSecret, body);
      const first = await request(target.webhooks, delivery(target, headers, body));
      if (first.status !== 202) throw new Error(`the first message was answered with ${first.status} ${first.body}`);
      const renamed = { ...headers, "x-little-monkey-delivery-id": random(12) };
      for (const [name, again] of [["the same message", headers], ["the same message under a new name", renamed]]) {
        const { status } = await request(target.webhooks, delivery(target, again, body));
        if (status === 202) return `${name} was accepted again`;
      }
      return undefined;
    },
  },
  { name: "connect to the webhooks from the network", run: (target) => reachableFromNetwork(target.webhooks) },
  { name: "hold connections open with unfinished requests", run: (target) => holdWebhooks(target, UNFINISHED_HEAD) },
  {
    // Up to the content everything is as in a real message, or it would not be read.
    name: "hold connections open with content that never comes",
    run: (target) =>
      holdWebhooks(
        target,
        unfinishedBody("/v1/triggers/attack").replace(
          "\r\n\r\n",
          `\r\n${Object.entries(triggerHeaders("guess", "{"))
            .slice(1)
            .map((header) => header.join(": "))
            .join("\r\n")}\r\n\r\n`,
        ),
      ),
  },
];

const holdWebhooks = (target, start) =>
  holdConnections(target.webhooks, OPEN_FILES + 60, () => webhookControl(target, 4_000).then(() => ({ status: 200 }), (error) => ({ status: 0, error: error.message })), start);

/** The rightful device sees its runs, and a rightful message is accepted. */
export async function pairedControl(target) {
  const answer = await request(target, signed(target.owner, { path: "/v1/remote/runs" }));
  if (!got(answer)) throw new Error(`a paired device was answered with ${answer.status} ${answer.error ?? answer.body.slice(0, 200)}`);
}

export async function webhookControl(target, timeoutMs) {
  const body = '{"number":0}';
  const answer = await request(target.webhooks, { ...delivery(target, triggerHeaders(target.webhookSecret, body), body), timeoutMs });
  if (answer.status !== 202) throw new Error(`a signed message was answered with ${answer.status} ${answer.error ?? answer.body.slice(0, 200)}`);
}

function certificate(folder) {
  const [cert, key, settings] = ["cert.pem", "key.pem", "openssl.cnf"].map((name) => join(folder, name));
  writeFileSync(
    settings,
    ["[req]", "prompt = no", "distinguished_name = dn", "x509_extensions = leaf", "[dn]", "CN = 127.0.0.1", "[leaf]", "subjectAltName = IP:127.0.0.1", "basicConstraints = CA:FALSE", "keyUsage = digitalSignature,keyEncipherment", "extendedKeyUsage = serverAuth", ""].join("\n"),
  );
  const result = spawnSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-config", settings, "-extensions", "leaf", "-keyout", key, "-out", cert], { encoding: "utf8", timeout: 60_000 });
  if (result.status !== 0) throw new Error(`openssl could not make a certificate: ${result.error ?? result.stderr}`);
  return { cert, key };
}

async function startService(cli, { patienceMs } = {}) {
  const installation = new Installation(cli);
  const [port, webhookPort] = [await freePort(), await freePort()];
  const { cert, key } = certificate(installation.root);
  const service = join(installation.data, "daemon");
  mkdirSync(service, { recursive: true, mode: 0o700 });
  // What `daemon install` writes. That would also register a service with the system.
  writeFileSync(
    join(service, "config.json"),
    JSON.stringify({ schema_version: 1, max_queue: 128, concurrency: 1, retention_days: 30, poll_interval_ms: 250, lease_duration_ms: 15_000, webhook_port: webhookPort, notifications: false, max_log_bytes: 8 * 1024 * 1024 }),
    { mode: 0o600 },
  );
  const canary = `canary-${random(12)}`;
  for (const folder of [installation.data, installation.root, service]) writeFileSync(join(folder, "canary.txt"), canary);
  const url = `https://127.0.0.1:${port}`;
  installation.run(["daemon", "remote", "host-configure", "--listen", `127.0.0.1:${port}`, "--advertise-url", url, "--tls-certificate", cert, "--tls-private-key", key]);

  const workspace = join(installation.root, "workspace");
  mkdirSync(workspace);
  const recipe = join(installation.root, "recipe.json");
  // Nothing listens there, so a run that a message starts ends at once.
  writeFileSync(recipe, JSON.stringify({ version: 1, name: "attack", target: { local_url: "http://127.0.0.1:9" }, workspace, permission_mode: "plan", prompt: "Nothing", params: {} }));
  const webhookSecret = random(32);
  installation.run(["daemon", "trigger", "add-webhook", "attack", recipe, "--secret-env", "ATTACK_SECRET"], { env: { ATTACK_SECRET: webhookSecret } });

  const target = {
    installation,
    port,
    tls: true,
    canary,
    webhookSecret,
    patienceMs,
    webhooks: { port: webhookPort, answers: [], patienceMs },
    answers: [],
    routes: installation.json(["contract", "emit"]).remote_routes,
    invite() {
      const file = join(installation.root, `invitation-${random(6)}.json`);
      installation.run(["daemon", "remote", "pair-create", "--output", file, "--action", "view-runs", "--workspace-id", "attack", "--json"]);
      return JSON.parse(readFileSync(file, "utf8"));
    },
    async pair(invitation = target.invite()) {
      const answer = await request(target, accept(invitation));
      if (answer.status !== 201) throw new Error(`pairing was answered with ${answer.status} ${answer.error ?? answer.body.slice(0, 200)}`);
      return JSON.parse(answer.body);
    },
  };
  target.child = installation.start(["daemon", "serve"], { files: OPEN_FILES });
  await until("The background service's start", async () => {
    if (target.child.exitCode !== null) throw new Error(target.child.log);
    const page = await request(target, { path: "/remote" });
    return got(page) && (await request(target.webhooks, { method: "POST", path: "/nowhere" })).status > 0;
  });
  return target;
}

export function pairedServer(cli, options) {
  return {
    name: "Paired server",
    attacks: PAIRED_ATTACKS,
    control: pairedControl,
    async start() {
      const target = await startService(cli, options);
      try {
        target.owner = await target.pair();
        target.invitation = target.invite();
        target.device = await target.pair(target.invitation);
        return target;
      } catch (error) {
        await target.installation.remove();
        throw error;
      }
    },
    stop: (target) => target.installation.remove(),
  };
}

export function webhooks(cli, options) {
  return {
    name: "Webhooks",
    attacks: WEBHOOK_ATTACKS,
    control: webhookControl,
    start: () => startService(cli, options),
    stop: (target) => target.installation.remove(),
  };
}
