//! Now-playing sources. One backend per OS behind [`MediaSource`].

use lyricwall_core::NowPlaying;
use std::future::Future;
use tokio::sync::watch;

#[cfg(target_os = "linux")]
pub mod mpris;

#[cfg(target_os = "linux")]
pub type PlatformSource = mpris::Mpris;

#[cfg(target_os = "windows")]
pub mod smtc;
#[cfg(any(target_os = "windows", test))]
mod ticks;

#[cfg(target_os = "windows")]
pub type PlatformSource = smtc::Smtc;

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("media backend error: {0}")]
    Backend(String),
}

pub trait MediaSource {
    /// Starts watching in the background. The receiver always holds the latest
    /// snapshot; `None` means no player is available.
    fn start(
        self,
    ) -> impl Future<Output = Result<watch::Receiver<Option<NowPlaying>>, MediaError>> + Send;
}
