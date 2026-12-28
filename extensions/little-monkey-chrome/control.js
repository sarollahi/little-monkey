/**
 * Pictures of a page, and a mouse and keyboard like the user's.
 *
 * This needs Chrome's `debugger` permission, which the extension only has while
 * the user wants it: the app then writes it into the manifest. With it Chrome no
 * longer keeps this extension to the sites that the user allowed. `allowed`
 * therefore runs a script in the page first, which Chrome still refuses
 * everywhere else, and nothing here happens without it.
 */
import { coveredParts, targetAt } from "./page.js";

/** Models scale larger pictures down themselves, and charge for the pixels. */
const LONGEST_SIDE = 1280;
/** In base64. The picture goes along with every later request of the turn. */
const MAX_PICTURE = 2000000;
const ANSWER_TIMEOUT = 8000;
/** Chrome shows a bar while this is in use, so it ends soon after the last step. */
const IDLE = 30000;
/** How long a "Cancel" in that bar holds. */
const REFUSED = 10 * 60000;

/** The tabs in use, each with the timer that ends it, and when. */
const sessions = new Map();
const listeners = [];
/** Calls `tell` with each tab that is no longer in use. */
export const onRelease = (tell) => listeners.push(tell);
/** What the last picture of a tab showed: the document, and how much smaller it is. */
const pictures = new Map();
let refusedUntil = 0;

const pause = (ms) => new Promise((done) => setTimeout(done, ms));

function forget(tab) {
  clearTimeout(sessions.get(tab)?.timer);
  sessions.delete(tab);
  for (const tell of listeners) tell(tab);
}

chrome.debugger?.onDetach.addListener(({ tabId }, reason) => {
  forget(tabId);
  if (reason === "canceled_by_user") refusedUntil = Date.now() + REFUSED;
});

// ------------------------------------------------------------- the connection

export async function send(tab, method, params = {}) {
  let timer;
  const late = new Promise((_, fail) => {
    timer = setTimeout(() => fail(new Error("The page did not react. It may be showing a pop-up dialog, which only the user can answer.")), ANSWER_TIMEOUT);
  });
  try {
    return await Promise.race([chrome.debugger.sendCommand({ tabId: tab }, method, params), late]);
  } finally {
    clearTimeout(timer);
  }
}

/** `idle`: how long to stay after this step, if nothing else wants it longer. */
export async function attach(tab, idle = IDLE) {
  if (!chrome.debugger) {
    throw new Error("This is turned off, as are pictures, mouse and keyboard. The user can turn them on in Little Monkey under Settings → Chrome, but not for Firefox or Safari.");
  }
  if (Date.now() < refusedUntil) {
    throw new Error("The user stopped pictures, mouse and keyboard in Chrome. Go on without them, or ask the user.");
  }
  if (!sessions.has(tab)) {
    await chrome.debugger.attach({ tabId: tab }, "1.3");
    sessions.set(tab, { until: 0 });
    // Chrome pauses a page in the background, and a click there never arrives.
    // The two together keep it going while the user looks at another tab.
    await send(tab, "Emulation.setFocusEmulationEnabled", { enabled: true });
    await send(tab, "Page.startScreencast", { format: "jpeg", quality: 1, maxWidth: 16, maxHeight: 16, everyNthFrame: 1000 });
  }
  const session = sessions.get(tab);
  if (!session) throw new Error("Chrome ended this. Try again.");
  clearTimeout(session.timer);
  session.until = Math.max(session.until, Date.now() + idle);
  session.timer = setTimeout(() => void release(tab), session.until - Date.now());
}

export async function release(tab) {
  if (!sessions.has(tab)) return;
  forget(tab);
  await chrome.debugger.detach({ tabId: tab }).catch(() => undefined);
}

/** Runs `func` in the page. Chrome refuses that where the user allowed nothing. */
export async function allowed(tab, func, args) {
  const [answer] = await chrome.scripting.executeScript({ target: { tabId: tab }, func, args });
  return { document: answer.documentId, result: answer.result };
}

// ------------------------------------------------------------------- pictures

/** A picture of the part in view, and nothing of what the agent must not see. */
export async function takePicture(tab) {
  await attach(tab);
  const before = await allowed(tab, coveredParts, []);
  const { width, height } = before.result;
  if (width < 1 || height < 1) throw new Error("There is no picture, because the page has no size");
  const { data } = await send(tab, "Page.captureScreenshot", { format: "png" });
  // The page may have moved on, or led somewhere else, in the meantime.
  const after = await allowed(tab, coveredParts, []);
  if (after.document !== before.document) throw new Error("The page changed while the picture was taken. Try again.");
  const covered = [...before.result.parts, ...after.result.parts];
  let shrink = Math.min(1, LONGEST_SIDE / Math.max(width, height));
  let picture = await draw(data, before.result, covered, shrink);
  while (picture.length > MAX_PICTURE && shrink > 0.2) {
    shrink *= 0.75;
    picture = await draw(data, before.result, covered, shrink);
  }
  pictures.set(tab, { document: before.document, scrolled: after.result.scrolled, shrink });
  return {
    picture,
    picture_size: { width: Math.round(width * shrink), height: Math.round(height * shrink) },
  };
}

async function draw(data, { width, height, whole }, covered, shrink) {
  const image = await createImageBitmap(await (await fetch(`data:image/png;base64,${data}`)).blob());
  const canvas = new OffscreenCanvas(Math.max(1, Math.round(width * shrink)), Math.max(1, Math.round(height * shrink)));
  const pen = canvas.getContext("2d");
  // A picture has as many pixels as the screen, and includes the scroll bar.
  const dense = image.width / whole;
  pen.drawImage(image, 0, 0, width * dense, height * dense, 0, 0, canvas.width, canvas.height);
  image.close();
  pen.fillStyle = "#808080";
  for (const part of covered) {
    pen.fillRect(Math.floor(part.x * shrink) - 1, Math.floor(part.y * shrink) - 1, Math.ceil(part.width * shrink) + 2, Math.ceil(part.height * shrink) + 2);
  }
  const bytes = new Uint8Array(await (await canvas.convertToBlob({ type: "image/png" })).arrayBuffer());
  let text = "";
  for (let start = 0; start < bytes.length; start += 32768) text += String.fromCharCode(...bytes.subarray(start, start + 32768));
  return btoa(text);
}

// ------------------------------------------------------------------- a target

/**
 * Where a step goes: `{ element }`, a point `{ x, y }` in the last picture, or
 * nothing for where the cursor is. Says what is there. `seen` is what was there
 * when the user was asked.
 */
export async function target(tab, { element, x, y }, seen) {
  let point = null;
  if (element === undefined && x !== undefined) {
    const last = pictures.get(tab);
    if (!last) throw new Error("Take a picture of this tab with look first. x and y are a place in it.");
    point = { x: x / last.shrink, y: y / last.shrink, document: last.document };
  }
  const { document, result } = await allowed(tab, targetAt, [element ?? null, point && { x: point.x, y: point.y }]);
  if (point && point.document !== document) throw new Error("This is another page than in the last picture. Take a new one with look.");
  if (result.wrong) throw new Error(result.wrong);
  if (point && result.scrolled !== pictures.get(tab).scrolled) throw new Error("The page has scrolled since the last picture. Take a new one with look.");
  if (seen && (seen.name !== result.name || seen.kind !== result.kind)) {
    throw new Error("Something else is there now. Look at the page again.");
  }
  return result;
}

// ---------------------------------------------------------- mouse and keyboard

const move = (tab, { x, y }, more = {}) => send(tab, "Input.dispatchMouseEvent", { type: "mouseMoved", x, y, ...more });
const press = (tab, { x, y }, button, clickCount) =>
  send(tab, "Input.dispatchMouseEvent", { type: "mousePressed", x, y, button, clickCount });
const letGo = (tab, { x, y }, button, clickCount) =>
  send(tab, "Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button, clickCount });

export async function hover(tab, action) {
  await attach(tab);
  await move(tab, await target(tab, action, action.seen));
}

export async function clickAt(tab, action) {
  await attach(tab);
  const place = await target(tab, action, action.seen);
  const button = action.how === "right" ? "right" : "left";
  if (button === "right") await allowed(tab, withoutBrowserMenu, []);
  await move(tab, place);
  for (let count = 1; count <= (action.how === "double" ? 2 : 1); count++) {
    await press(tab, place, button, count);
    await letGo(tab, place, button, count);
  }
}

/** The page's own menu may open, but not Chrome's: nothing here could close it. */
function withoutBrowserMenu() {
  const stop = (event) => event.preventDefault();
  window.addEventListener("contextmenu", stop);
  setTimeout(() => window.removeEventListener("contextmenu", stop), 1000);
}

export async function drag(tab, action) {
  await attach(tab);
  const from = await target(tab, action.from, action.seen);
  const to = await target(tab, action.to, action.seen_to);
  // The second one may have been scrolled into view.
  const start = await target(tab, action.from, from);
  if (Math.abs(start.x - from.x) > 1 || Math.abs(start.y - from.y) > 1) {
    throw new Error("Both places have to be in view at the same time. Scroll, or use a smaller distance.");
  }
  const held = { button: "left", buttons: 1 };
  await move(tab, start);
  await press(tab, start, "left", 1);
  try {
    // A page starts to drag only after a few steps, and follows them.
    for (let step = 1; step <= 10; step++) {
      await move(tab, { x: start.x + ((to.x - start.x) * step) / 10, y: start.y + ((to.y - start.y) * step) / 10 }, held);
      await pause(15);
    }
    await move(tab, to, held);
  } finally {
    await letGo(tab, to, "left", 1);
  }
}

/** Types where the cursor is, for editors that have no field with a number. */
export async function typeAtCursor(tab, action) {
  await attach(tab);
  const place = await target(tab, {}, action.seen);
  if (place.secret) throw new Error("This is for a password, a code or a payment card. Ask the user to fill it in.");
  await send(tab, "Input.insertText", { text: action.text });
  if (action.submit) await pressKey(tab, parseKey("Enter", false));
}

export async function pressKeys(tab, action) {
  await attach(tab);
  const { os } = await chrome.runtime.getPlatformInfo();
  const key = parseKey(action.key, os === "mac");
  for (let time = 0; time < (action.times ?? 1); time++) {
    // A key may move on to another field.
    const place = await target(tab, {}, time ? undefined : action.seen);
    if (place.secret && key.text && key.text !== "\r") {
      throw new Error("This is for a password, a code or a payment card. Ask the user to fill it in.");
    }
    await pressKey(tab, key);
  }
}

async function pressKey(tab, { text, commands, ...key }) {
  await send(tab, "Input.dispatchKeyEvent", { type: text ? "keyDown" : "rawKeyDown", ...key, ...(text ? { text } : {}), ...(commands ? { commands } : {}) });
  await send(tab, "Input.dispatchKeyEvent", { type: "keyUp", ...key });
}

const NAMED = {
  Enter: 13, Tab: 9, Escape: 27, Backspace: 8, Delete: 46, Space: 32, Home: 36, End: 35, PageUp: 33, PageDown: 34,
  ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40,
};
const ALSO = { esc: "Escape", return: "Enter", del: "Delete", left: "ArrowLeft", right: "ArrowRight", up: "ArrowUp", down: "ArrowDown", " ": "Space" };
const MODIFIERS = { alt: 1, option: 1, ctrl: 2, control: 2, meta: 4, cmd: 4, command: 4, shift: 8 };
/** What a Mac does with a key only when it is told the name of it. */
const COMMANDS = { a: "selectAll", z: "undo", y: "redo" };

/** Such as "Escape", "Shift+Tab" or "Ctrl+A", for `Input.dispatchKeyEvent`. */
export function parseKey(name, onMac) {
  const parts = name.trim() === "+" ? ["+"] : name.trim().split(/\+(?=.)/).map((part) => part.trim());
  const last = parts.pop() ?? "";
  let modifiers = 0;
  for (const part of parts) {
    const known = MODIFIERS[part.toLowerCase()];
    if (!known) throw new Error(`There is no key "${part}"`);
    // What is Ctrl elsewhere is Command there.
    modifiers |= known === 2 && onMac ? 4 : known;
  }
  const wanted = ALSO[last.toLowerCase()] ?? last;
  const named = Object.keys(NAMED).find((key) => key.toLowerCase() === wanted.toLowerCase());
  const shortcut = (modifiers & 6) !== 0;
  if ((shortcut && /^[cvx]$/i.test(last)) || (modifiers && /^(insert|delete)$/i.test(last) && modifiers !== 1)) {
    throw new Error("The clipboard belongs to the user. Use type to put text into a field.");
  }
  if (named) {
    const text = shortcut || modifiers & 1 ? "" : { Enter: "\r", Space: " " }[named] ?? "";
    return { key: named === "Space" ? " " : named, code: named, windowsVirtualKeyCode: NAMED[named], modifiers, text };
  }
  const number = /^F([1-9]|1[0-2])$/i.exec(last)?.[1];
  if (number) return { key: `F${number}`, code: `F${number}`, windowsVirtualKeyCode: 111 + Number(number), modifiers, text: "" };
  if ([...last].length !== 1) throw new Error(`There is no key "${last}". Use for example Escape, Tab, ArrowDown, Shift+Tab, Ctrl+A or a single letter.`);
  const letter = /^[a-z]$/i.test(last);
  const digit = /^[0-9]$/.test(last);
  const shown = letter ? (modifiers & 8 ? last.toUpperCase() : last.toLowerCase()) : last;
  return {
    key: shown,
    code: letter ? `Key${last.toUpperCase()}` : digit ? `Digit${last}` : "",
    windowsVirtualKeyCode: letter || digit ? last.toUpperCase().charCodeAt(0) : 0,
    modifiers,
    text: shortcut || modifiers & 1 ? "" : shown,
    ...(shortcut && COMMANDS[last.toLowerCase()] ? { commands: [COMMANDS[last.toLowerCase()]] } : {}),
  };
}
