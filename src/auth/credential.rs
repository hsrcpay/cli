//! API keys from `HSRCPAY_API_KEY`: the prefix says the mode. Test keys start with `sk_test_`; live keys are
//! `sk_` without a mode word.

use crate::error::CliError;
use crate::secret::Secret;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Sandbox,
    Live,
}

impl Mode {
    pub fn of_flag(live: bool) -> Self {
        if live { Self::Live } else { Self::Sandbox }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Sandbox => "sandbox",
            Self::Live => "live",
        }
    }
}

fn key_mode(key: &Secret) -> Result<Mode, CliError> {
    let key = key.expose();
    let refuse = |why: &str| CliError::usage("invalid_api_key", format!("HSRCPAY_API_KEY {why}"));
    if !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(refuse("has spaces or other characters a key cannot have"));
    }
    if key.starts_with("sk_test_") {
        Ok(Mode::Sandbox)
    } else if key.starts_with("sk_") {
        Ok(Mode::Live)
    } else if key.starts_with("pk_") {
        Err(refuse("is a publishable key; use a secret key (sk_...)"))
    } else {
        Err(refuse("is not a secret key (sk_... or sk_test_...)"))
    }
}

/// Refuses a key that does not fit `--live`, before anything is sent.
pub fn check_key(key: &Secret, live: bool) -> Result<(), CliError> {
    match (key_mode(key)?, live) {
        (Mode::Live, false) => {
            Err(CliError::usage("live_flag_required", "HSRCPAY_API_KEY is a live key; pass --live to use it"))
        }
        (Mode::Sandbox, true) => {
            Err(CliError::usage("live_key_required", "--live needs a live key; HSRCPAY_API_KEY is a test key"))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(key: &str, live: bool) -> Result<(), String> {
        check_key(&Secret::new(key), live).map_err(|error| {
            assert!(!error.message.contains("example"), "the key must not be quoted");
            error.code
        })
    }

    #[test]
    fn mode_and_flag_must_agree() {
        assert_eq!(check("sk_test_example", false), Ok(()));
        assert_eq!(check("sk_example", true), Ok(()));
        assert_eq!(check("sk_example", false), Err("live_flag_required".into()));
        assert_eq!(check("sk_test_example", true), Err("live_key_required".into()));
    }

    #[test]
    fn only_secret_keys() {
        for key in ["pk_test_example", "example", "sk_test_exam ple"] {
            assert_eq!(check(key, false), Err("invalid_api_key".into()), "{key}");
        }
    }
}
