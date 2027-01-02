/**
 * A message bus of this run's own, on which a Chromium browser shows its buttons
 * to assistive programs. On the user's bus, the run would talk to their desktop.
 * It starts nothing but the accessibility service: a browser asks for portals and
 * keyrings as well, which would open windows or folders of the user's.
 */
import { execFile, spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const SERVICE = "/usr/share/dbus-1/services/org.a11y.Bus.service";
const QUESTION = fileURLToPath(new URL("./question.py", import.meta.url));

/** Why nobody can answer a browser's own question here, or "". */
export function missingForQuestions() {
  if (!existsSync(SERVICE)) return Promise.resolve("at-spi2-core is not installed");
  return new Promise((done) => {
    execFile("python3", ["-c", "import gi; gi.require_version('Atspi', '2.0')"], (error) =>
      done(error ? "python3-gi and gir1.2-atspi-2.0 are not installed" : ""));
  });
}

export class Desktop {
  constructor(folder, env) {
    this.folder = folder;
    // The accessibility service would start its own bus through systemd too.
    this.env = { ...env, ATSPI_DBUS_IMPLEMENTATION: "dbus-daemon", ACCESSIBILITY_ENABLED: "1" };
  }

  async start() {
    const { XDG_RUNTIME_DIR: sockets } = this.env;
    // The name of a socket has 107 letters at most, and dbus-daemon adds 16.
    if (sockets.length > 91) throw new Error("The folder for temporary files has too long a name. Set TMPDIR to a shorter one");
    const services = join(this.folder, "services");
    mkdirSync(services, { recursive: true });
    // Not through systemd, which would be the user's.
    writeFileSync(join(services, "org.a11y.Bus.service"), readFileSync(SERVICE, "utf8").replace(/^SystemdService=.*\n?/m, ""));
    const config = join(this.folder, "session.conf");
    writeFileSync(config, `<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:dir=${sockets}</listen><auth>EXTERNAL</auth><servicedir>${services}</servicedir>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>\n`);
    this.bus = spawn("dbus-daemon", [`--config-file=${config}`, "--nofork", "--nopidfile", "--print-address=1"], { env: this.env, stdio: ["ignore", "pipe", "ignore"] });
    this.env.DBUS_SESSION_BUS_ADDRESS = await new Promise((done, failed) => {
      this.bus.once("error", failed);
      this.bus.once("exit", (code) => failed(new Error(`dbus-daemon ended with ${code}`)));
      this.bus.stdout.once("data", (line) => done(String(line).trim()));
    });
  }

  /** Presses a button of a question of the browser, and returns its text. */
  answer(title, button, seconds = 10) {
    return new Promise((done, failed) => {
      execFile("python3", [QUESTION, title, button, String(seconds)], { env: this.env, timeout: (seconds + 20) * 1000 }, (error, stdout, stderr) => {
        if (error) return failed(new Error(`The browser's question could not be read: ${stderr.trim().split("\n").at(-1)}`));
        const { pressed, text } = JSON.parse(stdout);
        if (pressed) done(text);
        else failed(new Error(text ? `The browser did not take the press on "${button}"` : `The browser showed no question "${title}"`));
      });
    });
  }

  close() {
    this.bus?.kill();
  }
}
