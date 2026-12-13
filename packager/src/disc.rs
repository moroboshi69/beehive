//! Reading CD images (CHD) for disc packs: the table of contents and the tracks' contents.
//!
//! The table of contents is worked out exactly as Genesis Plus GX does when it opens a
//! CHD (core/cd_hw/cdd.c, `cdd_load`), so a disc pack presents the same disc to the game.

use anyhow::{anyhow, bail, Context, Result};
use chd::Chd;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

/// One CD frame in a CHD: 2352 bytes of sector data, then 96 bytes of subcode.
const CHD_FRAME: u64 = 2448;
/// CHD pads every track to a multiple of this many frames.
const CHD_TRACK_PADDING: u64 = 4;
/// Sample frames (left + right) in one CD audio sector.
pub const FRAMES_PER_SECTOR: u64 = 588;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    /// A data track: `sector_size` 2048 (user data only) or 2352 (raw); `mode` 1 or 2.
    Data { sector_size: u32, mode: u8 },
    Audio,
}

#[derive(Debug, Clone)]
pub struct CdTrack {
    /// CD track number, from 1.
    pub number: u8,
    pub kind: TrackKind,
    /// First sector (LBA) of the track.
    pub start: u64,
    /// One past the last sector.
    pub end: u64,
    /// The CHD frame holding the track's sector `start`.
    pub(crate) first_frame: u64,
    /// Pregap sectors stored in the image just before `start` (a CHD pregap whose type
    /// starts with V); other pregaps are silence the image leaves out.
    pub stored_pregap: u64,
    /// Postgap sectors after `end`, never stored.
    pub postgap: u64,
}

impl CdTrack {
    pub fn sectors(&self) -> u64 {
        self.end - self.start
    }
}

#[derive(Debug, Clone)]
pub struct DiscToc {
    pub tracks: Vec<CdTrack>,
    /// Lead-out LBA.
    pub end: u64,
}

impl DiscToc {
    /// Track 1, when it holds data; MSU-MD discs are often audio only.
    pub fn data_track(&self) -> Option<&CdTrack> {
        self.tracks.first().filter(|t| t.kind != TrackKind::Audio)
    }

    /// Every data track, wherever it is on the disc.
    pub fn data_tracks(&self) -> impl Iterator<Item = &CdTrack> {
        self.tracks.iter().filter(|t| t.kind != TrackKind::Audio)
    }

    /// Fails unless only track 1 may hold data, as on Mega Drive and Sega CD discs.
    pub fn check_data_only_first(&self) -> Result<()> {
        if let Some(t) = self.tracks.iter().skip(1).find(|t| t.kind != TrackKind::Audio) {
            bail!("track {} holds data; on this disc only the first track may", t.number);
        }
        Ok(())
    }

    pub fn audio_tracks(&self) -> impl Iterator<Item = &CdTrack> {
        self.tracks.iter().filter(|t| t.kind == TrackKind::Audio)
    }
}

pub fn open_chd(path: &Path) -> Result<Chd<BufReader<File>>> {
    let file = File::open(path).with_context(|| format!("can't open {}", path.display()))?;
    Chd::open(BufReader::new(file), None).map_err(|e| anyhow!("{} isn't a readable CHD file: {e}", path.display()))
}

/// Reads the table of contents of a CD image CHD.
pub fn read_toc(chd: &mut Chd<BufReader<File>>) -> Result<DiscToc> {
    let hunk = chd.header().hunk_size() as u64;
    if hunk == 0 || hunk % CHD_FRAME != 0 {
        bail!("this CHD isn't a CD image (hunk size {hunk})");
    }
    let metadata: Vec<chd::metadata::Metadata> =
        chd.metadata_refs().try_into().map_err(|e| anyhow!("can't read the CHD's track list: {e}"))?;
    let cht2 = make_tag(b"CHT2");
    let chtr = make_tag(b"CHTR");
    let mut lines: Vec<(u32, String)> = metadata
        .iter()
        .filter(|m| m.metatag == cht2)
        .map(|m| (m.index, text(&m.value)))
        .collect();
    if lines.is_empty() {
        lines = metadata.iter().filter(|m| m.metatag == chtr).map(|m| (m.index, text(&m.value))).collect();
    }
    if lines.is_empty() {
        bail!("this CHD has no CD track list, so it isn't a CD image");
    }
    lines.sort_by_key(|(index, _)| *index);

    let mut tracks: Vec<CdTrack> = Vec::new();
    let mut toc_end = 0u64; // GPGX's cdd.toc.end
    let mut sectors = 0u64; // CHD frames used by the tracks so far
    for (_, line) in &lines {
        let field = |name: &str| -> Option<&str> {
            line.split_whitespace().find_map(|kv| kv.strip_prefix(name).and_then(|v| v.strip_prefix(':')))
        };
        let number: u64 = field("TRACK").and_then(|v| v.parse().ok()).ok_or_else(|| anyhow!("bad track entry {line:?}"))?;
        let kind = field("TYPE").unwrap_or("");
        let frames: u64 = field("FRAMES").and_then(|v| v.parse().ok()).ok_or_else(|| anyhow!("bad track entry {line:?}"))?;
        let mut pregap: u64 = field("PREGAP").and_then(|v| v.parse().ok()).unwrap_or(0);
        let pgtype = field("PGTYPE").unwrap_or("");
        let postgap: u64 = field("POSTGAP").and_then(|v| v.parse().ok()).unwrap_or(0);
        if number != tracks.len() as u64 + 1 || number > 99 {
            bail!("CHD track {number} is out of order");
        }

        let kind = match kind {
            "MODE1_RAW" => TrackKind::Data { sector_size: 2352, mode: 1 },
            "MODE1" => TrackKind::Data { sector_size: 2048, mode: 1 },
            "MODE2_RAW" => TrackKind::Data { sector_size: 2352, mode: 2 },
            "AUDIO" => TrackKind::Audio,
            other => bail!("track {number} has an unsupported type ({other})"),
        };
        let start = if tracks.is_empty() { 0 } else { toc_end + pregap };
        // A pregap is only in the image when its type starts with V; then it's skipped.
        if !pgtype.starts_with('V') {
            pregap = 0;
        }
        if frames < pregap {
            bail!("track {number} is shorter than its pregap");
        }
        let end = start + frames - pregap;
        tracks.push(CdTrack {
            number: number as u8,
            kind,
            start,
            end,
            first_frame: sectors + pregap,
            stored_pregap: pregap,
            postgap,
        });
        toc_end = end + postgap;
        sectors += frames.div_ceil(CHD_TRACK_PADDING) * CHD_TRACK_PADDING;
    }
    if toc_end > 99 * 60 * 75 {
        bail!("the disc is longer than 99 minutes");
    }
    Ok(DiscToc { tracks, end: toc_end })
}

fn make_tag(b: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*b)
}

fn text(value: &[u8]) -> String {
    String::from_utf8_lossy(value).trim_end_matches('\0').to_string()
}

/// Reads CD frames from a CHD one hunk at a time.
pub struct FrameReader<'a> {
    chd: &'a mut Chd<BufReader<File>>,
    hunk: Vec<u8>,
    hunk_num: Option<u32>,
    compressed: Vec<u8>,
}

impl<'a> FrameReader<'a> {
    pub fn new(chd: &'a mut Chd<BufReader<File>>) -> Self {
        let hunk = chd.get_hunksized_buffer();
        FrameReader { chd, hunk, hunk_num: None, compressed: Vec::new() }
    }

    /// The 2352 bytes of sector data in CHD frame `frame`.
    pub fn sector(&mut self, frame: u64) -> Result<&[u8]> {
        let hunk_size = self.hunk.len() as u64;
        let pos = frame * CHD_FRAME;
        let num = (pos / hunk_size) as u32;
        if self.hunk_num != Some(num) {
            self.chd
                .hunk(num)
                .and_then(|mut h| h.read_hunk_in(&mut self.compressed, &mut self.hunk))
                .map_err(|e| anyhow!("can't read CHD hunk {num}: {e}"))?;
            self.hunk_num = Some(num);
        }
        let at = (pos % hunk_size) as usize;
        Ok(&self.hunk[at..at + 2352])
    }
}

/// Calls `out` with each raw (2352-byte) sector from `from` to the track's end; `from`
/// may reach back into the track's stored pregap.
pub fn read_raw_sectors(
    chd: &mut Chd<BufReader<File>>,
    track: &CdTrack,
    from: u64,
    mut out: impl FnMut(u64, &[u8]) -> Result<()>,
) -> Result<()> {
    if from + track.stored_pregap < track.start {
        bail!("track {} has no stored sectors before {}", track.number, track.start - track.stored_pregap);
    }
    let mut reader = FrameReader::new(chd);
    for lba in from..track.end {
        let frame = track.first_frame + lba - track.start;
        out(lba, reader.sector(frame)?)?;
    }
    Ok(())
}

/// Calls `out` with each sector of the data track, `sector_size` bytes each.
pub fn read_data_track(
    chd: &mut Chd<BufReader<File>>,
    track: &CdTrack,
    mut out: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let TrackKind::Data { sector_size, .. } = track.kind else { bail!("track {} isn't data", track.number) };
    let mut reader = FrameReader::new(chd);
    for lba in track.start..track.end {
        let sector = reader.sector(track.first_frame + lba - track.start)?;
        out(&sector[..sector_size as usize])?;
    }
    Ok(())
}

/// An audio track's samples, interleaved signed 16-bit (L, R, ...). CHD stores CD audio
/// big-endian; these are native values.
pub fn read_audio_track(chd: &mut Chd<BufReader<File>>, track: &CdTrack) -> Result<Vec<i16>> {
    if track.kind != TrackKind::Audio {
        bail!("track {} isn't audio", track.number);
    }
    let mut samples = Vec::with_capacity((track.sectors() * FRAMES_PER_SECTOR * 2) as usize);
    let mut reader = FrameReader::new(chd);
    for lba in track.start..track.end {
        let sector = reader.sector(track.first_frame + lba - track.start)?;
        samples.extend(sector.chunks_exact(2).map(|b| i16::from_be_bytes([b[0], b[1]])));
    }
    Ok(samples)
}
