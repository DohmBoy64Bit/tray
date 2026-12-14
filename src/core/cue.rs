//! Minimal, tolerant CUE-sheet reader.
//!
//! We only need the data track's file, sector layout, and INDEX 01 offset, but
//! we keep other tracks so we know where the data track ends.

use crate::core::model::SectorLayout;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackMode {
    Mode1_2352,
    Mode1_2048,
    Mode2_2352,
    Mode2_2336,
    Mode2_2048,
    Audio,
    Other(String),
}

impl TrackMode {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_uppercase().as_str() {
            "MODE1/2352" => Self::Mode1_2352,
            "MODE1/2048" => Self::Mode1_2048,
            "MODE2/2352" => Self::Mode2_2352,
            "MODE2/2336" => Self::Mode2_2336,
            "MODE2/2048" => Self::Mode2_2048,
            "AUDIO" => Self::Audio,
            other => Self::Other(other.to_string()),
        }
    }

    pub fn layout(&self) -> Option<SectorLayout> {
        match self {
            Self::Mode1_2048 | Self::Mode2_2048 => Some(SectorLayout::Iso2048),
            Self::Mode1_2352 => Some(SectorLayout::Mode1Raw),
            Self::Mode2_2352 => Some(SectorLayout::Mode2Raw),
            Self::Mode2_2336 => Some(SectorLayout::Mode2_2336),
            Self::Audio | Self::Other(_) => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct CueTrack {
    pub mode: TrackMode,
    pub file: PathBuf,
    pub file_index: usize,
    pub index00: Option<u64>,
    pub index01: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct CueSheet {
    pub tracks: Vec<CueTrack>,
}

impl CueSheet {
    /// End offset (in sectors) of `track` within its file.
    pub fn track_end_sector(&self, idx: usize) -> Option<u64> {
        let track = self.tracks.get(idx)?;
        for next in self.tracks.iter().skip(idx + 1) {
            if next.file_index != track.file_index {
                break;
            }
            if let Some(start) = next.index00.or(next.index01) {
                if Some(start) > track.index01 {
                    return Some(start);
                }
            }
        }
        None
    }
}

fn split_tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => in_quotes = !in_quotes,
            '\\' if in_quotes => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            }
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn parse_msf(s: &str) -> Option<u64> {
    let mut parts = s.split(':');
    let m: u64 = parts.next()?.trim().parse().ok()?;
    let sec: u64 = parts.next()?.trim().parse().ok()?;
    let f: u64 = parts.next()?.trim().parse().ok()?;
    Some(m * 60 * 75 + sec * 75 + f)
}

/// Resolve a FILE reference, tolerating case differences and missing extensions.
fn resolve_file(cue_dir: &Path, name: &str) -> PathBuf {
    let cleaned = name.replace('\\', "/");
    let candidate = cue_dir.join(&cleaned);
    if candidate.exists() {
        return candidate;
    }
    if candidate.extension().is_none() {
        for ext in ["bin", "img", "iso", "mdf"] {
            let p = candidate.with_extension(ext);
            if p.exists() {
                return p;
            }
        }
    }
    let target = candidate
        .file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase());
    if let (Some(target), Ok(entries)) = (target, std::fs::read_dir(cue_dir)) {
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().to_ascii_lowercase() == target {
                return e.path();
            }
        }
    }
    candidate
}

pub fn parse(path: &Path) -> Result<CueSheet> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("could not read cue sheet {}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    let cue_dir = path.parent().unwrap_or_else(|| Path::new("."));

    let mut files: Vec<PathBuf> = Vec::new();
    let mut tracks: Vec<CueTrack> = Vec::new();
    let mut current_file: Option<usize> = None;

    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        let tokens = split_tokens(line);
        if tokens.is_empty() {
            continue;
        }
        let cmd = tokens[0].to_ascii_uppercase();
        match cmd.as_str() {
            "REM" | "CATALOG" | "PERFORMER" | "TITLE" | "SONGWRITER" | "ISRC" | "FLAGS"
            | "PREGAP" | "POSTGAP" | "CDTEXTFILE" => {}
            "FILE" => {
                let name = tokens.get(1).map(String::as_str).unwrap_or_default();
                files.push(resolve_file(cue_dir, name));
                current_file = Some(files.len() - 1);
            }
            "TRACK" => {
                let mode = TrackMode::parse(tokens.get(2).map(String::as_str).unwrap_or(""));
                let file_index = current_file.unwrap_or(0);
                tracks.push(CueTrack {
                    mode,
                    file: files
                        .get(file_index)
                        .cloned()
                        .unwrap_or_else(|| path.to_path_buf()),
                    file_index,
                    index00: None,
                    index01: None,
                });
            }
            "INDEX" => {
                let Some(track) = tracks.last_mut() else {
                    continue;
                };
                let idx = tokens.get(1).map(String::as_str).unwrap_or("");
                let Some(sector) = tokens.get(2).and_then(|s| parse_msf(s)) else {
                    continue;
                };
                match idx {
                    "00" => track.index00 = Some(sector),
                    "01" => track.index01 = Some(sector),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    if tracks.is_empty() {
        bail!("cue sheet has no TRACK entries");
    }
    for t in &mut tracks {
        if t.index01.is_none() {
            t.index01 = t.index00.or(Some(0));
        }
    }
    Ok(CueSheet { tracks })
}
