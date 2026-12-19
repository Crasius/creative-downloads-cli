//! One error type for the whole tool, with a stable exit code per failure class.
//!
//! Pipelines branch on the exit code, so the codes are part of the public contract. The table in
//! `docs/exit-codes.md` is their one home; keep it and [`CliError::exit_code`] in step.

use std::fmt;

pub type Result<T, E = CliError> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum CliError {
    /// The configuration or a profile is wrong.
    #[error("configuration error: {0}")]
    Config(String),

    /// The input that the user gave is not valid.
    #[error("{0}")]
    Input(String),

    /// The user is not signed in, or the sign-in expired and cannot be renewed.
    #[error("{0}")]
    Unauthenticated(String),

    /// The sign-in flow failed.
    #[error("sign-in failed: {0}")]
    Auth(String),

    /// The API refused the request.
    #[error("{0}")]
    Api(Box<ApiFailure>),

    /// The network or TLS layer failed.
    #[error("network error: {0}")]
    Network(String),

    /// A long-running server operation reported a failure.
    #[error("{0}")]
    OperationFailed(String),

    /// The local file system failed.
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),

    /// The credential store failed.
    #[error("credential store error: {0}")]
    CredentialStore(String),

    /// The server sent something that the tool cannot read.
    #[error("unexpected server response: {0}")]
    Protocol(String),
}

/// A non-success HTTP response, reduced to what a user can act on.
#[derive(Debug, Clone)]
pub struct ApiFailure {
    pub status: u16,
    pub method: String,
    pub path: String,
    /// The `detail` or `title` of an RFC 7807 problem, or the plain response text.
    pub detail: String,
    /// A machine-readable refusal reason from a problem extension, for example `already-running`.
    pub reason: Option<String>,
    /// The other members of an RFC 7807 problem, for example `packagePlanId`.
    pub extensions: serde_json::Map<String, serde_json::Value>,
}

impl ApiFailure {
    /// A problem extension that holds a string.
    pub fn extension_str(&self, name: &str) -> Option<&str> {
        self.extensions.get(name).and_then(serde_json::Value::as_str)
    }
}

impl fmt::Display for ApiFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {} failed with HTTP {}", self.method, self.path, self.status)?;
        if !self.detail.is_empty() {
            write!(formatter, ": {}", self.detail)?;
        }
        if let Some(reason) = &self.reason {
            write!(formatter, " [{reason}]")?;
        }
        Ok(())
    }
}

impl CliError {
    /// The process exit code. 2 is shared with usage errors, which the argument parser reports.
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Io(_) | Self::CredentialStore(_) | Self::Protocol(_) => 1,
            Self::Config(_) | Self::Input(_) => 2,
            Self::Unauthenticated(_) | Self::Auth(_) => 3,
            Self::Api(failure) => match failure.status {
                401 => 3,
                403 => 4,
                404 => 5,
                409 | 412 => 6,
                _ => 7,
            },
            Self::Network(_) => 8,
            Self::OperationFailed(_) => 9,
        }
    }

    /// The HTTP status when the API refused the request.
    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Api(failure) => Some(failure.status),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for CliError {
    fn from(error: serde_json::Error) -> Self {
        Self::Protocol(error.to_string())
    }
}

impl From<reqwest::Error> for CliError {
    fn from(error: reqwest::Error) -> Self {
        Self::Network(network_message(error))
    }
}

impl From<reqwest_middleware::Error> for CliError {
    fn from(error: reqwest_middleware::Error) -> Self {
        match error {
            reqwest_middleware::Error::Reqwest(error) => Self::from(error),
            reqwest_middleware::Error::Middleware(error) => {
                Self::Network(with_causes(error.as_ref()))
            }
        }
    }
}

/// The message of an HTTP client error without the query of its address. A presigned upload
/// address carries its signature in the query, and error text ends up in public CI logs.
pub fn network_message(error: reqwest::Error) -> String {
    let address = error.url().map(|url| {
        let mut url = url.clone();
        url.set_query(None);
        url.set_fragment(None);
        url
    });
    let mut message = with_causes(&error.without_url());
    if let Some(address) = address {
        message.push_str(" (");
        message.push_str(address.as_str());
        message.push(')');
    }
    message
}

/// The message of an error and of each cause; the top message of an HTTP client error rarely
/// says what failed ("error sending request"), the causes do ("connection refused").
fn with_causes(error: &dyn std::error::Error) -> String {
    let mut message = error.to_string();
    let mut cause = error.source();
    while let Some(current) = cause {
        let text = current.to_string();
        if !message.ends_with(&text) {
            message.push_str(": ");
            message.push_str(&text);
        }
        cause = current.source();
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_network_error_names_the_address_without_its_query() {
        let error = reqwest::Client::new()
            .put("http://127.0.0.1:1/chunks/7?sig=c2VjcmV0&exp=1")
            .send()
            .await
            .unwrap_err();
        let message = CliError::from(error).to_string();
        assert!(message.contains("http://127.0.0.1:1/chunks/7"), "{message}");
        assert!(!message.contains("sig="), "{message}");
    }
}
