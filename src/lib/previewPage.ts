import { COMPONENT_PACKAGES, renderMermaidToSvg, wrapArtifactDocument } from "./artifacts";

/** The CDN copy of Tailwind. A preview loads nothing from the network, and
 * without its styles such a page is a bare column of text. */
const TAILWIND_CDN = /<script\b[^>]*\bsrc\s*=\s*["'][^"']*(?:cdn\.tailwindcss\.com|@tailwindcss\/browser)[^"']*["'][^>]*>\s*<\/script>/gi;

const asScript = (code: string) => `<script>${code.replace(/<\/(?=script)/gi, "<\\/").replace(/<!--/g, "<\\!--")}</script>`;
const asStyle = (css: string) => `<style>${css.replace(/<\/(?=style)/gi, "<\\/")}</style>`;

/** The page as it stands, or null when it first has to be made. */
export function readyPage(kind: string, content: string): string | null {
  if (kind === "svg") return wrapArtifactDocument("svg", content);
  return kind === "html" && content.search(TAILWIND_CDN) < 0 ? content : null;
}

async function componentPage(source: string): Promise<string> {
  const [{ compileComponent }, { tailwindStyles }, { default: frame }] = await Promise.all([
    import("./componentCompiler"),
    import("./previewStyles"),
    import("virtual:preview-frame/react"),
  ]);
  const { code, imports } = compileComponent(source);
  const missing = imports.filter((name) => !COMPONENT_PACKAGES.includes(name));
  if (missing.length > 0) throw new Error(`import "${missing.join('", "')}"`);
  const [styles, icons, d3] = await Promise.all([
    tailwindStyles(source),
    imports.includes("lucide-react") ? import("virtual:preview-frame/icons") : null,
    imports.includes("d3") ? import("virtual:preview-frame/d3") : null,
  ]);
  return [
    '<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">',
    asStyle(styles),
    asStyle("body{background:#fff;color:#111827}"),
    '</head><body><div id="root"></div>',
    ...[frame, icons?.default, d3?.default].flatMap((script) => (script ? [asScript(script)] : [])),
    asScript(`$preview.run(function ($modules, $exports, React) { "use strict";\n${code}\n});`),
    "</body></html>",
  ].join("");
}

/** The whole page for an artifact a browser can show. */
export async function makePage(kind: string, content: string): Promise<string> {
  const ready = readyPage(kind, content);
  if (ready !== null) return ready;
  if (kind === "react") return componentPage(content);
  if (kind === "mermaid") return wrapArtifactDocument("svg", await renderMermaidToSvg(content));
  const { tailwindStyles } = await import("./previewStyles");
  const styles = asStyle(await tailwindStyles(content)) + (/\btailwind\.config\b/.test(content) ? asScript("window.tailwind = {}") : "");
  let placed = false;
  return content.replace(TAILWIND_CDN, () => {
    if (placed) return "";
    placed = true;
    return styles;
  });
}
