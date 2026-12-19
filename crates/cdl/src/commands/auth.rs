//! `cdl auth`: sign in, sign out, show the signed-in account and print tokens for scripts.

use std::sync::Arc;

use serde::Serialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use cdl_auth::{
    AccessTokenClaims, BrowserLaunch, CredentialOrigin, SignInFlow, SignInOptions, SignOutOutcome,
    TokenLifetime, TokenSession,
};
use cdl_core::{CliError, Result};

use crate::context::Context;
use crate::output::{Human, Output, or_dash};

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// Sign in with the browser, or with a device code on a machine without one.
    Login(LoginArgs),

    /// Revoke the stored sign-in of the profile and delete it.
    Logout,

    /// Show the profile, the signed-in account and where the credential rests.
    Status,

    /// Print a fresh access token for scripts, for example `curl -H "Authorization: Bearer $(cdl auth token)"`.
    Token(TokenArgs),
}

#[derive(Debug, clap::Args)]
pub struct LoginArgs {
    /// Use the device flow: open an address on any device and type a code.
    #[arg(long)]
    pub device: bool,

    /// Do not open a browser; implies the device flow.
    #[arg(long)]
    pub no_browser: bool,

    /// Request an offline refresh token (`offline_access`) that a pipeline can keep as `CDL_REFRESH_TOKEN`.
    #[arg(long)]
    pub offline: bool,
}

#[derive(Debug, clap::Args)]
pub struct TokenArgs {
    /// Print the refresh token instead, to put it into a CI secret (`CDL_REFRESH_TOKEN`).
    #[arg(long)]
    pub refresh_token: bool,
}

pub async fn run(command: Command, context: &Context) -> Result<()> {
    let reporter = context.output;
    let session = cdl_auth::token_source(&context.profile, context.http.clone())
        .with_reporter(Arc::new(reporter));
    match command {
        Command::Login(args) => login(&args, context, &session, &reporter).await,
        Command::Logout => logout(context, &session, &reporter).await,
        Command::Status => status(context, &session).await,
        Command::Token(args) => token(&args, context, &session).await,
    }
}

/// The account a token belongs to, as `cdl` shows it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    #[serde(skip_serializing_if = "Option::is_none")]
    user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    subject: Option<String>,
    roles: Vec<String>,
}

impl Account {
    fn from_claims(claims: AccessTokenClaims) -> Self {
        let roles = claims.roles().to_vec();
        Self {
            user: claims.preferred_username.or(claims.name),
            email: claims.email,
            subject: claims.sub,
            roles,
        }
    }

    fn label(&self) -> String {
        match (&self.user, &self.email) {
            (Some(user), Some(email)) => format!("{user} <{email}>"),
            (Some(name), None) | (None, Some(name)) => name.clone(),
            (None, None) => or_dash(self.subject.as_ref()),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LoginResult {
    profile: String,
    issuer: String,
    #[serde(flatten)]
    account: Account,
    offline: bool,
}

async fn login(
    args: &LoginArgs,
    context: &Context,
    session: &TokenSession,
    reporter: &Output,
) -> Result<()> {
    if !context.interactive {
        return Err(CliError::Input(
            "'cdl auth login' needs a person at the terminal (--no-input or CI is set); pipelines \
             set CDL_TOKEN to a personal access token (see 'cdl token create') instead"
                .to_owned(),
        ));
    }
    let use_device = args.device || args.no_browser;
    let options = SignInOptions {
        flow: if use_device { SignInFlow::Device } else { SignInFlow::Browser },
        launch: if args.no_browser { BrowserLaunch::Skip } else { BrowserLaunch::Open },
        lifetime: if args.offline { TokenLifetime::Offline } else { TokenLifetime::Session },
    };
    let tokens = cdl_auth::login::sign_in(session, options, reporter).await?;
    if session.origin() != CredentialOrigin::CredentialStore {
        context.output.warn(format!(
            "the {} takes precedence over the stored sign-in while it is set",
            session.origin().describe()
        ));
    }
    let claims = AccessTokenClaims::decode(tokens.access_token.expose()).unwrap_or_default();
    let target = session.target();
    let result = LoginResult {
        profile: target.profile.clone(),
        issuer: target.issuer.to_string(),
        account: Account::from_claims(claims),
        offline: args.offline,
    };
    context.output.emit(&result, |result| {
        Human::Text(format!(
            "Signed in to the profile '{}' as {}.",
            result.profile,
            result.account.label()
        ))
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LogoutResult {
    profile: String,
    #[serde(flatten)]
    outcome: SignOutOutcome,
}

async fn logout(context: &Context, session: &TokenSession, reporter: &Output) -> Result<()> {
    let outcome = cdl_auth::login::sign_out(session, reporter).await?;
    if session.origin() != CredentialOrigin::CredentialStore {
        context.output.warn(format!(
            "the {} still applies; unset it to sign out completely",
            session.origin().describe()
        ));
    }
    let result = LogoutResult { profile: session.target().profile.clone(), outcome };
    context.output.emit(&result, |result| {
        let text = match (result.outcome.was_signed_in, result.outcome.revoked) {
            (false, _) => format!("The profile '{}' was not signed in.", result.profile),
            (true, true) => format!("Signed out of the profile '{}'.", result.profile),
            (true, false) => format!(
                "Signed out of the profile '{}' (the token was deleted, not revoked).",
                result.profile
            ),
        };
        Human::Text(text)
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusResult {
    profile: String,
    issuer: String,
    client_id: String,
    signed_in: bool,
    credential: CredentialOrigin,
    /// The display prefix when `CDL_TOKEN` holds a personal access token; never the whole token.
    #[serde(skip_serializing_if = "Option::is_none")]
    personal_access_token: Option<String>,
    #[serde(flatten)]
    account: Option<Account>,
    #[serde(with = "time::serde::rfc3339::option", skip_serializing_if = "Option::is_none")]
    expires_at: Option<OffsetDateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

async fn status(context: &Context, session: &TokenSession) -> Result<()> {
    let target = session.target();
    let mut result = StatusResult {
        profile: target.profile.clone(),
        issuer: target.issuer.to_string(),
        client_id: target.client_id.clone(),
        signed_in: false,
        credential: session.origin(),
        personal_access_token: session.personal_access_token_prefix(),
        account: None,
        expires_at: None,
        detail: None,
    };
    if result.personal_access_token.is_some() {
        // The token carries no claims, and the token endpoints refuse it, so there is nothing to
        // read; the API checks the token on each call.
        result.signed_in = true;
        return context.output.emit(&result, status_fields);
    }
    match session.access().await {
        Ok(grant) => {
            let claims = AccessTokenClaims::decode(grant.token.expose()).unwrap_or_default();
            result.signed_in = true;
            result.expires_at = grant.expires_at.or_else(|| claims.expires_at());
            result.account = Some(Account::from_claims(claims));
        }
        Err(error @ (CliError::Unauthenticated(_) | CliError::CredentialStore(_))) => {
            result.detail = Some(error.to_string());
        }
        Err(error) => return Err(error),
    }
    context.output.emit(&result, status_fields)
}

fn status_fields(result: &StatusResult) -> Human {
    let mut fields = vec![
        ("Profile", result.profile.clone()),
        ("Issuer", result.issuer.clone()),
        ("Client", result.client_id.clone()),
        ("Signed in", if result.signed_in { "yes" } else { "no" }.to_owned()),
        ("Credential", credential_text(result)),
    ];
    if let Some(account) = &result.account {
        fields.push(("User", or_dash(account.user.as_ref())));
        fields.push(("Email", or_dash(account.email.as_ref())));
        fields.push(("Subject", or_dash(account.subject.as_ref())));
        let roles =
            if account.roles.is_empty() { "-".to_owned() } else { account.roles.join(", ") };
        fields.push(("Roles", roles));
    }
    if let Some(expires_at) = result.expires_at {
        let text = expires_at.format(&Rfc3339).unwrap_or_else(|_| expires_at.to_string());
        fields.push(("Token expires", text));
    }
    if let Some(detail) = &result.detail {
        fields.push(("Detail", detail.clone()));
    }
    Human::Fields(fields)
}

fn credential_text(result: &StatusResult) -> String {
    match &result.personal_access_token {
        Some(prefix) => {
            format!("personal access token {prefix}... from the {}", result.credential.describe())
        }
        None => result.credential.describe().to_owned(),
    }
}

async fn token(args: &TokenArgs, context: &Context, session: &TokenSession) -> Result<()> {
    let (key, value) = if args.refresh_token {
        ("refreshToken", session.refresh_token().await?)
    } else {
        ("accessToken", session.access().await?.token)
    };
    let document = serde_json::json!({ key: value.expose() });
    context.output.emit(&document, |_| Human::Text(value.expose().to_owned()))
}
