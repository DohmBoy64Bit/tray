use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// How 2048-byte ISO user data is packed into a sector in the container file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SectorLayout {
    /// Plain ISO/UDF sector: 2048 bytes of user data, no headers.
    Iso2048,
    /// CD-ROM Mode 1 raw sector: 12 sync + 4 header + 2048 data + 288 EDC/ECC.
    Mode1Raw,
    /// CD-ROM XA Mode 2 raw sector: 12 sync + 4 header + 8 subheader + 2048 data + 280.
    Mode2Raw,
    /// Mode 2 without the 16-byte sync/header: 8 subheader + 2048 data + 280.
    Mode2_2336,
    /// 2352-byte sector plus 96 bytes of subchannel data.
    Mode1_2448,
}

impl SectorLayout {
    pub const ALL: [SectorLayout; 5] = [
        SectorLayout::Iso2048,
        SectorLayout::Mode1Raw,
        SectorLayout::Mode2Raw,
        SectorLayout::Mode2_2336,
        SectorLayout::Mode1_2448,
    ];

    pub fn sector_size(self) -> usize {
        match self {
            SectorLayout::Iso2048 => 2048,
            SectorLayout::Mode1Raw | SectorLayout::Mode2Raw => 2352,
            SectorLayout::Mode2_2336 => 2336,
            SectorLayout::Mode1_2448 => 2448,
        }
    }

    /// Offset of the 2048-byte user data inside one sector.
    pub fn user_offset(self) -> usize {
        match self {
            SectorLayout::Iso2048 => 0,
            SectorLayout::Mode1Raw | SectorLayout::Mode1_2448 => 16,
            SectorLayout::Mode2Raw => 24,
            SectorLayout::Mode2_2336 => 8,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SectorLayout::Iso2048 => "2048",
            SectorLayout::Mode1Raw => "MODE1/2352",
            SectorLayout::Mode2Raw => "MODE2/2352",
            SectorLayout::Mode2_2336 => "MODE2/2336",
            SectorLayout::Mode1_2448 => "MODE1/2448",
        }
    }

    pub fn needs_conversion(self) -> bool {
        !matches!(self, SectorLayout::Iso2048)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageFormat {
    Iso,
    BinCue,
    Img,
    CloneCd,
    MdfMds,
    Nrg,
    Raw,
}

impl ImageFormat {
    pub fn label(self) -> &'static str {
        match self {
            ImageFormat::Iso => "ISO",
            ImageFormat::BinCue => "BIN/CUE",
            ImageFormat::Img => "IMG",
            ImageFormat::CloneCd => "CCD/IMG",
            ImageFormat::MdfMds => "MDF/MDS",
            ImageFormat::Nrg => "NRG",
            ImageFormat::Raw => "RAW",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct IsoMeta {
    pub volume_id: Option<String>,
    pub volume_space_sectors: u64,
    pub block_size: u32,
    pub is_udf: bool,
    pub bootable: bool,
    pub root_files: Vec<String>,
    pub root_dirs: Vec<String>,
    pub root_entry_count: u32,
}

impl IsoMeta {
    pub fn volume_label(&self) -> String {
        self.volume_id
            .clone()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "UNTITLED DISC".into())
    }
}

#[derive(Clone, Debug)]
pub struct ResolvedImage {
    /// The file the user picked (.cue, .iso, .mdf, ...).
    pub selected: PathBuf,
    /// The file that actually holds the sector data.
    pub data_file: PathBuf,
    pub format: ImageFormat,
    pub layout: SectorLayout,
    /// Byte offset where sector 0 of the disc's data track begins.
    pub start_byte: u64,
    pub sectors: u64,
    pub track_count: u32,
    pub source_bytes: u64,
    pub meta: Option<IsoMeta>,
}

impl ResolvedImage {
    pub fn title(&self) -> String {
        let p = if self.selected.extension().is_some() {
            &self.selected
        } else {
            &self.data_file
        };
        p.file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled disc".into())
    }

    /// "Disc 2" style tag when the filename carries one.
    pub fn disc_tag(&self) -> Option<String> {
        let t = self.title();
        for prefix in ["(Disc ", "(Disk ", "(CD ", "[Disc ", "[CD "] {
            if let Some(i) = t.find(prefix) {
                let rest = &t[i + prefix.len()..];
                if let Some(end) = rest.find(')') {
                    let n = rest[..end].trim();
                    if !n.is_empty() {
                        return Some(format!("DISC {n}"));
                    }
                }
            }
        }
        None
    }

    pub fn volume_label(&self) -> String {
        self.meta
            .as_ref()
            .map(|m| m.volume_label())
            .unwrap_or_else(|| self.title().to_uppercase())
    }

    pub fn iso_bytes(&self) -> u64 {
        self.sectors.saturating_mul(2048)
    }

    pub fn needs_conversion(&self) -> bool {
        self.layout.needs_conversion() || self.start_byte != 0
    }

    pub fn data_file_size(&self) -> u64 {
        std::fs::metadata(&self.data_file)
            .map(|m| m.len())
            .unwrap_or(self.source_bytes)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MountRecord {
    pub drive: String,
    pub iso: PathBuf,
    pub source: PathBuf,
    pub title: String,
    pub volume_label: String,
    pub mounted_at: u64,
    pub method: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LibraryDisc {
    pub path: PathBuf,
    pub added_at: u64,
    #[serde(default)]
    pub last_mounted: Option<u64>,
    #[serde(default)]
    pub mount_count: u32,
}

impl LibraryDisc {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            added_at: crate::core::util::now_unix(),
            last_mounted: None,
            mount_count: 0,
        }
    }

    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| self.path.to_string_lossy().to_string())
    }
}

pub fn is_image_extension(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("iso")
            | Some("cue")
            | Some("bin")
            | Some("img")
            | Some("mdf")
            | Some("mds")
            | Some("nrg")
            | Some("ccd")
    )
}

/// Preferred file to add to the library when scanning a folder.
pub fn is_primary_image(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("iso") | Some("cue") | Some("mdf") | Some("nrg") | Some("ccd")
    )
}
