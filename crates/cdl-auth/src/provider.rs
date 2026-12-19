//! The identity provider: `OpenID` Connect discovery and the OAuth 2.0 calls.
//!
//! The endpoints come from `<issuer>/.well-known/openid-configuration`, so a profile names only the
//! issuer. The `oauth2` crate builds and parses every token request; this module maps its errors to
//! [`CliError`]: a refused refresh token means the sign-in is gone ([`CliError::Unauthenticated`]),
//! any other refusal is a failed sign-in ([`CliError::Auth`]).

use std::borrow::Cow;
use std::time::Duration;

use oauth2::basic::{BasicClient, BasicErrorResponse, BasicErrorResponseType, BasicTokenResponse};
use oauth2::{
    AuthUrl, AuthorizationCode, ClientId, ConfigurationError, CsrfToken, DeviceAuthorizationUrl,
    EndpointMaybeSet, EndpointNotSet, EndpointSet, ErrorResponse, PkceCodeChallenge,
    PkceCodeVerifier, RedirectUrl, RefreshToken, RequestTokenError, RevocationUrl, Scope,
    StandardDeviceAuthorizationResponse, StandardRevocableToken, TokenResponse, TokenUrl,
};
use serde::Deserialize;
use time::OffsetDateTime;
use url::Url;

use cdl_core::{CliError, Result, Secret};

use crate::claims::AccessTokenClaims;
use crate::transport::{Transport, TransportError};

/// The scopes of every sign-in.
const BASE_SCOPES: [&str; 3] = ["openid", "profile", "email"];
/// The scope of a long-lived refresh token, for pipelines.
const OFFLINE_SCOPE: &str = "offline_access";
/// The lifetime assumed when a token response names none and the token carries no `exp` claim.
const FALLBACK_LIFETIME: Duration = Duration::from_secs(60);

type OAuthClient =
    BasicClient<EndpointSet, EndpointMaybeSet, EndpointNotSet, EndpointMaybeSet, EndpointSet>;

/// Which refresh token lifetime a sign-in asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenLifetime {
    /// A refresh token bound to the browser session of the provider.
    Session,
    /// An offline refresh token (`offline_access`) that outlives the session, for CI secrets.
    Offline,
}

impl TokenLifetime {
    fn scopes(self) -> impl Iterator<Item = Scope> {
        let offline = match self {
            Self::Session => None,
            Self::Offline => Some(OFFLINE_SCOPE),
        };
        BASE_SCOPES.into_iter().chain(offline).map(|scope| Scope::new(scope.to_owned()))
    }
}

/// The subset of the discovery document that the tool uses.
#[derive(Debug, Clone, Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: Url,
    token_endpoint: Url,
    #[serde(default)]
    device_authorization_endpoint: Option<Url>,
    #[serde(default)]
    revocation_endpoint: Option<Url>,
}

/// Tokens from one successful token response.
#[derive(Debug, Clone)]
pub struct TokenSet {
    pub access_token: Secret,
    pub expires_at: OffsetDateTime,
    /// The provider may rotate the refresh token on every refresh; the newest one wins.
    pub refresh_token: Option<Secret>,
}

/// A started device authorization: what the user must open and type.
///
/// The device request carries a PKCE challenge, as for the browser sign-in: the identity provider
/// refuses a device request without one when the client requires PKCE. The token polls send the
/// verifier.
#[derive(Debug)]
pub struct DeviceAuthorization {
    response: StandardDeviceAuthorizationResponse,
    verifier: PkceCodeVerifier,
}

impl DeviceAuthorization {
    pub fn verification_uri(&self) -> &str {
        self.response.verification_uri().as_str()
    }

    /// The verification address with the user code already filled in, when the provider sends one.
    pub fn verification_uri_complete(&self) -> Option<&str> {
        self.response.verification_uri_complete().map(|uri| uri.secret().as_str())
    }

    pub fn user_code(&self) -> &str {
        self.response.user_code().secret()
    }
}

/// An authorization code request: the browser address and what the callback must match.
#[derive(Debug)]
pub struct AuthorizationRequest {
    pub url: Url,
    pub state: CsrfToken,
    pub verifier: PkceCodeVerifier,
}

/// The discovered identity provider with the public OAuth client of the tool.
#[derive(Debug)]
pub struct Provider {
    client: OAuthClient,
    transport: Transport,
}

impl Provider {
    /// Reads the discovery document of `issuer` and checks that it names the same issuer.
    pub async fn discover(http: reqwest::Client, issuer: &Url, client_id: &str) -> Result<Self> {
        let transport = Transport::new(http);
        let discovery = fetch_discovery(transport.http(), issuer).await?;
        if discovery.issuer.trim_end_matches('/') != issuer.as_str().trim_end_matches('/') {
            return Err(CliError::Auth(format!(
                "the discovery document of {issuer} names a different issuer ({})",
                discovery.issuer
            )));
        }
        let client = BasicClient::new(ClientId::new(client_id.to_owned()))
            .set_auth_uri(AuthUrl::from_url(discovery.authorization_endpoint))
            .set_token_uri(TokenUrl::from_url(discovery.token_endpoint))
            .set_device_authorization_url_option(
                discovery.device_authorization_endpoint.map(DeviceAuthorizationUrl::from_url),
            )
            .set_revocation_url_option(discovery.revocation_endpoint.map(RevocationUrl::from_url));
        Ok(Self { client, transport })
    }

    pub fn supports_device_flow(&self) -> bool {
        self.client.device_authorization_url().is_some()
    }

    pub fn supports_revocation(&self) -> bool {
        self.client.revocation_url().is_some()
    }

    /// The browser address of an authorization code request with PKCE (S256).
    pub fn authorization_request(
        &self,
        redirect: &RedirectUrl,
        lifetime: TokenLifetime,
    ) -> AuthorizationRequest {
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let (url, state) = self
            .client
            .authorize_url(CsrfToken::new_random)
            .add_scopes(lifetime.scopes())
            .set_pkce_challenge(challenge)
            .set_redirect_uri(Cow::Borrowed(redirect))
            .url();
        AuthorizationRequest { url, state, verifier }
    }

    /// Exchanges the code of the browser callback for tokens.
    pub async fn exchange_code(
        &self,
        code: String,
        verifier: PkceCodeVerifier,
        redirect: &RedirectUrl,
    ) -> Result<TokenSet> {
        let response = self
            .client
            .exchange_code(AuthorizationCode::new(code))
            .set_pkce_verifier(verifier)
            .set_redirect_uri(Cow::Borrowed(redirect))
            .request_async(&self.transport)
            .await
            .map_err(request_failure)?;
        Ok(token_set(&response))
    }

    /// Starts the device authorization grant (RFC 8628) with a PKCE challenge (S256).
    pub async fn start_device_authorization(
        &self,
        lifetime: TokenLifetime,
    ) -> Result<DeviceAuthorization> {
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let response = self
            .client
            .exchange_device_code()
            .map_err(configuration_failure)?
            .add_scopes(lifetime.scopes())
            .add_extra_param("code_challenge", challenge.as_str())
            .add_extra_param("code_challenge_method", challenge.method().as_str())
            .request_async(&self.transport)
            .await
            .map_err(request_failure)?;
        Ok(DeviceAuthorization { response, verifier })
    }

    /// Polls the token endpoint until the user approves or denies the device, or the code expires.
    pub async fn finish_device_authorization(
        &self,
        authorization: &DeviceAuthorization,
    ) -> Result<TokenSet> {
        let response = self
            .client
            .exchange_device_access_token(&authorization.response)
            .add_extra_param("code_verifier", authorization.verifier.secret())
            .request_async(&self.transport, tokio::time::sleep, None)
            .await
            .map_err(request_failure)?;
        Ok(token_set(&response))
    }

    /// Exchanges a refresh token for a fresh access token.
    pub async fn refresh(&self, refresh_token: &Secret) -> Result<TokenSet> {
        let refresh_token = RefreshToken::new(refresh_token.expose().to_owned());
        let response = self
            .client
            .exchange_refresh_token(&refresh_token)
            .request_async(&self.transport)
            .await
            .map_err(refresh_failure)?;
        Ok(token_set(&response))
    }

    /// Revokes a refresh token (RFC 7009).
    pub async fn revoke(&self, refresh_token: &Secret) -> Result<()> {
        let token = StandardRevocableToken::RefreshToken(RefreshToken::new(
            refresh_token.expose().to_owned(),
        ));
        self.client
            .revoke_token(token)
            .map_err(configuration_failure)?
            .request_async(&self.transport)
            .await
            .map_err(request_failure)
    }
}

async fn fetch_discovery(http: &reqwest::Client, issuer: &Url) -> Result<Discovery> {
    let mut url = issuer.clone();
    let path = format!("{}/.well-known/openid-configuration", issuer.path().trim_end_matches('/'));
    url.set_path(&path);
    let response = http.get(url).send().await?;
    let status = response.status();
    if !status.is_success() {
        return Err(CliError::Auth(format!(
            "the identity provider at {issuer} answered HTTP {} for its discovery document",
            status.as_u16()
        )));
    }
    let body = response.bytes().await?;
    serde_json::from_slice(&body).map_err(|error| {
        CliError::Protocol(format!("cannot read the discovery document of {issuer}: {error}"))
    })
}

fn token_set(response: &BasicTokenResponse) -> TokenSet {
    let access_token = Secret::new(response.access_token().secret().as_str());
    let now = OffsetDateTime::now_utc();
    let expires_at = response
        .expires_in()
        .and_then(|lifetime| add_duration(now, lifetime))
        .or_else(|| {
            AccessTokenClaims::decode(access_token.expose()).ok().and_then(|c| c.expires_at())
        })
        .or_else(|| add_duration(now, FALLBACK_LIFETIME))
        .unwrap_or(now);
    let refresh_token = response.refresh_token().map(|token| Secret::new(token.secret().as_str()));
    TokenSet { access_token, expires_at, refresh_token }
}

fn add_duration(instant: OffsetDateTime, duration: Duration) -> Option<OffsetDateTime> {
    instant.checked_add(time::Duration::try_from(duration).ok()?)
}

fn refresh_failure(error: RequestTokenError<TransportError, BasicErrorResponse>) -> CliError {
    match error {
        RequestTokenError::ServerResponse(response)
            if *response.error() == BasicErrorResponseType::InvalidGrant =>
        {
            CliError::Unauthenticated(format!(
                "the sign-in expired or was revoked ({response}); run 'cdl auth login'"
            ))
        }
        other => request_failure(other),
    }
}

fn request_failure<TE: ErrorResponse>(error: RequestTokenError<TransportError, TE>) -> CliError {
    match error {
        RequestTokenError::ServerResponse(response) => {
            CliError::Auth(format!("the identity provider refused the request: {response}"))
        }
        RequestTokenError::Request(TransportError::Request(error)) => CliError::from(error),
        RequestTokenError::Request(error @ TransportError::Response(_)) => {
            CliError::Protocol(error.to_string())
        }
        RequestTokenError::Parse(error, _) => {
            CliError::Protocol(format!("cannot read the answer of the identity provider: {error}"))
        }
        RequestTokenError::Other(message) => CliError::Auth(message),
    }
}

#[expect(clippy::needless_pass_by_value, reason = "the signature that map_err passes")]
fn configuration_failure(error: ConfigurationError) -> CliError {
    CliError::Auth(format!("the identity provider does not support this: {error}"))
}

#[cfg(test)]
#[path = "provider_tests.rs"]
mod tests;
