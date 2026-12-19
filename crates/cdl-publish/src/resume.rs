//! The record that lets a later run continue an interrupted publish.
//!
//! After the open of the draft the tool writes the plan id and a fingerprint of the draft to
//! `<config dir>/publish/<creation>-<variant>.json`. A run that ends without a result (a killed CI
//! job, a network that stays down past every retry) leaves the record behind. The next run of the
//! same command finds it, builds the same draft (same fingerprint) and continues the plan: the ids
//! of the rows and files derive from the plan id, the server keeps a sealed row, a commit of a
//! stored file changes nothing, and a chunk that the server holds needs no byte. A finished,
//! failed or canceled plan removes its record.

use std::path::{Path, PathBuf};

use cdl_core::Result;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// An open plan this machine has not finished yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedPlan {
    pub plan_id: Uuid,
    pub api_url: String,
    pub fingerprint: String,
    pub chunk_size: u64,
}

/// Where the record of one creation and variant lives.
#[derive(Debug, Clone)]
pub struct PlanRecord {
    path: PathBuf,
}

impl PlanRecord {
    pub fn new(state_dir: &Path, creation_id: Uuid, variant_id: Uuid) -> Self {
        Self { path: state_dir.join(format!("{creation_id}-{variant_id}.json")) }
    }

    /// The saved plan, or `None` when there is none or it cannot be read (a broken record, also
    /// one of an older version of this tool, only costs the continuation, never the publish).
    pub async fn load(&self) -> Option<SavedPlan> {
        let bytes = tokio::fs::read(&self.path).await.ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Writes the record through a temporary file, so a crash never leaves half a record.
    pub async fn save(&self, plan: &SavedPlan) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let temporary = self.path.with_extension("json.tmp");
        tokio::fs::write(&temporary, serde_json::to_vec_pretty(plan)?).await?;
        tokio::fs::rename(&temporary, &self.path).await?;
        Ok(())
    }

    pub async fn remove(&self) -> Result<()> {
        match tokio::fs::remove_file(&self.path).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn saves_loads_and_removes_a_plan() {
        let folder = tempfile::tempdir().unwrap();
        let record = PlanRecord::new(folder.path(), Uuid::from_u128(1), Uuid::from_u128(2));
        assert_eq!(record.load().await, None);
        let plan = SavedPlan {
            plan_id: Uuid::from_u128(3),
            api_url: "https://api.example.test/".to_owned(),
            fingerprint: "ab".to_owned(),
            chunk_size: 4,
        };
        record.save(&plan).await.unwrap();
        assert_eq!(record.load().await, Some(plan));
        record.remove().await.unwrap();
        record.remove().await.unwrap();
        assert_eq!(record.load().await, None);
    }
}
