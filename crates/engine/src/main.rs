//! Phase 1 engine: prints the current lyric line in sync with the playing song.

use anyhow::{bail, Context, Result};
use lyricwall_core::{clock::SyncClock, title, NowPlaying, PlaybackState, Track};
use lyricwall_lyrics::{LyricsService, Outcome};
use lyricwall_media::{MediaSource, PlatformSource};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const TICK: Duration = Duration::from_millis(50);

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let offset_ms = parse_offset(std::env::args().skip(1))?;
    let service = Arc::new(LyricsService::new()?);
    tracing::info!("local .lrc overrides: {}", service.local_dir().display());
    let mut media = PlatformSource::default()
        .start()
        .await
        .context("starting media source")?;

    let mut clock = SyncClock::new(offset_ms);
    let (lyrics_tx, mut lyrics_rx) = mpsc::channel::<(Track, Outcome)>(4);
    // Raw (uncleaned) track, used only to detect track changes.
    let mut raw_track: Option<Track> = None;
    let mut cleaned: Option<Track> = None;
    let mut lyrics: Option<Outcome> = None;
    let mut printed: Option<usize> = None;
    let mut playing = false;
    let mut tick = tokio::time::interval(TICK);

    loop {
        tokio::select! {
            changed = media.changed() => {
                if changed.is_err() {
                    bail!("media source stopped");
                }
                let snap: Option<NowPlaying> = media.borrow_and_update().clone();
                let Some(np) = snap else {
                    clock.clear();
                    playing = false;
                    continue;
                };
                clock.update(&np);
                playing = np.state == PlaybackState::Playing;
                if !same_track(raw_track.as_ref(), &np.track) {
                    let t = title::clean(&np.track);
                    println!("\n♪ {} — {}  [{}]", t.artist, t.title, t.source_app);
                    raw_track = Some(np.track.clone());
                    cleaned = Some(t.clone());
                    lyrics = None;
                    printed = None;
                    let (svc, tx) = (service.clone(), lyrics_tx.clone());
                    tokio::spawn(async move {
                        match svc.fetch(&t).await {
                            Ok(o) => { let _ = tx.send((t, o)).await; }
                            Err(e) => tracing::warn!("lyrics lookup failed: {e}"),
                        }
                    });
                }
            }
            Some((t, outcome)) = lyrics_rx.recv() => {
                // Ignore results for a track that is no longer playing.
                if cleaned.as_ref() != Some(&t) {
                    continue;
                }
                match &outcome {
                    Outcome::Synced(l) => println!("  ({} synced lines)", l.lines.len()),
                    Outcome::Instrumental => println!("  (instrumental)"),
                    Outcome::NotFound => println!("  (no synced lyrics found)"),
                }
                lyrics = Some(outcome);
            }
            _ = tick.tick() => {
                let (true, Some(Outcome::Synced(l))) = (playing, &lyrics) else { continue };
                let Some(pos) = clock.position(Instant::now()) else { continue };
                let idx = l.line_at(pos);
                if idx != printed {
                    printed = idx;
                    if let Some(line) = idx.and_then(|i| l.lines.get(i)) {
                        let text = if line.text.is_empty() { "…" } else { &line.text };
                        println!("[{}] {text}", fmt_time(line.start));
                    }
                }
            }
        }
    }
}

fn same_track(a: Option<&Track>, b: &Track) -> bool {
    a.is_some_and(|a| a.title == b.title && a.artist == b.artist && a.source_app == b.source_app)
}

fn fmt_time(d: Duration) -> String {
    let s = d.as_secs();
    format!("{:02}:{:02}.{:02}", s / 60, s % 60, d.subsec_millis() / 10)
}

/// Accepts `--offset-ms N` or `--offset-ms=N`. Positive shows lyrics earlier.
fn parse_offset(mut args: impl Iterator<Item = String>) -> Result<i64> {
    let mut offset = 0;
    while let Some(a) = args.next() {
        let value = match a.strip_prefix("--offset-ms") {
            Some("") => args.next().context("--offset-ms needs a value")?,
            Some(v) if v.starts_with('=') => v[1..].to_string(),
            _ => bail!("unknown argument: {a}\nusage: lyricwall [--offset-ms N]"),
        };
        offset = value
            .parse()
            .with_context(|| format!("invalid --offset-ms value: {value}"))?;
    }
    Ok(offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> impl Iterator<Item = String> {
        list.iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn parses_offset_forms() {
        assert_eq!(parse_offset(args(&[])).unwrap(), 0);
        assert_eq!(parse_offset(args(&["--offset-ms", "-250"])).unwrap(), -250);
        assert_eq!(parse_offset(args(&["--offset-ms=300"])).unwrap(), 300);
        assert!(parse_offset(args(&["--offset-ms"])).is_err());
        assert!(parse_offset(args(&["--bogus"])).is_err());
    }
}
