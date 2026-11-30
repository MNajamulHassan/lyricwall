# lyricwall

Open-source desktop live wallpaper app that shows real-time synced lyrics of whatever song is playing on the computer, rendered over the user's own image, GIF or video wallpaper. Inspired by the "Show The Lyrics" Minecraft mod.

The differentiator is **Scene mode**: lyrics are placed at a depth inside the wallpaper using an AI depth map, so text can sit behind the subject, follow perspective and react to mouse parallax. Plain "lyrics overlay" apps already exist; depth-aware lyrics do not.

## Platforms

- **Windows 10/11** (DirectX 12)
- **Linux**: Wayland via wlr-layer-shell (Hyprland, Sway, KDE Plasma) and X11. GNOME is out of scope for v1.
- Primary dev machine: Linux (Hyprland). Windows test machine: GTX 1050 Ti laptop. Every phase must work on both before moving on.

## Stack

| Concern | Choice |
|---|---|
| Language | Rust (stable, edition 2021) |
| Rendering | `wgpu` (DX12 on Windows, Vulkan on Linux) |
| Text | SDF glyph atlas (outline, shadow, glow done in shader) |
| Windows APIs | `windows` crate (SMTC, WorkerW, tray) |
| Linux now-playing | MPRIS over D-Bus via `zbus` |
| Linux wallpaper layer | `smithay-client-toolkit` (layer-shell, background layer); X11 desktop-type window fallback |
| Lyrics | LRCLIB (`https://lrclib.net/api`) via `reqwest` |
| Depth | Depth Anything V2 Small (ONNX) via `ort`; DirectML on Windows, CPU on Linux (CUDA optional) |
| Video | `ffmpeg-next` with hardware decode (D3D11VA / VA-API), CPU fallback |
| Settings UI | Tauri (separate app), talks to engine over local IPC |
| Async | `tokio` |
| Logging | `tracing` + `tracing-subscriber` |
| Config | JSON via `serde`, stored with `directories` crate paths |

## Workspace layout

```
lyricwall/
├── Cargo.toml              # workspace
├── crates/
│   ├── core/               # pure logic, no platform code: LRC parsing, sync clock,
│   │                       # word timing, title cleaning, config types, share codes
│   ├── media/              # MediaSource trait + smtc (windows) + mpris (linux) backends
│   ├── lyrics/             # LRCLIB client, disk cache, local .lrc override
│   ├── depth/              # ONNX depth estimation + depth map cache
│   ├── render/             # wgpu renderer: wallpaper, text, depth test, glow, widget
│   ├── host/               # DesktopHost trait + workerw (windows) + layer_shell / x11 (linux)
│   └── engine/             # binary: wires everything together, IPC server, tray
└── settings/               # Tauri app (phase 4)
```

Platform code lives only in `media` and `host`, behind traits and `#[cfg(target_os = ...)]`. Everything else is shared.

## Core architecture

```
MediaSource ──track/position/state──▶ SyncClock ──current line/word──▶ Renderer
     │                                                                    ▲
     ▼                                                                    │
LyricsService (LRCLIB → cache → local .lrc override)                     │
WallpaperLoader (image/GIF/video frames + cached depth map) ─────────────┘
DesktopHost (one surface per monitor, behind desktop icons) ◀── Renderer
Settings app ── IPC ──▶ config hot-reload
```

## Key technical notes

- **SMTC / MPRIS position is sparse.** Run a local monotonic clock while playing; resync on every position update or seek. Apply user sync offset (ms) after.
- **Title cleaning.** Browser sources report titles like `Song (Official Video) - YouTube`. Strip bracketed junk (official video/audio, lyrics, HD, remaster tags), split `Artist - Title` when artist is missing. Keep the rules in `core` with unit tests.
- **LRCLIB.** Use `/api/get` with track, artist, album, duration first; fall back to `/api/search` and pick the closest duration (within ±3 s). Send a `User-Agent` identifying lyricwall and its repo URL. Cache every result (including "not found") on disk keyed by normalized artist + title + duration.
- **Word timing.** LRCLIB is mostly line-level. For word layouts, distribute line duration across words weighted by character count. Use real word timing when the source has it.
- **Depth occlusion.** Each text block has a z value; fragment shader discards text where scene depth is nearer. Feather edges to hide depth-map blur around hair/thin objects. Expose a depth threshold slider.
- **Power.** Render at 60 fps only while text animates; otherwise near-idle. Pause entirely when a fullscreen app is focused (Windows: foreground window check; Hyprland: IPC socket; others best-effort).
- **Share codes.** `LW1-` + base64url of deflate-compressed config JSON. Version prefix allows format changes.

## Features (target for v1)

- **General:** on/off, hide while paused, sync offset, global hotkey, tray icon
- **Presets:** Clean, Neon, Music Video, Wave, Karaoke, Sunset, Elegant
- **Community:** import/export share codes
- **Style:** font, size, bold, uppercase, letter/line spacing, colour modes (solid, gradient, auto from wallpaper), outline, drop shadow, glow
- **Animation:** entrance/exit (pop, fade, slide), continuous motion (float, wave), speed, size
- **Layout:** Lines, Words, Words+, Stack, One Line, Scatter; karaoke highlight, next/previous line, instrumental countdown
- **Position:** Overlay mode (flat) or Scene mode (depth-placed); anchor, depth, height, spread; mouse parallax
- **Widget:** now-playing card (title, artist, progress, times)
- **Wallpaper:** user-supplied image, GIF, video; multi-monitor

## Build phases

Work on **one phase at a time**. Do not start the next phase until the current one's acceptance criteria pass on both Linux and Windows.

1. **Lyrics in the terminal.** `core`, `media` (MPRIS first, then SMTC), `lyrics`. Engine prints the current lyric line in sync with the playing song.
   - Accept: correct line within ~200 ms on Spotify and a browser (YouTube) on both OSes; pause/seek/track change handled; unit tests for LRC parsing, sync clock, title cleaning.
2. **Image wallpaper + overlay text.** `host`, `render`. wgpu surface behind desktop icons, static image, flat lyrics with basic style + fade animation. Debug overlay (FPS, track, current line, offset, SMTC/MPRIS position vs local clock) toggled by hotkey.
   - Accept: wallpaper visible behind icons, lyrics animate smoothly, idle CPU/GPU near zero when paused.
3. **Scene mode.** `depth`. Depth map generated once per wallpaper and cached; text behind subject; parallax.
   - Accept: text convincingly occluded by foreground on 3+ test images; generation progress shown; cache reused on restart.
4. **Settings app + presets + share codes.** Tauri UI, IPC, hot reload.
5. **GIF, then video wallpapers.**
6. **Polish:** multi-monitor, remaining layouts, widget, fullscreen pause, installers (Windows MSI/NSIS, Linux AppImage + AUR).

Later ideas (not v1): YouTube link as wallpaper via user-installed yt-dlp.

## Rules for working in this repo

- Plan before coding each phase; wait for approval.
- Stay inside the current phase. If something belongs to a later phase, note it in `TODO.md` instead of building it.
- Pure logic goes in `core` with unit tests. Run `cargo test`, `cargo clippy -- -D warnings` and `cargo fmt` before saying a step is done.
- No `unwrap()`/`expect()` outside tests and startup; use `anyhow` in binaries, `thiserror` in libraries.
- Ask before adding a new dependency; prefer well-maintained crates.
- Keep commits small, one working step each, with clear messages.
- Visual results can't be verified from code. After any rendering change, tell me exactly what to run and what I should see, and ask for a screenshot.
- When something fails on only one OS, say which backend is responsible before changing shared code.

## Multi-machine workflow

- Two dev machines: Linux (ThinkPad, Hyprland) and Windows (HP Omen). GitHub is the source of truth.
- Always `git pull` before starting and commit + push at the end of every working step.
- Linux machine owns: core, lyrics, MPRIS, layer-shell/X11 host. Windows machine owns: SMTC, WorkerW host, DirectML.
- Never change a shared trait (MediaSource, DesktopHost) on one machine without pushing it before the other machine continues.
- Work on `linux/*` or `windows/*` branches; merge to `main` only when it builds and tests pass.
