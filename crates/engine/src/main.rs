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
/// Debug overlay refresh: every 5 ticks = 4 times a second.
const DEBUG_EVERY_TICKS: u64 = 5;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let args = parse_args(std::env::args().skip(1))?;
    if let Some(out) = &args.depth_map {
        let path = args
            .wallpaper
            .as_deref()
            .context("--depth-map needs --wallpaper")?;
        return write_depth_map(path, out).await;
    }
    if let Some(out) = &args.snapshot {
        let path = args
            .wallpaper
            .as_deref()
            .context("--snapshot needs --wallpaper")?;
        // shortcut: fixed snapshot size; take it from a flag if other sizes are needed.
        let image = lyricwall_render::load_image(path, 8192)?;
        let depth = if args.scene {
            Some(depth_for(path, print_status).await?)
        } else {
            None
        };
        let debug = args.debug.then_some(
            "fps: 60\ntrack: Artist — Song  [spotify]\nlyrics: line 12/39\nplayer: Playing at 01:23.45  (reported 0.2s ago)\nclock: 01:23.65  (offset +0 ms)",
        );
        lyricwall_render::snapshot(
            &image,
            args.text.as_deref(),
            debug,
            depth.as_ref().map(|d| lyricwall_render::SnapshotDepth {
                width: d.width,
                height: d.height,
                data: &d.data,
                settings: args.scene_settings(),
                pointer: args.pointer,
            }),
            args.text_height(),
            (1920, 1080),
            out,
        )
        .await?;
        println!("wrote {}", out.display());
        return Ok(());
    }
    let screen = match &args.wallpaper {
        Some(path) => Some(start_display(
            path,
            args.scene_settings(),
            args.text_height(),
        )?),
        None => None,
    };
    if let (true, Some(path)) = (args.scene, &args.wallpaper) {
        start_scene(path.clone(), screen.clone());
    }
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
    let mut toggle = debug_toggle()?;
    let mut debug_on = false;
    let mut last_np: Option<NowPlaying> = None;
    let mut ticks: u64 = 0;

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
                last_np = Some(np.clone());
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
            () = toggled(&mut toggle) => {
                debug_on = !debug_on;
                tracing::info!("debug overlay {}", if debug_on { "on" } else { "off" });
                if !debug_on {
                    Screen::debug(&screen, None);
                }
            }
            _ = tick.tick() => {
                ticks += 1;
                if debug_on && ticks.is_multiple_of(DEBUG_EVERY_TICKS) {
                    let text = debug_text(last_np.as_ref(), cleaned.as_ref(), lyrics.as_ref(), printed, &clock);
                    Screen::debug(&screen, Some(text));
                }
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

#[cfg(unix)]
type Toggle = tokio::signal::unix::Signal;
#[cfg(not(unix))]
type Toggle = ();

/// SIGUSR1 toggles the debug overlay (bind `pkill -USR1 -x lyricwall` to a key).
// shortcut: Windows has no SIGUSR1; it gets a real global hotkey with the WorkerW host.
fn debug_toggle() -> Result<Toggle> {
    #[cfg(unix)]
    return tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined1())
        .context("listening for SIGUSR1");
    #[cfg(not(unix))]
    return Ok(());
}

#[allow(clippy::unused_async)]
async fn toggled(_t: &mut Toggle) {
    #[cfg(unix)]
    if _t.recv().await.is_some() {
        return;
    }
    std::future::pending::<()>().await;
}

fn debug_text(
    np: Option<&NowPlaying>,
    track: Option<&Track>,
    lyrics: Option<&Outcome>,
    line: Option<usize>,
    clock: &SyncClock,
) -> String {
    let now = Instant::now();
    let mut out = Vec::new();
    match track {
        Some(t) => out.push(format!(
            "track: {} — {}  [{}]",
            t.artist, t.title, t.source_app
        )),
        None => out.push("track: none".into()),
    }
    let lyrics_desc = match lyrics {
        Some(Outcome::Synced(l)) => {
            let at = line.map_or("-".into(), |i| (i + 1).to_string());
            format!("line {at}/{}", l.lines.len())
        }
        Some(Outcome::Instrumental) => "instrumental".into(),
        Some(Outcome::NotFound) => "no synced lyrics".into(),
        None => "loading…".into(),
    };
    out.push(format!("lyrics: {lyrics_desc}"));
    if let Some(np) = np {
        let age = now.saturating_duration_since(np.position_at);
        out.push(format!(
            "player: {:?} at {}  (reported {:.1}s ago)",
            np.state,
            fmt_time(np.position),
            age.as_secs_f32()
        ));
    }
    match clock.position(now) {
        Some(p) => out.push(format!(
            "clock: {}  (offset {:+} ms)",
            fmt_time(p),
            clock.offset_ms
        )),
        None => out.push("clock: -".into()),
    }
    out.join("\n")
}

fn same_track(a: Option<&Track>, b: &Track) -> bool {
    a.is_some_and(|a| a.title == b.title && a.artist == b.artist && a.source_app == b.source_app)
}

fn fmt_time(d: Duration) -> String {
    let s = d.as_secs();
    format!("{:02}:{:02}.{:02}", s / 60, s % 60, d.subsec_millis() / 10)
}

fn cache_dir() -> Result<PathBuf> {
    directories::ProjectDirs::from("", "", "lyricwall")
        .map(|d| d.cache_dir().to_path_buf())
        .context("could not determine the cache directory")
}

/// Depth map for `wallpaper`: from the cache, or by running the model (downloading it
/// first if needed). `status` receives human-readable progress.
async fn depth_for(
    wallpaper: &std::path::Path,
    mut status: impl FnMut(String),
) -> Result<lyricwall_depth::DepthMap> {
    let cached = lyricwall_depth::cache::cache_path(&cache_dir()?.join("depth"), wallpaper)?;
    if let Some(depth) = lyricwall_depth::cache::load(&cached) {
        tracing::info!("depth map from cache: {}", cached.display());
        return Ok(depth);
    }
    let mut last = None;
    let model = lyricwall_depth::model::ensure_model(&cache_dir()?.join("models"), |p| {
        if let Some(total) = p.total.filter(|t| *t > 0) {
            let pct = p.done * 100 / total;
            if last != Some(pct) {
                last = Some(pct);
                status(format!("Downloading depth model {pct}%"));
            }
        }
    })
    .await?;
    status("Generating depth map…".into());
    let image = lyricwall_render::load_image(wallpaper, 8192)?;
    let started = Instant::now();
    let depth = tokio::task::spawn_blocking(move || -> Result<lyricwall_depth::DepthMap> {
        let mut estimator = lyricwall_depth::DepthEstimator::new(&model)?;
        tracing::info!("model loaded in {:.2}s", started.elapsed().as_secs_f32());
        Ok(estimator.estimate(&image)?)
    })
    .await??;
    tracing::info!(
        "depth map {}x{} in {:.2}s total",
        depth.width,
        depth.height,
        started.elapsed().as_secs_f32()
    );
    if let Err(e) = lyricwall_depth::cache::store(&cached, &depth) {
        tracing::warn!("could not cache depth map: {e}");
    }
    Ok(depth)
}

/// Loads or generates the depth map in the background, showing progress on the
/// wallpaper; lyrics stay flat until it's ready.
fn start_scene(wallpaper: PathBuf, screen: Option<Screen>) {
    tokio::spawn(async move {
        let progress = |msg: String| {
            print_status(msg.clone());
            Screen::status(&screen, Some(msg));
        };
        match depth_for(&wallpaper, progress).await {
            Ok(depth) => {
                tracing::info!("Scene mode ready");
                Screen::depth(&screen, depth);
                Screen::status(&screen, None);
            }
            Err(e) => {
                tracing::error!("Scene mode unavailable: {e:#}");
                Screen::status(&screen, Some(format!("Scene mode unavailable: {e}")));
                tokio::time::sleep(Duration::from_secs(15)).await;
                Screen::status(&screen, None);
            }
        }
    });
}

fn print_status(msg: String) {
    // Progress overwrites one terminal line; other messages get their own.
    if msg.starts_with("Downloading") {
        eprint!("\r{msg}");
    } else {
        eprintln!("\n{msg}");
    }
}

async fn write_depth_map(wallpaper: &std::path::Path, out: &std::path::Path) -> Result<()> {
    let depth = depth_for(wallpaper, print_status).await?;
    depth.save_png(out)?;
    println!("wrote {}", out.display());
    Ok(())
}

/// Lets the tokio side change the wallpaper's lyric line and trigger a redraw.
#[derive(Clone)]
struct Screen {
    state: display::SharedState,
    waker: lyricwall_host::Waker,
}

impl Screen {
    fn show(screen: &Option<Screen>, line: Option<&str>) {
        Self::update(screen, |s| {
            let changed = s.lyric.as_deref() != line;
            s.lyric = line.map(String::from);
            changed
        });
    }

    fn status(screen: &Option<Screen>, text: Option<String>) {
        Self::update(screen, |s| {
            let changed = s.status != text;
            s.status = text;
            changed
        });
    }

    fn depth(screen: &Option<Screen>, depth: lyricwall_depth::DepthMap) {
        Self::update(screen, |s| {
            s.depth = Some(std::sync::Arc::new(depth));
            true
        });
    }

    fn debug(screen: &Option<Screen>, text: Option<String>) {
        Self::update(screen, |s| {
            let changed = s.debug != text;
            s.debug = text;
            changed
        });
    }

    /// Applies `f`; redraws only if it reports a change.
    fn update(screen: &Option<Screen>, f: impl FnOnce(&mut display::ScreenState) -> bool) {
        let Some(s) = screen else { return };
        let changed = match s.state.lock() {
            Ok(mut state) => f(&mut state),
            Err(_) => false,
        };
        if changed {
            s.waker.wake();
        }
    }
}

/// Starts the wallpaper on its own thread, on Wayland if available, else X11.
fn start_display(
    path: &std::path::Path,
    scene: lyricwall_render::SceneSettings,
    text_height: f32,
) -> Result<Screen> {
    use lyricwall_host::{wayland::WaylandHost, x11::X11Host, Layer};
    // shortcut: 8192 px is safe on desktop GPUs; query the real limit if a GPU rejects it.
    let image = lyricwall_render::load_image(path, 8192)?;
    let state = display::SharedState::default();
    let app = display::Display::new(
        tokio::runtime::Handle::current(),
        image,
        state.clone(),
        scene,
        text_height,
    );
    let waker = if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
        let host = WaylandHost::connect(Layer::Background)
            .context("connecting to the Wayland compositor")?;
        spawn_host(host, app)?
    } else {
        let host = X11Host::connect().context("connecting to the X server")?;
        spawn_host(host, app)?
    };
    Ok(Screen { state, waker })
}

fn spawn_host<H>(host: H, app: display::Display) -> Result<lyricwall_host::Waker>
where
    H: lyricwall_host::DesktopHost + Send + 'static,
{
    let waker = host.waker();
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
    Ok(waker)
}

const USAGE: &str =
    "usage: lyricwall [--offset-ms N] [--wallpaper PATH] [--height H] [--scene [--depth Z] [--feather F] [--parallax S]] [--snapshot OUT.png [--text LINE] [--debug] [--pointer X,Y]] [--depth-map OUT.png]";

#[derive(Debug, Default, PartialEq)]
struct Args {
    /// Positive shows lyrics earlier.
    offset_ms: i64,
    wallpaper: Option<PathBuf>,
    /// Render one frame to this PNG and exit.
    snapshot: Option<PathBuf>,
    /// Lyric line to draw in the snapshot.
    text: Option<String>,
    /// Draw a sample debug overlay in the snapshot.
    debug: bool,
    /// Generate the wallpaper's depth map, save it to this PNG and exit.
    depth_map: Option<PathBuf>,
    /// Scene mode: place lyrics inside the wallpaper using its depth map.
    scene: bool,
    /// Text depth, 0 (far) ..= 1 (near).
    depth: Option<f32>,
    /// Soft edge width in depth units.
    feather: Option<f32>,
    /// Vertical centre of the lyrics, 0 (top) ..= 1 (bottom).
    height: Option<f32>,
    /// Mouse parallax strength (fraction of the screen); 0 disables.
    parallax: Option<f32>,
    /// Snapshot only: pointer position "X,Y" in 0..=1 for the parallax.
    pointer: Option<(f32, f32)>,
}

impl Args {
    fn text_height(&self) -> f32 {
        self.height.unwrap_or(lyricwall_render::DEFAULT_TEXT_HEIGHT)
    }

    fn scene_settings(&self) -> lyricwall_render::SceneSettings {
        let d = lyricwall_render::SceneSettings::default();
        lyricwall_render::SceneSettings {
            text_depth: self.depth.unwrap_or(d.text_depth),
            feather: self.feather.unwrap_or(d.feather),
            parallax: self.parallax.unwrap_or(d.parallax),
        }
    }
}

fn parse_unit(flag: &str, v: &str) -> Result<f32> {
    let x: f32 = v
        .parse()
        .with_context(|| format!("invalid {flag} value: {v}"))?;
    if !(0.0..=1.0).contains(&x) {
        bail!("{flag} must be between 0 and 1, got {v}");
    }
    Ok(x)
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
            "--debug" => args.debug = true,
            "--depth-map" => args.depth_map = Some(value()?.into()),
            "--scene" => args.scene = true,
            "--depth" => args.depth = Some(parse_unit(&flag, &value()?)?),
            "--feather" => args.feather = Some(parse_unit(&flag, &value()?)?),
            "--height" => args.height = Some(parse_unit(&flag, &value()?)?),
            "--parallax" => args.parallax = Some(parse_unit(&flag, &value()?)?),
            "--pointer" => {
                let v = value()?;
                let (x, y) = v
                    .split_once(',')
                    .with_context(|| format!("--pointer wants X,Y, got {v}"))?;
                args.pointer = Some((parse_unit(&flag, x)?, parse_unit(&flag, y)?));
            }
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

    #[test]
    fn parses_scene_flags_and_rejects_out_of_range() {
        let a = parse_args(args(&["--scene", "--depth", "0.7", "--feather=0.1"])).unwrap();
        assert!(a.scene);
        let s = a.scene_settings();
        assert_eq!((s.text_depth, s.feather), (0.7, 0.1));
        assert!(parse_args(args(&["--depth", "1.5"])).is_err());
        assert!(parse_args(args(&["--feather", "-0.1"])).is_err());
    }
}
