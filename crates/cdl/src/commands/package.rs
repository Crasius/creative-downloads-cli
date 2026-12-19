//! `cdl package`: the versions of a creation, their files and notes. The server calls a version a
//! package, so the command, the wire types and the JSON members keep that name.
//!
//! `cdl publish` publishes a new version; `cdl variant rollback` makes a variant serve an older
//! version. Release notes are a rich-text document, the format that the Studio editor stores; the
//! tool writes it from Markdown (`--file`) or takes it as JSON (`--json`).

use std::path::PathBuf;

use serde::Serialize;
use uuid::Uuid;

use cdl_api::content::packages::{self, Package, PackageDepot};
use cdl_core::{DepotRole, Result};

use crate::commands::creation::{confirm_delete, studio_url, timestamp};
use crate::context::Context;
use crate::notes;
use crate::output::{Human, bytes, or_dash};

/// How many hex digits of a SHA-256 a table shows; JSON output carries the whole hash.
const SHORT_HASH: usize = 12;

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// List the versions of a creation, newest first.
    List {
        /// The creation ID.
        creation: Uuid,
        /// Only the versions that this variant serves.
        #[arg(long)]
        variant: Option<Uuid>,
    },
    /// Show a version with its downloads and shared layers.
    Show {
        /// The version ID (see `cdl package list`).
        #[arg(value_name = "VERSION_ID")]
        package: Uuid,
    },
    /// List the stored files of a version.
    Files {
        /// The version ID (see `cdl package list`).
        #[arg(value_name = "VERSION_ID")]
        package: Uuid,
    },
    /// Replace or remove the release notes of a version.
    #[command(group(clap::ArgGroup::new("notes").required(true)))]
    Notes {
        /// The version ID (see `cdl package list`).
        #[arg(value_name = "VERSION_ID")]
        package: Uuid,
        /// A Markdown file, converted to the rich-text format of the Studio editor.
        #[arg(long, group = "notes", value_name = "FILE")]
        file: Option<PathBuf>,
        /// A rich-text JSON document (the Studio editor format).
        #[arg(long, group = "notes", value_name = "FILE")]
        json: Option<PathBuf>,
        /// Remove the notes.
        #[arg(long, group = "notes")]
        clear: bool,
    },
    /// Delete a version. A version that a variant serves or that people downloaded stays.
    Delete {
        /// The version ID (see `cdl package list`).
        #[arg(value_name = "VERSION_ID")]
        package: Uuid,
        /// Confirm the delete.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageView {
    #[serde(flatten)]
    package: Package,
    studio_url: Option<String>,
}

pub async fn run(command: Command, context: &Context) -> Result<()> {
    let api = context.api();
    match command {
        Command::List { creation, variant } => {
            let mut list = packages::list(api, creation).await?;
            if let Some(variant) = variant {
                list.retain(|package| package.used_in_variant_ids.contains(&variant));
            }
            list.sort_by_key(|package| std::cmp::Reverse(package.version));
            context.output.emit(&list, |list| Human::Table {
                headers: vec![
                    "ID",
                    "Version",
                    "Published",
                    "Downloads",
                    "Size",
                    "Downloaded",
                    "Served by",
                ],
                rows: list.iter().map(package_row).collect(),
            })
        }
        Command::Show { package } => {
            let package = packages::get(api, package).await?;
            let view =
                PackageView { studio_url: studio_url(context, package.creation_id), package };
            context.output.emit(&view, package_fields)
        }
        Command::Files { package } => {
            let items = packages::items(api, package).await?;
            context.output.emit(&items, |items| Human::Table {
                headers: vec!["Path", "Size", "SHA-256", "Shared with"],
                rows: items
                    .iter()
                    .map(|item| {
                        let hash = item
                            .sha256
                            .as_deref()
                            .map(|hash| hash.chars().take(SHORT_HASH).collect::<String>());
                        vec![
                            item.path.clone(),
                            bytes(item.size),
                            or_dash(hash),
                            joined(&item.shared_with),
                        ]
                    })
                    .collect(),
            })
        }
        Command::Notes { package, file, json, clear: _ } => {
            let document = match (file, json) {
                (Some(path), _) => Some(notes::from_markdown(&path).await?),
                (None, Some(path)) => Some(notes::from_json(&path).await?),
                (None, None) => None,
            };
            let removed = document.is_none();
            let notes = packages::set_notes(api, package, document).await?;
            context.output.emit(&notes, |_| {
                Human::Text(
                    if removed { "Removed the release notes." } else { "Saved the release notes." }
                        .to_owned(),
                )
            })
        }
        Command::Delete { package, yes } => {
            confirm_delete(yes, "version")?;
            packages::delete(api, package).await?;
            context.output.status("Deleted the version.");
            Ok(())
        }
    }
}

fn package_row(package: &Package) -> Vec<String> {
    let downloads = package.depots.iter().filter(|depot| depot.role == DepotRole::Download);
    vec![
        package.id.to_string(),
        package.version.to_string(),
        timestamp(package.created_at),
        downloads.count().to_string(),
        bytes(package.total_size),
        package.download_count.to_string(),
        joined(&package.used_in_variants),
    ]
}

fn package_fields(view: &PackageView) -> Human {
    let package = &view.package;
    let mut fields = vec![
        ("ID", package.id.to_string()),
        ("Creation", package.creation_id.to_string()),
        ("Version", package.version.to_string()),
        ("Published", timestamp(package.created_at)),
        ("Stored size", bytes(package.total_size)),
        ("Shared size", bytes(package.shared_size)),
        ("Downloaded", package.download_count.to_string()),
        ("Served by", joined(&package.used_in_variants)),
        ("Notes", if package.notes_document.is_some() { "yes" } else { "no" }.to_owned()),
    ];
    fields.extend(depot_fields(&package.depots));
    fields.push(("Studio", or_dash(view.studio_url.as_ref())));
    Human::Fields(fields)
}

/// One field per depot, in the server's order: a `Download` line names its tags, a `Shared layer`
/// line names the downloads it goes into.
pub(crate) fn depot_fields(depots: &[PackageDepot]) -> Vec<(&'static str, String)> {
    depots
        .iter()
        .map(|depot| {
            let (name, size, id) = (&depot.display_name, bytes(depot.size), depot.id);
            match depot.role {
                DepotRole::Download => {
                    ("Download", format!("{name}  {}  {size}  {id}", tags(depot)))
                }
                DepotRole::SharedLayer => {
                    let into: Vec<String> = depot
                        .attached_depot_ids
                        .iter()
                        .map(|download| download_label(depots, *download))
                        .collect();
                    ("Shared layer", format!("{name}  into {}  {size}  {id}", joined(&into)))
                }
                DepotRole::Unknown => ("Other", format!("{name}  unknown role  {size}  {id}")),
            }
        })
        .collect()
}

/// `Windows x64`, or `any platform` for an untagged download.
fn tags(depot: &PackageDepot) -> String {
    let tags = [depot.platform.as_deref(), depot.architecture.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    if tags.is_empty() { "any platform".to_owned() } else { tags }
}

/// `Game [Windows x64]`, so downloads that share a name differ; the id when the version lacks it.
fn download_label(depots: &[PackageDepot], id: Uuid) -> String {
    let Some(download) = depots.iter().find(|depot| depot.id == id) else {
        return id.to_string();
    };
    match download.platform {
        Some(_) => format!("{} [{}]", download.display_name, tags(download)),
        None => download.display_name.clone(),
    }
}

fn joined(names: &[String]) -> String {
    if names.is_empty() { "-".to_owned() } else { names.join(", ") }
}

#[cfg(test)]
mod tests {
    use cdl_api::content::packages::PackageDepot;
    use cdl_core::DepotRole;
    use uuid::Uuid;

    use super::depot_fields;

    fn depot(id: u128, platform: Option<&str>, role: DepotRole, attached: &[u128]) -> PackageDepot {
        PackageDepot {
            id: Uuid::from_u128(id),
            display_name: if role == DepotRole::SharedLayer { "Assets" } else { "Game" }.to_owned(),
            platform: platform.map(str::to_owned),
            architecture: platform.filter(|name| *name != "Mac").map(|_| "X64".to_owned()),
            size: 1024,
            shared_size: 0,
            role,
            attached_depot_ids: attached.iter().copied().map(Uuid::from_u128).collect(),
        }
    }

    #[test]
    fn shows_a_layer_on_its_own_line_with_the_downloads_it_goes_into() {
        let depots = [
            depot(1, Some("Windows"), DepotRole::Download, &[3]),
            depot(2, Some("Mac"), DepotRole::Download, &[]),
            depot(3, None, DepotRole::SharedLayer, &[1, 9]),
        ];
        let fields = depot_fields(&depots);
        let keys: Vec<&str> = fields.iter().map(|(key, _)| *key).collect();
        assert_eq!(keys, ["Download", "Download", "Shared layer"]);
        assert!(fields[0].1.starts_with("Game  Windows X64  1.0 KiB"), "{}", fields[0].1);
        // A download outside the version keeps its id, so the line never hides a target.
        let into = format!("Assets  into Game [Windows X64], {}  1.0 KiB", Uuid::from_u128(9));
        assert!(fields[2].1.starts_with(&into), "{}", fields[2].1);
    }
}
