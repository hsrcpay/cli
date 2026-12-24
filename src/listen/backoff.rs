//! How long to wait before the stream is opened again after a failure. Pure.

use std::time::Duration;

const FIRST: Duration = Duration::from_millis(1500);
const LONGEST: Duration = Duration::from_secs(30);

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
