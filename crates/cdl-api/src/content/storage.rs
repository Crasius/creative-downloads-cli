//! The storage that the creations of the account use, against the limit of its plan.

use cdl_core::{ApiClient, Result, Service};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageUsage {
    pub bytes_used: u64,
    /// `None` when the plan has no limit.
    #[serde(default)]
    pub bytes_limit: Option<u64>,
    #[serde(default)]
    pub plan_name: String,
}

pub async fn usage(api: &ApiClient) -> Result<StorageUsage> {
    api.get(Service::Content, &["storage", "usage"]).send_json().await
}
