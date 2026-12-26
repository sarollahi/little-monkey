/**
 * The colors for words are readable on every background of the app.
 *
 * The browser audit measures what is on a screen; this holds the definitions,
 * so a new value fails here in a second and with its name.
 */
import { describe, expect, it } from "vitest";
import * as fs from "node:fs";
import * as path from "node:path";
import { codeThemeDark, codeThemeLight } from "./codeTheme";

type Rgb = [number, number, number];

function parse(color: string): Rgb | null {
  const hex = /^#([0-9a-f]{6})$/i.exec(color);
  if (hex) return [0, 2, 4].map((at) => Number.parseInt(hex[1].slice(at, at + 2), 16)) as Rgb;
  const hsl = /^hsl\((\d+), (\d+)%, (\d+)%\)$/.exec(color);
  if (!hsl) return null;
  const [hue, saturation, lightness] = [Number(hsl[1]), Number(hsl[2]) / 100, Number(hsl[3]) / 100];
  const reach = saturation * Math.min(lightness, 1 - lightness);
  const channel = (offset: number) => {
    const at = (offset + hue / 30) % 12;
    return Math.round(255 * (lightness - reach * Math.max(-1, Math.min(at - 3, 9 - at, 1))));
  };
  return [channel(0), channel(8), channel(4)];
}

function ratio(first: Rgb, second: Rgb): number {
  const luminance = (color: Rgb) =>
    color
      .map((value) => value / 255)
      .map((share) => (share <= 0.04045 ? share / 12.92 : ((share + 0.055) / 1.055) ** 2.4))
      .reduce((sum, value, index) => sum + value * [0.2126, 0.7152, 0.0722][index], 0);
  const [light, dark] = [luminance(first), luminance(second)].sort((a, b) => b - a);
  return (light + 0.05) / (dark + 0.05);
}

function over(front: Rgb, behind: Rgb, alpha: number): Rgb {
  return front.map((value, index) => Math.round(value * alpha + behind[index] * (1 - alpha))) as Rgb;
}

const css = fs.readFileSync(path.resolve(__dirname, "../index.css"), "utf8");

/** The values of one theme, with those of its accent on top. */
function valuesOf(...selectors: string[]): Map<string, string> {
  const values = new Map<string, string>();
  for (const selector of selectors) {
    const start = css.indexOf(`${selector} {`);
    if (start < 0) throw new Error(`index.css has no ${selector}`);
    const block = css.slice(start, css.indexOf("}", start));
    for (const [, name, value] of block.matchAll(/--c-([a-z0-9-]+): ([^;]+);/g)) values.set(name, value);
  }
  return values;
}

function colorOf(values: Map<string, string>, name: string): Rgb {
  const value = values.get(name) ?? "";
  const other = /^var\(--c-([a-z0-9-]+)\)$/.exec(value);
  const color = other ? colorOf(values, other[1]) : parse(value);
  if (!color) throw new Error(`--c-${name} is not a plain color: ${value}`);
  return color;
}

const ACCENTS = ["indigo", "blue", "teal", "rose", "amber"];
const LIGHT = ":root";
const DARK = ':root[data-theme="dark"]';
const BACKGROUNDS = ["background", "surface", "surface-2"];

const THEMES = ACCENTS.flatMap((accent) => [
  { name: `light, ${accent}`, values: valuesOf(LIGHT, `:root[data-accent="${accent}"]`) },
  { name: `dark, ${accent}`, values: valuesOf(LIGHT, DARK, `${DARK}[data-accent="${accent}"]`) },
]);

describe.each(THEMES)("$name", ({ values }) => {
  it.each(["foreground", "muted", "faint", "accent-text", "danger-text", "success-text", "warning-text"])(
    "%s is readable on every background",
    (name) => {
      for (const background of BACKGROUNDS) {
        expect(ratio(colorOf(values, name), colorOf(values, background)), background).toBeGreaterThanOrEqual(4.5);
      }
    },
  );

  it.each(["danger", "success", "warning"])("%s is readable on a tint of itself", (name) => {
    for (const background of BACKGROUNDS) {
      const tint = over(colorOf(values, name), colorOf(values, background), 0.1);
      expect(ratio(colorOf(values, `${name}-text`), tint), background).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("the text on a button is readable, also under the mouse", () => {
    const text = colorOf(values, "accent-foreground");
    expect(ratio(text, colorOf(values, "accent"))).toBeGreaterThanOrEqual(4.5);
    expect(ratio(text, colorOf(values, "accent-hover"))).toBeGreaterThanOrEqual(4.5);
  });
});

describe("code", () => {
  it.each([
    ["light", codeThemeLight, LIGHT],
    ["dark", codeThemeDark, DARK],
  ] as const)("every color of the %s theme is readable", (_name, theme, selector) => {
    const background = colorOf(valuesOf(LIGHT, selector), "surface-2");
    const colors = new Set(Object.values(theme).map((style) => String(style.color)));
    // Translucent ones mark what is not text, such as an indent guide.
    const solid = Array.from(colors).filter((color) => parse(color));
    expect(solid.length).toBeGreaterThan(6);
    for (const color of solid) expect(ratio(parse(color)!, background), color).toBeGreaterThanOrEqual(4.5);
  });
});
