# Port: MineKUmusic for Horizon

- Original: MineKUmusic (mod id `dangomusic`), version 1.9.6, commit `e364a9c85a14a9b8c97fab6ec712bc13d5b14bd5`, Fabric / NeoForge for Minecraft 26.1–26.4, https://github.com/kuxiaole/MineKUmusic
- Licence: code GPL-3.0-only / icon original artwork for this port / Inter fonts OFL (not bundled) -> publishable (GPL-3.0-only with source, copyright and notices)
- Horizon pin: c666da0ce8ba97d5542e9d321d40f9df10455e29 (Minecraft `26.3`, mixins `4b21053b491513f3991272cca1898e39889de06c`)
- Shape: native (`side = "client"`, `capabilities = ["registries"]`, source `.hmod` package)
- Scope of this version: stage-2 scaffolding plus Stage 3 module **M1** (core data models, queue semantics, party track codec, config runtime sync and the full LRC/YRC/KRC/QRC lyric parsing/timing engine).

Evidence tags: `observed:` (read from upstream source or running behaviour), `data:` (upstream config/protocol data formats), `docs:` (SDK source or documentation). No row is marked `done` because no row has yet been proven through `FakeHost` hook tests or a real game session (`played:`).

## Behaviour

| ID | Behaviour | Evidence | Horizon home | Proof | Status |
|---|---|---|---|---|---|
| B1 | Mod entry point, `M` key mapping via Controls settings and open test panel | `observed:` upstream key binding opens `MusicScreen` on `M`; key is rebindable in game settings | `#[mod_api::horizon_mod]` Hooks impl + `register_key_mapping` in `src/lib.rs` | | coded |
| B2 | Raw custom payload channels `dangomusic:channel` and `dangomusic:party` declared with `play_raw` for byte-level wire compatibility with official Paper/Folia/Velocity plugin | `data:` upstream `PayloadTypeRegistry` channels `dangomusic:channel` and `dangomusic:party` | `src/network/mod.rs` registrar + bounded inbound queue (`rule:routes_known_channels_and_rejects_unknown`, `rule:enforces_size_and_capacity_bounds`) | rule:routes_known_channels_and_rejects_unknown rule:enforces_size_and_capacity_bounds | coded |
| B3 | Non-blocking fixed worker pool and main-thread inbox (`try_send`, queue-full drop, cancellation tokens, panic isolation, non-blocking drop) | `observed:` upstream uses background threads/coroutines for HTTP, decoding and IO; game render/tick thread must never block | `src/workers.rs` + `src/bus.rs` | rule:queue_full_never_blocks_caller rule:panicking_task_does_not_kill_worker_threads rule:cancel_token_stops_long_loop_and_shutdown_is_non_blocking rule:bounded_channel_drops_when_full_without_blocking | coded |
| B4 | Byte-layout-compatible `config/dangomusic/config.json` read/write with 85 settings across 4 modules (`NeteaseMusic`, `Lyrics`, `DynamicIsland`, `SongCard`) | `data:` upstream Gson JSON layout and `@ModuleValue` annotations; 85 settings | `src/config/*` (`catalog`, `tree`, `store`, `runtime`, `color`) | rule:catalog_matches_upstream_counts_and_names rule:json_layout_matches_gson_structure rule:full_async_config_lifecycle_completes_without_main_thread_io | coded |
| B5 | Config sanitisation and persistence safety: NaN rejection, int truncation/clamp, `#RRGGBB` uppercase, atomic `.tmp` rename, skip unchanged writes, fallback on corrupt file | `data:` upstream Gson handling and defaults; corrupt files must not crash the client | `src/config/store.rs`, `src/config/catalog.rs` | rule:corrupt_file_falls_back_to_defaults_and_can_be_overwritten rule:atomic_save_skips_unchanged_and_reloads_values rule:float_sanitizer_rejects_nan_and_clamps rule:parses_upstream_supported_formats | coded |
| B6 | Module toggle state semantics (`setEnabled` fires only on change; saved tree vs defaults at tick 3; 40-tick save check with debounce) | `observed:` upstream `Module` toggle and config load timing | `src/module_state.rs`, `src/lib.rs` | rule:enabled_setter_fires_only_on_change_like_upstream rule:fresh_vs_saved_tree_apply_rules_match_upstream | coded |
| B7 | Interactive stage-2 test settings panel with animated hover and toggle interpolation (not the final `MusicScreen`) | `assumed:` temporary scaffold UI for testing tick/render/input/save pipeline before stage 3 replaces it with the real player UI | `src/ui/mod.rs` `mod_screen` + `DrawContext` | rule:layout_rows_do_not_overlap_and_buttons_stay_inside_panel rule:visual_state_converges_smoothly_toward_toggle_targets | adapted |
| B8 | Core data model (`Track`/`NeteaseTrack` with simpleSong/cloud parsing, `Playlist`, `Artist`, `MusicSource`, `AudioQuality` fallback chains, `stable_id`, `hash33`, queue state machine, party track codec, config runtime hot-sync snapshot, scoped track load progress) ported 1:1 | `data:` upstream `SourceModels.kt`, `AudioQuality.kt`, `NeteaseTrack.kt`, `MusicPlayer.kt`, `PartyTrackCodec.kt`, `TrackLoadProgress.kt` | `src/music/model.rs`, `queue.rs`, `party_codec.rs`, `quality.rs`, `settings.rs`, `track_progress.rs` | rule:netease_json_standard_and_simple_song_cloud_parsing rule:party_rejects_malformed_identifiers_and_negative_duration rule:queue_insert_next_dedups_and_keeps_current_position rule:settings_snapshot_tracks_config_tree_changes_and_revision rule:scoped_progress_restores_after_nested_and_panic_and_is_thread_local | coded |
| B9 | NetEase Cloud Music API: search, song detail, song URL, lyrics, login (QR code via ZXing-equivalent `qrcode` matrix), cookie persistence, weapi/eapi crypto | `observed:` upstream `common/sources` NetEase provider and AES/RSA weapi signing | planned `src/sources/netease.rs` on `src/workers.rs` (ureq) | | todo |
| B10 | QQ Music API: search, stream URL, lyrics, auth/cookie handling | `observed:` upstream `common/sources` QQ provider | planned `src/sources/qq.rs` on `src/workers.rs` (ureq) | | todo |
| B11 | Kugou Music API: search, stream URL, lyrics, signing | `observed:` upstream `common/sources` Kugou provider | planned `src/sources/kugou.rs` on `src/workers.rs` (ureq) | | todo |
| B12 | Audio decoding (MP3, FLAC, Ogg/Vorbis), HTTP streaming with cache and prefetch, non-blocking playback, seek, pause/resume, volume | `observed:` upstream jlayer / jorbis / FlacReader audio pipeline | Symphonia sub-crates (mp3/flac/ogg/vorbis) + `cpal` 0.16 dedicated output stream; planned `src/audio/` | | todo |
| B13 | DSP chain: 10-band equaliser, playback speed/pitch, ambience, room reverb, audio visualiser spectrum data | `observed:` upstream audio processing settings and spectrum visualiser | planned `src/audio/dsp.rs` pure-Rust DSP with rule tests | | todo |
| B14 | Lyrics engine: LRC, YRC (with drift repair), KRC (XOR+zlib+type1 translation), QRC (upstream non-standard DES+zlib+XML entities) parsing, translation alignment, CJK/fullwidth `LyricSplit` line splitting, per-character timing for karaoke/word-pop, binary-search current line. Offline fetch orchestration (HTTP endpoints & cloud lookup fallback) belongs to M2 source APIs; rendering/offset hooks belong to M5 | `data:` upstream `LyricsProvider.kt`, `SourceLyrics.kt`, `NeteaseLyrics.kt`, `KugouLyrics.kt`, `QqLyrics.kt`, `LyricsModule.kt` (`splitWords`/`charTimes`) | `src/lyric/` (`mod`, `lrc`, `yrc`, `krc`, `qrc`, `netease_json`, `split`, `timing`) | rule:lrc_multi_tags_fractions_credits_and_sorting rule:repair_yrc_switches_to_lrc_after_three_drifted_lines rule:krc_decodes_words_and_type1_translation rule:qrc_encrypt_decrypt_roundtrip_with_custom_des_and_xml rule:cjk_lrc_splits_only_between_cjk_or_fullwidth_space rule:char_times_yrc_uses_real_word_starts_and_lrc_estimates rule:lyrics_filters_placeholder_and_index_at_binary_search | coded |
| B15 | Full `MusicScreen` UI: all pages (home, search, playlists, song list, lyrics detail, settings, party, QR login), layout and all animations, transitions, glass blur | `observed:` upstream `common/ui` screens and animations (largest UI surface) | `mod_screen` + `DrawContext` (`fill`/`quad`/`text`/`translate`/`rotate_about`/`scale`) + `apply_screen_blur` + background Stack Blur covers | | todo |
| B16 | HUD elements: Dynamic Island (灵动岛), side lyrics, Song Card, 3D world-projected lyrics with album cover glow | `observed:` upstream HUD modules and 3D world lyric projection | Hooks HUD/render hooks + `project` + `mod_image` (or fallback cover-colour gradient outside world / outside single-atlas budget) | | todo |
| B17 | Server-wide music channel (`dangomusic:channel`) client: DGMS framing, request queue, vote/skip, play follow server stream, server kick/invalid data safety | `data:` upstream `common/protocol` and server plugin framing (AllMusic lineage) | `src/network/` codec + `play_raw` / `send_payload_to_server` + `client_packet` | | todo |
| B18 | Listen-together party (`dangomusic:party`) + PartyServer / Firebase SSE & ETag sync, clock alignment, HTTP/SOCKS proxy support | `data:` upstream party and Firebase sync code, `firebase.properties.example` | planned `src/party/` on worker pool + SSE reader | | todo |
| B19 | Entity dance-to-beat (`Dance`) and living render hooks | `observed:` upstream `Dance` feature swaying mobs to beat | `render_living_pre`/`render_living_post` + `model_part` + `register_entity_renderers` (without skipping vanilla armour/hand layers) | | todo |
| B20 | SMTC / external media integration (`system-media.ps1` equivalent or platform media bridge), commands, update check, multi-language strings (zh_cn / en_us) | `data:` upstream `assets/dangomusic/lang/*`, update checker and system media script | `send_chat` / client commands + `assets/minekumusic/lang/*.json` or embedded strings; SMTC bridge marked `adapted` | | todo |

## Libraries

| Library | What this mod uses from it | Decision and reason |
|---|---|---|
| `serde` / `serde_json` | JSON for config, music platform APIs, protocol packets | Already pinned to game lock versions (`1.0.230` / `1.0.157`); user-approved |
| `ureq` 2.12.1 | HTTP/HTTPS requests, streaming downloads, proxy support on worker threads | User-approved; `default-features = false` + `tls` + `socks-proxy` |
| `cpal` 0.16.0 | Cross-platform PCM audio output stream (replaces JVM `javax.sound` / JLayer line) | User-approved after comparing with rodio/kira and Horizon's non-exposed spatial native audio mixer |
| `symphonia-*` 0.5.5 | MP3, FLAC, Ogg/Vorbis decoding (replaces jlayer, jorbis, FlacReader) | User-approved; specific sub-crates only so we never modify the game's `symphonia` feature set |
| `aes` / `cbc` / `sha1` / `sha2` / `base64` | NetEase weapi/eapi and platform signing | Pure Rust, small, exact versions aligned with lock |
| `qrcode` 0.14.1 | QR login matrix (replaces ZXing; no Java AWT image needed) | Pure matrix, rendered by UI; `default-features = false` |
| `png` 0.18.1 / `zune-jpeg` 0.4.21 | Album cover image decoding for UI and blur | Pure Rust, version aligned with Horizon lock |
| `url` 2.5.9 / `percent-encoding` 2.3.2 | Query encoding and URL parsing | Pure Rust, version aligned with Horizon lock |
| `miniz_oxide` 0.9.1 (`default-features = false`, `with-alloc` only) | Bounded zlib decompression for KRC and QRC lyrics (2 MiB output cap, zip-bomb safe) | Pure Rust, exact version already in lock; only default `with-alloc` feature enabled, no game dependency features added |

## API gaps

| Rows | What is missing | Counterpart in NeoForge or Fabric | Request |
|---|---|---|---|
| B12 (spatial output) | No SDK-exposed per-mod spatial OpenAL buffer handle for custom PCM streams | Fabric SoundInstance / OpenAL source injection | None filed yet (independent cpal output approved by user) |
| B15 (blur / shaders) | `DrawContext` has no custom GLSL shader binding; single `mod_image` atlas slot is `#[access(WorldOnly)]` | Custom GLSL `RenderType` shaders for glass blur and image textures | None filed yet (fallbacks: `apply_screen_blur`, CPU Stack Blur, `keep()` batches) |
| B20 (SMTC) | No cross-platform OS media session API in Horizon SDK (Windows SMTC / Linux MPRIS) | JVM `system-media.ps1` / native SMTC bridge | Marked `adapted` (external helper or config-level bridge only) |

## Compatibility

Only builds that were checked.

| Build | `check` and `fits` | Tests | Played |
|---|---|---|---|
| Horizon `c666da0ce8ba97d5542e9d321d40f9df10455e29` (MC 26.3) | `cargo horizon-mod build` (native `libmod_minekumusic.so` built) + `check` pass | `cargo test --lib` 68 passed | Not played yet (native mod built into game via launcher) |

## Debt

| What | What goes wrong if nobody returns to it |
|---|---|
| B7 test panel is a scaffold, not `MusicScreen` | Players opening `M` see the stage-2 test panel instead of the music player until B15 lands |
| B9–B13 and B15–B20 rows are still `todo` (M2+ source APIs, audio decode/DSP, network sync, full UI) | Models and offline lyric parsing exist (B8, B14 `coded`), but mod still cannot search, fetch streams, decode or play music yet |
| Nothing has been played in a running Horizon client | Hooks, `play_raw` server handshake and UI rendering are proven by unit tests / compiler only, not by a live game session |
