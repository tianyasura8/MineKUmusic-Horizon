# Stage 2 Architecture & Concurrency Design

This document describes the Stage 2 skeleton architecture of `minekumusic` (MineKUmusic native port for Horizon 26.3).

## 1. Module map

| Path | Responsibility |
|---|---|
| `src/lib.rs` | `#[mod_api::horizon_mod]` entry (`MineKumusicMod`), `Hooks` methods, translation registration, tick scheduling, raw packet routing, mod screen input/render wiring |
| `src/error.rs` | Unified `Error` enum + `Result<T>`; non-cancellation failures are recoverable `Result`s, never panics |
| `src/bus.rs` | Bounded non-blocking `InboxSender` (`try_send` on workers) + `InboxReceiver::drain(max)` (limited drain on main thread), `CancelToken` |
| `src/workers.rs` | Fixed-size `WorkerPool` (4 threads, 256 job queue): non-blocking `submit` (`Err(QueueFull)` when full), per-task `CancelToken`, panic isolation via `catch_unwind`, non-blocking `shutdown`/`Drop` (never `join` on the main thread) |
| `src/config/catalog.rs` | Exact `@ModuleMeta` / `@ModuleValue` metadata for the 4 upstream modules (`NeteaseMusic`, `Lyrics`, `DynamicIsland`, `SongCard`) — **85 settings** with exact min/max/default/decimals |
| `src/config/color.rs` | Line-equivalent port of `ColorValue.kt` (`#RRGGBB`, `RRGGBB`, `#RGB` parse → uppercase `#RRGGBB`) |
| `src/config/tree.rs` | JSON tree `{ "<Module>": { "enabled": bool, "values": {...} } }` compatible with upstream `config.json`; per-field sanitization and skip-on-error semantics |
| `src/config/store.rs` | `config/dangomusic/config.json` path layout, `.tmp` + atomic `rename` writes, `last_saved` string dedup (no disk write when unchanged), corrupt/oversized file fallback |
| `src/config/runtime.rs` | `ConfigController` state machine on the main thread: background load → apply module states at tick >= 3 → background save (10-tick debounce on edits + 40-tick periodic check + exit flush on a detached thread) |
| `src/module_state.rs` | `ModuleRegistry` matching `Module.kt` enabled-change semantics (`if (field == value) return`) and fresh-install `enabledByDefault` behavior |
| `src/network/mod.rs` | `play_raw` registration for `dangomusic:channel` and `dangomusic:party` (`version = "1"`), bounded per-channel inbound byte queues (max 128 frames/channel, 1 MiB frame cap, drop counters) |
| `src/ui/mod.rs` | Pure layout/hit-test functions + `DrawContext` rendering of the interactive skeleton screen with smooth toggle/hover animation and live diagnostics |

## 2. Main-thread non-blocking guarantees

- **No disk I/O on the main thread**: `ConfigStore::load` and `save_tree_if_changed` are only ever called inside `WorkerPool` closures or the detached `minekumusic-exit-save` thread spawned at `client_stopping`.
- **No network I/O on the main thread**: HTTP clients (`ureq`) and stream decoders (`symphonia`) in Stage 3 will run exclusively on background threads. `ureq` calls in Stage 3 will set explicit connect/read timeouts and check `CancelToken` between read chunks.
- **Bounded queues everywhere**: worker job queue (256), main-thread event inbox (1024, drained ≤256 per tick), network inbound queues (128 per channel, ≤1 MiB/frame). Overload drops or defers rather than blocking or growing unboundedly.
- **Locks never wrap I/O or `host` calls**: `Mutex<MainState>` guards only in-memory state transitions. Any `host` method call (e.g. `mod_screen_open`, `mod_screen_close`, `instance_dir`, `all_keybinds`) happens **outside** the mutex lock, preventing host-reentrancy deadlocks.
- **No joins on shutdown**: `WorkerPool::shutdown` sets an `AtomicBool` and drops the `SyncSender`; idle workers exit within ≤20 ms (`recv_timeout`). Exit config persistence runs on its own detached thread serialized behind the `last_saved` mutex so the newest snapshot is always the last write.

## 3. SDK API alignment (verified against `c666da0` sources and compiled with `cargo +1.99.1 check`)

- Entry macro `#[mod_api::horizon_mod]` generates `hooks() -> Box<dyn mod_api::Hooks>` requiring `Default`. All helper methods live in a separate plain `impl` block so the macro does not treat them as hook subscriptions.
- Key binding: `Registrar::register_key_mapping(KeyRegistration::new("open_music", "key.keyboard.m").label(...).category(...))`. Triggered via `Hooks::input_key` matched against `ClientHost::all_keybinds()` (so player rebinding in Options → Controls is respected). Opening from gameplay only happens when `host.current_screen().is_none()`, matching upstream's `mc.screen == null` rule.
- Mod screen: `host.mod_screen_open("minekumusic")` / `host.mod_screen_close("minekumusic")` (`#[access(ClientSetup)]`). Screen hooks identify our window via `host.mod_screen() == Some("minekumusic")`. Esc is left to vanilla's native mod-screen close; pressing our hotkey inside our screen sets a lock-free `pending_close` flag consumed in `client_tick_pre` (because screen hooks receive `&dyn ClientHost` while `mod_screen_close` needs `&mut`).
- Vanilla BGM hook: `Hooks::music` fades `event.volume` to `0.0` when `playback_active` is set (Stage 3 audio engine sets this when music is playing).
- Instance directory: resolved in `Hooks::register` via `cx.instance_dir()` (`InstanceDirectory::Unix(Vec<u8>)` / `Windows(Vec<u16>)` → lossless `PathBuf` via `OsString` encoding extensions), avoiding `ConfigHost::instance_dir()`'s `#[access(WorldOnly)]` restriction so the title screen also reads/writes config normally.

## 4. Packaging & manifest compliance

- `horizon-mod.toml`: `api = "0.2"`, `capabilities = ["registries"]`, `side = "client"`, `license = "GPL-3.0-only"`, pinned `[native]` `game`/`horizon`/`mixins`.
- `Cargo.toml`: exact dependency versions; `horizon-mod-api` via relative `.horizon/sdk/api/crates/horizon-mod-api` path only; no `[features]` table, no `build.rs` (`build = false`), no `build-dependencies`, no `[patch]`/`[replace]`/`[workspace]`, no git/registry overrides, no `.cargo/config.toml` in mod root.
- `Cargo.lock`: generated and validated with official `horizon-launcher native-lock` (all registry packages carry SHA-256 checksums). It is committed to git and packed into `.hmod`.
- Root files inside `.hmod` are restricted to `horizon-mod.toml`, `icon.png` (original artwork, 256×256 RGBA PNG, ~11 KB), `Cargo.toml`, `Cargo.lock`, `src/**/*.rs`, `README*`, `LICENSE`, and `NOTICE`.
