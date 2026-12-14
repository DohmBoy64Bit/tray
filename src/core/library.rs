use crate::core::format::now_unix;
use crate::core::model::LibraryDisc;
use crate::core::paths;
use crate::core::paths::same_path;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Deserialize)]
struct LibraryFile {
    #[serde(default)]
    discs: Vec<LibraryDisc>,
}

#[derive(Serialize)]
struct LibraryFileRef<'a> {
    version: u32,
    discs: &'a [LibraryDisc],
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
        let parsed: LibraryFile = match serde_json::from_slice(&bytes) {
            Ok(parsed) => parsed,
            Err(_) => {
                let _ = std::fs::rename(&path, path.with_extension("json.corrupt"));
                return Self::default();
            }
        };
        Self {
            discs: parsed.discs,
        }
    }

    pub fn save(&self) -> Result<()> {
        paths::ensure_dirs()?;
        let file = LibraryFileRef {
            version: 1,
            discs: &self.discs,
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
