# TODO

Deferred items, by phase. Don't build these until their phase starts.

## Phase 1 (Windows machine)
- `media::smtc` backend (`windows` crate, GlobalSystemMediaTransportControlsSessionManager); convert SMTC `LastUpdatedTime` to `Instant` for `NowPlaying::position_at`.
- Verify acceptance on Windows: Spotify + browser (YouTube), pause/seek/track change.

## Phase 1 follow-ups (only if needed)
- MPRIS polls every 250 ms; switch to `PropertiesChanged` + `Seeked` signals if seeks feel late.

## Later phases
- Word timing: distribute line duration across words by character count; parse enhanced LRC `<mm:ss.xx>` word tags instead of stripping them (needed for Words / Karaoke layouts).
- Config file (JSON via `directories`), persisted sync offset, hot reload (phase 4).
- Share codes `LW1-` + base64url(deflate(config JSON)) (phase 4).
- Hide lyrics while paused (setting).

## Firefox MPRIS quirk (Phase 1, Linux)
- Firefox reports `Position` 0 while YouTube plays and the real value only while paused. `mpris::fix_firefox_position` keeps the local clock running instead. Still wrong: starting the engine mid-song in Firefox (clock starts at 0 until the next pause), and seeks that don't make the page buffer. If these matter, try listening for the MPRIS `Seeked` signal.
