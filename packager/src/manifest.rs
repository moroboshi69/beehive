//! `manifest.json`: the table of contents of a `.hive` file (see SPEC.md §3).

use serde::{Deserialize, Serialize};

/// Value of the `format` field that identifies a Beehive pack.
pub const FORMAT_ID: &str = "beehive";
/// Manifest version this build writes and understands.
pub const FORMAT_VERSION: u32 = 1;
/// Name of the manifest entry. It must be the first entry in the zip.
pub const MANIFEST_PATH: &str = "manifest.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    pub rom: RomEntry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<DataEntry>,
    #[serde(default)]
    pub tracks: Vec<TrackEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RomEntry {
    pub path: String,
    pub sha1: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum DataCodec {
    Raw,
    ZstdSeekable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataEntry {
    pub path: String,
    pub codec: DataCodec,
    /// Uncompressed size in bytes.
    pub size: u64,
    /// SHA-1 of the original, uncompressed `.msu` file.
    pub sha1: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum AudioCodec {
    Pcm,
    Flac,
    Vorbis,
}

impl AudioCodec {
    pub fn extension(self) -> &'static str {
        match self {
            AudioCodec::Pcm => "pcm",
            AudioCodec::Flac => "flac",
            AudioCodec::Vorbis => "ogg",
        }
    }

    pub fn is_lossless(self) -> bool {
        !matches!(self, AudioCodec::Vorbis)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackEntry {
    /// MSU-1 track number (0–65535).
    pub number: u16,
    pub path: String,
    pub codec: AudioCodec,
    /// Length in sample frames (left + right = one frame) at 44100 Hz.
    pub samples: u64,
    /// Loop start in sample frames.
    #[serde(rename = "loop")]
    pub loop_start: u64,
    /// SHA-1 of the original audio as interleaved signed 16-bit little-endian
    /// samples (the `.pcm` file minus its 8-byte header).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_sha1: Option<String>,
}

impl Manifest {
    /// Checks the rules from SPEC.md that don't need the payloads.
    pub fn validate(&self) -> anyhow::Result<()> {
        use anyhow::bail;
        if self.format != FORMAT_ID {
            bail!("not a Beehive pack (format is {:?})", self.format);
        }
        if self.version != FORMAT_VERSION {
            bail!(
                "unsupported pack version {} (this build understands {})",
                self.version,
                FORMAT_VERSION
            );
        }
        let mut seen = std::collections::HashSet::new();
        for t in &self.tracks {
            if !seen.insert(t.number) {
                bail!("track {} is listed twice", t.number);
            }
            if t.samples > 0 && t.loop_start >= t.samples {
                bail!(
                    "track {}: loop point {} is not inside the track ({} frames)",
                    t.number,
                    t.loop_start,
                    t.samples
                );
            }
        }
        for path in self.entry_paths() {
            if path.contains("..") || path.starts_with('/') || path.contains('\\') {
                bail!("invalid entry path {path:?}");
            }
        }
        Ok(())
    }

    /// Every payload path the manifest refers to.
    pub fn entry_paths(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.rom.path.as_str())
            .chain(self.data.iter().map(|d| d.path.as_str()))
            .chain(self.tracks.iter().map(|t| t.path.as_str()))
    }
}
