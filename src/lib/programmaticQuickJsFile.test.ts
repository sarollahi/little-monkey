import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

/**
 * The background runner has its own copy of the QuickJS file that the window gets
 * from npm. An update of the package has to update the copy as well: the runner
 * calls its functions by short names, which the package may give out anew.
 */
describe("the runner's copy of QuickJS", () => {
  it("is the file of the installed package", () => {
    const quickJs = createRequire(createRequire(import.meta.url).resolve("quickjs-emscripten"));
    const installed = readFileSync(quickJs.resolve("@jitl/quickjs-wasmfile-release-sync/wasm"));
    const copy = readFileSync(new URL("../../src-tauri/src/program_runtime/quickjs.wasm", import.meta.url));
    expect(
      installed.equals(copy),
      "Copy the package's dist/emscripten-module.wasm to src-tauri/src/program_runtime/quickjs.wasm, check the names in Guest::new and run the tests of program_runtime",
    ).toBe(true);
  });
});
