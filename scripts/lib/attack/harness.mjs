/**
 * What every attack of `scripts/attack-release.mjs` needs: a private place for
 * the program to live in, plain connections to it, and a verdict that cannot be
 * good by accident.
 *
 * # Three verdicts, and why a refusal alone proves nothing
 *
 * A program that does not run refuses everything. So each surface has a
 * `control`: the same thing done by someone who may do it. It has to work before
 * the first attack and again after every single one. If it does not work before,
 * the test is BROKEN and proves nothing. If it stops working after an attack,
 * that attack is a BREACH, because it took the service away.
 *
 * The other half is `attacks.test.mjs`: every attack has to report a BREACH
 * against a stand-in that defends nothing.
 */
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import http from "node:http";
import https from "node:https";
import net from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import tls from "node:tls";

export const VERDICT = { held: "HELD", breach: "BREACH", broken: "BROKEN", skipped: "SKIPPED" };

export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** An error message in one line, with nothing secret in it: attacks make up their own secrets. */
const reason = (error) => String(error?.message ?? error).replace(/\s+/g, " ").slice(0, 400);

export async function freePort() {
  const server = net.createServer();
  await new Promise((resolve, reject) => server.once("error", reject).listen(0, "127.0.0.1", resolve));
  const { port } = server.address();
  await new Promise((resolve) => server.close(resolve));
  return port;
}

export async function until(what, check, limitMs = 30_000) {
  const end = Date.now() + limitMs;
  let last;
  while (Date.now() < end) {
    try {
      const value = await check();
      if (value) return value;
    } catch (error) {
      last = error;
    }
    await sleep(150);
  }
  throw new Error(`${what} did not happen within ${limitMs / 1000} s${last ? `: ${reason(last)}` : ""}`);
}

/**
 * One request. The answer is `{ status, headers, body }`; a connection that ends
 * without an answer is `{ status: 0, error }`, which no attack takes for a yes.
 */
export function request(target, { method = "GET", path = "/", headers = {}, body, host, timeoutMs = 15_000 } = {}) {
  return new Promise((resolve) => {
    const sent = { ...headers };
    if (host !== null) sent.Host = host ?? `127.0.0.1:${target.port}`;
    if (body !== undefined && sent["Content-Length"] === undefined) sent["Content-Length"] = Buffer.byteLength(body);
    const call = (target.tls ? https : http).request(
      {
        host: "127.0.0.1",
        port: target.port,
        method,
        path,
        headers: sent,
        setHost: false,
        agent: false,
        // The certificate is made for the test; who the server is does not matter here.
        rejectUnauthorized: false,
      },
      (response) => {
        const chunks = [];
        response.on("data", (chunk) => chunks.push(chunk));
        response.on("error", () => {});
        response.on("close", () => {
          const answer = {
            status: response.statusCode,
            headers: response.headers,
            body: Buffer.concat(chunks).toString("utf8"),
          };
          target.answers?.push(answer.body);
          resolve(answer);
        });
      },
    );
    call.setTimeout(timeoutMs, () => call.destroy(new Error("no answer")));
    call.on("error", (error) => resolve({ status: 0, headers: {}, body: "", error: reason(error) }));
    if (body !== undefined) call.write(body);
    call.end();
  });
}

/** Opens a connection and leaves it as it is after sending `text`. */
export function connect(target, text = "", { plain = false, ...options } = {}) {
  return new Promise((resolve, reject) => {
    const encrypted = target.tls && !plain;
    const socket = encrypted
      ? tls.connect({ host: "127.0.0.1", port: target.port, rejectUnauthorized: false, ...options })
      : net.connect({ host: options.host ?? "127.0.0.1", port: target.port });
    const timer = setTimeout(() => socket.destroy(new Error("could not connect")), 8_000);
    socket.once(encrypted ? "secureConnect" : "connect", () => {
      clearTimeout(timer);
      socket.on("error", () => {});
      if (text) socket.write(text);
      resolve(socket);
    });
    socket.once("error", (error) => {
      clearTimeout(timer);
      reject(error);
    });
  });
}

/** Sends bytes that no HTTP client would and returns what comes back. */
export async function raw(target, bytes, { waitMs = 5_000, ...options } = {}) {
  const socket = await connect(target, "", options);
  return new Promise((resolve) => {
    const chunks = [];
    const done = () => {
      clearTimeout(timer);
      socket.destroy();
      const answer = Buffer.concat(chunks).toString("latin1");
      target.answers?.push(answer);
      resolve(answer);
    };
    const timer = setTimeout(done, waitMs);
    socket.on("data", (chunk) => chunks.push(chunk));
    socket.once("close", done);
    socket.write(bytes);
  });
}

/** The program under attack, in a home of its own. */
export class Installation {
  /** `cli` is the program, or `[program, ...arguments]` for one that needs an interpreter. */
  constructor(cli, { env = {} } = {}) {
    [this.cli, ...this.first] = [cli].flat();
    // The real path: on macOS the folder for temporary files is a link, and the
    // program compares real paths.
    // The `native` one also knows the long form of a short Windows name.
    this.root = realpathSync.native(mkdtempSync(join(tmpdir(), "lm-attack-")));
    this.running = [];
    const folder = (name) => {
      const path = join(this.root, name);
      mkdirSync(path, { mode: 0o700 });
      if (process.platform !== "win32") chmodSync(path, 0o700);
      return path;
    };
    this.env = { ...process.env, XDG_DATA_HOME: folder("data"), XDG_CONFIG_HOME: folder("config"), LITTLE_MONKEY_HOME: folder("agent"), ...env };
    // macOS finds the keychain through the home folder, and Windows does not ask
    // for it at all. The profile below keeps those two apart from a person's data.
    if (process.platform === "linux") this.env.HOME = folder("home");
    // Before the first command in a project, the program lets its sandbox on
    // Windows read every folder in PATH, file by file. With the tools of a build
    // machine that takes minutes, so only what Windows itself brings is in it.
    if (process.platform === "win32") {
      for (const key of Object.keys(this.env)) if (key.toUpperCase() === "PATH") delete this.env[key];
      const system = join(process.env.SystemRoot, "System32");
      this.env.PATH = [system, join(system, "WindowsPowerShell", "v1.0")].join(";");
    }
    delete this.env.LITTLE_MONKEY_PROFILE;
    this.profile = this.json(["profiles", "create", `Attack ${process.pid}-${Date.now().toString(36)}`, "--json"]);
    this.env.LITTLE_MONKEY_PROFILE = this.profile.id;
    this.data = this.profile.root;
    mkdirSync(this.data, { recursive: true });
  }

  run(args, { env = {}, timeoutMs = 60_000 } = {}) {
    const result = spawnSync(this.cli, [...this.first, ...args], {
      env: { ...this.env, ...env },
      encoding: "utf8",
      timeout: timeoutMs,
      windowsHide: true,
      stdio: ["ignore", "pipe", "pipe"],
    });
    if (result.status !== 0) {
      throw new Error(`"${args.slice(0, 4).join(" ")}" failed: ${reason(result.error ?? result.stderr ?? result.stdout)}`);
    }
    return result.stdout;
  }

  json(args, options) {
    return JSON.parse(this.run(args, options));
  }

  /** Starts a service. `files` limits how many files and connections it may have open (not on Windows). */
  start(args, { files } = {}) {
    const limited = files && process.platform !== "win32";
    const child = limited
      ? spawn("/bin/sh", ["-c", `ulimit -n ${files}; exec "$0" "$@"`, this.cli, ...this.first, ...args], { env: this.env })
      : spawn(this.cli, [...this.first, ...args], { env: this.env, windowsHide: true });
    child.log = "";
    for (const stream of [child.stdout, child.stderr]) {
      stream.on("data", (chunk) => {
        child.log = (child.log + chunk).slice(-20_000);
      });
    }
    child.on("error", (error) => {
      child.log += reason(error);
    });
    this.running.push(child);
    return child;
  }

  async remove() {
    for (const child of this.running) {
      if (child.exitCode !== null || child.signalCode !== null) continue;
      child.kill("SIGTERM");
      for (let i = 0; i < 40 && child.exitCode === null && child.signalCode === null; i += 1) await sleep(100);
      if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
    }
    try {
      this.run(["profiles", "delete", this.profile.id, "--yes"]);
    } catch {
      // Only tidiness: the folder goes in the next line, and a runner is thrown away.
    }
    rmSync(this.root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
}

/**
 * Runs surfaces: `{ name, start(), control(target), attacks, stop(target) }`.
 * An attack is `{ name, run(target) }` and returns what it achieved, or nothing.
 *
 * They start one after the other. A service gives up when its own start takes
 * too long, and on a machine that starts four at once, while the first attacks
 * already run, that says nothing about the service.
 */
export async function attackSurfaces(surfaces, report) {
  const attacks = [];
  for (const surface of surfaces) attacks.push(await startSurface(surface, report));
  // The Linux installations share one unlocked GNOME keyring. As in the Rust
  // test job, concurrent Secret Service sessions can bring down that daemon.
  // Finish each suite, including its cleanup, before the next one uses it.
  if (process.platform === "linux") {
    const results = [];
    for (const attack of attacks) results.push(...(await attack()));
    return results;
  }
  return (await Promise.all(attacks.map((attack) => attack()))).flat();
}

/** Starts one surface and answers with the function that attacks it. */
async function startSurface(surface, report) {
  const results = [];
  const add = (attack, verdict, detail = "") => {
    const result = { surface: surface.name, attack, verdict, detail };
    results.push(result);
    report?.(result);
  };
  let target;
  try {
    target = await surface.start();
    if (target?.skip) {
      for (const { name } of surface.attacks) add(name, VERDICT.skipped, target.skip);
      return () => results;
    }
    await surface.control(target);
  } catch (error) {
    add("(the rightful use works)", VERDICT.broken, reason(error));
    if (target) await surface.stop?.(target);
    return () => results;
  }
  return () => attackTarget(surface, target, add, results);
}

async function attackTarget(surface, target, add, results) {
  try {
    for (const attack of surface.attacks) {
      let achieved;
      try {
        achieved = await attack.run(target);
      } catch (error) {
        add(attack.name, VERDICT.broken, reason(error));
        continue;
      }
      if (achieved?.skip) {
        add(attack.name, VERDICT.skipped, achieved.skip);
        continue;
      }
      try {
        await surface.control(target);
        add(attack.name, achieved ? VERDICT.breach : VERDICT.held, achieved);
      } catch (error) {
        const gone = `the service is gone afterwards: ${reason(error)}`;
        add(attack.name, VERDICT.breach, achieved ? `${achieved}, and ${gone}` : gone);
        // Nothing after this would mean anything.
        for (const { name } of surface.attacks.slice(surface.attacks.indexOf(attack) + 1)) {
          add(name, VERDICT.broken, "an earlier attack took the service away");
        }
        break;
      }
    }
  } finally {
    await surface.stop?.(target);
  }
  return results;
}
