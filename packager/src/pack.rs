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
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Preset {
    /// Ogg Vorbis q4: smallest, for handhelds (~55 MB per hour of music)
    Handheld,
    /// Ogg Vorbis q6: higher quality (~90 MB per hour)
    Balanced,
    /// FLAC: lossless (~300–380 MB per hour)
    Archival,
}

impl Preset {
    fn codec(self) -> AudioCodec {
        match self {
            Preset::Handheld | Preset::Balanced => AudioCodec::Vorbis,
            Preset::Archival => AudioCodec::Flac,
        }
    }

    fn vorbis_quality(self) -> f32 {
        match self {
            Preset::Handheld => 0.4,
            _ => 0.6,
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

pub struct PackReport {
    pub output: PathBuf,
    pub original_bytes: u64,
    pub packed_bytes: u64,
    pub tracks: usize,
}

struct EncodedTrack {
    entry: TrackEntry,
    bytes: Vec<u8>,
}

pub fn pack(input: &Path, output: &Path, opts: &PackOptions) -> Result<PackReport> {
    let folder = MsuFolder::scan(input)?;
    eprintln!(
        "Found {} with {} track(s){}",
        folder.rom.file_name().unwrap().to_string_lossy(),
        folder.tracks.len(),
        if folder.data.is_some() { " and a data file" } else { "" }
    );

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

    // Tracks: encode in parallel. Results are kept in memory until written.
    // TODO: spill to temp files so very large archival packs don't need lots of RAM.
    let codec = opts.audio.unwrap_or_else(|| opts.preset.codec());
    let quality = opts.preset.vorbis_quality();
    let encoded: Vec<EncodedTrack> = folder
        .tracks
        .par_iter()
        .map(|(number, path)| -> Result<EncodedTrack> {
            let mut track = PcmTrack::read(path)?;
            let frames = track.frames();
            let track_codec = if frames == 0 { AudioCodec::Pcm } else { codec };
            if frames > 0 && track.loop_start >= frames {
                eprintln!(
                    "warning: track {number}: loop point {} is past the end ({frames} frames); using 0",
                    track.loop_start
                );
                track.loop_start = 0;
            }
            let bytes = audio::encode(&track, track_codec, quality, *number as i32)
                .with_context(|| format!("encoding track {number}"))?;
            let source_len = std::fs::metadata(path)?.len();
            eprintln!(
                "  track {number:>3}: {:>8} -> {:>8}  ({})",
                human(source_len),
                human(bytes.len() as u64),
                track_codec.extension()
            );
            Ok(EncodedTrack {
                entry: TrackEntry {
                    number: *number,
                    path: format!("tracks/{number}.{}", track_codec.extension()),
                    codec: track_codec,
                    samples: frames,
                    loop_start: track.loop_start,
                    audio_sha1: Some(audio_sha1(track.samples.iter().copied())),
                },
                bytes,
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
        rom: rom_entry,
        data: data_entry,
        tracks: encoded.iter().map(|t| t.entry.clone()).collect(),
    };
    manifest.validate()?;

    // Write to a temporary name; it only becomes the real output after verifying.
    let partial = output.with_extension("hive.partial");
    {
        let file = File::create(&partial).with_context(|| format!("can't create {}", partial.display()))?;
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

        if let (Some(entry), Some(path)) = (&manifest.data, &folder.data) {
            zip.start_file(&entry.path, stored(entry.size >= LARGE))?;
            let mut input = BufReader::new(File::open(path)?);
            match entry.codec {
                DataCodec::ZstdSeekable => {
                    eprintln!("Compressing data file ({})...", human(entry.size));
                    seekable::compress(input, &mut zip, opts.zstd_level, seekable::DEFAULT_FRAME_SIZE)?;
                }
                DataCodec::Raw => {
                    std::io::copy(&mut input, &mut zip)?;
                }
            }
        }

        for t in &encoded {
            zip.start_file(&t.entry.path, stored(t.bytes.len() as u64 >= LARGE))?;
            zip.write_all(&t.bytes)?;
        }
        zip.finish()?.flush()?;
    }

    eprintln!("Verifying...");
    crate::verify::verify(&partial).context("the new pack failed verification (left as .hive.partial)")?;
    std::fs::rename(&partial, output)?;

    Ok(PackReport {
        output: output.to_path_buf(),
        original_bytes,
        packed_bytes: std::fs::metadata(output)?.len(),
        tracks: encoded.len(),
    })
}

fn hash_file(path: &Path) -> Result<(u64, String)> {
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
    if u == 0 { format!("{bytes} B") } else { format!("{v:.1} {}", UNITS[u]) }
}
