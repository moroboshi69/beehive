//! Reading CD images for disc packs: the table of contents and the tracks' contents.
//!
//! Four kinds of image are read: a CHD; a CUE sheet with its BINARY (or MOTOROLA) and
//! WAVE files; a lone ISO (one data track); and a Dreamcast GDI sheet with its track files. Each is laid out as the CHD that chdman
//! would make from it, and that layout is worked out exactly as Genesis Plus GX does when
//! it opens a CHD (core/cd_hw/cdd.c, `cdd_load`), so a disc pack presents the same disc to
//! the game whatever image it was made from.

use anyhow::{anyhow, bail, Context, Result};
use chd::Chd;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// One CD frame in a CHD: 2352 bytes of sector data, then 96 bytes of subcode.
const CHD_FRAME: u64 = 2448;
/// CHD pads every track to a multiple of this many frames.
const CHD_TRACK_PADDING: u64 = 4;
/// Sample frames (left + right) in one CD audio sector.
pub const FRAMES_PER_SECTOR: u64 = 588;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    /// A data track: `sector_size` 2048 (user data only) or 2352 (raw); `mode` 1 or 2.
    Data {
        sector_size: u32,
        mode: u8,
    },
    Audio,
}

/// Where a track's sectors are in the image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// The CHD frame holding sector `start`.
    Chd { first_frame: u64 },
    /// In file `file` of the image: sector `start` at byte `offset`, `stride` bytes per
    /// sector (the track's sector size); audio big-endian when `swap` (MOTOROLA).
    File { file: usize, offset: u64, stride: u64, swap: bool },
}

/// What kind of file a CD image is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Chd,
    Cue,
    Iso,
    /// A Dreamcast GD-ROM sheet (`.gdi`) and its track files.
    Gdi,
}

impl ImageFormat {
    /// The image kind of a file name's extension (`chd`, `cue`, `iso` or `gdi`, any case).
    pub fn of(path: &Path) -> Option<ImageFormat> {
        match path.extension()?.to_string_lossy().to_ascii_lowercase().as_str() {
            "chd" => Some(ImageFormat::Chd),
            "cue" => Some(ImageFormat::Cue),
            "iso" => Some(ImageFormat::Iso),
            "gdi" => Some(ImageFormat::Gdi),
            _ => None,
        }
    }
}

/// File extensions of the CD images Beehive reads.
pub const IMAGE_EXTENSIONS: [&str; 4] = ["chd", "cue", "iso", "gdi"];

#[derive(Debug, Clone)]
pub struct CdTrack {
    /// CD track number, from 1.
    pub number: u8,
    pub kind: TrackKind,
    /// First sector (LBA) of the track.
    pub start: u64,
    /// One past the last sector.
    pub end: u64,
    /// Where the track's sector `start` is stored.
    pub(crate) source: Source,
    /// Pregap sectors stored in the image just before `start` (a CHD pregap whose type
    /// starts with V); other pregaps are silence the image leaves out.
    pub stored_pregap: u64,
    /// Postgap sectors after `end`, never stored.
    pub postgap: u64,
}

impl CdTrack {
    pub fn sectors(&self) -> u64 {
        self.end - self.start
    }
}

#[derive(Debug, Clone)]
pub struct DiscToc {
    pub tracks: Vec<CdTrack>,
    /// Lead-out LBA.
    pub end: u64,
    pub format: ImageFormat,
    /// The image: the `.chd`, `.cue`, `.iso` or `.gdi`.
    pub path: PathBuf,
    /// The files a CUE or GDI sheet names, in order (for an ISO, the ISO; for a CHD, none).
    pub files: Vec<PathBuf>,
}

impl DiscToc {
    /// Bytes on disk of the image and every file it uses.
    pub fn bytes(&self) -> u64 {
        std::iter::once(&self.path)
            .chain(self.files.iter().filter(|f| **f != self.path))
            .filter_map(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .sum()
    }

    /// Track 1, when it holds data; MSU-MD discs are often audio only.
    pub fn data_track(&self) -> Option<&CdTrack> {
        self.tracks.first().filter(|t| t.kind != TrackKind::Audio)
    }

    /// Every data track, wherever it is on the disc.
    pub fn data_tracks(&self) -> impl Iterator<Item = &CdTrack> {
        self.tracks.iter().filter(|t| t.kind != TrackKind::Audio)
    }

    /// Fails unless only track 1 may hold data, as on Mega Drive and Sega CD discs.
    pub fn check_data_only_first(&self) -> Result<()> {
        if let Some(t) = self.tracks.iter().skip(1).find(|t| t.kind != TrackKind::Audio) {
            bail!("track {} holds data; on this disc only the first track may", t.number);
        }
        Ok(())
    }

    pub fn audio_tracks(&self) -> impl Iterator<Item = &CdTrack> {
        self.tracks.iter().filter(|t| t.kind == TrackKind::Audio)
    }
}

/// A CHD file as Beehive reads it.
pub type ChdFile = Chd<ReadAhead>;

pub fn open_chd(path: &Path) -> Result<ChdFile> {
    let file = File::open(path).with_context(|| format!("can't open {}", path.display()))?;
    Chd::open(ReadAhead::new(file), None).map_err(|e| anyhow!("{} isn't a readable CHD file: {e}", path.display()))
}

/// How much of a CHD file is read at once: as much as a CD image's files are (`DiscReader`).
/// Measured on Sega CD games over a network share: 256 KB, 1 MB and 4 MB came within the
/// noise of each other, all about twice as fast as reading a hunk at a time.
const READ_AHEAD: usize = 1 << 20;

/// A file read a block at a time, for a CHD. The chd crate seeks to each hunk before reading
/// it, and a BufReader drops what it holds at every seek, so each hunk was its own read of the
/// file: over a network share, each one waits on the network (a Sega CD game compressed from a
/// share took twice as long as copying it over and compressing the copy). This keeps its block
/// across seeks, so hunks stored one after another come from one read. A read returns all that
/// was asked for, short only at the file's end: the chd crate reads a hunk with one call.
pub struct ReadAhead {
    file: File,
    /// Where the file itself is: where the next read of it starts
    at: u64,
    block: Vec<u8>,
    /// Where in the file `block` starts
    start: u64,
    /// Where the next read starts
    pos: u64,
}

impl ReadAhead {
    pub fn new(file: File) -> ReadAhead {
        ReadAhead { file, at: 0, block: Vec::new(), start: 0, pos: 0 }
    }

    /// Up to `out.len()` bytes of the file from `from`, read straight from it
    fn read_file(&mut self, from: u64, out: &mut [u8]) -> std::io::Result<usize> {
        if self.at != from {
            self.file.seek(SeekFrom::Start(from))?;
            self.at = from;
        }
        let mut got = 0;
        while got < out.len() {
            match self.file.read(&mut out[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        self.at += got as u64;
        Ok(got)
    }
}

impl Read for ReadAhead {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let mut got = 0;
        while got < out.len() {
            let end = self.start + self.block.len() as u64;
            if self.pos >= self.start && self.pos < end {
                let from = (self.pos - self.start) as usize;
                let n = (self.block.len() - from).min(out.len() - got);
                out[got..got + n].copy_from_slice(&self.block[from..from + n]);
                got += n;
                self.pos += n as u64;
                continue;
            }
            let want = out.len() - got;
            if want >= READ_AHEAD {
                // More than a block: straight into `out`
                let n = self.read_file(self.pos, &mut out[got..])?;
                got += n;
                self.pos += n as u64;
                break;
            }
            let mut block = std::mem::take(&mut self.block);
            block.resize(READ_AHEAD, 0);
            let n = self.read_file(self.pos, &mut block)?;
            block.truncate(n);
            self.block = block;
            self.start = self.pos;
            if n == 0 {
                break;
            }
        }
        Ok(got)
    }
}

impl Seek for ReadAhead {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
            SeekFrom::End(d) => self.file.metadata()?.len().checked_add_signed(d),
        };
        self.pos = pos.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "seek before the file's start"))?;
        Ok(self.pos)
    }
}

/// Reads the table of contents of a CD image: a `.chd`, a `.cue`, an `.iso` or a `.gdi`.
pub fn read_image(path: &Path) -> Result<DiscToc> {
    let toc = match ImageFormat::of(path) {
        Some(ImageFormat::Chd) => open_chd(path).and_then(|mut chd| read_toc(&mut chd)).map(|mut toc| {
            toc.path = path.to_path_buf();
            toc
        }),
        Some(ImageFormat::Cue) => read_cue(path),
        Some(ImageFormat::Iso) => read_iso(path),
        Some(ImageFormat::Gdi) => read_gdi(path),
        None => bail!("{} isn't a CD image (.chd, .cue, .iso or .gdi)", path.display()),
    };
    toc.with_context(|| format!("reading {}", path.display()))
}

/// Reads the table of contents of a CD image CHD.
pub fn read_toc(chd: &mut ChdFile) -> Result<DiscToc> {
    let hunk = chd.header().hunk_size() as u64;
    if hunk == 0 || hunk % CHD_FRAME != 0 {
        bail!("this CHD isn't a CD image (hunk size {hunk})");
    }
    let metadata: Vec<chd::metadata::Metadata> =
        chd.metadata_refs().try_into().map_err(|e| anyhow!("can't read the CHD's track list: {e}"))?;
    let cht2 = make_tag(b"CHT2");
    let chtr = make_tag(b"CHTR");
    let mut lines: Vec<(u32, String)> =
        metadata.iter().filter(|m| m.metatag == cht2).map(|m| (m.index, text(&m.value))).collect();
    if lines.is_empty() {
        lines = metadata.iter().filter(|m| m.metatag == chtr).map(|m| (m.index, text(&m.value))).collect();
    }
    // A Dreamcast GD-ROM: each track's frames run on from the last one's (padding, PAD,
    // included), so a track's place on the disc is where its frames are.
    let gdrom = lines.is_empty();
    if gdrom {
        let chgd = make_tag(b"CHGD");
        lines = metadata.iter().filter(|m| m.metatag == chgd).map(|m| (m.index, text(&m.value))).collect();
    }
    if lines.is_empty() {
        bail!("this CHD has no CD track list, so it isn't a CD image");
    }
    lines.sort_by_key(|(index, _)| *index);

    let mut tracks: Vec<CdTrack> = Vec::new();
    let mut toc_end = 0u64; // GPGX's cdd.toc.end
    let mut sectors = 0u64; // CHD frames used by the tracks so far
    let mut gd_at = 0u64; // GD-ROM: the next track's first sector
    for (_, line) in &lines {
        let field = |name: &str| -> Option<&str> {
            line.split_whitespace().find_map(|kv| kv.strip_prefix(name).and_then(|v| v.strip_prefix(':')))
        };
        let number: u64 =
            field("TRACK").and_then(|v| v.parse().ok()).ok_or_else(|| anyhow!("bad track entry {line:?}"))?;
        let kind = field("TYPE").unwrap_or("");
        let frames: u64 =
            field("FRAMES").and_then(|v| v.parse().ok()).ok_or_else(|| anyhow!("bad track entry {line:?}"))?;
        let mut pregap: u64 = field("PREGAP").and_then(|v| v.parse().ok()).unwrap_or(0);
        let pgtype = field("PGTYPE").unwrap_or("");
        let postgap: u64 = field("POSTGAP").and_then(|v| v.parse().ok()).unwrap_or(0);
        let pad: u64 = field("PAD").and_then(|v| v.parse().ok()).unwrap_or(0);
        if number != tracks.len() as u64 + 1 || number > 99 {
            bail!("CHD track {number} is out of order");
        }

        let kind = match kind {
            "MODE1_RAW" => TrackKind::Data { sector_size: 2352, mode: 1 },
            "MODE1" => TrackKind::Data { sector_size: 2048, mode: 1 },
            "MODE2_RAW" => TrackKind::Data { sector_size: 2352, mode: 2 },
            "AUDIO" => TrackKind::Audio,
            other => bail!("track {number} has an unsupported type ({other})"),
        };
        let start = if gdrom {
            gd_at
        } else if tracks.is_empty() {
            0
        } else {
            toc_end + pregap
        };
        gd_at += frames;
        // A pregap is only in the image when its type starts with V; then it's skipped.
        if !pgtype.starts_with('V') {
            pregap = 0;
        }
        if frames < pregap + pad {
            bail!("track {number} is shorter than its pregap");
        }
        let end = start + frames - pregap - pad;
        tracks.push(CdTrack {
            number: number as u8,
            kind,
            start,
            end,
            source: Source::Chd { first_frame: sectors + pregap },
            stored_pregap: pregap,
            postgap,
        });
        toc_end = end + postgap;
        sectors += frames.div_ceil(CHD_TRACK_PADDING) * CHD_TRACK_PADDING;
    }
    if toc_end > 99 * 60 * 75 && !gdrom {
        bail!("the disc is longer than 99 minutes");
    }
    Ok(DiscToc { tracks, end: toc_end, format: ImageFormat::Chd, path: PathBuf::new(), files: Vec::new() })
}

fn make_tag(b: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*b)
}

fn text(value: &[u8]) -> String {
    String::from_utf8_lossy(value).trim_end_matches('\0').to_string()
}

/// Reads sectors from a CD image: a CHD one hunk at a time, or a CUE sheet's (or ISO's)
/// files. Every sector comes as the track stores it: 2048 bytes of user data or 2352 raw
/// bytes for data, and 2352 bytes of little-endian samples for audio, whatever the image.
pub struct DiscReader {
    inner: Inner,
    buf: Vec<u8>,
}

enum Inner {
    Chd { chd: Box<ChdFile>, hunk: Vec<u8>, hunk_num: Option<u32>, compressed: Vec<u8> },
    Files { paths: Vec<PathBuf>, open: Vec<Option<(BufReader<File>, u64)>> },
}

impl DiscReader {
    pub fn open(toc: &DiscToc) -> Result<DiscReader> {
        let inner = match toc.format {
            ImageFormat::Chd => {
                let chd = open_chd(&toc.path)?;
                let hunk = chd.get_hunksized_buffer();
                Inner::Chd { chd: Box::new(chd), hunk, hunk_num: None, compressed: Vec::new() }
            }
            ImageFormat::Cue | ImageFormat::Iso | ImageFormat::Gdi => {
                Inner::Files { paths: toc.files.clone(), open: toc.files.iter().map(|_| None).collect() }
            }
        };
        Ok(DiscReader { inner, buf: vec![0; 2352] })
    }

    /// Sector `lba` of `track` (which may be in its stored pregap), as the track stores it.
    pub fn sector(&mut self, track: &CdTrack, lba: u64) -> Result<&[u8]> {
        let size = match track.kind {
            TrackKind::Data { sector_size, .. } => sector_size as usize,
            TrackKind::Audio => 2352,
        };
        let rel = lba as i64 - track.start as i64;
        match (&mut self.inner, track.source) {
            (Inner::Chd { chd, hunk, hunk_num, compressed }, Source::Chd { first_frame }) => {
                let frame =
                    u64::try_from(first_frame as i64 + rel).map_err(|_| anyhow!("sector {lba} isn't in the image"))?;
                let hunk_size = hunk.len() as u64;
                let pos = frame * CHD_FRAME;
                let num = (pos / hunk_size) as u32;
                if *hunk_num != Some(num) {
                    chd.hunk(num)
                        .and_then(|mut h| h.read_hunk_in(compressed, hunk))
                        .map_err(|e| anyhow!("can't read CHD hunk {num}: {e}"))?;
                    *hunk_num = Some(num);
                }
                let at = (pos % hunk_size) as usize;
                self.buf.copy_from_slice(&hunk[at..at + 2352]);
                // CHD stores CD audio big-endian.
                if track.kind == TrackKind::Audio {
                    swap_bytes(&mut self.buf);
                }
            }
            (Inner::Files { paths, open }, Source::File { file, offset, stride, swap }) => {
                let pos = u64::try_from(offset as i64 + rel * stride as i64)
                    .map_err(|_| anyhow!("sector {lba} isn't in the image"))?;
                if open[file].is_none() {
                    let f =
                        File::open(&paths[file]).with_context(|| format!("can't open {}", paths[file].display()))?;
                    open[file] = Some((BufReader::with_capacity(1 << 20, f), 0));
                }
                let (reader, at) = open[file].as_mut().unwrap();
                if *at != pos {
                    reader.seek(SeekFrom::Start(pos))?;
                }
                // A file that ends inside a sector is read as if padded with zeros.
                let want = &mut self.buf[..stride as usize];
                let mut got = 0;
                while got < want.len() {
                    match reader.read(&mut want[got..]) {
                        Ok(0) => break,
                        Ok(n) => got += n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(e) => {
                            return Err(e).with_context(|| format!("can't read {}", paths[file].display()));
                        }
                    }
                }
                want[got..].fill(0);
                *at = pos + got as u64;
                if swap && track.kind == TrackKind::Audio {
                    swap_bytes(&mut self.buf);
                }
            }
            _ => bail!("track {} isn't in this image", track.number),
        }
        Ok(&self.buf[..size])
    }
}

fn swap_bytes(buf: &mut [u8]) {
    for pair in buf.chunks_exact_mut(2) {
        pair.swap(0, 1);
    }
}

/// Calls `out` with each sector from `from` to the track's end, as the track stores it;
/// `from` may reach back into the track's stored pregap.
pub fn read_raw_sectors(
    reader: &mut DiscReader,
    track: &CdTrack,
    from: u64,
    mut out: impl FnMut(u64, &[u8]) -> Result<()>,
) -> Result<()> {
    if from + track.stored_pregap < track.start {
        bail!("track {} has no stored sectors before {}", track.number, track.start - track.stored_pregap);
    }
    for lba in from..track.end {
        out(lba, reader.sector(track, lba)?)?;
    }
    Ok(())
}

/// Calls `out` with each sector of the data track, `sector_size` bytes each.
pub fn read_data_track(reader: &mut DiscReader, track: &CdTrack, out: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    if track.kind == TrackKind::Audio {
        bail!("track {} isn't data", track.number);
    }
    let mut out = out;
    read_raw_sectors(reader, track, track.start, |_, s| out(s))
}

/// An audio track's samples, interleaved signed 16-bit (L, R, ...), from `from` (which
/// may be in its stored pregap) to its end.
pub fn read_audio_from(reader: &mut DiscReader, track: &CdTrack, from: u64) -> Result<Vec<i16>> {
    read_audio_counted(reader, track, from, &|| {})
}

/// As [`read_audio_from`], calling `read` after each sector.
pub fn read_audio_counted(reader: &mut DiscReader, track: &CdTrack, from: u64, read: &dyn Fn()) -> Result<Vec<i16>> {
    if track.kind != TrackKind::Audio {
        bail!("track {} isn't audio", track.number);
    }
    let mut samples = Vec::with_capacity((track.end.saturating_sub(from) * FRAMES_PER_SECTOR * 2) as usize);
    read_raw_sectors(reader, track, from, |_, sector| {
        samples.extend(sector.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])));
        read();
        Ok(())
    })?;
    Ok(samples)
}

/// An audio track's samples, interleaved signed 16-bit (L, R, ...).
pub fn read_audio_track(reader: &mut DiscReader, track: &CdTrack) -> Result<Vec<i16>> {
    read_audio_from(reader, track, track.start)
}

const SYNC: [u8; 12] = [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0];

/// A lone ISO: one data track, 2048-byte sectors (or raw 2352-byte ones, if the file
/// starts with a sector's sync pattern).
fn read_iso(path: &Path) -> Result<DiscToc> {
    let len = std::fs::metadata(path).with_context(|| format!("can't open {}", path.display()))?.len();
    let mut head = [0u8; 16];
    File::open(path)?.read_exact(&mut head).map_err(|_| anyhow!("the file is too short for a CD image"))?;
    let kind = if head[..12] == SYNC && len % 2352 == 0 && matches!(head[15], 1 | 2) {
        TrackKind::Data { sector_size: 2352, mode: head[15] }
    } else if len % 2048 == 0 {
        TrackKind::Data { sector_size: 2048, mode: 1 }
    } else {
        bail!("its size ({len} bytes) isn't a whole number of 2048- or 2352-byte sectors");
    };
    let TrackKind::Data { sector_size, .. } = kind else { unreachable!() };
    let sectors = len / u64::from(sector_size);
    check_length(sectors)?;
    Ok(DiscToc {
        tracks: vec![CdTrack {
            number: 1,
            kind,
            start: 0,
            end: sectors,
            source: Source::File { file: 0, offset: 0, stride: u64::from(sector_size), swap: false },
            stored_pregap: 0,
            postgap: 0,
        }],
        end: sectors,
        format: ImageFormat::Iso,
        path: path.to_path_buf(),
        files: vec![path.to_path_buf()],
    })
}

fn check_length(sectors: u64) -> Result<()> {
    if sectors > 99 * 60 * 75 {
        bail!("the disc is longer than 99 minutes");
    }
    Ok(())
}

/// A file a CUE sheet names: where its sectors start, and how many bytes it holds.
struct CueFile {
    path: PathBuf,
    /// The first sector's byte offset (a WAVE file's sample data starts after its header).
    base: u64,
    len: u64,
    swap: bool,
}

/// One TRACK of a CUE sheet, positions in sectors from the start of its file.
struct CueTrack {
    number: u64,
    kind: TrackKind,
    file: usize,
    index0: Option<u64>,
    index1: Option<u64>,
    pregap: u64,
    postgap: u64,
}

/// The files a CUE sheet names, without checking them. Folder scans use it to leave out
/// an `.iso` that belongs to a CUE sheet.
pub fn cue_files(cue: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read(cue) else {
        return Vec::new();
    };
    let dir = cue.parent().unwrap_or(Path::new(""));
    String::from_utf8_lossy(&text)
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let rest = line.get(..5).filter(|k| k.eq_ignore_ascii_case("FILE "))?;
            let _ = rest;
            cue_file_name(&line[5..]).map(|(name, _)| dir.join(name))
        })
        .collect()
}

/// The name and type of a FILE line's arguments: `"name with spaces" BINARY` or
/// `name BINARY`.
fn cue_file_name(args: &str) -> Option<(String, String)> {
    let args = args.trim();
    if let Some(rest) = args.strip_prefix('"') {
        let close = rest.find('"')?;
        Some((rest[..close].to_string(), rest[close + 1..].trim().to_ascii_uppercase()))
    } else {
        let (name, kind) = args.rsplit_once(char::is_whitespace)?;
        Some((name.trim().to_string(), kind.trim().to_ascii_uppercase()))
    }
}

/// `mm:ss:ff` in sectors.
fn msf(text: &str) -> Result<u64> {
    let parts: Vec<u64> = text
        .split(':')
        .map(|p| p.trim().parse::<u64>())
        .collect::<Result<_, _>>()
        .map_err(|_| anyhow!("bad time {text:?}"))?;
    match parts[..] {
        [m, s, f] if s < 60 && f < 75 => Ok((m * 60 + s) * 75 + f),
        _ => bail!("bad time {text:?}"),
    }
}

/// A WAVE file's sample data (offset and length), which must be CD audio: 16-bit stereo
/// PCM at 44.1 kHz.
fn wave_data(path: &Path) -> Result<(u64, u64)> {
    let mut f = BufReader::new(File::open(path).with_context(|| format!("can't open {}", path.display()))?);
    let mut riff = [0u8; 12];
    f.read_exact(&mut riff).map_err(|_| anyhow!("{} isn't a WAVE file", path.display()))?;
    if &riff[..4] != b"RIFF" || &riff[8..] != b"WAVE" {
        bail!("{} isn't a WAVE file", path.display());
    }
    let mut at = 12u64;
    let mut format_ok = false;
    loop {
        let mut head = [0u8; 8];
        f.read_exact(&mut head).map_err(|_| anyhow!("{} has no sample data", path.display()))?;
        let size = u64::from(u32::from_le_bytes(head[4..].try_into().unwrap()));
        at += 8;
        match &head[..4] {
            b"fmt " => {
                let mut fmt = vec![0u8; size as usize];
                f.read_exact(&mut fmt)?;
                let word = |i: usize| u16::from_le_bytes([fmt[i], fmt[i + 1]]);
                let rate = u32::from_le_bytes(fmt[4..8].try_into().unwrap());
                // PCM, or WAVE_FORMAT_EXTENSIBLE holding PCM
                let pcm = word(0) == 1 || (word(0) == 0xFFFE && fmt.len() >= 26 && word(24) == 1);
                if fmt.len() < 16 || !pcm || word(2) != 2 || rate != 44_100 || word(14) != 16 {
                    bail!("{} isn't CD audio (16-bit stereo PCM at 44.1 kHz)", path.display());
                }
                format_ok = true;
            }
            b"data" => {
                if !format_ok {
                    bail!("{} has no format chunk before its samples", path.display());
                }
                let len = std::fs::metadata(path)?.len();
                return Ok((at, size.min(len.saturating_sub(at))));
            }
            _ => {
                f.seek_relative((size + (size & 1)) as i64)?;
            }
        }
        at += size + (size & 1);
    }
}

/// A CUE sheet and its files, laid out as chdman would lay them out in a CHD.
fn read_cue(path: &Path) -> Result<DiscToc> {
    let text = std::fs::read(path).with_context(|| format!("can't open {}", path.display()))?;
    let text = String::from_utf8_lossy(&text);
    let dir = path.parent().unwrap_or(Path::new(""));
    let mut files: Vec<CueFile> = Vec::new();
    let mut tracks: Vec<CueTrack> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        let (word, args) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let args = args.trim();
        let at = || format!("line {}", n + 1);
        match word.to_ascii_uppercase().as_str() {
            "FILE" => {
                let (name, kind) = cue_file_name(args).ok_or_else(|| anyhow!("bad FILE line ({})", at()))?;
                let file = dir.join(&name);
                let (base, len, swap) = match kind.as_str() {
                    "BINARY" | "MOTOROLA" => {
                        let len = std::fs::metadata(&file)
                            .with_context(|| format!("can't find {name}, which the CUE sheet names"))?
                            .len();
                        (0, len, kind == "MOTOROLA")
                    }
                    "WAVE" => {
                        let (base, len) = wave_data(&file)?;
                        (base, len, false)
                    }
                    other => {
                        bail!("{name} is a {other} file; only BINARY and WAVE files are supported")
                    }
                };
                files.push(CueFile { path: file, base, len, swap });
            }
            "TRACK" => {
                let mut it = args.split_whitespace();
                let number: u64 =
                    it.next().and_then(|v| v.parse().ok()).ok_or_else(|| anyhow!("bad TRACK line ({})", at()))?;
                let kind = match it.next().unwrap_or("").to_ascii_uppercase().as_str() {
                    "AUDIO" => TrackKind::Audio,
                    "MODE1/2048" => TrackKind::Data { sector_size: 2048, mode: 1 },
                    "MODE1/2352" => TrackKind::Data { sector_size: 2352, mode: 1 },
                    "MODE2/2352" => TrackKind::Data { sector_size: 2352, mode: 2 },
                    other => bail!("track {number} has an unsupported type ({other})"),
                };
                if files.is_empty() {
                    bail!("track {number} comes before any FILE line");
                }
                if number != tracks.len() as u64 + 1 || number > 99 {
                    bail!("track {number} is out of order");
                }
                tracks.push(CueTrack {
                    number,
                    kind,
                    file: files.len() - 1,
                    index0: None,
                    index1: None,
                    pregap: 0,
                    postgap: 0,
                });
            }
            "INDEX" | "PREGAP" | "POSTGAP" => {
                let t = tracks.last_mut().ok_or_else(|| anyhow!("{word} before any TRACK ({})", at()))?;
                if t.file != files.len() - 1 {
                    bail!("track {} spans two files, which isn't supported", t.number);
                }
                match word.to_ascii_uppercase().as_str() {
                    "PREGAP" => t.pregap = msf(args)?,
                    "POSTGAP" => t.postgap = msf(args)?,
                    _ => {
                        let (index, time) =
                            args.split_once(char::is_whitespace).ok_or_else(|| anyhow!("bad INDEX line ({})", at()))?;
                        match index.parse::<u32>() {
                            Ok(0) => t.index0 = Some(msf(time)?),
                            Ok(1) => t.index1 = Some(msf(time)?),
                            Ok(_) => {} // later indexes are inside the track
                            Err(_) => bail!("bad INDEX line ({})", at()),
                        }
                    }
                }
            }
            _ => {} // REM, CATALOG, TITLE, PERFORMER, FLAGS, ISRC, ...
        }
    }
    if tracks.is_empty() {
        bail!("the CUE sheet has no tracks");
    }

    // Byte offset of each track's INDEX 01 (and first index) in its file. Within one file
    // each sector has the size of the track it belongs to.
    let stride = |t: &CueTrack| match t.kind {
        TrackKind::Data { sector_size, .. } => u64::from(sector_size),
        TrackKind::Audio => 2352,
    };
    let mut out: Vec<CdTrack> = Vec::new();
    let mut toc_end = 0u64;
    let mut prev: Option<(usize, u64, u64)> = None; // (file, INDEX 01 sector, its byte offset)
    for (i, t) in tracks.iter().enumerate() {
        let index1 = t.index1.ok_or_else(|| anyhow!("track {} has no INDEX 01", t.number))?;
        let first = t.index0.unwrap_or(index1);
        if first > index1 {
            bail!("track {}'s INDEX 00 comes after its INDEX 01", t.number);
        }
        if t.index0.is_some() && t.pregap > 0 {
            bail!("track {} has both a PREGAP and an INDEX 00, which isn't supported", t.number);
        }
        let file = &files[t.file];
        let first_byte = match prev {
            Some((f, p1, p1_byte)) if f == t.file => {
                if first < p1 {
                    bail!("track {} starts before track {} in {}", t.number, t.number - 1, file.path.display());
                }
                p1_byte + (first - p1) * stride(&tracks[i - 1])
            }
            _ => file.base + first * stride(t),
        };
        let index1_byte = first_byte + (index1 - first) * stride(t);
        // The track runs to the next track's first index in the same file, or the file's end.
        let frames = match tracks.get(i + 1).filter(|n| n.file == t.file) {
            Some(n) => {
                let next_first = n.index0.or(n.index1).ok_or_else(|| anyhow!("track {} has no INDEX 01", n.number))?;
                next_first
                    .checked_sub(index1)
                    .ok_or_else(|| anyhow!("track {} starts before track {}", n.number, t.number))?
            }
            // As chdman: a sector the file ends part way through isn't part of the disc.
            None => (file.base + file.len).saturating_sub(index1_byte) / stride(t),
        };
        let stored = index1 - first;
        let start = if out.is_empty() { 0 } else { toc_end + stored + t.pregap };
        let end = start + frames;
        out.push(CdTrack {
            number: t.number as u8,
            kind: t.kind,
            start,
            end,
            source: Source::File { file: t.file, offset: index1_byte, stride: stride(t), swap: file.swap },
            stored_pregap: stored,
            postgap: t.postgap,
        });
        toc_end = end + t.postgap;
        prev = Some((t.file, index1, index1_byte));
    }
    check_length(toc_end)?;
    Ok(DiscToc {
        tracks: out,
        end: toc_end,
        format: ImageFormat::Cue,
        path: path.to_path_buf(),
        files: files.into_iter().map(|f| f.path).collect(),
    })
}

/// The files a GDI sheet names, without checking them.
pub fn gdi_files(gdi: &Path) -> Vec<PathBuf> {
    let dir = gdi.parent().unwrap_or(Path::new(""));
    std::fs::read(gdi)
        .map(|t| {
            String::from_utf8_lossy(&t).lines().skip(1).filter_map(|l| gdi_line(l).map(|g| dir.join(g.name))).collect()
        })
        .unwrap_or_default()
}

/// One track line of a GDI sheet: `number lba type sector_size file offset`, where the
/// file name may be in quotes and hold spaces.
struct GdiLine {
    number: u64,
    lba: u64,
    audio: bool,
    sector_size: u64,
    name: String,
}

fn gdi_line(line: &str) -> Option<GdiLine> {
    let mut it = line.split_whitespace();
    let number = it.next()?.parse().ok()?;
    let lba = it.next()?.parse().ok()?;
    let kind: u32 = it.next()?.parse().ok()?;
    let sector_size = it.next()?.parse().ok()?;
    let rest: Vec<&str> = it.collect();
    let rest = rest.join(" ");
    let name = if let Some(q) = rest.strip_prefix('"') {
        q[..q.find('"')?].to_string()
    } else {
        rest.split_whitespace().next()?.to_string()
    };
    Some(GdiLine { number, lba, audio: kind == 0, sector_size, name })
}

/// A Dreamcast GDI sheet: a file per track, each track at the sector the sheet gives
/// (the high-density area starts at 45000). Audio files are raw little-endian samples.
fn read_gdi(path: &Path) -> Result<DiscToc> {
    let text = std::fs::read(path).with_context(|| format!("can't open {}", path.display()))?;
    let text = String::from_utf8_lossy(&text);
    let dir = path.parent().unwrap_or(Path::new(""));
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let count: usize = lines
        .next()
        .and_then(|l| l.parse().ok())
        .ok_or_else(|| anyhow!("the GDI sheet doesn't start with its track count"))?;
    let mut tracks: Vec<CdTrack> = Vec::new();
    let mut files = Vec::new();
    for line in lines.take(count) {
        let g = gdi_line(line).ok_or_else(|| anyhow!("bad track line {line:?}"))?;
        if g.number != tracks.len() as u64 + 1 || g.number > 99 {
            bail!("track {} is out of order", g.number);
        }
        let kind = match (g.audio, g.sector_size) {
            (true, 2352) => TrackKind::Audio,
            (false, 2352) => TrackKind::Data { sector_size: 2352, mode: 1 },
            (false, 2048) => TrackKind::Data { sector_size: 2048, mode: 1 },
            _ => bail!("track {} has an unsupported type or sector size ({line:?})", g.number),
        };
        let file = dir.join(&g.name);
        let len = std::fs::metadata(&file)
            .with_context(|| format!("can't find {}, which the GDI sheet names", g.name))?
            .len();
        if let Some(prev) = tracks.last() {
            if g.lba < prev.end {
                bail!("track {} starts inside track {}", g.number, prev.number);
            }
        }
        tracks.push(CdTrack {
            number: g.number as u8,
            kind,
            start: g.lba,
            end: g.lba + len / g.sector_size,
            source: Source::File { file: files.len(), offset: 0, stride: g.sector_size, swap: false },
            stored_pregap: 0,
            postgap: 0,
        });
        files.push(file);
    }
    if tracks.len() != count || count == 0 {
        bail!("the GDI sheet lists {count} tracks but has {} track lines", tracks.len());
    }
    let end = tracks.last().map(|t| t.end).unwrap_or(0);
    Ok(DiscToc { tracks, end, format: ImageFormat::Gdi, path: path.to_path_buf(), files })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every read gives what the file holds there, whole, wherever the reads and seeks fall
    /// against the read-ahead's blocks; short only at the file's end
    #[test]
    fn read_ahead_reads_what_the_file_holds() {
        let path = std::env::temp_dir().join(format!("beehive-read-ahead-{}", std::process::id()));
        let len = READ_AHEAD * 3 + 1234;
        let data: Vec<u8> = (0..len).map(|i| (i * 7 + i / 251) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        let mut r = ReadAhead::new(File::open(&path).unwrap());
        // (where, how much): within a block, across a block's end, back, more than a block,
        // past the file's end
        let reads = [(0, 100), (READ_AHEAD - 10, 50), (5, 20_000), (READ_AHEAD / 2, READ_AHEAD * 2), (len - 30, 100), (len, 10)];
        for (at, n) in reads {
            r.seek(SeekFrom::Start(at as u64)).unwrap();
            let mut out = vec![0; n];
            let got = r.read(&mut out).unwrap();
            let want = n.min(len.saturating_sub(at));
            assert_eq!(got, want, "a read of {n} at {at}");
            assert_eq!(&out[..got], &data[at..at + got], "the bytes of a read of {n} at {at}");
        }
        assert_eq!(r.seek(SeekFrom::End(-4)).unwrap(), len as u64 - 4);
        assert_eq!(r.seek(SeekFrom::Current(2)).unwrap(), len as u64 - 2);
        std::fs::remove_file(&path).unwrap();
    }
}
