# Roadmap

Future product work only.

**This file must not accumulate "Done" items.** When something ships, it moves
to [README.md](README.md) as a plain description of what the app does — with
its real limits stated there rather than a checkmark here. If you are looking
for what Little Monkey already does, the README is the answer; everything
below is explicitly *not built yet*.

Each entry states the acceptance boundary that would let it move to the
README. "Partially built" entries name the shipped part honestly, because a
half-built feature that the README already describes is still roadmap work
for the remainder — not a done item.

The kernel-level plan that used to sit beside this file — process model,
enforced isolation, scheduling, and a versioned platform contract — is built.
What shipped is described in [README.md](README.md), and where a claim stops is
[docs/limitations.md](docs/limitations.md).

---

## 1. Policy-driven model routing *(partially built)*

**Shipped:** named routing policies authored in **Settings → Automation →
Dispatch policies**, evaluated top to bottom (the list order *is* the
precedence), each scoped by task class and constrained by a cost-rate ceiling,
a measured-latency target, data sensitivity, a tool requirement, and an ordered
list of preferred models. A matched policy also supplies the turn's failover
order, replacing the fixed provider sequence. Which policy chose a turn's
target and why appears as a transcript note and in the panel, alongside every
rejected model and the reason it lost. Policies only ever select among models
already configured, and routing runs before the Privacy Firewall, which still
overrides it.

Subagents are routed too, as two task classes of their own: `explore` reads and
reports, `code` changes files. A model pinned by hand for a subagent still wins.
Every decision is recorded in the durable run ledger, so "why this target"
survives a restart.

**Settled:** local-only policies are served by Ollama, not by the managed
llama.cpp, which no automatic switch starts unattended (K9 in
[docs/agent-os-roadmap.md](docs/agent-os-roadmap.md)).

## 2. Real benchmarking *(built)*

**Acceptance:** a benchmark run produces measured tokens/sec, time-to-first
token, and peak memory for a specific model + runtime + quantization on
*this* machine, with variance across repeated runs reported and the hardware
snapshot attached. No number is displayed that was not measured on the
machine displaying it.

**Shipped — Runtime Hub → Benchmark.** Every duration comes from a monotonic
`Instant` around a real streamed generation on this machine; token counts come
from the runtime's own completion usage; peak memory comes from sampling the
runtime process. Variance is the sample standard deviation across repeats, and it
is *absent* rather than `0.0` for a single repeat. The first repeat is discarded as
warm-up so that loading the weights is not reported as prefill.

The last clause is enforced in the type system rather than by convention: an
unmeasurable field carries the reason it is unmeasurable and has no numeric
branch to render, so a gap cannot be printed as a zero. There is deliberately no
chart — a zero-height bar cannot say "unknown" rather than "zero".

**One honest gap:** no runtime here reports a quantization *scheme* for a loaded
model (a GGUF's `general.quantization_version` is a format version, not `Q4_K_M`),
so a run identifies its model and runtime and says plainly that it cannot identify
the quantization.

**Remaining:** `runtimeEdgeProfiles.ts` still returns hardcoded prose profiles
whose own text defers to this benchmark; replacing that prose with measurements is
a separate change.

## 3. Prompt and workflow version control *(built)*

**Shipped:** personas, snippets, skills, workflow definitions, rules files, MCP
servers, and what the app learned about a project keep an append-only local
revision history (`config-revisions/` in the app data directory). **Settings → Prompts** gives every entry a History button and the
workflow editor gives every saved workflow one: list revisions, select any two
— including two on different branches — to diff, restore an older snapshot
back into the editor, and fork a named branch to keep a variant instead of
overwriting it. A save that would clobber another window's (or the CLI's) is
refused and surfaced with a choice — take theirs, or knowingly overwrite —
rather than silently winning.

Rules files, MCP servers and Memory Studio have the same History button. A
forgotten memory can be brought back from there until its history is cleared.
**Settings → Change history** and `monkey revisions` list every change across
all of them, newest first, and show together what one save touched.

## 4. Cost attribution and budget enforcement *(built)*

**Shipped:** per-request cost recording against user-entered rates, daily and
monthly budgets with a warn/pause enforcement mode, and a live budget check
before every provider request (**Settings → Usage**).

Every recorded call is attributed to the workspace that was open when it went
out and to the project folder its conversation belongs to — two different
things once a chat outlives the folder it was started in — and can be broken
down by either, or by session or model. Anything recorded without one is
counted under *Unattributed* rather than charged to a folder it may not belong
to. The workspace key is the same one the K6 process ledger stamps on
processes, so a workspace's measured wall/CPU/GPU time is shown beside its
token bill; an unmeasured field renders as its reason, never as a zero.

Budget warnings are multi-tier (default 50/80/95%), and the highest tier
crossed is reported rather than the first.

Provider billing is handled honestly rather than pretended away: every figure
the app computes is labelled an estimate from user-entered rates, calls with no
configured rate stay visibly unpriced, and a month's actual invoice total can be
entered per provider to show the drift against the estimate. Recording a bill
never rewrites the per-call estimates — a monthly total cannot be honestly split
back across the calls that produced it — and the app never reads an invoice.

## 5. Mobile companion — remaining gaps *(partially built)*

**Shipped:** a real React Native/Expo app
([little-monkey-mobile](https://github.com/AA-Box/little-monkey-mobile))
with pinned-TLS pairing by a short code to scan or paste (the certificate comes
over the connection and must have the fingerprint in the code), run, event,
approval and artifact browsing, and a node-side `/v1/remote/mobile/*` extension serving chat
sessions and messages, saved-workflow launch, capture upload, and device
self-revocation — each behind its own explicit pairing capability, so a
runner-only pairing can never reach them. Recently viewed runs, timelines,
chats and artifacts stay readable without the node, labelled with their age;
queued work waits for a tap when the node is back. The signed Android app is
[a download](https://github.com/AA-Box/little-monkey-mobile/releases/latest).

**Remaining:**

- **Push delivery.** Requires an operator-selected push provider and a
  node-side notification bridge. Local foreground notifications work today.
- **Store release.** Physical-device pairing, background notification
  behavior, per-OS pinned transport, and store submission remain release gates
  needing real devices and publisher credentials.

## 6. Fine-tuning, adapters, and distillation *(training built, distillation not)*

**Acceptance:** a local LoRA/QLoRA run against an installed base model with
dataset provenance, reproducible hyperparameters, a resource preflight that
refuses to start a run this machine cannot finish, and an adapter that then
loads through the normal runtime contract.

**Shipped — Runtime Hub → Training.** It trains an installed model on files and
on the chats a person ticks. On Macs with Apple Silicon, `mlx_lm` out of the
signed MLX runtime trains MLX models. On Windows and Linux with a 64-bit Intel or
AMD processor, a program of this app on top of PyTorch trains GGUF models, and
`llama.cpp` loads the adapter. The check before the start marks every number as
measured or estimated. A run records the digests of its data, model and adapter,
all settings, the seed and the versions, and can be repeated from that record. An
adapter is switched on and off for its model.

**Remaining:**

- A run through the window on a person's own computer, with a model of several
  gigabytes. Only very small runs on hosted computers have been made.
- A run on a real NVIDIA card. The checks have no computer with one. AMD and
  Intel cards are not used at all.
- Intel Macs, and Windows and Linux on ARM. There is no trainer for them.
- Distillation. Nothing of it exists.

## 7. Multi-GPU orchestration *(built, not yet tried on two real cards)*

**Shipped:** **Settings → Local models → Graphics cards** lists the cards the
engine itself reports, with their memory, and lets one or several be chosen. A
model is then spread over them, by free memory or by shares set by hand. Both
ways of starting a model use the choice, the planner and the background
service's reservations calculate with the same cards and shares, and a chosen
card that is gone stops the start with its name instead of a memory error. For
x86_64 Linux and Windows the app ships a second build of its llama.cpp release
for this (Vulkan: NVIDIA, AMD and Intel); without a choice the standard engine
runs on the processor as before.

**Remaining:** a run on a machine with two real cards. Splitting by rows or
tensors instead of layers, the embeddings server, and Linux on ARM are left
out. Ollama and MLX place models themselves and offer nothing to choose a card
with.

## 8. Updater and release hardening

**Today:** the in-app updater ships on all three desktop platforms — background
checks, a staged bundle, a relaunch card, and Windows deferring its installer to
the click so an update cannot kill a turn mid-flight — and release publishing is now an explicitly approved manual workflow, not an automatic push to `main`. Settings → Updates & integrity
adds the manual half: a check-now control, the last check and its failure if it
failed, and a per-platform rollback that snapshots the install before an update
replaces it and restores it with a detached script. A Linux install that is not
an AppImage is told so instead of silently never updating. A startup
self-integrity check verifies the app's own signature and every managed runtime
file against its trusted manifest before anything native is executed, and a
mismatch refuses to launch rather than warning. CI runs dependency review, a
Rust and npm advisory audit, and publishes a CycloneDX SBOM, which is also
attached to every release. What is missing: signing beyond macOS (Windows needs
a code-signing certificate; Linux has no OS-level signature to produce), and a
release penetration test. Accessibility is audited in CI over every screen in a
real browser, and [docs/accessibility.md](docs/accessibility.md) says what that
does not cover. All ten non-English languages have their own text for every
key, and a build with one missing fails, as does one with a text written straight
into a component. The notes in a run's record stay English there and are shown in
the chosen language. Still open: error details, and everything the native core and
the command line report are in English everywhere; and no native speaker has read
the translations through yet.

Every release is also installed the way a user does it before it is published, with
apt, the Windows setup and the macOS disk image: over the previous release, started
from the start menu, and uninstalled again, with the user's data still there. The
MSI, the RPM and the AppImage are not part of that.

Every release is [attacked from outside](docs/security.md#attacks-before-every-release)
before it is published, with the program from its installers. Before the fixes, 5
of the 37 attacks got through, among them: a stranger could end the background
service by holding connections open and crash a connection with half a character,
and a web page could use the API server when no token was required. That is a repeated test and
not the penetration test that is still missing.

**Acceptance:** signed, verifiable in-app updates with rollback on every
supported platform; signed/notarized installers per platform; clean-machine
install and upgrade tests; locale completion; automated dependency review and
SBOM in CI; an accessibility audit in CI; and a release penetration test.

## 9. Tech debt with a real cost

These are not features, but they change what shipping the above costs.

- **Two HTTP request adapters remain.** `server.rs` (legacy protocol surface)
  and `m3_http_server.rs` (M3 compatibility surface) still carry transport
  logic. `unified_http_server.rs` already owns the endpoint lifecycle,
  endpoint plan, and shared admission, while `http_route_registry.rs` and
  `http_policy.rs` supply shared classification/policy machinery. Preserve
  existing APIs; migrate duplicated route/auth/body policies by contract tests,
  then remove obsolete transport branches incrementally. See
  [HTTP migration plan](docs/http-server-migration.md).

The second entry that used to sit here — two live knowledge-index systems —
is resolved: the v1 `chunks.jsonl`/`vectors.bin` index is deleted and every
stack retrieves through its Knowledge 2.0 generation.

---

## Non-goals

Stated so they are not mistaken for missing work:

- **No hosted Little Monkey service** — no relay, account service, hosted GPU,
  or RBAC/SSO plane. Remote access is user-owned infrastructure only.
- **No Gmail/Outlook inbox integration.** Inbox triage covers Slack, Jira, and
  GitHub read-only.
- **Browser verification stays disposable** — no persistent authenticated
  profiles, file transfer, clipboard, or extensions. Pages that need a sign-in
  are for the browser panel and the user's own Chrome.
