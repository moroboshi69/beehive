//! Choosing any one file of a game opens that whole game, and only it.

use beehive::game::{open_any_file, Game};
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("beehive-anyfile-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

#[test]
fn any_file_of_an_msu1_game_opens_it() {
    let dir = scratch("msu");
    beehive::testpack::generate(&dir).unwrap();
    // A second game in the same folder must not be picked instead.
    std::fs::copy(fixture("test-segacd.chd"), dir.join("Other.chd")).unwrap();
    let base = beehive::testpack::BASE_NAME;
    for name in [format!("{base}.msu"), format!("{base}.sfc"), format!("{base}-1.pcm")] {
        let g = open_any_file(&dir.join(&name)).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        assert!(matches!(g, Game::Msu1(_)), "{name}");
        assert_eq!(g.name(), base);
        assert!(g.files().len() > 2, "the whole game, not one file");
    }
    let g = open_any_file(&dir.join("Other.chd")).unwrap();
    assert!(matches!(g, Game::SegaCd(_)));
    std::fs::write(dir.join("notes.txt"), "hi").unwrap();
    let err = open_any_file(&dir.join("notes.txt")).unwrap_err();
    assert!(format!("{err:#}").contains("isn't part of a game"), "{err:#}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_bin_named_by_a_cue_sheet_opens_its_disc() {
    let dir = scratch("bin");
    let toc = beehive::disc::read_image(&fixture("test-segacd.chd")).unwrap();
    let mut reader = beehive::disc::DiscReader::open(&toc).unwrap();
    let data = &toc.tracks[0];
    let bytes: Vec<u8> = (data.start..data.end).flat_map(|lba| reader.sector(data, lba).unwrap().to_vec()).collect();
    std::fs::write(dir.join("Game (Track 1).bin"), &bytes).unwrap();
    std::fs::write(
        dir.join("Game.cue"),
        "FILE \"Game (Track 1).bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    let g = open_any_file(&dir.join("Game (Track 1).bin")).unwrap();
    assert!(matches!(g, Game::SegaCd(_)));
    assert_eq!(g.name(), "Game");
    let _ = std::fs::remove_dir_all(&dir);
}
