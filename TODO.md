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
- Firefox reports a useless `Position` while playing, so `mpris::keep_trusted_position` ignores it and relies on track start, `Seeked` signals and the paused position. Known gap: if the engine starts mid-song in Firefox, the position is wrong until the first pause or seek.
