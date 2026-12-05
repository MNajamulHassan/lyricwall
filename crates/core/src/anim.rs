//! Line change animation: the old line fades out, then the new one fades in.

use std::time::{Duration, Instant};

pub const FADE: Duration = Duration::from_millis(350);

#[derive(Debug, Clone, Default)]
pub struct LineTransition {
    current: Option<String>,
    previous: Option<String>,
    changed_at: Option<Instant>,
}

impl LineTransition {
    /// Switches to `line` at `now`. Blank lines count as "no text". No-op if unchanged.
    pub fn set(&mut self, line: Option<&str>, now: Instant) {
        let line = line.filter(|l| !l.trim().is_empty());
        if line == self.current.as_deref() {
            return;
        }
        self.previous = self.current.take();
        self.current = line.map(String::from);
        self.changed_at = Some(now);
    }

    /// Lines to draw with their opacity, at most two.
    pub fn visible(&self, now: Instant) -> Vec<(&str, f32)> {
        let t = self.progress(now);
        let mut out = Vec::new();
        // Old line is gone by the middle; new line starts a little before that,
        // so there's no blank gap but the two barely overlap.
        if let Some(p) = &self.previous {
            let a = 1.0 - smoothstep(0.0, 0.5, t);
            if a > 0.0 {
                out.push((p.as_str(), a));
            }
        }
        if let Some(c) = &self.current {
            let a = smoothstep(0.35, 1.0, t);
            if a > 0.0 {
                out.push((c.as_str(), a));
            }
        }
        out
    }

    /// True while a fade is still running, i.e. frames are needed.
    pub fn animating(&self, now: Instant) -> bool {
        self.progress(now) < 1.0
    }

    fn progress(&self, now: Instant) -> f32 {
        match self.changed_at {
            Some(at) => {
                (now.saturating_duration_since(at).as_secs_f32() / FADE.as_secs_f32()).min(1.0)
            }
            None => 1.0,
        }
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t0: Instant, frac: f32) -> Instant {
        t0 + FADE.mul_f32(frac)
    }

    #[test]
    fn idle_until_first_line() {
        let t = LineTransition::default();
        let now = Instant::now();
        assert!(!t.animating(now));
        assert!(t.visible(now).is_empty());
    }

    #[test]
    fn first_line_fades_in() {
        let t0 = Instant::now();
        let mut t = LineTransition::default();
        t.set(Some("hello"), t0);
        assert!(t.animating(t0));
        assert!(t.visible(t0).is_empty(), "fully transparent at the start");
        let mid = t.visible(at(t0, 0.7));
        assert_eq!(mid.len(), 1);
        assert!(mid[0].1 > 0.0 && mid[0].1 < 1.0);
        assert_eq!(t.visible(at(t0, 1.0)), vec![("hello", 1.0)]);
        assert!(!t.animating(at(t0, 1.0)));
    }

    #[test]
    fn crossfade_old_out_new_in() {
        let t0 = Instant::now();
        let mut t = LineTransition::default();
        t.set(Some("a"), t0);
        let t1 = at(t0, 2.0);
        t.set(Some("b"), t1);
        assert_eq!(t.visible(t1), vec![("a", 1.0)]);
        let early = t.visible(at(t1, 0.2));
        assert_eq!(early.len(), 1);
        assert_eq!(early[0].0, "a");
        assert_eq!(t.visible(at(t1, 1.0)), vec![("b", 1.0)]);
    }

    #[test]
    fn same_line_does_not_restart() {
        let t0 = Instant::now();
        let mut t = LineTransition::default();
        t.set(Some("a"), t0);
        t.set(Some("a"), at(t0, 2.0));
        assert!(!t.animating(at(t0, 2.0)));
    }

    #[test]
    fn blank_and_none_fade_out() {
        let t0 = Instant::now();
        let mut t = LineTransition::default();
        t.set(Some("a"), t0);
        let t1 = at(t0, 2.0);
        t.set(Some("   "), t1);
        assert!(t.animating(t1));
        assert!(t.visible(at(t1, 1.0)).is_empty());
        t.set(None, at(t1, 2.0));
        assert!(!t.animating(at(t1, 2.0)), "None after blank is no change");
    }
}
