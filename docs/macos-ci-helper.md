# macOS checks on a helper repository

The macOS checks of pull requests can run on the Macs of a second repository,
[AA-Box/little-monkey-ci](https://github.com/AA-Box/little-monkey-ci). They
still appear as checks of `sarollahi/little-monkey`.

| Check | Started by |
|---|---|
| `rust-tests`, `computer-use-e2e` | `ci.yml` |
| `cargo-lock` | `structural-cargo-lock-verify.yml` |
| `channel-secure-store` | `channel-secure-store-service-e2e.yml` |
| `imessage-harness` | `imessage-installed-service-e2e.yml` |
| `local-whisper` | `local-whisper.yml` |
| `mlx-hardware` | `swarm-mlx-hosted-hardware.yml` |
| `sd-runtime` | `managed-sd-runtime.yml`, `sd-runtime-qualification.yml` |
| `sd-rust-compile` | `sd-runtime-qualification.yml` |
| `wake-word-bundle`, `wake-word-runtime` | `local-wake-word.yml` |

Release and packaging builds (`release.yml`, `mlx-package.yml` and
`face-swap-package.yml`) need secrets, so they always use this account's Macs.

## Why

GitHub often has no Mac free for this account. On 23 and 24 December 2026 it
dropped 97 of its macOS jobs, 70 of them while fewer than five, the account's
limit, were running. Jobs that did get a Mac waited 37 minutes in the median.

On 24 December the same small job was requested six times from both accounts at
the same moments. In the enterprise organization all six started after 3
seconds. In this account two started after about 13 minutes and four were
dropped after 15 to 18. That is half an hour of evidence, not a promise by
GitHub.

## How it works

1. The workflow calls `macos-check.yml` with the name of a check. Its first job
   looks for `MACOS_HELPER_TOKEN`.
2. If the token is there, that job stays on Linux. `scripts/run-macos-helper.mjs`
   starts the helper's `macos.yml` with the commit id and waits for the result.
3. The helper checks that commit out and runs the commit's own
   `.github/actions/macos-check`, which knows the steps of every check.
4. The job passes only if the helper run passed. On a failure it prints the
   failed step and the end of its log. The full log and the uploaded evidence
   are in the helper run it links to.

`ci.yml` does the same without `macos-check.yml`: its `rust-scope` job already
looks for the token, and its two checks have actions of their own.

Without the token, the same steps run on this account's own Macs.
That covers pull requests from forks and from Dependabot, because GitHub gives
them no secrets. To stop using the helper, delete the secret.

Cancelling a check here cancels its helper run too.

## Adding a check

Add its steps to `.github/actions/macos-check/action.yml` and its name to
`CHECKS` in `scripts/run-macos-helper.mjs`, then call `macos-check.yml` from the
workflow. `pnpm test:macos-helper:contract` fails if one of the three is
missing. The helper repository needs no change, unless the check needs a runner
that its `macos.yml` does not offer yet.

## The token

`MACOS_HELPER_TOKEN` is a fine-grained personal access token:

- resource owner `AA-Box`, only the repository `little-monkey-ci`
- repository permission **Actions: Read and write**, nothing else

It can start, read and cancel runs there. It cannot change that repository's
files or reach any other repository. When it expires, the macOS checks fail and
say so.

## Rules for the helper repository

- **No secrets.** It runs code from branches that have not been reviewed.
  Checks that need a secret, such as release signing, stay in this repository.
- **Only pushes to `develop` save caches.** All branches share its caches, so a
  pull request reads them and does not write them.
- **It stays public.** Standard runners are free for public repositories.
