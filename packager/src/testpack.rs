//! Generates a small synthetic MSU-1 game folder for testing.
//! It is NOT a real game: the "ROM" is filler bytes and the tracks are test tones.

use crate::msu::SAMPLE_RATE;
use anyhow::Result;
use std::path::Path;

pub const BASE_NAME: &str = "beehive-test";

pub fn generate(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;

    // Fake ROM: 256 KiB, mostly zeros, with a label so nobody mistakes it for a game.
    let mut rom = vec![0u8; 256 * 1024];
    let label = b"BEEHIVE TEST PACK - NOT A REAL SNES ROM";
    rom[..label.len()].copy_from_slice(label);
    std::fs::write(dir.join(format!("{BASE_NAME}.sfc")), rom)?;

    // Fake data file: 3 MiB of tile-like patterns with some noise, a bit like FMV data.
    let mut data = Vec::with_capacity(3 << 20);
    let mut rng = 0x1234_5678u32;
    while data.len() < 3 << 20 {
        let frame = (data.len() / 8192) as u8;
        for i in 0..8192u32 {
            rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let byte = if rng >> 28 == 0 { (rng >> 16) as u8 } else { (i as u8 & 0x3C) ^ frame };
            data.push(byte);
        }
    }
    std::fs::write(dir.join(format!("{BASE_NAME}.msu")), data)?;

    // Tracks (number, seconds, frequencies in Hz, loop start in seconds).
    // Track numbers have gaps on purpose, like real packs.
    let tracks: [(u16, f64, &[f64], f64); 4] = [
        (1, 6.0, &[440.0], 1.0),
        (2, 3.0, &[660.0], 0.0),
        (4, 10.0, &[261.6, 329.6, 392.0], 2.5),
        (7, 1.0, &[880.0], 0.0),
    ];
    for (number, seconds, freqs, loop_s) in tracks {
        let frames = (seconds * SAMPLE_RATE as f64) as u32;
        let loop_start = (loop_s * SAMPLE_RATE as f64) as u32;
        let mut pcm = Vec::with_capacity(8 + frames as usize * 4);
        pcm.extend_from_slice(b"MSU1");
        pcm.extend_from_slice(&loop_start.to_le_bytes());
        for n in 0..frames {
            let t = n as f64 / SAMPLE_RATE as f64;
            let v: f64 = freqs.iter().map(|f| (t * f * std::f64::consts::TAU).sin()).sum::<f64>() / freqs.len() as f64;
            let left = (v * 0.3 * 32767.0) as i16;
            let right = (v * 0.25 * 32767.0) as i16;
            pcm.extend_from_slice(&left.to_le_bytes());
            pcm.extend_from_slice(&right.to_le_bytes());
        }
        std::fs::write(dir.join(format!("{BASE_NAME}-{number}.pcm")), pcm)?;
    }
    Ok(())
}
