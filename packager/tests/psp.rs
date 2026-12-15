//! PSP discs: a made-up UMD image (no real game) made into a DVD `.chd`.

use beehive::game::{find_games, Game, NotForBeehive};
use beehive::manifest::DataCodec;
use beehive::pack::{OutputFormat, PackOptions, Preset};
use beehive::psp::{DVD_TAG, SECTOR};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("beehive-psp-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn options() -> PackOptions {
    PackOptions { preset: Preset::Handheld, audio: None, data: DataCodec::ZstdSeekable, zstd_level: 3, title: None }
}

/// 21 sectors (an odd count: the last hunk half empty), not all alike, with a PSP's
/// primary volume descriptor at sector 16.
fn fake_iso(path: &Path) -> Vec<u8> {
    let mut data: Vec<u8> = (0..21 * SECTOR).map(|i| ((i * 7) ^ (i >> 11)) as u8).collect();
    let pvd = &mut data[16 * SECTOR..17 * SECTOR];
    pvd[0] = 1;
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[6] = 1;
    pvd[8..40].copy_from_slice(b"PSP GAME                        ");
    std::fs::write(path, &data).unwrap();
    data
}

#[test]
fn a_psp_disc_becomes_a_dvd_chd() {
    let dir = scratch("chd");
    let iso = dir.join("Fake PSP (USA).iso");
    let data = fake_iso(&iso);
    let g = Game::open(&iso).unwrap();
    assert!(matches!(g, Game::Psp(_)));
    assert_eq!(g.formats(), vec![OutputFormat::Chd]);
    assert!(g.pack(&dir.join("x.hive"), &options(), &|_| {}, &AtomicBool::new(false)).is_err());

    let out = dir.join("Fake PSP (USA).chd");
    let r = g.make(&out, OutputFormat::Chd, &options(), &|_| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(r.packed_bytes, std::fs::metadata(&out).unwrap().len());
    assert!(!out.with_extension("chd.partial").exists());
    let mut c = chd::Chd::open(std::fs::File::open(&out).unwrap(), None).unwrap();
    assert_eq!(c.header().unit_bytes(), 2048);
    assert_eq!(c.header().logical_bytes(), data.len() as u64);
    use chd::metadata::MetadataTag;
    let tags: Vec<u32> = c.metadata_refs().map(|m| m.unwrap().metatag()).collect();
    assert_eq!(tags, vec![DVD_TAG]);
    // Every byte reads back.
    let mut got = Vec::new();
    let mut buf = c.get_hunksized_buffer();
    let mut comp = Vec::new();
    for n in 0..c.header().hunk_count() {
        c.hunk(n).unwrap().read_hunk_in(&mut comp, &mut buf).unwrap();
        got.extend_from_slice(&buf);
    }
    assert!(got[..data.len()] == data[..]);
    // chdman, where it is installed, finds it sound.
    if let Ok(o) = std::process::Command::new("chdman").args(["verify", "-i"]).arg(&out).output() {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    // Once made, the .chd stands for the .iso, and is left out quietly.
    let err = Game::open(&out).unwrap_err();
    assert!(err.downcast_ref::<NotForBeehive>().is_some(), "{err:#}");
    assert!(find_games(&dir, false).unwrap().is_empty());
}

#[test]
fn a_stopped_psp_chd_leaves_nothing() {
    let dir = scratch("stop");
    let iso = dir.join("Game.iso");
    fake_iso(&iso);
    let out = dir.join("Game.chd");
    let g = Game::open(&iso).unwrap();
    assert!(g.make(&out, OutputFormat::Chd, &options(), &|_| {}, &AtomicBool::new(true)).is_err());
    assert!(!out.exists() && !out.with_extension("chd.partial").exists());
}

#[test]
fn a_cd_iso_is_not_taken_for_a_psp_disc() {
    let dir = scratch("cd");
    let iso = dir.join("Game.iso");
    let mut data = vec![0u8; 40 * SECTOR];
    data[16 * SECTOR] = 1;
    data[16 * SECTOR + 1..16 * SECTOR + 6].copy_from_slice(b"CD001");
    data[16 * SECTOR + 8..16 * SECTOR + 19].copy_from_slice(b"PLAYSTATION");
    std::fs::write(&iso, data).unwrap();
    assert!(!beehive::psp::is_psp_iso(&iso).unwrap());
    assert!(!matches!(Game::open(&iso), Ok(Game::Psp(_))));
}
