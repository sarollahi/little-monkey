/**
 * The install test as a program, with a made-up AppImage. The decisions are tested
 * in `lib/installSmoke.test.mjs`.
 *
 * Run with: pnpm test:install-smoke
 */
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("install-smoke.mjs", import.meta.url));

test("the API startup check requires a disposable account", () => {
  const { status, stderr } = spawnSync(process.execPath, [script, "--check-api-startup"], { encoding: "utf8" });
  assert.notEqual(status, 0);
  assert.match(stderr, /requires --confirm-disposable/);
});

test("the packaged API must start in both profiles and a failed start leaves neither running", {
  skip: process.platform !== "linux" && "only Linux has AppImages",
}, () => {
  const scratch = mkdtempSync(join(tmpdir(), "little-monkey-api-smoke-"));
  try {
    mkdirSync(join(scratch, "src-tauri"));
    mkdirSync(join(scratch, "artifacts"));
    writeFileSync(join(scratch, "src-tauri/tauri.conf.json"), '{"version":"1.0.0"}');
    writeFileSync(join(scratch, "artifacts/app.AppImage"), `#!/bin/sh
set -e
mkdir -p usr/bin
touch usr/bin/little-monkey
cat > usr/bin/monkey-cli <<'CLI'
#!/usr/bin/env node
const root = process.env.XDG_DATA_HOME;
const [command, sub, port] = process.argv.slice(2);
if (command === "--version") console.log("1.0.0");
if (command === "profiles" && sub === "create") console.log(JSON.stringify({ id: "test", root }));
if (command === "contract") console.log('{"http_routes":[]}');
if (command === "api-serve") {
  if (process.env.FAIL_SECOND && !require(root + "/api_server.json").require_token) {
    console.error("could not initialize the second profile");
    process.exit(1);
  }
  require("node:http").createServer((req, res) => res.end("ok")).listen(Number(port), "127.0.0.1");
}
CLI
chmod +x usr/bin/monkey-cli
`);
    const run = (fail) => spawnSync(process.execPath, [
      script, "--artifacts", "artifacts", "--require-clean", "--check-api-startup", "--confirm-disposable",
    ], {
      cwd: scratch, encoding: "utf8", timeout: 10_000,
      env: { ...process.env, GITHUB_STEP_SUMMARY: "", FAIL_SECOND: fail },
    });
    const ready = run("");
    assert.equal(ready.status, 0, ready.stdout + ready.stderr);
    assert.match(ready.stdout, /PASS API startup/);
    const failed = run("1");
    assert.equal(failed.status, 1, failed.stdout + failed.stderr);
    assert.match(failed.stdout, /FAIL API startup: could not initialize the second profile/);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
});

// An AppImage unpacks into the folder that it is started in, so it is started in
// another one than this script, where a relative path leads nowhere.
test("an AppImage is found in a relative folder", { skip: process.platform !== "linux" && "only Linux has AppImages" }, () => {
  const scratch = mkdtempSync(join(tmpdir(), "little-monkey-appimage-"));
  try {
    mkdirSync(join(scratch, "src-tauri"));
    writeFileSync(join(scratch, "src-tauri/tauri.conf.json"), JSON.stringify({ version: "0.0.2" }));
    for (const [folder, version] of [["artifacts", "0.0.2"], ["previous", "0.0.1"]]) {
      mkdirSync(join(scratch, folder));
      writeFileSync(
        join(scratch, folder, "app.AppImage"),
        `#!/bin/sh
set -e
test "$1" = --appimage-extract
mkdir -p squashfs-root/usr/bin
cd squashfs-root/usr/bin
echo app > little-monkey
printf '#!/bin/sh\\necho little-monkey ${version}\\n' > monkey-cli
chmod +x little-monkey monkey-cli
`,
      );
    }
    const { status, stdout, stderr } = spawnSync(
      process.execPath,
      [script, "--artifacts", "artifacts", "--previous", "previous", "--previous-version", "0.0.1", "--require-clean"],
      { cwd: scratch, encoding: "utf8", env: { ...process.env, GITHUB_STEP_SUMMARY: "" } },
    );
    assert.equal(status, 0, stdout + stderr);
    for (const leg of ["clean install", "installed CLI version", "upgrade", "upgraded payload"]) {
      assert.match(stdout, new RegExp(`^PASS ${leg}:`, "m"));
    }
    assert.doesNotMatch(stdout, /API startup/);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
});
