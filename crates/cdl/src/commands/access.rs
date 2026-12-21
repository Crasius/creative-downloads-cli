//! `cdl access`: who can download the variants of a creation.
//!
//! Each variant has its own level. At `members` the creation names its membership sources and the
//! variant names the tiers that open it; the backend refuses `members` for a variant without a tier,
//! and refuses to clear the tiers of a variant at `members`. Passwords never come from an argument,
//! which would land in the shell history and the process list: `--password-stdin` reads one line
//! from stdin, otherwise `CDL_VARIANT_PASSWORD` is used.
//!
//! The tier and source commands, which read the linked membership providers, live in the
//! `membership` child module.

mod membership;

use serde::Serialize;
use uuid::Uuid;

use cdl_api::content::access::{
    DownloadAccess, MembershipSource, SourceRef, TierRef, VariantAccessTier, is_members_refusal,
};
use cdl_api::content::creations;
use cdl_api::content::variants::{self, PasswordChange, VariantUpdate};
use cdl_core::{ApiClient, ApiFailure, CliError, Result, Secret};

pub use self::membership::{SourcesCommand, TiersCommand};
use crate::commands::creation::{confirm_delete, display_name, visitor_note};
use crate::context::Context;
use crate::output::{Human, or_dash};

/// The environment variable that carries a variant password when stdin does not.
pub const PASSWORD_ENV: &str = "CDL_VARIANT_PASSWORD";

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// Show the sources of a creation and, per variant, the access level, the password and the tiers.
    Show {
        /// The creation ID.
        creation: Uuid,
    },
    /// Set the access level of a variant. `members` needs a tier first (`cdl access tiers set`).
    Set {
        /// The variant ID (`cdl variant list` shows them).
        variant: Uuid,
        /// Who can download.
        #[arg(value_enum)]
        level: AccessLevel,
    },
    /// Set or remove the password of a variant.
    #[command(subcommand)]
    Password(PasswordCommand),
    /// List the tiers of your linked providers, or set the tiers that open a variant.
    #[command(subcommand)]
    Tiers(TiersCommand),
    /// Set the membership sources (communities) that gate a creation.
    #[command(subcommand)]
    Sources(SourcesCommand),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum AccessLevel {
    /// Only you.
    Private,
    /// Anyone who has the link, without signing in. Listed nowhere.
    LinkOnly,
    /// Everyone, without signing in.
    Public,
    /// Members who hold a tier that the variant requires.
    Members,
}

impl From<AccessLevel> for DownloadAccess {
    fn from(level: AccessLevel) -> Self {
        match level {
            AccessLevel::Private => Self::Private,
            AccessLevel::LinkOnly => Self::LinkOnly,
            AccessLevel::Public => Self::Public,
            AccessLevel::Members => Self::Members,
        }
    }
}

#[derive(Debug, clap::Subcommand)]
pub enum PasswordCommand {
    /// Protect a variant with a password.
    Set {
        /// The variant ID.
        variant: Uuid,
        /// Read the password from the first line of stdin (else `CDL_VARIANT_PASSWORD`).
        #[arg(long)]
        password_stdin: bool,
    },
    /// Remove the password of a variant; everyone with access can then download it.
    Remove {
        /// The variant ID.
        variant: Uuid,
        /// Confirm the removal.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AccessView {
    creation_id: Uuid,
    name: Option<String>,
    membership_sources: Vec<MembershipSource>,
    variants: Vec<VariantAccessView>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct VariantAccessView {
    id: Uuid,
    name: String,
    is_default: bool,
    download_access: DownloadAccess,
    is_password_protected: bool,
    required_access_tiers: Vec<VariantAccessTier>,
}

pub async fn run(command: Command, context: &Context) -> Result<()> {
    let api = context.api();
    match command {
        Command::Show { creation } => show(creation, context).await,
        Command::Set { variant, level } => set_level(api, variant, level.into(), context).await,
        Command::Password(PasswordCommand::Set { variant, password_stdin }) => {
            let password = read_password(password_stdin).await?.ok_or_else(|| {
                CliError::Input(format!("pass --password-stdin or set {PASSWORD_ENV}"))
            })?;
            change_password(api, variant, PasswordChange::Set(password), context).await
        }
        Command::Password(PasswordCommand::Remove { variant, yes }) => {
            confirm_delete(yes, "password of the variant")?;
            change_password(api, variant, PasswordChange::Remove, context).await
        }
        Command::Tiers(command) => membership::run_tiers(command, context).await,
        Command::Sources(command) => membership::run_sources(command, context).await,
    }
}

/// The variant password from stdin or the environment; see the module doc.
pub async fn read_password(from_stdin: bool) -> Result<Option<Secret>> {
    if !from_stdin {
        let value = std::env::var(PASSWORD_ENV).ok().filter(|value| !value.is_empty());
        return Ok(value.map(Secret::new));
    }
    let line = tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).map(|_| line)
    })
    .await
    .map_err(std::io::Error::other)??;
    let password = line.trim_end_matches(['\r', '\n']);
    if password.is_empty() {
        return Err(CliError::Input("stdin held no password".to_owned()));
    }
    Ok(Some(Secret::new(password)))
}

async fn show(creation: Uuid, context: &Context) -> Result<()> {
    let api = context.api();
    let current = creations::get(api, creation).await?;
    let variants = variants::list(api, creation).await?;
    let view = AccessView {
        creation_id: current.id,
        name: current.public_display_name,
        membership_sources: current.membership_sources,
        variants: variants
            .into_iter()
            .map(|variant| VariantAccessView {
                id: variant.id,
                name: variant.display_name,
                is_default: variant.is_default,
                download_access: variant.download_access,
                is_password_protected: variant.is_password_protected,
                required_access_tiers: variant.required_access_tiers,
            })
            .collect(),
    };
    context.output.emit(&view, |view| {
        let mut fields = vec![("Creation", display_name(view.name.as_deref()))];
        for source in &view.membership_sources {
            let name = or_dash(source.community_display_name.as_ref());
            let reference = SourceRef::new(&source.provider_key, &source.external_community_id);
            fields.push(("Source", format!("{reference}  {name}")));
        }
        for variant in &view.variants {
            let default = if variant.is_default { " [default]" } else { "" };
            let password = if variant.is_password_protected { "yes" } else { "no" };
            let tiers: Vec<String> = variant.required_access_tiers.iter().map(tier_label).collect();
            let tiers = if tiers.is_empty() { "-".to_owned() } else { tiers.join(", ") };
            fields.push((
                "Variant",
                format!(
                    "{}{default}  {}  access: {}  password: {password}  tiers: {tiers}",
                    variant.name, variant.id, variant.download_access
                ),
            ));
        }
        Human::Fields(fields)
    })
}

async fn set_level(
    api: &ApiClient,
    variant: Uuid,
    access: DownloadAccess,
    context: &Context,
) -> Result<()> {
    let visibility = match variants::set_access(api, variant, access).await {
        Ok(visibility) => visibility,
        Err(CliError::Api(failure)) if is_members_refusal(&failure) => {
            return Err(with_hint(
                *failure,
                &format!(
                    "Add a tier first with 'cdl access tiers set {variant} --tier \
                     <provider>:<source>:<tier>'; 'cdl access tiers list' shows the tiers."
                ),
            ));
        }
        Err(CliError::Api(failure)) if failure.status == 404 => {
            return Err(with_hint(
                *failure,
                &format!(
                    "'{variant}' is not one of your variants. Access is a setting of each \
                     variant; 'cdl variant list <creation-id>' shows the variant IDs."
                ),
            ));
        }
        Err(error) => return Err(error),
    };
    let result = serde_json::json!({
        "id": variant,
        "downloadAccess": access,
        "isViewableByVisitors": visibility.is_viewable_by_visitors,
    });
    context.output.emit(&result, |_| {
        Human::Text(format!(
            "The access level of the variant is now {access}; {}.",
            visitor_note(visibility)
        ))
    })
}

/// The refusal with a next step after the backend text. The status, and with it the exit code, stays.
fn with_hint(failure: ApiFailure, hint: &str) -> CliError {
    let text = failure.detail.trim_end().trim_end_matches('.');
    let detail = if text.is_empty() { hint.to_owned() } else { format!("{text}. {hint}") };
    CliError::Api(Box::new(ApiFailure { detail, ..failure }))
}

async fn change_password(
    api: &ApiClient,
    variant: Uuid,
    password: PasswordChange,
    context: &Context,
) -> Result<()> {
    let current = variants::get(api, variant).await?;
    let mut update = VariantUpdate::keeping(&current);
    update.password = password;
    let updated = variants::update(api, variant, &update).await?;
    context.output.emit(&updated, |updated| {
        let state = if updated.is_password_protected { "needs a password" } else { "is open" };
        Human::Text(format!("The variant '{}' {state} now.", updated.display_name))
    })
}

/// The label that the server sets, then the reference that `cdl access tiers set` takes.
fn tier_label(tier: &VariantAccessTier) -> String {
    let reference =
        TierRef::new(&tier.provider_key, &tier.external_community_id, &tier.external_tier_id);
    format!("{} ({reference})", tier.label)
}
