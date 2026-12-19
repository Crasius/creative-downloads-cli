//! What happens to a creation: daily download statistics and the processing progress.
//!
//! The progress read is the one-shot form of the realtime feed that the Studio uses. It reports
//! the current state of every variant on each call, so polling it is safe.

use cdl_core::{ApiClient, Result, Service};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use super::packages::{DepotSize, PackageVersion};

/// The window the backend serves: it clamps a request to 1 to 90 days and defaults to 60.
pub const MAX_STATS_DAYS: u16 = 90;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyStats {
    #[serde(default)]
    pub days: Vec<DailyStat>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub last_download_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyStat {
    /// The UTC day as `YYYY-MM-DD`.
    pub date: String,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub traffic_bytes: u64,
}

/// The processing state of a creation and each of its variants.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreationProgress {
    pub creation_id: Uuid,
    /// `Idle`, `Uploading`, `Processing`, `GeneratingSnapshot`, `Ready` or `Failed`.
    pub overall_phase: String,
    #[serde(default)]
    pub variants: Vec<VariantProgress>,
    #[serde(with = "time::serde::rfc3339")]
    pub computed_at: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantProgress {
    pub variant_id: Uuid,
    #[serde(default)]
    pub variant_name: Option<String>,
    /// `None`, `Collecting`, `HandingOff`, `HandedOff` or `Failed`.
    #[serde(default)]
    pub plan_state: String,
    #[serde(default)]
    pub expected_file_count: u32,
    #[serde(default)]
    pub blob_ready_count: u32,
    /// 0 to 100 while bytes still arrive.
    #[serde(default)]
    pub upload_percent: Option<u8>,
    #[serde(default)]
    pub snapshot_status: Option<SnapshotProgress>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub is_password_protected: bool,
    #[serde(default)]
    pub package: Option<PackageVersion>,
    #[serde(default)]
    pub download_count: u64,
    #[serde(default)]
    pub depots: Vec<DepotSize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotProgress {
    pub status: String,
    #[serde(default)]
    pub failed_depot_ids: Vec<Uuid>,
    #[serde(default)]
    pub error_message: Option<String>,
}

pub async fn daily_stats(api: &ApiClient, creation: Uuid, days: Option<u16>) -> Result<DailyStats> {
    let id = creation.to_string();
    api.get(Service::Content, &["creations", &id, "stats", "daily"])
        .query_opt("days", days.map(|days| days.to_string()))
        .send_json()
        .await
}

pub async fn progress(api: &ApiClient, creation: Uuid) -> Result<CreationProgress> {
    let id = creation.to_string();
    api.get(Service::Content, &["creations", &id, "progress"]).send_json().await
}
