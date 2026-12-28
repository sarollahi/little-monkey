import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import type { Plugin } from "vite";

const PREFIX = "virtual:preview-frame/";
const FILES: Record<string, string> = { react: "react.tsx", icons: "icons.ts", d3: "d3.js" };

/**
 * Makes the scripts of a component preview. They run in a frame that may load
 * nothing, so each is bundled here into one text the app can put in the page.
 */
export function previewFrame(): Plugin {
  return {
    name: "preview-frame",
    resolveId: (id) => (id.startsWith(PREFIX) ? `\0${id}` : undefined),
    async load(id) {
      if (!id.startsWith(`\0${PREFIX}`)) return undefined;
      const name = id.slice(PREFIX.length + 1);
      const { outputFiles } = await build({
        entryPoints: [fileURLToPath(new URL(`./src/lib/previewFrame/${FILES[name]}`, import.meta.url))],
        bundle: true,
        minify: true,
        write: false,
        format: "iife",
        target: "es2020",
        jsx: "automatic",
        legalComments: "none",
        define: { "process.env.NODE_ENV": '"production"' },
        plugins: name === "react" ? [] : [{
          // One React for the whole frame.
          name: "shared-react",
          setup(bundle) {
            bundle.onResolve({ filter: /^react$/ }, () => ({ path: "react", namespace: "shared" }));
            bundle.onLoad({ filter: /.*/, namespace: "shared" }, () => ({ contents: "module.exports = window.$preview.modules.react.default" }));
          },
        }],
      });
      return `export default ${JSON.stringify(outputFiles[0].text)}`;
    },
  };
}
