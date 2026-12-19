//! The role of a depot. The read commands (`cdl-api`) and the publish flow (`cdl-publish`) both
//! need it, so it lives here.
//!
//! The server writes the tokens camelCase (`"sharedLayer"`) and reads any case. The tool writes
//! the member name (`"SharedLayer"`), as it writes the platform tags.

use serde::{Deserialize, Deserializer, Serialize};

/// What a depot is: a download a visitor gets, or a shared layer the server merges into downloads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize)]
pub enum DepotRole {
    /// The server reads a missing role as a download.
    #[default]
    Download,
    SharedLayer,
    /// A member this tool does not know yet. It comes only from the server; the publish flow
    /// never declares it.
    Unknown,
}

impl<'de> Deserialize<'de> for DepotRole {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let token = String::deserialize(deserializer)?;
        Ok(match token.to_ascii_lowercase().as_str() {
            "download" => Self::Download,
            "sharedlayer" => Self::SharedLayer,
            _ => Self::Unknown,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::DepotRole;

    #[test]
    fn reads_the_role_in_any_case_and_writes_the_member_name() {
        let role =
            |token: &str| serde_json::from_str::<DepotRole>(&format!("\"{token}\"")).unwrap();
        assert_eq!(role("sharedLayer"), DepotRole::SharedLayer);
        assert_eq!(role("SHAREDLAYER"), DepotRole::SharedLayer);
        assert_eq!(role("download"), DepotRole::Download);
        assert_eq!(role("mirror"), DepotRole::Unknown);
        assert_eq!(serde_json::to_string(&DepotRole::SharedLayer).unwrap(), "\"SharedLayer\"");
    }
}
