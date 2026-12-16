//! Building a `.hive` file from an MSU-1 game folder (SPEC.md §7).

use crate::manifest::*;
use crate::msu::{audio_sha1, MsuFolder, PcmTrack};
use crate::{audio, seekable};
use anyhow::{Context, Result};
use rayon::prelude::*;
use sha1::{Digest, Sha1};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// How the audio is stored: six Ogg Vorbis quality steps, smallest first, then lossless
/// FLAC. Sizes are per hour of CD-quality stereo music, measured on game soundtracks.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, clap::ValueEnum, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    /// Ogg Vorbis q-1: the smallest packs; music sounds muffled (~20 MB per hour)
    Smallest,
    /// Ogg Vorbis q1 (~34 MB per hour)
    Tiny,
    /// Ogg Vorbis q2 (~41 MB per hour)
    Small,
    /// Ogg Vorbis q4: the default, good on a handheld (~55 MB per hour)
    Handheld,
    /// Ogg Vorbis q6: higher quality (~80 MB per hour)
    Balanced,
    /// Ogg Vorbis q8: near transparent (~107 MB per hour)
    High,
    /// FLAC: lossless (~300–380 MB per hour)
    #[value(alias = "lossless")]
    Archival,
}

impl Preset {
    /// Every step, smallest first.
    pub const ALL: [Preset; 7] = [
        Preset::Smallest,
        Preset::Tiny,
        Preset::Small,
        Preset::Handheld,
        Preset::Balanced,
        Preset::High,
        Preset::Archival,
    ];

    pub(crate) fn codec(self) -> AudioCodec {
        match self {
            Preset::Archival => AudioCodec::Flac,
            _ => AudioCodec::Vorbis,
        }
    }

    /// libvorbis quality, -0.1 to 1.0 (q-1 to q10).
    pub(crate) fn vorbis_quality(self) -> f32 {
        match self {
            Preset::Smallest => -0.1,
            Preset::Tiny => 0.1,
            Preset::Small => 0.2,
            Preset::Handheld => 0.4,
            Preset::Balanced => 0.6,
            Preset::High | Preset::Archival => 0.8,
        }
    }

    /// The best step that is Ogg Vorbis: what a FLAC choice becomes for a game whose core
    /// can't play FLAC (Genesis Plus GX).
    pub fn without_flac(self) -> Preset {
        if self == Preset::Archival {
            Preset::High
        } else {
            self
        }
    }

    /// The name shown to people.
    pub fn label(self) -> &'static str {
        match self {
            Preset::Smallest => "Smallest",
            Preset::Tiny => "Tiny",
            Preset::Small => "Small",
            Preset::Handheld => "Handheld",
            Preset::Balanced => "Balanced",
            Preset::High => "High",
            Preset::Archival => "Lossless",
        }
    }
}

pub struct PackOptions {
    pub preset: Preset,
    /// Overrides the preset's audio codec (e.g. `pcm` for uncompressed test packs).
    pub audio: Option<AudioCodec>,
    /// How to store the data file.
    pub data: DataCodec,
    pub zstd_level: i32,
    pub title: Option<String>,
}

#[derive(Debug)]
pub struct PackReport {
    pub output: PathBuf,
    pub original_bytes: u64,
    pub packed_bytes: u64,
    pub tracks: usize,
    /// Files written beside `output` (an MSU-MD game's ROM, copied next to its `.chd`).
    pub also_written: Vec<PathBuf>,
}

/// What a game is made into: a `.hive` pack, or a `.chd` CD image (disc games).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    #[default]
    Hive,
    Chd,
}

impl OutputFormat {
    pub fn extension(self) -> &'static str {
        match self {
            OutputFormat::Hive => "hive",
            OutputFormat::Chd => "chd",
        }
    }
}

/// What `pack_with` is doing, for a progress display. Track events arrive from worker
/// threads in whatever order tracks finish.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Progress {
    /// The folder was scanned.
    Found { rom: String, tracks: usize, has_data: bool },
    /// Something worth telling the user that doesn't stop packing.
    Warning { message: String },
    /// How far reading and encoding the game has got: `done` of `total` bytes, each audio
    /// track's counted once as it is read and once as it is encoded, and a disc's data as it
    /// is unpacked. Arrives as it moves, at most a thousand times a game, from worker threads.
    Work { done: u64, total: u64 },
    /// One track finished encoding; `done` of `total` are finished.
    Track { number: u16, source_bytes: u64, packed_bytes: u64, codec: String, done: usize, total: usize },
    /// The data file is being compressed: `done` of `total` bytes.
    Data { done: u64, total: u64 },
    /// Writing the pack.
    Writing,
    /// Reading the new pack back to check it.
    Verifying,
}

/// Adds up the bytes read and encoded across worker threads, for [`Progress::Work`]: says so
/// each time another thousandth of the total is done.
pub(crate) struct Tally<'a> {
    done: AtomicU64,
    /// The thousandths said so far: under a lock, so what is said only ever counts up,
    /// whichever thread gets there first
    shown: std::sync::Mutex<u64>,
    total: u64,
    progress: &'a (dyn Fn(Progress) + Sync),
}

impl<'a> Tally<'a> {
    pub(crate) fn new(total: u64, progress: &'a (dyn Fn(Progress) + Sync)) -> Tally<'a> {
        progress(Progress::Work { done: 0, total });
        Tally { done: AtomicU64::new(0), shown: std::sync::Mutex::new(0), total, progress }
    }

    fn step(&self, done: u64) -> u64 {
        if self.total == 0 { 1000 } else { done * 1000 / self.total }
    }

    pub(crate) fn add(&self, bytes: u64) {
        // A data track read twice (kept raw after all) can go past the total
        let done = (self.done.fetch_add(bytes, Ordering::Relaxed) + bytes).min(self.total);
        let mut shown = self.shown.lock().unwrap_or_else(|e| e.into_inner());
        if self.step(done) <= *shown {
            return;
        }
        // The count now, under the lock: never less than one said before
        let done = self.done.load(Ordering::Relaxed).min(self.total);
        *shown = self.step(done);
        (self.progress)(Progress::Work { done, total: self.total });
    }
}

/// The error `pack_with` returns when its cancel flag is set. Nothing is left behind.
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// A track encoded and waiting on disk to go into the pack.
struct EncodedTrack {
    entry: TrackEntry,
    file: PathBuf,
    len: u64,
}

/// Where encoded tracks wait until the pack is written: a folder next to the output
/// (`Game.hive.tracks`), so a big archival pack doesn't have to fit in memory. It goes
/// away when this is dropped, whether packing worked, failed or was cancelled.
pub(crate) struct TrackDir(pub(crate) PathBuf);

impl TrackDir {
    pub(crate) fn create(output: &Path) -> Result<Self> {
        let dir = track_dir(output);
        let _ = std::fs::remove_dir_all(&dir); // left over from a crash
        std::fs::create_dir_all(&dir).with_context(|| format!("can't create {}", dir.display()))?;
        Ok(TrackDir(dir))
    }
}

impl Drop for TrackDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The folder where encoded tracks for `output` wait while it's being packed.
pub fn track_dir(output: &Path) -> PathBuf {
    output.with_extension("hive.tracks")
}

/// Packs a folder, printing progress to stderr (the command-line tool's output).
pub fn pack(input: &Path, output: &Path, opts: &PackOptions) -> Result<PackReport> {
    let data_started = AtomicBool::new(false);
    let print = |p: Progress| match p {
        Progress::Found { rom, tracks, has_data } => {
            eprintln!("Found {rom} with {tracks} track(s){}", if has_data { " and a data file" } else { "" })
        }
        Progress::Warning { message } => eprintln!("warning: {message}"),
        Progress::Track { number, source_bytes, packed_bytes, codec, .. } => {
            eprintln!("  track {number:>3}: {:>8} -> {:>8}  ({codec})", human(source_bytes), human(packed_bytes))
        }
        Progress::Data { total, .. } => {
            if !data_started.swap(true, Ordering::Relaxed) {
                eprintln!("Compressing data file ({})...", human(total));
            }
        }
        Progress::Work { .. } | Progress::Writing => {}
        Progress::Verifying => eprintln!("Verifying..."),
    };
    pack_with(input, output, opts, &print, &AtomicBool::new(false))
}

/// Packs one game, given as an `.msu` file, a Mega Drive ROM or `.chd` (MSU-MD), or a
/// folder holding one game, reporting what
/// it's doing to `progress` (called from several threads) and stopping with
/// [`Cancelled`] soon after `cancel` is set. On cancel or any error before the pack is
/// written, no output file is left behind.
pub fn pack_with(
    input: &Path,
    output: &Path,
    opts: &PackOptions,
    progress: &(dyn Fn(Progress) + Sync),
    cancel: &AtomicBool,
) -> Result<PackReport> {
    crate::game::Game::open(input)?.pack(output, opts, progress, cancel)
}

/// Like [`pack_with`], for a game already found (e.g. by [`crate::msu::find_games`]).
pub fn pack_game(
    folder: &MsuFolder,
    output: &Path,
    opts: &PackOptions,
    progress: &(dyn Fn(Progress) + Sync),
    cancel: &AtomicBool,
) -> Result<PackReport> {
    let partial = output.with_extension("hive.partial");
    let result = pack_inner(folder, output, &partial, opts, progress, cancel);
    if let Err(e) = &result {
        // A pack that failed verification is kept for inspection; anything else is removed.
        if e.downcast_ref::<VerifyFailed>().is_none() {
            let _ = std::fs::remove_file(&partial);
        }
    }
    result
}

#[derive(Debug)]
pub(crate) struct VerifyFailed;

impl std::fmt::Display for VerifyFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the new pack failed verification (left as .hive.partial)")
    }
}

impl std::error::Error for VerifyFailed {}

pub(crate) fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(Cancelled.into())
    } else {
        Ok(())
    }
}

fn pack_inner(
    folder: &MsuFolder,
    output: &Path,
    partial: &Path,
    opts: &PackOptions,
    progress: &(dyn Fn(Progress) + Sync),
    cancel: &AtomicBool,
) -> Result<PackReport> {
    progress(Progress::Found {
        rom: folder.rom.file_name().unwrap().to_string_lossy().into_owned(),
        tracks: folder.tracks.len(),
        has_data: folder.data.is_some(),
    });
    for message in &folder.warnings {
        progress(Progress::Warning { message: message.clone() });
    }

    let mut original_bytes = 0u64;

    // ROM
    let rom_bytes = std::fs::read(&folder.rom).with_context(|| format!("can't read {}", folder.rom.display()))?;
    original_bytes += rom_bytes.len() as u64;
    let rom_ext = folder.rom.extension().unwrap().to_string_lossy().to_ascii_lowercase();
    let rom_entry = RomEntry { path: format!("rom.{rom_ext}"), sha1: hex::encode(Sha1::digest(&rom_bytes)) };

    // Data file: hash it now so the manifest can be written first.
    let data_entry = match &folder.data {
        Some(path) => {
            let (size, sha1) = hash_file(path)?;
            original_bytes += size;
            let entry_path = match opts.data {
                DataCodec::ZstdSeekable => "data.msu.zst",
                DataCodec::Raw => "data.msu",
            };
            Some(DataEntry { path: entry_path.into(), codec: opts.data, size, sha1 })
        }
        None => None,
    };

    // Tracks: encode in parallel, each straight to its own file in the track folder.
    let tracks_dir = TrackDir::create(output)?;
    let codec = opts.audio.unwrap_or_else(|| opts.preset.codec());
    let quality = opts.preset.vorbis_quality();
    let total = folder.tracks.len();
    let done = AtomicUsize::new(0);
    // Each track's file counted as it is read, its audio as it is encoded
    let sizes = folder.tracks.iter().map(|(_, path)| Ok(std::fs::metadata(path)?.len())).collect::<Result<Vec<u64>>>()?;
    let tally = Tally::new(sizes.iter().sum::<u64>() * 2, progress);
    let encoded: Vec<EncodedTrack> = folder
        .tracks
        .par_iter()
        .map(|(number, path)| -> Result<EncodedTrack> {
            check(cancel)?;
            let mut track = PcmTrack::read(path)?;
            let source_len = std::fs::metadata(path)?.len();
            tally.add(source_len);
            if track.stray_bytes > 0 {
                progress(Progress::Warning {
                    message: format!(
                        "track {number}: audio ends with {} stray byte(s); ignoring them",
                        track.stray_bytes
                    ),
                });
            }
            let frames = track.frames();
            let track_codec = if frames == 0 { AudioCodec::Pcm } else { codec };
            if frames > 0 && track.loop_start >= frames {
                progress(Progress::Warning {
                    message: format!(
                        "track {number}: loop point {} is past the end ({frames} frames); using 0",
                        track.loop_start
                    ),
                });
                track.loop_start = 0;
            }
            let file = tracks_dir.0.join(format!("{number}.{}", track_codec.extension()));
            // The track's audio is its file less its header: counted up to the file's size
            let audio_bytes = track.samples.len() as u64 * 2;
            let len = audio::encode_to_file(&track, track_codec, quality, *number as i32, &file, true, &|n| tally.add(n))
                .with_context(|| format!("encoding track {number}"))?;
            tally.add(source_len.saturating_sub(audio_bytes));
            let audio_sha1 = Some(audio_sha1(track.samples.iter().copied()));
            drop(track.samples);
            progress(Progress::Track {
                number: *number,
                source_bytes: source_len,
                packed_bytes: len,
                codec: track_codec.extension().to_string(),
                done: done.fetch_add(1, Ordering::Relaxed) + 1,
                total,
            });
            Ok(EncodedTrack {
                entry: TrackEntry {
                    number: *number,
                    path: format!("tracks/{number}.{}", track_codec.extension()),
                    codec: track_codec,
                    samples: frames,
                    loop_start: track.loop_start,
                    audio_sha1,
                },
                file,
                len,
            })
        })
        .collect::<Result<_>>()?;
    for (_, path) in &folder.tracks {
        original_bytes += std::fs::metadata(path)?.len();
    }

    let manifest = Manifest {
        format: FORMAT_ID.into(),
        version: FORMAT_VERSION,
        title: opts.title.clone().or_else(|| Some(folder.base_name.clone())),
        created_by: Some(format!("beehive {}", env!("CARGO_PKG_VERSION"))),
        system: System::Snes,
        rom: Some(rom_entry),
        data: data_entry,
        disc: None,
        tracks: encoded.iter().map(|t| t.entry.clone()).collect(),
        media: Media::default(),
    };
    manifest.validate()?;

    // Write to a temporary name; it only becomes the real output after verifying.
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

        zip.start_file(&manifest.rom.as_ref().expect("MSU-1 packs have a ROM").path, stored(false))?;
        zip.write_all(&rom_bytes)?;

        if let (Some(entry), Some(path)) = (&manifest.data, &folder.data) {
            zip.start_file(&entry.path, stored(entry.size >= LARGE))?;
            let mut input = BufReader::new(File::open(path)?);
            match entry.codec {
                DataCodec::ZstdSeekable => {
                    let total = entry.size;
                    progress(Progress::Data { done: 0, total });
                    seekable::compress_with(input, &mut zip, opts.zstd_level, seekable::DEFAULT_FRAME_SIZE, |done| {
                        check(cancel)?;
                        progress(Progress::Data { done, total });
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
                anyhow::bail!("track {} changed size on disk while packing", t.entry.number);
            }
            std::fs::remove_file(&t.file)?;
        }
        zip.finish()?.flush()?;
    }

    check(cancel)?;
    progress(Progress::Verifying);
    crate::verify::verify(partial).map_err(|e| e.context(VerifyFailed))?;
    std::fs::rename(partial, output)?;

    Ok(PackReport {
        output: output.to_path_buf(),
        original_bytes,
        packed_bytes: std::fs::metadata(output)?.len(),
        tracks: encoded.len(),
        also_written: Vec::new(),
    })
}

pub(crate) fn hash_file(path: &Path) -> Result<(u64, String)> {
    let mut f = BufReader::new(File::open(path).with_context(|| format!("can't open {}", path.display()))?);
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        size += n as u64;
    }
    Ok((size, hex::encode(h.finalize())))
}

/// Formats a byte count like "12.3 MB".
pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}
