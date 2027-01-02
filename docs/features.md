# Features

Implemented and documented capabilities on the **`develop` branch**, not a
guarantee that every capability is present in the [latest release](https://github.com/sarollahi/little-monkey/releases/latest).
Compare a published installer to its exact Git tag and release notes.
This inventory is a code/documentation map, **not** independently completed
cross-platform acceptance evidence. Where a feature is narrower than its
name suggests, the boundary is in [Limitations](limitations.md).

## Release proof and first-run coding task

- The [first-run walkthrough](first-run.md) uses a checked-in, deliberately
  failing Node fixture. The acceptance runner captures actual test output and
  exact Git diffs, while app permission decisions remain manually inspected.
- The [Autonomous Tasks](autonomous-tasks.md) feature is a bounded,
  daemon-backed objective/plan/review process with policy-controlled delivery.
  A queued task is not an accepted result, and `WAITING_USER` or insufficient
  verification is not a passed check. After a crash, an ordinary chat turn has
  its own, narrower rules: see [Durable session recovery](durable-session-recovery.md).
- The [release-readiness report](release-readiness-2026-11-15.md) distinguishes
  source-level checks from unverified physical installs, upgrade rollback,
  model quality and performance on real hosts.

## Chat and collaboration

- Chat against managed `llama.cpp`, Ollama, MLX, or configured cloud/BYOK providers, with capability-aware routing, provider failover, context compaction, usage accounting, and rate-limit warnings.
- Give each chat its own model and effort. What you pick above the message box, with `/model`, in the command palette or in the panel of the browser extension is for that chat alone, so several chats can work at the same time on different models. A chat in which you never picked one follows the app's model, as before. **The app's model**, at the top of the picker, lets a chat follow it again, and **Use for new chats too** makes the chat's model and effort the app's: new chats start with it, and every chat that follows the app changes with it. A model that you use under **Settings** is the app's, too. The first model you ever pick becomes the app's as well. An answer keeps the model it began with. Titles, summaries, retries, `/btw`, `/pm-plan`, side tasks and subagents of a chat use its model; a dispatch policy or a pinned model still comes first. When vision, a policy or the Privacy Firewall moves a chat to another model, only that chat moves. A copy, a branch and an export of a chat keep the choice, and clearing the chat does, too.
- Be told when a chat's own model is not there any more: it was removed, its provider has no key, Ollama is not running, or the local file is gone. The chat then says so and waits for you to pick again. It never goes on with another model by itself.
- Use several local models side by side when memory permits. A chat with a local model of its own is answered by exactly that model: Little Monkey loads it next to the app's, shows that it is loading, and keeps every model that a running answer needs. Without enough memory it first unloads models that nobody is using, also the app's, which is loaded again when it is needed. If the others are all busy, the chat says so instead of waiting silently or asking another model. MLX holds one model at a time, so a chat with another MLX model has to wait until the running answer has ended. Ollama and cloud models have no such limit here.
- Switch back to a recently used local GGUF model without reloading it when memory permits. Little Monkey checks available RAM and the free VRAM on selected graphics cards. It frees the least recently used idle models first under pressure and checks every 15 seconds for models left in the background for five minutes. A model processing a request stays loaded. Stop releases all managed chat servers, also those of chats with a model of their own. MLX and models using a LoRA adapter start separately.
- Keep background agents on this computer. A **local-only** dispatch policy for subagents (**Settings → Automation → Dispatch policies**) now holds from the first model request on, and is checked again before every further one. It covers side tasks, Issue-to-PR, migration, design-to-app, security autofix, production debugging, and autonomous tasks, also those that were saved with a cloud model and go on in the background service. If the model of the chat, or of the app for work without a chat, is a cloud one, a local Ollama model that fits the work takes over; if there is none, nothing is sent and the run says which policy stopped it. Skill evaluations stop instead of changing the model. A chat on a cloud model is offered no subagents while such a policy covers them, because the background service runs them on the chat's own model.
- Let a background agent survive one failed model request. Side tasks, Issue-to-PR, migration, design-to-app, and security autofix each recover once per run, and only if nothing of the answer had arrived, so no tool call is ever repeated. A cloud model is replaced by one other configured provider that can call tools (and see the run's pictures), unless **Auto-failover between providers** is off or a local-only dispatch policy covers the work. A local model is waited for while it starts and is never replaced by a cloud model. A request that the Privacy Firewall or the cost budget refused goes nowhere else. Skill evaluations never switch, because both of their runs need the same model. Neither the chat's model nor the app's changes. Both models and the reason are in the run's timeline, and an agent sees them with `read_run`.
- Let a chat answer survive one failed model request. In the installed app the resident runner asks once more per turn, and only if neither text nor a part of a tool call had arrived, so no tool runs twice; the agents that the turn starts share this one recovery. While **Auto-failover between providers** is on, another configured provider goes on and stays for the rest of the turn. It is the first one, in the order of a matching dispatch policy if there is one, that can call tools, sees pictures if the chat has any by then, and still has its key and address. Under a local-only dispatch policy there is none. A local model is never replaced: it is waited for while it starts, up to 15 seconds if nothing answers and up to 5 minutes while it loads. Content that the Privacy Firewall refused, or a request over the cost budget, is not sent at all, and an address that the run may not reach is not replaced by another one. The model you chose for the chat does not change, and no other chat is affected. The answer says who goes on until its first words arrive, the run's timeline keeps both models and the reason, and the cost is charged at each model's own price.
- Keep working through a long task. A turn may take 100 rounds of tool calls (5–500, under **Settings → Automation**) before it stops; it then leaves a progress report, and **Continue** under the message picks the work up again. A model that repeats the same calls and gets the same results is told so, then stopped well before the limit.
- Have an answer finished after a crash. When the background service is killed or the computer restarts during a chat turn, the turn goes on by itself once the service runs again, in the same message. It does so only if no step can be half done, such as a command that was running or a file being written; otherwise the message names that step and offers **Continue**. Details in [Durable session recovery](durable-session-recovery.md).
- Keep a long turn inside the model's context window. At the configured share of the window the oldest finished exchanges are summarized, including the ones inside the turn that is still running, while your request and the newest exchange stay as they are. The app's own loop, the resident runner, and `monkey-cli` all do this. If an endpoint still refuses a request as too long, it is shortened and sent once more.
- Read files in parts and edit them in one step. `read_file` returns numbered lines, takes a line range, and says which lines of how many it returned. `edit_file` applies several replacements to a file or none of them, tolerates whitespace differences when exactly one place matches, and shows the closest text when nothing does.
- Write the next message while the agent is still working. It waits above the message box, where it can be edited, removed, or sent at once by stopping the running turn, and it is sent when the turn has given its answer, also after you switch to another chat. The queue holds back when a turn is stopped, fails, reaches its limit, or asks you something.
- Answer the agent's questions with a click. When it needs a decision it can end its reply with a question card of two or more options, one or several to choose; your choice is sent as an ordinary message, and typing an answer of your own works just as well. The sidebar marks a chat that is waiting for you.
- Leave a chat working and be told when it matters. A system notification appears when a chat you are not looking at is done, stopped with an error, reached its limit, asks a question, proposes a plan, or waits for your permission. It shows the chat's title and never its content. On Linux and Windows a click opens the chat. **Settings → Automation → Notify me about chats** turns it off.
- See what a turn did, and choose how much of it. Tool steps appear in the reply where they happened, also for turns that ran in the resident runner. **Transcript view** in a chat's menu, or Ctrl/⌘ O, switches between the steps folded into one line, every step listed, and only your messages and the final answers.
- Read tables, task lists, footnotes, and math in replies. A wide table or formula scrolls by itself, and formulas may be written with `$…$`, `$$…$$`, `\(…\)`, `\[…\]`, or a `math` block; prices such as $5 stay text.
- Drop files and folders on a chat to attach them, or paste a picture from the clipboard. With two chats side by side, a drop goes to the one under the pointer.
- See the pull request of the open branch above the message box, with its checks, review and open comments. Hand failed checks, conflicts or review comments to the agent, let a chat fix failed checks by itself, or merge after a confirmation. Needs the GitHub CLI (`gh`) with a login; turn it off under **Settings → Automation**.
- Create a pull request from a chat: when a branch has work without one, the bar above the message box offers it. You see the title, text, target branch, and changed files before anything leaves the computer; work on the main branch moves to a new branch first. Or let the agent do it. **Merge when ready** lets GitHub merge a pull request by itself once its required checks and reviews are there, even while the app is closed.
- Have chats archived when the pull request they worked on is merged or closed, if you turn it on under **Settings → Automation**.
- Have your next message suggested, if you turn it on under **Settings → Automation**. One small extra model call after an answer puts a suggestion in the empty message box; Tab takes it.
- Have new chats named after what they are about: one small extra model call after the first answer, to the model that gave it. Turn it off under **Settings → Automation**.
- Undo deleting or clearing a chat for ten seconds.
- Compare one frozen prompt across two to four explicit targets with independent streaming, stop, retry, timing, usage, persistence, and response promotion. Compare runs default to no tools and keep their target snapshots when global model settings change.
- Choose a per-turn reasoning effort (Default through Max, plus Ultracode). Ultracode fans one turn across up to four available models through the Compare pipeline and runs a synthesis pass when the branches settle; it is front-end state only and never reaches the Rust-validated effort wire type.
- Run saved Crew chats with a coordinator and bounded parallel persona members. Member transcripts stay isolated, coordinator synthesis is explicit, actor usage is attributed, and cancel-all reaches outstanding members.
- Ask a side question with `/btw`. It renders as an aside, records no session usage, and every wire builder (agent loop, Compare, Crew) strips it from later turns, so neither question nor answer reaches a model again.
- Keep multiple sessions, forks, groups, and a two-pane split view with independent streams.
- Start a chat in its own Git worktree with **New worktree** above the message box: a folder and a `chat/…` branch made from the last commit, so several chats can work on one repository at the same time. The worktree's menu removes the folder once everything is committed; the branch stays.
- Open a chat's folder again with one click when it is not the open one.
- Attach files, folders, and images; reference workspace paths with `@`; select personas and knowledge stacks; invoke skills with `/`.
- Pick an answer style per chat (normal, concise, explanatory, learning, formal) in the persona menu, and which one new chats start with. A style changes the wording of answers, not tools or permissions. A persona you write yourself comes after it and has the last word.
- Switch or set up the model at the point of use. The composer's picker is searchable across local, Ollama, and provider models, and adds a new one inline — install an app-owned model, connect a provider, or pull through Ollama — without a trip through Settings.
- Paste something huge and keep the composer readable: a large paste collapses into an editable Markdown card, is reconstructed exactly in place on send, and stays local until then.
- Talk from the composer. The send button becomes **Talk** while there is nothing to send; pressing it holds a continuous spoken conversation in the session on screen — it listens, submits each utterance when you stop speaking, speaks the answer, and talking over it interrupts and becomes the next question. Voice details are under [Desktop companion and mobile](#desktop-companion-and-mobile).
- A turn the resident daemon holds says why it is held: the scheduler's own recorded reason ("needs 13.5 GiB more system memory than is free") appears in the queued placeholder rather than an indefinite "Queued…".
- Use a group of chats as a project. Its settings, in the sidebar next to its name, hold instructions that every chat in the group follows, the folder a new chat opens, and the knowledge it gets. **+** next to the name starts a chat there.
- Search active and archived chats, messages, tool output, artifacts, and durable runs with date, model, persona, and workspace filters.
- Open what an answer made beside the chat. Web pages and React components run (components with React, lucide-react and d3, and Tailwind classes); Markdown documents, CSV and TSV tables, SVG drawings, Mermaid diagrams, and long code are shown for reading. A document can be saved as Markdown, Word, or PDF, a CSV table also as Excel. A running preview has no network, no storage, and no way to reach the app.
- See everything your chats have made in **Artifacts** (app menu): newest version first, with a small picture of each page, drawing, and diagram, a title search, and a filter by kind. Opening one goes to its chat with the preview beside it. The pictures run no scripts and load nothing from the network.
- Export a session as Markdown, JSON, or Word, translate individual messages or a whole thread while retaining the original, and create versioned portable backups.
- Create encrypted local snapshots with retention, preflight imports before changing live state, and use encrypted WebDAV backup with conflict copies and launch-time catch-up. Unattended backup runs through the installed daemon.
- Read a round's tool activity without expanding it: the summary folds by file, naming what was touched and each verb it received, plus the round's net line delta from applied calls. Opening a round lists steps that expand to command, diff, and output, each with a copy action; subagent steps are titled by the child's own narration.

## Workspace: files, review, terminal, and browser

### Execution targets and portable workspaces

- Configure and probe local, Docker, paired Little Monkey, and SSH-backed
  runner targets. Freeze target identity/capabilities into each placed run.
- Transfer clean Git, dirty Git, and non-Git workspaces with bounded,
  content-addressed manifests; materialize executor-owned workspaces and
  retrieve reviewable diffs, artifacts, and verification evidence.
- Apply returned changes only through digest/conflict checks and Git preflight;
  local checkouts are never overwritten automatically.

- Reopen into the folders you were working in. The attached set is snapshotted on change and reattached at launch; folders deleted or moved since the last run are dropped rather than blocking the restore. Permission grants stay session-scoped and are never restored with a workspace.
- Work across nine right-sidebar tabs — code review, single-file diff, terminal, browser, side tasks, workspace files, tests, background tasks, and processes — and a tenth for the iOS Simulator on a Mac with Xcode. Tabs stay mounted, share one drag-resizable persisted width, and support a region-wide fullscreen toggle. Each of them except tests and the simulator has a keyboard shortcut on every platform.
- Review changes in a git-backed panel using real porcelain output, with a per-file diff view and PR awareness. Pick the base — the branch's merge-base with its upstream, or HEAD — and the layout — every diff stacked, or one file at a time. Against HEAD the file list is uncapped and each diff loads on open; against the merge-base the panel is bounded by a 300-file payload cap and says so.
- Comment on any line of that diff by clicking its number, and send all comments to the open chat as one message. If the agent is working, they go out when it is done.
- Have the chat's model review those changes. What it finds appears next to the lines, each with a button that sends it to the open chat to be fixed. Arrows go through the findings one by one, in the order of the files: send one to be fixed or dismiss it, and the next one comes into view. A finding that names no line of the diff is dropped.
- Map acceptance criteria onto that diff. Paste the criteria and each returns covered, partial, or not covered with clickable citations into exact hunks. Facts computed from git — changed files, numbered hunks and line ranges, added or removed exported declarations, and a digest of all of it — are rendered separately from model claims about them, and every claim is checked against those facts: a claim citing a hunk the diff does not contain is discarded with the invented id shown, and a coverage claim without a valid citation is marked unsupported. Headline counts come from set arithmetic over surviving claims.
- On Windows, let the agent run Git, Node and npm. **Settings → Automation → Commands on Windows** says what that opens, and Windows asks an administrator once. The agent's commands still reach only the project and its tools, and not the network. See [limitations](limitations.md).
- Tell the agent once how to start your project's dev servers. **Settings → Automation → Dev servers** keeps a name, a command, a folder and a port for each server of the open project. The agent then starts them by name instead of guessing, waits until the server answers, and does not start one that already runs. It asks for permission as for any other command; on Windows it asks every time, in every mode, because a server there can use the network. Tools such as Next.js need a Windows account for dev servers, which **Set up** on that page creates once you, as an administrator, have allowed it. The page also lists what the project's `package.json` and `.claude/launch.json` files offer, and uses none of it until you have looked at it and saved it. Chats in a worktree of the project use the same servers.
- Have the page checked when an answer changed files. When a chat changed files while a saved dev server of the project runs, or after it used a local page, the app loads that page again in the browser panel before the turn ends. The agent then hears what is wrong: a page that does not load, a server that stopped answering, or errors the page reports. It gets up to two rounds to fix it. A model that sees pictures also looks at the page once. This asks nothing, because it only reads pages of your own computer. **Settings → Automation → Dev servers → Check the page after edits** turns it off.
- Leave a dev server, a file watcher or a long build running after the answer. The agent starts it in the background, reads its output when it needs to, and finds it again in a later message. When a long answer is compacted to fit the model's context window, the agent is told again which of these commands run and which ended meanwhile. A subagent can start one too: its report waits until the command has ended, so the agent hears of a build that failed. The Background Tasks panel shows it with its output and a Stop button. It runs in the same confinement and under the same memory and process limits as every other command of the agent, and starting one asks for the same permission. A dev server may accept connections when the agent asks for it, which the permission question says; it still cannot make any. On Windows only a saved dev server may accept connections.
- Let the agent use the page it is building. In a chat it can open a page that this computer serves in the browser panel, read its text, controls and errors, click, and fill in fields, so it can check its own change. With a model that sees pictures, it can also look at a picture of the page. You watch it happen in the panel, and it asks before each step, unless you work in **Bypass** mode. When it wants to open another website, the panel first asks you about that site, in every mode. A yes counts for this site in this one chat, until you close the app. A link or a redirect to a site you have not allowed ends there. The agent never opens files or addresses of your local network.
- Use your own browser. **Settings → Browser extension** sets up an extension for Chrome, Edge, Brave, Vivaldi, Opera and Chromium, and one for Firefox, from Mozilla's store, that has only the page's text and controls to work with. Safari on a Mac has the extension from the app itself: you turn it on in Safari's settings, and it works like the one in Firefox. In a chat, the agent can then use the websites you are signed in to: list tabs, open a page, read it, click, scroll and fill in fields. It asks before each step and says which button on which site, unless you work in **Bypass** mode. **Allow for run** covers either looking (list tabs, open, read, scroll, take a picture, hover) or acting (click, type, drag, press keys), never both. The agent can also put files of the project into a page's upload field, or drop them where the page takes files; you see each file's name and size first, and a yes to clicks is none to that. It can save a file that a page links to, or a picture of the part in view, in the project: in `downloads` unless you say where, never in place of a file that is there, and going back to before the answer removes it again. A yes to saving is one of its own, and whatever can run as a program is asked about each time. You allow every site yourself in the browser, and the browser refuses the extension all others. When the agent needs another one, the browser asks you in a small window in front of the app. If you would rather not be asked about each site, click the extension's icon and turn on **Let the agent use every website**. Ask what you have open, and the agent looks at the tab in front. Turn on **Let the agent see pages and use the mouse and keyboard** for what the text of a page does not tell: the agent then takes pictures of the part in view, clicks at a place in them, double-clicks, right-clicks, hovers, drags, presses keys such as Escape or Ctrl+A, and types into editors that have no ordinary text field. It can also find out why a page does not work, from the errors in the page's console and from what the page loads; reading those is a permission of its own. It works in a tab in the background, so yours stays in front. Click the extension's icon to ask about the page you are on, or about the text you selected; the answer comes in a new chat. **Open beside the page** in the same place keeps a chat open next to the page instead: write there, read the answer as it is written, see each step of the agent and whether it worked, or stop it. **Connect this tab** ties the chat to the page: each answer begins with what the page shows at that moment, and the agent works in that tab and in no other, also while you look at another one. **Connect this tab, too** adds more tabs, up to ten, and a tab that the agent opens from one of them joins by itself; each can be disconnected alone. If the browser loses the app for a moment, it connects again by itself and the agent goes on in the same tab; after the browser was closed, the panel offers to go on with the last chat and its page. On a site that the agent may use already, the first message connects the tab by itself. Without a connection, you can send the text of the page in front along. Below the text you choose the model that answers, and how long it thinks where that can be set; the list says which models run on this computer and which get the page in the cloud. That choice is for this chat only: the panels of two browser windows can work on two models at the same time, and neither the other one nor the app changes. The first line of the list lets the chat follow the app again. A browser window has one panel with one chat, so open a second window for a second chat beside another page. **Record steps** writes down what you do in the connected tabs, for the agent to repeat: look the steps over, name the task, and have it done when you ask or on a schedule. It is kept as a recipe that can use only the sites you recorded on, and it still asks before it acts. It is an ordinary chat of the app, so you can go on with it there, and the questions the agent asks before a step are answered there. To answer them beside the page, pair the browser once: **Settings → Browser extension → Show code** shows a code to type into the panel. The panel then asks about steps in web pages; commands, files and sensitive places are still asked about in the app only.
- See the tests of your project and run them. **Tests** in the right sidebar lists them by tool and file: Vitest, Jest, Node's own test runner, Cargo, pytest, Go, Playwright, Cypress, Gradle (Java and Kotlin, with the unit tests of Android apps), and Swift packages and Xcode projects (XCTest and Swift Testing). Run all of them, one file, one test, or only those that failed the last time, and stop a run at any moment. A failed test shows its message. A click goes to the line in **Files**, and **Ask to fix** sends the failure to the open chat. The list is made by reading the files, so opening it runs nothing. After an answer of the agent it is read again. See [limitations](limitations.md#scope-narrower-than-the-name).
- Let the agent run the project's tests and read what failed. In a chat, it finds them as the **Tests** panel does, picks what belongs to its change, and gets for each failure the message, the line, and the expected and actual values where the tool tells them, instead of reading through a command's output. It can read a result again without running anything. It chooses tests and never writes the command: the app builds it, after looking in the folder whether those tests are there. Running tests asks for the same permission as any other command, each time, and **Plan** refuses it. They run in the same confinement, without network, for at most 15 minutes. Tests that did not run are never counted as passed. The agent sees the tests of Playwright, Cypress, Gradle, Swift and Xcode too, but cannot run them within its limits, and asks you to run them in the panel.
- Try an iOS app next to the chat. On a Mac with Xcode, **iOS Simulator** in the right sidebar starts a simulated iPhone or iPad, shows its screen, installs an app you built for the simulator, and adds the picture to the chat. In a chat, the agent can do the same with the app it is working on, and open links in it. With [AXe](https://github.com/cameroncooke/AXe) installed (`brew install cameroncooke/axe/axe`), you can tap, swipe and type in the panel, and the agent can read the texts and controls on the screen and use them to check its own change. It asks before each step.
- Work in a folder on another computer, or in WSL on Windows. **Folder on another computer…** in the folder menu of a new chat lists the SSH runners from **Settings → Execution targets** and the installed WSL systems. The agent's file tools and commands then act there, while the conversation, the model and its keys stay on this computer; permissions are asked here. **Review**, **Diff** and **Files** show the folder there, to look at only, and the Terminal panel opens your shell in it. See [Chats on another computer](execution-targets.md#chats-on-another-computer).
- Clear the browser panel. The eraser in its toolbar deletes the cookies, storage and cache of all websites you visited there and closes its tabs, after asking you. What websites store in the panel is kept apart from the app's own data, one place per profile, so your chats, settings and other browsers are not touched.
- Look at the page a command serves. When a terminal or a background command prints an address on this computer, such as `http://localhost:5173`, a button with that address shows it in the browser panel, in the tab that is already there or a new one.
- Run a real terminal. Keystrokes go to the PTY through an embedded xterm.js emulator, so the shell supplies its own prompt, colors, line editing, history, and completions. A session auto-starts per workspace, with dock-right, drag-to-resize, and fullscreen.
- Arrange the panels of the right sidebar: drag a tab to reorder it, or onto the lower or right part to see two panels at once, such as the changes above the terminal. The **Panel layout** menu does the same from the keyboard, and opens a panel in a window of its own (not the terminal and the browser, which belong to the window they were opened in).
- Browse from an in-app tabbed pane backed by real child webviews: tab strip, favicons and loading state, smart address bar, back/forward/reload, and `window.open` reopened as a tab. Only `http:`, `https:`, and `about:` load, and remote pages get no Tauri IPC surface.
- Track live background work from a running-tasks pill above the composer. The Background Tasks panel separates running from finished, offers per-card stop, token and tool-use counts, and an inline transcript. Parallel subagent calls in one turn collapse into a group card with per-agent status; each cancels independently of the parent turn.

## Agent tools, permissions, and egress policy

- Use workspace-scoped file read/list, glob, grep, edit/write, shell, memory, web fetch/search, knowledge search, MCP, subagent, plan, and verification tools.
- Get work over many files done in one step. The agent can write a short JavaScript program that uses its other tools, for example to read forty files and return the three that matter, and only what the program returns goes to the model. The program runs shut off from your computer and can do nothing except ask for tools. Each of those calls appears in the chat as its own step, needs the same permission as always, and can be taken back with the turn. A subagent can do the same with the tools it has. Details in [Programmatic tool execution](programmatic-tool-execution.md).
- Let the agent look something up in older chats, if you turn it on under **Settings → Rules & Memory**: your other chats of the open folder and chats without a folder. It is off by default, because what is found goes to the current chat's model, which may be a cloud model. Voice turns, automations, and subagents never get it.
- Ask the agent what the app is doing. In a chat it can list the runs of the open folders (chat answers, scheduled jobs, workflows and background tasks), say why one waits or failed and which tools it used, and tell which MCP servers are turned on and connected. It only reads, and it sees states, times, tool names, errors and token counts, never what another run was asked or answered, nor how an MCP server is started or reached. Its subagents and your own schedules can ask the same. A run that a message, a web request or a GitHub event started cannot, because someone else may have written it.
- Have the agent work with what the app does beside the chat. For the runs of the open folders, it can wait up to ten minutes for one to end, read the text that a background task, scheduled job, workflow or sandboxed command produced (never what another chat or a session with the screen did), and stop one. It can also rename, pin or archive the chat you are in, and an older chat only if you let it look into those. Stopping a run or changing a chat needs the same permission as any other change, and the question says which one it is. It cannot stop its own answer or what started it, and cannot delete a chat. An autonomous task that runs in the app's window can only be stopped there. Subagents and schedules cannot do any of this.
- Give a project standing instructions in a `MONKEY.md` (or `AGENTS.md`) at the top of its folder, and one file for all projects in **Settings → Rules**. The agent can write the first version or improve the one you have: type `/init`, use the button an empty chat shows in a project without instructions, or the one next to the editor in the settings. It reads the project, runs nothing, and you approve the file like any other change.
- Manage every remembered fact in Memory Studio: pin one so it is folded into the prompt first and is exempt from expiry and the per-scope cap, merge several into one that keeps its originals' ids (they are retired, not deleted, and the merge can be undone), set an expiry date after which a fact stops reaching prompts and can be purged, and read each fact's provenance — who saved it, the chat turn it came from, what it was merged from, and when a prompt was last built from it. A disabled, expired or merge-retired fact is excluded at the one function both the desktop app and the CLI compose their prompts through, from the next prompt built — a turn already queued to the background daemon replays the prompt frozen when it was queued. `monkey memory list|pin|unpin|expire|merge|unmerge|purge` does the lifecycle half from the CLI against the same file; adding, editing, enabling, disabling, deleting, import and export stay in the desktop panel.
- Go back to what the app knew before. Memory Studio keeps a history per project: every fact remembered, edited, merged, turned off or forgotten, with the two states side by side and a button that restores either. A forgotten fact stays in that history until you clear it.
- See every change in one place under **Settings → Change history**: rules, learned memories, prompts, workflows and MCP servers, newest first, with a filter and the comparison of any two versions. `monkey revisions` prints the same list.
- Choose `manual`, `plan`, `acceptEdits`, `smart`, `auto`, or `bypass` permission modes. Sensitive paths carry a deterministic risk floor, shell execution stays behind the stronger policy, and unattended recipes cannot use `bypass`.
- Look at PDFs, pictures, and Word, Excel, and PowerPoint files right in the **Files** tab, next to the file tree or in a large view. PDFs and pictures look as they do elsewhere. Office files are read by the app itself and show their text: headings, lists, and tables; sheets with their formatted dates and percentages; slides with speaker notes. Macros are never run, and nothing that a file links to is loaded.
- Ask for a Word, Excel, PowerPoint, or PDF file and get a real one: headings, lists, tables, links, pictures from your folder, several sheets with working formulas, slides with speaker notes. The app writes these files itself; nothing is uploaded and no Office program is needed. The question for permission says what will be made, and a turn can be undone like any other. The agent can also read Word, Excel, and PowerPoint files, with the formulas of a workbook.
- Edit a text file in the **Files** tab: the pencil above its preview opens it, and Ctrl+S or ⌘S saves. An unfinished edit waits, marked with a dot, while you look at other files or panels. If the agent or another program changed the file in the meantime, nothing is overwritten until you choose which version to keep.
- Checkpoint every mutating turn, then revert or re-apply file changes, rewind the conversation, or both. Preview a checkpoint's per-file diff, artifacts, screenshots, and verification state before restoring; compare any two read-only; run a rollback simulation that separates file, artifact, conversation, and external state and marks effects that cannot be safely undone as `needs_reconciliation`.
- Configure post-edit lint, build, and test commands. Failures can return to the model for a bounded repair loop and are recorded as verification events.
- Treat retrieved pages, RAG chunks, MCP results, subprocess output, GitHub content, browser evidence, subagent reports, and other model output as untrusted data before it re-enters a prompt.
- Police outbound requests by rule. Every SSRF guard enforces a named rule, and a denial carries that rule plus per-request detail instead of one flattened error, so a blocked attempt is recordable with its cause. Search-backend redirects are pinned to their own origin, the model-source realm-redirect bypass is closed, audit detail is bounded where it is written, and the IPv4-compatible and IPv4-mapped forms, NAT64, IPv6 literals in browser navigation, and several non-routable ranges no longer reach a public verdict in any guard.
- Grant private-network access per address class rather than by one switch. The allowance covers the six classes a host you actually run can answer on — loopback, RFC 1918, link-local, unique-local IPv6, CGNAT, and the unspecified address — while multicast, broadcast, `0/8`, the documentation and benchmarking ranges, and `240/4` stay refused.
- Enforce a run's own network permission. `allow_network` is read where the provider endpoint is resolved from the frozen run spec, so a run submitted without it reaches no provider. The permission is frozen at submission with no update path, and cannot be widened at runtime by a model, skill, package, or routing decision. Loopback is exempt, since a local-inference run correctly carries `allow_network: false`.
- Bound every outbound client with a total deadline and a silence budget, so a peer that accepts a connection and then stalls cannot hang a download, a search, or the UI.
- Inspect local posture in **Settings → Security Doctor** or with `monkey security audit`: app-data permissions, API and webhook listeners, remote TLS posture, MCP origins, installed skill integrity, and active browser and companion grants, all without contacting a model. `--fix` is limited to private app-owned modes and disabling clearly unsafe listeners.

## Knowledge Stacks 2.0

- Add a connected account as a source: up to 100 of the best matches for a search in it, or of what changed last. A refresh searches again and reads only what the service says has changed.
- Ingest local files and folders, projects, URLs, sitemaps, selected chats, and configured WebDAV sources.
- Extract text and source locations from text and code, HTML, PDF, DOCX headings and tables, XLSX sheets and cell ranges, and PPTX slides and notes. Macros, formulas, embedded scripts, and automatic external-link execution are not enabled.
- Refresh incrementally with content hashes, connector cursors, deletion propagation, progress, cancellation, retry state, and optional daemon scheduling.
- Add local OCR through a verified or explicitly selected worker, with language, provenance, size, digest, license, progress, and cancellation controls.
- Fuse lexical retrieval with vector similarity and optional reranking, retaining the existing local vector path.
- Inspect retrieval end to end: normalized query, filters, candidates, lexical and vector scores, fused rank, reranker score, exclusions, token budget, and final context. Copy a reproducible diagnostic bundle or preview local PII and secret redaction.
- Import a Knowledge 1.0 stack as a v2 generation without re-embedding. Existing vectors, chunk text, and per-file digests are reused and no model is invoked. The import seeds a real v2 source per v1 source and the imported objects carry those ids, so they refresh and prune like any other; the first refresh re-extracts them with true v2 boundaries. Imports are all-or-nothing, the v1 index stays readable, and an unsupported v1 source kind refuses by name rather than being dropped.

## Runtime and API Hub

- Inspect CPU, memory, and runtime inventory, estimate model fit, search configured catalogs, resume verified downloads, activate or roll back model versions, prune old versions, clean owned orphan data, and load or unload supported runtimes.
- Manage versioned runtime components — the `llama.cpp` server, MLX runtime, tokenizers, converters, projector runtimes, and Metal/CUDA/ROCm/Vulkan support packages — on stable, beta, or pinned channels, separately from installed models: published MLX packages are fetched automatically on supported Apple Silicon, then digest- and signature-verified before activation; all components retain update checks, rollback, bounded retention, and local registry controls.
- Keep working when the file of an installed component, Studio tool, or model is missing or damaged, for example because somebody deleted it by hand: the app opens, says so on that component, tool, or model alone, never starts or loads it, and lets you install or download it again or remove it.
- Read a Hardware Compatibility Matrix ("Driver Doctor") before any model download, load, or runtime install: real detection of Metal, CUDA, ROCm, Vulkan, and best-effort DirectML, plus driver version, compute capability, Jetson, and hybrid or multi-GPU detection, with an `available`, `not_detected`, `driver_too_old`, `tool_missing`, or `unsupported` status per backend that never fails merely because a GPU tool or device is absent.
- Track each installed model's source registry, license, quantization, chat template, and multimodal projector in a content-addressed, digest-verified manifest. An already-verified payload is reused across asset variants and versions instead of re-downloaded, and a corrupt local copy is never trusted for reuse.
- Install and validate local multimodal GGUF bundles, keeping the language model and its projector together in one digest-bound model entry while preserving the same missing-projector and compatibility checks.
- Manage Ollama, `llama.cpp`, and MLX through one runtime contract with capability preflight, owned-process shutdown, logs, metrics, cancellation, and resource-aware scheduling. A pull in progress is cancellable, and a managed start that fails before spawning anything reports the error instead of waiting on a status event that will never arrive.
- Install an MLX safetensors repository straight from a Hugging Face URL, including the `/tree/<revision>` and `/blob/...` forms the web UI produces. A repository with no single-file GGUF resolves as a directory bundle — every file at the pinned commit, each content-addressed by the digest Hugging Face publishes for it — staged beside the destination, verified per file, and renamed into place as a unit, so an interrupted install leaves staging rather than a half-written model. The provenance sidecar must still hash to the consented bundle digest, so editing it cannot redirect a reinstall.
- Chat on an installed MLX model. A loopback listener serves exactly that one model through the same OpenAI-compatible shape every local turn already uses, so chat, tools, Compare, and Crew work unchanged. Tools are dropped for a model whose chat template never advertised them — it answers in prose, the way a non-tool GGUF does — rather than making the model unusable.
- Read images with a vision-capable local model in ordinary chat. The capability is detected from the model's own files — a GGUF's projector, an MLX bundle's `vision_config` — never from a hub tag, and the composer offers an image attachment when the loaded runtime reports it. An MLX vision model accepts inline `data:` images only (it will not fetch a URL), and a text-only model asked to read an image says so instead of answering as though it had looked.
- Author, live-parse, and dry-run validate a full Ollama Modelfile in Modelfile Studio, including GGUF and safetensors header checks and short-name hardening, before anything is installed into the model library.
- Simulate a per-load offload plan from the live hardware snapshot before a model loads: recommended context size, batch size, GPU layers versus CPU spill, projector placement, and parallelism, each with a rationale and concrete suggestions for raising the budget.
- Choose the graphics cards local models may use, under **Settings → Local models → Graphics cards**. The list comes from the engine itself, with each card's name and free memory. A model is spread over all chosen cards, so it can be larger than one card's memory; the free memory decides the parts unless you set shares yourself. The load plan and the background service's reservations use the same cards and shares. On x86_64 Linux and Windows this starts a second build of the bundled `llama.cpp` that works with NVIDIA, AMD and Intel cards through Vulkan; until a card is chosen, models run on the processor there.
- Manage multimodal projectors. The offload plan reserves a projector's resident memory before sizing context and GPU layers, an installed version's projector can be digest-verified against a local candidate, and a vision-capable model with a missing or unverified projector is flagged rather than loaded silently. The OpenAI-compatible wire and the MLX driver both carry an inline base64 image block end to end.
- Serve the OpenAI-compatible routes (`/v1/models`, `/v1/chat/completions` with SSE streaming, `/v1/responses`, `/v1/embeddings`, tool calls, JSON-schema structured output), the Anthropic-compatible Messages subset, native-Ollama `GET /api/tags` and `POST /api/chat`, and separately scoped model discovery, download, load, unload, status, and delete routes — all under one LAN and loopback authentication, pairing, rate-limit, and CORS policy.
- Verify that surface with a compatibility matrix backed by real HTTP-level regression tests (`src-tauri/tests/m3_compatibility_harness.rs`) that start the actual server and exercise every route, surfaced as a live per-route, per-backend, per-model status view in **Runtime Hub → Compatibility** derived from the same capability state that gates real requests.
- Admit every serving surface through one path, including `monkey api-serve`, and stop accepted connections when a server stops rather than reporting stopped while admitted requests keep streaming.
- Keep loopback the default. Non-loopback serving requires an exact interface, TLS identity, authentication, pairing, rate limits, an exact CORS allowlist, explicit backends and scopes, and a policy that excludes file, shell, Git, MCP, and other agent-tool routes.
- Report context window and KV-cache state honestly: the configured or default context size always, plus live figures from a managed `llama.cpp` process's `/props` and `/slots` endpoints when reachable. Anything a runtime does not report is labeled `unavailable`. An effective-context preview tightens a requested size against the offload plan, model metadata, and runtime bounds without bypassing them, and long-context failures are classified as prompt-too-long, cache-exhausted or context-shift, memory-pressure, runtime-limitation, or model-metadata-limit.
- Harden streamed tool-call and structured-output parsing against malformed, truncated, and adversarial output: brace-in-string arguments, mid-UTF-8 and mid-escape chunk splits, dropped connections, duplicate or out-of-order fragment indices, and tool calls naming a tool the request never offered all fail closed.
- Store private keys and provider credentials in the OS keychain; persisted configuration holds references rather than key material.
- Warn about model retirement and compatibility before a run starts. A cloud model known-retired against a maintained local list gets a reason and a replacement from that provider's live list; an installed local model with a newer catalog revision and no recent refresh is flagged before its load step. Both are updatable local signals, not live upstream verification.
- Generate ready-to-use configuration for external agent tools and editors (Continue.dev, aider, or a generic OpenAI-SDK `.env`) from **Settings → Runtime Hub → Agents**, pointed at the app's real endpoint, an installed model, and a real paired token — and check an existing config for a stale model, moved endpoint, missing auth header, oversized context length, or telemetry default worth revisiting.
- Quantize an installed model or an arbitrary GGUF or safetensors path from the Quantization workbench: header sniffing, a heuristic license risk check, a per-quant-level size and quality reference, and a real `llama-quantize` backend when present (an honest copy-only passthrough otherwise), with a reproducible report carrying source and output digests and a GGUF-parses check.
- Train a LoRA adapter for an installed language model in **Settings → Runtime Hub → Training**, on a Mac with Apple Silicon, or on Windows or Linux with a 64-bit Intel or AMD processor ([limits](limitations.md#runtimes-and-hardware)). On quantized weights this is QLoRA.
  - **Trainer:** on a Mac it is `mlx_lm` from the signed MLX runtime that the app already installs, for MLX models, and only versions of it that the app names as verified are accepted. On Windows and Linux it is a small program of this app on top of PyTorch, for GGUF models. The app downloads Python and PyTorch for it when you ask for that, shows the size before, checks every file against a SHA-256 that it carries, and can remove them again. It uses an NVIDIA card if there is a fitting one, otherwise the processor.
  - **Data:** JSONL and JSON in the common shapes (`messages`, `conversations`, question and answer, instruction and output, `text`), text and Markdown files, and the chats you tick. No chat is ticked for you, and no other is read. Before a run you see how many examples there are, how many are held back for testing, what was left out and why, and the first examples. Exchanges that needed a tool or a picture are left out, because an answer without what the model saw would teach it to make things up.
  - **Check before the start:** the memory that training may use, free memory and disk space against what the run needs, each marked as measured or estimated. A run that does not fit is refused with the reason. After a run with the same model, data and settings, the peak that the trainer measured then replaces the estimate.
  - **During a run:** progress, both loss curves with a table of their values, speed and the highest memory use. On macOS and Linux the system keeps the trainer off the network and lets it write only into the folder of its run. The models that need the same memory are unloaded meanwhile, the computer stays awake, and you can cancel. A cancelled or failed run leaves no adapter.
  - **Repeat:** each run keeps a copy of its examples and records the origin and SHA-256 of the data, the SHA-256 of the model and of the adapter, every setting, the seed, and the versions of the trainer, the runtime package and the app. A repeat refuses a changed model or changed data, and says whether it gave exactly the same adapter.
  - **Use:** an adapter is listed with its origin and switched on and off for its model, one at a time. It is checked against its recorded digest before it is loaded, and it is not loaded on a model that has changed.
- Run the Chat Template and Renderer Compatibility Lab over real tool-call, system-prompt, stop-token, and structured-output fixtures against this app's own OpenAI-compatible renderer and the MLX driver's message flattening, grouped by chat-template family. Capability badges appear only once the matching fixtures pass for a model's declared template.
- Scan `ollama/ollama`'s closed pull requests on demand with the Runtime PR Watcher over the public GitHub REST API — rate-limit and network-failure tolerant, no `gh` dependency — classify which plausibly touch this app's GGUF, quantization, chat-template, API route, hardware backend, KV cache, or model registry surface, and keep a regenerable report with a suggested action per entry.
- Capture per-load and per-request traces in **Telemetry**: load timing, memory and VRAM headroom, offload placement, sampler stats actually used, and token counts and throughput. Export a redacted support bundle with a preview of exactly what is included; prompt and response text, keys and tokens, private keys, and home-directory usernames are stripped by default, and unreported fields are marked `unavailable`.
- Expose sampler, batch size, mixed-precision KV cache, and speculative-decoding draft-model controls for Ollama and `llama.cpp`, each gated on real support and enforced server-side at save and load time regardless of the UI. An unsupported control is disabled with a specific reason rather than silently ignored.

## Studio: image, video, and speech generation

- Switch the main view between **Chat** and **Studio** to run text-to-image, image-to-image, text-to-video, image-to-video, and speech — optionally in a voice cloned from a reference clip — from weights on your own machine, with no provider account or remote endpoint involved.
- Images and video run on an app-owned managed `sd-server` (stable-diffusion.cpp); speech runs on a separately pinned `llama-tts`. Both use the same rails as the managed `llama.cpp` chat runtime — pinned version, per-file SHA-256 against a manifest digest compiled into the app, atomic publish, and a per-runtime versioned directory and install lock — so installing or updating one cannot disturb another.
- Describe a model as the set of component files it is, because `sd-server` binds its whole model set at launch: typed slots (all-in-one checkpoint, diffusion model plus a mixture's high-noise stage, CLIP-L, CLIP-G, CLIP-vision, T5-XXL or an LLM text encoder, VAE, audio VAE, TAESD, mmproj, vocoder), per-model defaults, a RAM floor, and license terms. The add form prefills family and slot guesses from a weight file's name and lets you overwrite each one; a name that says nothing gets no guess. Adding a family is a registry entry, not new code, and switching models relaunches the engine.
- Load standard safetensors shard indexes directly on every supported native generation target: the index is passed to the engine unchanged, while the app preserves its relative layout and downloads every file named by `weight_map`.
- Download weights through the same Hugging Face downloader the model manager uses, so Studio and Runtime Hub share one progress stream and one cancellation path and an interrupted transfer leaves no partial file. Keep a LoRA stack and reusable component parts, choose sampler, scheduler, seed, steps, CFG, and a hires upscaler, browse and prune a gallery, cancel a run or a download, and unload the engine.
- Choose the engine per model, because two of them cannot read the same weights. The built-in `sd-server` reads safetensors and GGUF; an MLX conversion — packed `U32` groups with separate scales and biases — is unreadable to it, and the reverse is equally true of a GGUF under MLX. Selecting **MLX video** runs the video service inside the installed MLX package on Apple silicon, launched from the same signed tree and re-verified file by file at every launch, and speaking the same job protocol as the bundled engine, so progress, cancellation and the gallery are unchanged.
- Use the native **MFLUX image** engine on Apple Silicon as a separately signed Runtime Hub component for text-to-image and image-to-image generation; it keeps a supervised service warm and records progress, cancellation, terms acceptance, and gallery artifacts through the same Studio path. See [MFLUX image generation](mflux-image-runtime.md).
- Gate a license rather than mirror it: a model whose terms restrict territories shows those terms and requires acceptance before your own download begins, and such weights are never served from this project. Request validation snaps canvas edges onto the sampler's multiple-of-32 grid and clip length onto the backend's frame grid, so the duration the UI offers is the clip produced.

## Skills, plugins, MCP Apps, and workflows

- Install data-only `SKILL.md` skills globally or per workspace from a reviewed local folder or an immutable 40-character Git commit. Little Monkey also discovers standard read-only skills from `.agents/skills` roots for interoperability with other agents; those external folders cannot be enabled, updated, rolled back, or uninstalled here. Preview returns the exact SHA-256 approval digest; symlinks, special files, mutable Git refs, command collisions, oversized trees, and unmet OS, binary, or environment requirements fail closed.
- Invoke up to five installed skills at the start of a turn, for example `/review /testing check this patch`. The selected instructions, version, source, and digest are frozen into that turn and never expand tool permissions.
- Create a quarantined skill proposal with `/learn command | instructions`. It activates only after its risk flags are reviewed and its exact digest approved, and it can be rejected or rolled back.
- Learn a reusable skill from the agent's own verified work. After a run finishes, the backend classifies that run's durable events against fixed rules; only five things open a candidate: you explicitly asking for a procedure to be reusable, a correction of yours that then verified, a verification failure repaired inside the same run, a normalized failure that recurred and was finally resolved, or a multi-step procedure that changed files and ended with a passing verification. A turn without real execution evidence never opens one, whatever it says.
- A candidate is drafted by one bounded reflection pass, then built into an ordinary `SKILL.md` package by deterministic code under an app-owned staging directory, deduplicated against installed native, workspace, learned, and signed-package skills, and evaluated by really running it — and a baseline without it — in disposable copies of the workspace, with real tool execution and the workspace's own verification. It becomes a real versioned native skill only on installation, which is where rollback, disable, and uninstall come from. The three-state Learning Policy is **Ask** by default: **Manual** only learns from an explicit save, **Ask** surfaces detected candidates for review, and **Automatic** reflects, evaluates, and installs only safe improvements without approval. Automatic still stops for approval at a widened tool list, a new executable or environment requirement, global scope, or a possible duplicate, and refuses outright anything that would weaken permission policy. See [Learned skills](#learned-skills) for the full loop.
- Manage signed declarative packages in **Settings → Ecosystem** with install and update permission previews, pins, enable and disable, rollback, revocation state, uninstall, offline cache, and portable export and import. Local unsigned development packages stay data-only behind an explicit warning; unsigned Git packages and executable payloads are rejected.
- Install executable WASM extensions from signed M4 registry snapshots — the same registry format the package ecosystem uses, with no second trust root. The renderer submits only a signed identity (registry, snapshot digest, extension, version); Rust resolves it from verified M4 state, fetches through the hardened native client, digest-verifies the `.lmx`, and revalidates the opaque staging lease before every mutation, so a changed snapshot, expiry, or revocation invalidates a preview instead of being installed on stale approval. Update policy is `off`, `notify`, or `automatic_safe`, and an automatic update that would widen authority pauses for manual review. See [Extension marketplace](extension-marketplace.md).
- Develop an extension end to end with `monkey extensions`: scaffold from ten templates, hot-reload against the real Wasmtime runtime inside an isolated dev profile, run declared-capability conformance tests, pack a deterministic `.lmx`, sign it with your own Ed25519 key, and publish to a static HTTPS registry — no marketplace backend involved. See [Extension development](extension-development.md).
- Browse one **Discover** catalog in Ecosystem: declarative packages, executable WASM releases from verified registries, and package-declared MCP requirements in a single normalized surface. Each row keeps its own installation authority — package preview, native marketplace review, or MCP setup — and an uninstalled WASM release shows its metadata as pending until the signed artifact is verified, rather than dressing a card with unverified fields.
- Adopt the repository's own conventions through **Settings → Standards Studio**: bounded deterministic discovery over repo-owned configuration and repeated patterns, candidates carrying evidence *and* counterexamples that are never authoritative until you approve them, per-turn selection under a character budget with the selected IDs, versions, and digests frozen into the run, executable checker bindings that gate turn completion even when global Verification is off, and drift tracking that freezes approved text rather than silently rewriting it. The same lifecycle is headless under `monkey standards`. See [Standards Studio](standards-studio.md).
- Start from a signed first-party catalog of six skills (review, testing, documentation, browser QA, release preparation, knowledge workflows) plus declarative GitHub, GitLab, WebDAV, and REST/webhook connector packages — package definitions in Ecosystem, a different surface from the connected accounts in Settings → Connectors described below.
- Inspect plugin health and component setup, use package assistants, activate package workflow templates, and apply verified package rules to normal, Compare, and Crew turns with provenance.
- Configure remote MCP OAuth metadata and tokens, preserve structured MCP content, route relevant tools without bypassing allowlists, and host interactive MCP Apps in an opaque-origin window with a narrow declared bridge and a text fallback.
- Install an MCP server that comes as one `.mcpb` or `.dxt` file, under **Settings → Connectors**. The app first shows who made it, the command it runs, the tools it lists and the settings it asks for; nothing is unpacked or started before you agree. Settings marked as secret are kept in the system keychain. Opening a newer file of the same extension updates it and keeps its settings, secrets, and tool allowlist, and removing the server deletes its files.
- Connect remote MCP servers over OAuth with no client credentials shipped in this binary: servers supporting dynamic client registration are one click, and the rest use an OAuth app you register yourself, stored in your keychain — see [BYO OAuth clients](byo-oauth-clients.md).
- Connect a work account in Settings → Connectors: thirteen providers (Google Drive, Microsoft Graph/SharePoint/OneDrive, Google Calendar, Outlook Calendar, Linear, Asana, Dropbox, Box, Airtable, Zendesk, HubSpot, Discord, GitLab.com and internet-reachable self-hosted GitLab) over an authorization-code flow on a loopback redirect — with PKCE for the ten that document it — using an OAuth app you register once per provider (one at Google and one at Microsoft for both of their services; Microsoft and Airtable as public clients with no secret); no client credentials ship in this binary. Slack, Notion and Jira/Confluence take a pasted token, GitHub rides the `gh` CLI, and S3/R2 takes access keys. Every account is proven with one live read-only identity call before it is saved, access and refresh tokens live in the OS keychain only, an expired access token refreshes on next use behind a per-account lock within each process (nothing refreshes in the background), and removing an account makes a best-effort revocation at the provider wherever the provider publishes a callable endpoint (refreshing the token first, and sending the refresh token where the endpoint takes one, so a long-idle account still revokes). The account records identity and the scopes the provider returned; when a provider returns no scope list the row records the scopes that were *requested*, labelled as such, rather than claiming a grant the provider never stated. `monkey connectors list|reverify|remove` covers the same catalog from the terminal. See [BYO OAuth clients](byo-oauth-clients.md).
- Let chats use what is in a connected account. The agent can search Google Drive, OneDrive and SharePoint, Dropbox, Box, Notion, Linear, Asana, Jira, GitHub, GitLab, Zendesk and HubSpot, find Slack channels and Airtable tables by name, and read what it found: documents, PDFs, spreadsheets, issues and tickets with their comments, or the latest messages of a channel. It asks first, naming the account and the document, and it can only read; the credential never leaves the backend. An account connected before this existed has to be removed and connected again, because the service has to be asked for the permission; Settings → Connectors shows which ones.
- Ask about your calendar. Connect Google Calendar or Outlook in Settings → Connectors, and a chat can tell you what is on a day or in a week, when you last met someone, or where there is room for a meeting. It sees the calendars you show in Google Calendar, or all of your own in Outlook, with time, place, link to join, guests and their answers. It asks first, naming the account and the days. It only reads: it cannot create, move or answer an event. If you already registered an app at Google for Drive, or at Microsoft for Microsoft 365, the calendar uses the same one.
- Reconnect an account in one click. When a sign-in has expired or lacks a permission, **Reconnect** in Settings → Connectors opens the browser and renews it in place; the account keeps its name and the Knowledge sources that use it. Slack, Notion, Jira and S3 accounts take a new token the same way. Only the person the account belongs to can sign in. A second account of a service asks for nothing but a name, because the app you registered is remembered.
- Build typed workflow DAGs visually with model, agent and subagent, tool, MCP, browser, Git and PR, shell, verify, transform, condition, bounded-loop, human-approval, artifact, and output nodes. Validate before saving, run from the UI or CLI, inspect node history, cancel, replay from safe boundaries, and reconcile ambiguous external effects.
- Attach manual, in-app cron, persistent cron, filesystem, signed-webhook, and event-ingestion triggers. Persistent triggers are hosted by the explicitly installed daemon.

A minimal native skill:

```markdown
---
name: Project Review
description: Review this project for correctness and risk
command: project-review
version: 1.0.0
requires:
  bins: [git]
  env: []
---
Review the requested scope. Report evidence, severity, and a concrete fix.
```

The native-skill registry is live across desktop windows. Managed mutations
emit an invalidation event, and the app watches the managed global root, global
`~/.agents/skills`, and workspace `.littlemonkey/skills`/`.agents/skills` roots. External
edits trigger debounced rediscovery; a missing skill directory is watched
through its nearest existing parent so creating the directory reattaches the
recursive watch.

## Learned skills

The loop, end to end:

```
agent run -> durable run events -> signal rules -> bounded reflection ->
staged SKILL.md package -> validate -> deduplicate -> evaluate ->
approval or policy gate -> versioned install -> use in later runs ->
effectiveness tracking -> update candidate or rollback
```

**What creates a candidate.** Only a run that reached a `Completed` terminal
event with at least one successful tool call, and then matches one of the five
source kinds: `explicit_user_instruction`, `user_correction`,
`verification_repair`, `repeated_failure_resolution`,
`successful_novel_procedure`. Classification reads the run's own events from
the durable ledger, plus your turn text (the one input the ledger does not
carry). A run only ever opens one candidate.

An installed managed learned skill can also receive an explicit
`manual_improvement` update candidate. That action is not autonomous
classification: it validates selected effectiveness rows against the active
version's exact hash before entering the same reflection and review flow.

**What does not.** A conversational turn, a cancelled or failed run, a run
with no successful tool call, and any web page, MCP result, subprocess output,
or model claim that says it should be learned. Untrusted content can be
evidence; it can never authorize its own installation.

**Where they live.** Candidates, evaluations, provenance, effectiveness rows
and the learning policy are in a durable store under the active profile's data
directory (`skill-learning-v1/`), so they survive a restart and are shared
with the CLI. Staged packages are written under that store's own `staging/`
directory; resource paths are validated relative paths and nothing may be
written outside it. Once promoted, a skill is an ordinary native skill in the
global or workspace skill root.

**When approval is required.** Always, unless you selected **Automatic** *and*
the candidate passed evaluation, adds no tool access,
declares no executables or environment variables, is workspace-scoped, and is
a new skill or an update to a learned one. Approval is required for a widened
allowed-tools list, removing an existing restriction, any new executable or
environment requirement, global scope, moving a workspace skill to global, and
a possible duplicate. Content that tries to talk a future turn out of its
permission gates, and a command that collides with a skill this loop did not
install, are refused outright rather than prompted for.

**Evaluation.** Each ordinary candidate gets a positive case reproducing the
observed task and a regression case an unrelated turn must not be hijacked by.
An explicit improvement keeps each selected evidence run as an independent
positive case, plus that unrelated regression case; it never unions unrelated
prompts or tool requirements. Every arm
of every case runs in its own disposable copy of the workspace the candidate
was learned in, and all of those copies are made from the same starting state
*before* any arm runs — the baseline never hands its mutated files to the
candidate. Each arm is an ordinary agent run whose filesystem and shell calls
are pointed at that copy, so tool calls really execute, permission policy
really applies, and the workspace's own configured verification commands really
run against what the arm produced. Your live files are never touched.

Each copy is then rewound to the state your workspace was in *before* the run
the candidate was learned from, taken from that turn's own checkpoint. Learning
happens after a run succeeds, so the folder on disk already contains the
answer; without the rewind, "reproduce the observed task" would be asking both
arms to solve a solved problem. If the run changed files and its checkpoint is
gone — pruned, or never taken — the environment cannot be rebuilt and the
result is `unevaluated`.

What has to be put back is decided by what the run did, from its own evidence.
A procedure that only read the workspace changed nothing, so a copy of that
workspace already *is* its starting state and no rewind is involved. A
procedure that wrote files is rewound from its turn's checkpoint. A procedure
that used the shell cannot be rebuilt at all — no checkpoint captures what a
shell created, changed or deleted, so the copy could still hold part of the
procedure's own result and an arm could "reproduce" a step it never performed.
That is refused up front: a real isolated evaluation of such a run is
`unevaluated`, not attempted.

For a task defined by a change of state, the evaluation also checks its own
starting state, for anything the rewind was never going to see. Before any arm
runs it verifies one untouched copy, and if that copy *already* satisfies the
workspace's verification, the case is a solved problem and the result is
`unevaluated`. A read-only procedure is exempt: it was never supposed to change
anything, so a workspace that already passes its own checks is its normal
condition, not a sign the task was pre-solved.

Verification uses the commands configured for the workspace the candidate was
learned in — not whichever folder happens to be open, and not anything read out
of the sandbox. An arm may write anywhere inside its own copy, so what a
sandbox *is*, and which workspace verifies it, come from a registry the app
keeps outside every sandbox. The file inside marks ownership and authorizes
nothing. Evaluating a candidate from a different workspace, or with none open,
therefore still runs the right checks, and a candidate that rewrites that file
does not change which commands judge it.

The acceptance conditions come from the evidence, not from the proposal. A
positive case requires every tool the working procedure actually succeeded
with, so a proposal that declares a narrower tool list fails its evaluation
rather than deleting the requirement it cannot meet. The candidate arm runs
under exactly the tool restriction the skill will carry once installed, so it
cannot pass using something it will not have afterwards. And when the observed
run ended on a passing verification, the arm has to verify too: a failed
verification fails the case, and a *missing* verification result leaves the
whole evaluation `unevaluated` — "we never checked" is not evidence.

Evaluations are recorded with the mode that produced them. A **preflight**
record only captured which tools a model asked for and executed none of them:
useful as a diagnostic, and never a pass — the backend downgrades even a clean
preflight to `unevaluated`. Only a **real isolated** evaluation, with actual
tool execution, can back an unattended promotion. If a reproducible environment
cannot be built (no workspace on record, a workspace too large to copy) or no
model target is reachable, the result is **unevaluated**, and an unevaluated
candidate can still be installed by you, but never unattended.

**Provenance.** Every promotion records origin, candidate id, source run ids,
parent hash, installed hash, evaluation ids, promotion policy, approval id and
timestamp, keyed by the installed content hash. Nothing later rewrites it: an
update writes a new record, and a rollback surfaces the restored version's own
provenance, so a historical run's evidence stays true.

An automatic update candidate freezes the exact matched parent descriptor when
it is staged — instructions, title, scope, tools, and requirements — so its
baseline is the version that produced the evidence. If that parent is no
longer active, staging supersedes the candidate instead of retargeting it to a
newer version.

**Quality and improvement.** Settings shows quality for the exact active
command, scope, and skill hash. **Healthy** means at least three
verification-bearing runs with no hard negative signal; **Needs attention** is
driven by a correction, a repeated failure signature, the latest verified
failure, or two failures in the last five verification-bearing runs;
**Not enough data** means fewer than three verification-bearing runs unless a
hard negative already exists. Unknown verification is never counted as a
success, and cancellation is never counted as a failure. Older-version rows
remain in history but cannot make a newly promoted hash unhealthy.

**Improve skill** is explicit and available even when Learning Policy is
**Manual**. It is only available for managed learned skills with durable
evidence. The backend validates selected runs against the exact active hash,
deduplicates open update candidates, and freezes that hash as the parent.
Reflection is told to make the smallest evidence-grounded change; it preserves
scope, tools, binaries, environment requirements, and unrelated instructions
by default. The result is reviewed as a bounded instruction diff plus
structured capability changes, then uses the same real-isolated baseline vs
candidate evaluation, digest-bound approval, versioned promotion, and rollback
path. The active skill is never edited in place, and activation policy/pinning
survive promotion because they belong to the stable skill identity.

Cancelled rows are visible in quality history but cannot be selected as
improvement evidence. A correction stores the corrected run's bounded evidence
on the original version-specific row, so reflection receives both the failure
and the successful corrected procedure even when the correction turn did not
invoke the skill. Version history reports uses, failures, and corrections per
SHA.

**How approval works.** There is no "approved" flag a window can set. When you
install a candidate, the app raises its ordinary permission prompt describing
exactly what would be installed — the package digest, the tools it may use,
what it requires, why it needs approval, and which evaluation backs it — and on
an allow decision the backend receives a durable approval identity bound to a
digest computed from all of that. The digest is recomputed at install time: a
candidate edited or re-staged after you saw it no longer matches, and the
approval stops authorizing anything until you approve what is actually staged.
The approval id is stored in the skill's provenance. An explicit `--yes` on the
CLI is the same thing by another route, and it records its own auditable
decision.

**Which version a run used.** A run writes a durable `skill_invoked` event
naming the command, scope and exact content hash at the moment it freezes a
skill into its prompt. Effectiveness, correction attribution, regression
counting and provenance all key off that event, so a run that used a version
which has since been updated — or rolled back — still reports against the
version it actually ran. It is never inferred from whatever happens to be
installed when the question is asked, and never from parsing tool output.

**Effectiveness and regression.** Every run that invoked a learned skill is
recorded once it reaches a terminal state — completed, failed *or* cancelled.
The record carries the exact hash, the run id, the outcome, the run's final
verification result (`passed`, `failed`, or genuinely absent — never assumed),
the tool calls that failed, and whether you corrected it afterwards. A
cancellation is its own outcome and never counts as a failure of the skill; a
real execution or verification failure does.

Failures are counted by *comparable* failure: the failure text is normalized
into a stable signature (digits, paths, hex blobs and quoted values collapsed)
and counted per `hash + signature`. One failure changes nothing, and two
*unrelated* failures are two unrelated facts. Two comparable failures at the
same hash open an *update candidate* with that hash as its parent. So does a
correction — but only once the corrected procedure has itself run and verified:
telling the agent it was wrong, on its own, is recorded against the version it
was about and opens nothing. The correction is attributed to the previous
learned-skill use in the same session, read from the durable effectiveness
rows, so it survives a reload and a restart. The installed version is never
mutated in place; the previous version stays available through the ordinary
rollback path, and learning state reconciles a rollback at the next start —
the restored version becomes the active one again, with its own provenance.

**What the model may ask for.** The bounded `manage_skill_learning` tool can
propose a draft, inspect a candidate, request an evaluation, request a
promotion, and deprecate a learned skill. `request_evaluation` really does
reach the isolated executor — after the turn ends, and the verdict is still the
backend's; the model cannot report one. `request_promotion` parks the
candidate and nothing more. No model action can approve itself, forge an
approval id, write into a skills directory, change the learning mode, change
scope to global, or weaken permission policy.

**Enforcement, not persuasion.** A skill's `allowed-tools` list narrows what a
turn may call; it can never widen it. The effective capability of a run is its
own permissions ∩ the invoked skills' allowed tools ∩ the normal tool policy,
and it is enforced structurally: a tool that is not in that intersection is not
offered to the model *and* is refused if called anyway. The deny list on
proposed skill text is defense in depth against a skill that tries to talk a
future turn out of its gates — it is not the boundary.

**Settings.** Learning Policy and whether this loop may work in global scope at
all live in the backend store, so the UI and the CLI read the same values. The
CLI keeps the older granular `mode` command for compatibility; `policy` is the
shared three-state interface.
Turning global scope off confines every candidate to the workspace it was
observed in. Nothing is ever re-scoped on its own in either direction; moving a
workspace skill to global is a separate, explicitly approved change.

**Limits.** See [Limitations](limitations.md#scope-narrower-than-the-name).

## Agent workbenches

Each workbench is a real model-driven flow. Where its scope is narrower than its name, that boundary is in [Limitations](limitations.md).

- Turn a design source into a scaffolded local app (Design-to-App), score a spec for ambiguity and missing acceptance criteria, and compile an SOP into runnable steps.
- Draft a product plan from the composer with `/pm-plan <goal>`. Product Manager Copilot and Evidence Board claim extraction generate on the model of the chat they came from, and each carries that chat's picker in its own panel.
- Investigate a production issue from pasted logs, workspace files, terminal output, or browser evidence. The Production Debugging workbench prepares a fix in an owned worktree rather than editing the live workspace, and evidence is attached by the user — no log or APM provider is polled automatically.
- Run an incident timeline (Incident Commander), keep a claim and evidence board with explicit provenance, and search across repositories with Cross-Repo Intelligence.
- Plan and execute a migration in reviewable slices: the agent proposes, the user promotes.
- Generate an MCP server scaffold from a described API, diff two API contract versions, and build a connector from an OpenAPI document.
- Compare models side by side (Model Compare Lab), run a Golden Dataset Builder over real model calls with dedupe and privacy filtering, and hold a multi-model debate.
- Run a Red-Team Lab whose prompt-injection fixtures are scored by the real code path. One corpus (`src/lib/redTeamFixtures.json`) is read by both sides: the panel asks the Rust permission gate what it would decide through a read-only dry run over the same chain a live tool call takes, and `permissions.rs` compiles the same file in to walk every fixture across all six permission modes. The dry run treats a mode as an override, so asking what `acceptEdits` would do never changes the active mode or clears a grant. Separately, `redTeamLiveLoop.test.ts` drives the real turn loop with a scripted model and asserts the transcript carries the untrusted-content envelope. This corpus is what surfaced the risk-floor gap since closed: a floored path now prompts in every mode below `bypass`, and no remembered session grant can answer one.
- Score models, connectors, MCP servers, skills, workflows, and plugins in Trust Scorecards from live store state, weakest first. Every dimension cites the field it read; nothing is scored from measurements the app did not take.
- Build and run eval suites (Workflow and Agent Test Harness) with constraint, golden-answer, and model-judge scoring, failure clustering, and reproducible per-case fingerprints. A suite marked **release gate** blocks its target workflow from starting in **Settings → Ecosystem** until a complete passing run of the current suite revision exists; overriding takes a second explicit action.
- Explore a knowledge graph, run deep research, draft in Brief Studio and Work Canvas, work a data notebook and spreadsheet copilot, apply security autofixes, run synthetic monitoring, and use database admin guardrails.

## Runs, limits, and cost

- See how full the context window is from the ring next to the message box, and what fills it: instructions, built-in tools, connected tools, messages, tool results, and free space. The total is what the model measured where it reports that; the split is an estimate from text length.
- Count background turns in the usage history and in the spending budget, once per run even when a run is read again after a restart. A budget set to pause stops a running turn that goes over it.
- See the ten first-class tracked process kinds in one table. A chat turn, daemon job, `task`-tool subagent, Crew member, workflow run and each of its node instances, remote-queued work, background shell, side task, and browser session each create a record with a shared id scheme (`p-<kind>-<uuid>`), a parent id, one state machine (`admitted → running → suspended → exited`), the owning workspace and profile as queryable columns, a declared limit set, and a structured exit. Foreground shell calls, verify commands, and hooks are execution paths, not separate process rows. List records with `monkey processes` (`--kind`, `--all`, `--workspace`, `--parent`, `--json`) or `monkey processes show <id>` for a process and its descendants. The name is `processes` because `monkey ps` is the Ollama-compatible "list running models".
- Invalid transitions are refused rather than silently applied, and both that rule and "a row is `exited` if and only if it carries an exit status" are enforced in Rust and by SQL triggers, because companion stores reach the shared ledger connection directly.
- Stale records left by a killed app are reaped at startup, scoped to the kinds the app owns so live daemon work is never declared lost. Work with no fixed owner — any workflow run, since both the app and `monkey workflow run` host them — is reaped by whether its recorded host process still exists, so whichever host starts next cleans up after whichever died. The same goes for commands: a start of the app ends those that a killed app left running, and leaves alone those that the resident runner or a `monkey` command is still running. A workflow run that recorded no host is never reaped: pid reuse can only keep a stale row alive longer, never close one whose work is still running.
- End the spawned tree where the platform owner exists. Unix shell tools, verify commands, workflow shell steps, and sandboxed runs use process groups; Linux live shells cannot leave theirs, while a macOS child can change groups and outlive cleanup under the same Seatbelt policy. Windows live and disposable shells, and workflow shell steps, are assigned to kill-on-close jobs before their first instruction. Windows verify, hook, Chromium, and daemon owners do not yet have that job-backed tree guarantee.
- End the commands that the app runs itself when the app is closed: verify commands, foreground shell commands, disposable-copy runs, hooks, runs of the Tests panel, and the shell steps of its workflow runs, each with everything it started. The app waits for them for up to five seconds. What was waiting for such a command counts as interrupted, not as failed. Work in the resident runner goes on, and so do its commands and those of `monkey workflow`.
- Hold tool children to the kernel bounds that are actually portable. Unix shell, verify, and sandbox children inherit the baseline rlimits installed between `fork` and `exec`; Windows live and disposable shells instead inherit fixed 512-process and 4 GiB job guardrails. These are not a universal per-class OS quota.
- Cap the shell output that reaches a model at 20,000 bytes per stream, keeping the end where a failing command puts its diagnostic and stating on the wire whether anything was dropped. Callers that parse output as a document rather than showing it to a model can request all of it.
- Record daemon and WebView budget kills as `limit_exceeded` rather than a plain cancel, naming which limit fired and what the measurement was. Workflow wall-clock kills also record `limit_exceeded` with a named cause, but not yet the configured threshold or elapsed measurement. Browser-session rows keep their named quota reason on the cancelled exit, so that owner also remains distinguishable from a generic failure without claiming a universal exit status.
- Finish teardown when a budget fires: a browser session that hits its action quota is stopped rather than left running unreachable, and a workflow run killed for exceeding its wall clock is recorded as stopped by that budget rather than left reading as running forever.
- Reclaim browser sessions nothing is driving. A sweep every 30 seconds retires sessions past their time limit or whose browser has died and records which bound fired. Unix records the Chromium process group for crash reclaim; Windows records no tree handle, so an app crash can still orphan renderer children.
- Give chat turns, subagents, Crew members, and side tasks a configurable wall-clock budget, enabled at six hours by default, enforced by the same sweep that delivers stop and pause and recorded as a limit rather than a cancel.
- Seed each kind's declared bounds from its class, then retain enforced daemon-job and browser-session overrides from their owners, so `monkey processes show` reports both defaults and owner policy. A caller value is now recorded only where that kind's owner reads the field; everything else is refused at admission and answers `unavailable` with the missing mechanism named, listed by `monkey processes limits`.
- Stop or suspend anything from anywhere, including a terminal. `monkey processes signal <id> stop|suspend|resume|kill` (with `monkey processes signals` for the support matrix) records durable intent on the process row rather than in a live handle, which is what lets it reach work this app is not running and survive a restart. A kind that cannot honour a signal refuses it with the reason instead of appearing to succeed. Delivery is per-owner: the daemon reads the latch once per tick, the desktop reads it through the `processes://changed` event plus a 2-second catch-up query, and each hands it to the primitive that kind already had.
- `stop` and `kill` are separate latches, not one bit with two names. A kill is a stop with a stronger delivery promise — immediate `SIGKILL` to the process group where the app owns one, against stop's TERM-grace-KILL wind-down — escalation is one-way, and a kill recorded without a stop is refused by a SQL trigger. The operator kill switch takes the immediate path; on Windows `taskkill /F` makes the two coincide, and the matrix says so.
- Pause and resume reach the loops that can honour them: chat turns, subagents, Crew members, workflow runs, background shells, daemon jobs, and side tasks each park at a safe point and only then report `suspended`. A workflow node refuses suspend with its reason — pausing operates at the owning run's level boundary, which the headless executor observes — and that same latch makes a daemon-hosted workflow run cancellable from anywhere that can write it. A paired controller gets pause and resume as its own scoped remote action (`monkey remote pause|resume`, `POST /v1/remote/runs/{id}/pause`), strictly weaker than cancel, so trust to suspend is not trust to destroy. Restart policy is declared per kind: exactly one kind, the daemon job, is restartable, because only it has both a supervisor outliving the process and a durable description of what to run.
- Attribute every recorded egress refusal. A blocked outbound request carries either the id of the run that caused it or one of five coded reasons why it has no run — user action, scheduled work, inbound request, startup, or shared transport — never a blank. Each site was scoped individually, because a `tokio::spawn` or `spawn_blocking` between the scope and the record voids the attribution. Allowed egress is recorded too, per destination in the run ledger, and `monkey security egress-evidence` reads the two halves together; it exits non-zero when a per-attribution destination cap means the list it printed is truncated rather than complete.
- Approve, inspect, and replay from one place: the Agent Inbox and Run Dashboard put approvals from desktop, daemon, and remote controller on one screen with a per-run event timeline. A chat whose answer runs in the background service also asks for its approval above the message box, and either answer counts for both.
- Export a Run Capsule — a redacted, replayable record of a run — and replay it by class.
- Track token usage and cost in **Settings → Usage**: per-request cost against rates you enter, daily and monthly budgets, and a `warn` or `pause` enforcement mode checked before every provider request. Rates are yours; the app never claims to read a provider invoice.
- See what the app keeps on this computer in **Settings → Storage**: models, engines, chats, undo history, agent working copies and the rest, largest first, with the free space on the disk. Each kind opens in the file manager or on the page that manages it. The undo history and working copies that agents left behind can be deleted there, after a confirmation that says what is lost.
- Get a Daily Brief aggregating real run, task, and read-only MCP state, and search everything with Universal Search, whose workspace filter is validated against the roots actually attached to this instance.
- Keep separate identities on one machine in **Settings → Profiles**: each profile is its own data root — sessions, run history, artifacts, packages and keychain items — plus its own quota (max concurrent runs, memory, run time) and its own share of the machine, enforced by the daemon at admission. A profile cannot read another's runs, artifacts or credentials, because they are different files and different keychain services rather than differently-filtered rows. Switching restarts the app, since everything currently open belongs to the profile it started under; the default profile keeps the existing layout, so upgrading moves nothing. Local isolation only — no account service, no sign-in, nothing leaves the device. From a terminal: `monkey profiles list|create|switch|limits|delete`, or `--profile <id>` to run one command as another identity.

## Developer integrations

- Run `monkey acp` as an ACP v1 stdio server. Little Monkey remains the approval authority and carries streaming, tool status, cancellation, diagnostics, artifacts, checkpoints, and diffs through the durable run protocol.
- Use the version 1.0.0 VS Code extension in `extensions/little-monkey-vscode` for active-file, selection, and Problems context, native diff review, explicit selection edits, and optional local Ollama FIM completion. Completion is off by default, requires an explicitly allowed model whose live metadata advertises `insert`, cancels stale document versions, and never falls back to cloud.
- Use the version 1.0.0 JetBrains plugin in `extensions/little-monkey-jetbrains` for IntelliJ IDEA, Android Studio, and compatible IDEs. It captures exact editor context and diagnostics, opens read-only diff previews, and cannot silently approve or apply mutations. Both packages are attached to desktop GitHub releases.
- Start an owned disposable Chromium session from **Settings → Browser Verification**. Navigate, inspect DOM and accessibility state, click, type, scroll, capture screenshots, and retain console and network evidence as durable artifacts, under exact-origin grants, DNS rechecks, quotas, cancellation, and explicit loopback approval.
- Create and recover Little Monkey-owned Git worktrees, inspect HEAD, staged, and unstaged diffs, stage selected paths, commit, push only declared owned branches, and archive or clean owned worktrees.
- Read GitHub issues, PRs, unresolved review threads, and checks through existing `gh` authentication; create and update owned draft PRs, run a local Ollama PR reviewer, publish one deduplicated review report, and queue a selected review comment as an isolated daemon patch task. Merge, force-push, branch deletion, and automatic thread resolution are not exposed.

## Background agents and remote handoff

- Install a current-user `monkey daemon` service explicitly, with bounded concurrency, queue size, retention, notifications, and an optional loopback webhook listener.
- Queue immutable recipe and workflow runs with idempotency keys, budgets, approval waits, pause and resume, attach and detach, cancellation, retry, crash recovery, orphan detection, owned worktrees, and a durable global kill switch.
- Configure persistent cron, filesystem, signed webhook, and GitHub triggers with replay protection and deduplication.
- Keep the computer from falling asleep while an agent works, or for as long as the app is open: **Settings → Tasks → Keep this computer awake**, off by default. Only sleep from inactivity is held off, so the display still turns off, and choosing Sleep or closing the lid works as before.
- Let a routed channel account answer with nobody at the machine. A reply to the conversation a message came from is pre-authorized by the reply grant frozen into the durable turn when the operator routed the account: the destination resolves from the durable event itself (`origin reply`), never from a tool argument, so a prompt-injected model has nowhere to redirect it. A named account, a different conversation on the same account, and any send carrying artifacts still prompt exactly as before.
- Reach an agent from your own mailbox: IMAP in, SMTP out, implicit TLS on both legs with no cleartext configuration available — ports 143 and 25 are refused at construction rather than downgraded. A self-hosted server behind your own certificate authority is reached by naming a PEM file of extra anchors in the account's `tls_ca_file`, which is added to the public web trust anchors and never replaces them; there is no setting that skips verification, and a file that cannot be used refuses the account rather than falling back. A reply carries `In-Reply-To` and `References` so it lands in the same thread, and attachments move in both directions under the account's own size cap — an inbound file is offered only while the poll that carried it is still the current one, so a restart loses the bytes, and the message and its attachment listing still arrive. One conversation per correspondent address, so a reply goes to the sender alone and never to everyone on a thread; automated mail — autoresponders, bounces and mailing-list posts — is refused before it can become a turn at all; and the mailbox is polled about every thirty seconds rather than held open with IDLE.
- Reach an agent from your own Home Assistant instance. The daemon subscribes to one event type over the WebSocket API with a long-lived token from the keychain, and answers through the one notify service the account names. The server URL must be a bare `https` origin unless it is loopback, because the token rides every request. No files, and no per-recipient addressing — a Home Assistant notify service has neither.
- Open a chat page the resident daemon serves on its own TLS listener, beside the remote controller's own assets and outside the signed device plane. The daemon mints each browser a visitor identifier that is self-verifying, so an invented one is refused rather than opening a conversation, and a first-time visitor is answered with a pairing code to give you — exactly like a stranger on any other provider, up to the account's pending-pairing limit. The page answers loopback peers only, whatever the listener is bound to, until you turn the account's `public` flag on — so widening that listener for the signed device plane does not widen these unauthenticated routes by side effect. It is served under the same certificate as the controller shell. No attachments in either direction, and a visitor reads only their own conversation.
- Store channel, carrier, tunnel, and provider credentials through the bundled CLI, so the keychain entry is created by the same executable the resident daemon reads it from — on macOS that is the difference between a background service that works and one parked forever behind a keychain confirmation nobody is present to answer. Secrets travel over stdin and are never visible in a process listing.
- Pair a user-owned remote runner over direct, Tailscale, or SSH-forwarded HTTPS with pinned TLS, mutually scoped credentials, rotation and revocation, replay protection, and audit history. A controller may view events, inspect bounded artifacts, approve digest-bound requests, cancel runs, or engage the kill switch only when its invitation grants that exact action. Inference, tools, workspaces, and provider keys stay on the runner; Little Monkey operates no relay.
- Grant a paired controller a scoped Control Desktop action — real mouse and keyboard input on macOS, Windows, and Linux: X11 directly, Wayland through the compositor's own xdg-desktop-portal RemoteDesktop consent, never a compositor bypass; a desktop without those portals fails closed. Every action is gated by local consent, per-action by default or batch only when the remote request and local operator agree. A cross-process session lock prevents the app and daemon from driving input at once, periodic screenshots are recorded to the run ledger, and revoking a device or engaging the kill switch force-stops a live session.
- Use model-facing Computer Use for native applications through an explicit, expiring application/window grant: semantic accessibility inspection first, bounded screenshots and coordinates, frontmost/stale-target revalidation, per-action approval, sensitive-target refusal, redacted audit records, verification-aware outcomes, and a persistent pause/stop/emergency indicator. If the system refuses the key for the emergency stop, that indicator and the page where control is granted say so and name the button that does the same. Browser work routes to the existing DOM/browser worker; terminal work routes to `run_shell`. See [Computer Use](computer-use.md) and the [E2E matrix](computer-use-e2e.md).

## Desktop companion and mobile

- Ask something from any other app: a configurable global shortcut opens a small always-on-top companion window, Enter sends what you typed to a new chat, and Escape returns to what you were doing. A screenshot can go along, and **Use in current chat** puts the text into the open chat without sending it. If another program already has the shortcut, the settings say so, as they do for dictation and the command palette. Where the app cannot register the shortcut itself, bind a key to `little-monkey --companion` in the system settings; it opens the companion of the running app, or starts the app.
- Dictate into any other app, if you turn it on under **Settings → Desktop companion**. Press the key combination (Alt+Shift+D by default), speak, and press it again, or hold it while you speak. A small window shows that the microphone is on, and the text is typed where your cursor was, on one line, so that it never sends a message by itself. It is recognized with the transcription settings on the same page, which use the built-in Whisper unless you choose otherwise. Neither the recording nor the text is kept. If the text cannot be typed, the window shows it to be copied.
- Keep an unsent message, with its attachments, in the chat it was written in while you look at other chats. A chat that has nothing but such a draft is listed with its first line. Drafts are kept until the app closes.
- Reach the app from an icon in the system tray, or in the menu bar on macOS: its menu opens the window or the companion, and quits. **Settings → Desktop companion** can hide the icon, or keep the app running after its window is closed, so that chats, scheduled tasks and the companion shortcut go on.
- Share context with the companion only on purpose. Context capture is explicit and visibly granted — pasted text, an approved file, or a selected screen area — and emergency stop revokes active capture and cancels owned media jobs.
- Transcribe audio files, push-to-talk clips, or meeting recordings through the built-in local Whisper engine by default, or an explicit provider. Timed speaker segments are retained when the backend supplies diarization, and meeting text is prepared for user-reviewed notes, decisions, questions, and action items. Raw audio is retained only on request.
- Transcribe locally with zero configuration. The Whisper engine is compiled into the application and the pinned multilingual `base` model ships inside it, so a first run transcribes offline — no binary, model download, or path setup. Talk, companion transcription, phone calls, and paired-device voice all use the same engine. See [Built-in local Whisper](zero-config-local-whisper.md).
- Choose the speech model in **Settings → Talk**: five tiers from the bundled `base` (60 MB, fastest) to `large-v3` (1.1 GB, most accurate), each pinned by upstream commit, exact size, and SHA-256, downloaded when chosen rather than stalling the first thing said afterwards. Name the spoken language instead of relying on detection — the list is read from whisper.cpp's own table — and Talk primes the recognizer with the bounded tail of the on-screen conversation (local backend only), so a name already in the chat comes back spelled rather than guessed at phonetically.
- Read text aloud with system TTS, cancellable through the same path.
- Hold a spoken conversation in **Talk**. The default **Classic pipeline** remains the existing push-to-talk/continuous path: local VAD, configured STT, an ordinary durable agent turn, then configured TTS. The opt-in **Realtime WebRTC** engine opens one direct OpenAI audio session while keeping the saved chat transcript and Little Monkey tool/permission boundary authoritative. The modes are explicit and never silently fall back to one another. A second realtime provider, `loopback`, is selectable for acceptance runs only — a local test peer that makes no network call and answers nothing — and OpenAI stays the default. See [Desktop realtime voice](realtime-voice.md).
- Choose the microphone and speaker for either engine. Classic pipeline exposes transcription, speech, local VAD, wake phrase, and per-turn pipeline latency. Realtime separately exposes provider status, model, voice, semantic VAD/manual turns, and its own bounded connection/first-audio/end-to-end/interruption/reconnect metrics. Metrics contain no audio, transcript, secret, or tool payload.
- Put the microphone and the speaker in different places. One Talk conversation routes its input and its output endpoints independently — a local device or a paired phone for either, and not necessarily the same phone — without becoming a second chat, model context, permission boundary or pairing identity. The route is conversation-scoped and carries a generation, so moving an endpoint mid-conversation retires the previous one before the new one becomes current instead of letting stale audio arrive late. Input requires effective `voice_stream`, output requires effective `audio_playback`, and both engines can be routed: Pipeline runs host STT and TTS around the ordinary durable turn, while Realtime relays paired audio as 24 kHz PCM16 through a loopback bridge to the desktop session that holds the provider connection — never through Whisper. See [Voice Everywhere](voice-everywhere.md).
- Use native OS composer dictation from the desktop companion when available, with an explicit locale and optional on-device-only requirement; the dictation bridge reports capability and permission failures instead of silently falling back.
- Opt in to a real **wake word**, off by default: AudioWorklet PCM is resampled
  and streamed through bounded memory to a bundled native sherpa-onnx keyword
  spotter. While armed, Whisper does not run, no turn is created, and passive
  audio has no network or persistence path. The post-keyword command reuses the
  microphone and follows ordinary Talk/VAD, local Whisper, durable turn, and
  speech output. Always Listening is a separate confirmed setting and is
  refused unless both wake processing and command transcription are local —
  and switching it off closes the microphone it opened, from whichever surface
  it is switched off on, without a second click. See
  [Local wake-word detection](local-wake-word.md).
- Talk's desktop transcription publishes no audio artifact. Passive wake PCM
  is never transcribed or retained; post-wake command bytes live only for the
  transcription call. Paired-phone Talk has its separate bounded retry store
  and foreground socket contract.
- Configure user-owned ComfyUI or OpenAI-compatible image endpoints for remote generation and editing, retaining prompt, negative prompt, model, seed, dimensions, steps, CFG, source and output hashes, progress, cancellation, and metadata, with a gallery action that inserts an owned artifact into chat through the normal review path. This is the remote-endpoint path; Studio is the local-weights one.
- Install the phone app on Android from [its latest release](https://github.com/AA-Box/little-monkey-mobile/releases/latest). There is no download for iPhone and iPad, and the app is not in the App Store yet.
- Pair the iOS and Android app ([little-monkey-mobile](https://github.com/AA-Box/little-monkey-mobile), React Native and Expo) to a desktop or homelab node with a short code, scanned from the screen or pasted, or with the whole invitation. The code holds the address of the node, a token that works once, the expiry and the SHA-256 of the node's certificate. The app takes the certificate from the connection and ends it, before the token is sent, when the digest is another one. Requests are sequence-numbered and signed. A build without the native part that checks this, such as Expo Go, connects only with a visibly enabled trusted-LAN development override.
- Browse runs, event timelines, pending approvals, and verified artifacts from the phone; approve an exact operation digest, cancel a run, or engage the kill switch, each only when the pairing grant contains that capability. Chat sessions, saved-workflow launch, capture upload, and device self-revocation run over the node's versioned `/v1/remote/mobile/*` extension, with chat turns executing through an operator-authored `mobile-chat` recipe so the node stays authoritative for models, prompts, and permission mode.
- Talk from the paired phone over a dedicated authenticated WebSocket on the same TLS and pairing as every other route, gated on `voice_stream`. The handshake spends a one-use, thirty-second ticket minted by an ordinary signed request; frames are versioned, sequence-checked and bound to a per-socket generation. Detection runs on the phone, so only complete utterances are uploaded. Foreground only — a backgrounded page ends the conversation rather than claiming a background microphone.
- Read without the node: the last lists of runs, chats, approvals and workflows, and every timeline and artifact that was opened on the phone. Each such view says that it is a saved copy and from when. The copies take at most 32 MiB, leave out what looks like a credential, are checked again when they are read, and are deleted when the phone is unpaired.
- Queue chat, workflow, text, image, file, and foreground voice captures while offline. When the node is back, the queue waits until you send it. Approvals, cancellations and the kill switch are never queued. File payloads are bounded, base64-encoded, and SHA-256 verified on both sides before storage.

## Desktop slash commands

The composer autocompletes built-ins, saved prompt and persona commands, native skills, and installed package skills.

| Command | Action |
| --- | --- |
| `/status` | Show the active runtime, workspace, and connections. |
| `/tools` | List tools available to the next model turn. |
| `/skills` | List enabled skills and invocation names. |
| `/plugins` | List installed declarative plugins and health. |
| `/model [provider:model-or-name]` | Show or switch the model of this chat. |
| `/model default` | Let this chat follow the app's model again. |
| `/new` | Start a new chat without contacting a model. |
| `/clear` | Empty this chat and keep its folder and settings. Can be undone for a few seconds. |
| `/compact` | Compact older completed turns. |
| `/stop` | Cancel the active turn. |
| `/usage` | Show reported token usage for the chat. |
| `/btw question` | Ask a side question that never joins the conversation. |
| `/init` | Have the agent write or improve this project's `MONKEY.md`. |
| `/pm-plan goal` | Draft a product plan from the composer. |
| `/learn command \| instructions` | Create a quarantined skill proposal for review. |
| `/<installed-skill> [request]` | Freeze and apply an installed skill to this turn; up to five may be stacked. |

Built-ins run locally and deterministically. Unknown leading `/text` stays ordinary input, so paths are not consumed as commands.
