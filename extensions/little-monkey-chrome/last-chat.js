/**
 * The chat that was connected last, for the time after the browser or the
 * extension started anew: the connection itself does not outlive that. It is only
 * offered, and nothing is connected again before the user says so.
 */
const KEY = "lastChat";
const KEPT = 7 * 24 * 60 * 60 * 1000;

let written = "";

/** `tabs` as the browser tells them. What is private leaves no note. */
export async function rememberChat(chat, title, tabs) {
  if (!chat || !tabs.length || tabs.some(({ incognito }) => incognito)) return;
  const note = { chat, title, urls: tabs.map(({ url }) => url) };
  const next = JSON.stringify(note);
  if (next === written) return;
  written = next;
  await chrome.storage.local.set({ [KEY]: { ...note, at: Date.now() } });
}

export async function lastChat() {
  const note = (await chrome.storage.local.get(KEY))[KEY];
  return note && Date.now() - note.at < KEPT ? note : null;
}

export async function forgetChat(chat) {
  if ((await lastChat())?.chat !== chat) return;
  written = "";
  await chrome.storage.local.remove(KEY);
}
