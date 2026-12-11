# 🎵 LyricWall: synced lyrics that live inside your wallpaper

**Your desktop shows the lyrics of whatever's playing, line by line, in time with the music.** LyricWall works with Spotify, YouTube in a browser, or any other player. In **Scene mode** an AI depth map places the words *inside* your wallpaper: they slip behind the subject, follow its perspective and shift with your mouse.

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2021-F74C00?style=for-the-badge&logo=rust&logoColor=white&labelColor=16101F">
  &nbsp;
  <img alt="wgpu" src="https://img.shields.io/badge/GPU-wgpu%20(Vulkan%20%C2%B7%20DX12)-B57BFF?style=for-the-badge&labelColor=16101F">
  &nbsp;
  <img alt="Platforms" src="https://img.shields.io/badge/platforms-Linux%20%C2%B7%20Windows-B57BFF?style=for-the-badge&labelColor=16101F">
  &nbsp;
  <img alt="Depth Anything V2" src="https://img.shields.io/badge/AI%20depth-Depth%20Anything%20V2-B57BFF?style=for-the-badge&labelColor=16101F">
  &nbsp;
  <a href="LICENSE"><img alt="GPL-3.0" src="https://img.shields.io/badge/licence-GPL--3.0-F74C00?style=for-the-badge&labelColor=16101F"></a>
</p>

## Why LyricWall

| | |
|---|---|
| 🎯 **Actually in sync** | Follows the player's real position through MPRIS (Linux) or SMTC (Windows), handling pause, seek and track changes |
| 🧠 **Depth-aware text** | Depth Anything V2 (ONNX) builds a depth map once per wallpaper and caches it. Text is occluded by the foreground and bends with parallax |
| 🖼️ **Your own wallpaper** | Use any image (GIF and video are on the roadmap), rendered on the GPU behind your desktop icons |
| 🪶 **Light on resources** | Native Rust and wgpu, with no browser or Electron; rendering is designed to idle while music is paused |
| 📝 **Free lyrics** | Lyrics come from [LRCLIB](https://lrclib.net) (no account), are cached on disk, and can be overridden with a local `.lrc` file |
| 🐧 **Linux first-class** | Wayland layer-shell (Hyprland, Sway, KDE Plasma), with an X11 fallback |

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
| 1 · Synced lyrics from the player | ✅ Linux · Windows SMTC in testing |
| 2 · GPU wallpaper and overlay text behind desktop icons | ✅ Linux |
| 3 · Scene mode: depth map, occlusion, parallax | ✅ Linux |
| 4 · Settings app (Tauri), presets, share codes | ⏳ next |
| 5 · GIF and video wallpapers | planned |
| 6 · Multi-monitor, more layouts, now-playing widget, installers | planned |

## Credits

Lyrics by [LRCLIB](https://lrclib.net) · depth by [Depth Anything V2](https://github.com/DepthAnything/Depth-Anything-V2) · inspired by the *Show The Lyrics* Minecraft mod.

GPL-3.0 © Muhammad Najam-ul-Hassan. If LyricWall made your desktop sing, a ⭐ helps.
