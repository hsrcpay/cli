//! How long to wait before the stream is opened again. Pure.

use std::time::Duration;

const FIRST: Duration = Duration::from_millis(1500);
const LONGEST: Duration = Duration::from_secs(30);
/// A connection that lived this long was fine.
pub const STEADY: Duration = Duration::from_secs(60);
/// Spreads the listeners whose steady connections the server closed.
const JITTER_MS: u64 = 250;

/// Short connections in a row, after one that lived for `lived`.
pub fn failures(before: u32, lived: Duration) -> u32 {
    if lived >= STEADY { 0 } else { before.saturating_add(1) }
}

/// After a normal end: at once when the connection was steady, else what the server asked, and longer every time.
pub fn after_close(failures: u32, retry: Duration, random: u64) -> Duration {
    match failures {
        0 => Duration::from_millis(random % JITTER_MS),
        1 => retry,
        _ => retry.max(pause(failures - 1, random)),
    }
}

/// Between two thirds and all of a pause that doubles with every failure: 1 to 30 seconds. `random` spreads many
/// listeners that lost the same server.
pub fn pause(failures: u32, random: u64) -> Duration {
    let full = FIRST.saturating_mul(1u32.checked_shl(failures).unwrap_or(u32::MAX)).min(LONGEST);
    let least = full * 2 / 3;
    let spread = u64::try_from((full - least).as_millis()).unwrap_or_default();
    least + Duration::from_millis(random % (spread + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_storm_of_short_connections_slows_down() {
        assert_eq!(failures(5, STEADY), 0);
        assert_eq!(failures(5, STEADY - Duration::from_millis(1)), 6);
        assert_eq!(failures(u32::MAX, Duration::ZERO), u32::MAX);
        let retry = Duration::from_millis(100);
        assert_eq!(after_close(0, retry, 249), Duration::from_millis(249));
        assert!(after_close(0, retry, u64::MAX) < Duration::from_millis(JITTER_MS));
        assert_eq!(after_close(1, retry, 0), retry);
        assert_eq!(after_close(2, retry, 0), Duration::from_secs(2));
        assert_eq!(after_close(9, retry, 0), Duration::from_secs(20));
        assert_eq!(after_close(2, LONGEST, 0), LONGEST);
    }

    #[test]
    fn grows_from_one_to_thirty_seconds() {
        assert_eq!(pause(0, 0), Duration::from_secs(1));
        assert_eq!(pause(0, 500), Duration::from_millis(1500));
        assert_eq!(pause(1, 0), Duration::from_secs(2));
        assert_eq!(pause(10, 0), Duration::from_secs(20));
        assert_eq!(pause(10, 10_000), LONGEST);
        for failures in [0, 3, 31, 32, u32::MAX] {
            let waited = pause(failures, u64::MAX);
            assert!(waited >= Duration::from_secs(1) && waited <= LONGEST, "{failures}: {waited:?}");
        }
    }
}
