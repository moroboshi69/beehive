//! Writing CD images as CHD v5 files, the way `chdman createcd` does, so that every
//! libchdr-based emulator core reads them: hunks of 8 frames (2352 bytes of sector and 96
//! of subcode each), compressed with chdman's default CD codecs (`cdlz`: LZMA for the
//! sectors and Deflate for the subcode, `cdzl`: Deflate and Deflate, `cdfl`: FLAC for
//! audio and Deflate), whichever is smallest per hunk; repeated hunks stored once; the
//! sync and ECC of Mode 1 sectors left out where they can be rebuilt; CD audio stored
//! big-endian; and a track list in the metadata (`CHT2`, or `CHGD` for a Dreamcast
//! GD-ROM). The hunk compression, map and checksums come from the `chd` crate's writer.
//!
//! The track layout mirrors chdman exactly (pregaps stored in the image are part of their
//! track, every track is padded to a multiple of 4 frames, a GD-ROM track is padded with
//! empty frames up to where the next one starts), so a CHD written here holds the same
//! data as chdman's, down to its SHA-1. Each CHD is read back completely and compared
//! hunk by hunk before it takes its final name.

use crate::disc::{DiscReader, DiscToc, ImageFormat, TrackKind};
use crate::pack::{Cancelled, Progress};
use anyhow::{anyhow, bail, Context, Result};
use chd::metadata::KnownMetadata;
use chd::write::{ChdWriteOptions, ChdWriter};
use rayon::prelude::*;
use sha1::{Digest, Sha1};
use std::ffi::CString;
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Bytes in a CD frame of a CHD: 2352 of sector, 96 of subcode.
pub const FRAME: usize = 2448;
/// Bytes of sector in a frame.
const SECTOR: usize = 2352;
const FRAMES_PER_HUNK: usize = 8;
/// Bytes in a hunk.
pub const HUNK: usize = FRAME * FRAMES_PER_HUNK;
/// chdman pads every track to a multiple of this many frames.
const TRACK_PADDING: u64 = 4;
/// Hunks read from the image and compressed together, on all cores.
const BATCH: usize = 256;

/// One track as the CHD stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChdTrack {
    /// The CD track number, from 1.
    pub number: u8,
    /// The track's place in the image's [`DiscToc`].
    index: usize,
    /// The CHD's name for the track type: `MODE1`, `MODE1_RAW`, `MODE2_RAW` or `AUDIO`.
    pub kind: &'static str,
    /// Frames of the track in the CHD (its stored pregap included, and a GD-ROM track's
    /// padding), before rounding up to a multiple of 4.
    pub frames: u64,
    /// Of `frames`, those read from the image starting at sector `first_lba`; the rest
    /// (a GD-ROM track's padding) are empty.
    stored: u64,
    first_lba: u64,
    /// Pregap sectors before the track's INDEX 01, and whether they're in the image.
    pub pregap: u64,
    pub pregap_stored: bool,
    pub postgap: u64,
    /// GD-ROM only: empty frames after the track's data, up to the next track.
    pub pad: u64,
}

/// How a CD image is laid out in a CHD: its tracks, and whether it's a GD-ROM.
#[derive(Debug, Clone)]
pub struct ChdLayout {
    pub tracks: Vec<ChdTrack>,
    pub gdrom: bool,
}

impl ChdLayout {
    /// The CHD layout of a CUE sheet, ISO or GDI sheet, as chdman would make it.
    pub fn of(toc: &DiscToc) -> Result<ChdLayout> {
        if toc.format == ImageFormat::Chd {
            bail!("{} is a CHD already", toc.path.display());
        }
        let gdrom = toc.format == ImageFormat::Gdi;
        let mut tracks = Vec::with_capacity(toc.tracks.len());
        for (i, t) in toc.tracks.iter().enumerate() {
            let kind = match t.kind {
                TrackKind::Audio => "AUDIO",
                TrackKind::Data { sector_size: 2048, mode: 1 } => "MODE1",
                TrackKind::Data { sector_size: 2352, mode: 1 } => "MODE1_RAW",
                TrackKind::Data { sector_size: 2352, mode: 2 } => "MODE2_RAW",
                TrackKind::Data { sector_size, mode } => {
                    bail!("track {} is Mode {mode} with {sector_size}-byte sectors, which a CHD can't hold", t.number)
                }
            };
            let first_lba = t.start - t.stored_pregap;
            let stored = t.stored_pregap + t.sectors();
            // A pregap that isn't in the image: the gap between the previous track's end
            // (and postgap) and this track's start.
            let pregap = match (t.stored_pregap, i.checked_sub(1).map(|p| &toc.tracks[p])) {
                (0, Some(prev)) if !gdrom => t.start.saturating_sub(prev.end + prev.postgap),
                (stored, _) => stored,
            };
            let pad = match toc.tracks.get(i + 1) {
                Some(next) if gdrom => next
                    .start
                    .checked_sub(t.end)
                    .ok_or_else(|| anyhow!("track {} starts inside track {}", next.number, t.number))?,
                _ => 0,
            };
            tracks.push(ChdTrack {
                number: t.number,
                index: i,
                kind,
                frames: stored + pad,
                stored,
                first_lba,
                pregap,
                pregap_stored: t.stored_pregap > 0,
                postgap: t.postgap,
                pad,
            });
        }
        Ok(ChdLayout { tracks, gdrom })
    }

    /// Frames in the CHD, every track padded to a multiple of 4.
    pub fn total_frames(&self) -> u64 {
        self.tracks.iter().map(|t| t.frames.div_ceil(TRACK_PADDING) * TRACK_PADDING).sum()
    }

    /// The metadata tag of the track list: `CHT2`, or `CHGD` for a GD-ROM.
    pub fn metadata_tag(&self) -> KnownMetadata {
        if self.gdrom {
            KnownMetadata::GdRomTrack
        } else {
            KnownMetadata::CdRomTrack2
        }
    }

    /// Each track's metadata text, as chdman writes it (without the closing NUL).
    pub fn metadata(&self) -> Vec<String> {
        self.tracks
            .iter()
            .map(|t| {
                if self.gdrom {
                    format!(
                        "TRACK:{} TYPE:{} SUBTYPE:NONE FRAMES:{} PAD:{} PREGAP:{} PGTYPE:MODE1 PGSUB:NONE POSTGAP:{}",
                        t.number, t.kind, t.frames, t.pad, t.pregap, t.postgap
                    )
                } else {
                    let pgtype = if t.pregap_stored { format!("V{}", t.kind) } else { "MODE1".to_string() };
                    format!(
                        "TRACK:{} TYPE:{} SUBTYPE:NONE FRAMES:{} PREGAP:{} PGTYPE:{pgtype} PGSUB:NONE POSTGAP:{}",
                        t.number, t.kind, t.frames, t.pregap, t.postgap
                    )
                }
            })
            .collect()
    }
}

/// Reads an image's frames in CHD order, one hunk at a time.
struct FrameSource<'a> {
    toc: &'a DiscToc,
    layout: &'a ChdLayout,
    reader: DiscReader,
    /// The next frame: its track, and its place in the track (padding to 4 included).
    track: usize,
    frame: u64,
}

impl FrameSource<'_> {
    /// Fills `hunk` with the next 8 frames (empty ones past the end of the disc).
    fn next_hunk(&mut self, hunk: &mut [u8]) -> Result<()> {
        hunk.fill(0);
        for out in hunk.chunks_exact_mut(FRAME) {
            // Skip to the track the next frame is in.
            while let Some(t) = self.layout.tracks.get(self.track) {
                if self.frame < t.frames.div_ceil(TRACK_PADDING) * TRACK_PADDING {
                    break;
                }
                self.track += 1;
                self.frame = 0;
            }
            let Some(t) = self.layout.tracks.get(self.track) else {
                return Ok(());
            };
            if self.frame < t.stored {
                let track = &self.toc.tracks[t.index];
                let sector = self.reader.sector(track, t.first_lba + self.frame)?;
                out[..sector.len()].copy_from_slice(sector);
                // CHD stores CD audio big-endian.
                if track.kind == TrackKind::Audio {
                    for pair in out[..SECTOR].chunks_exact_mut(2) {
                        pair.swap(0, 1);
                    }
                }
            }
            self.frame += 1;
        }
        Ok(())
    }
}

/// What [`write_chd`] made.
#[derive(Debug, Clone)]
pub struct ChdReport {
    pub output: PathBuf,
    /// The size of the new CHD.
    pub bytes: u64,
    pub hunks: u64,
}

/// Writes the CD image `toc` describes (a CUE sheet, ISO or GDI sheet) as a CHD at
/// `output`, then reads it back and checks every hunk. The CHD is written as
/// `output.partial` and only takes its name once it has passed; on any failure or
/// cancel nothing is left behind. Progress comes as `Data` (bytes of disc done) and
/// then `Verifying`.
pub fn write_chd(
    toc: &DiscToc,
    output: &Path,
    progress: &(dyn Fn(Progress) + Sync),
    cancel: &AtomicBool,
) -> Result<ChdReport> {
    let mut partial = output.as_os_str().to_owned();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    let result = write_and_check(toc, &partial, progress, cancel).and_then(|hunks| {
        std::fs::rename(&partial, output).with_context(|| format!("can't write {}", output.display()))?;
        Ok(hunks)
    });
    match result {
        Ok(hunks) => Ok(ChdReport {
            output: output.to_path_buf(),
            bytes: std::fs::metadata(output).map(|m| m.len()).unwrap_or(0),
            hunks,
        }),
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            Err(e)
        }
    }
}

fn write_and_check(
    toc: &DiscToc,
    path: &Path,
    progress: &(dyn Fn(Progress) + Sync),
    cancel: &AtomicBool,
) -> Result<u64> {
    let layout = ChdLayout::of(toc)?;
    let logical = layout.total_frames() * FRAME as u64;
    let hunks = logical.div_ceil(HUNK as u64);
    let file = File::create(path).with_context(|| format!("can't create {}", path.display()))?;
    let options = ChdWriteOptions::cd().logical_bytes(logical);
    let mut chd = ChdWriter::new(BufWriter::with_capacity(1 << 20, file), options).map_err(chd_error)?;
    let metadata = layout.metadata();
    for text in &metadata {
        let text = CString::new(text.as_str()).expect("track metadata has no NUL");
        chd.add_metadata(layout.metadata_tag(), text.as_c_str(), true).map_err(chd_error)?;
    }

    chd.compressor().map_err(chd_error)?; // the codecs work (the workers' compressors are made the same way)
    let mut source = FrameSource { toc, layout: &layout, reader: DiscReader::open(toc)?, track: 0, frame: 0 };
    // The SHA-1 of every hunk fed to the writer, to check the CHD against afterwards.
    let mut sums: Vec<[u8; 20]> = Vec::with_capacity(hunks as usize);
    // The SHA-1 of the disc's frames (not the last hunk's padding), as the header holds it.
    let mut raw = Sha1::new();
    let mut batch: Vec<Vec<u8>> = Vec::new();
    let mut done = 0u64;
    while done < hunks {
        if cancel.load(Ordering::Relaxed) {
            return Err(Cancelled.into());
        }
        let n = (hunks - done).min(BATCH as u64) as usize;
        batch.resize_with(n, || vec![0; HUNK]);
        for hunk in &mut batch[..n] {
            source.next_hunk(hunk)?;
        }
        let compressed = {
            let chd = &chd;
            batch[..n]
                .par_iter()
                .map_init(|| chd.compressor().expect("checked above"), |c, hunk| c.compress(hunk))
                .collect::<chd::Result<Vec<_>>>()
                .map_err(chd_error)?
        };
        sums.extend(batch[..n].par_iter().map(|h| <[u8; 20]>::from(Sha1::digest(h))).collect::<Vec<_>>());
        for (i, hunk) in batch[..n].iter().enumerate() {
            let at = (done + i as u64) * HUNK as u64;
            raw.update(&hunk[..(logical - at).min(HUNK as u64) as usize]);
        }
        for c in compressed {
            chd.write_compressed_hunk(c).map_err(chd_error)?;
        }
        done += n as u64;
        progress(Progress::Data { done: (done * HUNK as u64).min(logical), total: logical });
    }
    chd.finish().map_err(chd_error)?.into_inner().map_err(|e| anyhow!("can't write {}: {e}", path.display()))?;

    progress(Progress::Verifying);
    check_chd(path, &layout, &metadata, &sums, raw.finalize().into(), cancel)
        .with_context(|| "the new CHD didn't read back correctly")?;
    Ok(hunks)
}

fn chd_error(e: chd::Error) -> anyhow::Error {
    anyhow!("CHD writer: {e}")
}

/// Reads a CHD back with the `chd` crate: its header (with the data SHA-1 of what was
/// written), track list, and every hunk against the SHA-1 of what was written.
fn check_chd(
    path: &Path,
    layout: &ChdLayout,
    metadata: &[String],
    sums: &[[u8; 20]],
    written_sha1: [u8; 20],
    cancel: &AtomicBool,
) -> Result<()> {
    let open = || -> Result<chd::Chd<BufReader<File>>> { crate::disc::open_chd(path) };
    let mut chd = open()?;
    let header = chd.header();
    let logical = layout.total_frames() * FRAME as u64;
    if header.hunk_size() as usize != HUNK || header.unit_bytes() as usize != FRAME {
        bail!("its hunks aren't CD hunks");
    }
    if header.logical_bytes() != logical || header.hunk_count() as usize != sums.len() {
        bail!("its size is wrong ({} bytes in {} hunks)", header.logical_bytes(), header.hunk_count());
    }
    if header.raw_sha1() != Some(written_sha1) {
        bail!("its data SHA-1 isn't that of the disc");
    }

    let tag = chd::metadata::MetadataTag::metatag(&layout.metadata_tag());
    let entries: Vec<chd::metadata::Metadata> =
        chd.metadata_refs().try_into().map_err(|e| anyhow!("can't read its track list: {e}"))?;
    let found: Vec<String> = entries
        .iter()
        .filter(|m| m.metatag == tag)
        .map(|m| String::from_utf8_lossy(&m.value).trim_end_matches('\0').to_string())
        .collect();
    if found != metadata {
        bail!("its track list is wrong: {found:?}");
    }

    // Every hunk, on all cores, each thread with its own reader.
    let threads = rayon::current_num_threads().max(1);
    let per = sums.len().div_ceil(threads).max(1);
    sums.par_chunks(per).enumerate().try_for_each(|(chunk, expected)| -> Result<()> {
        let mut chd = open()?;
        let mut buf = chd.get_hunksized_buffer();
        let mut compressed = Vec::new();
        for (i, want) in expected.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(Cancelled.into());
            }
            let num = (chunk * per + i) as u32;
            chd.hunk(num)
                .and_then(|mut h| h.read_hunk_in(&mut compressed, &mut buf))
                .map_err(|e| anyhow!("can't read hunk {num}: {e}"))?;
            if <[u8; 20]>::from(Sha1::digest(&buf)) != *want {
                bail!("hunk {num} reads back different from what was written");
            }
        }
        Ok(())
    })?;

    Ok(())
}
