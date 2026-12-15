//! Reading any CD-image CHD for the app's player and library: its track list (CHT2,
//! the older CHTR, or a Dreamcast GD-ROM's CHGD), its CD audio a piece at a time, and a
//! full check of every hunk against the CHD's own SHA-1.

use anyhow::{anyhow, bail, Context, Result};
use chd::Chd;
use sha1::{Digest, Sha1};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

const FRAME: u64 = 2448;
const SECTOR: usize = 2352;
const PADDING: u64 = 4;

/// One track of a CHD.
#[derive(Debug, Clone)]
pub struct ChdTrackInfo {
    pub number: u8,
    /// The CHD's type: `AUDIO`, `MODE1_RAW`, `MODE2_RAW`, `MODE1`...
    pub kind: String,
    /// The track's own sectors (without a stored pregap or GD-ROM padding).
    pub sectors: u64,
    /// Where its first own sector is, in frames from the start of the CHD.
    pub first_frame: u64,
    pub pregap: u64,
    pub postgap: u64,
}

impl ChdTrackInfo {
    pub fn is_audio(&self) -> bool {
        self.kind == "AUDIO"
    }

    pub fn seconds(&self) -> f64 {
        self.sectors as f64 / 75.0
    }
}

/// What a CHD holds.
#[derive(Debug, Clone)]
pub struct ChdDisc {
    pub tracks: Vec<ChdTrackInfo>,
    /// A Dreamcast GD-ROM (CHGD track list).
    pub gdrom: bool,
    /// A DVD image (a PSP game's): no tracks, 2048-byte units.
    pub dvd: bool,
    pub version: u32,
    /// The codecs, by name ("cdlz", "cdfl", ...).
    pub codecs: Vec<String>,
    pub logical_bytes: u64,
    pub hunk_bytes: u32,
    pub sha1: Option<String>,
    pub data_sha1: Option<String>,
}

pub fn open(path: &Path) -> Result<Chd<BufReader<File>>> {
    crate::disc::open_chd(path)
}

fn tag(b: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*b)
}

/// The track list and facts of a CD-image CHD, or the facts of a DVD image's (no tracks).
pub fn read_disc(path: &Path) -> Result<ChdDisc> {
    let mut chd = open(path)?;
    let header = chd.header().clone();
    let metadata: Vec<chd::metadata::Metadata> =
        chd.metadata_refs().try_into().map_err(|e| anyhow!("can't read the CHD's track list: {e}"))?;
    let codecs = header
        .codecs()
        .iter()
        .flatten()
        .filter(|c| **c != chd::header::CodecType::None)
        .map(|c| codec_name(*c))
        .collect();
    let facts = |tracks, gdrom, dvd, codecs| ChdDisc {
        tracks,
        gdrom,
        dvd,
        version: header.version() as u32,
        codecs,
        logical_bytes: header.logical_bytes(),
        hunk_bytes: header.hunk_size(),
        sha1: header.sha1().map(hex::encode),
        data_sha1: header.raw_sha1().map(hex::encode),
    };
    if metadata.iter().any(|m| m.metatag == crate::psp::DVD_TAG) && header.unit_bytes() == 2048 {
        return Ok(facts(Vec::new(), false, true, codecs));
    }
    if header.hunk_size() as u64 % FRAME != 0 {
        bail!("{} isn't a CD or DVD image (hunk size {})", path.display(), header.hunk_size());
    }
    let text = |m: &chd::metadata::Metadata| String::from_utf8_lossy(&m.value).trim_end_matches('\0').to_string();
    let mut lines: Vec<(u32, String)> = Vec::new();
    let mut gdrom = false;
    for t in [b"CHT2", b"CHGD", b"CHTR"] {
        lines = metadata.iter().filter(|m| m.metatag == tag(t)).map(|m| (m.index, text(m))).collect();
        if !lines.is_empty() {
            gdrom = t == b"CHGD";
            break;
        }
    }
    if lines.is_empty() {
        bail!("{} has no CD track list, so it isn't a CD image", path.display());
    }
    lines.sort_by_key(|(i, _)| *i);
    let mut tracks = Vec::new();
    let mut frame = 0u64;
    for (_, line) in &lines {
        let field = |name: &str| -> Option<&str> {
            line.split_whitespace().find_map(|kv| kv.strip_prefix(name).and_then(|v| v.strip_prefix(':')))
        };
        let num = |name: &str| field(name).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        let number = num("TRACK");
        let frames = num("FRAMES");
        if number == 0 || number > 99 || frames == 0 {
            bail!("bad track entry {line:?}");
        }
        let pregap = num("PREGAP");
        let stored_pregap = if field("PGTYPE").is_some_and(|t| t.starts_with('V')) { pregap.min(frames) } else { 0 };
        let pad = if gdrom { num("PAD").min(frames - stored_pregap) } else { 0 };
        tracks.push(ChdTrackInfo {
            number: number as u8,
            kind: field("TYPE").unwrap_or("").to_string(),
            sectors: frames - stored_pregap - pad,
            first_frame: frame + stored_pregap,
            pregap,
            postgap: num("POSTGAP"),
        });
        frame += frames.div_ceil(PADDING) * PADDING;
    }
    Ok(facts(tracks, gdrom, false, codecs))
}

fn codec_name(c: chd::header::CodecType) -> String {
    use chd::header::CodecType::*;
    match c {
        LzmaCdV5 => "cdlz (LZMA)",
        ZLibCdV5 => "cdzl (Deflate)",
        FlacCdV5 => "cdfl (FLAC)",
        ZstdCdV5 => "cdzs (Zstandard)",
        LzmaV5 => "lzma",
        ZLibV5 | Zlib | ZlibPlus => "zlib",
        HuffV5 => "huff",
        FlacV5 => "flac",
        ZstdV5 => "zstd",
        AVHuffV5 | AV => "avhu",
        None => "none",
    }
    .to_string()
}

/// One CD audio track of a CHD, read a hunk at a time.
pub struct ChdAudioStream {
    chd: Chd<BufReader<File>>,
    hunk: Vec<u8>,
    compressed: Vec<u8>,
    loaded: Option<u32>,
    /// Next frame to read, and one past the last.
    at: u64,
    end: u64,
    frames: u64,
}

impl ChdAudioStream {
    pub fn open(path: &Path, number: u16) -> Result<ChdAudioStream> {
        let disc = read_disc(path)?;
        let t = disc
            .tracks
            .iter()
            .find(|t| u16::from(t.number) == number)
            .with_context(|| format!("the disc has no track {number}"))?;
        if !t.is_audio() {
            bail!("track {number} is a data track, not music");
        }
        let chd = open(path)?;
        let hunk = chd.get_hunksized_buffer();
        Ok(ChdAudioStream {
            chd,
            hunk,
            compressed: Vec::new(),
            loaded: None,
            at: t.first_frame,
            end: t.first_frame + t.sectors,
            frames: t.sectors * 588,
        })
    }

    /// The track's length in sample frames (44.1 kHz).
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The next (up to) `max` sample frames as planar floats (left, then right); empty at
    /// the end. Reads whole sectors (588 frames each).
    pub fn read(&mut self, max: usize) -> Result<Vec<f32>> {
        let sectors = (max as u64).div_ceil(588).max(1).min(self.end - self.at.min(self.end));
        let mut left = Vec::with_capacity(sectors as usize * 588);
        let mut right = Vec::with_capacity(sectors as usize * 588);
        for _ in 0..sectors {
            let pos = self.at * FRAME;
            let num = (pos / self.hunk.len() as u64) as u32;
            if self.loaded != Some(num) {
                self.chd
                    .hunk(num)
                    .and_then(|mut h| h.read_hunk_in(&mut self.compressed, &mut self.hunk))
                    .map_err(|e| anyhow!("can't read CHD hunk {num}: {e}"))?;
                self.loaded = Some(num);
            }
            let at = (pos % self.hunk.len() as u64) as usize;
            // CHD keeps CD audio big-endian.
            for s in self.hunk[at..at + SECTOR].chunks_exact(4) {
                left.push(f32::from(i16::from_be_bytes([s[0], s[1]])) / 32768.0);
                right.push(f32::from(i16::from_be_bytes([s[2], s[3]])) / 32768.0);
            }
            self.at += 1;
        }
        left.extend_from_slice(&right);
        Ok(left)
    }
}

/// Reads every hunk of a CHD (checking each against its map's CRC where the `chd` crate
/// does) and compares the SHA-1 of its data with the one in its header, like
/// `chdman verify`.
pub fn verify(path: &Path, cancel: &AtomicBool) -> Result<()> {
    let mut chd = open(path)?;
    let header = chd.header().clone();
    let want = header.raw_sha1().context("this CHD has no data SHA-1 to check against")?;
    let mut buf = chd.get_hunksized_buffer();
    let mut compressed = Vec::new();
    let mut sha = Sha1::new();
    let mut left = header.logical_bytes();
    for num in 0..header.hunk_count() {
        if cancel.load(Ordering::Relaxed) {
            bail!("stopped");
        }
        chd.hunk(num)
            .and_then(|mut h| h.read_hunk_in(&mut compressed, &mut buf))
            .map_err(|e| anyhow!("hunk {num} can't be read: {e}"))?;
        let take = left.min(buf.len() as u64) as usize;
        sha.update(&buf[..take]);
        left -= take as u64;
    }
    if <[u8; 20]>::from(sha.finalize()) != want {
        bail!("its data doesn't match the SHA-1 it was made with");
    }
    Ok(())
}
