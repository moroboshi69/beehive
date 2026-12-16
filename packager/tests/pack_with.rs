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
    let work: Vec<(u64, u64)> = events.iter().filter_map(|e| match e { Progress::Work { done, total } => Some((*done, *total)), _ => None }).collect();
    assert!(work.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 == w[1].1), "work counts up: {work:?}");
    assert!(matches!(work.last(), Some((d, t)) if d == t && *t > 0), "work reaches its total: {work:?}");
    assert!(work.len() <= 1001, "work said at most a thousand times, and at the start");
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
    assert!(!beehive::pack::track_dir(&out).exists(), "no track folder left");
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

#[test]
fn flac_tracks_carry_loop_tags() {
    let dir = scratch("flac-tags");
    let game = dir.join("game");
    beehive::testpack::generate(&game).unwrap();
    let out = dir.join("out.hive");
    let opts = PackOptions { preset: Preset::Archival, ..options() };
    pack_with(&game, &out, &opts, &|_| {}, &AtomicBool::new(false)).unwrap();

    let (mut zip, manifest) = beehive::verify::open(&out).unwrap();
    for t in &manifest.tracks {
        let bytes = beehive::verify::read_entry(&mut zip, &t.path).unwrap();
        let reader = claxon::FlacReader::new(std::io::Cursor::new(bytes)).unwrap();
        let tag = |key: &str| reader.get_tag(key).next().map(str::to_owned);
        assert_eq!(tag("LOOPSTART"), Some(t.loop_start.to_string()), "track {} LOOPSTART", t.number);
        assert_eq!(tag("LOOPLENGTH"), Some((t.samples - t.loop_start).to_string()), "track {} LOOPLENGTH", t.number);
    }
    // Track 1 of the test game loops from 1 s into its 6 s.
    let t1 = manifest.tracks.iter().find(|t| t.number == 1).unwrap();
    assert_eq!((t1.loop_start, t1.samples), (44_100, 264_600));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn encoded_tracks_wait_on_disk_and_are_cleaned_up() {
    let dir = scratch("spill");
    let game = dir.join("game");
    beehive::testpack::generate(&game).unwrap();
    let out = dir.join("out.hive");
    let tracks = beehive::pack::track_dir(&out);
    let seen = Mutex::new(None);

    // When writing starts, every encoded track is a file in the track folder.
    pack_with(
        &game,
        &out,
        &options(),
        &|p| {
            if let Progress::Writing = p {
                let mut names: Vec<String> = std::fs::read_dir(&tracks)
                    .map(|d| d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect())
                    .unwrap_or_default();
                names.sort();
                *seen.lock().unwrap() = Some(names);
            }
        },
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(seen.into_inner().unwrap().unwrap(), ["1.ogg", "2.ogg", "4.ogg", "7.ogg"]);
    assert!(!tracks.exists(), "track folder removed after packing");

    // A pack that fails part-way leaves no track folder either.
    let mut bad = std::fs::read(game.join("beehive-test-4.pcm")).unwrap();
    bad[..4].copy_from_slice(b"XXXX");
    std::fs::write(game.join("beehive-test-4.pcm"), bad).unwrap();
    let bad_out = dir.join("bad.hive");
    assert!(pack_with(&game, &bad_out, &options(), &|_| {}, &AtomicBool::new(false)).is_err());
    assert!(!beehive::pack::track_dir(&bad_out).exists(), "track folder removed after a failure");
    assert!(!bad_out.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Every Vorbis step packs a game that verifies, and Smallest is the smallest. (On real music every step is smaller than the next: Sonic CD's 52 minutes take
/// 17, 29, 35, 48, 69 and 93 MB. The test game's pure tones put Tiny and Small above
/// Handheld, even Small above High, as libvorbis's low modes treat tones differently, so
/// only the ends and the steps from Handheld up are compared.)
#[test]
fn every_vorbis_step_packs_and_smallest_is_smallest() {
    let dir = scratch("steps");
    let game = dir.join("game");
    beehive::testpack::generate(&game).unwrap();
    let mut sizes = Vec::new();
    for preset in Preset::ALL.into_iter().filter(|p| *p != Preset::Archival) {
        let out = dir.join(format!("{}.hive", preset.label()));
        let opts = PackOptions { preset, ..options() };
        pack_with(&game, &out, &opts, &|_| {}, &AtomicBool::new(false)).unwrap();
        let manifest = beehive::verify::verify(&out).unwrap();
        let (mut zip, _) = beehive::verify::open(&out).unwrap();
        let audio: usize =
            manifest.tracks.iter().map(|t| beehive::verify::read_entry(&mut zip, &t.path).unwrap().len()).sum();
        sizes.push((preset.label(), audio));
    }
    let smallest = sizes[0].1;
    let high = sizes[5].1;
    assert!(sizes.iter().all(|(_, n)| smallest <= *n), "{sizes:?}");
    assert!(smallest * 2 < high, "Smallest should be far smaller than High: {sizes:?}");
    assert!(sizes[3].1 < sizes[4].1 && sizes[4].1 < high, "Handheld < Balanced < High: {sizes:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}
