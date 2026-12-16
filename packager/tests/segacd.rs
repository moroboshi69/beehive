//! Packing the fake Sega CD discs in tests/fixtures (made by make_test_disc.py; no real game).

use beehive::game::Game;
use beehive::manifest::{DataCodec, System, TocTrackType};
use beehive::pack::{pack_with, PackOptions, Preset};
use beehive::seekable::SeekableReader;
use sha1::{Digest, Sha1};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("beehive-scd-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn copy_disc(dir: &Path, fixture: &str) -> PathBuf {
    let to = dir.join("Fake Sega CD (USA).chd");
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(fixture), &to).unwrap();
    to
}

fn options(preset: Preset) -> PackOptions {
    PackOptions { preset, audio: None, data: DataCodec::ZstdSeekable, zstd_level: 3, title: None }
}

/// The user data make_test_disc.py put in each of the 300 data sectors.
fn user_data() -> Vec<u8> {
    let mut out = Vec::new();
    for s in 0..300usize {
        let mut user: Vec<u8> = (0..2048usize).map(|i| (((s * 13 + i * 7) ^ (i >> 3)) & 0xFF) as u8).collect();
        if s == 0 {
            user[..16].copy_from_slice(b"SEGADISCSYSTEM  ");
        }
        out.extend(user);
    }
    out
}

fn entry(hive: &Path, name: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(hive).unwrap()).unwrap();
    let mut buf = Vec::new();
    zip.by_name(name).unwrap().read_to_end(&mut buf).unwrap();
    buf
}

fn entry_names(hive: &Path) -> Vec<String> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(hive).unwrap()).unwrap();
    (0..zip.len()).map(|i| zip.by_index(i).unwrap().name().unwrap().to_string()).collect()
}

#[test]
fn packs_a_sega_cd_game() {
    let dir = scratch("pack");
    let chd = copy_disc(&dir, "test-segacd.chd");
    assert!(matches!(Game::open(&chd).unwrap(), Game::SegaCd(_)));

    let out = dir.join("out.hive");
    let work = std::sync::Mutex::new(Vec::new());
    let report = pack_with(&chd, &out, &options(Preset::Handheld), &|p| {
        if let beehive::pack::Progress::Work { done, total } = p {
            work.lock().unwrap().push((done, total));
        }
    }, &AtomicBool::new(false)).unwrap();
    assert_eq!(report.tracks, 2);
    // The data track unpacked, then both audio tracks read and encoded: each sector twice
    let work = work.into_inner().unwrap();
    assert!(work.windows(2).all(|w| w[0].0 < w[1].0), "work counts up: {work:?}");
    assert_eq!(work.last(), Some(&((300 + 2 * (52 + 38)) * 2352, (300 + 2 * (52 + 38)) * 2352)), "work reaches the disc's every sector");

    let m = beehive::verify::verify(&out).unwrap();
    assert_eq!(m.system, System::Megacd);
    assert!(m.rom.is_none());
    assert_eq!(m.title.as_deref(), Some("Fake Sega CD (USA)"));
    let disc = m.disc.as_ref().unwrap();
    let toc: Vec<(u8, TocTrackType, u64, u64)> = disc.toc.iter().map(|t| (t.number, t.kind, t.start, t.end)).collect();
    assert_eq!(
        toc,
        [(1, TocTrackType::Data, 0, 300), (2, TocTrackType::Audio, 450, 502), (3, TocTrackType::Audio, 652, 690)]
    );
    assert_eq!(disc.end, 690);

    // Raw Mode 1 sectors are stored as their user data only, compressed.
    let data = disc.data.as_ref().unwrap();
    assert_eq!((data.codec, data.sector_size, data.mode, data.sectors), (DataCodec::ZstdSeekable, 2048, 1, 300));
    let want = user_data();
    assert_eq!(data.sha1, hex::encode(Sha1::digest(&want)));
    let blob = entry(&out, &data.path);
    assert!(blob.len() < want.len() / 2, "data track isn't compressed: {} bytes", blob.len());
    let mut reader = SeekableReader::new(&blob).unwrap();
    let mut sector = vec![0u8; 2048];
    reader.read_at(123 * 2048, &mut sector).unwrap();
    assert_eq!(sector, want[123 * 2048..124 * 2048]);

    let tracks: Vec<(u16, u64, &str)> = m.tracks.iter().map(|t| (t.number, t.samples, t.path.as_str())).collect();
    assert_eq!(tracks, [(2, 52 * 588, "tracks/2.ogg"), (3, 38 * 588, "tracks/3.ogg")]);
    assert_eq!(entry_names(&out), ["manifest.json", "disc/data.zst", "tracks/2.ogg", "tracks/3.ogg"]);
    assert!(!beehive::pack::track_dir(&out).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A raw track with any sector that isn't plain Mode 1 is kept whole.
#[test]
fn keeps_a_track_with_other_sectors_raw() {
    let dir = scratch("mode2");
    let chd = copy_disc(&dir, "test-segacd-mode2.chd");
    let out = dir.join("out.hive");
    pack_with(&chd, &out, &options(Preset::Handheld), &|_| {}, &AtomicBool::new(false)).unwrap();
    let m = beehive::verify::verify(&out).unwrap();
    let data = m.disc.as_ref().unwrap().data.clone().unwrap();
    assert_eq!((data.codec, data.sector_size, data.sectors), (DataCodec::ZstdSeekable, 2352, 300));

    let blob = entry(&out, &data.path);
    let mut reader = SeekableReader::new(&blob).unwrap();
    let mut raw = vec![0u8; 2352];
    reader.read_at(7 * 2352, &mut raw).unwrap();
    assert_eq!(raw[15], 2, "sector 7 keeps its Mode 2 header");
    reader.read_at(8 * 2352, &mut raw).unwrap();
    assert_eq!(&raw[16..16 + 2048], &user_data()[8 * 2048..9 * 2048]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sega_cd_packs_need_vorbis() {
    let dir = scratch("flac");
    let chd = copy_disc(&dir, "test-segacd.chd");
    let out = dir.join("out.hive");
    let err = pack_with(&chd, &out, &options(Preset::Archival), &|_| {}, &AtomicBool::new(false)).unwrap_err();
    assert!(format!("{err:#}").contains("Sega CD packs need Vorbis"), "{err:#}");
    assert!(!out.exists() && !beehive::pack::track_dir(&out).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `.chd` alone that is neither a Sega CD nor a PC Engine CD disc is refused with a reason.
#[test]
fn refuses_a_disc_that_isnt_sega_cd() {
    let dir = scratch("not-scd");
    let chd = copy_disc(&dir, "test-disc-audio.chd");
    let err = Game::open(&chd).unwrap_err();
    assert!(
        format!("{err:#}").contains("isn't a Sega CD, PC Engine CD, Saturn, PlayStation, Dreamcast or PSP disc"),
        "{err:#}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
