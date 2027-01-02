/** Only the copy set up with Chrome's debugger permission can use these tools. */
export const hasControl = Boolean(chrome.debugger);
export { clickAt, drag, hover, pressKeys, release, takePicture, target, typeAtCursor } from "./control.js";
export { readConsole, readNetwork } from "./inspect.js";
