/**
 * The connection to the app in Safari, which looks like that of the other
 * browsers to background.js.
 *
 * Safari starts no program for an extension. It hands each message to the app's
 * own part in Safari (src-tauri/safari) and brings back one answer. So one
 * message always waits there until the app has something to say.
 */
export const IN_SAFARI = chrome.runtime.getURL("").startsWith("safari-web-extension:");

export function connectInSafari(host) {
  const connection = crypto.randomUUID();
  const listeners = { message: [], disconnect: [] };
  let inUse = null;
  let open = true;

  const port = {
    problem: "",
    onMessage: { addListener: (tell) => listeners.message.push(tell) },
    onDisconnect: { addListener: (tell) => listeners.disconnect.push(tell) },
    postMessage: (message) => void send(message),
  };

  function end(problem = "") {
    if (!open) return;
    open = false;
    port.problem = problem;
    inUse?.disconnect();
    for (const tell of listeners.disconnect) tell(port);
  }

  async function ask(step, more) {
    const answer = await chrome.runtime.sendNativeMessage(host, { connection, step, ...more });
    if (!answer || answer.closed) throw new Error(answer?.problem ?? "");
    return answer;
  }

  // One after the other: Safari does not promise to keep messages in order.
  let last = ask("open");
  function send(message) {
    last = last.then(() => ask("send", { message: JSON.stringify(message) }));
    last.catch((error) => end(error.message));
  }

  /** Safari unloads an extension that is idle, but not while a port is in use. */
  function stay() {
    if (!inUse) {
      inUse = chrome.runtime.connectNative(host);
      inUse.onDisconnect.addListener(() => {
        inUse = null;
      });
    }
    inUse.postMessage({ connection, step: "stay" });
  }

  async function listen() {
    await last;
    while (open) {
      stay();
      const { messages } = await ask("wait");
      for (const message of messages) for (const tell of listeners.message) tell(JSON.parse(message));
    }
  }
  listen().catch((error) => end(error.message));
  return port;
}
