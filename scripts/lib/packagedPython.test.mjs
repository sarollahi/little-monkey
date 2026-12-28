/**
 * What keeps a runtime package with an unusable Python from being published.
 *
 * Runs on every system: `otool` exists only on a Mac, so these tests bring
 * their own, which prints what the real one printed for published packages.
 */

import { deepStrictEqual, doesNotThrow, ok, throws } from "node:assert";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { test } from "node:test";

import { assertNoBytecodeWasSigned, assertNothingLinksOutside, pruneBytecode } from "./packagedPython.mjs";

const MACH_O = Buffer.from([0xcf, 0xfa, 0xed, 0xfe, 0, 0, 0, 0]);
const HOMEBREW_PYTHON = "/opt/homebrew/Cellar/python@3.14/3.14.7/Frameworks/Python.framework/Versions/3.14/Python";

function withFolder(files, use) {
  const root = mkdtempSync(join(tmpdir(), "packaged-python-"));
  try {
    for (const [path, bytes] of Object.entries(files)) {
      mkdirSync(dirname(join(root, path)), { recursive: true });
      writeFileSync(join(root, path), bytes);
    }
    use(root);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

/** `binaries` holds the libraries of each file and, for a library, its own name. */
const otoolFor = (root, binaries, asked = []) => (option, path) => {
  const file = relative(root, path);
  asked.push(file);
  const { links, name, architectures = [""] } = binaries[file];
  return architectures
    .flatMap((architecture) => [
      `${path}${architecture}:`,
      ...(option === "-D"
        ? [name].filter(Boolean)
        : links.map((link) => `\t${link} (compatibility version 1.0.0, current version 1.0.0)`)),
    ])
    .join("\n");
};

test("a copy of the build machine's Python is refused", () => {
  withFolder({ "runtime/bin/python3": MACH_O }, (root) => {
    const otool = otoolFor(root, {
      "runtime/bin/python3": { links: [HOMEBREW_PYTHON, "/usr/lib/libSystem.B.dylib"] },
    });
    throws(
      () => assertNothingLinksOutside(root, otool),
      (error) => error.message.includes(`runtime/bin/python3 → ${HOMEBREW_PYTHON}`) && !error.message.includes("libSystem"),
    );
  });
});

test("a Python that links the system and itself passes, and only binaries are looked at", () => {
  withFolder({ "runtime/bin/python3": MACH_O, "runtime/lib/os.py": "import sys\n", "runtime/lib/empty": "" }, (root) => {
    const asked = [];
    const otool = otoolFor(
      root,
      {
        "runtime/bin/python3": {
          links: [
            "/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation",
            "/usr/lib/libSystem.B.dylib",
            "@executable_path/../lib/libpython3.14.dylib",
          ],
        },
      },
      asked,
    );
    doesNotThrow(() => assertNothingLinksOutside(root, otool));
    deepStrictEqual([...new Set(asked)], ["runtime/bin/python3"]);
  });
});

test("the name a library was built under is not a link, but its other links count", () => {
  const library = "runtime/lib/cv2/.dylibs/libaom.dylib";
  const name = "/DLC/cv2/.dylibs/libaom.dylib";
  withFolder({ [library]: MACH_O }, (root) => {
    doesNotThrow(() =>
      assertNothingLinksOutside(root, otoolFor(root, { [library]: { name, links: [name, "@loader_path/libvmaf.dylib"] } })),
    );
    throws(
      () => assertNothingLinksOutside(root, otoolFor(root, { [library]: { name, links: [name, "/opt/homebrew/lib/libvmaf.dylib"] } })),
      (error) => error.message.includes("/opt/homebrew/lib/libvmaf.dylib") && !error.message.includes("/DLC/"),
    );
  });
});

test("the heading of each architecture in a universal file is not a link", () => {
  withFolder({ "runtime/lib/both.so": MACH_O }, (root) => {
    const architectures = [" (architecture x86_64)", " (architecture arm64)"];
    const both = (links) => otoolFor(root, { "runtime/lib/both.so": { architectures, links } });
    doesNotThrow(() => assertNothingLinksOutside(root, both(["/usr/lib/libSystem.B.dylib"])));
    throws(() => assertNothingLinksOutside(root, both(["/usr/local/lib/libfoo.dylib"])), /libfoo/);
  });
});

test("a missing otool fails the check instead of passing it", () => {
  withFolder({ "runtime/bin/python3": MACH_O }, (root) => {
    const missing = () => {
      throw Object.assign(new Error("spawnSync otool ENOENT"), { code: "ENOENT" });
    };
    throws(() => assertNothingLinksOutside(root, missing), /ENOENT/);
  });
});

test("pruneBytecode removes bytecode and nothing else", () => {
  const files = {
    "lib/encodings/__init__.py": "",
    "lib/encodings/__pycache__/__init__.cpython-314.pyc": "x",
    "lib/legacy.pyc": "x",
  };
  withFolder(files, (root) => {
    pruneBytecode(root);
    ok(existsSync(join(root, "lib/encodings/__init__.py")));
    ok(!existsSync(join(root, "lib/encodings/__pycache__")));
    ok(!existsSync(join(root, "lib/legacy.pyc")));
  });
});

test("bytecode in a manifest is refused by name", () => {
  // The file that the image runtime published in September 2026 had signed.
  const path = "runtime/lib/python3.14/site-packages/_distutils_hack/__pycache__/__init__.cpython-314.pyc";
  throws(
    () => assertNoBytecodeWasSigned({ files: [{ path: "service/mflux_image_server.py" }, { path }] }),
    (error) => error.message.includes(path),
  );
  doesNotThrow(() => assertNoBytecodeWasSigned({ files: [{ path: "service/mflux_image_server.py" }] }));
});

test("no build script packages the Python of the machine it runs on", () => {
  for (const script of ["build-mlx-package.mjs", "build-mflux-package.mjs"]) {
    const source = readFileSync(join(import.meta.dirname, "..", script), "utf8");
    ok(source.includes("installRelocatablePython("), script);
    ok(source.includes("assertNoBytecodeWasSigned("), script);
    ok(!source.includes('"venv"'), script);
    // Every program the build starts by this name is the packaged one.
    ok(!/execFileSync\(\s*"python/.test(source), script);
  }
});
