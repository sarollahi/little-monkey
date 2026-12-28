import { defineConfig } from "vitest/config";
import { previewFrame } from "./previewFramePlugin";

// Assertions on formatted numbers and dates are written for US English, and
// Node reads its default locale from the environment when it starts. Set it here
// so the worker processes inherit it, whatever the machine is set to.
process.env.LC_ALL = "en_US.UTF-8";

// Node 25 turned on its own `localStorage` global. Without a backing file it is
// undefined, and it hides the one jsdom provides. Older versions leave it off,
// and some reject the flag.
const nodeMajor = Number(process.versions.node.split(".")[0]);
const execArgv = nodeMajor >= 25 ? ["--no-experimental-webstorage"] : [];

// Kept separate from vite.config.ts (which is tailored to `tauri dev`) so
// test runs never interact with the Tauri dev-server expectations there.
export default defineConfig({
  plugins: [previewFrame()],
  test: {
    environment: "node",
    // Style sheets are empty in tests, except the one read as text.
    css: { include: [/tailwindcss[\\/]index\.css/] },
    execArgv,
    // `sdk/**` covers the checked-in-template client SDKs (TypeScript
    // request-building tests only — no real network calls, no Python/shell).
    include: ["src/**/*.test.{ts,tsx}", "sdk/**/*.test.ts", "extensions/little-monkey-chrome/*.test.js"],
  },
});
