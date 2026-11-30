//! Local playback clock. Backends report position sparsely, so we extrapolate
//! from the last report while playing and resync on every new report.

use crate::{NowPlaying, PlaybackState};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
struct Anchor {
    position: Duration,
    at: Instant,
    playing: bool,
    rate: f64,
}

#[derive(Debug, Clone, Default)]
pub struct SyncClock {
    anchor: Option<Anchor>,
    /// User sync offset. Positive shows lyrics earlier.
    pub offset_ms: i64,
}

impl SyncClock {
    pub fn new(offset_ms: i64) -> Self {
        Self {
            anchor: None,
            offset_ms,
        }
    }

    pub fn update(&mut self, np: &NowPlaying) {
        self.anchor = Some(Anchor {
            position: np.position,
            at: np.position_at,
            playing: np.state == PlaybackState::Playing,
            rate: if np.rate.is_finite() && np.rate > 0.0 {
                np.rate
            } else {
                1.0
            },
        });
    }

    pub fn clear(&mut self) {
        self.anchor = None;
    }

    /// Lyric position at `now`, with the sync offset applied. `None` if nothing is playing.
    pub fn position(&self, now: Instant) -> Option<Duration> {
        let a = self.anchor?;
        let mut pos = a.position;
        if a.playing {
            let elapsed = now.saturating_duration_since(a.at).as_secs_f64() * a.rate;
            pos += Duration::try_from_secs_f64(elapsed).unwrap_or_default();
        }
        let shift = Duration::from_millis(self.offset_ms.unsigned_abs());
        Some(if self.offset_ms >= 0 {
            pos + shift
        } else {
            pos.saturating_sub(shift)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Track;

    fn np(state: PlaybackState, pos_ms: u64, at: Instant, rate: f64) -> NowPlaying {
        NowPlaying {
            track: Track {
                title: "t".into(),
                artist: "a".into(),
                album: None,
                duration: None,
                source_app: "test".into(),
            },
            state,
            position: Duration::from_millis(pos_ms),
            position_at: at,
            rate,
        }
    }

    const fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    #[test]
    fn empty_clock_has_no_position() {
        assert_eq!(SyncClock::new(0).position(Instant::now()), None);
    }

    #[test]
    fn advances_while_playing() {
        let t0 = Instant::now();
        let mut c = SyncClock::new(0);
        c.update(&np(PlaybackState::Playing, 10_000, t0, 1.0));
        assert_eq!(c.position(t0 + ms(1500)), Some(ms(11_500)));
    }

    #[test]
    fn frozen_while_paused() {
        let t0 = Instant::now();
        let mut c = SyncClock::new(0);
        c.update(&np(PlaybackState::Paused, 10_000, t0, 1.0));
        assert_eq!(c.position(t0 + ms(5000)), Some(ms(10_000)));
    }

    #[test]
    fn resyncs_on_update_including_backward_seek() {
        let t0 = Instant::now();
        let mut c = SyncClock::new(0);
        c.update(&np(PlaybackState::Playing, 60_000, t0, 1.0));
        c.update(&np(PlaybackState::Playing, 5_000, t0 + ms(1000), 1.0));
        assert_eq!(c.position(t0 + ms(2000)), Some(ms(6_000)));
    }

    #[test]
    fn applies_offset_and_saturates_at_zero() {
        let t0 = Instant::now();
        let mut c = SyncClock::new(300);
        c.update(&np(PlaybackState::Paused, 1_000, t0, 1.0));
        assert_eq!(c.position(t0), Some(ms(1_300)));
        c.offset_ms = -400;
        assert_eq!(c.position(t0), Some(ms(600)));
        c.offset_ms = -5_000;
        assert_eq!(c.position(t0), Some(Duration::ZERO));
    }

    #[test]
    fn applies_rate_and_ignores_bogus_rate() {
        let t0 = Instant::now();
        let mut c = SyncClock::new(0);
        c.update(&np(PlaybackState::Playing, 0, t0, 2.0));
        assert_eq!(c.position(t0 + ms(1000)), Some(ms(2_000)));
        c.update(&np(PlaybackState::Playing, 0, t0, f64::NAN));
        assert_eq!(c.position(t0 + ms(1000)), Some(ms(1_000)));
    }
}
