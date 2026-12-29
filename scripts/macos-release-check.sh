#!/usr/bin/env bash
# The release runner owns the draft. The AA-Box runner owns the private key.
# Only the public certificate and encrypted image go into Actions artifacts.
set -euo pipefail
umask 077
source_repo=sarollahi/little-monkey
helper=AA-Box/little-monkey-ci

# The artifact belongs to a particular run, not to the most recent run on a branch.
receive_file() {
  local repo=$1 run=$2 name=$3 dest=$4
  for ((try=0; try<120; try++)); do
    if gh api "repos/$repo/actions/runs/$run/artifacts?name=$name" --jq '.total_count' | grep -qx 1; then
      gh run download "$run" -R "$repo" -n "$name" -D "$dest"
      return
    fi
    if gh api "repos/$repo/actions/runs/$run" --jq .status | grep -qx completed; then
      echo "::error::$repo run $run finished without $name"
      return 1
    fi
    sleep 10
  done
  echo "::error::Timed out waiting for $name from $repo run $run"
  return 1
}

case "$1" in
  prepare)
    [[ "$MODE" == install || "$MODE" == safari ]]
    version=$(node -p "require('./src-tauri/tauri.conf.json').version")
    gh release view "$version" --json isDraft,assets,tagName > "$RUNNER_TEMP/release.json"
    jq -e --arg v "$version" --argjson public "$REHEARSAL" '(.isDraft == ($public | not)) and .tagName == $v and ([.assets[] | select(.name | endswith(".dmg"))] | length == 1)' "$RUNNER_TEMP/release.json"
    mkdir artifacts
    gh release download "$version" --pattern '*.dmg' --dir artifacts
    node scripts/release-asset-integrity.mjs --metadata "$RUNNER_TEMP/release.json" --artifacts artifacts
    digest=$(sha256sum artifacts/*.dmg | cut -d' ' -f1)
    previous=
    if [[ "$MODE" == install ]]; then
      previous=$(gh release list --limit 100 --exclude-drafts --exclude-pre-releases --json tagName \
        | jq -r --arg current "$version" '[.[].tagName | select(. != $current and test("^[0-9]+[.][0-9]+[.][0-9]+$"))][0] // empty')
    fi
    echo "REQUEST=$MODE-$GITHUB_RUN_ID-$GITHUB_RUN_ATTEMPT-$digest-${previous//./_}" >> "$GITHUB_ENV"
    ;;

  dispatch)
    # Use the existing checks.yml interface. No temporary URL or token is an input.
    run=$(node --input-type=module <<'JS'
import { CHECKS } from './scripts/ci-checks.mjs';
import { readSettings, runOnHelper } from './scripts/run-checks-on-helper.mjs';
const { GH_TOKEN, GITHUB_SHA, REQUEST, MODE } = process.env;
const { url } = await runOnHelper(readSettings({
  MACOS_HELPER_TOKEN: GH_TOKEN, HELPER_SHA: GITHUB_SHA, HELPER_GROUP: REQUEST,
  HELPER_LABEL: 'Release macOS ' + MODE, HELPER_CHECKS: JSON.stringify(CHECKS['release-macos']),
}), { log: console.error });
console.log(url.split('/').at(-1));
JS
    )
    [[ "$run" =~ ^[0-9]+$ ]]
    echo "run=$run" >> "$GITHUB_OUTPUT"
    echo "[macOS $MODE on AA-Box](https://github.com/$helper/actions/runs/$run)" >> "$GITHUB_STEP_SUMMARY"
    receive_file "$helper" "$run" macos-recipient "$RUNNER_TEMP/recipient"
    openssl cms -encrypt -binary -stream -aes-256-gcm -in artifacts/*.dmg -outform DER \
      -out "$RUNNER_TEMP/image.cms" "$RUNNER_TEMP/recipient/recipient.pem"
    ;;

  key)
    [[ "$RUNNER_OS" == macOS && "$GITHUB_REPOSITORY" == "$helper" ]]
    [[ "$REQUEST" =~ ^(install|safari)-([0-9]+)-([0-9]+)-([0-9a-f]{64})-([0-9]+_[0-9]+_[0-9]+)?$ ]]
    {
      echo "MODE=${BASH_REMATCH[1]}"
      echo "SOURCE_RUN=${BASH_REMATCH[2]}"
      echo "EXPECTED_SHA=${BASH_REMATCH[4]}"
      previous=${BASH_REMATCH[5]:-}
      echo "PREVIOUS_VERSION=${previous//_/.}"
    } >> "$GITHUB_ENV"
    openssl="$(brew --prefix openssl@3)/bin/openssl"
    "$openssl" req -x509 -newkey rsa:3072 -nodes -days 1 -subj /CN=release-check \
      -keyout "$RUNNER_TEMP/recipient.key" -out "$RUNNER_TEMP/recipient.pem"
    ;;

  receive)
    trap 'rm -f "$RUNNER_TEMP/recipient.key"' EXIT
    receive_file "$source_repo" "$SOURCE_RUN" "macos-image-$GITHUB_RUN_ID" "$RUNNER_TEMP/transfer"
    mkdir artifacts previous
    "$(brew --prefix openssl@3)/bin/openssl" cms -decrypt -binary -inform DER \
      -in "$RUNNER_TEMP/transfer/image.cms" -recip "$RUNNER_TEMP/recipient.pem" \
      -inkey "$RUNNER_TEMP/recipient.key" -out artifacts/candidate.dmg
    echo "$EXPECTED_SHA  artifacts/candidate.dmg" | shasum -a 256 -c -
    if [[ -n "$PREVIOUS_VERSION" ]]; then
      gh release download "$PREVIOUS_VERSION" -R "$source_repo" --pattern '*.dmg' --dir previous
    fi
    ;;

  wait)
    # A skipped check or a successful dispatch alone cannot authorize publishing.
    while :; do
      state=$(gh api "repos/$helper/actions/runs/$HELPER_RUN" --jq '.status')
      if [[ "$state" == completed ]]; then break; fi
      sleep 15
    done
    result=$(gh api "repos/$helper/actions/runs/$HELPER_RUN" --jq .conclusion)
    mac=$(gh api "repos/$helper/actions/runs/$HELPER_RUN/jobs" --jq \
      '.jobs[] | select(.name=="release-macos (macos-latest)") | .conclusion')
    if [[ "$result" != success || "$mac" != success ]]; then
      echo "::error::macOS $MODE check: ${mac:-missing}, workflow: $result. See https://github.com/$helper/actions/runs/$HELPER_RUN"
      exit 1
    fi
    ;;
  *) exit 2 ;;
esac
