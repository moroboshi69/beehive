//! Disc games: a CD image packed as a disc pack (SPEC.md §9, §10).
//!
//! - MSU-MD (Sega Mega Drive): a cartridge ROM plus a CD image of the same name. The ROM
//!   goes in as-is; the disc's data track, if any, stays raw.
//! - Sega CD: a CD image alone, booted from its data track. The data track is compressed
//!   (zstd seekable), and raw Mode 1 sectors are trimmed to their user data first.
//!
//! - PC Engine CD: a CD image alone, booted from its first data track. Data tracks can be
//!   anywhere on the disc; all of them go into one compressed stream, trimmed to user data
//!   only when every sector can be rebuilt exactly. Audio pregaps that hold sound are kept.
//!
//! - Saturn: a CD image alone, laid out as a PC Engine CD's (any track may be data, its
//!   pregaps stored when they aren't what the reader generates), for YabaSanshiro Beehive.
//!
//! In all of them every CD audio track becomes Ogg Vorbis: neither Genesis Plus GX nor
//! Beetle PCE Fast decodes FLAC, and YabaSanshiro Beehive reads the same packs.

use crate::audio;
use crate::cdsector;
use crate::disc::{self, TrackKind, FRAMES_PER_SECTOR};
use crate::manifest::*;
use crate::msu::{audio_sha1, PcmTrack};
use crate::pack::{check, PackOptions, PackReport, Progress, Tally, TrackDir, VerifyFailed};
use crate::seekable;
use anyhow::{bail, Context, Result};
use disc::IMAGE_EXTENSIONS;
use rayon::prelude::*;
use sha1::{Digest, Sha1};
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// A CD sector's bytes, raw: what [`Tally`] counts each sector read or encoded as.
const SECTOR: u64 = 2352;

/// File extensions of Mega Drive cartridge ROMs that MSU-MD games come as.
pub const ROM_EXTENSIONS: [&str; 2] = ["md", "gen"];

/// One disc game: an MSU-MD game (`rom` is its cartridge), or a Sega CD, PC Engine CD or Saturn
/// game (no `rom`).
#[derive(Debug, Clone)]
pub struct DiscGame {
    pub system: System,
    /// The game's name: its files' name without extension.
    pub base_name: String,
    pub rom: Option<PathBuf>,
    /// The CD image: a `.chd`, a `.cue` (with the files it names) or an `.iso`.
    pub image: PathBuf,
    pub toc: disc::DiscToc,
    /// Which disc of a multi-disc game this is, if it's one (see [`crate::multidisc`]).
    pub set: Option<crate::multidisc::DiscSet>,
}

impl DiscGame {
    /// Opens the MSU-MD game whose ROM (`.md`/`.gen`) or CD image (`.chd` or `.cue`) is
    /// `path`.
    pub fn open_md(path: &Path) -> Result<DiscGame> {
        let ext = extension(path);
        let stem = stem(path);
        let dir = crate::msu::folder_of(path);
        let (rom, image) = if ext == "chd" || ext == "cue" {
            let rom = ROM_EXTENSIONS
                .iter()
                .find_map(|e| sibling(dir, &stem, e))
                .with_context(|| format!("no ROM named \"{stem}.md\" next to {}", path.display()))?;
            (rom, path.to_path_buf())
        } else if ROM_EXTENSIONS.contains(&ext.as_str()) {
            let image = md_image(dir, &stem).with_context(|| {
                format!("no CD image named \"{stem}.chd\" or \"{stem}.cue\" next to {}", path.display())
            })?;
            (path.to_path_buf(), image)
        } else {
            bail!("{} isn't a Mega Drive ROM (.md) or CD image (.chd or .cue)", path.display());
        };
        let toc = disc::read_image(&image)?;
        toc.check_data_only_first().with_context(|| format!("{} isn't an MSU-MD disc", image.display()))?;
        if toc.audio_tracks().next().is_none() {
            bail!("{} has no audio tracks", image.display());
        }
        Ok(DiscGame { system: System::Megadrive, base_name: stem, rom: Some(rom), image, toc, set: None })
    }

    /// Opens the Sega CD game whose CD image (`.chd`, `.cue` or `.iso`) is `path`: its
    /// first track is a Sega CD data track.
    pub fn open_segacd(path: &Path) -> Result<DiscGame> {
        Self::open_segacd_toc(path, read_image(path)?)
    }

    /// [`Self::open_segacd`] for a disc already read.
    pub fn open_segacd_toc(path: &Path, toc: disc::DiscToc) -> Result<DiscGame> {
        if !is_segacd_disc(&toc)? {
            bail!("{} isn't a Sega CD disc (its first track isn't a Sega CD data track)", path.display());
        }
        toc.check_data_only_first().with_context(|| format!("reading {}", path.display()))?;
        Ok(DiscGame {
            system: System::Megacd,
            base_name: stem(path),
            rom: None,
            image: path.to_path_buf(),
            toc,
            set: None,
        })
    }

    /// Opens the PC Engine CD game whose CD image (`.chd`, `.cue` or `.iso`) is `path`:
    /// its first data track starts with the PC Engine CD-ROM boot sector.
    pub fn open_pcecd(path: &Path) -> Result<DiscGame> {
        Self::open_pcecd_toc(path, read_image(path)?)
    }

    /// [`Self::open_pcecd`] for a disc already read.
    pub fn open_pcecd_toc(path: &Path, toc: disc::DiscToc) -> Result<DiscGame> {
        if !is_pcecd_disc(&toc)? {
            bail!("{} isn't a PC Engine CD disc (no PC Engine CD-ROM boot sector)", path.display());
        }
        // Beetle PCE Fast lays out a disc's sectors exactly as this packer does, except
        // for these, which no PC Engine CD image has had so far.
        for t in &toc.tracks {
            if let TrackKind::Data { mode, .. } = t.kind {
                if mode != 1 {
                    bail!(
                        "{}: track {} is a Mode 2 data track, which PC Engine CDs don't have",
                        path.display(),
                        t.number
                    );
                }
            }
        }
        check_gaps(path, &toc)?;
        Ok(DiscGame {
            system: System::Pcecd,
            base_name: stem(path),
            rom: None,
            image: path.to_path_buf(),
            toc,
            set: None,
        })
    }

    /// Opens the Saturn game whose CD image (`.chd`, `.cue` or `.iso`) is `path`: its
    /// first data track starts with the Saturn's boot header ("SEGA SEGASATURN"). Its
    /// pack is laid out as a PC Engine CD's (SPEC.md §13).
    pub fn open_saturn_toc(path: &Path, toc: disc::DiscToc) -> Result<DiscGame> {
        if chd_only_system(&toc)? != Some(System::Saturn) {
            bail!("{} isn't a Saturn disc (no Saturn boot header)", path.display());
        }
        check_gaps(path, &toc)?;
        Ok(DiscGame {
            system: System::Saturn,
            base_name: stem(path),
            rom: None,
            image: path.to_path_buf(),
            toc,
            set: None,
        })
    }

    /// Opens a disc that Beehive can only make into a `.chd` (no core of ours plays it from
    /// a `.hive`): a PlayStation or Saturn disc (`.cue` or `.iso`), or a Dreamcast GD-ROM
    /// (`.gdi`). `None` if the disc is none of these.
    pub fn open_chd_only(path: &Path, toc: disc::DiscToc) -> Result<Option<DiscGame>> {
        let Some(system) = chd_only_system(&toc)? else {
            return Ok(None);
        };
        Ok(Some(DiscGame { system, base_name: stem(path), rom: None, image: path.to_path_buf(), toc, set: None }))
    }

    pub fn system(&self) -> System {
        self.system
    }

    /// Seconds of CD audio.
    pub fn audio_seconds(&self) -> f64 {
        self.toc.audio_tracks().map(|t| t.sectors()).sum::<u64>() as f64 / 75.0
    }

    /// Bytes of user data in the data tracks (2048 per sector), 0 if there are none.
    pub fn data_bytes(&self) -> u64 {
        self.toc.data_tracks().map(|t| t.sectors() * 2048).sum()
    }

    /// Bytes on disk: ROM (if any) plus CD image (with every file a CUE sheet names).
    pub fn source_bytes(&self) -> u64 {
        self.rom.iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum::<u64>() + self.toc.bytes()
    }
}

fn extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn read_image(path: &Path) -> Result<disc::DiscToc> {
    if !matches!(extension(path).as_str(), "chd" | "cue" | "iso") {
        bail!("{} isn't a CD image (.chd, .cue or .iso)", path.display());
    }
    disc::read_image(path)
}

/// An MSU-MD game's CD image beside its ROM: `stem.chd`, else `stem.cue`.
fn md_image(dir: &Path, stem: &str) -> Option<PathBuf> {
    sibling(dir, stem, "chd").or_else(|| sibling(dir, stem, "cue"))
}

/// Does the disc's first track hold a Sega CD boot header ("SEGADISCSYSTEM")?
fn is_segacd_disc(toc: &disc::DiscToc) -> Result<bool> {
    let Some(track) = toc.data_track() else {
        return Ok(false);
    };
    let TrackKind::Data { sector_size, .. } = track.kind else {
        return Ok(false);
    };
    let mut reader = disc::DiscReader::open(toc)?;
    let sector = reader.sector(track, track.start)?;
    let user = if sector_size == 2048 { &sector[..16] } else { &sector[16..32] };
    Ok(user.starts_with(b"SEGADISCSYSTEM"))
}

/// The gaps a PC Engine CD or Saturn pack doesn't hold: postgaps, and a stored pregap
/// before track 1 (no disc of either has had one so far).
fn check_gaps(path: &Path, toc: &disc::DiscToc) -> Result<()> {
    for t in &toc.tracks {
        if t.postgap != 0 {
            bail!("{}: track {} has a postgap, which isn't supported yet", path.display(), t.number);
        }
    }
    if toc.tracks.first().is_some_and(|t| t.stored_pregap != 0) {
        bail!("{}: track 1 has a stored pregap, which isn't supported yet", path.display());
    }
    Ok(())
}

/// Packs laid out as a PC Engine CD's (SPEC.md §11): any track may be data, every data
/// track goes into one stream, and stored pregaps are kept when they aren't generated.
fn any_track_layout(system: System) -> bool {
    matches!(system, System::Pcecd | System::Saturn)
}

/// Text in the second sector of a PC Engine CD's first data track (the boot sector's
/// "IPL" header), at byte 32 of its user data.
const PCECD_MAGIC: &[u8] = b"PC Engine CD-ROM SYSTEM";

/// Does the disc's first data track hold a PC Engine CD-ROM boot sector?
fn is_pcecd_disc(toc: &disc::DiscToc) -> Result<bool> {
    let Some(track) = toc.data_tracks().next() else {
        return Ok(false);
    };
    let TrackKind::Data { sector_size, mode: 1 } = track.kind else {
        return Ok(false);
    };
    if track.sectors() < 2 {
        return Ok(false);
    }
    let mut reader = disc::DiscReader::open(toc)?;
    let sector = reader.sector(track, track.start + 1)?;
    let user = if sector_size == 2048 { &sector[..2048] } else { &sector[16..16 + 2048] };
    Ok(user[32..].starts_with(PCECD_MAGIC))
}

/// The console's name, for messages.
pub fn system_name(s: System) -> &'static str {
    match s {
        System::Snes => "SNES",
        System::Megadrive => "Mega Drive",
        System::Megacd => "Sega CD",
        System::Pcecd => "PC Engine CD",
        System::Psx => "PlayStation",
        System::Saturn => "Saturn",
        System::Dreamcast => "Dreamcast",
    }
}

/// 2048 bytes of user data of sector `lba` of a data track (a raw Mode 2 sector's are
/// after its 8-byte subheader, as in Form 1).
fn user_data(reader: &mut disc::DiscReader, track: &disc::CdTrack, lba: u64) -> Result<Vec<u8>> {
    let TrackKind::Data { sector_size, mode } = track.kind else { bail!("track {} isn't data", track.number) };
    let sector = reader.sector(track, lba)?;
    let at = match (sector_size, mode) {
        (2048, _) => 0,
        (_, 1) => 16,
        _ => 24,
    };
    Ok(sector[at..at + 2048].to_vec())
}

/// The console of a disc Beehive only makes `.chd` files of: a Dreamcast GD-ROM (any
/// `.gdi`, or a CHD whose track at sector 45000 starts "SEGA SEGAKATANA"), a Saturn disc (its first sector starts "SEGA SEGASATURN") or a PlayStation
/// disc (system "PLAYSTATION" in the ISO 9660 volume descriptor, sector 16).
pub fn chd_only_system(toc: &disc::DiscToc) -> Result<Option<System>> {
    if toc.format == disc::ImageFormat::Gdi {
        return Ok(Some(System::Dreamcast));
    }
    let Some(track) = toc.data_tracks().next() else {
        return Ok(None);
    };
    let mut reader = disc::DiscReader::open(toc)?;
    // A GD-ROM CHD: the high-density area's first track (at sector 45000) starts with the
    // Dreamcast's boot header.
    if let Some(hd) = toc.data_tracks().find(|t| t.start == 45000) {
        if user_data(&mut reader, hd, hd.start)?.starts_with(b"SEGA SEGAKATANA") {
            return Ok(Some(System::Dreamcast));
        }
    }
    if user_data(&mut reader, track, track.start)?.starts_with(b"SEGA SEGASATURN ") {
        return Ok(Some(System::Saturn));
    }
    if track.sectors() > 16 {
        let pvd = user_data(&mut reader, track, track.start + 16)?;
        if &pvd[1..6] == b"CD001" && pvd[8..].starts_with(b"PLAYSTATION") {
            return Ok(Some(System::Psx));
        }
    }
    Ok(None)
}

/// The file `stem.ext` in `dir`, matching the extension in any case.
pub(crate) fn sibling(dir: &Path, stem: &str, ext: &str) -> Option<PathBuf> {
    // The name is compared first: asking the disk whether it's a file only for a match.
    std::fs::read_dir(dir).ok()?.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| {
        p.file_stem().is_some_and(|s| s.to_string_lossy() == stem)
            && p.extension().is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case(ext))
            && p.is_file()
    })
}

/// Does `path` look like an MSU-MD game's ROM (an `.md`/`.gen` with a `.chd` or `.cue`
/// beside it)?
pub fn is_md_rom(path: &Path) -> bool {
    ROM_EXTENSIONS.contains(&extension(path).as_str()) && md_image(crate::msu::folder_of(path), &stem(path)).is_some()
}

/// Is `path` a CD image (`.chd`, `.cue`, `.iso` or `.gdi`) with no Mega Drive ROM of the
/// same name beside it (so not MSU-MD; an `.iso` or `.gdi` never is)?
pub fn is_lone_disc(path: &Path) -> bool {
    IMAGE_EXTENSIONS.contains(&extension(path).as_str())
        && !ROM_EXTENSIONS.iter().any(|e| sibling(crate::msu::folder_of(path), &stem(path), e).is_some())
}

/// Packs one disc game. Like [`crate::pack::pack_game`]: progress, cancel, and nothing
/// left behind unless the new pack fails verification (then it's kept as `.hive.partial`).
pub fn pack_disc_game(
    game: &DiscGame,
    output: &Path,
    opts: &PackOptions,
    progress: &(dyn Fn(Progress) + Sync),
    cancel: &AtomicBool,
) -> Result<PackReport> {
    let partial = output.with_extension("hive.partial");
    let result = pack_inner(game, output, &partial, opts, progress, cancel);
    if let Err(e) = &result {
        if e.downcast_ref::<VerifyFailed>().is_none() {
            let _ = std::fs::remove_file(&partial);
        }
    }
    result
}

struct Encoded {
    entry: TrackEntry,
    file: PathBuf,
    len: u64,
}

const SYNC: [u8; 12] = [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0];

/// Writes the data track's sectors to `file` and returns how they're stored. A raw track
/// is trimmed to 2048-byte user data when `trim` is set and every sector is Mode 1.
fn write_data_track(game: &DiscGame, track: &disc::CdTrack, file: &Path, trim: bool, tally: &Tally) -> Result<(u32, u8, String)> {
    let TrackKind::Data { sector_size, mode } = track.kind else { unreachable!("data_track is data") };
    let trim = trim && sector_size == 2352 && mode == 1;
    let mut hash = Sha1::new();
    let mut out = BufWriter::new(File::create(file)?);
    let mut reader = disc::DiscReader::open(&game.toc)?;
    let mut not_mode1 = false;
    disc::read_data_track(&mut reader, track, |sector| {
        tally.add(SECTOR);
        let bytes = if trim {
            if sector[..12] != SYNC || sector[15] != 1 {
                not_mode1 = true;
                bail!("not a Mode 1 sector");
            }
            &sector[16..16 + 2048]
        } else {
            sector
        };
        hash.update(bytes);
        out.write_all(bytes)?;
        Ok(())
    })
    .or_else(|e| if not_mode1 { Ok(()) } else { Err(e) })?;
    out.flush()?;
    drop(out);
    if not_mode1 {
        // Some sector isn't plain Mode 1: keep the whole raw track.
        return write_data_track(game, track, file, false, tally);
    }
    Ok((if trim { 2048 } else { sector_size }, mode, hex::encode(hash.finalize())))
}

/// What the reader gives for sector `lba` in the gap before track `i` when the gap isn't
/// stored: silence, or an empty Mode 1 sector. Beetle PCE Fast (CDAccess_CHD.c,
/// Read_Raw_Sector) also gives silence up to 150 sectors before a data track that follows
/// an audio track; YabaSanshiro Beehive doesn't (SPEC.md §13).
fn generated_gap_sector(system: System, toc: &disc::DiscToc, i: usize, lba: u64) -> [u8; cdsector::RAW] {
    let t = &toc.tracks[i];
    let mut kind = t.kind;
    if system == System::Pcecd
        && t.start - lba > 150
        && kind != TrackKind::Audio
        && i > 0
        && toc.tracks[i - 1].kind == TrackKind::Audio
    {
        kind = TrackKind::Audio;
    }
    match kind {
        TrackKind::Audio => [0; cdsector::RAW],
        TrackKind::Data { .. } => cdsector::mode1(lba, &[0; cdsector::USER]),
    }
}

/// How many sectors of each track's stored pregap a PC Engine CD or Saturn pack must
/// keep: none when the core would generate the same sectors itself (always so far for
/// data tracks, and for silent audio pregaps), else all of them.
fn stored_pregaps(game: &DiscGame) -> Result<Vec<u64>> {
    let mut reader = disc::DiscReader::open(&game.toc)?;
    let mut keep = Vec::with_capacity(game.toc.tracks.len());
    for (i, t) in game.toc.tracks.iter().enumerate() {
        if t.stored_pregap == 0 {
            keep.push(0);
            continue;
        }
        let mut same = true;
        for lba in t.start - t.stored_pregap..t.start {
            let stored = reader.sector(t, lba)?;
            let generated = generated_gap_sector(game.system, &game.toc, i, lba);
            // A 2048-byte track (an ISO's) holds only user data, so only that can be
            // compared: the generated sector's, zero whether it's silence or empty Mode 1.
            let matches = match t.kind {
                TrackKind::Data { sector_size: 2048, .. } => stored.iter().all(|&b| b == 0),
                _ => stored == generated,
            };
            if !matches {
                same = false;
                break;
            }
        }
        keep.push(if same { 0 } else { t.stored_pregap });
    }
    Ok(keep)
}

/// A PC Engine CD's or Saturn's data tracks as written by [`write_all_data`].
struct PceData {
    sector_size: u32,
    mode: u8,
    sectors: u64,
    sha1: String,
    /// Sectors that don't rebuild from their user data: LBAs, and their raw bytes.
    exceptions: Vec<u64>,
    exception_bytes: Vec<u8>,
}

/// Writes every data track of a PC Engine CD or Saturn disc (each from its kept pregap
/// on) to `file`, back to back: when `trim`, 2048-byte user data, with any sector that
/// doesn't rebuild exactly from it kept whole as an exception (up to [`MAX_EXCEPTIONS`]);
/// else raw 2352-byte sectors. A disc with a Mode 2 data track is never trimmed.
fn write_all_data(game: &DiscGame, pregaps: &[u64], file: &Path, trim: bool, tally: &Tally) -> Result<PceData> {
    let mode2 = game.toc.tracks.iter().any(|t| matches!(t.kind, TrackKind::Data { mode: 2, .. }));
    let trim = trim && !mode2;
    let mut hash = Sha1::new();
    let mut out = BufWriter::new(File::create(file)?);
    let mut reader = disc::DiscReader::open(&game.toc)?;
    let mut sectors = 0u64;
    let mut exceptions = Vec::new();
    let mut exception_bytes = Vec::new();
    for (t, &pregap) in game.toc.tracks.iter().zip(pregaps) {
        let TrackKind::Data { sector_size, .. } = t.kind else {
            continue;
        };
        let mut inexact = false;
        let result = disc::read_raw_sectors(&mut reader, t, t.start - pregap, |lba, sector| {
            tally.add(SECTOR);
            let built;
            let raw: &[u8] = if sector_size == 2048 {
                built = cdsector::mode1(lba, &sector[..2048]);
                &built
            } else {
                sector
            };
            let bytes = if trim {
                if !cdsector::is_exact_mode1(lba, raw) {
                    if exceptions.len() == MAX_EXCEPTIONS {
                        inexact = true;
                        bail!("too many sectors can't be rebuilt from their user data");
                    }
                    exceptions.push(lba);
                    exception_bytes.extend_from_slice(raw);
                }
                &raw[16..16 + 2048]
            } else {
                raw
            };
            hash.update(bytes);
            out.write_all(bytes)?;
            Ok(())
        });
        if inexact {
            drop(out);
            return write_all_data(game, pregaps, file, false, tally);
        }
        result?;
        sectors += t.sectors() + pregap;
    }
    out.flush()?;
    Ok(PceData {
        sector_size: if trim { 2048 } else { 2352 },
        mode: if mode2 { 2 } else { 1 },
        sectors,
        sha1: hex::encode(hash.finalize()),
        exceptions,
        exception_bytes,
    })
}

fn pack_inner(
    game: &DiscGame,
    output: &Path,
    partial: &Path,
    opts: &PackOptions,
    progress: &(dyn Fn(Progress) + Sync),
    cancel: &AtomicBool,
) -> Result<PackReport> {
    let system = game.system();
    let codec = opts.audio.unwrap_or_else(|| opts.preset.codec());
    if codec != AudioCodec::Vorbis {
        let (kind, core) = match system {
            System::Megacd => ("Sega CD", "Genesis Plus GX"),
            System::Pcecd => ("PC Engine CD", "Beetle PCE Fast"),
            System::Saturn => ("Saturn", "YabaSanshiro"),
            _ => ("MSU-MD", "Genesis Plus GX"),
        };
        bail!("{kind} packs need Vorbis audio (any quality but lossless): {core} can't play {}", codec.extension());
    }
    let audio_tracks: Vec<&disc::CdTrack> = game.toc.audio_tracks().collect();
    let any_track = any_track_layout(system);
    let pregaps = if any_track { stored_pregaps(game)? } else { vec![0; game.toc.tracks.len()] };
    let pregap_of = |t: &disc::CdTrack| -> u64 {
        if any_track {
            pregaps[usize::from(t.number) - 1]
        } else {
            0
        }
    };
    let shown = game.rom.as_ref().unwrap_or(&game.image);
    progress(Progress::Found {
        rom: shown.file_name().unwrap().to_string_lossy().into_owned(),
        tracks: audio_tracks.len(),
        has_data: system != System::Megadrive,
    });

    let rom = match &game.rom {
        None => None,
        Some(path) => {
            let bytes = std::fs::read(path).with_context(|| format!("can't read {}", path.display()))?;
            let ext = extension(path);
            Some((RomEntry { path: format!("rom.{ext}"), sha1: hex::encode(Sha1::digest(&bytes)) }, bytes))
        }
    };

    let tracks_dir = TrackDir::create(output)?;

    // How far reading and encoding has got, each sector counted as a CD sector's bytes: the
    // data as it is unpacked, the audio once as it is read and once as it is encoded
    let data_sectors: u64 = if any_track {
        game.toc.tracks.iter().filter(|t| t.kind != TrackKind::Audio).map(|t| t.sectors() + pregap_of(t)).sum()
    } else {
        game.toc.data_track().map_or(0, |t| t.sectors())
    };
    let audio_sectors: u64 = audio_tracks.iter().map(|t| t.sectors() + pregap_of(t)).sum();
    let tally = Tally::new((data_sectors + 2 * audio_sectors) * SECTOR, progress);

    // Data track, if the disc has one, straight into a file. Sega CD data is compressed
    // later, while the pack is written.
    let data_file = tracks_dir.0.join("data.bin");
    let compress = system != System::Megadrive;
    let mut exception_bytes = Vec::new();
    let disc_data = match game.toc.data_track() {
        _ if any_track => {
            check(cancel)?;
            let d = write_all_data(game, &pregaps, &data_file, true, &tally)?;
            let exceptions = (!d.exceptions.is_empty()).then(|| Exceptions {
                path: "disc/exceptions.bin".into(),
                sectors: d.exceptions.clone(),
                sha1: hex::encode(Sha1::digest(&d.exception_bytes)),
            });
            exception_bytes = d.exception_bytes;
            Some(DiscData {
                path: "disc/data.zst".into(),
                codec: DataCodec::ZstdSeekable,
                sector_size: d.sector_size,
                mode: d.mode,
                sectors: d.sectors,
                sha1: d.sha1,
                exceptions,
            })
        }
        None => None,
        Some(track) => {
            check(cancel)?;
            let (sector_size, mode, sha1) = write_data_track(game, track, &data_file, compress, &tally)?;
            Some(DiscData {
                path: if compress { "disc/data.zst".into() } else { "disc/data.bin".into() },
                codec: if compress { DataCodec::ZstdSeekable } else { DataCodec::Raw },
                sector_size,
                mode,
                sectors: track.sectors(),
                sha1,
                exceptions: None,
            })
        }
    };

    // Audio tracks: each worker opens its own reader on the CD image.
    let quality = opts.preset.vorbis_quality();
    let total = audio_tracks.len();
    let done = AtomicUsize::new(0);
    let encoded: Vec<Encoded> = audio_tracks
        .par_iter()
        .map(|t| -> Result<Encoded> {
            check(cancel)?;
            let mut reader = disc::DiscReader::open(&game.toc)?;
            let pregap = pregap_of(t);
            let samples = disc::read_audio_counted(&mut reader, t, t.start - pregap, &|| tally.add(SECTOR))?;
            let number = u16::from(t.number);
            let track = PcmTrack { loop_start: 0, samples, stray_bytes: 0 };
            let sha = audio_sha1(track.samples.iter().copied());
            let file = tracks_dir.0.join(format!("{number}.{}", codec.extension()));
            let len = audio::encode_to_file(&track, codec, quality, i32::from(number), &file, false, &|n| tally.add(n))
                .with_context(|| format!("encoding track {number}"))?;
            progress(Progress::Track {
                number,
                source_bytes: (t.sectors() + pregap) * 2352,
                packed_bytes: len,
                codec: codec.extension().to_string(),
                done: done.fetch_add(1, Ordering::Relaxed) + 1,
                total,
            });
            Ok(Encoded {
                entry: TrackEntry {
                    number,
                    path: format!("tracks/{number}.{}", codec.extension()),
                    codec,
                    samples: (t.sectors() + pregap) * FRAMES_PER_SECTOR,
                    loop_start: 0,
                    audio_sha1: Some(sha),
                },
                file,
                len,
            })
        })
        .collect::<Result<_>>()?;

    let manifest = Manifest {
        format: FORMAT_ID.into(),
        version: FORMAT_VERSION,
        title: opts.title.clone().or_else(|| Some(game.base_name.clone())),
        created_by: Some(format!("beehive {}", env!("CARGO_PKG_VERSION"))),
        system,
        rom: rom.as_ref().map(|(entry, _)| entry.clone()),
        data: None,
        disc: Some(DiscEntry {
            data: disc_data,
            toc: game
                .toc
                .tracks
                .iter()
                .map(|t| TocEntry {
                    number: t.number,
                    kind: if t.kind == TrackKind::Audio { TocTrackType::Audio } else { TocTrackType::Data },
                    start: t.start,
                    end: t.end,
                    pregap: pregap_of(t),
                })
                .collect(),
            end: game.toc.end,
        }),
        tracks: encoded.iter().map(|t| t.entry.clone()).collect(),
        media: Media::default(),
    };
    manifest.validate()?;

    check(cancel)?;
    progress(Progress::Writing);
    {
        let file = File::create(partial).with_context(|| format!("can't create {}", partial.display()))?;
        let mut zip = ZipWriter::new(std::io::BufWriter::new(file));
        let stored = |large: bool| {
            SimpleFileOptions::default()
                .compression_method(CompressionMethod::Stored)
                .last_modified_time(zip::DateTime::default())
                .large_file(large)
        };
        const LARGE: u64 = 0xF000_0000;
        zip.start_file(MANIFEST_PATH, stored(false))?;
        zip.write_all(serde_json::to_string_pretty(&manifest)?.as_bytes())?;
        if let Some((entry, bytes)) = &rom {
            zip.start_file(&entry.path, stored(false))?;
            zip.write_all(bytes)?;
        }
        if let Some(d) = &manifest.disc.as_ref().unwrap().data {
            let data_len = std::fs::metadata(&data_file)?.len();
            zip.start_file(&d.path, stored(data_len >= LARGE))?;
            let mut input = BufReader::new(File::open(&data_file)?);
            match d.codec {
                DataCodec::ZstdSeekable => {
                    progress(Progress::Data { done: 0, total: data_len });
                    seekable::compress_with(input, &mut zip, opts.zstd_level, seekable::DEFAULT_FRAME_SIZE, |done| {
                        check(cancel)?;
                        progress(Progress::Data { done, total: data_len });
                        Ok(())
                    })?;
                }
                DataCodec::Raw => {
                    std::io::copy(&mut input, &mut zip)?;
                }
            }
            if let Some(x) = &d.exceptions {
                zip.start_file(&x.path, stored(false))?;
                zip.write_all(&exception_bytes)?;
            }
        }
        for t in &encoded {
            check(cancel)?;
            zip.start_file(&t.entry.path, stored(t.len >= LARGE))?;
            let copied = std::io::copy(&mut File::open(&t.file)?, &mut zip)?;
            if copied != t.len {
                bail!("track {} changed size on disk while packing", t.entry.number);
            }
        }
        zip.finish()?.flush()?;
    }

    check(cancel)?;
    progress(Progress::Verifying);
    crate::verify::verify(partial).map_err(|e| e.context(VerifyFailed))?;
    std::fs::rename(partial, output)?;

    Ok(PackReport {
        output: output.to_path_buf(),
        original_bytes: game.source_bytes(),
        packed_bytes: std::fs::metadata(output)?.len(),
        tracks: encoded.len(),
        also_written: Vec::new(),
    })
}
