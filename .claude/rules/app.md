---
paths:
  - "src-tauri/**"
---

## Conventions (app crate)

- **Tauri commands are `pub` and reach `generate_handler!` through the crate-root
  `pub use <module>::*`.** A new command module needs both. A private `use` of the same
  name in a module shadows its glob re-export (rustc warns) — the item then silently
  stops being exported; call it by path instead.
  48 commands (`commands!` in `crates/types/src/ipc.rs`; the test
  `the_backend_registers_exactly_the_commands_listed_here` fails when that list and
  `generate_handler!` differ).

- **The test bridge (`bridge/live.rs`) never calls a `#[tauri::command]`.** A command the
  bridge also runs keeps its body in a plain function beside it that takes `&AppHandle`
  (`get_chat_history` -> `chat_history`); the command and the bridge both call that. The
  bridge's commands run on one async task, so an async function is awaited, never `block_on`.
  The test `the_bridge_calls_no_tauri_command` fails on a bridge arm that calls a command.

- **Events are emitted with `resonance_types::ipc::event::*`, never a string literal.** A new
  event gets its constant there, a place in `event::ALL` (the ui listens to each one) and an entry
  in the test `the_event_names_are_the_ones_on_the_wire`; a new command's struct also goes in
  `ipc.rs` (see `.claude/rules/ui.md`).

- **Favorites change only through `save_favorites`** (`FavoritesState`, then the
  `favorites-changed` event reaches every window); `save_config` keeps the stored ones and
  ignores the ones in its payload. A popup window (`open_popup`) saves only what it owns,
  never the whole config -- its copy of the settings may be older than the main window's.

## Updates and remote metadata

- **The `.old` exe:** an update renames the running exe to `<exe name>.old` (`install_swap`; Windows will not delete a running exe). Every start deletes it on a background thread (`clean_up_old_exe`, `remove_old_exe`, 20 tries, 500 ms apart, for the old process still shutting down); a failure is logged and tried again on the next start. A test run (`--data-dir`) leaves it, the runbook reads it.
- **Remote metadata:** a public gist (`downloader/gist.rs`) carries model/dictionary versions and the custom dictionary; the app's own
  update comes from the newest stable release's `latest.json` (see `.claude/rules/release.md`), checked against signing keys built into
  the app. The gist's `app` entry is ignored (kept for copies that predate the signed updater, the 0.6.0 bridge release). Public URLs, not secrets.
- **The signed metadata's model is its `model_hy` entry (D-38):** `pick_model_for_this_app` (end of `verify_metadata`) moves it into
  `model`; a file without it fails with `NoModelForThisApp` (no model, no dictionary update). Its own `model` key (Gemma 1.1.0) is for 0.6.2-0.6.6.
- **A model swap is a new `metadata-v<N>` tag** (Kade pushes it on the merge commit, D-28), **never an edit of an existing tag:**
  `model_hy` gets a new version number first (the update check compares with `!=`).

## Layout (src-tauri/)

```
src-tauri/            app crate (resonance-stream, lib resonance_stream_lib)
  src/lib.rs            module list, crate-root re-exports, run() — start-up wiring only
  src/events.rs         inject_system_message / store_and_emit: emit to UI + keep history
  src/commands.rs       history + translator commands; window.rs, tray.rs, shortcut.rs
  src/protocol/types.rs AppState and backend-only types; re-exports resonance-types
  src/services/         owner.rs (Services: who runs, the one start/stop/restart) sniffer/ (sockets, workers)
                          translator/ (llama server) downloader/ (ingame_module.rs: the DLL download)
  src/ingame/           chat sending: mod.rs (send_chat, game_clients, apply_setting, shutdown), pin.rs (the DLL's SHA-256 from build.rs), win/ (loader, pipe server, WinHost; Windows only)
  src/config/ src/io/   config + metadata persistence, archive writer
```

## Chat sending and the in-game DLL

- **Only the pinned DLL, from APPDATA per version:** `%APPDATA%\com.enjay.srchat\bin\ingame\<version>\resonance_ingame.dll`
  (`module_dir`, `crates/core/src/ingame_fetch.rs`); the app never loads from beside the exe. It is hashed through
  the handle the app holds open and compared with the build's pin before the load; no pin or a mismatch means no load.
  The debug-build path override (`pin::dll_path_override`) is a dev convenience.
- **Folder rename (srchat):** the data and config folders were `com.enjay.bpsr.resonance-stream` before the identifier became `com.enjay.srchat`; a first plugin (`legacy-dirs`, `app_dirs::migrate_legacy`, `data_dir_migration`) moves them before the windows exist. A DLL held open by a running game keeps its folder from being renamed: the rest moves entry by entry and `bin` stays behind (logged).
- **The DLL is downloaded on opt-in** (`downloader/ingame_module.rs`, `ensure_module`): when the setting turns on, at
  start-up with it on, and when a send finds no file (`SendError::DllDownloading`). The release is the app's own tag
  when its `SHA256SUMS` lists the DLL with the exe's pin, else the newest matching `-rc.<N>` prerelease
  (`resolve_tag`). It checks the pin, then the `.sig` with the app's keys, then moves the folder in whole; other
  versions' folders are removed. One run at a time; turning the setting off cancels it.
- **Only with `ingame_send` on** (off by default), **only into the game's process**: `pick_game`, and
  the pipe accepts only the game's pid. The pipe exists before the load. No chat text in logs.
- `send_chat` is `#[tauri::command(async)]` (it blocks for seconds). Pure logic goes in
  `crates/core/src/ingame_send.rs`; `ingame/win/` holds only Win32 calls. `pin` and `win` stay
  private, so `pub use ingame::*` exports only the command.

## Capture and translator

- **Capture:** raw socket with `SIO_RCVALL` (`windows-sys`,
  `src-tauri/src/services/sniffer/network.rs`). Needs **Administrator**. Port 5003
  carries chat. No Npcap / WinDivert.
- **Translation:** llama.cpp server (Vulkan build, downloaded at runtime from this
  repo's releases) on `127.0.0.1:8080`, or a free port if 8080 is taken; only the PID the
  app started is ever killed. Pre/post-processing in `crates/core/src/text.rs`.
