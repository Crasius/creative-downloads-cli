//! Typed calls of the Creative Downloads gateway API: the Content service (creations, variants,
//! access, packages) and the Creator service (publisher, communities, posts). The wire types
//! mirror the backend records: camelCase JSON, enums as their member names.

pub mod content;
pub mod creator;
