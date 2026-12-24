//! The API address. Requests are built from its origin alone, so a token cannot reach another one.

use reqwest::Url;

use crate::error::CliError;

pub const DEFAULT_API: &str = "https://api.hsrcpay.com";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiUrl {
    url: Url,
}

/// `localhost`, `127.0.0.0/8` or `::1`.
pub fn is_loopback(url: &Url) -> bool {
    url.host_str().is_some_and(|host| {
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        bare == "localhost" || bare.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
    })
}

/// https, or http on this machine.
pub fn is_secure(url: &Url) -> bool {
    url.scheme() == "https" || (url.scheme() == "http" && is_loopback(url))
}

impl ApiUrl {
    pub fn parse(text: &str) -> Result<Self, CliError> {
        let refuse = |why: &str| CliError::usage("invalid_api_url", format!("HSRCPAY_API_URL {why}"));
        let url = Url::parse(text).map_err(|_| refuse("is not a URL"))?;
        if !is_secure(&url) {
            return Err(refuse("must use https (http only for localhost)"));
        }
        let bare = url.username().is_empty() && url.password().is_none() && url.query().is_none();
        if !bare || url.path() != "/" || url.fragment().is_some() {
            return Err(refuse("must be an origin such as https://host, without path or credentials"));
        }
        Ok(Self { url })
    }

    /// `scheme://host[:port]`, the key of everything saved.
    pub fn origin(&self) -> String {
        self.url.origin().ascii_serialization()
    }

    pub fn is_default(&self) -> bool {
        self.origin() == DEFAULT_API
    }

    pub fn loopback(&self) -> bool {
        is_loopback(&self.url)
    }

    /// The URL of `target`, a path with an optional query.
    pub fn join(&self, target: &str) -> Result<Url, CliError> {
        let refuse = || CliError::usage("invalid_path", "An API path starts with one `/`, for example /v1/payments");
        if !target.starts_with('/') || target.starts_with("//") || target.contains(['\\', '#']) {
            return Err(refuse());
        }
        // A URL parser drops tabs, line breaks and outer spaces, and resolves `.` and `..`, also percent encoded:
        // each would lead to another route than the one written.
        let dots = |segment: &str| [".", ".."].contains(&segment.to_ascii_lowercase().replace("%2e", ".").as_str());
        let route = target.split('?').next().unwrap_or_default();
        if target.chars().any(char::is_control) || target.ends_with(' ') || route.split('/').any(dots) {
            let message = "An API path cannot have `.` or `..` segments, control characters or a final space";
            return Err(CliError::usage("invalid_path", message));
        }
        let url = Url::parse(&format!("{}{target}", self.origin())).map_err(|_| refuse())?;
        if url.origin() != self.url.origin() {
            return Err(refuse());
        }
        Ok(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_or_loopback_only() {
        for good in ["https://api.hsrcpay.com", "http://127.0.0.1:8080", "http://localhost:1/", "http://[::1]:2"] {
            assert!(ApiUrl::parse(good).is_ok(), "{good}");
        }
        for bad in ["http://api.hsrcpay.com", "ftp://x", "https://u@host", "https://host/api", "https://host?x", "nope"]
        {
            assert!(ApiUrl::parse(bad).is_err(), "{bad}");
        }
        assert!(ApiUrl::parse("https://api.hsrcpay.com/").unwrap().is_default());
    }

    #[test]
    fn targets_stay_on_the_origin() {
        let api = ApiUrl::parse("https://api.hsrcpay.com").unwrap();
        assert_eq!(api.join("/v1/x?a=1").unwrap().as_str(), "https://api.hsrcpay.com/v1/x?a=1");
        assert_eq!(api.join("/@other.example").unwrap().host_str(), Some("api.hsrcpay.com"));
        for bad in ["v1/x", "//other.example/x", "https://other.example", "/\\other.example", "/x#y", ""] {
            assert!(api.join(bad).is_err(), "{bad}");
        }
        for bad in ["/v1/payments/..", "/v1/./x", "/v1/%2E%2e/x", "/v1/.%2e?a=1", "/v1/x/.. "] {
            assert!(api.join(bad).is_err(), "{bad}");
        }
        for control in ["/v1/.\t./x", "/v1/.\r./x", "/v1/.\n./x"] {
            assert!(api.join(control).is_err(), "{control:?}");
        }
        assert!(api.join("/v1/search/...?q=..").is_ok());
    }
}
