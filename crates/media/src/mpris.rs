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
                let snap = match poll(&conn, &mut current).await {
                    Ok(s) => s,
                    Err(e) => {
                        tracing::debug!("MPRIS poll failed: {e}");
                        continue;
                    }
                };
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
