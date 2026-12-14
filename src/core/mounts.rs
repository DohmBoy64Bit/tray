use crate::core::model::MountRecord;
use crate::core::paths;
use crate::core::paths::same_path;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct MountFile {
    #[serde(default)]
    mounts: Vec<MountRecord>,
}

#[derive(Serialize)]
struct MountFileRef<'a> {
    version: u32,
    mounts: &'a [MountRecord],
}

#[derive(Default)]
pub struct MountStore {
    pub mounts: Vec<MountRecord>,
}

impl MountStore {
    pub fn load() -> Self {
        let path = paths::mounts_file();
        let Ok(bytes) = std::fs::read(&path) else {
            return Self::default();
        };
        let parsed: MountFile = match serde_json::from_slice(&bytes) {
            Ok(parsed) => parsed,
            Err(_) => {
                let _ = std::fs::rename(&path, path.with_extension("json.corrupt"));
                return Self::default();
            }
        };
        Self {
            mounts: parsed.mounts,
        }
    }

    pub fn save(&self) -> Result<()> {
        paths::ensure_dirs()?;
        let file = MountFileRef {
            version: 1,
            mounts: &self.mounts,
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
        self.mounts.iter().find(|m| same_path(&m.source, source))
    }
}
