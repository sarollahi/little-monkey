#!/usr/bin/env node
/**
 * The heavy checks of CI, and which of them a change needs. One job starts all
 * of them at once in the helper repository, see docs/ci-helper.md.
 *
 * As a script it writes the chosen list to GITHUB_OUTPUT for
 * `helper-checks.yml`.
 */
import { execFileSync, spawnSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

/** Changes that can break any check run all of them. */
const MACHINERY = [
  ".github/actions/run-check/**",
  ".github/workflows/helper-checks.yml",
  "scripts/ci-checks.mjs",
  "scripts/run-checks-on-helper.mjs",
];
const CARGO = ["src-tauri/Cargo.toml", "src-tauri/Cargo.lock"];
const WHISPER = [
  ...CARGO,
  ".cargo/config.toml",
  "scripts/check-whisper-baseline.mjs",
  "src-tauri/src/local_whisper.rs",
  "src-tauri/src/m7_companion.rs",
  "src-tauri/src/lib.rs",
  "src/components/Talk/**",
  "src/components/Settings/CompanionPanel*",
  "src/lib/companionClient.ts",
  ".github/actions/local-whisper/**",
  ".github/actions/whisper-bundle/**",
  ".github/actions/whisper-transcription/**",
  ".github/workflows/release.yml",
];
const WAKE_WORD = [
  ...CARGO,
  "vendor/sherpa-onnx-sys/**",
  "scripts/stage-sherpa-runtime.mjs",
  "scripts/stage-wake-word-model.mjs",
  "scripts/verify-packaged-wake-assets.mjs",
  "scripts/lib/wakeWordAssets.test.mjs",
  "src-tauri/src/local_wake_word.rs",
  "src-tauri/src/local_whisper.rs",
  "src-tauri/src/m7_companion.rs",
  "src-tauri/src/bin/wake-word-e2e.rs",
  "src-tauri/tauri.conf.json",
  "src/components/Talk/**",
  "src/components/Settings/VoiceSettingsSection.tsx",
  "src/lib/companionClient.ts",
  "src/lib/talkAudio*",
  "src/lib/talkClient.ts",
  "src/lib/talkEngine*",
  "src/lib/wakeWordWalkthrough.e2e.test.ts",
  ".github/actions/wake-word-runtime/**",
  ".github/actions/wake-word-bundle/**",
];
const SECURE_STORE = [
  ...CARGO,
  "src-tauri/src/channels/**",
  "src-tauri/src/daemon_commands.rs",
  "src-tauri/src/bin/monkey-cli/channels_cli.rs",
  "src-tauri/src/bin/monkey-cli/daemon/**",
  "src-tauri/examples/channel_secure_store_service_e2e.rs",
  ".github/actions/channel-secure-store/**",
];
const SD_RUNTIME = [
  "scripts/stage-managed-runtime.mjs",
  "scripts/lib/managedRuntimeManifest.mjs",
  "scripts/lib/managedRuntimeManifest.test.mjs",
  "src-tauri/build.rs",
  "src-tauri/src/managed_runtime.rs",
  "src/lib/weightFileHints.ts",
  "src/lib/weightFileHints.test.ts",
  ".github/actions/sd-runtime/**",
];
const ARTIFACT_ISOLATION = [
  ...CARGO,
  "src-tauri/src/artifacts.rs",
  "src-tauri/examples/verify_artifact_ipc_isolation.rs",
  "src-tauri/capabilities/**",
  "src/components/Workspace/ArtifactPane.tsx",
  ".github/actions/artifact-isolation/**",
];
const HNSW = [
  ...CARGO,
  "src-tauri/src/knowledge_pipeline/hnsw.rs",
  "src-tauri/src/knowledge_pipeline/hnsw/**",
  "src-tauri/src/knowledge_pipeline.rs",
  ".github/actions/hnsw-acceptance/**",
];
const IMESSAGE = [
  ...CARGO,
  "src-tauri/examples/imessage_installed_service_e2e.rs",
  "src-tauri/src/bin/monkey-cli/daemon/**",
  "src-tauri/src/imessage_helper/**",
  "docs/imessage-installed-service-e2e.md",
  ".github/actions/imessage-harness/**",
];
/** The background service and its channels, which every messaging check uses. */
const MESSAGING = [
  ...CARGO,
  "src-tauri/src/bin/monkey-cli/channels_cli.rs",
  "src-tauri/src/bin/monkey-cli/daemon/**",
];
const service = (name, example = name.replaceAll("-", "_")) => [
  ...MESSAGING,
  `src-tauri/examples/${example}_installed_service_e2e.rs`,
  `.github/actions/service-${name}/**`,
];
const MESSAGING_HARNESSES = [
  ...MESSAGING,
  "src-tauri/examples/*_installed_service_e2e.rs",
  "src-tauri/src/bin/monkey-cli/telecom_cli.rs",
  "src-tauri/src/channels/policy.rs",
  ".github/actions/messaging-harnesses/**",
];
const MLX = [
  "scripts/swarm-mlx-lora.mjs",
  "scripts/swarm-mlx-training-deployment-rollback.mjs",
  "scripts/swarm-mlx-training-deployment-rollback.contract.test.mjs",
  ".github/actions/mlx-hardware/**",
];
const GRAPHICS_CARDS = [
  ...CARGO,
  "scripts/stage-managed-runtime.mjs",
  "scripts/lib/managedRuntimeManifest.mjs",
  "src-tauri/build.rs",
  "src-tauri/src/graphics_cards.rs",
  "src-tauri/src/managed_runtime.rs",
  "src-tauri/src/runtime_adapter.rs",
  "src-tauri/src/m3_production.rs",
  "src-tauri/tests/m3_compatibility_harness.rs",
  ".github/actions/graphics-cards/**",
];
const LORA_TRAINING = [
  "src-tauri/src/lora_training.rs",
  "src-tauri/src/lora_training/**",
  "packaging/mlx/service/mlx_server.py",
  "packaging/mlx/service/runtime_router.py",
  // Pins the versions of MLX and mlx-lm.
  "scripts/build-mlx-package.mjs",
  ".github/actions/lora-training/**",
];
const LORA_TRAINING_GGUF = [
  "src-tauri/src/lora_training.rs",
  "src-tauri/src/lora_training/**",
  "packaging/lora/**",
  // The llama.cpp that loads the adapters.
  "scripts/stage-managed-runtime.mjs",
  "scripts/lib/managedRuntimeManifest.mjs",
  ".github/actions/lora-training-gguf/**",
];

const SAFARI = [
  "scripts/build-safari-extension.mjs",
  "src-tauri/safari/**",
  "extensions/little-monkey-chrome/**",
  ".github/actions/safari-extension/**",
];

/** The extension and both ends of its connection to the app. */
const BROWSER_ACCEPTANCE = [
  ...CARGO,
  "extensions/little-monkey-chrome/**",
  "scripts/browser-acceptance.mjs",
  "scripts/lib/browserAcceptance/**",
  "src-tauri/src/chrome_bridge.rs",
  "src-tauri/src/helper_requests.rs",
  "src-tauri/src/bin/monkey-cli/chrome_tool.rs",
  "src/lib/browserPanel.ts",
  ".github/actions/browser-acceptance/**",
];

const LINUX = "ubuntu-22.04";
const WINDOWS = "windows-latest";
const MAC = "macos-latest";
/** One runner for every platform a release is built for. */
const RELEASE_RUNNERS = [LINUX, "ubuntu-24.04-arm", WINDOWS, "windows-11-arm", MAC];

const on = (runners, check, minutes, when) => [runners].flat().map((runner) => ({ check, runner, minutes, when }));

/**
 * `when` says which changes need a check:
 * - "always": every change
 * - "rust": every change that can reach the Rust build or its tests
 * - a list of paths: a change to one of them
 */
export const CHECKS = {
  // Part of the `CI` workflow for pushes too, so a release waits for them.
  ci: [
    // Real compilation and tests on every system, because code behind
    // `#[cfg(target_os = ...)]` for another system is never even compiled.
    // macOS is Apple Silicon, so ARM-only paths are exercised as well.
    ...on(LINUX, "rust-tests", 180, "always"),
    ...on([WINDOWS, MAC], "rust-tests", 180, "rust"),
    // Drives the Rust provider directly and never loads the frontend.
    ...on(LINUX, "computer-use-e2e", 90, "always"),
    ...on([WINDOWS, MAC], "computer-use-e2e", 90, "rust"),
    // These three load the frontend or its browser worker.
    ...on(WINDOWS, "computer-use-full-product", 35, "always"),
    ...on(LINUX, "computer-use-mixed-browser", 35, "always"),
    // 45 minutes: a cold Windows build plus the real UIA provider, which may take
    // three minutes for one call.
    ...on(WINDOWS, "computer-use-remote-windows", 45, "always"),
  ],
  // Part of `CI` for pull requests only. After a merge `heavy-checks.yml` runs
  // them, so that they do not hold back a release.
  other: [
    ...on(LINUX, "execution-target-contract", 60, "rust"),
    ...on(LINUX, "execution-target-docker", 60, "rust"),
    ...on(LINUX, "execution-target-ssh", 60, "rust"),
    ...on(LINUX, "extension-sdk-guests", 60, "rust"),
    ...on(LINUX, "extension-developer-loop", 60, "rust"),
    ...on(["ubuntu-24.04-arm", "windows-11-arm"], "extension-host-runtime", 60, "rust"),
    ...on([LINUX, WINDOWS, MAC], "cargo-lock", 20, "always"),
    ...on(RELEASE_RUNNERS, "local-whisper", 90, WHISPER),
    ...on(LINUX, "whisper-transcription", 25, WHISPER),
    // Builds the app like `wake-word-bundle` below, which takes about an hour.
    ...on(LINUX, "whisper-bundle", 120, WHISPER),
    ...on(RELEASE_RUNNERS, "wake-word-runtime", 60, WAKE_WORD),
    ...on(RELEASE_RUNNERS, "wake-word-bundle", 120, WAKE_WORD),
    // The limit is the point here as much as the steps are: a credential prompt
    // or a service that will not stop must fail, not sit on a runner.
    ...on([LINUX, WINDOWS, MAC], "channel-secure-store", 60, SECURE_STORE),
    ...on(RELEASE_RUNNERS, "sd-runtime", 45, SD_RUNTIME),
    ...on([WINDOWS, "windows-11-arm"], "artifact-isolation", 90, ARTIFACT_ISOLATION),
    ...on(LINUX, "graphics-cards", 60, GRAPHICS_CARDS),
    ...on(LINUX, "hnsw-acceptance", 150, HNSW),
    // These five talk to a real server that runs on the same machine. The other
    // services need accounts of a person, so CI only compiles their programs.
    ...on(LINUX, "service-email", 60, service("email")),
    ...on(LINUX, "service-home-assistant", 60, service("home-assistant")),
    ...on(LINUX, "service-matrix", 50, service("matrix", "matrix_encrypted")),
    ...on(LINUX, "service-mattermost", 45, service("mattermost")),
    ...on(LINUX, "service-webchat", 45, service("webchat")),
    ...on(LINUX, "messaging-harnesses", 60, MESSAGING_HARNESSES),
    ...on("macos-15", "imessage-harness", 30, IMESSAGE),
    ...on("macos-15", "safari-extension", 15, SAFARI),
    // Chrome, Edge and Firefox, which share one build of the app's program.
    ...on(LINUX, "browser-acceptance", 60, BROWSER_ACCEPTANCE),
    ...on("macos-15", "mlx-hardware", 50, MLX),
    ...on("macos-15", "lora-training", 90, LORA_TRAINING),
    ...on([LINUX, WINDOWS], "lora-training-gguf", 90, LORA_TRAINING_GGUF),
  ],
  // Only release jobs have a signed disk image. Never select this for a PR.
  "release-macos": on(MAC, "release-macos", 45, "always"),
  // `sd-runtime-qualification.yml`, which decides by itself when to run.
  "sd-qualification": [
    ...on([LINUX, WINDOWS, MAC], "sd-rust-compile", 45, "always"),
    ...on(RELEASE_RUNNERS, "sd-runtime", 45, "always"),
  ],
};
const SETS = {
  "pull-request": [...CHECKS.ci, ...CHECKS.other],
  ci: CHECKS.ci,
  other: CHECKS.other,
  "sd-qualification": CHECKS["sd-qualification"],
};

/** Matches like `paths` in a workflow: `*` stays inside one folder. */
export function matches(pattern, file) {
  const source = pattern
    .split(/(\*\*|\*)/)
    .map((part) => ({ "**": ".*", "*": "[^/]*" })[part] ?? part.replace(/[.+?^${}()|[\]\\]/g, "\\$&"))
    .join("");
  return new RegExp(`^${source}$`).test(file);
}

/**
 * Why a change can reach the Rust build or its tests, or "" if it cannot.
 *
 * The answer is "it can" unless every file is under `src/` or `docs/`, so a new
 * directory, a lockfile or a workflow counts without being listed here. Those
 * two are not enough on their own: Rust compiles in
 * `src/lib/redTeamFixtures.json` and a CLI test reads `src/lib/ingressClient.ts`.
 * No Rust code walks either directory, so it can only reach such a file by
 * naming it in a string. A file whose quoted name appears in the Rust tree
 * therefore counts too, and that keeps working for references added later.
 */
export function reachesRust(changed, isNamedInRust) {
  const outside = changed.find((file) => !/^(src|docs)\//.test(file));
  if (outside) return `${outside} is outside src/ and docs/`;
  const named = changed.find(isNamedInRust);
  return named ? `the Rust tree names ${named}` : "";
}

/** The checks of a set that a change needs. `changed` is null if it is unknown. */
export function select(set, changed, { isNamedInRust, everyRustChange = false }) {
  const checks = SETS[set];
  if (!checks) throw new Error(`Unknown set of checks: ${set}`);
  const everything = !changed?.length || changed.some((file) => MACHINERY.some((path) => matches(path, file)));
  const rust = everything || everyRustChange || Boolean(reachesRust(changed, isNamedInRust));
  return checks.filter(({ when }) => {
    if (everything || when === "always") return true;
    if (when === "rust") return rust;
    return changed.some((file) => when.some((path) => matches(path, file)));
  });
}

const git = (...args) => execFileSync("git", args, { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });

/** The files of this event, or null if that is unknown and everything runs. */
function changedFiles(event, before) {
  let base;
  if (event === "pull_request") {
    // The first parent of the merge commit is the base branch, so this is
    // exactly what the pull request would change.
    base = "HEAD^1";
  } else if (event === "push" && /^[0-9a-f]{40}$/.test(before) && !/^0+$/.test(before)) {
    try {
      git("fetch", "--quiet", "--no-tags", "--depth=1", "origin", before);
    } catch {
      return null;
    }
    base = before;
  } else {
    return null;
  }
  return git("diff", "--name-only", "--no-renames", "-z", base, "HEAD").split("\0").filter(Boolean);
}

function isNamedInRust(file) {
  const name = file.split("/").at(-1);
  const { status } = spawnSync("git", ["grep", "-qF", "-e", `${name}"`, "-e", `${name}'`, "--", "src-tauri", "vendor"]);
  // 1 means "no match". Anything else, an error included, counts as a match.
  return status !== 1;
}

function main() {
  const { CHECK_SET, GITHUB_EVENT_NAME, BEFORE_SHA = "", GITHUB_OUTPUT } = process.env;
  const push = GITHUB_EVENT_NAME === "push";
  // `CI` tests a push completely, whatever it changes.
  const changed = push && CHECK_SET === "ci" ? null : changedFiles(GITHUB_EVENT_NAME, BEFORE_SHA);
  const chosen = select(CHECK_SET, changed, { isNamedInRust, everyRustChange: push });
  console.log(changed?.length ? `${changed.length} changed files.` : "No list of changed files, so every check runs.");
  if (changed?.length) console.log(`Rust: ${reachesRust(changed, isNamedInRust) || "not reached by this change"}.`);
  for (const check of SETS[CHECK_SET]) {
    console.log(`${chosen.includes(check) ? "run " : "skip"} ${check.check} (${check.runner})`);
  }
  const list = chosen.map(({ check, runner, minutes }) => ({ check, runner, minutes }));
  if (GITHUB_OUTPUT) appendFileSync(GITHUB_OUTPUT, `checks=${JSON.stringify(list)}\n`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
