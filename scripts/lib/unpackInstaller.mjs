/**
 * Puts what an installer contains into a folder, and finds the CLI in it. Used by
 * the install test and by the attacks on a release, so that both run the program
 * that a user gets and not one that was built beside it.
 *
 * Extraction rather than a real system install, so that it needs no root and can
 * run anywhere. It covers the packaging itself: the control archive, the payload
 * layout, the file modes. What the system does with it afterwards (scripts,
 * registry, start menu, links) is what `scripts/system-install.mjs` looks at, on a
 * computer that is thrown away.
 */
import { execFileSync } from "node:child_process";
import { mkdirSync, readdirSync, statSync } from "node:fs";
import { join, relative, sep } from "node:path";

/** Every file under `root`, as paths relative to it, using forward slashes. */
export function walk(root, base = root, out = []) {
  for (const entry of readdirSync(root, { withFileTypes: true })) {
    const full = join(root, entry.name);
    if (entry.isDirectory()) {
      walk(full, base, out);
    } else {
      out.push(relative(base, full).split(sep).join("/"));
    }
  }
  return out;
}

/** Unpacks one installer into `into`, or returns why it cannot. */
export function unpack(plan, artifactsDir, into) {
  const asset = join(artifactsDir, plan.asset);
  mkdirSync(into, { recursive: true });
  switch (plan.kind) {
    case "deb":
      execFileSync("dpkg-deb", ["-x", asset, into], { stdio: "inherit" });
      return null;
    case "appimage": {
      const cwd = into;
      execFileSync("chmod", ["+x", asset]);
      execFileSync(asset, ["--appimage-extract"], { cwd, stdio: "inherit" });
      return null;
    }
    case "dmg": {
      const mount = execFileSync("hdiutil", ["attach", "-nobrowse", "-readonly", asset], {
        encoding: "utf8",
      });
      const point = mount.trim().split("\n").pop()?.split("\t").pop()?.trim();
      if (!point) return "hdiutil attached the image but reported no mount point";
      try {
        const app = readdirSync(point).find((entry) => entry.endsWith(".app"));
        if (!app) return "the mounted disk image contains no .app bundle";
        execFileSync("cp", ["-R", join(point, app), into], { stdio: "inherit" });
      } finally {
        execFileSync("hdiutil", ["detach", point], { stdio: "ignore" });
      }
      return null;
    }
    case "nsis":
      // NSIS `/D` must be last and unquoted — that is the installer's own rule,
      // not a preference here.
      execFileSync(asset, ["/S", `/D=${into}`], { stdio: "inherit" });
      return null;
    default:
      return `no unpack strategy for ${plan.kind}`;
  }
}

/** Those of the installed files that somebody can start, scripts included. */
export function programsIn(root, installed, platform = process.platform) {
  if (platform === "win32") return installed.filter((path) => /\.(exe|com|scr|bat|cmd|ps1)$/i.test(path));
  return installed.filter((path) => {
    // Packages mark libraries as executable too.
    if (/\.(dylib|so(\.\d+)*)$/.test(path)) return false;
    const file = statSync(join(root, path), { throwIfNoEntry: false });
    return Boolean(file?.isFile() && file.mode & 0o111);
  });
}

/** The one payload path that is also a runnable CLI, if it was installed. */
export function cliPath(root, installed) {
  const sidecar = installed.find((path) => /(^|\/)(monkey|monkey-cli)(\.exe)?$/.test(path));
  return sidecar ? join(root, ...sidecar.split("/")) : null;
}
