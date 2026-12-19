//! `cdl variant`: the variants (branches) of a creation and the version each one serves.
//!
//! The access level, the password and the tiers of a variant live under `cdl access`; `create`
//! takes a password here because a protected variant should never exist without one.

use serde::Serialize;
use uuid::Uuid;

use cdl_api::content::packages::{self, PackageDepot};
use cdl_api::content::variants::{self, NewVariant, Variant, VariantDetail, VariantUpdate};
use cdl_core::{CliError, Result};

use crate::commands::access::read_password;
use crate::commands::creation::{confirm_delete, studio_url, timestamp, visitor_note};
use crate::commands::package::depot_fields;
use crate::context::Context;
use crate::output::{Human, bytes, or_dash};

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// List the variants of a creation with the version each one serves.
    List {
        /// The creation ID.
        creation: Uuid,
    },
    /// Show a variant.
    Show {
        /// The variant ID.
        variant: Uuid,
    },
    /// Add a variant to a creation.
    Create {
        /// The creation ID.
        creation: Uuid,
        /// The display name.
        name: String,
        /// A description for the download page.
        #[arg(long)]
        description: Option<String>,
        /// Protect the variant with the password on the first line of stdin. Without this flag,
        /// a non-empty `CDL_VARIANT_PASSWORD` sets the password.
        #[arg(long)]
        password_stdin: bool,
    },
    /// Change the name or the description of a variant.
    #[command(group(clap::ArgGroup::new("change").required(true).multiple(true)))]
    Update {
        /// The variant ID.
        variant: Uuid,
        /// The new display name.
        #[arg(long, group = "change")]
        name: Option<String>,
        /// The new description; an empty text removes it.
        #[arg(long, group = "change")]
        description: Option<String>,
    },
    /// Delete a variant. The default variant cannot be deleted.
    Delete {
        /// The variant ID.
        variant: Uuid,
        /// Confirm the delete.
        #[arg(long)]
        yes: bool,
    },
    /// Make a variant serve another version of its creation, for example an older one.
    #[command(visible_alias = "activate")]
    Rollback {
        /// The variant ID.
        variant: Uuid,
        /// The version ID (see `cdl package list`).
        #[arg(value_name = "VERSION_ID")]
        package: Uuid,
    },
    /// Show the variants as visitors of the download page see them.
    Public {
        /// The creation ID.
        creation: Uuid,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct VariantView {
    #[serde(flatten)]
    variant: Variant,
    details: VariantDetail,
    /// The downloads and shared layers of the served version (JSON `depots`) with their roles,
    /// which the variant details lack.
    depots: Vec<PackageDepot>,
    studio_url: Option<String>,
}

pub async fn run(command: Command, context: &Context) -> Result<()> {
    let api = context.api();
    match command {
        Command::List { creation } => list(creation, context).await,
        Command::Show { variant } => show(variant, context).await,
        Command::Create { creation, name, description, password_stdin } => {
            let new = NewVariant {
                display_name: required_name(&name)?,
                description: description.filter(|text| !text.trim().is_empty()),
                password: read_password(password_stdin).await?,
            };
            let created = variants::create(api, creation, &new).await?;
            context.output.emit(&created, |created| {
                Human::Fields(vec![
                    ("ID", created.id.to_string()),
                    ("Name", created.display_name.clone()),
                    ("Password", yes_no(created.is_password_protected).to_owned()),
                ])
            })
        }
        Command::Update { variant, name, description } => {
            let current = variants::get(api, variant).await?;
            let mut update = VariantUpdate::keeping(&current);
            if let Some(name) = name {
                update.display_name = required_name(&name)?;
            }
            if let Some(description) = description {
                update.description = Some(description).filter(|text| !text.trim().is_empty());
            }
            let updated = variants::update(api, variant, &update).await?;
            context.output.emit(&updated, |updated| {
                Human::Text(format!("Updated the variant '{}'.", updated.display_name))
            })
        }
        Command::Delete { variant, yes } => {
            confirm_delete(yes, "variant")?;
            let visibility = variants::delete(api, variant).await?;
            context.output.status(format!("Deleted the variant; {}.", visitor_note(visibility)));
            Ok(())
        }
        Command::Rollback { variant, package } => rollback(variant, package, context).await,
        Command::Public { creation } => public(creation, context).await,
    }
}

async fn list(creation: Uuid, context: &Context) -> Result<()> {
    let rows = variants::details_of_creation(context.api(), creation).await?;
    context.output.emit(&rows, |rows| Human::Table {
        headers: vec![
            "ID",
            "Name",
            "Default",
            "Access",
            "Password",
            "Version",
            "Downloaded",
            "Archive",
        ],
        rows: rows.iter().map(list_row).collect(),
    })
}

async fn public(creation: Uuid, context: &Context) -> Result<()> {
    let public = variants::public(context.api(), creation).await?;
    context.output.emit(&public, |public| Human::Table {
        headers: vec![
            "Name",
            "Default",
            "No sign-in",
            "Password",
            "Gated",
            "Version",
            "Size",
            "State",
        ],
        rows: public
            .iter()
            .map(|variant| {
                vec![
                    variant.display_name.clone(),
                    yes_no(variant.is_default).to_owned(),
                    yes_no(variant.allows_anonymous_download).to_owned(),
                    yes_no(variant.is_password_protected).to_owned(),
                    yes_no(variant.is_gated).to_owned(),
                    or_dash(variant.current_version),
                    bytes(variant.size_in_bytes),
                    variant.preparation_state.clone(),
                ]
            })
            .collect(),
    })
}

async fn show(variant: Uuid, context: &Context) -> Result<()> {
    let api = context.api();
    let current = variants::get(api, variant).await?;
    let details = variants::details(api, variant).await?;
    let depots = match details.package {
        Some(package) => packages::get(api, package.id).await?.depots,
        None => Vec::new(),
    };
    let view = VariantView {
        studio_url: studio_url(context, current.creation_id),
        variant: current,
        details,
        depots,
    };
    context.output.emit(&view, |view| {
        let variant = &view.variant;
        let mut fields = vec![
            ("ID", variant.id.to_string()),
            ("Creation", variant.creation_id.to_string()),
            ("Name", variant.display_name.clone()),
            ("Description", or_dash(variant.description.as_ref())),
            ("Default", yes_no(variant.is_default).to_owned()),
            ("Access", variant.download_access.to_string()),
            ("Password", yes_no(variant.is_password_protected).to_owned()),
            ("Tiers", variant.required_access_tiers.len().to_string()),
            ("Version ID", or_dash(view.details.package.map(|package| package.id))),
            ("Version", or_dash(view.details.package.map(|package| package.version))),
            ("Live since", or_dash(variant.activated_at.map(timestamp))),
            ("Downloaded", view.details.download_count.to_string()),
            ("Archive", or_dash(variant.snapshot_status.as_ref().map(|status| &status.status))),
            ("Created", timestamp(variant.created_at)),
        ];
        fields.extend(depot_fields(&view.depots));
        fields.push(("Studio", or_dash(view.studio_url.as_ref())));
        Human::Fields(fields)
    })
}

async fn rollback(variant: Uuid, package: Uuid, context: &Context) -> Result<()> {
    let api = context.api();
    let current = variants::get(api, variant).await?;
    let target = packages::get(api, package).await?;
    if target.creation_id != current.creation_id {
        return Err(CliError::Input(format!(
            "the version {package} belongs to another creation than the variant {variant}"
        )));
    }
    let activated = variants::activate_package(api, variant, package).await?;
    context.output.status(format!(
        "The download archive is being prepared; follow it with 'cdl creation progress {}'.",
        current.creation_id
    ));
    let result = serde_json::json!({
        "variantId": variant,
        "packageId": package,
        "version": target.version,
        "isViewableByVisitors": activated.visibility.is_viewable_by_visitors,
    });
    context.output.emit(&result, |_| {
        Human::Text(format!(
            "The variant '{}' serves version {} now; {}.",
            current.display_name,
            target.version,
            visitor_note(activated.visibility)
        ))
    })
}

fn list_row(row: &VariantDetail) -> Vec<String> {
    vec![
        row.variant_id.to_string(),
        row.variant_name.clone(),
        yes_no(row.is_default).to_owned(),
        row.download_access.to_string(),
        yes_no(row.is_password_protected).to_owned(),
        or_dash(row.package.map(|package| package.version)),
        row.download_count.to_string(),
        or_dash(row.snapshot_status.as_ref().map(|status| &status.status)),
    ]
}

fn required_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(CliError::Input("a variant name cannot be empty".to_owned()));
    }
    Ok(name.to_owned())
}

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}
