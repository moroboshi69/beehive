//! Reading a `.hive` for people rather than emulators: decoding a track to play it, and
//! extracting the pack's files into a folder.

use crate::manifest::{AudioCodec, DataCodec, Manifest, System, TrackEntry};
use crate::msu::PcmTrack;
use crate::msu::{CHANNELS, SAMPLE_RATE};
use crate::verify;
use anyhow::{bail, Context, Result};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

/// The manifest of a `.hive`, without reading any payload (fast: for lists of packs).
pub fn manifest(path: &Path) -> Result<Manifest> {
    Ok(verify::open(path)?.1)
}

/// Bytes each entry takes in the pack, by entry name, in the pack's order.
pub fn entry_sizes(path: &Path) -> Result<Vec<(String, u64)>> {
    let (mut zip, _) = verify::open(path)?;
    let mut out = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        let e = zip.by_index(i)?;
        out.push((e.name()?.to_string(), e.compressed_size()));
    }
    Ok(out)
}

/// One track's audio as interleaved signed 16-bit stereo samples at 44.1 kHz.
pub fn decode_track(path: &Path, number: u16) -> Result<(TrackEntry, Vec<i16>)> {
    let (mut zip, m) = verify::open(path)?;
    let t = m.tracks.iter().find(|t| t.number == number).with_context(|| format!("the pack has no track {number}"))?;
    let bytes = verify::read_entry(&mut zip, &t.path)?;
    Ok((t.clone(), decode(&bytes, t.codec).with_context(|| format!("track {number}"))?))
}

/// Decodes a stored track to interleaved signed 16-bit stereo samples.
pub fn decode(bytes: &[u8], codec: AudioCodec) -> Result<Vec<i16>> {
    match codec {
        AudioCodec::Pcm => Ok(PcmTrack::parse(bytes)?.samples),
        AudioCodec::Flac => {
            let mut reader = claxon::FlacReader::new(Cursor::new(bytes)).context("not a valid FLAC stream")?;
            let info = reader.streaminfo();
            if info.channels != CHANNELS as u32 || info.bits_per_sample != 16 {
                bail!("FLAC must be stereo 16-bit");
            }
            reader.samples().map(|s| Ok(s? as i16)).collect()
        }
        AudioCodec::Vorbis => {
            let mut decoder = vorbis_rs::VorbisDecoder::new(Cursor::new(bytes))?;
            if decoder.channels().get() != CHANNELS {
                bail!("Vorbis must be stereo");
            }
            let mut out = Vec::new();
            while let Some(block) = decoder.decode_audio_block()? {
                let ch = block.samples();
                for i in 0..ch[0].len() {
                    for c in ch.iter() {
                        out.push((c[i] * 32768.0).round().clamp(-32768.0, 32767.0) as i16);
                    }
                }
            }
            Ok(out)
        }
    }
}

/// One track of a `.hive`, decoded a piece at a time so a player can start at once:
/// Vorbis tracks are decoded as they're read; PCM and FLAC (quick to decode) up front.
pub struct TrackStream {
    frames: u64,
    inner: StreamInner,
}

enum StreamInner {
    /// Planar samples, left then right, and how many frames have been read.
    Decoded {
        left: Vec<f32>,
        right: Vec<f32>,
        pos: usize,
    },
    Vorbis {
        decoder: vorbis_rs::VorbisDecoder<Cursor<Vec<u8>>>,
        left: Vec<f32>,
        right: Vec<f32>,
        done: bool,
    },
}

// SAFETY: the only part that isn't `Send` is vorbis_rs's decoder, which holds raw
// pointers into libvorbis state owned by that decoder alone. libvorbis keeps no
// thread-local or global state, so the decoder can move to another thread; it's never
// shared (`TrackStream` isn't `Sync`, and the app keeps each one behind a `Mutex`).
unsafe impl Send for TrackStream {}

impl TrackStream {
    pub fn open(path: &Path, number: u16) -> Result<TrackStream> {
        let (mut zip, m) = verify::open(path)?;
        let t =
            m.tracks.iter().find(|t| t.number == number).with_context(|| format!("the pack has no track {number}"))?;
        let bytes = verify::read_entry(&mut zip, &t.path)?;
        let inner = match t.codec {
            AudioCodec::Vorbis => {
                let decoder = vorbis_rs::VorbisDecoder::new(Cursor::new(bytes))?;
                if decoder.channels().get() != CHANNELS {
                    bail!("Vorbis must be stereo");
                }
                StreamInner::Vorbis { decoder, left: Vec::new(), right: Vec::new(), done: false }
            }
            codec => {
                let s = decode(&bytes, codec).with_context(|| format!("track {number}"))?;
                let f = |v: i16| f32::from(v) / 32768.0;
                StreamInner::Decoded {
                    left: s.iter().step_by(2).map(|&v| f(v)).collect(),
                    right: s.iter().skip(1).step_by(2).map(|&v| f(v)).collect(),
                    pos: 0,
                }
            }
        };
        Ok(TrackStream { frames: t.samples, inner })
    }

    /// The track's length in sample frames (44.1 kHz).
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The next (up to) `max` frames, as planar 32-bit floats: `n` left samples, then `n`
    /// right ones. Empty at the end of the track.
    pub fn read(&mut self, max: usize) -> Result<Vec<f32>> {
        let (left, right) = match &mut self.inner {
            StreamInner::Decoded { left, right, pos } => {
                let end = (*pos + max).min(left.len());
                let out = (left[*pos..end].to_vec(), right[*pos..end].to_vec());
                *pos = end;
                out
            }
            StreamInner::Vorbis { decoder, left, right, done } => {
                while left.len() < max && !*done {
                    match decoder.decode_audio_block()? {
                        Some(block) => {
                            let ch = block.samples();
                            left.extend_from_slice(ch[0]);
                            right.extend_from_slice(ch[1]);
                        }
                        None => *done = true,
                    }
                }
                let n = max.min(left.len());
                (left.drain(..n).collect(), right.drain(..n).collect())
            }
        };
        let mut out = left;
        out.extend_from_slice(&right);
        Ok(out)
    }
}

/// A WAV file (16-bit stereo, 44.1 kHz) of these samples.
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(CHANNELS as u16).to_le_bytes());
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// The name a pack's files are given when extracted: its title, made safe for a file name.
pub fn base_name(m: &Manifest, path: &Path) -> String {
    let title = m.title.clone().unwrap_or_else(|| path.file_stem().unwrap_or_default().to_string_lossy().into_owned());
    let safe: String = title
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    let safe = safe.trim().trim_end_matches('.').to_string();
    if safe.is_empty() {
        "game".into()
    } else {
        safe
    }
}

/// Packs an SNES MSU-1 `.hive` again at another quality, into `output`, keeping its
/// title, name, tags and pictures. `work` is a scratch folder (emptied afterwards).
/// (Disc packs can't be: that would need their CD image rebuilt.)
pub fn recompress(
    path: &Path,
    output: &Path,
    work: &Path,
    opts: &crate::pack::PackOptions,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<()> {
    let (mut zip, m) = verify::open(path)?;
    if m.system != System::Snes {
        bail!("only SNES MSU-1 packs can be compressed again for now (a disc pack would need its CD rebuilt)");
    }
    let mut pictures = Vec::new();
    for (kind, f) in m.media.files() {
        pictures.push(crate::media::Picture {
            kind,
            bytes: verify::read_entry(&mut zip, &f.path)?,
            source: f.source.clone(),
        });
    }
    drop(zip);
    let _ = std::fs::remove_dir_all(work);
    std::fs::create_dir_all(work)?;
    let result = (|| {
        let folder = extract(path, work, MusicAs::Pcm, &|_, _| {})?;
        let game = crate::game::Game::open(&folder)?;
        let opts = crate::pack::PackOptions {
            preset: opts.preset,
            audio: opts.audio,
            data: opts.data,
            zstd_level: opts.zstd_level,
            title: opts.title.clone().or_else(|| m.title.clone()),
        };
        game.pack(output, &opts, &|_| {}, cancel)?;
        if !pictures.is_empty() || m.media.name.is_some() || !m.media.tags.is_empty() {
            crate::media::update_media(
                output,
                &crate::media::MediaChange {
                    pictures,
                    remove: Vec::new(),
                    name: m.media.name.clone(),
                    tags: Some(m.media.tags.clone()),
                    source: m.media.source.clone(),
                },
            )?;
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(work);
    result
}

/// What `extract` writes music as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MusicAs {
    /// The files as stored (Ogg Vorbis or FLAC): small, and play in any music player.
    Stored,
    /// MSU-1 `.pcm` files, so the folder is a playable MSU-1 game again (SNES packs only).
    Pcm,
}

/// Writes the pack's files into a new folder `<dest>/<title>` and returns it: the ROM, the
/// MSU-1 data file or the disc's data (uncompressed), and every track. `progress` gets
/// (files done, files in all).
pub fn extract(path: &Path, dest: &Path, music: MusicAs, progress: &dyn Fn(usize, usize)) -> Result<PathBuf> {
    let (mut zip, m) = verify::open(path)?;
    if music == MusicAs::Pcm && m.system != System::Snes {
        bail!("only SNES MSU-1 packs can be extracted as .pcm tracks");
    }
    let base = base_name(&m, path);
    let mut folder = dest.join(&base);
    let mut n = 2;
    while folder.exists() {
        folder = dest.join(format!("{base} ({n})"));
        n += 1;
    }
    std::fs::create_dir_all(&folder).with_context(|| format!("can't create {}", folder.display()))?;
    let disc_pack = m.system != System::Snes;
    let total = m.rom.is_some() as usize
        + m.data.is_some() as usize
        + m.disc.as_ref().is_some_and(|d| d.data.is_some()) as usize
        + m.tracks.len();
    let mut done = 0;
    progress(done, total);
    let write = |name: String, bytes: &[u8]| -> Result<()> {
        let p = folder.join(name);
        let mut f = std::fs::File::create(&p).with_context(|| format!("can't create {}", p.display()))?;
        f.write_all(bytes).with_context(|| format!("can't write {}", p.display()))
    };

    if let Some(rom) = &m.rom {
        let ext = Path::new(&rom.path).extension().unwrap_or_default().to_string_lossy().into_owned();
        write(format!("{base}.{ext}"), &verify::read_entry(&mut zip, &rom.path)?)?;
        done += 1;
        progress(done, total);
    }
    if let Some(d) = &m.data {
        let blob = verify::read_entry(&mut zip, &d.path)?;
        write(format!("{base}.msu"), &unpack_data(&blob, d.codec)?)?;
        done += 1;
        progress(done, total);
    }
    if let Some(d) = m.disc.as_ref().and_then(|d| d.data.as_ref()) {
        let blob = verify::read_entry(&mut zip, &d.path)?;
        let tracks = m
            .disc
            .as_ref()
            .map_or(0, |x| x.toc.iter().filter(|t| t.kind == crate::manifest::TocTrackType::Data).count());
        // One Mode 1 data track of user data is an ISO; anything else is the sectors back to back.
        let name = if d.sector_size == 2048 && tracks == 1 {
            format!("{base} (data track).iso")
        } else {
            format!("{base} (data, {} byte sectors).bin", d.sector_size)
        };
        write(name, &unpack_data(&blob, d.codec)?)?;
        done += 1;
        progress(done, total);
    }
    for t in &m.tracks {
        let bytes = verify::read_entry(&mut zip, &t.path)?;
        let name = |ext: &str| {
            if disc_pack {
                format!("{base} (Track {:02}).{ext}", t.number)
            } else {
                format!("{base}-{}.{ext}", t.number)
            }
        };
        match music {
            MusicAs::Stored => write(name(t.codec.extension()), &bytes)?,
            MusicAs::Pcm => {
                let samples = decode(&bytes, t.codec).with_context(|| format!("track {}", t.number))?;
                let mut pcm = Vec::with_capacity(8 + samples.len() * 2);
                pcm.extend_from_slice(b"MSU1");
                pcm.extend_from_slice(&(t.loop_start as u32).to_le_bytes());
                for s in samples {
                    pcm.extend_from_slice(&s.to_le_bytes());
                }
                write(name("pcm"), &pcm)?;
            }
        }
        done += 1;
        progress(done, total);
    }
    Ok(folder)
}

fn unpack_data(blob: &[u8], codec: DataCodec) -> Result<Vec<u8>> {
    match codec {
        DataCodec::Raw => Ok(blob.to_vec()),
        DataCodec::ZstdSeekable => {
            let mut out = Vec::new();
            zstd::stream::copy_decode(blob, &mut out).context("the data isn't valid zstd")?;
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Game;
    use crate::manifest::DataCodec;
    use crate::pack::{PackOptions, Preset};
    use std::sync::atomic::AtomicBool;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("beehive-hive-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn pack(dir: &Path, preset: Preset) -> PathBuf {
        crate::testpack::generate(&dir.join("game")).unwrap();
        let out = dir.join("Test.hive");
        let opts = PackOptions { preset, audio: None, data: DataCodec::ZstdSeekable, zstd_level: 3, title: None };
        Game::open(&dir.join("game")).unwrap().pack(&out, &opts, &|_| {}, &AtomicBool::new(false)).unwrap();
        out
    }

    /// A lossless track decodes to exactly the original samples; a Vorbis one to the right length.
    #[test]
    fn tracks_decode_to_their_samples() {
        let dir = temp("decode");
        let hive = pack(&dir, Preset::Archival);
        let m = manifest(&hive).unwrap();
        let t = &m.tracks[0];
        let (_, samples) = decode_track(&hive, t.number).unwrap();
        assert_eq!(samples.len() as u64, t.samples * 2);
        assert_eq!(Some(crate::msu::audio_sha1(samples.iter().copied())), t.audio_sha1);

        let lossy = dir.join("lossy");
        std::fs::create_dir_all(&lossy).unwrap();
        let hive = pack(&lossy, Preset::Handheld);
        let (t, samples) = decode_track(&hive, m.tracks[0].number).unwrap();
        assert_eq!(samples.len() as u64, t.samples * 2);
        assert!(samples.iter().any(|&s| s != 0));
        let w = wav(&samples);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(w.len(), 44 + samples.len() * 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Reading a track a piece at a time gives the same samples as decoding it whole, for
    /// Vorbis (decoded as it's read) and FLAC (decoded up front).
    #[test]
    fn streamed_tracks_match_whole_decodes() {
        let dir = temp("stream");
        for preset in [Preset::Handheld, Preset::Archival] {
            let sub = dir.join(format!("{preset:?}"));
            std::fs::create_dir_all(&sub).unwrap();
            let hive = pack(&sub, preset);
            for t in manifest(&hive).unwrap().tracks {
                let (_, whole) = decode_track(&hive, t.number).unwrap();
                let mut s = TrackStream::open(&hive, t.number).unwrap();
                assert_eq!(s.frames(), t.samples);
                let (mut left, mut right) = (Vec::new(), Vec::new());
                loop {
                    let piece = s.read(10_007).unwrap();
                    if piece.is_empty() {
                        break;
                    }
                    let n = piece.len() / 2;
                    assert!(n <= 10_007);
                    left.extend_from_slice(&piece[..n]);
                    right.extend_from_slice(&piece[n..]);
                }
                assert_eq!(left.len() as u64, t.samples, "{preset:?} track {}", t.number);
                for (i, (l, r)) in left.iter().zip(&right).enumerate() {
                    let want = (whole[i * 2], whole[i * 2 + 1]);
                    let got = (
                        (l * 32768.0).round().clamp(-32768.0, 32767.0) as i16,
                        (r * 32768.0).round().clamp(-32768.0, 32767.0) as i16,
                    );
                    assert_eq!(got, want, "{preset:?} track {} frame {i}", t.number);
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Extracting as .pcm gives back a game folder that packs again, with the same ROM,
    /// data and (for a lossless pack) the same audio.
    #[test]
    fn compressing_again_keeps_the_game() {
        let dir = temp("recompress");
        let hive = pack(&dir, Preset::Archival);
        let before = manifest(&hive).unwrap();
        let out = dir.join("small.hive");
        let opts = PackOptions {
            preset: Preset::Smallest,
            audio: None,
            data: DataCodec::ZstdSeekable,
            zstd_level: 3,
            title: None,
        };
        recompress(&hive, &out, &dir.join("work"), &opts, &AtomicBool::new(false)).unwrap();
        let after = manifest(&out).unwrap();
        assert_eq!(before.title, after.title);
        assert_eq!(before.rom.as_ref().unwrap().sha1, after.rom.as_ref().unwrap().sha1);
        assert_eq!(before.tracks.len(), after.tracks.len());
        assert!(std::fs::metadata(&out).unwrap().len() < std::fs::metadata(&hive).unwrap().len());
        assert!(!dir.join("work").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extracting_gives_back_the_game() {
        let dir = temp("extract");
        let hive = pack(&dir, Preset::Archival);
        let before = manifest(&hive).unwrap();
        let out = extract(&hive, &dir.join("out"), MusicAs::Pcm, &|_, _| {}).unwrap();
        let again = dir.join("again.hive");
        let opts = PackOptions {
            preset: Preset::Archival,
            audio: None,
            data: DataCodec::ZstdSeekable,
            zstd_level: 3,
            title: before.title.clone(),
        };
        Game::open(&out).unwrap().pack(&again, &opts, &|_| {}, &AtomicBool::new(false)).unwrap();
        let after = manifest(&again).unwrap();
        assert_eq!(before.rom.as_ref().unwrap().sha1, after.rom.as_ref().unwrap().sha1);
        assert_eq!(before.data.as_ref().unwrap().sha1, after.data.as_ref().unwrap().sha1);
        for (a, b) in before.tracks.iter().zip(&after.tracks) {
            assert_eq!((a.number, a.loop_start, &a.audio_sha1), (b.number, b.loop_start, &b.audio_sha1));
        }

        // Stored music keeps the files as they are; a second extract gets a new folder.
        let stored = extract(&hive, &dir.join("out"), MusicAs::Stored, &|_, _| {}).unwrap();
        assert_ne!(stored, out);
        let flacs = std::fs::read_dir(&stored)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "flac"))
            .count();
        assert_eq!(flacs, before.tracks.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A Sega CD pack's data track comes out as an ISO identical to the disc's.
    #[test]
    fn disc_data_comes_out_as_an_iso() {
        let dir = temp("iso");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test-segacd.chd");
        let game = crate::game::Game::open(&fixture).unwrap();
        let hive = dir.join("scd.hive");
        let opts = PackOptions {
            preset: Preset::Handheld,
            audio: None,
            data: DataCodec::ZstdSeekable,
            zstd_level: 3,
            title: None,
        };
        game.pack(&hive, &opts, &|_| {}, &AtomicBool::new(false)).unwrap();
        let out = extract(&hive, &dir, MusicAs::Stored, &|_, _| {}).unwrap();
        let iso = std::fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|x| x == "iso"))
            .unwrap();
        let toc = crate::disc::read_image(&fixture).unwrap();
        let mut reader = crate::disc::DiscReader::open(&toc).unwrap();
        let t = &toc.tracks[0];
        let want: Vec<u8> = (t.start..t.end)
            .flat_map(|lba| {
                let s = reader.sector(t, lba).unwrap();
                if s.len() == 2352 {
                    s[16..2064].to_vec()
                } else {
                    s.to_vec()
                }
            })
            .collect();
        assert_eq!(std::fs::read(&iso).unwrap(), want);
        assert!(extract(&hive, &dir, MusicAs::Pcm, &|_, _| {}).is_err(), "only SNES packs have .pcm tracks");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
