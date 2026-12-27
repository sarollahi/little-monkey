# Little Monkey for Chrome

Lets the agent use websites in the user's own Chrome, and lets the user ask Little Monkey about the page they are on.

There is nothing to build. The app contains these files, writes them to a folder and shows it under **Settings → Chrome**, from where the user loads it into the browser. To work on the extension, set it up there and then load this folder instead: `key` in `manifest.json` gives both the same ID, which is the one the app lets in.

- `background.js` talks to the app and carries out the agent's steps.
- `page.js` holds the functions that run inside a page.
- `popup.*` is what opens when the icon is clicked.
- `src-tauri/src/chrome_bridge.rs` is the other end. Chrome starts `monkey-cli` and exchanges messages with it (native messaging). No port is opened.

The extension has no access to any site when it is installed. The user allows each site in the popup, which is a Chrome permission: Chrome enforces it, and the user can take it back there or in Chrome's own settings.

A new file must be added to the list in `chrome_bridge.rs`. Raise `version` in `manifest.json` with every change, because that is how an installed extension notices that it has to reload. It is the extension's own version, not the app's. A release stops before anything is built when the files changed since the last one and the version did not go up.

A release carries the files as `little-monkey-chrome-<version>.zip`. `node scripts/package-chrome-extension.mjs --out <folder>` makes the same package from the last commit.

A copy in the Chrome Web Store would get an ID of its own, which has to be added to `allowed_origins` in `chrome_bridge.rs`.

Tests: `npx vitest run extensions/little-monkey-chrome`
