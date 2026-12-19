//! The command line surface: global options and the command groups.
//!
//! Each group lives in its own module under `commands/` with a `Command` enum and a `run`
//! function, so a new command touches one file.

use clap::{Parser, Subcommand};
use url::Url;

use crate::commands::{
    access, auth, community, completion, config, creation, media, package, post, publish,
    publisher, token, variant,
};
use crate::output::Format;

/// Manage creations, variants, versions and communities on Creative Downloads.
#[derive(Debug, Parser)]
#[command(name = "cdl", version, about, long_about = None, propagate_version = true)]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,

    #[command(subcommand)]
    pub command: Command,
}

/// Options that every command accepts.
#[derive(Debug, clap::Args)]
#[command(next_help_heading = "Global options")]
pub struct GlobalArgs {
    /// The connection profile (see `cdl config list`).
    #[arg(long, short = 'p', global = true, env = "CDL_PROFILE")]
    pub profile: Option<String>,

    /// Override the gateway address of the profile.
    #[arg(long, global = true, env = "CDL_API_URL", value_name = "URL")]
    pub api_url: Option<Url>,

    /// Override the issuer of the identity provider for the profile.
    #[arg(long, global = true, env = "CDL_ISSUER", value_name = "URL")]
    pub issuer: Option<Url>,

    /// Override the OAuth client ID of the profile.
    #[arg(long, global = true, env = "CDL_CLIENT_ID", value_name = "ID")]
    pub client_id: Option<String>,

    /// The result format on stdout.
    #[arg(long, short = 'o', global = true, env = "CDL_OUTPUT", value_enum, default_value_t = Format::Human)]
    pub output: Format,

    /// Hide status and progress lines on stderr.
    #[arg(long, short = 'q', global = true)]
    pub quiet: bool,

    /// Never ask a question or open a browser; fail instead. Set automatically when `CI` is set.
    #[arg(long, global = true, env = "CDL_NO_INPUT")]
    pub no_input: bool,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Sign in, sign out and show the signed-in account.
    #[command(subcommand)]
    Auth(auth::Command),

    /// Create, list and revoke personal access tokens for pipelines.
    #[command(subcommand)]
    Token(token::Command),

    /// Manage connection profiles.
    #[command(subcommand)]
    Config(config::Command),

    /// Show and edit your publisher profile.
    #[command(subcommand)]
    Publisher(publisher::Command),

    /// Create, list, change and delete creations.
    #[command(subcommand, visible_alias = "c")]
    Creation(creation::Command),

    /// Manage the variants (branches) of a creation.
    #[command(subcommand, visible_alias = "branch")]
    Variant(variant::Command),

    /// Control who can download a creation or a variant.
    #[command(subcommand)]
    Access(access::Command),

    /// List, inspect and delete the versions of a creation.
    #[command(subcommand, visible_alias = "release")]
    Package(package::Command),

    /// Upload a build and publish it as the new version of a variant.
    Publish(publish::Args),

    /// Manage your communities and the creations they show.
    #[command(subcommand)]
    Community(community::Command),

    /// Write, publish and manage community posts.
    #[command(subcommand)]
    Post(post::Command),

    /// Upload images and videos for posts, galleries, covers and profile pictures.
    #[command(subcommand)]
    Media(media::Command),

    /// Print a shell completion script.
    Completion(completion::Args),
}
