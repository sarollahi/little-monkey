/**
 * Answers the agent's questions in the panel. The app takes an answer only from
 * a browser that the user has paired with it, because anything else on this
 * computer could write a yes as well. So this browser has a key that never
 * leaves it, and signs what the user has read: see chrome_approvals.rs.
 */
const STORE = "keys";
const encoder = new TextEncoder();
/** A question that has just appeared is not answered by a click that was meant
 * for something else. */
const READ_FIRST = 700;

const base64 = (bytes) => btoa(String.fromCharCode(...new Uint8Array(bytes)));
const hex = (bytes) => [...new Uint8Array(bytes)].map((byte) => byte.toString(16).padStart(2, "0")).join("");

/** A key can only be kept in a database: as text it would leave the browser. */
function inStore(mode, act) {
  return new Promise((done, failed) => {
    const opening = indexedDB.open("approvals", 1);
    opening.onupgradeneeded = () => opening.result.createObjectStore(STORE);
    opening.onerror = () => failed(opening.error);
    opening.onsuccess = () => {
      const request = act(opening.result.transaction(STORE, mode).objectStore(STORE));
      request.onsuccess = () => {
        opening.result.close();
        done(request.result);
      };
      request.onerror = () => failed(request.error);
    };
  });
}

const ownKey = () => inStore("readonly", (store) => store.get("own"));
const forgetKey = () => inStore("readwrite", (store) => store.delete("own"));

/** As the user knows it, such as "Google Chrome". A browser of the Chrome family
 * names Chromium too, and one that it made up. */
export function browserName({ userAgentData, userAgent } = navigator) {
  const brands = userAgentData?.brands.map(({ brand }) => brand).filter((brand) => !/not.*brand/i.test(brand)) ?? [];
  return brands.find((brand) => brand !== "Chromium") ?? brands[0] ?? (/Firefox/.test(userAgent) ? "Firefox" : "Safari");
}

/** The code as the app shows it, however the user writes it. */
export const plainCode = (written) => written.toUpperCase().replace(/[^A-Z0-9]/g, "");

export const pairingText = (name, key) => `little-monkey pair 1\n${key}\n${name}`;

export async function answerText({ run, request, operation, question }, decision) {
  const digest = hex(await crypto.subtle.digest("SHA-256", encoder.encode(question)));
  return `little-monkey answer 1\n${run}\n${request}\n${operation}\n${decision}\n${digest}`;
}

/** Returns what is wrong, or nothing once the app has taken the key. */
export async function pair(code, tell) {
  const pair = await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, false, ["sign"]);
  const key = base64(await crypto.subtle.exportKey("raw", pair.publicKey));
  const name = browserName();
  const secret = await crypto.subtle.importKey("raw", encoder.encode(plainCode(code)), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  const proof = base64(await crypto.subtle.sign("HMAC", secret, encoder.encode(pairingText(name, key))));
  const { error } = await tell({ type: "pair", pairing: { name, key, proof } });
  if (!error) await inStore("readwrite", (store) => store.put(pair.privateKey, "own"));
  return error;
}

export const isPaired = async () => Boolean(await ownKey().catch(() => null));

export async function signText(text) {
  return base64(await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, await ownKey(), encoder.encode(text)));
}

const sign = async (approval, decision) => signText(await answerText(approval, decision));

/** `text` finds a text by its name, and `tell` passes a message on to the app. */
export async function mountApproval(text, tell) {
  const find = (id) => document.getElementById(id);
  let paired = await isPaired();
  let approval = null;
  let asks = false;

  function draw() {
    const here = asks && approval !== null;
    find("asks").hidden = !asks;
    find("question").hidden = !here;
    find("question").textContent = here ? approval.question : "";
    find("asksInApp").hidden = here && paired;
    find("pair").hidden = !here || paired;
    find("answers").hidden = !here || !paired;
    find("answerInApp").hidden = here && paired;
  }

  async function answer(decision) {
    const asked = approval;
    find("wrong").textContent = "";
    lock(true);
    const { error } = await tell({
      type: "answer",
      answer: { run: asked.run, request: asked.request, decision, signature: await sign(asked, decision) },
    });
    if (!error) return;
    lock(false);
    // The app has forgotten this browser.
    if (error.includes("not paired")) {
      await forgetKey();
      paired = false;
    }
    find("wrong").textContent = paired ? error : text("pairAgain");
    draw();
  }

  function lock(locked) {
    for (const button of find("answers").querySelectorAll("button")) button.disabled = locked;
  }

  for (const [id, decision] of [["deny", "deny"], ["allowForRun", "allow_for_run"], ["allowOnce", "allow_once"]]) {
    find(id).addEventListener("click", () => void answer(decision));
  }
  find("pair").addEventListener("submit", async (event) => {
    event.preventDefault();
    const code = find("code").value;
    if (!plainCode(code)) return;
    find("wrong").textContent = "";
    const error = await pair(code, tell).catch((reason) => reason?.message ?? String(reason));
    find("wrong").textContent = error ? text("pairFailed") : "";
    if (error) return;
    find("code").value = "";
    paired = true;
    draw();
  });

  return (view) => {
    const next = view?.approval ?? null;
    asks = Boolean(view?.asks);
    if (next?.request !== approval?.request) {
      lock(true);
      setTimeout(lock, READ_FIRST, false);
    }
    approval = next;
    draw();
  };
}
