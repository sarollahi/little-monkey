import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { check } from "./check-whisper-baseline.mjs";

const ARM = "aarch64-pc-windows-msvc";
const INTEL = "x86_64-unknown-linux-gnu";

function results(target, caches) {
  const root = mkdtempSync(join(tmpdir(), "whisper-baseline-"));
  try {
    const folder = join(root, target);
    mkdirSync(folder);
    caches.forEach((lines, index) => {
      const build = join(folder, "debug", "build", `crate-${index}`, "out");
      mkdirSync(build, { recursive: true });
      writeFileSync(join(build, "CMakeCache.txt"), lines.join("\r\n"));
    });
    return check(folder, () => {});
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

test("a portable build passes, and other CMake builds do not matter", () => {
  assert.deepEqual(results(INTEL, [["GGML_NATIVE:BOOL=OFF", "GGML_AVX512:BOOL=OFF"], ["HAVE_SVE:INTERNAL=1"]]), []);
  assert.deepEqual(results(ARM, [["GGML_NATIVE:BOOL=OFF", "HAVE_DOTPROD:INTERNAL=1", "HAVE_SVE:INTERNAL="]]), []);
});

test("a build that needs more than the baseline fails, in any of several caches", () => {
  const good = ["GGML_NATIVE:BOOL=OFF", "HAVE_DOTPROD:INTERNAL=1"];
  for (const line of ["HAVE_SVE:INTERNAL=1", "HAVE_MATMUL_INT8:INTERNAL=1", "HAVE_SME:INTERNAL=1", "GGML_AVX512:BOOL=ON"]) {
    const found = results(ARM, [good, [...good, line]]);
    assert.equal(found.length, 1, line);
    assert.match(found[0], new RegExp(line));
  }
  assert.match(results(INTEL, [["GGML_NATIVE:BOOL=ON"]])[0], /tuned to the CPU/);
  assert.match(results(ARM, [["GGML_NATIVE:BOOL=OFF"]])[0], /dot product/);
});

test("no evidence is a failure, not a pass", () => {
  assert.match(results(INTEL, [])[0], /No CMakeCache/);
  assert.match(results(INTEL, [["SOMETHING:BOOL=ON"]])[0], /No CMakeCache/);
});
