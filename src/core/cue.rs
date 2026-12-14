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

#[derive(Debug)]
pub struct CueTrack {
    pub mode: TrackMode,
    pub file: PathBuf,
    pub file_index: usize,
    pub index00: Option<u64>,
    pub index01: Option<u64>,
}

#[derive(Debug)]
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
            if let Some(start) = next.index00.or(next.index01)
                && Some(start) > track.index01
            {
                return Some(start);
            }
        }
        None
    }
}

fn split_tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for c in line.chars() {
        match c {
            '"' => in_quotes = !in_quotes,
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
    if parts.next().is_some() || sec >= 60 || f >= 75 {
        return None;
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn parses_backslash_paths_literally() {
        let dir = tempdir().unwrap();
        let sub = dir.path().join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("disc.bin"), b"").unwrap();
        let cue_path = dir.path().join("disc.cue");
        fs::write(
            &cue_path,
            "FILE \"sub\\disc.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n",
        )
        .unwrap();

        let sheet = parse(&cue_path).unwrap();

        assert_eq!(sheet.tracks.len(), 1);
        assert_eq!(sheet.tracks[0].mode, TrackMode::Mode1_2352);
        assert_eq!(sheet.tracks[0].file, sub.join("disc.bin"));
        assert_eq!(sheet.tracks[0].index01, Some(0));
    }

    #[test]
    fn parses_minutes_seconds_and_frames() {
        assert_eq!(parse_msf("00:00:00"), Some(0));
        assert_eq!(parse_msf("01:02:03"), Some(60 * 75 + 2 * 75 + 3));
        assert_eq!(parse_msf("00:60:00"), None);
        assert_eq!(parse_msf("00:00:75"), None);
        assert_eq!(parse_msf("00:00:00:00"), None);
    }

    #[test]
    fn finds_end_of_data_track_before_audio() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("disc.bin"), b"").unwrap();
        let cue_path = dir.path().join("disc.cue");
        fs::write(
            &cue_path,
            "FILE \"disc.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    INDEX 00 00:08:00\n    INDEX 01 00:10:00\n",
        )
        .unwrap();

        let sheet = parse(&cue_path).unwrap();

        assert_eq!(sheet.tracks.len(), 2);
        assert_eq!(sheet.track_end_sector(0), Some(8 * 75));
        assert_eq!(sheet.track_end_sector(1), None);
    }

    #[test]
    fn rejects_cue_without_tracks() {
        let dir = tempdir().unwrap();
        let cue_path = dir.path().join("empty.cue");
        fs::write(&cue_path, "REM nothing\n").unwrap();

        assert!(parse(&cue_path).is_err());
    }

    #[test]
    fn tokenizes_quoted_file_names() {
        assert_eq!(
            split_tokens("FILE \"my disc.bin\" BINARY"),
            vec!["FILE", "my disc.bin", "BINARY"]
        );
    }
}
