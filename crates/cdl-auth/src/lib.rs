//! Sign-in of the Creative Downloads CLI.
//!
//! The tool is a public OAuth client (`cli`, no secret) of the identity provider of the profile.
//! - [`login::sign_in`] runs the browser flow (authorization code with PKCE and a loopback
//!   redirect) or the device flow and stores the refresh token in the OS credential store.
//! - [`token_source`] gives every API command its bearer token: `CDL_TOKEN` (a personal access
//!   token, see [`personal_access_token`], or an access token), then
//!   `CDL_REFRESH_TOKEN`, then the stored sign-in ([`session`] explains the rules).
//! - Access tokens stay in memory. Refresh tokens rest only in the OS credential store, never in a
//!   plain file.
//!
//! OAuth itself comes from the `oauth2` crate over the workspace HTTP client ([`transport`]);
//! this crate adds discovery, the loopback listener, the store and the token cache.
//!
//! The crate never prints. Lines for the user go through [`Reporter`], which the `cdl` binary
//! connects to its output module.

pub mod browser;
pub mod claims;
pub mod login;
pub mod loopback;
pub mod personal_access_token;
pub mod provider;
pub mod session;
pub mod store;
pub mod transport;

use std::sync::Arc;

use cdl_core::config::ResolvedProfile;

pub use claims::AccessTokenClaims;
pub use login::{BrowserLaunch, SignInFlow, SignInOptions, SignOutOutcome};
pub use provider::{Provider, TokenLifetime, TokenSet};
pub use session::{
    AccessGrant, CredentialOrigin, EnvironmentCredentials, SignInTarget, TokenSession,
};
pub use store::{CredentialStore, CredentialVault, KeyringStore, MemoryStore, StoredCredential};

/// Receives the status lines and warnings of the sign-in code.
pub trait Reporter: Send + Sync {
    /// A progress line, such as "Waiting for the approval".
    fn status(&self, message: &str);
    /// A line the user must act on, such as the device code to type. `--quiet` does not hide it.
    fn prompt(&self, message: &str) {
        self.status(message);
    }
    /// A problem that does not stop the command.
    fn warn(&self, message: &str);
}

/// The access token source of the profile: environment variables first, then the OS credential
/// store. Warnings are dropped until the caller attaches a reporter with
/// [`TokenSession::with_reporter`].
pub fn token_source(profile: &ResolvedProfile, http: reqwest::Client) -> TokenSession {
    TokenSession::new(
        SignInTarget::from_profile(profile),
        EnvironmentCredentials::from_process(),
        Arc::new(KeyringStore),
        http,
    )
}
