# Heavy checks on a helper repository

The heavy checks of CI run in a second repository,
[AA-Box/little-monkey-ci](https://github.com/AA-Box/little-monkey-ci): the Rust
tests, the Computer Use runs, the messaging services and the checks of other
features, on Linux, Windows and macOS. A short job in `sarollahi/little-monkey`
starts them all. Their result appears on the commit as the status **heavy
checks**, next to the other checks of a pull request.

**`CI` can pass before the heavy checks do.** Look at both before you merge. Only
on `main` does `CI` wait for them, because a release starts when it passes.

| Set of checks | Started by |
|---|---|
| `ci` and `other` together | `ci.yml`, on pull requests |
| `ci` | `ci.yml`, on pushes to `develop` and `main` |
| `other` | `heavy-checks.yml`, on the same pushes |
| `sd-qualification` | `sd-runtime-qualification.yml` |

[`scripts/ci-checks.mjs`](../scripts/ci-checks.mjs) lists every check with its
runners, its time limit and the changes that need it.

After a merge the `other` checks have a workflow of their own because
`release.yml` starts when `CI` has passed on `main`. A release waits for the
`ci` checks and not for those.

Release and packaging builds (`release.yml`, `mlx-package.yml` and
`face-swap-package.yml`) and every check that needs a secret always use this
account's runners. So do the runs a person starts by hand with a real mailbox
(`email-installed-service-e2e.yml`) or on a public IRC server
(`irc-installed-service-e2e.yml`).

## macOS release checks

The macOS install check and the Safari trial each use a fresh AA-Box Mac.
`release.yml` calls `macos-release-check.yml` once for each. Publication
requires the install check. The Safari trial has its own result and does
not hold up publication. The release build, signing and publication stay
in the main repository.

1. An Ubuntu job in the main repository downloads just the signed disk
   image and checks the size and SHA-256 against the draft. It dispatches
   `release-macos` for the release commit. The group identifies the mode,
   source run and attempt, expected digest and optional upgrade version.
2. The helper creates a one-use certificate and uploads only the public
   certificate. The private key stays in the Mac's temporary directory.
3. The Ubuntu job takes that certificate from the exact run returned by
   GitHub. It encrypts the disk image with OpenSSL CMS and uploads only the
   encrypted image, named for that helper run. Both artifacts expire in a day.
4. The Mac downloads the image from the specified run, decrypts it, checks
   the digest before mounting it, and removes the private key. The install
   check also downloads the previous public DMG for the upgrade. The parent
   requires both a successful workflow and a successful Mac job.

The release checks use the existing `MACOS_HELPER_TOKEN` on Ubuntu. The
helper receives no release token or signing secrets. If a runner cannot
start, rerun the affected job in the **main repository** so the new Mac
gets a new key and its own encrypted image.

To rehearse the transfer without starting a release, run **Release contract
fast gate** manually with `macos_rehearsal` selected on a revision whose app
version has already been published. This workflow has read-only access and
rejects drafts. It exercises the same handoff, install, upgrade and Safari
checks on the public image.

## Why

This account may run 20 jobs at the same time, five of them on macOS. The
enterprise organization that owns the helper may run 500, with 50 on macOS
([GitHub's limits](https://docs.github.com/en/actions/reference/limits)).

On 25 December 2026, 20 jobs were running here and 478 were waiting. Jobs on
`ubuntu-22.04` had waited 2 hours and 23 minutes in the median. In the helper, 51
jobs had started after 3 seconds in the median and 6 at most.

The macOS checks already ran in the helper then, but each had its own job here
that waited for it and held one of the 20 slots. One waiting job for each pull
request was still too much: with 35 open pull requests, 19 of the 20 slots only
waited. That is why one job now waits for all pull requests together.

## How it works

1. `helper-checks.yml` gets the name of a set. Its first job compares the change
   with the table in `scripts/ci-checks.mjs` and logs which checks run.
2. If `MACOS_HELPER_TOKEN` is there, `scripts/run-checks-on-helper.mjs` starts
   the helper's `checks.yml` once, with the commit id and the list of checks.
3. The helper gives every check a job of its own. Each checks that commit out
   and runs the commit's own `.github/actions/run-check`.
4. The job here marks the commit as pending and ends. `report-heavy-checks.yml`
   then updates the status every few minutes: how many checks passed, which ones
   failed, and the final result. It links to the helper run, which has the logs
   and the uploaded evidence. One job does this for all commits, and it ends when
   no check is left.

On `main` and in `sd-runtime-qualification.yml` the job waits instead, and passes
only if all checks passed. For a failure it prints the failed step and the end of
its log.

Without the token, the same checks run on this account's runners, one job each.
That covers pull requests from forks and from Dependabot, because GitHub gives
them no secrets. To stop using the helper, delete the secret. In every other run
these jobs show as one skipped check, "backup on this account's runners".

A new push to a pull request replaces the checks of the last one, separately for
each set. To run only the failed checks again, use **Re-run failed jobs** in the
helper run; the status follows within 15 minutes. Running **heavy checks** again
in `CI` starts all of them again.

## Adding a check

1. Put its steps in `.github/actions/<name>/action.yml`. `save-cache` must reach
   every step that writes a cache. Do not ask for the event, the branch or the
   commit: in the helper they belong to the helper's own run. `git rev-parse
   HEAD` names the commit under test.
2. Add the name to `.github/actions/run-check/action.yml`, in the list and as a
   step.
3. Add a line to `scripts/ci-checks.mjs`.

`pnpm test:ci-helper:contract` fails if the last two do not agree. The helper
repository needs no change, unless the check needs a runner that its
`checks.yml` does not offer yet.

## The token

`MACOS_HELPER_TOKEN` is a fine-grained personal access token. It has its name
from the time when only macOS checks used it.

- resource owner `AA-Box`, only the repository `little-monkey-ci`
- repository permission **Actions: Read and write**, nothing else

It can start, read and cancel runs there. It cannot change that repository's
files or reach any other repository. When it expires, the heavy checks fail and
say so.

## Rules for the helper repository

- **No secrets.** It runs code from branches that have not been reviewed.
  Checks that need a secret, such as release signing, stay in this repository.
- **Only commits on `develop` save caches.** All runs share its caches, so
  unreviewed code must not be able to change them. The helper checks that the
  commit is on `develop`. Every other run gets `cache-mode: read`, and GitHub
  then refuses to save, whatever the code does. GitHub keeps 10 GB for each
  repository and drops the caches that were not used for the longest time.
- **It stays public.** Standard runners are free for public repositories.
