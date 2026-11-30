//! MPRIS backend (Linux, D-Bus session bus).

use crate::{MediaError, MediaSource};
use lyricwall_core::{NowPlaying, PlaybackState, Track};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tokio::sync::watch;
use zbus::fdo::{DBusProxy, PropertiesProxy};
use zbus::names::InterfaceName;
use zbus::Connection;
use zbus::{OwnedVariant, Variant};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";
const OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
// shortcut: polls instead of subscribing to PropertiesChanged/Seeked, so a seek can
// show up to one interval late; switch to signals if that is noticeable.
const POLL: Duration = Duration::from_millis(250);

#[derive(Debug, Default)]
pub struct Mpris;

impl MediaSource for Mpris {
    async fn start(self) -> Result<watch::Receiver<Option<NowPlaying>>, MediaError> {
        let conn = Connection::session()
            .await
            .map_err(|e| MediaError::Backend(format!("D-Bus session bus: {e}")))?;
        let (tx, rx) = watch::channel(None);
        tokio::spawn(async move {
            let mut current: Option<String> = None;
            let mut tick = tokio::time::interval(POLL);
            loop {
                tick.tick().await;
                let mut snap = match poll(&conn, &mut current).await {
                    Ok(s) => s,
                    Err(e) => {
                        tracing::debug!("MPRIS poll failed: {e}");
                        continue;
                    }
                };
                if let Some(np) = snap.as_mut() {
                    fix_firefox_position(tx.borrow().as_ref(), np);
                }
                // Only notify on change; position always changes while playing, which is fine.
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

type Props = HashMap<String, OwnedVariant>;

async fn poll(conn: &Connection, current: &mut Option<String>) -> zbus::Result<Option<NowPlaying>> {
    let names = DBusProxy::new(conn).await?.list_names().await?;
    let mut players: Vec<(String, NowPlaying)> = Vec::new();
    for name in names
        .iter()
        .map(|n| n.as_str())
        .filter(|n| n.starts_with(PREFIX))
    {
        match player_props(conn, name).await {
            Ok(p) => players.push((name.to_string(), to_now_playing(name, &p, Instant::now()))),
            Err(e) => tracing::debug!("skipping {name}: {e}"),
        }
    }
    // Browsers keep an idle player with no metadata around; never pick it.
    players.retain(|(_, np)| !np.track.title.trim().is_empty());
    let states: Vec<(String, PlaybackState)> = players
        .iter()
        .map(|(n, np)| (n.clone(), np.state))
        .collect();
    *current = pick_player(current.as_deref(), &states);
    let Some(name) = current.as_deref() else {
        return Ok(None);
    };
    Ok(players
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, np)| np))
}

async fn player_props(conn: &Connection, name: &str) -> zbus::Result<Props> {
    let proxy = PropertiesProxy::builder(conn)
        .destination(name.to_string())
        .path(OBJECT_PATH)
        .build()
        .await?;
    let iface = InterfaceName::from_static_str_unchecked(PLAYER_IFACE);
    Ok(proxy.get_all(iface).await?)
}

/// Firefox (at least with YouTube) reports `Position` 0 while playing and the real
/// position only while paused. Treat "playing at 0" on a track we already have a
/// position for as unknown: keep extrapolating, or resume from the last paused position.
// shortcut: a Firefox seek is only seen if the page pauses (buffers) long enough for a
// poll to catch it, and restarting the same track from 0 is missed; subscribe to the
// `Seeked` signal if that turns out to matter.
fn fix_firefox_position(prev: Option<&NowPlaying>, np: &mut NowPlaying) {
    let Some(prev) = prev else { return };
    if !np.track.source_app.starts_with("firefox")
        || np.state != PlaybackState::Playing
        || !np.position.is_zero()
        || prev.track != np.track
        || prev.position.is_zero()
    {
        return;
    }
    np.position = prev.position;
    if prev.state == PlaybackState::Playing {
        np.position_at = prev.position_at;
        np.rate = prev.rate;
    }
}

/// Keeps the current player while it plays; otherwise switches to any playing one.
/// With nothing playing, stays on the current player (paused) or the first one listed.
fn pick_player(current: Option<&str>, players: &[(String, PlaybackState)]) -> Option<String> {
    let state_of = |n: &str| players.iter().find(|(p, _)| p == n).map(|(_, s)| *s);
    let cur_state = current.and_then(state_of);
    if cur_state == Some(PlaybackState::Playing) {
        return current.map(String::from);
    }
    if let Some((n, _)) = players.iter().find(|(_, s)| *s == PlaybackState::Playing) {
        return Some(n.clone());
    }
    if cur_state.is_some() {
        return current.map(String::from);
    }
    players.first().map(|(n, _)| n.clone())
}

fn status(p: &Props) -> PlaybackState {
    match p.get("PlaybackStatus").and_then(|v| str_of(v)) {
        Some("Playing") => PlaybackState::Playing,
        Some("Paused") => PlaybackState::Paused,
        _ => PlaybackState::Stopped,
    }
}

fn to_now_playing(name: &str, p: &Props, at: Instant) -> NowPlaying {
    let empty = HashMap::new();
    let meta: HashMap<String, OwnedVariant> = p
        .get("Metadata")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| HashMap::try_from(v).ok())
        .unwrap_or(empty);
    let artist = match meta.get("xesam:artist").map(|v| &**v) {
        Some(Variant::Array(a)) => a
            .iter()
            .filter_map(|v| match v {
                Variant::Str(s) => Some(s.as_str().to_string()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(", "),
        Some(v) => str_of(v).unwrap_or_default().to_string(),
        None => String::new(),
    };
    NowPlaying {
        track: Track {
            title: meta
                .get("xesam:title")
                .and_then(|v| str_of(v))
                .unwrap_or_default()
                .to_string(),
            artist,
            album: meta
                .get("xesam:album")
                .and_then(|v| str_of(v))
                .filter(|s| !s.is_empty())
                .map(String::from),
            duration: meta.get("mpris:length").and_then(|v| micros(v)),
            source_app: name.trim_start_matches(PREFIX).to_string(),
        },
        state: status(p),
        position: p
            .get("Position")
            .and_then(|v| micros(v))
            .unwrap_or_default(),
        position_at: at,
        rate: match p.get("Rate").map(|v| &**v) {
            Some(Variant::F64(r)) => *r,
            _ => 1.0,
        },
    }
}

fn str_of<'a>(v: &'a Variant<'_>) -> Option<&'a str> {
    match v {
        Variant::Str(s) => Some(s.as_str()),
        _ => None,
    }
}

/// Players disagree on the integer type for microsecond values.
fn micros(v: &Variant<'_>) -> Option<Duration> {
    let us: u64 = match v {
        Variant::I64(n) => u64::try_from(*n).ok()?,
        Variant::U64(n) => *n,
        Variant::I32(n) => u64::try_from(*n).ok()?,
        Variant::U32(n) => u64::from(*n),
        _ => return None,
    };
    (us > 0).then(|| Duration::from_micros(us))
}

#[cfg(test)]
mod tests {
    use super::*;
    use PlaybackState::*;

    fn ps(list: &[(&str, PlaybackState)]) -> Vec<(String, PlaybackState)> {
        list.iter().map(|(n, s)| (n.to_string(), *s)).collect()
    }

    fn snap(app: &str, title: &str, state: PlaybackState, pos_s: u64, at: Instant) -> NowPlaying {
        NowPlaying {
            track: Track {
                title: title.into(),
                artist: "a".into(),
                album: None,
                duration: None,
                source_app: app.into(),
            },
            state,
            position: Duration::from_secs(pos_s),
            position_at: at,
            rate: 1.0,
        }
    }

    #[test]
    fn firefox_zero_while_playing_keeps_running_anchor() {
        let t0 = Instant::now();
        let prev = snap("firefox.instance_1", "x", Playing, 2, t0);
        let mut np = snap(
            "firefox.instance_1",
            "x",
            Playing,
            0,
            t0 + Duration::from_secs(5),
        );
        fix_firefox_position(Some(&prev), &mut np);
        assert_eq!(np, prev);
    }

    #[test]
    fn firefox_resumes_from_paused_position() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(1);
        let prev = snap("firefox.instance_1", "x", Paused, 25, t0);
        let mut np = snap("firefox.instance_1", "x", Playing, 0, t1);
        fix_firefox_position(Some(&prev), &mut np);
        assert_eq!((np.position, np.position_at), (Duration::from_secs(25), t1));
    }

    #[test]
    fn firefox_new_track_and_other_players_untouched() {
        let t0 = Instant::now();
        let prev = snap("firefox.instance_1", "x", Playing, 30, t0);
        let mut new_track = snap("firefox.instance_1", "y", Playing, 0, t0);
        fix_firefox_position(Some(&prev), &mut new_track);
        assert!(new_track.position.is_zero());

        let prev = snap("spotify", "x", Playing, 30, t0);
        let mut restart = snap("spotify", "x", Playing, 0, t0);
        fix_firefox_position(Some(&prev), &mut restart);
        assert!(restart.position.is_zero());
    }

    #[test]
    fn prefers_a_playing_player() {
        let p = ps(&[("firefox", Paused), ("spotify", Playing)]);
        assert_eq!(pick_player(None, &p).as_deref(), Some("spotify"));
        assert_eq!(pick_player(Some("firefox"), &p).as_deref(), Some("spotify"));
    }

    #[test]
    fn sticks_with_current_while_it_plays() {
        let p = ps(&[("spotify", Playing), ("firefox", Playing)]);
        assert_eq!(pick_player(Some("firefox"), &p).as_deref(), Some("firefox"));
    }

    #[test]
    fn keeps_paused_current_when_nothing_plays() {
        let p = ps(&[("spotify", Paused), ("firefox", Stopped)]);
        assert_eq!(pick_player(Some("firefox"), &p).as_deref(), Some("firefox"));
        assert_eq!(pick_player(None, &p).as_deref(), Some("spotify"));
        assert_eq!(pick_player(Some("gone"), &[]), None);
    }
}
