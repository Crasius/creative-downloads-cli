//! Personal access tokens: long-lived bearer tokens that a user creates for a pipeline.
//!
//! The Creator service issues them (`cdl token create`). A personal access token is not a JWT and
//! not an OAuth token: `cdl` sends it as the bearer and never sends it to the identity provider.
//! Only its first [`DISPLAY_PREFIX_LENGTH`] characters may appear in output; the server shows the
//! same prefix in its token list, so a user can match the two.

use cdl_core::Secret;

/// The text that starts every personal access token.
pub const MARKER: &str = "cdl_pat_";

/// The number of leading characters that the server stores for display.
pub const DISPLAY_PREFIX_LENGTH: usize = 12;

/// Whether `token` is a personal access token.
pub fn is_personal_access_token(token: &Secret) -> bool {
    token.expose().starts_with(MARKER)
}

/// The display prefix of a personal access token, or `None` for any other token. A value shorter
/// than the prefix is not a real token; it is shown as far as the marker only.
pub fn display_prefix(token: &Secret) -> Option<String> {
    if !is_personal_access_token(token) {
        return None;
    }
    let value = token.expose();
    let shown = if value.chars().count() > DISPLAY_PREFIX_LENGTH {
        value.chars().take(DISPLAY_PREFIX_LENGTH).collect()
    } else {
        MARKER.to_owned()
    };
    Some(shown)
}

#[cfg(test)]
mod tests {
    use cdl_core::Secret;

    use super::{display_prefix, is_personal_access_token};

    const FAKE: &str = "cdl_pat_FAKEfakeFAKEfakeFAKEfakeFAKEfakeFAKEfak";

    #[test]
    fn shows_only_the_first_twelve_characters() {
        assert_eq!(display_prefix(&Secret::new(FAKE)).as_deref(), Some("cdl_pat_FAKE"));
    }

    #[test]
    fn a_jwt_or_an_opaque_token_is_not_a_personal_access_token() {
        for value in ["eyJhbGciOiJSUzI1NiJ9.e30.sig", "opaque-token", "CDL_PAT_upper"] {
            assert!(!is_personal_access_token(&Secret::new(value)), "{value}");
            assert_eq!(display_prefix(&Secret::new(value)), None, "{value}");
        }
    }

    #[test]
    fn a_value_no_longer_than_the_prefix_shows_only_the_marker() {
        assert_eq!(display_prefix(&Secret::new("cdl_pat_abcd")).as_deref(), Some("cdl_pat_"));
        assert_eq!(display_prefix(&Secret::new("cdl_pat_")).as_deref(), Some("cdl_pat_"));
    }
}
