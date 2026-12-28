/** A server may color parts of its address, so escape codes can sit inside. */
const STYLE = "(?:\\u001B\\[[0-9;]*m)*";
const ADDRESS = new RegExp(
  `(https?)://${STYLE}(localhost|127\\.0\\.0\\.1|0\\.0\\.0\\.0|\\[::1?\\])${STYLE}(?![\\w-]|\\.\\w)((?::${STYLE}\\d{1,5})?)((?:${STYLE}/[^\\s"'<>\`\\u001B]*)?)`,
  "g",
);

const withoutStyle = (text: string) => text.replace(/\u001B\[[0-9;]*m/g, "");

/** The page a command says it serves on this computer, or `null`. Servers
 * print their address when they start and may log requests under it later, so
 * the newest address of a start page wins over any deeper one. */
export function localPage(output: string): string | null {
  if (!output.includes("://")) return null;
  let start: string | null = null;
  let first: string | null = null;
  for (const [, scheme, host, port, path] of output.matchAll(ADDRESS)) {
    // "All interfaces" is where a server listens, not an address to visit.
    const name = host === "0.0.0.0" || host === "[::]" ? "localhost" : host;
    const place = withoutStyle(path).replace(/[).,;:!?\]}]+$/, "");
    const url = `${scheme}://${name}${withoutStyle(port)}${place || "/"}`;
    if (Number(withoutStyle(port).slice(1)) > 65535) continue;
    if (place === "" || place === "/") start = url;
    first ??= url;
  }
  return start ?? first;
}
