//! Figure out what kind of disc image we were handed and how to get its
//! 2048-byte ISO sectors.

use crate::core::cue::{self, CueSheet};
use crate::core::iso;
use crate::core::model::{ImageFormat, ResolvedImage, SectorLayout};
use anyhow::{Context, Result, bail};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const SCAN_CHUNK: usize = 16 * 1024 * 1024;
const MAX_NEEDLE: usize = 5;

#[derive(Debug)]
pub struct Probe {
    pub layout: SectorLayout,
    pub start: u64,
    pub sectors: u64,
    pub meta: Option<crate::core::model::IsoMeta>,
}

fn ext_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn sibling(path: &Path, ext: &str) -> Option<PathBuf> {
    let candidate = path.with_extension(ext);
    if candidate.exists() {
        return Some(candidate);
    }
    let parent = path.parent()?;
    let stem = path.file_stem()?.to_string_lossy().to_ascii_lowercase();
    let want_ext = ext.to_ascii_lowercase();
    for e in std::fs::read_dir(parent).ok()?.flatten() {
        let p = e.path();
        if p.file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase() == stem)
            .unwrap_or(false)
            && ext_lower(&p) == want_ext
        {
            return Some(p);
        }
    }
    None
}

fn find_cue_for_data_file(data: &Path) -> Option<PathBuf> {
    if let Some(p) = sibling(data, "cue") {
        return Some(p);
    }
    let parent = data.parent()?;
    let data_name = data.file_name()?.to_string_lossy().to_ascii_lowercase();
    for e in std::fs::read_dir(parent).ok()?.flatten() {
        let p = e.path();
        if ext_lower(&p) != "cue" {
            continue;
        }
        if let Ok(sheet) = cue::parse(&p)
            && sheet.tracks.iter().any(|track| {
                track
                    .file
                    .file_name()
                    .map(|name| name.to_string_lossy().eq_ignore_ascii_case(&data_name))
                    .unwrap_or(false)
            })
        {
            return Some(p);
        }
    }
    None
}

fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn looks_like_sync(head: &[u8]) -> Option<SectorLayout> {
    if head.len() < 16 {
        return None;
    }
    let sync = [
        0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00,
    ];
    if head[..12] == sync {
        return match head[15] {
            1 => Some(SectorLayout::Mode1Raw),
            2 => Some(SectorLayout::Mode2Raw),
            _ => None,
        };
    }
    None
}

fn fast_path(path: &Path) -> Result<Option<Probe>> {
    let len = file_len(path);
    if len < 17 * 2048 {
        return Ok(None);
    }
    let mut file = File::open(path)?;
    let mut head = [0u8; 2448];
    let n = file.read(&mut head)?;
    let head = &head[..n];

    let candidates: Vec<SectorLayout> = if let Some(layout) = looks_like_sync(head) {
        vec![layout]
    } else {
        vec![SectorLayout::Iso2048]
    };

    for layout in candidates {
        if let Some(meta) = iso::parse_at(&mut file, layout, 0)? {
            let available = len / layout.sector_size() as u64;
            let sectors = if meta.volume_space_sectors > 0 {
                meta.volume_space_sectors.min(available)
            } else {
                available
            };
            return Ok(Some(Probe {
                layout,
                start: 0,
                sectors,
                meta: Some(meta),
            }));
        }
        if iso::is_udf_at(&mut file, layout, 0) {
            return Ok(Some(Probe {
                layout,
                start: 0,
                sectors: len / layout.sector_size() as u64,
                meta: Some(iso::udf_meta(len / layout.sector_size() as u64)),
            }));
        }
    }
    Ok(None)
}

/// Search for an ISO/UDF filesystem at any plausible sector alignment. This is
/// what lets Tray open raw dumps (MDF, NRG, CCD, headerless BIN) that other
/// mounters reject.
pub fn probe(path: &Path) -> Result<Option<Probe>> {
    if let Some(hit) = fast_path(path)? {
        return Ok(Some(hit));
    }

    let len = file_len(path);
    if len < 17 * 2048 {
        return Ok(None);
    }
    let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;

    let mut offset = 0u64;
    let mut carry: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; SCAN_CHUNK];
    while offset < len {
        file.seek(SeekFrom::Start(offset))?;
        let want = SCAN_CHUNK.min((len - offset) as usize);
        let n = file.read(&mut buf[..want])?;
        if n == 0 {
            break;
        }
        let mut data = Vec::with_capacity(carry.len() + n);
        data.extend_from_slice(&carry);
        data.extend_from_slice(&buf[..n]);
        let base = offset - carry.len() as u64;

        for needle in [&b"CD001"[..], &b"BEA01"[..]] {
            for idx in memchr::memmem::find_iter(&data, needle) {
                let abs = base + idx as u64;
                for layout in SectorLayout::ALL {
                    let ss = layout.sector_size() as u64;
                    let user = layout.user_offset() as u64;
                    if needle == b"CD001" {
                        // type byte + CD001
                        let Some(start) = abs.checked_sub(1 + user + 16 * ss) else {
                            continue;
                        };
                        let Some(end) = start.checked_add(17 * ss) else {
                            continue;
                        };
                        if end > len {
                            continue;
                        }
                        if let Some(meta) = iso::parse_at(&mut file, layout, start)? {
                            let available = (len - start) / ss;
                            if meta.volume_space_sectors > available.saturating_add(32) {
                                continue;
                            }
                            let sectors = if meta.volume_space_sectors > 0 {
                                meta.volume_space_sectors.min(available)
                            } else {
                                available
                            };
                            return Ok(Some(Probe {
                                layout,
                                start,
                                sectors,
                                meta: Some(meta),
                            }));
                        }
                    } else {
                        // UDF volume recognition sequence begins at sector 16.
                        let Some(start) = abs.checked_sub(user + 16 * ss) else {
                            continue;
                        };
                        let Some(end) = start.checked_add(17 * ss) else {
                            continue;
                        };
                        if end > len {
                            continue;
                        }
                        let Some(sector_start) = start
                            .checked_add(16 * ss)
                            .and_then(|value| value.checked_add(user))
                        else {
                            continue;
                        };
                        let mut sector = [0u8; 2048];
                        file.seek(SeekFrom::Start(sector_start))?;
                        if file.read_exact(&mut sector).is_ok()
                            && (&sector[..5] == b"BEA01" || &sector[1..6] == b"BEA01")
                        {
                            let sectors = (len - start) / ss;
                            return Ok(Some(Probe {
                                layout,
                                start,
                                sectors,
                                meta: Some(iso::udf_meta(sectors)),
                            }));
                        }
                    }
                }
            }
        }

        carry = data[data.len().saturating_sub(MAX_NEEDLE - 1)..].to_vec();
        offset += n as u64;
        if n < want {
            break;
        }
    }
    Ok(None)
}

fn resolve_cue(selected: &Path, sheet: &CueSheet) -> Result<ResolvedImage> {
    let mut first_data: Option<ResolvedImage> = None;
    let tracks = u32::try_from(sheet.tracks.len()).context("cue sheet has too many tracks")?;

    for (idx, track) in sheet.tracks.iter().enumerate() {
        let Some(layout) = track.mode.layout() else {
            continue;
        };
        let ss = layout.sector_size() as u64;
        let Some(start_sector) = track.index01 else {
            continue;
        };
        let Some(start) = start_sector.checked_mul(ss) else {
            continue;
        };
        let len = file_len(&track.file);
        if len <= start {
            continue;
        }
        let end = sheet
            .track_end_sector(idx)
            .and_then(|sector| sector.checked_mul(ss))
            .unwrap_or(len)
            .min(len);
        if end <= start {
            continue;
        }
        let available = (end - start) / ss;
        let mut file = File::open(&track.file)?;
        let meta = iso::parse_at(&mut file, layout, start)?
            .or_else(|| iso::is_udf_at(&mut file, layout, start).then(|| iso::udf_meta(available)));

        let sectors = if let Some(m) = &meta {
            if m.is_udf || m.volume_space_sectors == 0 {
                available
            } else if m.volume_space_sectors > available.saturating_add(32) {
                continue;
            } else {
                m.volume_space_sectors.min(available)
            }
        } else {
            available
        };

        let image = ResolvedImage {
            selected: selected.to_path_buf(),
            data_file: track.file.clone(),
            format: ImageFormat::BinCue,
            layout,
            start_byte: start,
            sectors,
            track_count: tracks,
            source_bytes: len,
            meta,
        };
        if image.meta.is_some() {
            return Ok(image);
        }
        if first_data.is_none() {
            first_data = Some(image);
        }
    }

    if let Some(img) = first_data {
        return Ok(img);
    }
    bail!("this cue sheet describes an audio CD; there is no filesystem to mount")
}

/// Resolve any supported image into a data track + ISO sector layout.
pub fn resolve(path: &Path) -> Result<ResolvedImage> {
    let path =
        std::path::absolute(path).with_context(|| format!("resolving path {}", path.display()))?;
    if !path.exists() {
        bail!("file not found: {}", path.display());
    }
    let ext = ext_lower(&path);

    if ext == "cue" {
        let sheet = cue::parse(&path)?;
        return resolve_cue(&path, &sheet);
    }

    if ext == "mds" {
        let mdf = sibling(&path, "mdf")
            .ok_or_else(|| anyhow::anyhow!("no .mdf file found next to {}", path.display()))?;
        return finish_probe(&path, &mdf, ImageFormat::MdfMds);
    }
    if ext == "mdf" {
        return finish_probe(&path, &path, ImageFormat::MdfMds);
    }
    if ext == "ccd" {
        let img = sibling(&path, "img")
            .ok_or_else(|| anyhow::anyhow!("no .img file found next to {}", path.display()))?;
        return finish_probe(&path, &img, ImageFormat::CloneCd);
    }
    if ext == "nrg" {
        return finish_probe(&path, &path, ImageFormat::Nrg);
    }
    if ext == "iso" {
        // A true .iso is usually quick; probe handles offset/raw surprises too.
        return finish_probe(&path, &path, ImageFormat::Iso);
    }
    if ext == "bin" || ext == "img" {
        if let Some(cue_path) = find_cue_for_data_file(&path)
            && let Ok(sheet) = cue::parse(&cue_path)
            && let Ok(image) = resolve_cue(&cue_path, &sheet)
            && crate::core::paths::same_path(&image.data_file, &path)
        {
            return Ok(image);
        }
        let format = if ext == "img" {
            ImageFormat::Img
        } else {
            ImageFormat::Raw
        };
        return finish_probe(&path, &path, format);
    }

    // Unknown extension: try content anyway.
    finish_probe(&path, &path, ImageFormat::Raw)
}

fn finish_probe(selected: &Path, data_file: &Path, format: ImageFormat) -> Result<ResolvedImage> {
    let hit = probe(data_file)?.with_context(|| {
        format!(
            "no ISO 9660 or UDF filesystem found in {}",
            data_file.display()
        )
    })?;
    Ok(ResolvedImage {
        selected: selected.to_path_buf(),
        data_file: data_file.to_path_buf(),
        format,
        layout: hit.layout,
        start_byte: hit.start,
        sectors: hit.sectors,
        track_count: 1,
        source_bytes: file_len(data_file),
        meta: hit.meta,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
    }

    #[test]
    fn resolves_demo_cue() {
        let image = resolve(&fixture("Demo Disc.cue")).unwrap();

        assert_eq!(image.format, ImageFormat::BinCue);
        assert_eq!(image.layout, SectorLayout::Mode1Raw);
        assert_eq!(image.sectors, 28);
        assert_eq!(image.volume_label(), "DEMO_DISC");
        let meta = image.meta.unwrap();
        assert_eq!(meta.root_dirs, ["DATA", "MEDIA"]);
        assert_eq!(meta.root_files, ["README.TXT", "LICENSE.TXT", "DEMO.DAT"]);
        assert_eq!(meta.root_entry_count, 5);
    }

    #[test]
    fn resolves_demo_iso_without_conversion() {
        let image = resolve(&fixture("Demo Disc.iso")).unwrap();

        assert_eq!(image.format, ImageFormat::Iso);
        assert_eq!(image.layout, SectorLayout::Iso2048);
        assert_eq!(image.sectors, 28);
        assert!(!image.needs_conversion());
        assert_eq!(image.volume_label(), "DEMO_DISC");
    }

    #[test]
    fn probes_raw_bin_without_cue() {
        let dir = tempdir().unwrap();
        let bin = dir.path().join("raw.bin");
        std::fs::copy(fixture("Demo Disc.bin"), &bin).unwrap();

        let image = resolve(&bin).unwrap();

        assert_eq!(image.format, ImageFormat::Raw);
        assert_eq!(image.layout, SectorLayout::Mode1Raw);
        assert_eq!(image.sectors, 28);
        assert_eq!(image.volume_label(), "DEMO_DISC");
    }
}
