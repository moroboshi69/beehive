//! Reading an ordinary MSU-1 game folder: `game.sfc`, `game.msu`, `game-N.pcm`.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

/// Bytes per sample frame: 2 channels × 16 bits.
pub const FRAME_BYTES: usize = 4;
pub const SAMPLE_RATE: u32 = 44_100;
pub const CHANNELS: u8 = 2;
const PCM_MAGIC: &[u8; 4] = b"MSU1";
const PCM_HEADER: usize = 8;

/// A folder holding one MSU-1 game.
#[derive(Debug)]
pub struct MsuFolder {
    /// File name shared by every file, e.g. `game` for `game.sfc`.
    pub base_name: String,
    pub rom: PathBuf,
    pub data: Option<PathBuf>,
    /// Tracks sorted by number.
    pub tracks: Vec<(u16, PathBuf)>,
    /// Things worth telling the user that don't stop packing.
    pub warnings: Vec<String>,
}

impl MsuFolder {
    pub fn scan(dir: &Path) -> Result<Self> {
        let mut roms = Vec::new();
        let mut files = Vec::new();
        for entry in std::fs::read_dir(dir).with_context(|| format!("can't read {}", dir.display()))? {
            let path = entry?.path();
            if !path.is_file() {
                continue;
            }
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            if ext == "sfc" || ext == "smc" {
                roms.push(path.clone());
            }
            files.push(path);
        }
        let rom = match roms.len() {
            0 => bail!("no .sfc or .smc ROM found in {}", dir.display()),
            1 => roms.remove(0),
            _ => bail!(
                "more than one ROM in {}: {}",
                dir.display(),
                roms.iter().map(|p| p.file_name().unwrap().to_string_lossy()).collect::<Vec<_>>().join(", ")
            ),
        };
        let base_name = rom.file_stem().unwrap().to_string_lossy().into_owned();

        let mut data = None;
        let mut tracks = Vec::new();
        let mut warnings = Vec::new();
        let prefix = format!("{base_name}-");
        for path in &files {
            let name = path.file_name().unwrap().to_string_lossy();
            let Some(stem) = name.strip_suffix(".pcm").or_else(|| name.strip_suffix(".PCM")) else {
                if name.eq_ignore_ascii_case(&format!("{base_name}.msu")) {
                    data = Some(path.clone());
                }
                continue;
            };
            let Some(num) = stem.strip_prefix(&prefix) else { continue };
            match num.parse::<u16>() {
                Ok(n) => tracks.push((n, path.clone())),
                Err(_) => warnings.push(format!("skipping {name}: not a valid track number")),
            }
        }
        tracks.sort_by_key(|(n, _)| *n);

        let stray_pcm = files.iter().any(|p| {
            p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pcm"))
                && !tracks.iter().any(|(_, t)| t == p)
        });
        if stray_pcm {
            warnings.push(format!(
                "some .pcm files don't match the ROM name \"{base_name}-N.pcm\" and were ignored"
            ));
        }

        Ok(Self { base_name, rom, data, tracks, warnings })
    }
}

/// One decoded MSU-1 `.pcm` track.
pub struct PcmTrack {
    pub loop_start: u64,
    /// Interleaved signed 16-bit samples (L, R, L, R, ...).
    pub samples: Vec<i16>,
    /// Bytes after the last whole sample frame, dropped when parsing.
    pub stray_bytes: usize,
}

impl PcmTrack {
    pub fn frames(&self) -> u64 {
        (self.samples.len() / 2) as u64
    }

    pub fn read(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("can't read {}", path.display()))?;
        Self::parse(&bytes).with_context(|| format!("bad MSU-1 audio file {}", path.display()))
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < PCM_HEADER || &bytes[..4] != PCM_MAGIC {
            bail!("missing the \"MSU1\" header");
        }
        let loop_start = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as u64;
        let mut body = &bytes[PCM_HEADER..];
        let stray_bytes = body.len() % FRAME_BYTES;
        body = &body[..body.len() - stray_bytes];
        let samples = body.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        Ok(Self { loop_start, samples, stray_bytes })
    }

    /// The original file bytes (header + audio), as stored for the `pcm` codec.
    pub fn to_pcm_file(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(PCM_HEADER + self.samples.len() * 2);
        out.extend_from_slice(PCM_MAGIC);
        out.extend_from_slice(&(self.loop_start as u32).to_le_bytes());
        for s in &self.samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }
}

/// SHA-1 of interleaved samples as s16le bytes (the manifest's `audio_sha1`).
pub fn audio_sha1(samples: impl IntoIterator<Item = i16>) -> String {
    use sha1::{Digest, Sha1};
    let mut h = Sha1::new();
    let mut buf = Vec::with_capacity(64 * 1024);
    for s in samples {
        buf.extend_from_slice(&s.to_le_bytes());
        if buf.len() >= 64 * 1024 {
            h.update(&buf);
            buf.clear();
        }
    }
    h.update(&buf);
    hex::encode(h.finalize())
}
