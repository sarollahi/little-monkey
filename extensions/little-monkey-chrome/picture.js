/**
 * Pictures of the part of a page in view, without what the agent must not see.
 * It works in every browser, for the tab in front. In Chrome, control.js takes
 * them of every tab once the user has turned that on.
 */
import { coveredParts } from "./page.js";

/** Models scale larger pictures down themselves, and charge for the pixels. */
const LONGEST_SIDE = 1280;
/** In base64. The picture goes along with every later request of the turn. */
const MAX_PICTURE = 2000000;

/** Draws `covered` over a PNG in base64, and makes it as small as it has to be. */
export async function drawPicture(data, page, covered) {
  let shrink = Math.min(1, LONGEST_SIDE / Math.max(page.width, page.height));
  let picture = await draw(data, page, covered, shrink);
  while (picture.length > MAX_PICTURE && shrink > 0.2) {
    shrink *= 0.75;
    picture = await draw(data, page, covered, shrink);
  }
  return { picture, shrink };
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
  return toBase64(new Uint8Array(await (await canvas.convertToBlob({ type: "image/png" })).arrayBuffer()));
}

export function toBase64(bytes) {
  let text = "";
  for (let start = 0; start < bytes.length; start += 32768) text += String.fromCharCode(...bytes.subarray(start, start + 32768));
  return btoa(text);
}

/** A picture of the tab in front, as a PNG in base64. */
export async function pictureInFront(tab) {
  const look = async () => {
    const [covered, begun] = await Promise.all([coveredParts, () => performance.timeOrigin].map(async (func) =>
      (await chrome.scripting.executeScript({ target: { tabId: tab }, func }))[0].result));
    return { ...covered, begun };
  };
  const { active, windowId } = await chrome.tabs.get(tab);
  if (!active) throw new Error("This browser only takes a picture of the tab in front. Ask the user to bring this tab in front.");
  const before = await look();
  const taken = await chrome.tabs.captureVisibleTab(windowId, { format: "png" }).catch(() => {
    throw new Error("The browser did not allow a picture. Ask the user to click the Little Monkey icon on this tab first.");
  });
  const after = await look();
  // Another page, or another tab, may be in front by now.
  if (after.begun !== before.begun || !(await chrome.tabs.get(tab)).active) throw new Error("The page changed while the picture was taken. Try again.");
  return (await drawPicture(taken.slice(taken.indexOf(",") + 1), before, [...before.parts, ...after.parts])).picture;
}
