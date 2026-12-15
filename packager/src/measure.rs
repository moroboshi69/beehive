//! Measuring how small a game's music and data get, from short samples, for the app's
//! size estimates: about 20 seconds of music (5 seconds from the middle of up to four
//! tracks) encoded at every quality step, and a few slices of its data compressed with
//! zstd. Takes a second or two instead of compressing the whole game.

use crate::disc::{DiscReader, TrackKind};
use crate::game::Game;
use crate::msu::{PcmTrack, SAMPLE_RATE};
use crate::pack::{Cancelled, Preset};
use crate::{audio, discgame::DiscGame, msu::MsuFolder};
use anyhow::{Context, Result};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};

/// What measuring found.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Measured {
    /// Bytes per second of music at each quality step. For games whose core can't play
    /// FLAC, Lossless is the High figure (that's what they're packed at).
    pub audio_rates: BTreeMap<Preset, f64>,
    /// The share of the data file (or the disc's data) left after zstd, if there is data.
    pub data_ratio: Option<f64>,
    /// Seconds of music the rates were measured on.
    pub sample_seconds: f64,
}

/// Seconds taken from each track.
const PIECE_SECONDS: u64 = 5;
/// Tracks sampled at most.
const PIECES: usize = 4;
/// Data slices compressed, and their size.
const SLICES: u64 = 8;
const SLICE_BYTES: u64 = 256 * 1024;
/// zstd level, as packing uses.
const ZSTD_LEVEL: i32 = 19;

pub fn measure(game: &Game, cancel: &AtomicBool) -> Result<Measured> {
    let check = || if cancel.load(Ordering::Relaxed) { Err(anyhow::Error::new(Cancelled)) } else { Ok(()) };
    let (samples, data, no_flac) = match game {
        Game::Msu1(g) => (msu_sample(g, &check)?, msu_data(g)?, false),
        Game::MsuMd(g) | Game::SegaCd(g) | Game::PceCd(g) | Game::Saturn(g) => (disc_sample(g, &check)?, disc_data(g, &check)?, true),
        Game::ChdOnly(_) | Game::Psp(_) => anyhow::bail!("{} is only made into a .chd, so there's nothing to measure", game.name()),
    };
    check()?;
    let seconds = samples.len() as f64 / 2.0 / SAMPLE_RATE as f64;

    let mut audio_rates = BTreeMap::new();
    if seconds > 0.0 {
        let track = PcmTrack { loop_start: 0, samples, stray_bytes: 0 };
        let steps: Vec<Preset> = Preset::ALL.into_iter().filter(|p| !(no_flac && *p == Preset::Archival)).collect();
        let sizes = steps
            .par_iter()
            .map(|p| {
                check()?;
                Ok((*p, audio::encode(&track, p.codec(), p.vorbis_quality(), 1)?.len()))
            })
            .collect::<Result<Vec<_>>>()?;
        for (p, len) in sizes {
            audio_rates.insert(p, len as f64 / seconds);
        }
        if no_flac {
            audio_rates.insert(Preset::Archival, audio_rates[&Preset::High]);
        }
    }

    let data_ratio = if data.is_empty() {
        None
    } else {
        let packed = data
            .par_iter()
            .map(|s| {
                check()?;
                Ok(zstd::bulk::compress(s, ZSTD_LEVEL)?.len())
            })
            .collect::<Result<Vec<_>>>()?;
        let raw: usize = data.iter().map(|s| s.len()).sum();
        Some(packed.iter().sum::<usize>() as f64 / raw.max(1) as f64)
    };
    check()?;
    Ok(Measured { audio_rates, data_ratio, sample_seconds: seconds })
}

/// About 20 seconds of a game's music (5 seconds from the middle of up to four tracks)
/// as it sounds at `preset` once compressed (encoded, then decoded again), or as it is
/// with None: interleaved stereo at 44.1 kHz. For the app's "hear it" buttons.
pub fn preview(game: &Game, preset: Option<Preset>, cancel: &AtomicBool) -> Result<Vec<i16>> {
    let check = || if cancel.load(Ordering::Relaxed) { Err(anyhow::Error::new(Cancelled)) } else { Ok(()) };
    let samples = match game {
        Game::Msu1(g) => msu_sample(g, &check)?,
        Game::MsuMd(g) | Game::SegaCd(g) | Game::PceCd(g) | Game::Saturn(g) => disc_sample(g, &check)?,
        Game::ChdOnly(_) | Game::Psp(_) => anyhow::bail!("{} is only made into a .chd, so its music isn't recompressed", game.name()),
    };
    anyhow::ensure!(!samples.is_empty(), "this game has no music");
    let Some(p) = preset else { return Ok(samples) };
    let track = PcmTrack { loop_start: 0, samples, stray_bytes: 0 };
    let bytes = audio::encode(&track, p.codec(), p.vorbis_quality(), 1)?;
    check()?;
    crate::hive::decode(&bytes, p.codec())
}

/// Up to `PIECES` items spread through `n`: their indices.
fn spread(n: usize) -> Vec<usize> {
    let k = n.min(PIECES);
    (0..k).map(|i| (i * n + n / 2) / k.max(1)).map(|i| i.min(n.saturating_sub(1))).collect()
}

fn msu_sample(g: &MsuFolder, check: &dyn Fn() -> Result<()>) -> Result<Vec<i16>> {
    let mut samples = Vec::new();
    for i in spread(g.tracks.len()) {
        check()?;
        let path = &g.tracks[i].1;
        let mut f = File::open(path).with_context(|| format!("can't read {}", path.display()))?;
        let frames = f.metadata()?.len().saturating_sub(8) / 4;
        let want = (PIECE_SECONDS * SAMPLE_RATE as u64).min(frames);
        let from = (frames - want) / 2;
        f.seek(SeekFrom::Start(8 + from * 4))?;
        let mut bytes = vec![0u8; (want * 4) as usize];
        f.read_exact(&mut bytes).with_context(|| format!("can't read {}", path.display()))?;
        samples.extend(bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])));
    }
    Ok(samples)
}

fn msu_data(g: &MsuFolder) -> Result<Vec<Vec<u8>>> {
    let Some(path) = &g.data else { return Ok(Vec::new()) };
    let mut f = File::open(path).with_context(|| format!("can't read {}", path.display()))?;
    let len = f.metadata()?.len();
    let mut slices = Vec::new();
    for at in slice_starts(len) {
        f.seek(SeekFrom::Start(at))?;
        let mut buf = vec![0u8; SLICE_BYTES.min(len - at) as usize];
        f.read_exact(&mut buf)?;
        slices.push(buf);
    }
    Ok(slices)
}

/// Where the data slices start in `len` bytes, spread evenly.
fn slice_starts(len: u64) -> Vec<u64> {
    if len == 0 {
        return Vec::new();
    }
    if len <= SLICES * SLICE_BYTES {
        return (0..len).step_by(SLICE_BYTES as usize).collect();
    }
    (0..SLICES).map(|i| i * (len - SLICE_BYTES) / (SLICES - 1)).collect()
}

fn disc_sample(g: &DiscGame, check: &dyn Fn() -> Result<()>) -> Result<Vec<i16>> {
    let tracks: Vec<_> = g.toc.audio_tracks().collect();
    let mut samples = Vec::new();
    if tracks.is_empty() {
        return Ok(samples);
    }
    let mut reader = DiscReader::open(&g.toc)?;
    let per_piece = PIECE_SECONDS * 75;
    for i in spread(tracks.len()) {
        check()?;
        let t = tracks[i];
        let want = per_piece.min(t.sectors());
        let from = t.start + (t.sectors() - want) / 2;
        for lba in from..from + want {
            let s = reader.sector(t, lba)?;
            samples.extend(s.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])));
        }
    }
    Ok(samples)
}

fn disc_data(g: &DiscGame, check: &dyn Fn() -> Result<()>) -> Result<Vec<Vec<u8>>> {
    let tracks: Vec<_> = g.toc.data_tracks().collect();
    let total: u64 = tracks.iter().map(|t| t.sectors()).sum();
    if total == 0 {
        return Ok(Vec::new());
    }
    let mut reader = DiscReader::open(&g.toc)?;
    let per_slice = SLICE_BYTES / 2048;
    let mut slices = Vec::new();
    for at in slice_starts(total * 2048) {
        check()?;
        let mut buf = Vec::with_capacity(SLICE_BYTES as usize);
        // Sector `n` of all the data tracks, end to end.
        let mut n = at / 2048;
        while buf.len() < SLICE_BYTES as usize && n < total {
            let (mut rest, mut t) = (n, tracks[0]);
            for x in &tracks {
                if rest < x.sectors() {
                    t = x;
                    break;
                }
                rest -= x.sectors();
            }
            let s = reader.sector(t, t.start + rest)?;
            let user = match t.kind {
                TrackKind::Data { sector_size: 2048, .. } => &s[..2048],
                TrackKind::Data { mode: 2, .. } => &s[24..2072],
                _ => &s[16..2064],
            };
            buf.extend_from_slice(user);
            n += 1;
            if buf.len() as u64 >= per_slice * 2048 {
                break;
            }
        }
        slices.push(buf);
    }
    Ok(slices)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measure_folder(dir: &std::path::Path, cancel: &AtomicBool) -> Result<Measured> {
        measure(&Game::Msu1(MsuFolder::scan(dir)?), cancel)
    }

    fn game(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("beehive-measure-{name}-{}", std::process::id()));
        crate::testpack::generate(&dir).unwrap();
        dir
    }

    #[test]
    fn better_quality_measures_bigger() {
        let dir = game("rates");
        let m = measure_folder(&dir, &AtomicBool::new(false)).unwrap();
        // Tracks of 6, 3, 10 and 1 s: 5 + 3 + 5 + 1 seconds sampled.
        assert!((m.sample_seconds - 14.0).abs() < 0.01, "{}", m.sample_seconds);
        // Test tones don't grow at every Vorbis step the way music does, but the ends do.
        let r: Vec<f64> = Preset::ALL.iter().map(|p| m.audio_rates[p]).collect();
        assert!(r[0] < r[5] && r[5] * 1.5 < r[6], "{r:?}");
        let ratio = m.data_ratio.unwrap();
        assert!(ratio > 0.0 && ratio < 1.0, "{ratio}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn measuring_stops_when_cancelled() {
        let dir = game("cancel");
        let e = measure_folder(&dir, &AtomicBool::new(true)).unwrap_err();
        assert!(e.downcast_ref::<Cancelled>().is_some(), "{e:#}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn slices_spread_over_the_data() {
        assert!(slice_starts(0).is_empty());
        assert_eq!(slice_starts(100), vec![0]);
        let s = slice_starts(100 << 20);
        assert_eq!(s.len(), 8);
        assert_eq!(s[0], 0);
        assert_eq!(s[7], (100 << 20) - SLICE_BYTES);
        assert_eq!(spread(2), vec![0, 1]);
        assert_eq!(spread(20).len(), 4);
    }
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    /// The preview is the same music, about as long, once encoded and decoded again.
    #[test]
    fn preview_round_trips() {
        let fx = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test-segacd.chd");
        let game = Game::open(&fx).unwrap();
        let stop = AtomicBool::new(false);
        let original = preview(&game, None, &stop).unwrap();
        let small = preview(&game, Some(Preset::Smallest), &stop).unwrap();
        assert!(!original.is_empty());
        let (a, b) = (original.len() as f64, small.len() as f64);
        assert!((a - b).abs() / a < 0.05, "{a} vs {b}");
    }
}
