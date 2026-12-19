//! Shared types of the Creative Downloads CLI: the error type with its exit codes, connection
//! profiles, credentials that never print themselves, the gateway HTTP client and the depot role.

pub mod config;
pub mod depot;
pub mod error;
pub mod http;
pub mod secret;

pub use depot::DepotRole;
pub use error::{ApiFailure, CliError, Result};
pub use http::{AccessTokenSource, ApiClient, ApiRequest, ApiResponse, Service};
pub use secret::Secret;
