/** The bridge may still ask for a Chrome-only action. Never substitute a page action. */
export const hasControl = false;

export function release() {
  // Firefox never attaches a debugger session to a tab.
}

function unavailable() {
  throw new Error("Firefox does not support pictures, mouse, keyboard, console or network inspection. Use the page's text and controls.");
}

export {
  unavailable as clickAt,
  unavailable as drag,
  unavailable as hover,
  unavailable as pressKeys,
  unavailable as takePicture,
  unavailable as target,
  unavailable as typeAtCursor,
  unavailable as readConsole,
  unavailable as readNetwork,
};
