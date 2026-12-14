use std::path::{Path, PathBuf};

/// Roaming application data: library and mount records.
pub fn app_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Tray")
}

/// Local application data: converted ISO cache.
pub fn local_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Tray")
}

pub fn cache_dir() -> PathBuf {
    local_dir().join("cache")
}

pub fn library_file() -> PathBuf {
    app_dir().join("library.json")
}

pub fn mounts_file() -> PathBuf {
    app_dir().join("mounts.json")
}

pub fn ensure_dirs() -> std::io::Result<()> {
    std::fs::create_dir_all(app_dir())?;
    std::fs::create_dir_all(cache_dir())?;
    Ok(())
}

/// Case-insensitive path comparison for persisted library and mount records.
pub fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_paths_case_insensitively() {
        assert!(same_path(
            Path::new(r"C:\Discs\Demo.cue"),
            Path::new(r"c:\discs\demo.CUE")
        ));
        assert!(!same_path(
            Path::new(r"C:\Discs\Demo.cue"),
            Path::new(r"C:\Discs\Other.cue")
        ));
    }
}
