import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";

import { SAFARI_RULE } from "./lib/safariTrial.mjs";

const workflow = readFileSync(new URL("../.github/workflows/release.yml", import.meta.url), "utf8");
const preamble = workflow.split("\npermissions:")[0];
test("successful main push CI triggers a release, with manual dispatch available", () => {
  assert.match(preamble, /^on:\n  workflow_run:\n    workflows: \[CI\]\n    types: \[completed\]\n    branches: \[main\]/m);
  assert.match(preamble, /^  workflow_dispatch: \{\}$/m);
  assert.doesNotMatch(preamble, /approve_publish:|acceptance_report:/);
});

test("preflight accepts only main and binds automatic releases to their CI revision", () => {
  const preflight = workflow.split("  preflight:\n")[1]?.split("  release:\n")[0];
  const guard = preflight.split("    steps:")[0];
  assert.match(guard, /github\.ref == 'refs\/heads\/main'/);
  assert.match(guard, /github\.event\.workflow_run\.event == 'push'/);
  assert.match(guard, /github\.event\.workflow_run\.conclusion == 'success'/);
  assert.match(guard, /github\.event\.workflow_run\.head_sha == github\.sha/);
});
test("publication is downstream of installer smoke and guarded preflight", () => {
  assert.match(workflow, /publish:\s*\n[\s\S]*?needs: \[release, install-smoke, install-macos, attack, ide-extensions\]/);
  assert.match(workflow, /install-smoke:[\s\S]*?--require-clean/);
  assert.match(workflow, /install-smoke:[\s\S]*?scripts\/system-install\.mjs --confirm-disposable/);
  assert.match(workflow, /Refuse overwriting an already published release/);
  assert.match(workflow, /Refuse incomplete or unsigned draft release asset inventory/);
  assert.match(workflow, /release-manifest-gate.mjs/);
  assert.match(workflow, /Require passing CI on exact main source commit/);
  assert.match(workflow, /release-ci-source-gate.mjs/);
  assert.match(workflow, /actions: read/);
  assert.match(workflow, /cargo audit --file src-tauri\/Cargo.lock/);
  assert.match(workflow, /pnpm audit --prod --audit-level high/);
  assert.match(workflow, /Enforce production updater and Linux installer signing credentials/);
  assert.match(workflow, /Enforce macOS Developer ID signing and notarization credentials/);
  assert.match(workflow, /Verify actual macOS app Developer ID signature and Gatekeeper assessment/);
  assert.match(workflow, /codesign --verify --deep --strict/);
  assert.match(workflow, /spctl --assess --type execute/);
  assert.match(workflow, /Missing Linux installer signing credentials/);
  assert.match(workflow, /linux_gpg_fingerprint/);
  assert.match(workflow, /Unexpected Linux release signer fingerprint/);
  assert.doesNotMatch(workflow, /skipping installer signatures/i);
});

test("every release is attacked on every system before it is published", () => {
  const attack = workflow.split("\n  attack:\n")[1]?.split(/\n  \w[\w-]*:\n/)[0];
  assert.ok(attack, "release.yml has no attack job");
  for (const platform of ["macos-latest", "ubuntu-22.04", "windows-latest"]) assert.ok(attack.includes(`platform: ${platform}`), platform);
  // The program out of the installers, and an attack that could not run is a failure.
  assert.match(attack, /attack-release\.mjs --artifacts artifacts --strict/);
  assert.doesNotMatch(attack, /continue-on-error|\|\| true/);

  // On every change too, where the program was built from the same commit.
  const tests = readFileSync(new URL("../.github/actions/rust-tests/action.yml", import.meta.url), "utf8");
  assert.equal(tests.match(/node scripts\/attack-release\.mjs --cli/g)?.length, 2, "Linux, and the two others");
});

test("the browser extension is released under a version of its own", () => {
  const job = (name) => workflow.split(`\n  ${name}:\n`)[1]?.split(/\n  \w[\w-]*:\n/)[0] ?? "";
  // Before anything is built, because a release can only be stopped cheaply there.
  assert.match(job("preflight"), /releases\/latest[^]*package-chrome-extension\.mjs --check-since "\$PREVIOUS"/);
  assert.match(job("ide-extensions"), /package-chrome-extension\.mjs --out[^]*gh release upload[^]*little-monkey-chrome-\*\.zip[^]*little-monkey-firefox-\*\.zip/);
  assert.match(workflow.split("releaseBody: |")[1].split("generateReleaseNotes")[0], /little-monkey-chrome-<version>\.zip/);
});

test("the extension for Safari is released only with the app's own signature", () => {
  const job = workflow.split("\n      - name: Verify actual macOS app Developer ID signature")[1]?.split("\n      - name: ")[0] ?? "";
  const own = job.split('SAFARI="$APP/Contents/PlugIns/LittleMonkeySafari.appex"')[1];
  assert.ok(own, "the release does not look at the extension for Safari");
  for (const wanted of [
    'codesign --verify --strict --verbose=2 "$SAFARI"',
    "Authority=Developer ID Application:",
    "TeamIdentifier=$APPLE_TEAM_ID",
    "flags=.*runtime",
    "^Timestamp=",
    "com.apple.security.app-sandbox",
    `--check-notarization \\\n            -R='${SAFARI_RULE}' "$SAFARI"`,
  ]) assert.ok(own.includes(wanted), wanted);
  // It is signed while the app is built, so the certificate has to be there before.
  assert.ok(workflow.indexOf("Import Apple signing certificate") < workflow.indexOf("uses: tauri-apps/tauri-action@"));
  assert.match(workflow.split("uses: tauri-apps/tauri-action@")[1].split("with:")[0], /APPLE_SIGNING_IDENTITY: /);
});

test("the release sends the verified DMG to AA-Box without giving the Mac draft access", () => {
  const job = workflow.split("\n  install-macos:\n")[1]?.split(/\n  \w[\w-]*:\n/)[0];
  assert.match(job, /macos-release-check\.yml/);
  assert.match(job, /mode: install/);
  const coordinator = readFileSync(new URL("../.github/workflows/macos-release-check.yml", import.meta.url), "utf8");
  const mac = readFileSync(new URL("../.github/actions/release-macos/action.yml", import.meta.url), "utf8");
  assert.match(coordinator, /path: .*runner\.temp.*\/image\.cms/);
  assert.match(mac, /path: .*runner\.temp.*\/recipient\.pem/);
  assert.doesNotMatch(mac, /secrets\.|MACOS_HELPER_TOKEN|contents: write/);
  assert.doesNotMatch(job + coordinator + mac, /continue-on-error|\|\| true/);
  assert.match(mac, /macos-release-check\.sh receive[^]*system-install\.mjs --confirm-disposable[^]*install-smoke\.mjs --require-clean/);
  assert.equal((mac.match(/--previous-version "\$PREVIOUS_VERSION"/g) ?? []).length, 2);
});

test("every release tries its extension in an ordinary Safari, and does not wait for the result", () => {
  const job = workflow.split("\n  safari:\n")[1]?.split(/\n  \w[\w-]*:\n/)[0];
  assert.ok(job, "release.yml has no safari job");
  assert.match(job, /macos-release-check\.yml/);
  assert.match(job, /mode: safari/);
  const mac = readFileSync(new URL("../.github/actions/release-macos/action.yml", import.meta.url), "utf8");
  assert.match(mac, /try-safari-extension\.mjs --artifacts artifacts --confirm-disposable/);
  // A failure has to be seen.
  assert.doesNotMatch(job + mac, /continue-on-error|\|\| true/);
  assert.doesNotMatch(workflow.match(/\n  publish:\n[^]*?needs: \[(.*)\]/)[1], /safari/);
});

test("fast release gate actually executes source-commit and signing-key tests", () => {
  const fast = readFileSync(new URL("../.github/workflows/release-contract-fast.yml", import.meta.url), "utf8");
  const execution = fast.split("      - name: Real Node tests of all offline acceptance and publication contracts")[1]
    ?.split("      - name: Detect stale live owner links")[0];
  assert.ok(execution?.includes("node --test"), "fast gate has no actual Node test command");
  assert.match(execution, /scripts\/release-ci-source-gate\.test\.mjs/);
  assert.match(execution, /scripts\/release-trust-pins\.test\.mjs/);
  assert.match(execution, /scripts\/release-manifest-gate\.test\.mjs/);
  assert.match(execution, /scripts\/package-chrome-extension\.test\.mjs/);
  assert.match(execution, /scripts\/build-safari-extension\.test\.mjs/);
  assert.match(execution, /scripts\/lib\/attack\/attacks\.test\.mjs/);
});

test("workflows and composite actions select Node 24 and pin external actions", () => {
  for (const kind of ["workflows", "actions"]) {
    const root = new URL("../.github/" + kind + "/", import.meta.url);
    for (const file of readdirSync(root, { recursive: true })) {
      if (!/\.ya?ml$/.test(file)) continue;
      const source = readFileSync(new URL(file, root), "utf8");
      for (const [, version] of source.matchAll(/^\s*node-version:\s*['"]?([^'"\s#]+)/gm)) {
        assert.equal(version, "24", file);
      }
      for (const [, action] of source.matchAll(/^\s*(?:-\s+)?uses:\s*['"]?([^'"\s#]+)/gm)) {
        if (!action.startsWith("./")) assert.match(action, /@[a-f0-9]{40}$/, file + ": " + action);
      }
    }
  }
});

test("no workflow builds for Intel Macs", () => {
  const folder = new URL("../.github/workflows/", import.meta.url);
  const files = readdirSync(folder).filter((name) => /\.ya?ml$/.test(name));
  assert.ok(files.includes("release.yml"));
  for (const file of files) {
    // `macos-13` was the last plain name of an Intel machine; GitHub has removed it,
    // so a job that asks for it waits a day and is then cancelled.
    assert.doesNotMatch(
      readFileSync(new URL(file, folder), "utf8"),
      /x86_64-apple-darwin|macos-x86_64|darwin-x86_64|\bmacos-(?:1[0-3]|\d+-(?:intel|large))\b/,
      file,
    );
  }
});
