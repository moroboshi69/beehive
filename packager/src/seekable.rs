//! The zstd "seekable format" used for the MSU-1 data file (SPEC.md §5).
//!
//! Layout: independent zstd frames, then a skippable frame holding a seek table:
//!
//! ```text
//! [zstd frame 0][zstd frame 1]...[zstd frame N-1]
//! [0x184D2A5E u32][content size u32]
//!     N × [compressed size u32][decompressed size u32]
//!     [N u32][descriptor u8][0x8F92EAB1 u32]
//! ```
//! All integers are little-endian. We never set the checksum flag in the descriptor.
//! Format reference: <https://github.com/facebook/zstd/tree/dev/contrib/seekable_format>

use anyhow::{bail, Context, Result};
use std::io::{Read, Write};

const SKIPPABLE_MAGIC: u32 = 0x184D_2A5E;
const SEEKABLE_MAGIC: u32 = 0x8F92_EAB1;
const FOOTER_LEN: usize = 9;
/// Uncompressed bytes per frame. A random read decodes at most one frame.
pub const DEFAULT_FRAME_SIZE: usize = 256 * 1024;

/// Compresses `input` into `out` in the seekable format. Returns compressed bytes written.
pub fn compress(input: impl Read, out: impl Write, level: i32, frame_size: usize) -> Result<u64> {
    compress_with(input, out, level, frame_size, |_| Ok(()))
}

/// Like [`compress`], calling `progress` with the input bytes consumed so far after each
/// frame; an error from it stops compression and is returned.
pub fn compress_with(
    mut input: impl Read,
    mut out: impl Write,
    level: i32,
    frame_size: usize,
    mut progress: impl FnMut(u64) -> Result<()>,
) -> Result<u64> {
    let mut consumed = 0u64;
    let mut table: Vec<(u32, u32)> = Vec::new();
    let mut written = 0u64;
    // Frames are independent, so a batch of them is compressed in parallel and written
    // in order: the output is the same as compressing one frame at a time.
    let batch = rayon::current_num_threads().max(1) * 2;
    let mut chunks: Vec<Vec<u8>> = Vec::with_capacity(batch);
    let mut last = false;
    while !last {
        chunks.clear();
        while chunks.len() < batch {
            let mut chunk = vec![0u8; frame_size];
            let n = read_full(&mut input, &mut chunk)?;
            if n == 0 {
                last = true;
                break;
            }
            chunk.truncate(n);
            chunks.push(chunk);
            if n < frame_size {
                last = true;
                break;
            }
        }
        use rayon::prelude::*;
        let frames: Vec<Vec<u8>> =
            chunks.par_iter().map(|c| zstd::bulk::compress(c, level)).collect::<std::io::Result<_>>()?;
        for (chunk, frame) in chunks.iter().zip(&frames) {
            out.write_all(frame)?;
            written += frame.len() as u64;
            table.push((frame.len() as u32, chunk.len() as u32));
            consumed += chunk.len() as u64;
        }
        if !chunks.is_empty() {
            progress(consumed)?;
        }
    }

    let content_len = table.len() * 8 + FOOTER_LEN;
    let mut seek = Vec::with_capacity(8 + content_len);
    seek.extend_from_slice(&SKIPPABLE_MAGIC.to_le_bytes());
    seek.extend_from_slice(&(content_len as u32).to_le_bytes());
    for (c, d) in &table {
        seek.extend_from_slice(&c.to_le_bytes());
        seek.extend_from_slice(&d.to_le_bytes());
    }
    seek.extend_from_slice(&(table.len() as u32).to_le_bytes());
    seek.push(0); // descriptor: no checksums
    seek.extend_from_slice(&SEEKABLE_MAGIC.to_le_bytes());
    out.write_all(&seek)?;
    Ok(written + seek.len() as u64)
}

fn read_full(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match r.read(&mut buf[filled..])? {
            0 => break,
            n => filled += n,
        }
    }
    Ok(filled)
}

/// Random-access reader over a seekable zstd blob held in memory.
///
/// This is also the reference for how the emulator core should read the data file:
/// find the frame containing an offset, decode just that frame, and cache it.
pub struct SeekableReader<'a> {
    blob: &'a [u8],
    /// Per frame: (compressed offset, compressed size, decompressed offset, decompressed size).
    frames: Vec<(usize, usize, u64, usize)>,
    cache: Option<(usize, Vec<u8>)>,
}

impl<'a> SeekableReader<'a> {
    pub fn new(blob: &'a [u8]) -> Result<Self> {
        let le32 = |at: usize| u32::from_le_bytes(blob[at..at + 4].try_into().unwrap());
        if blob.len() < 8 + FOOTER_LEN {
            bail!("data file too short to be zstd-seekable");
        }
        let end = blob.len();
        if le32(end - 4) != SEEKABLE_MAGIC {
            bail!("data file has no zstd seek table");
        }
        // Checksums are allowed by the format; we just skip over them.
        let has_checksum = blob[end - 5] & 0x80 != 0;
        let entry_len = if has_checksum { 12 } else { 8 };
        let count = le32(end - FOOTER_LEN) as usize;
        let table_len = count * entry_len + FOOTER_LEN;
        let table_start = end
            .checked_sub(table_len + 8)
            .context("seek table is larger than the data file")?;
        if le32(table_start) != SKIPPABLE_MAGIC || le32(table_start + 4) as usize != table_len {
            bail!("corrupt zstd seek table header");
        }
        let mut frames = Vec::with_capacity(count);
        let (mut c_off, mut d_off) = (0usize, 0u64);
        for i in 0..count {
            let at = table_start + 8 + i * entry_len;
            let (c, d) = (le32(at) as usize, le32(at + 4) as usize);
            frames.push((c_off, c, d_off, d));
            c_off += c;
            d_off += d as u64;
        }
        if c_off != table_start {
            bail!("seek table doesn't match the compressed frames");
        }
        Ok(Self { blob, frames, cache: None })
    }

    /// Total uncompressed size.
    pub fn len(&self) -> u64 {
        self.frames.last().map_or(0, |f| f.2 + f.3 as u64)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    fn frame(&mut self, index: usize) -> Result<&[u8]> {
        if self.cache.as_ref().map(|(i, _)| *i) != Some(index) {
            let (c_off, c_len, _, d_len) = self.frames[index];
            let data = zstd::bulk::decompress(&self.blob[c_off..c_off + c_len], d_len)
                .with_context(|| format!("zstd frame {index} is corrupt"))?;
            if data.len() != d_len {
                bail!("zstd frame {index} has the wrong size");
            }
            self.cache = Some((index, data));
        }
        Ok(&self.cache.as_ref().unwrap().1)
    }

    /// Reads up to `buf.len()` bytes at `offset`. Returns how many bytes were read
    /// (fewer only at the end of the data).
    pub fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize> {
        let mut done = 0;
        while done < buf.len() {
            let pos = offset + done as u64;
            let index = self.frames.partition_point(|f| f.2 + f.3 as u64 <= pos);
            if index >= self.frames.len() {
                break;
            }
            let start = self.frames[index].2;
            let frame = self.frame(index)?;
            let within = (pos - start) as usize;
            let n = (frame.len() - within).min(buf.len() - done);
            buf[done..done + n].copy_from_slice(&frame[within..within + n]);
            done += n;
        }
        Ok(done)
    }
}
