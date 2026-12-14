//! Pictures inside a `.hive` (SPEC.md §12): box art, title screen and screenshot, kept
//! under `media/` and listed in the manifest's `media` field. Emulator cores never look
//! at them; frontends (the Beehive app) show them.
//!
//! Adding, replacing or removing pictures rewrites the pack: the new manifest first, then
//! every other entry copied byte for byte (never recompressed), then the pictures. The new
//! file is checked against the old one before it takes the old one's place.

use crate::manifest::*;
use crate::verify;
use anyhow::{bail, Context, Result};
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// A picture to put in a pack.
#[derive(Debug, Clone)]
pub struct Picture {
    pub kind: MediaKind,
    pub bytes: Vec<u8>,
    /// Where it came from: a URL, or "file".
    pub source: Option<String>,
}

/// What to change in a pack's media.
#[derive(Debug, Clone, Default)]
pub struct MediaChange {
    pub pictures: Vec<Picture>,
    pub remove: Vec<MediaKind>,
    /// New name, tags and source of the facts; `None` keeps what's there.
    pub name: Option<String>,
    pub tags: Option<Vec<String>>,
    pub source: Option<String>,
}

/// The file extension of a picture, from its first bytes: PNG, JPEG, GIF or WebP.
pub fn picture_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

/// The bytes of one picture in a pack, if it has that picture.
pub fn read_picture(path: &Path, kind: MediaKind) -> Result<Option<Vec<u8>>> {
    let (mut zip, m) = verify::open(path)?;
    match m.media.get(kind) {
        Some(f) => Ok(Some(verify::read_entry(&mut zip, &f.path)?)),
        None => Ok(None),
    }
}

/// Today's date and time in UTC, ISO 8601 (to the second).
fn now_iso() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem / 60 % 60, rem % 60)
}

/// Applies `change` to the pack at `path` and returns its new manifest.
pub fn update_media(path: &Path, change: &MediaChange) -> Result<Manifest> {
    let (mut zip, old) = verify::open(path)?;
    let mut m = old.clone();

    // The pictures that stay, read before the pack is rewritten.
    let mut bytes: HashMap<MediaKind, Vec<u8>> = HashMap::new();
    for (kind, f) in old.media.files() {
        if !change.remove.contains(&kind) && !change.pictures.iter().any(|p| p.kind == kind) {
            bytes.insert(kind, verify::read_entry(&mut zip, &f.path)?);
        }
    }
    for kind in &change.remove {
        *m.media.slot(*kind) = None;
    }
    for p in &change.pictures {
        let ext = picture_extension(&p.bytes)
            .with_context(|| format!("the {} isn't a PNG, JPEG, GIF or WebP picture", p.kind.id()))?;
        *m.media.slot(p.kind) = Some(MediaFile {
            path: format!("media/{}.{ext}", p.kind.id()),
            sha1: hex::encode(Sha1::digest(&p.bytes)),
            source: p.source.clone(),
        });
        bytes.insert(p.kind, p.bytes.clone());
    }
    if let Some(n) = &change.name {
        m.media.name = Some(n.clone()).filter(|n| !n.is_empty());
    }
    if let Some(t) = &change.tags {
        m.media.tags = t.clone();
    }
    if let Some(s) = &change.source {
        m.media.source = Some(s.clone());
    }
    m.media.updated = if m.media.files().next().is_some() || m.media.name.is_some() { Some(now_iso()) } else { None };
    if m.media.files().next().is_none() && m.media.name.is_none() {
        m.media = Media::default();
    }
    m.validate()?;

    let partial: PathBuf = {
        let mut p = path.as_os_str().to_owned();
        p.push(".partial");
        p.into()
    };
    let result = (|| -> Result<()> {
        let file = File::create(&partial).with_context(|| format!("can't create {}", partial.display()))?;
        let mut out = ZipWriter::new(BufWriter::new(file));
        let stored = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default());
        out.start_file(MANIFEST_PATH, stored)?;
        out.write_all(&serde_json::to_vec_pretty(&m)?)?;
        let mut kept = Vec::new();
        for i in 1..zip.len() {
            let entry = zip.by_index_raw(i)?;
            let name = entry.name()?.to_string();
            if name.starts_with("media/") {
                continue;
            }
            kept.push((name, entry.crc32(), entry.size()));
            out.raw_copy_file(entry)?;
        }
        for (kind, f) in m.media.files() {
            out.start_file(&f.path, stored)?;
            out.write_all(&bytes[&kind])?;
        }
        out.finish()?.flush()?;

        // The new pack: the same entries (by name, CRC and size), the new manifest, and
        // the pictures it lists.
        let (mut check, back) = verify::open(&partial)?;
        if back != m {
            bail!("the rewritten manifest reads back differently");
        }
        for (name, crc, size) in &kept {
            let e = check.by_name(name).with_context(|| format!("{name} went missing"))?;
            if e.crc32() != *crc || e.size() != *size || e.compression() != CompressionMethod::Stored {
                bail!("{name} changed while rewriting the pack");
            }
        }
        for (kind, f) in m.media.files() {
            if hex::encode(Sha1::digest(verify::read_entry(&mut check, &f.path)?)) != f.sha1 {
                bail!("the {} picture didn't read back", kind.id());
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            std::fs::rename(&partial, path).with_context(|| format!("can't replace {}", path.display()))?;
            Ok(m)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            Err(e)
        }
    }
}

/// The tags in a No-Intro or Redump name: "Sonic CD (USA) (En,Ja)" → ["USA", "En,Ja"].
pub fn name_tags(name: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut rest = name;
    while let Some(open) = rest.find(['(', '[']) {
        let close = if rest[open..].starts_with('(') { ')' } else { ']' };
        let Some(len) = rest[open + 1..].find(close) else { break };
        tags.push(rest[open + 1..open + 1 + len].trim().to_string());
        rest = &rest[open + 2 + len..];
    }
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_come_out_of_a_name() {
        assert_eq!(name_tags("Sonic CD (USA) (En,Ja) [!]"), vec!["USA", "En,Ja", "!"]);
        assert!(name_tags("Plain").is_empty());
    }

    #[test]
    fn dates_are_iso() {
        let d = now_iso();
        assert_eq!(d.len(), 20, "{d}");
        assert!(d.starts_with("20") && d.ends_with('Z'), "{d}");
    }

    #[test]
    fn pictures_are_recognised() {
        assert_eq!(picture_extension(b"\x89PNG\r\n\x1a\nxxxx"), Some("png"));
        assert_eq!(picture_extension(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(picture_extension(b"<html>"), None);
    }
}
