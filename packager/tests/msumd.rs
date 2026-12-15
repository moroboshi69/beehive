//! Packing the fake MSU-MD disc in tests/fixtures (a fake ROM, not a real game).

use beehive::game::{find_games, Game};
use beehive::manifest::{DataCodec, System, TocTrackType};
use beehive::pack::{pack_with, PackOptions, Preset};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("beehive-md-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A fake MSU-MD game: `Test Disc.md` (filler, labelled) and `Test Disc.chd`.
fn make_game(dir: &Path) -> PathBuf {
    make_game_with(dir, "test-disc.chd")
}

fn make_game_with(dir: &Path, fixture: &str) -> PathBuf {
    let mut rom = vec![0u8; 128 * 1024];
    let label = b"BEEHIVE TEST - NOT A REAL MEGA DRIVE ROM";
    rom[0x100..0x100 + label.len()].copy_from_slice(label);
    let rom_path = dir.join("Test Disc.md");
    std::fs::write(&rom_path, rom).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(fixture);
    std::fs::copy(fixture, dir.join("Test Disc.chd")).unwrap();
    rom_path
}

fn options(preset: Preset) -> PackOptions {
    PackOptions { preset, audio: None, data: DataCodec::ZstdSeekable, zstd_level: 3, title: None }
}

#[test]
fn packs_an_msu_md_game() {
    let dir = scratch("pack");
    let rom = make_game(&dir);
    let out = dir.join("out.hive");
    let report = pack_with(&rom, &out, &options(Preset::Handheld), &|_| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(report.tracks, 3);

    let m = beehive::verify::verify(&out).unwrap();
    assert_eq!(m.system, System::Megadrive);
    assert_eq!(m.rom.as_ref().unwrap().path, "rom.md");
    assert_eq!(m.title.as_deref(), Some("Test Disc"));
    let disc = m.disc.as_ref().unwrap();
    let toc: Vec<(u8, TocTrackType, u64, u64)> = disc.toc.iter().map(|t| (t.number, t.kind, t.start, t.end)).collect();
    assert_eq!(
        toc,
        [
            (1, TocTrackType::Data, 0, 40),
            (2, TocTrackType::Audio, 190, 265),
            (3, TocTrackType::Audio, 303, 348),
            (4, TocTrackType::Audio, 348, 446),
        ]
    );
    assert_eq!(disc.end, 446);
    let data = disc.data.as_ref().unwrap();
    assert_eq!((data.sector_size, data.mode, data.sectors), (2048, 1, 40));
    assert_eq!(data.sha1, "0775c6fc240c2699a1faab3b6d70054eb0b6b5ff");
    let tracks: Vec<(u16, u64, &str)> = m.tracks.iter().map(|t| (t.number, t.samples, t.path.as_str())).collect();
    assert_eq!(tracks, [(2, 75 * 588, "tracks/2.ogg"), (3, 45 * 588, "tracks/3.ogg"), (4, 98 * 588, "tracks/4.ogg")]);
    assert!(!beehive::pack::track_dir(&out).exists(), "track folder removed");

    // CD tracks carry no loop tags (the game controls looping).
    let (mut zip, _) = beehive::verify::open(&out).unwrap();
    let ogg = beehive::verify::read_entry(&mut zip, "tracks/2.ogg").unwrap();
    assert!(!ogg.windows(9).any(|w| w == b"LOOPSTART"), "no LOOPSTART tag");

    // The same game opens from its .chd too.
    assert!(matches!(Game::open(&dir.join("Test Disc.chd")).unwrap(), Game::MsuMd(_)));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn refuses_flac_for_msu_md() {
    let dir = scratch("flac");
    let rom = make_game(&dir);
    let out = dir.join("out.hive");
    let err = pack_with(&rom, &out, &options(Preset::Archival), &|_| {}, &AtomicBool::new(false)).unwrap_err();
    assert!(format!("{err:#}").contains("Vorbis"), "{err:#}");
    assert!(!out.exists() && !beehive::pack::track_dir(&out).exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn finds_every_kind_of_game_together() {
    let dir = scratch("mixed");
    make_game(&dir);
    beehive::testpack::generate(&dir).unwrap();
    // A .chd with no ROM beside it whose first track boots a Sega CD is a Sega CD game...
    std::fs::copy(dir.join("Test Disc.chd"), dir.join("Sonic CD.chd")).unwrap();
    // ...and one that doesn't (here, audio only) is some other disc: left out quietly.
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test-disc-audio.chd"),
        dir.join("Music CD.chd"),
    )
    .unwrap();
    let games = find_games(&dir, false).unwrap();
    let names: Vec<(&str, &str)> = games
        .iter()
        .map(|g| g.as_ref().unwrap())
        .map(|g| {
            let kind = match g {
                Game::Msu1(_) => "msu-1",
                Game::MsuMd(_) => "msu-md",
                Game::SegaCd(_) => "sega cd",
                Game::PceCd(_) => "pc engine cd",
                Game::Saturn(_) => "saturn",
                Game::Psp(_) => "psp",
                Game::ChdOnly(_) => "chd only",
            };
            (g.name(), kind)
        })
        .collect();
    assert_eq!(names, [("Sonic CD", "sega cd"), ("Test Disc", "msu-md"), ("beehive-test", "msu-1")]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Real MSU-MD discs are often audio only: track 1 is music, there's no data track.
#[test]
fn packs_an_audio_only_disc() {
    let dir = scratch("audio-only");
    let rom = make_game_with(&dir, "test-disc-audio.chd");
    let out = dir.join("out.hive");
    let report = pack_with(&rom, &out, &options(Preset::Handheld), &|_| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(report.tracks, 2);

    let m = beehive::verify::verify(&out).unwrap();
    let disc = m.disc.as_ref().unwrap();
    assert!(disc.data.is_none());
    let toc: Vec<(u8, TocTrackType, u64, u64)> = disc.toc.iter().map(|t| (t.number, t.kind, t.start, t.end)).collect();
    assert_eq!(toc, [(1, TocTrackType::Audio, 0, 30), (2, TocTrackType::Audio, 30, 90)]);
    assert_eq!(disc.end, 90);
    let tracks: Vec<(u16, u64, &str)> = m.tracks.iter().map(|t| (t.number, t.samples, t.path.as_str())).collect();
    assert_eq!(tracks, [(1, 30 * 588, "tracks/1.ogg"), (2, 60 * 588, "tracks/2.ogg")]);
    let names: Vec<String> = {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        (0..zip.len()).map(|i| zip.by_index(i).unwrap().name().unwrap().to_string()).collect()
    };
    assert_eq!(names, ["manifest.json", "rom.md", "tracks/1.ogg", "tracks/2.ogg"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `beehive pack "Game.md"` typed in the game's folder: a bare file name has an
/// empty parent path, which must still find `Game.chd` next to it.
#[test]
fn packs_from_a_bare_file_name() {
    let dir = scratch("bare-name");
    make_game_with(&dir, "test-disc-audio.chd");
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_beehive"))
        .args(["pack", "Test Disc.md", "-o", "out.hive"])
        .current_dir(&dir)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(beehive::verify::verify(&dir.join("out.hive")).unwrap().tracks.len(), 2);

    // and with no -o: the pack goes next to the game's folder
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_beehive"))
        .args(["pack", "Test Disc.chd"])
        .current_dir(&dir)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    let default_out = dir.parent().unwrap().join("Test Disc.hive");
    assert!(default_out.exists());
    let _ = std::fs::remove_file(default_out);
    let _ = std::fs::remove_dir_all(&dir);
}
