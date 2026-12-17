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

# --- a version bump alone (the release's version PR) cannot change the smoke ---
# With <base> <head> the script looks at the lines of Cargo.toml and Cargo.lock: only the workspace's
# own version lines (`version` under [workspace.package], under a `resonance-*` crate in the lock) are skipped.
repo=$(mktemp -d)
trap 'rm -rf "$repo"' EXIT
git_() { git -C "$repo" -c user.name=t -c user.email=t@example.invalid "$@"; }
git_ init -q
cat >"$repo/Cargo.toml" <<'EOT'
[workspace.package]
version = "0.7.0"

[workspace.dependencies]
serde = "1"
EOT
cat >"$repo/Cargo.lock" <<'EOT'
[[package]]
name = "resonance-core"
version = "0.7.0"

[[package]]
name = "resonance-types"
version = "0.7.0"

[[package]]
name = "serde"
version = "1.0.200"
EOT
git_ add -A && git_ commit -q -m base
base=$(git_ rev-parse HEAD)
# changed <name> <sed expr for Cargo.toml> <sed expr for Cargo.lock> -> the answer for that commit
changed() { # changed <toml sed> <lock sed> [extra path to touch]
  git_ checkout -q -f "$base"
  [ -n "$1" ] && sed -i "$1" "$repo/Cargo.toml"
  [ -n "$2" ] && sed -i "$2" "$repo/Cargo.lock"
  [ -n "${3:-}" ] && { mkdir -p "$repo/$(dirname "$3")"; echo x >"$repo/$3"; }
  git_ add -A && git_ commit -q --allow-empty -m change
  local paths
  paths=$(git_ diff --name-only "$base" HEAD)
  printf '%s\n' $paths | (cd "$repo" && bash "$OLDPWD/smoke-relevant.sh" "$base" HEAD)
}
eq "version bump in Cargo.toml and Cargo.lock: not relevant" false \
  "$(changed 's/^version = "0.7.0"/version = "0.8.0"/' 's/name = "resonance-\(.*\)"/&/; /resonance-/{n;s/0\.7\.0/0.8.0/}')"
eq "version bump of Cargo.toml alone: not relevant" false "$(changed 's/^version = "0.7.0"/version = "0.8.0"/' '')"
eq "a new dependency in Cargo.toml: relevant" true "$(changed 's/^serde = "1"/serde = "1"\nregex = "1"/' '')"
eq "a version bump plus a new dependency: relevant" true \
  "$(changed 's/^version = "0.7.0"/version = "0.8.0"/; s/^serde = "1"/serde = "2"/' '')"
eq "a third-party crate's version in Cargo.lock: relevant" true "$(changed '' '/name = "serde"/{n;s/1\.0\.200/1.0.201/}')"
eq "a version bump plus a source file: relevant" true \
  "$(changed 's/^version = "0.7.0"/version = "0.8.0"/' '' crates/core/src/x.rs)"
eq "no revs given: Cargo.toml counts as before" true "$(printf 'Cargo.toml\n' | bash ./smoke-relevant.sh)"

echo
if [ "$fails" -eq 0 ]; then echo "all passed"; else echo "$fails failed"; exit 1; fi
