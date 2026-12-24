//! Links the server sends for a person to open. Printed always, opened only where we expect them.

use reqwest::Url;

use super::url::is_secure;

/// A link worth showing: https (http on this machine), no credentials in it, no hidden characters.
pub fn safe(text: &str) -> Option<Url> {
    if text.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let url = Url::parse(text).ok()?;
    (is_secure(&url) && url.username().is_empty() && url.password().is_none()).then_some(url)
}

/// Opened by itself only on the dashboard seen at sign in; other hosts are left to the person.
pub fn may_open(url: &Url, dashboard: Option<&str>) -> bool {
    dashboard.is_some_and(|origin| url.origin().ascii_serialization() == origin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_secure_links() {
        assert!(safe("https://dashboard.hsrcpay.com/verify/1").is_some());
        assert!(safe("http://127.0.0.1:9/verify/1").is_some());
        for bad in [
            "http://evil.example/x",
            "file:///etc/x",
            "javascript:alert(1)",
            "https://a@b.example",
            "https://x.example/\u{1b}",
        ] {
            assert!(safe(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn opens_the_dashboard_alone() {
        let url = safe("https://dashboard.example/verify/1").unwrap();
        assert!(may_open(&url, Some("https://dashboard.example")));
        assert!(!may_open(&url, Some("https://other.example")));
        assert!(!may_open(&url, None));
    }
}
