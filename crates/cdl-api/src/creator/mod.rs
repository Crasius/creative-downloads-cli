//! The Creator service (`/creators/v1`): the publisher profile, creator registration, communities,
//! posts and the personal access tokens of the user.
//!
//! Every call here is owner-scoped: the backend resolves the publisher from the bearer token, so
//! no call takes a publisher ID. Rich-text fields (`about`, `body`) travel as JSON strings that
//! hold a document; [`rich_text`] builds and reads them.
//!
//! Edits that the backend guards with optimistic concurrency (communities, posts) take the
//! `rowVersion` of the loaded record and send it as `If-Match`; a stale version fails with 409.

pub mod access_tokens;
pub mod authoring_contract;
pub mod community;
pub mod post;
pub mod publisher;
pub mod rich_text;

#[cfg(test)]
mod creator_tests;

use cdl_core::{CliError, Result};

/// Checks a text field against a backend limit before the call, so the user gets the limit in
/// the message instead of an HTTP 400. The backend trims the value and counts UTF-16 code units.
pub fn check_length(field: &str, value: &str, max: usize) -> Result<()> {
    let length = value.trim().encode_utf16().count();
    if length > max {
        return Err(CliError::Input(format!(
            "the {field} has {length} characters; the limit is {max}"
        )));
    }
    Ok(())
}
