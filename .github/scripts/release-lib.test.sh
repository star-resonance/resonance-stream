#!/usr/bin/env bash
# Tests for release-lib.sh. Run: bash .github/scripts/release-lib.test.sh
# shellcheck source-path=SCRIPTDIR
set -uo pipefail
cd "$(dirname "$0")" || exit 1
source ./release-lib.sh

fails=0
eq() { # eq <name> <expected> <actual>
  if [ "$2" == "$3" ]; then echo "ok   $1"; else echo "FAIL $1"; echo "  expected: $2"; echo "  actual:   $3"; fails=$((fails + 1)); fi
}

# --- release_version: a stable tag v<major>.<minor>.<patch> gives its version ---
eq "stable tag"            "0.6.1"  "$(release_version v0.6.1)"
eq "multi-digit"           "12.30.4" "$(release_version v12.30.4)"
eq "candidate tag refused" "failed" "$(release_version v0.6.0-rc.main-ui 2>/dev/null || echo failed)"
eq "no v refused"          "failed" "$(release_version 0.6.1 2>/dev/null || echo failed)"
eq "two parts refused"     "failed" "$(release_version v0.6 2>/dev/null || echo failed)"
eq "suffix refused"        "failed" "$(release_version v0.6.1.2 2>/dev/null || echo failed)"
eq "empty refused"         "failed" "$(release_version '' 2>/dev/null || echo failed)"
eq "refusal says why"      "v0.6.0-rc.x는 정식 릴리스 태그(vX.Y.Z)가 아닙니다" "$(release_version v0.6.0-rc.x 2>&1 >/dev/null || true)"

# --- release_asset: the exe's file name on the release ---
eq "asset name" "srchat.exe" "$(release_asset v0.6.1)"
eq "asset name does not carry the version (an updated file keeps its name)" "srchat.exe" "$(release_asset v0.9.0)"

# --- release_download_url: where the app will fetch the exe (and <url>.sig) ---
eq "download url" "https://github.com/o/r/releases/download/v0.6.1/srchat.exe" "$(release_download_url o/r v0.6.1)"

# --- release_manifest: latest.json, the app's update feed (notes on stdin) ---
json=$(printf 'Line one\n"quoted" \\ back\n' | release_manifest 0.6.1 2026-10-02T09:00:00Z https://x/y.exe 'c2lnbmF0dXJl')
eq "version"   "0.6.1"                 "$(jq -r .version <<<"$json")"
eq "pub_date"  "2026-10-02T09:00:00Z"  "$(jq -r .pub_date <<<"$json")"
eq "url"       "https://x/y.exe"       "$(jq -r .url <<<"$json")"
eq "signature" "c2lnbmF0dXJl"          "$(jq -r .signature <<<"$json")"
eq "notes survive quotes and newlines" $'Line one\n"quoted" \\ back' "$(jq -r .notes <<<"$json")"
eq "no notes -> empty string" "" "$(printf '' | release_manifest 0.6.1 2026-10-02T09:00:00Z https://x/y.exe sig | jq -r .notes)"
eq "only the five fields" "notes pub_date signature url version" "$(jq -r 'keys | join(" ")' <<<"$json")"
# The signature file is one line; a trailing newline must not end up in the feed.
eq "signature trimmed" "abc" "$(printf '' | release_manifest 0.6.1 2026-10-02T09:00:00Z https://x/y.exe $'abc\n' | jq -r .signature)"

# --- the in-game DLL as a release asset (F-R8a-1): name, url, the two optional feed fields, the pin ---
eq "dll asset name" "srchat-v0.6.1-ingame.dll" "$(release_dll_asset v0.6.1)"
eq "dll url" "https://github.com/o/r/releases/download/v0.6.1/srchat-v0.6.1-ingame.dll" "$(release_dll_url o/r v0.6.1)"
eq "dll url on a candidate tag, file named by the final version" "https://github.com/o/r/releases/download/v0.6.1-rc.2/srchat-v0.6.1-ingame.dll" "$(release_dll_url o/r v0.6.1-rc.2 v0.6.1)"
djson=$(printf 'n' | release_manifest 0.6.1 2026-10-02T09:00:00Z https://x/y.exe c2ln "$(release_dll_url o/r v0.6.1)" $'ZGxs\r\n')
eq "dll fields: seven keys" "ingame_signature ingame_url notes pub_date signature url version" "$(jq -r 'keys | join(" ")' <<<"$djson")"
eq "dll fields: ingame_url" "$(release_dll_url o/r v0.6.1)" "$(jq -r .ingame_url <<<"$djson")"
eq "dll fields: ingame_signature, CR/LF trimmed" "ZGxs" "$(jq -r .ingame_signature <<<"$djson")"
eq "dll fields: two empty strings -> the five keys" "notes pub_date signature url version" "$(printf '' | release_manifest 0.6.1 2026-10-02T09:00:00Z https://x/y.exe c2ln '' '' | jq -r 'keys | join(" ")')"
eq "dll fields: url without signature: refused" "1" "$(printf '' | release_manifest 0.6.1 2026-10-02T09:00:00Z https://x/y.exe c2ln https://x/y.dll '' >/dev/null 2>&1; echo $?)"
eq "dll fields: signature without url: refused" "1" "$(printf '' | release_manifest 0.6.1 2026-10-02T09:00:00Z https://x/y.exe c2ln '' ZGxs >/dev/null 2>&1; echo $?)"
eq "dll fields: ... with a message on stderr" "yes" "$([ -n "$(printf '' | release_manifest 0.6.1 2026-10-02T09:00:00Z https://x/y.exe c2ln '' ZGxs 2>&1 >/dev/null)" ] && echo yes || echo no)"

pin_dir=$(mktemp -d)
printf 'MZ-dll-bytes' > "$pin_dir/a.dll"
printf 'other-dll' > "$pin_dir/b.dll"
dll_hex=$(sha256sum "$pin_dir/a.dll" | cut -d' ' -f1)
printf 'xx%sxx' "$dll_hex" > "$pin_dir/pinned.exe"
printf 'xx%sxx' "${dll_hex^^}" > "$pin_dir/upper.exe"
eq  "pin: the exe holds the dll's hash" "0|" "$(out=$(release_pin_problem "$pin_dir/pinned.exe" "$pin_dir/a.dll" 2>&1); printf '%s|%s' "$?" "$out")"
eq  "pin: upper-case hex only: refused" "1" "$(release_pin_problem "$pin_dir/upper.exe" "$pin_dir/a.dll" >/dev/null 2>&1; echo $?)"
eq  "pin: a different dll: refused" "1" "$(release_pin_problem "$pin_dir/pinned.exe" "$pin_dir/b.dll" >/dev/null 2>&1; echo $?)"
res=$(release_pin_problem "$pin_dir/pinned.exe" "$pin_dir/missing.dll" 2>&1; echo "rc=$?")
has "pin: a missing file: refused" "$res" "rc=1"
has "pin: ... naming the path" "$res" "missing.dll"
rm -rf "$pin_dir"

# --- release_feed_problem: would the app update from this release? (feed on stdin) ---
assets=$'latest.json\nsrchat.exe\nsrchat.exe.sig\nSHA256SUMS.txt'
good_feed() { printf '' | release_manifest 0.6.1 2026-10-02T09:00:00Z "$(release_download_url o/r v0.6.1)" c2ln; }
problem() { # problem <tag> <assets> <feed> [strict] -> "rc|reason"
  local out rc
  out=$(release_feed_problem "$1" "$2" o/r ${4:+"$4"} <<<"$3" 2>&1); rc=$?
  printf '%s|%s' "$rc" "$out"
}
has() { # has <name> <text> <needle>
  if [[ $2 == *"$3"* ]]; then echo "ok   $1"; else echo "FAIL $1"; echo "  wanted '$3' in: $2"; fails=$((fails + 1)); fi
}

eq "a healthy release has no problem" "0|" "$(problem v0.6.1 "$assets" "$(good_feed)")"

res=$(problem v0.6.1 "${assets/latest.json/}" "$(good_feed)")
eq  "missing latest.json: refused" "1" "${res%%|*}"
has "missing latest.json: named"   "$res" "latest.json"
res=$(problem v0.6.1 "${assets/srchat.exe.sig/}" "$(good_feed)")
eq  "missing .sig: refused" "1" "${res%%|*}"
has "missing .sig: named"   "$res" "srchat.exe.sig"
res=$(problem v0.6.1 $'latest.json\nsrchat.exe.sig' "$(good_feed)")
eq  "missing exe: refused" "1" "${res%%|*}"
has "missing exe: named"   "$res" "srchat.exe"

old_feed=$(printf '' | release_manifest 0.6.0 2026-10-02T09:00:00Z "$(release_download_url o/r v0.6.1)" c2ln)
res=$(problem v0.6.1 "$assets" "$old_feed")
eq  "feed for another version: refused" "1" "${res%%|*}"
has "feed for another version: both versions named" "$res" "0.6.0"

wrong_url=$(printf '' | release_manifest 0.6.1 2026-10-02T09:00:00Z https://example.com/app.exe c2ln)
res=$(problem v0.6.1 "$assets" "$wrong_url")
eq  "feed url elsewhere: refused" "1" "${res%%|*}"
has "feed url elsewhere: named"   "$res" "url"

no_sig=$(printf '' | release_manifest 0.6.1 2026-10-02T09:00:00Z "$(release_download_url o/r v0.6.1)" '')
res=$(problem v0.6.1 "$assets" "$no_sig")
eq  "empty signature: refused" "1" "${res%%|*}"
has "empty signature: named"   "$res" "signature"

res=$(problem v0.6.1 "$assets" "<html>Not Found</html>")
eq  "feed that is not JSON: refused" "1" "${res%%|*}"
has "feed that is not JSON: named"   "$res" "JSON"
eq  "empty feed: refused" "1" "$(problem v0.6.1 "$assets" "" | cut -d'|' -f1)"
eq  "a candidate tag is never a stable release" "1" "$(problem v0.6.1-rc.x "$assets" "$(good_feed)" | cut -d'|' -f1)"

# The DLL assets and the feed's ingame_* fields (F-R8a-1): both present or both absent; strict requires them.
dll_assets=$assets$'\nsrchat-v0.6.1-ingame.dll\nsrchat-v0.6.1-ingame.dll.sig'
dll_feed() { printf '' | release_manifest 0.6.1 2026-10-02T09:00:00Z "$(release_download_url o/r v0.6.1)" c2ln "${1-$(release_dll_url o/r v0.6.1)}" "${2-ZGxs}"; }
eq  "dll: a healthy release with the DLL has no problem" "0|" "$(problem v0.6.1 "$dll_assets" "$(dll_feed)")"
eq  "dll: a healthy release with the DLL passes strict" "0|" "$(problem v0.6.1 "$dll_assets" "$(dll_feed)" strict)"
eq  "dll: no DLL files and a five-field feed: no problem" "0|" "$(problem v0.6.1 "$assets" "$(good_feed)")"
res=$(problem v0.6.1 "$assets" "$(good_feed)" strict)
eq  "dll: strict wants the DLL" "1" "${res%%|*}"
has "dll: strict names it" "$res" "srchat-v0.6.1-ingame.dll"
res=$(problem v0.6.1 "${dll_assets%.sig}" "$(dll_feed)")
eq  "dll: the DLL without its .sig: refused" "1" "${res%%|*}"
has "dll: ... naming the .sig" "$res" "srchat-v0.6.1-ingame.dll.sig"
res=$(problem v0.6.1 "${assets}"$'\nsrchat-v0.6.1-ingame.dll.sig' "$(good_feed)")
eq  "dll: the .sig without its DLL: refused" "1" "${res%%|*}"
has "dll: ... naming the DLL" "$res" "srchat-v0.6.1-ingame.dll"
res=$(problem v0.6.1 "$dll_assets" "$(good_feed)")
eq  "dll: assets but a five-field feed: refused" "1" "${res%%|*}"
has "dll: ... naming ingame_url" "$res" "ingame_url"
res=$(problem v0.6.1 "$dll_assets" "$(dll_feed https://example.com/x.dll)")
eq  "dll: ingame_url elsewhere: refused" "1" "${res%%|*}"
has "dll: ... naming ingame_url (elsewhere)" "$res" "ingame_url"
res=$(problem v0.6.1 "$dll_assets" "$(jq '.ingame_signature = ""' <<<"$(dll_feed)")")
eq  "dll: empty ingame_signature: refused" "1" "${res%%|*}"
has "dll: ... naming ingame_signature" "$res" "ingame_signature"
res=$(problem v0.6.1 "$assets" "$(dll_feed)")
eq  "dll: feed fields but no DLL in the release: refused" "1" "${res%%|*}"
has "dll: ... naming the field" "$res" "ingame_"

# --- check-release-feed.sh: the live check, with gh and curl faked ---
fake=$(mktemp -d)
cat > "$fake/gh" <<'FAKE'
#!/usr/bin/env bash
[ -n "${FAKE_GH_FAIL:-}" ] && { echo "HTTP 404" >&2; exit 1; }
printf '%s\n' "$FAKE_RELEASE_JSON"
FAKE
cat > "$fake/curl" <<'FAKE'
#!/usr/bin/env bash
# FAKE_CURL_FAILS=n: the first n calls fail (a feed that is not up yet).
n=$(cat "$FAKE_COUNT" 2>/dev/null || echo 0)
echo $((n + 1)) > "$FAKE_COUNT"
if [ -n "${FAKE_CURL_FAIL:-}" ] || [ "$n" -lt "${FAKE_CURL_FAILS:-0}" ]; then exit 22; fi
printf '%s\n' "$FAKE_FEED"
FAKE
chmod +x "$fake/gh" "$fake/curl"
release_json() { # release_json <tag> [dll] -> what GET releases/latest returns; "dll" adds the DLL and its .sig
  jq -n --arg tag "$1" --arg exe "$(release_asset "$1")" --arg dll "$(release_dll_asset "$1")" --arg withdll "${2:-}" \
    '{tag_name: $tag, assets: ([{name: "latest.json"}, {name: $exe}, {name: ($exe + ".sig")}]
      + (if $withdll == "dll" then [{name: $dll}, {name: ($dll + ".sig")}] else [] end))}'
}
live() { # live <repo> [tag] [ENV=value ...] -> "rc|output" of check-release-feed.sh
  local out rc
  rm -f "$fake/count"
  out=$(env PATH="$fake:$PATH" FAKE_COUNT="$fake/count" FEED_ATTEMPTS=3 FEED_PAUSE=0 \
    FAKE_RELEASE_JSON="$(release_json v0.6.1)" FAKE_FEED="$(good_feed)" "${@:3}" \
    bash ./check-release-feed.sh "$1" ${2:+"$2"} 2>&1); rc=$?
  printf '%s|%s' "$rc" "$out"
}

res=$(live o/r)
eq "live: a healthy latest release passes" "0" "${res%%|*}"
eq "live: ... with the expected tag and no DLL files: fails (strict)" "1" "$(live o/r v0.6.1 | cut -d'|' -f1)"
eq "live: ... with the expected tag, the DLL files and a matching feed: passes" "0" "$(live o/r v0.6.1 "FAKE_RELEASE_JSON=$(release_json v0.6.1 dll)" "FAKE_FEED=$(dll_feed)" | cut -d'|' -f1)"
res=$(live o/r v0.7.0)
eq  "live: latest is not the release just published: fails" "1" "${res%%|*}"
has "live: ... naming both tags" "$res" "v0.6.1"
res=$(live o/r "" FAKE_GH_FAIL=1)
eq  "live: no stable release at all: fails" "1" "${res%%|*}"
has "live: ... is an error annotation" "$res" "::error title="
has "live: ... says why" "$res" "정식 릴리스(latest)가 없습니다"
res=$(live o/r "" FAKE_CURL_FAIL=1)
eq  "live: feed that cannot be fetched (the app's 404): fails" "1" "${res%%|*}"
has "live: ... names the feed" "$res" "latest.json"
eq  "live: a feed that is not up yet is waited for" "0" "$(live o/r v0.6.1 FAKE_CURL_FAILS=2 "FAKE_RELEASE_JSON=$(release_json v0.6.1 dll)" "FAKE_FEED=$(dll_feed)" | cut -d'|' -f1)"
eq  "live: ... but not forever" "1" "$(live o/r v0.6.1 FAKE_CURL_FAILS=3 | cut -d'|' -f1)"
rm -rf "$fake"

# --- release notes: a short Korean summary for users, detail for maintainers ---
notes_file=$'이번 업데이트에서 바뀐 점\n- 업데이트를 받다가 멈추던 문제를 고쳤어요.\n- 업데이트 창에 취소 버튼이 생겼어요.\n\n## 개발자용 상세\n- StallWatch: no data for 30 s ends the download\n- fetch::guarded'
user_expected=$'이번 업데이트에서 바뀐 점\n- 업데이트를 받다가 멈추던 문제를 고쳤어요.\n- 업데이트 창에 취소 버튼이 생겼어요.'
nproblem() { # nproblem <max> <notes> -> "rc|reason"
  local out rc
  out=$(release_notes_problem "$1" <<<"$2" 2>&1); rc=$?
  printf '%s|%s' "$rc" "$out"
}

eq "user part: what comes before the marker" "$user_expected" "$(release_notes_user_part <<<"$notes_file")"
eq "user part: trailing blank lines dropped" "한 줄" "$(printf '한 줄\n\n\n## 개발자용 상세\nx\n' | release_notes_user_part)"
eq "user part: leading blank lines dropped" "한 줄" "$(printf '\n\n한 줄\n' | release_notes_user_part)"
eq "user part: no marker -> the whole file" $'가\n나' "$(printf '가\n나\n' | release_notes_user_part)"
eq "user part: CRLF (a file saved on Windows)" $'가\n나' "$(printf '가\r\n나\r\n\r\n## 개발자용 상세\r\nx\r\n' | release_notes_user_part)"
eq "dev part: from the marker on" $'## 개발자용 상세\n- StallWatch: no data for 30 s ends the download\n- fetch::guarded' "$(release_notes_dev_part <<<"$notes_file")"
eq "dev part: none without the marker" "" "$(printf '가\n나\n' | release_notes_dev_part)"

eq "notes: a short Korean summary passes" "0|" "$(nproblem 12 "$notes_file")"
eq "notes: detail may be English and long" "0|" "$(nproblem 12 "$(printf '가\n## 개발자용 상세\n'; seq 1 50 | sed 's/^/- detail /')")"
eq "notes: CRLF passes" "0|" "$(nproblem 12 "$(printf '가\r\n나\r\n')")"
twelve=$(seq 1 12 | sed 's/^/- 고친 점 /')
thirteen=$(seq 1 13 | sed 's/^/- 고친 점 /')
eq  "notes: exactly the limit passes" "0|" "$(nproblem 12 "$twelve")"
res=$(nproblem 12 "$thirteen")
eq  "notes: one over the limit fails" "1" "${res%%|*}"
has "notes: ... and names the limit" "$res" "12"
res=$(nproblem 12 $'## 개발자용 상세\n- 내용')
eq  "notes: no user part fails" "1" "${res%%|*}"
res=$(nproblem 12 $'- 업데이트가 멈추던 문제를 고쳤어요.\n- The update no longer hangs at 0%')
eq  "notes: an English line fails" "1" "${res%%|*}"
has "notes: ... and shows that line" "$res" "The update no longer hangs"
eq  "notes: an empty file fails" "1" "$(nproblem 12 "" | cut -d'|' -f1)"

commits=$(mktemp)
printf -- '- 첫 커밋\n- second commit\n' > "$commits"
body=$(release_page_body "$commits" <<<"$notes_file")
has "page: the user part comes first" "${body%%<details>*}" "업데이트 창에 취소 버튼이 생겼어요."
eq  "page: ... and the detail is not outside the fold" "no" "$([[ ${body%%<details>*} == *StallWatch* ]] && echo yes || echo no)"
has "page: the fold is titled" "$body" "<summary>개발자용 상세</summary>"
has "page: the dev part is inside the fold" "${body#*<summary>}" "StallWatch: no data for 30 s ends the download"
eq  "page: ... without its marker heading" "no" "$([[ $body == *'## 개발자용 상세'* ]] && echo yes || echo no)"
has "page: the commit list is inside the fold" "${body#*<summary>}" "- second commit"
eq  "page: the fold is closed at the end" "</details>" "$(tail -n 1 <<<"$body")"
eq  "page: exactly one fold" "1" "$(grep -c '<details>' <<<"$body")"
rm -f "$commits"

# An unedited template must not be published.
res=$(nproblem 12 $'- 고친 점을 쉬운 말로 <<작성>>\n')
eq  "notes: a left-over placeholder fails" "1" "${res%%|*}"
has "notes: ... named" "$res" "<<"

# --- release_new_version_problem: may Cargo.toml's version become a release? (tags on stdin) ---
tags=$'v0.5.0\nv0.6.0-rc.updater\nv0.6.1\nv0.6.2\nv0.6.10-rc.main\nmetadata-v3'
vproblem() { # vproblem <version> <tags> -> "rc|reason"
  local out rc
  out=$(release_new_version_problem "$1" <<<"$2" 2>&1); rc=$?
  printf '%s|%s' "$rc" "$out"
}
eq  "new version: a patch above the last release passes" "0|" "$(vproblem 0.6.3 "$tags")"
eq  "new version: a minor above passes" "0|" "$(vproblem 0.7.0 "$tags")"
eq  "new version: compared as numbers, not text" "0|" "$(vproblem 0.6.10 "$tags")"
eq  "new version: candidate tags do not count as releases" "0|" "$(vproblem 0.6.3 $'v0.6.2\nv0.6.3-rc.main')"
eq  "new version: the first release passes" "0|" "$(vproblem 0.1.0 "")"
res=$(vproblem 0.6.2 "$tags")
eq  "new version: already tagged: refused" "1" "${res%%|*}"
has "new version: ... names the tag" "$res" "v0.6.2"
res=$(vproblem 0.6.1 "$tags")
eq  "new version: below the last release: refused" "1" "${res%%|*}"
has "new version: ... names the last release" "$res" "v0.6.2"
res=$(vproblem 0.5.9 $'v0.6.2\nv0.5.0')
eq  "new version: below, with tags out of order: refused" "1" "${res%%|*}"
res=$(vproblem 0.6 "$tags")
eq  "new version: not X.Y.Z: refused" "1" "${res%%|*}"
has "new version: ... shows it" "$res" "0.6"

# --- release_previous_stable_tag: where the commit list starts ---
repo=$(mktemp -d)
(
  cd "$repo" && git init -q . && git config user.email t@t && git config user.name t
  git commit -q --allow-empty -m a && git tag v0.5.0
  git commit -q --allow-empty -m b && git tag v0.5.1-beta && git tag v0.6.0-rc.x
  git commit -q --allow-empty -m c && git tag v0.6.0
  git commit -q --allow-empty -m d && git tag v0.6.1
)
eq "previous stable: skips candidates and betas" "v0.5.0" "$(cd "$repo" && release_previous_stable_tag v0.6.0)"
eq "previous stable: the one right before" "v0.6.0" "$(cd "$repo" && release_previous_stable_tag v0.6.1)"
eq "previous stable: none before the first" "" "$(cd "$repo" && release_previous_stable_tag v0.5.0)"
# The release workflow asks before it tags: the rc commit is a merge of main
# (which carries the last release) into an older rc.
(
  cd "$repo"
  git commit -q --allow-empty -m e
  main=$(git symbolic-ref --short HEAD)
  git checkout -q -b rc v0.5.0 && git commit -q --allow-empty -m old-rc
  git merge -q --no-ff -m 'main into rc' "$main"
)
eq "previous stable: an untagged commit gives its own last release" "v0.6.1" "$(cd "$repo" && release_previous_stable_tag "$(git -C "$repo" rev-parse rc^2)")"
eq "previous stable: an rc merge sees the release on main's side" "v0.6.1" "$(cd "$repo" && release_previous_stable_tag rc)"
# Candidate runs on main and may make a release commit that is no ancestor of main (a stamp): the
# next list must start at that release's tag all the same, not at an older tag on main.
repo2=$(mktemp -d)
(
  cd "$repo2" && git init -q . && git config user.email t@t && git config user.name t
  git commit -q --allow-empty -m a && git tag v0.5.0
  git commit -q --allow-empty -m b
  git checkout -q -b stamp && git commit -q --allow-empty -m "Release v0.5.1" && git tag v0.5.1
  git checkout -q - && git commit -q --allow-empty -m c
)
eq "previous stable: a release commit off main is found from a later main commit" "v0.5.1" "$(cd "$repo2" && release_previous_stable_tag HEAD)"
rm -rf "$repo2"
rm -rf "$repo"

eq "no unverified under pipefail" "ok" "$(bash -c 'set -eo pipefail; source ./release-lib.sh; printf "x\n" | rc_unverified; echo ok')"

# --- rc_unverified: "NOT VERIFIED" lines of commit messages, once each ---
log=$'Subject\n\nbody\nNOT VERIFIED: app gate -- no Windows\n\nother\n\nSecond\nNOT VERIFIED: cargo tauri dev on Windows\nNOT VERIFIED: app gate -- no Windows'
eq "lines, deduplicated" $'- app gate -- no Windows\n- cargo tauri dev on Windows' "$(rc_unverified <<<"$log")"
eq "none"                ""  "$(rc_unverified <<<$'Subject\n\nall good')"
wrapped=$'Subject\n\nNOT VERIFIED: cargo tauri dev on Windows (transparency, drag regions,\n  compact hover bar in the real window) -- Kade runs it.\n\nCo-Authored-By: X <x@y>'
eq "wrapped note joined" "- cargo tauri dev on Windows (transparency, drag regions, compact hover bar in the real window) -- Kade runs it." "$(rc_unverified <<<"$wrapped")"
trailer=$'NOT VERIFIED: app gate\nCo-Authored-By: X <x@y>\nClaude-Session: https://z'
eq "trailer ends a note" "- app gate" "$(rc_unverified <<<"$trailer")"
two=$'NOT VERIFIED: one\nNOT VERIFIED: two\nwraps'
eq "next note ends a note" $'- one\n- two wraps' "$(rc_unverified <<<"$two")"

# --- rc_changes: the list of what this merge brings into rc, never an empty section ---
# shellcheck disable=SC2016 # backticks are markdown, not substitutions
eq "commits listed"   $'- a (`1`)\n- b (`2`)' "$(printf -- '- a (`1`)\n- b (`2`)\n' | rc_changes)"
eq "nothing -> (없음)" "- (없음 -- 이전 후보와 같은 내용)" "$(printf '' | rc_changes)"
eq "blank lines only -> (없음)" "- (없음 -- 이전 후보와 같은 내용)" "$(printf '\n\n' | rc_changes)"

# --- the candidate flow's workflows (release-flow skill): what must stay true of them ---
workflows=../workflows
for f in release.yml release-checks.yml release-candidate.yml; do
  eq "old workflow $f is gone" "no" "$([ -e "$workflows/$f" ] && echo yes || echo no)"
done
eq "rc-lib.sh is gone" "no" "$([ -e ./rc-lib.sh ] && echo yes || echo no)"
# Test flags (src-tauri `test-env` feature): the signed shipping exe is built without them; one separate build has them.
eq "candidate builds the shipping exe once, without test-env" "1" "$(grep -c 'tauri-apps/cli@2 build --no-bundle$' "$workflows/candidate.yml")"
eq "no workflow builds the app with --config" "0" "$(cat "$workflows"/*.yml | grep -c 'tauri-apps/cli@2 build .*--config')"
eq "the shipping build line carries no test flags" "0" "$(grep 'tauri-apps/cli@2 build --no-bundle$' "$workflows/candidate.yml" | grep -c 'test-env')"
eq "candidate builds one test-env exe" "1" "$(grep -c 'tauri-apps/cli@2 build .*--features test-env' "$workflows/candidate.yml")"
eq "promote never builds or mentions test-env" "0" "$(grep -c 'test-env\|tauri-apps/cli' "$workflows/promote.yml")"
eq "only candidate signs the exe" "1" "$(grep -l 'signer sign .*resonance-stream\.exe' "$workflows"/*.yml | wc -l | tr -d ' ')"
eq "promote holds no signing secret" "0" "$(grep -c 'secrets\.' "$workflows/promote.yml")"
eq "candidate signs the exe and the DLL with the final version" "2" "$(grep -c 'signer sign --app-version "$VERSION"' "$workflows/candidate.yml")"
eq "promote never promotes the test-env exe" "0" "$(grep -c -- '-test' "$workflows/promote.yml")"
# The real-app smoke test is slow: a pull request starts it only through bridge-smoke-pr.yml, which calls it when the
# change can break it; bridge-smoke.yml itself has no pull_request and no push trigger. Candidate calls it once and the tag waits for it.
eq "smoke test has no pull_request trigger" "0" "$(grep -c '^  pull_request' "$workflows/bridge-smoke.yml")"
eq "smoke test has no push trigger" "0" "$(grep -c '^  push' "$workflows/bridge-smoke.yml")"
eq "smoke test has one workflow_dispatch" "1" "$(grep -c '^  workflow_dispatch' "$workflows/bridge-smoke.yml")"
eq "smoke test has one workflow_call" "1" "$(grep -c '^  workflow_call' "$workflows/bridge-smoke.yml")"
pr="$workflows/bridge-smoke-pr.yml"
eq "bridge-smoke-pr.yml exists" "yes" "$([ -f "$pr" ] && echo yes || echo no)"
eq "smoke (PR): one pull_request trigger" "1" "$(grep -c '^  pull_request:' "$pr" 2>/dev/null)"
eq "smoke (PR): no push or schedule trigger" "0" "$(grep -c '^  push\|^  schedule' "$pr" 2>/dev/null)"
eq "smoke (PR): no paths filter (a filtered check would not report)" "0" "$(grep -c '^ *paths:' "$pr" 2>/dev/null)"
eq "smoke (PR): permissions {} at the top" "1" "$(grep -c '^permissions: {}' "$pr" 2>/dev/null)"
eq "smoke (PR): it has a checkout" "1" "$(grep -c 'actions/checkout' "$pr" 2>/dev/null)"
eq "smoke (PR): every checkout drops credentials" "1" "$(grep -c 'persist-credentials: false' "$pr" 2>/dev/null)"
eq "smoke (PR): calls bridge-smoke.yml once" "1" "$(grep -c 'uses: \./\.github/workflows/bridge-smoke\.yml' "$pr" 2>/dev/null)"
eq "smoke (PR): the result job always runs" "1" "$(grep -c 'if: \${{ always() }}' "$pr" 2>/dev/null)"
eq "smoke (PR): a new push cancels the old run" "1" "$(grep -c 'cancel-in-progress: true' "$pr" 2>/dev/null)"
eq "smoke (PR): its concurrency group differs from the called workflow's" "differs" "$(a=$(grep -m1 '^  group:' "$pr" 2>/dev/null); b=$(grep -m1 '^  group:' "$workflows/bridge-smoke.yml"); if [ -n "$a" ] && [ "$a" != "$b" ]; then echo differs; else echo same; fi)"
eq "auto-merge listens to the smoke (PR) workflow" "1" "$(grep -c '^    workflows: .*"Real-app smoke (PR)"' "$workflows/auto-merge.yml")"
eq "auto-merge requires the smoke (PR) result" "1" "$(grep -c '^        real-app smoke (PR)$' "$workflows/auto-merge.yml")"
eq "candidate calls the smoke test once" "1" "$(grep -c 'uses: \./\.github/workflows/bridge-smoke\.yml' "$workflows/candidate.yml")"
eq "the rc tag waits for the smoke test" "1" "$(grep -c 'needs: \[check, files, smoke\]' "$workflows/candidate.yml")"
# Decision D-3: the pipeline steps keep running after one fails (each has its own data folder), but the job still fails, so a release is blocked.
smoke_steps() { # smoke_steps: "<name> <guarded|bare>" for every "over the bridge" step of bridge-smoke.yml
  awk '/^      - name: /{ if (n) print n, (g ? "guarded" : "bare"); n=""; g=0 }
       /^      - name: .*over the bridge/{ n=$0; sub(/^      - name: /, "", n); gsub(/ /, "_", n) }
       n && /^        if: \$\{\{ !cancelled\(\) \}\}$/{ g=1 }
       END{ if (n) print n, (g ? "guarded" : "bare") }' "$workflows/bridge-smoke.yml"
}
eq "smoke test has eight pipeline steps" "8" "$(smoke_steps | wc -l | tr -d ' ')"
eq "every pipeline step runs even after another failed" "0" "$(smoke_steps | grep -c ' bare$')"
eq "smoke test never swallows a failure" "0" "$(grep -c '^ *continue-on-error' "$workflows/bridge-smoke.yml")"
eq "the prerelease has no test-env exe asset" "0" "$(grep -c -- '-test\.exe' "$workflows/candidate.yml")"
eq "only the smoke test downloads the test-env exe" "0" "$(grep -c 'path: testexe' "$workflows/candidate.yml")"

# --- the in-game DLL (R8): built first, pinned into the shipping exe, checked, never signed or re-hashed ---
# block <file> <job>: the lines of one top-level job of a workflow
block() { awk -v job="  $2:" '/^  [a-z-]+:$/{ on = ($0 == job) } on' "$1"; }
ci_app=$(block "$workflows/ci.yml" app)
cand_build=$(block "$workflows/candidate.yml" build)
cand_testexe=$(block "$workflows/candidate.yml" testexe)
overlay=../../src-tauri/tauri.ingame.conf.json
eq "ci: the app job runs just ingame-check once" "1" "$(grep -c 'run: just ingame-check$' <<<"$ci_app")"
eq "ci: the app job runs just ingame-build once" "1" "$(grep -c 'run: just ingame-build$' <<<"$ci_app")"
eq "ci: ingame-check and ingame-build run only in the app job" "2" "$(grep -c 'run: just ingame-' "$workflows/ci.yml")"
eq "ci: the app job is the Windows one" "1" "$(grep -c 'runs-on: windows-latest' <<<"$ci_app")"
eq "ci: the abort guard is proven" "1" "$(grep -c -- "grep -F -- '--profile ingame' guard.log" <<<"$ci_app")"
eq "ci: the packaging check's tests run once" "1" "$(grep -c 'check-ingame-package.test.sh' "$workflows/ci.yml")"
build_line=$(grep -n 'run: just ingame-build$' "$workflows/candidate.yml" | cut -d: -f1)
ship_line=$(grep -n 'tauri-apps/cli@2 build --no-bundle$' "$workflows/candidate.yml" | cut -d: -f1)
build_job_line=$(grep -n '^  build:$' "$workflows/candidate.yml" | cut -d: -f1)
eq "candidate: the DLL is built after the build job starts and before the app" "yes" "$([ "${build_line:-0}" -gt "${build_job_line:-0}" ] && [ "${build_line:-0}" -lt "${ship_line:-0}" ] && echo yes || echo no)"
eq "candidate: the DLL is built once" "1" "$(grep -c 'run: just ingame-build$' <<<"$cand_build")"
eq "candidate: the app build requires the DLL" "1" "$(grep -c "RESONANCE_INGAME_REQUIRED: '1'" "$workflows/candidate.yml")"
eq "candidate: the app build is told the DLL's path" "1" "$(grep -c 'RESONANCE_INGAME_DLL:' "$workflows/candidate.yml")"
eq "candidate: the test-env build has no DLL env" "0" "$(grep -c 'RESONANCE_INGAME' <<<"$cand_testexe")"
eq "candidate: the packaging check runs once, in the build job" "1" "$(grep -c 'check-ingame-package.sh' <<<"$cand_build")"
eq "candidate: the packaging check runs once in all" "1" "$(grep -c 'bash .github/scripts/check-ingame-package.sh' "$workflows/candidate.yml")"
eq "overlay: the file is gone" "no" "$([ -e "$overlay" ] && echo yes || echo no)"
eq "overlay: nothing refers to tauri.ingame" "0" "$(cat "$workflows"/*.yml ../../package.bat | grep -c 'tauri.ingame')"
eq "tauri.conf.json has no static DLL mapping" "0" "$(grep -c 'resonance_ingame' ../../src-tauri/tauri.conf.json)"
eq "the test-env build has no --config" "1" "$(grep -c 'build --no-bundle --features test-env$' "$workflows/candidate.yml")"
# --- the DLL on the stable path (F-R8a-1): signed like the exe in Candidate, listed in SHA256SUMS, carried and re-checked by Promote ---
sha_line='sha256sum "$exe" "$exe.sig" "$dll" "$dll.sig" > SHA256SUMS'
eq "SHA256SUMS lists the exe, the DLL and their signatures" "1" "$(grep -cF -- "$sha_line" "$workflows/candidate.yml")"
eq "no workflow builds the DLL outside the recipe, or uses signtool" "0" "$(cat "$workflows"/*.yml | grep -c 'cargo build.*resonance-ingame\|signtool')"
eq "the DLL is signed once, in candidate.yml only" "1" "$(cat "$workflows"/*.yml | grep -c 'signer sign .*resonance_ingame\.dll')"
eq "... and that is candidate.yml" "1" "$(grep -c 'signer sign .*resonance_ingame\.dll' "$workflows/candidate.yml")"
eq "promote never builds or signs" "0" "$(grep -c 'cargo build\|signer sign' "$workflows/promote.yml")"
eq "promote names the DLL file only on the dll= line of publish" "1" "$(grep -c -- '-ingame\.dll' "$workflows/promote.yml")"
eq "candidate names the DLL file only on the dll= line of tag (comments aside)" "1" "$(grep -v '^ *#' "$workflows/candidate.yml" | grep -c -- '-ingame\.dll')"
eq "the prerelease carries the DLL and its signature" "1" "$(grep -cF 'gh release create "$RC" "$exe" "$exe.sig" "$dll" "$dll.sig" SHA256SUMS latest.json' "$workflows/candidate.yml")"
eq "the stable release carries the DLL and its signature" "1" "$(grep -cF 'gh release create "$FINAL" "$exe" "$exe.sig" "$dll" "$dll.sig" SHA256SUMS latest.json' "$workflows/promote.yml")"
eq "candidate: the hard-coded exe asset name appears once (tag)" "1" "$(grep -c '^ *exe="srchat.exe"$' "$workflows/candidate.yml")"
eq "promote: the hard-coded exe asset name appears once (publish)" "1" "$(grep -c '^ *exe="srchat.exe"$' "$workflows/promote.yml")"
eq "candidate: the hard-coded DLL asset name appears once (tag)" "1" "$(grep -c '^ *dll="srchat-\$FINAL-ingame.dll"$' "$workflows/candidate.yml")"
eq "promote: the hard-coded DLL asset name appears once (publish)" "1" "$(grep -c '^ *dll="srchat-\$FINAL-ingame.dll"$' "$workflows/promote.yml")"
eq "candidate and promote take the name from release_dll_asset in files" "1 2" "$(grep -c 'dll=\$(release_dll_asset "\$FINAL")' "$workflows/candidate.yml") $(grep -c 'dll=\$(release_dll_asset "\$FINAL")' "$workflows/promote.yml")"
eq "candidate verifies the exe and the DLL the way the app will" "2" "$(grep -c 'example verify_update' "$workflows/candidate.yml")"
eq "promote verifies the exe and the DLL" "2" "$(grep -c 'example verify_update' "$workflows/promote.yml")"
eq "promote re-proves the exe's pin on the files it publishes" "1" "$(grep -c 'release_pin_problem' "$workflows/promote.yml")"
eq "candidate proves the pin on the files it publishes" "1" "$(grep -c 'release_pin_problem' "$workflows/candidate.yml")"
eq "promote downloads four patterns and SHA256SUMS" "5" "$(grep -o -- '--pattern' "$workflows/promote.yml" | wc -l | tr -d ' ')"
eq "latest.json gets the DLL url in both" "2" "$(cat "$workflows/candidate.yml" "$workflows/promote.yml" | grep -c 'release_dll_url')"
eq "the ingame-dll artifact lists the DLL signature" "1" "$(grep -c '^ *target/x86_64-pc-windows-msvc/ingame/resonance_ingame.dll.sig$' "$workflows/candidate.yml")"
eq "no workflow line mentions target/release/ingame" "0" "$(cat "$workflows"/*.yml | grep -c 'target/release/ingame')"
eq "the DLL is signed from the ingame profile path" "1" "$(grep -c 'signer sign .*target/x86_64-pc-windows-msvc/ingame/resonance_ingame\.dll' "$workflows/candidate.yml")"

echo
if [ "$fails" -eq 0 ]; then echo "all passed"; else echo "$fails failed"; exit 1; fi
