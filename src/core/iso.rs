//! ISO 9660 volume and root-directory reader.

use crate::core::model::{IsoMeta, SectorLayout};
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom};

pub(crate) fn read_user_sector(
    file: &mut File,
    layout: SectorLayout,
    start: u64,
    sector: u64,
) -> std::io::Result<[u8; 2048]> {
    let ss = layout.sector_size() as u64;
    let off = sector
        .checked_mul(ss)
        .and_then(|value| start.checked_add(value))
        .and_then(|value| value.checked_add(layout.user_offset() as u64))
        .ok_or_else(|| std::io::Error::new(ErrorKind::InvalidData, "ISO sector offset overflow"))?;
    file.seek(SeekFrom::Start(off))?;
    let mut buf = [0u8; 2048];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

fn le_u32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn le_u16(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}

fn decode_text(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

fn parse_dir_names(data: &[u8]) -> (Vec<String>, Vec<String>, u32) {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let mut count = 0u32;
    let mut off = 0usize;
    while off < data.len() {
        let len = data[off] as usize;
        if len == 0 {
            // Records never cross a sector; jump to the next one.
            let next = (off / 2048 + 1) * 2048;
            if next <= off {
                break;
            }
            off = next;
            continue;
        }
        if off + len > data.len() || len < 34 {
            break;
        }
        let rec = &data[off..off + len];
        let name_len = rec[32] as usize;
        if name_len > 0 && 33 + name_len <= rec.len() {
            let name_bytes = &rec[33..33 + name_len];
            if !(name_len == 1 && (name_bytes[0] == 0 || name_bytes[0] == 1)) {
                let raw = String::from_utf8_lossy(name_bytes).to_string();
                let name = raw
                    .split(';')
                    .next()
                    .unwrap_or(&raw)
                    .trim_end_matches('.')
                    .to_string();
                let is_dir = rec[25] & 0x02 != 0;
                count += 1;
                if is_dir {
                    if dirs.len() < 64 {
                        dirs.push(name);
                    }
                } else if files.len() < 64 {
                    files.push(name);
                }
            }
        }
        off += len;
    }
    (files, dirs, count)
}

/// Parse the primary volume descriptor at sector 16. Returns None if this is
/// not an ISO 9660 filesystem.
pub fn parse_at(
    file: &mut File,
    layout: SectorLayout,
    start: u64,
) -> std::io::Result<Option<IsoMeta>> {
    let pvd = match read_user_sector(file, layout, start, 16) {
        Ok(v) => v,
        Err(_) => return Ok(None),
    };
    if &pvd[1..6] != b"CD001" || pvd[0] != 1 {
        return Ok(None);
    }

    let mut meta = IsoMeta {
        volume_id: Some(decode_text(&pvd[40..72])),
        volume_space_sectors: le_u32(&pvd[80..84]) as u64,
        block_size: le_u16(&pvd[128..130]) as u32,
        ..Default::default()
    };
    if meta.block_size == 0 {
        meta.block_size = 2048;
    }

    let root = &pvd[156..190];
    let root_lba = le_u32(&root[2..6]) as u64;
    let root_len = le_u32(&root[10..14]) as u64;

    // Walk the descriptor sequence for boot records and a terminator.
    for sector in 16..32u64 {
        let d = match read_user_sector(file, layout, start, sector) {
            Ok(v) => v,
            Err(_) => break,
        };
        if &d[1..6] != b"CD001" {
            break;
        }
        match d[0] {
            0 => meta.bootable = true,
            255 => break,
            _ => {}
        }
    }

    let mut dir_data = Vec::with_capacity(root_len.min(8 * 1024 * 1024) as usize);
    let sectors = root_len.div_ceil(2048);
    for s in 0..sectors.min(2048) {
        let Some(sector) = root_lba.checked_add(s) else {
            break;
        };
        match read_user_sector(file, layout, start, sector) {
            Ok(v) => dir_data.extend_from_slice(&v),
            Err(_) => break,
        }
    }
    let (files, dirs, count) = parse_dir_names(&dir_data);
    meta.root_files = files;
    meta.root_dirs = dirs;
    meta.root_entry_count = count;
    Ok(Some(meta))
}

/// Check for a UDF volume recognition sequence at sector 16.
pub fn is_udf_at(file: &mut File, layout: SectorLayout, start: u64) -> bool {
    match read_user_sector(file, layout, start, 16) {
        Ok(s) => &s[..5] == b"BEA01" || &s[1..6] == b"BEA01",
        Err(_) => false,
    }
}

pub fn udf_meta(sectors: u64) -> IsoMeta {
    IsoMeta {
        is_udf: true,
        volume_space_sectors: sectors,
        block_size: 2048,
        volume_id: None,
        ..Default::default()
    }
}
