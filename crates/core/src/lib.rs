//! Pure, platform-independent logic shared by every lyricwall crate.

pub mod anim;
pub mod clock;
pub mod layout;
pub mod lrc;
pub mod parallax;
pub mod title;

use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration: Option<Duration>,
    /// Player identity, e.g. MPRIS bus name suffix or SMTC AppUserModelId.
    pub source_app: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    Playing,
    Paused,
    Stopped,
}

/// Latest snapshot reported by a media backend.
#[derive(Debug, Clone, PartialEq)]
pub struct NowPlaying {
    pub track: Track,
    pub state: PlaybackState,
    /// Playback position as measured at `position_at`.
    pub position: Duration,
    pub position_at: Instant,
    pub rate: f64,
}
