//! The access token source of every API command.
//!
//! Precedence, first match wins:
//! 1. `CDL_TOKEN`: a personal access token (`cdl_pat_...`) or an access token, sent as it is
//!    and never stored or refreshed.
//! 2. `CDL_REFRESH_TOKEN`: a refresh token, exchanged in memory and never stored. When the
//!    provider rotates it, the session uses the new one and warns once that the variable will
//!    stop working. A personal access token in this variable is refused, so it never reaches the
//!    identity provider.
//! 3. The entry of the profile in the OS credential store; a rotated token replaces it there.
//!
//! The access token is cached for the life of the process and refreshed when it expires within
//! [`REFRESH_MARGIN`]. One tokio mutex covers the whole refresh, so callers that arrive together
//! wait for one token request instead of each sending their own. Access tokens never reach disk.

use std::sync::Arc;

use serde::Serialize;
use time::OffsetDateTime;
use tokio::sync::Mutex;
use url::Url;

use cdl_core::config::ResolvedProfile;
use cdl_core::{AccessTokenSource, CliError, Result, Secret};

use crate::claims::AccessTokenClaims;
use crate::provider::Provider;
use crate::store::{CredentialStore, CredentialVault, StoredCredential};
use crate::{Reporter, personal_access_token};

/// An access token is refreshed when it expires within this margin, so it cannot expire on the
/// way to the API.
pub const REFRESH_MARGIN: time::Duration = time::Duration::seconds(30);

pub const ACCESS_TOKEN_VARIABLE: &str = "CDL_TOKEN";
pub const REFRESH_TOKEN_VARIABLE: &str = "CDL_REFRESH_TOKEN";

/// The identity provider and client of one profile.
#[derive(Debug, Clone)]
pub struct SignInTarget {
    pub profile: String,
    pub issuer: Url,
    pub client_id: String,
}

impl SignInTarget {
    pub fn from_profile(profile: &ResolvedProfile) -> Self {
        Self {
            profile: profile.name.clone(),
            issuer: profile.profile.issuer.clone(),
            client_id: profile.profile.client_id.clone(),
        }
    }
}

/// Credentials from the environment, for pipelines.
#[derive(Debug, Clone, Default)]
pub struct EnvironmentCredentials {
    pub access_token: Option<Secret>,
    pub refresh_token: Option<Secret>,
}

impl EnvironmentCredentials {
    /// Reads `CDL_TOKEN` and `CDL_REFRESH_TOKEN`. An empty variable counts as unset, because CI
    /// systems often define a secret variable as empty when the secret is missing.
    pub fn from_process() -> Self {
        Self {
            access_token: variable(ACCESS_TOKEN_VARIABLE),
            refresh_token: variable(REFRESH_TOKEN_VARIABLE),
        }
    }

    /// The display prefix of the personal access token in `CDL_TOKEN`; `None` when the variable
    /// is unset or holds another token.
    pub fn personal_access_token_prefix(&self) -> Option<String> {
        self.access_token.as_ref().and_then(personal_access_token::display_prefix)
    }
}

fn variable(name: &str) -> Option<Secret> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .map(Secret::new)
}

/// Where the credential of a session comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum CredentialOrigin {
    #[serde(rename = "CDL_TOKEN")]
    AccessTokenVariable,
    #[serde(rename = "CDL_REFRESH_TOKEN")]
    RefreshTokenVariable,
    #[serde(rename = "credentialStore")]
    CredentialStore,
}

impl CredentialOrigin {
    pub fn describe(self) -> &'static str {
        match self {
            Self::AccessTokenVariable => "environment variable CDL_TOKEN",
            Self::RefreshTokenVariable => "environment variable CDL_REFRESH_TOKEN",
            Self::CredentialStore => "OS credential store",
        }
    }
}

/// A usable access token.
#[derive(Debug, Clone)]
pub struct AccessGrant {
    pub token: Secret,
    /// Unknown for a `CDL_TOKEN` value that is not a JWT, such as a personal access token.
    pub expires_at: Option<OffsetDateTime>,
}

#[derive(Debug)]
struct CachedAccess {
    token: Secret,
    expires_at: OffsetDateTime,
}

#[derive(Debug, Default)]
struct State {
    provider: Option<Arc<Provider>>,
    refresh_token: Option<Secret>,
    access: Option<CachedAccess>,
    rotation_warned: bool,
}

/// A reporter that drops every line, for callers without a terminal.
#[derive(Debug, Default, Clone, Copy)]
pub struct SilentReporter;

impl Reporter for SilentReporter {
    fn status(&self, _message: &str) {}
    fn warn(&self, _message: &str) {}
}

/// The sign-in of one profile for the life of the process.
pub struct TokenSession {
    target: SignInTarget,
    environment: EnvironmentCredentials,
    vault: CredentialVault,
    http: reqwest::Client,
    reporter: Arc<dyn Reporter>,
    state: Mutex<State>,
}

impl std::fmt::Debug for TokenSession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TokenSession")
            .field("target", &self.target)
            .field("origin", &self.origin())
            .finish_non_exhaustive()
    }
}

impl TokenSession {
    pub fn new(
        target: SignInTarget,
        environment: EnvironmentCredentials,
        store: Arc<dyn CredentialStore>,
        http: reqwest::Client,
    ) -> Self {
        let vault = CredentialVault::new(store, &target.profile);
        Self {
            target,
            environment,
            vault,
            http,
            reporter: Arc::new(SilentReporter),
            state: Mutex::new(State::default()),
        }
    }

    /// Sends warnings (a rotated `CDL_REFRESH_TOKEN`, a failed store update) to `reporter`.
    #[must_use]
    pub fn with_reporter(mut self, reporter: Arc<dyn Reporter>) -> Self {
        self.reporter = reporter;
        self
    }

    pub fn target(&self) -> &SignInTarget {
        &self.target
    }

    pub fn origin(&self) -> CredentialOrigin {
        if self.environment.access_token.is_some() {
            CredentialOrigin::AccessTokenVariable
        } else if self.environment.refresh_token.is_some() {
            CredentialOrigin::RefreshTokenVariable
        } else {
            CredentialOrigin::CredentialStore
        }
    }

    /// The display prefix of the personal access token in `CDL_TOKEN`, when that is the
    /// credential of the session.
    pub fn personal_access_token_prefix(&self) -> Option<String> {
        self.environment.personal_access_token_prefix()
    }

    /// The store entry of the profile.
    pub fn vault(&self) -> &CredentialVault {
        &self.vault
    }

    /// The discovered identity provider of the profile, fetched once per process.
    pub async fn provider(&self) -> Result<Arc<Provider>> {
        let mut state = self.state.lock().await;
        self.provider_in(&mut state).await
    }

    /// Drops cached tokens, so the next call reads the store again (after a sign-in or sign-out).
    pub async fn forget(&self) {
        let mut state = self.state.lock().await;
        state.refresh_token = None;
        state.access = None;
    }

    /// A fresh access token, refreshed when necessary.
    pub async fn access(&self) -> Result<AccessGrant> {
        if let Some(token) = &self.environment.access_token {
            let expires_at = AccessTokenClaims::decode(token.expose())
                .ok()
                .and_then(|claims| claims.expires_at());
            return Ok(AccessGrant { token: token.clone(), expires_at });
        }
        let mut state = self.state.lock().await;
        let now = OffsetDateTime::now_utc();
        if let Some(cached) = &state.access
            && cached.expires_at.checked_sub(REFRESH_MARGIN).is_some_and(|deadline| deadline > now)
        {
            return Ok(AccessGrant {
                token: cached.token.clone(),
                expires_at: Some(cached.expires_at),
            });
        }
        let refresh_token = self.refresh_token_in(&mut state).await?;
        let provider = self.provider_in(&mut state).await?;
        let tokens = provider.refresh(&refresh_token).await?;
        if let Some(rotated) = tokens.refresh_token
            && rotated != refresh_token
        {
            self.adopt_rotated(&mut state, rotated).await;
        }
        let grant =
            AccessGrant { token: tokens.access_token.clone(), expires_at: Some(tokens.expires_at) };
        state.access =
            Some(CachedAccess { token: tokens.access_token, expires_at: tokens.expires_at });
        Ok(grant)
    }

    /// The refresh token in effect: `CDL_REFRESH_TOKEN` or the stored one, after any rotation in
    /// this process. `CDL_TOKEN` does not count: it carries no refresh token.
    pub async fn refresh_token(&self) -> Result<Secret> {
        let mut state = self.state.lock().await;
        self.refresh_token_in(&mut state).await
    }

    async fn provider_in(&self, state: &mut State) -> Result<Arc<Provider>> {
        if let Some(provider) = &state.provider {
            return Ok(Arc::clone(provider));
        }
        let provider = Arc::new(
            Provider::discover(self.http.clone(), &self.target.issuer, &self.target.client_id)
                .await?,
        );
        state.provider = Some(Arc::clone(&provider));
        Ok(provider)
    }

    async fn refresh_token_in(&self, state: &mut State) -> Result<Secret> {
        if let Some(token) = &state.refresh_token {
            return Ok(token.clone());
        }
        let token = if let Some(token) = &self.environment.refresh_token {
            if personal_access_token::is_personal_access_token(token) {
                return Err(CliError::Input(format!(
                    "{REFRESH_TOKEN_VARIABLE} holds a personal access token; put it into \
                     {ACCESS_TOKEN_VARIABLE} instead"
                )));
            }
            token.clone()
        } else {
            let credential = self.vault.load().await?.ok_or_else(|| self.not_signed_in())?;
            credential.ensure_belongs_to(&self.target.issuer, &self.target.client_id)?;
            credential.refresh_token
        };
        state.refresh_token = Some(token.clone());
        Ok(token)
    }

    /// Keeps the newest refresh token. A failed store update only warns: this command still has
    /// its access token, and the next one reports the stale sign-in.
    async fn adopt_rotated(&self, state: &mut State, rotated: Secret) {
        if self.environment.refresh_token.is_some() {
            if !state.rotation_warned {
                state.rotation_warned = true;
                self.reporter.warn(
                    "the identity provider rotated the refresh token from CDL_REFRESH_TOKEN; the \
                     variable will stop working once the old token expires. Issue an offline token \
                     with 'cdl auth login --offline' and 'cdl auth token --refresh-token'",
                );
            }
        } else {
            let credential =
                StoredCredential::new(rotated.clone(), &self.target.issuer, &self.target.client_id);
            if let Err(error) = self.vault.save(credential).await {
                self.reporter.warn(&format!("cannot store the renewed sign-in: {error}"));
            }
        }
        state.refresh_token = Some(rotated);
    }

    fn not_signed_in(&self) -> CliError {
        CliError::Unauthenticated(format!(
            "not signed in to the profile '{}'; run 'cdl auth login' (pipelines set {ACCESS_TOKEN_VARIABLE} to a personal access token)",
            self.target.profile
        ))
    }
}

#[async_trait::async_trait]
impl AccessTokenSource for TokenSession {
    async fn access_token(&self) -> Result<Secret> {
        self.access().await.map(|grant| grant.token)
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
