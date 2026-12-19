//! Interactive sign-in and sign-out.
//!
//! The browser flow (authorization code with PKCE and a loopback redirect) is the default: it
//! needs no typing. The device flow (RFC 8628) serves machines without a browser, such as an SSH
//! session; the browser flow falls back to it when no browser can be opened. Both store only the
//! refresh token, in the OS credential store of the profile.

use std::time::Duration;

use serde::Serialize;

use cdl_core::{CliError, Result};

use crate::Reporter;
use crate::browser;
use crate::loopback::CallbackListener;
use crate::provider::{Provider, TokenLifetime, TokenSet};
use crate::session::TokenSession;
use crate::store::StoredCredential;

/// How long the browser flow waits for the redirect.
const BROWSER_TIMEOUT: Duration = Duration::from_secs(300);

/// Which OAuth flow a sign-in uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInFlow {
    /// Authorization code with PKCE; falls back to the device flow without a browser.
    Browser,
    /// Device authorization grant: the user opens an address on any device and types a code.
    Device,
}

/// Whether the device flow opens the verification address itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserLaunch {
    Open,
    Skip,
}

#[derive(Debug, Clone, Copy)]
pub struct SignInOptions {
    pub flow: SignInFlow,
    pub launch: BrowserLaunch,
    pub lifetime: TokenLifetime,
}

/// The result of a sign-out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignOutOutcome {
    /// Whether the store held a sign-in for the profile.
    pub was_signed_in: bool,
    /// Whether the identity provider revoked the refresh token.
    pub revoked: bool,
}

/// Signs in interactively and stores the refresh token for the profile of `session`.
pub async fn sign_in(
    session: &TokenSession,
    options: SignInOptions,
    reporter: &dyn Reporter,
) -> Result<TokenSet> {
    let provider = session.provider().await?;
    let tokens = match options.flow {
        SignInFlow::Browser => browser_sign_in(&provider, options, reporter).await?,
        SignInFlow::Device => device_sign_in(&provider, options, reporter).await?,
    };
    let refresh_token = tokens.refresh_token.clone().ok_or_else(|| {
        CliError::Auth("the identity provider issued no refresh token".to_owned())
    })?;
    let target = session.target();
    let credential = StoredCredential::new(refresh_token, &target.issuer, &target.client_id);
    session.vault().save(credential).await?;
    session.forget().await;
    Ok(tokens)
}

async fn browser_sign_in(
    provider: &Provider,
    options: SignInOptions,
    reporter: &dyn Reporter,
) -> Result<TokenSet> {
    let listener = CallbackListener::bind().await?;
    let request = provider.authorization_request(listener.redirect_url(), options.lifetime);
    if browser::open(request.url.as_str()) {
        reporter.prompt(&format!(
            "Opened the browser to sign in. If it did not open, visit:\n\n  {}\n",
            request.url
        ));
    } else if provider.supports_device_flow() {
        reporter.warn("cannot open a browser; signing in with a device code instead");
        let device = SignInOptions { launch: BrowserLaunch::Skip, ..options };
        return device_sign_in(provider, device, reporter).await;
    } else {
        reporter.prompt(&format!(
            "Cannot open a browser. Open this address in a browser on this computer:\n\n  {}\n",
            request.url
        ));
    }
    let code = listener.wait_for_code(request.state.secret(), BROWSER_TIMEOUT).await?;
    provider.exchange_code(code, request.verifier, listener.redirect_url()).await
}

async fn device_sign_in(
    provider: &Provider,
    options: SignInOptions,
    reporter: &dyn Reporter,
) -> Result<TokenSet> {
    let authorization = provider.start_device_authorization(options.lifetime).await?;
    reporter.prompt(&format!(
        "To sign in, open this address on any device:\n\n  {}\n\nand enter the code:\n\n  {}\n",
        authorization.verification_uri(),
        authorization.user_code()
    ));
    if options.launch == BrowserLaunch::Open {
        let address = authorization
            .verification_uri_complete()
            .unwrap_or_else(|| authorization.verification_uri());
        if !browser::open(address) {
            reporter.prompt("Cannot open a browser here; use the address above on another device.");
        }
    }
    reporter.status("Waiting for the approval ...");
    provider.finish_device_authorization(&authorization).await
}

/// Revokes the stored refresh token where the provider allows it, then deletes it from the store.
/// A failed revocation only warns: the local sign-in is gone either way.
pub async fn sign_out(session: &TokenSession, reporter: &dyn Reporter) -> Result<SignOutOutcome> {
    let credential = match session.vault().load().await {
        Ok(credential) => credential,
        // A damaged record cannot be revoked but must still go. An unavailable store fails the
        // delete below with its own message.
        Err(error @ CliError::CredentialStore(_)) => {
            reporter.warn(&format!("{error}; deleting the entry without revocation"));
            None
        }
        Err(error) => return Err(error),
    };
    let revoked = match &credential {
        Some(credential) => match revoke(session, credential).await {
            Ok(revoked) => revoked,
            Err(error) => {
                reporter.warn(&format!("cannot revoke the refresh token: {error}"));
                false
            }
        },
        None => false,
    };
    let was_signed_in = session.vault().delete().await?;
    session.forget().await;
    Ok(SignOutOutcome { was_signed_in, revoked })
}

async fn revoke(session: &TokenSession, credential: &StoredCredential) -> Result<bool> {
    let target = session.target();
    // A token of another issuer never goes to this one.
    if credential.ensure_belongs_to(&target.issuer, &target.client_id).is_err() {
        return Ok(false);
    }
    let provider = session.provider().await?;
    if !provider.supports_revocation() {
        return Ok(false);
    }
    provider.revoke(&credential.refresh_token).await?;
    Ok(true)
}
