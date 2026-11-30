//! LRC parsing (line-level). Enhanced `<mm:ss.xx>` word tags are stripped for now.

use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub start: Duration,
    /// Empty text marks an instrumental gap.
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lyrics {
    pub lines: Vec<Line>,
}

impl Lyrics {
    pub fn parse(src: &str) -> Self {
        let mut offset_ms: i64 = 0;
        let mut raw: Vec<(i64, String)> = Vec::new();

        for line in src.lines() {
            let mut rest = line.trim();
            let mut stamps = Vec::new();
            while let Some(after) = rest.strip_prefix('[') {
                let Some(end) = after.find(']') else { break };
                let tag = &after[..end];
                if let Some(t) = parse_time(tag) {
                    stamps.push(t);
                } else if let Some(v) = tag.strip_prefix("offset:") {
                    offset_ms = v.trim().parse().unwrap_or(0);
                }
                rest = after[end + 1..].trim_start();
            }
            let text = strip_word_tags(rest);
            for t in stamps {
                raw.push((t, text.clone()));
            }
        }

        // LRC spec: a positive offset makes lyrics appear sooner.
        let mut lines: Vec<Line> = raw
            .into_iter()
            .map(|(t, text)| Line {
                start: Duration::from_millis((t - offset_ms).max(0) as u64),
                text,
            })
            .collect();
        lines.sort_by_key(|l| l.start);
        Self { lines }
    }

    /// Index of the line active at `pos`, or `None` before the first line.
    pub fn line_at(&self, pos: Duration) -> Option<usize> {
        self.lines
            .partition_point(|l| l.start <= pos)
            .checked_sub(1)
    }
}

/// Parses `mm:ss`, `mm:ss.x`, `mm:ss.xx` or `mm:ss.xxx` into milliseconds.
fn parse_time(tag: &str) -> Option<i64> {
    let (mm, rest) = tag.split_once(':')?;
    let (ss, frac) = rest.split_once('.').unwrap_or((rest, ""));
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !all_digits(mm)
        || !all_digits(ss)
        || frac.len() > 3
        || !(frac.is_empty() || all_digits(frac))
    {
        return None;
    }
    let ss: i64 = ss.parse().ok()?;
    if ss >= 60 {
        return None;
    }
    let frac_ms: i64 = if frac.is_empty() {
        0
    } else {
        format!("{frac:0<3}").parse().ok()?
    };
    Some(mm.parse::<i64>().ok()? * 60_000 + ss * 1000 + frac_ms)
}

fn strip_word_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find('<') {
        match rest[open..].find('>') {
            Some(close) if parse_time(&rest[open + 1..open + close]).is_some() => {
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
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    fn starts(l: &Lyrics) -> Vec<u64> {
        l.lines.iter().map(|l| l.start.as_millis() as u64).collect()
    }

    #[test]
    fn parses_two_and_three_digit_fractions() {
        let l = Lyrics::parse("[00:01.50]a\n[01:02.345]b\n[00:03]c");
        assert_eq!(starts(&l), vec![1500, 3000, 62_345]);
        assert_eq!(l.lines[0].text, "a");
    }

    #[test]
    fn repeated_timestamps_and_sorting() {
        let l = Lyrics::parse("[00:30.00]second\n[00:12.00][01:30.00]chorus");
        assert_eq!(starts(&l), vec![12_000, 30_000, 90_000]);
        assert_eq!(l.lines[0].text, "chorus");
        assert_eq!(l.lines[2].text, "chorus");
    }

    #[test]
    fn metadata_ignored_and_offset_applied() {
        let l = Lyrics::parse("[ar:Someone]\n[ti:Song]\n[offset:+500]\n[00:02.00]x\n[00:00.20]y");
        assert_eq!(starts(&l), vec![0, 1500]);
    }

    #[test]
    fn crlf_garbage_and_instrumental_gaps() {
        let l = Lyrics::parse("[00:01.00]hello\r\nnot a lyric\r\n[bad:tag\r\n[00:05.00]\r\n");
        assert_eq!(starts(&l), vec![1000, 5000]);
        assert_eq!(l.lines[0].text, "hello");
        assert_eq!(l.lines[1].text, "");
    }

    #[test]
    fn strips_enhanced_word_tags() {
        let l = Lyrics::parse("[00:01.00]<00:01.00>Hello <00:01.40>world <a>");
        assert_eq!(l.lines[0].text, "Hello world <a>");
    }

    #[test]
    fn line_at_boundaries() {
        let l = Lyrics::parse("[00:01.00]a\n[00:03.00]b");
        assert_eq!(l.line_at(ms(999)), None);
        assert_eq!(l.line_at(ms(1000)), Some(0));
        assert_eq!(l.line_at(ms(2999)), Some(0));
        assert_eq!(l.line_at(ms(3000)), Some(1));
        assert_eq!(l.line_at(ms(999_999)), Some(1));
        assert_eq!(Lyrics::default().line_at(ms(5)), None);
    }
}
