//! One line on stdout per forwarded event.

use std::io::Write;
use std::time::{Duration, SystemTime};

use serde::Serialize;
use time::OffsetDateTime;

use crate::output::{Format, sanitize};

#[derive(Debug)]
pub struct Delivery {
    pub event_id: String,
    pub kind: String,
    /// Of the target's answer; `None` when there was none.
    pub status: Option<u16>,
    pub duration: Duration,
    pub error: Option<String>,
}

#[derive(Serialize)]
struct Line<'a> {
    event_id: &'a str,
    #[serde(rename = "type")]
    kind: &'a str,
    status: Option<u16>,
    duration_ms: u128,
    error: Option<&'a str>,
}

/// The table line starts with the time of day in UTC.
fn line(format: Format, at: SystemTime, delivery: &Delivery) -> String {
    let millis = delivery.duration.as_millis();
    if format == Format::Json {
        let line = Line {
            event_id: &delivery.event_id,
            kind: &delivery.kind,
            status: delivery.status,
            duration_ms: millis,
            error: delivery.error.as_deref(),
        };
        // Strings and numbers alone, which always serialize.
        return sanitize::json(&serde_json::to_string(&line).unwrap_or_default());
    }
    let at = OffsetDateTime::from(at);
    let outcome = match (delivery.status, &delivery.error) {
        (Some(status), _) => status.to_string(),
        (None, error) => format!("failed: {}", sanitize::line(error.as_deref().unwrap_or("no answer"))),
    };
    format!(
        "{:02}:{:02}:{:02}Z  {}  {}  -> {outcome} ({millis} ms)",
        at.hour(),
        at.minute(),
        at.second(),
        sanitize::line(&delivery.kind),
        sanitize::line(&delivery.event_id),
    )
}

/// A closed stdout does not stop the forwarding.
pub fn print(format: Format, at: SystemTime, delivery: &Delivery) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{}", line(format, at, delivery)).and_then(|()| stdout.flush());
}

#[cfg(test)]
mod tests {
    use std::time::UNIX_EPOCH;

    use super::*;

    fn delivery(status: Option<u16>, error: Option<&str>) -> Delivery {
        let (event_id, kind) = ("evt_1\u{1b}".to_owned(), "payment.succeeded\n".to_owned());
        Delivery { event_id, kind, status, duration: Duration::from_millis(12), error: error.map(str::to_owned) }
    }

    #[test]
    fn says_the_outcome_without_control_characters() {
        let at = UNIX_EPOCH + Duration::from_secs(1_767_225_600 + 3723);
        let table = line(Format::Table, at, &delivery(Some(200), None));
        assert_eq!(table, "01:02:03Z  payment.succeeded   evt_1?  -> 200 (12 ms)");
        let failed = line(Format::Table, at, &delivery(None, Some("refused")));
        assert!(failed.ends_with("-> failed: refused (12 ms)"), "{failed}");
        let json = line(Format::Json, at, &delivery(None, Some("x\u{9b}")));
        let expected = r#"{"event_id":"evt_1\u001b","type":"payment.succeeded\n","status":null,"duration_ms":12,"error":"x\u009b"}"#;
        assert_eq!(json, expected);
    }
}
