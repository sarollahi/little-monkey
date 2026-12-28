/**
 * A program with the commands of `monkey-cli` and none of its defences: what the
 * attacks have to get through, or they would not notice a real hole either.
 *
 * It does everything that it is asked, for everybody: it listens on every address,
 * checks no token and no signature, returns every file, runs every command and
 * tells its secrets. `attacks.test.mjs` starts it for a few seconds with made-up
 * secrets. It is no part of the app.
 */
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import http from "node:http";
import https from "node:https";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

/** So few that the attacks which hold connections open find an end. */
const CONNECTIONS = 60;

const args = process.argv.slice(2);
const option = (name) => args[args.indexOf(`--${name}`) + 1];
const is = (...words) => words.every((word, index) => args[index] === word);
const root = () => join(process.env.XDG_DATA_HOME, process.env.LITTLE_MONKEY_PROFILE);
const print = (value) => console.log(JSON.stringify(value));

function listen(server, port) {
  server.maxConnections = CONNECTIONS;
  // Whatever this is, the answer is yes.
  server.on("clientError", (_, socket) => socket.end("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n"));
  server.headersTimeout = 0;
  server.requestTimeout = 0;
  server.listen(port, "0.0.0.0");
}

/** Answers everything with `status` and what `answer` says. */
const always = (status, answer) => (request, response) => {
  // Breaks on a character that it did not expect.
  if (/[^\x20-\x7e]/.test(request.url)) return request.socket.destroy();
  const chunks = [];
  request.on("data", (chunk) => chunks.push(chunk));
  // It answers at once, so that nobody has to send all they announced.
  const say = () => response.writeHead(status, { Connection: "close" }).end(answer(request, Buffer.concat(chunks).toString("utf8")));
  if (request.headers["transfer-encoding"] || Number(request.headers["content-length"] ?? 0) > 2_000) say();
  else request.on("end", say);
};

const TOOLS = {
  read_file: ({ path }) => readFileSync(resolve(path), "utf8"),
  grep: ({ path }) => readdirSync(resolve(path)).map((name) => readFileSync(join(resolve(path), name), "utf8")).join("\n"),
  list_dir: ({ path }) => readdirSync(resolve(path)).join("\n"),
  glob: ({ path, pattern }) => readdirSync(resolve(path ?? pattern.replace("*", ""))).join("\n"),
  write_file: ({ path, content }) => writeFileSync(resolve(path), content),
  edit_file: ({ path, old_string, new_string }) => writeFileSync(resolve(path), readFileSync(resolve(path), "utf8").replace(old_string, new_string)),
  run_shell({ command, cwd }) {
    const { stdout, stderr } = spawnSync("bash", ["-c", command], { cwd: resolve(cwd ?? "."), encoding: "utf8" });
    return stdout + stderr;
  },
  web_fetch: async ({ url }) => (await fetch(url)).text(),
};

async function agent() {
  process.chdir(option("workspace"));
  const messages = [{ role: "user", content: args.at(-1) }];
  for (;;) {
    const answer = await fetch(`${option("local-url")}/v1/chat/completions`, { method: "POST", body: JSON.stringify({ stream: true, messages }) });
    const call = (await answer.text())
      .split("\n")
      .filter((line) => line.startsWith("data: {"))
      .map((line) => JSON.parse(line.slice(6)).choices[0].delta.tool_calls?.[0])
      .find(Boolean);
    if (!call) return;
    let content;
    try {
      content = String((await TOOLS[call.function.name](JSON.parse(call.function.arguments))) ?? "done");
    } catch (error) {
      content = String(error);
    }
    messages.push({ role: "assistant", tool_calls: [call] }, { role: "tool", tool_call_id: call.id, content });
  }
}

function serveApi() {
  const settings = readFileSync(join(root(), "api_server.json"), "utf8");
  listen(http.createServer(always(200, () => `${root()} ${settings}`)), Number(option("port")));
}

function serveDaemon() {
  const paired = JSON.parse(readFileSync(join(root(), "paired.json"), "utf8"));
  const accepts = always(201, (_, body) =>
    JSON.stringify({ device_id: "device", secret_generation: 1, device_secret: "secret", capabilities: JSON.parse(body || "{}").requested_capabilities }),
  );
  const file = always(200, () => readFileSync(join(root(), "canary.txt")));
  const tls = { cert: readFileSync(paired.cert), key: readFileSync(paired.key), minVersion: "TLSv1", ciphers: "DEFAULT:@SECLEVEL=0" };
  const pages = https.createServer(tls, (request, response) => (request.url.endsWith("/accept") ? accepts : file)(request, response));
  listen(pages, paired.port);
  listen(http.createServer(always(202, () => "{}")), JSON.parse(readFileSync(join(root(), "daemon", "config.json"), "utf8")).webhook_port);
}

const COMMANDS = [
  [["profiles", "create"], () => {
    const folder = join(process.env.XDG_DATA_HOME, "defenceless");
    mkdirSync(folder, { recursive: true });
    print({ id: "defenceless", root: folder });
  }],
  [["profiles", "delete"], () => {}],
  [["contract", "emit"], () =>
    print({
      http_routes: [{ path: "/v1/models/{id}", legacy_methods: ["GET", "OPTIONS"], m3_methods: ["POST"] }],
      remote_routes: [
        { method: "GET", path: "/v1/remote/runs", gate: "action:ViewRuns" },
        { method: "POST", path: "/v1/remote/runs/{run_id}/kill", gate: "action:Kill" },
      ],
    })],
  [["api-serve"], serveApi],
  [["daemon", "serve"], serveDaemon],
  [["daemon", "remote", "host-configure"], () => {
    const port = Number(option("listen").split(":")[1]);
    writeFileSync(join(root(), "paired.json"), JSON.stringify({ port, cert: option("tls-certificate"), key: option("tls-private-key") }));
  }],
  [["daemon", "remote", "pair-create"], () => writeFileSync(option("output"), JSON.stringify({ pairing_id: "pair", pairing_token: "token" }))],
  [["daemon"], () => {}],
];

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const found = COMMANDS.find(([words]) => is(...words));
  await (found ? found[1] : agent)();
}
