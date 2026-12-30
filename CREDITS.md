# Credits & Attribution

## License

This project is distributed under the **GNU General Public License v3.0 only** (`GPL-3.0-only`), matching the upstream MineKUmusic license headers and `LICENSE`. The full license text is in [`LICENSE`](LICENSE).

> Upstream MineKUmusic source headers and `CREDITS.md` declare `GPL-3.0` without the "or any later version" clause, so this port uses SPDX `GPL-3.0-only` (not `GPL-3.0-or-later`).

## Upstream lineage

1. **MineKUmusic** — by **kuxiaole (小乐)** and contributors.
   - Repository: <https://github.com/kuxiaole/MineKUmusic>
   - This port is a clean Rust reimplementation of its architecture, protocol, playback, DSP, UI layouts, animations and lyrics effects, translated from the upstream Kotlin/Java source.
2. **DangoMusic** — by **Sorihiko** (GPL-3.0). MineKUmusic is based on DangoMusic; module/config/lyrics architecture and portions of the protocol & player design originate there.
3. **AllMusic** — by **Coloryr**. The server-side plugin protocol (`dangomusic:channel`, "DGMS" chunk framing, JSON message bodies, Paper/Folia/Velocity server bridge) is derived from AllMusic.

## Upstream third-party components replaced in this Rust port

To avoid JVM dependencies and align with Horizon's pinned Rust `Cargo.lock`, the Java/JVM libraries below are replaced by pure Rust equivalents approved for this port (all pinned versions aligned with the Horizon 26.3 game lock wherever present):

| Upstream (JVM) | Purpose | Rust replacement |
|---|---|---|
| Gson | Protocol & config JSON | `serde` + `serde_json` (exact game-lock versions) |
| OkHttp / Java `HttpClient` | HTTP music API & streaming | `ureq` 2.12.1 (`tls`, `socks-proxy`) on background worker threads |
| jlayer (`javazoom.jl`) | MP3 decoding | `symphonia-bundle-mp3` 0.5.5 (`mp3` only) + `symphonia-core` |
| jorbis (`com.jcraft.jorbis`) + `FlacReader.java` | Ogg/Vorbis & FLAC decoding | `symphonia-format-ogg`, `symphonia-codec-vorbis`, `symphonia-bundle-flac` 0.5.5 |
| Java Sound / JLayer audio line / native mixer | PCM playback output | `cpal` 0.16.0 dedicated audio output stream |
| ZXing | QR login codes | `qrcode` 0.14.1 (`default-features = false`, pure matrix rendered by UI) |
| Java crypto (`AES`, `CBC`, `SHA-1`, `SHA-256`, `Base64`, RSA/MD5) | weapi / Kugou / QQ signing & hashing | `aes`, `cbc`, `sha1`, `sha2`, `base64` + pure-Rust RSA-1024 modular exponentiation & MD5 |

## Horizon SDK

Uses the official Horizon native mod SDK (`horizon-mod-api`) from Horizon commit `c666da0ce8ba97d5542e9d321d40f9df10455e29` (Minecraft `26.3`, protocol `777`).
