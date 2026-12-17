---
paths:
  - ".github/workflows/candidate*.yml"
  - ".github/workflows/promote.yml"
  - "scripts/release*.py"
  - "scripts/test_release.py"
  - "release-notes/**"
  - ".github/scripts/release-lib*.sh"
  - ".github/scripts/check-release-feed.sh"
---

# Release rules

Releases follow the global `release-flow` skill (D-33, D-34). Here: Candidate runs on `main`, and the version in `Cargo.toml`
`[workspace.package]` is a floor: at or below the latest final tag, the release is that tag's next patch, stamped by Candidate; the notes are `release-notes/v<version>.md` (copy `TEMPLATE.md`); the helpers
are `scripts/release.py` (tests: `python3 -m unittest discover -s scripts -p 'test_*.py'`) and
`.github/scripts/release-lib.sh`.

**The signed exe and the signed DLL are built once, in Candidate, which alone holds the signing secrets**
(`TAURI_SIGNING_PRIVATE_KEY`, `..._PASSWORD`). The exe carries the final version and no test flags; the
`test-env` exe exists only as a workflow artifact for the smoke test and is in no release. Candidate builds the
DLL first (`just ingame-build`), pins its hash into the exe, proves the shipped DLL is the pinned one, then signs
it like the exe (same key), verifies it, and lists the exe (`srchat.exe`, no version in the name: an in-app update keeps the file name, and GitHub rewrites non-ASCII asset names), the DLL (`srchat-v<version>-ingame.dll`,
`release_dll_asset`) and both `.sig` in `SHA256SUMS`; the prerelease's `latest.json` carries `ingame_url` and
`ingame_signature`. Promote downloads the four files (an rc made before the DLL was signed fails early: run
Candidate again), checks `SHA256SUMS` lists exactly those names and the signatures against the app's public keys,
re-proves the pin, reuses the exe, the DLL and their `.sig` without a rebuild, and writes only the stable
`latest.json` (`ingame_url` and `ingame_signature` both or neither, `release_manifest`): the app installs an
update only if a key in `TRUSTED_UPDATE_KEYS` (`crates/core/src/update_signature.rs`) signed those bytes for that
version, and the feed's URL is not part of that. The app ignores `ingame_url`/`ingame_signature`: it
downloads the DLL from the release by tag (see `.claude/rules/app.md`). The feed check
(`check-release-feed.sh`) fails when the DLL files and those two fields disagree. The private keys are never
committed; the backup key stays offline.
The prerelease's `latest.json` is the candidate-channel entry: try it with `--feed-url` on a test-env build.

**Build-time settings come from repository variables.** `GUILD_RELAY_BROKER_URL` (the guild
relay's default broker, `gh variable set`) is read with `option_env!` when the app compiles; `ci.yml`
and `candidate.yml` pass it to every job. A build without it (`package.bat`, `cargo tauri dev`) has no
default broker: set the variable in that shell to match a release.

**Never publish a stable release by hand.** Every installed app reads
`releases/latest/download/latest.json`; a hand-made release (no `latest.json`, another exe) or a
candidate that is not a prerelease becomes "latest" and updates silently stop. `promote.yml` reads the
live feed back, and `release-feed-check.yml` watches it (daily, and when a person publishes, edits or
deletes a release); both run `.github/scripts/check-release-feed.sh`. A red run means users get no
update: delete the hand-made release or mark it prerelease, then run Promote again.

**Release notes: simple for users, detailed for maintainers.** `release-notes/v<version>.md` has two
layers. Above `## 개발자용 상세` is the **user summary**: one short Korean line per change, ending in a noun
(`- 길드 채팅 디스코드 전송 기능 추가`), not sentences; at most 12 lines, no
commit subjects, PR numbers, file or function names, no English. It is what the update dialog shows
(`latest.json`'s `notes`) and the top of the release page. Below is the **maintainer detail**, shown
collapsed on the release page with the commit list since the previous stable tag. Candidate and Promote
refuse a missing file, an empty or over-long summary, a line without Korean or a `<<작성>>` placeholder
(`release_notes_problem`). The update dialog's notes box scrolls, so a long note cannot hide its buttons.
Prerelease notes are for the tester and keep their own format.
