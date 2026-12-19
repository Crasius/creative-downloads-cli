//! The claims of an access token, decoded for display only.
//!
//! The tool never trusts these values: the API checks the signature of every token it receives.
//! `cdl auth status` only shows who is signed in, so the payload is decoded without a key.

#![warn(clippy::string_slice, clippy::indexing_slicing)]

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD_INDIFFERENT;
use serde::Deserialize;
use time::OffsetDateTime;

use cdl_core::{CliError, Result};

/// The claims that the identity provider puts into an access token and that `cdl` shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct AccessTokenClaims {
    #[serde(default)]
    pub iss: Option<String>,
    #[serde(default)]
    pub sub: Option<String>,
    #[serde(default)]
    pub preferred_username: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    /// Seconds since the Unix epoch.
    #[serde(default)]
    pub exp: Option<i64>,
    #[serde(default)]
    pub realm_access: Option<RealmAccess>,
}

/// The realm roles of the user.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct RealmAccess {
    #[serde(default)]
    pub roles: Vec<String>,
}

impl AccessTokenClaims {
    /// Decodes the payload of a JWT (`header.payload.signature`) without checking the signature.
    pub fn decode(token: &str) -> Result<Self> {
        let mut parts = token.split('.');
        let (Some(_header), Some(payload), Some(_signature), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(CliError::Protocol("the access token is not a JWT".to_owned()));
        };
        let bytes = URL_SAFE_NO_PAD_INDIFFERENT.decode(payload).map_err(|error| {
            CliError::Protocol(format!("cannot decode the access token payload: {error}"))
        })?;
        serde_json::from_slice(&bytes).map_err(|error| {
            CliError::Protocol(format!("cannot read the access token claims: {error}"))
        })
    }

    /// The realm roles; empty when the token carries none.
    pub fn roles(&self) -> &[String] {
        self.realm_access.as_ref().map_or(&[], |access| access.roles.as_slice())
    }

    pub fn expires_at(&self) -> Option<OffsetDateTime> {
        self.exp.and_then(|seconds| OffsetDateTime::from_unix_timestamp(seconds).ok())
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;

    use super::AccessTokenClaims;

    fn jwt(payload: &str) -> String {
        format!(
            "{}.{}.signature",
            URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256"}"#),
            URL_SAFE_NO_PAD.encode(payload)
        )
    }

    #[test]
    fn reads_the_identity_provider_claims() {
        let token = jwt(
            r#"{"iss":"https://auth.example.test/realms/CreativeDownloads","sub":"f1e2","exp":1767225600,
               "preferred_username":"maker","email":"maker@example.test","aud":"backend",
               "realm_access":{"roles":["creator","offline_access"]},"unknown":{"nested":true}}"#,
        );
        let claims = AccessTokenClaims::decode(&token).unwrap();
        assert_eq!(claims.sub.as_deref(), Some("f1e2"));
        assert_eq!(claims.preferred_username.as_deref(), Some("maker"));
        assert_eq!(claims.email.as_deref(), Some("maker@example.test"));
        assert_eq!(claims.roles(), ["creator", "offline_access"]);
        assert_eq!(claims.expires_at().unwrap().unix_timestamp(), 1_767_225_600);
    }

    #[test]
    fn missing_claims_stay_empty() {
        let claims = AccessTokenClaims::decode(&jwt("{}")).unwrap();
        assert_eq!(claims, AccessTokenClaims::default());
        assert_eq!(claims.roles(), [] as [String; 0]);
    }

    #[test]
    fn accepts_a_padded_payload() {
        let token = format!(
            "e30.{}.sig",
            base64::engine::general_purpose::URL_SAFE.encode(r#"{"sub":"a"}"#)
        );
        assert_eq!(AccessTokenClaims::decode(&token).unwrap().sub.as_deref(), Some("a"));
    }

    #[test]
    fn refuses_a_value_that_is_not_a_jwt() {
        assert!(AccessTokenClaims::decode("opaque-token").is_err());
        assert!(AccessTokenClaims::decode("a.b.c.d").is_err());
        assert!(AccessTokenClaims::decode("e30.not base64!.sig").is_err());
        assert!(
            AccessTokenClaims::decode(&format!("e30.{}.sig", URL_SAFE_NO_PAD.encode("[1]")))
                .is_err()
        );
    }
}
