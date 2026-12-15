//! `manifest.json`: the table of contents of a `.hive` file (see SPEC.md §3).

use serde::{Deserialize, Serialize};

/// Value of the `format` field that identifies a Beehive pack.
pub const FORMAT_ID: &str = "beehive";
/// Manifest version this build writes and understands.
pub const FORMAT_VERSION: u32 = 1;
/// Name of the manifest entry. It must be the first entry in the zip.
pub const MANIFEST_PATH: &str = "manifest.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// The cartridge ROM. Absent in Sega CD, PC Engine CD and Saturn packs, where the disc is the game.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rom: Option<RomEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<DataEntry>,
    /// The CD of a disc pack (MSU-MD, Sega CD, PC Engine CD), SPEC.md §9–§11.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc: Option<DiscEntry>,
    #[serde(default)]
    pub tracks: Vec<TrackEntry>,
    /// Pictures and facts about the game for frontends (SPEC.md §12). Cores ignore it.
    #[serde(default, skip_serializing_if = "Media::is_empty")]
    pub media: Media,
}

/// Pictures of the game (box art, title screen, in-game screenshot) and what is known
/// about where they came from. Every part is optional.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Media {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boxart: Option<MediaFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_screen: Option<MediaFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<MediaFile>,
    /// The game's name in the database the pictures came from (for libretro-thumbnails,
    /// its No-Intro or Redump name, such as "Sonic CD (USA)").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Region and other tags of that name ("USA", "Europe", "En,Fr,De", "Disc 1"...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Where the pictures came from, such as "libretro-thumbnails".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// When they were added (UTC, ISO 8601).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
}

/// One picture in the pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaFile {
    pub path: String,
    pub sha1: String,
    /// Where this picture came from: a URL, or "file" for one the user chose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// The kinds of picture a pack can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Boxart,
    TitleScreen,
    Screenshot,
}

impl MediaKind {
    pub const ALL: [MediaKind; 3] = [MediaKind::Boxart, MediaKind::TitleScreen, MediaKind::Screenshot];

    pub fn id(self) -> &'static str {
        match self {
            MediaKind::Boxart => "boxart",
            MediaKind::TitleScreen => "title_screen",
            MediaKind::Screenshot => "screenshot",
        }
    }
}

impl Media {
    pub fn is_empty(&self) -> bool {
        *self == Media::default()
    }

    pub fn get(&self, kind: MediaKind) -> Option<&MediaFile> {
        match kind {
            MediaKind::Boxart => self.boxart.as_ref(),
            MediaKind::TitleScreen => self.title_screen.as_ref(),
            MediaKind::Screenshot => self.screenshot.as_ref(),
        }
    }

    pub fn slot(&mut self, kind: MediaKind) -> &mut Option<MediaFile> {
        match kind {
            MediaKind::Boxart => &mut self.boxart,
            MediaKind::TitleScreen => &mut self.title_screen,
            MediaKind::Screenshot => &mut self.screenshot,
        }
    }

    pub fn files(&self) -> impl Iterator<Item = (MediaKind, &MediaFile)> {
        MediaKind::ALL.into_iter().filter_map(|k| self.get(k).map(|f| (k, f)))
    }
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
    /// PC Engine CD-ROM² / TurboGrafx-CD: a disc game, no cartridge (SPEC.md §11).
    Pcecd,
    /// Sony PlayStation: only ever made into a `.chd`, never a `.hive`.
    Psx,
    /// Sega Saturn: a disc game, no cartridge, laid out as a PC Engine CD (SPEC.md §13).
    Saturn,
    /// Sega Dreamcast (GD-ROM): only ever made into a `.chd`.
    Dreamcast,
}

impl System {
    pub fn is_snes(&self) -> bool {
        *self == System::Snes
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

/// The data track's sectors, back to back. On a PC Engine CD, every data track's sectors
/// (with each one's stored pregap) in disc order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// Data sectors that can't be rebuilt from their user data, stored whole (PC Engine
    /// CD packs with 2048-byte sectors only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exceptions: Option<Exceptions>,
}

/// Most exception sectors a pack may have (the core keeps them all in memory).
pub const MAX_EXCEPTIONS: usize = 4096;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Exceptions {
    /// Entry holding each listed sector's 2352 raw bytes, in order.
    pub path: String,
    /// Their LBAs, ascending.
    pub sectors: Vec<u64>,
    pub sha1: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TocTrackType {
    Data,
    Audio,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TocEntry {
    pub number: u8,
    #[serde(rename = "type")]
    pub kind: TocTrackType,
    /// First sector (LBA).
    pub start: u64,
    /// One past the last sector.
    pub end: u64,
    /// Sectors just before `start` whose contents are in the pack too (the start of the
    /// track's audio, or its data); the rest of the gap before `start` is generated.
    /// PC Engine CD packs only.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pregap: u64,
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

impl TocEntry {
    /// Sectors whose contents are in the pack: the stored pregap and the track.
    pub fn stored_sectors(&self) -> u64 {
        self.end - self.start + self.pregap
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
            bail!("unsupported pack version {} (this build understands {})", self.version, FORMAT_VERSION);
        }
        let mut seen = std::collections::HashSet::new();
        for t in &self.tracks {
            if !seen.insert(t.number) {
                bail!("track {} is listed twice", t.number);
            }
            if t.samples > 0 && t.loop_start >= t.samples {
                bail!("track {}: loop point {} is not inside the track ({} frames)", t.number, t.loop_start, t.samples);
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

    /// SPEC.md §9–§11's rules for disc packs.
    fn validate_disc(&self) -> anyhow::Result<()> {
        use anyhow::bail;
        let disc_only = matches!(self.system, System::Megacd | System::Pcecd | System::Saturn);
        // PC Engine CD and Saturn packs: data in any track, pregaps and exceptions stored
        let any_track = matches!(self.system, System::Pcecd | System::Saturn);
        match (disc_only, &self.rom) {
            (true, Some(_)) => bail!("a Sega CD, PC Engine CD or Saturn pack has no cartridge ROM"),
            (false, None) => bail!("the pack has no ROM"),
            _ => {}
        }
        let Some(disc) = &self.disc else {
            if self.system != System::Snes {
                bail!("a Mega Drive, Sega CD, PC Engine CD or Saturn pack must have a disc");
            }
            return Ok(());
        };
        if self.system == System::Snes {
            bail!("SNES packs have no disc");
        }
        if disc_only && disc.data.is_none() {
            bail!("a Sega CD, PC Engine CD or Saturn disc needs a data track");
        }
        if self.data.is_some() {
            bail!("a disc pack has no MSU-1 data file");
        }
        if let Some(d) = &disc.data {
            if !matches!(d.sector_size, 2048 | 2352)
                || !matches!(d.mode, 1 | 2)
                || (d.mode == 2 && d.sector_size != 2352)
            {
                bail!("unsupported data track format ({} byte sectors, mode {})", d.sector_size, d.mode);
            }
            if self.system == System::Pcecd && d.mode != 1 {
                bail!("PC Engine CD data tracks are Mode 1");
            }
            if let Some(x) = &d.exceptions {
                if !any_track || d.sector_size != 2048 {
                    bail!("only PC Engine CD and Saturn packs with 2048-byte data sectors list exception sectors");
                }
                if x.sectors.is_empty()
                    || x.sectors.len() > MAX_EXCEPTIONS
                    || x.sectors.windows(2).any(|w| w[0] >= w[1])
                {
                    bail!("the disc's exception sectors are out of order or too many");
                }
                for &lba in &x.sectors {
                    let inside = disc
                        .toc
                        .iter()
                        .any(|t| t.kind == TocTrackType::Data && lba + t.pregap >= t.start && lba < t.end);
                    if !inside {
                        bail!("exception sector {lba} isn't in a data track");
                    }
                }
            }
        }
        let pce = any_track;
        let mut prev_end = 0;
        for (i, t) in disc.toc.iter().enumerate() {
            if t.number as usize != i + 1 || t.number > 99 {
                bail!("disc track {} is out of order", t.number);
            }
            // Mega Drive and Sega CD discs may hold data in track 1 only; a PC Engine CD or Saturn
            // anywhere.
            if !pce {
                let want = if i == 0 && disc.data.is_some() { TocTrackType::Data } else { TocTrackType::Audio };
                if t.kind != want {
                    bail!("disc track {} must be {:?}", t.number, want);
                }
                if t.pregap != 0 {
                    bail!("disc track {}: only PC Engine CD and Saturn packs store pregaps", t.number);
                }
            }
            if t.start < prev_end || t.end < t.start || t.start - prev_end < t.pregap || (i == 0 && t.pregap != 0) {
                bail!("disc track {} overlaps the one before or ends before it starts", t.number);
            }
            prev_end = t.end;
        }
        let Some(first) = disc.toc.first() else { bail!("the disc has no tracks") };
        if first.start != 0 {
            bail!("the disc's first track must start at sector 0");
        }
        if let Some(d) = &disc.data {
            let sectors: u64 =
                disc.toc.iter().filter(|t| t.kind == TocTrackType::Data).map(TocEntry::stored_sectors).sum();
            if sectors == 0 || sectors != d.sectors {
                bail!("the data track's sectors don't match the table of contents");
            }
        } else if disc.toc.iter().any(|t| t.kind == TocTrackType::Data) {
            bail!("the disc has a data track but the pack has no data");
        }
        if disc.end < prev_end || disc.end > 99 * 60 * 75 {
            bail!("the disc's lead-out is wrong");
        }
        let audio: Vec<&TocEntry> = disc.toc.iter().filter(|t| t.kind == TocTrackType::Audio).collect();
        for t in &self.tracks {
            let Some(cd) = audio.iter().find(|a| u16::from(a.number) == t.number) else {
                bail!("track {} isn't an audio track on the disc", t.number);
            };
            if t.samples != cd.stored_sectors() * crate::disc::FRAMES_PER_SECTOR || t.loop_start != 0 {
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
        self.rom
            .iter()
            .map(|r| r.path.as_str())
            .chain(self.data.iter().map(|d| d.path.as_str()))
            .chain(self.disc.iter().filter_map(|d| d.data.as_ref()).map(|d| d.path.as_str()))
            .chain(
                self.disc
                    .iter()
                    .filter_map(|d| d.data.as_ref())
                    .filter_map(|d| d.exceptions.as_ref())
                    .map(|x| x.path.as_str()),
            )
            .chain(self.tracks.iter().map(|t| t.path.as_str()))
            .chain(self.media.files().map(|(_, f)| f.path.as_str()))
    }
}
