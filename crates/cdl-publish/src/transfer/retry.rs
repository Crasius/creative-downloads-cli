//! Which failures are tried again or pass on their own. Pure decisions, so the rules are tested
//! without a network; the waits between the attempts come from `reqwest-retry`.

use cdl_core::CliError;

/// What to do after one chunk PUT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PutOutcome {
    /// The gate stored the chunk.
    Stored,
    /// The gate refused the grant (403): usually an expired grant, so sign the chunk again.
    RefreshGrant,
    /// A transient failure: timeout, throttling, a storage or network error.
    Retry,
    /// A permanent refusal, for example 400 when the bytes do not match the declared digest.
    Fail,
}

/// Classifies a PUT answer; `None` is a transport failure (no answer at all).
pub fn put_outcome(status: Option<u16>) -> PutOutcome {
    match status {
        Some(200..=299) => PutOutcome::Stored,
        Some(403) => PutOutcome::RefreshGrant,
        None | Some(408 | 429 | 500..=599) => PutOutcome::Retry,
        Some(_) => PutOutcome::Fail,
    }
}

/// Whether a failure can pass on its own (the network, throttling, a server error). A publish that
/// stops on such a failure keeps its plan, so the same command continues it later.
pub fn is_transient(error: &CliError) -> bool {
    match error {
        CliError::Network(_) => true,
        CliError::Api(failure) => matches!(failure.status, 408 | 429 | 500..=599),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use cdl_core::ApiFailure;

    use super::*;

    #[test]
    fn classifies_put_answers() {
        assert_eq!(put_outcome(Some(200)), PutOutcome::Stored);
        assert_eq!(put_outcome(Some(403)), PutOutcome::RefreshGrant);
        assert_eq!(put_outcome(Some(408)), PutOutcome::Retry);
        assert_eq!(put_outcome(Some(429)), PutOutcome::Retry);
        assert_eq!(put_outcome(Some(503)), PutOutcome::Retry);
        assert_eq!(put_outcome(None), PutOutcome::Retry);
        assert_eq!(put_outcome(Some(400)), PutOutcome::Fail);
        assert_eq!(put_outcome(Some(404)), PutOutcome::Fail);
    }

    #[test]
    fn retries_only_transient_api_failures() {
        let api = |status| {
            CliError::Api(Box::new(ApiFailure {
                status,
                method: "POST".to_owned(),
                path: "/x".to_owned(),
                detail: String::new(),
                reason: None,
                extensions: serde_json::Map::new(),
            }))
        };
        assert!(is_transient(&CliError::Network("reset".to_owned())));
        assert!(is_transient(&api(502)));
        assert!(is_transient(&api(429)));
        assert!(!is_transient(&api(409)));
        assert!(!is_transient(&api(400)));
        assert!(!is_transient(&CliError::Input("bad".to_owned())));
    }
}
