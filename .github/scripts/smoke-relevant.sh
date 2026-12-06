#!/usr/bin/env bash
# Reads changed paths on stdin, one per line; prints `true` when the real-app smoke can change
# (the test exe or the pipelines it runs changed), `false` otherwise.
# Used by bridge-smoke-pr.yml. Run the tests: bash .github/scripts/smoke-relevant.test.sh
#
# An allowlist, not "everything but docs": a new top-level directory is a decision, and the
# test that lists the cases is where it gets made. A `*.md` file never counts.
# `crates/ingame/` sits under `crates/`: the test exe does not embed the DLL, so a DLL-only
# change runs the smoke for nothing. Accepted: one rule beats a carve-out.
set -uo pipefail

relevant=false
while IFS= read -r path; do
  case "$path" in
    '') continue ;;
    *.md) continue ;;
    src-tauri/* | crates/* | src/* | style/* | public/* | runbook/*) relevant=true ;;
    index.html | Trunk.toml | tailwind.config.js | package.json | package-lock.json | Cargo.toml | Cargo.lock) relevant=true ;;
    .github/workflows/bridge-smoke.yml | .github/workflows/bridge-smoke-pr.yml | .github/scripts/smoke-relevant.sh) relevant=true ;;
    *) continue ;;
  esac
  [ "${SMOKE_RELEVANT_VERBOSE:-}" = 1 ] && echo "matched: $path" >&2
done
echo "$relevant"
