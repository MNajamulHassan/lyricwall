# TODO

Deferred items, by phase. Don't build these until their phase starts.

## Phase 1 (Windows machine)
- `media::smtc` backend (`windows` crate, GlobalSystemMediaTransportControlsSessionManager); convert SMTC `LastUpdatedTime` to `Instant` for `NowPlaying::position_at`.
- Verify acceptance on Windows: Spotify + browser (YouTube), pause/seek/track change.

## Later phases
- Word timing: distribute line duration across words by character count; parse enhanced LRC `<mm:ss.xx>` word tags instead of stripping them (needed for Words / Karaoke layouts).
- Config file (JSON via `directories`), persisted sync offset, hot reload (phase 4).
- Share codes `LW1-` + base64url(deflate(config JSON)) (phase 4).
- Hide lyrics while paused (setting).

## Firefox MPRIS quirk (Phase 1, Linux)
- Firefox reports a useless `Position` while playing, so `mpris::keep_trusted_position` ignores it and relies on track start, `Seeked` signals and the paused position.
- Known gaps (Firefox only; Chromium and Spotify report real positions):
  - Starting the engine mid-song: lyrics start from 0 until the first pause or seek.
  - YouTube buffering: Firefox stays "Playing" and reports nothing, so lyrics run ahead until the next pause or seek.
- Don't use `Seek(0)` to make Firefox reveal its position: Firefox seeks relative to its own stale position, so it jumps playback back (to the track start when it has never been paused). Tried and reverted 2026-12-06.

## Phase 2 started before Phase 1 passed on Windows
- Agreed exception (2026-12-05): the Omen is unavailable, so Phase 2 is being built on Linux while `linux/smtc` waits for Windows testing. Phase 2 acceptance still needs Windows (WorkerW host).
- Wayland HiDPI: with fractional scaling (e.g. 125%) Hyprland reports buffer scale 2, so we render at 2x and the compositor downsamples. Use wp_fractional_scale_v1 + wp_viewporter (both in sctk's re-exported wayland-protocols) to render at exactly the physical size.
- Text: the bundled Adwaita Sans covers Latin/Greek/Cyrillic only. Lyrics in CJK, Arabic, Devanagari etc. show missing-glyph boxes until font fallback (system fonts via fontdb or similar) is added. The glyph atlas (1024², ~250 glyphs) also clears itself when full, which CJK would hit constantly.
- X11 host: tested only in a nested rootful Xwayland with no window manager, so the "desktop window stays below everything" behaviour (via _NET_WM_WINDOW_TYPE_DESKTOP) is unverified on a real X11 desktop. One window spans the whole root (all monitors) until per-monitor support in phase 6.

## Phase 3 started before Phases 1–2 passed on Windows
- Agreed exception (2026-12-06), same reason as Phase 2. DirectML is compiled in for Windows but untested.
- Depth generation takes 5–13 s per wallpaper on the ThinkPad CPU (Ryzen/Renoir), once; cached afterwards (~0.2 s).
- Text position is fixed (centred, 70% height) until the Phase 4 anchor/height settings, so some wallpapers (e.g. a subject off to one side) can't show occlusion yet.
- Phase 4 settings: expose occlusion edge softness (`feather`) as a slider. 0.01 = hard cut, 0.04 = default (Najam prefers it), higher = see-through "ghost" look. Overlay vs Scene mode is the hide/don't-hide toggle.
- Parallax: shifts by a blurred copy of the depth map (radius 8 texels per 1024) so it bends smoothly instead of tearing or doubling the subject at its outline; occlusion still uses the sharp map. Inpainting the background behind subjects would allow true separation (later idea). X11 uses MotionNotify on the desktop window instead of the planned 30 Hz polling.
