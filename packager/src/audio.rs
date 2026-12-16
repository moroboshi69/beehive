//! Encoding tracks to FLAC / Ogg Vorbis, and decoding them again for verification.

use crate::manifest::AudioCodec;
use crate::msu::{PcmTrack, CHANNELS, SAMPLE_RATE};
use anyhow::{anyhow, bail, Context, Result};
use std::fs::File;
use std::io::{BufWriter, Cursor, Seek, SeekFrom, Write};
use std::num::{NonZeroU32, NonZeroU8};
use std::path::Path;

/// Encodes one track into the file at `path`. Returns the file's size. `loop_tags` adds
/// LOOPSTART/LOOPLENGTH tags (MSU-1 tracks; CD tracks have no loop point).
pub fn encode_to_file(
    track: &PcmTrack,
    codec: AudioCodec,
    vorbis_quality: f32,
    serial: i32,
    path: &Path,
    loop_tags: bool,
    encoded: &dyn Fn(u64),
) -> Result<u64> {
    let file = File::create(path).with_context(|| format!("can't create {}", path.display()))?;
    let mut out = BufWriter::new(file);
    match codec {
        AudioCodec::Pcm => {
            out.write_all(&track.to_pcm_file())?;
            encoded(track.samples.len() as u64 * 2);
        }
        AudioCodec::Flac => encode_flac(track, &mut out, loop_tags, encoded)?,
        AudioCodec::Vorbis => out.write_all(&encode_vorbis(track, vorbis_quality, serial, loop_tags, encoded)?)?,
    }
    let file = out.into_inner().map_err(|e| e.into_error())?;
    Ok(file.metadata()?.len())
}

/// Encodes one track and returns the bytes (for tests and small tracks).
pub fn encode(track: &PcmTrack, codec: AudioCodec, vorbis_quality: f32, serial: i32) -> Result<Vec<u8>> {
    match codec {
        AudioCodec::Pcm => Ok(track.to_pcm_file()),
        AudioCodec::Flac => {
            let mut out = Cursor::new(Vec::new());
            encode_flac(track, &mut out, true, &|_| {})?;
            Ok(out.into_inner())
        }
        AudioCodec::Vorbis => encode_vorbis(track, vorbis_quality, serial, true, &|_| {}),
    }
}

/// Writes a FLAC file one frame at a time, so memory use doesn't grow with the track.
/// (flacenc's whole-stream encoder builds every frame in memory first, about 25 times
/// the size of the audio.) STREAMINFO needs totals only known at the end, so the header
/// is written last, over space kept for it at the start.
///
/// Layout: "fLaC", STREAMINFO block, VORBIS_COMMENT block (the loop tags), audio frames.
fn encode_flac<W: Write + Seek>(track: &PcmTrack, out: &mut W, loop_tags: bool, encoded: &dyn Fn(u64)) -> Result<()> {
    use flacenc::component::{BitRepr, StreamInfo};
    use flacenc::error::Verify;
    use flacenc::source::{Context, Fill, FrameBuf};

    const STREAMINFO: u8 = 0;
    const STREAMINFO_LEN: u8 = 34;
    let config =
        flacenc::config::Encoder::default().into_verified().map_err(|e| anyhow!("FLAC encoder config error: {e:?}"))?;
    let block = config.block_size;
    let channels = CHANNELS as usize;
    let tags = flac_tag_block(track, loop_tags);
    let header_len = 4 + 4 + STREAMINFO_LEN as usize + tags.len();

    let start = out.stream_position()?;
    out.write_all(&vec![0u8; header_len])?;

    let mut info = StreamInfo::new(SAMPLE_RATE as usize, channels, 16).map_err(|e| anyhow!("FLAC setup: {e:?}"))?;
    let mut framebuf = FrameBuf::with_size(channels, block).map_err(|e| anyhow!("FLAC setup: {e:?}"))?;
    let mut context = Context::new(16, channels);
    let mut le = Vec::with_capacity(block * channels * 2);
    let mut sink = flacenc::bitsink::ByteSink::new();
    for chunk in track.samples.chunks(block * channels) {
        le.clear();
        le.extend(chunk.iter().flat_map(|s| s.to_le_bytes()));
        framebuf.fill_le_bytes(&le, 2).map_err(|e| anyhow!("FLAC encode: {e:?}"))?;
        context.fill_le_bytes(&le, 2).map_err(|e| anyhow!("FLAC encode: {e:?}"))?;
        let number = context.current_frame_number().expect("a frame was just added");
        let frame = flacenc::encode_fixed_size_frame(&config, &framebuf, number, &info)
            .map_err(|e| anyhow!("FLAC encode failed: {e:?}"))?;
        encoded(chunk.len() as u64 * 2);
        info.update_frame_info(&frame);
        sink.clear();
        frame.write(&mut sink).map_err(|e| anyhow!("FLAC write failed: {e:?}"))?;
        out.write_all(sink.as_slice())?;
    }
    info.set_md5_digest(&context.md5_digest());
    info.set_total_samples(context.total_samples());
    // Every block but the last is `block` frames long, and the FLAC spec leaves the last
    // one out of the minimum; libFLAC treats a stream whose min and max differ as possibly
    // unseekable. (A one-block track gets the same values, as the reference encoder does.)
    info.set_block_sizes(block, block).map_err(|e| anyhow!("FLAC setup: {e:?}"))?;

    sink.clear();
    info.write(&mut sink).map_err(|e| anyhow!("FLAC write failed: {e:?}"))?;
    let mut header = Vec::with_capacity(header_len);
    header.extend_from_slice(b"fLaC");
    header.extend_from_slice(&[STREAMINFO, 0, 0, STREAMINFO_LEN]);
    header.extend_from_slice(sink.as_slice());
    header.extend_from_slice(&tags);
    if header.len() != header_len {
        bail!("FLAC header came out {} bytes, expected {header_len}", header.len());
    }
    let end = out.stream_position()?;
    out.seek(SeekFrom::Start(start))?;
    out.write_all(&header)?;
    out.seek(SeekFrom::Start(end))?;
    Ok(())
}

/// The same informational loop tags the Vorbis tracks carry (SPEC.md §4.4), so a FLAC
/// track taken out of a pack loops in ordinary players too. The emulator ignores them:
/// it loops from the manifest.
fn loop_tags_for(track: &PcmTrack) -> [(&'static str, String); 2] {
    [("LOOPSTART", track.loop_start.to_string()), ("LOOPLENGTH", (track.frames() - track.loop_start).to_string())]
}

/// A complete VORBIS_COMMENT metadata block (FLAC's tag block) holding the loop tags
/// (or none), marked as the last metadata block.
fn flac_tag_block(track: &PcmTrack, loop_tags: bool) -> Vec<u8> {
    const VORBIS_COMMENT: u8 = 4;
    const LAST: u8 = 0x80;
    // Vorbis comment layout: little-endian lengths, unlike the rest of FLAC.
    let mut body = Vec::new();
    let vendor = format!("beehive {}", env!("CARGO_PKG_VERSION"));
    body.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    body.extend_from_slice(vendor.as_bytes());
    let tags = if loop_tags { loop_tags_for(track).to_vec() } else { Vec::new() };
    body.extend_from_slice(&(tags.len() as u32).to_le_bytes());
    for (key, value) in &tags {
        let comment = format!("{key}={value}");
        body.extend_from_slice(&(comment.len() as u32).to_le_bytes());
        body.extend_from_slice(comment.as_bytes());
    }
    let len = body.len() as u32; // a few dozen bytes, far under the 24-bit limit
    let mut block = vec![VORBIS_COMMENT | LAST, (len >> 16) as u8, (len >> 8) as u8, len as u8];
    block.extend_from_slice(&body);
    block
}

fn encode_vorbis(track: &PcmTrack, quality: f32, serial: i32, loop_tags: bool, encoded: &dyn Fn(u64)) -> Result<Vec<u8>> {
    use vorbis_rs::{VorbisBitrateManagementStrategy, VorbisEncoderBuilder};

    let mut builder = VorbisEncoderBuilder::new_with_serial(
        NonZeroU32::new(SAMPLE_RATE).unwrap(),
        NonZeroU8::new(CHANNELS).unwrap(),
        Vec::new(),
        serial,
    );
    builder.bitrate_management_strategy(VorbisBitrateManagementStrategy::QualityVbr { target_quality: quality });
    // Informational loop tags (SPEC.md §4.4) so the file loops in ordinary players too.
    if loop_tags {
        for (key, value) in loop_tags_for(track) {
            builder.comment_tag(key, value)?;
        }
    }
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
        encoded(chunk.len() as u64 * 2);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The streaming encoder writes the same audio frames as flacenc's whole-stream
    /// encoder, and a header any FLAC reader accepts.
    #[test]
    fn streaming_flac_matches_flacenc() {
        use flacenc::component::BitRepr;
        use flacenc::error::Verify;
        // 2.5 blocks of a two-tone signal, so the last block is short.
        let frames = 4096 * 2 + 2048;
        let samples: Vec<i16> = (0..frames * 2)
            .map(|i| (((i / 2) as f64 * if i % 2 == 0 { 0.031 } else { 0.047 }).sin() * 12000.0) as i16)
            .collect();
        let track = PcmTrack { loop_start: 1000, samples, stray_bytes: 0 };

        let ours = encode(&track, AudioCodec::Flac, 0.0, 0).unwrap();

        let config = flacenc::config::Encoder::default().into_verified().unwrap();
        let wide: Vec<i32> = track.samples.iter().map(|&s| s as i32).collect();
        let source = flacenc::source::MemSource::from_samples(&wide, 2, 16, 44100);
        let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size).unwrap();
        let mut sink = flacenc::bitsink::ByteSink::new();
        stream.write(&mut sink).unwrap();
        let theirs = sink.as_slice();

        let our_audio = &ours[42 + flac_tag_block(&track, true).len()..];
        assert_eq!(our_audio, &theirs[42..], "audio frames are identical");
        // STREAMINFO matches except the minimum block size, which flacenc gets wrong.
        assert_eq!(&ours[12..42], &theirs[12..42]);
        assert_eq!(&ours[8..10], &[0x10, 0x00], "min block size 4096");

        let info = decode_check(&ours, AudioCodec::Flac).unwrap();
        assert_eq!(info.frames, frames as u64);
        assert_eq!(info.audio_sha1.unwrap(), crate::msu::audio_sha1(track.samples.iter().copied()));
    }
}
