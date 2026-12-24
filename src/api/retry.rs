//! When a request is sent again, and after how long. Pure.

use std::time::Duration;

use reqwest::Method;

pub const MAX_RETRIES: u32 = 2;
const BASE_DELAY: Duration = Duration::from_millis(500);
/// A server that asks for more than this is not waited for.
const MAX_DELAY: Duration = Duration::from_secs(30);

/// Why an attempt did not give a usable answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The connection was never made, so nothing was sent.
    NotConnected,
    /// Sent, and no answer came.
    NoAnswer,
    Status(u16),
}

/// How long to wait before attempt `done + 1`; `None` to stop. GET and POST (which carries the same idempotency key)
/// may be repeated; other methods only when nothing was sent.
pub fn delay(method: &Method, failure: Failure, done: u32, retry_after: Option<Duration>) -> Option<Duration> {
    let repeatable = *method == Method::GET || *method == Method::POST;
    let retry = match failure {
        Failure::NotConnected => true,
        Failure::NoAnswer => false,
        Failure::Status(status) => repeatable && [429, 502, 503, 504].contains(&status),
    };
    if !retry || done >= MAX_RETRIES {
        return None;
    }
    let wait = retry_after.unwrap_or(BASE_DELAY * 2u32.pow(done));
    (wait <= MAX_DELAY).then_some(wait)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gets_and_posts_are_repeated_twice_with_backoff() {
        for method in [Method::GET, Method::POST] {
            assert_eq!(delay(&method, Failure::Status(503), 0, None), Some(BASE_DELAY));
            assert_eq!(delay(&method, Failure::Status(429), 1, None), Some(BASE_DELAY * 2));
            assert_eq!(delay(&method, Failure::Status(429), 2, None), None);
            assert_eq!(delay(&method, Failure::Status(500), 0, None), None);
            assert_eq!(delay(&method, Failure::NoAnswer, 0, None), None);
        }
    }

    #[test]
    fn other_writes_are_not_repeated_once_sent() {
        for method in [Method::PUT, Method::PATCH, Method::DELETE] {
            assert_eq!(delay(&method, Failure::Status(503), 0, None), None);
            assert!(delay(&method, Failure::NotConnected, 0, None).is_some());
        }
    }

    #[test]
    fn retry_after_is_followed_within_reason() {
        let after = |s| delay(&Method::GET, Failure::Status(429), 0, Some(Duration::from_secs(s)));
        assert_eq!(after(3), Some(Duration::from_secs(3)));
        assert_eq!(after(3600), None);
    }
}
