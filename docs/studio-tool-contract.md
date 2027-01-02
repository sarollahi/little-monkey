# The Studio tool contract

Studio tools are the app's extension tier: face swap, detectors, segmenters,
background removal — operations that are not diffusion and will never arrive by
pinning a newer engine, because they are different programs.

A tool is **a separate executable, not a plugin**. The app spawns it, talks to
it over loopback, and can kill it. It is the same boundary VS Code draws around
its extension host and browsers draw around extensions, and it is drawn here for
three reasons that are not negotiable: this app is signed and notarized, it
holds keychain items, and it enforces an egress policy. Third-party code inside
that process defeats all three at once, and on macOS unsigned native code will
not load into a hardened runtime at all.

The consequence people ask about: you cannot install a script-style extension
here — the kind that ships as source a scripting runtime imports and executes
in-process. There is no interpreter in this binary to run such code, and the
generation pipeline it would hook is a compiled C++ process rather than objects
in that language. What you get instead is everything on this page — one-click
install of a verified tool, whose UI appears without an app release.

## Launch

```
<binary> --host 127.0.0.1 --port <port>
```

The port is reserved by the app and handed over on the command line. Bind
loopback only. Both stdout and stderr are drained by the app; the tail of them
is what a user sees when a launch fails, so log the reason a start failed.

The app also sets `LITTLE_MONKEY_STUDIO_TOOL_DATA_DIR` to a private,
per-tool directory under the active profile's app-data directory. Tools should
put virtual environments, downloaded Python packages, caches, and other
generated runtime state there. They must not write beside their executable or
inside the repository. `FACE_SWAP_VENV` is a face-swap-specific test/build
override, not the production path.

Up to three tools stay resident at once, and each is left running between runs so
a model is not reloaded per operation — alternating two tools (swap a face, then
upscale the result) is the normal way these get used. Past that the least
recently used one is stopped, so the tool being worked with is never the one
evicted. A tool is also stopped when it is removed from the library, on "Release
memory", and when the app quits.

## Stopping

The app ends a tool together with everything it started, so a tool may start
programs of its own.

- **Linux and macOS**: every process of the tool gets `SIGTERM`. What still runs
  after five seconds, or after two when the app quits, is ended with `SIGKILL`.
- **Windows**: all processes are ended at once, without notice.

The app also gives every start a temporary folder of its own, in `TMPDIR` or, on
Windows, in `TMP` and `TEMP`, and removes it when the tool has ended. A one-file
program, such as one that PyInstaller builds with `--onefile`, unpacks into that
folder. Anything that must survive belongs in `LITTLE_MONKEY_STUDIO_TOOL_DATA_DIR`.

That folder is in `~/.cache/com.littlemonkey.app` on Linux, because `/tmp` is often
a memory disk there that is too small for a large tool. On macOS and Windows it is
in the system's temporary folder. If a PyInstaller program cannot write what it
unpacks, Studio says that there is not enough space, and where.

If the app is killed, Windows ends its tools with it. On Linux and macOS they run
on until the app starts again, which ends them. Their temporary folders are
removed at that start on every system.

## `GET /tool/v1/manifest`

Answer once you are ready to serve runs — the app polls this until it succeeds
and treats the first success as "loaded". You have 300 seconds.

```json
{
  "schemaVersion": 1,
  "id": "face-swap",
  "name": "Face Swap",
  "description": "Replace a face in the target with the one in the source.",
  "licenseNotice": {
    "title": "Non-commercial use only",
    "message": "This tool's supplied model weights may not be used commercially.",
    "commercialUseAllowed": false,
    "url": "https://example.com/license"
  },
  "inputs": [
    { "key": "source", "label": "Source face", "kind": "image", "required": true },
    { "key": "target", "label": "Target image", "kind": "image", "required": true },
    { "key": "strength", "label": "Blend", "kind": "number",
      "min": 0, "max": 1, "step": 0.05, "default": 0.8 },
    { "key": "restorer", "label": "Face restorer", "kind": "choice",
      "options": [{ "value": "none", "label": "None" },
                  { "value": "gfpgan", "label": "GFPGAN" }] },
    { "key": "upscale", "label": "Upscale result", "kind": "toggle", "default": false }
  ]
}
```

`licenseNotice` is optional. When `commercialUseAllowed` is `false`, Studio
shows the title, message, and HTTPS license URL on the selected tool's page
before the user can run it. This is a prominent disclosure, not a legal
license or a substitute for checking each supplied model's terms.

**The manifest is your UI.** Studio draws a form from it and knows nothing else
about your tool — that indirection is the whole design, and it is why a new tool
is a download rather than a release of this app.

Input kinds: `image` (base64, no data-URL prefix), `text`, `number`, `toggle`,
`choice`. `min`/`max`/`step` apply to `number`; `options` is required on
`choice` and rejected on everything else. A `default` is type-checked against
its own kind and range.

Limits, all enforced before anything is rendered: 32 inputs, 4 of them images,
64 options per choice, 256 KiB of manifest.

## `POST /tool/v1/run`

```json
{ "inputs": { "source": "<base64>", "target": "<base64>", "strength": 0.8 } }
```

Only keys you declared are ever sent, required ones are always present, numbers
are inside your declared range and choices are one of your options — the app
validates against the manifest *you served this session*, so a tool that changed
underneath the UI gets the stale field rejected rather than handed to it.

Answer with:

```json
{ "media": [{ "mediaType": "image/png", "dataBase64": "<base64>" }] }
```

`mediaType` must be one of `image/png`, `image/jpeg`, `image/webp`, `video/mp4`,
`audio/wav`. At most 8 items, 64 MiB total, 300 seconds. Results are filed in
the Studio gallery.

On failure, answer a non-2xx with `{"error": "no face found in the source
image"}`. That sentence is shown to the user; without it every refusal reads as
a bare status code.

## Reference tool

`examples/studio-tool-echo.mjs` is a complete, dependency-free tool. It has no
useful effect — it returns the image you gave it — but it exercises the whole
path, and it is the shortest way to see the tier work:

```bash
node examples/studio-tool-echo.mjs --host 127.0.0.1 --port 9099
```

In Studio → Tools → **Add your own binary**, pick the script (make it executable
first, or point at a wrapper that runs `node`). Its card appears, built entirely
from the manifest above.

## Publishing a tool

Tools install through the Runtime Hub's component path, unchanged: an entry of
kind `studio_tool` is downloaded, checked against its declared SHA-256,
versioned and made rollback-able before it is ever run. That is the **Verified**
badge in the tools list.

The app looks at the file again later: at its size when it lists the tool, and at
its SHA-256 each time it starts the tool's process. A file that is gone, or that is
not the one that was installed, is never started. Studio → Tools and Settings →
Runtime Hub → Components then say **File missing** or **File damaged**, and offer
to install that version again or to remove it. The app and all other tools work as
before.

There is no catalog server to poll, so a catalog is a JSON file you hand out and
the user imports with **Import a catalog** in Studio → Tools:

```json
[
  {
    "schemaVersion": 1,
    "sourceId": "local",
    "componentId": "face-swap",
    "kind": "studio_tool",
    "displayName": "Face Swap",
    "accelerator": null,
    "version": "1.2.0",
    "channel": "stable",
    "downloadUrl": "https://example.com/face-swap-1.2.0-macos-arm64",
    "sha256": "<64 hex characters>",
    "sizeBytes": 41231872,
    "publishedAtMs": 1754000000000,
    "compatibilityNote": null,
    "metadata": {}
  }
]
```

`{ "entries": [...] }` is accepted too. `sizeBytes` must be exact — the hub
checks it against the server's own `Content-Length` before downloading a byte,
and the SHA-256 after.

**Only `studio_tool` entries are imported.** That registry also feeds llama.cpp,
MLX and accelerator components, so a file titled "tool catalog" must not be able
to add or replace an inference runtime; entries of other kinds are dropped.
Importing merges rather than replaces, so a second publisher's catalog does not
discard the first's.

### Publishing a new version

Hand out a catalog with the new `version`, `sha256`, `sizeBytes` and
`downloadUrl` and the same `componentId`. Studio shows one row per tool, for its
newest version: **Install** if the tool is not installed, **Update** if an older
version is, **Installed** if it is that version. An update finishes a run that
has begun, stops the tool and starts the new version.

- The catalog that arrives last replaces the versions before it. An older
  catalog does not, if both say when they were published: set `publishedAtMs`.
  It is also the date Studio shows beside the version. `0` means that the date is
  not known. App 1.14.0 and earlier refuse a catalog that contains a `0`.
- Versions replace each other only if they come from the same publisher, which is
  the repository for a `downloadUrl` on github.com and the host for any other.
  The same tool from somebody else is a row of its own.
- This is about Studio tools only. Runtimes keep all their versions in
  Settings → Runtime Hub → Components.

A binary you point at yourself is labelled **Your own** and is not checked by
anything — allowed for the same reason a weight file from your own disk is
allowed, and labelled so the two are never confused.
