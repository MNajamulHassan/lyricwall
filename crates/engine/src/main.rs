//! Phase 1 engine: prints the current lyric line in sync with the playing song.

mod display;

use anyhow::{bail, Context, Result};
use lyricwall_core::{clock::SyncClock, title, NowPlaying, PlaybackState, Track};
use lyricwall_lyrics::{LyricsService, Outcome};
use lyricwall_media::{MediaSource, PlatformSource};
use std::path::PathBuf;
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

    let args = parse_args(std::env::args().skip(1))?;
    if let Some(out) = &args.snapshot {
        let path = args
            .wallpaper
            .as_deref()
            .context("--snapshot needs --wallpaper")?;
        // shortcut: fixed snapshot size; take it from a flag if other sizes are needed.
        let image = lyricwall_render::load_image(path, 8192)?;
        lyricwall_render::snapshot(&image, args.text.as_deref(), (1920, 1080), out).await?;
        println!("wrote {}", out.display());
        return Ok(());
    }
    let screen = match &args.wallpaper {
        Some(path) => Some(start_display(path)?),
        None => None,
    };
    let offset_ms = args.offset_ms;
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
                    Screen::show(&screen, None);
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
                    Screen::show(&screen, None);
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
                    let line = idx.and_then(|i| l.lines.get(i));
                    Screen::show(&screen, line.map(|l| l.text.as_str()));
                    if let Some(line) = line {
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

/// Lets the tokio side change the wallpaper's lyric line and trigger a redraw.
struct Screen {
    lyric: display::SharedLyric,
    waker: lyricwall_host::Waker,
}

impl Screen {
    fn show(screen: &Option<Screen>, line: Option<&str>) {
        let Some(s) = screen else { return };
        if let Ok(mut current) = s.lyric.lock() {
            if current.as_deref() == line {
                return;
            }
            *current = line.map(String::from);
        }
        s.waker.wake();
    }
}

/// Starts the wallpaper on its own thread.
fn start_display(path: &std::path::Path) -> Result<Screen> {
    use lyricwall_host::DesktopHost;
    // shortcut: 8192 px is safe on desktop GPUs; query the real limit if a GPU rejects it.
    let image = lyricwall_render::load_image(path, 8192)?;
    let host = lyricwall_host::wayland::WaylandHost::connect(lyricwall_host::Layer::Background)
        .context("connecting to the Wayland compositor")?;
    let waker = host.waker();
    let lyric = display::SharedLyric::default();
    let app = display::Display::new(tokio::runtime::Handle::current(), image, lyric.clone());
    std::thread::Builder::new()
        .name("display".into())
        .spawn(move || {
            if let Err(e) = host.run(Box::new(app)) {
                tracing::error!("{e}");
            }
            // Without the wallpaper there's nothing to show; don't keep running silently.
            tracing::error!("wallpaper surface stopped, exiting");
            std::process::exit(1);
        })?;
    Ok(Screen { lyric, waker })
}

const USAGE: &str =
    "usage: lyricwall [--offset-ms N] [--wallpaper PATH] [--snapshot OUT.png [--text LINE]]";

#[derive(Debug, Default, PartialEq)]
struct Args {
    /// Positive shows lyrics earlier.
    offset_ms: i64,
    wallpaper: Option<PathBuf>,
    /// Render one frame to this PNG and exit.
    snapshot: Option<PathBuf>,
    /// Lyric line to draw in the snapshot.
    text: Option<String>,
}

/// Accepts `--flag VALUE` or `--flag=VALUE`.
fn parse_args(mut it: impl Iterator<Item = String>) -> Result<Args> {
    let mut args = Args::default();
    while let Some(a) = it.next() {
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) => (f.to_string(), Some(v.to_string())),
            None => (a.clone(), None),
        };
        let mut value = || -> Result<String> {
            inline
                .clone()
                .or_else(|| it.next())
                .with_context(|| format!("{flag} needs a value\n{USAGE}"))
        };
        match flag.as_str() {
            "--offset-ms" => {
                let v = value()?;
                args.offset_ms = v
                    .parse()
                    .with_context(|| format!("invalid --offset-ms value: {v}"))?;
            }
            "--wallpaper" => args.wallpaper = Some(value()?.into()),
            "--snapshot" => args.snapshot = Some(value()?.into()),
            "--text" => args.text = Some(value()?),
            _ => bail!("unknown argument: {a}\n{USAGE}"),
        }
    }
    Ok(args)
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
        let offset = |a: &[&str]| parse_args(args(a)).map(|a| a.offset_ms);
        assert_eq!(offset(&[]).unwrap(), 0);
        assert_eq!(offset(&["--offset-ms", "-250"]).unwrap(), -250);
        assert_eq!(offset(&["--offset-ms=300"]).unwrap(), 300);
        assert!(offset(&["--offset-ms"]).is_err());
        assert!(offset(&["--offset-ms", "x"]).is_err());
        assert!(offset(&["--bogus"]).is_err());
    }

    #[test]
    fn parses_paths() {
        let a = parse_args(args(&["--wallpaper", "a b.png", "--snapshot=out.png"])).unwrap();
        assert_eq!(a.wallpaper, Some(PathBuf::from("a b.png")));
        assert_eq!(a.snapshot, Some(PathBuf::from("out.png")));
        assert!(parse_args(args(&["--wallpaper"])).is_err());
    }
}
