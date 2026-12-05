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
- Firefox reports a useless `Position` while playing, so `mpris::keep_trusted_position` ignores it and relies on track start, `Seeked` signals and the paused position. When a Firefox track is first seen playing, the backend sends `Seek(0)` (no audible change) and Firefox answers with a `Seeked` signal carrying the real position. Repeated every 5 s while playing, because Firefox stays "Playing" while YouTube buffers.

## Phase 2 started before Phase 1 passed on Windows
- Agreed exception (2026-12-05): the Omen is unavailable, so Phase 2 is being built on Linux while `linux/smtc` waits for Windows testing. Phase 2 acceptance still needs Windows (WorkerW host).
- Wayland HiDPI: with fractional scaling (e.g. 125%) Hyprland reports buffer scale 2, so we render at 2x and the compositor downsamples. Use wp_fractional_scale_v1 + wp_viewporter (both in sctk's re-exported wayland-protocols) to render at exactly the physical size.
- Text: the bundled Adwaita Sans covers Latin/Greek/Cyrillic only. Lyrics in CJK, Arabic, Devanagari etc. show missing-glyph boxes until font fallback (system fonts via fontdb or similar) is added. The glyph atlas (1024², ~250 glyphs) also clears itself when full, which CJK would hit constantly.
