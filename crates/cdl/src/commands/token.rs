//! `cdl token`: personal access tokens for pipelines.
//!
//! A personal access token acts as the user who created it, limited to its scopes. A pipeline
//! puts it into `CDL_TOKEN`. These commands need the OAuth sign-in: the server refuses them when
//! the bearer is a personal access token, so the tool refuses them first, with a hint.
//!
//! `create` prints the secret on stdout once (or in the JSON document with `-o json`) and warns
//! on stderr that it cannot be shown again. The secret never goes to a status line.

use clap::builder::{PossibleValue, PossibleValuesParser};
use serde::Serialize;
use time::format_description::{self, well_known::Rfc3339};
use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

use cdl_api::creator::access_tokens::{self, AccessToken, NAME_MAX_LENGTH, NewAccessToken, SCOPES};
use cdl_api::creator::check_length;
use cdl_auth::EnvironmentCredentials;
use cdl_auth::session::ACCESS_TOKEN_VARIABLE;
use cdl_core::{CliError, Result};

use crate::commands::creation::timestamp;
use crate::context::Context;
use crate::output::{Human, or_dash};

const DEFAULT_LIFETIME_DAYS: u16 = 90;
const MIN_LIFETIME_DAYS: u16 = 1;
const MAX_LIFETIME_DAYS: u16 = 366;

const CREATE_HELP: &str = "\
Scope sets for pipelines:
  publish a build:            --scope creations:read --scope packages:publish
  publish and post about it:  add --scope communities:write

Examples:
  cdl token create --name \"GitLab release job\" --scope creations:read \\
    --scope packages:publish --expires-in 180
  cdl token create --name \"Nightly\" --scope creations:read --expires-at 2027-06-30";

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// Create a token and print its secret. The secret is shown only this once.
    #[command(after_help = CREATE_HELP)]
    Create(CreateArgs),
    /// List your tokens, newest first. Revoked tokens are not shown; expired tokens are.
    List,
    /// Revoke a token. Every pipeline that uses it stops working.
    Revoke {
        /// The token ID (see `cdl token list`).
        id: Uuid,
        /// Confirm the revocation; without it the command refuses.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, clap::Args)]
pub struct CreateArgs {
    /// A name that tells where the token is used (1 to 100 characters).
    #[arg(long)]
    name: String,
    /// A scope of the token. Repeat the option for each scope.
    #[arg(long = "scope", value_name = "SCOPE", required = true, value_parser = scope_parser())]
    scopes: Vec<String>,
    /// The days until the token expires (1 to 366).
    #[arg(
        long,
        value_name = "DAYS",
        default_value_t = DEFAULT_LIFETIME_DAYS,
        value_parser = clap::value_parser!(u16).range(i64::from(MIN_LIFETIME_DAYS)..=i64::from(MAX_LIFETIME_DAYS)),
        conflicts_with = "expires_at"
    )]
    expires_in: u16,
    /// The expiry: a date such as 2027-06-30 (00:00 UTC) or an RFC 3339 time.
    #[arg(long, value_name = "DATE", value_parser = parse_expiry)]
    expires_at: Option<OffsetDateTime>,
}

/// A token row with the expiry state that the list shows.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TokenView {
    #[serde(flatten)]
    token: AccessToken,
    expired: bool,
}

#[derive(Debug, Serialize)]
struct Revoked {
    id: Uuid,
    revoked: bool,
}

pub async fn run(command: Command, context: &Context) -> Result<()> {
    refuse_personal_access_token(&EnvironmentCredentials::from_process())?;
    match command {
        Command::Create(args) => create(args, context).await,
        Command::List => list(context).await,
        Command::Revoke { id, yes } => revoke(id, yes, context).await,
    }
}

/// The token endpoints refuse a personal access token with 403. A local refusal says why and
/// what to do instead.
fn refuse_personal_access_token(environment: &EnvironmentCredentials) -> Result<()> {
    let Some(prefix) = environment.personal_access_token_prefix() else {
        return Ok(());
    };
    Err(CliError::Input(format!(
        "{ACCESS_TOKEN_VARIABLE} holds the personal access token {prefix}..., and a personal \
         access token cannot manage tokens; unset {ACCESS_TOKEN_VARIABLE} and sign in with \
         'cdl auth login'"
    )))
}

async fn create(args: CreateArgs, context: &Context) -> Result<()> {
    let name = args.name.trim();
    if name.is_empty() {
        return Err(CliError::Input("the token name is empty".to_owned()));
    }
    check_length("name", name, NAME_MAX_LENGTH)?;
    let now = OffsetDateTime::now_utc();
    let expires_at =
        expiry(args.expires_in, args.expires_at, now.replace_nanosecond(0).unwrap_or(now))?;
    let request = NewAccessToken {
        name: name.to_owned(),
        scopes: in_catalog_order(&args.scopes),
        expires_at,
    };
    let created = access_tokens::create(context.api(), &request).await?;
    let token = &created.token;
    context.output.status(format!(
        "Created the token '{}' ({}, prefix {}) with the scopes {}. It expires at {}.",
        token.name,
        token.id,
        token.prefix,
        token.scopes.join(", "),
        timestamp(token.expires_at)
    ));
    context.output.warn(format!(
        "the secret is shown only this once; store it now, for example as the masked CI \
         variable {ACCESS_TOKEN_VARIABLE}"
    ));
    let secret = created.secret.expose();
    let document = serde_json::json!({ "token": token, "secret": secret });
    context.output.emit(&document, |_| Human::Text(secret.to_owned()))
}

async fn list(context: &Context) -> Result<()> {
    let now = OffsetDateTime::now_utc();
    let views: Vec<TokenView> = access_tokens::list(context.api())
        .await?
        .into_iter()
        .map(|token| TokenView { expired: token.is_expired(now), token })
        .collect();
    context.output.emit(&views, |views| list_table(views))
}

async fn revoke(id: Uuid, yes: bool, context: &Context) -> Result<()> {
    if !yes {
        return Err(CliError::Input(format!(
            "revoking the token {id} stops every pipeline that uses it and cannot be undone; \
             pass --yes to revoke it"
        )));
    }
    access_tokens::revoke(context.api(), id).await?;
    context.output.emit(&Revoked { id, revoked: true }, |revoked| {
        Human::Text(format!(
            "Revoked the token {}. Some services can accept it for up to 60 seconds more.",
            revoked.id
        ))
    })
}

fn scope_parser() -> PossibleValuesParser {
    PossibleValuesParser::new(
        SCOPES.iter().map(|scope| PossibleValue::new(scope.name).help(scope.grants)),
    )
}

/// The given scopes without repeats, in the order of the catalog.
fn in_catalog_order(given: &[String]) -> Vec<String> {
    SCOPES
        .iter()
        .filter(|scope| given.iter().any(|name| name == scope.name))
        .map(|scope| scope.name.to_owned())
        .collect()
}

/// Reads `--expires-at`: a calendar date (the token expires at 00:00 UTC of that day) or an
/// RFC 3339 time. The date format refuses trailing text, so a full time never reads as its date.
fn parse_expiry(value: &str) -> std::result::Result<OffsetDateTime, String> {
    if let Ok(time) = OffsetDateTime::parse(value, &Rfc3339) {
        return Ok(time);
    }
    let date_format = format_description::parse_borrowed::<2>("[year]-[month]-[day]")
        .map_err(|error| error.to_string())?;
    Date::parse(value, &date_format).map(|date| date.midnight().assume_utc()).map_err(|_| {
        format!(
            "'{value}' is neither a date (2027-06-30) nor an RFC 3339 time (2027-06-30T12:00:00Z)"
        )
    })
}

/// The expiry to send: `expires_at` when given and inside the allowed lifetime, else `expires_in`
/// days from `now`.
fn expiry(
    expires_in: u16,
    expires_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> Result<OffsetDateTime> {
    let Some(expires_at) = expires_at else {
        return Ok(now + Duration::days(i64::from(expires_in)));
    };
    let earliest = now + Duration::days(i64::from(MIN_LIFETIME_DAYS));
    let latest = now + Duration::days(i64::from(MAX_LIFETIME_DAYS));
    if expires_at < earliest || expires_at > latest {
        return Err(CliError::Input(format!(
            "the token must expire between {} and {}; {} is outside",
            timestamp(earliest),
            timestamp(latest),
            timestamp(expires_at)
        )));
    }
    Ok(expires_at)
}

fn list_table(views: &[TokenView]) -> Human {
    Human::Table {
        headers: vec!["ID", "Name", "Prefix", "Scopes", "Created", "Expires", "Last used"],
        rows: views
            .iter()
            .map(|view| {
                let token = &view.token;
                let expires = timestamp(token.expires_at);
                vec![
                    token.id.to_string(),
                    token.name.clone(),
                    token.prefix.clone(),
                    token.scopes.join(", "),
                    timestamp(token.created_at),
                    if view.expired { format!("{expires} (expired)") } else { expires },
                    or_dash(token.last_used_at.map(timestamp)),
                ]
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use cdl_auth::EnvironmentCredentials;
    use cdl_core::Secret;
    use time::{Duration, OffsetDateTime};

    use super::{expiry, in_catalog_order, parse_expiry, refuse_personal_access_token};

    fn now() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_793_003_400).unwrap()
    }

    #[test]
    fn the_default_expiry_counts_days_from_now() {
        assert_eq!(expiry(90, None, now()).unwrap(), now() + Duration::days(90));
    }

    #[test]
    fn an_expiry_date_must_lie_between_one_and_366_days_ahead() {
        let inside = now() + Duration::days(30);
        assert_eq!(expiry(90, Some(inside), now()).unwrap(), inside);
        for outside in [now() + Duration::hours(23), now() + Duration::days(367), now()] {
            let error = expiry(90, Some(outside), now()).unwrap_err();
            assert_eq!(error.exit_code(), 2, "{outside}");
        }
    }

    #[test]
    fn reads_a_date_as_midnight_utc_and_an_rfc_3339_time_as_given() {
        assert_eq!(parse_expiry("2027-06-30").unwrap().unix_timestamp(), 1_814_313_600);
        assert_eq!(
            parse_expiry("2027-06-30T12:00:00+02:00").unwrap().unix_timestamp(),
            1_814_349_600
        );
        assert!(parse_expiry("30.06.2027").is_err());
        assert!(parse_expiry("2027-06-30 extra").is_err());
        assert!(parse_expiry("2027-02-30").is_err());
    }

    #[test]
    fn scopes_lose_repeats_and_follow_the_catalog_order() {
        let given = ["packages:publish", "creations:read", "packages:publish"].map(str::to_owned);
        assert_eq!(in_catalog_order(&given), ["creations:read", "packages:publish"]);
    }

    #[test]
    fn a_personal_access_token_cannot_manage_tokens() {
        let environment = EnvironmentCredentials {
            access_token: Some(Secret::new("cdl_pat_FAKEfakeFAKEfakeFAKEfakeFAKEfakeFAKEfak")),
            refresh_token: None,
        };
        let error = refuse_personal_access_token(&environment).unwrap_err();
        assert_eq!(error.exit_code(), 2);
        let message = error.to_string();
        assert!(message.contains("cdl_pat_FAKE..."), "{message}");
        assert!(!message.contains("cdl_pat_FAKEf"), "{message}");

        let signed_in = EnvironmentCredentials::default();
        assert!(refuse_personal_access_token(&signed_in).is_ok());
    }
}
