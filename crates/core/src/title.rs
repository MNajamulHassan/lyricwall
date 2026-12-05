//! Turns raw player metadata (often browser tab titles) into a clean artist/title
//! suitable for a lyrics lookup.

use crate::Track;

const JUNK_WORDS: &[&str] = &[
    "official",
    "lyric",
    "lyrics",
    "audio",
    "video",
    "visualizer",
    "visualiser",
    "hd",
    "hq",
    "4k",
    "remaster",
    "remastered",
    "mv",
];

const BROWSERS: &[&str] = &[
    "firefox",
    "chrom",
    "brave",
    "edge",
    "opera",
    "vivaldi",
    "librewolf",
    "zen",
    // Firefox's AppUserModelId on Windows.
    "308046b0af4a39cb",
];

pub fn is_browser(source_app: &str) -> bool {
    let s = source_app.to_lowercase();
    BROWSERS.iter().any(|b| s.contains(b))
}

/// Returns a copy of `track` with cleaned `artist` and `title`.
pub fn clean(track: &Track) -> Track {
    let mut title = track.title.trim().to_string();
    for suffix in [" - YouTube", " – YouTube", " - YouTube Music"] {
        if let Some(t) = title.strip_suffix(suffix) {
            title = t.to_string();
        }
    }
    title = strip_junk_brackets(&title);
    if let Some((head, tail)) = title.rsplit_once(" - ") {
        if has_junk_word(tail) {
            title = head.to_string();
        }
    }

    let mut artist = clean_channel(&track.artist);
    let browser = is_browser(&track.source_app);
    if artist.is_empty() || browser {
        if let Some((a, t)) = title.split_once(" - ") {
            artist = a.trim().to_string();
            title = t.to_string();
        }
    }
    // Spotify web briefly reports the tab title "Title • Artist" with no artist.
    if artist.is_empty() {
        if let Some((t, a)) = title.split_once(" • ") {
            artist = a.trim().to_string();
            title = t.to_string();
        }
    }

    Track {
        title: squash(&title),
        artist: squash(&artist),
        // Browsers don't report a real album.
        album: if browser { None } else { track.album.clone() },
        ..track.clone()
    }
}

fn clean_channel(artist: &str) -> String {
    let a = artist.trim();
    let a = a.strip_suffix(" - Topic").unwrap_or(a);
    let a = a.strip_suffix("VEVO").unwrap_or(a);
    a.trim().to_string()
}

fn has_junk_word(s: &str) -> bool {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| JUNK_WORDS.contains(&w))
}

/// Removes `(...)` / `[...]` groups that contain junk words; keeps others like `(feat. X)`.
fn strip_junk_brackets(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find(['(', '[']) {
        let close_ch = if rest[open..].starts_with('(') {
            ')'
        } else {
            ']'
        };
        match rest[open..].find(close_ch) {
            Some(close) if has_junk_word(&rest[open + 1..open + close]) => {
                out.push_str(&rest[..open]);
                rest = &rest[open + close + 1..];
            }
            _ => {
                out.push_str(&rest[..=open]);
                rest = &rest[open + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(artist: &str, title: &str, app: &str) -> (String, String) {
        let t = clean(&Track {
            title: title.into(),
            artist: artist.into(),
            album: Some("Album".into()),
            duration: None,
            source_app: app.into(),
        });
        (t.artist, t.title)
    }

    fn pair(a: &str, t: &str) -> (String, String) {
        (a.into(), t.into())
    }

    #[test]
    fn strips_official_video_and_youtube_suffix() {
        assert_eq!(
            run("", "Song (Official Video) - YouTube", "firefox"),
            pair("", "Song")
        );
    }

    #[test]
    fn splits_artist_when_missing() {
        assert_eq!(
            run("", "Artist - Song [Official Audio]", "mpv"),
            pair("Artist", "Song")
        );
    }

    #[test]
    fn browser_title_overrides_channel_artist() {
        assert_eq!(
            run(
                "ArtistVEVO",
                "Artist - Song (Official Music Video)",
                "chromium"
            ),
            pair("Artist", "Song")
        );
    }

    #[test]
    fn channel_suffixes_removed() {
        assert_eq!(run("ArtistVEVO", "Song", "firefox"), pair("Artist", "Song"));
        assert_eq!(
            run("Artist - Topic", "Song", "firefox"),
            pair("Artist", "Song")
        );
    }

    #[test]
    fn remaster_tags_removed() {
        assert_eq!(
            run("A", "Song - Remastered 2011", "spotify"),
            pair("A", "Song")
        );
        assert_eq!(
            run("A", "Song (2011 Remaster)", "spotify"),
            pair("A", "Song")
        );
    }

    #[test]
    fn lyrics_hd_4k_tags_removed() {
        assert_eq!(run("A", "Song (Lyrics) [HD]", "spotify"), pair("A", "Song"));
        assert_eq!(run("A", "Song [4K]", "spotify"), pair("A", "Song"));
    }

    #[test]
    fn keeps_meaningful_brackets() {
        assert_eq!(
            run("A", "Song (feat. B) (Interlude)", "spotify"),
            pair("A", "Song (feat. B) (Interlude)")
        );
    }

    #[test]
    fn known_artist_not_split_outside_browser() {
        assert_eq!(
            run("A", "Part One - Part Two", "spotify"),
            pair("A", "Part One - Part Two")
        );
    }

    #[test]
    fn spotify_web_tab_title_split() {
        assert_eq!(
            run("", "Open Hearts • The Weeknd", "chromium"),
            pair("The Weeknd", "Open Hearts")
        );
    }

    #[test]
    fn windows_browser_ids_detected() {
        assert!(is_browser("308046B0AF4A39CB"));
        assert!(is_browser("MSEdge"));
        assert!(is_browser("Chrome"));
        assert!(!is_browser("Spotify.exe"));
    }

    #[test]
    fn browser_drops_album() {
        let t = clean(&Track {
            title: "A - B".into(),
            artist: String::new(),
            album: Some("x".into()),
            duration: None,
            source_app: "firefox".into(),
        });
        assert_eq!(t.album, None);
    }
}
