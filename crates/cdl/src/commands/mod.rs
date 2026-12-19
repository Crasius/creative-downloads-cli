//! One module per command group. Each exposes a clap `Command` enum (or `Args`) and `run`.

pub mod access;
#[cfg(test)]
mod access_tests;
pub mod auth;
pub mod community;
pub mod completion;
pub mod config;
pub mod creation;
pub mod markdown;
pub mod media;
#[cfg(test)]
mod media_tests;
pub mod package;
pub mod post;
pub mod publish;
pub mod publisher;
pub mod token;
pub mod variant;
