//! Progress reporting and cancelling in `pack_with`, on the synthetic test game.

use beehive::manifest::DataCodec;
use beehive::pack::{pack_with, Cancelled, PackOptions, Preset, Progress};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("beehive-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn options() -> PackOptions {
    PackOptions { preset: Preset::Handheld, audio: None, data: DataCodec::ZstdSeekable, zstd_level: 3, title: None }
}

#[test]
fn reports_every_step_once() {
    let dir = scratch("events");
    let game = dir.join("game");
    beehive::testpack::generate(&game).unwrap();
    let out = dir.join("out.hive");
    let events = Mutex::new(Vec::new());

    let report = pack_with(&game, &out, &options(), &|p| events.lock().unwrap().push(p), &AtomicBool::new(false))
        .unwrap();
    let events = events.into_inner().unwrap();

    assert!(matches!(events.first(), Some(Progress::Found { has_data: true, .. })), "Found comes first");
    let mut done: Vec<usize> = events
        .iter()
        .filter_map(|e| match e {
            Progress::Track { done, total, .. } => {
                assert_eq!(*total, report.tracks);
                Some(*done)
            }
            _ => None,
        })
        .collect();
    done.sort();
    assert_eq!(done, (1..=report.tracks).collect::<Vec<_>>(), "each track reported once, counting up");
    let last_data = events.iter().rev().find_map(|e| match e {
        Progress::Data { done, total } => Some((*done, *total)),
        _ => None,
    });
    assert!(matches!(last_data, Some((d, t)) if d == t && t > 0), "data progress reaches 100%");
    assert!(matches!(events.last(), Some(Progress::Verifying)), "Verifying comes last");
    assert!(out.exists());
    assert!(!out.with_extension("hive.partial").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn cancel_stops_and_leaves_nothing() {
    let dir = scratch("cancel");
    let game = dir.join("game");
    beehive::testpack::generate(&game).unwrap();
    let out = dir.join("out.hive");
    let cancel = AtomicBool::new(false);

    // Cancel as soon as the data file starts compressing: the pack is half written by then.
    let result = pack_with(
        &game,
        &out,
        &options(),
        &|p| {
            if let Progress::Data { .. } = p {
                cancel.store(true, Ordering::Relaxed);
            }
        },
        &cancel,
    );

    let err = result.err().expect("cancelled pack returns an error");
    assert!(err.downcast_ref::<Cancelled>().is_some(), "error is Cancelled, got: {err:#}");
    assert!(!out.exists(), "no output");
    assert!(!out.with_extension("hive.partial").exists(), "no partial file left");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn finds_each_game_by_its_msu() {
    use beehive::msu::{find_games, MsuFolder};
    let dir = scratch("games");
    // Two games side by side in one folder, plus one in a subfolder.
    let pcm = |frames: usize| {
        let mut b = b"MSU1\0\0\0\0".to_vec();
        b.resize(8 + frames * 4, 0);
        b
    };
    for (sub, name, tracks) in [("", "Alpha", 2), ("", "Beta Quest", 3), ("more", "Gamma", 1)] {
        let d = dir.join(sub);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(format!("{name}.sfc")), vec![0u8; 1024]).unwrap();
        std::fs::write(d.join(format!("{name}.msu")), b"").unwrap();
        for n in 1..=tracks {
            std::fs::write(d.join(format!("{name}-{n}.pcm")), pcm(100)).unwrap();
        }
    }
    // An .msu whose ROM is missing is reported, not fatal.
    std::fs::write(dir.join("Orphan.msu"), b"").unwrap();

    let top = find_games(&dir, false).unwrap();
    let names: Vec<String> = top.iter().filter_map(|g| g.as_ref().ok()).map(|g| g.base_name.clone()).collect();
    assert_eq!(names, ["Alpha", "Beta Quest"]);
    let alpha = top.iter().filter_map(|g| g.as_ref().ok()).find(|g| g.base_name == "Alpha").unwrap();
    assert_eq!(alpha.tracks.len(), 2, "Alpha has only its own tracks");
    let problems: Vec<_> = top.iter().filter_map(|g| g.as_ref().err()).collect();
    assert_eq!(problems.len(), 1);
    assert!(problems[0].message.contains("Orphan.sfc"), "says which ROM is missing: {}", problems[0].message);

    let all = find_games(&dir, true).unwrap();
    assert_eq!(all.iter().filter(|g| g.is_ok()).count(), 3, "subfolder game found when recursive");

    // One .msu opens just that game; a folder of two games asks for an .msu.
    let beta = MsuFolder::open(&dir.join("Beta Quest.msu")).unwrap();
    assert_eq!((beta.base_name.as_str(), beta.tracks.len()), ("Beta Quest", 3));
    assert!(MsuFolder::open(&dir).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}
