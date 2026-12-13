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
    /// Which console the pack is for. Absent means SNES (packs from before this field).
    #[serde(default, skip_serializing_if = "System::is_snes")]
    pub system: System,
    /// The cartridge ROM. Absent only in Sega CD packs, where the disc is the game.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rom: Option<RomEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<DataEntry>,
    /// The CD of a disc pack (MSU-MD, Sega CD), SPEC.md §9 and §10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc: Option<DiscEntry>,
    #[serde(default)]
    pub tracks: Vec<TrackEntry>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum System {
    /// Super Nintendo with MSU-1.
    #[default]
    Snes,
    /// Sega Mega Drive with MSU-MD (a cartridge playing CD audio through the Mega-CD).
    Megadrive,
    /// Sega CD / Mega-CD: a disc game, no cartridge.
    Megacd,
}

impl System {
    pub fn is_snes(&self) -> bool {
        *self == System::Snes
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscEntry {
    /// The data track, when the disc starts with one. MSU-MD discs are often
    /// audio only, and then track 1 is audio and there is no data entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<DiscData>,
    /// Every track on the disc, in order.
    pub toc: Vec<TocEntry>,
    /// Lead-out LBA.
    pub end: u64,
}

/// The data track's sectors, back to back.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscData {
    pub path: String,
    /// How the entry stores the sectors; absent means raw (§9 packs).
    #[serde(default = "DataCodec::raw", skip_serializing_if = "DataCodec::is_raw")]
    pub codec: DataCodec,
    /// 2048 (user data only) or 2352 (raw sectors).
    pub sector_size: u32,
    /// 1 or 2.
    pub mode: u8,
    pub sectors: u64,
    pub sha1: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TocTrackType {
    Data,
    Audio,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TocEntry {
    pub number: u8,
    #[serde(rename = "type")]
    pub kind: TocTrackType,
    /// First sector (LBA).
    pub start: u64,
    /// One past the last sector.
    pub end: u64,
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

impl DataCodec {
    fn raw() -> Self {
        DataCodec::Raw
    }
    fn is_raw(&self) -> bool {
        *self == DataCodec::Raw
    }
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
        self.validate_disc()?;
        for path in self.entry_paths() {
            if path.contains("..") || path.starts_with('/') || path.contains('\\') {
                bail!("invalid entry path {path:?}");
            }
        }
        Ok(())
    }

    /// SPEC.md §9's rules for disc packs.
    fn validate_disc(&self) -> anyhow::Result<()> {
        use anyhow::bail;
        match (self.system, &self.rom) {
            (System::Megacd, Some(_)) => bail!("a Sega CD pack has no cartridge ROM"),
            (System::Snes | System::Megadrive, None) => bail!("the pack has no ROM"),
            _ => {}
        }
        let Some(disc) = &self.disc else {
            if self.system != System::Snes {
                bail!("a Mega Drive or Sega CD pack must have a disc");
            }
            return Ok(());
        };
        if self.system == System::Snes {
            bail!("SNES packs have no disc");
        }
        if self.system == System::Megacd && disc.data.is_none() {
            bail!("a Sega CD disc must start with a data track");
        }
        if self.data.is_some() {
            bail!("a disc pack has no MSU-1 data file");
        }
        if let Some(d) = &disc.data {
            if !matches!(d.sector_size, 2048 | 2352) || !matches!(d.mode, 1 | 2) || (d.mode == 2 && d.sector_size != 2352)
            {
                bail!("unsupported data track format ({} byte sectors, mode {})", d.sector_size, d.mode);
            }
        }
        let mut prev_end = 0;
        for (i, t) in disc.toc.iter().enumerate() {
            if t.number as usize != i + 1 || t.number > 99 {
                bail!("disc track {} is out of order", t.number);
            }
            let want = if i == 0 && disc.data.is_some() { TocTrackType::Data } else { TocTrackType::Audio };
            if t.kind != want {
                bail!("disc track {} must be {:?}", t.number, want);
            }
            if t.start < prev_end || t.end < t.start {
                bail!("disc track {} overlaps the one before or ends before it starts", t.number);
            }
            prev_end = t.end;
        }
        let Some(first) = disc.toc.first() else { bail!("the disc has no tracks") };
        if first.start != 0 {
            bail!("the disc's first track must start at sector 0");
        }
        if let Some(d) = &disc.data {
            if first.end - first.start != d.sectors {
                bail!("the data track's sectors don't match the table of contents");
            }
        }
        if disc.end < prev_end || disc.end > 99 * 60 * 75 {
            bail!("the disc's lead-out is wrong");
        }
        let audio = &disc.toc[usize::from(disc.data.is_some())..];
        for t in &self.tracks {
            let Some(cd) = audio.iter().find(|a| u16::from(a.number) == t.number) else {
                bail!("track {} isn't an audio track on the disc", t.number);
            };
            if t.samples != (cd.end - cd.start) * crate::disc::FRAMES_PER_SECTOR || t.loop_start != 0 {
                bail!("track {}'s length doesn't match the table of contents", t.number);
            }
        }
        if self.tracks.len() != audio.len() {
            bail!("every audio track on the disc needs an entry in tracks");
        }
        Ok(())
    }

    /// Every payload path the manifest refers to.
    pub fn entry_paths(&self) -> impl Iterator<Item = &str> {
        self.rom.iter().map(|r| r.path.as_str())
            .chain(self.data.iter().map(|d| d.path.as_str()))
            .chain(self.disc.iter().filter_map(|d| d.data.as_ref()).map(|d| d.path.as_str()))
            .chain(self.tracks.iter().map(|t| t.path.as_str()))
    }
}
