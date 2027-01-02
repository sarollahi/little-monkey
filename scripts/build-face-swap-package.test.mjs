import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createPublicKey, generateKeyPairSync, verify } from "node:crypto";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, test } from "node:test";

import { canonicalJson } from "./lib/mlxPackage.mjs";

/** One byte more than Node reads at once. */
const SIZE = 2 ** 31 + 1;
/** `head -c 2147483649 /dev/zero | sha256sum` */
const SHA256 = "b8030a8ab89280935633d8d991da3d9907c0f12e8b6fc3bfc515f4d440872b6e";

// The script writes beside itself, so a copy keeps a real build in this checkout out of it.
const root = mkdtempSync(join(tmpdir(), "face-swap-package-"));
after(() => rmSync(root, { recursive: true, force: true }));
for (const file of ["build-face-swap-package.mjs", "lib/mlxPackage.mjs"]) {
  cpSync(new URL(file, import.meta.url), join(root, "scripts", file));
}

const assets = join(root, "assets");
const asset = (path) => {
  mkdirSync(join(assets, path, ".."), { recursive: true });
  writeFileSync(join(assets, path), path);
  return join(assets, path);
};
for (const name of ["det_10g", "w600k_r50", "genderage"]) asset(`models/buffalo_l/${name}.onnx`);
asset("models/ghost_3_256.onnx");
asset("models/crossface_ghost.onnx");
asset("codeformer-source/basicsr/VERSION");

// In place of Python with PyInstaller: notes its arguments and leaves a file of
// that size, which takes no room on the disk because nothing is written to it.
const python = join(root, "python");
writeFileSync(
  python,
  `#!${process.execPath}
const { truncateSync, writeFileSync } = require("node:fs");
const args = process.argv.slice(2);
const binary = args[args.indexOf("--distpath") + 1] + "/studio-tool-face-swap";
writeFileSync(${JSON.stringify(join(root, "arguments.json"))}, JSON.stringify(args));
writeFileSync(binary, "");
truncateSync(binary, ${SIZE});
`,
  { mode: 0o755 },
);

const { privateKey } = generateKeyPairSync("ed25519");
const build = (environment = {}) =>
  spawnSync(process.execPath, [join(root, "scripts/build-face-swap-package.mjs")], {
    encoding: "utf8",
    env: {
      PATH: process.env.PATH,
      FACE_SWAP_PYTHON: python,
      FACE_SWAP_MODEL_ROOT: assets,
      FACE_SWAP_MODEL_LICENSE_FILE: asset("licenses/model-license.txt"),
      FACE_SWAP_CODEFORMER_HOME: join(assets, "codeformer-source"),
      FACE_SWAP_CODEFORMER_MODEL: asset("models/codeformer.pth"),
      FACE_SWAP_CODEFORMER_LICENSE_FILE: asset("licenses/codeformer-license.txt"),
      FACE_SWAP_DOWNLOAD_URL: "https://example.com/face-swap",
      FACE_SWAP_SIGNING_KEY: privateKey.export({ type: "pkcs8", format: "pem" }),
      SOURCE_DATE_EPOCH: "1798812098",
      ...environment,
    },
  });
let built;
const buildOnce = () => (built ??= build());
const posixOnly = { skip: process.platform === "win32" && "the stand-in for Python is a script with a shebang" };

test("a binary that Node cannot read at once gets its size, digest, date and signature", posixOnly, () => {
  const { status, stderr } = buildOnce();
  assert.equal(status, 0, stderr);
  const [entry] = JSON.parse(readFileSync(join(root, "packaging/face-swap/face-swap-catalog.json"), "utf8"));
  assert.equal(entry.sizeBytes, SIZE);
  assert.equal(entry.sha256, SHA256);
  assert.equal(entry.publishedAtMs, 1798812098000);
  const { publisherSignatureAlgorithm, publisherSignatureKeyId, publisherSignatureBase64, ...metadata } = entry.metadata;
  assert.equal(publisherSignatureAlgorithm, "ed25519");
  assert.equal(publisherSignatureKeyId, "release-2026-1");
  const signed = Buffer.from(canonicalJson({ ...entry, metadata }));
  assert.ok(verify(null, signed, createPublicKey(privateKey), Buffer.from(publisherSignatureBase64, "base64")));
});

test("models and licenses are bundled where the tool looks for them", posixOnly, () => {
  const { status, stderr } = buildOnce();
  assert.equal(status, 0, stderr);
  const args = JSON.parse(readFileSync(join(root, "arguments.json"), "utf8"));
  // PyInstaller's target is a folder, and the file keeps its own name in it.
  const targets = args.filter((_, index) => args[index - 1] === "--add-data").map((value) => value.split(":"));
  assert.deepEqual(
    targets.map(([source, target]) => [source.slice(assets.length + 1), target]),
    [
      ["models/buffalo_l", "face-swap-models/models/buffalo_l"],
      ["models/ghost_3_256.onnx", "face-swap-models/models"],
      ["models/crossface_ghost.onnx", "face-swap-models/models"],
      ["licenses/model-license.txt", "licenses"],
      ["codeformer-source", "codeformer-source"],
      ["licenses/codeformer-license.txt", "licenses"],
      ["models/codeformer.pth", "face-swap-models/models"],
    ],
  );
});

test("a model under another name is refused, because the tool would not find it", posixOnly, () => {
  const { status, stderr } = build({ FACE_SWAP_MODEL: asset("models/other.onnx") });
  assert.notEqual(status, 0);
  assert.match(stderr, /other\.onnx must be named ghost_3_256\.onnx/);
});

test("a catalog without a date is refused before the build, because app 1.14.0 would not accept it", posixOnly, () => {
  for (const SOURCE_DATE_EPOCH of [undefined, "", "0", "-1", "today"]) {
    rmSync(join(root, "arguments.json"), { force: true });
    const { status, stderr } = build({ SOURCE_DATE_EPOCH });
    assert.notEqual(status, 0, `accepted ${SOURCE_DATE_EPOCH}`);
    assert.match(stderr, /SOURCE_DATE_EPOCH must be the publication time/);
    assert.ok(!existsSync(join(root, "arguments.json")), "the build had already started");
  }
});

test("a version that app 1.14.0 could not install is refused before the build", posixOnly, () => {
  for (const FACE_SWAP_VERSION of [`ghost-3_256-${"a".repeat(40)}-linux-x86_64`, "ghost 3", ""]) {
    rmSync(join(root, "arguments.json"), { force: true });
    const { status, stderr } = build({ FACE_SWAP_VERSION });
    assert.notEqual(status, 0, `accepted ${FACE_SWAP_VERSION}`);
    assert.match(stderr, /FACE_SWAP_VERSION must be 1 to 64/);
    assert.ok(!existsSync(join(root, "arguments.json")), "the build had already started");
  }
});
