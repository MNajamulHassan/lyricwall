//! SMTC backend (Windows 10/11, GlobalSystemMediaTransportControls).

use crate::ticks::{age_from_ticks, ticks_to_duration};
use crate::{MediaError, MediaSource};
use lyricwall_core::{NowPlaying, PlaybackState, Track};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use windows::Foundation::DateTime;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};

// shortcut: polls instead of subscribing to SMTC change events; seeks show up within one
// interval. Switch to the session's *Changed events if that is noticeable.
const POLL: Duration = Duration::from_millis(250);

#[derive(Debug, Default)]
pub struct Smtc;

impl MediaSource for Smtc {
    async fn start(self) -> Result<watch::Receiver<Option<NowPlaying>>, MediaError> {
        let manager = Manager::RequestAsync()
            .map_err(backend)?
            .await
            .map_err(backend)?;
        let (tx, rx) = watch::channel(None);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(POLL);
            loop {
                tick.tick().await;
                // No current session is a normal "nothing playing" state, not an error.
                let snap = match manager.GetCurrentSession() {
                    Ok(session) => match snapshot(&session).await {
                        Ok(np) => Some(np),
                        Err(e) => {
                            tracing::debug!("SMTC read failed: {e}");
                            continue;
                        }
                    },
                    Err(_) => None,
                };
                tx.send_if_modified(|old| {
                    if *old == snap {
                        false
                    } else {
                        *old = snap;
                        true
                    }
                });
                if tx.is_closed() {
                    break;
                }
            }
        });
        Ok(rx)
    }
}

fn backend(e: windows::core::Error) -> MediaError {
    MediaError::Backend(format!("SMTC: {e}"))
}

async fn snapshot(session: &Session) -> windows::core::Result<NowPlaying> {
    let props = session.TryGetMediaPropertiesAsync()?.await?;
    let timeline = session.GetTimelineProperties()?;
    let playback = session.GetPlaybackInfo()?;

    let state = match playback.PlaybackStatus()? {
        Status::Playing => PlaybackState::Playing,
        Status::Paused => PlaybackState::Paused,
        _ => PlaybackState::Stopped,
    };
    // Position is as of LastUpdatedTime, so anchor it there rather than at "now".
    let age = age_from_ticks(
        DateTime::now().universal_time,
        timeline.LastUpdatedTime()?.universal_time,
    );
    let now = Instant::now();
    let duration = ticks_to_duration(timeline.EndTime()?.duration);
    let album = props.AlbumTitle()?.to_string_lossy();

    Ok(NowPlaying {
        track: Track {
            title: props.Title()?.to_string_lossy(),
            artist: props.Artist()?.to_string_lossy(),
            album: (!album.is_empty()).then_some(album),
            duration: (!duration.is_zero()).then_some(duration),
            source_app: session.SourceAppUserModelId()?.to_string_lossy(),
        },
        state,
        position: ticks_to_duration(timeline.Position()?.duration),
        position_at: now.checked_sub(age).unwrap_or(now),
        // PlaybackRate is optional; many apps don't set it.
        rate: playback
            .PlaybackRate()
            .and_then(|r| r.Value())
            .unwrap_or(1.0),
    })
}
