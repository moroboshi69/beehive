//! Disc games: a CD image packed as a disc pack (SPEC.md §9, §10).
//!
//! - MSU-MD (Sega Mega Drive): a cartridge ROM plus a CD image of the same name. The ROM
//!   goes in as-is; the disc's data track, if any, stays raw.
//! - Sega CD: a CD image alone, booted from its data track. The data track is compressed
//!   (zstd seekable), and raw Mode 1 sectors are trimmed to their user data first.
//!
//! In both, every CD audio track becomes Ogg Vorbis: Genesis Plus GX has no FLAC decoder.

use crate::audio;
use crate::disc::{self, TrackKind, FRAMES_PER_SECTOR};
use crate::manifest::*;
use crate::msu::{audio_sha1, PcmTrack};
use crate::pack::{check, PackOptions, PackReport, Progress, TrackDir, VerifyFailed};
use crate::seekable;
use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use sha1::{Digest, Sha1};
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// File extensions of Mega Drive cartridge ROMs that MSU-MD games come as.
pub const ROM_EXTENSIONS: [&str; 2] = ["md", "gen"];

/// One disc game: an MSU-MD game (`rom` is its cartridge) or a Sega CD game (no `rom`).
#[derive(Debug, Clone)]
pub struct DiscGame {
    /// The game's name: its files' name without extension.
    pub base_name: String,
    pub rom: Option<PathBuf>,
    pub chd: PathBuf,
    pub toc: disc::DiscToc,
}

impl DiscGame {
    /// Opens the MSU-MD game whose ROM (`.md`/`.gen`) or CD image (`.chd`) is `path`.
    pub fn open_md(path: &Path) -> Result<DiscGame> {
        let ext = extension(path);
        let stem = stem(path);
        let dir = crate::msu::folder_of(path);
        let (rom, chd) = if ext == "chd" {
            let rom = ROM_EXTENSIONS
                .iter()
                .find_map(|e| sibling(dir, &stem, e))
                .with_context(|| format!("no ROM named \"{stem}.md\" next to {}", path.display()))?;
            (rom, path.to_path_buf())
        } else if ROM_EXTENSIONS.contains(&ext.as_str()) {
            let chd = sibling(dir, &stem, "chd")
                .with_context(|| format!("no CD image named \"{stem}.chd\" next to {}", path.display()))?;
            (path.to_path_buf(), chd)
        } else {
            bail!("{} isn't a Mega Drive ROM (.md) or CD image (.chd)", path.display());
        };
        let toc = read_toc(&chd)?;
        if toc.audio_tracks().next().is_none() {
            bail!("{} has no audio tracks", chd.display());
        }
        Ok(DiscGame { base_name: stem, rom: Some(rom), chd, toc })
    }

    /// Opens the Sega CD game whose CD image is `path`: a `.chd` whose first track is a
    /// Sega CD data track.
    pub fn open_segacd(path: &Path) -> Result<DiscGame> {
        if extension(path) != "chd" {
            bail!("{} isn't a CD image (.chd)", path.display());
        }
        let toc = read_toc(path)?;
        if !is_segacd_disc(path, &toc)? {
            bail!("{} isn't a Sega CD disc (its first track isn't a Sega CD data track)", path.display());
        }
        Ok(DiscGame { base_name: stem(path), rom: None, chd: path.to_path_buf(), toc })
    }

    pub fn system(&self) -> System {
        if self.rom.is_some() {
            System::Megadrive
        } else {
            System::Megacd
        }
    }

    /// Seconds of CD audio.
    pub fn audio_seconds(&self) -> f64 {
        self.toc.audio_tracks().map(|t| t.sectors()).sum::<u64>() as f64 / 75.0
    }

    /// Bytes of user data in the data track (2048 per sector), 0 if there is none.
    pub fn data_bytes(&self) -> u64 {
        self.toc.data_track().map_or(0, |t| t.sectors() * 2048)
    }

    /// Bytes on disk: ROM (if any) plus CD image.
    pub fn source_bytes(&self) -> u64 {
        self.rom.iter().chain([&self.chd]).filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum()
    }
}

fn extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn read_toc(chd: &Path) -> Result<disc::DiscToc> {
    let mut file = disc::open_chd(chd)?;
    disc::read_toc(&mut file).with_context(|| format!("reading {}", chd.display()))
}

/// Does the disc's first track hold a Sega CD boot header ("SEGADISCSYSTEM")?
fn is_segacd_disc(chd: &Path, toc: &disc::DiscToc) -> Result<bool> {
    let Some(track) = toc.data_track() else { return Ok(false) };
    let TrackKind::Data { sector_size, .. } = track.kind else { return Ok(false) };
    let mut file = disc::open_chd(chd)?;
    let mut reader = disc::FrameReader::new(&mut file);
    let sector = reader.sector(track.first_frame)?;
    let user = if sector_size == 2048 { &sector[..16] } else { &sector[16..32] };
    Ok(user.starts_with(b"SEGADISCSYSTEM"))
}

/// The file `stem.ext` in `dir`, matching the extension in any case.
pub(crate) fn sibling(dir: &Path, stem: &str, ext: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| {
        p.is_file()
            && p.file_stem().is_some_and(|s| s.to_string_lossy() == stem)
            && p.extension().is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case(ext))
    })
}

/// Does `path` look like an MSU-MD game's ROM (an `.md`/`.gen` with a `.chd` beside it)?
pub fn is_md_rom(path: &Path) -> bool {
    ROM_EXTENSIONS.contains(&extension(path).as_str())
        && sibling(crate::msu::folder_of(path), &stem(path), "chd").is_some()
}

/// Is `path` a `.chd` with no Mega Drive ROM of the same name beside it (so not MSU-MD)?
pub fn is_lone_chd(path: &Path) -> bool {
    extension(path) == "chd"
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
fn write_data_track(game: &DiscGame, track: &disc::CdTrack, file: &Path, trim: bool) -> Result<(u32, u8, String)> {
    let TrackKind::Data { sector_size, mode } = track.kind else { unreachable!("data_track is data") };
    let trim = trim && sector_size == 2352 && mode == 1;
    let mut hash = Sha1::new();
    let mut out = BufWriter::new(File::create(file)?);
    let mut chd = disc::open_chd(&game.chd)?;
    let mut not_mode1 = false;
    disc::read_data_track(&mut chd, track, |sector| {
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
        return write_data_track(game, track, file, false);
    }
    Ok((if trim { 2048 } else { sector_size }, mode, hex::encode(hash.finalize())))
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
        let kind = if system == System::Megacd { "Sega CD" } else { "MSU-MD" };
        bail!("{kind} packs need Vorbis audio (any quality but lossless): Genesis Plus GX can't play {}", codec.extension());
    }
    let audio_tracks: Vec<&disc::CdTrack> = game.toc.audio_tracks().collect();
    let shown = game.rom.as_ref().unwrap_or(&game.chd);
    progress(Progress::Found {
        rom: shown.file_name().unwrap().to_string_lossy().into_owned(),
        tracks: audio_tracks.len(),
        has_data: system == System::Megacd,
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

    // Data track, if the disc has one, straight into a file. Sega CD data is compressed
    // later, while the pack is written.
    let data_file = tracks_dir.0.join("data.bin");
    let compress = system == System::Megacd;
    let disc_data = match game.toc.data_track() {
        None => None,
        Some(track) => {
            check(cancel)?;
            let (sector_size, mode, sha1) = write_data_track(game, track, &data_file, compress)?;
            Some(DiscData {
                path: if compress { "disc/data.zst".into() } else { "disc/data.bin".into() },
                codec: if compress { DataCodec::ZstdSeekable } else { DataCodec::Raw },
                sector_size,
                mode,
                sectors: track.sectors(),
                sha1,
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
            let mut chd = disc::open_chd(&game.chd)?;
            let samples = disc::read_audio_track(&mut chd, t)?;
            let number = u16::from(t.number);
            let track = PcmTrack { loop_start: 0, samples, stray_bytes: 0 };
            let sha = audio_sha1(track.samples.iter().copied());
            let file = tracks_dir.0.join(format!("{number}.{}", codec.extension()));
            let len = audio::encode_to_file(&track, codec, quality, i32::from(number), &file, false)
                .with_context(|| format!("encoding track {number}"))?;
            progress(Progress::Track {
                number,
                source_bytes: t.sectors() * 2352,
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
                    samples: t.sectors() * FRAMES_PER_SECTOR,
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
                })
                .collect(),
            end: game.toc.end,
        }),
        tracks: encoded.iter().map(|t| t.entry.clone()).collect(),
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
    })
}
