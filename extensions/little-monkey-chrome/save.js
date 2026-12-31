/**
 * Files that go from a page into the project. The browser's own downloads are
 * not used: they need one more permission, Safari has none, and the file would
 * land where the agent cannot see it. The app says where it goes and asks first.
 */
import { siteOf } from "./site.js";
import { toBase64 } from "./picture.js";

/** As in chrome_bridge.rs, `MAX_SAVE`. */
const MOST = 25 * 1024 * 1024;
const TOO_LARGE = `Files can have ${MOST / 1024 / 1024} MB at most.`;
/** In base64, and a multiple of four, so that each part can be read alone. */
const PART = 800000;

/** The address and the name that the link in a numbered element gives a file. */
export function linkedFile(number, address) {
  if (address) return { url: new URL(address, document.baseURI).href, name: "" };
  const element = document.querySelector(`[data-little-monkey="${number}"]`);
  if (!element) return { wrong: `There is no element ${number} any more. Read the page again.` };
  const link = element.closest("a[href]") ?? element.querySelector("a[href]");
  const url = link?.href || element.currentSrc || element.src;
  if (!url) return { wrong: `Element ${number} has no address of a file. A click may show one.` };
  return { url, name: link?.download || "" };
}

/** Loads `url` as the page itself does, for what belongs to it. Runs there. */
export async function loadInPage(url, most) {
  try {
    const answer = await fetch(url, { credentials: "include" });
    if (!answer.ok) return { wrong: `The site answered with ${answer.status}.` };
    if (Number(answer.headers.get("content-length")) > most) return { large: true };
    const blob = await answer.blob();
    if (blob.size > most) return { large: true };
    const data = await new Promise((done, failed) => {
      const reader = new FileReader();
      reader.onload = () => done(reader.result.slice(reader.result.indexOf(",") + 1));
      reader.onerror = () => failed(reader.error);
      reader.readAsDataURL(blob);
    });
    return { data, size: blob.size, type: blob.type, named: answer.headers.get("content-disposition") || "", url: answer.url || url };
  } catch (error) {
    return { wrong: String(error?.message || error) };
  }
}

/** The same from here, for another site that the user allowed. */
async function loadHere(url) {
  const answer = await fetch(url, { credentials: "include" });
  if (!answer.ok) throw new Error(`The site answered with ${answer.status}.`);
  if (Number(answer.headers.get("content-length")) > MOST) throw new Error(TOO_LARGE);
  const bytes = new Uint8Array(await answer.arrayBuffer());
  if (bytes.length > MOST) throw new Error(TOO_LARGE);
  return { data: toBase64(bytes), size: bytes.length, type: answer.headers.get("content-type") || "", named: answer.headers.get("content-disposition") || "", url: answer.url };
}

/** The name in a Content-Disposition header, or the end of the address. */
export function fileName(named, url) {
  const wide = /filename\*\s*=\s*(?:UTF-8|utf-8)''([^;]+)/.exec(named)?.[1];
  const plain = /filename\s*=\s*(?:"((?:[^"\\]|\\.)*)"|([^;]+))/.exec(named);
  try {
    if (wide) return decodeURIComponent(wide.trim());
    if (plain) return (plain[1]?.replace(/\\(.)/g, "$1") ?? plain[2]).trim();
    const { protocol, pathname } = new URL(url);
    return protocol.startsWith("http") ? decodeURIComponent(pathname.split("/").pop()) : "";
  } catch {
    return "";
  }
}

/** `run` runs a function in the tab, and `isAllowed` knows the user's sites. */
export async function loadFile(tab, { element, url: address }, run, isAllowed) {
  const link = await run(tab, linkedFile, [element ?? null, address ?? null]);
  if (link.wrong) throw new Error(link.wrong);
  const page = new URL((await chrome.tabs.get(tab)).url);
  const { protocol, origin } = new URL(link.url);
  let file;
  if (["blob:", "data:"].includes(protocol) || origin === page.origin) {
    file = await run(tab, loadInPage, [link.url, MOST]);
    if (file.large) throw new Error(TOO_LARGE);
    if (file.wrong) throw new Error(`The file could not be loaded. ${file.wrong}`);
  } else {
    const site = siteOf(link.url);
    if (!site) throw new Error("Only files with a web address can be saved");
    if (!await isAllowed(site.pattern)) throw new Error(`The file is on ${site.host}, which the user has not allowed. Open that site first, and they are asked.`);
    file = await loadHere(link.url).catch((error) => {
      throw new Error(`The file could not be loaded. ${error?.message ?? error}`);
    });
  }
  return { ...file, name: link.name || fileName(file.named, file.url) };
}

/** Sends a file to the app ahead of the answer, in parts that a browser takes. */
export function sendFile(post, { data, name, type, size }) {
  const file = crypto.randomUUID().replaceAll("-", "");
  for (let start = 0; start < Math.max(data.length, 1); start += PART) {
    post({ type: "part", file, data: data.slice(start, start + PART) });
  }
  return { file, name, type: type.split(";")[0].trim().toLowerCase(), size };
}
