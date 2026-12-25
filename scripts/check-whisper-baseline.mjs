#!/usr/bin/env node
/**
 * Checks that the built-in Whisper only uses CPU features every supported
 * machine has. It reads what CMake recorded for the build under the folder of
 * one target: node scripts/check-whisper-baseline.mjs src-tauri/target/<triple>
 *
 * This is not a shell script, because Git Bash on Windows ARM crashed at random
 * (exit code -2147483644) while it started a grep for every file.
 */
import { readdirSync, readFileSync } from "node:fs";
import { basename, join } from "node:path";
import { pathToFileURL } from "node:url";

/** What is wrong with one CMake cache of whisper.cpp, or nothing. */
export function problems(cache, target) {
  const lines = cache.split(/\r?\n/);
  const found = [];
  if (!lines.some((line) => line.startsWith("GGML_NATIVE:BOOL=OFF"))) {
    found.push("whisper.cpp is tuned to the CPU of the build machine");
  }
  const beyond = lines.filter((line) => /^(GGML_AVX512:BOOL=ON|HAVE_(SVE|MATMUL_INT8|SME):INTERNAL=1)/.test(line));
  if (beyond.length) found.push(`whisper.cpp uses instructions outside the portable baseline: ${beyond.join(", ")}`);
  if (target.startsWith("aarch64-") && !lines.some((line) => line.startsWith("HAVE_DOTPROD:INTERNAL=1"))) {
    found.push("whisper.cpp does not use the dot product instructions of the ARM baseline");
  }
  return found;
}

/** Checks every build of whisper.cpp below a folder. Finding none is a failure. */
export function check(folder, log = console.log) {
  // The CMake crate may put its cache under another `out/` folder, and other
  // crates use CMake too. Only whisper.cpp declares GGML_NATIVE.
  const all = readdirSync(folder, { recursive: true })
    .filter((path) => basename(path) === "CMakeCache.txt")
    .map((path) => join(folder, path));
  const caches = all.filter((path) => /^GGML_NATIVE:/m.test(readFileSync(path, "utf8")));
  if (!caches.length) {
    return [`No CMakeCache.txt with GGML_NATIVE after a real build. Others: ${all.join(", ") || "none"}`];
  }
  return caches.flatMap((path) => {
    const cache = readFileSync(path, "utf8");
    log([path, ...(cache.match(/^(GGML_NATIVE|GGML_CPU_ARM_ARCH|GGML_AVX512|HAVE_[A-Z0-9_]+):.*$/gm) ?? [])].join("\n"));
    return problems(cache, basename(folder)).map((problem) => `${problem} (${path})`);
  });
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const found = check(process.argv[2]);
  for (const problem of found) console.log(`::error::${problem}`);
  process.exitCode = found.length ? 1 : 0;
}
