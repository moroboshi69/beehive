//! Checking a `.hive` file against its manifest (SPEC.md §7 step 6).

use crate::manifest::*;
use crate::{audio, seekable};
use anyhow::{bail, Context, Result};
use sha1::{Digest, Sha1};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::Path;
use zip::{CompressionMethod, ZipArchive};

type Zip = ZipArchive<BufReader<File>>;

pub fn open(path: &Path) -> Result<(Zip, Manifest)> {
    let file = File::open(path).with_context(|| format!("can't open {}", path.display()))?;
    let mut zip = ZipArchive::new(BufReader::new(file)).context("not a zip file, so not a .hive pack")?;
    if zip.is_empty() || zip.by_index(0)?.name()? != MANIFEST_PATH {
        bail!("first entry isn't {MANIFEST_PATH}, so this isn't a Beehive pack");
    }
    let manifest: Manifest = serde_json::from_reader(zip.by_index(0)?).context("manifest.json is invalid")?;
    manifest.validate()?;
    Ok((zip, manifest))
}

pub fn read_entry(zip: &mut Zip, name: &str) -> Result<Vec<u8>> {
    let mut entry = zip.by_name(name).with_context(|| format!("entry {name} is missing"))?;
    let mut buf = Vec::with_capacity(entry.size() as usize);
    entry.read_to_end(&mut buf)?;
    Ok(buf)
}

pub fn verify(path: &Path) -> Result<Manifest> {
    let (mut zip, manifest) = open(path)?;

    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        if entry.compression() != CompressionMethod::Stored {
            bail!("entry {} is zip-compressed; every entry must be stored", entry.name()?);
        }
    }

    if let Some(rom_entry) = &manifest.rom {
        let rom = read_entry(&mut zip, &rom_entry.path)?;
        if hex::encode(Sha1::digest(&rom)) != rom_entry.sha1 {
            bail!("ROM checksum doesn't match the manifest");
        }
    }

    if let Some(data) = &manifest.data {
        verify_data(&read_entry(&mut zip, &data.path)?, data)?;
    }

    if let Some(d) = manifest.disc.as_ref().and_then(|d| d.data.as_ref()) {
        let as_data = DataEntry {
            path: d.path.clone(),
            codec: d.codec,
            size: d.sectors * u64::from(d.sector_size),
            sha1: d.sha1.clone(),
        };
        verify_data(&read_entry(&mut zip, &d.path)?, &as_data).context("the disc's data track")?;
        if let Some(x) = &d.exceptions {
            let raw = read_entry(&mut zip, &x.path)?;
            if raw.len() != x.sectors.len() * crate::cdsector::RAW || hex::encode(Sha1::digest(&raw)) != x.sha1 {
                bail!("the disc's exception sectors don't match the manifest");
            }
        }
    }

    for (kind, f) in manifest.media.files() {
        let bytes = read_entry(&mut zip, &f.path)?;
        if hex::encode(Sha1::digest(&bytes)) != f.sha1 {
            bail!("the {} picture doesn't match the manifest", kind.id());
        }
    }

    for t in &manifest.tracks {
        let bytes = read_entry(&mut zip, &t.path)?;
        let info = audio::decode_check(&bytes, t.codec).with_context(|| format!("track {}", t.number))?;
        if info.frames != t.samples {
            bail!("track {}: decodes to {} frames, manifest says {}", t.number, info.frames, t.samples);
        }
        if let (Some(want), Some(got)) = (&t.audio_sha1, &info.audio_sha1) {
            if want != got {
                bail!("track {}: decoded audio differs from the original", t.number);
            }
        }
    }
    Ok(manifest)
}

fn verify_data(blob: &[u8], entry: &DataEntry) -> Result<()> {
    match entry.codec {
        DataCodec::Raw => {
            if blob.len() as u64 != entry.size || hex::encode(Sha1::digest(blob)) != entry.sha1 {
                bail!("data file doesn't match the manifest");
            }
        }
        DataCodec::ZstdSeekable => {
            // Pass 1: plain sequential zstd decode (skips the seek table on its own).
            let mut seq = HashWriter::default();
            zstd::stream::copy_decode(blob, &mut seq).context("data file isn't valid zstd")?;
            if seq.len != entry.size || seq.hex() != entry.sha1 {
                bail!("data file doesn't decompress to the original");
            }
            // Pass 2: random-access reads in odd-sized chunks, crossing frame boundaries,
            // the way the emulator will read it.
            let mut reader = seekable::SeekableReader::new(blob)?;
            if reader.len() != entry.size {
                bail!("data file seek table size doesn't match the manifest");
            }
            let mut rnd = HashWriter::default();
            let mut buf = vec![0u8; 100_003];
            let mut pos = 0u64;
            while pos < reader.len() {
                let n = reader.read_at(pos, &mut buf)?;
                rnd.write_all(&buf[..n])?;
                pos += n as u64;
            }
            if rnd.hex() != entry.sha1 {
                bail!("data file random-access reads don't match the original");
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct HashWriter {
    hasher: Sha1,
    len: u64,
}

impl HashWriter {
    fn hex(&self) -> String {
        hex::encode(self.hasher.clone().finalize())
    }
}

impl Write for HashWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.hasher.update(buf);
        self.len += buf.len() as u64;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
