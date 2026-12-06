#!/usr/bin/env bash
# Tests for smoke-relevant.sh. Run: bash .github/scripts/smoke-relevant.test.sh
set -uo pipefail
cd "$(dirname "$0")" || exit 1

fails=0
eq() { # eq <name> <expected> <actual>
  if [ "$2" == "$3" ]; then echo "ok   $1"; else echo "FAIL $1"; echo "  expected: $2"; echo "  actual:   $3"; fails=$((fails + 1)); fi
}
rel() { # rel <paths...>: the filter's answer for these paths, one per line on stdin
  if [ "$#" -eq 0 ]; then bash ./smoke-relevant.sh </dev/null; else printf '%s\n' "$@" | bash ./smoke-relevant.sh; fi
}

# --- paths that can change the test exe or the pipelines ---
for p in src-tauri/src/services/owner.rs crates/core/src/download.rs src/app.rs \
  runbook/runbook/pipelines/translator_stub.py runbook/notebooks/translator-stub.ipynb \
  runbook/bridge/package-lock.json Cargo.lock Cargo.toml package.json index.html \
  .github/workflows/bridge-smoke.yml .github/workflows/bridge-smoke-pr.yml \
  .github/scripts/smoke-relevant.sh style/input.css public/icon.png Trunk.toml \
  package-lock.json tailwind.config.js; do
  eq "relevant: $p" true "$(rel "$p")"
done

# --- paths that cannot ---
for p in docs/testing.md README.md CLAUDE.md .claude/rules/app.md release-notes/v0.7.1.md \
  metadata/x.json .memory/x.md .github/workflows/ci.yml scripts/release.py justfile \
  runbook/README.md crates/core/README.md runbookish/x.py src-tauri-old/x; do
  eq "not relevant: $p" false "$(rel "$p")"
done
eq "an empty list is not relevant" false "$(rel)"

# --- mixed and odd paths ---
eq "docs and app code together" true "$(rel docs/testing.md src-tauri/src/lib.rs)"
eq "a path with a space" true "$(rel 'runbook/a b.py')"

echo
if [ "$fails" -eq 0 ]; then echo "all passed"; else echo "$fails failed"; exit 1; fi
