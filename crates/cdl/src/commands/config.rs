//! `cdl config`: connection profiles. A profile names the gateway, the identity provider and the
//! OAuth client; `production` and `local` are built in, others (for example a review
//! environment) are added with `cdl config set`.

use serde::Serialize;
use url::Url;

use cdl_core::config::{
    ConfigFile, DEFAULT_CLIENT_ID, DEFAULT_PROFILE, Profile, builtin_profiles, check_transport,
};
use cdl_core::{CliError, Result};

use crate::context::Context;
use crate::output::{Human, or_dash};

#[derive(Debug, clap::Subcommand)]
#[expect(clippy::large_enum_variant, reason = "parsed once per process")]
pub enum Command {
    /// List all profiles.
    List,
    /// Show the active profile, or the named one.
    Show {
        /// The profile name.
        name: Option<String>,
    },
    /// Add or change a profile.
    Set {
        /// The profile name.
        name: String,
        /// The gateway address, for example `https://api.creative-downloads.com`.
        #[arg(long)]
        api_url: Url,
        /// The issuer of the identity provider, for example `https://auth.creative-downloads.com/realms/CreativeDownloads`.
        #[arg(long)]
        issuer: Url,
        /// The OAuth client ID.
        #[arg(long, default_value = DEFAULT_CLIENT_ID)]
        client_id: String,
        /// The web app address, for links in the output.
        #[arg(long)]
        web_url: Option<Url>,
    },
    /// Make a profile the default.
    Use {
        /// The profile name.
        name: String,
    },
    /// Remove a profile that `cdl config set` added.
    Remove {
        /// The profile name.
        name: String,
    },
}

#[derive(Debug, Serialize)]
struct ProfileView<'a> {
    name: &'a str,
    default: bool,
    builtin: bool,
    #[serde(flatten)]
    profile: &'a Profile,
}

pub fn run(command: Command, context: &Context) -> Result<()> {
    let config_path = context.paths.config_file();
    let mut file = context.config.clone();
    let default_name = file.default_profile.clone().unwrap_or_else(|| DEFAULT_PROFILE.to_owned());
    match command {
        Command::List => list(context, &file, &default_name),
        Command::Show { name } => show(context, &file, &default_name, name),
        Command::Set { name, api_url, issuer, client_id, web_url } => {
            check_transport("API", &api_url)?;
            check_transport("issuer", &issuer)?;
            let profile = Profile { api_url, issuer, client_id, web_url };
            file.profiles.insert(name.clone(), profile.clone());
            file.save(&config_path)?;
            let view = ProfileView {
                name: &name,
                default: name == default_name,
                builtin: false,
                profile: &profile,
            };
            context.output.emit(&view, |view| {
                Human::Text(format!(
                    "Saved the profile '{}' in {}.",
                    view.name,
                    config_path.display()
                ))
            })
        }
        Command::Use { name } => {
            if !file.all_profiles().contains_key(&name) {
                return Err(unknown(&name));
            }
            file.default_profile = Some(name.clone());
            file.save(&config_path)?;
            let change = ProfileChange { profile: &name, default: true, removed: false };
            context.output.emit(&change, |change| {
                Human::Text(format!("'{}' is now the default profile.", change.profile))
            })
        }
        Command::Remove { name } => {
            if file.profiles.remove(&name).is_none() {
                return Err(CliError::Input(format!(
                    "'{name}' is not a profile that 'cdl config set' added"
                )));
            }
            if file.default_profile.as_deref() == Some(name.as_str()) {
                file.default_profile = None;
            }
            file.save(&config_path)?;
            let change = ProfileChange { profile: &name, default: false, removed: true };
            context.output.emit(&change, |change| {
                Human::Text(format!("Removed the profile '{}'.", change.profile))
            })
        }
    }
}

/// The result of `config use` and `config remove`.
#[derive(Debug, Serialize)]
struct ProfileChange<'a> {
    profile: &'a str,
    default: bool,
    removed: bool,
}

fn list(context: &Context, file: &ConfigFile, default_name: &str) -> Result<()> {
    let builtin = builtin_profiles();
    let profiles = file.all_profiles();
    let views: Vec<ProfileView<'_>> = profiles
        .iter()
        .map(|(name, profile)| ProfileView {
            name,
            default: *name == default_name,
            builtin: builtin.get(name) == Some(profile),
            profile,
        })
        .collect();
    context.output.emit(&views, |views| Human::Table {
        headers: vec!["", "Profile", "API", "Issuer"],
        rows: views
            .iter()
            .map(|view| {
                vec![
                    if view.default { "*".to_owned() } else { String::new() },
                    view.name.to_owned(),
                    view.profile.api_url.to_string(),
                    view.profile.issuer.to_string(),
                ]
            })
            .collect(),
    })
}

fn show(
    context: &Context,
    file: &ConfigFile,
    default_name: &str,
    name: Option<String>,
) -> Result<()> {
    let builtin = builtin_profiles();
    let profiles = file.all_profiles();
    let name = name.unwrap_or_else(|| context.profile.name.clone());
    let profile = if name == context.profile.name {
        &context.profile.profile
    } else {
        profiles.get(&name).ok_or_else(|| unknown(&name))?
    };
    let view = ProfileView {
        name: &name,
        default: name == default_name,
        builtin: builtin.get(&name) == Some(profile),
        profile,
    };
    context.output.emit(&view, |view| {
        Human::Fields(vec![
            ("Profile", view.name.to_owned()),
            ("API", view.profile.api_url.to_string()),
            ("Issuer", view.profile.issuer.to_string()),
            ("Client ID", view.profile.client_id.clone()),
            ("Web", or_dash(view.profile.web_url.as_ref())),
        ])
    })
}

fn unknown(name: &str) -> CliError {
    CliError::Input(format!("the profile '{name}' does not exist; see 'cdl config list'"))
}
