# Little Monkey for Chrome, Firefox and Safari

Lets the agent use websites in the user's own browser, and lets the user ask Little Monkey about the page they are on.

There is nothing to build. The app contains these files, writes them to a folder and shows it under **Settings → Browser extension**, from where the user loads it into the browser. To work on the extension, set it up there and then load this folder instead: `key` in `manifest.json` gives both the same ID, which is the one the app lets in.

- `background.js` talks to the app and carries out the agent's steps.
- `page.js` holds the functions that run inside a page.
- `control.js` takes pictures and has a mouse and keyboard, through Chrome's `debugger` permission.
- `inspect.js` reads the console and the network, through the same permission.
- `popup.*` is what opens when the icon is clicked.
- `panel.*` is the chat beside the page, and `markdown.js` shows the answers in it. The app has the chat: it passes what the panel shows through a file (`src/lib/browserPanel.ts`), and a question of the agent is answered only there, because any program of the user could write such a file.
- `site.js` tells which site an address belongs to.
- `safari.js` stands in for the connection to the app in Safari, see below.
- `src-tauri/src/chrome_bridge.rs` is the other end. Chrome starts `monkey-cli` and exchanges messages with it (native messaging). No port is opened.

The release ZIP and the app's Firefox folder both use `manifest.firefox.json`, `tools.firefox.js` and `open-panel.firefox.js` under their ordinary names. Firefox opens its sidebar directly. Its tools report that debugger actions are unavailable, so neither `control.js` nor `inspect.js` ships there. The data consent declaration needs Firefox 140 on desktop and 142 on Android. The native host still requires the desktop app. Firefox keeps only extensions that Mozilla has signed, which is the copy in Mozilla's store; the folder is loaded for the time until it closes. Both have the same ID, so the app lets in either. `data_collection_permissions` says what the extension passes on: Mozilla counts the app on the same computer as outside.

Safari takes an extension only from an app. `scripts/build-safari-extension.mjs` puts these files, with `manifest.safari.json` as `manifest.json`, into a small program (`src-tauri/safari`), signs it, and Tauri puts that into the Mac app. Safari starts no other program and gives each message to that small one, which answers it once. So `safari.js` keeps one message waiting there, and `Connections.swift` starts the `monkey-cli` of the app and passes on what it says, the way other browsers do. Safari runs the small program in a sandbox, and `monkey-cli` with it: they reach the bridge's folder and nothing else of the user's. That takes two entitlements that anyone with a Developer ID can use, so there is no provisioning profile and no app group. `control.js` and `inspect.js` do nothing in Safari, and the chat opens in a window of its own.

The extension has no access to any site when it is installed. The user allows each site in the popup, which is a Chrome permission: Chrome enforces it, and the user can take it back there or in Chrome's own settings. The popup can also allow all sites at once. When the agent needs a site, `background.js` opens the popup if the browser is in front, and otherwise the same page in a small window (`popup.html?asks`), because the user is looking at the app then. That window has to be large enough for the browser's own question.

`debugger` is not in `manifest.json`, because Chrome does not let an extension ask for it later. The app adds it to its copy of the manifest while the user has the switch in **Settings → Browser extension** on, and the extension reloads. With it, Chrome no longer keeps the extension to the allowed sites. Whatever uses it has to go through `allowed` in `control.js` first, which runs a script in the page: that, Chrome still refuses everywhere else. To try it with this folder, add the permission by hand and do not commit it; a test checks that.

A new file must be added to the list in `chrome_bridge.rs`. Raise `version` in all three manifests with every change, because that is how an installed extension notices that it has to reload. It is the extension's own version, not the app's. A release stops before anything is built when the files changed since the last one and the version did not go up.

A release carries the files as `little-monkey-chrome-<version>.zip` and `little-monkey-firefox-<version>.zip`. `node scripts/package-chrome-extension.mjs --out <folder>` makes the same packages from the last commit.

`key` is the public key that the Chrome Web Store gave the extension (developer dashboard, **Package**, **View public key**). So a copy from the store and one from a folder have the same ID, and the app lets in both. Another key means another ID, which `EXTENSION_ID` in `chrome_bridge.rs` has to follow; a test compares them. Opera's store signs the extension with a key of its own, so the copy from there has another ID, `OPERA_STORE_ID`. The ID of a copy in one more store for Chromium browsers belongs in `chromium_origins`, too.

Tests: `npx vitest run extensions/little-monkey-chrome`. `pnpm test:browser-acceptance` tries the extension in the browsers that are installed, with the app's real program; see [Browser acceptance](../../docs/browser-acceptance.md).

## A chat that is connected to tabs

The panel connects its chat to tabs: with **Connect this tab**, or by itself with the first message when the agent may use the site in front already. The agent then works in those tabs whatever is in front, and in no other. A tab goes along to another site, as far as the user allowed that one, and a tab that a step opened joins them.

- `tab-session.js` keeps the note of the tabs, in `chrome.storage.session`. Only the panel adds a tab, apart from those that a step opened. A step from the app names it with `scope`, and `background.js` refuses every other tab.
- Each turn begins with a read of the first tab (`read_connected_tab` in `agent.rs`). If that fails, the turn ends with the reason instead of an answer about a page that the model has not seen.
- With several browsers open, a chat stays with the one it was connected in: its connection has a file `session-<id>`.
- When the app's program or the worker starts anew, `background.js` tells it which sessions the browser has, and a step waits for that for a few seconds. `last-chat.js` keeps what the panel offers after the browser was closed.
- **Disconnect**, a closed tab and a closed browser end the connection. The next message is told so once, and the chat is like any other again.

- `model-choice.js` shows the models that the app sends along with what the panel shows (`chatModels.ts`), and passes on what the user picks. The choice is the chat's: another panel, the other chats and the app keep their model. A browser window has one panel, so two tabs that need two models at the same time go into two windows. What the app and the extension say to each other about it is below.

- `approval.js` answers the agent's questions about steps in web pages. The browser is paired with a code from the app's window, and signs each answer. `chrome_approvals.rs` says why, and checks it.

- `recorder.js` writes down what the user does in the connected tabs, `workflow.js` lets them look it over, and `browserWorkflow.ts` makes a recipe of it. `browser_sites` in a recipe is what gives a run without a chat the browser at all, and only for those hosts.

### What the panel and the app say about the model

Each panel has an id of its own, `panel`. What it shows arrives as `views[panel]`, and `choice` in it is about the chat of that panel:

| Field | Meaning |
| --- | --- |
| `models` | `{ key, name, where, group }` for each model; `where` is `local` or `cloud` |
| `model` | The `key` of the one that answers in this chat, or `null` if there is none or it was removed |
| `loading` | It is a local model that is loading |
| `efforts`, `effort` | The levels that can be set for it, and the one that is |
| `own` | Since 1.17.0: `true` if the chat has its own choice, `false` if it follows the app |
| `app` | Since 1.17.0: `{ name, where }` of the app's model, or `null` |

The panel sends `{ type: "panel", step: { panel, chat, op, choice } }`. `op: "model"` takes a `key`, or `null` to follow the app again. `op: "effort"` takes a level, or `null` to leave it to the model. `chat` is `null` before the first message; the app then keeps the choice for the chat that this message begins. Why a model cannot answer is in `failed` of the view.

Older copies work with a newer app and the other way round. An older extension ignores `own` and `app`, and what the user picks is for that chat only. An older app does not send them, has one choice for all chats, and ignores `null` as a model.

The question in the popup is no such chat. It takes the text of the page along once.
