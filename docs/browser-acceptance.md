# Browser acceptance

`scripts/browser-acceptance.mjs` installs the browser extension in the browsers
that are really there, and uses it as a person does: it clicks the icon, allows a
site, connects a tab, writes a message and looks what happens in the page. The unit
tests in `extensions/little-monkey-chrome` stay the place for single functions.

```bash
cargo build --manifest-path src-tauri/Cargo.toml --bin monkey-cli
pnpm test:browser-acceptance --browsers chrome,firefox --require chrome,firefox
```

| Option | Meaning |
| --- | --- |
| `--app <program>` | The `monkey-cli` to test. Without it, the debug build of this folder or `LITTLE_MONKEY_CLI`. |
| `--browsers <names>` | `chrome`, `edge`, `firefox`, `safari`. Without it, all four. |
| `--require <names>` | These have to be here, and something has to pass in them. For CI. |
| `--scenarios <names>` | Only these. `--list` shows them. |
| `--jobs <number>` | Scenarios at the same time, in all browsers together. 3 without it. |
| `--report <file>` | The evidence as JSON: browser, extension and app version, date, commit, and each result. |
| `--keep` | Leaves the folders of failed scenarios behind. |
| `--confirm-disposable` | For Safari, see below. |

## What a result means

| Result | Meaning |
| --- | --- |
| `PASSED` | It ran, and everything held. |
| `FAILED` | It ran, or should have, and something did not hold. |
| `SKIPPED` | The browser is here, and this cannot be tried in it. The reason is beside it. |
| `NOT AVAILABLE` | The browser is not here, or cannot be driven on this system. Or the app has nothing yet of what a scenario tries. |

Only the first one is a pass. The script ends with 0 if something passed and nothing
failed, with 1 if something failed or a required browser was not tested, with 2 if it
was called wrongly, and with 3 if nothing was tested at all.

## Scenarios

They are written once, in `scripts/lib/browserAcceptance/scenarios.mjs`.

| Scenario | What has to hold |
| --- | --- |
| `connects` | The extension starts the app's program by itself, and a step reaches this browser. |
| `whole-turn` | A message in the panel reaches the model, a step of the model reaches the page after a yes and not after a no, and the answer comes back. |
| `hidden` | A page of a site that nobody allowed is not listed, read or pressed. |
| `asked` | A site is opened only after a yes to the extension's question and to the browser's own. A no to either is a no. |
| `one-site` | Allowing one site allows no other. |
| `withdrawn` | A permission that is taken back is gone at once, with the connection still open. |
| `every-website` | **Let the agent use every website** is off at first, covers every site after one question, and none once it is off again. |
| `model-choice` | The panel shows the app's models in their groups, and the one that is picked answers the next message. |
| `first-message` | A first message that is sent right after a choice goes to the chosen model, and its chat stays in the panel. |
| `own-model` | Two tabs in two windows have two models that answer at the same time. Neither changes the other or the app's. |
| `app-model` | A chat without a choice follows the app to another model. One with its own does so only after it is set back. |
| `two-chats` | Two tabs have two chats. Each acts in its own tab, whichever is in front, also at the same time. |
| `foreign-tab` | A step that names the other chat's tab is refused, by the app and by the extension. |
| `chat-ends` | Disconnecting or closing a tab ends the reach of that chat and of no other. |
| `comes-back` | When the app's program ends, the extension starts it again. |
| `program-ends` | The program ends during a click: the click is not repeated, and the chat goes on in its tab. |
| `program-missing` | While the program is missing the panel says so. It connects by itself once it is back. |
| `worker-stopped` | The browser stops the extension's worker during a click: the click is not repeated, and the chat and its tab are still there. |
| `window-closed` | A message that the closed app did not take stays in the panel, and is sent once when the app is back. |

Whether a click happened is counted by the website's server, not by the page or the
extension. The connection has no port: the browser starts the app's program itself
(native messaging), so the counterpart of "the app came back on another port" is a
new process, and that is what these scenarios check.

`own-model` and `app-model` need an app that keeps a model for each chat. Whether it
does is read from `src/lib/chatModels.ts`, where the app tells the panels about `own`.
Without it both are `NOT AVAILABLE`, and `model-choice` checks that the other tab's
chat has the same model. A browser window has one panel, so each tab is in a window of
its own there.

## What is real, and what is not

- **Real:** the browsers, the extension's own files with the manifest that the app
  writes for each browser, `monkey-cli` as the program that the browser starts, and
  `monkey-cli` as the runner of each chat turn, with its questions before a step.
- **A stand-in:** the app's window (`appWindow.mjs`). It is a desktop program of its
  own. The stand-in answers in the folder where the window does, and
  `extensions/little-monkey-chrome/acceptance-window.test.js` has the app's own code
  (`src/lib/browserPanel.ts`) take the same steps and compares what both show.
- **Made for the run:** a website with two hosts, and a model that speaks Ollama's
  API and answers with the steps that a scenario wrote down.

Not covered here: pairing a browser to answer questions beside the page, recorded
steps, uploads and downloads, and **Let the agent see pages and use the mouse and
keyboard**. A list of choices is drawn by the system, so a model is picked with the
event that a choice causes instead of the mouse.

Every scenario has a home folder, a browser profile, a message bus and an app folder
of its own, which are deleted afterwards. The browsers run without a window. Nothing
of yours is read or changed, with the exception of Safari.

## Browsers

**Chrome and Edge** run on Linux. Both load an extension from a folder only through a
DevTools pipe. Before an extension may use a site they ask a question of their own,
which no DevTools command reaches. The suite presses its button as a screen reader
would, and needs `at-spi2-core`, `python3-gi` and `gir1.2-atspi-2.0` for that. Without
them they are `NOT AVAILABLE`.

**Firefox** runs on Linux, through Marionette, which every Firefox has. The extension
is installed as a temporary one. Its manifest is the one for Firefox, so `control.js`
and `inspect.js` are not in it.

**Windows and macOS** are `NOT AVAILABLE` for these three. On Windows a browser looks
for the app's program in the registry, and the program finds its data without asking
the environment, so a run would use your own. Windows and macOS would also need
another way to press the browser's question.

**Safari** takes the extension only from the signed and installed app, and it lets no
program press anything in the extension's windows. So only `connects`, `hidden` and
`comes-back` run there, and every other scenario is `SKIPPED`. It is the ordinary
Safari with the ordinary app folder, so it runs only with `--confirm-disposable`, on a
Mac that is thrown away afterwards, and with the extension turned on already. Try the
others by hand there, in the order of the table above.

## In CI

The check `browser-acceptance` runs Chrome, Edge and Firefox on Linux when the
extension, the bridge or the suite changes, see [CI helper](ci-helper.md). It requires
all three. The Safari trial of a release runs the suite after it has turned the
extension on, see [Release acceptance](release-acceptance.md).

A new scenario goes into `scenarios.mjs` and the table above; a test compares them. A
new browser needs a driver with `start`, `open`, `front`, `closeTab`, `popup`,
`question`, `panel`, `answerBrowser`, `stopWorker` and `close`, and a line in
`browser-acceptance.mjs`.
