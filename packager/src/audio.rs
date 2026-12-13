//! Encoding tracks to FLAC / Ogg Vorbis, and decoding them again for verification.

use crate::manifest::AudioCodec;
use crate::msu::{PcmTrack, CHANNELS, SAMPLE_RATE};
use anyhow::{anyhow, bail, Context, Result};
use std::io::Cursor;
use std::num::{NonZeroU32, NonZeroU8};

/// Encodes one track. Returns the bytes to store in the pack.
pub fn encode(track: &PcmTrack, codec: AudioCodec, vorbis_quality: f32, serial: i32) -> Result<Vec<u8>> {
    match codec {
        AudioCodec::Pcm => Ok(track.to_pcm_file()),
        AudioCodec::Flac => encode_flac(track),
        AudioCodec::Vorbis => encode_vorbis(track, vorbis_quality, serial),
    }
}

fn encode_flac(track: &PcmTrack) -> Result<Vec<u8>> {
    use flacenc::component::BitRepr;
    use flacenc::error::Verify;

    let samples: Vec<i32> = track.samples.iter().map(|&s| s as i32).collect();
    let config = flacenc::config::Encoder::default()
        .into_verified()
        .map_err(|e| anyhow!("FLAC encoder config error: {e:?}"))?;
    let source = flacenc::source::MemSource::from_samples(&samples, CHANNELS as usize, 16, SAMPLE_RATE as usize);
    let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size)
        .map_err(|e| anyhow!("FLAC encode failed: {e:?}"))?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|e| anyhow!("FLAC write failed: {e:?}"))?;
    let mut bytes = sink.as_slice().to_vec();
    fix_flac_min_blocksize(&mut bytes)?;
    Ok(bytes)
}

/// flacenc counts the (shorter) final block when it fills in STREAMINFO's minimum
/// block size. The FLAC spec says the last block doesn't count, and libFLAC treats a
/// stream whose min and max differ as possibly unseekable. Every block except the last
/// is the same size, so min = max is correct.
///
/// Layout: "fLaC" (4 bytes), metadata block header (4 bytes), then STREAMINFO, which
/// starts with min block size (u16 BE) and max block size (u16 BE).
fn fix_flac_min_blocksize(bytes: &mut [u8]) -> Result<()> {
    if bytes.len() < 12 || &bytes[..4] != b"fLaC" || bytes[4] & 0x7F != 0 {
        bail!("FLAC encoder produced an unexpected header");
    }
    let (min, max) = bytes.split_at_mut(10);
    min[8..10].copy_from_slice(&max[..2]);
    Ok(())
}

fn encode_vorbis(track: &PcmTrack, quality: f32, serial: i32) -> Result<Vec<u8>> {
    use vorbis_rs::{VorbisBitrateManagementStrategy, VorbisEncoderBuilder};

    let mut builder = VorbisEncoderBuilder::new_with_serial(
        NonZeroU32::new(SAMPLE_RATE).unwrap(),
        NonZeroU8::new(CHANNELS).unwrap(),
        Vec::new(),
        serial,
    );
    builder.bitrate_management_strategy(VorbisBitrateManagementStrategy::QualityVbr {
        target_quality: quality,
    });
    // Informational loop tags (SPEC.md §4.4) so the file loops in ordinary players too.
    builder.comment_tag("LOOPSTART", track.loop_start.to_string())?;
    builder.comment_tag("LOOPLENGTH", (track.frames() - track.loop_start).to_string())?;
    let mut encoder = builder.build()?;

    const BLOCK: usize = 4096;
    let mut left = Vec::with_capacity(BLOCK);
    let mut right = Vec::with_capacity(BLOCK);
    for chunk in track.samples.chunks(BLOCK * 2) {
        left.clear();
        right.clear();
        for frame in chunk.chunks_exact(2) {
            left.push(frame[0] as f32 / 32768.0);
            right.push(frame[1] as f32 / 32768.0);
        }
        encoder.encode_audio_block([&left[..], &right[..]])?;
    }
    Ok(encoder.finish()?)
}

/// What decoding a stored track produced.
pub struct DecodedInfo {
    pub frames: u64,
    /// `audio_sha1` of the decoded samples. Only computed for lossless codecs.
    pub audio_sha1: Option<String>,
}

/// Decodes a stored track completely and reports its length (and hash, if lossless).
pub fn decode_check(bytes: &[u8], codec: AudioCodec) -> Result<DecodedInfo> {
    match codec {
        AudioCodec::Pcm => {
            let t = PcmTrack::parse(bytes)?;
            Ok(DecodedInfo { frames: t.frames(), audio_sha1: Some(crate::msu::audio_sha1(t.samples)) })
        }
        AudioCodec::Flac => {
            let mut reader = claxon::FlacReader::new(Cursor::new(bytes)).context("not a valid FLAC stream")?;
            let info = reader.streaminfo();
            if info.channels != CHANNELS as u32 || info.sample_rate != SAMPLE_RATE || info.bits_per_sample != 16 {
                bail!(
                    "FLAC must be 44100 Hz stereo 16-bit, found {} Hz, {} ch, {}-bit",
                    info.sample_rate,
                    info.channels,
                    info.bits_per_sample
                );
            }
            let mut count = 0u64;
            let mut err = None;
            let hash = crate::msu::audio_sha1(reader.samples().map_while(|s| match s {
                Ok(v) => {
                    count += 1;
                    Some(v as i16)
                }
                Err(e) => {
                    err = Some(e);
                    None
                }
            }));
            if let Some(e) = err {
                bail!("FLAC decode error: {e}");
            }
            Ok(DecodedInfo { frames: count / 2, audio_sha1: Some(hash) })
        }
        AudioCodec::Vorbis => {
            let mut decoder = vorbis_rs::VorbisDecoder::new(Cursor::new(bytes))?;
            if decoder.channels().get() != CHANNELS || decoder.sampling_frequency().get() != SAMPLE_RATE {
                bail!(
                    "Vorbis must be 44100 Hz stereo, found {} Hz, {} ch",
                    decoder.sampling_frequency(),
                    decoder.channels()
                );
            }
            let mut frames = 0u64;
            while let Some(block) = decoder.decode_audio_block()? {
                frames += block.samples()[0].len() as u64;
            }
            Ok(DecodedInfo { frames, audio_sha1: None })
        }
    }
}
