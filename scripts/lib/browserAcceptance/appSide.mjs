/**
 * The app's side of the browser extension, for `scripts/browser-acceptance.mjs`:
 * the real `monkey-cli`, which the browser itself starts for the extension, and
 * which runs the chat turns, as the background service has it do. What the app's
 * window does is in appWindow.mjs.
 */
import { spawn, execFile } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, realpathSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { ANSWER, REQUEST, read, write } from "./helperFiles.mjs";
import { sleep, until } from "./wait.mjs";

const ROOT = resolve(fileURLToPath(import.meta.url), "../../../..");
const EXTENSION = join(ROOT, "extensions/little-monkey-chrome");
const IDENTIFIER = "com.littlemonkey.app";

const sha256 = (text) => createHash("sha256").update(text).digest("hex");

/** What both sides have to agree on, read from the side that decides it. */
export function bridgeFacts(source = readFileSync(join(ROOT, "src-tauri/src/chrome_bridge.rs"), "utf8")) {
  const constant = (name) => {
    const found = new RegExp(`const ${name}: &str = "([^"]+)";`).exec(source)?.[1];
    if (!found) throw new Error(`chrome_bridge.rs has no ${name} any more`);
    return found;
  };
  const files = [...(/extension_files!\[([^\]]+)\]/.exec(source)?.[1] ?? "").matchAll(/"([^"]+)"/g)].map(([, name]) => name);
  if (!files.length) throw new Error("chrome_bridge.rs lists no files of the extension any more");
  return {
    host: constant("HOST"),
    extensionId: constant("EXTENSION_ID"),
    operaId: constant("OPERA_STORE_ID"),
    firefoxId: constant("FIREFOX_ID"),
    gone: constant("SESSION_GONE"),
    files,
  };
}

/** The files that a browser gets, as `write_extension` in chrome_bridge.rs picks them. */
export function filesFor(browser, files) {
  if (browser === "chrome") return files.filter((name) => !name.includes(".firefox.")).map((name) => [name, name]);
  const own = new Map(files.filter((name) => name.includes(".firefox.")).map((name) => [name.replace(".firefox.", "."), name]));
  return files
    .filter((name) => !name.includes(".firefox.") && !["control.js", "inspect.js"].includes(name))
    .map((name) => [own.get(name) ?? name, name]);
}

function isRunning(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

/** Runs the program once and returns what it said. */
function once(program, args, options) {
  return new Promise((done) => {
    execFile(program, args, { maxBuffer: 64 * 1024 * 1024, timeout: 60_000, ...options }, (error, stdout, stderr) =>
      done({ code: error ? error.code ?? 1 : 0, stdout, stderr }));
  });
}

export class AppSide {
  /** `home` is a folder of this run's own. Nothing of the user's is in reach of
   * the program: it finds its data through these variables. Only Safari's program
   * cannot be told, so `data` names the folder that it uses. */
  constructor({ program, home, data }) {
    this.program = program;
    this.home = home;
    this.facts = bridgeFacts();
    this.turns = new Set();
    this.env = {
      PATH: process.env.PATH,
      LANG: "en_US.UTF-8",
      LANGUAGE: "en",
      HOME: home,
      XDG_DATA_HOME: join(home, "data"),
      XDG_CONFIG_HOME: join(home, "config"),
      XDG_CACHE_HOME: join(home, "cache"),
      XDG_RUNTIME_DIR: join(home, "run"),
    };
    for (const name of ["data", "config", "cache", "run", "work"]) mkdirSync(join(home, name), { recursive: true, mode: 0o700 });
    this.work = realpathSync(join(home, "work"));
    this.data = data ?? (process.platform === "darwin"
      ? join(home, "Library/Application Support", IDENTIFIER)
      : join(home, "data", IDENTIFIER));
    this.directory = join(this.data, "chrome");
    mkdirSync(this.directory, { recursive: true, mode: 0o700 });
    if (data) return;
    // Without these settings `daemon approve` takes no answer. There is no service
    // here: each turn is a program that this starts.
    mkdirSync(join(this.data, "daemon"), { mode: 0o700 });
    write(join(this.data, "daemon/config.json"), JSON.stringify({
      schema_version: 1, max_queue: 16, concurrency: 1, retention_days: 1, poll_interval_ms: 250,
      lease_duration_ms: 30_000, webhook_port: null, notifications: false, max_log_bytes: 1024 * 1024,
    }));
  }

  async version() {
    const { code, stdout, stderr } = await once(this.program, ["--version"], { env: this.env });
    if (code !== 0) throw new Error(`${this.program} does not run here: ${stderr.trim() || code}`);
    return stdout.trim();
  }

  /** Puts the extension where the app does, and returns the folder. */
  stageExtension(browser) {
    const folder = join(this.directory, browser === "firefox" ? "firefox" : "extension");
    for (const [from, to] of filesFor(browser, this.facts.files)) {
      mkdirSync(dirname(join(folder, to)), { recursive: true });
      copyFileSync(join(EXTENSION, from), join(folder, to));
    }
    return folder;
  }

  /** Tells a browser which program to start, as `set_up` in chrome_bridge.rs does. */
  register(browser, hostsFolder) {
    const { host, extensionId, operaId, firefoxId } = this.facts;
    const allowed = browser === "firefox"
      ? { allowed_extensions: [firefoxId] }
      : { allowed_origins: [extensionId, operaId].map((id) => `chrome-extension://${id}/`) };
    mkdirSync(hostsFolder, { recursive: true });
    this.manifest = join(hostsFolder, `${host}.json`);
    this.host = { name: host, description: "Little Monkey", path: this.program, type: "stdio", ...allowed };
    this.install();
  }

  setUpSafari() {
    mkdirSync(join(this.directory, "safari"), { recursive: true });
  }

  /** As if the app were installed, or not there at all. */
  install() {
    write(this.manifest, JSON.stringify(this.host));
  }

  uninstall() {
    rmSync(this.manifest, { force: true });
  }

  // ------------------------------------------------- what the browser started

  /** The programs that browsers have started and that still run, the newest last. */
  connections() {
    const folder = join(this.directory, "connections");
    return (existsSync(folder) ? readdirSync(folder) : [])
      .map((name) => ({ folder: join(folder, name), ...read(join(folder, name, "helper.json")) }))
      .filter(({ pid }) => pid && isRunning(pid))
      .sort((one, other) => one.start_time - other.start_time);
  }

  /** The connection, once there is one that is none of `before`. */
  connected({ before = [], within } = {}) {
    const old = new Set(before.map(({ pid }) => pid));
    return until("a connection of the extension to the app's program", () => this.connections().findLast(({ pid }) => !old.has(pid)), { within });
  }

  hasSession(connection, id) {
    return existsSync(join(connection.folder, `session-${id}`));
  }

  /** Has the extension take a step, as `request` in helper_requests.rs does. */
  async step(action, { connection = this.connections().at(-1), within = 30_000 } = {}) {
    if (!connection) throw new Error("No browser is connected");
    const id = randomUUID().replaceAll("-", "");
    const question = join(connection.folder, `${id}${REQUEST}`);
    const answer = join(connection.folder, `${id}${ANSWER}`);
    write(question, JSON.stringify(action));
    const end = Date.now() + within;
    try {
      for (;;) {
        const said = read(answer);
        if (said) return "Ok" in said ? { ok: said.Ok } : { error: said.Err };
        if (!isRunning(connection.pid)) return { error: "The browser closed the connection", lost: true };
        if (Date.now() > end) throw new Error(`The extension did not answer "${action.action}" within ${within / 1000} s`);
        await sleep(50);
      }
    } finally {
      rmSync(question, { force: true });
      rmSync(answer, { force: true });
    }
  }

  // ----------------------------------------------------- a turn of the runner

  /**
   * One chat turn in the real runner: `task run` with the recipe that the app
   * freezes for a desktop turn, which is what the background service starts.
   * `decide` answers what the runner asks the user, in the words of `monkey
   * daemon approve`.
   */
  async turn({ chat, text, history = [], model, decide, onEvent = () => {} }) {
    this.refuseWhenOver();
    const turn = randomUUID();
    const recipe = desktopRecipe({ chat, turn, text, history, model });
    const file = join(this.home, `turn-${turn}.json`);
    write(file, JSON.stringify(recipe));
    const run = `cli-task-${sha256(`external:${turn}`).slice(0, 32)}`;
    const env = { ...this.env, LITTLE_MONKEY_DAEMON_APPROVAL_WAIT: "1", OLLAMA_HOST: model.url };
    const child = spawn(this.program, ["--no-mcp", "--no-rules", "task", "run", file, "--run-key", turn, "--json"], { env, cwd: this.work, stdio: ["ignore", "pipe", "pipe"] });
    this.turns.add(child);
    let stdout = "", stderr = "", problem = "", ended = false;
    child.stdout.on("data", (part) => { stdout += part; });
    child.stderr.on("data", (part) => { stderr += part; });
    const code = new Promise((done) => child.on("close", (status) => {
      ended = true;
      this.turns.delete(child);
      done(status);
    }));
    const limit = setTimeout(() => child.kill("SIGKILL"), 90_000);
    let seen = 0;
    while (!ended) {
      const { code: failed, stdout: lines } = await once(this.program, ["daemon", "attach", run, "--json", "--after", String(seen)], { env });
      for (const line of failed ? [] : lines.split("\n").filter(Boolean)) {
        const { sequence, event: { type, payload } } = JSON.parse(line);
        seen = sequence;
        onEvent(type, payload);
        if (type !== "permission_requested") continue;
        const question = { run, request: payload.request_id, operation: payload.operation_sha256, question: payload.detail };
        void Promise.resolve(decide(question)).then(async (decision) => {
          const { code: untaken, stderr: why } = await once(this.program, ["daemon", "approve", run, question.request, decision], { env });
          if (!untaken || ended) return;
          problem = `The runner did not take the answer "${decision}": ${why.trim()}`;
          child.kill("SIGKILL");
        });
      }
      await Promise.race([code, sleep(150)]);
    }
    clearTimeout(limit);
    if (problem) throw new Error(problem);
    const last = stdout.trim().split("\n").at(-1);
    try {
      return { code: await code, ...JSON.parse(last) };
    } catch {
      throw new Error(`The runner ended with ${await code} and no result: ${stderr.trim().slice(-600) || last}`);
    }
  }

  /** Nothing is started once its folder is about to go. */
  refuseWhenOver() {
    if (this.over) throw new Error("The scenario has ended");
  }

  async close() {
    for (const child of this.turns) child.kill("SIGKILL");
    await until("the end of the turns", () => this.turns.size === 0);
  }
}

const unknown = { state: "unknown", evidence: "browser acceptance" };
const CAPABILITIES = Object.fromEntries([
  "tool_calling", "vision", "embeddings", "structured_output", "image_generation", "audio",
  "runtime_lifecycle", "fim", "code_completion", "inline_edit",
].map((name) => [name, unknown]));

/** What `buildDaemonDesktopRecipe` in daemonDesktopTurn.ts makes, for a chat
 * without a project and a model of Ollama. */
export function desktopRecipe({ chat, turn, text, history, model }) {
  return {
    version: 1,
    name: "browser-acceptance",
    description: "One turn of the browser acceptance suite",
    target: { ollama: model.name },
    permission_mode: "manual",
    system: "You are being tested.",
    prompt: text,
    params: {},
    max_iterations: 8,
    timeout_seconds: 80,
    output: { json: true },
    desktop_turn: {
      schema_version: 4,
      session_id: chat,
      turn_id: turn,
      submitted_at_ms: Date.now(),
      execution_base_url: model.url,
      history: [...history, { role: "user", content: text }],
      target: {
        kind: "ollama", target_id: `ollama-${sha256(model.name).slice(0, 12)}`, label: model.name, base_url: model.url,
        model: model.name, is_cloud: false, capabilities: { ...CAPABILITIES, fim_metadata: null }, estimated_memory_bytes: null,
      },
      workspace: null,
      execution_roots: [],
      permission_policy: {
        mode: "manual", unattended: true, approval_timeout_ms: 60_000, default_tool_decision: "prompt",
        tool_rules: [], allow_network: true, allow_external_mutations: false,
      },
      generation: {
        temperature: null, top_p: null, seed: null, stop: [], num_ctx: null, num_predict: null,
        format: null, think: null, hide_thinking: false, keep_alive: null, effort: null,
      },
      tool_profile: {
        memory_enabled: false, web_tools_enabled: true, verify_enabled: false, verify_max_rounds: 0,
        standards_checker_command_ids: [], subagents_enabled: false,
      },
      mcp_servers: [],
      attached_stack_ids: [],
      attached_stack_names: [],
      attachments: [],
      workspace_mutation_required: false,
    },
  };
}
