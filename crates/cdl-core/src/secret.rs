//! Credentials as values that never print themselves (RS-DO-04).

use std::fmt;

/// A bearer access token or a refresh token. `Debug` and `Display` show only that a value exists,
/// so a log line or an error message can never carry the token.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The raw value, for the one place that sends it (an `Authorization` header, a token request
    /// or the credential store).
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Secret(<redacted>)")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted>")
    }
}

#[cfg(test)]
mod tests {
    use super::Secret;

    #[test]
    fn never_prints_the_value() {
        let secret = Secret::new("example-value");
        assert!(!format!("{secret:?} {secret}").contains("example-value"));
        assert_eq!(secret.expose(), "example-value");
    }
}
