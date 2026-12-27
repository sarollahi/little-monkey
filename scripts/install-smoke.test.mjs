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
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
});
