use crate::core::model::MountRecord;
use crate::core::paths;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
struct MountFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    mounts: Vec<MountRecord>,
}

#[derive(Default)]
pub struct MountStore {
    pub mounts: Vec<MountRecord>,
}

impl MountStore {
    pub fn load() -> Self {
        let Ok(bytes) = std::fs::read(paths::mounts_file()) else {
            return Self::default();
        };
        let parsed: MountFile = serde_json::from_slice(&bytes).unwrap_or_default();
        Self {
            mounts: parsed.mounts,
        }
    }

    pub fn save(&self) -> Result<()> {
        paths::ensure_dirs()?;
        let file = MountFile {
            version: 1,
            mounts: self.mounts.clone(),
        };
        let json = serde_json::to_vec_pretty(&file)?;
        let path = paths::mounts_file();
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        if path.exists() {
            let _ = std::fs::remove_file(&path);
        }
        std::fs::rename(&tmp, &path)
            .with_context(|| format!("saving mount records to {}", path.display()))
    }

    pub fn upsert(&mut self, record: MountRecord) {
        self.mounts
            .retain(|m| !m.drive.eq_ignore_ascii_case(&record.drive));
        self.mounts.push(record);
    }

    pub fn remove_drive(&mut self, drive: &str) -> Option<MountRecord> {
        let idx = self
            .mounts
            .iter()
            .position(|m| m.drive.eq_ignore_ascii_case(drive))?;
        Some(self.mounts.remove(idx))
    }

    pub fn find_drive(&self, drive: &str) -> Option<&MountRecord> {
        self.mounts
            .iter()
            .find(|m| m.drive.eq_ignore_ascii_case(drive))
    }

    pub fn find_source(&self, source: &std::path::Path) -> Option<&MountRecord> {
        self.mounts
            .iter()
            .find(|m| crate::core::util::same_path(&m.source, source))
    }
}
