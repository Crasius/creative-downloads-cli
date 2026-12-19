//! The Content service: creations, variants, access and packages.
//!
//! Each submodule holds the wire records of one topic and the calls that read or write them. The
//! calls are free functions over a borrowed [`cdl_core::ApiClient`], so a command composes them
//! without a stateful wrapper. The records mirror the backend: camelCase JSON, enums with an
//! `Unknown` fallback, optional fields defaulted, unknown fields ignored. They also derive
//! `Serialize`, because `--output json` prints them as they came.
//!
//! - [`creations`]: create, list, read, rename, delete; pages and shared files.
//! - [`page_draft`]: the private draft of a page, the changes that its publish makes, the publish.
//! - [`variants`]: the variants (branches) of a creation, their access levels and the package
//!   each one serves.
//! - [`access`]: download access levels, membership sources and required tiers.
//! - [`membership`]: the linked membership providers of the creator, read from the Creator service.
//! - [`packages`]: published packages (releases), their files and notes.
//! - [`images`]: header, cover and thumbnail images with a local check before the upload.
//! - [`media`]: inline media (post images, galleries, covers, profile pictures) and its upload.
//! - [`activity`]: daily download statistics and the processing progress of a creation.
//! - [`storage`]: the storage use of the account against its plan.

pub mod access;
pub mod activity;
pub mod creations;
pub mod images;
pub mod media;
pub mod membership;
pub mod packages;
pub mod page_draft;
pub mod storage;
pub mod variants;

#[cfg(test)]
mod test_client;
