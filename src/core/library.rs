use crate::core::model::LibraryDisc;
use crate::core::paths;
use crate::core::util::{now_unix, same_path};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Default, Serialize, Deserialize)]
struct LibraryFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    discs: Vec<LibraryDisc>,
}

#[derive(Default)]
pub struct Library {
    pub discs: Vec<LibraryDisc>,
}

impl Library {
    pub fn load() -> Self {
        let path = paths::library_file();
        let Ok(bytes) = std::fs::read(&path) else {
            return Self::default();
        };
        let parsed: LibraryFile = serde_json::from_slice(&bytes).unwrap_or_default();
        Self {
            discs: parsed.discs,
        }
    }

    pub fn save(&self) -> Result<()> {
        paths::ensure_dirs()?;
        let file = LibraryFile {
            version: 1,
            discs: self.discs.clone(),
        };
        let json = serde_json::to_vec_pretty(&file)?;
        let path = paths::library_file();
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        if path.exists() {
            let _ = std::fs::remove_file(&path);
        }
        std::fs::rename(&tmp, &path)
            .with_context(|| format!("saving library to {}", path.display()))
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.discs.iter().any(|d| same_path(&d.path, path))
    }

    pub fn add(&mut self, path: &Path) -> bool {
        if self.contains(path) {
            return false;
        }
        self.discs.push(LibraryDisc::new(path.to_path_buf()));
        self.discs.sort_by(|a, b| {
            a.file_name()
                .to_ascii_lowercase()
                .cmp(&b.file_name().to_ascii_lowercase())
        });
        true
    }

    pub fn remove(&mut self, path: &Path) -> bool {
        let before = self.discs.len();
        self.discs.retain(|d| !same_path(&d.path, path));
        self.discs.len() != before
    }

    pub fn mark_mounted(&mut self, source: &Path) {
        for d in &mut self.discs {
            if same_path(&d.path, source) {
                d.last_mounted = Some(now_unix());
                d.mount_count = d.mount_count.saturating_add(1);
            }
        }
    }
}
