//! PSP discs: a UMD image (`.iso`) made into a DVD `.chd`, as `chdman createdvd` writes
//! one, which PPSSPP reads (its CHDFileBlockDevice): 2048-byte units, hunks of two,
//! chdman's hard disk codecs (LZMA, Deflate, Huffman, FLAC; whichever is smallest per
//! hunk), and an empty `DVD ` metadata entry. On a test image the result has the same
//! SHA-1 as chdman's. Each `.chd` is read back whole and compared hunk by hunk with the
//! image before it takes its final name.

use crate::pack::{Cancelled, Progress};
use anyhow::{bail, Context, Result};
use chd::write::{ChdWriteOptions, ChdWriter};
use std::ffi::CString;
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// A UMD's sectors, as a DVD `.chd`'s units.
pub const SECTOR: usize = 2048;

/// chdman's DVD metadata tag (DVD_METADATA_TAG).
pub const DVD_TAG: u32 = u32::from_be_bytes(*b"DVD ");

/// A PSP game: its disc image.
#[derive(Debug, Clone)]
pub struct PspDisc {
    /// The game's name: its file's name without extension.
    pub base_name: String,
    /// The `.iso`.
    pub image: PathBuf,
    pub bytes: u64,
}

impl PspDisc {
    /// Opens the PSP disc image `path`: an ISO 9660 image whose volume descriptor names
    /// the system "PSP GAME".
    pub fn open(path: &Path) -> Result<PspDisc> {
        if !is_psp_iso(path)? {
            bail!("{} isn't a PSP disc (no \"PSP GAME\" in its volume descriptor)", path.display());
        }
        let bytes = std::fs::metadata(path)?.len();
        if bytes == 0 || bytes % SECTOR as u64 != 0 {
            bail!("{} is {bytes} bytes, not whole 2048-byte sectors", path.display());
        }
        Ok(PspDisc {
            base_name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            image: path.to_path_buf(),
            bytes,
        })
    }
}

/// Is `path` an ISO 9660 image of a PSP disc: its primary volume descriptor (sector 16)
/// with the system identifier "PSP GAME"?
pub fn is_psp_iso(path: &Path) -> Result<bool> {
    let mut f = File::open(path).with_context(|| format!("can't open {}", path.display()))?;
    let mut pvd = [0u8; SECTOR];
    if f.seek(SeekFrom::Start(16 * SECTOR as u64)).is_err() || f.read_exact(&mut pvd).is_err() {
        return Ok(false);
    }
    Ok(pvd[0] == 1 && &pvd[1..6] == b"CD001" && pvd[8..].starts_with(b"PSP GAME"))
}

/// Is `path` a DVD `.chd` (a PSP game's, say): one with a `DVD ` metadata entry?
pub fn is_dvd_chd(path: &Path) -> bool {
    let Ok(f) = File::open(path) else { return false };
    let Ok(mut c) = chd::Chd::open(std::io::BufReader::new(f), None) else { return false };
    use chd::metadata::MetadataTag;
    c.metadata_refs().any(|m| m.is_ok_and(|m| m.metatag() == DVD_TAG))
}

fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Cancelled.into());
    }
    Ok(())
}

/// Writes `disc` as a DVD `.chd` at `output` (through `output.chd.partial`, removed if
/// anything fails), and returns its size. Progress: [`Progress::Data`] while writing,
/// then [`Progress::Verifying`].
pub fn write_dvd_chd(
    disc: &PspDisc,
    output: &Path,
    progress: &(dyn Fn(Progress) + Sync),
    cancel: &AtomicBool,
) -> Result<u64> {
    let partial = output.with_extension("chd.partial");
    let r = write_and_check(disc, output, &partial, progress, cancel);
    if r.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    r
}

fn write_and_check(
    disc: &PspDisc,
    output: &Path,
    partial: &Path,
    progress: &(dyn Fn(Progress) + Sync),
    cancel: &AtomicBool,
) -> Result<u64> {
    let len = disc.bytes;
    let mut src = File::open(&disc.image).with_context(|| format!("can't open {}", disc.image.display()))?;
    let options = ChdWriteOptions::dvd().logical_bytes(len);
    let hunk = options.sizes().0 as usize;
    let file = BufWriter::new(File::create(partial).with_context(|| format!("can't create {}", partial.display()))?);
    let mut chd = ChdWriter::new(file, options)?;
    let empty = CString::new("").expect("no NUL");
    chd.add_metadata(DVD_TAG, empty.as_c_str(), true)?;
    let hunks = len.div_ceil(hunk as u64);
    let mut buf = vec![0u8; hunk];
    let read_hunk = |src: &mut File, buf: &mut [u8], n: u64| -> Result<()> {
        buf.fill(0);
        let want = ((len - n * hunk as u64) as usize).min(hunk);
        src.read_exact(&mut buf[..want]).with_context(|| format!("reading {}", disc.image.display()))?;
        Ok(())
    };
    progress(Progress::Data { done: 0, total: len });
    for n in 0..hunks {
        check(cancel)?;
        read_hunk(&mut src, &mut buf, n)?;
        chd.write_hunk(&buf)?;
        if n % 256 == 0 {
            progress(Progress::Data { done: n * hunk as u64, total: len });
        }
    }
    progress(Progress::Data { done: len, total: len });
    let f = chd.finish()?.into_inner().map_err(|e| anyhow::anyhow!("{}", e.error()))?;
    f.sync_all()?;
    drop(f);

    // Read back: every hunk as the image has it.
    progress(Progress::Verifying);
    let mut c = chd::Chd::open(File::open(partial)?, None)?;
    let h = c.header();
    if h.hunk_size() as usize != hunk || h.unit_bytes() as usize != SECTOR || h.logical_bytes() != len {
        bail!("the new .chd's header doesn't match the image");
    }
    src.seek(SeekFrom::Start(0))?;
    let mut got = c.get_hunksized_buffer();
    let mut comp = Vec::new();
    for n in 0..hunks {
        check(cancel)?;
        read_hunk(&mut src, &mut buf, n)?;
        c.hunk(n as u32)?.read_hunk_in(&mut comp, &mut got)?;
        if got != buf {
            bail!("block {n} of the new .chd read back different from the image");
        }
    }
    std::fs::rename(partial, output)?;
    Ok(std::fs::metadata(output)?.len())
}
