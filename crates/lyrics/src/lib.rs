//! Lyrics lookup: local `.lrc` override → disk cache → LRCLIB.

use lyricwall_core::{lrc::Lyrics, Track};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

const API: &str = "https://lrclib.net/api";
const USER_AGENT: &str = concat!(
    "lyricwall/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/MNajamulHassan/lyricwall)"
);
const MAX_DURATION_DIFF: f64 = 3.0;

#[derive(Debug, thiserror::Error)]
pub enum LyricsError {
    #[error("could not determine cache/config directories")]
    NoDirs,
    #[error("LRCLIB request failed: {0}")]
    Http(#[from] reqwest::Error),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Synced(Lyrics),
    Instrumental,
    NotFound,
}

/// What we store on disk per track. `synced == None && !instrumental` means "not found".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Cached {
    synced: Option<String>,
    instrumental: bool,
}

impl Cached {
    fn into_outcome(self) -> Outcome {
        match self.synced {
            Some(lrc) => Outcome::Synced(Lyrics::parse(&lrc)),
            None if self.instrumental => Outcome::Instrumental,
            None => Outcome::NotFound,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    duration: Option<f64>,
    #[serde(default)]
    instrumental: bool,
    synced_lyrics: Option<String>,
}

impl Record {
    fn usable(&self) -> bool {
        self.instrumental || self.synced_lyrics.is_some()
    }

    fn into_cached(self) -> Cached {
        Cached {
            synced: self.synced_lyrics,
            instrumental: self.instrumental,
        }
    }
}

pub struct LyricsService {
    client: reqwest::Client,
    cache_dir: PathBuf,
    local_dir: PathBuf,
}

impl LyricsService {
    /// Uses the platform cache dir and `<config>/lyrics` for user `.lrc` overrides.
    pub fn new() -> Result<Self, LyricsError> {
        let dirs =
            directories::ProjectDirs::from("", "", "lyricwall").ok_or(LyricsError::NoDirs)?;
        Self::with_dirs(
            dirs.cache_dir().join("lyrics"),
            dirs.config_dir().join("lyrics"),
        )
    }

    pub fn with_dirs(cache_dir: PathBuf, local_dir: PathBuf) -> Result<Self, LyricsError> {
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self {
            client,
            cache_dir,
            local_dir,
        })
    }

    pub fn local_dir(&self) -> &Path {
        &self.local_dir
    }

    /// `track` should already be cleaned with `lyricwall_core::title::clean`.
    pub async fn fetch(&self, track: &Track) -> Result<Outcome, LyricsError> {
        if let Some(lrc) = find_local(&self.local_dir, &track.artist, &track.title) {
            tracing::debug!("using local .lrc override");
            return Ok(Outcome::Synced(Lyrics::parse(&lrc)));
        }

        let path = self.cache_dir.join(format!(
            "{}.json",
            cache_key(&track.artist, &track.title, track.duration)
        ));
        if let Some(c) = read_cache(&path) {
            tracing::debug!(?path, "lyrics cache hit");
            return Ok(c.into_outcome());
        }

        let cached = self.query(track).await?;
        if let Err(e) = write_cache(&path, &cached) {
            tracing::warn!(?path, "could not write lyrics cache: {e}");
        }
        Ok(cached.into_outcome())
    }

    async fn query(&self, track: &Track) -> Result<Cached, LyricsError> {
        let mut params = vec![
            ("track_name", track.title.clone()),
            ("artist_name", track.artist.clone()),
        ];
        if let Some(album) = &track.album {
            params.push(("album_name", album.clone()));
        }
        if let Some(d) = track.duration {
            params.push(("duration", d.as_secs().to_string()));
        }

        // `/get` rejects an empty artist with 400, so go straight to search then.
        let has_artist = !track.artist.is_empty();
        if has_artist {
            let resp = self
                .client
                .get(format!("{API}/get"))
                .query(&params)
                .send()
                .await?;
            if resp.status() != reqwest::StatusCode::NOT_FOUND {
                let rec: Record = resp.error_for_status()?.json().await?;
                if rec.usable() {
                    return Ok(rec.into_cached());
                }
            }
        }

        // `/get` missed or only had plain lyrics: search and take the closest duration.
        let search = if has_artist {
            &params[..2]
        } else {
            &params[..1]
        };
        let results: Vec<Record> = self
            .client
            .get(format!("{API}/search"))
            .query(search)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(pick_closest(results, track.duration)
            .map(Record::into_cached)
            .unwrap_or(Cached {
                synced: None,
                instrumental: false,
            }))
    }
}

fn pick_closest(results: Vec<Record>, duration: Option<Duration>) -> Option<Record> {
    let usable = results.into_iter().filter(Record::usable);
    let Some(want) = duration.map(|d| d.as_secs_f64()) else {
        return usable.into_iter().next();
    };
    usable
        .filter_map(|r| Some(((r.duration? - want).abs(), r)))
        .filter(|(diff, _)| *diff <= MAX_DURATION_DIFF)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, r)| r)
}

/// Lowercase alphanumerics separated by single `_`. Safe as a filename on every OS.
fn normalize(s: &str) -> String {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

fn cache_key(artist: &str, title: &str, duration: Option<Duration>) -> String {
    let mut key: String = format!("{}-{}", normalize(artist), normalize(title))
        .chars()
        .take(120)
        .collect();
    match duration {
        Some(d) => key.push_str(&format!("-{}", d.as_secs_f64().round() as u64)),
        None => key.push_str("-nodur"),
    }
    key
}

/// Matches `<local_dir>/Artist - Title.lrc` ignoring case and punctuation.
fn find_local(dir: &Path, artist: &str, title: &str) -> Option<String> {
    let want = normalize(&format!("{artist} {title}"));
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lrc"))
                && p.file_stem()
                    .is_some_and(|s| normalize(&s.to_string_lossy()) == want)
        })
        .and_then(|p| std::fs::read_to_string(p).ok())
}

fn read_cache(path: &Path) -> Option<Cached> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn write_cache(path: &Path, c: &Cached) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_string(c)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(duration: f64, synced: Option<&str>) -> Record {
        Record {
            duration: Some(duration),
            instrumental: false,
            synced_lyrics: synced.map(String::from),
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lyricwall-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn cache_key_normalizes() {
        assert_eq!(
            cache_key(
                "AC/DC",
                "  Back in Black! ",
                Some(Duration::from_millis(255_600))
            ),
            "ac_dc-back_in_black-256"
        );
        assert_eq!(cache_key("Ä b", "C", None), "ä_b-c-nodur");
    }

    #[test]
    fn picks_closest_usable_within_tolerance() {
        let results = vec![
            rec(200.0, Some("far")),
            rec(181.0, None),
            rec(182.5, Some("close")),
            rec(178.0, Some("ok")),
        ];
        let got = pick_closest(results, Some(Duration::from_secs(181)));
        assert_eq!(got.and_then(|r| r.synced_lyrics).as_deref(), Some("close"));
    }

    #[test]
    fn rejects_results_outside_tolerance() {
        let results = vec![rec(190.0, Some("x"))];
        assert!(pick_closest(results, Some(Duration::from_secs(180))).is_none());
    }

    #[test]
    fn without_duration_takes_first_usable() {
        let results = vec![rec(1.0, None), rec(2.0, Some("y"))];
        let got = pick_closest(results, None);
        assert_eq!(got.and_then(|r| r.synced_lyrics).as_deref(), Some("y"));
    }

    #[test]
    fn cache_roundtrip_hit_and_not_found() {
        let dir = temp_dir("cache");
        let hit = Cached {
            synced: Some("[00:01.00]hi".into()),
            instrumental: false,
        };
        let miss = Cached {
            synced: None,
            instrumental: false,
        };
        write_cache(&dir.join("sub/a.json"), &hit).unwrap();
        write_cache(&dir.join("b.json"), &miss).unwrap();
        assert_eq!(read_cache(&dir.join("sub/a.json")), Some(hit));
        assert_eq!(
            read_cache(&dir.join("b.json")).map(Cached::into_outcome),
            Some(Outcome::NotFound)
        );
        assert_eq!(read_cache(&dir.join("missing.json")), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn finds_local_override_ignoring_case_and_punctuation() {
        let dir = temp_dir("local");
        std::fs::write(dir.join("Daft Punk - One More Time.LRC"), "[00:01.00]x").unwrap();
        assert!(find_local(&dir, "daft punk", "one more time").is_some());
        assert!(find_local(&dir, "daft punk", "around the world").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
