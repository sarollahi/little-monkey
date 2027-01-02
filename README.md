<div align="center">

<img width="96" height="98" alt="Little Monkey logo" src="https://github.com/user-attachments/assets/84651d01-f18b-4c49-b203-8d1b7e8f16b6" />

# Little Monkey

**Local AI coding agents with inspectable permissions, durable work and reviewable changes.**

Give an agent a real repository task, control what tools it can use, and inspect the tests and diff before accepting a result. Use a model on your machine or a provider you configure.

[![Release](https://github.com/sarollahi/little-monkey/actions/workflows/release.yml/badge.svg?branch=main)](https://github.com/sarollahi/little-monkey/actions/workflows/release.yml)
[![Latest release](https://img.shields.io/github/v/release/sarollahi/little-monkey?label=stable)](https://github.com/sarollahi/little-monkey/releases/latest)
[![MIT](https://img.shields.io/badge/license-MIT-6f4e37)](LICENSE)
[![macOS, Windows, Linux](https://img.shields.io/badge/macOS%20%C2%B7%20Windows%20%C2%B7%20Linux-6f4e37)](docs/setup.md)

### [Download the latest stable release](https://github.com/sarollahi/little-monkey/releases/latest) · [Try a real coding task](docs/first-run.md) · [Check limitations](docs/limitations.md)

[Quick start](#quick-start) · [Features](docs/features.md) · [Security](docs/security.md) · [Contribute](CONTRIBUTING.md) · [Roadmap](ROADMAP.md)

</div>

> **Release vs. development:** You are reading the `develop` branch. Its feature and limitation docs describe the **development tree**, which can contain changes not included in the latest published installer. Before relying on a capability in an installed version, check the [latest release notes](https://github.com/sarollahi/little-monkey/releases/latest) and select that release's tag in GitHub to read its matching documentation. `main` is the release branch; `develop` is not a release promise.

## Watch the workflow, then try it

**A small, verifiable coding task:** The [first-run example](examples/first-run/) contains a real bug and a failing Node.js test. You can reproduce the failure yourself, ask Little Monkey to fix it, and independently rerun the same test. No simulated terminal output or claimed success rate is involved.

```text
Open a workspace with a failing test
              ↓
Give an agent the task and choose its model
              ↓
Review requested file / command permissions
              ↓
Inspect the edits, test evidence and Git diff
              ↓
Independently rerun the test before accepting changes
```

**[Follow the reproducible first-run walkthrough →](docs/first-run.md)**

There is not yet a checked-in recording of a real desktop run. The [recording protocol](docs/adoption.md#publish-a-real-demo-not-a-mockup) explains what must be captured before a video or screenshot can honestly be shown here. The reproducible [baseline and verification recorder](docs/first-run.md#4-capture-independently-verified-acceptance-evidence) stores actual Node output, a scoped Git diff and an explicit list of unverified steps. **A passing fixture is not proof of model or platform readiness.**

## Why use Little Monkey for repository work?

| What you need | How Little Monkey approaches it |
| :-- | :-- |
| **Local or BYOK models** | Use the managed `llama.cpp` runtime on the processor or spread over the graphics cards you choose, Ollama, MLX on supported Apple Silicon, or a configured provider. Model quality and tool support depend on the actual model. |
| **Inspectable execution** | File edits, commands and tool calls are subject to explicit permissions and workspace boundaries; see [Security](docs/security.md). |
| **Work that survives closing a window** | Daemon-backed tasks can preserve state and resume under the documented recovery rules. A chat turn that a crash cut off goes on by itself when no step can be half done, and otherwise names the step and asks you; see [Durable session recovery](docs/durable-session-recovery.md). |
| **Review rather than blind trust** | See file changes, tool activity and verification evidence. Tests should be independently rerun before relying on a result. |

Little Monkey is also an extensible local agent platform with voice, Studio, knowledge, workflows, swarms and IDE clients. Those are documented in the [full feature inventory](docs/features.md); this introduction focuses on the coding workflow instead of treating every feature as the main product.

## How it fits together

```mermaid
flowchart LR
    subgraph S["Surfaces"]
        D["Desktop app"]
        C["monkey CLI"]
        B["Background daemon"]
        R["Remote and mobile"]
    end

    subgraph K["Shared contracts"]
        P["Permission gate"]
        L["Run ledger and process table"]
        E["Per-run egress policy"]
        W["Workspace boundary"]
    end

    subgraph X["Execution"]
        M["llama.cpp · Ollama · MLX"]
        G["sd-server · llama-tts"]
        V["Cloud / BYOK providers"]
    end

    S --> K --> X
```

Nothing reaches a runtime without passing the middle row. That is the whole design: a tool call, a scheduled recipe and a request from a paired phone are the same kind of thing by the time they arrive.

## Release acceptance status

The [security release register](docs/security-release-blockers-2026-11-15.md) records how every open RustSec vulnerability was remediated (none waived or ignored); `cargo audit` must stay clean on the exact release commit. A successful installer smoke test does not substitute for that audit. The [release-readiness audit](docs/release-readiness-2026-11-15.md) and
[physical acceptance procedure](docs/release-acceptance.md) identify which
checks must pass before the next release. Candidate package checks and an
opt-in real-model/daemon first-run harness are available, but neither proves
all operating systems and hardware configurations. Publication now requires
an explicit manual run and acceptance sign-off rather than a push to `main`. Development docs are not a claim
that the latest stable installer passed those checks. Startup/first-token/
memory/task/cancellation numbers are shown **only** when recorded by an
actual execution on identified hardware.

## Install

Take the installer for your platform from the [**latest release**](https://github.com/sarollahi/little-monkey/releases/latest):

| macOS | Windows | Linux |
| :-- | :-- | :-- |
| `.dmg` — Apple Silicon | `.exe`, `.msi` — x64, arm64 | `.AppImage`, `.deb`, `.rpm` — x86_64, aarch64 |

Release bundles are designed to ship a pinned, checksum-verified `llama.cpp` runtime and install the `monkey` command on first launch without elevation. v1.12.0 publishes updater signatures, Linux detached signatures, a public key and a CycloneDX SBOM. The signing/trust policy differs by platform; **a digest or generated signature asset alone does not prove OS-level code-signing or a successful physical installation**. Validate the exact downloaded asset using its release metadata and the instructions in [Setup](docs/setup.md). Optional runtimes are listed in **[Setup](docs/setup.md)**.

On a Mac, Little Monkey needs Apple Silicon. Intel Macs are no longer supported; 1.13.0 is the last version that runs on them.

Release assets also include the versioned IDE clients: `little-monkey-vscode-1.0.0.vsix` for VS Code and `little-monkey-jetbrains-1.0.0.zip` for JetBrains IDEs. Install them from the release page; marketplace publishing is not automatic.

The browser extension is there too, as `little-monkey-chrome-<version>.zip`, for Google Chrome, Chromium, Brave, Microsoft Edge, Vivaldi and Opera, and for Arc on macOS, and as `little-monkey-firefox-<version>.zip` for Firefox, which keeps only the one from [Mozilla's store](https://addons.mozilla.org/firefox/addon/browser@little-monkey/). Safari has its extension from the Mac app. The app brings the same files along, so **Settings → Browser extension** is the shorter way; see [Setup](docs/setup.md#browser-extension-releases).

The phone app is a download of its own. On an Android phone, open [its latest release](https://github.com/AA-Box/little-monkey-mobile/releases/latest), download the `.apk` and open it; Android asks once whether your browser may install apps. There is no download for iPhone and iPad: Apple does not allow installing an app from a file, and the app is not in the App Store yet. The phone app works together with Little Monkey on a computer; see [how to connect the two](https://github.com/AA-Box/little-monkey-mobile#first-connection).

Building from source instead: [Development](#development).

## Quick start

<details open>
<summary><b>From the terminal</b></summary>

```sh
monkey llama3.2 "Summarize this project"   # chat, model first
monkey pull llama3.2:3b                    # app-owned runtime, no Ollama needed
monkey run hf.co/Qwen/Qwen2.5-Coder-0.5B-Instruct-GGUF:Q4_K_M
```

`monkey run` resolves immutable metadata, verifies the model's SHA-256, reads the checksum-bound GGUF's own chat template before advertising tool support, and starts a loopback-only runtime for that session.

</details>

<details>
<summary><b>From the desktop app</b></summary>

Pick a model straight from the composer's searchable picker — it also adds new local, Ollama, and provider models inline — or in **Settings → Local Models**, **Settings → Ollama**, or **Settings → AI Providers**, then chat. In the composer, `@` references workspace paths, `/` invokes skills, `/btw` asks a side question that never rejoins the conversation, and the send button becomes **Talk** while there is nothing to send.

</details>

<details>
<summary><b>As an API server</b></summary>

```sh
monkey api-serve --port 8080
```

Serves the OpenAI-compatible routes, the Anthropic Messages subset, and native-Ollama `GET /api/tags` and `POST /api/chat` under one authentication, pairing, rate-limit and CORS policy. Loopback is the default; anything else demands an exact interface, TLS identity and allowlist. Web pages always need a token, even with **Require a bearer token** switched off ([why, and which names count as this computer](docs/security.md#who-may-ask-the-servers-for-anything)).

</details>

<details>
<summary><b>Beyond coding: more Little Monkey capabilities</b></summary>

### Additional capabilities

| | |
| :-- | :-- |
| **Chat &amp; collaboration** | Give each chat its own model and run several at once, queue the next message while the agent works, answer its questions with a click, start a chat in its own Git worktree, and use a group of chats as a project with its own instructions, folder and knowledge. `/init` has the agent write the instructions of the project you work in. Compare one frozen prompt across up to four targets, run Crew chats with a coordinator and parallel members, fork sessions, split-pane, search everything, step through a review's findings one by one, pick an answer style, set up models from the searchable picker itself, and work in a folder on another computer over SSH or in WSL |
| **Long tasks** | Up to 500 rounds of tool calls in a turn, summaries that keep a long turn inside the context window, a breakdown of what fills that window, and chat turns that go on after a crash when no step can be half done |
| **Artifacts** | Pages, React components, documents, tables, diagrams and long code open beside the chat, in a frame without network; one library lists everything your chats made |
| **Voice** | Two Talk engines: a private classic pipeline with bundled local Whisper, local wake word and arbitrary local/cloud models, plus native WebRTC Realtime voice. Route microphone and speaker independently between the desktop and paired devices, with barge-in, the same conversation, tools and permission boundary. Dictate into any other app with one key, if you turn it on |
| **Workspace** | Code review over real git porcelain, with your comments on diff lines and a model's findings next to them; acceptance-criteria mapping whose citations are checked against the diff; a file editor with previews of PDF and Office files; a list of the project's tests that runs them and goes to the line that failed; a real PTY terminal; a tabbed browser pane; dev servers that you name once and that keep running after the answer, with a check of the page when an answer changed files; panels you can rearrange and open in windows of their own; and an iOS Simulator panel on a Mac with Xcode |
| **Pull requests** | Create one from the chat, see its checks, review and comments above the message box, hand failed checks, conflicts or comments to the agent, and merge it, or let GitHub merge it when it is ready |
| **Agent tools** | File, shell, memory, web, knowledge, MCP, subagent, plan and verification tools; the project's tests, with what each failure expected and got; short sandboxed programs that use those tools on many files at once, in a chat and in its subagents; subagents that wait for the builds they started before they report; real Word, Excel, PowerPoint and PDF files; your connected work accounts; the page it is building, and other websites you allow, in the browser pane; your own browser, through an extension, with a chat beside the page, file upload, and pictures, mouse and keyboard if you turn them on; what the app itself is running, and why a run waits or failed, which your own schedules can look up too; and your older chats, if you allow it — every one behind the permission gate, with checkpoints you can rewind |
| **Knowledge 2.0** | Ingest files, sites, chats, WebDAV and connected accounts; hybrid lexical and vector retrieval with reranking; inspect the whole pipeline end to end |
| **Memory &amp; history** | See, edit, merge and forget what the app learned about each project, and go back to an earlier state; one page lists every change to rules, memories, prompts, workflows and MCP servers |
| **Runtime hub** | Offload planning from a live hardware snapshot, versioned runtime components, a Driver Doctor that says what *executes*, MLX chat with safetensors repositories installed straight from a Hugging Face URL, image reading on models whose own files prove a vision tower, and LoRA training of an installed model from your files and the chats you pick, on Apple Silicon, Windows and Linux |
| **Studio** | Native MFLUX image generation on Apple Silicon, managed `sd-server` image/video, MLX video, gallery export and local speech, from weights on your own disk |
| **Skills &amp; workflows** | Digest-approved skills, signed packages, MCP Apps, and typed workflow DAGs with triggers, replay and human-approval nodes |
| **Standards** | Evidence-backed Standards Studio: deterministic discovery of the repository's own conventions, explicit approval, per-turn selection frozen into the run, executable checker gates, and drift tracking |
| **Extensions** | Sandboxed WASM extensions with a full `monkey extensions` developer loop, a signed static-registry marketplace with fail-closed updates, MCP servers from a single `.mcpb` file, and one unified Ecosystem catalog |
| **Runs &amp; limits** | Ten tracked process kinds, durable stop/suspend/resume from anywhere, and budgets that record *which* limit fired |
| **On your desktop** | A tray or menu bar icon, a shortcut that starts a chat from anywhere, notifications when a chat is done or needs you, a computer that stays awake while an agent works, a page that shows what the app keeps on disk, and a browser panel whose cookies, storage and history you can clear |
| **On your phone** | An [Android app](https://github.com/AA-Box/little-monkey-mobile/releases/latest) that pairs with your computer by a short code: chat, follow runs, answer approvals, start saved workflows and send notes, pictures, files and voice notes, each only if you gave the phone that right. The last chats and runs stay readable without the computer. The iPhone app is not in the App Store yet |
| **Languages** | English, German, French, Italian, Spanish (Spain and Latin America), Brazilian Portuguese, Indonesian, Japanese, Korean and Hindi; when something fails, the cause is named in your language and the original English text follows |

Every one of these has its boundary written down: **[full feature list](docs/features.md)** · **[what each stops short of](docs/limitations.md)**


</details>

## Voice architecture

```text
                         Talk
                          │
             ┌────────────┴────────────┐
             │                         │
      Classic Pipeline             Realtime
             │                         │
    local/cloud STT              WebRTC audio
             ↓                         ↓
       any selected LLM          realtime model
             ↓                         │
       local/cloud TTS                 │
             └────────────┬────────────┘
                          │
                      VoiceRoute
                    ↙             ↘
              local device     paired device
```

Classic Pipeline can stay completely local: local wake word → bundled Whisper → local model → local speech. Realtime uses native streaming audio for lower-latency conversation. Voice Everywhere independently routes the microphone and speaker between this computer and paired devices.

> **Where this stops.** Paired browser companions capture microphone audio only while the page is in the foreground. Remote **Always Listening** and wake-word detection are not available on a paired companion — wake detection has to run on the endpoint holding the microphone, and streaming continuous ambient audio off a device is not something this project does. Paired **Realtime** requires the desktop app to be open, because the WebRTC provider session lives in its webview. Full boundaries: **[Realtime voice](docs/realtime-voice.md)** · **[Voice Everywhere](docs/voice-everywhere.md)** · **[Limitations](docs/limitations.md)**.

## Security

Workspace paths are canonicalized and traversal and symlink escapes refused. Agent shells run kernel-confined — macOS Seatbelt, Linux Landlock + seccomp, Windows AppContainer + job object — writable only inside the selected workspace, with a scrubbed environment. The one exception is a saved dev server on Windows, which runs in another confinement, if you set it up in a Windows account of its own, and can use the network; the app asks before every start. Loopback is the default for every served surface, keys live in the OS keychain, and no remote server, model output, web page, package or archive can approve its own operation.

The audit trail is queryable, and each command exits non-zero on the condition that is the bug:

```sh
monkey security audit               # posture, without contacting a model
monkey security permission-gaps     # a mutating call with no decision behind it
monkey security subsystem-events    # the hash-chained cross-subsystem stream
monkey security egress-evidence     # allowed destinations beside refused ones
monkey security admission-trail     # the run behind each scheduling decision
```

Before a release is published, the program from its installers is [attacked from outside](docs/security.md#attacks-before-every-release) on Linux, Windows and macOS, and an attack that gets through stops the release. That is no replacement for a penetration test by people from outside, which is still missing.

Boundaries in full: **[docs/security.md](docs/security.md)**. Vulnerabilities go through a [private advisory](https://github.com/sarollahi/little-monkey/security/advisories/new), never a public issue — see [SECURITY.md](SECURITY.md).

## Documentation

| To do this | Read |
| :-- | :-- |
| See what the app does today | [Features](docs/features.md) |
| Drive it from a terminal | [CLI](docs/cli.md) |
| Run a bounded autonomous task with durable evidence | [Autonomous tasks](docs/autonomous-tasks.md) |
| Run work on local, Docker, paired-node, or SSH executors | [Execution targets](docs/execution-targets.md) |
| Build, test, or find the code | [Setup and development](docs/setup.md) |
| Understand the trust model | [Workspace and trust boundaries](docs/security.md) |
| Know where a claim stops | [Limitations](docs/limitations.md) |
| Use it with a screen reader or the keyboard | [Accessibility](docs/accessibility.md) |
| Adopt your repository's own conventions | [Standards Studio](docs/standards-studio.md) |
| Install executable extensions from a signed registry | [Extension marketplace](docs/extension-marketplace.md) |
| Build and publish an extension | [Extension development](docs/extension-development.md) |
| Speak to it with local transcription | [Zero-config local Whisper](docs/zero-config-local-whisper.md) |
| Arm a wake word that keeps passive audio on this machine | [Local wake-word detection](docs/local-wake-word.md) |
| Hold a low-latency spoken conversation over WebRTC | [Realtime voice](docs/realtime-voice.md) |
| Route a Talk microphone or speaker to another device | [Voice Everywhere](docs/voice-everywhere.md) |
| Connect remote MCP servers, work accounts and calendars over OAuth | [BYO OAuth clients](docs/byo-oauth-clients.md) |
| Use a paired phone's camera, mic or location | [Paired devices](docs/paired-devices.md) |
| Reach an agent by message, phone, device or peer | [Messaging, devices and phones](docs/messaging-devices-and-phones.md) |
| Check the conformance suite | [Conformance suite](docs/conformance-suite.md) |

## Development

Node.js, `pnpm`, Rust, Cargo and your platform's Tauri 2 prerequisites are required.

```sh
pnpm install
pnpm dev:app         # stage llama.cpp + the CLI sidecar, then run the app
pnpm dev             # Vite front end only
pnpm build           # TypeScript check and production front-end build
pnpm tauri build     # desktop bundle containing the managed runtime
pnpm test            # front-end suite
pnpm test:rust       # Rust suite, all targets
```

Extension tests, the opt-in checks that need real models or hardware, and the project layout are in **[Setup and development](docs/setup.md)**. Authors of sandboxed Component Model integrations should start with the **[extension developer loop](docs/extension-development.md)** (`monkey extensions init|dev|test|pack|sign|publish`), then **[Executable extensions](docs/executable-extensions.md)**, the **[marketplace and distribution model](docs/extension-marketplace.md)**, and the **[Rust SDK examples](extensions-sdk/README.md)**.

## Contributing

Bug reports, fixes and feature proposals are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) covers setup, the full check suite, what CI runs per platform, and the invariants a change must hold: honest capability claims, no fabricated runtime values, untrusted content that cannot approve its own operation, and unchanged permission and network boundaries.

Pull requests target `develop`; `main` is the release branch.

<div align="center">
<sub>MIT licensed · built for people who want the agent on their own machine</sub>
</div>
