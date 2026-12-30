export function openPanel(windowId) {
  if (chrome.sidePanel?.open) return chrome.sidePanel.open({ windowId });
  if (chrome.sidebarAction?.open) return chrome.sidebarAction.open();
  // Opera and Safari open the chat in a window of its own.
  return chrome.windows.create({ url: `panel.html?beside=${windowId}`, type: "popup", width: 400, height: 720 });
}
