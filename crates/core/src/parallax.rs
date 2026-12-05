//! Smoothed mouse offset for depth parallax.

use std::time::{Duration, Instant};

/// Time constant of the easing: ~63% of the way to the target after this long.
const SMOOTHING: Duration = Duration::from_millis(150);
/// Close enough to stop animating.
const SETTLE: f32 = 0.002;

/// Offset in -1..=1 on each axis; 0 = pointer centred or gone.
#[derive(Debug, Clone, Default)]
pub struct Parallax {
    current: [f32; 2],
    target: [f32; 2],
    last: Option<Instant>,
}

impl Parallax {
    /// `pos` is the pointer in 0..=1 surface coordinates, or `None` when it left the
    /// desktop (the view drifts back to centre).
    pub fn set_pointer(&mut self, pos: Option<(f32, f32)>) {
        self.target = match pos {
            Some((x, y)) => [
                ((x - 0.5) * 2.0).clamp(-1.0, 1.0),
                ((y - 0.5) * 2.0).clamp(-1.0, 1.0),
            ],
            None => [0.0, 0.0],
        };
    }

    /// Advances the easing to `now` and returns the current offset.
    pub fn step(&mut self, now: Instant) -> [f32; 2] {
        let dt = self
            .last
            .map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32());
        self.last = Some(now);
        let k = 1.0 - (-dt / SMOOTHING.as_secs_f32()).exp();
        for i in 0..2 {
            self.current[i] += (self.target[i] - self.current[i]) * k;
            if (self.target[i] - self.current[i]).abs() < SETTLE {
                self.current[i] = self.target[i];
            }
        }
        self.current
    }

    /// True once the view has caught up with the pointer (no more frames needed).
    pub fn settled(&self) -> bool {
        self.current == self.target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    #[test]
    fn starts_settled_at_centre() {
        let mut p = Parallax::default();
        assert!(p.settled());
        assert_eq!(p.step(Instant::now()), [0.0, 0.0]);
    }

    #[test]
    fn eases_towards_pointer_then_settles() {
        let t0 = Instant::now();
        let mut p = Parallax::default();
        p.step(t0);
        p.set_pointer(Some((1.0, 0.5)));
        assert!(!p.settled());
        let a = p.step(t0 + ms(50))[0];
        let b = p.step(t0 + ms(100))[0];
        assert!(0.0 < a && a < b && b < 1.0, "{a} {b}");
        assert_eq!(p.step(t0 + ms(2000)), [1.0, 0.0]);
        assert!(p.settled());
    }

    #[test]
    fn leaving_returns_to_centre() {
        let t0 = Instant::now();
        let mut p = Parallax::default();
        p.step(t0);
        p.set_pointer(Some((0.0, 0.0)));
        p.step(t0 + ms(2000));
        p.set_pointer(None);
        assert_eq!(p.step(t0 + ms(4000)), [0.0, 0.0]);
    }

    #[test]
    fn clamps_out_of_range_pointer() {
        let t0 = Instant::now();
        let mut p = Parallax::default();
        p.step(t0);
        p.set_pointer(Some((3.0, -2.0)));
        assert_eq!(p.step(t0 + ms(5000)), [1.0, -1.0]);
    }
}
