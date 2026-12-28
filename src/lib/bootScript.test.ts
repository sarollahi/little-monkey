import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { runInNewContext } from "node:vm";
import { describe, expect, it } from "vitest";

import { THEME_STORAGE_KEY } from "./theme";

/** `public/boot.js` is loaded as is, before the app, so it cannot import the
 * key it reads. This runs the real file against the app's own constant. */
function boot({ stored, dark = false, search = "" }: { stored: string | null | Error; dark?: boolean; search?: string }) {
  const attributes: Record<string, string> = {};
  runInNewContext(readFileSync(resolve(__dirname, "../../public/boot.js"), "utf8"), {
    document: { documentElement: { setAttribute: (name: string, value: string) => { attributes[name] = value; } } },
    window: { location: { search }, matchMedia: () => ({ matches: dark }) },
    localStorage: {
      getItem: (key: string) => {
        if (stored instanceof Error) throw stored;
        return key === THEME_STORAGE_KEY ? stored : null;
      },
    },
    URLSearchParams,
  });
  return attributes;
}

describe("the script that runs before the app", () => {
  it("uses the saved theme over the system's", () => {
    expect(boot({ stored: "dark" })["data-theme"]).toBe("dark");
    expect(boot({ stored: "light", dark: true })["data-theme"]).toBe("light");
  });

  it.each([["system"], [null], [new Error("blocked")]])("follows the system when the saved theme is %s", (stored) => {
    expect(boot({ stored, dark: true })["data-theme"]).toBe("dark");
    expect(boot({ stored })["data-theme"]).toBe("light");
  });

  it("draws the empty layout, but not in the small floating windows", () => {
    expect(boot({ stored: null })).toHaveProperty("data-boot-shell");
    expect(boot({ stored: null, search: "?overlay=1" })).not.toHaveProperty("data-boot-shell");
    expect(boot({ stored: null, search: "?dictate=1" })).not.toHaveProperty("data-boot-shell");
  });
});
