import type { CSSProperties } from "react";
import oneDark from "react-syntax-highlighter/dist/esm/styles/prism/one-dark";
import oneLight from "react-syntax-highlighter/dist/esm/styles/prism/one-light";

type CodeTheme = Record<string, CSSProperties>;

/**
 * The colors of code, readable on the app's own backgrounds.
 *
 * One Light and One Dark are made for their own editor background and are too
 * faint on ours: a comment had 2.3:1 where small text needs 4.5:1. Each color
 * keeps its hue and is only as much darker, or lighter in the dark theme, as it
 * has to be.
 */
const READABLE: Record<string, string> = {
  // One Light
  "hsl(119, 34%, 47%)": "hsl(119, 34%, 36%)",
  "hsl(198, 99%, 37%)": "hsl(198, 99%, 33%)",
  "hsl(221, 87%, 60%)": "hsl(221, 87%, 53%)",
  "hsl(230, 1%, 62%)": "hsl(230, 1%, 43%)",
  "hsl(230, 4%, 64%)": "hsl(230, 4%, 44%)",
  "hsl(35, 99%, 36%)": "hsl(35, 99%, 31%)",
  "hsl(5, 74%, 59%)": "hsl(5, 74%, 47%)",
  // One Dark
  "hsl(220, 10%, 40%)": "hsl(220, 10%, 56%)",
  "hsl(220, 14%, 45%)": "hsl(220, 14%, 57%)",
  "hsl(220, 9%, 55%)": "hsl(220, 9%, 56%)",
  "hsl(5, 48%, 51%)": "hsl(5, 48%, 61%)",
};

function readable(theme: CodeTheme): CodeTheme {
  return Object.fromEntries(
    Object.entries(theme).map(([selector, style]) => {
      const color = typeof style.color === "string" ? READABLE[style.color] : undefined;
      return [selector, color ? { ...style, color } : style];
    }),
  );
}

export const codeThemeLight = readable(oneLight as CodeTheme);
export const codeThemeDark = readable(oneDark as CodeTheme);
