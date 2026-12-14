//! Convert raw CD sector layouts into a plain 2048-byte-per-sector ISO that
//! Windows' native virtual-disk engine can attach.

use crate::core::format::now_unix;
use crate::core::model::{ResolvedImage, SectorLayout};
use crate::core::paths;
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

pub type ProgressFn<'a> = &'a mut dyn FnMut(u64, u64);

#[derive(Debug)]
pub struct ConvertResult {
    pub iso: PathBuf,
    pub converted: bool,
}

#[derive(Debug, Serialize)]
pub struct CacheEntry {
    pub source: PathBuf,
    pub selected: PathBuf,
    pub bytes: u64,
    pub layout: String,
    pub created_at: u64,
}

fn file_stamp(path: &Path) -> (u64, u64) {
    match std::fs::metadata(path) {
        Ok(metadata) => {
            let modified = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0);
            (metadata.len(), modified)
        }
        Err(_) => (0, 0),
    }
}

fn hash_path_key(parts: &[&str]) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for part in parts {
        part.hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

pub fn cache_key(image: &ResolvedImage) -> String {
    let (len, modified) = file_stamp(&image.data_file);
    let path = image.data_file.to_string_lossy().to_ascii_lowercase();
    let start = image.start_byte.to_string();
    let sectors = image.sectors.to_string();
    let layout = image.layout.label();
    let modified = modified.to_string();
    let len = len.to_string();
    hash_path_key(&[&path, &len, &modified, &start, &sectors, layout])
}

pub fn cached_path(image: &ResolvedImage) -> PathBuf {
    paths::cache_dir().join(format!("{}.iso", cache_key(image)))
}

fn sidecar(iso: &Path) -> PathBuf {
    iso.with_extension("json")
}

fn looks_like_real_iso(image: &ResolvedImage) -> bool {
    image.layout == SectorLayout::Iso2048
        && image.start_byte == 0
        && image
            .data_file
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("iso"))
            .unwrap_or(false)
        && image.data_file_size() >= image.iso_bytes()
}

/// Ensure there is a mountable .iso for `image`, converting into the cache if
/// needed. Conversion is atomic and cached.
pub fn ensure_iso(image: &ResolvedImage, progress: ProgressFn<'_>) -> Result<ConvertResult> {
    if image.sectors == 0 {
        bail!("image reports zero sectors");
    }
    if image.meta.is_none() {
        bail!("no ISO 9660 or UDF filesystem was found on this image");
    }
    let expected = image
        .sectors
        .checked_mul(2048)
        .context("image size overflows the supported range")?;

    if looks_like_real_iso(image) {
        return Ok(ConvertResult {
            iso: image.data_file.clone(),
            converted: false,
        });
    }

    // A 2048-byte data track inside another container can be hard-linked into
    // the cache (same volume) or copied without sector surgery.
    let out = cached_path(image);
    if let Ok(meta) = std::fs::metadata(&out)
        && meta.len() >= expected
    {
        return Ok(ConvertResult {
            iso: out,
            converted: false,
        });
    }

    paths::ensure_dirs()?;
    let part = out.with_extension(format!("{}.part", std::process::id()));
    let result = convert_to(image, &part, expected, progress);
    if let Err(e) = result {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    if out.exists() {
        let _ = std::fs::remove_file(&out);
    }
    std::fs::rename(&part, &out)
        .with_context(|| format!("finalizing cache file {}", out.display()))?;

    let entry = CacheEntry {
        source: image.data_file.clone(),
        selected: image.selected.clone(),
        bytes: expected,
        layout: image.layout.label().to_string(),
        created_at: now_unix(),
    };
    if let Ok(json) = serde_json::to_vec_pretty(&entry) {
        let _ = std::fs::write(sidecar(&out), json);
    }

    Ok(ConvertResult {
        iso: out,
        converted: true,
    })
}

fn convert_to(
    image: &ResolvedImage,
    out_path: &Path,
    expected: u64,
    progress: ProgressFn<'_>,
) -> Result<()> {
    let mut source = File::open(&image.data_file)
        .with_context(|| format!("opening {}", image.data_file.display()))?;
    source.seek(SeekFrom::Start(image.start_byte))?;

    let available = (image.data_file_size().saturating_sub(image.start_byte))
        / image.layout.sector_size() as u64;
    if available + 8 < image.sectors {
        bail!(
            "image is truncated: needs {} sectors, only {} are present",
            image.sectors,
            available
        );
    }

    let out = File::create(out_path).with_context(|| format!("creating {}", out_path.display()))?;
    out.set_len(expected)?;
    let mut writer = BufWriter::with_capacity(8 * 1024 * 1024, out);

    let ss = image.layout.sector_size();
    let user_off = image.layout.user_offset();
    let sectors_per_chunk = (8 * 1024 * 1024 / ss).max(1) as u64;
    let mut buf = vec![0u8; sectors_per_chunk as usize * ss];
    let total = image.sectors;
    let mut done = 0u64;
    let mut last_report = Instant::now();
    progress(0, total);

    while done < total {
        let n = sectors_per_chunk.min(total - done);
        let bytes = n as usize * ss;
        source
            .read_exact(&mut buf[..bytes])
            .with_context(|| format!("reading sector {done} of {}", image.data_file.display()))?;

        match image.layout {
            SectorLayout::Iso2048 => writer.write_all(&buf[..bytes])?,
            _ => {
                let mut outbuf = Vec::with_capacity(n as usize * 2048);
                for i in 0..n as usize {
                    let base = i * ss + user_off;
                    outbuf.extend_from_slice(&buf[base..base + 2048]);
                }
                writer.write_all(&outbuf)?;
            }
        }

        done += n;
        if last_report.elapsed() >= Duration::from_millis(40) || done == total {
            progress(done, total);
            last_report = Instant::now();
        }
    }

    writer.flush()?;
    let file = writer
        .into_inner()
        .map_err(|e| anyhow::anyhow!("flushing cache file: {}", e))?;
    file.sync_all().context("syncing cache file")?;
    Ok(())
}

pub fn cache_stats() -> (u64, u64) {
    let mut files = 0u64;
    let mut bytes = 0u64;
    if let Ok(entries) = std::fs::read_dir(paths::cache_dir()) {
        for e in entries.flatten() {
            let p = e.path();
            let ext = p
                .extension()
                .and_then(|x| x.to_str())
                .map(|x| x.to_ascii_lowercase());
            if matches!(ext.as_deref(), Some("iso") | Some("json") | Some("part")) {
                files += 1;
                bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    (files, bytes)
}

pub fn clear_cache() -> Result<(u64, u64)> {
    let mut files = 0u64;
    let mut bytes = 0u64;
    let dir = paths::cache_dir();
    if !dir.exists() {
        return Ok((0, 0));
    }
    for e in std::fs::read_dir(&dir)? {
        let e = e?;
        let p = e.path();
        if p.is_file() {
            let len = e.metadata().map(|m| m.len()).unwrap_or(0);
            if std::fs::remove_file(&p).is_ok() {
                files += 1;
                bytes += len;
            }
        }
    }
    Ok((files, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::detect;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
    }

    #[test]
    fn converts_demo_cue_byte_for_byte() {
        let image = detect::resolve(&fixture("Demo Disc.cue")).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("demo-out.iso");

        convert_to(&image, &out, image.iso_bytes(), &mut |_, _| {}).unwrap();

        let expected = std::fs::read(fixture("Demo Disc.iso")).unwrap();
        let actual = std::fs::read(&out).unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn rejects_truncated_source() {
        let mut image = detect::resolve(&fixture("Demo Disc.cue")).unwrap();
        image.sectors = 1000;
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("truncated.iso");

        let err = convert_to(&image, &out, image.iso_bytes(), &mut |_, _| {}).unwrap_err();

        assert!(err.to_string().contains("truncated"));
    }
}
