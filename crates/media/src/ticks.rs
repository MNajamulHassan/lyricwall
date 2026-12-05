//! Windows time values are 100 ns ticks. Kept platform-free so it's tested on Linux too.

use std::time::Duration;

const TICKS_PER_SEC: u64 = 10_000_000;
/// Anything older than this is treated as a bogus timestamp rather than a real age.
const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

pub(crate) fn ticks_to_duration(ticks: i64) -> Duration {
    let t = u64::try_from(ticks).unwrap_or(0);
    Duration::new(t / TICKS_PER_SEC, ((t % TICKS_PER_SEC) * 100) as u32)
}

/// How long ago `then` was, given `now`. Future or absurd timestamps count as 0.
pub(crate) fn age_from_ticks(now: i64, then: i64) -> Duration {
    if then <= 0 {
        return Duration::ZERO;
    }
    let age = ticks_to_duration(now.saturating_sub(then));
    if age > MAX_AGE {
        Duration::ZERO
    } else {
        age
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_ticks() {
        assert_eq!(ticks_to_duration(0), Duration::ZERO);
        assert_eq!(ticks_to_duration(15_000_000), Duration::from_millis(1500));
        assert_eq!(ticks_to_duration(1), Duration::from_nanos(100));
        assert_eq!(ticks_to_duration(-5), Duration::ZERO);
    }

    #[test]
    fn age_handles_normal_future_and_bogus_times() {
        let now = 133_000_000_000_000_000;
        assert_eq!(
            age_from_ticks(now, now - 7_500_000),
            Duration::from_millis(750)
        );
        assert_eq!(age_from_ticks(now, now + 10_000_000), Duration::ZERO);
        assert_eq!(age_from_ticks(now, 0), Duration::ZERO);
        assert_eq!(
            age_from_ticks(now, now - 2 * 86_400 * 10_000_000),
            Duration::ZERO
        );
    }
}
