#!/usr/bin/env bash
# Reads changed paths on stdin, one per line; prints `true` when the real-app smoke can change
# (the test exe or the pipelines it runs changed), `false` otherwise.
# Used by bridge-smoke-pr.yml. Run the tests: bash .github/scripts/smoke-relevant.test.sh
#
# An allowlist, not "everything but docs": a new top-level directory is a decision, and the
# test that lists the cases is where it gets made. A `*.md` file never counts.
# With `<base> <head>` (git revisions), a Cargo.toml or Cargo.lock whose only changes are the workspace's own
# version lines (`version` under [workspace.package]; under a `resonance-*` crate in the lock) does not count:
# the release's version PR cannot change what the smoke runs. Any other line in either file still does.
# `crates/ingame/` sits under `crates/`: the test exe does not embed the DLL, so a DLL-only
# change runs the smoke for nothing. Accepted: one rule beats a carve-out.
set -uo pipefail

base=${1:-}
head=${2:-}

# version_only <path>: does the diff of <path> change only workspace version lines? Context lines
# (-U1) tell where a version line sits: right under `[workspace.package]` or a `resonance-*` name.
version_only() {
  [ -n "$base" ] && [ -n "$head" ] || return 1
  git diff -U1 "$base" "$head" -- "$1" | awk -v file="$1" '
    /^diff / { inhunk = 0; next }
    /^@@/ { inhunk = 1; prev = ""; next }
    !inhunk { next }
    /^\\/ { next }
    /^ / { prev = substr($0, 2); next }
    /^[-+]/ {
      line = substr($0, 2)
      if (line !~ /^version = "[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.-]+)?"$/) bad = 1
      else if (file == "Cargo.toml" && prev != "[workspace.package]") bad = 1
      else if (file == "Cargo.lock" && prev !~ /^name = "resonance-/) bad = 1
      seen = 1
    }
    END { exit (bad || !seen) ? 1 : 0 }'
}

relevant=false
while IFS= read -r path; do
  case "$path" in
    '') continue ;;
    *.md) continue ;;
    src-tauri/* | crates/* | src/* | style/* | public/* | runbook/*) relevant=true ;;
    Cargo.toml | Cargo.lock) version_only "$path" && continue; relevant=true ;;
    index.html | Trunk.toml | tailwind.config.js | package.json | package-lock.json) relevant=true ;;
    .github/workflows/bridge-smoke.yml | .github/workflows/bridge-smoke-pr.yml | .github/scripts/smoke-relevant.sh) relevant=true ;;
    *) continue ;;
  esac
  [ "${SMOKE_RELEVANT_VERBOSE:-}" = 1 ] && echo "matched: $path" >&2
done
echo "$relevant"
