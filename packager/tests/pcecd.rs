//! Packing the fake PC Engine CD in tests/fixtures (made by make_test_disc.py; no real game).

use beehive::game::{find_games, Game};
use beehive::manifest::{DataCodec, System, TocTrackType};
use beehive::pack::{pack_with, PackOptions, Preset};
use beehive::seekable::SeekableReader;
use sha1::{Digest, Sha1};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("beehive-pce-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn copy_fixture(dir: &Path, fixture: &str, to: &str) -> PathBuf {
    let to = dir.join(to);
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(fixture), &to).unwrap();
    to
}

fn options(preset: Preset) -> PackOptions {
    PackOptions { preset, audio: None, data: DataCodec::ZstdSeekable, zstd_level: 3, title: None }
}

fn entry(hive: &Path, name: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(hive).unwrap()).unwrap();
    let mut buf = Vec::new();
    zip.by_name(name).unwrap().read_to_end(&mut buf).unwrap();
    buf
}

/// The user data make_test_disc.py put in the two data tracks, in disc order: 40 sectors
/// (the second with the PC Engine CD-ROM boot text), then 30 ending in an all-zero sector.
fn user_data() -> Vec<u8> {
    let mut out = Vec::new();
    for (count, seed) in [(40usize, 1usize), (30, 2)] {
        for j in 0..count {
            let mut user: Vec<u8> = (0..2048usize).map(|k| (((j * 17 + k * 5 + seed) ^ (k >> 2)) & 0xFF) as u8).collect();
            if seed == 1 && j == 1 {
                user[32..55].copy_from_slice(b"PC Engine CD-ROM SYSTEM");
            }
            if seed == 2 && j == count - 1 {
                user = vec![0; 2048];
            }
            out.extend(user);
        }
    }
    out
}

#[test]
fn packs_a_pc_engine_cd_game() {
    let dir = scratch("pack");
    let chd = copy_fixture(&dir, "test-pcecd.chd", "Fake PC Engine CD (Japan).chd");
    assert!(matches!(Game::open(&chd).unwrap(), Game::PceCd(_)));

    let out = dir.join("out.hive");
    let report = pack_with(&chd, &out, &options(Preset::Handheld), &|_| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(report.tracks, 3);

    let m = beehive::verify::verify(&out).unwrap();
    assert_eq!(m.system, System::Pcecd);
    assert!(m.rom.is_none());
    let disc = m.disc.as_ref().unwrap();
    // Laid out as Beetle PCE Fast lays out the CHD: each stored pregap starts its track's
    // gap. Only track 3's pregap holds sound, so only it is kept; the data tracks'
    // pregaps are what the core generates anyway.
    let toc: Vec<(u8, TocTrackType, u64, u64, u64)> =
        disc.toc.iter().map(|t| (t.number, t.kind, t.start, t.end, t.pregap)).collect();
    assert_eq!(
        toc,
        [
            (1, TocTrackType::Audio, 0, 75, 0),
            (2, TocTrackType::Data, 300, 340, 0),
            (3, TocTrackType::Audio, 490, 535, 150),
            (4, TocTrackType::Data, 760, 790, 0),
            (5, TocTrackType::Audio, 940, 978, 0),
        ]
    );
    assert_eq!(disc.end, 978);

    // Both data tracks, as user data, in one compressed stream.
    let data = disc.data.as_ref().unwrap();
    assert_eq!((data.codec, data.sector_size, data.mode, data.sectors), (DataCodec::ZstdSeekable, 2048, 1, 70));
    let want = user_data();
    assert_eq!(data.sha1, hex::encode(Sha1::digest(&want)));
    let blob = entry(&out, &data.path);
    let mut reader = SeekableReader::new(&blob).unwrap();
    let mut got = vec![0u8; want.len()];
    assert_eq!(reader.read_at(0, &mut got).unwrap(), want.len());
    assert!(got == want);

    // The all-zero sector can't be rebuilt from its user data, so it's kept whole.
    let x = data.exceptions.as_ref().unwrap();
    assert_eq!(x.sectors, [789]);
    assert_eq!(entry(&out, &x.path), vec![0u8; 2352]);

    // Track 3's audio starts with its pregap.
    let t3 = m.tracks.iter().find(|t| t.number == 3).unwrap();
    assert_eq!(t3.samples, (45 + 150) * 588);
}

#[test]
fn pc_engine_cd_packs_need_vorbis() {
    let dir = scratch("flac");
    let chd = copy_fixture(&dir, "test-pcecd.chd", "Fake.chd");
    let err = pack_with(&chd, &dir.join("out.hive"), &options(Preset::Archival), &|_| {}, &AtomicBool::new(false))
        .unwrap_err();
    assert!(format!("{err:#}").contains("Beetle PCE Fast"), "{err:#}");
    assert!(!dir.join("out.hive").exists());
}

#[test]
fn finds_sega_cd_and_pc_engine_cd_discs_side_by_side() {
    let dir = scratch("find");
    copy_fixture(&dir, "test-pcecd.chd", "A PC Engine game.chd");
    copy_fixture(&dir, "test-segacd.chd", "B Sega CD game.chd");
    // An MSU-MD disc alone is neither, and is left out quietly.
    copy_fixture(&dir, "test-disc-audio.chd", "C music.chd");
    let games = find_games(&dir, false).unwrap();
    let kinds: Vec<&str> = games
        .iter()
        .map(|g| match g {
            Ok(Game::PceCd(_)) => "pce",
            Ok(Game::SegaCd(_)) => "segacd",
            Ok(_) => "other",
            Err(_) => "problem",
        })
        .collect();
    assert_eq!(kinds, ["pce", "segacd"]);
}

#[test]
fn a_sega_cd_disc_is_not_taken_for_a_pc_engine_cd() {
    let dir = scratch("notpce");
    let chd = copy_fixture(&dir, "test-segacd.chd", "Fake.chd");
    let err = beehive::discgame::DiscGame::open_pcecd(&chd).unwrap_err();
    assert!(format!("{err:#}").contains("isn't a PC Engine CD disc"), "{err:#}");
}
