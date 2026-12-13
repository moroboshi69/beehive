//! MSU-MD games (Sega Mega Drive): a cartridge ROM plus a CD image of the same name,
//! packed as a disc pack (SPEC.md §9).

use crate::disc::{self, TrackKind, FRAMES_PER_SECTOR};
use crate::manifest::*;
use crate::msu::{audio_sha1, PcmTrack};
use crate::pack::{check, PackOptions, PackReport, Progress, TrackDir, VerifyFailed};
use crate::audio;
use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use sha1::{Digest, Sha1};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// File extensions of Mega Drive cartridge ROMs that MSU-MD games come as.
pub const ROM_EXTENSIONS: [&str; 2] = ["md", "gen"];

/// One MSU-MD game: its ROM and the CD image beside it.
#[derive(Debug, Clone)]
pub struct MdGame {
    /// The game's name: the ROM's file name without extension.
    pub base_name: String,
    pub rom: PathBuf,
    pub chd: PathBuf,
    pub toc: disc::DiscToc,
}

impl MdGame {
    /// Opens the game whose ROM (`.md`/`.gen`) or CD image (`.chd`) is `path`.
    pub fn open(path: &Path) -> Result<MdGame> {
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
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
        let mut file = disc::open_chd(&chd)?;
        let toc = disc::read_toc(&mut file).with_context(|| format!("reading {}", chd.display()))?;
        if toc.audio_tracks().next().is_none() {
            bail!("{} has no audio tracks", chd.display());
        }
        Ok(MdGame { base_name: stem, rom, chd, toc })
    }

    /// Seconds of CD audio.
    pub fn audio_seconds(&self) -> f64 {
        self.toc.audio_tracks().map(|t| t.sectors()).sum::<u64>() as f64 / 75.0
    }

    /// Bytes on disk: ROM plus CD image.
    pub fn source_bytes(&self) -> u64 {
        [&self.rom, &self.chd].iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum()
    }
}

/// The file `stem.ext` in `dir`, matching the extension in any case.
fn sibling(dir: &Path, stem: &str, ext: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| {
        p.is_file()
            && p.file_stem().is_some_and(|s| s.to_string_lossy() == stem)
            && p.extension().is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case(ext))
    })
}

/// Does `path` look like an MSU-MD game's ROM (an `.md`/`.gen` with a `.chd` beside it)?
pub fn is_md_rom(path: &Path) -> bool {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    ROM_EXTENSIONS.contains(&ext.as_str())
        && path.file_stem().is_some_and(|stem| {
            sibling(crate::msu::folder_of(path), &stem.to_string_lossy(), "chd").is_some()
        })
}

/// Packs one MSU-MD game. Like [`crate::pack::pack_game`]: progress, cancel, and nothing
/// left behind unless the new pack fails verification (then it's kept as `.hive.partial`).
pub fn pack_md_game(
    game: &MdGame,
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

fn pack_inner(
    game: &MdGame,
    output: &Path,
    partial: &Path,
    opts: &PackOptions,
    progress: &(dyn Fn(Progress) + Sync),
    cancel: &AtomicBool,
) -> Result<PackReport> {
    let codec = opts.audio.unwrap_or_else(|| opts.preset.codec());
    if codec != AudioCodec::Vorbis {
        bail!("MSU-MD packs need Vorbis audio (handheld or balanced): Genesis Plus GX can't play {}", codec.extension());
    }
    let audio_tracks: Vec<&disc::CdTrack> = game.toc.audio_tracks().collect();
    progress(Progress::Found {
        rom: game.rom.file_name().unwrap().to_string_lossy().into_owned(),
        tracks: audio_tracks.len(),
        has_data: false,
    });

    let rom_bytes = std::fs::read(&game.rom).with_context(|| format!("can't read {}", game.rom.display()))?;
    let rom_ext = game.rom.extension().unwrap().to_string_lossy().to_ascii_lowercase();
    let rom_entry = RomEntry { path: format!("rom.{rom_ext}"), sha1: hex::encode(Sha1::digest(&rom_bytes)) };

    let tracks_dir = TrackDir::create(output)?;

    // Data track, if the disc has one, straight into a file.
    let data_file = tracks_dir.0.join("data.bin");
    let disc_data = match game.toc.data_track() {
        None => None,
        Some(data_track) => {
            let TrackKind::Data { sector_size, mode } = data_track.kind else { unreachable!("data_track is data") };
            let mut data_hash = Sha1::new();
            let mut out = BufWriter::new(File::create(&data_file)?);
            let mut chd = disc::open_chd(&game.chd)?;
            disc::read_data_track(&mut chd, data_track, |sector| {
                data_hash.update(sector);
                out.write_all(sector)?;
                Ok(())
            })?;
            out.flush()?;
            Some(DiscData {
                path: "disc/data.bin".into(),
                sector_size,
                mode,
                sectors: data_track.sectors(),
                sha1: hex::encode(data_hash.finalize()),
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
        system: System::Megadrive,
        rom: rom_entry,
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
        zip.start_file(&manifest.rom.path, stored(false))?;
        zip.write_all(&rom_bytes)?;
        if let Some(d) = &manifest.disc.as_ref().unwrap().data {
            let data_len = std::fs::metadata(&data_file)?.len();
            zip.start_file(&d.path, stored(data_len >= LARGE))?;
            std::io::copy(&mut File::open(&data_file)?, &mut zip)?;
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
