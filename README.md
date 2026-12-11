# 🎵 lyricwall: synced lyrics that live inside your wallpaper

**Your desktop shows the lyrics of whatever's playing, line by line, in time with the music.** lyricwall is an open-source live wallpaper for Linux and Windows. It works with Spotify, YouTube or YouTube Music in a browser, and local players, so the lyrics sit where your eyes already rest instead of in another window. In **Scene mode** an on-device depth model places the words *inside* your wallpaper: they slip behind people, cars and ridges, and shift with your mouse.

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2021-F74C00?style=for-the-badge&logo=rust&logoColor=white&labelColor=16101F">
  &nbsp;
  <img alt="wgpu" src="https://img.shields.io/badge/GPU-wgpu%20(Vulkan%20%C2%B7%20DX12)-B57BFF?style=for-the-badge&labelColor=16101F">
  &nbsp;
  <img alt="Platforms" src="https://img.shields.io/badge/platforms-Linux%20%C2%B7%20Windows%20(in%20progress)-B57BFF?style=for-the-badge&labelColor=16101F">
  &nbsp;
  <img alt="Depth Anything V2" src="https://img.shields.io/badge/AI%20depth-Depth%20Anything%20V2-B57BFF?style=for-the-badge&labelColor=16101F">
  &nbsp;
  <a href="LICENSE"><img alt="GPL-3.0" src="https://img.shields.io/badge/licence-GPL--3.0-F74C00?style=for-the-badge&labelColor=16101F"></a>
</p>

<p align="center"><img src="docs/media/scene-mode.gif" alt="Lyric lines scattered over a desert wallpaper, slipping behind an astronaut and the rocky ridge" width="720"></p>
<p align="center"><a href="https://mnajamulhassan.github.io/portfolio/img/work/video/lyricwall.mp4"><b>▶ Watch the 20-second trailer</b></a></p>

| Overlay mode | Scene mode |
|---|---|
| <img src="docs/media/overlay.jpg" alt="The lyric line drawn flat over the wallpaper"> | <img src="docs/media/scene.jpg" alt="The same line in Scene mode, hidden where the astronaut stands in front of it"> |
| Text drawn on top of the picture | The astronaut is nearer than the text, so it hides the words behind it |

<sub>Both frames come straight from <code>lyricwall --snapshot</code>. The wallpaper was generated for these demos, and the lyric lines are original.</sub>

## Why lyricwall

| | |
|---|---|
| 🎯 **Actually in sync** | Follows the player's real position through MPRIS (Linux) or SMTC (Windows). A local clock fills the gaps between position updates and handles pause, seek, track changes and a sync offset. Messy titles like `Song (Official Video) - YouTube` are cleaned before the lookup |
| 🧠 **Depth-aware text** | Depth Anything V2 (ONNX) builds a depth map once per wallpaper and caches it. Text is occluded by the foreground and bends with parallax |
| 🖼️ **Your own wallpaper** | Use any image (GIF and video are on the roadmap), rendered on the GPU behind your desktop icons |
| 🪶 **Light on resources** | Native Rust and wgpu, with no browser or Electron. When nothing animates it draws nothing: measured at about 0.4% CPU, so it can run all day |
| 📝 **Free lyrics** | Lyrics come from [LRCLIB](https://lrclib.net) (no account), are cached on disk, and can be overridden with a local `.lrc` file |
| 🐧 **Linux first-class** | Wayland layer-shell (Hyprland, Sway, KDE Plasma), with an X11 fallback |
| 🔒 **Local-first** | The depth model runs on your machine. Nothing is uploaded, and no single music app is required |

## ⚙️ How it works

```mermaid
flowchart LR
  P[Music player<br/>Spotify · browser · any] -->|MPRIS / SMTC| M[media<br/>now playing + position]
  M --> C[core<br/>sync clock · LRC parser]
  L[lyrics<br/>LRCLIB · cache · .lrc override] --> C
  W[Wallpaper image] --> D[depth<br/>Depth Anything V2 · ONNX]
  C -->|current line| R[render<br/>wgpu · SDF text · glow]
  D -->|depth map| R
  W --> R
  R --> H[host<br/>layer-shell · X11 · WorkerW]
  H --> S[(Your desktop)]
```

The depth map takes about 5–13 s per wallpaper on a laptop CPU, then it's cached, so later starts are instant.

The repo is a Cargo workspace with one crate per concern. Platform code lives only in `media` and `host`, behind traits; everything else is shared.

| Crate | Responsibility |
|---|---|
| `core` | Pure logic: LRC parsing, sync clock, title cleaning, config types |
| `media` | Now-playing backends: MPRIS over D-Bus (`zbus`) and Windows SMTC |
| `lyrics` | LRCLIB client, disk cache, local `.lrc` override |
| `depth` | ONNX depth estimation (`ort`) with a per-wallpaper cache |
| `render` | wgpu renderer: wallpaper, SDF glyph atlas, depth test, parallax |
| `host` | Desktop surface: wlr-layer-shell, X11 desktop window, Windows WorkerW |
| `engine` | The binary that wires everything together |

## 🚀 Run it

```bash
cargo run -p lyricwall --release -- --wallpaper ~/Pictures/wall.jpg --scene
```

| Flag | What it does |
|---|---|
| `--wallpaper <path>` | Image to draw behind the lyrics |
| `--scene` | Scene mode: place text in depth (needs ONNX Runtime) |
| `--depth`, `--height`, `--feather`, `--parallax` | Tune where the text sits, how soft the occlusion edge is, and how much it moves |
| `--offset-ms <n>` | Shift lyric timing if a song is early or late |
| `--snapshot <out.png>` | Render one frame to a file (no desktop needed) |
| `--debug` | Overlay with FPS, track, current line and clock drift |

**Scene mode** needs ONNX Runtime. On Arch, run `sudo pacman -S onnxruntime-cpu`, or set `ORT_DYLIB_PATH`. The depth model (Depth Anything V2 Small) downloads once on first use.

## 🗺️ Roadmap

| Phase | Status |
|---|---|
| 1 · Synced lyrics from the player | ✅ Linux (Spotify, Chromium, Firefox) · Windows SMTC written, awaiting a test machine |
| 2 · GPU wallpaper and overlay text behind desktop icons | ✅ Linux · Windows WorkerW host to do |
| 3 · Scene mode: depth map, occlusion, parallax | ✅ Linux |
| 4 · Settings app (Tauri), presets, share codes | ⏳ next |
| 5 · GIF and video wallpapers | planned |
| 6 · Multi-monitor, more layouts, now-playing widget, installers | planned |

### Planned for v1

- **Presets:** Clean, Neon, Music Video, Wave, Karaoke, Sunset, Elegant, and share codes (`LW1-…`) so anyone can import a style.
- **Style:** font, size, outline, shadow, glow, and colour from the wallpaper.
- **Animation:** entrance and exit (pop, fade, slide), plus float and wave.
- **Layouts:** Lines, Words, Stack, One Line and Scatter, with a karaoke highlight and an instrumental countdown.
- **Widget and hotkey:** a now-playing widget, a tray icon and a global hotkey.
- **Settings:** a separate settings app with live preview.

### Known limitations

- Firefox doesn't report the playback position while playing, so starting mid-song needs one pause to resync.
- The bundled font covers Latin, Greek and Cyrillic (no CJK or Arabic yet).
- Parallax slightly bends the image right around a subject's outline.

**Out of scope for v1:** GNOME, macOS, and streaming wallpapers from YouTube links.

## Credits

Lyrics by [LRCLIB](https://lrclib.net) · depth by [Depth Anything V2](https://github.com/DepthAnything/Depth-Anything-V2) · inspired by the *Show The Lyrics* Minecraft mod.

GPL-3.0 © Muhammad Najam-ul-Hassan. If lyricwall made your desktop sing, a ⭐ helps.
