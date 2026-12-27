/**
 * The Python inside the signed runtime packages (MLX and MFLUX), and the checks
 * that keep a package with an unusable one from being published.
 */

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, readdirSync, readFileSync, renameSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { isMachOFile } from "./machO.mjs";
import { loadsFromOutsideThePackage, materializeSymlinks } from "./mlxPackage.mjs";

/**
 * A relocatable CPython, not the build host's.
 *
 * `python3 -m venv` copies a launcher that still links the interpreter it was
 * made from by absolute path — on a GitHub runner, Homebrew's
 * `/opt/homebrew/Cellar/python@3.14/<version>/…/Python`. Every client then needs
 * that exact patch version installed in that exact prefix, and the day the
 * runner's Homebrew moved from 3.14.6 to 3.14.7 every installed app got:
 *
 *     dyld: Library not loaded: /opt/homebrew/Cellar/python@3.14/3.14.7/…/Python
 *
 * python-build-standalone links only system libraries and resolves its own
 * libpython relative to the executable, which is what makes a package that runs
 * where it is unpacked.
 */
const PYTHON_RELEASE = "20260901";
export const PYTHON_VERSION = "3.14.7";
const PYTHON_ARCHIVE = `cpython-${PYTHON_VERSION}+${PYTHON_RELEASE}-aarch64-apple-darwin-install_only.tar.gz`;
const PYTHON_URL = `https://github.com/astral-sh/python-build-standalone/releases/download/${PYTHON_RELEASE}/${PYTHON_ARCHIVE}`;
/** From that release's `SHA256SUMS`. */
const PYTHON_SHA256 = "30daa970c7d223530120f1693cd3c6fa4c0c0d31ef158710b0dd77f286a5b23e";

/**
 * Unpacks the pinned CPython into `destination`, digest-checked, with no
 * symlinks and nothing linked outside the package.
 */
export function installRelocatablePython(destination) {
  const staging = mkdtempSync(join(tmpdir(), "little-monkey-python-"));
  try {
    const archive = join(staging, PYTHON_ARCHIVE);
    execFileSync("curl", ["--fail", "--location", "--silent", "--show-error", "--output", archive, PYTHON_URL], {
      stdio: "inherit",
    });
    const digest = createHash("sha256").update(readFileSync(archive)).digest("hex");
    if (digest !== PYTHON_SHA256) {
      throw new Error(`CPython archive digest mismatch: wanted ${PYTHON_SHA256}, got ${digest}`);
    }
    execFileSync("tar", ["-xzf", archive, "-C", staging], { stdio: "inherit" });
    renameSync(join(staging, "python"), destination);
  } finally {
    rmSync(staging, { recursive: true, force: true });
  }
  materializeSymlinks(destination);
  assertNothingLinksOutside(destination);
}

/** Only on a Mac. Tests pass their own. */
function runOtool(option, path) {
  return execFileSync("otool", [option, path], { encoding: "utf8" });
}

/**
 * Fails the build if anything under `root` loads a library from outside it.
 *
 * This is the check that was missing: a venv-built interpreter linked the build
 * host's Homebrew framework by absolute path, the package installed and
 * verified fine everywhere, and the failure arrived at each client as a dyld
 * abort the first time a model was loaded.
 */
export function assertNothingLinksOutside(root, otool = runOtool) {
  const offenders = [];
  const walk = (directory) => {
    for (const entry of readdirSync(directory, { withFileTypes: true })) {
      const path = join(directory, entry.name);
      if (entry.isDirectory()) {
        walk(path);
        continue;
      }
      if (!entry.isFile() || !isMachOFile(path)) continue;
      let linked;
      let ownNames;
      try {
        linked = otool("-L", path);
        ownNames = new Set(otool("-D", path).split("\n"));
      } catch (error) {
        // Without the tool there is no check, and that must not pass as one.
        if (error.code === "ENOENT") throw error;
        continue; // Not something otool reads; nothing to claim about it.
      }
      for (const line of linked.split("\n")) {
        // Libraries are indented. The other lines name the file itself, one for
        // each architecture in it.
        if (!line.startsWith("\t")) continue;
        const library = line.trim().split(" (")[0];
        // A library also lists the name it was built under, which nothing opens.
        // Wheels have `/DLC/…` there, a folder that exists on no computer.
        if (ownNames.has(library)) continue;
        if (loadsFromOutsideThePackage(library)) {
          offenders.push(`${path.slice(root.length + 1)} → ${library}`);
        }
      }
    }
  };
  walk(root);
  if (offenders.length) {
    throw new Error(
      `the packaged runtime links libraries outside itself, which no client is guaranteed to have:\n  ${offenders.join("\n  ")}`,
    );
  }
}

export function pruneBytecode(directory) {
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    const absolute = join(directory, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "__pycache__") rmSync(absolute, { recursive: true, force: true });
      else pruneBytecode(absolute);
    } else if (entry.name.endsWith(".pyc")) {
      rmSync(absolute, { force: true });
    }
  }
}

/**
 * Refuse to sign regenerable bytecode.
 *
 * `pruneBytecode` removes it, but anything that runs the packaged interpreter
 * afterwards writes some of it straight back, and a `.pyc` inside a signed
 * manifest is a file the runtime is free to rewrite: Python regenerates one
 * whose staleness check fails, the size no longer matches what was signed, and
 * verification refuses the install it just wrote —
 *
 *     runtime: MLX file bytes is 9705, exceeding 9567
 *
 * — with no way back short of a reinstall. Publishing is the last place this
 * can be caught cheaply, so catch it here rather than shipping it.
 */
export function assertNoBytecodeWasSigned(manifest) {
  const bytecode = manifest.files
    .map((file) => file.path)
    .filter((path) => path.endsWith(".pyc") || path.includes("/__pycache__/"));
  if (bytecode.length > 0) {
    throw new Error(
      `${bytecode.length} bytecode file(s) reached the manifest — something ran the packaged ` +
        `interpreter after pruneBytecode without -B. First: ${bytecode.slice(0, 3).join(", ")}`,
    );
  }
}
